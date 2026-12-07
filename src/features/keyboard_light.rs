use crate::hardware::bios::{self, BiosError};
use crate::native::registry::{self, H_SUPER_KEY};

const GROUP: u8 = 0x06;
const SET_MODE: u8 = 0x14;
const SET_AUTO_BRIGHTNESS: u8 = 0x15;
const SET_TIMEOUT: u8 = 0x11;
const READ_MODE: u8 = 0x13;

// Legacy Huawei/HONOR WMI keyboard backlight commands (MateBook / older MagicBook with F3 key)
const LEGACY_GROUP: u8 = 0x02;
const LEGACY_READ_LEVEL: u8 = 0x06; // \GLIV
const LEGACY_SET_LEVEL: u8 = 0x07;  // \SLIV (0 = Off, 2 = Dim, 4 = Bright)

pub const IDLE_CHOICES: [u16; 5] = [0, 15, 30, 60, 300];

pub fn mode_byte(mode: &str) -> Result<u8, String> {
    match mode.to_ascii_lowercase().as_str() {
        "off" => Ok(0x02),
        "dim" => Ok(0x03),
        "bright" => Ok(0x04),
        "auto" => Ok(0x10),
        _ => Err(format!("Unknown keyboard light mode: {mode}")),
    }
}

pub fn from_mode_byte(code: u8) -> Option<&'static str> {
    match code {
        0x02 => Some("Off"),
        0x03 => Some("Dim"),
        0x04 => Some("Bright"),
        0x10 => Some("Auto"),
        _ => None,
    }
}

pub fn legacy_level_byte(mode: &str) -> Result<u8, String> {
    match mode.to_ascii_lowercase().as_str() {
        "off" => Ok(0),
        "dim" | "auto" => Ok(2),
        "bright" => Ok(4),
        _ => Err(format!("Unknown keyboard light mode: {mode}")),
    }
}

pub fn from_legacy_level_byte(code: u8) -> Option<&'static str> {
    match code {
        0 => Some("Off"),
        1 | 2 => Some("Dim"),
        3 | 4 => Some("Bright"),
        _ => None,
    }
}

pub fn read_raw_mode() -> Option<String> {
    if let Some(m) = bios::try_run(bios::command(GROUP, READ_MODE, &[]))
        .and_then(|r| bios::byte(&r, 1))
        .and_then(from_mode_byte)
    {
        return Some(m.to_string());
    }
    bios::try_run(bios::command(LEGACY_GROUP, LEGACY_READ_LEVEL, &[]))
        .and_then(|r| bios::byte(&r, 1))
        .and_then(from_legacy_level_byte)
        .map(|s| s.to_string())
}

fn try_apply_legacy(mode: &str) -> bool {
    let Ok(lvl) = legacy_level_byte(mode) else {
        return false;
    };
    let res = bios::run(bios::command(LEGACY_GROUP, LEGACY_SET_LEVEL, &[lvl]));
    let after_02_06 = bios::try_run(bios::command(LEGACY_GROUP, LEGACY_READ_LEVEL, &[]))
        .map(|r| format!("{:02X?}", &r[..r.len().min(6)]));
    crate::maintenance::logger::info(&format!(
        "KeyboardLight legacy 02_07({lvl}) => {:?}, after 02_06={after_02_06:?}",
        res.as_ref().map(|r| format!("{:02X?}", &r[..r.len().min(6)]))
    ));
    match res {
        Ok(_) => {
            let canonical = from_legacy_level_byte(lvl).unwrap_or("Off");
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some(canonical));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Chosen", Some(canonical));
            true
        }
        Err(_) => false,
    }
}

pub fn read_effective_mode() -> Option<String> {
    let raw = read_raw_mode()?;
    if raw == "Auto" {
        if let Some(emulated) = registry::read_hkcu_string(H_SUPER_KEY, "Light.Emulated") {
            return Some(emulated);
        }
    }
    Some(raw)
}

/// Probes once whether the laptop BIOS exposes WMI keyboard backlight control (`06 13`).
/// On supported models `06 13` returns a valid mode byte (`0x02`/`0x03`/`0x04`/`0x10`);
/// on EC-only F3 models like `HBB-WX9` BIOS 1.32 it returns `0x00`.
pub fn is_supported() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        if !crate::native::win32::is_elevated() {
            return registry::read_hkcu_flag(H_SUPER_KEY, "Light.Supported").unwrap_or(true);
        }
        let raw_b1 = bios::try_run(bios::command(GROUP, READ_MODE, &[]))
            .and_then(|r| bios::byte(&r, 1));
        let ok = raw_b1.and_then(from_mode_byte).is_some();
        crate::maintenance::logger::info(&format!(
            "KeyboardLight probe: 06_13[1]={:?} (supported={ok})",
            raw_b1.map(|b| format!("0x{b:02X}"))
        ));
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.Supported", Some(ok));
        ok
    })
}

