use super::to_wide;
use crate::native::registry;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::LibraryLoader::{
    SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcessToken, ProcessImageLoadPolicy, ProcessRedirectionTrustPolicy,
    SetProcessMitigationPolicy,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
pub fn apply_process_hardening(elevated: bool, restrict_dlls: bool) {
    unsafe {
        if restrict_dlls {
            let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        }
        if elevated {
            // PreferSystem32Images = 0x4
            let images: u32 = 0x4;
            let _ = SetProcessMitigationPolicy(
                ProcessImageLoadPolicy,
                &images as *const u32 as *const _,
                std::mem::size_of::<u32>(),
            );
            // EnforceRedirectionTrust = 0x1
            let trust: u32 = 0x1;
            let _ = SetProcessMitigationPolicy(
                ProcessRedirectionTrustPolicy,
                &trust as *const u32 as *const _,
                std::mem::size_of::<u32>(),
            );
        }
    }
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Returns true if the current process belongs to the active Windows console session
/// (prevents background Fast-User-Switching sessions from handling global WMI/power events).
pub fn is_active_console_session() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn ProcessIdToSessionId(dw_process_id: u32, p_session_id: *mut u32) -> i32;
        fn WTSGetActiveConsoleSessionId() -> u32;
    }

    unsafe {
        let active = WTSGetActiveConsoleSessionId();
        if active == 0xFFFF_FFFF {
            return true;
        }
        let mut mine = 0u32;
        if ProcessIdToSessionId(std::process::id(), &mut mine) == 0 {
            return true;
        }
        mine == active
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLockState {
    Locked,
    Unlocked,
    Unknown,
}

#[repr(C, align(8))]
struct WtsInfoExLevel1Header {
    session_id: u32,
    session_state: u32,
    session_flags: i32,
}

#[repr(C)]
struct WtsInfoExHeader {
    level: u32,
    data: WtsInfoExLevel1Header,
}

pub(crate) fn decode_wts_session_flags(flags: i32) -> SessionLockState {
    match flags {
        0 => SessionLockState::Locked,   // WTS_SESSIONSTATE_LOCK
        1 => SessionLockState::Unlocked, // WTS_SESSIONSTATE_UNLOCK
        _ => SessionLockState::Unknown,  // WTS_SESSIONSTATE_UNKNOWN (-1) or unrecognized
    }
}

/// Queries the real Windows session lock state via `WTSQuerySessionInformationW(WTSSessionInfoEx)`.
/// Returns `SessionLockState::Unknown` on any API failure (fail-closed).
pub fn query_session_lock_state() -> SessionLockState {
    use windows::core::{s, w};
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    const WTS_CURRENT_SESSION: u32 = 0xFFFF_FFFF;
    const WTS_SESSION_INFO_EX: u32 = 25;

    type WtsQueryFn = unsafe extern "system" fn(
        *mut core::ffi::c_void,
        u32,
        u32,
        *mut *mut core::ffi::c_void,
        *mut u32,
    ) -> i32;
    type WtsFreeFn = unsafe extern "system" fn(*mut core::ffi::c_void);

    unsafe {
        let Ok(wts) = LoadLibraryW(w!("wtsapi32.dll")) else {
            return SessionLockState::Unknown;
        };
        let state = (|| {
            let query_p = GetProcAddress(wts, s!("WTSQuerySessionInformationW"))?;
            let free_p = GetProcAddress(wts, s!("WTSFreeMemory"))?;
            let query: WtsQueryFn = std::mem::transmute(query_p);
            let free: WtsFreeFn = std::mem::transmute(free_p);

            let mut buf: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut bytes: u32 = 0;
            let ok = query(
                std::ptr::null_mut(),
                WTS_CURRENT_SESSION,
                WTS_SESSION_INFO_EX,
                &mut buf,
                &mut bytes,
            );
            if ok == 0 || buf.is_null() {
                return None;
            }
            let result = if (bytes as usize) >= std::mem::size_of::<WtsInfoExHeader>() {
                let hdr = &*(buf as *const WtsInfoExHeader);
                if hdr.level == 1 {
                    Some(decode_wts_session_flags(hdr.data.session_flags))
                } else {
                    Some(SessionLockState::Unknown)
                }
            } else {
                Some(SessionLockState::Unknown)
            };
            free(buf);
            result
        })()
        .unwrap_or(SessionLockState::Unknown);
        let _ = FreeLibrary(wts);
        state
    }
}

pub fn spawn_elevated_self(args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe_str = exe.to_string_lossy();
    let verb = to_wide("runas");
    let file = to_wide(&exe_str);
    let params = to_wide(args);
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            if args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

pub fn run_elevated_action(name: &str, value: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Executable path unknown: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let args = format!("--set-{name} \"{value}\"");
    let verb = to_wide("runas");
    let file = to_wide(&exe_str);
    let params = to_wide(&args);
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err("UAC prompt was cancelled or failed to start".into());
    }
    Ok(())
}

pub fn open_target_via_shell(target: &str) -> Result<(), String> {
    let verb = to_wide("open");
    let file = to_wide(target);
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(format!("Failed to open {target}"));
    }
    Ok(())
}

pub struct SingleInstanceGuard(HANDLE);

unsafe impl Send for SingleInstanceGuard {}
unsafe impl Sync for SingleInstanceGuard {}

impl SingleInstanceGuard {
    pub fn acquire(name: &str) -> Option<Self> {
        use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;
        let wname = to_wide(name);
        let handle = unsafe { CreateMutexW(None, true, PCWSTR(wname.as_ptr())) }.ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(Self(handle))
    }
}

pub fn signal_existing_instance(event_name: &str) {
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    let wname = to_wide(event_name);
    if let Ok(h) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wname.as_ptr())) } {
        unsafe {
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
        }
    }
}

