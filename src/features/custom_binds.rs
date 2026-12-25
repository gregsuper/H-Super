use crate::native::registry::{self, H_SUPER_KEY};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const MAX_CUSTOM_BINDS: usize = 10;

const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;

const LLKHF_EXTENDED: u32 = 0x01;
const LLKHF_INJECTED: u32 = 0x10;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomKeyBind {
    #[serde(default)]
    pub modifiers: Vec<String>,
    pub trigger: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomBindsState {
    pub enabled: bool,
    pub binds: Vec<CustomKeyBind>,
    pub capturing: bool,
    pub capture_target: Option<usize>,
    pub capture_preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookOutcome {
    PassThrough,
    Swallow,
    Trigger {
        action: String,
        command: Option<String>,
        swallow: bool,
    },
    ReplayTap {
        vk: u16,
        scan: u16,
        extended: bool,
    },
}

#[derive(Debug, Clone, Default)]
struct CachedRules {
    loaded: bool,
    enabled: bool,
    binds: Vec<CustomKeyBind>,
}

#[derive(Debug, Clone)]
struct PendingChordKey {
    canonical: String,
    vk: u16,
    scan: u16,
    extended: bool,
    triggered_combo: bool,
}

#[derive(Debug, Default)]
struct CaptureSession {
    active: bool,
    target_idx: Option<usize>,
    held: Vec<String>,
    committed: bool,
    swallow_until_up: HashSet<String>,
    preview: Option<String>,
}

#[derive(Debug, Default)]
struct RuntimeState {
    pressed: HashSet<String>,
    swallow_until_up: HashSet<String>,
    pending_chords: Vec<PendingChordKey>,
    last_trigger: HashMap<String, Instant>,
    capture: CaptureSession,
}

static RULES_CACHE: OnceLock<Mutex<CachedRules>> = OnceLock::new();
static RUNTIME: OnceLock<Mutex<RuntimeState>> = OnceLock::new();
static HOOK_SYNC_CB: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static UI_REFRESH_CB: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn register_hook_sync<F: Fn() + Send + Sync + 'static>(f: F) {
    let _ = HOOK_SYNC_CB.set(Box::new(f));
}

pub fn register_ui_refresh<F: Fn() + Send + Sync + 'static>(f: F) {
    let _ = UI_REFRESH_CB.set(Box::new(f));
}

fn notify_hook_sync() {
    if let Some(cb) = HOOK_SYNC_CB.get() {
        cb();
    }
}

fn notify_ui_refresh() {
    if let Some(cb) = UI_REFRESH_CB.get() {
        cb();
    }
}

fn rules_lock() -> &'static Mutex<CachedRules> {
    RULES_CACHE.get_or_init(|| Mutex::new(CachedRules::default()))
}

fn runtime_lock() -> &'static Mutex<RuntimeState> {
    RUNTIME.get_or_init(|| Mutex::new(RuntimeState::default()))
}

fn ensure_loaded(cache: &mut CachedRules) {
    if cache.loaded {
        return;
    }
    cache.enabled =
        registry::read_hkcu_flag(H_SUPER_KEY, "Keys.CustomBinds.Enabled").unwrap_or(false);
    cache.binds = registry::read_hkcu_string(H_SUPER_KEY, "Keys.CustomBinds.Rules")
        .and_then(|json| serde_json::from_str::<Vec<CustomKeyBind>>(&json).ok())
        .map(|mut v| {
            v.truncate(MAX_CUSTOM_BINDS);
            v
        })
        .unwrap_or_default();
    cache.loaded = true;
}

pub fn is_enabled() -> bool {
    let mut g = rules_lock().lock().unwrap();
    ensure_loaded(&mut g);
    g.enabled
}

