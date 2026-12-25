use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::sync::{Mutex, OnceLock};

const UNTIL_TURNED_OFF: &str = "until turned off";
const VK_F15: u16 = 0x7E;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepAwakeState {
    pub active: bool,
    pub until_iso: Option<String>,
    pub chosen_minutes: Option<u32>,
    pub keep_screen_on: bool,
    pub keep_apps_active: bool,
    pub remote_mode: bool,
}

#[derive(Default)]
struct Inner {
    until: Option<DateTime<Utc>>,
    until_forever: bool,
    chosen_minutes: Option<u32>,
    watcher_running: bool,
}

static STATE: OnceLock<Mutex<Inner>> = OnceLock::new();

fn state_lock() -> &'static Mutex<Inner> {
    STATE.get_or_init(|| Mutex::new(Inner::default()))
}

fn snapshot_from(
    guard: &Inner,
    keep_screen_on: bool,
    keep_apps_active: bool,
    remote_mode: bool,
) -> KeepAwakeState {
    let active = guard.until_forever || guard.until.is_some();
    let until_iso = if guard.until_forever {
        Some(UNTIL_TURNED_OFF.to_string())
    } else {
        guard.until.map(|t| t.to_rfc3339())
    };
    KeepAwakeState {
        active,
        until_iso,
        chosen_minutes: guard.chosen_minutes,
        keep_screen_on,
        keep_apps_active,
        remote_mode,
    }
}

pub fn snapshot() -> KeepAwakeState {
    let keep_screen_on = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Screen").unwrap_or(false);
    let keep_apps_active = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Apps").unwrap_or(false);
    let remote_mode = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Remote").unwrap_or(false);
    let guard = state_lock().lock().unwrap();
    snapshot_from(&guard, keep_screen_on, keep_apps_active, remote_mode)
}

#[derive(Debug, PartialEq, Eq)]
enum StoredUntil {
    Forever,
    Active(DateTime<Utc>),
    Expired,
}

fn parse_stored_until(text: &str, now: DateTime<Utc>) -> StoredUntil {
    if text == UNTIL_TURNED_OFF {
        return StoredUntil::Forever;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        let utc = dt.with_timezone(&Utc);
        if utc > now {
            return StoredUntil::Active(utc);
        }
    }
    StoredUntil::Expired
}

pub fn resume_if_needed() {
    let stored = registry::read_hkcu_string(H_SUPER_KEY, "Awake.Until");
    let remote = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Remote").unwrap_or(false);
    if let Some(text) = stored {
        match parse_stored_until(&text, Utc::now()) {
            StoredUntil::Forever => {
                let _ = start(None);
                return;
            }
            StoredUntil::Active(utc) => {
                let mins =
                    registry::read_hkcu_dword(H_SUPER_KEY, "Awake.Minutes").filter(|&m| m > 0);
                begin_until(Some(utc), false, mins);
                return;
            }
            StoredUntil::Expired => {}
        }
        let _ = registry::write_hkcu_string(H_SUPER_KEY, "Awake.Until", None);
        let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Awake.Minutes", None);
    } else if remote {
        let _ = start(None);
    }
}

pub fn start(minutes: Option<u32>) -> Result<(), String> {
    match minutes {
        Some(m) if m > 0 => {
            let end = Utc::now() + Duration::minutes(m as i64);
            begin_until(Some(end), false, Some(m));
        }
        _ => begin_until(None, true, None),
    }
    Ok(())
}

fn begin_until(until: Option<DateTime<Utc>>, forever: bool, chosen_minutes: Option<u32>) {
    let need_watcher = {
        let mut guard = state_lock().lock().unwrap();
        guard.until = until;
        guard.until_forever = forever;
        guard.chosen_minutes = chosen_minutes;
        let start_w = !guard.watcher_running;
        guard.watcher_running = true;
        start_w
    };

    let until_str = if forever {
        UNTIL_TURNED_OFF.to_string()
    } else {
        until.map(|u| u.to_rfc3339()).unwrap_or_default()
    };
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Awake.Until", Some(&until_str));
    let _ = registry::write_hkcu_dword(
        H_SUPER_KEY,
        "Awake.Minutes",
        Some(chosen_minutes.unwrap_or(0)),
    );
    apply_execution_flags();

    if need_watcher {
        std::thread::spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            let (active, expired, keep_apps) = {
                let mut g = state_lock().lock().unwrap();
                let exp = !g.until_forever && g.until.is_some_and(|u| Utc::now() >= u);
                if exp {
                    g.until = None;
                    g.until_forever = false;
                    g.chosen_minutes = None;
                }
                let act = g.until_forever || g.until.is_some();
                let apps = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Apps").unwrap_or(false);
                if !act {
                    g.watcher_running = false;
                }
                (act, exp, apps)
            };
            if expired {
                let _ = registry::write_hkcu_string(H_SUPER_KEY, "Awake.Until", None);
                let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Awake.Minutes", None);
                win32::set_execution_state(false, false);
                break;
            }
            if !active {
                break;
            }
            if keep_apps {
                win32::tap_key(VK_F15);
            }
        });
    }
}

