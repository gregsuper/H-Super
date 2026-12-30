use crate::hardware::bios::{self, BiosError};
use crate::native::registry::{self, H_SUPER_KEY};

const GROUP: u8 = 0x04;
const READ_CMD: u8 = 0x0E;
const SET_CMD: u8 = 0x0F;

pub fn decode_state(val: u8) -> Option<&'static str> {
    match val {
        0 => Some("Smart"),
        1 => Some("Performance"),
        3 => Some("Hunter"),
        _ => None,
    }
}

pub fn encode_state(state: &str) -> Result<u8, String> {
    match state.to_ascii_lowercase().as_str() {
        "smart" | "balanced" => Ok(0),
        "performance" => Ok(1),
        "hunter" => Ok(3),
        _ => Err(format!("Unknown performance state: {state}")),
    }
}

pub fn read_from_bios() -> Result<Option<&'static str>, BiosError> {
    bios::run(bios::command(GROUP, READ_CMD, &[]))
        .map(|reply| bios::byte(&reply, 1).and_then(decode_state))
}

pub fn publish_bios_mode(mode: &Result<Option<&str>, BiosError>) {
    match mode {
        Ok(Some(state)) => {
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Performance.Supported", Some(true));
            store_known_state(state);
        }
        Err(BiosError::Refused(_, _)) => {
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Performance.Supported", Some(false));
        }
        _ => {}
    }
}

pub fn sync_from_bios() -> Option<String> {
    let mode = read_from_bios();
    publish_bios_mode(&mode);
    mode.ok().flatten().map(str::to_string)
}

pub fn set_state(state: &str) -> Result<(), String> {
    let code = encode_state(state)?;
    bios::run(bios::command(GROUP, SET_CMD, &[code])).map_err(|e| e.to_string())?;
    if let Some(canonical) = decode_state(code) {
        store_known_state(canonical);
    }
    Ok(())
}

pub fn store_known_state(state: &str) {
    let is_hunter = state == "Hunter";
    let is_perf = state == "Performance";
    if is_hunter {
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Performance.HunterSupported", Some(true));
    }
    let _ = registry::write_hkcu_flag(
        H_SUPER_KEY,
        "Performance.Hunter",
        if is_hunter { Some(true) } else { None },
    );
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Performance.Active", Some(is_perf));
}

/// Returns true if this laptop supports the 3rd "Hunter" Fn+P mode (models with MUX dGPU
/// or models where BIOS/WMI has reported Hunter mode).
pub fn is_hunter_supported() -> bool {
    if registry::read_hkcu_flag(H_SUPER_KEY, "Performance.HunterSupported").unwrap_or(false)
        || current_stored_state() == "Hunter"
    {
        return true;
    }
    crate::features::gpu_mux::is_supported()
}

pub fn current_stored_state() -> String {
    if registry::read_hkcu_flag(H_SUPER_KEY, "Performance.Hunter").unwrap_or(false) {
        "Hunter".into()
    } else if registry::read_hkcu_flag(H_SUPER_KEY, "Performance.Active").unwrap_or(false) {
        "Performance".into()
    } else {
        "Smart".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_all_performance_states() {
        assert_eq!(encode_state("Smart").unwrap(), 0);
        assert_eq!(encode_state("balanced").unwrap(), 0);
        assert_eq!(encode_state("Performance").unwrap(), 1);
        assert_eq!(encode_state("HUNTER").unwrap(), 3);
        assert!(encode_state("Turbo").is_err());
        assert!(encode_state("").is_err());

        assert_eq!(decode_state(0), Some("Smart"));
        assert_eq!(decode_state(1), Some("Performance"));
        assert_eq!(decode_state(2), None);
        assert_eq!(decode_state(3), Some("Hunter"));
        assert_eq!(decode_state(255), None);
    }
}
