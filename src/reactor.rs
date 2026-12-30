use crate::features::{
    charge_limit, clipboard, devices, display, hotkeys, keep_awake, schedule, touchpad,
};
use crate::hardware::privileged;
use crate::i18n::{t, tf};
use crate::maintenance::{autostart, installer};
use crate::native::{registry, win32};
use crate::state::AppSnapshot;
use crate::ui::clipboard_window;
use crate::ui::main_window::{MainInput, MainWindow};
use crate::ui::osd_window;
use crate::ui::setup_window::{SetupInput, SetupMode, SetupWindow};
use crate::ui::tray_menu;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, PostMessageW, RegisterClassW, SetTimer,
    SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, WH_KEYBOARD_LL,
    WM_CLIPBOARDUPDATE, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_POWERBROADCAST, WM_SETTINGCHANGE,
    WM_SYSKEYDOWN, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_reactor::*;

const WM_APP_SHOW_MAIN: u32 = WM_USER + 10;
const WM_APP_REFRESH: u32 = WM_USER + 11;
const WM_APP_TOGGLE_CLIPBOARD: u32 = WM_USER + 12;
const WM_APP_SHOW_OSD: u32 = WM_USER + 13;
const WM_APP_QUIT: u32 = WM_USER + 14;
const WM_APP_SYNC_KB_HOOK: u32 = WM_USER + 15;
const WM_APP_REPLAY_TAP: u32 = WM_USER + 16;
const WM_APP_TOGGLE_WIN_LOCK: u32 = WM_USER + 17;
const WM_APP_METRICS_TICK: u32 = WM_USER + 18;
const WM_APP_BINDS_CHANGED: u32 = WM_USER + 19;
const TIMER_SCHEDULE: usize = 1;

static MSG_HWND: AtomicIsize = AtomicIsize::new(0);
static KB_HOOK: AtomicIsize = AtomicIsize::new(0);
static NEED_CLIPBOARD_HOOK: AtomicBool = AtomicBool::new(false);
static LAST_CTRL_ALT_V: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static LAST_PLUGGED: Mutex<Option<bool>> = Mutex::new(None);
static LOW_BATT_NOTIFIED: Mutex<bool> = Mutex::new(false);
static FULL_BATT_NOTIFIED: Mutex<bool> = Mutex::new(false);
static POWER_NOTIFY: Mutex<Vec<isize>> = Mutex::new(Vec::new());

thread_local! {
    static APP_SENDER: RefCell<Option<LocalSender<AppMsg>>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug)]
pub enum AppMsg {
    ShowMain(Option<String>),
    OpenSetup(SetupMode),
    MaintenanceExit,
    ToggleClipboard,
    TrayCmd(Key),
    Refresh,
    Exit,
}

pub fn run_uninstall_ui() {
    if let Err(e) = App::run_application::<SetupOnlyApp>(SetupMode::Uninstall) {
        crate::maintenance::logger::error(&format!("Uninstall UI failed: {e}"));
    }
}

pub fn run(start_in_tray: bool) {
    if !installer::is_installed_copy() {
        let mode = if installer::is_installed() {
            SetupMode::Update
        } else {
            SetupMode::Install
        };
        if let Err(e) = App::run_application::<SetupOnlyApp>(mode) {
            eprintln!("HSuper setup windows-reactor error: {e}");
        }
        return;
    }
    if start_in_tray {
        wait_for_taskbar_tray();
    }
    if let Err(e) = App::run_application::<HSuperApp>(start_in_tray) {
        crate::maintenance::logger::error(&format!("windows-reactor error: {e}"));
        eprintln!("HSuper windows-reactor error: {e}");
    }
}

/// At Windows logon, Task Scheduler can launch `HSuper.exe --tray` before Explorer's taskbar
/// notification area is ready, causing `windows-reactor`'s `NotifyIcon::build().unwrap()` to
/// panic with `0x80004005` ("failed to add notification-area icon"). Probe `NIM_ADD` + `NIM_DELETE`
/// until the taskbar is ready.
fn wait_for_taskbar_tray() {
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_MESSAGE, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, FindWindowW, HWND_MESSAGE};

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let probe_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("HSuperTrayProbe"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinst,
            None,
        )
    }
    .unwrap_or(HWND::default());

    for attempt in 0..100 {
        let tray_ready = unsafe {
            FindWindowW(w!("Shell_TrayWnd"), None)
                .map(|h| !h.0.is_null())
                .unwrap_or(false)
        };
        if tray_ready {
            if probe_hwnd.0.is_null() {
                break;
            }
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: probe_hwnd,
                uID: 0x7A91,
                uFlags: NIF_MESSAGE,
                uCallbackMessage: WM_USER + 99,
                ..Default::default()
            };
            if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
                let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
                if attempt > 0 {
                    crate::maintenance::logger::info(&format!(
                        "Taskbar notification area ready after {attempt} wait cycle(s)"
                    ));
                }
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }

    if !probe_hwnd.0.is_null() {
        let _ = unsafe { DestroyWindow(probe_hwnd) };
    }
}

#[derive(Clone, Debug)]
enum SetupOnlyMsg {
    Exit,
}

/// Completely isolated installer/updater application: no tray icon, no global hotkeys,
/// no clipboard/power hooks, and no startup defaults — never interferes with the installed app.
struct SetupOnlyApp {
    mode: SetupMode,
    icon_path: PathBuf,
    logo_path: PathBuf,
}

impl Application for SetupOnlyApp {
    type Input = SetupMode;
    type Message = SetupOnlyMsg;

    fn create(mode: &SetupMode, ctx: &ApplicationContext<Self>) -> Self {
        let icon_path = ensure_tray_icon_file();
        let logo_path = ensure_app_logo_file(&icon_path);
        ctx.show_window("setup");
        Self {
            mode: *mode,
            icon_path,
            logo_path,
        }
    }

    fn update(&mut self, msg: SetupOnlyMsg, _ctx: &ApplicationContext<Self>) {
        match msg {
            SetupOnlyMsg::Exit => {
                // Exit cleanly without triggering WinUI 3's LdrShutdownProcess TpReleaseTimer 0xC000000D crash
                unsafe {
                    let _ = windows::Win32::System::Threading::TerminateProcess(
                        windows::Win32::System::Threading::GetCurrentProcess(),
                        0,
                    );
                }
            }
        }
    }