pub fn is_single_instance_running(mutex_name: &str) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED};
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};

    let wname = to_wide(mutex_name);
    match unsafe {
        OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(wname.as_ptr()),
        )
    } {
        Ok(h) => {
            unsafe {
                let _ = CloseHandle(h);
            }
            true
        }
        Err(e) => e.code() == ERROR_ACCESS_DENIED.into(),
    }
}

pub fn acquire_single_instance(mutex_name: &str) -> bool {
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let wname = to_wide(mutex_name);
    let Ok(h) = (unsafe { CreateMutexW(None, false, PCWSTR(wname.as_ptr())) }) else {
        return true;
    };
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already {
        unsafe {
            let _ = CloseHandle(h);
        }
        false
    } else {
        // Intentionally keep mutex handle alive for the lifetime of the process
        let _ = h;
        true
    }
}

pub fn signal_show_event(event_name: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};

    let wname = to_wide(event_name);
    if let Ok(h) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wname.as_ptr())) } {
        let ok = unsafe { SetEvent(h) }.is_ok();
        unsafe {
            let _ = CloseHandle(h);
        }
        return ok;
    }
    false
}

pub fn wait_for_show_event<F>(event_name: &str, on_signal: F)
where
    F: Fn() + Send + 'static,
{
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
    let wname = to_wide(event_name);
    let Ok(h) = (unsafe { CreateEventW(None, false, false, PCWSTR(wname.as_ptr())) }) else {
        return;
    };
    let h_raw = h.0 as usize;
    std::thread::spawn(move || {
        let handle = HANDLE(h_raw as *mut _);
        loop {
            let res = unsafe { WaitForSingleObject(handle, INFINITE) };
            if res.0 != 0 {
                break;
            }
            on_signal();
        }
    });
}

pub fn is_russian_ui() -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    let lang = unsafe { GetUserDefaultUILanguage() };
    (lang & 0x3FF) == 0x19 // LANG_RUSSIAN
}

pub fn is_chinese_ui() -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    let lang = unsafe { GetUserDefaultUILanguage() };
    (lang & 0x3FF) == 0x04 // LANG_CHINESE
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn open_shell_target(target: &str) -> Result<(), String> {
    open_target_via_shell(target)
}

pub fn run_elevated_self(args: &str) -> Result<u32, String> {
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    let exe = std::env::current_exe().map_err(|e| format!("Executable path unknown: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let verb = to_wide("runas");
    let file = to_wide(&exe_str);
    let params = to_wide(args);

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|_| "UAC prompt was cancelled or failed to start".to_string())?;

    if sei.hProcess.is_invalid() || sei.hProcess.0.is_null() {
        return Err("No process handle returned by elevated helper".into());
    }

    unsafe {
        let _ = WaitForSingleObject(sei.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(sei.hProcess, &mut code);
        let _ = CloseHandle(sei.hProcess);
        Ok(code)
    }
}

/// Returns unused working-set pages to Windows, drastically reducing Task Manager RAM in tray.
pub fn trim_working_set() {
    use windows::Win32::System::Memory::SetProcessWorkingSetSizeEx;
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            Default::default(),
        );
    }
}