pub fn read_binds() -> Vec<CustomKeyBind> {
    let mut g = rules_lock().lock().unwrap();
    ensure_loaded(&mut g);
    g.binds.clone()
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Keys.CustomBinds.Enabled", Some(enabled))?;
    {
        let mut g = rules_lock().lock().unwrap();
        ensure_loaded(&mut g);
        g.enabled = enabled;
    }
    clear_runtime_state();
    notify_hook_sync();
    Ok(())
}

pub fn write_binds(binds: &[CustomKeyBind]) -> Result<(), String> {
    let clamped: Vec<CustomKeyBind> = binds.iter().take(MAX_CUSTOM_BINDS).cloned().collect();
    let json = serde_json::to_string(&clamped)
        .map_err(|e| format!("Failed to encode custom binds: {e}"))?;
    registry::write_hkcu_string(H_SUPER_KEY, "Keys.CustomBinds.Rules", Some(&json))?;
    {
        let mut g = rules_lock().lock().unwrap();
        ensure_loaded(&mut g);
        g.binds = clamped;
    }
    clear_runtime_state();
    notify_hook_sync();
    Ok(())
}

fn upsert_bind_in(
    binds: &mut Vec<CustomKeyBind>,
    index: Option<usize>,
    bind: CustomKeyBind,
) -> Result<(), String> {
    match index {
        Some(i) if i < binds.len() => {
            binds[i] = bind;
        }
        _ => {
            if binds.len() >= MAX_CUSTOM_BINDS {
                return Err(format!(
                    "Maximum of {MAX_CUSTOM_BINDS} custom binds reached"
                ));
            }
            binds.push(bind);
        }
    }
    Ok(())
}

pub fn add_or_replace_bind(index: Option<usize>, bind: CustomKeyBind) -> Result<(), String> {
    let mut binds = read_binds();
    upsert_bind_in(&mut binds, index, bind)?;
    write_binds(&binds)
}

pub fn remove_bind(index: usize) -> Result<(), String> {
    let mut binds = read_binds();
    if index < binds.len() {
        binds.remove(index);
        write_binds(&binds)?;
    }
    Ok(())
}

pub fn update_bind_action(index: usize, action: &str, command: Option<&str>) -> Result<(), String> {
    let mut binds = read_binds();
    let Some(item) = binds.get_mut(index) else {
        return Err("Bind slot not found".to_string());
    };
    item.action = action.to_string();
    item.command = command
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    write_binds(&binds)
}

fn append_numpad_media_pack_into(binds: &mut Vec<CustomKeyBind>) {
    let pack = [
        CustomKeyBind {
            modifiers: vec!["NumDel".to_string()],
            trigger: "Num9".to_string(),
            action: "NextTrack".to_string(),
            command: None,
        },
        CustomKeyBind {
            modifiers: vec!["NumDel".to_string()],
            trigger: "Num3".to_string(),
            action: "PreviousTrack".to_string(),
            command: None,
        },
        CustomKeyBind {
            modifiers: vec!["NumDel".to_string()],
            trigger: "NumPlus".to_string(),
            action: "PlayPause".to_string(),
            command: None,
        },
    ];
    for item in pack {
        if binds.len() >= MAX_CUSTOM_BINDS {
            break;
        }
        let dup = binds
            .iter()
            .any(|b| b.modifiers == item.modifiers && b.trigger == item.trigger);
        if !dup {
            binds.push(item);
        }
    }
}

pub fn add_numpad_media_pack() -> Result<(), String> {
    let mut binds = read_binds();
    append_numpad_media_pack_into(&mut binds);
    write_binds(&binds)
}

pub fn start_capture(target_idx: Option<usize>) {
    {
        let mut rt = runtime_lock().lock().unwrap();
        rt.pressed.clear();
        rt.swallow_until_up.clear();
        rt.pending_chords.clear();
        rt.capture = CaptureSession {
            active: true,
            target_idx,
            held: Vec::new(),
            committed: false,
            swallow_until_up: HashSet::new(),
            preview: None,
        };
    }
    notify_hook_sync();
    notify_ui_refresh();
}

