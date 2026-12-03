use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32::{self, DisplayInfo};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayState {
    pub info: Option<DisplayInfo>,
    pub auto_rate: bool,
    pub saved_rate: Option<u32>,
    pub color_mode: String,
    pub native_white: bool,
    pub color_supported: bool,
}

pub fn is_color_supported() -> bool {
    static HAS_INTEL_CLIB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let has_intel = *HAS_INTEL_CLIB.get_or_init(|| unsafe {
        windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::w!("ControlLib.dll"))
            .is_ok()
    });
    has_intel && crate::features::gpu_mux::read_status().effective_mode != "Discrete"
}

pub fn read_state() -> DisplayState {
    let info = win32::get_built_in_display_info();
    let auto_rate = registry::read_hkcu_flag(H_SUPER_KEY, "Display.AutoRate").unwrap_or(false);
    let saved_rate = registry::read_hkcu_dword(H_SUPER_KEY, "Display.RefreshRate");
    let color_mode = match registry::read_hkcu_dword(H_SUPER_KEY, "Display.ColorMode") {
        Some(1) => "sRGB",
        Some(2) => "DisplayP3",
        Some(3) => "AdobeRGB",
        _ => "Native",
    }
    .to_string();
    let native_white =
        registry::read_hkcu_flag(H_SUPER_KEY, "Display.NativeWhite").unwrap_or(true);

    DisplayState {
        info,
        auto_rate,
        saved_rate,
        color_mode,
        native_white,
        color_supported: is_color_supported(),
    }
}

pub fn set_refresh_rate(hz: u32) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Display.AutoRate", Some(false))?;
    registry::write_hkcu_dword(H_SUPER_KEY, "Display.RefreshRate", Some(hz))?;
    win32::set_built_in_refresh_rate(hz)
}

pub fn next_refresh_rate(available: &[u32], current: Option<u32>) -> Option<u32> {
    let mut rates = available.to_vec();
    rates.sort_unstable();
    rates.dedup();
    if rates.is_empty() {
        return None;
    }
    let cur = current.unwrap_or(rates[0]);
    Some(match rates.iter().position(|&r| r == cur) {
        Some(idx) => rates[(idx + 1) % rates.len()],
        None => rates[0],
    })
}

/// Cycles to the next supported refresh rate (e.g. 60 -> 90 -> 120 -> 60) for Fn+R.
pub fn cycle_refresh_rate() -> Result<u32, String> {
    let info = win32::get_built_in_display_info()
        .ok_or_else(|| "Built-in display not found".to_string())?;
    let next = next_refresh_rate(&info.available_hz, info.current_hz)
        .ok_or_else(|| "No refresh rates available".to_string())?;
    set_refresh_rate(next)?;
    Ok(next)
}

pub fn set_auto_rate(auto: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Display.AutoRate", Some(auto))?;
    if auto {
        if let Some(info) = win32::get_built_in_display_info() {
            let plugged = win32::get_power_state().plugged_in;
            let wanted = if plugged { info.highest_hz } else { 60 };
            if wanted > 0 {
                let _ = win32::set_built_in_refresh_rate(wanted);
            }
        }
    }
    Ok(())
}

pub fn color_mode_to_dword(mode: &str) -> u32 {
    match mode.to_ascii_lowercase().as_str() {
        "srgb" => 1,
        "displayp3" | "p3" => 2,
        "adobergb" => 3,
        _ => 0,
    }
}

pub fn dword_to_color_mode(val: Option<u32>) -> &'static str {
    match val {
        Some(1) => "sRGB",
        Some(2) => "DisplayP3",
        Some(3) => "AdobeRGB",
        _ => "Native",
    }
}

pub fn set_color_mode(mode: &str) -> Result<(), String> {
    registry::write_hkcu_dword(H_SUPER_KEY, "Display.ColorMode", Some(color_mode_to_dword(mode)))
}

pub fn set_native_white(on: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Display.NativeWhite", Some(on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_refresh_rates_sorted_and_deduplicated() {
        let rates = [165, 60, 120, 60, 165];
        assert_eq!(next_refresh_rate(&rates, Some(60)), Some(120));
        assert_eq!(next_refresh_rate(&rates, Some(120)), Some(165));
        assert_eq!(next_refresh_rate(&rates, Some(165)), Some(60));
        // Unknown current falls back to lowest
        assert_eq!(next_refresh_rate(&rates, Some(90)), Some(60));
        // Single rate stays on itself
        assert_eq!(next_refresh_rate(&[60], Some(60)), Some(60));
        // Empty list returns None
        assert_eq!(next_refresh_rate(&[], Some(60)), None);
    }

    #[test]
    fn maps_color_modes_roundtrip() {
        for (name, code) in [("Native", 0), ("sRGB", 1), ("DisplayP3", 2), ("AdobeRGB", 3)] {
            assert_eq!(color_mode_to_dword(name), code);
            assert_eq!(dword_to_color_mode(Some(code)), name);
        }
        assert_eq!(color_mode_to_dword("p3"), 2);
        assert_eq!(dword_to_color_mode(None), "Native");
        assert_eq!(dword_to_color_mode(Some(99)), "Native");
    }
}
