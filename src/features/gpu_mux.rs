use crate::hardware::bios;
use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;
use serde::Serialize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

const MN_DEVICE_PATH: &str = r"\\.\MNDevice";
const IOCTL_MN_GPU: u32 = 0x8000_2000;

static MUX_LOCK: Mutex<()> = Mutex::new(());

pub const BIOS_DISCRETE: u8 = 0x01;
pub const BIOS_HYBRID: u8 = 0x03;

pub const GPU_OP_UNPLUG: u8 = 0x00; // iGPU-only (hot-unplug dGPU)
pub const GPU_OP_PLUGIN: u8 = 0x01; // Hybrid (hot-plug dGPU)

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuMuxStatus {
    pub supported: bool,
    pub bios_setup: Option<u8>,
    pub runtime_state: Option<u8>,
    pub chosen_mode: String,
    pub effective_mode: String,
}

impl GpuMuxStatus {
    pub fn is_dgpu_active(&self) -> bool {
        self.runtime_state != Some(0)
    }
}

fn is_dgpu_confirmed_active_from(
    runtime_state: Option<u8>,
    power_state: win32::DgpuPowerState,
) -> bool {
    if runtime_state == Some(0) || power_state == win32::DgpuPowerState::NotPresent {
        return false;
    }
    runtime_state == Some(1)
        || matches!(
            power_state,
            win32::DgpuPowerState::Active | win32::DgpuPowerState::Sleeping
        )
}

/// Confirms the discrete NVIDIA GPU is active (not unplugged in Integrated mode and
/// confirmed present/active by either BIOS `06 2A` or Windows PnP — never confirming when
/// both sources are unknown).
pub fn is_dgpu_confirmed_active() -> bool {
    is_dgpu_confirmed_active_from(read_status().runtime_state, win32::read_dgpu_power_state())
}

fn mn_ioctl(cmd: [u8; 4]) -> Result<[u8; 4], String> {
    let wpath: Vec<u16> = MN_DEVICE_PATH.encode_utf16().chain(Some(0)).collect();
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wpath.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .map_err(|e| format!("MNDevice open failed: {e}"))?;

    if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
        return Err("MNDevice invalid handle".into());
    }

    let in_buf: [u8; 8] = [0x01, 0x00, 0x00, 0x00, cmd[0], cmd[1], cmd[2], cmd[3]];
    let mut out_buf: [u8; 4] = [0u8; 4];
    let mut returned: u32 = 0;

    let res = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_MN_GPU,
            Some(in_buf.as_ptr() as *const _),
            in_buf.len() as u32,
            Some(out_buf.as_mut_ptr() as *mut _),
            out_buf.len() as u32,
            Some(&mut returned),
            None,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    res.map_err(|e| format!("MNDevice IOCTL failed: {e}"))?;
    if out_buf[0] != 0 {
        return Err(format!("MNDevice returned status {}", out_buf[0]));
    }
    Ok(out_buf)
}

fn send_gpu_cmd(cmd: [u8; 4]) -> Result<u8, String> {
    if let Ok(out) = mn_ioctl(cmd) {
        return Ok(out[1]);
    }
    // Fallback to HONOR BIOS WMI command interface
    let reply =
        bios::run(bios::command(cmd[0], cmd[1], &[cmd[2], cmd[3]])).map_err(|e| e.to_string())?;
    bios::byte(&reply, 1).ok_or_else(|| "Empty BIOS GPU reply".into())
}

pub fn read_bios_setup() -> Option<u8> {
    send_gpu_cmd([0x06, 0x2B, 0x00, 0x00])
        .ok()
        .filter(|&v| v == BIOS_DISCRETE || v == BIOS_HYBRID)
}

pub fn read_runtime_state() -> Option<u8> {
    send_gpu_cmd([0x06, 0x2A, 0x00, 0x00]).ok()
}

pub fn is_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        if !win32::is_elevated() {
            // Check cached probe result if previously verified elevated
            return registry::read_hkcu_flag(H_SUPER_KEY, "Gpu.MuxSupported").unwrap_or(false);
        }
        let ok = read_bios_setup().is_some();
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Gpu.MuxSupported", Some(ok));
        ok
    })
}

pub fn saved_mode() -> String {
    registry::read_hkcu_string(H_SUPER_KEY, "Gpu.Mode")
        .filter(|m| matches!(m.as_str(), "Hybrid" | "Smart" | "Integrated" | "Discrete"))
        .unwrap_or_else(|| "Hybrid".to_string())
}

