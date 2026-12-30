use crate::features::{devices, display, keep_awake, keyboard_light, performance_mode, touchpad};
use crate::i18n::{t, tf};
use crate::maintenance::autostart;
use crate::native::{registry, win32};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics,
    LoadImageW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenuEx, HICON,
    HMENU, IMAGE_ICON, LR_LOADFROMFILE, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, SM_CXSMICON,
    SM_CYSMICON, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CONTEXTMENU, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WM_USER,
};
use windows_reactor::{Callback, Key, Menu, MenuItem};

pub const WM_APP_TRAY_CALLBACK: u32 = WM_USER + 20;
const NATIVE_TRAY_ID: u32 = 101;

static NATIVE_REGISTERED: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static LAST_ICON_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static LAST_TOOLTIP: Mutex<String> = Mutex::new(String::new());
static NATIVE_HICON: Mutex<isize> = Mutex::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
enum TrayEntry {
    Item {
        key: String,
        label: String,
        checked: bool,
    },
    Submenu {
        key: &'static str,
        label: String,
        items: Vec<TrayEntry>,
    },
    Separator(&'static str),
}

static MENU: OnceLock<TrayMenu> = OnceLock::new();

struct TrayMenu {
    entries: Arc<Mutex<Vec<TrayEntry>>>,
    requests: mpsc::SyncSender<()>,
}

impl TrayMenu {
    fn new(
        collect: impl Fn() -> Vec<TrayEntry> + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> Self {
        let mut initial = top_entries();
        initial.push(TrayEntry::Separator("sep_bot"));
        initial.push(item("exit", t("Exit"), false));
        let entries = Arc::new(Mutex::new(initial));
        let latest = entries.clone();
        let (requests, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let next = collect();
                let mut current = latest.lock().unwrap();
                if *current != next {
                    *current = next;
                    drop(current);
                    changed();
                }
            }
        });
        Self { entries, requests }
    }

    fn refresh(&self) {
        let _ = self.requests.try_send(());
    }

    fn snapshot(&self) -> Vec<TrayEntry> {
        self.entries.lock().unwrap().clone()
    }
}

pub fn start(changed: impl Fn() + Send + 'static) {
    MENU.get_or_init(|| TrayMenu::new(collect_entries, changed))
        .refresh();
}

pub fn refresh() {
    if let Some(menu) = MENU.get() {
        menu.refresh();
    }
}

pub fn init_taskbar_created_msg() {
    let name: Vec<u16> = "TaskbarCreated".encode_utf16().chain(Some(0)).collect();
    let msg = unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) };
    TASKBAR_CREATED_MSG.store(msg, Ordering::SeqCst);
}

pub fn taskbar_created_msg() -> u32 {
    TASKBAR_CREATED_MSG.load(Ordering::SeqCst)
}

const TRAY_HIDDEN_KEY: &str = "App.TrayHidden";
const TRAY_MORE_KEY: &str = "App.TrayMore";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayPlacement {
    Main,
    More,
    Hidden,
}