pub fn stop() {
    {
        let mut guard = state_lock().lock().unwrap();
        guard.until = None;
        guard.until_forever = false;
        guard.chosen_minutes = None;
    }
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Awake.Until", None);
    let _ = registry::write_hkcu_dword(H_SUPER_KEY, "Awake.Minutes", None);
    let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Awake.Remote", None);
    win32::set_execution_state(false, false);
}

pub fn set_keep_screen_on(on: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Awake.Screen", Some(on))?;
    apply_execution_flags();
    Ok(())
}

pub fn set_keep_apps_active(on: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Awake.Apps", Some(on))
}

pub fn start_remote_mode() -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Awake.Remote", Some(true))?;
    start(None)?;
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(800));
        win32::turn_monitor_off();
    });
    Ok(())
}

fn effective_keep_screen(active: bool, remote: bool, keep_screen_pref: bool) -> Option<bool> {
    if active {
        Some(!remote && keep_screen_pref)
    } else {
        None
    }
}

fn apply_execution_flags() {
    let active = {
        let guard = state_lock().lock().unwrap();
        guard.until_forever || guard.until.is_some()
    };
    let remote = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Remote").unwrap_or(false);
    let keep_screen_pref = registry::read_hkcu_flag(H_SUPER_KEY, "Awake.Screen").unwrap_or(false);
    match effective_keep_screen(active, remote, keep_screen_pref) {
        Some(keep_screen) => win32::set_execution_state(true, keep_screen),
        None => win32::set_execution_state(false, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stored_until_forever_future_expired_and_invalid() {
        let now = Utc::now();
        let future = now + Duration::minutes(30);
        let past = now - Duration::minutes(5);

        assert_eq!(
            parse_stored_until(UNTIL_TURNED_OFF, now),
            StoredUntil::Forever
        );
        assert_eq!(
            parse_stored_until(&future.to_rfc3339(), now),
            StoredUntil::Active(future)
        );
        assert_eq!(
            parse_stored_until(&past.to_rfc3339(), now),
            StoredUntil::Expired
        );
        assert_eq!(
            parse_stored_until(&now.to_rfc3339(), now),
            StoredUntil::Expired
        );
        assert_eq!(
            parse_stored_until("not-a-timestamp", now),
            StoredUntil::Expired
        );
    }

    #[test]
    fn builds_snapshots_and_suppresses_screen_wake_in_remote_mode() {
        let idle = Inner::default();
        let st_idle = snapshot_from(&idle, true, false, false);
        assert!(!st_idle.active);
        assert_eq!(st_idle.until_iso, None);
        assert_eq!(st_idle.chosen_minutes, None);

        let forever = Inner {
            until: None,
            until_forever: true,
            chosen_minutes: None,
            watcher_running: true,
        };
        let st_forever = snapshot_from(&forever, true, true, false);
        assert!(st_forever.active);
        assert_eq!(st_forever.until_iso.as_deref(), Some(UNTIL_TURNED_OFF));
        assert!(st_forever.keep_apps_active);

        let dt = Utc::now() + Duration::minutes(45);
        let timed = Inner {
            until: Some(dt),
            until_forever: false,
            chosen_minutes: Some(45),
            watcher_running: true,
        };
        let st_timed = snapshot_from(&timed, false, false, true);
        assert!(st_timed.active);
        assert_eq!(st_timed.chosen_minutes, Some(45));
        assert_eq!(st_timed.until_iso, Some(dt.to_rfc3339()));

        assert_eq!(effective_keep_screen(false, false, true), None);
        assert_eq!(effective_keep_screen(true, false, true), Some(true));
        assert_eq!(effective_keep_screen(true, false, false), Some(false));
        assert_eq!(effective_keep_screen(true, true, true), Some(false));
    }
}
