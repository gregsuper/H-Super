use crate::features::{devices, display, keep_awake, keyboard_light, performance_mode, touchpad};
use crate::hardware::{sensors, specs};
use crate::maintenance::autostart;
use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::{win32, wmi};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChargeState {
    pub current: Option<String>,
    pub chosen: Option<String>,
    pub once: bool,
    pub turbo_supported: bool,
    pub turbo_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardState {
    pub supported: bool,
    pub current: Option<String>,
    pub chosen: Option<String>,
    pub auto_supported: bool,
    pub idle_seconds: u16,
    pub schedule_enabled: bool,
    pub schedule_start_hour: u32,
    pub schedule_end_hour: u32,
    pub schedule_level: String,
    pub off_on_lock: bool,
    pub off_on_low_battery: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeysState {
    pub fn_mode: Option<String>,
    pub f10_action: String,
    pub f10_command: Option<String>,
    pub f11_action: String,
    pub f11_command: Option<String>,
    pub f12_action: String,
    pub f12_command: Option<String>,
    pub f11_f12_supported: bool,
    pub win_lock: crate::features::win_key_lock::WinKeyLockState,
    pub custom_binds: crate::features::custom_binds::CustomBindsState,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchpadState {
    pub present: bool,
    pub vibration: Option<String>,
    pub press_sensitivity: Option<String>,
    pub brightness_edge: bool,
    pub volume_edge: bool,
    pub knuckle_screenshot: bool,
    pub window_corners: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundState {
    pub spatial_supported: bool,
    pub spatial_audio: Option<bool>,
    pub mic_scene_supported: bool,
    pub mic_scene: Option<String>,
    pub outputs: Vec<crate::features::audio::AudioEndpoint>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceState {
    pub honor_supported: bool,
    pub hunter_supported: bool,
    pub honor_mode: String,
    pub windows_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    pub elevated: bool,
    pub autostart: bool,
    pub language: String,
    pub theme: String,
    pub effective_dark: bool,
    pub backdrop: String,
    pub tray_menu_style: String,
    pub clipboard_enabled: bool,
    pub clipboard_max_items: u32,
    pub installed: bool,
    pub is_installed_copy: bool,
    pub update_check: bool,
    pub version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub specs: specs::MachineSpecs,
    pub power: win32::PowerState,
    pub battery_watts: Option<f64>,
    pub battery_health: Option<win32::BatteryHealth>,
    pub sensors: sensors::SensorSnapshot,
    pub charge: ChargeState,
    pub keyboard: KeyboardState,
    pub hotkeys: HotkeysState,
    pub touchpad: TouchpadState,
    pub display: display::DisplayState,
    pub external_monitors: Vec<crate::features::external_display::ExternalMonitor>,
    pub sync_external_brightness: bool,
    pub dps_disabled: bool,
    pub oem_services_active: bool,
    pub qax_services_installed: bool,
    pub qax_services_running: bool,
    pub sound: SoundState,
    pub camera_off: bool,
    pub mic_muted: Option<bool>,
    pub touchscreen_supported: bool,
    pub touchscreen_off: bool,
    pub touchpad_enabled: bool,
    pub touchpad_disable_with_mouse: bool,
    pub wifi_enabled: Option<bool>,
    pub vbs_enabled: bool,
    pub osd_enabled: bool,
    pub bios_wmi_available: bool,
    pub lid_keep_ac: bool,
    pub lid_keep_dc: bool,
    pub lid_power_on_supported: bool,
    pub lid_power_on_enabled: bool,
    pub power_unlock_enabled: bool,
    pub performance: PerformanceState,
    pub power_tuning: crate::features::power_tuning::PowerTuningState,
    pub app_profiles: crate::features::app_profiles::AppProfilesState,
    pub pc_manager_compat: crate::features::pc_manager_compat::PcManagerCompatState,
    pub keep_awake: keep_awake::KeepAwakeState,
    pub gpu_mux: devices::GpuMuxStatus,
    pub cooling: crate::features::cooling::CoolingState,
    pub gpu_oc: crate::features::gpu_oc::GpuOcState,
    pub metrics: crate::features::metrics::MetricsState,
    pub app: AppPreferences,
}

pub fn normalize_tray_menu_style(raw: Option<&str>) -> String {
    raw.filter(|v| matches!(*v, "large" | "standard"))
        .unwrap_or("large")
        .to_string()
}

pub fn normalize_appearance(theme: Option<&str>, backdrop: Option<&str>) -> (String, String) {
    let t = theme
        .filter(|t| matches!(*t, "system" | "light" | "dark"))
        .unwrap_or("system")
        .to_string();
    let b = backdrop
        .filter(|b| matches!(*b, "acrylic" | "mica" | "none"))
        .unwrap_or("acrylic")
        .to_string();
    (t, b)
}

pub fn resolved_dark(theme_pref: &str) -> bool {
    match theme_pref {
        "dark" => true,
        "light" => false,
        _ => !win32::apps_use_light_theme(),
    }
}

pub fn read_appearance() -> (String, String, bool) {
    let theme_reg = registry::read_hkcu_string(H_SUPER_KEY, "App.Theme");
    let backdrop_reg = registry::read_hkcu_string(H_SUPER_KEY, "App.Backdrop");
    let (theme, backdrop) = normalize_appearance(theme_reg.as_deref(), backdrop_reg.as_deref());
    let effective_dark = resolved_dark(&theme);
    (theme, backdrop, effective_dark)
}

pub fn read_tray_menu_style() -> String {
    let raw = registry::read_hkcu_string(H_SUPER_KEY, "App.TrayMenuStyle");
    normalize_tray_menu_style(raw.as_deref())
}

pub fn write_tray_menu_style(style: &str) -> Result<String, String> {
    let s = match style {
        "large" | "standard" => style,
        _ => return Err(format!("Unsupported tray menu style: {style}")),
    };
    registry::write_hkcu_string(H_SUPER_KEY, "App.TrayMenuStyle", Some(s))?;
    Ok(s.to_string())
}

pub fn write_appearance(theme: &str, backdrop: &str) -> Result<(String, String, bool), String> {
    let t = match theme {
        "light" | "dark" | "system" => theme,
        _ => return Err(format!("Unsupported theme: {theme}")),
    };
    let b = match backdrop {
        "acrylic" | "mica" | "none" => backdrop,
        _ => return Err(format!("Unsupported backdrop: {backdrop}")),
    };
    registry::write_hkcu_string(H_SUPER_KEY, "App.Theme", Some(t))?;
    registry::write_hkcu_string(H_SUPER_KEY, "App.Backdrop", Some(b))?;
    Ok((t.to_string(), b.to_string(), resolved_dark(t)))
}

fn external_monitor_cache() -> &'static std::sync::Mutex<(
    Vec<crate::features::external_display::ExternalMonitor>,
    Option<std::time::Instant>,
)> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<
        Mutex<(
            Vec<crate::features::external_display::ExternalMonitor>,
            Option<std::time::Instant>,
        )>,
    > = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new((Vec::new(), None)))
}

fn external_monitors_for(
    include_sensors: bool,
) -> Vec<crate::features::external_display::ExternalMonitor> {
    let mut g = external_monitor_cache().lock().unwrap();
    if include_sensors
        || g.1
            .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30))
    {
        g.0 = crate::features::external_display::probe_all();
        g.1 = Some(std::time::Instant::now());
    }
    g.0.clone()
}