pub fn cancel_capture() {
    {
        let mut rt = runtime_lock().lock().unwrap();
        rt.capture.active = false;
        rt.capture.held.clear();
        rt.capture.committed = false;
        rt.capture.preview = None;
    }
    notify_hook_sync();
    notify_ui_refresh();
}

pub fn clear_runtime_state() {
    if let Ok(mut rt) = runtime_lock().lock() {
        rt.pressed.clear();
        rt.swallow_until_up.clear();
        rt.pending_chords.clear();
    }
}

pub fn sync_hook_now() {
    notify_hook_sync();
}

pub fn is_capturing() -> bool {
    runtime_lock().lock().is_ok_and(|rt| rt.capture.active)
}

pub fn need_low_level_hook() -> bool {
    let capturing = runtime_lock()
        .lock()
        .is_ok_and(|rt| rt.capture.active || !rt.capture.swallow_until_up.is_empty());
    if capturing || crate::features::win_key_lock::need_hook() {
        return true;
    }
    let mut g = rules_lock().lock().unwrap();
    ensure_loaded(&mut g);
    g.enabled && !g.binds.is_empty()
}

pub fn read_state() -> CustomBindsState {
    let (enabled, binds) = {
        let mut g = rules_lock().lock().unwrap();
        ensure_loaded(&mut g);
        (g.enabled, g.binds.clone())
    };
    let (capturing, capture_target, capture_preview) = {
        let rt = runtime_lock().lock().unwrap();
        (
            rt.capture.active,
            rt.capture.target_idx,
            rt.capture.preview.clone(),
        )
    };
    CustomBindsState {
        enabled,
        binds,
        capturing,
        capture_target,
        capture_preview,
    }
}

/// Normalizes a low-level keyboard event into a canonical key identifier.
/// Physical Numpad keys (`Del`, `0..9 / Ins..PgUp`, `+`, `-`, `*`, `/`, `Enter`)
/// are normalized consistently regardless of NumLock state.
pub fn vk_to_canonical(vk: u32, flags: u32, _scan: u32) -> String {
    let ext = (flags & LLKHF_EXTENDED) != 0;
    match (vk, ext) {
        (0x11, _) | (0xA2, _) | (0xA3, _) => "Ctrl".into(),
        (0x12, _) | (0xA4, _) | (0xA5, _) => "Alt".into(),
        (0x10, _) | (0xA0, _) | (0xA1, _) => "Shift".into(),
        (0x5B, _) | (0x5C, _) => "Win".into(),

        // Physical Numpad keys (NumLock ON or OFF)
        (0x6E, _) | (0x2E, false) => "NumDel".into(),
        (0x60, _) | (0x2D, false) => "Num0".into(),
        (0x61, _) | (0x23, false) => "Num1".into(),
        (0x62, _) | (0x28, false) => "Num2".into(),
        (0x63, _) | (0x22, false) => "Num3".into(),
        (0x64, _) | (0x25, false) => "Num4".into(),
        (0x65, _) | (0x0C, false) => "Num5".into(),
        (0x66, _) | (0x27, false) => "Num6".into(),
        (0x67, _) | (0x24, false) => "Num7".into(),
        (0x68, _) | (0x26, false) => "Num8".into(),
        (0x69, _) | (0x21, false) => "Num9".into(),
        (0x6B, _) => "NumPlus".into(),
        (0x6D, _) => "NumMinus".into(),
        (0x6A, _) => "NumMul".into(),
        (0x6F, _) => "NumDiv".into(),
        (0x0D, true) => "NumEnter".into(),

        // Extended / standard navigation & special keys
        (0x2E, true) => "Del".into(),
        (0x2D, true) => "Ins".into(),
        (0x24, true) => "Home".into(),
        (0x23, true) => "End".into(),
        (0x21, true) => "PgUp".into(),
        (0x22, true) => "PgDn".into(),
        (0x25, true) => "Left".into(),
        (0x26, true) => "Up".into(),
        (0x27, true) => "Right".into(),
        (0x28, true) => "Down".into(),

        (0x08, _) => "Backspace".into(),
        (0x09, _) => "Tab".into(),
        (0x0D, false) => "Enter".into(),
        (0x13, _) => "Pause".into(),
        (0x14, _) => "CapsLock".into(),
        (0x1B, _) => "Esc".into(),
        (0x20, _) => "Space".into(),
        (0x2C, _) => "PrtSc".into(),
        (0x90, _) => "NumLock".into(),
        (0x91, _) => "ScrollLock".into(),

        (0x70..=0x87, _) => format!("F{}", vk - 0x6F),
        (0x30..=0x39, _) => ((vk as u8) as char).to_string(),
        (0x41..=0x5A, _) => ((vk as u8) as char).to_string(),
        (0xBA, _) => ";".into(),
        (0xBB, _) => "=".into(),
        (0xBC, _) => ",".into(),
        (0xBD, _) => "-".into(),
        (0xBE, _) => ".".into(),
        (0xBF, _) => "/".into(),
        (0xC0, _) => "`".into(),
        (0xDB, _) => "[".into(),
        (0xDC, _) => "\\".into(),
        (0xDD, _) => "]".into(),
        (0xDE, _) => "'".into(),
        _ => format!("VK_{vk:02X}"),
    }
}

