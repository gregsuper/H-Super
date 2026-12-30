use crate::features::{charge_limit, devices, drivers, fn_lock, keyboard_light, performance_mode};
use crate::maintenance::installer::qax;
use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;

// Preserve the existing --set-gpu-mode CLI contract. Only the internal
// helper uses ERROR_SUCCESS_REBOOT_REQUIRED to report the actual BIOS change.
pub const GPU_REBOOT_REQUIRED: u32 = 3010;

#[derive(Debug)]
pub enum ActionError {
    Detail(String),
    Service(qax::Error),
}

impl From<String> for ActionError {
    fn from(detail: String) -> Self {
        Self::Detail(detail)
    }
}

impl ActionError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Detail(_) => 1,
            Self::Service(error) => *error as i32,
        }
    }

    fn from_exit_code(action: &str, code: u32) -> Self {
        match action {
            "qianxin-services" => qax::Error::from_code(code).map(Self::Service),
            _ => None,
        }
        .unwrap_or_else(|| Self::Detail(format!("Elevated helper exited with code {code}")))
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Detail(detail) => detail,
            Self::Service(error) => error.message(),
        }
    }
}

fn gpu_result(code: u32) -> Result<bool, String> {
    match code {
        0 => Ok(false),
        GPU_REBOOT_REQUIRED => Ok(true),
        _ => Err(format!("GPU helper exited with code {code}")),
    }
}

pub fn apply_gpu_mode(mode: &str) -> Result<bool, String> {
    if win32::is_elevated() {
        return crate::features::gpu_mux::apply_mode(mode);
    }
    if !matches!(mode, "Smart" | "Hybrid" | "Integrated" | "Discrete") {
        return Err("Invalid graphics mode".into());
    }
    let code = win32::run_elevated_self(&format!("--set-gpu-mode-result {mode}"))?;
    let reboot = gpu_result(code)?;
    persist_user_state("gpu-mode", mode);
    Ok(reboot)
}

/// Runs a privileged hardware action in-process when elevated, or spawns an elevated copy
/// (`--set-<name> <value>`) through UAC when running in limited mode.
pub fn run_action(name: &str, value: &str, allow_uac: bool) -> Result<(), String> {
    if win32::is_elevated() {
        // run_local already persists the true resulting hardware state (e.g. fallback to Dim
        // if BIOS refuses Auto keyboard light). Do not overwrite it with the raw requested value.
        return run_local(name, value).map_err(|error| error.message().to_owned());
    }
    if !allow_uac {
        return Err("Administrator rights are required".into());
    }
    let exit_code = win32::run_elevated_self(&format!("--set-{name} \"{value}\""))?;
    if exit_code == 0 {
        // Persist in the interactive user's HKCU even if UAC elevated to a different admin account.
        persist_user_state(name, value);
        Ok(())
    } else {
        Err(ActionError::from_exit_code(name, exit_code)
            .message()
            .to_owned())
    }
}

fn persist_user_state(name: &str, value: &str) {
    match name {
        "charge-limit" => {
            if let Ok((s, e)) = charge_limit::range(value) {
                if let Some(canonical) = charge_limit::from_range(s, e) {
                    let _ =
                        registry::write_hkcu_string(H_SUPER_KEY, "Charge.Current", Some(canonical));
                }
            }
        }
        "keyboard-light" => {
            if let Ok(code) = keyboard_light::mode_byte(value) {
                if let Some(canonical) = keyboard_light::from_mode_byte(code) {
                    let _ =
                        registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some(canonical));
                    let _ =
                        registry::write_hkcu_string(H_SUPER_KEY, "Light.Chosen", Some(canonical));
                }
            }
        }
        "keyboard-light-timeout" => {
            if let Ok(secs) = value.parse::<u32>() {
                let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Light.IdleSeconds", Some(secs));
            }
        }
        "fn-mode" => {
            if let Ok(canonical) = fn_lock::canonical_mode(value) {
                let _ = registry::write_hkcu_string(H_SUPER_KEY, "Keys.FnMode", Some(canonical));
            }
        }
        "performance-mode" => {
            if let Ok(code) = performance_mode::encode_state(value) {
                if let Some(canonical) = performance_mode::decode_state(code) {
                    performance_mode::store_known_state(canonical);
                }
            }
        }
        "touchscreen-off" => {
            if let Ok(off) = parse_bool(value) {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Touchscreen.Off", Some(off));
            }
        }
        "camera-off" => {
            if let Ok(off) = parse_bool(value) {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Camera.Off", Some(off));
            }
        }
        "gpu-mode" => {
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Gpu.Mode", Some(value));
        }
        "charge-turbo" => {
            if let Ok(en) = parse_bool(value) {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.Turbo", Some(en));
            }
        }
        "lid-power-on" => {
            if let Ok(en) = parse_bool(value) {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "LidPowerOn.Enabled", Some(en));
            }
        }
        "power-unlock" => {
            if let Ok(en) = parse_bool(value) {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Power.Unlock", Some(en));
            }
        }
        _ => {}
    }
}

