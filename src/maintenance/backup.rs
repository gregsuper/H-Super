use crate::native::registry;
use std::collections::BTreeMap;
use std::path::PathBuf;

const HEADER: &str = "# H-Super settings";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupValue {
    Int(i64),
    Str(String),
}

#[derive(Clone, Copy)]
enum SettingType {
    Text,
    Number,
    Flag,
}

// Only portable user preferences. The file cannot choose a registry value's type.
fn setting_type(name: &str) -> Option<SettingType> {
    match name {
        "App.Backdrop"
        | "App.Language"
        | "App.PcManagerCompat"
        | "App.Theme"
        | "App.TrayHidden"
        | "App.TrayMenuStyle"
        | "App.TrayMore"
        | "AppProfiles.Rules"
        | "Charge.Chosen"
        | "Cooling.CurveCpu"
        | "Cooling.CurveGpu"
        | "Cooling.CurvePreset"
        | "Display.CustomIccName"
        | "Display.EyeCare"
        | "Gpu.Mode"
        | "GpuOc.NvPowerMode"
        | "Keys.CustomBinds.Rules"
        | "Keys.F10"
        | "Keys.F10Command"
        | "Keys.F11"
        | "Keys.F11Command"
        | "Keys.F12"
        | "Keys.F12Command"
        | "Keys.FnMode"
        | "Keys.WinLockLastDisabled"
        | "Keys.WinLockMode"
        | "Light.Chosen"
        | "Light.ScheduleLevel"
        | "Power.IgpuMode"
        | "Power.TurboMode"
        | "Touchpad.PressSensitivity"
        | "Touchpad.Vibration" => Some(SettingType::Text),
        "App.MetricsCsvFlushSecs"
        | "App.MetricsIntervalSecs"
        | "Clipboard.MaxItems"
        | "Display.ColorMode"
        | "Display.RefreshRate"
        | "GpuOc.CoreMhz"
        | "GpuOc.CpuWattW"
        | "GpuOc.FpsLimit"
        | "GpuOc.MaxTempC"
        | "GpuOc.MaxTgpW"
        | "GpuOc.MemMhz"
        | "Light.IdleSeconds"
        | "Light.ScheduleEndHour"
        | "Light.ScheduleStartHour"
        | "Power.AutoSaverDimDelta"
        | "Power.BatterySaverThreshold"
        | "Power.SleepHibernateDcSecs" => Some(SettingType::Number),
        "App.HwinfoExport"
        | "App.MetricsCsvLog"
        | "App.OsdEnabled"
        | "App.UpdateCheck"
        | "AppProfiles.Enabled"
        | "Awake.Apps"
        | "Awake.Screen"
        | "Charge.Turbo"
        | "Clipboard.Enabled"
        | "Cooling.CustomCurve"
        | "Cooling.FanFull"
        | "Display.AdaptiveBrightness"
        | "Display.AutoRate"
        | "Display.NativeWhite"
        | "Display.SkipAutoRateInFullscreen"
        | "Display.SyncExternalBrightness"
        | "GpuOc.ApplyOnBoot"
        | "Keys.CustomBinds.Enabled"
        | "Keys.WinLockShortcut"
        | "LidPowerOn.Enabled"
        | "Light.OffOnLock"
        | "Light.OffOnLowBattery"
        | "Light.ScheduleEnabled"
        | "Power.AutoSaverDisableTurbo"
        | "Power.AutoSaverEnabled"
        | "Power.Unlock"
        | "Sound.Spatial"
        | "Touchpad.DisableWithMouse"
        | "Touchpad.Edge.Brightness"
        | "Touchpad.Edge.Volume"
        | "Touchpad.KnuckleScreenshot"
        | "Touchpad.WindowCorners" => Some(SettingType::Flag),
        _ => None,
    }
}

pub fn is_choice(name: &str) -> bool {
    setting_type(name).is_some()
}

