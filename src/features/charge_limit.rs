use crate::hardware::bios;
use crate::native::registry::{self, H_SUPER_KEY};

const READ_COMMAND: u64 = bios::command(0x03, 0x11, &[]);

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
}
