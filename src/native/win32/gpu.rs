use super::to_wide;
use std::ptr::null_mut;
use windows::core::{GUID, PCWSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW};

type NvmlInit = unsafe extern "C" fn() -> i32;
type NvmlShutdown = unsafe extern "C" fn() -> i32;
type NvmlGetHandle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
type NvmlGetTemp = unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32;
type NvmlGetPower = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32) -> i32;
type NvmlGetClock = unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32;
type NvmlGetUtil = unsafe extern "C" fn(*mut std::ffi::c_void, *mut NvmlUtilization) -> i32;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NvidiaGpuTelemetry {
    pub temp_c: Option<u32>,
    pub power_w: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub util_pct: Option<u8>,
}

#[derive(Clone, Copy)]
struct NvmlFns {
    init: NvmlInit,
    shutdown: Option<NvmlShutdown>,
    get_handle: NvmlGetHandle,
    get_temp: NvmlGetTemp,
    get_power: Option<NvmlGetPower>,
    get_clock: Option<NvmlGetClock>,
    get_util: Option<NvmlGetUtil>,
}

struct NvmlSession {
    fns: Option<NvmlFns>,
    loaded: bool,
    dev_ptr: usize,
    initialized: bool,
}

static NVML_STATE: std::sync::Mutex<NvmlSession> = std::sync::Mutex::new(NvmlSession {
    fns: None,
    loaded: false,
    dev_ptr: 0,
    initialized: false,
});
static NVML_SUSPENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Cleanly shuts down NVML and blocks further queries while the discrete GPU is unplugged
/// or mid-transition, preventing `nvml.dll` 0xC0000005 crashes on stale device handles.
pub fn suspend_nvml() {
    NVML_SUSPENDED.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut st) = NVML_STATE.lock() {
        if st.initialized {
            if let Some(shutdown) = st.fns.as_ref().and_then(|f| f.shutdown) {
                unsafe {
                    let _ = shutdown();
                }
            }
            st.initialized = false;
            st.dev_ptr = 0;
        }
    }
}

/// Re-enables NVML queries after the discrete GPU has been plugged back in.
pub fn resume_nvml() {
    if let Ok(mut st) = NVML_STATE.lock() {
        st.dev_ptr = 0;
        st.initialized = false;
    }
    NVML_SUSPENDED.store(false, std::sync::atomic::Ordering::SeqCst);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DgpuPowerState {
    NotPresent,
    Active,
    Sleeping,
    Unknown,
}

impl DgpuPowerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotPresent => "not_present",
            Self::Active => "active",
            Self::Sleeping => "sleeping",
            Self::Unknown => "unknown",
        }
    }
}

/// Parses a `CM_POWER_DATA` buffer (size >= 56 bytes) from `DEVPKEY_Device_PowerData`
/// without waking the GPU from `D3cold`.
pub fn parse_cm_power_data(buf: &[u8]) -> DgpuPowerState {
    if buf.len() < 56 {
        return DgpuPowerState::Unknown;
    }
    let pd_size = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if pd_size < 8 {
        return DgpuPowerState::Unknown;
    }
    // DEVICE_POWER_STATE: 0=Unspecified, 1=D0 (Active), 2=D1, 3=D2, 4=D3 (Sleep/D3cold)
    let state = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    match state {
        1 => DgpuPowerState::Active,
        2..=4 => DgpuPowerState::Sleeping,
        _ => DgpuPowerState::Unknown,
    }
}