fn parse_id_list(raw: Option<&str>) -> Vec<String> {
    raw.map(|raw| {
        raw.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

fn read_id_list(key: &str) -> Vec<String> {
    parse_id_list(registry::read_hkcu_string(registry::H_SUPER_KEY, key).as_deref())
}

fn write_id_list(key: &str, items: &[String]) {
    let joined = items.join(",");
    let _ = registry::write_hkcu_string(
        registry::H_SUPER_KEY,
        key,
        if joined.is_empty() {
            None
        } else {
            Some(joined.as_str())
        },
    );
}

fn item_placement_in(id: &str, hidden: &[String], more: &[String]) -> TrayPlacement {
    if hidden.iter().any(|s| s == id) {
        TrayPlacement::Hidden
    } else if more.iter().any(|s| s == id) {
        TrayPlacement::More
    } else {
        // Default new secondary tools into the "More settings" child submenu so the main menu stays clean
        match id {
            "cpu_turbo" | "shadow_boost" | "black_curtain" | "external_only" => TrayPlacement::More,
            _ => TrayPlacement::Main,
        }
    }
}

pub fn item_placement(id: &str) -> TrayPlacement {
    let hidden = read_id_list(TRAY_HIDDEN_KEY);
    let more = read_id_list(TRAY_MORE_KEY);
    item_placement_in(id, &hidden, &more)
}

pub fn set_item_placement(id: &str, placement: TrayPlacement) {
    let mut hidden = read_id_list(TRAY_HIDDEN_KEY);
    let mut more = read_id_list(TRAY_MORE_KEY);
    hidden.retain(|s| s != id);
    more.retain(|s| s != id);
    match placement {
        TrayPlacement::Main => {}
        TrayPlacement::More => more.push(id.to_string()),
        TrayPlacement::Hidden => hidden.push(id.to_string()),
    }
    write_id_list(TRAY_HIDDEN_KEY, &hidden);
    write_id_list(TRAY_MORE_KEY, &more);
}

pub fn is_item_visible(id: &str) -> bool {
    item_placement(id) != TrayPlacement::Hidden
}

pub fn set_item_visible(id: &str, visible: bool) {
    set_item_placement(
        id,
        if visible {
            TrayPlacement::Main
        } else {
            TrayPlacement::Hidden
        },
    );
}

fn push_placed_with(
    placement: TrayPlacement,
    entry: TrayEntry,
    main_target: &mut Vec<TrayEntry>,
    more_target: &mut Vec<TrayEntry>,
) {
    match placement {
        TrayPlacement::Main => main_target.push(entry),
        TrayPlacement::More => more_target.push(entry),
        TrayPlacement::Hidden => {}
    }
}

fn push_placed(
    id: &str,
    entry: TrayEntry,
    main_target: &mut Vec<TrayEntry>,
    more_target: &mut Vec<TrayEntry>,
) {
    push_placed_with(item_placement(id), entry, main_target, more_target);
}

fn item(key: &str, label: String, checked: bool) -> TrayEntry {
    TrayEntry::Item {
        key: key.to_string(),
        label,
        checked,
    }
}

fn top_entries() -> Vec<TrayEntry> {
    let mut entries = Vec::new();
    if !win32::is_elevated() {
        entries.push(item("admin", t("Restart with admin rights"), false));
        entries.push(TrayEntry::Separator("sep_admin"));
    }
    entries.push(item("settings", t("Settings"), false));
    entries
}

fn collect_entries() -> Vec<TrayEntry> {
    let ka = keep_awake::snapshot();
    let chg_cur = registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Current")
        .or_else(|| registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Chosen"));
    let chg_once = registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false);
    let kb_cur = registry::read_hkcu_string(registry::H_SUPER_KEY, "Light.Current");
    let kb_idle = keyboard_light::get_idle_timeout();
    let fn_cur = registry::read_hkcu_string(registry::H_SUPER_KEY, "Keys.FnMode");
    let perf_cur = performance_mode::current_stored_state();
    let win_perf = win32::get_power_overlay_mode();
    let disp_state = display::read_state();
    let highest_hz = disp_state
        .info
        .as_ref()
        .map(|i| i.highest_hz)
        .unwrap_or(120);
    let cur_hz = disp_state.info.as_ref().and_then(|i| i.current_hz);

    let mut entries = top_entries();

    let mut groups: Vec<Vec<TrayEntry>> = Vec::new();
    let mut more_items: Vec<TrayEntry> = Vec::new();

    // Group 1: Power, Battery, Cooling, Graphics
    let mut power_group: Vec<TrayEntry> = Vec::new();
    if is_item_visible("performance") {
        let mut perf_items = vec![
            item("perf_smart", t("Balanced§honor"), perf_cur == "Smart"),
            item(
                "perf_perf",
                t("Performance§honor"),
                perf_cur == "Performance",
            ),
        ];
        if performance_mode::is_hunter_supported() {
            perf_items.push(item("perf_hunter", t("Hunter"), perf_cur == "Hunter"));
        }
        perf_items.extend([
            TrayEntry::Separator("sep_perf_win"),
            item(
                "win_eff",
                t("Best power efficiency"),
                win_perf == Some("Efficiency"),
            ),
            item("win_bal", t("Balanced"), win_perf == Some("Balanced")),
            item(
                "win_perf",
                t("Best performance"),
                win_perf == Some("Performance"),
            ),
        ]);
        push_placed(
            "performance",
            TrayEntry::Submenu {
                key: "sub_perf",
                label: t("Power mode"),
                items: perf_items,
            },
            &mut power_group,
            &mut more_items,
        );
    }

    if is_item_visible("cpu_turbo") {
        let turbo_cur = crate::features::power_tuning::read_turbo_mode();
        push_placed(
            "cpu_turbo",
            TrayEntry::Submenu {
                key: "sub_turbo",
                label: t("CPU Turbo Boost"),
                items: vec![
                    item("turbo_full", t("Full"), turbo_cur == "full"),
                    item(
                        "turbo_gaming",
                        t("Gaming (≤ 3.6 GHz)"),
                        turbo_cur == "gaming",
                    ),
                    item("turbo_eff", t("Efficient"), turbo_cur == "efficient"),
                    item("turbo_off", t("Off"), turbo_cur == "off"),
                ],
            },
            &mut power_group,
            &mut more_items,
        );
    }

    if is_item_visible("charge") {
        push_placed(
            "charge",
            TrayEntry::Submenu {
                key: "sub_chg",
                label: t("Charge limit"),
                items: vec![
                    item(
                        "chg_home",
                        t("Home · 40–70%"),
                        chg_cur.as_deref() == Some("Home"),
                    ),
                    item(
                        "chg_office",
                        t("Office · 70–90%"),
                        chg_cur.as_deref() == Some("Office"),
                    ),
                    item(
                        "chg_travel",
                        t("Travel · 95–100%"),
                        chg_cur.as_deref() == Some("Travel"),
                    ),
                    item(
                        "chg_off",
                        t("Off · always 100%"),
                        chg_cur.as_deref() == Some("Off"),
                    ),
                    TrayEntry::Separator("sep_chg"),
                    item("chg_once", t("Charge to 100% once"), chg_once),
                ],
            },
            &mut power_group,
            &mut more_items,
        );
    }

    if crate::features::cooling::is_supported() && is_item_visible("cooling") {
        let cs = crate::features::cooling::read_state();
        push_placed(
            "cooling",
            item("fan_turbo", t("Turbo fan"), cs.fan_full),
            &mut power_group,
            &mut more_items,
        );
    }

    if crate::features::gpu_mux::is_supported() && is_item_visible("gpu") {
        let gpu = crate::features::gpu_mux::read_status();
        push_placed(
            "gpu",
            TrayEntry::Submenu {
                key: "sub_gpu",
                label: t("Graphics"),
                items: vec![
                    item(
                        "gpu_hybrid",
                        t("Dual GPU mode"),
                        gpu.effective_mode == "Hybrid",
                    ),
                    item(
                        "gpu_smart",
                        t("Smart GPU mode"),
                        gpu.effective_mode == "Smart",
                    ),
                    item(
                        "gpu_integrated",
                        t("Integrated GPU only"),
                        gpu.effective_mode == "Integrated",
                    ),
                    item(
                        "gpu_discrete",
                        t("Discrete GPU only"),
                        gpu.effective_mode == "Discrete",
                    ),
                ],
            },
            &mut power_group,
            &mut more_items,
        );
    }
    if !power_group.is_empty() {
        groups.push(power_group);
    }

    // Group 2: Display, Keyboard, Input, Sound
    let mut device_group: Vec<TrayEntry> = Vec::new();
    if is_item_visible("display") {
        let mut disp_items: Vec<TrayEntry> = Vec::new();
        let mut rates = disp_state
            .info
            .as_ref()
            .map(|i| i.available_hz.clone())
            .unwrap_or_default();
        if rates.is_empty() {
            rates = vec![highest_hz, 60];
            rates.sort_unstable_by(|a, b| b.cmp(a));
            rates.dedup();
        }
        for hz in rates {
            let hzs = hz.to_string();
            disp_items.push(TrayEntry::Item {
                key: format!("disp_hz_{hz}"),
                label: tf("{0} Hz", &[&hzs]),
                checked: !disp_state.auto_rate && cur_hz == Some(hz),
            });
        }
        disp_items.push(item(
            "disp_auto",
            t("Auto: max on charger, 60 Hz on battery"),
            disp_state.auto_rate,
        ));
        if disp_state.color_supported {
            disp_items.push(TrayEntry::Separator("sep_disp_col"));
            disp_items.push(item(
                "col_native",
                t("Native"),
                disp_state.color_mode == "Native",
            ));
            disp_items.push(item(
                "col_srgb",
                "sRGB".into(),
                disp_state.color_mode == "sRGB",
            ));
            disp_items.push(item(
                "col_p3",
                "P3".into(),
                disp_state.color_mode == "DisplayP3",
            ));
            disp_items.push(item(
                "col_adobe",
                "Adobe RGB".into(),
                disp_state.color_mode == "AdobeRGB",
            ));
            disp_items.push(item(
                "col_white",
                t("Keep native white"),
                disp_state.native_white,
            ));
        }

        push_placed(
            "display",
            TrayEntry::Submenu {
                key: "sub_disp",
                label: t("Display"),
                items: disp_items,
            },
            &mut device_group,
            &mut more_items,
        );
    }

    if is_item_visible("shadow_boost") {
        push_placed(
            "shadow_boost",
            TrayEntry::Submenu {
                key: "sub_shadow",
                label: t("Shadow boost"),
                items: vec![
                    item("shadow_off", t("Off"), disp_state.shadow_boost == "off"),
                    item("shadow_soft", t("Soft"), disp_state.shadow_boost == "soft"),
                    item(
                        "shadow_strong",
                        t("Strong"),
                        disp_state.shadow_boost == "strong",
                    ),
                ],
            },
            &mut device_group,
            &mut more_items,
        );
    }

    if is_item_visible("black_curtain") {
        push_placed(
            "black_curtain",
            item(
                "disp_curtain",
                t("Black curtain"),
                disp_state.black_curtain_active,
            ),
            &mut device_group,
            &mut more_items,
        );
    }

    if (disp_state.external_monitor_connected || disp_state.external_only)
        && is_item_visible("external_only")
    {
        push_placed(
            "external_only",
            item(
                "disp_ext",
                t("External display only"),
                disp_state.external_only,
            ),
            &mut device_group,
            &mut more_items,
        );
    }

    if is_item_visible("keyboard") && keyboard_light::is_supported() {
        let kb_auto_supported =
            registry::read_hkcu_flag(registry::H_SUPER_KEY, "Light.AutoSupported").unwrap_or(true);
        let mut kb_items = vec![
            item("kb_off", t("Off"), kb_cur.as_deref() == Some("Off")),
            item("kb_dim", t("Dim"), kb_cur.as_deref() == Some("Dim")),
            item(
                "kb_bright",
                t("Bright"),
                kb_cur.as_deref() == Some("Bright"),
            ),
        ];
        if kb_auto_supported {
            kb_items.push(item(
                "kb_auto",
                t("Auto"),
                kb_cur.as_deref() == Some("Auto"),
            ));
        }
        kb_items.extend([
            TrayEntry::Separator("sep_kb_idle"),
            item("kb_idle_0", t("Stay on"), kb_idle == 0),
            item("kb_idle_15", t("After 15 s"), kb_idle == 15),
            item("kb_idle_30", t("After 30 s"), kb_idle == 30),
            item("kb_idle_60", t("After 1 min"), kb_idle == 60),
            item("kb_idle_300", t("After 5 min"), kb_idle == 300),
        ]);
        push_placed(
            "keyboard",
            TrayEntry::Submenu {
                key: "sub_kb",
                label: t("Keyboard"),
                items: kb_items,
            },
            &mut device_group,
            &mut more_items,
        );
    }

    if is_item_visible("fn") {
        push_placed(
            "fn",
            TrayEntry::Submenu {
                key: "sub_fn",
                label: t("Fn lock"),
                items: vec![
                    item(
                        "fn_std",
                        t("Standard F-keys (F5 = reload)"),
                        fn_cur.as_deref() != Some("Media"),
                    ),
                    item(
                        "fn_media",
                        t("Media keys (F5 = volume)"),
                        fn_cur.as_deref() == Some("Media"),
                    ),
                ],
            },
            &mut device_group,
            &mut more_items,
        );
    }

    if touchpad::is_present() && is_item_visible("touchpad") {
        let vib = registry::read_hkcu_string(registry::H_SUPER_KEY, "Touchpad.Vibration");
        push_placed(
            "touchpad",
            TrayEntry::Submenu {
                key: "sub_tp",
                label: t("Touchpad"),
                items: vec![
                    item("tp_soft", t("Soft"), vib.as_deref() == Some("Soft")),
                    item("tp_med", t("Medium"), vib.as_deref() == Some("Medium")),
                    item("tp_strong", t("Strong"), vib.as_deref() == Some("Strong")),
                ],
            },
            &mut device_group,
            &mut more_items,
        );
    }

    if devices::is_touchscreen_supported() && is_item_visible("touchscreen") {
        let on = !devices::is_touchscreen_disabled().unwrap_or(false);
        push_placed(
            "touchscreen",
            item("touch_toggle", t("Touchscreen"), on),
            &mut device_group,
            &mut more_items,
        );
    }

    if devices::is_spatial_audio_supported() && is_item_visible("sound") {
        let sp = devices::is_spatial_audio();
        push_placed(
            "sound",
            TrayEntry::Submenu {
                key: "sub_snd",
                label: t("Sound"),
                items: vec![
                    item("snd_spatial", t("Spatial"), sp == Some(true)),
                    item("snd_stereo", t("Stereo"), sp == Some(false)),
                ],
            },
            &mut device_group,
            &mut more_items,
        );
    }
    if !device_group.is_empty() {
        groups.push(device_group);
    }

    // Group 3: Utilities
    let mut util_group: Vec<TrayEntry> = Vec::new();
    if is_item_visible("keep_awake") {
        push_placed(
            "keep_awake",
            TrayEntry::Submenu {
                key: "sub_ka",
                label: t("Keep awake"),
                items: vec![
                    item("ka_off", t("Off"), !ka.active),
                    item(
                        "ka_30",
                        t("30 minutes"),
                        ka.active && !ka.remote_mode && ka.chosen_minutes == Some(30),
                    ),
                    item(
                        "ka_60",
                        t("1 hour"),
                        ka.active && !ka.remote_mode && ka.chosen_minutes == Some(60),
                    ),
                    item(
                        "ka_120",
                        t("2 hours"),
                        ka.active && !ka.remote_mode && ka.chosen_minutes == Some(120),
                    ),
                    item(
                        "ka_240",
                        t("4 hours"),
                        ka.active && !ka.remote_mode && ka.chosen_minutes == Some(240),
                    ),
                    item(
                        "ka_indef",
                        t("Until turned off"),
                        ka.active && !ka.remote_mode && ka.chosen_minutes.is_none(),
                    ),
                    TrayEntry::Separator("sep_ka"),
                    item("ka_remote", t("Remote mode"), ka.remote_mode),
                ],
            },
            &mut util_group,
            &mut more_items,
        );
    }

    if is_item_visible("clipboard") {
        push_placed(
            "clipboard",
            TrayEntry::Submenu {
                key: "sub_cb",
                label: t("Clipboard"),
                items: vec![
                    item("cb_open", t("Open sidebar (Ctrl+Alt+V)"), false),
                    item("cb_clear", t("Clear history"), false),
                ],
            },
            &mut util_group,
            &mut more_items,
        );
    }

    if is_item_visible("drivers") {
        push_placed(
            "drivers",
            item("drivers", t("Drivers"), false),
            &mut util_group,
            &mut more_items,
        );
    }
    if !util_group.is_empty() {
        groups.push(util_group);
    }

    for (idx, group) in groups.into_iter().enumerate() {
        entries.push(TrayEntry::Separator(match idx {
            0 => "sep_grp_0",
            1 => "sep_grp_1",
            _ => "sep_grp_2",
        }));
        entries.extend(group);
    }

    let mut bottom_items: Vec<TrayEntry> = Vec::new();
    if is_item_visible("startup") {
        push_placed(
            "startup",
            item("startup", t("Start with Windows"), autostart::is_enabled()),
            &mut bottom_items,
            &mut more_items,
        );
    }

    if !more_items.is_empty() {
        entries.push(TrayEntry::Separator("sep_more"));
        entries.push(TrayEntry::Submenu {
            key: "sub_more",
            label: t("More settings"),
            items: more_items,
        });
    }

    entries.push(TrayEntry::Separator("sep_bot"));
    entries.extend(bottom_items);
    entries.push(item("exit", t("Exit"), false));

    entries
}

fn mark_reactor(checked: bool, label: String) -> String {
    if checked {
        format!("✓\u{2003}{label}")
    } else {
        format!("\u{2003}\u{2003}{label}")
    }
}

fn convert_reactor_entries(entries: Vec<TrayEntry>) -> Vec<MenuItem> {
    entries
        .into_iter()
        .map(|e| match e {
            TrayEntry::Item {
                key,
                label,
                checked,
            } => MenuItem::item(key, mark_reactor(checked, label)),
            TrayEntry::Submenu { key, label, items } => MenuItem::submenu(
                key,
                mark_reactor(false, label),
                convert_reactor_entries(items),
            ),
            TrayEntry::Separator(key) => MenuItem::separator(key),
        })
        .collect()
}

pub fn build_reactor_menu(on_cmd: Callback<Key>) -> Menu {
    let entries = MENU.get().unwrap().snapshot();
    Menu::new(convert_reactor_entries(entries), on_cmd)
}

pub fn sync_native_tray(hwnd: HWND, enabled: bool, icon_path: &Path, tooltip: &str) {
    if hwnd.0.is_null() {
        return;
    }
    *LAST_ICON_PATH.lock().unwrap() = Some(icon_path.to_path_buf());
    *LAST_TOOLTIP.lock().unwrap() = tooltip.to_string();

    if !enabled {
        remove_native_tray(hwnd);
        return;
    }

    let already = NATIVE_REGISTERED.load(Ordering::SeqCst);
    let hicon = ensure_hicon(icon_path);
    let mut nid = build_nid(hwnd, hicon, tooltip);

    unsafe {
        if already {
            nid.uFlags = NIF_TIP | NIF_ICON;
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        } else {
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                NATIVE_REGISTERED.store(true, Ordering::SeqCst);
            }
        }
    }
}

pub fn recover_native_tray(hwnd: HWND) {
    if !NATIVE_REGISTERED.load(Ordering::SeqCst) || hwnd.0.is_null() {
        return;
    }
    let path = LAST_ICON_PATH.lock().unwrap().clone();
    let tip = LAST_TOOLTIP.lock().unwrap().clone();
    if let Some(p) = path {
        NATIVE_REGISTERED.store(false, Ordering::SeqCst);
        sync_native_tray(hwnd, true, &p, &tip);
    }
}

pub fn remove_native_tray(hwnd: HWND) {
    if !NATIVE_REGISTERED.swap(false, Ordering::SeqCst) {
        return;
    }
    if !hwnd.0.is_null() {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: NATIVE_TRAY_ID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
    let mut guard = NATIVE_HICON.lock().unwrap();
    if *guard != 0 {
        unsafe {
            let _ = DestroyIcon(HICON(*guard as *mut _));
        }
        *guard = 0;
    }
}

fn ensure_hicon(path: &Path) -> HICON {
    let mut guard = NATIVE_HICON.lock().unwrap();
    if *guard != 0 {
        return HICON(*guard as *mut _);
    }
    let wpath: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let h = unsafe {
        LoadImageW(
            None,
            PCWSTR(wpath.as_ptr()),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_LOADFROMFILE,
        )
    };
    if let Ok(handle) = h {
        *guard = handle.0 as isize;
        HICON(handle.0)
    } else {
        HICON::default()
    }
}

fn build_nid(hwnd: HWND, hicon: HICON, tooltip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: NATIVE_TRAY_ID,
        uCallbackMessage: WM_APP_TRAY_CALLBACK,
        hIcon: hicon,
        ..Default::default()
    };
    let utf16: Vec<u16> = tooltip.encode_utf16().take(127).collect();
    for (i, ch) in utf16.into_iter().enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}

fn apply_uxtheme_menu_mode(dark: bool) {
    unsafe {
        let dll: Vec<u16> = "uxtheme.dll".encode_utf16().chain(Some(0)).collect();
        let Ok(hmod) = LoadLibraryW(PCWSTR(dll.as_ptr())) else {
            return;
        };
        // Ordinal 135: SetPreferredAppMode(mode: i32) -> i32 (1 = AllowDark, 2 = ForceDark, 3 = ForceLight)
        if let Some(f) = GetProcAddress(hmod, PCSTR(135usize as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(if dark { 2 } else { 3 });
        }
        // Ordinal 136: FlushMenuThemes()
        if let Some(f) = GetProcAddress(hmod, PCSTR(136usize as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

fn append_win32_entries(menu: HMENU, entries: &[TrayEntry], keys: &mut Vec<String>) {
    for entry in entries {
        match entry {
            TrayEntry::Separator(_) => unsafe {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            },
            TrayEntry::Item {
                key,
                label,
                checked,
            } => {
                keys.push(key.clone());
                let id = keys.len(); // 1-based command ID
                let wlabel: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                unsafe {
                    let _ = AppendMenuW(menu, flags, id, PCWSTR(wlabel.as_ptr()));
                }
            }
            TrayEntry::Submenu { label, items, .. } => unsafe {
                if let Ok(sub) = CreatePopupMenu() {
                    append_win32_entries(sub, items, keys);
                    let wlabel: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
                    let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(wlabel.as_ptr()));
                }
            },
        }
    }
}

pub enum NativeTrayEvent {
    Activate,
    Command(String),
    None,
}

pub fn handle_tray_callback(hwnd: HWND, lparam: LPARAM) -> NativeTrayEvent {
    let msg = (lparam.0 as u32) & 0xFFFF;
    if msg == WM_LBUTTONUP {
        return NativeTrayEvent::Activate;
    }
    if msg != WM_RBUTTONUP && msg != WM_CONTEXTMENU {
        return NativeTrayEvent::None;
    }

    let (_, _, dark) = crate::state::read_appearance();
    apply_uxtheme_menu_mode(dark);

    let menu = MENU.get().unwrap();
    let entries = menu.snapshot();
    menu.refresh();
    let mut keys: Vec<String> = Vec::new();
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return NativeTrayEvent::None;
    };
    append_win32_entries(hmenu, &entries, &mut keys);

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            hmenu,
            (TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(
            hwnd,
            WM_NULL,
            windows::Win32::Foundation::WPARAM(0),
            LPARAM(0),
        );
        let _ = DestroyMenu(hmenu);
        if cmd.0 > 0 {
            if let Some(key) = keys.get((cmd.0 as usize).saturating_sub(1)) {
                return NativeTrayEvent::Command(key.clone());
            }
        }
    }
    NativeTrayEvent::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_device_read_never_blocks_the_menu_or_loses_a_later_refresh() {
        use std::time::Duration;
        let (begin, started) = mpsc::channel();
        let (answer, responses) = mpsc::channel();
        let (publish, changed) = mpsc::channel();
        let timeout = Duration::from_secs(3);
        let menu = TrayMenu::new(
            move || {
                begin.send(()).unwrap();
                let checked = responses.recv_timeout(timeout).unwrap();
                vec![item("fan_turbo", "Fan".into(), checked)]
            },
            move || publish.send(()).unwrap(),
        );
        menu.refresh();
        started.recv_timeout(timeout).unwrap();
        assert!(menu.snapshot().iter().any(|entry| matches!(
            entry, TrayEntry::Item { key, .. } if key == "settings"
        )));
        answer.send(false).unwrap();
        changed.recv_timeout(timeout).unwrap();
        menu.refresh();
        started.recv_timeout(timeout).unwrap();
        for _ in 0..100 {
            menu.refresh();
            assert_eq!(menu.snapshot(), [item("fan_turbo", "Fan".into(), false)]);
        }
        answer.send(false).unwrap();
        started.recv_timeout(timeout).unwrap();
        assert!(changed.try_recv().is_err());
        answer.send(true).unwrap();
        changed.recv_timeout(timeout).unwrap();
        assert_eq!(menu.snapshot(), [item("fan_turbo", "Fan".into(), true)]);
        drop(menu);
        assert_eq!(
            started.recv_timeout(timeout),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn push_placed_routes_items_to_main_more_or_skips_hidden() {
        let mk = |k: &str| TrayEntry::Item {
            key: k.into(),
            label: k.into(),
            checked: false,
        };
        let mut main = Vec::new();
        let mut more = Vec::new();

        for (placement, expect_main, expect_more) in [
            (TrayPlacement::Main, 1, 0),
            (TrayPlacement::More, 0, 1),
            (TrayPlacement::Hidden, 0, 0),
        ] {
            main.clear();
            more.clear();
            push_placed_with(placement, mk("startup"), &mut main, &mut more);
            assert_eq!(main.len(), expect_main);
            assert_eq!(more.len(), expect_more);
        }
    }

    #[test]
    fn parses_id_lists_and_resolves_default_and_priority_placements() {
        assert!(parse_id_list(None).is_empty());
        assert_eq!(
            parse_id_list(Some(" startup , , cpu_turbo ,  wifi ")),
            vec!["startup", "cpu_turbo", "wifi"]
        );

        // Secondary tools default to More, primary items default to Main
        assert_eq!(
            item_placement_in("cpu_turbo", &[], &[]),
            TrayPlacement::More
        );
        assert_eq!(
            item_placement_in("shadow_boost", &[], &[]),
            TrayPlacement::More
        );
        assert_eq!(item_placement_in("startup", &[], &[]), TrayPlacement::Main);

        // Hidden takes precedence over More
        let hidden = vec!["cpu_turbo".into(), "startup".into()];
        let more = vec!["cpu_turbo".into(), "wifi".into()];
        assert_eq!(
            item_placement_in("cpu_turbo", &hidden, &more),
            TrayPlacement::Hidden
        );
        assert_eq!(
            item_placement_in("startup", &hidden, &more),
            TrayPlacement::Hidden
        );
        assert_eq!(
            item_placement_in("wifi", &hidden, &more),
            TrayPlacement::More
        );
    }
}
