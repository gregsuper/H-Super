use crate::i18n::t;
use crate::native::registry;
use crate::ui::osd_window::{self, PopupIcon};
use serde::Serialize;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use windows::core::{Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER,
    COINIT_MULTITHREADED, STGM_READ,
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AudioEndpoint {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicScene {
    Single = 2,
    Group = 3,
    Ambient = 19,
}

impl MicScene {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "single" | "2" => Ok(Self::Single),
            "group" | "3" => Ok(Self::Group),
            "ambient" | "surroundings" | "19" => Ok(Self::Ambient),
            _ => Err(format!("Unknown microphone scene: {raw}")),
        }
    }

    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            2 => Some(Self::Single),
            3 => Some(Self::Group),
            19 => Some(Self::Ambient),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::Group => "Group",
            Self::Ambient => "Ambient",
        }
    }
}

pub fn infer_endpoint_kind(friendly_name: &str) -> &'static str {
    let lower = friendly_name.trim().to_ascii_lowercase();
    if [
        "bluetooth",
        "hands-free",
        "hands free",
        "airpods",
        "buds",
        "freebuds",
        "tws",
        "wh-",
        "wf-",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return "Bluetooth";
    }
    if [
        "headphone",
        "headset",
        "наушник",
        "гарнитур",
        "earphone",
        "hyperx",
        "steelseries",
        "razer",
        "logitech g",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return "Headphones";
    }
    if [
        "hdmi",
        "displayport",
        "nvidia",
        "amd high definition",
        "monitor",
        "монитор",
        "экран",
        "tv",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return "Monitor";
    }
    "Speakers"
}

fn format_osd_list(endpoints: &[AudioEndpoint], active_idx: usize) -> String {
    let max_visible = 5usize;
    let count = endpoints.len();
    if count == 0 {
        return String::new();
    }
    let take = count.min(max_visible);
    let start = if count > max_visible {
        active_idx
            .saturating_sub(max_visible / 2)
            .min(count - max_visible)
    } else {
        0
    };
    (start..start + take)
        .map(|i| {
            let prefix = if i == active_idx { "▸ " } else { "   " };
            let name: String = endpoints[i].name.chars().take(42).collect();
            format!("{prefix}{name}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn with_com<T, F: FnOnce() -> Result<T, String>>(f: F) -> Result<T, String> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let uninit = hr.is_ok();
    let res = f();
    if uninit {
        unsafe { CoUninitialize() };
    }
    res
}

// ---- Minimal IPropertyStore + PropVariant ----

#[repr(C)]
#[derive(Clone, Copy)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

#[repr(C)]
struct PropVariant {
    vt: u16,
    w1: u16,
    w2: u16,
    w3: u16,
    ptr1: *mut c_void,
    ptr2: *mut c_void,
}

#[link(name = "ole32")]
extern "system" {
    fn PropVariantClear(pvar: *mut PropVariant) -> i32;
}

#[repr(C)]
struct IPropertyStoreVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    get_at: unsafe extern "system" fn(*mut c_void, u32, *mut PropertyKey) -> HRESULT,
    get_value:
        unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut PropVariant) -> HRESULT,
}

const PKEY_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
const PKEY_DEVICE_DESC: PropertyKey = PropertyKey {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 2,
};

unsafe fn read_prop_string(store_raw: *mut c_void, key: &PropertyKey) -> Option<String> {
    if store_raw.is_null() {
        return None;
    }
    let vtbl = *(store_raw as *const *const IPropertyStoreVtbl);
    let mut pv = PropVariant {
        vt: 0,
        w1: 0,
        w2: 0,
        w3: 0,
        ptr1: std::ptr::null_mut(),
        ptr2: std::ptr::null_mut(),
    };
    let hr = ((*vtbl).get_value)(store_raw, key, &mut pv);
    if hr.is_err() {
        let _ = PropVariantClear(&mut pv);
        return None;
    }
    let out = if pv.vt == 31 && !pv.ptr1.is_null() {
        let ws = pv.ptr1 as *const u16;
        let mut len = 0usize;
        while *ws.add(len) != 0 && len < 512 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ws, len));
        let t = s.trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    } else {
        None
    };
    let _ = PropVariantClear(&mut pv);
    out
}

#[repr(C)]
struct IMMDeviceVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    activate: *const c_void,
    open_property_store: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT,
}

fn read_device_friendly_name(dev: &IMMDevice, fallback: &str) -> String {
    unsafe {
        let dev_raw = dev.as_raw();
        let dev_vtbl = *(dev_raw as *const *const IMMDeviceVtbl);
        let mut store_raw: *mut c_void = std::ptr::null_mut();
        if ((*dev_vtbl).open_property_store)(dev_raw, STGM_READ.0, &mut store_raw).is_ok()
            && !store_raw.is_null()
        {
            let name = read_prop_string(store_raw, &PKEY_FRIENDLY_NAME)
                .or_else(|| read_prop_string(store_raw, &PKEY_DEVICE_DESC));
            let store_vtbl = *(store_raw as *const *const IPropertyStoreVtbl);
            ((*store_vtbl).release)(store_raw);
            if let Some(n) = name {
                return n;
            }
        }
    }
    fallback.to_string()
}

