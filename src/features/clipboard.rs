use crate::native::registry::{self, H_SUPER_KEY};
use chrono::Local;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_TEXT_BYTES: usize = 512 * 1024;
const MAX_DIB_BYTES: usize = 12 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const ALLOWED_SIZES: [u32; 3] = [15, 30, 50];

#[derive(Debug, Clone)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    pub dib: Arc<Vec<u8>>,
    pub thumb_w: u32,
    pub thumb_h: u32,
    pub thumb_bgra: Arc<Vec<u8>>,
    pub hash: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardEntry {
    pub id: u64,
    pub text: Option<String>,
    #[serde(skip)]
    pub image: Option<ClipboardImage>,
    pub copied_at: String,
}

static ITEMS: OnceLock<Mutex<Vec<ClipboardEntry>>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static IGNORE_NEXT: AtomicBool = AtomicBool::new(false);

fn items_lock() -> &'static Mutex<Vec<ClipboardEntry>> {
    ITEMS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn is_enabled() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Clipboard.Enabled").unwrap_or(true)
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Clipboard.Enabled", Some(enabled))
}

pub fn max_items() -> u32 {
    registry::read_hkcu_dword(H_SUPER_KEY, "Clipboard.MaxItems")
        .filter(|v| ALLOWED_SIZES.contains(v))
        .unwrap_or(30)
}

pub fn set_max_items(count: u32) -> Result<(), String> {
    let val = if ALLOWED_SIZES.contains(&count) {
        count
    } else {
        30
    };
    registry::write_hkcu_dword(H_SUPER_KEY, "Clipboard.MaxItems", Some(val))?;
    let mut guard = items_lock().lock().unwrap();
    guard.truncate(val as usize);
    Ok(())
}

pub fn snapshot() -> Vec<ClipboardEntry> {
    items_lock().lock().unwrap().clone()
}

pub fn clear() {
    items_lock().lock().unwrap().clear();
}

pub fn add_text(text: String) {
    if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
        return;
    }
    let cap = max_items() as usize;
    let mut guard = items_lock().lock().unwrap();
    guard.retain(|item| item.text.as_deref() != Some(text.as_str()));
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let copied_at = Local::now().format("%H:%M:%S").to_string();
    guard.insert(
        0,
        ClipboardEntry {
            id,
            text: Some(text),
            image: None,
            copied_at,
        },
    );
    guard.truncate(cap);
    // Keep total stored image memory bounded (<= 16 MB) by evicting oldest images first
    let mut total_img_bytes: usize = guard
        .iter()
        .filter_map(|e| e.image.as_ref().map(|i| i.dib.len()))
        .sum();
    while total_img_bytes > MAX_TOTAL_IMAGE_BYTES {
        if let Some(pos) = guard.iter().rposition(|e| e.image.is_some()) {
            if let Some(img) = &guard[pos].image {
                total_img_bytes = total_img_bytes.saturating_sub(img.dib.len());
            }
            guard.remove(pos);
        } else {
            break;
        }
    }
}

pub fn add_image(img: ClipboardImage) {
    let cap = max_items() as usize;
    let mut guard = items_lock().lock().unwrap();
    guard.retain(|item| item.image.as_ref().map(|i| i.hash) != Some(img.hash));
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let copied_at = Local::now().format("%H:%M:%S").to_string();
    guard.insert(
        0,
        ClipboardEntry {
            id,
            text: None,
            image: Some(img),
            copied_at,
        },
    );
    guard.truncate(cap);
    // Keep total stored image memory bounded (<= 16 MB) by evicting oldest images first
    let mut total_img_bytes: usize = guard
        .iter()
        .filter_map(|e| e.image.as_ref().map(|i| i.dib.len()))
        .sum();
    while total_img_bytes > MAX_TOTAL_IMAGE_BYTES {
        if let Some(pos) = guard.iter().rposition(|e| e.image.is_some()) {
            if let Some(img) = &guard[pos].image {
                total_img_bytes = total_img_bytes.saturating_sub(img.dib.len());
            }
            guard.remove(pos);
        } else {
            break;
        }
    }
}

pub fn copy_raw_text(text: &str) -> Result<(), String> {
    IGNORE_NEXT.store(true, Ordering::SeqCst);
    set_clipboard_text(text)
}