    fn view(&self, _input: &SetupMode, ctx: &ApplicationViewContext<Self>) -> ApplicationView {
        ApplicationView::new().window::<SetupWindow>(
            "setup",
            SetupInput {
                mode: self.mode,
                icon_path: self.icon_path.clone(),
                logo_path: self.logo_path.clone(),
                on_exit: ctx.message(SetupOnlyMsg::Exit),
            },
        )
    }
}

pub fn notify_refresh() {
    let h = MSG_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_APP_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn notify_osd() {
    let h = MSG_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_APP_SHOW_OSD, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn build_diagnostics() -> String {
    let mut s = AppSnapshot::initial();
    s.specs = crate::hardware::specs::read_specs();
    s.sensors = crate::hardware::sensors::read_all();
    s.battery_watts = crate::native::wmi::query_battery_watts();
    s.battery_health = win32::read_battery_health();
    s.read_control_settings();
    s.performance.windows_mode = win32::get_power_overlay_mode().map(str::to_string);
    let mut out = String::new();
    out.push_str(&format!(
        "H-Super v{} (elevated={})\n",
        s.app.version, s.app.elevated
    ));
    out.push_str(&format!(
        "Laptop: {} ({})\n",
        s.specs.laptop_name, s.specs.laptop_details
    ));
    out.push_str(&format!(
        "CPU: {}\nGPU: {}\n",
        s.specs.cpu_name, s.specs.gpu_name
    ));
    if let Some(ram) = s.specs.ram_gb {
        out.push_str(&format!("RAM: {} GB\n", ram));
    }
    out.push_str(&format!(
        "Power: plugged_in={} charging={} percent={:?} watts={:?}\n",
        s.power.plugged_in, s.power.charging, s.power.percent, s.battery_watts
    ));
    if let Some(bh) = s.battery_health {
        out.push_str(&format!(
            "Battery health: {}% ({}/{} mWh, cycles={:?})\n",
            bh.health_percent, bh.full_mwh, bh.designed_mwh, bh.cycles
        ));
    }
    out.push_str(&format!(
        "Charge: current={:?} chosen={:?} once={}\n",
        s.charge.current, s.charge.chosen, s.charge.once
    ));
    out.push_str(&format!(
        "Keyboard: current={:?} idle={}s\n",
        s.keyboard.current, s.keyboard.idle_seconds
    ));
    out.push_str(&format!(
        "Performance: honor={} windows={:?}\n",
        s.performance.honor_mode, s.performance.windows_mode
    ));
    out.push_str(&format!(
        "Sensors: cpu={:?}C gpu={:?}C fan1={:?} fan2={:?}\n",
        s.sensors.cpu_temp_c, s.sensors.gpu_temp_c, s.sensors.fan1_rpm, s.sensors.fan2_rpm
    ));
    let log_tail = crate::maintenance::logger::tail(40);
    if !log_tail.is_empty() {
        out.push_str("\n--- Recent log ---\n");
        out.push_str(&log_tail);
        out.push('\n');
    }
    out
}

pub struct HSuperApp {
    icon_path: PathBuf,
    logo_path: PathBuf,
    setup_mode: SetupMode,
    start_page: Option<String>,
    nav_seq: u64,
    refresh_seq: u64,
    tooltip: String,
    keepalive_open: bool,
}

impl Application for HSuperApp {
    type Input = bool; // start_in_tray
    type Message = AppMsg;

    fn create(start_in_tray: &bool, ctx: &ApplicationContext<Self>) -> Self {
        APP_SENDER.with(|s| *s.borrow_mut() = Some(ctx.sender()));
        let icon_path = ensure_tray_icon_file();
        let logo_path = ensure_app_logo_file(&icon_path);
        win32::opt_out_thread_efficiency_mode(false);
        let setup_mode = if !installer::is_installed() {
            ctx.show_window("setup");
            (SetupMode::Install, false)
        } else if !installer::is_installed_copy() {
            ctx.show_window("setup");
            (SetupMode::Update, false)
        } else {
            init_win32_event_bridge();
            apply_startup_defaults();
            if !*start_in_tray {
                ctx.show_window("main");
            } else {
                win32::set_efficiency_mode(true);
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    win32::trim_working_set();
                });
            }
            let mut keepalive_open = false;
            if crate::state::read_tray_menu_style() == "standard" {
                ctx.show_window("keepalive");
                keepalive_open = true;
            }
            crate::maintenance::updater::maybe_check_weekly_in_background();
            std::thread::spawn(crate::maintenance::autostart::repair_task_if_needed);
            (SetupMode::Install, keepalive_open)
        };

        let (setup_mode, keepalive_open) = setup_mode;

        Self {
            icon_path,
            logo_path,
            setup_mode,
            start_page: None,
            nav_seq: 0,
            refresh_seq: 1,
            tooltip: current_tooltip(),
            keepalive_open,
        }
    }

    fn update(&mut self, msg: AppMsg, ctx: &ApplicationContext<Self>) {
        match msg {
            AppMsg::ShowMain(page) => {
                win32::set_efficiency_mode(false);
                if page.is_some() {
                    self.start_page = page;
                    self.nav_seq += 1;
                }
                self.refresh_seq += 1;
                ctx.show_window("main");
            }
            AppMsg::OpenSetup(SetupMode::Uninstall) => {
                // A separate wizard survives the graceful shutdown of the installed tray.
                if let Err(e) = std::process::Command::new(installer::installed_exe())
                    .arg("--uninstall-ui")
                    .spawn()
                {
                    crate::maintenance::logger::error(&format!("Cannot start uninstaller: {e}"));
                }
            }
            AppMsg::OpenSetup(mode) => {
                self.setup_mode = mode;
                ctx.show_window("setup");
            }
            AppMsg::ToggleClipboard => {
                if clipboard::is_enabled() {
                    clipboard_window::toggle();
                }
            }
            AppMsg::Refresh => {
                self.refresh_seq += 1;
                self.tooltip = current_tooltip();
                let use_standard = crate::state::read_tray_menu_style() == "standard";
                if use_standard && installer::is_installed_copy() {
                    if !self.keepalive_open {
                        ctx.show_window("keepalive");
                        self.keepalive_open = true;
                    }
                } else {
                    self.keepalive_open = false;
                }
                clipboard_window::refresh_if_open();
            }
            AppMsg::MaintenanceExit => fast_exit(true),
            AppMsg::Exit => {
                fast_exit(false);
            }
            AppMsg::TrayCmd(key) => {
                crate::maintenance::logger::info(&format!("Tray command: {:?}", key));
                self.handle_tray_cmd(&key, ctx);
                self.refresh_seq += 1;
                self.tooltip = current_tooltip();
            }
        }
    }

    fn view(&self, _input: &bool, ctx: &ApplicationViewContext<Self>) -> ApplicationView {
        let use_standard = crate::state::read_tray_menu_style() == "standard";
        let bridge_hwnd = HWND(MSG_HWND.load(Ordering::SeqCst) as *mut _);
        tray_menu::sync_native_tray(bridge_hwnd, use_standard, &self.icon_path, &self.tooltip);

        let mut app_view = ApplicationView::new();
        if !use_standard {
            let tray = NotifyIcon::new(&self.icon_path)
                .tooltip(&self.tooltip)
                .on_activate(ctx.callback(|_| AppMsg::ShowMain(None)))
                .menu(tray_menu::build_reactor_menu(ctx.callback(AppMsg::TrayCmd)));
            app_view = app_view.notify_icon("tray", tray);
        }

        app_view
            .window::<KeepAliveWindow>("keepalive", !use_standard)
            .window::<MainWindow>(
                "main",
                MainInput {
                    refresh_seq: self.refresh_seq,
                    nav_seq: self.nav_seq,
                    start_page: self.start_page.clone(),
                    icon_path: self.icon_path.clone(),
                    logo_path: self.logo_path.clone(),
                    on_refresh: ctx.message(AppMsg::Refresh),
                    on_open_clipboard: ctx.message(AppMsg::ToggleClipboard),
                    on_open_uninstall: ctx.message(AppMsg::OpenSetup(SetupMode::Uninstall)),
                },
            )
            .window::<SetupWindow>(
                "setup",
                SetupInput {
                    mode: self.setup_mode,
                    icon_path: self.icon_path.clone(),
                    logo_path: self.logo_path.clone(),
                    on_exit: ctx.message(AppMsg::Exit),
                },
            )
    }
}

