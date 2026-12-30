use crate::hardware::bios;
use crate::native::registry::{self, H_SUPER_KEY};

const READ_COMMAND: u64 = bios::command(0x03, 0x11, &[]);
const CHARGE_TURBO_READ_CMD: u64 = bios::command(0x06, 0x34, &[]);
const CHARGE_TURBO_SET_CMD: u8 = 0x33;

pub fn decode_charge_turbo(reply: &[u8]) -> Option<bool> {
    if reply.len() < 2 || reply[0] != 0 {
        return None;
    }
    match reply[1] {
        1 => Some(true),
        0 | 2 => Some(false),
        _ => None,
    }
}

/// Probes and reads BIOS Charge Turbo (`0x06 0x34`).
/// Returns `(supported, enabled)`.
pub fn read_charge_turbo() -> (bool, bool) {
    use std::sync::OnceLock;
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    if !crate::native::win32::is_elevated() {
        let sup = registry::read_hkcu_flag(H_SUPER_KEY, "Charge.TurboSupported").unwrap_or(false);
        let en = registry::read_hkcu_flag(H_SUPER_KEY, "Charge.Turbo").unwrap_or(false);
        return (sup, en);
    }
    if let Some(&false) = SUPPORTED.get() {
        return (false, false);
    }
    match bios::try_run(CHARGE_TURBO_READ_CMD).and_then(|r| decode_charge_turbo(&r)) {
        Some(en) => {
            let _ = SUPPORTED.set(true);
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.TurboSupported", Some(true));
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.Turbo", Some(en));
            (true, en)
        }
        None => {
            let _ = SUPPORTED.set(false);
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.TurboSupported", Some(false));
            (false, false)
        }
    }
}

pub fn set_charge_turbo(enabled: bool) -> Result<(), String> {
    let arg = if enabled { 1u8 } else { 0u8 };
    bios::run(bios::command(0x06, CHARGE_TURBO_SET_CMD, &[arg])).map_err(|e| e.to_string())?;
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.TurboSupported", Some(true));
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.Turbo", Some(enabled));
    Ok(())
}

pub fn range(preset: &str) -> Result<(u8, u8), String> {
    match preset.to_ascii_lowercase().as_str() {
        "home" => Ok((40, 70)),
        "office" => Ok((70, 90)),
        "travel" => Ok((95, 100)),
        "off" => Ok((0, 100)),
        _ => Err(format!("Unknown charge limit preset: {preset}")),
    }
}

pub fn from_range(start: u8, end: u8) -> Option<&'static str> {
    match (start, end) {
        (40, 70) => Some("Home"),
        (70, 90) => Some("Office"),
        (95, 100) => Some("Travel"),
        (0, 100) => Some("Off"),
        _ => None,
    }
}

pub fn read_ec_window() -> (Option<u8>, Option<u8>) {
    bios::try_run(READ_COMMAND)
        .map(|r| (bios::byte(&r, 1), bios::byte(&r, 2)))
        .unwrap_or((None, None))
}