pub fn run_local(name: &str, value: &str) -> Result<(), ActionError> {
    match name {
        "charge-limit" => charge_limit::apply_preset(value),
        "charge-turbo" => charge_limit::set_charge_turbo(parse_bool(value)?),
        "lid-power-on" => devices::set_lid_power_on(parse_bool(value)?),
        "power-unlock" => devices::set_power_unlock(parse_bool(value)?),
        "reboot-uefi" => win32::reboot_to_uefi(),
        "enable-dps" => win32::enable_dps_service(),
        "oem-services" => {
            crate::maintenance::installer::set_oem_services_enabled(parse_bool(value)?)
        }
        "qianxin-services" => {
            return crate::maintenance::installer::set_security_services_enabled(parse_bool(
                value,
            )?)
            .map_err(ActionError::Service);
        }
        "cpu-turbo" => crate::features::power_tuning::set_turbo_mode(value),
        "sleep-hibernate" => {
            let secs: u32 = value
                .parse()
                .map_err(|_| format!("Invalid seconds: {value}"))?;
            crate::features::power_tuning::set_sleep_hibernate_dc_secs(secs)
        }
        "battery-saver" => {
            let pct: u32 = value
                .parse()
                .map_err(|_| format!("Invalid percent: {value}"))?;
            crate::features::power_tuning::set_battery_saver_threshold(pct)
        }
        "keyboard-light" => keyboard_light::apply_mode(value),
        "keyboard-light-timeout" => {
            let secs: u16 = value
                .parse()
                .map_err(|_| format!("Invalid timeout: {value}"))?;
            keyboard_light::apply_idle_timeout(secs)
        }
        "fn-mode" => fn_lock::set_mode(value),
        "performance-mode" => performance_mode::set_state(value),
        "camera-off" => devices::set_camera_off(parse_bool(value)?),
        "spatial-audio" => devices::set_spatial_audio(parse_bool(value)?),
        "touchscreen-off" => devices::set_touchscreen_disabled(parse_bool(value)?),
        "startup-enabled" => crate::maintenance::autostart::set_enabled(parse_bool(value)?),
        "gpu-bios-mode" => devices::set_gpu_bios_mode(value),
        "gpu-mode" => crate::features::gpu_mux::apply_mode(value).map(|_| ()),
        "fan-full" => crate::features::cooling::set_fan_full(parse_bool(value)?),
        "fan-custom" => crate::features::cooling::set_custom_curve_enabled(parse_bool(value)?),
        "fan-clean" => crate::features::cooling::set_fan_clean(parse_bool(value)?),
        "fan-preset" => crate::features::cooling::apply_curve_preset(value),
        "fan-point" => {
            let (i_s, v_s) = value
                .split_once(':')
                .ok_or_else(|| format!("Invalid fan-point format: {value}"))?;
            let idx: usize = i_s
                .parse()
                .map_err(|_| format!("Invalid fan index: {i_s}"))?;
            let val: u8 = v_s
                .parse()
                .map_err(|_| format!("Invalid fan percent: {v_s}"))?;
            crate::features::cooling::set_curve_point(idx, val)
        }
        "gpu-oc" => {
            let (c_s, m_s) = value
                .split_once(',')
                .ok_or_else(|| format!("Invalid gpu-oc format: {value}"))?;
            let core: i32 = c_s
                .parse()
                .map_err(|_| format!("Invalid core MHz: {c_s}"))?;
            let mem: i32 = m_s.parse().map_err(|_| format!("Invalid mem MHz: {m_s}"))?;
            crate::features::gpu_oc::apply_clocks(core, mem)
        }
        "gpu-power" => {
            let parts: Vec<&str> = value.split(',').collect();
            if parts.len() != 3 {
                return Err(format!("Invalid gpu-power format: {value}").into());
            }
            let tgp: u32 = parts[0]
                .parse()
                .map_err(|_| format!("Invalid TGP: {}", parts[0]))?;
            let temp: u32 = parts[1]
                .parse()
                .map_err(|_| format!("Invalid Temp: {}", parts[1]))?;
            let cpu: u32 = parts[2]
                .parse()
                .map_err(|_| format!("Invalid CPU W: {}", parts[2]))?;
            crate::features::gpu_oc::apply_power_limits(tgp, temp, cpu)
        }
        "nv-fps-limit" => {
            let fps: u32 = value
                .parse()
                .map_err(|_| format!("Invalid FPS limit: {value}"))?;
            crate::features::gpu_oc::set_fps_limit(fps)
        }
        "nv-power-mode" => crate::features::gpu_oc::set_nv_power_mode(value),
        "vbs-enabled" => devices::set_vbs_enabled(parse_bool(value)?),
        "touchpad-enabled" => devices::set_touchpad_enabled(parse_bool(value)?),
        "wifi-enabled" => devices::set_wifi_enabled(parse_bool(value)?),
        "backup-drivers" => drivers::run_backup_local(value),
        "install-drivers-dir" => {
            drivers::restore_drivers_from_dir(std::path::Path::new(value)).map(|_| ())
        }
        _ => Err(format!("Unknown privileged action: {name}")),
    }
    .map_err(ActionError::Detail)
}