impl HSuperApp {
    fn handle_tray_cmd(&mut self, cmd: &Key, ctx: &ApplicationContext<Self>) {
        let eq = |s: &str| cmd == &Key::from(s);
        if eq("admin") {
            restart_elevated(ctx);
        } else if eq("settings") {
            self.start_page = None;
            win32::set_efficiency_mode(false);
            ctx.show_window("main");
        } else if eq("hotkeys_page") {
            self.start_page = Some("hotkeys".into());
            self.nav_seq += 1;
            win32::set_efficiency_mode(false);
            ctx.show_window("main");
        } else if eq("drivers") {
            self.start_page = Some("drivers".into());
            self.nav_seq += 1;
            win32::set_efficiency_mode(false);
            ctx.show_window("main");
        } else if eq("ka_off") {
            keep_awake::stop();
        } else if eq("ka_30") {
            let _ = keep_awake::start(Some(30));
        } else if eq("ka_60") {
            let _ = keep_awake::start(Some(60));
        } else if eq("ka_120") {
            let _ = keep_awake::start(Some(120));
        } else if eq("ka_240") {
            let _ = keep_awake::start(Some(240));
        } else if eq("ka_indef") {
            let _ = keep_awake::start(None);
        } else if eq("ka_remote") {
            if keep_awake::snapshot().remote_mode {
                keep_awake::stop();
            } else {
                let _ = keep_awake::start_remote_mode();
            }
        } else if eq("chg_home") {
            if privileged::run_action("charge-limit", "Home", true).is_ok() {
                charge_limit::save_chosen("Home");
            }
        } else if eq("chg_office") {
            if privileged::run_action("charge-limit", "Office", true).is_ok() {
                charge_limit::save_chosen("Office");
            }
        } else if eq("chg_travel") {
            if privileged::run_action("charge-limit", "Travel", true).is_ok() {
                charge_limit::save_chosen("Travel");
            }
        } else if eq("chg_off") {
            if privileged::run_action("charge-limit", "Off", true).is_ok() {
                charge_limit::save_chosen("Off");
            }
        } else if eq("chg_once") {
            let cur =
                registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false);
            let pl = win32::get_power_state().plugged_in;
            let _ = charge_limit::set_charge_once(!cur, pl);
        } else if eq("kb_off") {
            let _ = privileged::run_action("keyboard-light", "Off", true);
        } else if eq("kb_dim") {
            let _ = privileged::run_action("keyboard-light", "Dim", true);
        } else if eq("kb_bright") {
            let _ = privileged::run_action("keyboard-light", "Bright", true);
        } else if eq("kb_auto") {
            let _ = privileged::run_action("keyboard-light", "Auto", true);
        } else if eq("kb_idle_0") {
            let _ = privileged::run_action("keyboard-light-timeout", "0", true);
        } else if eq("kb_idle_15") {
            let _ = privileged::run_action("keyboard-light-timeout", "15", true);
        } else if eq("kb_idle_30") {
            let _ = privileged::run_action("keyboard-light-timeout", "30", true);
        } else if eq("kb_idle_60") {
            let _ = privileged::run_action("keyboard-light-timeout", "60", true);
        } else if eq("kb_idle_300") {
            let _ = privileged::run_action("keyboard-light-timeout", "300", true);
        } else if eq("fn_std") {
            let _ = privileged::run_action("fn-mode", "Standard", true);
        } else if eq("fn_media") {
            let _ = privileged::run_action("fn-mode", "Media", true);
        } else if eq("snd_spatial") {
            let _ = privileged::run_action("spatial-audio", "true", true);
        } else if eq("snd_stereo") {
            let _ = privileged::run_action("spatial-audio", "false", true);
        } else if let Some(hz_str) = cmd.as_str().and_then(|s| s.strip_prefix("disp_hz_")) {
            if let Ok(hz) = hz_str.parse::<u32>() {
                let _ = display::set_refresh_rate(hz);
            }
        } else if eq("disp_auto") {
            let _ = display::set_auto_rate(true);
        } else if eq("disp_curtain") {
            display::show_black_curtain();
        } else if eq("disp_ext") {
            let next = !display::is_external_only_active();
            let _ = display::set_external_only(next);
        } else if eq("shadow_off") {
            let _ = display::set_shadow_boost("off");
        } else if eq("shadow_soft") {
            let _ = display::set_shadow_boost("soft");
        } else if eq("shadow_strong") {
            let _ = display::set_shadow_boost("strong");
        } else if eq("turbo_full") {
            let _ = crate::features::power_tuning::set_turbo_mode("full");
        } else if eq("turbo_gaming") {
            let _ = crate::features::power_tuning::set_turbo_mode("gaming");
        } else if eq("turbo_eff") {
            let _ = crate::features::power_tuning::set_turbo_mode("efficient");
        } else if eq("turbo_off") {
            let _ = crate::features::power_tuning::set_turbo_mode("off");
        } else if eq("col_native") {
            let _ = display::set_color_mode("Native");
        } else if eq("col_srgb") {
            let _ = display::set_color_mode("sRGB");
        } else if eq("col_p3") {
            let _ = display::set_color_mode("DisplayP3");
        } else if eq("col_adobe") {
            let _ = display::set_color_mode("AdobeRGB");
        } else if eq("col_white") {
            let cur = registry::read_hkcu_flag(registry::H_SUPER_KEY, "Display.NativeWhite")
                .unwrap_or(true);
            let _ = display::set_native_white(!cur);
        } else if eq("perf_smart") {
            let _ = privileged::run_action("performance-mode", "Smart", true);
        } else if eq("perf_perf") {
            let _ = privileged::run_action("performance-mode", "Performance", true);
        } else if eq("perf_hunter") {
            let _ = privileged::run_action("performance-mode", "Hunter", true);
        } else if eq("win_eff") {
            let _ = win32::set_power_overlay_mode("Efficiency");
        } else if eq("win_bal") {
            let _ = win32::set_power_overlay_mode("Balanced");
        } else if eq("win_perf") {
            let _ = win32::set_power_overlay_mode("Performance");
        } else if let Some(gpu_mode) = match cmd.as_str() {
            Some("gpu_hybrid") => Some("Hybrid"),
            Some("gpu_smart") => Some("Smart"),
            Some("gpu_integrated") => Some("Integrated"),
            Some("gpu_discrete") => Some("Discrete"),
            _ => None,
        } {
            std::thread::spawn(move || {
                let res = privileged::apply_gpu_mode(gpu_mode);
                if let Ok(needs_reboot) = res {
                    if needs_reboot {
                        osd_window::post_popup(
                            osd_window::PopupIcon::Info,
                            t("Graphics"),
                            Some(t("Restart your laptop to apply the graphics mode.")),
                            None,
                        );
                    }
                }
                notify_refresh();
            });
        } else if eq("fan_turbo") {
            let next = !crate::features::cooling::read_state().fan_full;
            std::thread::spawn(move || {
                let res =
                    privileged::run_action("fan-full", if next { "true" } else { "false" }, true);
                if res.is_ok() {
                    osd_window::post_popup(
                        osd_window::PopupIcon::Info,
                        t(if next {
                            "Turbo fan on"
                        } else {
                            "Turbo fan off"
                        }),
                        None,
                        None,
                    );
                }
                notify_refresh();
            });
        } else if eq("touch_toggle") {
            let off = devices::is_touchscreen_disabled().unwrap_or(false);
            let _ = privileged::run_action(
                "touchscreen-off",
                if !off { "true" } else { "false" },
                true,
            );
        } else if eq("tp_soft") {
            let _ = touchpad::set_vibration("Soft");
        } else if eq("tp_med") {
            let _ = touchpad::set_vibration("Medium");
        } else if eq("tp_strong") {
            let _ = touchpad::set_vibration("Strong");
        } else if eq("cb_open") {
            clipboard_window::toggle();
        } else if eq("cb_clear") {
            clipboard::clear();
            clipboard_window::refresh_if_open();
        } else if eq("startup") {
            let next = !autostart::is_enabled();
            if win32::is_elevated() {
                let _ = autostart::set_enabled(next);
            } else {
                let _ = privileged::run_action(
                    "startup-enabled",
                    if next { "true" } else { "false" },
                    true,
                );
            }
        } else if eq("exit") {
            fast_exit(false);
        }
    }
}

