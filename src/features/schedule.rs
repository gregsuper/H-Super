use crate::hardware::privileged;
use crate::native::registry::{self, H_SUPER_KEY};
use chrono::Timelike;

pub fn should_be_on(hour: u32, start_hour: u32, end_hour: u32) -> bool {
    if start_hour == end_hour {
        return false;
    }
    if start_hour < end_hour {
        hour >= start_hour && hour < end_hour
    } else {
        hour >= start_hour || hour < end_hour
    }
}

pub fn desired_level<'a>(hour: u32, start_hour: u32, end_hour: u32, level: &'a str) -> &'a str {
    if should_be_on(hour, start_hour, end_hour) {
        level
    } else {
        "Off"
    }
}

pub fn is_enabled() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Light.ScheduleEnabled").unwrap_or(false)
}

pub fn set_enabled(on: bool) {
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.ScheduleEnabled", Some(on));
}

pub fn set_start_hour(hour: u32) {
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Light.ScheduleStartHour", Some(hour % 24));
}

pub fn set_end_hour(hour: u32) {
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Light.ScheduleEndHour", Some(hour % 24));
}

pub fn set_level(level: &str) {
    if matches!(level, "Dim" | "Bright") {
        let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.ScheduleLevel", Some(level));
    }
}

pub fn start_hour() -> u32 {
    registry::read_hkcu_dword(H_SUPER_KEY, "Light.ScheduleStartHour").unwrap_or(19) % 24
}

pub fn end_hour() -> u32 {
    registry::read_hkcu_dword(H_SUPER_KEY, "Light.ScheduleEndHour").unwrap_or(7) % 24
}

pub fn level() -> String {
    registry::read_hkcu_string(H_SUPER_KEY, "Light.ScheduleLevel")
        .filter(|s| matches!(s.as_str(), "Dim" | "Bright" | "Auto"))
        .unwrap_or_else(|| "Dim".into())
}

pub fn tick() -> bool {
    if !is_enabled() {
        return false;
    }
    let hour = chrono::Local::now().hour();
    let target = desired_level(hour, start_hour(), end_hour(), &level()).to_string();
    let current = registry::read_hkcu_string(H_SUPER_KEY, "Light.Current")
        .unwrap_or_else(|| "Off".into());
    if current == target {
        return false;
    }
    privileged::run_action("keyboard-light", &target, false).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daytime_window_works() {
        assert!(!should_be_on(8, 9, 17));
        assert!(should_be_on(9, 9, 17));
        assert!(should_be_on(16, 9, 17));
        assert!(!should_be_on(17, 9, 17));
    }

    #[test]
    fn overnight_window_wraps_midnight() {
        assert!(!should_be_on(18, 19, 7));
        assert!(should_be_on(19, 19, 7));
        assert!(should_be_on(23, 19, 7));
        assert!(should_be_on(0, 19, 7));
        assert!(should_be_on(6, 19, 7));
        assert!(!should_be_on(7, 19, 7));
    }

    #[test]
    fn equal_hours_never_turns_on() {
        for h in 0..24 {
            assert!(!should_be_on(h, 12, 12));
        }
        assert_eq!(desired_level(22, 19, 7, "Bright"), "Bright");
        assert_eq!(desired_level(12, 19, 7, "Bright"), "Off");
    }
}
