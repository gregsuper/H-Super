use super::{device_interface_paths, split_multi_wide, to_wide};
use std::ptr::null_mut;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW,
    FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Power::{
    CallNtPowerInformation, GetSystemPowerStatus, ProcessorInformation, SetThreadExecutionState,
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, PROCESSOR_POWER_INFORMATION,
    SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::IO::DeviceIoControl;
// ---- Power & Execution State ----

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemBatteryStatus {
    pub plugged_in: bool,
    pub charging: bool,
    pub percent: Option<u8>,
    pub seconds_left: Option<u32>,
}

fn parse_battery_status_fields(
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    battery_life_time: u32,
) -> SystemBatteryStatus {
    let plugged_in = ac_line_status != 0;
    let charging = battery_flag != 255 && (battery_flag & 8) != 0;
    let percent = if battery_life_percent <= 100 {
        Some(battery_life_percent)
    } else {
        None
    };
    let seconds_left = if battery_life_time > 0 && battery_life_time != u32::MAX {
        Some(battery_life_time)
    } else {
        None
    };
    SystemBatteryStatus {
        plugged_in,
        charging,
        percent,
        seconds_left,
    }
}

pub fn system_power_status() -> SystemBatteryStatus {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return SystemBatteryStatus {
            plugged_in: true,
            charging: false,
            percent: None,
            seconds_left: None,
        };
    }
    parse_battery_status_fields(
        status.ACLineStatus,
        status.BatteryFlag,
        status.BatteryLifePercent,
        status.BatteryLifeTime,
    )
}

pub fn set_keep_awake_state(active: bool, keep_screen_on: bool) {
    let flags = if active {
        if keep_screen_on {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
        } else {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        }
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        let _ = SetThreadExecutionState(flags);
    }
}

// ---- Battery Health IOCTLs ----

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryHealth {
    pub designed_mwh: u32,
    pub full_mwh: u32,
    pub cycles: Option<u32>,
    pub health_percent: u32,
}

#[repr(C)]
struct BatteryQueryInfo {
    tag: u32,
    level: i32,
    at_rate: i32,
}

#[repr(C)]
#[derive(Default)]
struct BatteryInformation {
    capabilities: u32,
    technology: u8,
    r1: u8,
    r2: u8,
    r3: u8,
    chemistry: u32,
    designed_capacity: u32,
    full_charged_capacity: u32,
    default_alert1: u32,
    default_alert2: u32,
    critical_bias: u32,
    cycle_count: u32,
}

const GUID_DEVICE_BATTERY: GUID = GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a);
const IOCTL_BATTERY_QUERY_TAG: u32 = 0x294040;
const IOCTL_BATTERY_QUERY_INFORMATION: u32 = 0x294044;

fn compute_battery_health(
    designed_capacity: u32,
    full_charged_capacity: u32,
    cycle_count: u32,
) -> Option<BatteryHealth> {
    if designed_capacity == 0
        || designed_capacity == u32::MAX
        || full_charged_capacity == 0
        || full_charged_capacity == u32::MAX
    {
        return None;
    }
    let pct = ((full_charged_capacity as f64 / designed_capacity as f64) * 100.0).round() as u32;
    let cycles = if cycle_count == 0 || cycle_count == u32::MAX {
        None
    } else {
        Some(cycle_count)
    };
    Some(BatteryHealth {
        designed_mwh: designed_capacity,
        full_mwh: full_charged_capacity,
        cycles,
        health_percent: pct,
    })
}