fn validate_choice(name: &str, value: &BackupValue) -> bool {
    match (setting_type(name), value) {
        (Some(SettingType::Flag), BackupValue::Int(0 | 1)) => true,
        (Some(SettingType::Number), BackupValue::Int(n)) => {
            let Ok(n) = u32::try_from(*n) else {
                return false;
            };
            match name {
                "Light.ScheduleStartHour" | "Light.ScheduleEndHour" => n < 24,
                "Power.AutoSaverDimDelta" | "Power.BatterySaverThreshold" => n <= 100,
                "Light.IdleSeconds" => u16::try_from(n)
                    .is_ok_and(|s| crate::features::keyboard_light::IDLE_CHOICES.contains(&s)),
                "App.MetricsIntervalSecs" => crate::features::metrics::normalize_interval(n) == n,
                "App.MetricsCsvFlushSecs" => crate::features::metrics::normalize_csv_flush(n) == n,
                _ => true,
            }
        }
        (Some(SettingType::Text), BackupValue::Str(v)) if !v.contains('\0') => match name {
            "Keys.FnMode" => crate::features::fn_lock::canonical_mode(v).is_ok(),
            "Charge.Chosen" => crate::features::charge_limit::range(v).is_ok(),
            "App.Theme" => matches!(v.as_str(), "light" | "dark" | "system"),
            "App.Backdrop" => matches!(v.as_str(), "mica" | "acrylic" | "none"),
            "App.PcManagerCompat" => matches!(v.as_str(), "auto" | "full" | "yield"),
            "App.TrayMenuStyle" => matches!(v.as_str(), "large" | "standard"),
            "Gpu.Mode" => matches!(v.as_str(), "Discrete" | "Integrated" | "Smart" | "Hybrid"),
            "Power.TurboMode" => crate::features::power_tuning::encode_turbo_mode(v).is_ok(),
            _ => true,
        },
        _ => false,
    }
}

pub fn write_text(values: &BTreeMap<String, BackupValue>) -> String {
    let mut lines = vec![HEADER.to_string()];
    for (name, val) in values {
        if !validate_choice(name, val) {
            continue;
        }
        match val {
            BackupValue::Int(n) => lines.push(format!("{name} = {n}")),
            BackupValue::Str(s) if !s.contains('\n') && !s.contains('\r') => {
                lines.push(format!("{name} = \"{s}\""));
            }
            _ => {}
        }
    }
    lines.join("\r\n") + "\r\n"
}

pub fn read_text(content: &str) -> Result<BTreeMap<String, BackupValue>, String> {
    let mut lines = content.lines().map(str::trim);
    if lines.next() != Some(HEADER) {
        return Err("This file isn't an H-Super settings backup.".into());
    }
    let mut out = BTreeMap::new();
    for (index, line) in lines.enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, raw_val)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !is_choice(name) {
            continue;
        }
        let raw_val = raw_val.trim();
        let invalid = || format!("Line {}: invalid setting {name}", index + 2);
        let value = if let Some(s) = raw_val.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            BackupValue::Str(s.to_string())
        } else {
            BackupValue::Int(raw_val.parse().map_err(|_| invalid())?)
        };
        if !validate_choice(name, &value) || out.insert(name.to_string(), value).is_some() {
            return Err(invalid());
        }
    }
    Ok(out)
}

pub fn app_backups_dir() -> PathBuf {
    let primary = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(crate::maintenance::installer::install_dir)
        .join("Backups");
    if std::fs::create_dir_all(&primary).is_ok() {
        return primary;
    }
    let fallback = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("HSuper")
        .join("Backups");
    let _ = std::fs::create_dir_all(&fallback);
    fallback
}

pub fn default_backup_path() -> PathBuf {
    app_backups_dir().join("H-Super settings.txt")
}

pub fn export_default() -> Result<PathBuf, String> {
    let path = default_backup_path();
    export_to(&path)?;
    Ok(path)
}

pub fn export_to(path: &std::path::Path) -> Result<(), String> {
    let json_raw = registry::export_hkcu_json()?;
    let parsed: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&json_raw).map_err(|e| e.to_string())?;
    let mut map = BTreeMap::new();
    for (k, v) in parsed {
        if let Some(n) = v.as_i64() {
            map.insert(k, BackupValue::Int(n));
        } else if let Some(s) = v.as_str() {
            map.insert(k, BackupValue::Str(s.to_string()));
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, write_text(&map)).map_err(|e| e.to_string())
}

