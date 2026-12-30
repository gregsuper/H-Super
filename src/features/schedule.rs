use crate::features::keyboard_light;
use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;
use chrono::{DateTime, Local, Timelike};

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

pub fn desired_level(hour: u32, start_hour: u32, end_hour: u32, level: &str) -> &str {
    if should_be_on(hour, start_hour, end_hour) {
        level
    } else {
        "Off"
    }
}

pub fn is_enabled() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Light.ScheduleEnabled").unwrap_or(false)
}

pub fn slot_id_at(now: DateTime<Local>, start_hour: u32, end_hour: u32) -> String {
    let h = now.hour();
    let in_window = should_be_on(h, start_hour, end_hour);
    let state = if in_window { "on" } else { "off" };
    // Keep one continuous slot across midnight for overnight windows (e.g. 19:00 -> 07:00)
    let anchor_date = if in_window && start_hour > end_hour && h < end_hour {
        now.date_naive()
            .pred_opt()
            .unwrap_or_else(|| now.date_naive())
    } else {
        now.date_naive()
    };
    format!("{anchor_date}:{state}:{start_hour}-{end_hour}")
}

pub fn is_slot_paused(paused_slot: Option<&str>, current_slot: &str) -> bool {
    paused_slot == Some(current_slot)
}

pub fn mark_manual_override() {
    if !is_enabled() {
        return;
    }
    let slot = slot_id_at(Local::now(), start_hour(), end_hour());
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.SchedulePausedSlot", Some(&slot));
}

pub fn clear_manual_override() {
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.SchedulePausedSlot", None);
}

pub fn set_enabled(on: bool) {
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.ScheduleEnabled", Some(on));
    clear_manual_override();
}

pub fn set_start_hour(hour: u32) {
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Light.ScheduleStartHour", Some(hour % 24));
    clear_manual_override();
}

pub fn set_end_hour(hour: u32) {
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Light.ScheduleEndHour", Some(hour % 24));
    clear_manual_override();
}

pub fn set_level(level: &str) {
    if matches!(level, "Dim" | "Bright") {
        let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.ScheduleLevel", Some(level));
        clear_manual_override();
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

fn target_at<'a>(
    now: DateTime<Local>,
    start: u32,
    end: u32,
    level: &'a str,
    paused: Option<&str>,
) -> Option<&'a str> {
    if is_slot_paused(paused, &slot_id_at(now, start, end)) {
        return None;
    }
    Some(desired_level(now.hour(), start, end, level))
}

fn scheduled_target() -> Option<String> {
    if !is_enabled() {
        return None;
    }
    let paused = registry::read_hkcu_string(H_SUPER_KEY, "Light.SchedulePausedSlot");
    let level = level();
    let target = target_at(
        Local::now(),
        start_hour(),
        end_hour(),
        &level,
        paused.as_deref(),
    )?;
    if paused.is_some() {
        clear_manual_override();
    }
    Some(target.to_owned())
}

fn restore_target<'a>(scheduled: Option<&'a str>, previous: Option<&'a str>) -> Option<&'a str> {
    scheduled.or_else(|| previous.filter(|&mode| mode != "Off"))
}

pub fn resolve_restore_after_suppression(previous: Option<&str>) -> Option<String> {
    restore_target(scheduled_target().as_deref(), previous).map(str::to_owned)
}

#[derive(Clone, Copy, PartialEq)]
enum Trigger {
    Tick,
    Resume,
}

impl Trigger {
    fn active(self, enabled: bool, suppressed: bool) -> bool {
        !suppressed && (enabled || self == Self::Resume)
    }

    fn target<'a>(self, scheduled: Option<&'a str>, chosen: Option<&'a str>) -> Option<&'a str> {
        match self {
            Self::Tick => scheduled,
            Self::Resume => scheduled.or(chosen),
        }
    }
}

fn sync_mode(
    target: &str,
    cached: Option<&str>,
    chosen: Option<&str>,
    observed: Option<&str>,
    apply: impl FnOnce(&str) -> Result<(), String>,
    publish: impl FnOnce(&str),
) -> bool {
    if observed != Some(target) {
        return apply(target).is_ok();
    }
    if cached == Some(target) && chosen == Some(target) {
        return false;
    }
    publish(target);
    true
}

fn reconcile(trigger: Trigger) -> bool {
    if !win32::is_elevated()
        || !win32::is_active_console_session()
        || !trigger.active(is_enabled(), keyboard_light::is_temporarily_suppressed())
        || !keyboard_light::is_supported()
    {
        return false;
    }
    let observed = keyboard_light::read_effective_mode();
    let scheduled = scheduled_target();
    let chosen = registry::read_hkcu_string(H_SUPER_KEY, "Light.Chosen");
    let Some(target) = trigger.target(scheduled.as_deref(), chosen.as_deref()) else {
        return false;
    };
    sync_mode(
        target,
        registry::read_hkcu_string(H_SUPER_KEY, "Light.Current").as_deref(),
        chosen.as_deref(),
        observed.as_deref(),
        keyboard_light::apply_scheduled_mode,
        |mode| keyboard_light::publish_mode(mode, keyboard_light::LightChangeSource::Automatic),
    )
}

pub fn tick() -> bool {
    reconcile(Trigger::Tick)
}

