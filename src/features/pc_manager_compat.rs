use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcManagerCompatState {
    /// "full" (default H-Super full control) | "auto" (yield when PC Manager is running) | "yield" (always yield Fn/OSD)
    pub mode: String,
    pub pc_manager_running: bool,
    pub currently_yielding: bool,
}

/// Core HONOR / HUAWEI PC Manager host & service processes (conflict even without checking install).
const CORE_OEM_PROCESSES: &[&str] = &[
    "mbamainservice.exe",
    "hwpccoreservice.exe",
    "pcmanager.exe",
    "pcmanager.client.exe",
    "honorpcmanager.exe",
    "honorpcmanagerservice.exe",
    "huaweipcmanager.exe",
    "honordevicemanager.exe",
    "hwdevicemanager.exe",
    "hiconnectivityservice.exe",
    "mbamessagecenter.exe",
    "mbamessagecenter_honor.exe",
    "mbaosd.exe",
    "mbaprocesswatcher.exe",
    "hnfrontnavigator.exe",
    "hwosd.exe",
    "osdmainservice.exe",
    "osdlistener.exe",
    "matebookservice.exe",
    "hwsettings.exe",
    "freetouchui.exe",
    "hwmdccenter.exe",
    "hwdistributedmainservice.exe",
    "hwsmartudio.exe",
    "hwsmartaudio.exe",
];

/// Standalone OSD daemons that also ship when PC Manager is uninstalled; only count as conflicting
/// in "auto" mode when an official PC Manager suite is actually installed.
const STANDALONE_OSD_PROCESSES: &[&str] = &["osdserver.exe", "osd_daemon.exe", "osdservice.exe"];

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
    CORE_OEM_PROCESSES.contains(&lower.as_str())
        || STANDALONE_OSD_PROCESSES.contains(&lower.as_str())
}

pub fn is_pc_manager_display_name(display_name: &str) -> bool {
    let t = display_name.trim();
    let lower = t.to_ascii_lowercase();
    lower == "pc manager"
        || lower.contains("honor pc manager")
        || lower.contains("honor pcmanager")
        || lower.contains("huawei pc manager")
        || t.contains("荣耀电脑管家")
        || t.contains("电脑管家")
}

/// Checks whether the full HONOR or HUAWEI PC Manager suite is installed (cached).
pub fn is_official_manager_installed() -> bool {
    static CACHE: OnceLock<Mutex<(bool, Option<Instant>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((false, None)));
    if let Ok(g) = lock.lock() {
        if g.1.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
            return g.0;
        }
    }

    let mut installed = false;
    for env_var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(root) = std::env::var(env_var) {
            let base = PathBuf::from(root);
            for rel in [
                r"HONOR\PCManager\PCManager.exe",
                r"HONOR\PCManager\HonorPCManager.exe",
                r"HONOR\PCManager\PCManager.Client.exe",
                r"Huawei\PCManager\PCManager.exe",
                r"Huawei\PCManager\MateBookService.exe",
            ] {
                if base.join(rel).exists() {
                    installed = true;
                    break;
                }
            }
        }
        if installed {
            break;
        }
    }

    if !installed {
        for uninstall_key in [
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ] {
            for sub in registry::list_hklm_subkeys(uninstall_key) {
                let full = format!(r"{uninstall_key}\{sub}");
                if let Some(dn) = registry::read_hklm_string(&full, "DisplayName") {
                    if is_pc_manager_display_name(&dn) {
                        installed = true;
                        break;
                    }
                }
            }
            if installed {
                break;
            }
        }
    }

    if let Ok(mut g) = lock.lock() {
        *g = (installed, Some(Instant::now()));
    }
    installed
}

pub fn detect_conflict_from_processes(names: &[String], manager_installed: bool) -> bool {
    names.iter().any(|raw| {
        let lower = raw.trim().to_ascii_lowercase();
        CORE_OEM_PROCESSES.contains(&lower.as_str())
            || (manager_installed && STANDALONE_OSD_PROCESSES.contains(&lower.as_str()))
    })
}

/// Checks if any HONOR/HUAWEI PC Manager process is currently running (cached 15s, native Toolhelp32).
pub fn is_pc_manager_running() -> bool {
    static CACHE: OnceLock<Mutex<(bool, Option<Instant>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((false, None)));
    if let Ok(guard) = lock.lock() {
        if guard
            .1
            .is_some_and(|at| at.elapsed() < Duration::from_secs(15))
        {
            return guard.0;
        }
    }
    let procs = win32::list_running_process_names();
    let installed = is_official_manager_installed();
    let running = detect_conflict_from_processes(&procs, installed);
    if let Ok(mut guard) = lock.lock() {
        *guard = (running, Some(Instant::now()));
    }
    running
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
        assert!(is_known_oem_process_name("MBAMessageCenter.exe"));
        assert!(!is_known_oem_process_name("HSuper.exe"));
    }

    #[test]
    fn distinguishes_standalone_osd_from_installed_pc_manager() {
        let osd_only = vec!["osdserver.exe".to_string()];
        // Bare OSD without installed PC Manager must NOT disable H-Super hotkeys in auto mode
        assert!(!detect_conflict_from_processes(&osd_only, false));
        assert!(detect_conflict_from_processes(&osd_only, true));

        let full_mgr = vec!["pcmanager.client.exe".to_string()];
        assert!(detect_conflict_from_processes(&full_mgr, false));
    }
}