pub fn copy_entry(id: u64) -> Result<(), String> {
    let entry = {
        let guard = items_lock().lock().unwrap();
        guard
            .iter()
            .find(|i| i.id == id)
            .cloned()
            .ok_or_else(|| "Clipboard entry not found".to_string())?
    };
    IGNORE_NEXT.store(true, Ordering::SeqCst);
    let res = if let Some(text) = &entry.text {
        set_clipboard_text(text)
    } else if let Some(img) = &entry.image {
        set_clipboard_dib(&img.dib)
    } else {
        Err("Empty clipboard entry".into())
    };
    if res.is_err() {
        IGNORE_NEXT.store(false, Ordering::SeqCst);
    }
    res
}

pub fn capture_on_update() -> bool {
    if !is_enabled() {
        return false;
    }
    if IGNORE_NEXT.swap(false, Ordering::SeqCst) {
        return false;
    }
    if let Some(text) = read_clipboard_text() {
        add_text(text);
        return true;
    }
    if let Some(img) = read_clipboard_image() {
        add_image(img);
        return true;
    }
    false
}

pub fn start_watcher<F>(on_change: F)
where
    F: Fn() + Send + 'static,
{
    std::thread::spawn(move || {
        use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let mut last_seq = unsafe { GetClipboardSequenceNumber() };
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq == last_seq {
                continue;
            }
            last_seq = seq;
            if capture_on_update() {
                on_change();
            }
        }
    });
}

fn read_clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;

    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let bytes = GlobalSize(hglobal);
            let max_u16 = bytes / 2;
            let slice = std::slice::from_raw_parts(ptr, max_u16);
            let len = slice.iter().position(|&c| c == 0).unwrap_or(max_u16);
            let text = String::from_utf16_lossy(&slice[..len]);
            let _ = GlobalUnlock(hglobal);
            if text.trim().is_empty() {
                None
            } else {
                Some(text)
            }
        })();
        let _ = CloseClipboard();
        result
    }
}

fn read_clipboard_image() -> Option<ClipboardImage> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_DIB: u32 = 8;

    unsafe {
        if IsClipboardFormatAvailable(CF_DIB).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let dib_bytes = (|| -> Option<Vec<u8>> {
            let handle = GetClipboardData(CF_DIB).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            if !(40..=MAX_DIB_BYTES).contains(&size) {
                return None;
            }
            let ptr = GlobalLock(hglobal) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(ptr, size).to_vec();
            let _ = GlobalUnlock(hglobal);
            Some(data)
        })();
        let _ = CloseClipboard();
        let dib = dib_bytes?;
        decode_dib_to_image(dib)
    }
}

fn decode_dib_to_image(dib: Vec<u8>) -> Option<ClipboardImage> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    let raw_w = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
    let raw_h = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
    let bpp = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]) as usize;

    if raw_w <= 0 || raw_h == 0 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let width = raw_w as u32;
    let height = raw_h.unsigned_abs();
    let top_down = raw_h < 0;

    // BI_BITFIELDS (3) adds 12 bytes of masks right after a 40-byte BITMAPINFOHEADER
    let extra_masks = if header_size == 40 && compression == 3 {
        12
    } else {
        0
    };
    let pixel_offset = header_size + extra_masks + clr_used * 4;
    let stride = ((width as usize) * (bpp as usize)).div_ceil(32) * 4;
    if pixel_offset + stride * (height as usize) > dib.len() {
        return None;
    }

    // Downsample to max 320x200 BGRA thumbnail for crisp full-width D2D preview
    let scale = (320.0 / width as f32).min(200.0 / height as f32).min(1.0);
    let tw = ((width as f32 * scale).round() as u32).max(1);
    let th = ((height as f32 * scale).round() as u32).max(1);
    let mut thumb = vec![0u8; (tw * th * 4) as usize];

    let bytes_per_px = (bpp / 8) as usize;
    for ty in 0..th {
        let sy = ((ty as f32 / th as f32) * height as f32).min((height - 1) as f32) as usize;
        let dib_row = if top_down {
            sy
        } else {
            (height as usize) - 1 - sy
        };
        let row_start = pixel_offset + dib_row * stride;
        for tx in 0..tw {
            let sx = ((tx as f32 / tw as f32) * width as f32).min((width - 1) as f32) as usize;
            let src = row_start + sx * bytes_per_px;
            let dst = ((ty * tw + tx) * 4) as usize;
            if src + bytes_per_px <= dib.len() {
                thumb[dst] = dib[src];
                thumb[dst + 1] = dib[src + 1];
                thumb[dst + 2] = dib[src + 2];
                thumb[dst + 3] = 255;
            }
        }
    }

    // Fast FNV-1a hash of thumbnail + dimensions for deduplication
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in width
        .to_le_bytes()
        .iter()
        .chain(&height.to_le_bytes())
        .chain(thumb.iter())
    {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }

    Some(ClipboardImage {
        width,
        height,
        dib: Arc::new(dib),
        thumb_w: tw,
        thumb_h: th,
        thumb_bgra: Arc::new(thumb),
        hash,
    })
}