pub fn set_cached_external_brightness(device_name: &str, physical_index: usize, percent: u32) {
    if let Ok(mut g) = external_monitor_cache().lock() {
        for m in &mut g.0 {
            if m.device_name == device_name && m.physical_index == physical_index {
                m.percent = percent;
            }
        }
    }
}

fn cached_battery_health() -> Option<win32::BatteryHealth> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<(Option<win32::BatteryHealth>, Option<Instant>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((None, None)));
    let mut guard = lock.lock().unwrap();
    if guard.1.is_none_or(|at| at.elapsed() >= Duration::from_secs(600)) {
        guard.0 = win32::read_battery_health();
        guard.1 = Some(Instant::now());
    }
    guard.0.clone()
}

fn battery_watts_for(include_sensors: bool) -> Option<f64> {
    use std::sync::{Mutex, OnceLock};
    static LAST: OnceLock<Mutex<Option<f64>>> = OnceLock::new();
    let lock = LAST.get_or_init(|| Mutex::new(None));
    if include_sensors {
        let val = wmi::query_battery_watts();
        *lock.lock().unwrap() = val;
        val
    } else {
        *lock.lock().unwrap()
    }
}

fn sensors_for(include_sensors: bool) -> sensors::SensorSnapshot {
    use std::sync::{Mutex, OnceLock};
    static LAST: OnceLock<Mutex<Option<sensors::SensorSnapshot>>> = OnceLock::new();
    let lock = LAST.get_or_init(|| Mutex::new(None));
    if include_sensors {
        let s = sensors::read_all();
        *lock.lock().unwrap() = Some(s.clone());
        s
    } else if let Some(mut cached) = lock.lock().unwrap().clone() {
        cached.cpu_load_pct = win32::read_cpu_load_percent().or(cached.cpu_load_pct);
        cached.gpu_temp_c = specs::read_gpu_temp().or(cached.gpu_temp_c);
        cached
    } else {
        sensors::SensorSnapshot {
            elevated: win32::is_elevated(),
            cpu_load_pct: win32::read_cpu_load_percent(),
            gpu_temp_c: specs::read_gpu_temp(),
            ..Default::default()
        }
    }
}

