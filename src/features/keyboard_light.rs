use crate::hardware::bios::{self, BiosError};
use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32::{self, SessionLockState};

const GROUP: u8 = 0x06;
const SET_MODE: u8 = 0x14;
const SET_AUTO_BRIGHTNESS: u8 = 0x15;
const SET_TIMEOUT: u8 = 0x11;
const READ_MODE: u8 = 0x13;

// Legacy Huawei/HONOR WMI keyboard backlight commands (MateBook / older MagicBook with F3 key)
const LEGACY_GROUP: u8 = 0x02;
const LEGACY_READ_LEVEL: u8 = 0x06; // \GLIV
const LEGACY_SET_LEVEL: u8 = 0x07; // \SLIV (0 = Off, 2 = Dim, 4 = Bright)

pub const IDLE_CHOICES: [u16; 5] = [0, 15, 30, 60, 300];

pub fn mode_byte(mode: &str) -> Result<u8, String> {
    match mode.to_ascii_lowercase().as_str() {
        "off" => Ok(0x02),
        "dim" => Ok(0x03),
        "bright" => Ok(0x04),
        "auto" => Ok(0x10),
        _ => Err(format!("Unknown keyboard light mode: {mode}")),
    }
}

pub fn from_mode_byte(code: u8) -> Option<&'static str> {
    match code {
        0x02 => Some("Off"),
        0x03 => Some("Dim"),
        0x04 => Some("Bright"),
        0x10 => Some("Auto"),
        _ => None,
    }
}

pub fn legacy_level_byte(mode: &str) -> Result<u8, String> {
    match mode.to_ascii_lowercase().as_str() {
        "off" => Ok(0),
        "dim" | "auto" => Ok(2),
        "bright" => Ok(4),
        _ => Err(format!("Unknown keyboard light mode: {mode}")),
    }
}

pub fn from_legacy_level_byte(code: u8) -> Option<&'static str> {
    match code {
        0 => Some("Off"),
        1 | 2 => Some("Dim"),
        3 | 4 => Some("Bright"),
        _ => None,
    }
}

pub fn read_raw_mode() -> Option<String> {
    if let Some(m) = bios::try_run(bios::command(GROUP, READ_MODE, &[]))
        .and_then(|r| bios::byte(&r, 1))
        .and_then(from_mode_byte)
    {
        return Some(m.to_string());
    }
    bios::try_run(bios::command(LEGACY_GROUP, LEGACY_READ_LEVEL, &[]))
        .and_then(|r| bios::byte(&r, 1))
        .and_then(from_legacy_level_byte)
        .map(|s| s.to_string())
}

fn try_apply_legacy(mode: &str, source: LightChangeSource) -> bool {
    let Ok(lvl) = legacy_level_byte(mode) else {
        return false;
    };
    let res = bios::run(bios::command(LEGACY_GROUP, LEGACY_SET_LEVEL, &[lvl]));
    let after_02_06 = bios::try_run(bios::command(LEGACY_GROUP, LEGACY_READ_LEVEL, &[]))
        .map(|r| format!("{:02X?}", &r[..r.len().min(6)]));
    crate::maintenance::logger::info(&format!(
        "KeyboardLight legacy 02_07({lvl}) => {:?}, after 02_06={after_02_06:?}",
        res.as_ref()
            .map(|r| format!("{:02X?}", &r[..r.len().min(6)]))
    ));
    match res {
        Ok(_) => {
            let canonical = from_legacy_level_byte(lvl).unwrap_or("Off");
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
            publish_mode(canonical, source);
            true
        }
        Err(_) => false,
    }
}

pub fn read_effective_mode() -> Option<String> {
    let raw = read_raw_mode()?;
    if raw == "Auto" {
        if let Some(emulated) = registry::read_hkcu_string(H_SUPER_KEY, "Light.Emulated") {
            return Some(emulated);
        }
    }
    Some(raw)
}

