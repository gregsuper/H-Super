use crate::features::{display, performance_mode, power_tuning};
use crate::hardware::privileged;
use crate::maintenance::logger;
use crate::native::registry::{self, H_SUPER_KEY};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppProfileRule {
    pub exe_name: String,
    pub performance_mode: Option<String>,
    pub turbo_mode: Option<String>,
    pub refresh_hz: Option<u32>,
    pub color_mode: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppProfilesState {
    pub enabled: bool,
    pub active_exe: Option<String>,
    pub rules: Vec<AppProfileRule>,
}

#[derive(Debug, Clone, Default)]
struct SavedBaseline {
    performance_mode: Option<String>,
    auto_rate: bool,
    refresh_hz: Option<u32>,
    color_mode: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RestoreFields {
    pub performance_mode: bool,
    pub turbo_mode: bool,
    pub refresh_hz: bool,
    pub color_mode: bool,
}

impl RestoreFields {
    fn any(self) -> bool {
        self.performance_mode || self.turbo_mode || self.refresh_hz || self.color_mode
    }

    #[cfg(test)]
    fn from_rule(rule: &AppProfileRule) -> Self {
        Self {
            performance_mode: rule.performance_mode.is_some(),
            turbo_mode: rule.turbo_mode.is_some(),
            refresh_hz: rule.refresh_hz.is_some(),
            color_mode: rule.color_mode.is_some(),
        }
    }

    fn mark_applied(&mut self, applied: &AppProfileRule) {
        if applied.performance_mode.is_some() {
            self.performance_mode = true;
        }
        if applied.turbo_mode.is_some() {
            self.turbo_mode = true;
        }
        if applied.refresh_hz.is_some() {
            self.refresh_hz = true;
        }
        if applied.color_mode.is_some() {
            self.color_mode = true;
        }
    }

    fn clear(&mut self, cleared: RestoreFields) {
        if cleared.performance_mode {
            self.performance_mode = false;
        }
        if cleared.turbo_mode {
            self.turbo_mode = false;
        }
        if cleared.refresh_hz {
            self.refresh_hz = false;
        }
        if cleared.color_mode {
            self.color_mode = false;
        }
    }
}

fn fields_to_restore_from_dirty(dirty: RestoreFields, next: &AppProfileRule) -> RestoreFields {
    RestoreFields {
        performance_mode: dirty.performance_mode && next.performance_mode.is_none(),
        turbo_mode: dirty.turbo_mode && next.turbo_mode.is_none(),
        refresh_hz: dirty.refresh_hz && next.refresh_hz.is_none(),
        color_mode: dirty.color_mode && next.color_mode.is_none(),
    }
}

#[cfg(test)]
pub(crate) fn fields_to_restore_on_switch(
    prev: Option<&AppProfileRule>,
    next: &AppProfileRule,
) -> RestoreFields {
    let dirty = prev.map(RestoreFields::from_rule).unwrap_or_default();
    fields_to_restore_from_dirty(dirty, next)
}

#[derive(Default)]
struct ActiveProfileState {
    applied: Option<AppProfileRule>,
    baseline: Option<SavedBaseline>,
    dirty: RestoreFields,
    manual_refresh: bool,
}

static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
// Serialize the hardware operations themselves. Checking a generation after a
// write cannot prevent an old restore from undoing a newer foreground profile.
static EXITING: AtomicBool = AtomicBool::new(false);
static PROFILE_TRANSITION: Mutex<()> = Mutex::new(());
static RESTORE_GEN: AtomicU64 = AtomicU64::new(0);
static ACTIVE_STATE: OnceLock<Mutex<ActiveProfileState>> = OnceLock::new();

fn state_lock() -> &'static Mutex<ActiveProfileState> {
    ACTIVE_STATE.get_or_init(|| Mutex::new(ActiveProfileState::default()))
}

pub fn normalize_exe_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"');
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    if base.is_empty() {
        return None;
    }
    let lower = base.to_ascii_lowercase();
    if lower.ends_with(".exe") {
        Some(lower)
    } else {
        Some(format!("{lower}.exe"))
    }
}