const ICON_BYTES: &[u8] = include_bytes!("../assets/icon.ico");

fn ensure_tray_icon_file() -> PathBuf {
    let dir = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("HSuper");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("h-super.ico");
    if !path.exists() {
        let _ = std::fs::write(&path, ICON_BYTES);
    }
    path
}

fn extract_largest_png_from_ico(ico: &[u8]) -> Option<&[u8]> {
    if ico.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let entry_off = 6 + i * 16;
        if entry_off + 16 > ico.len() {
            break;
        }
        let w = if ico[entry_off] == 0 {
            256
        } else {
            ico[entry_off] as u32
        };
        let size = u32::from_le_bytes(ico[entry_off + 8..entry_off + 12].try_into().ok()?) as usize;
        let offset =
            u32::from_le_bytes(ico[entry_off + 12..entry_off + 16].try_into().ok()?) as usize;
        if offset + size <= ico.len()
            && size >= 8
            && &ico[offset..offset + 4] == b"\x89PNG"
            && best.is_none_or(|(bw, _)| w > bw)
        {
            best = Some((w, &ico[offset..offset + size]));
        }
    }
    best.map(|(_, bytes)| bytes)
}

fn ensure_app_logo_file(fallback_ico: &Path) -> PathBuf {
    let Some(png) = extract_largest_png_from_ico(ICON_BYTES) else {
        return fallback_ico.to_path_buf();
    };
    let dir = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("HSuper");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("h-super-logo.png");
    let needs_write = std::fs::metadata(&path)
        .map(|m| m.len() != png.len() as u64)
        .unwrap_or(true);
    if needs_write {
        let _ = std::fs::write(&path, png);
    }
    path
}

fn current_tooltip() -> String {
    let p = win32::get_power_state();
    let pct = p
        .percent
        .map(|v| format!("{v}%"))
        .unwrap_or_else(|| "—".into());
    let chg = match registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Current")
        .or_else(|| registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Chosen"))
        .as_deref()
    {
        Some("Home") => "40–70%",
        Some("Office") => "70–90%",
        Some("Travel") => "95–100%",
        Some("Off") => "100%",
        _ => "—",
    };
    format!("H-Super · {pct} · {chg}")
}

fn restart_elevated(ctx: &ApplicationContext<HSuperApp>) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_w: Vec<u16> = exe
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let verb_w: Vec<u16> = "runas".encode_utf16().chain(Some(0)).collect();
    let h = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if (h.0 as isize) > 32 {
        ctx.exit();
    } else {
        osd_window::show_with_icon(
            "\u{E7BA}",
            &t("Still in limited mode"),
            Some(&t("The app with admin rights didn't start")),
        );
    }
}