/// Enables/disables Windows 11 EcoQoS (Efficiency Mode) for the current process.
pub fn set_efficiency_mode(eco: bool) {
    use windows::Win32::System::Threading::{
        ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if eco {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    unsafe {
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const _,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// Ensures the process runs at `NORMAL_PRIORITY_CLASS` (e.g. overriding Task Scheduler's default Below Normal).
pub fn ensure_normal_priority() {
    use windows::Win32::System::Threading::{SetPriorityClass, NORMAL_PRIORITY_CLASS};
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    }
}

/// Opts the current latency-sensitive thread (UI/OSD, hotkey WMI listener, WMI worker) out of
/// process-wide EcoQoS so hotkeys and OSD stay instant even at 80-90% CPU load.
pub fn opt_out_thread_efficiency_mode(above_normal: bool) {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, SetThreadPriority, ThreadPowerThrottling,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            &state as *const _ as *const _,
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
        if above_normal {
            let _ = SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

/// True when any window owned by this process is currently in the foreground.
pub fn is_app_foreground() -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// Generates Windows battery report HTML in %TEMP% and opens it in the default browser.
/// Returns `Err("DPS_DISABLED")` when Windows Diagnostic Policy Service (`DPS`) is disabled.
pub fn open_battery_report() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    if is_service_disabled("DPS") {
        return Err("DPS_DISABLED".into());
    }
    let out = std::env::temp_dir().join("h-super-battery-report.html");
    let out_str = out.to_string_lossy().to_string();
    let _ = std::fs::remove_file(&out);
    let output = std::process::Command::new("powercfg")
        .args(["/batteryreport", "/output", &out_str])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("powercfg failed: {e}"))?;
    if !output.status.success() || !out.exists() {
        if is_service_disabled("DPS") {
            return Err("DPS_DISABLED".into());
        }
        return Err(first_command_error_line(
            &output.stdout,
            &output.stderr,
            "Battery report failed",
        ));
    }
    open_target_via_shell(&out_str)
}

pub fn is_service_disabled(name: &str) -> bool {
    let sub = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
    registry::read_hklm_dword(&sub, "Start") == Some(4)
}

/// Re-enables and starts the Windows Diagnostic Policy Service (`DPS`) needed for `powercfg /batteryreport`.
pub fn enable_dps_service() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let cfg = std::process::Command::new("sc.exe")
        .args(["config", "DPS", "start=", "auto"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("sc config DPS failed: {e}"))?;
    if !cfg.status.success() {
        return Err(format!(
            "sc config DPS failed: {}",
            String::from_utf8_lossy(&cfg.stderr).trim()
        ));
    }
    let _ = std::process::Command::new("sc.exe")
        .args(["start", "DPS"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    Ok(())
}

/// Returns true when a fullscreen D3D game or presentation mode is currently active
/// (`QUNS_RUNNING_D3D_FULL_SCREEN = 3` or `QUNS_PRESENTATION_MODE = 4`).
pub fn list_running_process_names() -> Vec<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Vec::new();
        };
        if snap.is_invalid() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = decode_utf16_z(&entry.szExeFile);
                if !name.is_empty() {
                    out.push(name.to_ascii_lowercase());
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        out
    }
}

pub fn reboot_system() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("shutdown.exe")
        .args(["/r", "/t", "0"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Failed to restart Windows: {e}"))?;
    Ok(())
}

/// Reboots directly into UEFI firmware settings (`shutdown.exe /r /fw /t 0`).
pub fn reboot_to_uefi() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("shutdown.exe")
        .args(["/r", "/fw", "/t", "0"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to reboot into UEFI: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!(
                "shutdown /r /fw failed with code {:?}",
                output.status.code()
            )
        } else {
            stderr
        });
    }
    Ok(())
}

fn first_command_error_line(stdout: &[u8], stderr: &[u8], fallback: &str) -> String {
    let msg = format!(
        "{} {}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );
    msg.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn decode_utf16_z(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf16_process_names_and_extracts_command_errors() {
        let mut buf: Vec<u16> = "MagicBook.exe".encode_utf16().collect();
        buf.push(0);
        buf.extend_from_slice(&[b'X' as u16, b'Y' as u16]);
        assert_eq!(decode_utf16_z(&buf), "MagicBook.exe");
        assert_eq!(decode_utf16_z(&[0, 65]), "");

        assert_eq!(
            first_command_error_line(b"\r\n  ", b"  Access denied.\r\nDetails", "fallback"),
            "Access denied."
        );
        assert_eq!(
            first_command_error_line(b"", b"   \n", "Battery report failed"),
            "Battery report failed"
        );
    }

    #[test]
    fn decodes_wts_session_lock_flags_and_header_abi_layout() {
        assert_eq!(decode_wts_session_flags(0), SessionLockState::Locked);
        assert_eq!(decode_wts_session_flags(1), SessionLockState::Unlocked);
        assert_eq!(decode_wts_session_flags(-1), SessionLockState::Unknown);
        assert_eq!(decode_wts_session_flags(42), SessionLockState::Unknown);

        // Verify WTSINFOEXW header offsets match Windows SDK WtsApi32.h (8-byte aligned Data union)
        assert_eq!(std::mem::offset_of!(WtsInfoExHeader, level), 0);
        assert_eq!(std::mem::offset_of!(WtsInfoExHeader, data), 8);
        assert_eq!(std::mem::offset_of!(WtsInfoExLevel1Header, session_id), 0);
        assert_eq!(
            std::mem::offset_of!(WtsInfoExLevel1Header, session_state),
            4
        );
        assert_eq!(
            std::mem::offset_of!(WtsInfoExLevel1Header, session_flags),
            8
        );
    }
}