fn set_clipboard_text(text: &str) -> Result<(), String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * 2;

    unsafe {
        let hmem =
            GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);

        OpenClipboard(None).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();
        let res = SetClipboardData(CF_UNICODETEXT, windows::Win32::Foundation::HANDLE(hmem.0));
        let _ = CloseClipboard();
        res.map_err(|e| format!("SetClipboardData failed: {e}"))?;
    }
    Ok(())
}

fn set_clipboard_dib(dib: &[u8]) -> Result<(), String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_DIB: u32 = 8;

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, dib.len())
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr, dib.len());
        let _ = GlobalUnlock(hmem);

        OpenClipboard(None).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();
        let res = SetClipboardData(CF_DIB, windows::Win32::Foundation::HANDLE(hmem.0));
        let _ = CloseClipboard();
        res.map_err(|e| format!("SetClipboardData(CF_DIB) failed: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_valid_32bpp_dib(width: u32, height: u32, bgra: [u8; 4]) -> Vec<u8> {
        let mut dib = vec![0u8; 40 + (width * height * 4) as usize];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
        dib[4..8].copy_from_slice(&(width as i32).to_le_bytes()); // biWidth
        dib[8..12].copy_from_slice(&(height as i32).to_le_bytes()); // biHeight (bottom-up)
        dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib[14..16].copy_from_slice(&32u16.to_le_bytes()); // biBitCount
        dib[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
        for px in dib[40..].as_chunks_mut::<4>().0 {
            px.copy_from_slice(&bgra);
        }
        dib
    }

    #[test]
    fn rejects_invalid_and_truncated_dibs() {
        assert!(decode_dib_to_image(vec![]).is_none());
        assert!(decode_dib_to_image(vec![0u8; 39]).is_none());
        // Zero dimensions
        let mut bad = vec![0u8; 64];
        bad[0..4].copy_from_slice(&40u32.to_le_bytes());
        assert!(decode_dib_to_image(bad).is_none());
        // Truncated pixel buffer for 4x4 32bpp
        let mut trunc = make_valid_32bpp_dib(4, 4, [10, 20, 30, 255]);
        trunc.truncate(50);
        assert!(decode_dib_to_image(trunc).is_none());
    }

    #[test]
    fn decodes_valid_32bpp_dib_into_thumbnail() {
        let dib = make_valid_32bpp_dib(8, 8, [0x20, 0x40, 0x80, 0xFF]);
        let img = decode_dib_to_image(dib).expect("valid 32bpp DIB must decode");
        assert_eq!(img.width, 8);
        assert_eq!(img.height, 8);
        assert!(img.thumb_w > 0 && img.thumb_h > 0);
        assert_eq!(
            img.thumb_bgra.len(),
            (img.thumb_w * img.thumb_h * 4) as usize
        );
        assert_ne!(img.hash, 0);
    }

    #[test]
    fn text_history_deduplicates_and_rejects_empty_or_oversized() {
        clear();
        add_text("   \r\n\t ".into());
        assert!(snapshot().is_empty());

        add_text("x".repeat(MAX_TEXT_BYTES + 1));
        assert!(snapshot().is_empty());

        add_text("first".into());
        add_text("second".into());
        add_text("first".into()); // moves back to top without duplicating
        let items = snapshot();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].text.as_deref(), Some("first"));
        assert_eq!(items[1].text.as_deref(), Some("second"));
        clear();
    }
}