/// Probes once whether the laptop BIOS exposes WMI keyboard backlight control (`06 13`).
/// On supported models `06 13` returns a valid mode byte (`0x02`/`0x03`/`0x04`/`0x10`);
/// on EC-only F3 models like `HBB-WX9` BIOS 1.32 it returns `0x00`.
pub fn is_supported() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        if !crate::native::win32::is_elevated() {
            return registry::read_hkcu_flag(H_SUPER_KEY, "Light.Supported").unwrap_or(true);
        }
        let raw_b1 =
            bios::try_run(bios::command(GROUP, READ_MODE, &[])).and_then(|r| bios::byte(&r, 1));
        let ok = raw_b1.and_then(from_mode_byte).is_some();
        crate::maintenance::logger::info(&format!(
            "KeyboardLight probe: 06_13[1]={:?} (supported={ok})",
            raw_b1.map(|b| format!("0x{b:02X}"))
        ));
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.Supported", Some(ok));
        ok
    })
}

/// Probes once (on first elevated launch) whether the BIOS accepts Auto keyboard backlight (`0x10`),
/// caching the result in `HKCU\Software\HSuper\Light.AutoSupported` so unsupported models never
/// show a disappearing "Auto" option.
pub fn probe_auto_supported_once() {
    if !crate::native::win32::is_elevated() || !is_supported() {
        return;
    }
    if registry::read_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported").is_some() {
        return;
    }
    let prev = read_raw_mode();
    if prev.as_deref() == Some("Auto") {
        let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(true));
        return;
    }
    match bios::run(bios::command(GROUP, SET_MODE, &[0x10])) {
        Ok(_) => {
            // Supported — immediately restore previous level so LED doesn't stay changed
            if let Some(prev_mode) = prev {
                if let Ok(prev_code) = mode_byte(&prev_mode) {
                    let _ = bios::run(bios::command(GROUP, SET_MODE, &[prev_code]));
                }
            }
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(true));
        }
        Err(BiosError::Refused(1, _)) => {
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
        }
        Err(_) => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightChangeSource {
    Manual,
    Automatic,
    TemporaryOff,
}

fn should_pause_schedule(source: LightChangeSource) -> bool {
    source == LightChangeSource::Manual
}

pub(super) fn publish_mode(mode: &str, source: LightChangeSource) {
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some(mode));
    if source != LightChangeSource::TemporaryOff {
        let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Chosen", Some(mode));
    }
    if should_pause_schedule(source) {
        crate::features::schedule::mark_manual_override();
    }
}

pub fn apply_mode(mode: &str) -> Result<(), String> {
    let mut retries = LIGHT_RETRIES.lock().unwrap_or_else(|e| e.into_inner());
    apply_mode_internal(mode, LightChangeSource::Manual)?;
    remember_manual_mode(&mut retries)
}

pub fn record_hotkey(mode: &str) {
    let mut retries = LIGHT_RETRIES.lock().unwrap_or_else(|e| e.into_inner());
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
    publish_mode(mode, LightChangeSource::Manual);
    let _ = remember_manual_mode(&mut retries);
}

fn remember_manual_mode(retries: &mut [Option<bool>; 2]) -> Result<(), String> {
    let mut state = load_suppression_state();
    if state.is_suppressed() {
        // Keep the active causes so a low-battery tick cannot undo the manual choice.
        state.saved_mode =
            registry::read_hkcu_string(H_SUPER_KEY, "Light.Current").filter(|value| value != "Off");
        save_suppression_state(&state)?;
    }
    retries
        .iter_mut()
        .filter(|v| **v == Some(true))
        .for_each(|v| *v = None);
    Ok(())
}

pub fn apply_scheduled_mode(mode: &str) -> Result<(), String> {
    apply_mode_internal(mode, LightChangeSource::Automatic)
}