pub fn format_key_label(key: &str) -> String {
    match key {
        "NumDel" => "Del (Num)".into(),
        "Num0" => "0 / Ins (Num)".into(),
        "Num1" => "1 / End (Num)".into(),
        "Num2" => "2 / ↓ (Num)".into(),
        "Num3" => "PgDn / 3 (Num)".into(),
        "Num4" => "4 / ← (Num)".into(),
        "Num5" => "5 (Num)".into(),
        "Num6" => "6 / → (Num)".into(),
        "Num7" => "7 / Home (Num)".into(),
        "Num8" => "8 / ↑ (Num)".into(),
        "Num9" => "PgUp / 9 (Num)".into(),
        "NumPlus" => "Plus (Num)".into(),
        "NumMinus" => "Minus (Num)".into(),
        "NumMul" => "* (Num)".into(),
        "NumDiv" => "/ (Num)".into(),
        "NumEnter" => "Enter (Num)".into(),
        other => other.to_string(),
    }
}

pub fn format_combo(modifiers: &[String], trigger: &str) -> String {
    let mut parts: Vec<String> = modifiers.iter().map(|m| format_key_label(m)).collect();
    parts.push(format_key_label(trigger));
    parts.join(" + ")
}

fn is_standard_modifier(canonical: &str) -> bool {
    matches!(canonical, "Ctrl" | "Alt" | "Shift" | "Win")
}

fn is_repeatable_action(action: &str) -> bool {
    matches!(
        action,
        "VolumeUp" | "VolumeDown" | "BrightnessUp" | "BrightnessDown"
    )
}

pub fn process_ll_key(msg: u32, vk: u32, scan: u32, flags: u32) -> HookOutcome {
    if (flags & LLKHF_INJECTED) != 0 {
        return HookOutcome::PassThrough;
    }

    let rules = {
        let mut g = rules_lock().lock().unwrap();
        ensure_loaded(&mut g);
        g.clone()
    };

    let mut commit_capture: Option<(Option<usize>, Vec<String>, String)> = None;
    let mut cancel_capture_ui = false;
    let mut refresh_preview = false;

    let outcome = {
        let mut rt = runtime_lock().lock().unwrap();

        process_key_inner(
            &mut rt,
            &rules,
            msg,
            vk,
            scan,
            flags,
            Instant::now(),
            &mut commit_capture,
            &mut cancel_capture_ui,
            &mut refresh_preview,
        )
    };

    if let Some((target_idx, modifiers, trigger)) = commit_capture {
        let existing_action = target_idx
            .and_then(|i| {
                read_binds()
                    .get(i)
                    .map(|b| (b.action.clone(), b.command.clone()))
            })
            .unwrap_or_else(|| ("PlayPause".to_string(), None));
        let _ = add_or_replace_bind(
            target_idx,
            CustomKeyBind {
                modifiers,
                trigger,
                action: existing_action.0,
                command: existing_action.1,
            },
        );
        notify_ui_refresh();
    } else if cancel_capture_ui || refresh_preview {
        if cancel_capture_ui {
            notify_hook_sync();
        }
        notify_ui_refresh();
    }

    outcome
}

