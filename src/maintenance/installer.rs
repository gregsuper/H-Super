use crate::features::charge_limit;
use crate::maintenance::autostart;
use crate::native::registry;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\HSuper";
const ROLLBACK_KEY: &str = r"Software\HSuperRollback";

pub fn install_dir() -> PathBuf {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    PathBuf::from(pf).join("HSuper")
}

pub fn installed_exe() -> PathBuf {
    install_dir().join("HSuper.exe")
}

pub fn is_installed() -> bool {
    installed_exe().exists()
}

pub fn is_installed_copy() -> bool {
    let Ok(cur) = std::env::current_exe() else {
        return false;
    };
    cur.to_string_lossy()
        .eq_ignore_ascii_case(&installed_exe().to_string_lossy())
}

pub(crate) fn install_log(msg: &str) {
    use std::io::Write;
    let logs = install_dir().join("Logs");
    let _ = std::fs::create_dir_all(&logs);
    let path = logs.join("HSuper.log");
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "[{ts}] [INSTALL] {msg}");
    }
}

const TRAY_MUTEX: &str = "Local\\HSuperSingleInstance";

fn stop_tray() -> Result<crate::native::win32::SingleInstanceGuard, String> {
    use crate::native::win32;
    // Keep ownership through cleanup so a fresh tray cannot reapply an overlay.
    if win32::is_single_instance_running(TRAY_MUTEX) {
        win32::signal_show_event("Local\\HSuperQuit");
    }
    for _ in 0..80 {
        if let Some(guard) = win32::SingleInstanceGuard::acquire(TRAY_MUTEX) {
            return Ok(guard);
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    Err("Tray did not finish profile restoration. Close H-Super and retry.".into())
}

fn replace_exe_with(
    src: &Path,
    dst: &Path,
    mut copy: impl FnMut(&Path, &Path) -> std::io::Result<u64>,
    replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let staged = dst.with_extension(format!("exe.{}.new", std::process::id()));
    let result = (|| {
        let expected = std::fs::read(src)?;
        if expected.is_empty() {
            return Err(std::io::Error::other("Empty update"));
        }
        for attempt in 1..=8 {
            match copy(src, &staged) {
                Ok(_) if std::fs::read(&staged)? == expected => break,
                Ok(_) => return Err(std::io::Error::other("Incomplete update")),
                Err(e) if attempt == 8 => return Err(e),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
        // Rename on the same volume replaces the destination in one operation.
        // Never truncate the active EXE or remove it on a failed rename.
        replace(&staged, dst)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result.map_err(|e| format!("Failed to replace {}: {e}", dst.display()))
}

fn compat_after_install(previous: &str, disable_oem: bool) -> &'static str {
    if disable_oem {
        "full"
    } else if previous == "yield" {
        "yield"
    } else {
        "auto"
    }
}

pub fn install_local(
    start_with_windows: bool,
    recommended: bool,
    disable_oem: bool,
) -> Result<(), String> {
    let src = std::env::current_exe().map_err(|e| format!("Current exe unknown: {e}"))?;
    let dir = install_dir();
    let dst = installed_exe();
    install_log(&format!(
        "install_local start: src={} dst={} start_with_windows={} recommended={} disable_oem={}",
        src.display(),
        dst.display(),
        start_with_windows,
        recommended,
        disable_oem
    ));

    let _maintenance =
        crate::native::win32::SingleInstanceGuard::acquire("Local\\HSuperMaintenance")
            .ok_or("Another installation or removal is in progress")?;
    let tray = stop_tray()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create Program Files dir: {e}"))?;
    if !is_installed_copy() {
        replace_exe_with(
            &src,
            &dst,
            |a, b| std::fs::copy(a, b),
            |a, b| std::fs::rename(a, b),
        )?;
    }

    apply_recommended_defaults_if_needed(recommended)?;

    register_uninstall_entry(&dst)?;
    create_start_menu_shortcut(&dst)?;
    autostart::set_enabled(start_with_windows).map_err(|e| format!("Autostart: {e}"))?;
    let previous = crate::features::pc_manager_compat::read_mode();
    if disable_oem || has_saved_oem_snapshot()? {
        set_osd_server_enabled(!disable_oem)?;
    }
    crate::features::pc_manager_compat::set_mode(compat_after_install(&previous, disable_oem))?;
    drop(tray);

    // Start the installed elevated copy in the tray right away, fully detached from the installer.
    // Prefer the Scheduled Task (runs under svchost, elevated, zero job-object inheritance).
    let mut started = false;
    if start_with_windows {
        let ran = autostart::try_run_task();
        install_log(&format!("autostart::try_run_task() => {ran}"));
        if ran {
            for _ in 0..15 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                if is_installed_running() {
                    started = true;
                    break;
                }
            }
        }
    }
    if !started {
        install_log("Task launch did not start app; launching directly via ShellExecuteW");
        let exe_w: Vec<u16> = dst
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let params_w: Vec<u16> = "--tray".encode_utf16().chain(Some(0)).collect();
        let dir_w: Vec<u16> = dir
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let verb_w: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
        let h = unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(
                None,
                windows::core::PCWSTR(verb_w.as_ptr()),
                windows::core::PCWSTR(exe_w.as_ptr()),
                windows::core::PCWSTR(params_w.as_ptr()),
                windows::core::PCWSTR(dir_w.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            )
        };
        install_log(&format!("ShellExecuteW result = {}", h.0 as isize));
        for _ in 0..15 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if is_installed_running() {
                started = true;
                break;
            }
        }
    }
    install_log(&format!("install_local finished: app_running={started}"));
    if !started {
        return Err("Installed files but the tray did not start".into());
    }

    Ok(())
}

fn default_run_kind() -> String {
    "String".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct SavedRunEntry {
    key: String,
    name: String,
    value: String,
    #[serde(default = "default_run_kind")]
    kind: String,
}

fn apply_recommended_defaults_if_needed(recommended: bool) -> Result<(), String> {
    let already_done =
        registry::read_hkcu_flag(registry::H_SUPER_KEY, "App.FirstRunDone").unwrap_or(false);
    if already_done {
        return Ok(());
    }
    registry::write_hkcu_flag(registry::H_SUPER_KEY, "App.FirstRunDone", Some(true))?;
    if !recommended {
        registry::write_hkcu_flag(
            registry::H_SUPER_KEY,
            "App.FirstRunDefaultsApplied",
            Some(false),
        )?;
        install_log("Skipped recommended defaults per user choice");
        return Ok(());
    }

    charge_limit::save_chosen("Home");
    let _ = charge_limit::apply_preset("Home");
    crate::features::keyboard_light::probe_auto_supported_once();
    if registry::read_hkcu_flag(registry::H_SUPER_KEY, "Light.AutoSupported").unwrap_or(false) {
        let _ = crate::features::keyboard_light::apply_mode("Auto");
    }
    let _ = crate::features::display::set_auto_rate(true);
    let _ = crate::features::display::set_color_mode("DisplayP3");
    let _ = crate::features::display::set_native_white(true);
    registry::write_hkcu_flag(
        registry::H_SUPER_KEY,
        "App.FirstRunDefaultsApplied",
        Some(true),
    )?;
    install_log("Applied recommended initial settings (Home charge, Auto light/rate, DisplayP3)");
    Ok(())
}

fn has_saved_oem_snapshot() -> Result<bool, String> {
    let mut found = false;
    for root in [registry::H_SUPER_KEY, ROLLBACK_KEY] {
        for name in [
            "Setup.DisabledOemServices",
            "Setup.DisabledOemTasks",
            "Setup.DisabledOemRun",
        ] {
            if let Some(raw) = registry::try_read_hkcu_string(root, name)? {
                if name == "Setup.DisabledOemRun" {
                    serde_json::from_str::<Vec<SavedRunEntry>>(&raw).map_err(|e| {
                        format!("Cannot decode {name}. Recovery data retained: {e}")
                    })?;
                }
                found = true;
            }
        }
    }
    Ok(found)
}

fn merge_oem_key_rollback_first(
    name: &str,
    rollback: Option<&str>,
    primary: Option<&str>,
) -> Option<String> {
    match (rollback, primary) {
        (Some(rb), Some(pr)) => Some(match name {
            "Setup.DisabledOemServices" => merge_saved_service_entries(Some(rb), pr),
            "Setup.DisabledOemRun" => merge_saved_run_entries(Some(rb), pr),
            _ => merge_semicolon_items(Some(rb), pr),
        }),
        (Some(rb), None) => Some(rb.to_string()),
        (None, Some(pr)) => Some(pr.to_string()),
        (None, None) => None,
    }
}

fn read_oem_snapshot_key(name: &str) -> Option<String> {
    let rb = registry::read_hkcu_string(ROLLBACK_KEY, name);
    let pr = registry::read_hkcu_string(registry::H_SUPER_KEY, name);
    merge_oem_key_rollback_first(name, rb.as_deref(), pr.as_deref())
}

fn clear_oem_snapshot_key(name: &str) -> Result<(), String> {
    registry::write_hkcu_string(registry::H_SUPER_KEY, name, None)?;
    registry::write_hkcu_string(ROLLBACK_KEY, name, None)
}

fn persist_rollback_entries_with<FWrite>(
    svcs: Option<&str>,
    tasks: Option<&str>,
    runs: Option<&str>,
    mut write_rollback: FWrite,
) -> Result<bool, String>
where
    FWrite: FnMut(&str, &str) -> Result<(), String>,
{
    let mut wrote_any = false;
    if let Some(s) = svcs {
        write_rollback("Setup.DisabledOemServices", s)?;
        wrote_any = true;
    }
    if let Some(t) = tasks {
        write_rollback("Setup.DisabledOemTasks", t)?;
        wrote_any = true;
    }
    if let Some(r) = runs {
        write_rollback("Setup.DisabledOemRun", r)?;
        wrote_any = true;
    }
    Ok(wrote_any)
}

pub(crate) fn merge_saved_service_entries(existing: Option<&str>, captured: &str) -> String {
    let mut out = Vec::<String>::new();
    let mut seen = Vec::<String>::new();
    for src in [existing.unwrap_or(""), captured] {
        for raw in src.split(';') {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let svc_name = trimmed
                .split_once('=')
                .map(|(n, _)| n.trim())
                .unwrap_or(trimmed);
            if svc_name.is_empty() {
                continue;
            }
            let lower = svc_name.to_ascii_lowercase();
            if !seen.contains(&lower) {
                seen.push(lower);
                out.push(trimmed.to_string());
            }
        }
    }
    out.join(";")
}

pub(crate) fn merge_semicolon_items(existing: Option<&str>, captured: &str) -> String {
    let mut out = Vec::<String>::new();
    let mut seen = Vec::<String>::new();
    for src in [existing.unwrap_or(""), captured] {
        for raw in src.split(';') {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if !seen.contains(&lower) {
                seen.push(lower);
                out.push(trimmed.to_string());
            }
        }
    }
    out.join(";")
}

pub(crate) fn merge_saved_run_entries(existing_json: Option<&str>, captured_json: &str) -> String {
    let mut out: Vec<SavedRunEntry> = existing_json
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let incoming: Vec<SavedRunEntry> = serde_json::from_str(captured_json).unwrap_or_default();
    for item in incoming {
        let exists = out.iter().any(|cur| {
            cur.key.eq_ignore_ascii_case(&item.key) && cur.name.eq_ignore_ascii_case(&item.name)
        });
        if !exists {
            out.push(item);
        }
    }
    serde_json::to_string(&out).unwrap_or_else(|_| "[]".to_string())
}

pub fn start_mode_arg_for(start_dword: u32, delayed: bool) -> &'static str {
    match (start_dword, delayed) {
        (2, true) => "delayed-auto",
        (2, false) => "auto",
        (3, _) => "demand",
        (4, _) => "disabled",
        _ => "auto",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedServiceState<'a> {
    pub name: &'a str,
    pub start_mode: &'static str,
    pub was_running: bool,
}

pub fn parse_saved_service_state(entry: &str) -> Option<SavedServiceState<'_>> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((name, meta)) = trimmed.split_once('=') {
        let mut parts = meta.split(':');
        let start_val = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(2);
        let delayed = parts.next().is_some_and(|s| s == "1");
        let start_mode = start_mode_arg_for(start_val, delayed);
        let was_running = match parts.next() {
            Some(flag) => flag == "1",
            // Legacy snapshots without running flag: only start automatic services, never manual/disabled
            None => matches!(start_mode, "auto" | "delayed-auto"),
        };
        Some(SavedServiceState {
            name: name.trim(),
            start_mode,
            was_running,
        })
    } else {
        Some(SavedServiceState {
            name: trimmed,
            start_mode: "auto",
            was_running: true,
        })
    }
}

pub fn parse_saved_service_entry(entry: &str) -> Option<(&str, &'static str)> {
    parse_saved_service_state(entry).map(|s| (s.name, s.start_mode))
}

pub fn is_security_services_installed() -> bool {
    ["QAXDefender.SDK", "QaxEngManager"].iter().any(|name| {
        registry::read_hklm_dword(
            &format!(r"SYSTEM\CurrentControlSet\Services\{name}"),
            "Start",
        )
        .is_some()
    })
}

pub fn is_security_services_running() -> bool {
    let procs = crate::native::win32::list_running_process_names();
    procs.iter().any(|p| {
        matches!(
            p.as_str(),
            "qaxdefender.exe" | "qaxdefenderhelper.exe" | "qaxengmanager.exe" | "baehelper.exe"
        )
    })
}

pub fn set_security_services_enabled(enabled: bool) -> Result<(), String> {
    let names = ["QAXDefender.SDK", "QaxEngManager"];
    if enabled {
        let Some(saved) =
            registry::read_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledQaxServices")
        else {
            return Ok(());
        };
        for entry in saved.split(';') {
            if let Some((svc, mode)) = parse_saved_service_entry(entry) {
                let _ = std::process::Command::new("sc.exe")
                    .args(["config", svc, "start=", mode])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
                if mode != "disabled" {
                    let _ = std::process::Command::new("sc.exe")
                        .args(["start", svc])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output();
                }
            }
        }
        let _ =
            registry::write_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledQaxServices", None);
        install_log("Re-enabled QiAnXin security services");
        return Ok(());
    }

    let mut saved_entries = Vec::new();
    for svc in names {
        let key = format!(r"SYSTEM\CurrentControlSet\Services\{svc}");
        if let Some(start_val) = registry::read_hklm_dword(&key, "Start") {
            let delayed = registry::read_hklm_dword(&key, "DelayedAutostart").unwrap_or(0) != 0;
            saved_entries.push(format!("{svc}={start_val}:{}", if delayed { 1 } else { 0 }));
            let _ = std::process::Command::new("sc.exe")
                .args(["config", svc, "start=", "disabled"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            let _ = std::process::Command::new("sc.exe")
                .args(["stop", svc])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
    }
    if !saved_entries.is_empty() {
        let existing =
            registry::read_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledQaxServices");
        let merged = merge_saved_service_entries(existing.as_deref(), &saved_entries.join(";"));
        let _ = registry::write_hkcu_string(
            registry::H_SUPER_KEY,
            "Setup.DisabledQaxServices",
            Some(&merged),
        );
    }
    let ps = r#"
        Get-Process -ErrorAction SilentlyContinue | Where-Object {
            $_.ProcessName -match '(?i)^(qaxdefender|QAXDefenderHelper|QaxEngManager|BaeHelper|QesSelfProtectRules|trantorAgent|logagent)$'
        } | ForEach-Object {
            Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue;
        };
    "#;
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    install_log("Stopped and disabled QiAnXin security services");
    Ok(())
}

pub fn is_oem_services_active() -> bool {
    [
        "MBAMainService",
        "GuardService",
        "OSDServer",
        "OSDService",
        "Huawei OSDMainService",
        "HwOsdService",
        "MateBookService",
        "HnServiceMonitor",
        "HonorPCManagerService",
        "HuaweiPCManagerService",
    ]
    .iter()
    .any(|svc| {
        registry::read_hklm_dword(
            &format!(r"SYSTEM\CurrentControlSet\Services\{svc}"),
            "Start",
        )
        .is_some_and(|start| start != 4)
    }) || crate::features::pc_manager_compat::is_pc_manager_running()
}

pub fn set_oem_services_enabled(enabled: bool) -> Result<(), String> {
    set_osd_server_enabled(enabled)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OemSnapshot {
    services: String,
    tasks: String,
    run_json: String,
}

fn persist_and_verify_oem_snapshot<FRead, FWrite>(
    captured: &OemSnapshot,
    mut read_key: FRead,
    mut write_key: FWrite,
) -> Result<(), String>
where
    FRead: FnMut(&str) -> Option<String>,
    FWrite: FnMut(&str, Option<&str>) -> Result<(), String>,
{
    if !captured.services.is_empty() {
        let existing = read_key("Setup.DisabledOemServices");
        let merged = merge_saved_service_entries(existing.as_deref(), &captured.services);
        write_key("Setup.DisabledOemServices", Some(&merged))?;
        if read_key("Setup.DisabledOemServices").as_deref() != Some(merged.as_str()) {
            return Err("Failed to verify persisted Setup.DisabledOemServices snapshot".into());
        }
    }
    if !captured.tasks.is_empty() {
        let existing = read_key("Setup.DisabledOemTasks");
        let merged = merge_semicolon_items(existing.as_deref(), &captured.tasks);
        write_key("Setup.DisabledOemTasks", Some(&merged))?;
        if read_key("Setup.DisabledOemTasks").as_deref() != Some(merged.as_str()) {
            return Err("Failed to verify persisted Setup.DisabledOemTasks snapshot".into());
        }
    }
    if !captured.run_json.is_empty() {
        let existing = read_key("Setup.DisabledOemRun");
        let merged = merge_saved_run_entries(existing.as_deref(), &captured.run_json);
        write_key("Setup.DisabledOemRun", Some(&merged))?;
        if read_key("Setup.DisabledOemRun").as_deref() != Some(merged.as_str()) {
            return Err("Failed to verify persisted Setup.DisabledOemRun snapshot".into());
        }
    }
    Ok(())
}

fn restore_services_with<FCfg, FStart>(
    saved: &str,
    mut config_svc: FCfg,
    mut start_svc: FStart,
) -> Vec<String>
where
    FCfg: FnMut(&str, &str) -> bool,
    FStart: FnMut(&str) -> bool,
{
    let mut failed = Vec::new();
    for raw in saved.split(';') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(state) = parse_saved_service_state(trimmed) else {
            continue;
        };
        let cfg_ok = config_svc(state.name, state.start_mode);
        let start_ok = if cfg_ok && state.was_running && state.start_mode != "disabled" {
            start_svc(state.name)
        } else {
            true
        };
        if !cfg_ok || !start_ok {
            failed.push(trimmed.to_string());
        }
    }
    failed
}

fn restore_tasks_with<FEnable>(tasks_raw: &str, mut enable_task: FEnable) -> Vec<String>
where
    FEnable: FnMut(&str) -> bool,
{
    let mut failed = Vec::new();
    for raw in tasks_raw.split(';') {
        let task = raw.trim();
        if task.is_empty() {
            continue;
        }
        if !enable_task(task) {
            failed.push(task.to_string());
        }
    }
    failed
}

fn restore_run_entries_with<FRestore>(
    run_json: &str,
    mut restore_entry: FRestore,
) -> Vec<SavedRunEntry>
where
    FRestore: FnMut(&SavedRunEntry) -> bool,
{
    let entries: Vec<SavedRunEntry> = serde_json::from_str(run_json).unwrap_or_default();
    let mut failed = Vec::new();
    for entry in entries {
        if !restore_entry(&entry) {
            failed.push(entry);
        }
    }
    failed
}

fn set_osd_server_enabled(enabled: bool) -> Result<(), String> {
    // Refuse to overwrite or discard a snapshot that could not be read.
    let saved = has_saved_oem_snapshot()?;
    if enabled && !saved {
        return Ok(());
    }
    if enabled {
        // Restore ONLY previously captured OEM services, scheduled tasks, and Run entries;
        // retain any entry whose restore failed so rollback state is never lost silently.
        if let Some(saved) = read_oem_snapshot_key("Setup.DisabledOemServices") {
            let failed = restore_services_with(
                &saved,
                |svc, mode| {
                    std::process::Command::new("sc.exe")
                        .args(["config", svc, "start=", mode])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output()
                        .is_ok_and(|o| o.status.success())
                },
                |svc| {
                    std::process::Command::new("sc.exe")
                        .args(["start", svc])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output()
                        .is_ok_and(|o| o.status.success() || o.status.code() == Some(1056))
                },
            );
            if failed.is_empty() {
                clear_oem_snapshot_key("Setup.DisabledOemServices")?;
            } else {
                let rem = failed.join(";");
                let _ = registry::write_hkcu_string(
                    registry::H_SUPER_KEY,
                    "Setup.DisabledOemServices",
                    Some(&rem),
                );
                let _ = registry::write_hkcu_string(
                    ROLLBACK_KEY,
                    "Setup.DisabledOemServices",
                    Some(&rem),
                );
                install_log(&format!("Failed to restore OEM services (retained): {rem}"));
            }
        }

        if let Some(tasks_raw) = read_oem_snapshot_key("Setup.DisabledOemTasks") {
            let failed = restore_tasks_with(&tasks_raw, |full| {
                let Some(idx) = full.rfind('\\') else {
                    return false;
                };
                let pair = serde_json::json!({
                    "tp": &full[..=idx],
                    "tn": &full[idx + 1..],
                });
                let Ok(json) = serde_json::to_string(&pair) else {
                    return false;
                };
                let b64 = base64_encode_utf16(&json);
                let ps = format!(
                    "$it = ConvertFrom-Json ([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{b64}'))); \
                     try {{ Enable-ScheduledTask -TaskPath $it.tp -TaskName $it.tn -ErrorAction Stop | Out-Null; exit 0 }} catch {{ exit 1 }}"
                );
                std::process::Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .is_ok_and(|o| o.status.success())
            });
            if failed.is_empty() {
                clear_oem_snapshot_key("Setup.DisabledOemTasks")?;
            } else {
                let rem = failed.join(";");
                let _ = registry::write_hkcu_string(
                    registry::H_SUPER_KEY,
                    "Setup.DisabledOemTasks",
                    Some(&rem),
                );
                let _ =
                    registry::write_hkcu_string(ROLLBACK_KEY, "Setup.DisabledOemTasks", Some(&rem));
                install_log(&format!("Failed to restore OEM tasks (retained): {rem}"));
            }
        }

        if let Some(run_json) = read_oem_snapshot_key("Setup.DisabledOemRun") {
            let failed = restore_run_entries_with(&run_json, |entry| {
                if entry.key.is_empty() || entry.name.is_empty() {
                    return false;
                }
                let Ok(json) = serde_json::to_string(entry) else {
                    return false;
                };
                let b64 = base64_encode_utf16(&json);
                let ps = format!(
                    "$r = ConvertFrom-Json ([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{b64}'))); \
                     $kind = if ($r.kind -eq 'ExpandString') {{ 'ExpandString' }} else {{ 'String' }}; \
                     try {{ New-ItemProperty -Path $r.key -Name $r.name -Value $r.value -PropertyType $kind -Force -ErrorAction Stop | Out-Null; exit 0 }} catch {{ exit 1 }}"
                );
                std::process::Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .is_ok_and(|o| o.status.success())
            });
            if failed.is_empty() {
                clear_oem_snapshot_key("Setup.DisabledOemRun")?;
            } else if let Ok(rem) = serde_json::to_string(&failed) {
                let _ = registry::write_hkcu_string(
                    registry::H_SUPER_KEY,
                    "Setup.DisabledOemRun",
                    Some(&rem),
                );
                let _ =
                    registry::write_hkcu_string(ROLLBACK_KEY, "Setup.DisabledOemRun", Some(&rem));
                install_log(&format!(
                    "Failed to restore {} OEM Run entries (retained)",
                    failed.len()
                ));
            }
        }
        if has_saved_oem_snapshot()? {
            return Err("OEM restoration incomplete. Recovery data retained. Retry setup.".into());
        }
        registry::delete_hkcu_tree(ROLLBACK_KEY);
        return Ok(());
    }

    // Phase 1 (READ-ONLY): capture active OEM scheduled tasks, services (Start, DelayedAutostart, Running),
    // and Run entries (including ExpandString vs String kind) BEFORE modifying the system.
    let ps_capture = r#"
        [Console]::OutputEncoding = [System.Text.Encoding]::UTF8;
        $oemRegex = '(?i)\\(Huawei|HONOR)\\(PCManager|OSD|HonorPCManager|HuaweiPCManager|Common|BasicService)|OSD_Daemon|OSDServer|HwOsd|MBAMainService|MateBookService|HnServiceMonitor|PCManager|Huawei.*Service|Honor.*Service';
        $known = @(
            'MBAMainService','GuardService','OSDServer','OSDService','Huawei OSDMainService','HwOsdService',
            'MateBookService','HnBasicService','HnServiceMonitor','HnUpdateService','HunterCampService',
            'HonorPCManagerService','HuaweiPCManagerService','PcManagerService',
            'HwDeviceService','HonorDeviceService','PCManagerUpdateService','BasicService'
        );
        $tasks = @();
        Get-ScheduledTask -ErrorAction Stop |
            Where-Object {
                $_.TaskName -ne 'HSuper' -and $_.State -ne 'Disabled' -and (
                    $_.TaskPath -match '(?i)Huawei|Honor|PCManager|OSD' -or
                    $_.TaskName -match '(?i)Huawei|Honor|PCManager|OSD' -or
                    (($_.Actions | ForEach-Object { "$($_.Execute) $($_.Arguments)" }) -join ' ') -match $oemRegex
                )
            } |
            ForEach-Object {
                $tasks += "$($_.TaskPath)$($_.TaskName)";
            };

        $svcs = Get-CimInstance Win32_Service -ErrorAction Stop | Where-Object {
            $_.Name -ne 'HSuper' -and $_.Name -ne 'hns' -and $_.Name -notmatch '(?i)HiSuite|QAXDefender|QaxEngManager' -and (
                ($known -contains $_.Name) -or
                ($_.Name -match '(?i)^(Huawei|Honor|HwOsd|MBAMain|MateBook|PCManager|OSDServer|OSDService|HnBasic|HnService)') -or
                ($_.DisplayName -match '(?i)^(Huawei|Honor|MateBook|MagicBook|PC Manager|OSD )') -or
                ($_.PathName -match $oemRegex)
            )
        };
        $priorityOrder = @('MBAMainService', 'GuardService');
        $ordered = @($svcs | Where-Object { $priorityOrder -contains $_.Name }) + @($svcs | Where-Object { $priorityOrder -notcontains $_.Name });
        $svcItems = @();
        $skippedSvcs = @();
        foreach ($s in $ordered) {
            $name = $s.Name;
            $regPath = "HKLM:\SYSTEM\CurrentControlSet\Services\$name";
            $props = Get-ItemProperty -Path $regPath -ErrorAction SilentlyContinue;
            if ($null -eq $props -or $null -eq $props.Start) {
                $skippedSvcs += $name;
                continue;
            }
            $startVal = [int]$props.Start;
            $delayedVal = if ($null -ne $props.DelayedAutostart -and [int]$props.DelayedAutostart -ne 0) { 1 } else { 0 };
            $runningVal = if ($s.State -eq 'Running') { 1 } else { 0 };
            $svcItems += "$name=$startVal`:$delayedVal`:$runningVal";
        }

        $runEntries = @();
        $runSpecs = @(
            @{ ps = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'; root = [Microsoft.Win32.Registry]::LocalMachine; sub = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Run' },
            @{ ps = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run'; root = [Microsoft.Win32.Registry]::LocalMachine; sub = 'SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run' },
            @{ ps = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'; root = [Microsoft.Win32.Registry]::CurrentUser; sub = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Run' }
        );
        foreach ($spec in $runSpecs) {
            try {
                $rk = $spec.root.OpenSubKey($spec.sub, $false);
                if ($rk) {
                    foreach ($vn in $rk.GetValueNames()) {
                        $vk = $rk.GetValueKind($vn);
                        if ($vk -eq [Microsoft.Win32.RegistryValueKind]::String -or $vk -eq [Microsoft.Win32.RegistryValueKind]::ExpandString) {
                            $rawVal = [string]$rk.GetValue($vn, '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames);
                            if ($rawVal -match $oemRegex) {
                                $kindStr = if ($vk -eq [Microsoft.Win32.RegistryValueKind]::ExpandString) { 'ExpandString' } else { 'String' };
                                $runEntries += [pscustomobject]@{ key = $spec.ps; name = $vn; value = $rawVal; kind = $kindStr };
                            }
                        }
                    }
                    $rk.Close();
                }
            } catch { throw }
        }

        Write-Output ("SVCS=" + ($svcItems -join ';'));
        if ($skippedSvcs.Count -gt 0) {
            Write-Output ("SKIP_SVCS=" + ($skippedSvcs -join ';'));
        }
        Write-Output ("TASKS=" + ($tasks -join ';'));
        if ($runEntries.Count -gt 0) {
            Write-Output ("RUNJSON=" + ($runEntries | ConvertTo-Json -Compress));
        }
    "#;
    let capture_out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            ps_capture,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let mut captured = OemSnapshot::default();
    match capture_out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines() {
                let line = line.trim();
                if let Some(svcs) = line.strip_prefix("SVCS=") {
                    if !svcs.is_empty() {
                        captured.services = svcs.to_string();
                    }
                } else if let Some(skipped) = line.strip_prefix("SKIP_SVCS=") {
                    if !skipped.is_empty() {
                        return Err(format!("Unreadable OEM service configuration: {skipped}"));
                    }
                } else if let Some(tasks) = line.strip_prefix("TASKS=") {
                    if !tasks.is_empty() {
                        captured.tasks = tasks.to_string();
                    }
                } else if let Some(run_json) = line.strip_prefix("RUNJSON=") {
                    captured.run_json = if run_json.starts_with('{') {
                        format!("[{run_json}]")
                    } else {
                        run_json.to_string()
                    };
                }
            }
        }
        Ok(o) => return Err(format!("OEM snapshot failed: {}", o.status)),
        Err(e) => return Err(format!("Cannot capture OEM configuration: {e}")),
    }

    if !captured.run_json.is_empty() {
        serde_json::from_str::<Vec<SavedRunEntry>>(&captured.run_json)
            .map_err(|e| format!("OEM Run snapshot is invalid: {e}"))?;
    }
    // Phase 2: persist & verify snapshot in HKCU BEFORE changing any service, task, or Run entry.
    // Reading via `read_oem_snapshot_key` preserves earliest un-restored entries from HSuperRollback.
    if let Err(e) = persist_and_verify_oem_snapshot(&captured, read_oem_snapshot_key, |k, v| {
        registry::write_hkcu_string(registry::H_SUPER_KEY, k, v)
    }) {
        return Err(format!("Aborting OEM disable: {e}"));
    }

    // Phase 3: apply changes strictly for the captured items + terminate OEM processes.
    let svc_names: Vec<String> = captured
        .services
        .split(';')
        .filter_map(|e| parse_saved_service_state(e).map(|s| s.name.to_string()))
        .collect();
    let task_names: Vec<String> = captured
        .tasks
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let run_items: Vec<SavedRunEntry> = if captured.run_json.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&captured.run_json).unwrap_or_default()
    };
    let plan_json = serde_json::json!({
        "svcs": svc_names,
        "tasks": task_names,
        "runs": run_items,
    })
    .to_string();
    let b64 = base64_encode_utf16(&plan_json);
    let ps_apply = format!(
        "$plan = ConvertFrom-Json ([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{b64}'))); \
         foreach ($full in $plan.tasks) {{ \
           $idx = $full.LastIndexOf('\\'); \
           if ($idx -ge 0) {{ \
             Disable-ScheduledTask -TaskPath $full.Substring(0, $idx + 1) -TaskName $full.Substring($idx + 1) -ErrorAction Stop | Out-Null; \
           }} \
         }}; \
         foreach ($name in $plan.svcs) {{ \
           sc.exe config \"$name\" start= disabled | Out-Null; if ($LASTEXITCODE -ne 0) {{ exit 1 }}; \
         }}; \
         foreach ($name in $plan.svcs) {{ \
           sc.exe stop \"$name\" | Out-Null; if ($LASTEXITCODE -notin @(0,1062)) {{ exit 1 }}; \
         }}; \
         foreach ($r in $plan.runs) {{ \
           if ($r.key -and $r.name) {{ \
             Remove-ItemProperty -Path $r.key -Name $r.name -ErrorAction Stop; \
           }} \
         }}; \
         $killed = @(); \
         Get-Process -ErrorAction SilentlyContinue | Where-Object {{ \
           $_.ProcessName -ne 'HSuper' -and $_.ProcessName -ne 'h-super' -and \
           $_.ProcessName -notmatch '(?i)^(qaxdefender|QAXDefenderHelper|QaxEngManager|BaeHelper|QesSelfProtectRules|trantorAgent|logagent)' -and ( \
             $_.ProcessName -match '(?i)^(OSD_Daemon|OSDServer|MBAMainService|MBAProcessWatcher|MBAMessageCenter|MBAOSD|MateBookService|HnServiceMonitor|PCManager|HwOsd|HuaweiPCManager|HonorPCManager)' -or \
             ($_.Path -and $_.Path -match '(?i)\\\\(Huawei|HONOR)\\\\(PCManager|OSD|HonorPCManager|HuaweiPCManager)') \
           ) \
         }} | ForEach-Object {{ \
           $killed += \"$($_.ProcessName)($($_.Id))\"; \
           Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue; \
         }}; \
         Write-Output ('KILLED=' + ($killed -join ';'));"
    );
    match std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &ps_apply,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines() {
                if let Some(killed) = line.trim().strip_prefix("KILLED=") {
                    if !killed.is_empty() {
                        install_log(&format!("Killed OEM processes: {killed}"));
                    }
                }
            }
            install_log(&format!(
                "OEM disable apply exited with {:?} (svcs={}, tasks={}, runs={})",
                o.status.code(),
                svc_names.len(),
                task_names.len(),
                run_items.len()
            ));
            if o.status.success() {
                Ok(())
            } else {
                Err(format!(
                    "OEM disable incomplete ({}). Recovery data retained.",
                    o.status
                ))
            }
        }
        Err(e) => Err(format!("Failed to execute OEM disable apply script: {e}")),
    }
}

fn base64_encode_utf16(s: &str) -> String {
    const LUT: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        out.push(LUT[b0 >> 2] as char);
        out.push(LUT[((b0 & 3) << 4) | (b1 >> 4)] as char);
        out.push(if chunk.len() > 1 {
            LUT[((b1 & 0xf) << 2) | (b2 >> 6)] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            LUT[b2 & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

fn is_installed_running() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};
    let name: Vec<u16> = "Local\\HSuperSingleInstance"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        match OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(name.as_ptr()),
        ) {
            Ok(h) if !h.is_invalid() => {
                let _ = CloseHandle(h);
                true
            }
            _ => false,
        }
    }
}

pub fn launch_installed() {
    // Prefer starting through the elevated Scheduled Task (admin rights, zero UAC prompt)
    if autostart::try_run_task() {
        // Verify via process list (works across UAC integrity levels, unlike OpenEventW)
        for _ in 0..14 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if is_installed_running() {
                return;
            }
        }
    }
    let dst = installed_exe();
    if !dst.exists() {
        return;
    }
    // Fallback: start elevated via ShellExecuteW("runas"), or plain spawn if declined
    let exe_w: Vec<u16> = dst
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let verb_w: Vec<u16> = "runas".encode_utf16().chain(Some(0)).collect();
    let h = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::PCWSTR(verb_w.as_ptr()),
            windows::core::PCWSTR(exe_w.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if (h.0 as isize) <= 32 {
        let _ = std::process::Command::new(&dst).spawn();
    }
}

fn cleanup_script(retired: &Path) -> String {
    // Only the renamed executable belongs to this removal. In particular, never
    // recursively delete Backups, Metrics or files created by a subsequent install.
    let path = retired.to_string_lossy().replace('\'', "''");
    format!(
        "$file='{path}'; $i=0; \
         for (;;) {{ \
           try {{ Remove-Item -LiteralPath $file -Force -ErrorAction Stop; exit 0 }} \
           catch [System.Management.Automation.ItemNotFoundException] {{ exit 0 }} \
           catch {{ if ($i++ -ge 600) {{ exit 1 }}; Start-Sleep -Milliseconds 500 }} \
         }}"
    )
}

fn retire_installed_exe(
    exe: &Path,
    schedule: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let retired = exe.with_extension(format!("exe.{}.removing", std::process::id()));
    std::fs::rename(exe, &retired).map_err(|e| format!("Cannot retire installed EXE: {e}"))?;
    if let Err(e) = schedule(&retired) {
        std::fs::rename(&retired, exe)
            .map_err(|r| format!("{e}. Cannot restore {}: {r}", retired.display()))?;
        return Err(e);
    }
    Ok(())
}

pub fn uninstall_local(keep_settings: bool, reset_charge_limit: bool) -> Result<(), String> {
    let _maintenance =
        crate::native::win32::SingleInstanceGuard::acquire("Local\\HSuperMaintenance")
            .ok_or("Another installation or removal is in progress")?;
    remove_after_restore(
        stop_tray,
        crate::features::power_tuning::restore_for_uninstall,
        || finish_uninstall(keep_settings, reset_charge_limit),
    )
}

fn remove_after_restore<G>(
    stop: impl FnOnce() -> Result<G, String>,
    restore_power: impl FnOnce() -> Result<(), String>,
    remove: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let _tray_guard = stop()?;
    restore_power().map_err(|e| format!("Power restoration incomplete. Settings retained: {e}"))?;
    remove()
}

fn finish_uninstall(keep_settings: bool, reset_charge_limit: bool) -> Result<(), String> {
    crate::features::keyboard_light::restore_for_uninstall()?;
    if reset_charge_limit {
        charge_limit::apply_preset("Off")?;
        registry::write_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once", None)?;
    } else if registry::try_read_hkcu_dword(registry::H_SUPER_KEY, "Charge.Once")?.unwrap_or(0) != 0
    {
        charge_limit::set_charge_once(false, false)?;
    }
    if let Err(e) = set_osd_server_enabled(true) {
        persist_rollback_entries_with(
            read_oem_snapshot_key("Setup.DisabledOemServices").as_deref(),
            read_oem_snapshot_key("Setup.DisabledOemTasks").as_deref(),
            read_oem_snapshot_key("Setup.DisabledOemRun").as_deref(),
            |k, v| registry::write_hkcu_string(ROLLBACK_KEY, k, Some(v)),
        )?;
        return Err(e);
    }
    autostart::set_enabled(false)?;
    crate::features::metrics::clear_hwinfo_sensors();
    retire_installed_exe(&installed_exe(), |retired| {
        std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &cleanup_script(retired),
            ])
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not schedule executable cleanup: {e}"))
    })?;
    remove_start_menu_shortcut()?;
    remove_uninstall_entry()?;
    if !keep_settings {
        registry::try_delete_hkcu_tree(registry::H_SUPER_KEY)?;
    }
    let _ = std::fs::remove_file(install_dir().join("HSuper.exe.old"));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("HSuperDrivers"));
    Ok(())
}