fn apply_mode_internal(mode: &str, source: LightChangeSource) -> Result<(), String> {
    let code = mode_byte(mode)?;
    let canonical = from_mode_byte(code).unwrap_or("Off");
    let res = bios::run(bios::command(GROUP, SET_MODE, &[code]));
    crate::maintenance::logger::info(&format!(
        "KeyboardLight apply({mode}): 06_14(0x{code:02X})={:?}",
        res.as_ref()
            .map(|r| format!("{:02X?}", &r[..r.len().min(6)]))
    ));
    match res {
        Ok(_) => {
            // Some legacy BIOSes (e.g. HBB-WX9) return status 0 to 06_14 without changing the LED
            // (and 06_13 returns [00, 00, ...] => None); verify via 06_13 and if it doesn't match,
            // fall through to legacy 02_07 (\SLIV).
            let after_mode = bios::try_run(bios::command(GROUP, READ_MODE, &[]))
                .and_then(|r| bios::byte(&r, 1))
                .and_then(from_mode_byte);
            if after_mode != Some(canonical) {
                crate::maintenance::logger::info(&format!(
                    "KeyboardLight 06_14 accepted but 06_13 is {after_mode:?} (expected {canonical}); trying legacy 02_07"
                ));
                if try_apply_legacy(mode, source) {
                    return Ok(());
                }
            }
            if code == 0x10 {
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(true));
            }
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
            publish_mode(canonical, source);
            Ok(())
        }
        Err(BiosError::Refused(1, _)) if code != 0x10 => {
            if bios::run(bios::command(GROUP, SET_MODE, &[0x10])).is_err() {
                if try_apply_legacy(mode, source) {
                    return Ok(());
                }
                let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
                return Err(crate::i18n::t(
                    "Keyboard backlight is controlled by hardware (F3) on this model.",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            let pct = match mode.to_ascii_lowercase().as_str() {
                "dim" => 50,
                "bright" => 100,
                _ => 0,
            };
            bios::run(bios::command(GROUP, SET_AUTO_BRIGHTNESS, &[pct]))
                .map_err(|e| e.to_string())?;
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", Some(canonical));
            publish_mode(canonical, source);
            Ok(())
        }
        Err(BiosError::Refused(1, _)) if code == 0x10 => {
            let _ = registry::write_hkcu_flag(H_SUPER_KEY, "Light.AutoSupported", Some(false));
            if bios::run(bios::command(GROUP, SET_MODE, &[0x03])).is_err() {
                if try_apply_legacy("Dim", source) {
                    return Ok(());
                }
                return Err(crate::i18n::t(
                    "Keyboard backlight is controlled by hardware (F3) on this model.",
                ));
            }
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Emulated", None);
            publish_mode("Dim", source);
            Ok(())
        }
        Err(BiosError::Refused(_, _)) => {
            if try_apply_legacy(mode, source) {
                return Ok(());
            }
            Err(crate::i18n::t(
                "Keyboard backlight is controlled by hardware (F3) on this model.",
            ))
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn get_idle_timeout() -> Option<u16> {
    bios::try_run(bios::command(GROUP, 0x12, &[]))
        .and_then(|reply| bios::word(&reply, 1))
        .or_else(|| {
            registry::read_hkcu_dword(H_SUPER_KEY, "Light.IdleSeconds")?
                .try_into()
                .ok()
        })
}

pub fn apply_idle_timeout(seconds: u16) -> Result<(), String> {
    if !IDLE_CHOICES.contains(&seconds) {
        return Err(format!("Unsupported keyboard idle timeout: {seconds}"));
    }
    let lo = (seconds & 0xFF) as u8;
    let hi = (seconds >> 8) as u8;
    bios::run(bios::command(GROUP, SET_TIMEOUT, &[lo, hi])).map_err(|e| e.to_string())?;
    registry::write_hkcu_dword(H_SUPER_KEY, "Light.IdleSeconds", Some(seconds as u32))
}

// ---- Smart Keyboard Backlight (Win+L lock & low battery < 20%) ----

pub fn is_off_on_lock() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Light.OffOnLock").unwrap_or(false)
}

pub fn set_off_on_lock(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Light.OffOnLock", Some(enabled))?;
    if !enabled && registry::read_hkcu_flag(H_SUPER_KEY, "Light.LockActive").unwrap_or(false) {
        change_suppression(true, SuppressionChange::Leave);
    }
    Ok(())
}

pub fn is_off_on_low_battery() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "Light.OffOnLowBattery").unwrap_or(false)
}

pub fn set_off_on_low_battery(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Light.OffOnLowBattery", Some(enabled))?;
    if !enabled && registry::read_hkcu_flag(H_SUPER_KEY, "Light.LowBattActive").unwrap_or(false) {
        change_suppression(false, SuppressionChange::Leave);
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SuppressionState {
    lock_active: bool,
    low_batt_active: bool,
    saved_mode: Option<String>,
}

impl SuppressionState {
    fn is_suppressed(&self) -> bool {
        self.lock_active || self.low_batt_active
    }

    /// Marks either lock or low-battery suppression active, capturing `current_mode`
    /// only when entering suppression from an unsuppressed state (so overlapping events
    /// never overwrite the original user mode with `"Off"`).
    fn enter(&mut self, is_lock: bool, current_mode: &str) -> bool {
        let was_suppressed = self.is_suppressed();
        if is_lock {
            self.lock_active = true;
        } else {
            self.low_batt_active = true;
        }
        if !was_suppressed && self.saved_mode.is_none() && current_mode != "Off" {
            self.saved_mode = Some(current_mode.to_string());
            true
        } else {
            false
        }
    }

    /// Clears either lock or low-battery suppression. Returns `Some(saved_mode)` ONLY
    /// when the last active suppression is lifted (and keeps `saved_mode` intact while
    /// another suppression still holds).
    fn leave(&mut self, is_lock: bool) -> Option<Option<String>> {
        if is_lock {
            self.lock_active = false;
        } else {
            self.low_batt_active = false;
        }
        if self.is_suppressed() {
            None
        } else {
            Some(self.saved_mode.take())
        }
    }
}

fn load_suppression_state() -> SuppressionState {
    let lock_active = registry::read_hkcu_flag(H_SUPER_KEY, "Light.LockActive").unwrap_or(false);
    let low_batt_active =
        registry::read_hkcu_flag(H_SUPER_KEY, "Light.LowBattActive").unwrap_or(false);
    let saved_mode = registry::read_hkcu_string(H_SUPER_KEY, "Light.BeforeSuppression")
        .or_else(|| registry::read_hkcu_string(H_SUPER_KEY, "Light.BeforeLock"))
        .or_else(|| registry::read_hkcu_string(H_SUPER_KEY, "Light.BeforeLowBatt"));
    SuppressionState {
        lock_active,
        low_batt_active,
        saved_mode,
    }
}

fn save_suppression_state(st: &SuppressionState) -> Result<(), String> {
    if st.is_suppressed() {
        registry::write_hkcu_string(
            H_SUPER_KEY,
            "Light.BeforeSuppression",
            st.saved_mode.as_deref(),
        )?;
    }
    registry::write_hkcu_flag(H_SUPER_KEY, "Light.LockActive", Some(st.lock_active))?;
    registry::write_hkcu_flag(H_SUPER_KEY, "Light.LowBattActive", Some(st.low_batt_active))?;
    if !st.is_suppressed() {
        for key in [
            "Light.BeforeLock",
            "Light.BeforeLowBatt",
            "Light.BeforeSuppression",
        ] {
            registry::write_hkcu_string(H_SUPER_KEY, key, None)?;
        }
    }
    Ok(())
}

pub fn is_temporarily_suppressed() -> bool {
    load_suppression_state().is_suppressed()
        || LIGHT_RETRIES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&Some(true))
}

// Serialize the two overlapping causes and keep a failed transition for the
// next tick. A newer event for that cause supersedes the pending request.
static LIGHT_RETRIES: std::sync::Mutex<[Option<bool>; 2]> = std::sync::Mutex::new([None; 2]);

#[derive(Clone, Copy)]
enum SuppressionChange {
    Enter,
    Leave,
    Restore,
}

struct LightMode {
    observed: Option<String>,
    chosen: Option<String>,
}

impl LightMode {
    fn read() -> Self {
        let observed = read_effective_mode();
        if let Some(mode) = &observed {
            let _ = registry::write_hkcu_string(H_SUPER_KEY, "Light.Current", Some(mode));
        }
        Self {
            observed,
            chosen: registry::read_hkcu_string(H_SUPER_KEY, "Light.Chosen"),
        }
    }
}

fn change_suppression_with(
    mut state: SuppressionState,
    is_lock: bool,
    active: bool,
    read: impl FnOnce() -> LightMode,
    resolve: impl FnOnce(Option<&str>) -> Option<String>,
    save: impl FnOnce(&SuppressionState) -> Result<(), String>,
    apply: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    if active {
        let mode = read();
        let previous = mode
            .chosen
            .as_deref()
            .or(mode.observed.as_deref())
            .ok_or("Cannot read keyboard backlight")?;
        state.enter(is_lock, previous);
        save(&state)?;
        if mode.observed.as_deref() != Some("Off") {
            apply("Off")?;
        }
    } else {
        if let Some(prev) = state.leave(is_lock) {
            if let Some(target) = resolve(prev.as_deref()) {
                let cur = read().observed.ok_or("Cannot read keyboard backlight")?;
                if cur != target && cur == "Off" {
                    apply(&target)?;
                }
            }
        }
        // Retain both the flag and the snapshot until restoration succeeds.
        save(&state)?;
    }
    Ok(())
}

fn change_suppression(is_lock: bool, change: SuppressionChange) {
    let mut retries = LIGHT_RETRIES.lock().unwrap_or_else(|e| e.into_inner());
    let pending = &mut retries[usize::from(is_lock)];
    let state = load_suppression_state();
    let was_active = if is_lock {
        state.lock_active
    } else {
        state.low_batt_active
    };
    let active = !matches!(change, SuppressionChange::Leave);
    let retry = pending.take() == Some(active);
    if active == was_active && !retry && !matches!(change, SuppressionChange::Restore) {
        return;
    }
    let result = change_suppression_with(
        state,
        is_lock,
        active,
        LightMode::read,
        crate::features::schedule::resolve_restore_after_suppression,
        save_suppression_state,
        |mode| {
            if active {
                apply_mode_internal(mode, LightChangeSource::TemporaryOff)
            } else {
                apply_scheduled_mode(mode)
            }
        },
    );
    if let Err(e) = result {
        *pending = Some(active);
        crate::maintenance::logger::warn(&format!("Keyboard backlight retry pending: {e}"));
    } else {
        crate::reactor::notify_refresh();
    }
}

/// No future schedule tick will run after removal. Restore the original mode
/// only if the keyboard still shows our temporary Off state.
pub fn restore_for_uninstall() -> Result<(), String> {
    let state = load_suppression_state();
    if !state.is_suppressed() {
        return Ok(());
    }
    if let Some(ref target) = state.saved_mode {
        let cur = read_effective_mode()
            .or_else(|| registry::read_hkcu_string(H_SUPER_KEY, "Light.Current"))
            .ok_or("Cannot read keyboard backlight")?;
        if cur == "Off" && target != "Off" {
            apply_scheduled_mode(target)?;
        }
    }
    save_suppression_state(&SuppressionState::default())
}

fn lock_suppression(session: SessionLockState, enabled: bool) -> Option<bool> {
    match session {
        SessionLockState::Locked => Some(enabled),
        SessionLockState::Unlocked => Some(false),
        SessionLockState::Unknown => None,
    }
}

fn battery_suppression(power: &win32::PowerState, enabled: bool) -> Option<bool> {
    if !enabled {
        return Some(false);
    }
    let pct = power.percent?;
    if power.plugged_in || pct >= 25 {
        Some(false)
    } else if pct <= 20 {
        Some(true)
    } else {
        LIGHT_RETRIES.lock().unwrap_or_else(|e| e.into_inner())[0]
    }
}

pub fn reconcile_suppression(power: &win32::PowerState, restoring: bool) {
    if !win32::is_elevated() || !is_supported() {
        return;
    }
    let mut lock = lock_suppression(win32::query_session_lock_state(), is_off_on_lock());
    let mut battery = battery_suppression(power, is_off_on_low_battery());
    let enter = if restoring {
        let state = load_suppression_state();
        lock.get_or_insert(state.lock_active);
        battery.get_or_insert(state.low_batt_active);
        SuppressionChange::Restore
    } else {
        SuppressionChange::Enter
    };
    for (active, change) in [(true, enter), (false, SuppressionChange::Leave)] {
        if lock == Some(active) {
            change_suppression(true, change);
        }
        if battery == Some(active) {
            change_suppression(false, change);
        }
    }
}

/// Turns keyboard backlight off when the Windows session locks (`Win+L`) and restores it on unlock.
pub fn on_session_lock_change(locked: bool) {
    if win32::is_active_console_session() && win32::is_elevated() && is_supported() {
        let change = if locked && is_off_on_lock() {
            SuppressionChange::Enter
        } else {
            SuppressionChange::Leave
        };
        change_suppression(true, change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_suppression_remembers_the_choice_not_the_reset_device() {
        for observed in [Some("Off"), Some("Dim"), None] {
            let mut saved = SuppressionState::default();
            let mut mode = observed.map(str::to_owned);
            for active in [true, true, false] {
                let current = mode.clone();
                change_suppression_with(
                    saved.clone(),
                    false,
                    active,
                    || LightMode {
                        observed: current,
                        chosen: Some("Bright".into()),
                    },
                    |previous| previous.map(str::to_owned),
                    |state| {
                        saved = state.clone();
                        Ok(())
                    },
                    |target| {
                        mode = Some(target.to_owned());
                        Ok(())
                    },
                )
                .unwrap();
                if active {
                    assert_eq!(mode.as_deref(), Some("Off"));
                    assert_eq!(saved.saved_mode.as_deref(), Some("Bright"));
                }
            }
            assert_eq!(mode.as_deref(), Some("Bright"));
        }
    }

    #[test]
    fn retries_failed_suppression_and_restore_without_losing_mode() {
        for lock in [false, true] {
            let mut saved = SuppressionState::default();
            let mut mode = String::from("Dim");
            for (active, fail, expected) in [
                (true, true, "Dim"),
                (true, false, "Off"),
                (false, true, "Off"),
                (false, false, "Dim"),
            ] {
                let observed = mode.clone();
                let result = change_suppression_with(
                    saved.clone(),
                    lock,
                    active,
                    || LightMode {
                        observed: Some(observed),
                        chosen: None,
                    },
                    |prev| prev.map(str::to_string),
                    |state| {
                        saved = state.clone();
                        Ok(())
                    },
                    |target| {
                        if fail {
                            return Err("write refused".into());
                        }
                        mode = target.into();
                        Ok(())
                    },
                );
                assert_eq!(result.is_err(), fail);
                assert_eq!(mode, expected);
                assert_eq!(saved.is_suppressed(), active || fail);
                assert_eq!(
                    saved.saved_mode.as_deref(),
                    (active || fail).then_some("Dim")
                );
            }
        }
    }

    #[test]
    fn distinguishes_manual_and_automatic_light_change_sources() {
        assert!(should_pause_schedule(LightChangeSource::Manual));
        assert!(!should_pause_schedule(LightChangeSource::Automatic));
        assert!(!should_pause_schedule(LightChangeSource::TemporaryOff));
    }

    #[test]
    fn preserves_single_saved_mode_across_overlapping_lock_and_low_battery_orders() {
        // Order 1: Dim -> Lock -> Low battery 19% -> Unlock -> Charger connected => restores Dim
        let mut s1 = SuppressionState::default();
        assert!(s1.enter(true, "Dim"));
        assert!(!s1.enter(false, "Off"));
        assert_eq!(s1.leave(true), None); // low battery still active -> keep saved "Dim"
        assert!(s1.is_suppressed());
        assert_eq!(s1.leave(false), Some(Some("Dim".to_string())));
        assert!(!s1.is_suppressed());

        // Order 2: Dim -> Low battery 19% -> Lock -> Charger connected -> Unlock => restores Dim
        let mut s2 = SuppressionState::default();
        assert!(s2.enter(false, "Dim"));
        assert!(!s2.enter(true, "Off"));
        assert_eq!(s2.leave(false), None); // lock still active -> keep saved "Dim"
        assert!(s2.is_suppressed());
        assert_eq!(s2.leave(true), Some(Some("Dim".to_string())));
        assert!(!s2.is_suppressed());

        // Disabling low-battery option while suppressed at 19% lifts immediately and restores Dim
        let mut s3 = SuppressionState::default();
        assert!(s3.enter(false, "Dim"));
        assert_eq!(s3.leave(false), Some(Some("Dim".to_string())));
        assert!(!s3.is_suppressed());

        // Missed unlock on startup: clears stale lock_active while keeping independent low_batt_active
        let mut s4 = SuppressionState {
            lock_active: true,
            low_batt_active: true,
            saved_mode: Some("Dim".into()),
        };
        assert_eq!(s4.leave(true), None);
        assert!(!s4.lock_active && s4.low_batt_active);
        assert_eq!(s4.saved_mode.as_deref(), Some("Dim"));

        assert_eq!(
            lock_suppression(SessionLockState::Unlocked, true),
            Some(false)
        );
        assert_eq!(
            lock_suppression(SessionLockState::Unlocked, false),
            Some(false)
        );
        assert_eq!(lock_suppression(SessionLockState::Locked, true), Some(true));
        assert_eq!(lock_suppression(SessionLockState::Unknown, true), None);
    }

    #[test]
    fn roundtrips_keyboard_light_modes() {
        for (name, byte) in [
            ("Off", 0x02),
            ("Dim", 0x03),
            ("Bright", 0x04),
            ("Auto", 0x10),
        ] {
            assert_eq!(mode_byte(name).unwrap(), byte);
            assert_eq!(mode_byte(&name.to_ascii_lowercase()).unwrap(), byte);
            assert_eq!(from_mode_byte(byte), Some(name));
        }
        assert!(mode_byte("Turbo").is_err());
        assert_eq!(from_mode_byte(0x00), None);
        assert_eq!(from_mode_byte(0xFF), None);
    }

    #[test]
    fn maps_legacy_huawei_backlight_levels() {
        assert_eq!(legacy_level_byte("Off").unwrap(), 0);
        assert_eq!(legacy_level_byte("Dim").unwrap(), 2);
        assert_eq!(legacy_level_byte("Bright").unwrap(), 4);
        assert_eq!(legacy_level_byte("Auto").unwrap(), 2);
        assert!(legacy_level_byte("Invalid").is_err());

        assert_eq!(from_legacy_level_byte(0), Some("Off"));
        assert_eq!(from_legacy_level_byte(1), Some("Dim"));
        assert_eq!(from_legacy_level_byte(2), Some("Dim"));
        assert_eq!(from_legacy_level_byte(4), Some("Bright"));
        assert_eq!(from_legacy_level_byte(9), None);
    }

    #[test]
    fn idle_timeout_choices_are_sorted_and_include_never() {
        assert_eq!(IDLE_CHOICES[0], 0);
        for w in IDLE_CHOICES.windows(2) {
            assert!(w[1] > w[0]);
        }
    }
}
