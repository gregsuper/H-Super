mod home;
mod input_display;
mod metrics;
mod power_cooling;
mod system_tools;

use crate::features::{
    charge_limit, clipboard, custom_binds, devices, display, drivers, hotkeys, keep_awake,
    schedule, touchpad,
};
use crate::hardware::privileged;
use crate::i18n::{t, tf};
use crate::maintenance::{autostart, backup};
use crate::native::{registry, win32};
use crate::reactor::build_diagnostics;
use crate::state::{collect_snapshot, read_appearance, AppSnapshot};
use crate::ui::osd_window;
use crate::ui::widgets::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use windows_reactor::*;

thread_local! {
    static MAIN_SENDER: RefCell<Option<LocalSender<MainMsg>>> = const { RefCell::new(None) };
    static LAST_SCROLL_AT: RefCell<(f64, Option<std::time::Instant>)> =
        const { RefCell::new((0.0, None)) };
}

pub(super) fn is_scrolling_recently() -> bool {
    LAST_SCROLL_AT.with(|s| {
        s.borrow()
            .1
            .is_some_and(|t| t.elapsed() < Duration::from_millis(160))
    })
}

/// Event-driven wakeup for MainWindow when a WMI key or power event changes state (0% idle CPU).
pub fn notify_external_refresh() {
    MAIN_SENDER.with(|s| {
        if let Some(tx) = s.borrow().as_ref() {
            let _ = tx.send(MainMsg::ExternalRefresh);
        }
    });
}

/// Lightweight wakeup for the Metrics page only — avoids rebuilding snapshots, WMI, or tray state.
pub fn notify_metrics_tick() {
    MAIN_SENDER.with(|s| {
        if let Some(tx) = s.borrow().as_ref() {
            let _ = tx.send(MainMsg::MetricsTick);
        }
    });
}

const HOTKEY_PRIMARY_IDS: &[(&str, &str)] = &[
    ("Nothing", "Nothing"),
    ("HSuper", "H-Super"),
    ("Calculator", "Calculator"),
    ("TaskManager", "Task Manager"),
    ("Snipping", "Screen snip"),
    ("ClipboardSidebar", "Clipboard sidebar"),
    ("Settings", "Windows Settings"),
    ("Explorer", "File Explorer"),
    ("BlackCurtain", "Black curtain"),
    ("ExternalOnly", "External display only"),
];

const HOTKEY_EXTRA_IDS: &[(&str, &str)] = &[
    ("ScreenOff", "Turn off screen"),
    ("LockScreen", "Lock screen"),
    ("AlwaysOnTop", "Pin window on top"),
    ("BrightnessUp", "Brightness +"),
    ("BrightnessDown", "Brightness -"),
    ("VolumeUp", "Volume +"),
    ("VolumeDown", "Volume -"),
    ("VolumeMute", "Mute audio"),
    ("PlayPause", "Play / Pause"),
    ("NextTrack", "Next track"),
    ("PreviousTrack", "Previous track"),
    ("WinLock", "Toggle Windows key lock"),
    ("SwitchAudioOutput", "Switch audio output"),
];

fn hotkey_action_label(id: &str) -> String {
    HOTKEY_PRIMARY_IDS
        .iter()
        .chain(HOTKEY_EXTRA_IDS.iter())
        .find(|&&(action, _)| action == id)
        .map(|&(_, label)| t(label))
        .unwrap_or_else(|| t("Nothing"))
}

#[derive(Clone, PartialEq)]
pub struct MainInput {
    pub refresh_seq: u64,
    pub nav_seq: u64,
    pub start_page: Option<String>,
    pub icon_path: PathBuf,
    pub logo_path: PathBuf,
    pub on_refresh: Callback<()>,
    pub on_open_clipboard: Callback<()>,
    pub on_open_uninstall: Callback<()>,
}