pub fn resume() {
    reconcile(Trigger::Resume);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_tick_compares_the_device_even_when_cached_off() {
        let mut writes = vec![];
        let changed = sync_mode(
            "Off",
            Some("Off"),
            Some("Off"),
            Some("Bright"),
            |mode| {
                writes.push(mode.to_string());
                Ok(())
            },
            |_| panic!("a successful device write already publishes the mode"),
        );
        assert!(changed);
        assert_eq!(writes, ["Off"]);
    }

    #[test]
    fn matching_hardware_repairs_both_display_and_future_restore_modes() {
        for (cached, chosen) in [
            (None, None),
            (Some("Dim"), Some("Bright")),
            (Some("Off"), Some("Dim")),
            (Some("Dim"), Some("Dim")),
        ] {
            let mut published = None;
            let changed = sync_mode(
                "Dim",
                cached,
                chosen,
                Some("Dim"),
                |_| panic!("redundant device write"),
                |mode| {
                    published = Some(mode.to_owned());
                },
            );
            assert_eq!(changed, cached != Some("Dim") || chosen != Some("Dim"));
            assert_eq!(published.is_some(), changed);
        }
    }

    #[test]
    fn resume_uses_the_new_slot_unless_paused_or_suppressed() {
        use chrono::TimeZone;
        let morning = Local.with_ymd_and_hms(2026, 12, 26, 8, 0, 0).unwrap();
        let scheduled = target_at(morning, 19, 7, "Dim", None);
        let slot = slot_id_at(morning, 19, 7);
        let paused = target_at(morning, 19, 7, "Dim", Some(&slot));
        let chosen = Some("Bright");
        assert_eq!(Trigger::Resume.target(scheduled, chosen), Some("Off"));
        assert_eq!(Trigger::Resume.target(paused, chosen), Some("Bright"));
        assert_eq!(Trigger::Tick.target(paused, chosen), None);
        assert!(Trigger::Resume.active(false, false));
        assert!(!Trigger::Resume.active(true, true));
        assert!(!Trigger::Tick.active(false, false));
    }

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

    #[test]
    fn manual_override_holds_across_midnight_and_expires_at_boundary() {
        use chrono::TimeZone;
        let evening = Local.with_ymd_and_hms(2026, 12, 25, 22, 0, 0).unwrap();
        let after_midnight = Local.with_ymd_and_hms(2026, 12, 26, 2, 30, 0).unwrap();
        let morning_boundary = Local.with_ymd_and_hms(2026, 12, 26, 7, 0, 0).unwrap();

        let slot_evening = slot_id_at(evening, 19, 7);
        let slot_night = slot_id_at(after_midnight, 19, 7);
        let slot_morning = slot_id_at(morning_boundary, 19, 7);

        assert_eq!(slot_evening, slot_night);
        assert!(is_slot_paused(Some(&slot_evening), &slot_night));
        assert_ne!(slot_evening, slot_morning);
        assert!(!is_slot_paused(Some(&slot_evening), &slot_morning));

        // Year boundary overnight window (Dec 31 23:00 -> Jan 1 02:00 share one slot)
        let dec31 = Local.with_ymd_and_hms(2026, 12, 31, 23, 0, 0).unwrap();
        let jan1 = Local.with_ymd_and_hms(2027, 1, 1, 2, 0, 0).unwrap();
        assert_eq!(slot_id_at(dec31, 19, 7), slot_id_at(jan1, 19, 7));

        // Daytime window (08:00 -> 18:00): distinct on/off slots on same day and next day
        let day_on = Local.with_ymd_and_hms(2026, 6, 10, 12, 0, 0).unwrap();
        let day_off = Local.with_ymd_and_hms(2026, 6, 10, 20, 0, 0).unwrap();
        let next_day_on = Local.with_ymd_and_hms(2026, 6, 11, 12, 0, 0).unwrap();
        assert_ne!(slot_id_at(day_on, 8, 18), slot_id_at(day_off, 8, 18));
        assert_ne!(slot_id_at(day_on, 8, 18), slot_id_at(next_day_on, 8, 18));
    }

    #[test]
    fn suppresses_schedule_ticks_during_lock_or_low_battery_and_recomputes_on_lift() {
        use chrono::TimeZone;
        let t1 = Local.with_ymd_and_hms(2026, 12, 25, 21, 0, 0).unwrap();
        let t2 = Local.with_ymd_and_hms(2026, 12, 25, 21, 1, 0).unwrap();

        // Repeated ticks while suppressed (low battery 19% or Win+L lock) must NEVER turn light back on
        assert!(!Trigger::Tick.active(true, true));

        // Once suppression lifts while still in the 19..7 window (and not paused), schedule restores Dim
        assert_eq!(
            restore_target(target_at(t2, 19, 7, "Dim", None), Some("Dim")),
            Some("Dim")
        );

        // If the slot changed during lock (locked at 21:00 Dim, unlocked at 08:00 Off), restore Off (not stale Dim!)
        let morning = Local.with_ymd_and_hms(2026, 12, 26, 8, 0, 0).unwrap();
        assert_eq!(
            restore_target(target_at(morning, 19, 7, "Dim", None), Some("Dim")),
            Some("Off")
        );

        // If user had manually paused this slot before lock, lifting lock in the same slot respects the pause
        let paused_evening = slot_id_at(t1, 19, 7);
        assert_eq!(
            restore_target(
                target_at(t2, 19, 7, "Dim", Some(&paused_evening)),
                Some("Off")
            ),
            None
        );
        // After slot boundary passes (morning), pause expires and schedule takes over
        assert_eq!(
            restore_target(
                target_at(morning, 19, 7, "Dim", Some(&paused_evening)),
                Some("Bright")
            ),
            Some("Off")
        );
    }
}