/// Probes once (on first elevated launch) whether the BIOS accepts Auto keyboard backlight (`0x10`),
/// caching the result in `HKCU\Software\HSuper\Light.AutoSupported` so unsupported models never
/// show a disappearing "Auto" option.
pub fn probe_auto_supported_once() {
    if !crate::native::win32::is_elevated() || !is_supported() {
        return;
    }
    if registry::read_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported").is_some() {
        return;
    }
    let prev = read_raw_mode();
    if prev.as_deref() == Some("Auto") {
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(true));
        return;
    }
    match bios::run(bios::command(GROUP, SET_MODE, &[0x10])) {
        Ok(_) => {
            // Supported — immediately restore previous level so LED doesn't stay changed
            if let Some(prev_mode) = prev {
                if let Ok(prev_code) = mode_byte(&prev_mode) {
                    let _ = bios::run(bios::command(GROUP, SET_MODE, &[prev_code]));
                }
            }
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(true));
        }
        Err(BiosError::Refused(1, _)) => {
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
        }
        Err(_) => {}
    }
}

pub fn apply_mode(mode: &str) -> Result<(), String> {
    let code = mode_byte(mode)?;
    let canonical = from_mode_byte(code).unwrap_or("Off");
    let before_06_13 = bios::try_run(bios::command(GROUP, READ_MODE, &[]))
        .map(|r| format!("{:02X?}", &r[..r.len().min(6)]));
    let before_02_06 = bios::try_run(bios::command(LEGACY_GROUP, LEGACY_READ_LEVEL, &[]))
        .map(|r| format!("{:02X?}", &r[..r.len().min(6)]));
    let res = bios::run(bios::command(GROUP, SET_MODE, &[code]));
    crate::maintenance::logger::info(&format!(
        "KeyboardLight apply({mode}): 06_13={before_06_13:?}, 02_06={before_02_06:?}, 06_14(0x{code:02X})={:?}",
        res.as_ref().map(|r| format!("{:02X?}", &r[..r.len().min(6)]))
    ));
    match res {
        Ok(_) => {
            // Some legacy BIOSes (e.g. HBB-WX9) return status 0 to 06_14 without changing the LED
            // (and 06_13 returns [00, 00, ...] => None); verify via 06_13 and if it doesn't match,
            // fall through to legacy 02_07 (\SLIV).
            let after_mode = bios::try_run(bios::command(GROUP, READ_MODE, &[]))
                .and_then(|r| bios::byte(&r, 1))
                .and_then(from_mode_byte);
            if after_mode != Some(canonical) {
                crate::maintenance::logger::info(&format!(
                    "KeyboardLight 06_14 accepted but 06_13 is {after_mode:?} (expected {canonical}); trying legacy 02_07"
                ));
                if try_apply_legacy(mode) {
                    return Ok(());
                }
            }
            if code == 0x10 {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(true));
            }
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some(canonical));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Chosen", Some(canonical));
            Ok(())
        }
        Err(BiosError::Refused(1, _)) if code != 0x10 => {
            if bios::run(bios::command(GROUP, SET_MODE, &[0x10])).is_err() {
                if try_apply_legacy(mode) {
                    return Ok(());
                }
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
                return Err(crate::i18n::t(
                    "Keyboard backlight is controlled by hardware (F3) on this model.",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            let pct = match mode.to_ascii_lowercase().as_str() {
                "dim" => 50,
                "bright" => 100,
                _ => 0,
            };
            bios::run(bios::command(GROUP, SET_AUTO_BRIGHTNESS, &[pct])).map_err(|e| e.to_string())?;
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", Some(canonical));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some(canonical));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Chosen", Some(canonical));
            Ok(())
        }
        Err(BiosError::Refused(1, _)) if code == 0x10 => {
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
            if bios::run(bios::command(GROUP, SET_MODE, &[0x03])).is_err() {
                if try_apply_legacy("Dim") {
                    return Ok(());
                }
                return Err(crate::i18n::t(
                    "Keyboard backlight is controlled by hardware (F3) on this model.",
                ));
            }
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Chosen", Some("Dim"));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some("Dim"));
            Ok(())
        }
        Err(BiosError::Refused(_, _)) => {
            if try_apply_legacy(mode) {
                return Ok(());
            }
            Err(crate::i18n::t(
                "Keyboard backlight is controlled by hardware (F3) on this model.",
            ))
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn get_idle_timeout() -> u16 {
    registry::read_hkcu_dword(H_SUPER_KEY, "Light.IdleSeconds")
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| IDLE_CHOICES.contains(v))
        .unwrap_or(0)
}

pub fn apply_idle_timeout(seconds: u16) -> Result<(), String> {
    if !IDLE_CHOICES.contains(&seconds) {
        return Err(format!("Unsupported keyboard idle timeout: {seconds}"));
    }
    let lo = (seconds & 0xFF) as u8;
    let hi = (seconds >> 8) as u8;
    bios::run(bios::command(GROUP, SET_TIMEOUT, &[lo, hi])).map_err(|e| e.to_string())?;
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Light.IdleSeconds", Some(seconds as u32));
    Ok(())
}

// ---- Smart Keyboard Backlight (Win+L lock & low battery < 20%) ----

pub fn is_off_on_lock() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Light.OffOnLock").unwrap_or(false)
}

pub fn set_off_on_lock(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Light.OffOnLock", Some(enabled))
}

pub fn is_off_on_low_battery() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Light.OffOnLowBattery").unwrap_or(false)
}