/// Passively reads the discrete NVIDIA GPU power state (`D0` vs `D3cold`) via
/// SetupAPI / CfgMgr32 without calling NVML, NVAPI, or WMI, so a sleeping dGPU
/// is never woken up.
pub fn read_dgpu_power_state() -> DgpuPowerState {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_Status, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
        SetupDiGetClassDevsW, SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW,
        CM_DEVNODE_STATUS_FLAGS, CM_PROB, CR_SUCCESS, DIGCF_PRESENT, DN_HAS_PROBLEM, DN_STARTED,
        SPDRP_DEVICE_POWER_DATA, SPDRP_HARDWAREID, SP_DEVINFO_DATA,
    };
    use windows::Win32::Devices::Properties::{DEVPROPKEY, DEVPROPTYPE};

    let display_guid = GUID::from_u128(0x4d36e968_e325_11ce_bfc1_08002be10318);
    let power_data_key = DEVPROPKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 32, // DEVPKEY_Device_PowerData
    };

    unsafe {
        let Ok(h_dev_info) =
            SetupDiGetClassDevsW(Some(&display_guid), PCWSTR::null(), None, DIGCF_PRESENT)
        else {
            return DgpuPowerState::Unknown;
        };
        if h_dev_info.is_invalid() {
            return DgpuPowerState::Unknown;
        }

        let mut result = DgpuPowerState::NotPresent;
        let mut idx = 0u32;
        loop {
            let mut dev_data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(h_dev_info, idx, &mut dev_data).is_err() {
                break;
            }
            idx += 1;

            let mut hw_buf = vec![0u8; 1024];
            let mut hw_req = 0u32;
            if SetupDiGetDeviceRegistryPropertyW(
                h_dev_info,
                &dev_data,
                SPDRP_HARDWAREID,
                None,
                Some(&mut hw_buf),
                Some(&mut hw_req),
            )
            .is_err()
            {
                continue;
            }
            let u16_len = (hw_req as usize / 2).min(hw_buf.len() / 2);
            let words: Vec<u16> = hw_buf[..u16_len * 2]
                .as_chunks::<2>().0.iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let hw_id = String::from_utf16_lossy(&words).to_ascii_uppercase();
            if !hw_id.contains("VEN_10DE") {
                continue;
            }

            let mut status = CM_DEVNODE_STATUS_FLAGS(0);
            let mut problem = CM_PROB(0);
            if CM_Get_DevNode_Status(&mut status, &mut problem, dev_data.DevInst, 0) == CR_SUCCESS
                && ((status & DN_HAS_PROBLEM).0 != 0 || (status & DN_STARTED).0 == 0) {
                    continue;
                }

            let mut pwr_buf = [0u8; 128];
            let mut pwr_req = 0u32;
            let mut prop_type = DEVPROPTYPE(0);
            if SetupDiGetDevicePropertyW(
                h_dev_info,
                &dev_data,
                &power_data_key,
                &mut prop_type,
                Some(&mut pwr_buf),
                Some(&mut pwr_req),
                0,
            )
            .is_ok()
                && pwr_req >= 56
            {
                result = parse_cm_power_data(&pwr_buf[..pwr_req as usize]);
                break;
            }

            let mut reg_req = 0u32;
            if SetupDiGetDeviceRegistryPropertyW(
                h_dev_info,
                &dev_data,
                SPDRP_DEVICE_POWER_DATA,
                None,
                Some(&mut pwr_buf),
                Some(&mut reg_req),
            )
            .is_ok()
                && reg_req >= 56
            {
                result = parse_cm_power_data(&pwr_buf[..reg_req as usize]);
                break;
            }

            result = DgpuPowerState::Unknown;
            break;
        }

        let _ = SetupDiDestroyDeviceInfoList(h_dev_info);
        result
    }
}

pub fn read_nvidia_gpu_temp() -> Option<i32> {
    if NVML_SUSPENDED.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    // Never wake a sleeping NVIDIA dGPU (D3cold) just to poll telemetry.
    if matches!(
        read_dgpu_power_state(),
        DgpuPowerState::Sleeping | DgpuPowerState::NotPresent
    ) {
        // Clear cached NVML handles passively when asleep without calling nvmlShutdown (which could wake dGPU).
        if let Ok(mut st) = NVML_STATE.lock() {
            st.initialized = false;
            st.dev_ptr = 0;
        }
        return None;
    }
    let mut st = NVML_STATE.lock().ok()?;
    if NVML_SUSPENDED.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    if !st.loaded {
        st.loaded = true;
        st.fns = unsafe {
            let wname = to_wide("nvml.dll");
            let hmod = LoadLibraryExW(PCWSTR(wname.as_ptr()), None, Default::default()).ok()?;
            let init_ptr = GetProcAddress(hmod, windows::core::s!("nvmlInit_v2"))?;
            let get_handle_ptr =
                GetProcAddress(hmod, windows::core::s!("nvmlDeviceGetHandleByIndex_v2"))?;
            let get_temp_ptr =
                GetProcAddress(hmod, windows::core::s!("nvmlDeviceGetTemperature"))?;
            let get_power_ptr =
                GetProcAddress(hmod, windows::core::s!("nvmlDeviceGetPowerUsage"));
            let get_clock_ptr =
                GetProcAddress(hmod, windows::core::s!("nvmlDeviceGetClockInfo"));
            let get_util_ptr =
                GetProcAddress(hmod, windows::core::s!("nvmlDeviceGetUtilizationRates"));
            let shutdown_ptr = GetProcAddress(hmod, windows::core::s!("nvmlShutdown"));
            Some(NvmlFns {
                init: std::mem::transmute::<unsafe extern "system" fn() -> isize, NvmlInit>(init_ptr),
                shutdown: shutdown_ptr.map(|p| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, NvmlShutdown>(p)
                }),
                get_handle: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    NvmlGetHandle,
                >(get_handle_ptr),
                get_temp: std::mem::transmute::<unsafe extern "system" fn() -> isize, NvmlGetTemp>(
                    get_temp_ptr,
                ),
                get_power: get_power_ptr.map(|p| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, NvmlGetPower>(p)
                }),
                get_clock: get_clock_ptr.map(|p| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, NvmlGetClock>(p)
                }),
                get_util: get_util_ptr.map(|p| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, NvmlGetUtil>(p)
                }),
            })
        };
    }

    let fns = st.fns?;
    if !st.initialized || st.dev_ptr == 0 {
        if unsafe { (fns.init)() } != 0 {
            return None;
        }
        let mut dev = null_mut();
        if unsafe { (fns.get_handle)(0, &mut dev) } != 0 || dev.is_null() {
            if let Some(shutdown) = fns.shutdown {
                unsafe {
                    let _ = shutdown();
                }
            }
            return None;
        }
        st.initialized = true;
        st.dev_ptr = dev as usize;
    }

    let mut temp = 0u32;
    let mut rc = unsafe { (fns.get_temp)(st.dev_ptr as *mut _, 0, &mut temp) };
    if rc != 0 || temp == 0 || temp >= 150 {
        // Handle likely went stale across D3cold sleep; tear down and re-init immediately so the wake sample isn't dropped.
        if let Some(shutdown) = fns.shutdown {
            unsafe {
                let _ = shutdown();
            }
        }
        st.initialized = false;
        st.dev_ptr = 0;
        if unsafe { (fns.init)() } == 0 {
            let mut dev = null_mut();
            if unsafe { (fns.get_handle)(0, &mut dev) } == 0 && !dev.is_null() {
                st.initialized = true;
                st.dev_ptr = dev as usize;
                temp = 0;
                rc = unsafe { (fns.get_temp)(dev, 0, &mut temp) };
            }
        }
    }
    if rc == 0 && temp > 0 && temp < 150 {
        Some(temp as i32)
    } else {
        if let Some(shutdown) = fns.shutdown {
            unsafe {
                let _ = shutdown();
            }
        }
        st.initialized = false;
        st.dev_ptr = 0;
        None
    }
}

