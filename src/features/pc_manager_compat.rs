use crate::native::registry::{self, H_SUPER_KEY};
use serde::Serialize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcManagerCompatState {
    /// "full" (default H-Super full control) | "auto" (yield when PC Manager is running) | "yield" (always yield Fn/OSD)
    pub mode: String,
    pub pc_manager_running: bool,
    pub currently_yielding: bool,
}

const KNOWN_OEM_PROCESSES: &[&str] = &[
    "mbamainservice.exe",
    "hwpccoreservice.exe",
    "osdserver.exe",
    "osd_daemon.exe",
    "hwosd.exe",
    "matebookservice.exe",
    "pcmanager.exe",
    "honorpcmanager.exe",
    "huaweipcmanager.exe",
];

pub fn normalize_mode(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "full" => Ok("full"),
        "auto" => Ok("auto"),
        "yield" => Ok("yield"),
        _ => Err(format!("Unknown PC Manager compatibility mode: {raw}")),
    }
}

pub fn read_mode() -> String {
    registry::read_hkcu_string(H_SUPER_KEY, "App.PcManagerCompat")
        .and_then(|s| normalize_mode(&s).ok().map(str::to_string))
        .unwrap_or_else(|| "full".to_string())
}

pub fn set_mode(mode: &str) -> Result<String, String> {
    let canonical = normalize_mode(mode)?;
    registry::write_hkcu_string(H_SUPER_KEY, "App.PcManagerCompat", Some(canonical))?;
    Ok(canonical.to_string())
}

pub fn is_known_oem_process_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    KNOWN_OEM_PROCESSES.iter().any(|&p| p == lower)
}

/// Checks if any HONOR/HUAWEI PC Manager or OEM OSD process is currently running (cached 15s).
pub fn is_pc_manager_running() -> bool {
    static CACHE: OnceLock<Mutex<(bool, Option<Instant>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((false, None)));
    if let Ok(guard) = lock.lock() {
        if guard.1.is_some_and(|at| at.elapsed() < Duration::from_secs(15)) {
            return guard.0;
        }
    }
    let running = detect_oem_process_running();
    if let Ok(mut guard) = lock.lock() {
        *guard = (running, Some(Instant::now()));
    }
    running
}

fn detect_oem_process_running() -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(output) = std::process::Command::new("tasklist.exe")
        .args(["/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().any(|line| {
        let exe = line
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        is_known_oem_process_name(exe)
    })
}

pub fn should_yield_hotkeys_for(mode: &str, pc_manager_running: bool) -> bool {
    match mode {
        "yield" => true,
        "auto" => pc_manager_running,
        _ => false,
    }
}

/// Returns true if H-Super should yield duplicate Fn/OSD handling to an active OEM PC Manager.
pub fn should_yield_hotkeys() -> bool {
    let mode = read_mode();
    if mode == "full" {
        return false;
    }
    should_yield_hotkeys_for(&mode, is_pc_manager_running())
}

pub fn read_state() -> PcManagerCompatState {
    let mode = read_mode();
    let pc_manager_running = if mode == "full" {
        false
    } else {
        is_pc_manager_running()
    };
    let currently_yielding = should_yield_hotkeys_for(&mode, pc_manager_running);
    PcManagerCompatState {
        mode,
        pc_manager_running,
        currently_yielding,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_compatibility_modes_and_oem_process_names() {
        assert_eq!(normalize_mode("full").unwrap(), "full");
        assert_eq!(normalize_mode("AUTO").unwrap(), "auto");
        assert_eq!(normalize_mode("yield").unwrap(), "yield");
        assert!(normalize_mode("bad").is_err());

        assert!(!should_yield_hotkeys_for("full", true));
        assert!(should_yield_hotkeys_for("auto", true));
        assert!(!should_yield_hotkeys_for("auto", false));
        assert!(should_yield_hotkeys_for("yield", false));

        assert!(is_known_oem_process_name("MBAMainService.exe"));
        assert!(is_known_oem_process_name("OSDServer.exe"));
        assert!(is_known_oem_process_name("OSD_Daemon.exe"));
        assert!(!is_known_oem_process_name("HSuper.exe"));
    }
}