pub fn is_enabled() -> bool {
    registry::read_hkcu_flag(H_SUPER_KEY, "AppProfiles.Enabled").unwrap_or(false)
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "AppProfiles.Enabled", Some(enabled))?;
    if enabled {
        start_watcher();
    } else {
        restore_baseline_if_active();
    }
    Ok(())
}

pub fn list_rules() -> Vec<AppProfileRule> {
    registry::read_hkcu_string(H_SUPER_KEY, "AppProfiles.Rules")
        .and_then(|json| serde_json::from_str::<Vec<AppProfileRule>>(&json).ok())
        .unwrap_or_default()
}

pub fn save_rules(rules: &[AppProfileRule]) -> Result<(), String> {
    let json = serde_json::to_string(rules).map_err(|e| format!("Serialize rules failed: {e}"))?;
    registry::write_hkcu_string(H_SUPER_KEY, "AppProfiles.Rules", Some(&json))
}

fn upsert_rule_in(rules: &mut Vec<AppProfileRule>, mut rule: AppProfileRule) -> Result<(), String> {
    let norm = normalize_exe_name(&rule.exe_name)
        .ok_or_else(|| "Executable name cannot be empty".to_string())?;
    rule.exe_name = norm;
    if let Some(existing) = rules.iter_mut().find(|r| r.exe_name == rule.exe_name) {
        *existing = rule;
    } else {
        rules.push(rule);
    }
    Ok(())
}

fn remove_rule_in(rules: &mut Vec<AppProfileRule>, exe_name: &str) {
    if let Some(norm) = normalize_exe_name(exe_name) {
        rules.retain(|r| r.exe_name != norm);
    }
}

pub fn upsert_rule(rule: AppProfileRule) -> Result<(), String> {
    let mut rules = list_rules();
    upsert_rule_in(&mut rules, rule)?;
    save_rules(&rules)
}

pub fn remove_rule(exe_name: &str) -> Result<(), String> {
    let mut rules = list_rules();
    remove_rule_in(&mut rules, exe_name);
    save_rules(&rules)
}

pub fn read_state() -> AppProfilesState {
    let active_exe = state_lock()
        .lock()
        .ok()
        .and_then(|g| g.applied.as_ref().map(|r| r.exe_name.clone()));
    AppProfilesState {
        enabled: is_enabled(),
        active_exe,
        rules: list_rules(),
    }
}

pub fn find_matching_rule<'a>(
    rules: &'a [AppProfileRule],
    exe: &str,
) -> Option<&'a AppProfileRule> {
    let lower = exe.to_ascii_lowercase();
    rules
        .iter()
        .find(|r| r.exe_name.eq_ignore_ascii_case(&lower))
}

fn restore_selected_fields(base: &SavedBaseline, fields: RestoreFields) -> RestoreFields {
    let mut restored = RestoreFields::default();
    if fields.performance_mode {
        restored.performance_mode = match base.performance_mode.as_deref() {
            Some(perf) => privileged::run_action("performance-mode", perf, false).is_ok(),
            None => true,
        };
    }
    if fields.turbo_mode {
        restored.turbo_mode = power_tuning::set_app_profile_turbo_override(None).is_ok();
    }
    if fields.refresh_hz {
        restored.refresh_hz = if base.auto_rate {
            display::apply_auto_rate_now(false).is_ok()
        } else if let Some(hz) = base.refresh_hz {
            display::apply_temporary_refresh_rate(hz).is_ok()
        } else {
            true
        };
    }
    if fields.color_mode {
        restored.color_mode = match base.color_mode.as_deref() {
            Some(color) => display::set_color_mode(color).is_ok(),
            None => true,
        };
    }
    restored
}