pub fn read_nvidia_gpu_telemetry() -> NvidiaGpuTelemetry {
    let temp_c = read_nvidia_gpu_temp().map(|t| t.max(0) as u32);
    if temp_c.is_none() || NVML_SUSPENDED.load(std::sync::atomic::Ordering::SeqCst) {
        return NvidiaGpuTelemetry::default();
    }
    let Ok(st) = NVML_STATE.lock() else {
        return NvidiaGpuTelemetry {
            temp_c,
            ..Default::default()
        };
    };
    let (Some(fns), true) = (st.fns, st.initialized && st.dev_ptr != 0) else {
        return NvidiaGpuTelemetry {
            temp_c,
            ..Default::default()
        };
    };
    let dev = st.dev_ptr as *mut std::ffi::c_void;
    let power_w = fns.get_power.and_then(|f| {
        let mut mw = 0u32;
        let rc = unsafe { f(dev, &mut mw) };
        if rc == 0 && mw <= 300_000 {
            Some((mw as f32) / 1000.0)
        } else {
            None
        }
    });
    let clock_mhz = fns.get_clock.and_then(|f| {
        let mut mhz = 0u32;
        // 0 = NVML_CLOCK_GRAPHICS
        let rc = unsafe { f(dev, 0, &mut mhz) };
        if rc == 0 && mhz > 0 && mhz < 5000 {
            Some(mhz)
        } else {
            None
        }
    });
    let util_pct = fns.get_util.and_then(|f| {
        let mut u = NvmlUtilization::default();
        let rc = unsafe { f(dev, &mut u) };
        if rc == 0 && u.gpu <= 100 {
            Some(u.gpu as u8)
        } else {
            None
        }
    });
    NvidiaGpuTelemetry {
        temp_c,
        power_w,
        clock_mhz,
        util_pct,
    }
}

pub fn reset_gpu_driver() -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_B, VK_LCONTROL, VK_LSHIFT, VK_LWIN,
    };

    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let inputs = [
        key(VK_LWIN, false),
        key(VK_LCONTROL, false),
        key(VK_LSHIFT, false),
        key(VK_B, false),
        key(VK_B, true),
        key(VK_LSHIFT, true),
        key(VK_LCONTROL, true),
        key(VK_LWIN, true),
    ];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err("Failed to send Win+Ctrl+Shift+B".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cm_power_data_for_d0_and_d3cold() {
        let mut buf = [0u8; 56];
        buf[0..4].copy_from_slice(&56u32.to_le_bytes());

        // D0 = Active
        buf[4..8].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse_cm_power_data(&buf), DgpuPowerState::Active);

        // D3 = Sleeping (D3cold)
        buf[4..8].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(parse_cm_power_data(&buf), DgpuPowerState::Sleeping);

        // Unspecified (0) or truncated buffer -> Unknown
        buf[4..8].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(parse_cm_power_data(&buf), DgpuPowerState::Unknown);
        assert_eq!(parse_cm_power_data(&buf[..16]), DgpuPowerState::Unknown);
    }
}