fn apply_startup_defaults() {
    if registry::read_hkcu_flag(registry::H_SUPER_KEY, "App.FirstRunDone").is_none() {
        let _ = registry::write_hkcu_flag(registry::H_SUPER_KEY, "App.FirstRunDone", Some(true));
    }
    let pwr = win32::get_power_state();
    *LAST_PLUGGED.lock().unwrap() = Some(pwr.plugged_in);
    crate::features::power_tuning::reconcile_on_startup(pwr.plugged_in);
    if win32::is_active_console_session() {
        crate::features::keyboard_light::reconcile_lock_state_on_startup(
            win32::query_session_lock_state(),
        );
    }
    if win32::is_elevated() {
        let _ = charge_limit::reconcile_charge_once(pwr.plugged_in, pwr.percent);
        let once_still_active =
            registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false);
        if !once_still_active {
            if let Some(chosen) = registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Chosen")
            {
                let _ = charge_limit::apply_preset(&chosen);
            }
        }
        // Probe hardware capabilities & restore saved cooling/OC state asynchronously (0ms startup delay)
        std::thread::spawn(|| {
            crate::features::keyboard_light::probe_auto_supported_once();
            let _ = crate::features::performance_mode::sync_from_bios();
            crate::features::cooling::apply_startup();
            crate::features::gpu_oc::apply_startup();
            let _ = crate::features::devices::sync_touchpad_with_mouse(false);
            notify_refresh();
        });
    }
    touchpad::reapply();
    display::reapply_gamma();
    touchpad::start_event_listeners();
}

fn init_win32_event_bridge() {
    tray_menu::init_taskbar_created_msg();
    let cls = w!("HSuperReactorBridge");
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(bridge_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: cls,
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            cls,
            w!("HSuperBridge"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
    }
    .unwrap_or_default();

    MSG_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

    unsafe {
        let _ = AddClipboardFormatListener(hwnd);
        let registered = RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x56)
            .is_ok()
            || RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_ALT, 0x56).is_ok();
        NEED_CLIPBOARD_HOOK.store(!registered, Ordering::SeqCst);
        // Install lightweight LL hook only when RegisterHotKey failed or custom keybinds are active
        if !registered || crate::features::custom_binds::need_low_level_hook() {
            if let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hinst, 0) {
                KB_HOOK.store(hook.0 as isize, Ordering::SeqCst);
            }
        }
        let power_guids = [
            // GUID_ACDC_POWER_SOURCE
            windows::core::GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548),
            // GUID_POWERSCHEME_PERSONALITY (triggers WM_POWERBROADCAST on power plan switches)
            windows::core::GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7),
        ];
        {
            let mut handles = POWER_NOTIFY.lock().unwrap();
            for guid in &power_guids {
                if let Ok(pn) = RegisterPowerSettingNotification(
                    windows::Win32::Foundation::HANDLE(hwnd.0),
                    guid,
                    windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
                ) {
                    handles.push(pn.0);
                }
            }
        }
        // Register for Win+L lock/unlock notifications (WM_WTSSESSION_CHANGE)
        if let Ok(wts) = windows::Win32::System::LibraryLoader::LoadLibraryW(w!("wtsapi32.dll")) {
            if let Some(p) = windows::Win32::System::LibraryLoader::GetProcAddress(
                wts,
                windows::core::s!("WTSRegisterSessionNotification"),
            ) {
                type WtsRegFn = unsafe extern "system" fn(HWND, u32) -> i32;
                let reg: WtsRegFn = std::mem::transmute(p);
                let _ = reg(hwnd, 0); // NOTIFY_FOR_THIS_SESSION = 0
            }
        }
        let _ = SetTimer(hwnd, TIMER_SCHEDULE, 60_000, None);
    }

    let hwnd_raw = hwnd.0 as isize;
    win32::wait_for_show_event("Local\\HSuperShow", move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_SHOW_MAIN,
            WPARAM(0),
            LPARAM(0),
        );
    });
    win32::wait_for_show_event("Local\\HSuperQuit", move || unsafe {
        let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_APP_QUIT, WPARAM(0), LPARAM(0));
    });

    hotkeys::register_open_main(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_SHOW_MAIN,
            WPARAM(0),
            LPARAM(0),
        );
    });

    hotkeys::register_clipboard_toggle(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_TOGGLE_CLIPBOARD,
            WPARAM(0),
            LPARAM(0),
        );
    });

    hotkeys::start_bios_key_listener(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_REFRESH,
            WPARAM(0),
            LPARAM(0),
        );
    });
    crate::features::custom_binds::register_hook_sync(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_SYNC_KB_HOOK,
            WPARAM(0),
            LPARAM(0),
        );
    });
    crate::features::custom_binds::register_ui_refresh(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_BINDS_CHANGED,
            WPARAM(0),
            LPARAM(0),
        );
    });
    crate::features::metrics::register_ui_refresh(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut _),
            WM_APP_METRICS_TICK,
            WPARAM(0),
            LPARAM(0),
        );
    });
    let last_bright = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(
        crate::native::wmi::read_display_brightness()
            .map(i32::from)
            .unwrap_or(-1),
    ));
    crate::native::wmi::watch_brightness_events(move |new_level| {
        let prev = last_bright.swap(i32::from(new_level), std::sync::atomic::Ordering::Relaxed);
        if prev >= 0 && crate::features::external_display::is_sync_enabled() {
            let delta = i32::from(new_level) - prev;
            if delta != 0 {
                crate::features::external_display::step_all_if_synced(delta);
            }
        }
    });
    crate::features::app_profiles::start_watcher();
}

fn fast_exit(maintenance: bool) {
    if !crate::features::app_profiles::prepare_for_exit(maintenance) {
        return;
    }
    crate::maintenance::logger::info("Exiting H-Super");
    crate::features::metrics::stop_recording();
    // Immediately unregister Win32 tray icon, hotkey, keyboard hook, clipboard listener & power notify
    let h = MSG_HWND.swap(0, Ordering::SeqCst);
    if h != 0 {
        let hwnd = HWND(h as *mut _);
        tray_menu::remove_native_tray(hwnd);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }
    // Terminate immediately without calling ctx.exit(): WinUI 3's LdrShutdownProcess teardown
    // crashes in ntdll!TpReleaseTimer (0xC000000D), causing WerFault.exe to freeze the dying
    // process for ~4s while holding Local\HSuperSingleInstance open.
    unsafe {
        let _ = windows::Win32::System::Threading::TerminateProcess(
            windows::Win32::System::Threading::GetCurrentProcess(),
            0,
        );
    }
}