fn read_device_id(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let pwstr = dev.GetId().ok()?;
        let s = pwstr.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
        s.filter(|id| !id.trim().is_empty())
    }
}

// ---- Minimal IPolicyConfig for SetDefaultEndpoint ----

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    slot3: *const c_void,
    slot4: *const c_void,
    slot5: *const c_void,
    slot6: *const c_void,
    slot7: *const c_void,
    slot8: *const c_void,
    slot9: *const c_void,
    slot10: *const c_void,
    slot11: *const c_void,
    slot12: *const c_void,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    slot14: *const c_void,
}

#[link(name = "ole32")]
extern "system" {
    #[link_name = "CoCreateInstance"]
    fn co_create_instance_raw(
        rclsid: *const GUID,
        pUnkOuter: *mut c_void,
        dwClsContext: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT;
}

pub fn list_output_endpoints() -> Vec<AudioEndpoint> {
    with_com(|| unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;

        let default_id = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| read_device_id(&d));

        let col = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
        let count = col.GetCount().unwrap_or(0);
        let mut items = Vec::with_capacity(count as usize);
        for i in 0..count {
            if let Ok(dev) = col.Item(i) {
                if let Some(id) = read_device_id(&dev) {
                    let name = read_device_friendly_name(&dev, &id);
                    let kind = infer_endpoint_kind(&name).to_string();
                    let is_default = default_id
                        .as_ref()
                        .is_some_and(|def| def.eq_ignore_ascii_case(&id));
                    items.push(AudioEndpoint {
                        id,
                        name,
                        kind,
                        is_default,
                    });
                }
            }
        }
        sort_endpoints(&mut items);
        Ok(items)
    })
    .unwrap_or_default()
}

pub fn sort_endpoints(items: &mut [AudioEndpoint]) {
    items.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()))
    });
}

pub fn next_endpoint_index(items: &[AudioEndpoint]) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    if items.len() == 1 {
        return Some(0);
    }
    let cur = items.iter().position(|e| e.is_default);
    Some(cur.map_or(0, |i| (i + 1) % items.len()))
}

pub fn set_default_output(id: &str) -> Result<(), String> {
    with_com(|| unsafe {
        let mut policy_raw: *mut c_void = std::ptr::null_mut();
        let hr = co_create_instance_raw(
            &CLSID_POLICY_CONFIG,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER.0,
            &IID_POLICY_CONFIG,
            &mut policy_raw,
        );
        if hr.is_err() || policy_raw.is_null() {
            return Err(format!("IPolicyConfig failed: 0x{:08X}", hr.0 as u32));
        }
        let vtbl = *(policy_raw as *const *const IPolicyConfigVtbl);
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        let mut first_err: Option<HRESULT> = None;
        for role in [0i32, 1, 2] {
            let r = ((*vtbl).set_default_endpoint)(policy_raw, PCWSTR(wide.as_ptr()), role);
            if r.is_err() && first_err.is_none() {
                first_err = Some(r);
            }
        }
        ((*vtbl).release)(policy_raw);
        if let Some(err) = first_err {
            Err(format!("SetDefaultEndpoint failed: 0x{:08X}", err.0 as u32))
        } else {
            Ok(())
        }
    })
}

pub fn cycle_output_device() -> Result<Option<AudioEndpoint>, String> {
    let mut endpoints = list_output_endpoints();
    let Some(next_idx) = next_endpoint_index(&endpoints) else {
        osd_window::post_popup(PopupIcon::Warning, t("No audio output devices"), None, None);
        return Ok(None);
    };
    if endpoints.len() == 1 {
        let ep = endpoints.remove(0);
        osd_window::post_popup(
            PopupIcon::Info,
            ep.name.clone(),
            Some(t("Only one audio output device")),
            None,
        );
        return Ok(Some(ep));
    }
    let target_id = endpoints[next_idx].id.clone();
    set_default_output(&target_id)?;
    for (i, ep) in endpoints.iter_mut().enumerate() {
        ep.is_default = i == next_idx;
    }
    let detail = format_osd_list(&endpoints, next_idx);
    let chosen = endpoints[next_idx].clone();
    osd_window::post_popup(PopupIcon::Done, t("Audio output"), Some(detail), None);
    Ok(Some(chosen))
}

// ---- Realtek APO Microphone Pickup Scenes ----