fn register_uninstall_entry(exe: &Path) -> Result<(), String> {
    let exe_str = exe.to_string_lossy().to_string();
    let dir_str = install_dir().to_string_lossy().to_string();
    let version = env!("CARGO_PKG_VERSION");

    for (name, val) in [
        ("DisplayName", "H-Super"),
        ("DisplayVersion", version),
        ("Publisher", "H-Super"),
        ("InstallLocation", &dir_str),
        ("DisplayIcon", &exe_str),
        ("UninstallString", &format!("\"{exe_str}\" --uninstall-ui")),
    ] {
        let status = std::process::Command::new("reg")
            .args([
                "add",
                &format!(r"HKLM\{UNINSTALL_KEY}"),
                "/v",
                name,
                "/t",
                "REG_SZ",
                "/d",
                val,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("Failed to register uninstall entry {name}"));
        }
    }
    Ok(())
}

fn remove_uninstall_entry() -> Result<(), String> {
    if !registry::has_hklm_key(UNINSTALL_KEY) {
        return Ok(());
    }
    let status = std::process::Command::new("reg")
        .args(["delete", &format!(r"HKLM\{UNINSTALL_KEY}"), "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Could not remove the Windows uninstall entry".into());
    }
    Ok(())
}

fn shortcut_path() -> PathBuf {
    let pd = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
    PathBuf::from(pd)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("H-Super.lnk")
}

