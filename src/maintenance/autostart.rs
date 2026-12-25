use crate::native::registry;
use std::os::windows::process::CommandExt;
use std::sync::Mutex;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TASK_NAME: &str = "HSuper";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
static CACHED_ENABLED: Mutex<Option<bool>> = Mutex::new(None);

pub fn is_enabled() -> bool {
    if let Some(v) = *CACHED_ENABLED.lock().unwrap() {
        return v;
    }
    let out = std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let enabled = if let Ok(res) = out {
        if res.status.success() {
            true
        } else {
            registry::read_hkcu_string(RUN_KEY, TASK_NAME).is_some()
        }
    } else {
        registry::read_hkcu_string(RUN_KEY, TASK_NAME).is_some()
    };
    *CACHED_ENABLED.lock().unwrap() = Some(enabled);
    enabled
}

pub(crate) fn build_task_xml(exe_str: &str) -> String {
    let xml_escaped = exe_str
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <GroupId>S-1-5-32-545</GroupId>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{xml_escaped}</Command>
      <Arguments>--tray</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if !enabled {
        let task = |args: &[&str]| {
            std::process::Command::new("schtasks.exe")
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(|e| format!("Cannot manage startup task: {e}"))
        };
        if task(&["/Query", "/TN", TASK_NAME])?.status.success()
            && !task(&["/Delete", "/TN", TASK_NAME, "/F"])?.status.success()
        {
            return Err("Cannot delete HSuper startup task".into());
        }
        registry::write_hkcu_string(RUN_KEY, TASK_NAME, None)?;
        *CACHED_ENABLED.lock().unwrap() = Some(false);
        return Ok(());
    }
    let installed = crate::maintenance::installer::installed_exe();
    let exe = if installed.exists() {
        installed
    } else {
        std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?
    };
    let exe_str = exe.to_string_lossy();
    let xml = build_task_xml(&exe_str);

    let tmp_xml = std::env::temp_dir().join("HSuperTask.xml");
    let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
    for u in xml.encode_utf16() {
        utf16_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let created_via_xml = if std::fs::write(&tmp_xml, &utf16_bytes).is_ok() {
        let out = std::process::Command::new("schtasks.exe")
            .args([
                "/Create",
                "/TN",
                TASK_NAME,
                "/XML",
                &tmp_xml.to_string_lossy(),
                "/F",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::fs::remove_file(&tmp_xml);
        match out {
            Ok(o) if o.status.success() => true,
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&o.stdout).trim().to_string();
                crate::maintenance::logger::warn(&format!(
                    "schtasks /Create /XML failed (code={:?}): {} {}",
                    o.status.code(),
                    err,
                    stdout
                ));
                false
            }
            Err(e) => {
                crate::maintenance::logger::warn(&format!("schtasks /Create /XML error: {e}"));
                false
            }
        }
    } else {
        false
    };

    if created_via_xml {
        let _ = registry::write_hkcu_string(RUN_KEY, TASK_NAME, None);
        *CACHED_ENABLED.lock().unwrap() = Some(true);
        return Ok(());
    }

    let res = std::process::Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            TASK_NAME,
            "/TR",
            &format!("\"{exe_str}\" --tray"),
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    if let Ok(out) = res {
        if out.status.success() {
            let _ = registry::write_hkcu_string(RUN_KEY, TASK_NAME, None);
            *CACHED_ENABLED.lock().unwrap() = Some(true);
            return Ok(());
        }
    }
    // Fallback to HKCU Run when non-admin or schtasks unavailable
    let r = registry::write_hkcu_string(RUN_KEY, TASK_NAME, Some(&format!("\"{exe_str}\" --tray")));
    if r.is_ok() {
        *CACHED_ENABLED.lock().unwrap() = Some(true);
    }
    r
}

/// Runs the elevated logon task immediately (no UAC prompt). Returns true if started.
pub fn try_run_task() -> bool {
    std::process::Command::new("schtasks.exe")
        .args(["/Run", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Repairs legacy/broken `\HSuper` scheduled tasks (e.g. bound to a single user or
/// created with `DisallowStartIfOnBatteries=true`) when running elevated.
pub fn repair_task_if_needed() {
    if !crate::native::win32::is_elevated() {
        return;
    }
    let Ok(out) = std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let needs_repair = xml
        .contains("<DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries>")
        || xml.contains("<StopIfGoingOnBatteries>true</StopIfGoingOnBatteries>")
        || !xml.contains("<GroupId>S-1-5-32-545</GroupId>");
    if needs_repair {
        crate::maintenance::logger::info(
            "Repairing HSuper scheduled task for battery & multi-user support",
        );
        let _ = set_enabled(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_xml_escapes_path_and_sets_tray_and_battery_flags() {
        let xml = build_task_xml(r#"C:\Program Files\H & "Super"\HSuper.exe"#);
        assert!(xml
            .contains(r"<Command>C:\Program Files\H &amp; &quot;Super&quot;\HSuper.exe</Command>"));
        assert!(xml.contains("<Arguments>--tray</Arguments>"));
        assert!(xml.contains("<GroupId>S-1-5-32-545</GroupId>"));
        assert!(!xml.contains("<LogonType>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }
}