#[derive(Clone)]
pub enum MainMsg {
    Navigate(Option<String>),
    TickSensors,
    ExternalRefresh,
    MetricsTick,
    MetricsDeferredTick,
    // Keep awake
    KeepAwakeChoice(usize),
    ToggleKeepScreenOn(bool),
    ToggleKeepAppsActive(bool),
    ToggleRemoteMode(bool),
    ToggleLidAc(bool),
    ToggleLidDc(bool),
    // Charge limit
    ChargePreset(&'static str),
    ChargePresetDone {
        preset: &'static str,
        res: Result<(), String>,
    },
    ToggleChargeOnce(bool),
    ChargeOnceDone(Result<(), String>),
    ToggleChargeTurbo(bool),
    OpenBatteryReport,
    BatteryReportDone(Result<(), String>),
    EnableDpsAndRetryReport,
    EnableDpsRetryDone(Result<(), String>),
    // Power tuning (CPU Turbo Boost, S0->S4 sleep, Battery Saver, Battery Auto-Saver)
    CpuTurboMode(&'static str),
    IgpuMode(&'static str),
    TogglePowerUnlock(bool),
    ToggleAdaptiveBrightness(bool),
    SleepHibernateDc(u32),
    BatterySaverThreshold(u32),
    ToggleAutoSaver(bool),
    ToggleAutoSaverTurbo(bool),
    AutoSaverDimDelta(u32),
    // App Auto-Profiles
    ToggleAppProfiles(bool),
    AddAppProfile,
    AppProfilePicked(Option<String>),
    RemoveAppProfile(String),
    // Fan Noise Diagnostics
    RunFanDiagnostics,
    FanDiagnosticsDone(crate::features::fan_diagnostics::FanDiagnosticsReport),
    ApplyFanDiagFix(String),
    // Keyboard
    KbLight(&'static str),
    KbTimeout(&'static str),
    ToggleKbSchedule(bool),
    KbScheduleStart(Option<usize>),
    KbScheduleEnd(Option<usize>),
    KbScheduleLevel(&'static str),
    ToggleKbOffOnLock(bool),
    ToggleKbOffOnLowBattery(bool),
    // Fn & Hotkeys
    FnMode(&'static str),
    WinLockMode(&'static str),
    ToggleWinLockShortcut(bool),
    HotkeySelect {
        key: &'static str,
        action: &'static str,
    },
    HotkeyChooseProgram(&'static str),
    HotkeyProgramPicked {
        key: &'static str,
        path: Option<String>,
    },
    ToggleHotkeyMore(&'static str),
    ToggleCustomBinds(bool),
    StartCustomBindCapture(Option<usize>),
    CancelCustomBindCapture,
    CustomBindActionChanged {
        index: usize,
        selected: Option<usize>,
    },
    CustomBindProgramPicked {
        index: usize,
        path: Option<String>,
    },
    RemoveCustomBind(usize),
    AddNumpadMediaPack,
    // Touchpad
    TouchpadVibration(&'static str),
    TouchpadPress(&'static str),
    TouchpadBrightnessEdge(bool),
    TouchpadVolumeEdge(bool),
    TouchpadKnuckle(bool),
    TouchpadWindowCorners(bool),
    // Sound
    SetSpatialAudio(bool),
    SetAudioOutput(String),
    CycleAudioOutput,
    SetMicScene(&'static str),
    // Display
    DisplayRateHz(Option<u32>),
    ToggleSkipAutoRateFullscreen(bool),
    ToggleSyncExternalBrightness(bool),
    ExternalMonitorBrightness {
        device_name: String,
        physical_index: usize,
        percent: u32,
    },
    ColorMode(&'static str),
    ToggleNativeWhite(bool),
    ToggleExternalOnly(bool),
    ShowBlackCurtain,
    ToggleDrr(bool),
    ShadowBoost(&'static str),
    EyeCareMode(&'static str),
    PickIccProfile,
    IccProfilePicked(Option<String>),
    ResetIccProfile,
    // Power mode
    PerfMode(&'static str),
    WinPowerMode(&'static str),
    // Graphics (GPU MUX)
    GpuMode(&'static str),
    GpuModeDone(Result<bool, String>),
    // Cooling
    ToggleFanFull(bool),
    ToggleFanClean(bool),
    ToggleCustomCurve(bool),
    FanPreset(&'static str),
    FanCurvePoint {
        idx: usize,
        value: u8,
    },
    // GPU OC & Power Limits
    GpuOcClocks {
        core: i32,
        mem: i32,
    },
    FlushGpuOc,
    GpuOcDone(Result<(), String>),
    ToggleGpuOcBoot(bool),
    GpuPowerLimits {
        tgp: u32,
        temp: u32,
        cpu: u32,
    },
    NvFpsLimit(u32),
    NvPowerMode(&'static str),
    RebootNow,
    // Clipboard
    ToggleClipboard(bool),
    ClipboardSize(u32),
    OpenClipboard,
    ClearClipboard,
    // Drivers
    LoadDrivers,
    ToggleInstalledDrivers,
    DriversDone(Result<drivers::DriverCatalogResult, String>),
    DownloadDriver {
        url: String,
        title: String,
        category: String,
        version: String,
    },
    TickDriverInstall,
    DriverInstallPrepared(Result<(), String>),
    ConfirmDriverInstall,
    DriverExecuteDone(Result<drivers::InstallOutcome, String>),
    CancelDriverInstall,
    BackupDrivers,
    RestoreDrivers,
    RestoreDriversPicked(Option<String>),
    RestoreDriversDone(Result<(usize, bool), String>),
    TickBackup,
    OpenPath(String),
    // System
    ToggleTouchscreen(bool),
    ToggleCamera(bool),
    ToggleMic(bool),
    ToggleTouchpadEnabled(bool),
    ToggleTouchpadMouse(bool),
    ToggleWifi(bool),
    ToggleOsdEnabled(bool),
    ToggleVbs(bool),
    ToggleLidPowerOn(bool),
    PcManagerCompatMode(&'static str),
    ToggleOemServices(bool),
    ToggleQaxServices(bool),
    RebootToUefi,
    ResetGpuDriver,
    ToggleHwinfoExport(bool),
    MetricsCsvFlushChanged(Option<usize>),
    ToggleMetricsRecording,
    MetricsToggleCompact(bool),
    MetricsInterval(u32),
    OpenMetricsFolder,
    ClearMetricsHistory,
    InstallUpdateNow,
    InstallUpdateDone(Result<String, String>),
    BackupSettingsPicked(Option<String>),
    RestoreSettingsPicked(Option<String>),
    LangSelect(&'static str),
    ThemeSelect(&'static str),
    BackdropSelect(&'static str),
    TrayMenuStyle(&'static str),
    OpenTrayCustomize(bool),
    ToggleTrayItem {
        id: &'static str,
        visible: bool,
    },
    SetTrayPlacement {
        id: &'static str,
        placement: crate::ui::tray_menu::TrayPlacement,
    },
    DisableAllBackground,
    ToggleStartup(bool),
    BackupSettings,
    RestoreSettings,
    CopyDiagnostics,
    ToggleUpdateCheck(bool),
    CheckUpdates,
    UpdatesDone(Result<crate::maintenance::updater::ReleaseCheck, String>),
    OpenUpdateRelease,
    OpenRepository,
    PrivDone(&'static str, Result<(), String>),
    OpenUninstall,
}

pub struct MainWindow {
    snap: AppSnapshot,
    page: String,
    last_seq: u64,
    last_nav_seq: u64,
    sensor_timer: Option<ComponentTimer>,
    backup_timer: Option<ComponentTimer>,
    driver_install_timer: Option<ComponentTimer>,
    metrics_defer_timer: Option<ComponentTimer>,
    error: Option<String>,
    info: Option<String>,
    driver_profile: drivers::DriverProfile,
    driver_catalog: Option<drivers::DriverCatalogResult>,
    drivers_loading: bool,
    installed_drivers_expanded: bool,
    drivers_last_failed: bool,
    battery_report_loading: bool,
    battery_report_dps_blocked: bool,
    gpu_switching: bool,
    gpu_power_pending: bool,
    gpu_oc_in_flight: bool,
    gpu_oc_queued: Option<(i32, i32)>,
    gpu_oc_timer: Option<ComponentTimer>,
    gpu_reboot_needed: bool,
    tray_customize_open: bool,
    update_status: Option<String>,
    update_url: Option<String>,
    update_installing: bool,
    fan_diag_loading: bool,
    fan_diag_report: Option<crate::features::fan_diagnostics::FanDiagnosticsReport>,
    hotkey_more_expanded: [bool; 3],
    metrics_compact: bool,
    scroll_ref: ElementRef<ScrollView>,
    _scroll_obs: ElementObservation,
}

impl Drop for MainWindow {
    fn drop(&mut self) {
        custom_binds::cancel_capture();
        MAIN_SENDER.with(|s| *s.borrow_mut() = None);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            win32::trim_working_set();
            win32::set_efficiency_mode(true);
        });
    }
}

impl Component for MainWindow {
    type Input = MainInput;
    type Message = MainMsg;

    fn create(input: &MainInput, ctx: &ComponentContext<Self>) -> Self {
        win32::set_efficiency_mode(false);
        MAIN_SENDER.with(|s| *s.borrow_mut() = Some(ctx.sender()));
        LAST_SCROLL_AT.with(|s| *s.borrow_mut() = (0.0, None));
        let scroll_ref = ElementRef::<ScrollView>::new();
        let _scroll_obs = scroll_ref.observe_view(|metrics| {
            LAST_SCROLL_AT.with(|s| {
                let mut st = s.borrow_mut();
                if (metrics.vertical_offset - st.0).abs() > 0.5 {
                    st.0 = metrics.vertical_offset;
                    st.1 = Some(std::time::Instant::now());
                }
            });
        });
        let sensor_timer = Some(ctx.set_timeout(Duration::from_secs(3), MainMsg::TickSensors));
        let backup_timer = if drivers::is_backup_running() {
            Some(ctx.set_timeout(Duration::from_millis(200), MainMsg::TickBackup))
        } else {
            None
        };
        let driver_install_timer = if drivers::is_install_busy() {
            Some(ctx.set_timeout(Duration::from_millis(150), MainMsg::TickDriverInstall))
        } else {
            None
        };
        let initial_page = input.start_page.clone().unwrap_or_else(|| "home".into());
        let (update_status, update_url) =
            match crate::maintenance::updater::cached_available_update() {
                Some((tag, url)) => (Some(tf("Version {0} is out", &[&tag])), Some(url)),
                None => (None, None),
            };
        let mut this = Self {
            snap: collect_snapshot(true),
            page: initial_page,
            last_seq: input.refresh_seq,
            last_nav_seq: input.nav_seq,
            sensor_timer,
            backup_timer,
            driver_install_timer,
            metrics_defer_timer: None,
            error: None,
            info: None,
            driver_profile: drivers::read_profile(),
            driver_catalog: None,
            drivers_loading: false,
            installed_drivers_expanded: false,
            drivers_last_failed: false,
            battery_report_loading: false,
            battery_report_dps_blocked: false,
            gpu_switching: false,
            gpu_power_pending: false,
            gpu_oc_in_flight: false,
            gpu_oc_queued: None,
            gpu_oc_timer: None,
            gpu_reboot_needed: false,
            tray_customize_open: false,
            update_status,
            update_url,
            update_installing: false,
            fan_diag_loading: false,
            fan_diag_report: None,
            hotkey_more_expanded: [false; 3],
            metrics_compact: true,
            scroll_ref,
            _scroll_obs,
        };
        if this.page == "drivers" {
            this.start_drivers(ctx);
        }
        this
    }

    fn update(&mut self, msg: MainMsg, ctx: &ComponentContext<Self>) {
        if ctx.input().nav_seq != self.last_nav_seq {
            self.last_nav_seq = ctx.input().nav_seq;
            if let Some(p) = &ctx.input().start_page {
                if *p != self.page {
                    self.page = p.clone();
                    if self.page == "drivers"
                        && self.driver_catalog.is_none()
                        && !self.drivers_loading
                    {
                        self.start_drivers(ctx);
                    }
                }
            }
        }
        if ctx.input().refresh_seq != self.last_seq {
            self.last_seq = ctx.input().refresh_seq;
            self.snap = collect_snapshot(false);
        }

        match msg {
            MainMsg::ExternalRefresh => {
                self.snap = collect_snapshot(false);
            }
            MainMsg::MetricsTick => {
                if self.page != "metrics" {
                    return;
                }
                if is_scrolling_recently() {
                    if self.metrics_defer_timer.is_none() {
                        self.metrics_defer_timer =
                            Some(ctx.set_timeout(
                                Duration::from_millis(180),
                                MainMsg::MetricsDeferredTick,
                            ));
                    }
                    return;
                }
                self.metrics_defer_timer = None;
                self.snap.metrics = crate::features::metrics::read_state();
            }
            MainMsg::MetricsDeferredTick => {
                self.metrics_defer_timer = None;
                if self.page != "metrics" {
                    return;
                }
                if is_scrolling_recently() {
                    self.metrics_defer_timer = Some(
                        ctx.set_timeout(Duration::from_millis(120), MainMsg::MetricsDeferredTick),
                    );
                    return;
                }
                self.snap.metrics = crate::features::metrics::read_state();
            }
            MainMsg::Navigate(Some(tag)) => {
                self.page = tag;
                self.error = None;
                self.info = None;
                if self.page == "drivers" && self.driver_catalog.is_none() && !self.drivers_loading
                {
                    self.start_drivers(ctx);
                } else if self.page == "metrics" {
                    self.snap.power = win32::get_power_state();
                    self.snap.sensors = crate::hardware::sensors::read_all();
                    self.snap.metrics = crate::features::metrics::read_state();
                }
            }
            MainMsg::Navigate(None) => {}
            MainMsg::TickSensors => {
                let active_sensor_view = matches!(self.page.as_str(), "home" | "cooling" | "gpu")
                    && win32::is_app_foreground();
                let next_delay = if active_sensor_view {
                    self.snap = collect_snapshot(true);
                    Duration::from_secs(3)
                } else {
                    if !win32::is_app_foreground() {
                        win32::set_efficiency_mode(true);
                        win32::trim_working_set();
                    }
                    Duration::from_secs(10)
                };
                self.sensor_timer = Some(ctx.set_timeout(next_delay, MainMsg::TickSensors));
            }
            MainMsg::PrivDone(action, res) => {
                if action == "gpu-power" {
                    self.gpu_power_pending = false;
                    match res {
                        Ok(()) => {
                            self.error = None;
                            self.snap.gpu_oc = crate::features::gpu_oc::read_state();
                        }
                        Err(e) => {
                            crate::maintenance::logger::warn(&format!(
                                "PrivDone({action}) failed: {e}"
                            ));
                            self.error = Some(t(&e));
                        }
                    }
                    return;
                }
                match res {
                    Ok(()) => self.error = None,
                    Err(e) => {
                        crate::maintenance::logger::warn(&format!(
                            "PrivDone({action}) failed: {e}"
                        ));
                        self.error = Some(t(&e));
                    }
                }
                self.refresh(ctx);
            }
            MainMsg::OpenUninstall => ctx.input().on_open_uninstall.call(()),
            m @ (MainMsg::ToggleLidAc(_)
            | MainMsg::ToggleLidDc(_)
            | MainMsg::ToggleLidPowerOn(_)
            | MainMsg::ChargePreset(_)
            | MainMsg::ChargePresetDone { .. }
            | MainMsg::ToggleChargeOnce(_)
            | MainMsg::ChargeOnceDone(_)
            | MainMsg::ToggleChargeTurbo(_)
            | MainMsg::OpenBatteryReport
            | MainMsg::BatteryReportDone(_)
            | MainMsg::EnableDpsAndRetryReport
            | MainMsg::EnableDpsRetryDone(_)
            | MainMsg::PerfMode(_)
            | MainMsg::WinPowerMode(_)
            | MainMsg::TogglePowerUnlock(_)
            | MainMsg::IgpuMode(_)
            | MainMsg::CpuTurboMode(_)
            | MainMsg::SleepHibernateDc(_)
            | MainMsg::BatterySaverThreshold(_)
            | MainMsg::ToggleAutoSaver(_)
            | MainMsg::ToggleAutoSaverTurbo(_)
            | MainMsg::AutoSaverDimDelta(_)
            | MainMsg::ToggleAppProfiles(_)
            | MainMsg::AddAppProfile
            | MainMsg::AppProfilePicked(_)
            | MainMsg::RemoveAppProfile(_)
            | MainMsg::ToggleFanFull(_)
            | MainMsg::ToggleFanClean(_)
            | MainMsg::ToggleCustomCurve(_)
            | MainMsg::FanPreset(_)
            | MainMsg::FanCurvePoint { .. }
            | MainMsg::RunFanDiagnostics
            | MainMsg::FanDiagnosticsDone(_)
            | MainMsg::ApplyFanDiagFix(_)
            | MainMsg::GpuMode(_)
            | MainMsg::GpuModeDone(_)
            | MainMsg::GpuOcClocks { .. }
            | MainMsg::FlushGpuOc
            | MainMsg::GpuOcDone(_)
            | MainMsg::ToggleGpuOcBoot(_)
            | MainMsg::GpuPowerLimits { .. }
            | MainMsg::NvFpsLimit(_)
            | MainMsg::NvPowerMode(_)
            | MainMsg::ResetGpuDriver
            | MainMsg::RebootNow) => self.handle_power_cooling(m, ctx),
            m @ (MainMsg::KbLight(_)
            | MainMsg::KbTimeout(_)
            | MainMsg::ToggleKbSchedule(_)
            | MainMsg::KbScheduleStart(_)
            | MainMsg::KbScheduleEnd(_)
            | MainMsg::KbScheduleLevel(_)
            | MainMsg::ToggleKbOffOnLock(_)
            | MainMsg::ToggleKbOffOnLowBattery(_)
            | MainMsg::FnMode(_)
            | MainMsg::WinLockMode(_)
            | MainMsg::ToggleWinLockShortcut(_)
            | MainMsg::HotkeySelect { .. }
            | MainMsg::HotkeyChooseProgram(_)
            | MainMsg::HotkeyProgramPicked { .. }
            | MainMsg::ToggleHotkeyMore(_)
            | MainMsg::ToggleCustomBinds(_)
            | MainMsg::StartCustomBindCapture(_)
            | MainMsg::CancelCustomBindCapture
            | MainMsg::CustomBindActionChanged { .. }
            | MainMsg::CustomBindProgramPicked { .. }
            | MainMsg::RemoveCustomBind(_)
            | MainMsg::AddNumpadMediaPack
            | MainMsg::TouchpadVibration(_)
            | MainMsg::TouchpadPress(_)
            | MainMsg::TouchpadBrightnessEdge(_)
            | MainMsg::TouchpadVolumeEdge(_)
            | MainMsg::TouchpadKnuckle(_)
            | MainMsg::TouchpadWindowCorners(_)
            | MainMsg::SetSpatialAudio(_)
            | MainMsg::SetAudioOutput(_)
            | MainMsg::CycleAudioOutput
            | MainMsg::SetMicScene(_)
            | MainMsg::DisplayRateHz(_)
            | MainMsg::ToggleSkipAutoRateFullscreen(_)
            | MainMsg::ToggleSyncExternalBrightness(_)
            | MainMsg::ExternalMonitorBrightness { .. }
            | MainMsg::ColorMode(_)
            | MainMsg::ToggleNativeWhite(_)
            | MainMsg::ToggleAdaptiveBrightness(_)
            | MainMsg::ToggleDrr(_)
            | MainMsg::ShadowBoost(_)
            | MainMsg::EyeCareMode(_)
            | MainMsg::PickIccProfile
            | MainMsg::IccProfilePicked(_)
            | MainMsg::ResetIccProfile
            | MainMsg::ToggleExternalOnly(_)
            | MainMsg::ShowBlackCurtain) => self.handle_input_display(m, ctx),
            m @ (MainMsg::ToggleHwinfoExport(_)
            | MainMsg::MetricsCsvFlushChanged(_)
            | MainMsg::ToggleMetricsRecording
            | MainMsg::MetricsToggleCompact(_)
            | MainMsg::MetricsInterval(_)
            | MainMsg::OpenMetricsFolder
            | MainMsg::ClearMetricsHistory) => self.handle_metrics(m),
            m @ (MainMsg::KeepAwakeChoice(_)
            | MainMsg::ToggleKeepScreenOn(_)
            | MainMsg::ToggleKeepAppsActive(_)
            | MainMsg::ToggleRemoteMode(_)
            | MainMsg::ToggleClipboard(_)
            | MainMsg::ClipboardSize(_)
            | MainMsg::OpenClipboard
            | MainMsg::ClearClipboard
            | MainMsg::LoadDrivers
            | MainMsg::ToggleInstalledDrivers
            | MainMsg::DriversDone(_)
            | MainMsg::DownloadDriver { .. }
            | MainMsg::TickDriverInstall
            | MainMsg::DriverInstallPrepared(_)
            | MainMsg::ConfirmDriverInstall
            | MainMsg::DriverExecuteDone(_)
            | MainMsg::CancelDriverInstall
            | MainMsg::BackupDrivers
            | MainMsg::RestoreDrivers
            | MainMsg::RestoreDriversPicked(_)
            | MainMsg::RestoreDriversDone(_)
            | MainMsg::TickBackup
            | MainMsg::OpenPath(_)
            | MainMsg::ToggleTouchscreen(_)
            | MainMsg::ToggleCamera(_)
            | MainMsg::ToggleMic(_)
            | MainMsg::ToggleTouchpadEnabled(_)
            | MainMsg::ToggleTouchpadMouse(_)
            | MainMsg::ToggleWifi(_)
            | MainMsg::LangSelect(_)
            | MainMsg::ThemeSelect(_)
            | MainMsg::BackdropSelect(_)
            | MainMsg::TrayMenuStyle(_)
            | MainMsg::OpenTrayCustomize(_)
            | MainMsg::ToggleTrayItem { .. }
            | MainMsg::SetTrayPlacement { .. }
            | MainMsg::DisableAllBackground
            | MainMsg::ToggleStartup(_)
            | MainMsg::ToggleOsdEnabled(_)
            | MainMsg::ToggleVbs(_)
            | MainMsg::PcManagerCompatMode(_)
            | MainMsg::ToggleOemServices(_)
            | MainMsg::ToggleQaxServices(_)
            | MainMsg::BackupSettings
            | MainMsg::BackupSettingsPicked(_)
            | MainMsg::RestoreSettings
            | MainMsg::RestoreSettingsPicked(_)
            | MainMsg::CopyDiagnostics
            | MainMsg::ToggleUpdateCheck(_)
            | MainMsg::CheckUpdates
            | MainMsg::UpdatesDone(_)
            | MainMsg::OpenUpdateRelease
            | MainMsg::OpenRepository
            | MainMsg::InstallUpdateNow
            | MainMsg::InstallUpdateDone(_)
            | MainMsg::RebootToUefi) => self.handle_system_tools(m, ctx),
        }
    }

    fn view(&self, input: &MainInput, ctx: &mut ViewContext<Self>) -> View {
        let (_, backdrop, dark) = read_appearance();
        let colors = UiColors::for_mode(dark);

        ctx.window_title("H-Super");
        ctx.window_visuals(
            WindowVisuals::new()
                .icon(input.icon_path.to_string_lossy().as_ref())
                .backdrop(match backdrop.as_str() {
                    "acrylic" => SystemBackdrop::Acrylic,
                    "none" => SystemBackdrop::None,
                    _ => SystemBackdrop::Mica,
                })
                .theme(if dark {
                    WindowTheme::Dark
                } else {
                    WindowTheme::Light
                })
                .initial_placement(crate::ui::osd_window::centered_placement(1000.0, 720.0))
                .constraints(WindowConstraints {
                    min_width: Some(720.0),
                    min_height: Some(500.0),
                    ..Default::default()
                }),
        );

        let nav_items = build_nav_items(&self.snap);
        let page_title = if self.page == "system" {
            t("Settings")
        } else {
            nav_items
                .iter()
                .find(|(id, _, _)| *id == self.page)
                .map(|(_, label, _)| label.clone())
                .unwrap_or_else(|| t("Home§page"))
        };

        let mut menu_views = Vec::new();
        for (id, label, glyph) in nav_items {
            menu_views.push(keyed(
                id,
                NavigationViewItem::new()
                    .tag(id)
                    .content(label)
                    .icon(Icon::font(glyph))
                    .is_selected(self.page == id),
            ));
        }
        let footer_views = vec![keyed(
            "system",
            NavigationViewItem::new()
                .tag("system")
                .content(t("Settings"))
                .icon(Icon::font("\u{E713}"))
                .is_selected(self.page == "system"),
        )];

        let mut page_children: Vec<View> = Vec::new();
        if self.page == "system" && self.tray_customize_open {
            page_children.push(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .children((
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .padding(Thickness::new(4.0, 0.0, 4.0, 2.0))
                            .content(
                                TextBlock::new()
                                    .text(page_title)
                                    .font_size(28.0)
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .foreground(colors.secondary),
                            )
                            .vertical_alignment(VerticalAlignment::Center)
                            .on_click(ctx.message(MainMsg::OpenTrayCustomize(false))),
                        FontIcon::new()
                            .glyph("\u{E76C}")
                            .font_size(14.0)
                            .foreground(colors.tertiary)
                            .vertical_alignment(VerticalAlignment::Center),
                        TextBlock::new()
                            .text(t("Tray menu"))
                            .font_size(28.0)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .vertical_alignment(VerticalAlignment::Center),
                    ))
                    .into(),
            );
            page_children.push(
                TextBlock::new()
                    .text(t("Choose which items appear in the tray context menu."))
                    .font_size(14.0)
                    .foreground(colors.secondary)
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        } else {
            page_children.push(
                TextBlock::new()
                    .text(page_title)
                    .font_size(28.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .into(),
            );
            if let Some(desc) = page_description(&self.page) {
                page_children.push(
                    TextBlock::new()
                        .text(desc)
                        .font_size(14.0)
                        .foreground(colors.secondary)
                        .text_wrapping(TextWrapping::Wrap)
                        .into(),
                );
            }
        }
        let mut banners: Vec<View> = Vec::new();
        if let Some(err) = &self.error {
            banners.push(
                InfoBar::new()
                    .is_open(true)
                    .is_closable(false)
                    .severity(InfoBarSeverity::Error)
                    .message(err.clone())
                    .into(),
            );
        }
        if let Some(info) = &self.info {
            banners.push(
                InfoBar::new()
                    .is_open(true)
                    .is_closable(false)
                    .severity(InfoBarSeverity::Informational)
                    .message(info.clone())
                    .into(),
            );
        }

        let banner_slot: Border = if banners.is_empty() {
            Border::new().grid_row(0)
        } else {
            Border::new()
                .padding(Thickness::new(32.0, 16.0, 32.0, 0.0))
                .grid_row(0)
                .content(StackPanel::new().spacing(8.0).children(banners))
        };

        page_children.extend(self.render_page(ctx, colors));

        let scroll_view = ScrollView::new()
            .element_ref(&self.scroll_ref)
            .content_orientation(ScrollingContentOrientation::Vertical)
            .horizontal_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            .vertical_scroll_bar_visibility(ScrollingScrollBarVisibility::Auto)
            .grid_row(1)
            .content(
                Border::new()
                    .padding(Thickness::new(32.0, 24.0, 32.0, 28.0))
                    .content(StackPanel::new().spacing(16.0).children(page_children)),
            );

        let content = Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .children((banner_slot, scroll_view));

        let pane_icon: View = match Image::new().source_file(&input.logo_path) {
            Ok(img) => img
                .width(24.0)
                .height(24.0)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
            Err(_) => FontIcon::new()
                .glyph("\u{E7F8}")
                .font_size(16.0)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        };

        let pane_header = Border::new()
            .padding(Thickness::new(16.0, 14.0, 16.0, 10.0))
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(12.0)
                    .children((
                        pane_icon,
                        TextBlock::new()
                            .text("H-Super")
                            .font_size(13.0)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .vertical_alignment(VerticalAlignment::Center),
                    )),
            );

        NavigationView::new()
            .pane_display_mode(NavigationViewPaneDisplayMode::Left)
            .is_settings_visible(false)
            .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .is_pane_toggle_button_visible(false)
            .open_pane_length(260.0)
            .pane_header(pane_header)
            .keyed_menu_items(menu_views)
            .keyed_footer_menu_items(footer_views)
            .on_selected_tag_changed(
                ctx.callback(|tag: Option<Rc<str>>| MainMsg::Navigate(tag.map(|s| s.to_string()))),
            )
            .content(content)
            .into()
    }
}

impl MainWindow {
    fn run_priv(&mut self, action: &'static str, arg: &str, ctx: &ComponentContext<Self>) -> bool {
        match privileged::run_action(action, arg, true) {
            Ok(()) => {
                self.error = None;
                self.refresh(ctx);
                true
            }
            Err(e) => {
                self.error = Some(t(&e));
                false
            }
        }
    }

    fn run_priv_async(&mut self, action: &'static str, arg: &str, ctx: &ComponentContext<Self>) {
        self.error = None;
        let arg_owned = arg.to_string();
        let done = ctx.completion();
        std::thread::spawn(move || {
            let res = privileged::run_action(action, &arg_owned, true);
            let _ = done.complete(MainMsg::PrivDone(action, res));
        });
    }

    fn refresh(&mut self, ctx: &ComponentContext<Self>) {
        self.snap = collect_snapshot(false);
        ctx.input().on_refresh.call(());
    }

    fn start_drivers(&mut self, ctx: &ComponentContext<Self>) {
        self.drivers_loading = true;
        let done = ctx.completion();
        std::thread::spawn(move || {
            let res = drivers::fetch_catalog();
            let _ = done.complete(MainMsg::DriversDone(res));
        });
    }

    fn render_page(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let s = &self.snap;
        match self.page.as_str() {
            "home" => self.render_home(ctx, c),
            "awake" => self.render_keep_awake(ctx, c),
            "charge" => self.render_charge(ctx, c),
            "keyboard" => self.render_keyboard(ctx, c),
            "fn" | "hotkeys" => self.render_hotkeys(ctx, c),
            "touchpad" => self.render_touchpad(ctx, c),
            "audio" => self.render_sound(ctx, c),
            "display" => self.render_display(ctx, c),
            "performance" => self.render_power_mode(ctx, c),
            "cooling" => self.render_cooling(ctx, c),
            "gpu" => self.render_gpu(ctx, c),
            "metrics" => self.render_metrics(ctx, c),
            "clipboard" => self.render_clipboard(ctx, c),
            "drivers" => self.render_drivers(ctx, c),
            "system" => self.render_system(ctx, c),
            _ => {
                let _ = s;
                Vec::new()
            }
        }
    }
}

fn build_nav_items(snap: &AppSnapshot) -> Vec<(&'static str, String, &'static str)> {
    let mut items = vec![
        ("home", t("Home§page"), "\u{E80F}"),
        ("performance", t("Power mode"), "\u{EC4A}"),
        ("charge", t("Charge limit"), "\u{E83F}"),
    ];
    if snap.cooling.supported {
        items.push(("cooling", t("Cooling"), "\u{E945}"));
    }
    if snap.gpu_mux.supported {
        items.push(("gpu", t("Graphics"), "\u{F211}"));
    }
    items.extend([
        ("display", t("Display"), "\u{E7F4}"),
        ("keyboard", t("Keyboard"), "\u{E765}"),
        ("hotkeys", t("Keys & Fn"), "\u{E8A7}"),
    ]);
    if snap.touchpad.present {
        items.push(("touchpad", t("Touchpad"), "\u{E962}"));
    }
    items.push(("audio", t("Sound"), "\u{E767}"));
    items.extend([
        ("metrics", t("Metrics"), "\u{E9D9}"),
        ("awake", t("Keep awake"), "\u{EC32}"),
        ("clipboard", t("Clipboard"), "\u{E77F}"),
        ("drivers", t("Drivers"), "\u{E895}"),
    ]);
    items
}

fn page_description(page: &str) -> Option<String> {
    let key = match page {
        "awake" => "Stops the laptop from sleeping, for a while or while you work remotely.",
        "charge" => "Keeps the battery below full, so it ages slower.",
        "keyboard" => "Backlight level, and when it turns off.",
        "fn" | "hotkeys" => {
            "Fn lock and what F10, F11 and F12 open while the top row is set to media keys."
        }
        "touchpad" => "Vibration, press sensitivity, edge gestures and knuckle screenshot.",
        "audio" => "Spatial or stereo sound from the speakers.",
        "display" => "Refresh rate and colors of the built-in screen.",
        "performance" => "Windows power mode and laptop performance mode (Fn+P).",
        "cooling" => "Turbo fan speed and custom temperature-to-fan curve.",
        "gpu" => "Switch between hybrid, smart, integrated and discrete GPU modes.",
        "metrics" => "Live CPU, fan, power and GPU charts without waking a sleeping dGPU.",
        "clipboard" => "Keep text history and open a slide-out sidebar from the right edge.",
        "drivers" => "BIOS and driver updates from manufacturer, and a driver backup.",
        "system" => "System toggles, appearance, tray menu, backups and app info.",
        _ => return None,
    };
    Some(t(key))
}

fn short_name(text: &str) -> String {
    match text.find(['(', ':', '·', '（', '：']) {
        Some(idx) if idx > 0 => text[..idx].trim().to_string(),
        _ => text.trim().to_string(),
    }
}