fn create_start_menu_shortcut(exe: &Path) -> Result<(), String> {
    let lnk = shortcut_path().to_string_lossy().to_string();
    let target = exe.to_string_lossy().to_string();
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk}');$s.TargetPath='{target}';$s.Save()"
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() || !shortcut_path().is_file() {
        return Err("Failed to create Start menu shortcut".into());
    }
    Ok(())
}

fn remove_start_menu_shortcut() -> Result<(), String> {
    let remove = |path: PathBuf| match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot remove {}: {e}", path.display())),
    };
    remove(shortcut_path())?;
    if let Ok(appdata) = std::env::var("APPDATA") {
        let user_lnk = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("H-Super.lnk");
        remove(user_lnk)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maintenance_guard_blocks_restart_and_releases_after_drop() {
        use crate::native::win32::{is_single_instance_running, SingleInstanceGuard};
        let name = format!("Local\\HSuperTestMaintenance_{}", std::process::id());
        let guard = SingleInstanceGuard::acquire(&name).unwrap();
        assert!(is_single_instance_running(&name));
        assert!(SingleInstanceGuard::acquire(&name).is_none());
        drop(guard);
        assert!(!is_single_instance_running(&name));
        assert!(SingleInstanceGuard::acquire(&name).is_some());
    }

    #[test]
    fn removal_waits_for_tray_and_successful_power_restore() {
        use crate::features::power_tuning::{TurboCoordinator, TurboSide};
        assert!(remove_after_restore(
            || Err::<(), _>("busy".into()),
            || panic!("tray still active"),
            || panic!("removed")
        )
        .is_err());
        for connected in [true, false] {
            let mut coordinator = TurboCoordinator::default();
            let base_ac = TurboSide::uniform(2, 2700);
            let base_dc = TurboSide::uniform(4, 1900);
            coordinator.ensure_baseline("scheme", base_ac, base_dc);
            let mut live = if connected {
                (TurboSide::uniform(2, 3600), TurboSide::uniform(2, 3600))
            } else {
                (base_ac, TurboSide::uniform(0, 0))
            };
            let mut removed = false;
            for fail in [true, false] {
                let result = remove_after_restore(
                    || Ok(()),
                    || {
                        coordinator.reconcile_all(
                            Some("scheme"),
                            None,
                            |_| Ok(()),
                            |_, ac, dc| {
                                if fail {
                                    return Err("denied".into());
                                }
                                live = (ac, dc);
                                Ok(())
                            },
                        )
                    },
                    || {
                        removed = true;
                        Ok(())
                    },
                );
                assert_eq!(result.is_err(), fail);
                assert_eq!(removed, !fail);
                assert_eq!(coordinator.baselines.is_empty(), !fail);
            }
            assert_eq!(live, (base_ac, base_dc));
        }
    }

    #[test]
    fn install_keeps_selected_compatibility_across_updates() {
        for initial in ["full", "auto", "yield"] {
            let mode = compat_after_install(initial, true);
            assert_eq!(mode, "full");
            assert_eq!(compat_after_install(mode, mode == "full"), "full");
        }
        assert_eq!(compat_after_install("full", false), "auto");
        assert_eq!(compat_after_install("yield", false), "yield");
    }

    #[test]
    fn failed_updates_and_cleanup_keep_working_copy_and_backups() {
        let dir = std::env::temp_dir().join(format!("hsuper-update-test-{}", std::process::id()));
        let backups = dir.join("Backups/Drivers");
        std::fs::create_dir_all(&backups).unwrap();
        let backup = backups.join("test.inf");
        let exe = dir.join("HSuper.exe");
        let src = dir.join("update");
        std::fs::write(&backup, b"saved").unwrap();
        std::fs::write(&exe, b"working").unwrap();
        std::fs::write(&src, b"complete").unwrap();
        for failure in ["copy", "short", "rename", "none"] {
            let res = replace_exe_with(
                &src,
                &exe,
                |a, b| match failure {
                    "copy" => Err(std::io::Error::other("disk full")),
                    "short" => std::fs::write(b, b"bad").map(|_| 3),
                    _ => std::fs::copy(a, b),
                },
                |a, b| {
                    if failure == "rename" {
                        Err(std::io::Error::other("locked"))
                    } else {
                        std::fs::rename(a, b)
                    }
                },
            );
            assert_eq!(res.is_ok(), failure == "none");
            let expected: &[u8] = if res.is_ok() { b"complete" } else { b"working" };
            assert_eq!(std::fs::read(&exe).unwrap(), expected);
        }
        assert!(retire_installed_exe(&exe, |_| Err("spawn".into())).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"complete");
        retire_installed_exe(&exe, |retired| {
            let script = cleanup_script(retired);
            assert!(!script.contains("-Recurse"));
            assert!(script.contains(".removing"));
            std::fs::remove_file(retired).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(backup).unwrap(), b"saved");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn matches_oem_service_policy(name: &str, display_name: &str, path: &str) -> bool {
        let lower_name = name.to_ascii_lowercase();
        if lower_name == "hsuper" || lower_name == "hns" || lower_name.contains("hisuite") {
            return false;
        }
        const KNOWN: &[&str] = &[
            "osdserver",
            "osdservice",
            "mbamainservice",
            "matebookservice",
            "hwosdservice",
            "hnservicemonitor",
            "hwpccoreservice",
            "hiviewservice",
            "lcd_service",
            "guardservice",
            "huntercampservice",
            "hwmbservice",
            "hwpcmanager",
            "hnpcmanager",
        ];
        if KNOWN.contains(&lower_name.as_str()) {
            return true;
        }
        let prefixes = [
            "huawei",
            "honor",
            "hwosd",
            "mbamain",
            "matebook",
            "pcmanager",
            "osdserver",
            "osdservice",
            "hnbasic",
            "hnservice",
        ];
        if prefixes.iter().any(|p| lower_name.starts_with(p)) {
            return true;
        }
        let lower_disp = display_name.to_ascii_lowercase();
        let disp_prefixes = [
            "huawei",
            "honor",
            "matebook",
            "magicbook",
            "pc manager",
            "osd ",
        ];
        if disp_prefixes.iter().any(|p| lower_disp.starts_with(p)) {
            return true;
        }
        let lower_path = path.to_ascii_lowercase();
        lower_path.contains(r"\huawei\pcmanager")
            || lower_path.contains(r"\honor\pcmanager")
            || lower_path.contains(r"\huawei\osd")
            || lower_path.contains(r"\honor\osd")
    }

    #[test]
    fn oem_service_policy_protects_hsuper_hns_and_hisuite() {
        assert!(!matches_oem_service_policy(
            "HSuper",
            "H-Super",
            r"C:\Program Files\HSuper\HSuper.exe"
        ));
        assert!(!matches_oem_service_policy(
            "hns",
            "Host Network Service",
            r"C:\Windows\System32\svchost.exe"
        ));
        assert!(!matches_oem_service_policy(
            "HiSuiteService",
            "Huawei HiSuite",
            r"C:\Program Files\HiSuite\HiSuite.exe"
        ));
        assert!(!matches_oem_service_policy(
            "Spooler",
            "Print Spooler",
            r"C:\Windows\System32\spoolsv.exe"
        ));
    }

    #[test]
    fn oem_service_policy_catches_all_honor_and_huawei_pc_manager_services() {
        for svc in [
            "OSDServer",
            "MBAMainService",
            "HwPCCoreService",
            "HiviewService",
            "LCD_Service",
            "GuardService",
            "HunterCampService",
            "HonorPCManagerService",
        ] {
            assert!(
                matches_oem_service_policy(svc, svc, ""),
                "Expected OEM service {svc} to be matched"
            );
        }
        assert!(matches_oem_service_policy(
            "CustomSvc",
            "Custom",
            r"C:\Program Files\Huawei\PCManager\helper.exe"
        ));
    }

    #[test]
    fn install_paths_use_hsuper_naming() {
        assert!(installed_exe().ends_with(r"HSuper\HSuper.exe"));
        assert!(shortcut_path().ends_with("H-Super.lnk"));
    }

    #[test]
    fn parses_saved_oem_service_start_states() {
        assert_eq!(
            parse_saved_service_entry("MBAMainService=2:0"),
            Some(("MBAMainService", "auto"))
        );
        assert_eq!(
            parse_saved_service_entry("GuardService=2:1"),
            Some(("GuardService", "delayed-auto"))
        );
        assert_eq!(
            parse_saved_service_entry("HnUpdateService=3:0"),
            Some(("HnUpdateService", "demand"))
        );
        assert_eq!(
            parse_saved_service_entry("OldDisabled=4:0"),
            Some(("OldDisabled", "disabled"))
        );
        assert_eq!(
            parse_saved_service_entry("OSDServer"),
            Some(("OSDServer", "auto"))
        );
        assert_eq!(parse_saved_service_entry("   "), None);
    }

    #[test]
    fn merges_oem_snapshots_without_overwriting_original_states() {
        let first =
            merge_saved_service_entries(None, "MBAMainService=2:0;GuardService=3:0;OldSvc=4:0");
        let second = merge_saved_service_entries(
            Some(&first),
            "MBAMainService=4:0;GuardService=4:0;NewSvc=2:1",
        );
        assert_eq!(
            second,
            "MBAMainService=2:0;GuardService=3:0;OldSvc=4:0;NewSvc=2:1"
        );

        let tasks1 = merge_semicolon_items(None, r"\HONOR\TaskA;\HONOR\TaskB");
        let tasks2 = merge_semicolon_items(Some(&tasks1), r"\honor\taska;\HONOR\TaskC");
        assert_eq!(tasks2, r"\HONOR\TaskA;\HONOR\TaskB;\HONOR\TaskC");

        let run1 = merge_saved_run_entries(
            None,
            r#"[{"key":"HKCU:\\Run","name":"PCMan","value":"a.exe"}]"#,
        );
        let run2 = merge_saved_run_entries(
            Some(&run1),
            r#"[{"key":"HKCU:\\Run","name":"PCMan","value":"changed.exe"},{"key":"HKLM:\\Run","name":"OSD","value":"b.exe"}]"#,
        );
        let parsed: Vec<SavedRunEntry> = serde_json::from_str(&run2).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].value, "a.exe");
        assert_eq!(parsed[1].name, "OSD");
    }

    #[test]
    fn encodes_utf16le_base64_and_merges_malformed_run_json_safely() {
        // "AB" in UTF-16LE = [0x41, 0x00, 0x42, 0x00] -> "QQBCAA=="
        assert_eq!(base64_encode_utf16("AB"), "QQBCAA==");
        assert_eq!(base64_encode_utf16(""), "");
        // Cyrillic & quotes encode to valid padded base64 (multiple of 4)
        let encoded = base64_encode_utf16(r#"C:\Program Files\HONOR\Тест "1".exe"#);
        assert_eq!(encoded.len() % 4, 0);
        assert!(encoded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')));

        // Malformed existing JSON falls back cleanly without panicking
        let merged = merge_saved_run_entries(
            Some("not-valid-json"),
            r#"[{"key":"HKCU:\\Run","name":"PCMan","value":"a.exe"}]"#,
        );
        let parsed: Vec<SavedRunEntry> = serde_json::from_str(&merged).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "PCMan");

        // Case-insensitive dedup keeps original entry
        let merged2 = merge_saved_run_entries(
            Some(&merged),
            r#"[{"key":"hkcu:\\run","name":"pcman","value":"override.exe"}]"#,
        );
        let parsed2: Vec<SavedRunEntry> = serde_json::from_str(&merged2).unwrap();
        assert_eq!(parsed2.len(), 1);
        assert_eq!(parsed2[0].value, "a.exe");
    }

    #[test]
    fn restores_only_running_services_retains_failures_and_verifies_snapshot_before_mutation() {
        // Manual stopped service (3:0:0) must be configured as demand and NOT started;
        // manual running service (3:0:1) must be started; failed service is retained.
        let mut started: Vec<String> = Vec::new();
        let failed_svcs = restore_services_with(
            "ManualStopped=3:0:0;ManualRunning=3:0:1;BrokenSvc=2:0:1;LegacyManual=3:0",
            |svc, _mode| svc != "BrokenSvc",
            |svc| {
                started.push(svc.to_string());
                true
            },
        );
        assert_eq!(started, vec!["ManualRunning".to_string()]);
        assert_eq!(failed_svcs, vec!["BrokenSvc=2:0:1".to_string()]);

        // Partial task restore retains only failed task
        let failed_tasks =
            restore_tasks_with(r"\HONOR\TaskOk;\HONOR\TaskFail", |t| t == r"\HONOR\TaskOk");
        assert_eq!(failed_tasks, vec![r"\HONOR\TaskFail".to_string()]);

        // Partial Run restore preserves ExpandString kind and retains failed entry
        let run_json = r#"[{"key":"HKCU:\\Run","name":"Ok","value":"%ProgramFiles%\\a.exe","kind":"ExpandString"},{"key":"HKLM:\\Run","name":"Fail","value":"b.exe","kind":"String"}]"#;
        let mut observed_kind = String::new();
        let failed_runs = restore_run_entries_with(run_json, |e| {
            if e.name == "Ok" {
                observed_kind = e.kind.clone();
                true
            } else {
                false
            }
        });
        assert_eq!(observed_kind, "ExpandString");
        assert_eq!(failed_runs.len(), 1);
        assert_eq!(failed_runs[0].name, "Fail");

        // Snapshot persistence verification: succeeds across two consecutive updates without losing original state
        let store = std::cell::RefCell::new(std::collections::BTreeMap::<String, String>::new());
        let first = OemSnapshot {
            services: "MBAMainService=2:0:1;GuardService=3:0:0".into(),
            tasks: r"\HONOR\T1".into(),
            run_json: r#"[{"key":"HKCU:\\Run","name":"A","value":"a.exe","kind":"String"}]"#.into(),
        };
        persist_and_verify_oem_snapshot(
            &first,
            |k| store.borrow().get(k).cloned(),
            |k, v| {
                let mut m = store.borrow_mut();
                if let Some(s) = v {
                    m.insert(k.to_string(), s.to_string());
                } else {
                    m.remove(k);
                }
                Ok(())
            },
        )
        .unwrap();
        let second = OemSnapshot {
            services: "MBAMainService=4:0:0;GuardService=4:0:0;NewSvc=2:1:1".into(),
            tasks: r"\HONOR\T1;\HONOR\T2".into(),
            run_json: String::new(),
        };
        persist_and_verify_oem_snapshot(
            &second,
            |k| store.borrow().get(k).cloned(),
            |k, v| {
                if let Some(s) = v {
                    store.borrow_mut().insert(k.to_string(), s.to_string());
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            store
                .borrow()
                .get("Setup.DisabledOemServices")
                .map(String::as_str),
            Some("MBAMainService=2:0:1;GuardService=3:0:0;NewSvc=2:1:1")
        );

        // If persistence read-back verification fails, error is returned so caller aborts before mutating system
        let err = persist_and_verify_oem_snapshot(&first, |_| None, |_, _| Ok(()));
        assert!(err.is_err());

        // Rollback separation: persists surviving entries cleanly, or errors so caller skips deleting HSuper key
        let mut rb = std::collections::BTreeMap::<String, String>::new();
        assert_eq!(
            persist_rollback_entries_with(Some("SvcA=2:0:1"), None, Some("[]"), |k, v| {
                rb.insert(k.to_string(), v.to_string());
                Ok(())
            }),
            Ok(true)
        );
        assert_eq!(
            rb.get("Setup.DisabledOemServices").map(String::as_str),
            Some("SvcA=2:0:1")
        );
        assert!(
            persist_rollback_entries_with(Some("SvcA=2:0:1"), None, None, |_, _| Err(
                "denied".into()
            ))
            .is_err()
        );

        // Full chain: failed restore -> settings deleted (only HSuperRollback has SvcA=2:0:1)
        // -> reinstall captures disabled SvcA=4:0:0 -> merge prioritizes earliest HSuperRollback
        // -> final restore sets SvcA back to auto and starts it.
        let primary_after_reinstall = merge_oem_key_rollback_first(
            "Setup.DisabledOemServices",
            Some("SvcA=2:0:1"),
            Some("SvcA=4:0:0"),
        )
        .unwrap();
        assert_eq!(primary_after_reinstall, "SvcA=2:0:1");
        let mut cfg_mode = String::new();
        let mut was_started = false;
        let final_failed = restore_services_with(
            &primary_after_reinstall,
            |_svc, mode| {
                cfg_mode = mode.to_string();
                true
            },
            |_svc| {
                was_started = true;
                true
            },
        );
        assert!(final_failed.is_empty());
        assert_eq!(cfg_mode, "auto");
        assert!(was_started);
    }
}