pub fn collect_snapshot(include_sensors: bool) -> AppSnapshot {
    let sensor_data = sensors_for(include_sensors);
    let bat_w = battery_watts_for(include_sensors);

    let (theme, backdrop, effective_dark) = read_appearance();
    let language = registry::read_hkcu_string(H_SUPER_KEY, "App.Language")
        .unwrap_or_else(|| "Auto".to_string());
    let (lid_keep_ac, lid_keep_dc) = win32::get_lid_keep_running();
    let (charge_turbo_supported, charge_turbo_enabled) =
        crate::features::charge_limit::read_charge_turbo();
    let (lid_power_on_supported, lid_power_on_enabled) = devices::read_lid_power_on();

    AppSnapshot {
        specs: specs::read_specs(),
        power: win32::get_power_state(),
        battery_watts: bat_w,
        battery_health: cached_battery_health(),
        sensors: sensor_data,
        charge: ChargeState {
            current: registry::read_hkcu_string(H_SUPER_KEY, "Charge.Current"),
            chosen: registry::read_hkcu_string(H_SUPER_KEY, "Charge.Chosen"),
            once: registry::read_hkcu_flag(H_SUPER_KEY, "Charge.Once").unwrap_or(false),
            turbo_supported: charge_turbo_supported,
            turbo_enabled: charge_turbo_enabled,
        },
        keyboard: KeyboardState {
            supported: keyboard_light::is_supported(),
            current: registry::read_hkcu_string(H_SUPER_KEY, "Light.Current"),
            chosen: registry::read_hkcu_string(H_SUPER_KEY, "Light.Chosen"),
            auto_supported: registry::read_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported")
                .unwrap_or(true),
            idle_seconds: keyboard_light::get_idle_timeout(),
            schedule_enabled: registry::read_hkcu_flag(H_SUPER_KEY, "Light.ScheduleEnabled")
                .unwrap_or(false),
            schedule_start_hour: registry::read_hkcu_dword(
                H_SUPER_KEY,
                "Light.ScheduleStartHour",
            )
            .unwrap_or(19),
            schedule_end_hour: registry::read_hkcu_dword(H_SUPER_KEY, "Light.ScheduleEndHour")
                .unwrap_or(7),
            schedule_level: registry::read_hkcu_string(H_SUPER_KEY, "Light.ScheduleLevel")
                .unwrap_or_else(|| "Dim".to_string()),
            off_on_lock: keyboard_light::is_off_on_lock(),
            off_on_low_battery: keyboard_light::is_off_on_low_battery(),
        },
        hotkeys: HotkeysState {
            fn_mode: registry::read_hkcu_string(H_SUPER_KEY, "Keys.FnMode"),
            f10_action: registry::read_hkcu_string(H_SUPER_KEY, "Keys.F10")
                .unwrap_or_else(|| "HSuper".to_string()),
            f10_command: registry::read_hkcu_string(H_SUPER_KEY, "Keys.F10Command"),
            f11_action: registry::read_hkcu_string(H_SUPER_KEY, "Keys.F11")
                .unwrap_or_else(|| "ClipboardSidebar".to_string()),
            f11_command: registry::read_hkcu_string(H_SUPER_KEY, "Keys.F11Command"),
            f12_action: registry::read_hkcu_string(H_SUPER_KEY, "Keys.F12")
                .unwrap_or_else(|| "Snipping".to_string()),
            f12_command: registry::read_hkcu_string(H_SUPER_KEY, "Keys.F12Command"),
            f11_f12_supported: crate::features::hotkeys::f11_f12_supported(),
            win_lock: crate::features::win_key_lock::read_state(),
            custom_binds: crate::features::custom_binds::read_state(),
        },
        touchpad: TouchpadState {
            present: touchpad::is_present(),
            vibration: registry::read_hkcu_string(H_SUPER_KEY, "Touchpad.Vibration"),
            press_sensitivity: registry::read_hkcu_string(
                H_SUPER_KEY,
                "Touchpad.PressSensitivity",
            ),
            brightness_edge: registry::read_hkcu_flag(
                H_SUPER_KEY,
                "Touchpad.Edge.Brightness",
            )
            .unwrap_or(true),
            volume_edge: registry::read_hkcu_flag(H_SUPER_KEY, "Touchpad.Edge.Volume")
                .unwrap_or(true),
            knuckle_screenshot: registry::read_hkcu_flag(
                H_SUPER_KEY,
                "Touchpad.KnuckleScreenshot",
            )
            .unwrap_or(false),
            window_corners: registry::read_hkcu_flag(H_SUPER_KEY, "Touchpad.WindowCorners")
                .unwrap_or(false),
        },
        display: display::read_state(),
        external_monitors: external_monitors_for(include_sensors),
        sync_external_brightness: crate::features::external_display::is_sync_enabled(),
        dps_disabled: win32::is_service_disabled("DPS"),
        oem_services_active: crate::maintenance::installer::is_oem_services_active(),
        qax_services_installed: crate::maintenance::installer::is_security_services_installed(),
        qax_services_running: crate::maintenance::installer::is_security_services_running(),
        sound: SoundState {
            spatial_supported: devices::is_spatial_audio_supported(),
            spatial_audio: devices::is_spatial_audio(),
            mic_scene_supported: crate::features::audio::is_mic_scene_supported(),
            mic_scene: crate::features::audio::read_mic_scene(),
            outputs: crate::features::audio::list_output_endpoints(),
        },
        camera_off: devices::is_camera_off(),
        mic_muted: devices::is_mic_muted(),
        touchscreen_supported: devices::is_touchscreen_supported(),
        touchscreen_off: devices::is_touchscreen_disabled().unwrap_or(false),
        touchpad_enabled: devices::is_touchpad_enabled(),
        touchpad_disable_with_mouse: devices::is_touchpad_disable_with_mouse(),
        wifi_enabled: devices::is_wifi_enabled(),
        vbs_enabled: devices::is_vbs_enabled(),
        osd_enabled: crate::ui::osd_window::is_osd_enabled(),
        bios_wmi_available: crate::hardware::bios::is_wmi_present(),
        lid_keep_ac,
        lid_keep_dc,
        lid_power_on_supported,
        lid_power_on_enabled,
        power_unlock_enabled: devices::is_power_unlock_enabled(),
        performance: PerformanceState {
            honor_supported: registry::read_hkcu_flag(H_SUPER_KEY, "Performance.Supported")
                .unwrap_or(true),
            hunter_supported: performance_mode::is_hunter_supported(),
            honor_mode: performance_mode::current_stored_state().to_string(),
            windows_mode: win32::get_power_overlay_mode().map(|s| s.to_string()),
        },
        power_tuning: crate::features::power_tuning::read_state(),
        app_profiles: crate::features::app_profiles::read_state(),
        pc_manager_compat: crate::features::pc_manager_compat::read_state(),
        keep_awake: keep_awake::snapshot(),
        gpu_mux: devices::read_gpu_mux_status(),
        cooling: crate::features::cooling::read_state(),
        gpu_oc: crate::features::gpu_oc::read_state(),
        metrics: crate::features::metrics::read_state(),
        app: AppPreferences {
            elevated: win32::is_elevated(),
            autostart: autostart::is_enabled(),
            language,
            theme,
            effective_dark,
            backdrop,
            tray_menu_style: read_tray_menu_style(),
            clipboard_enabled: crate::features::clipboard::is_enabled(),
            clipboard_max_items: crate::features::clipboard::max_items(),
            installed: crate::maintenance::installer::is_installed(),
            is_installed_copy: crate::maintenance::installer::is_installed_copy(),
            update_check: registry::read_hkcu_flag(H_SUPER_KEY, "App.UpdateCheck")
                .unwrap_or(true),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_appearance_and_tray_menu_styles() {
        assert!(write_tray_menu_style("huge").is_err());
        assert!(write_tray_menu_style("").is_err());
        assert!(write_appearance("sepia", "mica").is_err());
        assert!(write_appearance("dark", "glass").is_err());
    }

    #[test]
    fn normalizes_appearance_defaults_and_resolves_explicit_dark_light() {
        assert_eq!(normalize_tray_menu_style(None), "large");
        assert_eq!(normalize_tray_menu_style(Some("invalid")), "large");
        assert_eq!(normalize_tray_menu_style(Some("standard")), "standard");

        assert_eq!(
            normalize_appearance(None, Some("unknown")),
            ("system".to_string(), "acrylic".to_string())
        );
        assert_eq!(
            normalize_appearance(Some("dark"), Some("mica")),
            ("dark".to_string(), "mica".to_string())
        );
        assert!(resolved_dark("dark"));
        assert!(!resolved_dark("light"));
    }

    #[test]
    fn serializes_state_structs_as_camel_case_json() {
        let snap = AppSnapshot {
            specs: specs::MachineSpecs {
                laptop_name: "MagicBook Pro 16".into(),
                laptop_details: "DRA-XX".into(),
                cpu_name: "Ultra 7 155H".into(),
                gpu_name: "RTX 4060".into(),
                ram_gb: Some(16),
                vram_gb: Some(8),
                storage_text: Some("1 TB".into()),
                has_discrete_gpu: true,
            },
            power: win32::PowerState {
                plugged_in: true,
                charging: false,
                percent: Some(80),
                seconds_left: None,
            },
            battery_watts: Some(0.0),
            battery_health: None,
            sensors: sensors::SensorSnapshot::default(),
            charge: ChargeState {
                current: Some("Office".into()),
                chosen: Some("Office".into()),
                once: false,
                turbo_supported: true,
                turbo_enabled: false,
            },
            keyboard: KeyboardState {
                supported: true,
                current: Some("Dim".into()),
                chosen: Some("Dim".into()),
                auto_supported: true,
                idle_seconds: 30,
                schedule_enabled: false,
                schedule_start_hour: 19,
                schedule_end_hour: 7,
                schedule_level: "Dim".into(),
                off_on_lock: true,
                off_on_low_battery: false,
            },
            hotkeys: HotkeysState {
                fn_mode: Some("Function".into()),
                f10_action: "HSuper".into(),
                f10_command: None,
                f11_action: "ClipboardSidebar".into(),
                f11_command: None,
                f12_action: "Snipping".into(),
                f12_command: None,
                f11_f12_supported: true,
                win_lock: crate::features::win_key_lock::WinKeyLockState {
                    mode: "normal".into(),
                    ctrl_win_shortcut: true,
                },
                custom_binds: crate::features::custom_binds::CustomBindsState {
                    enabled: false,
                    binds: vec![],
                    capturing: false,
                    capture_target: None,
                    capture_preview: None,
                },
            },
            touchpad: TouchpadState {
                present: true,
                vibration: Some("Medium".into()),
                press_sensitivity: Some("Medium".into()),
                brightness_edge: true,
                volume_edge: true,
                knuckle_screenshot: false,
                window_corners: false,
            },
            display: crate::features::display::DisplayState {
                info: None,
                auto_rate: true,
                skip_auto_rate_fullscreen: true,
                saved_rate: Some(120),
                color_mode: "Standard".into(),
                native_white: false,
                color_supported: false,
                external_monitor_connected: false,
                external_only: false,
                black_curtain_active: false,
                drr_enabled: false,
                shadow_boost: "off".into(),
                eye_care: "off".into(),
                custom_icc_name: None,
            },
            external_monitors: vec![],
            sync_external_brightness: false,
            dps_disabled: false,
            oem_services_active: false,
            qax_services_installed: false,
            qax_services_running: false,
            sound: SoundState {
                spatial_supported: true,
                spatial_audio: Some(false),
                mic_scene_supported: false,
                mic_scene: None,
                outputs: vec![],
            },
            camera_off: false,
            mic_muted: Some(false),
            touchscreen_supported: false,
            touchscreen_off: false,
            touchpad_enabled: true,
            touchpad_disable_with_mouse: false,
            wifi_enabled: Some(true),
            vbs_enabled: false,
            osd_enabled: true,
            bios_wmi_available: false,
            lid_keep_ac: false,
            lid_keep_dc: false,
            lid_power_on_supported: false,
            lid_power_on_enabled: false,
            power_unlock_enabled: false,
            performance: PerformanceState {
                honor_supported: true,
                hunter_supported: true,
                honor_mode: "Smart".into(),
                windows_mode: Some("Balanced".into()),
            },
            power_tuning: crate::features::power_tuning::PowerTuningState {
                turbo_mode: "default".into(),
                igpu_mode: "balanced".into(),
                adaptive_brightness: false,
                sleep_hibernate_dc_secs: 0,
                battery_saver_threshold: 20,
                auto_saver_enabled: false,
                auto_saver_disable_turbo: true,
                auto_saver_dim_delta: 20,
            },
            app_profiles: crate::features::app_profiles::AppProfilesState {
                enabled: false,
                active_exe: None,
                rules: vec![],
            },
            pc_manager_compat: crate::features::pc_manager_compat::PcManagerCompatState {
                mode: "auto".into(),
                pc_manager_running: false,
                currently_yielding: false,
            },
            keep_awake: keep_awake::KeepAwakeState {
                active: false,
                until_iso: None,
                chosen_minutes: None,
                keep_screen_on: false,
                keep_apps_active: false,
                remote_mode: false,
            },
            gpu_mux: devices::GpuMuxStatus {
                supported: false,
                bios_setup: None,
                runtime_state: None,
                chosen_mode: "hybrid".into(),
                effective_mode: "Hybrid".into(),
            },
            cooling: crate::features::cooling::CoolingState {
                supported: true,
                custom_curve_supported: true,
                fan_clean_supported: true,
                fan_full: false,
                fan_clean_active: false,
                custom_curve_enabled: false,
                curve_preset: "default".into(),
                curve_cpu: [30; 10],
                curve_gpu: [30; 10],
            },
            gpu_oc: crate::features::gpu_oc::GpuOcState {
                nvapi_supported: false,
                dgpu_active: false,
                power_limits: None,
                core_offset_mhz: 0,
                mem_offset_mhz: 0,
                apply_on_boot: false,
                max_tgp_w: 80,
                max_temp_c: 87,
                cpu_wattage_w: 45,
                fps_limit: 0,
                nv_power_mode: "optimal".into(),
            },
            metrics: crate::features::metrics::MetricsState {
                recording: false,
                interval_secs: 5,
                csv_flush_secs: 0,
                hwinfo_export: false,
                storage_exists: false,
                samples: vec![],
            },
            app: AppPreferences {
                elevated: false,
                autostart: false,
                language: "Auto".into(),
                theme: "system".into(),
                effective_dark: true,
                backdrop: "acrylic".into(),
                tray_menu_style: "large".into(),
                clipboard_enabled: false,
                clipboard_max_items: 25,
                installed: false,
                is_installed_copy: false,
                update_check: true,
                version: "1.1.2".into(),
            },
        };
        let v = serde_json::to_value(&snap).unwrap();
        assert_eq!(v["specs"]["laptopName"], "MagicBook Pro 16");
        assert_eq!(v["power"]["pluggedIn"], true);
        assert_eq!(v["app"]["trayMenuStyle"], "large");
    }
}