fn apply_rule_with<FPerf, FTurbo, FRefresh, FColor>(
    prev_rule: Option<&AppProfileRule>,
    rule: &AppProfileRule,
    mut apply_perf: FPerf,
    mut apply_turbo: FTurbo,
    mut apply_refresh: FRefresh,
    mut apply_color: FColor,
) -> AppProfileRule
where
    FPerf: FnMut(&str) -> bool,
    FTurbo: FnMut(&str) -> bool,
    FRefresh: FnMut(u32) -> bool,
    FColor: FnMut(&str) -> bool,
{
    let same_exe = prev_rule.is_some_and(|p| p.exe_name.eq_ignore_ascii_case(&rule.exe_name));
    let mut applied = AppProfileRule {
        exe_name: rule.exe_name.clone(),
        performance_mode: None,
        turbo_mode: None,
        refresh_hz: None,
        color_mode: None,
    };

    if let Some(ref perf) = rule.performance_mode {
        let already = same_exe
            && prev_rule.and_then(|p| p.performance_mode.as_deref()) == Some(perf.as_str());
        if already || apply_perf(perf) {
            applied.performance_mode = Some(perf.clone());
        }
    }
    if let Some(ref turbo) = rule.turbo_mode {
        let already =
            same_exe && prev_rule.and_then(|p| p.turbo_mode.as_deref()) == Some(turbo.as_str());
        if already || apply_turbo(turbo) {
            applied.turbo_mode = Some(turbo.clone());
        }
    }
    if let Some(hz) = rule.refresh_hz {
        let already = same_exe && prev_rule.and_then(|p| p.refresh_hz) == Some(hz);
        if already || apply_refresh(hz) {
            applied.refresh_hz = Some(hz);
        }
    }
    if let Some(ref color) = rule.color_mode {
        let already =
            same_exe && prev_rule.and_then(|p| p.color_mode.as_deref()) == Some(color.as_str());
        if already || apply_color(color) {
            applied.color_mode = Some(color.clone());
        }
    }
    applied
}

#[allow(clippy::too_many_arguments)]
fn switch_profile_with<FRestore, FPerf, FTurbo, FRefresh, FColor>(
    applied: &mut Option<AppProfileRule>,
    dirty: &mut RestoreFields,
    rule: &AppProfileRule,
    mut restore_fn: FRestore,
    apply_perf: FPerf,
    apply_turbo: FTurbo,
    apply_refresh: FRefresh,
    apply_color: FColor,
) where
    FRestore: FnMut(RestoreFields) -> RestoreFields,
    FPerf: FnMut(&str) -> bool,
    FTurbo: FnMut(&str) -> bool,
    FRefresh: FnMut(u32) -> bool,
    FColor: FnMut(&str) -> bool,
{
    let restore_diff = fields_to_restore_from_dirty(*dirty, rule);
    if restore_diff.any() {
        let restored = restore_fn(restore_diff);
        dirty.clear(restored);
    }
    let next_applied = apply_rule_with(
        applied.as_ref(),
        rule,
        apply_perf,
        apply_turbo,
        apply_refresh,
        apply_color,
    );
    dirty.mark_applied(&next_applied);
    *applied = Some(next_applied);
}

