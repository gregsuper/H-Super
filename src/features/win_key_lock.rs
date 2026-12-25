use crate::i18n::t;
use crate::native::registry::{self, H_SUPER_KEY};
use crate::ui::osd_window::{self, PopupIcon};
use serde::Serialize;
use std::sync::{Mutex, OnceLock};

pub const OWN_EXTRA_INFO: usize = 0x4853_574B; // "HSWK"
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const LLKHF_INJECTED: u32 = 0x10;

const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinKeyLockMode {
    Normal,
    BlockStandalone,
    BlockAll,
}

impl WinKeyLockMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "block_standalone" | "standalone" => Self::BlockStandalone,
            "block_all" | "all" => Self::BlockAll,
            _ => Self::Normal,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::BlockStandalone => "block_standalone",
            Self::BlockAll => "block_all",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WinKeyLockState {
    pub mode: String,
    pub ctrl_win_shortcut: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WinKeyDecision {
    pub suppress: bool,
    pub emit_mask_before_pass: bool,
    pub toggle_lock: bool,
}

#[derive(Debug, Clone)]
struct CachedWinLock {
    loaded: bool,
    mode: WinKeyLockMode,
    last_disabled: WinKeyLockMode,
    ctrl_win_shortcut: bool,
}

impl Default for CachedWinLock {
    fn default() -> Self {
        Self {
            loaded: false,
            mode: WinKeyLockMode::Normal,
            last_disabled: WinKeyLockMode::BlockAll,
            ctrl_win_shortcut: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct WinKeyFilter {
    suppressed_lwin: bool,
    suppressed_rwin: bool,
    unsuppressed_lwin: bool,
    unsuppressed_rwin: bool,
    saw_other_key_during_win: bool,
    mask_next_lwin_up: bool,
    mask_next_rwin_up: bool,
    ctrl_win_pending: bool,
    ctrl_win_third_key: bool,
    ctrl_win_key: u32,
}

impl WinKeyFilter {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process_key(
        &mut self,
        mode: WinKeyLockMode,
        toggle_shortcut_enabled: bool,
        vk: u32,
        is_down: bool,
        is_up: bool,
        is_injected: bool,
        extra_info: usize,
        is_any_ctrl_down: bool,
        is_other_ctrl_down: bool,
        is_shift_or_alt_down: bool,
        is_target_already_down: bool,
    ) -> WinKeyDecision {
        if is_injected && extra_info == OWN_EXTRA_INFO {
            return WinKeyDecision::default();
        }

        let is_lwin = vk == VK_LWIN;
        let is_rwin = vk == VK_RWIN;
        if !is_lwin && !is_rwin {
            return self.process_non_win(vk, is_down, is_up, is_other_ctrl_down);
        }

        let mut toggle = false;

        if is_down {
            let was_suppressed = if is_lwin {
                self.suppressed_lwin
            } else {
                self.suppressed_rwin
            };
            let was_held = was_suppressed || is_target_already_down;

            if toggle_shortcut_enabled && is_any_ctrl_down && !is_shift_or_alt_down && !was_held {
                self.ctrl_win_pending = true;
                self.ctrl_win_third_key = false;
                self.ctrl_win_key = vk;
            }

            if mode == WinKeyLockMode::BlockAll {
                if is_lwin {
                    self.suppressed_lwin = true;
                    self.unsuppressed_lwin = false;
                } else {
                    self.suppressed_rwin = true;
                    self.unsuppressed_rwin = false;
                }
                return WinKeyDecision {
                    suppress: true,
                    emit_mask_before_pass: false,
                    toggle_lock: false,
                };
            }

            if !was_held {
                if is_lwin {
                    self.unsuppressed_lwin = true;
                } else {
                    self.unsuppressed_rwin = true;
                }
                self.saw_other_key_during_win = false;
            }
            return WinKeyDecision::default();
        }

        if is_up {
            if self.ctrl_win_pending && vk == self.ctrl_win_key {
                toggle = !self.ctrl_win_third_key;
                self.clear_ctrl_win_pending();
            }

            let was_suppressed = if is_lwin {
                self.suppressed_lwin
            } else {
                self.suppressed_rwin
            };
            if was_suppressed {
                if is_lwin {
                    self.suppressed_lwin = false;
                    self.mask_next_lwin_up = false;
                } else {
                    self.suppressed_rwin = false;
                    self.mask_next_rwin_up = false;
                }
                return WinKeyDecision {
                    suppress: true,
                    emit_mask_before_pass: false,
                    toggle_lock: toggle,
                };
            }

            let (was_unsuppressed, force_mask) = if is_lwin {
                let u = self.unsuppressed_lwin;
                let m = self.mask_next_lwin_up;
                self.unsuppressed_lwin = false;
                self.mask_next_lwin_up = false;
                (u, m)
            } else {
                let u = self.unsuppressed_rwin;
                let m = self.mask_next_rwin_up;
                self.unsuppressed_rwin = false;
                self.mask_next_rwin_up = false;
                (u, m)
            };

            let standalone_needs_mask = mode == WinKeyLockMode::BlockStandalone
                && was_unsuppressed
                && !self.saw_other_key_during_win
                && !is_any_ctrl_down;

            if !self.unsuppressed_lwin && !self.unsuppressed_rwin {
                self.saw_other_key_during_win = false;
            }

            return WinKeyDecision {
                suppress: false,
                emit_mask_before_pass: force_mask || standalone_needs_mask,
                toggle_lock: toggle,
            };
        }

        WinKeyDecision::default()
    }

    fn process_non_win(
        &mut self,
        vk: u32,
        is_down: bool,
        is_up: bool,
        is_other_ctrl_down: bool,
    ) -> WinKeyDecision {
        if self.unsuppressed_lwin || self.unsuppressed_rwin {
            self.saw_other_key_during_win = true;
        }

        if !self.ctrl_win_pending {
            return WinKeyDecision::default();
        }

        if vk == VK_LCONTROL || vk == VK_RCONTROL {
            if is_up && !is_other_ctrl_down {
                let toggle = !self.ctrl_win_third_key;
                if toggle {
                    if self.ctrl_win_key == VK_LWIN && self.unsuppressed_lwin {
                        self.mask_next_lwin_up = true;
                    } else if self.ctrl_win_key == VK_RWIN && self.unsuppressed_rwin {
                        self.mask_next_rwin_up = true;
                    }
                }
                self.clear_ctrl_win_pending();
                return WinKeyDecision {
                    suppress: false,
                    emit_mask_before_pass: false,
                    toggle_lock: toggle,
                };
            }
            return WinKeyDecision::default();
        }

        if is_down {
            self.ctrl_win_third_key = true;
        }

        WinKeyDecision::default()
    }

    fn clear_ctrl_win_pending(&mut self) {
        self.ctrl_win_pending = false;
        self.ctrl_win_third_key = false;
        self.ctrl_win_key = 0;
    }
}

static CACHE: OnceLock<Mutex<CachedWinLock>> = OnceLock::new();
static FILTER: OnceLock<Mutex<WinKeyFilter>> = OnceLock::new();

fn cache_lock() -> &'static Mutex<CachedWinLock> {
    CACHE.get_or_init(|| Mutex::new(CachedWinLock::default()))
}

fn filter_lock() -> &'static Mutex<WinKeyFilter> {
    FILTER.get_or_init(|| Mutex::new(WinKeyFilter::default()))
}

fn ensure_loaded(c: &mut CachedWinLock) {
    if c.loaded {
        return;
    }
    c.mode = registry::read_hkcu_string(H_SUPER_KEY, "Keys.WinLockMode")
        .map(|s| WinKeyLockMode::parse(&s))
        .unwrap_or(WinKeyLockMode::Normal);
    c.last_disabled = registry::read_hkcu_string(H_SUPER_KEY, "Keys.WinLockLastDisabled")
        .map(|s| WinKeyLockMode::parse(&s))
        .filter(|&m| m != WinKeyLockMode::Normal)
        .unwrap_or(WinKeyLockMode::BlockAll);
    c.ctrl_win_shortcut =
        registry::read_hkcu_flag(H_SUPER_KEY, "Keys.WinLockShortcut").unwrap_or(false);
    c.loaded = true;
}

pub fn read_state() -> WinKeyLockState {
    let mut c = cache_lock().lock().unwrap();
    ensure_loaded(&mut c);
    WinKeyLockState {
        mode: c.mode.as_str().to_string(),
        ctrl_win_shortcut: c.ctrl_win_shortcut,
    }
}

pub fn need_hook() -> bool {
    let mut c = cache_lock().lock().unwrap();
    ensure_loaded(&mut c);
    c.mode != WinKeyLockMode::Normal || c.ctrl_win_shortcut
}

pub fn reset_filter() {
    if let Ok(mut f) = filter_lock().lock() {
        f.reset();
    }
}

pub fn set_mode(raw: &str, show_osd: bool) -> Result<(), String> {
    let mode = WinKeyLockMode::parse(raw);
    registry::write_hkcu_string(H_SUPER_KEY, "Keys.WinLockMode", Some(mode.as_str()))?;
    if mode != WinKeyLockMode::Normal {
        let _ = registry::write_hkcu_string(
            H_SUPER_KEY,
            "Keys.WinLockLastDisabled",
            Some(mode.as_str()),
        );
    }
    {
        let mut c = cache_lock().lock().unwrap();
        ensure_loaded(&mut c);
        c.mode = mode;
        if mode != WinKeyLockMode::Normal {
            c.last_disabled = mode;
        }
    }
    crate::features::custom_binds::sync_hook_now();
    if show_osd {
        let msg = match mode {
            WinKeyLockMode::BlockStandalone => t("Single Windows press disabled"),
            WinKeyLockMode::BlockAll => t("Windows key disabled"),
            WinKeyLockMode::Normal => t("Windows key enabled"),
        };
        osd_window::post_popup(
            if mode == WinKeyLockMode::Normal {
                PopupIcon::Done
            } else {
                PopupIcon::Info
            },
            msg,
            None,
            None,
        );
    }
    Ok(())
}

pub fn set_ctrl_win_shortcut(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Keys.WinLockShortcut", Some(enabled))?;
    {
        let mut c = cache_lock().lock().unwrap();
        ensure_loaded(&mut c);
        c.ctrl_win_shortcut = enabled;
    }
    crate::features::custom_binds::sync_hook_now();
    Ok(())
}

pub fn toggle_mode() {
    let target = {
        let mut c = cache_lock().lock().unwrap();
        ensure_loaded(&mut c);
        if c.mode == WinKeyLockMode::Normal {
            c.last_disabled.as_str()
        } else {
            "normal"
        }
    };
    let _ = set_mode(target, true);
}

#[allow(clippy::too_many_arguments)]
pub fn process_ll_event(
    msg: u32,
    vk: u32,
    flags: u32,
    extra_info: usize,
    is_any_ctrl_down: bool,
    is_other_ctrl_down: bool,
    is_shift_or_alt_down: bool,
    is_target_already_down: bool,
) -> WinKeyDecision {
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if !is_down && !is_up {
        return WinKeyDecision::default();
    }
    let (mode, shortcut) = {
        let mut c = cache_lock().lock().unwrap();
        ensure_loaded(&mut c);
        if c.mode == WinKeyLockMode::Normal && !c.ctrl_win_shortcut {
            return WinKeyDecision::default();
        }
        (c.mode, c.ctrl_win_shortcut)
    };
    let is_injected = (flags & LLKHF_INJECTED) != 0;
    let mut f = filter_lock().lock().unwrap();
    f.process_key(
        mode,
        shortcut,
        vk,
        is_down,
        is_up,
        is_injected,
        extra_info,
        is_any_ctrl_down,
        is_other_ctrl_down,
        is_shift_or_alt_down,
        is_target_already_down,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_all_win_down_and_up() {
        let mut f = WinKeyFilter::default();
        let d_down = f.process_key(
            WinKeyLockMode::BlockAll,
            false,
            VK_LWIN,
            true,
            false,
            false,
            0,
            false,
            false,
            false,
            false,
        );
        assert!(d_down.suppress);

        let d_up = f.process_key(
            WinKeyLockMode::BlockAll,
            false,
            VK_LWIN,
            false,
            true,
            false,
            0,
            false,
            false,
            false,
            true,
        );
        assert!(d_up.suppress);
    }

    #[test]
    fn block_standalone_masks_single_win_but_keeps_win_combo() {
        let mut f = WinKeyFilter::default();
        // Tap Win alone -> masks Start menu on release
        assert!(
            !f.process_key(
                WinKeyLockMode::BlockStandalone,
                false,
                VK_LWIN,
                true,
                false,
                false,
                0,
                false,
                false,
                false,
                false
            )
            .suppress
        );
        let d_up = f.process_key(
            WinKeyLockMode::BlockStandalone,
            false,
            VK_LWIN,
            false,
            true,
            false,
            0,
            false,
            false,
            false,
            true,
        );
        assert!(!d_up.suppress);
        assert!(d_up.emit_mask_before_pass);

        // Press Win + G -> does NOT mask on Win release
        f.process_key(
            WinKeyLockMode::BlockStandalone,
            false,
            VK_LWIN,
            true,
            false,
            false,
            0,
            false,
            false,
            false,
            false,
        );
        f.process_key(
            WinKeyLockMode::BlockStandalone,
            false,
            0x47,
            true,
            false,
            false,
            0,
            false,
            false,
            false,
            false,
        );
        let combo_up = f.process_key(
            WinKeyLockMode::BlockStandalone,
            false,
            VK_LWIN,
            false,
            true,
            false,
            0,
            false,
            false,
            false,
            true,
        );
        assert!(!combo_up.emit_mask_before_pass);
    }

    #[test]
    fn ctrl_win_shortcut_toggles_unless_third_key_pressed() {
        let mut f = WinKeyFilter::default();
        // Ctrl + LWin -> toggle on LWin release
        f.process_key(
            WinKeyLockMode::Normal,
            true,
            VK_LWIN,
            true,
            false,
            false,
            0,
            true,
            false,
            false,
            false,
        );
        let up = f.process_key(
            WinKeyLockMode::Normal,
            true,
            VK_LWIN,
            false,
            true,
            false,
            0,
            true,
            false,
            false,
            true,
        );
        assert!(up.toggle_lock);

        // Ctrl + LWin + D (new virtual desktop) -> disarms toggle
        f.process_key(
            WinKeyLockMode::Normal,
            true,
            VK_LWIN,
            true,
            false,
            false,
            0,
            true,
            false,
            false,
            false,
        );
        f.process_key(
            WinKeyLockMode::Normal,
            true,
            0x44,
            true,
            false,
            false,
            0,
            true,
            false,
            false,
            false,
        );
        let disarmed = f.process_key(
            WinKeyLockMode::Normal,
            true,
            VK_LWIN,
            false,
            true,
            false,
            0,
            true,
            false,
            false,
            true,
        );
        assert!(!disarmed.toggle_lock);
    }
}