fn parse_bool(s: &str) -> Result<bool, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "on" => Ok(true),
        "false" | "0" | "off" => Ok(false),
        _ => Err(format!("Invalid boolean value: {s}")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn gpu_helper_preserves_actual_bios_result() {
        assert_eq!(super::gpu_result(0), Ok(false));
        assert_eq!(super::gpu_result(3010), Ok(true));
        assert!(super::gpu_result(1).is_err());
    }

    use super::*;

    #[test]
    fn parses_boolean_cli_values_strictly() {
        for truthy in ["true", "TRUE", "1", " on "] {
            assert!(parse_bool(truthy).unwrap());
        }
        for falsy in ["false", "False", "0", "OFF"] {
            assert!(!parse_bool(falsy).unwrap());
        }
        for invalid in ["", "yes", "no", "2"] {
            assert!(parse_bool(invalid).is_err());
        }
    }

    #[test]
    fn elevated_errors_preserve_the_interactive_diagnostic() {
        use qax::Error::*;
        for error in [Unavailable, StartupUnknown, StillActive, NotRestored] {
            let local = ActionError::Service(error);
            let code = local.exit_code() as u32;
            let remote = ActionError::from_exit_code("qianxin-services", code);
            assert!(matches!(
                ActionError::from_exit_code("battery-saver", code),
                ActionError::Detail(_)
            ));
            assert!(matches!(remote, ActionError::Service(value) if value == error));
            assert_eq!(remote.message(), local.message());
            assert_eq!(ActionError::Detail(local.message().into()).exit_code(), 1);
        }
    }

    #[test]
    fn rejects_invalid_argument_formats_and_unknown_actions_safely() {
        assert!(run_local("unknown-action", "1").is_err());
        assert!(run_local("sleep-hibernate", "abc").is_err());
        assert!(run_local("battery-saver", "-5").is_err());
        assert!(run_local("keyboard-light-timeout", "999999").is_err());
        assert!(run_local("fan-point", "missing-colon").is_err());
        assert!(run_local("fan-point", "abc:50").is_err());
        assert!(run_local("fan-point", "0:999").is_err());
        assert!(run_local("gpu-oc", "100").is_err());
        assert!(run_local("gpu-oc", "abc,200").is_err());
        assert!(run_local("gpu-power", "50,80").is_err());
        assert!(run_local("gpu-power", "50,xyz,45").is_err());
        assert!(run_local("nv-fps-limit", "nan").is_err());
        assert!(run_local("camera-off", "maybe").is_err());
        assert!(run_action("unknown-action", "1", false).is_err());
    }
}