pub fn apply_preset(preset: &str) -> Result<(), String> {
    let (start, end) = range(preset)?;
    if start == 0 && end == 100 {
        bios::run(bios::command(0x03, 0x10, &[0, 0])).map_err(|e| e.to_string())?;
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    bios::run(bios::command(0x03, 0x10, &[start, end])).map_err(|e| e.to_string())?;
    if let Some(canonical) = from_range(start, end) {
        let _ = registry::write_hkcu_string(H_SUPER_KEY, "Charge.Current", Some(canonical));
    }
    Ok(())
}

pub fn choose_preset(preset: &str) -> Result<(), String> {
    crate::hardware::privileged::run_action("charge-limit", preset, true)?;
    save_chosen(preset);
    Ok(())
}

pub fn save_chosen(preset: &str) {
    let canonical = match preset.to_ascii_lowercase().as_str() {
        "home" => "Home",
        "office" => "Office",
        "travel" => "Travel",
        _ => "Off",
    };
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Charge.Current", Some(canonical));
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Charge.Chosen", Some(canonical));
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.Once", None);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeOnceRestoreReason {
    ReachedFull,
    UnpluggedAfterCharge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeOnceDecision {
    Inactive,
    KeepOff { mark_saw_charger: bool },
    RestoreChosen(ChargeOnceRestoreReason),
}

/// Unified pure decision rule for "Charge to 100% once" across startup, resume,
/// battery percentage ticks, and AC/DC transitions.
pub fn evaluate_charge_once(
    once_active: bool,
    saw_charger: bool,
    plugged_in: bool,
    battery_pct: Option<u8>,
) -> ChargeOnceDecision {
    if !once_active {
        return ChargeOnceDecision::Inactive;
    }
    if plugged_in {
        if battery_pct.is_some_and(|p| p >= 100) {
            return ChargeOnceDecision::RestoreChosen(ChargeOnceRestoreReason::ReachedFull);
        }
        return ChargeOnceDecision::KeepOff {
            mark_saw_charger: !saw_charger,
        };
    }
    if saw_charger {
        ChargeOnceDecision::RestoreChosen(ChargeOnceRestoreReason::UnpluggedAfterCharge)
    } else {
        ChargeOnceDecision::KeepOff {
            mark_saw_charger: false,
        }
    }
}

pub fn reconcile_charge_once(
    plugged_in: bool,
    battery_pct: Option<u8>,
) -> Result<Option<ChargeOnceRestoreReason>, String> {
    let once = registry::read_hkcu_flag(H_SUPER_KEY, "Charge.Once").unwrap_or(false);
    let saw_charger =
        registry::read_hkcu_flag(H_SUPER_KEY, "Charge.OnceSawCharger").unwrap_or(false);
    match evaluate_charge_once(once, saw_charger, plugged_in, battery_pct) {
        ChargeOnceDecision::Inactive => Ok(None),
        ChargeOnceDecision::KeepOff { mark_saw_charger } => {
            if mark_saw_charger {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.OnceSawCharger", Some(true));
            }
            Ok(None)
        }
        ChargeOnceDecision::RestoreChosen(reason) => {
            set_charge_once(false, plugged_in)?;
            Ok(Some(reason))
        }
    }
}

pub fn set_charge_once(on: bool, plugged_in: bool) -> Result<(), String> {
    if on {
        crate::hardware::privileged::run_action("charge-limit", "Off", true)?;
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.Once", Some(true));
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.OnceSawCharger", Some(plugged_in));
    } else {
        let chosen = registry::read_hkcu_string(H_SUPER_KEY, "Charge.Chosen")
            .unwrap_or_else(|| "Home".into());
        crate::hardware::privileged::run_action("charge-limit", &chosen, true)?;
        save_chosen(&chosen);
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Charge.OnceSawCharger", None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_presets_to_ec_windows() {
        assert_eq!(range("Home").unwrap(), (40, 70));
        assert_eq!(range("home").unwrap(), (40, 70));
        assert_eq!(range("OFFICE").unwrap(), (70, 90));
        assert_eq!(range("Travel").unwrap(), (95, 100));
        assert_eq!(range("Off").unwrap(), (0, 100));
        assert!(range("Invalid").is_err());
        assert!(range("").is_err());

        for name in ["Home", "Office", "Travel", "Off"] {
            let (s, e) = range(name).unwrap();
            assert_eq!(from_range(s, e), Some(name));
        }
        assert_eq!(from_range(55, 80), None);
        assert_eq!(from_range(0, 0), None);
    }

    #[test]
    fn decodes_charge_turbo_bios_replies() {
        assert_eq!(decode_charge_turbo(&[0x00, 0x01]), Some(true));
        assert_eq!(decode_charge_turbo(&[0x00, 0x00]), Some(false));
        assert_eq!(decode_charge_turbo(&[0x00, 0x02]), Some(false));
        assert_eq!(decode_charge_turbo(&[0x01, 0x01]), None);
        assert_eq!(decode_charge_turbo(&[0x00]), None);
    }

    #[test]
    fn charge_once_state_machine_handles_charging_full_unplug_and_restart() {
        assert_eq!(
            evaluate_charge_once(false, false, true, Some(100)),
            ChargeOnceDecision::Inactive
        );
        // Enabled on battery before plugging in: stays Off without restoring early
        assert_eq!(
            evaluate_charge_once(true, false, false, Some(50)),
            ChargeOnceDecision::KeepOff {
                mark_saw_charger: false
            }
        );
        // Plugged in at 80%: keeps Off and records SawCharger
        assert_eq!(
            evaluate_charge_once(true, false, true, Some(80)),
            ChargeOnceDecision::KeepOff {
                mark_saw_charger: true
            }
        );
        // Restart while still charging at 85% with SawCharger=true: still stays Off
        assert_eq!(
            evaluate_charge_once(true, true, true, Some(85)),
            ChargeOnceDecision::KeepOff {
                mark_saw_charger: false
            }
        );
        // Reaches 100% while plugged in: restores chosen preset automatically
        assert_eq!(
            evaluate_charge_once(true, true, true, Some(100)),
            ChargeOnceDecision::RestoreChosen(ChargeOnceRestoreReason::ReachedFull)
        );
        // Unplugged at 85% (or restarted on battery after sleeping unplugged): restores chosen preset
        assert_eq!(
            evaluate_charge_once(true, true, false, Some(85)),
            ChargeOnceDecision::RestoreChosen(ChargeOnceRestoreReason::UnpluggedAfterCharge)
        );
    }
}