type HwIdsCache = Option<(Option<u8>, Option<u8>, Instant)>;
static CACHED_HW: Mutex<HwIdsCache> = Mutex::new(None);

fn invalidate_hw_cache() {
    if let Ok(mut g) = CACHED_HW.lock() {
        *g = None;
    }
}

pub fn read_status() -> GpuMuxStatus {
    if !is_supported() {
        return GpuMuxStatus {
            supported: false,
            bios_setup: None,
            runtime_state: None,
            chosen_mode: "Hybrid".into(),
            effective_mode: "Hybrid".into(),
        };
    }

    let (bios_setup, runtime_state) = if win32::is_elevated() {
        let cached = CACHED_HW
            .lock()
            .ok()
            .and_then(|g| g.filter(|(_, _, at)| at.elapsed() < Duration::from_secs(10)));
        if let Some((b, r, _)) = cached {
            (b, r)
        } else {
            let b = read_bios_setup();
            let r = read_runtime_state();
            if let Ok(mut g) = CACHED_HW.lock() {
                *g = Some((b, r, Instant::now()));
            }
            (b, r)
        }
    } else {
        (None, None)
    };
    if runtime_state == Some(0) {
        win32::suspend_nvml();
    }
    let chosen = saved_mode();
    let effective = resolve_effective_mode(bios_setup, runtime_state, &chosen);

    GpuMuxStatus {
        supported: true,
        bios_setup,
        runtime_state,
        chosen_mode: chosen,
        effective_mode: effective,
    }
}

fn wait_for_runtime_state(expected: u8, max_wait_ms: u64) -> Option<u8> {
    let steps = (max_wait_ms / 250).max(1);
    let mut last = None;
    for _ in 0..steps {
        std::thread::sleep(Duration::from_millis(250));
        last = read_runtime_state();
        if last == Some(expected) {
            return last;
        }
    }
    last
}