pub fn set_off_on_low_battery(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Light.OffOnLowBattery", Some(enabled))
}

/// Turns keyboard backlight off when the Windows session locks (`Win+L`) and restores it on unlock.
pub fn on_session_lock_change(locked: bool) {
    if !is_supported() || !is_off_on_lock() {
        return;
    }
    if locked {
        let cur = read_effective_mode()
            .or_else(|| registry::read_hkcu_string(H_SUPER_KEY, "Light.Current"))
            .unwrap_or_else(|| "Off".into());
        if cur != "Off" {
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.BeforeLock", Some(&cur));
            let _ = apply_mode("Off");
        }
    } else if let Some(prev) = registry::read_hkcu_string(H_SUPER_KEY, "Light.BeforeLock") {
        let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.BeforeLock", None);
        if prev != "Off" {
            let _ = apply_mode(&prev);
        }
    }
}

/// Turns keyboard backlight off when battery drops to <= 20% on DC, restoring when plugged in or >= 25%.
pub fn on_battery_level_check(plugged_in: bool, pct: u8) {
    if !is_supported() || !is_off_on_low_battery() {
        return;
    }
    let active = registry::read_hkcu_flag(H_SUPER_KEY, "Light.LowBattActive").unwrap_or(false);
    if !plugged_in && pct <= 20 && !active {
        let cur = read_effective_mode()
            .or_else(|| registry::read_hkcu_string(H_SUPER_KEY, "Light.Current"))
            .unwrap_or_else(|| "Off".into());
        if cur != "Off" {
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.BeforeLowBatt", Some(&cur));
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.LowBattActive", Some(true));
            let _ = apply_mode("Off");
        }
    } else if active && (plugged_in || pct >= 25) {
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.LowBattActive", Some(false));
        if let Some(prev) = registry::read_hkcu_string(H_SUPER_KEY, "Light.BeforeLowBatt") {
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.BeforeLowBatt", None);
            if prev != "Off" {
                let _ = apply_mode(&prev);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_keyboard_light_modes() {
        for (name, byte) in [("Off", 0x02), ("Dim", 0x03), ("Bright", 0x04), ("Auto", 0x10)] {
            assert_eq!(mode_byte(name).unwrap(), byte);
            assert_eq!(mode_byte(&name.to_ascii_lowercase()).unwrap(), byte);
            assert_eq!(from_mode_byte(byte), Some(name));
        }
        assert!(mode_byte("Turbo").is_err());
        assert_eq!(from_mode_byte(0x00), None);
        assert_eq!(from_mode_byte(0xFF), None);
    }

    #[test]
    fn maps_legacy_huawei_backlight_levels() {
        assert_eq!(legacy_level_byte("Off").unwrap(), 0);
        assert_eq!(legacy_level_byte("Dim").unwrap(), 2);
        assert_eq!(legacy_level_byte("Bright").unwrap(), 4);
        assert_eq!(legacy_level_byte("Auto").unwrap(), 2);
        assert!(legacy_level_byte("Invalid").is_err());

        assert_eq!(from_legacy_level_byte(0), Some("Off"));
        assert_eq!(from_legacy_level_byte(1), Some("Dim"));
        assert_eq!(from_legacy_level_byte(2), Some("Dim"));
        assert_eq!(from_legacy_level_byte(4), Some("Bright"));
        assert_eq!(from_legacy_level_byte(9), None);
    }

    #[test]
    fn idle_timeout_choices_are_sorted_and_include_never() {
        assert_eq!(IDLE_CHOICES[0], 0);
        for w in IDLE_CHOICES.windows(2) {
            assert!(w[1] > w[0]);
        }
    }
}