fn apply_rule(rule: &AppProfileRule) {
    let _transition = PROFILE_TRANSITION.lock().unwrap_or_else(|e| e.into_inner());
    if EXITING.load(Ordering::SeqCst) || !is_enabled() {
        return;
    }
    RESTORE_GEN.fetch_add(1, Ordering::SeqCst);
    let mut requested = rule.clone();
    let (prev_rule, prev_dirty, baseline_snapshot) = {
        let mut guard = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .applied
            .as_ref()
            .is_none_or(|old| !old.exe_name.eq_ignore_ascii_case(&rule.exe_name))
        {
            guard.manual_refresh = false;
        }
        if guard.manual_refresh {
            requested.refresh_hz = None;
        }
        if guard.applied.as_ref() == Some(&requested)
            && !fields_to_restore_from_dirty(guard.dirty, &requested).any()
        {
            return;
        }
        let prev_rule = guard.applied.clone();
        let prev_dirty = guard.dirty;
        if guard.baseline.is_none() {
            let disp = display::read_state();
            guard.baseline = Some(SavedBaseline {
                performance_mode: Some(performance_mode::current_stored_state()),
                auto_rate: disp.auto_rate,
                refresh_hz: disp.info.as_ref().and_then(|i| i.current_hz),
                color_mode: Some(disp.color_mode),
            });
        }
        (prev_rule, prev_dirty, guard.baseline.clone())
    };

    let mut next_applied = prev_rule;
    let mut next_dirty = prev_dirty;
    logger::info(&format!("App profile activated for {}", rule.exe_name));
    switch_profile_with(
        &mut next_applied,
        &mut next_dirty,
        &requested,
        |fields| match baseline_snapshot.as_ref() {
            Some(base) => restore_selected_fields(base, fields),
            None => fields,
        },
        |perf| privileged::run_action("performance-mode", perf, false).is_ok(),
        |turbo| match power_tuning::encode_turbo_mode(turbo)
            .and_then(|pair| power_tuning::set_app_profile_turbo_override(Some(pair)))
        {
            Ok(()) => true,
            Err(e) => {
                logger::warn(&format!(
                    "App profile skipped Turbo override for {}: {e}",
                    rule.exe_name
                ));
                false
            }
        },
        |hz| display::apply_temporary_refresh_rate(hz).is_ok(),
        |color| display::set_color_mode(color).is_ok(),
    );

    if let Ok(mut g) = state_lock().lock() {
        g.applied = next_applied;
        g.dirty = next_dirty;
    }
    crate::reactor::notify_refresh();
}

fn restore_baseline_with<FRestore>(
    applied: &mut Option<AppProfileRule>,
    dirty: &mut RestoreFields,
    baseline: &mut Option<SavedBaseline>,
    mut restore_fn: FRestore,
) -> RestoreFields
where
    FRestore: FnMut(&SavedBaseline, RestoreFields) -> RestoreFields,
{
    *applied = None;
    if !dirty.any() {
        *baseline = None;
        return RestoreFields::default();
    }
    let Some(base) = baseline.as_ref() else {
        *dirty = RestoreFields::default();
        return RestoreFields::default();
    };
    let restored = restore_fn(base, *dirty);
    dirty.clear(restored);
    if !dirty.any() {
        *baseline = None;
    }
    restored
}

fn restore_locked() {
    // Don't hold the state mutex across driver calls. The transition mutex
    // excludes other writers, while read_state remains available to the UI.
    let mut state = {
        let mut guard = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    };
    state.manual_refresh = false;
    let restored = restore_baseline_with(
        &mut state.applied,
        &mut state.dirty,
        &mut state.baseline,
        restore_selected_fields,
    );
    *state_lock().lock().unwrap_or_else(|e| e.into_inner()) = state;
    if restored.any() {
        crate::reactor::notify_refresh();
    }
}

/// Don't discard the in-memory baseline if a maintenance request cannot restore it.
pub fn prepare_for_exit(require_restore: bool) -> bool {
    let _transition = PROFILE_TRANSITION.lock().unwrap_or_else(|e| e.into_inner());
    RESTORE_GEN.fetch_add(1, Ordering::SeqCst);
    restore_locked();
    let pending = state_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .dirty
        .any();
    if pending && require_restore {
        logger::warn("Maintenance deferred: app profile restoration failed");
        return false;
    }
    EXITING.store(true, Ordering::SeqCst);
    true
}

pub fn restore_baseline_if_active() {
    let _transition = PROFILE_TRANSITION.lock().unwrap_or_else(|e| e.into_inner());
    RESTORE_GEN.fetch_add(1, Ordering::SeqCst);
    restore_locked();
    power_tuning::reconcile_if_scheme_changed();
}