const CLSID_RTK_AUD_SERVICE_TEXT: &str = "{615AC66B-72C3-4DEB-8F22-19B372142787}";
const CLSID_RTK_AUD_SERVICE: GUID = GUID::from_u128(0x615ac66b_72c3_4deb_8f22_19b372142787);
const IID_RTK_AUD_SERVICE: GUID = GUID::from_u128(0x5ff6484c_1bc1_49e6_b61f_a207d656cbdc);
const RTK_ACCESS_CODE: i32 = 0x9C6BE2u32 as i32;
const CMD_QUERY_SUPPORT: u32 = 0x1000_0220;
const CMD_GET_SCENE: u32 = 0x1000_0222;
const CMD_SET_SCENE: u32 = 0x1000_0223;
const CMD_POST_GROUP: u32 = 0x1000_0229;
const CMD_POST_OTHER: u32 = 0x1000_022B;
const SCENE_VALUE_NAME: &str = "{16b04f29-43a8-4bf5-81e8-3a2c52be0913},0";

#[repr(C)]
struct IRtkAudUServiceVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    // IDispatch slots 3..6
    get_type_info_count: *const c_void,
    get_type_info: *const c_void,
    get_ids_of_names: *const c_void,
    invoke: *const c_void,
    // IRtkAudUServiceCOMObject slots 7..9
    allow_access: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT,
    service_command_with_index: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        u32,
        i32,
        *mut c_void,
        u32,
        *mut c_void,
        u32,
        *mut u32,
    ) -> HRESULT,
    service_command_int_with_index:
        unsafe extern "system" fn(*mut c_void, PCWSTR, u32, i32, i32, *mut i32) -> HRESULT,
}

struct RtkClient {
    raw: *mut c_void,
}

impl RtkClient {
    fn open() -> Option<Self> {
        unsafe {
            let mut raw: *mut c_void = std::ptr::null_mut();
            let hr = co_create_instance_raw(
                &CLSID_RTK_AUD_SERVICE,
                std::ptr::null_mut(),
                CLSCTX_LOCAL_SERVER.0,
                &IID_RTK_AUD_SERVICE,
                &mut raw,
            );
            if hr.is_err() || raw.is_null() {
                return None;
            }
            let client = Self { raw };
            let vtbl = *(raw as *const *const IRtkAudUServiceVtbl);
            let access_hr = ((*vtbl).allow_access)(raw, RTK_ACCESS_CODE);
            if access_hr.0 != 0 {
                return None;
            }
            Some(client)
        }
    }

    fn cmd_int(&self, endpoint_id: &str, command: u32, index: i32, in_val: i32) -> Option<i32> {
        unsafe {
            let vtbl = *(self.raw as *const *const IRtkAudUServiceVtbl);
            let wide: Vec<u16> = endpoint_id
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut out_val = 0i32;
            let hr = ((*vtbl).service_command_int_with_index)(
                self.raw,
                PCWSTR(wide.as_ptr()),
                command,
                index,
                in_val,
                &mut out_val,
            );
            if hr.0 == 0 {
                Some(out_val)
            } else {
                None
            }
        }
    }

    fn supports_mic(&self, endpoint_id: &str) -> bool {
        self.cmd_int(endpoint_id, CMD_QUERY_SUPPORT, 0, 0)
            .is_some_and(|v| v != 0)
    }

    fn get_scene(&self, endpoint_id: &str) -> Option<MicScene> {
        self.cmd_int(endpoint_id, CMD_GET_SCENE, 0, 0)
            .and_then(MicScene::from_code)
    }

    fn set_scene(&self, endpoint_id: &str, scene: MicScene) -> bool {
        self.cmd_int(endpoint_id, CMD_SET_SCENE, 0, scene as i32)
            .is_some()
    }

    fn post_switch(&self, endpoint_id: &str, scene: MicScene) {
        let cmd = if scene == MicScene::Group {
            CMD_POST_GROUP
        } else {
            CMD_POST_OTHER
        };
        let _ = self.cmd_int(endpoint_id, cmd, 1, 0);
    }
}

impl Drop for RtkClient {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let vtbl = *(self.raw as *const *const IRtkAudUServiceVtbl);
                ((*vtbl).release)(self.raw);
            }
            self.raw = std::ptr::null_mut();
        }
    }
}

