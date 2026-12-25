use crate::native::registry::{self, H_SUPER_KEY};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{BOOL, HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};

const MC_CAPS_BRIGHTNESS: u32 = 0x0000_0002;

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitor {
    handle: HANDLE,
    description: [u16; 128],
}

impl Default for PhysicalMonitor {
    fn default() -> Self {
        Self {
            handle: HANDLE::default(),
            description: [0u16; 128],
        }
    }
}

#[link(name = "dxva2")]
extern "system" {
    fn GetNumberOfPhysicalMonitorsFromHMONITOR(h_monitor: HMONITOR, count: *mut u32) -> i32;
    fn GetPhysicalMonitorsFromHMONITOR(
        h_monitor: HMONITOR,
        array_size: u32,
        monitors: *mut PhysicalMonitor,
    ) -> i32;
    fn DestroyPhysicalMonitors(array_size: u32, monitors: *const PhysicalMonitor) -> i32;
    fn GetMonitorCapabilities(h_monitor: HANDLE, caps: *mut u32, color_temps: *mut u32) -> i32;
    fn GetMonitorBrightness(
        h_monitor: HANDLE,
        min_b: *mut u32,
        cur_b: *mut u32,
        max_b: *mut u32,
    ) -> i32;
    fn SetMonitorBrightness(h_monitor: HANDLE, new_b: u32) -> i32;
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalMonitor {
    pub key: String,
    pub display_name: String,
    pub device_name: String,
    pub physical_index: usize,
    pub supports_brightness: bool,
    pub min: u32,
    pub max: u32,
    pub percent: u32,
}

#[derive(Debug, Clone)]
struct ActiveExternalPath {
    source_device: String,
    friendly_name: String,
    is_internal: bool,
}

pub fn to_percent(current: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return 0;
    }
    let ratio = (current.saturating_sub(min)) as f64 / (max - min) as f64;
    (ratio * 100.0).round().clamp(0.0, 100.0) as u32
}

pub fn from_percent(percent: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let ratio = (percent.min(100) as f64) / 100.0;
    min + (ratio * (max - min) as f64).round() as u32
}

fn utf16_z(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn resolve_monitor_name(friendly: &str, desc: &str) -> String {
    let f = friendly.trim();
    if !f.is_empty() {
        return f.to_string();
    }
    let d = desc.trim();
    if !d.is_empty() && !d.eq_ignore_ascii_case("Generic PnP Monitor") && d != "通用即插即用监视器"
    {
        return d.to_string();
    }
    crate::i18n::t("External display")
}

fn query_active_paths() -> Vec<ActiveExternalPath> {
    const INTERNAL: i32 = 0x8000_0000u32 as i32;
    const DP_EMBEDDED: i32 = 11;
    const LVDS: i32 = 6;
    const UDI_EMBEDDED: i32 = 13;

    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count).0
            != 0
            || path_count == 0
        {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
        {
            return Vec::new();
        }

        paths[..path_count as usize]
            .iter()
            .filter_map(|p| {
                let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                        adapterId: p.sourceInfo.adapterId,
                        id: p.sourceInfo.id,
                    },
                    ..Default::default()
                };
                if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                    return None;
                }
                let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                        size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                        adapterId: p.targetInfo.adapterId,
                        id: p.targetInfo.id,
                    },
                    ..Default::default()
                };
                let friendly = if DisplayConfigGetDeviceInfo(&mut tgt.header) == 0 {
                    utf16_z(&tgt.monitorFriendlyDeviceName)
                } else {
                    String::new()
                };
                let tech = p.targetInfo.outputTechnology.0;
                let is_internal = matches!(tech, INTERNAL | DP_EMBEDDED | LVDS | UDI_EMBEDDED);
                Some(ActiveExternalPath {
                    source_device: utf16_z(&src.viewGdiDeviceName),
                    friendly_name: friendly,
                    is_internal,
                })
            })
            .collect()
    }
}

fn collect_monitor_handles() -> Vec<(HMONITOR, String)> {
    unsafe extern "system" fn enum_proc(
        hm: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<(HMONITOR, String)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hm, &mut info.monitorInfo).as_bool() {
            let dev = utf16_z(&info.szDevice);
            if !dev.is_empty() {
                list.push((hm, dev));
            }
        }
        BOOL(1)
    }

    let mut list: Vec<(HMONITOR, String)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list
}