fn run_delayed_restore(
    transition: &Mutex<()>,
    generation: &AtomicU64,
    expected: u64,
    restore: impl FnOnce(),
) {
    let _transition = transition.lock().unwrap_or_else(|e| e.into_inner());
    if generation.load(Ordering::SeqCst) == expected {
        restore();
    }
}

fn schedule_delayed_restore() {
    let target_gen = {
        let _transition = PROFILE_TRANSITION.lock().unwrap_or_else(|e| e.into_inner());
        let state = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        if state.applied.is_none() && !state.dirty.any() {
            return;
        }
        RESTORE_GEN.fetch_add(1, Ordering::SeqCst) + 1
    };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2));
        run_delayed_restore(
            &PROFILE_TRANSITION,
            &RESTORE_GEN,
            target_gen,
            restore_locked,
        );
    });
}

/// Retry only fields no longer owned by a foreground rule.
pub fn retry_failed_restores() {
    let Ok(_transition) = PROFILE_TRANSITION.try_lock() else {
        return;
    };
    let pending = {
        let state = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        state.applied.is_none() && state.dirty.any()
    };
    if pending {
        restore_locked();
    }
}

fn accept_refresh_choice(state: &mut ActiveProfileState, auto: bool, hz: Option<u32>) {
    if let Some(base) = state.baseline.as_mut() {
        base.auto_rate = auto;
        if let Some(hz) = hz {
            base.refresh_hz = Some(hz);
        }
    }
    if let Some(applied) = state.applied.as_mut() {
        applied.refresh_hz = None;
        state.manual_refresh = true;
    }
    state.dirty.refresh_hz = false;
    if state.applied.is_none() && !state.dirty.any() {
        state.baseline = None;
    }
}

pub(super) fn change_refresh_choice(
    auto: bool,
    hz: Option<u32>,
    change: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let _transition = PROFILE_TRANSITION.lock().unwrap_or_else(|e| e.into_inner());
    change()?;
    let mut state = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    accept_refresh_choice(&mut state, auto, hz);
    Ok(())
}

pub fn on_display_power_change() {
    let _transition = PROFILE_TRANSITION.lock().unwrap_or_else(|e| e.into_inner());
    let owned = state_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .dirty
        .refresh_hz;
    if !owned {
        if let Err(e) = display::apply_auto_rate_now(true) {
            logger::warn(&format!("Auto refresh rate change failed: {e}"));
        }
    }
}

fn foreground_exe_name(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    if hwnd.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        normalize_exe_name(&full)
    }
}

fn on_foreground_changed(hwnd: windows::Win32::Foundation::HWND) {
    if !is_enabled() {
        return;
    }
    let Some(exe) = foreground_exe_name(hwnd) else {
        return;
    };
    // Ignore H-Super itself so opening settings does not thrash profiles
    if exe.eq_ignore_ascii_case("hsuper.exe") {
        return;
    }
    let rules = list_rules();
    if let Some(rule) = find_matching_rule(&rules, &exe) {
        apply_rule(rule);
    } else {
        schedule_delayed_restore();
    }
}