fn send_app(msg: AppMsg) {
    APP_SENDER.with(|s| {
        if let Some(tx) = s.borrow().as_ref() {
            let _ = tx.send(msg);
        }
    });
}

fn check_battery_alerts() {
    if !win32::is_active_console_session() {
        return;
    }
    let p = win32::get_power_state();
    let Some(pct) = p.percent else {
        return;
    };
    crate::features::keyboard_light::on_battery_level_check(p.plugged_in, pct);
    if p.plugged_in {
        *LOW_BATT_NOTIFIED.lock().unwrap() = false;
        let charge_once =
            registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false);
        if charge_once && pct >= 100 {
            if let Ok(Some(charge_limit::ChargeOnceRestoreReason::ReachedFull)) =
                charge_limit::reconcile_charge_once(true, Some(pct))
            {
                notify_refresh();
            }
            let mut full_flag = FULL_BATT_NOTIFIED.lock().unwrap();
            if !*full_flag {
                *full_flag = true;
                osd_window::post_popup(
                    osd_window::PopupIcon::Done,
                    t("Battery fully charged"),
                    Some("100%".into()),
                    None,
                );
            }
        } else if pct < 98 {
            *FULL_BATT_NOTIFIED.lock().unwrap() = false;
        }
    } else {
        *FULL_BATT_NOTIFIED.lock().unwrap() = false;
        if pct <= 20 {
            let mut low_flag = LOW_BATT_NOTIFIED.lock().unwrap();
            if !*low_flag {
                *low_flag = true;
                let pct_s = format!("{pct}%");
                osd_window::post_popup(
                    osd_window::PopupIcon::Warning,
                    t("Low battery"),
                    Some(pct_s),
                    None,
                );
            }
        } else if pct >= 25 {
            *LOW_BATT_NOTIFIED.lock().unwrap() = false;
        }
    }
}

fn on_system_resume() {
    if !win32::is_active_console_session() {
        return;
    }
    static LAST_RESUME: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    {
        let mut g = LAST_RESUME.lock().unwrap();
        if g.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5)) {
            return;
        }
        *g = Some(std::time::Instant::now());
    }
    crate::maintenance::logger::info(
        "System resumed from sleep; restoring saved hardware settings",
    );
    std::thread::spawn(|| {
        // Wait briefly for EC, display and GPU drivers to settle after resume
        std::thread::sleep(std::time::Duration::from_millis(2500));
        if win32::is_elevated() {
            let pwr = win32::get_power_state();
            let _ = charge_limit::reconcile_charge_once(pwr.plugged_in, pwr.percent);
            if !registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false) {
                if let Some(chosen) =
                    registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Chosen")
                {
                    let _ = charge_limit::apply_preset(&chosen);
                }
            }
            crate::features::cooling::apply_startup();
            crate::features::gpu_oc::apply_startup();
            if crate::features::keyboard_light::is_supported() {
                if let Some(chosen) =
                    registry::read_hkcu_string(registry::H_SUPER_KEY, "Light.Chosen")
                {
                    if crate::features::keyboard_light::read_effective_mode().as_deref()
                        != Some(chosen.as_str())
                    {
                        let _ = crate::features::keyboard_light::apply_scheduled_mode(&chosen);
                    }
                }
            }
            let _ = crate::features::devices::sync_touchpad_with_mouse(false);
        }
        touchpad::reapply();
        display::reapply_gamma();
        on_power_change();
        notify_refresh();
    });
}

fn on_power_change() {
    if !win32::is_active_console_session() {
        return;
    }
    crate::features::power_tuning::reconcile_if_scheme_changed();
    let p = win32::get_power_state();
    let mut last = LAST_PLUGGED.lock().unwrap();
    if *last != Some(p.plugged_in) {
        *last = Some(p.plugged_in);
        drop(last);
        crate::features::app_profiles::on_display_power_change();
        crate::features::gpu_mux::on_power_change(p.plugged_in);
        crate::features::power_tuning::handle_power_source_change(p.plugged_in);
        if let Ok(Some(_)) = charge_limit::reconcile_charge_once(p.plugged_in, p.percent) {
            notify_refresh();
        }
        let pct_str = p.percent.map(|v| format!(" · {v}%")).unwrap_or_default();
        let hz_str = win32::get_built_in_display_info()
            .and_then(|i| i.current_hz)
            .map(|hz| {
                let s = hz.to_string();
                tf("{0} Hz", &[&s])
            });
        if p.plugged_in {
            let mut detail_parts: Vec<String> = Vec::new();
            let charge_once =
                registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false);
            let target_pct: u32 = if charge_once {
                100
            } else {
                match registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Current")
                    .or_else(|| registry::read_hkcu_string(registry::H_SUPER_KEY, "Charge.Chosen"))
                    .as_deref()
                {
                    Some("Home") => 70,
                    Some("Office") => 90,
                    _ => 100,
                }
            };
            if let (Some(cur_pct), Some(bh), Some(watts)) = (
                p.percent.map(|v| v as u32),
                win32::read_battery_health(),
                crate::native::wmi::query_battery_watts(),
            ) {
                let rate_mw = watts.abs() * 1000.0;
                if cur_pct < target_pct && rate_mw >= 1000.0 && bh.full_mwh > 0 {
                    let rem_mwh = (bh.full_mwh as f64) * ((target_pct - cur_pct) as f64 / 100.0);
                    let total_mins = ((rem_mwh / rate_mw) * 60.0).round() as u32;
                    let target_s = target_pct.to_string();
                    if total_mins >= 60 {
                        let hs = (total_mins / 60).to_string();
                        let ms = (total_mins % 60).to_string();
                        detail_parts.push(tf("{0} h {1} min to {2}%", &[&hs, &ms, &target_s]));
                    } else if total_mins > 0 {
                        let ms = total_mins.to_string();
                        detail_parts.push(tf("{0} min to {1}%", &[&ms, &target_s]));
                    }
                }
            }
            if let Some(hz) = hz_str {
                detail_parts.push(hz);
            }
            let detail = if detail_parts.is_empty() {
                None
            } else {
                Some(detail_parts.join(" · "))
            };
            osd_window::post_popup(
                osd_window::PopupIcon::BatteryCharging,
                format!("{}{}", t("Charging"), pct_str),
                detail,
                None,
            );
        } else {
            osd_window::post_popup(
                osd_window::PopupIcon::Battery,
                format!("{}{}", t("On battery"), pct_str),
                hz_str,
                None,
            );
        }
        send_app(AppMsg::Refresh);
    }
}