fn resolve_effective_mode(
    bios_setup: Option<u8>,
    runtime_state: Option<u8>,
    chosen: &str,
) -> String {
    match (bios_setup, runtime_state, chosen) {
        (Some(BIOS_DISCRETE), _, _) => "Discrete".to_string(),
        (_, _, "Smart") => "Smart".to_string(),
        (Some(BIOS_HYBRID), Some(0), _) => "Integrated".to_string(),
        (Some(BIOS_HYBRID), Some(_), _) => "Hybrid".to_string(),
        _ => chosen.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeAction {
    AlreadyConfirmed(u8),
    SwitchAndConfirm { op: u8, expected: u8 },
}

fn decide_runtime_action(expected: u8, current_rt: Option<u8>) -> RuntimeAction {
    if current_rt == Some(expected) {
        RuntimeAction::AlreadyConfirmed(expected)
    } else {
        let op = if expected == 1 {
            GPU_OP_PLUGIN
        } else {
            GPU_OP_UNPLUG
        };
        RuntimeAction::SwitchAndConfirm { op, expected }
    }
}

fn require_bios_setup(bios_setup: Option<u8>) -> Result<u8, String> {
    bios_setup.ok_or_else(|| crate::i18n::t("Could not confirm current GPU MUX state."))
}

fn should_resume_nvml_after_failure(actual: Option<u8>) -> bool {
    actual != Some(0)
}

fn validate_unplug_check(check_result: Result<bool, String>) -> Result<(), String> {
    match check_result {
        Ok(false) => Ok(()),
        Ok(true) => Err(crate::i18n::t(
            "Disconnect or move the display currently driven by the NVIDIA GPU before disabling it.",
        )),
        Err(_) => Err(crate::i18n::t(
            "Could not verify active displays before disabling the NVIDIA GPU.",
        )),
    }
}

fn ensure_confirmed_runtime(expected: u8, actual: Option<u8>) -> Result<u8, String> {
    if actual == Some(expected) {
        Ok(expected)
    } else {
        Err(crate::i18n::t(
            "The GPU switch did not confirm within the timeout.",
        ))
    }
}

fn ensure_safe_to_unplug() -> Result<(), String> {
    validate_unplug_check(win32::has_active_nvidia_display())
}

#[allow(clippy::too_many_arguments)]
fn run_runtime_switch_with<FSusp, FSend, FWait, FRead, FResume, FCache>(
    op: u8,
    expected: u8,
    mut suspend_nvml: FSusp,
    mut send_cmd: FSend,
    mut wait_state: FWait,
    mut read_state: FRead,
    mut resume_nvml: FResume,
    mut on_cache: FCache,
) -> Result<u8, String>
where
    FSusp: FnMut(),
    FSend: FnMut(u8) -> Result<(), String>,
    FWait: FnMut(u8) -> Option<u8>,
    FRead: FnMut() -> Option<u8>,
    FResume: FnMut(),
    FCache: FnMut(Option<u8>),
{
    suspend_nvml();
    if let Err(err) = send_cmd(op) {
        on_cache(None);
        let actual = read_state();
        if should_resume_nvml_after_failure(actual) {
            resume_nvml();
        }
        return Err(err);
    }
    let actual = wait_state(expected);
    match ensure_confirmed_runtime(expected, actual) {
        Ok(confirmed) => {
            on_cache(Some(confirmed));
            if confirmed == 1 {
                resume_nvml();
            }
            Ok(confirmed)
        }
        Err(err) => {
            on_cache(None);
            if should_resume_nvml_after_failure(actual) {
                resume_nvml();
            }
            Err(err)
        }
    }
}

fn execute_runtime_switch(
    cur_bios: u8,
    op: u8,
    expected: u8,
    resume_delay_ms: u64,
) -> Result<u8, String> {
    run_runtime_switch_with(
        op,
        expected,
        win32::suspend_nvml,
        |cmd_op| send_gpu_cmd([0x06, 0x29, 0xAA, cmd_op]).map(|_| ()),
        |exp| wait_for_runtime_state(exp, 4500),
        read_runtime_state,
        || {
            std::thread::sleep(Duration::from_millis(resume_delay_ms));
            win32::resume_nvml();
        },
        |confirmed| {
            if let Some(rt) = confirmed {
                if let Ok(mut g) = CACHED_HW.lock() {
                    *g = Some((Some(cur_bios), Some(rt), Instant::now()));
                }
            } else {
                invalidate_hw_cache();
            }
        },
    )
}

/// Applies the requested GPU mode ("Hybrid" | "Smart" | "Integrated" | "Discrete").
/// Returns `Ok(true)` if a reboot is required to complete the BIOS MUX switch,
/// or `Ok(false)` if applied immediately without reboot.
pub fn apply_mode(mode: &str) -> Result<bool, String> {
    let canonical = match mode.to_ascii_lowercase().as_str() {
        "hybrid" | "dual" | "mshybrid" => "Hybrid",
        "smart" | "auto" => "Smart",
        "integrated" | "igpu" | "uma" => "Integrated",
        "discrete" | "dgpu" => "Discrete",
        _ => return Err(format!("Unknown GPU mode: {mode}")),
    };

    let _guard = MUX_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cur_bios = match require_bios_setup(read_bios_setup()) {
        Ok(b) => b,
        Err(e) => {
            invalidate_hw_cache();
            return Err(e);
        }
    };
    let mut needs_reboot = false;
    let mut confirmed_runtime: Option<u8> = None;

    match canonical {
        "Discrete" => {
            if cur_bios != BIOS_DISCRETE {
                let _ = send_gpu_cmd([0x06, 0x3A, BIOS_DISCRETE, 0x00])?;
                needs_reboot = true;
            }
        }
        "Hybrid" => {
            if cur_bios != BIOS_HYBRID {
                let _ = send_gpu_cmd([0x06, 0x3A, BIOS_HYBRID, 0x00])?;
                needs_reboot = true;
            } else {
                match decide_runtime_action(1, read_runtime_state()) {
                    RuntimeAction::AlreadyConfirmed(rt) => {
                        confirmed_runtime = Some(rt);
                        win32::resume_nvml();
                    }
                    RuntimeAction::SwitchAndConfirm { op, expected } => {
                        confirmed_runtime =
                            Some(execute_runtime_switch(cur_bios, op, expected, 800)?);
                    }
                }
            }
        }
        "Integrated" => {
            if cur_bios != BIOS_HYBRID {
                let _ = send_gpu_cmd([0x06, 0x3A, BIOS_HYBRID, 0x00])?;
                needs_reboot = true;
            } else {
                match decide_runtime_action(0, read_runtime_state()) {
                    RuntimeAction::AlreadyConfirmed(rt) => {
                        confirmed_runtime = Some(rt);
                        win32::suspend_nvml();
                    }
                    RuntimeAction::SwitchAndConfirm { op, expected } => {
                        ensure_safe_to_unplug()?;
                        // Must shut down NVML BEFORE unplugging dGPU so nvml.dll doesn't AV on stale handle
                        confirmed_runtime =
                            Some(execute_runtime_switch(cur_bios, op, expected, 800)?);
                    }
                }
            }
        }
        "Smart" => {
            if cur_bios != BIOS_HYBRID {
                let _ = send_gpu_cmd([0x06, 0x3A, BIOS_HYBRID, 0x00])?;
                needs_reboot = true;
            } else {
                let plugged = win32::get_power_state().plugged_in;
                let expected = if plugged { 1 } else { 0 };
                match decide_runtime_action(expected, read_runtime_state()) {
                    RuntimeAction::AlreadyConfirmed(rt) => {
                        confirmed_runtime = Some(rt);
                        if rt == 1 {
                            win32::resume_nvml();
                        } else {
                            win32::suspend_nvml();
                        }
                    }
                    RuntimeAction::SwitchAndConfirm { op, expected } => {
                        if expected == 0 {
                            ensure_safe_to_unplug()?;
                        }
                        confirmed_runtime =
                            Some(execute_runtime_switch(cur_bios, op, expected, 800)?);
                    }
                }
            }
        }
        _ => {}
    }

    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Gpu.Mode", Some(canonical));
    if let Some(rt) = confirmed_runtime {
        if let Ok(mut g) = CACHED_HW.lock() {
            *g = Some((Some(cur_bios), Some(rt), Instant::now()));
        }
    } else {
        invalidate_hw_cache();
    }
    Ok(needs_reboot)
}

/// Called automatically on AC/DC power state transitions when Smart GPU mode is active.
pub fn on_power_change(plugged_in: bool) {
    if !win32::is_elevated() || !is_supported() || saved_mode() != "Smart" {
        return;
    }
    if read_bios_setup() != Some(BIOS_HYBRID) {
        return;
    }
    std::thread::spawn(move || {
        let _guard = MUX_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if saved_mode() != "Smart" || read_bios_setup() != Some(BIOS_HYBRID) {
            return;
        }
        let expected = if plugged_in { 1 } else { 0 };
        match decide_runtime_action(expected, read_runtime_state()) {
            RuntimeAction::AlreadyConfirmed(_) => {}
            RuntimeAction::SwitchAndConfirm { op, expected } => {
                if expected == 0 && ensure_safe_to_unplug().is_err() {
                    return;
                }
                let _ = execute_runtime_switch(BIOS_HYBRID, op, expected, 1500);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dgpu_active_reflects_runtime_state() {
        let mut st = GpuMuxStatus {
            supported: true,
            bios_setup: Some(BIOS_HYBRID),
            runtime_state: Some(0),
            chosen_mode: "Integrated".into(),
            effective_mode: "Integrated".into(),
        };
        assert!(!st.is_dgpu_active());

        st.runtime_state = Some(1);
        assert!(st.is_dgpu_active());

        st.runtime_state = None;
        assert!(st.is_dgpu_active());
    }

    #[test]
    fn blocks_unplug_on_active_nvidia_display_or_query_error_and_requires_matching_state() {
        assert!(validate_unplug_check(Ok(true)).is_err());
        assert!(validate_unplug_check(Err("QueryDisplayConfig failed (5)".into())).is_err());
        assert!(validate_unplug_check(Ok(false)).is_ok());

        assert_eq!(ensure_confirmed_runtime(0, Some(0)), Ok(0));
        assert!(ensure_confirmed_runtime(0, Some(1)).is_err());
        assert!(ensure_confirmed_runtime(1, None).is_err());
    }

    #[test]
    fn runtime_switch_resumes_nvml_on_command_failure_timeout_and_missing_reply() {
        // 1) Immediate command refusal while dGPU remains active -> resumes NVML
        let (mut suspended, mut resumed, mut cached) = (false, false, Some(99u8));
        let res = run_runtime_switch_with(
            GPU_OP_UNPLUG,
            0,
            || suspended = true,
            |_| Err("IOCTL refused".into()),
            |_| unreachable!(),
            || Some(1),
            || resumed = true,
            |c| cached = c,
        );
        assert!(res.is_err());
        assert!(suspended && resumed);
        assert_eq!(cached, None);

        // 2) Timeout while dGPU stays active -> resumes NVML
        let (mut resumed2, mut cached2) = (false, Some(99u8));
        let res2 = run_runtime_switch_with(
            GPU_OP_UNPLUG,
            0,
            || {},
            |_| Ok(()),
            |_| Some(1),
            || Some(1),
            || resumed2 = true,
            |c| cached2 = c,
        );
        assert!(res2.is_err());
        assert!(resumed2);
        assert_eq!(cached2, None);

        // 3) Missing reply (None) -> resumes NVML
        let mut resumed3 = false;
        let res3 = run_runtime_switch_with(
            GPU_OP_PLUGIN,
            1,
            || {},
            |_| Ok(()),
            |_| None,
            || None,
            || resumed3 = true,
            |_| {},
        );
        assert!(res3.is_err());
        assert!(resumed3);

        // 4) Successful unplug -> NVML stays suspended and cache records 0
        let (mut resumed4, mut cached4) = (false, None);
        let res4 = run_runtime_switch_with(
            GPU_OP_UNPLUG,
            0,
            || {},
            |_| Ok(()),
            |_| Some(0),
            || Some(0),
            || resumed4 = true,
            |c| cached4 = c,
        );
        assert_eq!(res4, Ok(0));
        assert!(!resumed4);
        assert_eq!(cached4, Some(0));

        // 5) Successful plugin -> NVML resumed and cache records 1
        let (mut resumed5, mut cached5) = (false, None);
        let res5 = run_runtime_switch_with(
            GPU_OP_PLUGIN,
            1,
            || {},
            |_| Ok(()),
            |_| Some(1),
            || Some(1),
            || resumed5 = true,
            |c| cached5 = c,
        );
        assert_eq!(res5, Ok(1));
        assert!(resumed5);
        assert_eq!(cached5, Some(1));
    }

    #[test]
    fn resolves_effective_mode_and_nvml_recovery_policy() {
        assert_eq!(
            resolve_effective_mode(Some(BIOS_DISCRETE), Some(1), "Hybrid"),
            "Discrete"
        );
        assert_eq!(
            resolve_effective_mode(Some(BIOS_HYBRID), Some(0), "Hybrid"),
            "Integrated"
        );
        assert_eq!(
            resolve_effective_mode(Some(BIOS_HYBRID), Some(1), "Integrated"),
            "Hybrid"
        );
        assert_eq!(
            resolve_effective_mode(Some(BIOS_HYBRID), Some(0), "Smart"),
            "Smart"
        );
        assert_eq!(resolve_effective_mode(None, None, "Hybrid"), "Hybrid");

        assert!(!should_resume_nvml_after_failure(Some(0)));
        assert!(should_resume_nvml_after_failure(Some(1)));
        assert!(should_resume_nvml_after_failure(None));

        // Unknown BIOS setup must error instead of assuming Hybrid
        assert!(require_bios_setup(None).is_err());
        assert_eq!(require_bios_setup(Some(BIOS_HYBRID)), Ok(BIOS_HYBRID));

        // Unknown runtime state (None) must NOT be treated as confirmed active (1) or unplugged (0)
        assert_eq!(
            decide_runtime_action(1, None),
            RuntimeAction::SwitchAndConfirm {
                op: GPU_OP_PLUGIN,
                expected: 1
            }
        );
        assert_eq!(
            decide_runtime_action(0, None),
            RuntimeAction::SwitchAndConfirm {
                op: GPU_OP_UNPLUG,
                expected: 0
            }
        );
        assert_eq!(
            decide_runtime_action(1, Some(1)),
            RuntimeAction::AlreadyConfirmed(1)
        );
        assert_eq!(
            decide_runtime_action(0, Some(0)),
            RuntimeAction::AlreadyConfirmed(0)
        );

        // Both BIOS runtime_state=None and Windows DgpuPowerState::Unknown must NOT confirm active
        use win32::DgpuPowerState;
        assert!(!is_dgpu_confirmed_active_from(
            None,
            DgpuPowerState::Unknown
        ));
        assert!(!is_dgpu_confirmed_active_from(
            Some(0),
            DgpuPowerState::Active
        ));
        assert!(!is_dgpu_confirmed_active_from(
            Some(1),
            DgpuPowerState::NotPresent
        ));
        assert!(is_dgpu_confirmed_active_from(
            Some(1),
            DgpuPowerState::Unknown
        ));
        assert!(is_dgpu_confirmed_active_from(None, DgpuPowerState::Active));
        assert!(is_dgpu_confirmed_active_from(
            None,
            DgpuPowerState::Sleeping
        ));
    }
}