#[allow(clippy::too_many_arguments)]
fn process_key_inner(
    rt: &mut RuntimeState,
    rules: &CachedRules,
    msg: u32,
    vk: u32,
    scan: u32,
    flags: u32,
    now: Instant,
    commit_capture: &mut Option<(Option<usize>, Vec<String>, String)>,
    cancel_capture_ui: &mut bool,
    refresh_preview: &mut bool,
) -> HookOutcome {
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if !is_down && !is_up {
        return HookOutcome::PassThrough;
    }

    let key = vk_to_canonical(vk, flags, scan);

    // 1) Live key / chord recording (supports 1, 2, or 3 keys; non-modifiers commit at 3 keys or on first release)
    if rt.capture.active {
        if is_down {
            if key == "Esc" && rt.capture.held.is_empty() {
                rt.capture.active = false;
                rt.capture.preview = None;
                rt.capture.swallow_until_up.insert(key);
                *cancel_capture_ui = true;
                return HookOutcome::Swallow;
            }
            if !rt.capture.held.contains(&key) {
                rt.capture.held.push(key.clone());
            }
            rt.capture.swallow_until_up.insert(key.clone());

            if !is_standard_modifier(&key) && rt.capture.held.len() >= 3 {
                let len = rt.capture.held.len();
                let mods: Vec<String> =
                    rt.capture.held[..len - 1].iter().take(2).cloned().collect();
                let trig = rt.capture.held[len - 1].clone();
                rt.capture.active = false;
                rt.capture.committed = true;
                rt.capture.held.clear();
                rt.capture.preview = None;
                *commit_capture = Some((rt.capture.target_idx, mods, trig));
            } else {
                let preview = rt
                    .capture
                    .held
                    .iter()
                    .map(|k| format_key_label(k))
                    .collect::<Vec<_>>()
                    .join(" + ");
                rt.capture.preview = Some(format!("{preview} + …"));
                *refresh_preview = true;
            }
        } else if is_up {
            rt.capture.swallow_until_up.remove(&key);
            if !rt.capture.committed && !rt.capture.held.is_empty() {
                let last_is_mod = rt
                    .capture
                    .held
                    .last()
                    .is_some_and(|last| is_standard_modifier(last));
                if !last_is_mod {
                    let trig = rt.capture.held.pop().unwrap();
                    let mods: Vec<String> = rt.capture.held.iter().take(2).cloned().collect();
                    rt.capture.active = false;
                    rt.capture.committed = true;
                    rt.capture.held.clear();
                    rt.capture.preview = None;
                    *commit_capture = Some((rt.capture.target_idx, mods, trig));
                    return HookOutcome::Swallow;
                }
            }
            rt.capture.held.retain(|k| k != &key);
            if rt.capture.active {
                rt.capture.preview = if rt.capture.held.is_empty() {
                    None
                } else {
                    let preview = rt
                        .capture
                        .held
                        .iter()
                        .map(|k| format_key_label(k))
                        .collect::<Vec<_>>()
                        .join(" + ");
                    Some(format!("{preview} + …"))
                };
                *refresh_preview = true;
            }
        }
        return HookOutcome::Swallow;
    }

    // 2) Drain leftover swallowed keyups after recording finished
    if is_up && rt.capture.swallow_until_up.remove(&key) {
        return HookOutcome::Swallow;
    }

    if !rules.enabled || rules.binds.is_empty() {
        return HookOutcome::PassThrough;
    }

    // 3) Keyup handling for custom binds & deferred non-modifier chord prefixes
    if is_up {
        rt.pressed.remove(&key);
        if let Some(pos) = rt.pending_chords.iter().position(|p| p.canonical == key) {
            let pending = rt.pending_chords.remove(pos);
            if !pending.triggered_combo {
                return HookOutcome::ReplayTap {
                    vk: pending.vk,
                    scan: pending.scan,
                    extended: pending.extended,
                };
            }
            return HookOutcome::Swallow;
        }
        if rt.swallow_until_up.remove(&key) {
            return HookOutcome::Swallow;
        }
        return HookOutcome::PassThrough;
    }

    // 4) Keydown matching (pick bind with most matching modifiers first)
    let is_repeat = rt.pressed.contains(&key);
    let best_match = rules
        .binds
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            b.trigger == key
                && b.modifiers
                    .iter()
                    .all(|m| m != &key && rt.pressed.contains(m))
        })
        .max_by_key(|(_, b)| b.modifiers.len())
        .map(|(idx, b)| (idx, b.clone()));

    if let Some((idx, rule)) = best_match {
        rt.pressed.insert(key.clone());
        rt.swallow_until_up.insert(key.clone());
        for p in &mut rt.pending_chords {
            if rule.modifiers.contains(&p.canonical) {
                p.triggered_combo = true;
            }
        }
        if is_repeat {
            if is_repeatable_action(&rule.action) {
                let slot_key = format!("{idx}:{}", rule.trigger);
                let allow = rt
                    .last_trigger
                    .get(&slot_key)
                    .is_none_or(|prev| now.duration_since(*prev) >= Duration::from_millis(120));
                if allow {
                    rt.last_trigger.insert(slot_key, now);
                    return HookOutcome::Trigger {
                        action: rule.action,
                        command: rule.command,
                        swallow: true,
                    };
                }
            }
            return HookOutcome::Swallow;
        }
        let slot_key = format!("{idx}:{}", rule.trigger);
        rt.last_trigger.insert(slot_key, now);
        return HookOutcome::Trigger {
            action: rule.action,
            command: rule.command,
            swallow: true,
        };
    }

    // 5) Defer non-standard modifier keys (e.g. Numpad Del, or G in Alt+G+0) only when all
    //    preceding/standard modifiers for that rule are already held, so normal typing never reorders.
    let is_chord_prefix = !is_standard_modifier(&key)
        && rules.binds.iter().any(|b| {
            let Some(pos) = b.modifiers.iter().position(|m| m == &key) else {
                return false;
            };
            b.modifiers[..pos].iter().all(|m| rt.pressed.contains(m))
                && b.modifiers
                    .iter()
                    .filter(|m| is_standard_modifier(m))
                    .all(|m| rt.pressed.contains(m))
        });
    if is_chord_prefix {
        rt.pressed.insert(key.clone());
        if !is_repeat && !rt.pending_chords.iter().any(|p| p.canonical == key) {
            rt.pending_chords.push(PendingChordKey {
                canonical: key,
                vk: vk as u16,
                scan: scan as u16,
                extended: (flags & LLKHF_EXTENDED) != 0,
                triggered_combo: false,
            });
        }
        return HookOutcome::Swallow;
    }

    rt.pressed.insert(key);
    HookOutcome::PassThrough
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_rules(enabled: bool, binds: Vec<CustomKeyBind>) -> CachedRules {
        CachedRules {
            loaded: true,
            enabled,
            binds,
        }
    }

    #[test]
    fn normalizes_numpad_keys_regardless_of_numlock() {
        assert_eq!(vk_to_canonical(0x6E, 0, 0x53), "NumDel");
        assert_eq!(vk_to_canonical(0x2E, 0, 0x53), "NumDel");
        assert_eq!(vk_to_canonical(0x2E, LLKHF_EXTENDED, 0x53), "Del");

        assert_eq!(vk_to_canonical(0x69, 0, 0x49), "Num9");
        assert_eq!(vk_to_canonical(0x21, 0, 0x49), "Num9");
        assert_eq!(vk_to_canonical(0x21, LLKHF_EXTENDED, 0x49), "PgUp");

        assert_eq!(vk_to_canonical(0x63, 0, 0x51), "Num3");
        assert_eq!(vk_to_canonical(0x22, 0, 0x51), "Num3");
        assert_eq!(vk_to_canonical(0x22, LLKHF_EXTENDED, 0x51), "PgDn");

        assert_eq!(vk_to_canonical(0x6B, 0, 0x4E), "NumPlus");
    }

    #[test]
    fn captures_numpad_chord_ctrl_combo_and_single_key() {
        let rules = mk_rules(false, vec![]);
        let mut rt = RuntimeState::default();
        rt.capture.active = true;
        rt.capture.target_idx = Some(2);

        let mut commit = None;
        let mut cancel = false;
        let mut refresh = false;

        // Hold NumDel + press NumPgUp, then release NumPgUp -> commits 2-key Numpad chord
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x6E,
                0x53,
                0,
                Instant::now(),
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert!(commit.is_none());
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x21,
                0x49,
                0,
                Instant::now(),
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert!(commit.is_none());
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x21,
                0x49,
                0,
                Instant::now(),
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            commit,
            Some((Some(2), vec!["NumDel".to_string()], "Num9".to_string()))
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x6E,
                0x53,
                0,
                Instant::now(),
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );

        // 3-key chord with non-standard keys: NumDel + Num0 + NumPgUp auto-commits on 3rd key
        rt.capture = CaptureSession {
            active: true,
            target_idx: None,
            ..Default::default()
        };
        commit = None;
        let _ = process_key_inner(
            &mut rt,
            &rules,
            WM_KEYDOWN,
            0x6E,
            0x53,
            0,
            Instant::now(),
            &mut commit,
            &mut cancel,
            &mut refresh,
        );
        let _ = process_key_inner(
            &mut rt,
            &rules,
            WM_KEYDOWN,
            0x60,
            0x52,
            0,
            Instant::now(),
            &mut commit,
            &mut cancel,
            &mut refresh,
        );
        assert!(commit.is_none());
        let _ = process_key_inner(
            &mut rt,
            &rules,
            WM_KEYDOWN,
            0x69,
            0x49,
            0,
            Instant::now(),
            &mut commit,
            &mut cancel,
            &mut refresh,
        );
        assert_eq!(
            commit,
            Some((
                None,
                vec!["NumDel".to_string(), "Num0".to_string()],
                "Num9".to_string()
            ))
        );

        // Single non-modifier key (F13) commits on release
        rt.capture = CaptureSession {
            active: true,
            ..Default::default()
        };
        commit = None;
        let _ = process_key_inner(
            &mut rt,
            &rules,
            WM_KEYDOWN,
            0x7C,
            0,
            0,
            Instant::now(),
            &mut commit,
            &mut cancel,
            &mut refresh,
        );
        assert!(commit.is_none());
        let _ = process_key_inner(
            &mut rt,
            &rules,
            WM_KEYUP,
            0x7C,
            0,
            0,
            Instant::now(),
            &mut commit,
            &mut cancel,
            &mut refresh,
        );
        assert_eq!(commit, Some((None, vec![], "F13".to_string())));
    }

    #[test]
    fn executes_numpad_chord_without_leaking_prefix_and_replays_solo_tap() {
        let rules = mk_rules(
            true,
            vec![CustomKeyBind {
                modifiers: vec!["NumDel".into()],
                trigger: "Num9".into(),
                action: "NextTrack".into(),
                command: None,
            }],
        );
        let mut rt = RuntimeState::default();
        let mut commit = None;
        let mut cancel = false;
        let mut refresh = false;
        let t0 = Instant::now();

        // Combo: NumDel down -> NumPgUp down -> NumPgUp up -> NumDel up
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x6E,
                0x53,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x69,
                0x49,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Trigger {
                action: "NextTrack".into(),
                command: None,
                swallow: true,
            }
        );
        // Key repeat on non-repeatable action stays swallowed
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x69,
                0x49,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x69,
                0x49,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x6E,
                0x53,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );

        // Solo tap: NumDel down -> NumDel up replays the original keystroke
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x6E,
                0x53,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x6E,
                0x53,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::ReplayTap {
                vk: 0x6E,
                scan: 0x53,
                extended: false,
            }
        );
    }

    #[test]
    fn executes_three_key_chord_without_leaking_two_prefixes() {
        let rules = mk_rules(
            true,
            vec![CustomKeyBind {
                modifiers: vec!["NumDel".into(), "Num0".into()],
                trigger: "Num9".into(),
                action: "NextTrack".into(),
                command: None,
            }],
        );
        let mut rt = RuntimeState::default();
        let mut commit = None;
        let mut cancel = false;
        let mut refresh = false;
        let t0 = Instant::now();

        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x6E,
                0x53,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x60,
                0x52,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x69,
                0x49,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Trigger {
                action: "NextTrack".into(),
                command: None,
                swallow: true,
            }
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x69,
                0x49,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x60,
                0x52,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x6E,
                0x53,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::Swallow
        );

        // Typing Num0 alone without holding NumDel must pass through immediately (no reorder)
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYDOWN,
                0x60,
                0x52,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::PassThrough
        );
        assert_eq!(
            process_key_inner(
                &mut rt,
                &rules,
                WM_KEYUP,
                0x60,
                0x52,
                0,
                t0,
                &mut commit,
                &mut cancel,
                &mut refresh
            ),
            HookOutcome::PassThrough
        );
    }

    #[test]
    fn serializes_formats_and_enforces_bind_limit_and_media_pack_dedup() {
        assert_eq!(
            format_combo(&["NumDel".into()], "Num9"),
            "Del (Num) + PgUp / 9 (Num)"
        );
        assert_eq!(
            format_combo(&["Alt".into(), "G".into()], "Num0"),
            "Alt + G + 0 / Ins (Num)"
        );

        let mut binds = Vec::new();
        append_numpad_media_pack_into(&mut binds);
        assert_eq!(binds.len(), 3);
        append_numpad_media_pack_into(&mut binds);
        assert_eq!(
            binds.len(),
            3,
            "media pack should deduplicate existing shortcuts"
        );

        let json = serde_json::to_string(&binds).unwrap();
        let parsed: Vec<CustomKeyBind> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, binds);

        while binds.len() < MAX_CUSTOM_BINDS {
            let idx = binds.len();
            upsert_bind_in(
                &mut binds,
                None,
                CustomKeyBind {
                    modifiers: vec![],
                    trigger: format!("F{idx}"),
                    action: "Nothing".into(),
                    command: None,
                },
            )
            .unwrap();
        }
        assert!(upsert_bind_in(
            &mut binds,
            None,
            CustomKeyBind {
                modifiers: vec![],
                trigger: "Z".into(),
                action: "Nothing".into(),
                command: None,
            }
        )
        .is_err());

        // Replacing an existing slot at capacity succeeds
        upsert_bind_in(
            &mut binds,
            Some(0),
            CustomKeyBind {
                modifiers: vec!["Ctrl".into()],
                trigger: "M".into(),
                action: "Mute".into(),
                command: None,
            },
        )
        .unwrap();
        assert_eq!(binds[0].trigger, "M");
    }
}