pub fn read_battery_health() -> Option<BatteryHealth> {
    let paths = device_interface_paths(&GUID_DEVICE_BATTERY);
    for path in paths {
        let wpath = to_wide(&path);
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wpath.as_ptr()),
                0x80000000, // GENERIC_READ
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .ok()?;
        if handle == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut wait: u32 = 0;
        let mut tag: u32 = 0;
        let mut returned: u32 = 0;
        let tag_ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_BATTERY_QUERY_TAG,
                Some(&mut wait as *mut u32 as *const _),
                4,
                Some(&mut tag as *mut u32 as *mut _),
                4,
                Some(&mut returned),
                None,
            )
            .is_ok()
        };
        if !tag_ok || tag == 0 {
            unsafe {
                let _ = CloseHandle(handle);
            }
            continue;
        }
        let query = BatteryQueryInfo {
            tag,
            level: 0,
            at_rate: 0,
        };
        let mut info = BatteryInformation::default();
        let info_ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_BATTERY_QUERY_INFORMATION,
                Some(&query as *const _ as *const _),
                std::mem::size_of::<BatteryQueryInfo>() as u32,
                Some(&mut info as *mut _ as *mut _),
                std::mem::size_of::<BatteryInformation>() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
        };
        unsafe {
            let _ = CloseHandle(handle);
        }
        if info_ok {
            if let Some(health) = compute_battery_health(
                info.designed_capacity,
                info.full_charged_capacity,
                info.cycle_count,
            ) {
                return Some(health);
            }
        }
    }
    None
}

pub fn read_cpu_load_percent() -> Option<u8> {
    use std::sync::Mutex;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;

    static PREV: Mutex<Option<(u64, u64, u64)>> = Mutex::new(None);
    static LAST_PCT: Mutex<Option<u8>> = Mutex::new(None);

    let ft_to_u64 = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
        return *LAST_PCT.lock().unwrap();
    }
    let cur = (ft_to_u64(idle), ft_to_u64(kernel), ft_to_u64(user));
    let mut prev = PREV.lock().unwrap();
    if let Some((pi, pk, pu)) = *prev {
        let di = cur.0.saturating_sub(pi);
        let dk = cur.1.saturating_sub(pk);
        let du = cur.2.saturating_sub(pu);
        let total = dk.saturating_add(du);
        if total > 0 {
            let busy = total.saturating_sub(di);
            let pct = ((busy as f64 / total as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8;
            *prev = Some(cur);
            let mut last = LAST_PCT.lock().unwrap();
            *last = Some(pct);
            return Some(pct);
        }
    } else {
        *prev = Some(cur);
    }
    *LAST_PCT.lock().unwrap()
}

/// Reads average logical-CPU operating frequency in GHz via `CallNtPowerInformation`.
pub fn read_cpu_clock_ghz() -> Option<f32> {
    let n = std::thread::available_parallelism()
        .map(|v| v.get())
        .unwrap_or(16)
        .clamp(1, 256);
    let mut infos = vec![PROCESSOR_POWER_INFORMATION::default(); n];
    let bytes = (infos.len() * std::mem::size_of::<PROCESSOR_POWER_INFORMATION>()) as u32;
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(infos.as_mut_ptr().cast()),
            bytes,
        )
    };
    if status.is_err() {
        return None;
    }
    let mut sum = 0u64;
    let mut cnt = 0u64;
    for info in &infos {
        if info.CurrentMhz > 0 {
            sum += u64::from(info.CurrentMhz);
            cnt += 1;
        }
    }
    if cnt == 0 {
        return None;
    }
    Some((sum as f64 / cnt as f64 / 1000.0) as f32)
}

pub fn total_ram_gb() -> Option<u32> {
    let mut kb: u64 = 0;
    if unsafe {
        windows::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory(&mut kb)
    }
    .is_ok()
        && kb > 0
    {
        let gb = (kb as f64 / (1024.0 * 1024.0)).round() as u32;
        return Some(gb.max(1));
    }
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_err() || mem.ullTotalPhys == 0 {
        return None;
    }
    let gb = (mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u32;
    Some(gb.max(1))
}

/// Returns `(used_percent, used_gb, total_gb)` from `GlobalMemoryStatusEx`.
pub fn memory_usage() -> Option<(u8, f32, f32)> {
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_err() || mem.ullTotalPhys == 0 {
        return None;
    }
    let total_gb = (mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
    let used_bytes = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys);
    let used_gb = (used_bytes as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
    let pct = mem.dwMemoryLoad.min(100) as u8;
    Some((pct, used_gb, total_gb))
}

pub fn total_fixed_storage_text() -> Option<String> {
    let mut buf = [0u16; 512];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) };
    if len == 0 {
        return None;
    }
    let drives = split_multi_wide(&buf[..len as usize]);
    let mut total_bytes: u64 = 0;
    for drv in drives {
        let wdrv = to_wide(&drv);
        // DRIVE_FIXED = 3
        if unsafe { GetDriveTypeW(PCWSTR(wdrv.as_ptr())) } != 3 {
            continue;
        }
        let mut total_number_of_bytes = 0u64;
        if unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wdrv.as_ptr()),
                None,
                Some(&mut total_number_of_bytes),
                None,
            )
        }
        .is_ok()
        {
            total_bytes = total_bytes.saturating_add(total_number_of_bytes);
        }
    }
    format_storage_bytes(total_bytes)
}