fn candidate_capture_endpoints() -> Vec<String> {
    with_com(|| unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("{e}"))?;
        let col = enumerator
            .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("{e}"))?;
        let count = col.GetCount().unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count {
            let Ok(dev) = col.Item(i) else { continue };
            let Some(dev_id) = read_device_id(&dev) else {
                continue;
            };
            let Some(brace_pos) = dev_id.rfind('{') else {
                continue;
            };
            let reg_id = &dev_id[brace_pos..];
            let fx_path = format!(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{reg_id}\FxProperties"
            );
            let mut matched = false;
            for sub in registry::list_hklm_subkeys(&fx_path) {
                if !sub.starts_with('{') || !sub.ends_with('}') {
                    continue;
                }
                for scope in ["User", "Default", "Volatile"] {
                    let full = format!(r"{fx_path}\{sub}\{scope}");
                    if registry::read_hklm_dword(&full, SCENE_VALUE_NAME).is_some() {
                        out.push(dev_id.clone());
                        matched = true;
                        break;
                    }
                }
                if matched {
                    break;
                }
            }
        }
        Ok(out)
    })
    .unwrap_or_default()
}

pub fn is_mic_scene_supported() -> bool {
    static CACHE: OnceLock<Mutex<(bool, Option<Instant>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((false, None)));
    {
        let g = lock.lock().unwrap();
        if g.0 {
            return true;
        }
        if g.1.is_some_and(|at| at.elapsed().as_secs() < 5) {
            return false;
        }
    }

    let supported = (|| {
        let clsid_key = format!(r"SOFTWARE\Classes\CLSID\{CLSID_RTK_AUD_SERVICE_TEXT}");
        if registry::list_hklm_subkeys(&clsid_key).is_empty() {
            return false;
        }
        let ids = candidate_capture_endpoints();
        if ids.is_empty() {
            return false;
        }
        with_com(|| {
            let Some(client) = RtkClient::open() else {
                return Ok(false);
            };
            Ok(ids
                .iter()
                .any(|id| client.supports_mic(id) && client.get_scene(id).is_some()))
        })
        .unwrap_or(false)
    })();

    if let Ok(mut g) = lock.lock() {
        g.0 = supported;
        g.1 = Some(Instant::now());
    }
    supported
}

pub fn read_mic_scene() -> Option<String> {
    if !is_mic_scene_supported() {
        return None;
    }
    let ids = candidate_capture_endpoints();
    with_com(|| {
        let Some(client) = RtkClient::open() else {
            return Ok(None);
        };
        for id in &ids {
            if let Some(s) = client.get_scene(id) {
                return Ok(Some(s.as_str().to_string()));
            }
        }
        Ok(None)
    })
    .ok()
    .flatten()
}

pub fn set_mic_scene(mode: &str) -> Result<(), String> {
    let target = MicScene::parse(mode)?;
    let ids = candidate_capture_endpoints();
    if ids.is_empty() {
        return Err("No compatible Realtek capture endpoint found".into());
    }
    with_com(|| {
        let client =
            RtkClient::open().ok_or_else(|| "Realtek audio service unavailable".to_string())?;
        for id in &ids {
            if !client.supports_mic(id) {
                continue;
            }
            if !client.set_scene(id, target) {
                continue;
            }
            if client.get_scene(id) != Some(target) {
                return Err("Realtek microphone scene readback mismatch".into());
            }
            client.post_switch(id, target);
            return Ok(());
        }
        Err("Failed to apply microphone scene".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_and_cycles_audio_endpoints_cleanly() {
        let mut eps = vec![
            AudioEndpoint {
                id: "2".into(),
                name: "Speakers (Realtek)".into(),
                kind: "Speakers".into(),
                is_default: true,
            },
            AudioEndpoint {
                id: "1".into(),
                name: "AirPods Pro".into(),
                kind: "Bluetooth".into(),
                is_default: false,
            },
        ];
        sort_endpoints(&mut eps);
        assert_eq!(eps[0].name, "AirPods Pro");
        // Current default is at index 1 ("Speakers"), so next wraps to 0 ("AirPods Pro")
        assert_eq!(next_endpoint_index(&eps), Some(0));

        let osd = format_osd_list(&eps, 1);
        assert!(osd.contains("   AirPods Pro"));
        assert!(osd.contains("▸ Speakers (Realtek)"));
    }

    #[test]
    fn infers_endpoint_kind_and_maps_mic_scene_codes() {
        assert_eq!(
            infer_endpoint_kind("Headphones (Sony WH-1000XM5)"),
            "Bluetooth"
        );
        assert_eq!(infer_endpoint_kind("HyperX Cloud Headset"), "Headphones");
        assert_eq!(
            infer_endpoint_kind("LG HDR 4K (NVIDIA High Definition Audio)"),
            "Monitor"
        );
        assert_eq!(
            infer_endpoint_kind("Speakers (Realtek(R) Audio)"),
            "Speakers"
        );

        assert_eq!(MicScene::parse("single").unwrap() as i32, 2);
        assert_eq!(MicScene::parse("group").unwrap() as i32, 3);
        assert_eq!(MicScene::parse("ambient").unwrap() as i32, 19);
        assert_eq!(MicScene::from_code(19).unwrap().as_str(), "Ambient");
        assert!(MicScene::parse("invalid").is_err());
    }
}
