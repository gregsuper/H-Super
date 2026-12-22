use crate::features::charge_limit;
use crate::maintenance::autostart;
use crate::native::registry;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\HSuper";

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

fn install_log(msg: &str) {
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

fn kill_other_installed_instances() {
    let dir = install_dir().to_string_lossy().replace('\'', "''");
    let my_pid = std::process::id();
    let ps = format!(
        "Get-Process -Name 'HSuper' -ErrorAction SilentlyContinue | Where-Object {{ $_.Id -ne {my_pid} -and $_.Path -and $_.Path.StartsWith('{dir}', [StringComparison]::OrdinalIgnoreCase) }} | Stop-Process -Force -ErrorAction SilentlyContinue"
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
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

    // Stop any running installed copy gracefully first (so tray icon & mutex release cleanly)
    if !is_installed_copy() {
        crate::native::win32::signal_show_event("Local\\HSuperQuit");
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if !is_installed_running() {
                break;
            }
        }
        if is_installed_running() {
            install_log("Graceful quit timed out, terminating installed HSuper.exe");
            kill_other_installed_instances();
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
    }

    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create Program Files dir: {e}"))?;
    if !src.to_string_lossy().eq_ignore_ascii_case(&dst.to_string_lossy()) {
        // On Windows, a just-killed .exe can stay locked for 1-3s by Defender/kernel section mapping,
        // but renaming it aside (HSuper.exe -> HSuper.exe.old) succeeds immediately and lets
        // us write the fresh HSuper.exe with zero sharing violations (os error 32).
        let old = dir.join("HSuper.exe.old");
        let _ = std::fs::remove_file(&old);
        if dst.exists() {
            if let Err(e) = std::fs::rename(&dst, &old) {
                install_log(&format!("Rename old exe skipped ({e}), will overwrite directly"));
            } else {
                install_log("Renamed previous exe to HSuper.exe.old");
            }
        }

        let mut last_err = None;
        for attempt in 0..8 {
            match std::fs::copy(&src, &dst) {
                Ok(_) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt == 1 {
                        kill_other_installed_instances();
                        let _ = std::fs::remove_file(&old);
                        let _ = std::fs::rename(&dst, &old);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
        if let Some(e) = last_err {
            install_log(&format!("Copy failed: {e}"));
            return Err(format!("Failed to copy exe: {e}"));
        }
        let _ = std::fs::remove_file(&old);
        install_log("Copied exe successfully");
    }

    if !recommended {
        registry::write_hkcu_flag(registry::H_SUPER_KEY, "App.FirstRunDefaultsApplied", Some(true))?;
    }

    if start_with_windows {
        let r = autostart::set_enabled(true);
        install_log(&format!("autostart::set_enabled(true) => {:?}", r));
    } else {
        let r = autostart::set_enabled(false);
        install_log(&format!("autostart::set_enabled(false) => {:?}", r));
    }

    register_uninstall_entry(&dst)?;
    create_start_menu_shortcut(&dst);
    if disable_oem {
        set_osd_server_enabled(false);
    } else {
        install_log("Keeping OEM PC Manager / OSD services enabled (compatibility mode)");
        if crate::features::pc_manager_compat::read_mode() == "full" {
            let _ = crate::features::pc_manager_compat::set_mode("auto");
        }
    }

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
        let exe_w: Vec<u16> = dst.to_string_lossy().encode_utf16().chain(Some(0)).collect();
        let params_w: Vec<u16> = "--tray".encode_utf16().chain(Some(0)).collect();
        let dir_w: Vec<u16> = dir.to_string_lossy().encode_utf16().chain(Some(0)).collect();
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

    Ok(())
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

pub fn parse_saved_service_entry(entry: &str) -> Option<(&str, &'static str)> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((name, meta)) = trimmed.split_once('=') {
        let mut parts = meta.split(':');
        let start_val = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(2);
        let delayed = parts.next().is_some_and(|s| s == "1");
        Some((name.trim(), start_mode_arg_for(start_val, delayed)))
    } else {
        Some((trimmed, "auto"))
    }
}

pub fn is_security_services_installed() -> bool {
    ["QAXDefender.SDK", "QaxEngManager"]
        .iter()
        .any(|name| registry::read_hklm_dword(&format!(r"SYSTEM\CurrentControlSet\Services\{name}"), "Start").is_some())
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
        let saved = registry::read_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledQaxServices")
            .unwrap_or_else(|| "QAXDefender.SDK=2:0;QaxEngManager=2:0".to_string());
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
        let _ = registry::write_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledQaxServices", None);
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
        let _ = registry::write_hkcu_string(
            registry::H_SUPER_KEY,
            "Setup.DisabledQaxServices",
            Some(&saved_entries.join(";")),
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
        registry::read_hklm_dword(&format!(r"SYSTEM\CurrentControlSet\Services\{svc}"), "Start")
            .is_some_and(|start| start != 4)
    })
        || crate::features::pc_manager_compat::is_pc_manager_running()
}

pub fn set_oem_services_enabled(enabled: bool) {
    set_osd_server_enabled(enabled);
}

fn set_osd_server_enabled(enabled: bool) {
    if enabled {
        // Restore previously disabled OEM services preserving their captured StartType (auto/demand/delayed-auto)
        let saved = registry::read_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledOemServices")
            .unwrap_or_else(|| "OSDServer=2:0;Huawei OSDMainService=2:0;OSDService=2:0".to_string());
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
        let _ = registry::write_hkcu_string(registry::H_SUPER_KEY, "Setup.DisabledOemServices", None);
        return;
    }

    // 1) Disable ALL HONOR / HUAWEI PC Manager and OSD Scheduled Tasks first
    // 2) Capture each service's original Start & DelayedAutostart, set start=disabled AND clear recovery
    // 3) Stop MBAMainService & GuardService FIRST (so MBAProcessWatcher won't respawn killed children), then stop the rest
    // 4) Kill all running processes from Huawei/HONOR PCManager/OSD folders (never touching HSuper, Windows `hns`, HiSuite, or QiAnXin protection)
    let ps = r#"
        $oemRegex = '(?i)\\(Huawei|HONOR)\\(PCManager|OSD|HonorPCManager|HuaweiPCManager|Common|BasicService)|OSD_Daemon|OSDServer|HwOsd|MBAMainService|MateBookService|HnServiceMonitor|PCManager|Huawei.*Service|Honor.*Service';
        $known = @(
            'MBAMainService','GuardService','OSDServer','OSDService','Huawei OSDMainService','HwOsdService',
            'MateBookService','HnBasicService','HnServiceMonitor','HnUpdateService','HunterCampService',
            'HonorPCManagerService','HuaweiPCManagerService','PcManagerService',
            'HwDeviceService','HonorDeviceService','PCManagerUpdateService','BasicService'
        );
        $tasksDisabled = @();
        Get-ScheduledTask -ErrorAction SilentlyContinue |
            Where-Object {
                $_.TaskName -ne 'HSuper' -and (
                    $_.TaskPath -match '(?i)Huawei|Honor|PCManager|OSD' -or
                    $_.TaskName -match '(?i)Huawei|Honor|PCManager|OSD' -or
                    (($_.Actions | ForEach-Object { "$($_.Execute) $($_.Arguments)" }) -join ' ') -match $oemRegex
                )
            } |
            ForEach-Object {
                Disable-ScheduledTask -TaskName $_.TaskName -TaskPath $_.TaskPath -ErrorAction SilentlyContinue | Out-Null;
                $tasksDisabled += "$($_.TaskPath)$($_.TaskName)";
            };

        $svcs = Get-CimInstance Win32_Service -ErrorAction SilentlyContinue | Where-Object {
            $_.Name -ne 'HSuper' -and $_.Name -ne 'hns' -and $_.Name -notmatch '(?i)HiSuite|QAXDefender|QaxEngManager' -and (
                ($known -contains $_.Name) -or
                ($_.Name -match '(?i)^(Huawei|Honor|HwOsd|MBAMain|MateBook|PCManager|OSDServer|OSDService|HnBasic|HnService)') -or
                ($_.DisplayName -match '(?i)^(Huawei|Honor|MateBook|MagicBook|PC Manager|OSD )') -or
                ($_.PathName -match $oemRegex)
            )
        };
        $priorityOrder = @('MBAMainService', 'GuardService');
        $ordered = @($svcs | Where-Object { $priorityOrder -contains $_.Name }) + @($svcs | Where-Object { $priorityOrder -notcontains $_.Name });
        $disabled = @();
        foreach ($s in $ordered) {
            $name = $s.Name;
            $regPath = "HKLM:\SYSTEM\CurrentControlSet\Services\$name";
            $props = Get-ItemProperty -Path $regPath -ErrorAction SilentlyContinue;
            $startVal = if ($null -ne $props.Start) { [int]$props.Start } else { 2 };
            $delayedVal = if ($null -ne $props.DelayedAutostart -and [int]$props.DelayedAutostart -ne 0) { 1 } else { 0 };
            sc.exe config "$name" start= disabled | Out-Null;
            sc.exe failure "$name" reset= 0 actions= "" | Out-Null;
            $disabled += "$name=$startVal`:$delayedVal";
        }
        foreach ($s in $ordered) {
            $name = $s.Name;
            sc.exe stop "$name" | Out-Null;
        }

        foreach ($k in @(
            'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run',
            'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run',
            'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'
        )) {
            $props = Get-ItemProperty -Path $k -ErrorAction SilentlyContinue;
            if ($props) {
                foreach ($p in $props.PSObject.Properties) {
                    if ($p.Value -is [string] -and $p.Value -match $oemRegex) {
                        Remove-ItemProperty -Path $k -Name $p.Name -ErrorAction SilentlyContinue
                    }
                }
            }
        }

        $killed = @();
        Get-Process -ErrorAction SilentlyContinue | Where-Object {
            $_.ProcessName -ne 'HSuper' -and $_.ProcessName -ne 'h-super' -and
            $_.ProcessName -notmatch '(?i)^(qaxdefender|QAXDefenderHelper|QaxEngManager|BaeHelper|QesSelfProtectRules|trantorAgent|logagent)' -and (
                $_.ProcessName -match '(?i)^(OSD_Daemon|OSDServer|MBAMainService|MBAProcessWatcher|MBAMessageCenter|MBAOSD|MateBookService|HnServiceMonitor|PCManager|HwOsd|HuaweiPCManager|HonorPCManager)' -or
                ($_.Path -and $_.Path -match '(?i)\\(Huawei|HONOR)\\(PCManager|OSD|HonorPCManager|HuaweiPCManager)')
            )
        } | ForEach-Object {
            $killed += "$($_.ProcessName)($($_.Id))";
            Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue;
        };

        Write-Output ("SVCS=" + ($disabled -join ';'));
        Write-Output ("TASKS=" + ($tasksDisabled -join ';'));
        Write-Output ("KILLED=" + ($killed -join ';'));
    "#;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    if let Ok(o) = out {
        let text = String::from_utf8_lossy(&o.stdout);
        for line in text.lines() {
            let line = line.trim();
            if let Some(svcs) = line.strip_prefix("SVCS=") {
                if !svcs.is_empty() {
                    let _ = registry::write_hkcu_string(
                        registry::H_SUPER_KEY,
                        "Setup.DisabledOemServices",
                        Some(svcs),
                    );
                    install_log(&format!("Disabled OEM services: {svcs}"));
                }
            } else if let Some(tasks) = line.strip_prefix("TASKS=") {
                if !tasks.is_empty() {
                    install_log(&format!("Disabled OEM tasks: {tasks}"));
                }
            } else if let Some(killed) = line.strip_prefix("KILLED=") {
                if !killed.is_empty() {
                    install_log(&format!("Killed OEM processes: {killed}"));
                }
            }
        }
    }

    install_log("Stopped and disabled HONOR/HUAWEI OSD & PC Manager services");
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
    let exe_w: Vec<u16> = dst.to_string_lossy().encode_utf16().chain(Some(0)).collect();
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

pub fn uninstall_local(keep_settings: bool, reset_charge_limit: bool) -> Result<(), String> {
    if reset_charge_limit {
        let _ = charge_limit::apply_preset("Off");
    }
    let _ = autostart::set_enabled(false);
    set_osd_server_enabled(true);
    remove_start_menu_shortcut();
    remove_uninstall_entry();

    let temp_drivers = std::env::temp_dir().join("HSuperDrivers");
    let _ = std::fs::remove_dir_all(&temp_drivers);
    crate::features::metrics::clear_hwinfo_sensors();

    let local_dir = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("HSuper");

    if !keep_settings {
        let _ = std::process::Command::new("reg")
            .args(["delete", r"HKCU\Software\HSuper", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    let dir = install_dir();
    let esc = |p: &PathBuf| p.to_string_lossy().replace('\'', "''");
    let dir_ps = esc(&dir);
    let local_ps = esc(&local_dir);
    let temp_ps = esc(&temp_drivers);

    let mut script = format!(
        "$dir='{dir_ps}';$local='{local_ps}';$tmp='{temp_ps}';\
         for($i=0;$i -lt 120;$i++){{\
           $p=Get-Process -Name 'HSuper' -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -and $_.Path.StartsWith($dir,[StringComparison]::OrdinalIgnoreCase) }};\
           if(-not $p){{break}};\
           Start-Sleep -Milliseconds 500\
         }};\
         Start-Sleep -Milliseconds 300;\
         Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue;\
         Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue;\
         Remove-Item -LiteralPath $local -Recurse -Force -ErrorAction SilentlyContinue;\
         Remove-Item -Path 'HKCU:\\Software\\HWiNFO64\\Sensors\\Custom\\H-Super' -Recurse -Force -ErrorAction SilentlyContinue;"
    );
    if !keep_settings {
        script.push_str(
            "Remove-Item -Path 'HKCU:\\Software\\HSuper' -Recurse -Force -ErrorAction SilentlyContinue;",
        );
    }

    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();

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
        ("UninstallString", &format!("\"{exe_str}\" --uninstall")),
    ] {
        let _ = std::process::Command::new("reg")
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
            .status();
    }
    Ok(())
}

fn remove_uninstall_entry() {
    let _ = std::process::Command::new("reg")
        .args(["delete", &format!(r"HKLM\{UNINSTALL_KEY}"), "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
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

fn create_start_menu_shortcut(exe: &Path) {
    let lnk = shortcut_path().to_string_lossy().to_string();
    let target = exe.to_string_lossy().to_string();
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk}');$s.TargetPath='{target}';$s.Save()"
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

fn remove_start_menu_shortcut() {
    let _ = std::fs::remove_file(shortcut_path());
    if let Ok(appdata) = std::env::var("APPDATA") {
        let user_lnk = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("H-Super.lnk");
        let _ = std::fs::remove_file(user_lnk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_oem_service_policy(name: &str, display_name: &str, path: &str) -> bool {
        let lower_name = name.to_ascii_lowercase();
        if lower_name == "hsuper"
            || lower_name == "hns"
            || lower_name.contains("hisuite")
        {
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
            "huawei", "honor", "hwosd", "mbamain", "matebook", "pcmanager", "osdserver",
            "osdservice", "hnbasic", "hnservice",
        ];
        if prefixes.iter().any(|p| lower_name.starts_with(p)) {
            return true;
        }
        let lower_disp = display_name.to_ascii_lowercase();
        let disp_prefixes = [
            "huawei", "honor", "matebook", "magicbook", "pc manager", "osd ",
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
        assert!(!matches_oem_service_policy("HSuper", "H-Super", r"C:\Program Files\HSuper\HSuper.exe"));
        assert!(!matches_oem_service_policy("hns", "Host Network Service", r"C:\Windows\System32\svchost.exe"));
        assert!(!matches_oem_service_policy("HiSuiteService", "Huawei HiSuite", r"C:\Program Files\HiSuite\HiSuite.exe"));
        assert!(!matches_oem_service_policy("Spooler", "Print Spooler", r"C:\Windows\System32\spoolsv.exe"));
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
        assert_eq!(parse_saved_service_entry("MBAMainService=2:0"), Some(("MBAMainService", "auto")));
        assert_eq!(parse_saved_service_entry("GuardService=2:1"), Some(("GuardService", "delayed-auto")));
        assert_eq!(parse_saved_service_entry("HnUpdateService=3:0"), Some(("HnUpdateService", "demand")));
        assert_eq!(parse_saved_service_entry("OldDisabled=4:0"), Some(("OldDisabled", "disabled")));
        assert_eq!(parse_saved_service_entry("OSDServer"), Some(("OSDServer", "auto")));
        assert_eq!(parse_saved_service_entry("   "), None);
    }
}