fn format_storage_bytes(total_bytes: u64) -> Option<String> {
    if total_bytes == 0 {
        return None;
    }
    let gb = total_bytes as f64 / 1_000_000_000.0;
    if gb >= 900.0 {
        let tb = (gb / 1000.0 * 10.0).round() / 10.0;
        if (tb.fract()).abs() < 0.05 {
            Some(format!("{} TB", tb as u32))
        } else {
            Some(format!("{tb:.1} TB"))
        }
    } else {
        Some(format!("{} GB", gb.round() as u32))
    }
}

// ---- Windows Power Overlay (PowrProf) ----

const GUID_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const GUID_BALANCED_PLAN: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const GUID_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

pub fn get_power_overlay_mode() -> Option<&'static str> {
    type FnGetOverlay = unsafe extern "system" fn(*mut GUID) -> u32;
    let wlib = to_wide("powrprof.dll");
    let hmod = unsafe { LoadLibraryExW(PCWSTR(wlib.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .ok()?;
    let ptr = unsafe { GetProcAddress(hmod, windows::core::s!("PowerGetEffectiveOverlayScheme")) }?;
    let func: FnGetOverlay = unsafe { std::mem::transmute(ptr) };
    let mut guid = GUID::zeroed();
    if unsafe { func(&mut guid) } != 0 {
        return None;
    }
    if guid == GUID_EFFICIENCY {
        Some("Efficiency")
    } else if guid == GUID::zeroed() || guid == GUID_BALANCED_PLAN {
        Some("Balanced")
    } else if guid == GUID_PERFORMANCE {
        Some("Performance")
    } else {
        None
    }
}

pub fn set_power_overlay_mode(mode: &str) -> Result<(), String> {
    use windows::Win32::System::Power::PowerSetActiveScheme;
    type FnSetOverlay = unsafe extern "system" fn(*const GUID) -> u32;
    let wlib = to_wide("powrprof.dll");
    let hmod = unsafe { LoadLibraryExW(PCWSTR(wlib.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|e| format!("powrprof.dll load failed: {e}"))?;
    let ptr = unsafe { GetProcAddress(hmod, windows::core::s!("PowerSetActiveOverlayScheme")) }
        .ok_or_else(|| "PowerSetActiveOverlayScheme not found".to_string())?;
    let func: FnSetOverlay = unsafe { std::mem::transmute(ptr) };
    // Windows 11 power overlays (Efficiency / Balanced / Performance) only take effect when
    // the base power plan is the standard Balanced plan; OEM plans like "HONOR Performance"
    // cause PowerSetActiveOverlayScheme to be ignored. Switch base plan to Balanced first.
    let _ = unsafe { PowerSetActiveScheme(None, Some(&GUID_BALANCED_PLAN)) };
    let guid = match mode.to_ascii_lowercase().as_str() {
        "efficiency" => GUID_EFFICIENCY,
        "performance" => GUID_PERFORMANCE,
        _ => GUID::zeroed(),
    };
    let rc = unsafe { func(&guid) };
    if rc != 0 {
        return Err(format!("PowerSetActiveOverlayScheme failed (code {rc})"));
    }
    Ok(())
}

pub type PowerState = SystemBatteryStatus;

pub fn get_power_state() -> PowerState {
    system_power_status()
}

pub fn set_execution_state(active: bool, keep_screen: bool) {
    set_keep_awake_state(active, keep_screen);
}

/// Reads Windows lid-close action for (AC, DC): true means "Do nothing" (keep running).
pub fn get_lid_keep_running() -> (bool, bool) {
    use windows::Win32::System::Power::{
        PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    };
    // SUB_BUTTONS = 4f971e89-eebd-4455-a8de-9e59040e7347
    // LIDACTION   = 5ca83367-6e45-459f-a27b-476b1d01c936
    let sub_buttons = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
    let lid_action = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);
    unsafe {
        let mut scheme_ptr: *mut GUID = null_mut();
        if PowerGetActiveScheme(None, &mut scheme_ptr).is_err() || scheme_ptr.is_null() {
            return (false, false);
        }
        let mut ac = 1u32;
        let mut dc = 1u32;
        let _ = PowerReadACValueIndex(
            None,
            Some(scheme_ptr),
            Some(&sub_buttons),
            Some(&lid_action),
            &mut ac,
        );
        let _ = PowerReadDCValueIndex(
            None,
            Some(scheme_ptr),
            Some(&sub_buttons),
            Some(&lid_action),
            &mut dc,
        );
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
            scheme_ptr as *mut _,
        ));
        (ac == 0, dc == 0)
    }
}

/// Sets Windows lid-close action: keep_running=true -> Do nothing (0), false -> Sleep (1).
pub fn set_lid_keep_running(on_battery: bool, keep_running: bool) -> Result<(), String> {
    use windows::Win32::System::Power::{
        PowerGetActiveScheme, PowerSetActiveScheme, PowerWriteACValueIndex, PowerWriteDCValueIndex,
    };
    let sub_buttons = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
    let lid_action = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);
    let val = if keep_running { 0u32 } else { 1u32 };
    unsafe {
        let mut scheme_ptr: *mut GUID = null_mut();
        if PowerGetActiveScheme(None, &mut scheme_ptr).is_err() || scheme_ptr.is_null() {
            return Err("Could not read active power scheme".into());
        }
        let err: u32 = if on_battery {
            PowerWriteDCValueIndex(None, scheme_ptr, Some(&sub_buttons), Some(&lid_action), val)
        } else {
            PowerWriteACValueIndex(None, scheme_ptr, Some(&sub_buttons), Some(&lid_action), val).0
        };
        let _ = PowerSetActiveScheme(None, Some(scheme_ptr));
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
            scheme_ptr as *mut _,
        ));
        if err != 0 {
            return Err(format!("PowerWrite lid action failed: {err}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_system_power_status_and_battery_health_cleanly() {
        let on_ac = parse_battery_status_fields(1, 8, 85, u32::MAX);
        assert!(on_ac.plugged_in);
        assert!(on_ac.charging);
        assert_eq!(on_ac.percent, Some(85));
        assert_eq!(on_ac.seconds_left, None);

        let unknown = parse_battery_status_fields(0, 255, 255, 0);
        assert!(!unknown.plugged_in);
        assert!(!unknown.charging);
        assert_eq!(unknown.percent, None);
        assert_eq!(unknown.seconds_left, None);

        assert!(compute_battery_health(0, 50_000, 10).is_none());
        assert!(compute_battery_health(60_000, u32::MAX, 10).is_none());
        let h = compute_battery_health(60_000, 54_000, 42).unwrap();
        assert_eq!(h.health_percent, 90);
        assert_eq!(h.cycles, Some(42));
        assert_eq!(
            compute_battery_health(60_000, 60_000, 0).unwrap().cycles,
            None
        );
    }

    #[test]
    fn formats_fixed_storage_capacities_in_gb_and_tb() {
        assert_eq!(format_storage_bytes(0), None);
        assert_eq!(
            format_storage_bytes(512_000_000_000).as_deref(),
            Some("512 GB")
        );
        assert_eq!(
            format_storage_bytes(1_000_000_000_000).as_deref(),
            Some("1 TB")
        );
        assert_eq!(
            format_storage_bytes(1_500_000_000_000).as_deref(),
            Some("1.5 TB")
        );
    }
}