pub fn import_default() -> Result<usize, String> {
    import_from(&default_backup_path())
}

fn apply_values_with(
    values: BTreeMap<String, BackupValue>,
    mut hardware: impl FnMut(&str, &str) -> Result<(), String>,
    mut write_dword: impl FnMut(&str, u32) -> Result<(), String>,
    mut write_str: impl FnMut(&str, &str) -> Result<(), String>,
) -> Result<usize, String> {
    let mut written = 0usize;
    let mut errors = Vec::new();
    for (name, val) in values {
        let res = match (name.as_str(), val) {
            ("Light.IdleSeconds", BackupValue::Int(n)) => {
                hardware("keyboard-light-timeout", &n.to_string())
            }
            ("Keys.FnMode", BackupValue::Str(s)) => hardware("fn-mode", &s),
            (_, BackupValue::Int(n)) => u32::try_from(n)
                .map_err(|_| format!("integer {n} is out of range"))
                .and_then(|v| write_dword(&name, v)),
            (_, BackupValue::Str(s)) => write_str(&name, &s),
        };
        match res {
            Ok(()) => written += 1,
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    if !errors.is_empty() {
        return Err(format!(
            "Applied {written} settings, {} failed ({})",
            errors.len(),
            errors.join("; ")
        ));
    }
    Ok(written)
}

pub fn import_from(path: &std::path::Path) -> Result<usize, String> {
    let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    // Validate the entire input before writing. A running one-shot charge owns
    // Charge.Once until the charge handler restores the (possibly new) choice.
    let values = read_text(&content)?;
    apply_values_with(
        values,
        |action, value| crate::hardware::privileged::run_action(action, value, true),
        |name, v| registry::write_hkcu_dword(registry::H_SUPER_KEY, name, Some(v)),
        |name, s| registry::write_hkcu_string(registry::H_SUPER_KEY, name, Some(s)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_import_counts_only_successful_hardware_actions() {
        let values = read_text(&format!(
            "{HEADER}\nKeys.FnMode = \"Media\"\nLight.IdleSeconds = 60"
        ))
        .unwrap();
        let mut calls = Vec::new();
        let error = apply_values_with(
            values,
            |action, value| {
                calls.push((action.to_owned(), value.to_owned()));
                if action == "fn-mode" {
                    Err("cancelled".into())
                } else {
                    Ok(())
                }
            },
            |_, _| panic!(),
            |_, _| panic!(),
        )
        .unwrap_err();
        assert_eq!(
            calls,
            [
                ("fn-mode".into(), "Media".into()),
                ("keyboard-light-timeout".into(), "60".into())
            ]
        );
        assert_eq!(
            error,
            "Applied 1 settings, 1 failed (Keys.FnMode: cancelled)"
        );
    }

    #[test]
    fn filters_transient_and_hardware_keys() {
        assert!(is_choice("App.Theme"));
        assert!(is_choice("App.Language"));
        assert!(is_choice("App.MetricsIntervalSecs"));
        assert!(is_choice("Charge.Chosen"));
        assert!(is_choice("Keys.F10"));
        assert!(is_choice("Power.AutoSaverEnabled"));

        for excluded in [
            "Setup.Installed",
            "Setup.DisabledOemServices",
            "Setup.DisabledOemTasks",
            "Setup.DisabledOemRun",
            "App.FirstRunDone",
            "App.LastUpdateCheck",
            "Drivers.InstalledPackages",
            "Lid.LastClosed",
            "Awake.Remote",
            "Awake.Until",
            "Light.Current",
            "Light.Supported",
            "Light.AutoSupported",
            "Cooling.Supported",
            "Gpu.MuxSupported",
            "Charge.Current",
            "Charge.Once",
            "Power.AutoSaverActive",
            "Power.AutoSaverPrevBrightness",
            "Power.AutoSaverPrevTurbo",
        ] {
            assert!(
                !is_choice(excluded),
                "Expected {excluded} to be excluded from backup"
            );
        }
    }

    #[test]
    fn invalid_import_rejected_before_writes_and_once_is_not_portable() {
        for line in [
            "Power.AutoSaverEnabled = \"1\"",
            "Power.AutoSaverEnabled = 2",
            "Display.RefreshRate = -1",
            "Charge.Chosen = 1",
            "Charge.Chosen = \"bad\"",
            "Light.ScheduleEndHour = 24",
            "App.Theme = \"dark\"",
        ] {
            let err = read_text(&format!("{HEADER}\nApp.Theme = \"light\"\n{line}")).unwrap_err();
            assert!(err.contains("Line 3"), "{err}");
        }
        let values = read_text(&format!(
            "{HEADER}\nApp.Theme = \"light\"\nCharge.Once = 0\nCharge.OnceSawCharger = 0"
        ))
        .unwrap();
        assert_eq!(
            apply_values_with(
                values,
                |_, _| panic!(),
                |_, _| panic!(),
                |k, _| {
                    assert_eq!(k, "App.Theme");
                    Ok(())
                }
            ),
            Ok(1)
        );
        assert!(read_text(HEADER).unwrap().is_empty());
    }

    #[test]
    fn roundtrips_backup_text_format() {
        let mut map = BTreeMap::new();
        map.insert("App.Theme".into(), BackupValue::Str("dark".into()));
        map.insert("Charge.Chosen".into(), BackupValue::Str("Home".into()));
        map.insert("Light.IdleSeconds".into(), BackupValue::Int(60));
        map.insert("Charge.Current".into(), BackupValue::Str("Home".into()));
        map.insert("Setup.Done".into(), BackupValue::Int(1));

        let txt = write_text(&map);
        assert!(txt.starts_with("# H-Super settings"));
        assert!(!txt.contains("Charge.Current"));
        assert!(!txt.contains("Setup.Done"));

        let parsed = read_text(&txt).expect("valid backup");
        assert_eq!(
            parsed.get("App.Theme"),
            Some(&BackupValue::Str("dark".into()))
        );
        assert_eq!(
            parsed.get("Charge.Chosen"),
            Some(&BackupValue::Str("Home".into()))
        );
        assert_eq!(parsed.get("Light.IdleSeconds"), Some(&BackupValue::Int(60)));
        assert_eq!(parsed.len(), 3);
    }

    #[test]
    fn rejects_non_backup_file() {
        assert!(read_text("random text").is_err());
        assert!(read_text("").is_err());
    }

    #[test]
    fn ignores_comments_blank_lines_and_skips_multiline_strings() {
        let mut map = BTreeMap::new();
        map.insert("App.Language".into(), BackupValue::Str("Russian".into()));
        map.insert(
            "Display.CustomIccName".into(),
            BackupValue::Str("line1\nline2".into()),
        );
        map.insert("App.MetricsIntervalSecs".into(), BackupValue::Int(5));
        let txt = write_text(&map);
        assert!(txt.contains("App.Language = \"Russian\""));
        assert!(!txt.contains("Display.CustomIccName"));
        assert!(txt.contains("App.MetricsIntervalSecs = 5"));

        let custom = "# H-Super settings\n\n# comment\nApp.Theme = \"light\"\nSetup.Skipped = 1\nPower.AutoSaverActive = 1\nLight.Supported = 1\nBadLineWithoutEquals\nDisplay.RefreshRate = 120\n";
        let parsed = read_text(custom).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed.get("App.Theme"),
            Some(&BackupValue::Str("light".into()))
        );
        assert_eq!(
            parsed.get("Display.RefreshRate"),
            Some(&BackupValue::Int(120))
        );
    }

    #[test]
    fn import_reports_out_of_range_and_partial_write_failures() {
        let mut vals = BTreeMap::new();
        vals.insert("App.Theme".into(), BackupValue::Str("dark".into()));
        vals.insert("App.MetricsIntervalSecs".into(), BackupValue::Int(-5));
        vals.insert(
            "Display.RefreshRate".into(),
            BackupValue::Int(i64::from(u32::MAX) + 1),
        );
        vals.insert("Charge.Chosen".into(), BackupValue::Str("Home".into()));

        let err = apply_values_with(
            vals,
            |_, _| panic!(),
            |_k, _v| Ok(()),
            |k, _v| {
                if k == "Charge.Chosen" {
                    Err("access denied".into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert!(err.starts_with("Applied 1 settings, 3 failed ("), "{err}");
        assert!(err.contains("App.MetricsIntervalSecs: integer -5 is out of range"));
        assert!(err.contains("Display.RefreshRate: integer 4294967296 is out of range"));
        assert!(err.contains("Charge.Chosen: access denied"));

        let mut ok_vals = BTreeMap::new();
        ok_vals.insert("App.Theme".into(), BackupValue::Str("dark".into()));
        ok_vals.insert("Display.RefreshRate".into(), BackupValue::Int(165));
        let ok = apply_values_with(ok_vals, |_, _| panic!(), |_, _| Ok(()), |_, _| Ok(())).unwrap();
        assert_eq!(ok, 2);
    }

    #[test]
    fn every_hsuper_registry_key_in_src_is_explicitly_classified() {
        fn collect_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        collect_rs(&p, out);
                    } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                        out.push(p);
                    }
                }
            }
        }

        fn extract_hsuper_keys(src: &str) -> Vec<String> {
            let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
            let mut keys = Vec::new();
            let mut rest = prod;
            while let Some(pos) = rest.find("H_SUPER_KEY") {
                rest = &rest[pos + "H_SUPER_KEY".len()..];
                let trimmed = rest.trim_start();
                let Some(after_comma) = trimmed.strip_prefix(',') else {
                    continue;
                };
                let after_ws = after_comma.trim_start();
                if let Some(after_quote) = after_ws.strip_prefix('"') {
                    if let Some(end) = after_quote.find('"') {
                        let k = &after_quote[..end];
                        if !k.is_empty() && !k.contains('\\') {
                            keys.push(k.to_string());
                        }
                    }
                }
            }
            keys
        }

        const KNOWN_NON_CHOICE_KEYS: &[&str] = &[
            "App.FirstRunDefaultsApplied",
            "App.FirstRunDone",
            "App.LastUpdateCheck",
            "App.LatestReleaseTag",
            "App.LatestReleaseUrl",
            "Awake.Minutes",
            "Awake.Remote",
            "Awake.Until",
            "Camera.Off",
            "Charge.Current",
            "Charge.Once",
            "Charge.OnceSawCharger",
            "Charge.TurboSupported",
            "Cooling.FanClean",
            "Cooling.FanCleanSupported",
            "Cooling.Supported",
            "Drivers.InstalledPackages",
            "Gpu.MuxSupported",
            "Keys.F11F12Seen",
            "LidPowerOn.Supported",
            "Light.AutoSupported",
            "Light.BeforeLock",
            "Light.BeforeLowBatt",
            "Light.BeforeSuppression",
            "Light.Current",
            "Light.Emulated",
            "Light.LockActive",
            "Light.LowBattActive",
            "Light.SchedulePausedSlot",
            "Light.Supported",
            "Performance.Active",
            "Performance.Hunter",
            "Performance.HunterSupported",
            "Performance.Supported",
            "Power.AutoSaverActive",
            "Power.AutoSaverAppliedBrightness",
            "Power.AutoSaverPrevBrightness",
            "Power.AutoSaverPrevTurbo",
            "Power.BaseTurboAc",
            "Power.BaseTurboDc",
            "Power.BaseTurboMap",
            "Power.BaseTurboScheme",
            "Setup.DisabledOemRun",
            "Setup.DisabledOemServices",
            "Setup.DisabledOemTasks",
            "Setup.DisabledQaxServices",
            "Touchpad.PnpDisabled",
            "Touchscreen.Off",
        ];

        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&src_dir, &mut files);
        let mut unclassified = std::collections::BTreeSet::new();
        for f in files {
            let content = std::fs::read_to_string(&f).expect("read .rs");
            for key in extract_hsuper_keys(&content) {
                if !is_choice(&key) && !KNOWN_NON_CHOICE_KEYS.contains(&key.as_str()) {
                    unclassified.insert(key);
                }
            }
        }
        assert!(
            unclassified.is_empty(),
            "Found H_SUPER_KEY registry keys not listed in backup::is_choice or KNOWN_NON_CHOICE_KEYS: {:?}",
            unclassified
        );
    }
}