/// Probes all active external monitors via DDC/CI (`dxva2.dll`) without holding dangling handles.
pub fn probe_all() -> Vec<ExternalMonitor> {
    let active_paths = query_active_paths();
    let handles = collect_monitor_handles();
    if handles.is_empty() {
        return Vec::new();
    }

    let mut results = Vec::new();
    for (hm, device_name) in handles {
        let source_paths: Vec<&ActiveExternalPath> = active_paths
            .iter()
            .filter(|p| p.source_device.eq_ignore_ascii_case(&device_name))
            .collect();
        if !source_paths.is_empty() && source_paths.iter().all(|p| p.is_internal) {
            continue;
        }
        let external_paths: Vec<&ActiveExternalPath> = source_paths
            .iter()
            .copied()
            .filter(|p| !p.is_internal)
            .collect();
        if external_paths.is_empty() {
            continue;
        }

        let mut count = 0u32;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut count) } == 0 || count == 0 {
            continue;
        }
        let mut physicals = vec![PhysicalMonitor::default(); count as usize];
        if unsafe { GetPhysicalMonitorsFromHMONITOR(hm, count, physicals.as_mut_ptr()) } == 0 {
            continue;
        }

        for (index, phys) in physicals.iter().enumerate() {
            let path_hint = if external_paths.len() == physicals.len() {
                external_paths[index]
            } else {
                external_paths[index.min(external_paths.len() - 1)]
            };
            let desc = utf16_z(&phys.description);
            let name = resolve_monitor_name(&path_hint.friendly_name, &desc);
            let key = format!("{device_name}#{index}:{name}");

            let mut caps = 0u32;
            let mut temps = 0u32;
            if unsafe { GetMonitorCapabilities(phys.handle, &mut caps, &mut temps) } == 0 {
                if source_paths.iter().any(|p| p.is_internal)
                    && physicals.len() > external_paths.len()
                    && index == 0
                {
                    continue;
                }
                results.push(ExternalMonitor {
                    key,
                    display_name: name,
                    device_name: device_name.clone(),
                    physical_index: index,
                    supports_brightness: false,
                    min: 0,
                    max: 100,
                    percent: 0,
                });
                continue;
            }
            if (caps & MC_CAPS_BRIGHTNESS) == 0 {
                results.push(ExternalMonitor {
                    key,
                    display_name: name,
                    device_name: device_name.clone(),
                    physical_index: index,
                    supports_brightness: false,
                    min: 0,
                    max: 100,
                    percent: 0,
                });
                continue;
            }

            let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
            if unsafe { GetMonitorBrightness(phys.handle, &mut min_b, &mut cur_b, &mut max_b) } == 0
            {
                results.push(ExternalMonitor {
                    key,
                    display_name: name,
                    device_name: device_name.clone(),
                    physical_index: index,
                    supports_brightness: false,
                    min: 0,
                    max: 100,
                    percent: 0,
                });
                continue;
            }
            results.push(ExternalMonitor {
                key,
                display_name: name,
                device_name: device_name.clone(),
                physical_index: index,
                supports_brightness: true,
                min: min_b,
                max: max_b,
                percent: to_percent(cur_b, min_b, max_b),
            });
        }

        unsafe {
            let _ = DestroyPhysicalMonitors(count, physicals.as_ptr());
        }
    }

    results
}

pub fn set_brightness(
    device_name: &str,
    physical_index: usize,
    percent: u32,
) -> Result<u32, String> {
    let clamped = percent.min(100);
    for (hm, name) in collect_monitor_handles() {
        if !name.eq_ignore_ascii_case(device_name) {
            continue;
        }
        let mut count = 0u32;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut count) } == 0
            || physical_index >= count as usize
        {
            return Err("Monitor is no longer connected".into());
        }
        let mut physicals = vec![PhysicalMonitor::default(); count as usize];
        if unsafe { GetPhysicalMonitorsFromHMONITOR(hm, count, physicals.as_mut_ptr()) } == 0 {
            return Err("Could not open physical monitor handle".into());
        }

        let handle = physicals[physical_index].handle;
        let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
        let res = if unsafe { GetMonitorBrightness(handle, &mut min_b, &mut cur_b, &mut max_b) }
            == 0
            || max_b <= min_b
        {
            Err("Monitor did not report brightness range".into())
        } else {
            let raw = from_percent(clamped, min_b, max_b);
            if unsafe { SetMonitorBrightness(handle, raw) } == 0 {
                Err("Monitor rejected DDC/CI brightness command".into())
            } else {
                Ok(clamped)
            }
        };

        unsafe {
            let _ = DestroyPhysicalMonitors(count, physicals.as_ptr());
        }
        return res;
    }
    Err("External monitor not found".into())
}

pub fn is_sync_enabled() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Display.SyncExternalBrightness").unwrap_or(false)
}

pub fn set_sync_enabled(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Display.SyncExternalBrightness", Some(enabled))
}

static SYNC_LOCK: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();

/// Adjusts all DDC/CI-capable external monitors by `delta` percentage points when sync is enabled.
pub fn step_all_if_synced(delta: i32) {
    if !is_sync_enabled() || delta == 0 {
        return;
    }
    let cache = SYNC_LOCK.get_or_init(|| Mutex::new(HashMap::new()));
    std::thread::spawn(move || {
        for m in probe_all().into_iter().filter(|m| m.supports_brightness) {
            let cur = cache
                .lock()
                .ok()
                .and_then(|g| g.get(&m.key).copied())
                .unwrap_or(m.percent);
            let next = (cur as i32 + delta).clamp(0, 100) as u32;
            if let Ok(applied) = set_brightness(&m.device_name, m.physical_index, next) {
                if let Ok(mut g) = cache.lock() {
                    g.insert(m.key, applied);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ddcci_brightness_percent_accurately() {
        assert_eq!(to_percent(0, 0, 100), 0);
        assert_eq!(to_percent(50, 0, 100), 50);
        assert_eq!(to_percent(100, 0, 100), 100);
        assert_eq!(to_percent(60, 20, 100), 50);
        assert_eq!(to_percent(10, 10, 10), 0);

        assert_eq!(from_percent(0, 20, 100), 20);
        assert_eq!(from_percent(50, 20, 100), 60);
        assert_eq!(from_percent(100, 20, 100), 100);
        assert_eq!(from_percent(150, 0, 100), 100);
    }
}