unsafe extern "system" fn bridge_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_msg = tray_menu::taskbar_created_msg();
    if taskbar_msg != 0 && msg == taskbar_msg {
        tray_menu::recover_native_tray(hwnd);
        return LRESULT(0);
    }
    match msg {
        tray_menu::WM_APP_TRAY_CALLBACK => {
            match tray_menu::handle_tray_callback(hwnd, lparam) {
                tray_menu::NativeTrayEvent::Activate => send_app(AppMsg::ShowMain(None)),
                tray_menu::NativeTrayEvent::Command(key) => {
                    send_app(AppMsg::TrayCmd(Key::from(key)))
                }
                tray_menu::NativeTrayEvent::None => {}
            }
            LRESULT(0)
        }
        WM_APP_SHOW_MAIN => {
            send_app(AppMsg::ShowMain(None));
            LRESULT(0)
        }
        WM_APP_REFRESH => {
            send_app(AppMsg::Refresh);
            LRESULT(0)
        }
        WM_APP_BINDS_CHANGED => {
            crate::ui::main_window::notify_binds_changed();
            LRESULT(0)
        }
        WM_APP_METRICS_TICK => {
            crate::ui::main_window::notify_metrics_tick();
            LRESULT(0)
        }
        WM_APP_TOGGLE_CLIPBOARD => {
            if clipboard::is_enabled() {
                clipboard_window::toggle();
            }
            LRESULT(0)
        }
        WM_APP_SHOW_OSD => {
            osd_window::flush_pending();
            LRESULT(0)
        }
        WM_APP_QUIT => {
            send_app(AppMsg::MaintenanceExit);
            LRESULT(0)
        }
        WM_APP_SYNC_KB_HOOK => {
            let want = NEED_CLIPBOARD_HOOK.load(Ordering::SeqCst)
                || crate::features::custom_binds::need_low_level_hook();
            let cur = KB_HOOK.load(Ordering::SeqCst);
            if want && cur == 0 {
                if let Ok(hinst) = unsafe { GetModuleHandleW(None) } {
                    if let Ok(hook) =
                        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hinst, 0) }
                    {
                        KB_HOOK.store(hook.0 as isize, Ordering::SeqCst);
                    }
                }
            } else if !want && cur != 0 {
                let old = KB_HOOK.swap(0, Ordering::SeqCst);
                if old != 0 {
                    unsafe {
                        let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_REPLAY_TAP => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            let scan = ((wparam.0 >> 16) & 0xFFFF) as u16;
            let ext = lparam.0 != 0;
            win32::replay_key_tap(vk, scan, ext);
            LRESULT(0)
        }
        WM_APP_TOGGLE_WIN_LOCK => {
            crate::features::win_key_lock::toggle_mode();
            send_app(AppMsg::Refresh);
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            clipboard::capture_on_update();
            send_app(AppMsg::Refresh);
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 == 1 => {
            if clipboard::is_enabled() {
                clipboard_window::toggle();
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            const PBT_APMSUSPEND: usize = 0x0004;
            const PBT_APMRESUMESUSPEND: usize = 0x0007;
            const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
            if wparam.0 == PBT_APMSUSPEND {
                win32::pause_nvml_for(std::time::Duration::from_secs(5));
            } else if wparam.0 == PBT_APMRESUMEAUTOMATIC || wparam.0 == PBT_APMRESUMESUSPEND {
                win32::pause_nvml_for(std::time::Duration::from_secs(3));
                crate::features::custom_binds::clear_runtime_state();
                crate::features::win_key_lock::reset_filter();
                on_system_resume();
            } else {
                on_power_change();
            }
            LRESULT(1)
        }
        0x02B1 => {
            // WM_WTSSESSION_CHANGE: 1=WTS_CONSOLE_CONNECT, 7=WTS_SESSION_LOCK, 8=WTS_SESSION_UNLOCK
            if wparam.0 == 7 {
                crate::features::custom_binds::clear_runtime_state();
                crate::features::win_key_lock::reset_filter();
                crate::features::keyboard_light::on_session_lock_change(true);
            } else if wparam.0 == 8 {
                crate::features::keyboard_light::on_session_lock_change(false);
                send_app(AppMsg::Refresh);
            } else if wparam.0 == 1 {
                send_app(AppMsg::Refresh);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            send_app(AppMsg::Refresh);
            LRESULT(0)
        }
        0x007E /* WM_DISPLAYCHANGE */ | 0x02E0 /* WM_DPICHANGED */ => {
            if msg == 0x007E {
                win32::pause_nvml_for(std::time::Duration::from_secs(2));
            }
            osd_window::invalidate_display_cache();
            clipboard_window::reposition_if_open();
            send_app(AppMsg::Refresh);
            LRESULT(0)
        }
        0x0219 /* WM_DEVICECHANGE */ => {
            if devices::sync_touchpad_with_mouse(true).is_some() {
                send_app(AppMsg::Refresh);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_SCHEDULE => {
            if win32::is_active_console_session() {
                crate::features::keyboard_light::retry_lock_if_needed();
                crate::features::power_tuning::retry_auto_saver_if_needed();
                crate::features::app_profiles::retry_failed_restores();
                crate::features::power_tuning::reconcile_if_scheme_changed();
                if schedule::tick() {
                    send_app(AppMsg::Refresh);
                }
                check_battery_alerts();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            tray_menu::remove_native_tray(hwnd);
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = UnregisterHotKey(hwnd, 1);
            let hook_raw = KB_HOOK.swap(0, Ordering::SeqCst);
            if hook_raw != 0 {
                let _ = UnhookWindowsHookEx(HHOOK(hook_raw as *mut _));
            }
            for pn in POWER_NOTIFY.lock().unwrap().drain(..) {
                let _ = UnregisterPowerSettingNotification(HPOWERNOTIFY(pn));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg_u32 = wparam.0 as u32;
        if !crate::features::custom_binds::is_capturing() {
            let down = |vk: i32| (GetAsyncKeyState(vk) as u16 & 0x8000) != 0;
            let any_ctrl = down(0x11) || down(0xA2) || down(0xA3);
            let other_ctrl = (kb.vkCode == 0xA2 && down(0xA3)) || (kb.vkCode == 0xA3 && down(0xA2));
            let shift_or_alt = down(0x10) || down(0x12);
            let target_down = down(kb.vkCode as i32);
            let d = crate::features::win_key_lock::process_ll_event(
                msg_u32,
                kb.vkCode,
                kb.flags.0,
                kb.dwExtraInfo,
                any_ctrl,
                other_ctrl,
                shift_or_alt,
                target_down,
            );
            if d.toggle_lock {
                let h = MSG_HWND.load(Ordering::SeqCst);
                if h != 0 {
                    let _ = PostMessageW(
                        HWND(h as *mut _),
                        WM_APP_TOGGLE_WIN_LOCK,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            if d.emit_mask_before_pass {
                win32::send_win_mask_key(crate::features::win_key_lock::OWN_EXTRA_INFO);
            }
            if d.suppress {
                return LRESULT(1);
            }
        }
        match crate::features::custom_binds::process_ll_key(
            msg_u32,
            kb.vkCode,
            kb.scanCode,
            kb.flags.0,
        ) {
            crate::features::custom_binds::HookOutcome::Swallow => {
                return LRESULT(1);
            }
            crate::features::custom_binds::HookOutcome::Trigger {
                action,
                command,
                swallow,
            } => {
                std::thread::spawn(move || {
                    hotkeys::run_binding(&action, command.as_deref());
                });
                if swallow {
                    return LRESULT(1);
                }
            }
            crate::features::custom_binds::HookOutcome::ReplayTap { vk, scan, extended } => {
                let h = MSG_HWND.load(Ordering::SeqCst);
                if h != 0 {
                    let _ = PostMessageW(
                        HWND(h as *mut _),
                        WM_APP_REPLAY_TAP,
                        WPARAM((vk as usize) | ((scan as usize) << 16)),
                        LPARAM(if extended { 1 } else { 0 }),
                    );
                }
                return LRESULT(1);
            }
            crate::features::custom_binds::HookOutcome::PassThrough => {}
        }

        if msg_u32 == WM_KEYDOWN || msg_u32 == WM_SYSKEYDOWN {
            // Physical 'V' key (0x56) with Ctrl + Alt held
            if kb.vkCode == 0x56 {
                let ctrl = (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0;
                let alt = (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0;
                if ctrl && alt {
                    let allow = {
                        let mut guard = LAST_CTRL_ALT_V.lock().unwrap();
                        let now = std::time::Instant::now();
                        let ok = guard
                            .map(|prev| {
                                now.duration_since(prev) >= std::time::Duration::from_millis(250)
                            })
                            .unwrap_or(true);
                        if ok {
                            *guard = Some(now);
                        }
                        ok
                    };
                    if allow {
                        let h = MSG_HWND.load(Ordering::SeqCst);
                        if h != 0 {
                            let _ = PostMessageW(
                                HWND(h as *mut _),
                                WM_APP_TOGGLE_CLIPBOARD,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

#[derive(Clone)]
enum KeepAliveMsg {
    HideTick(u8),
}

struct KeepAliveWindow {
    hide_timer: Option<ComponentTimer>,
    closed_requested: bool,
}

impl KeepAliveWindow {
    fn hide_native_window() -> bool {
        use windows::Win32::Foundation::COLORREF;
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW,
            SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_BOTTOM, LWA_ALPHA, SWP_HIDEWINDOW,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, WS_EX_APPWINDOW, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        };
        unsafe {
            if let Ok(hwnd) = FindWindowW(None, w!("HSuperKeepAliveHost")) {
                if !hwnd.0.is_null() {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    let next = (ex & !(WS_EX_APPWINDOW.0 as isize))
                        | (WS_EX_TOOLWINDOW.0 as isize)
                        | (WS_EX_NOACTIVATE.0 as isize)
                        | (WS_EX_LAYERED.0 as isize);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                    return true;
                }
            }
        }
        false
    }
}

impl Component for KeepAliveWindow {
    type Input = bool; // true => close keepalive (switched to large reactor tray)
    type Message = KeepAliveMsg;

    fn create(_input: &bool, ctx: &ComponentContext<Self>) -> Self {
        let t = ctx.set_timeout(
            std::time::Duration::from_millis(16),
            KeepAliveMsg::HideTick(1),
        );
        Self {
            hide_timer: Some(t),
            closed_requested: false,
        }
    }

    fn update(&mut self, msg: KeepAliveMsg, ctx: &ComponentContext<Self>) {
        match msg {
            KeepAliveMsg::HideTick(step) => {
                Self::hide_native_window();
                if *ctx.input() && !self.closed_requested {
                    self.closed_requested = true;
                    self.hide_timer = None;
                    let _ = ctx.close_window();
                    return;
                }
                // Re-hide a few times right after creation in case WinUI Activate() runs async
                if step < 6 {
                    let delay = match step {
                        1 => 40,
                        2 => 100,
                        3 => 250,
                        4 => 500,
                        _ => 1000,
                    };
                    self.hide_timer = Some(ctx.set_timeout(
                        std::time::Duration::from_millis(delay),
                        KeepAliveMsg::HideTick(step + 1),
                    ));
                } else {
                    self.hide_timer = None;
                }
            }
        }
    }

    fn view(&self, should_close: &bool, ctx: &mut ViewContext<Self>) -> View {
        ctx.window_title("HSuperKeepAliveHost");
        ctx.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::None)
                .minimizable(false)
                .maximizable(false)
                .initial_placement(WindowPlacement {
                    x: -32000,
                    y: -32000,
                    width: 1,
                    height: 1,
                    maximized: false,
                }),
        );
        Self::hide_native_window();
        if *should_close && !self.closed_requested {
            let _ = ctx.sender().send(KeepAliveMsg::HideTick(6));
        }
        Border::new().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_report_includes_key_sections_and_omits_serial_numbers() {
        let report = build_diagnostics();
        assert!(report.contains("H-Super v"));
        assert!(report.contains("Laptop:"));
        assert!(report.contains("CPU:"));
        assert!(report.contains("Power:"));
        assert!(report.contains("Performance:"));
        let lower = report.to_ascii_lowercase();
        assert!(!lower.contains("serialnumber"));
        assert!(!lower.contains("serial number:"));
    }
}