/// Starts the zero-polling `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` watcher thread.
pub fn start_watcher() {
    if !is_enabled() || WATCHER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, TranslateMessage, EVENT_SYSTEM_FOREGROUND, MSG,
            WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
        };

        unsafe extern "system" fn hook_proc(
            _hook: HWINEVENTHOOK,
            event: u32,
            hwnd: HWND,
            _id_object: i32,
            _id_child: i32,
            _event_thread: u32,
            _event_time: u32,
        ) {
            if event == EVENT_SYSTEM_FOREGROUND {
                on_foreground_changed(hwnd);
            }
        }

        unsafe {
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(hook_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            if hook.is_invalid() {
                WATCHER_STARTED.store(false, Ordering::SeqCst);
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = UnhookWinEvent(hook);
        }
        WATCHER_STARTED.store(false, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_restore_cannot_write_after_a_newer_transition() {
        let transition = Mutex::new(());
        let generation = AtomicU64::new(3);
        let mut writes = 0;
        run_delayed_restore(&transition, &generation, 2, || writes += 1);
        assert_eq!(writes, 0);
        run_delayed_restore(&transition, &generation, 3, || {
            assert!(transition.try_lock().is_err());
            writes += 1;
        });
        assert_eq!(writes, 1);
    }

    #[test]
    fn manual_refresh_replaces_the_baseline_and_releases_only_refresh() {
        let mut state = ActiveProfileState {
            applied: Some(AppProfileRule {
                exe_name: "test.exe".into(),
                performance_mode: None,
                turbo_mode: Some("gaming".into()),
                refresh_hz: Some(90),
                color_mode: None,
            }),
            baseline: Some(SavedBaseline {
                refresh_hz: Some(120),
                ..Default::default()
            }),
            dirty: RestoreFields {
                refresh_hz: true,
                turbo_mode: true,
                ..Default::default()
            },
            manual_refresh: false,
        };
        accept_refresh_choice(&mut state, false, Some(60));
        assert_eq!(state.baseline.unwrap().refresh_hz, Some(60));
        assert!(state.manual_refresh);
        assert!(!state.dirty.refresh_hz && state.dirty.turbo_mode);
        assert_eq!(state.applied.unwrap().refresh_hz, None);
    }

    #[test]
    fn normalizes_and_matches_app_profile_rules() {
        assert_eq!(
            normalize_exe_name(r#" "C:\Games\Cyberpunk\Cyberpunk2077.exe" "#).as_deref(),
            Some("cyberpunk2077.exe")
        );
        assert_eq!(normalize_exe_name("cs2").as_deref(), Some("cs2.exe"));
        assert_eq!(normalize_exe_name("   "), None);

        let rules = vec![AppProfileRule {
            exe_name: "cs2.exe".into(),
            performance_mode: Some("Hunter".into()),
            turbo_mode: Some("gaming".into()),
            refresh_hz: Some(165),
            color_mode: None,
        }];
        assert!(find_matching_rule(&rules, "CS2.EXE").is_some());
        assert!(find_matching_rule(&rules, "notepad.exe").is_none());
    }

    #[test]
    fn upserts_deduplicates_serializes_and_removes_rules() {
        let mut rules = Vec::new();
        assert!(upsert_rule_in(
            &mut rules,
            AppProfileRule {
                exe_name: "   ".into(),
                performance_mode: None,
                turbo_mode: None,
                refresh_hz: None,
                color_mode: None,
            }
        )
        .is_err());

        upsert_rule_in(
            &mut rules,
            AppProfileRule {
                exe_name: r"D:\Games\Dota2".into(),
                performance_mode: Some("Performance".into()),
                turbo_mode: Some("gaming".into()),
                refresh_hz: Some(120),
                color_mode: None,
            },
        )
        .unwrap();
        upsert_rule_in(
            &mut rules,
            AppProfileRule {
                exe_name: "dota2.exe".into(),
                performance_mode: Some("Hunter".into()),
                turbo_mode: None,
                refresh_hz: Some(165),
                color_mode: Some("Vivid".into()),
            },
        )
        .unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].performance_mode.as_deref(), Some("Hunter"));
        assert_eq!(rules[0].refresh_hz, Some(165));

        let json = serde_json::to_string(&rules).unwrap();
        let parsed: Vec<AppProfileRule> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, rules);

        remove_rule_in(&mut rules, "DOTA2");
        assert!(rules.is_empty());
    }

    #[test]
    fn restores_only_dropped_fields_when_switching_between_profiles() {
        let rule_a = AppProfileRule {
            exe_name: "game.exe".into(),
            performance_mode: Some("Hunter".into()),
            turbo_mode: Some("gaming".into()),
            refresh_hz: Some(165),
            color_mode: Some("Vivid".into()),
        };
        let rule_b = AppProfileRule {
            exe_name: "editor.exe".into(),
            performance_mode: Some("Performance".into()),
            turbo_mode: None,
            refresh_hz: None,
            color_mode: Some("DisplayP3".into()),
        };
        let diff = fields_to_restore_on_switch(Some(&rule_a), &rule_b);
        assert!(!diff.performance_mode);
        assert!(diff.turbo_mode);
        assert!(diff.refresh_hz);
        assert!(!diff.color_mode);

        // No previous rule (Desktop -> A) restores nothing
        let from_desktop = fields_to_restore_on_switch(None, &rule_a);
        assert!(!from_desktop.performance_mode);
        assert!(!from_desktop.turbo_mode);
        assert!(!from_desktop.refresh_hz);
        assert!(!from_desktop.color_mode);

        // Switching from B to C where C sets none of B's fields restores exactly B's active fields
        let rule_c = AppProfileRule {
            exe_name: "notes.exe".into(),
            performance_mode: None,
            turbo_mode: None,
            refresh_hz: None,
            color_mode: None,
        };
        let b_to_c = fields_to_restore_on_switch(Some(&rule_b), &rule_c);
        assert!(b_to_c.performance_mode);
        assert!(!b_to_c.turbo_mode);
        assert!(!b_to_c.refresh_hz);
        assert!(b_to_c.color_mode);
    }

    #[test]
    fn retries_only_failed_fields_on_subsequent_profile_activation() {
        let rule = AppProfileRule {
            exe_name: "game.exe".into(),
            performance_mode: Some("Hunter".into()),
            turbo_mode: Some("gaming".into()),
            refresh_hz: Some(165),
            color_mode: None,
        };
        let (mut perf_calls, mut turbo_calls, mut hz_calls) = (0usize, 0usize, 0usize);
        // First activation: Turbo fails, perf and hz succeed
        let applied1 = apply_rule_with(
            None,
            &rule,
            |_| {
                perf_calls += 1;
                true
            },
            |_| {
                turbo_calls += 1;
                false
            },
            |_| {
                hz_calls += 1;
                true
            },
            |_| true,
        );
        assert_eq!(applied1.performance_mode.as_deref(), Some("Hunter"));
        assert_eq!(applied1.turbo_mode, None);
        assert_eq!(applied1.refresh_hz, Some(165));
        assert_ne!(applied1, rule);

        // Refocus before deactivation: ONLY Turbo is retried; perf and hz are not re-applied
        let applied2 = apply_rule_with(
            Some(&applied1),
            &rule,
            |_| {
                perf_calls += 1;
                true
            },
            |_| {
                turbo_calls += 1;
                true
            },
            |_| {
                hz_calls += 1;
                true
            },
            |_| true,
        );
        assert_eq!(applied2, rule);
        assert_eq!((perf_calls, turbo_calls, hz_calls), (1, 2, 1));
    }

    #[test]
    fn restores_prior_profile_turbo_even_when_second_profile_turbo_fails() {
        let rule_a = AppProfileRule {
            exe_name: "game_a.exe".into(),
            performance_mode: Some("Hunter".into()),
            turbo_mode: Some("gaming".into()),
            refresh_hz: Some(165),
            color_mode: None,
        };
        let rule_b = AppProfileRule {
            exe_name: "app_b.exe".into(),
            performance_mode: Some("Performance".into()),
            turbo_mode: Some("off".into()),
            refresh_hz: None,
            color_mode: None,
        };
        let rule_c = AppProfileRule {
            exe_name: "notes_c.exe".into(),
            performance_mode: None,
            turbo_mode: None,
            refresh_hz: None,
            color_mode: None,
        };

        // Desktop -> A (succeeds)
        let mut applied = None;
        let mut dirty = RestoreFields::default();
        let mut restored_steps = Vec::new();
        switch_profile_with(
            &mut applied,
            &mut dirty,
            &rule_a,
            |f| {
                restored_steps.push(f);
                f
            },
            |_| true,
            |_| true,
            |_| true,
            |_| true,
        );
        assert!(restored_steps.is_empty());
        assert!(dirty.turbo_mode && dirty.performance_mode && dirty.refresh_hz);

        // A -> B where B's turbo fails (power_tuning rolls back to A's Gaming):
        // refresh_hz is restored immediately; applied.turbo_mode is None (for retry on refocus),
        // while dirty.turbo_mode MUST remain true so exiting B restores Turbo baseline!
        switch_profile_with(
            &mut applied,
            &mut dirty,
            &rule_b,
            |f| {
                restored_steps.push(f);
                f
            },
            |_| true,
            |_| false, // B's turbo fails!
            |_| true,
            |_| true,
        );
        assert_eq!(restored_steps.len(), 1);
        assert!(restored_steps[0].refresh_hz);
        assert!(!restored_steps[0].turbo_mode);
        assert_eq!(applied.as_ref().and_then(|r| r.turbo_mode.as_deref()), None);
        assert!(dirty.turbo_mode);
        assert!(dirty.performance_mode);
        assert!(!dirty.refresh_hz);

        // Exiting B -> Desktop restores `dirty`, which still includes turbo_mode + performance_mode
        let exit_restore = dirty;
        assert!(exit_restore.turbo_mode);
        assert!(exit_restore.performance_mode);
        assert!(!exit_restore.refresh_hz);

        // Switching B -> C (no turbo in C) ALSO restores dirty turbo_mode and clears it!
        switch_profile_with(
            &mut applied,
            &mut dirty,
            &rule_c,
            |f| {
                restored_steps.push(f);
                f
            },
            |_| true,
            |_| true,
            |_| true,
            |_| true,
        );
        assert_eq!(restored_steps.len(), 2);
        assert!(restored_steps[1].turbo_mode);
        assert!(restored_steps[1].performance_mode);
        assert!(!dirty.any());
    }

    #[test]
    fn retains_unrecovered_fields_and_baseline_until_exit_restore_succeeds() {
        let rule_a = AppProfileRule {
            exe_name: "game_a.exe".into(),
            performance_mode: Some("Hunter".into()),
            turbo_mode: Some("gaming".into()),
            refresh_hz: Some(165),
            color_mode: None,
        };
        let mut applied = Some(rule_a);
        let mut dirty = RestoreFields {
            performance_mode: true,
            turbo_mode: true,
            refresh_hz: true,
            color_mode: false,
        };
        let mut baseline = Some(SavedBaseline {
            performance_mode: Some("Balanced".into()),
            auto_rate: false,
            refresh_hz: Some(120),
            color_mode: Some("Native".into()),
        });

        // First exit: perf + refresh restore cleanly, turbo fails -> baseline & dirty.turbo_mode MUST remain!
        let mut calls = Vec::new();
        let r1 = restore_baseline_with(&mut applied, &mut dirty, &mut baseline, |_, req| {
            calls.push(req);
            RestoreFields {
                performance_mode: req.performance_mode,
                turbo_mode: false, // failed
                refresh_hz: req.refresh_hz,
                color_mode: req.color_mode,
            }
        });
        assert_eq!(applied, None);
        assert!(r1.performance_mode && r1.refresh_hz && !r1.turbo_mode);
        assert!(dirty.turbo_mode && !dirty.performance_mode && !dirty.refresh_hz);
        assert!(baseline.is_some());

        // Second exit once failure lifts: ONLY turbo_mode is retried, then dirty & baseline are cleared
        let r2 = restore_baseline_with(&mut applied, &mut dirty, &mut baseline, |_, req| {
            calls.push(req);
            req
        });
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[1],
            RestoreFields {
                performance_mode: false,
                turbo_mode: true,
                refresh_hz: false,
                color_mode: false,
            }
        );
        assert!(r2.turbo_mode);
        assert!(!dirty.any());
        assert!(baseline.is_none());

        // Third exit is a complete no-op (zero restore calls)
        let r3 = restore_baseline_with(&mut applied, &mut dirty, &mut baseline, |_, req| {
            calls.push(req);
            req
        });
        assert!(!r3.any());
        assert_eq!(calls.len(), 2);
    }
}
