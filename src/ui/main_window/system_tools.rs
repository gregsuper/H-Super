use super::*;

impl MainWindow {
    pub(super) fn handle_system_tools(&mut self, msg: MainMsg, ctx: &ComponentContext<Self>) {
        match msg {
            MainMsg::KeepAwakeChoice(idx) => {
                match idx {
                    0 => keep_awake::stop(),
                    1 => {
                        keep_awake::stop();
                        let _ = keep_awake::start(Some(30));
                    }
                    2 => {
                        keep_awake::stop();
                        let _ = keep_awake::start(Some(60));
                    }
                    3 => {
                        keep_awake::stop();
                        let _ = keep_awake::start(Some(120));
                    }
                    4 => {
                        keep_awake::stop();
                        let _ = keep_awake::start(Some(240));
                    }
                    _ => {
                        keep_awake::stop();
                        let _ = keep_awake::start(None);
                    }
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleKeepScreenOn(on) => {
                let _ = keep_awake::set_keep_screen_on(on);
                self.refresh(ctx);
            }
            MainMsg::ToggleKeepAppsActive(on) => {
                let _ = keep_awake::set_keep_apps_active(on);
                self.refresh(ctx);
            }
            MainMsg::ToggleRemoteMode(on) => {
                if on {
                    let _ = keep_awake::start_remote_mode();
                } else {
                    keep_awake::stop();
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleClipboard(on) => {
                let _ = clipboard::set_enabled(on);
                self.refresh(ctx);
            }
            MainMsg::ClipboardSize(v) => {
                let _ = registry::write_hkcu_dword(
                    registry::H_SUPER_KEY,
                    "Clipboard.MaxItems",
                    Some(v),
                );
                self.refresh(ctx);
            }
            MainMsg::OpenClipboard => ctx.input().on_open_clipboard.call(()),
            MainMsg::ClearClipboard => {
                clipboard::clear();
                self.info = Some(t("Clear history"));
            }
            MainMsg::LoadDrivers => self.start_drivers(ctx),
            MainMsg::ToggleInstalledDrivers => {
                self.installed_drivers_expanded = !self.installed_drivers_expanded;
            }
            MainMsg::DriversDone(res) => {
                self.drivers_loading = false;
                match res {
                    Ok(cat) => {
                        let incomplete = cat.offering_code.is_none() || cat.checked_categories == 0;
                        if cat.offering_code.is_none() {
                            self.error = Some(t("HONOR's server didn't respond. Try again later."));
                        }
                        self.drivers_last_failed = incomplete;
                        self.driver_catalog = Some(cat);
                    }
                    Err(e) => {
                        self.drivers_last_failed = true;
                        self.error = Some(e);
                    }
                }
            }
            MainMsg::DownloadDriver {
                url,
                title,
                category,
                version,
            } => {
                self.error = None;
                self.info = None;
                let done = ctx.completion();
                if drivers::start_download_async(url, title, category, version, move |res| {
                    let _ = done.complete(MainMsg::DriverInstallPrepared(res));
                }) {
                    self.driver_install_timer = Some(
                        ctx.set_timeout(Duration::from_millis(150), MainMsg::TickDriverInstall),
                    );
                }
            }
            MainMsg::TickDriverInstall => {
                if drivers::is_install_busy() {
                    self.driver_install_timer = Some(
                        ctx.set_timeout(Duration::from_millis(150), MainMsg::TickDriverInstall),
                    );
                } else {
                    self.driver_install_timer = None;
                }
            }
            MainMsg::DriverInstallPrepared(res) => {
                self.driver_install_timer = None;
                if let Err(e) = res {
                    self.error = Some(e);
                }
            }
            MainMsg::ConfirmDriverInstall => {
                self.error = None;
                self.info = None;
                let done = ctx.completion();
                if drivers::start_confirmed_install_async(move |res| {
                    let _ = done.complete(MainMsg::DriverExecuteDone(res));
                }) {
                    self.driver_install_timer = Some(
                        ctx.set_timeout(Duration::from_millis(150), MainMsg::TickDriverInstall),
                    );
                }
            }
            MainMsg::DriverExecuteDone(res) => {
                self.driver_install_timer = None;
                match res {
                    Ok(drivers::InstallOutcome::LaunchedInstaller(fname)) => {
                        self.error = None;
                        if let Some(cat) = &mut self.driver_catalog {
                            drivers::prune_recorded_packages(cat);
                        }
                        self.info = Some(tf("Installer launched: {0}", &[&fname]));
                    }
                    Ok(drivers::InstallOutcome::InstalledInf {
                        count,
                        reboot_required,
                    }) => {
                        let cs = count.to_string();
                        self.error = None;
                        if let Some(cat) = &mut self.driver_catalog {
                            drivers::prune_recorded_packages(cat);
                        }
                        self.info = Some(if reboot_required {
                            tf(
                                "{0} driver packages installed.\nRestart Windows to finish.",
                                &[&cs],
                            )
                        } else {
                            tf("{0} driver packages installed.", &[&cs])
                        });
                    }
                    Ok(drivers::InstallOutcome::OpenedFolder) => {
                        self.error = None;
                    }
                    Err(e) => {
                        self.info = None;
                        self.error = Some(e);
                    }
                }
            }
            MainMsg::CancelDriverInstall => {
                drivers::clear_install_status();
                self.driver_install_timer = None;
            }
            MainMsg::BackupDrivers => {
                let dir = backup::app_backups_dir().join("Drivers");
                if drivers::start_backup_async(dir) {
                    self.backup_timer =
                        Some(ctx.set_timeout(Duration::from_millis(200), MainMsg::TickBackup));
                }
            }
            MainMsg::RestoreDrivers => {
                let title = t("Choose driver backup folder");
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let picked = win32::pick_folder(&title);
                    let _ = done.complete(MainMsg::RestoreDriversPicked(picked));
                });
            }
            MainMsg::RestoreDriversPicked(Some(folder)) => {
                self.error = None;
                self.info = Some(t("Installing drivers…"));
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = drivers::restore_drivers_from_dir(std::path::Path::new(&folder));
                    let _ = done.complete(MainMsg::RestoreDriversDone(res));
                });
            }
            MainMsg::RestoreDriversPicked(None) => {}
            MainMsg::RestoreDriversDone(res) => match res {
                Ok((count, reboot)) => {
                    let cs = count.to_string();
                    self.error = None;
                    self.info = Some(if reboot {
                        tf(
                            "{0} driver packages installed.\nRestart Windows to finish.",
                            &[&cs],
                        )
                    } else {
                        tf("{0} driver packages installed.", &[&cs])
                    });
                }
                Err(e) => {
                    self.info = None;
                    self.error = Some(e);
                }
            },
            MainMsg::TickBackup => {
                if drivers::is_backup_running() {
                    self.backup_timer =
                        Some(ctx.set_timeout(Duration::from_millis(200), MainMsg::TickBackup));
                } else {
                    self.backup_timer = None;
                }
            }
            MainMsg::OpenPath(path) => {
                let _ = win32::open_shell_target(&path);
            }
            MainMsg::ToggleTouchscreen(on) => {
                self.run_priv("touchscreen-off", if !on { "true" } else { "false" }, ctx);
                osd_window::post_popup(
                    if on {
                        osd_window::PopupIcon::Touchpad
                    } else {
                        osd_window::PopupIcon::TouchpadOff
                    },
                    t(if on {
                        "Touchscreen on"
                    } else {
                        "Touchscreen off"
                    }),
                    None,
                    None,
                );
            }
            MainMsg::ToggleCamera(on) => {
                self.run_priv("camera-off", if !on { "true" } else { "false" }, ctx);
                osd_window::post_popup(
                    if on {
                        osd_window::PopupIcon::Camera
                    } else {
                        osd_window::PopupIcon::CameraOff
                    },
                    t(if on { "Camera on" } else { "Camera off" }),
                    None,
                    None,
                );
            }
            MainMsg::ToggleMic(on) => {
                match devices::set_mic_muted(!on) {
                    Ok(muted) => {
                        osd_window::post_popup(
                            if muted {
                                osd_window::PopupIcon::MicrophoneOff
                            } else {
                                osd_window::PopupIcon::Microphone
                            },
                            t(if muted {
                                "Microphone off"
                            } else {
                                "Microphone on"
                            }),
                            None,
                            None,
                        );
                    }
                    Err(e) => self.error = Some(e),
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleTouchpadEnabled(on) => {
                self.snap.touchpad_enabled = on;
                self.run_priv_async("touchpad-enabled", if on { "true" } else { "false" }, ctx);
                osd_window::post_popup(
                    if on {
                        osd_window::PopupIcon::Touchpad
                    } else {
                        osd_window::PopupIcon::TouchpadOff
                    },
                    t(if on { "Touchpad on" } else { "Touchpad off" }),
                    None,
                    None,
                );
            }
            MainMsg::ToggleTouchpadMouse(disable_with_mouse) => {
                match devices::set_touchpad_disable_with_mouse(disable_with_mouse) {
                    Ok(()) => {
                        self.snap.touchpad_disable_with_mouse = disable_with_mouse;
                        self.snap.touchpad_enabled = devices::is_touchpad_enabled();
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            MainMsg::ToggleWifi(on) => {
                self.snap.wifi_enabled = Some(on);
                self.run_priv_async("wifi-enabled", if on { "true" } else { "false" }, ctx);
                osd_window::post_popup(
                    if on {
                        osd_window::PopupIcon::Wifi
                    } else {
                        osd_window::PopupIcon::WifiOff
                    },
                    if on { t("Wi-Fi on") } else { t("Wi-Fi off") },
                    None,
                    None,
                );
            }
            MainMsg::LangSelect(val) => {
                let _ =
                    registry::write_hkcu_string(registry::H_SUPER_KEY, "App.Language", Some(val));
                self.refresh(ctx);
            }
            MainMsg::ThemeSelect(val) => {
                let _ = crate::state::write_appearance(val, &self.snap.app.backdrop);
                self.refresh(ctx);
            }
            MainMsg::BackdropSelect(val) => {
                let _ = crate::state::write_appearance(&self.snap.app.theme, val);
                self.refresh(ctx);
            }
            MainMsg::TrayMenuStyle(val) => {
                let _ = crate::state::write_tray_menu_style(val);
                self.refresh(ctx);
            }
            MainMsg::OpenTrayCustomize(open) => {
                self.tray_customize_open = open;
            }
            MainMsg::ToggleTrayItem { id, visible } => {
                crate::ui::tray_menu::set_item_visible(id, visible);
                self.refresh(ctx);
            }
            MainMsg::SetTrayPlacement { id, placement } => {
                if crate::ui::tray_menu::item_placement(id) != placement {
                    crate::ui::tray_menu::set_item_placement(id, placement);
                    self.refresh(ctx);
                }
            }
            MainMsg::DisableAllBackground => {
                let _ = crate::features::clipboard::set_enabled(false);
                let _ = crate::features::app_profiles::set_enabled(false);
                schedule::set_enabled(false);
                let _ = crate::features::keyboard_light::set_off_on_lock(false);
                let _ = crate::features::keyboard_light::set_off_on_low_battery(false);
                let _ = crate::features::power_tuning::set_auto_saver(false, false, 0);
                let _ = display::set_auto_rate(false);
                self.error = None;
                self.info = Some(t(
                    "All background triggers disabled. Hardware settings stay manual.",
                ));
                self.refresh(ctx);
            }
            MainMsg::ToggleStartup(on) => {
                if win32::is_elevated() {
                    let _ = autostart::set_enabled(on);
                    self.refresh(ctx);
                } else {
                    self.run_priv("startup-enabled", if on { "true" } else { "false" }, ctx);
                }
            }
            MainMsg::ToggleOsdEnabled(on) => {
                let _ =
                    registry::write_hkcu_flag(registry::H_SUPER_KEY, "App.OsdEnabled", Some(on));
                self.snap.osd_enabled = on;
            }
            MainMsg::ToggleVbs(on) => {
                self.snap.vbs_enabled = on;
                self.run_priv_async("vbs-enabled", if on { "true" } else { "false" }, ctx);
                self.info = Some(t(
                    "Restart Windows for Core Isolation (VBS) changes to take effect.",
                ));
            }
            MainMsg::PcManagerCompatMode(mode) => {
                if let Err(e) = crate::features::pc_manager_compat::set_mode(mode) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleOemServices(on) => {
                self.snap.oem_services_active = on;
                self.run_priv_async("oem-services", if on { "true" } else { "false" }, ctx);
            }
            MainMsg::ToggleQaxServices(on) => {
                self.snap.qax_services_running = on;
                self.run_priv_async("qianxin-services", if on { "true" } else { "false" }, ctx);
            }
            MainMsg::BackupSettings => {
                let title = t("Back up settings");
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let path = win32::pick_save_settings_file(&title, "H-Super settings.txt");
                    let _ = done.complete(MainMsg::BackupSettingsPicked(path));
                });
            }
            MainMsg::BackupSettingsPicked(path_opt) => {
                if let Some(p) = path_opt {
                    match backup::export_to(std::path::Path::new(&p)) {
                        Ok(()) => self.info = Some(p),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            MainMsg::RestoreSettings => {
                let title = t("Restore settings");
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let path = win32::pick_open_settings_file(&title);
                    let _ = done.complete(MainMsg::RestoreSettingsPicked(path));
                });
            }
            MainMsg::RestoreSettingsPicked(path_opt) => {
                if let Some(p) = path_opt {
                    match backup::import_from(std::path::Path::new(&p)) {
                        Ok(n) => {
                            self.info = Some(format!("{} ({n})", t("Restore settings")));
                            self.refresh(ctx);
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            MainMsg::CopyDiagnostics => {
                let diag = build_diagnostics();
                if let Err(e) = clipboard::copy_raw_text(&diag) {
                    self.error = Some(e);
                } else {
                    self.info = Some(t("Copied"));
                }
            }
            MainMsg::ToggleUpdateCheck(on) => {
                let _ =
                    registry::write_hkcu_flag(registry::H_SUPER_KEY, "App.UpdateCheck", Some(on));
                self.refresh(ctx);
            }
            MainMsg::CheckUpdates => {
                self.update_status = Some(t("Checking for updates…"));
                self.update_url = None;
                self.error = None;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = crate::maintenance::updater::check_latest_release();
                    let _ = done.complete(MainMsg::UpdatesDone(res));
                });
            }
            MainMsg::UpdatesDone(res) => match res {
                Ok(info) => {
                    if info.is_newer {
                        self.update_status = Some(tf("Version {0} is out", &[&info.latest_tag]));
                        self.update_url = Some(info.release_url);
                    } else {
                        self.update_status = Some(t("Up to date"));
                        self.update_url = None;
                    }
                }
                Err(e) => {
                    self.update_status = Some(t("The update check didn't finish"));
                    self.update_url = None;
                    self.error = Some(e);
                }
            },
            MainMsg::OpenUpdateRelease => {
                if let Some(url) = &self.update_url {
                    crate::maintenance::updater::open_url(url);
                }
            }
            MainMsg::OpenRepository => {
                crate::maintenance::updater::open_url("https://github.com/gregsuper/H-Super");
            }
            MainMsg::InstallUpdateNow => {
                if !self.update_installing {
                    self.update_installing = true;
                    self.error = None;
                    self.info = Some(t("Downloading and verifying update…"));
                    let done = ctx.completion();
                    std::thread::spawn(move || {
                        let res = crate::maintenance::updater::download_and_apply_update();
                        let _ = done.complete(MainMsg::InstallUpdateDone(res));
                    });
                }
            }
            MainMsg::InstallUpdateDone(res) => {
                self.update_installing = false;
                match res {
                    Ok(tag) => {
                        self.error = None;
                        self.info = Some(tf("Installer launched for {0}.", &[&tag]));
                    }
                    Err(e) => {
                        self.info = None;
                        self.error = Some(e);
                    }
                }
            }
            MainMsg::RebootToUefi => {
                self.run_priv("reboot-uefi", "true", ctx);
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn render_keep_awake(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let ka = &self.snap.keep_awake;
        let remote = ka.remote_mode;
        let awake = ka.active;

        let stay_rows = vec![
            choice_row(
                &t("Off"),
                Some(&t("The laptop sleeps as Windows' power settings say.")),
                !awake,
                c,
                ctx.message(MainMsg::KeepAwakeChoice(0)),
            ),
            choice_row(
                &t("30 minutes"),
                None,
                awake && !remote && ka.chosen_minutes == Some(30),
                c,
                ctx.message(MainMsg::KeepAwakeChoice(1)),
            ),
            choice_row(
                &t("1 hour"),
                None,
                awake && !remote && ka.chosen_minutes == Some(60),
                c,
                ctx.message(MainMsg::KeepAwakeChoice(2)),
            ),
            choice_row(
                &t("2 hours"),
                None,
                awake && !remote && ka.chosen_minutes == Some(120),
                c,
                ctx.message(MainMsg::KeepAwakeChoice(3)),
            ),
            choice_row(
                &t("4 hours"),
                None,
                awake && !remote && ka.chosen_minutes == Some(240),
                c,
                ctx.message(MainMsg::KeepAwakeChoice(4)),
            ),
            choice_row(
                &t("Until turned off"),
                None,
                awake && !remote && ka.chosen_minutes.is_none(),
                c,
                ctx.message(MainMsg::KeepAwakeChoice(5)),
            ),
        ];

        let screen_desc = if remote {
            t("Remote mode turns the screen off: nobody is looking at it.")
        } else {
            t("Off: only the laptop stays awake; the screen still turns off and locks as usual.")
        };

        let while_rows = vec![
            toggle_row(
                None,
                &t("Keep the screen on"),
                Some(&screen_desc),
                ka.keep_screen_on && !remote,
                awake && !remote,
                c,
                ctx.callback(MainMsg::ToggleKeepScreenOn),
            ),
            toggle_row(
                None,
                &t("Stop apps showing you as away"),
                Some(&t("A harmless F15 key press after a minute without input keeps Teams, Slack and others from showing you as away.")),
                ka.keep_apps_active,
                awake,
                c,
                ctx.callback(MainMsg::ToggleKeepAppsActive),
            ),
        ];

        let remote_rows = vec![toggle_row(
            None,
            &t("Remote mode"),
            Some(&t("For work that runs while you're away (a long task, a build, a download): stays awake, turns the screen off and keeps running with the lid closed, on the charger and on battery. Off puts everything back.")),
            remote,
            true,
            c,
            ctx.callback(MainMsg::ToggleRemoteMode),
        )];

        let lid_rows = vec![
            toggle_row(
                None,
                &t("Keep running on the charger"),
                Some(&t("For an external monitor, or remote work at the desk.")),
                self.snap.lid_keep_ac,
                !remote,
                c,
                ctx.callback(MainMsg::ToggleLidAc),
            ),
            toggle_row(
                None,
                &t("Keep running on battery"),
                Some(&t("Careful in a bag: a closed laptop that keeps running gets warm and drains the battery.")),
                self.snap.lid_keep_dc,
                !remote,
                c,
                ctx.callback(MainMsg::ToggleLidDc),
            ),
        ];

        vec![
            section_title(&t("Stay awake")),
            grouped_card_with_dividers(stay_rows, c),
            section_title(&t("While awake")),
            grouped_card_with_dividers(while_rows, c),
            section_title(&t("Away from the laptop")),
            grouped_card_with_dividers(remote_rows, c),
            section_title(&t("When the lid closes")),
            grouped_card_with_dividers(lid_rows, c),
        ]
    }

    pub(super) fn render_clipboard(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let enabled = self.snap.app.clipboard_enabled;
        let max_items = self.snap.app.clipboard_max_items;
        vec![
            grouped_card(vec![action_row(
                None,
                &t("Open sidebar (Ctrl+Alt+V)"),
                Some(&t(
                    "Slides out the clipboard history from the right edge of the screen.",
                )),
                None,
                c,
                ctx.message(MainMsg::OpenClipboard),
            )]),
            grouped_card(vec![toggle_row(
                None,
                &t("Enabled"),
                None,
                enabled,
                true,
                c,
                ctx.callback(MainMsg::ToggleClipboard),
            )]),
            section_title(&t("History size")),
            grouped_card_with_dividers(
                vec![
                    choice_row(
                        &tf("{0} items", &["15"]),
                        None,
                        max_items == 15,
                        c,
                        ctx.message(MainMsg::ClipboardSize(15)),
                    ),
                    choice_row(
                        &tf("{0} items", &["30"]),
                        None,
                        max_items == 30,
                        c,
                        ctx.message(MainMsg::ClipboardSize(30)),
                    ),
                    choice_row(
                        &tf("{0} items", &["50"]),
                        None,
                        max_items == 50,
                        c,
                        ctx.message(MainMsg::ClipboardSize(50)),
                    ),
                ],
                c,
            ),
            grouped_card(vec![action_row(
                None,
                &t("Clear history"),
                None,
                None,
                c,
                ctx.message(MainMsg::ClearClipboard),
            )]),
        ]
    }

    pub(super) fn render_drivers(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let status_sub = format!(
            "{} · BIOS {}",
            self.driver_profile.product_name, self.driver_profile.bios_version
        );

        let mut out = if crate::hardware::vendor::LaptopVendor::detect().is_huawei() {
            vec![grouped_card_with_dividers(
                vec![
                    info_row(
                        Some("\u{E7F8}"),
                        &t("HUAWEI drivers & BIOS"),
                        Some(&status_sub),
                        None,
                        c,
                    ),
                    action_row(
                        Some("\u{E774}"),
                        &t("Open HUAWEI Support"),
                        Some(&t(
                            "Download official MateBook drivers and BIOS from HUAWEI Support.",
                        )),
                        Some(&t("Open website")),
                        c,
                        ctx.message(MainMsg::OpenPath(drivers::huawei_support_url())),
                    ),
                ],
                c,
            )]
        } else {
            let status_title = driver_status_title(
                self.drivers_loading,
                self.driver_catalog.as_ref(),
                self.drivers_last_failed,
            );

            let top_row = if self.drivers_loading {
                info_row(Some("\u{E895}"), &status_title, Some(&status_sub), None, c)
            } else {
                action_row(
                    Some("\u{E73E}"),
                    &status_title,
                    Some(&status_sub),
                    Some(&t("Check again")),
                    c,
                    ctx.message(MainMsg::LoadDrivers),
                )
            };

            let privacy_row = info_row(
                Some("\u{E72E}"),
                &t("What the check sends to manufacturer"),
                Some(&t("Laptop model, BIOS and driver versions, Windows version and language. No serial number or personal data.")),
                None,
                c,
            );

            let mut header_rows = vec![top_row];
            if !self.drivers_loading {
                if self.drivers_last_failed && self.driver_catalog.is_some() {
                    header_rows.push(info_row(
                        Some("\u{E7BA}"),
                        &t("Showing previous result — last check failed"),
                        None,
                        None,
                        c,
                    ));
                }
                if let Some(cat) = &self.driver_catalog {
                    if !cat.failed_categories.is_empty() {
                        let failed_list = cat
                            .failed_categories
                            .iter()
                            .map(|name| drivers::category_name(name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        header_rows.push(info_row(
                            Some("\u{E7BA}"),
                            &t("Some driver categories failed to load"),
                            Some(&tf("Failed categories: {0}", &[&failed_list])),
                            None,
                            c,
                        ));
                    }
                }
            }
            header_rows.push(privacy_row);

            let mut v = vec![grouped_card_with_dividers(header_rows, c)];

            if self.drivers_loading {
                v.push(ProgressBar::new().is_indeterminate(true).into());
            }

            let fmt_mb = |b: u64| -> String { format!("{:.1}", b as f64 / (1024.0 * 1024.0)) };
            let install_st = drivers::install_status();
            let install_busy = matches!(
                install_st,
                drivers::DriverInstallStatus::Downloading { .. }
                    | drivers::DriverInstallStatus::Extracting { .. }
                    | drivers::DriverInstallStatus::Installing { .. }
            );

            match &install_st {
                drivers::DriverInstallStatus::Idle => {}
                drivers::DriverInstallStatus::Downloading {
                    title,
                    downloaded_bytes,
                    total_bytes,
                } => {
                    let (determinate, pct, right_lbl) = match total_bytes {
                        Some(tot) if *tot > 0 => {
                            let p = ((*downloaded_bytes as f64 / *tot as f64) * 100.0)
                                .clamp(0.0, 100.0);
                            let d_s = fmt_mb(*downloaded_bytes);
                            let t_s = fmt_mb(*tot);
                            let lbl = format!(
                                "{}% · {}",
                                p.round() as u32,
                                tf("{0} / {1} MB", &[&d_s, &t_s])
                            );
                            (true, p, lbl)
                        }
                        _ => {
                            let d_s = fmt_mb(*downloaded_bytes);
                            (false, 0.0, tf("{0} MB", &[&d_s]))
                        }
                    };
                    let header = Grid::new()
                        .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(12.0)
                        .children((
                            ProgressRing::new()
                                .width(18.0)
                                .height(18.0)
                                .is_active(true)
                                .is_indeterminate(true)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(0),
                            TextBlock::new()
                                .text(tf("Downloading {0}…", &[title]))
                                .font_size(14.0)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(1),
                            TextBlock::new()
                                .text(right_lbl)
                                .font_size(12.5)
                                .foreground(c.secondary)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(2),
                        ));
                    let bar = if determinate {
                        ProgressBar::new()
                            .minimum(0.0)
                            .maximum(100.0)
                            .value(pct)
                            .is_indeterminate(false)
                    } else {
                        ProgressBar::new().is_indeterminate(true)
                    };
                    let box_view = StackPanel::new()
                        .spacing(10.0)
                        .margin(Thickness::new(18.0, 14.0, 18.0, 14.0))
                        .children((header, bar));
                    v.push(grouped_card(vec![box_view.into()]));
                }
                drivers::DriverInstallStatus::Extracting { title } => {
                    let header = Grid::new()
                        .columns([GridLength::Auto, GridLength::Star(1.0)])
                        .column_spacing(12.0)
                        .children((
                            ProgressRing::new()
                                .width(18.0)
                                .height(18.0)
                                .is_active(true)
                                .is_indeterminate(true)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(0),
                            TextBlock::new()
                                .text(tf("Extracting {0}…", &[title]))
                                .font_size(14.0)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(1),
                        ));
                    let box_view = StackPanel::new()
                        .spacing(10.0)
                        .margin(Thickness::new(18.0, 14.0, 18.0, 14.0))
                        .children((header, ProgressBar::new().is_indeterminate(true)));
                    v.push(grouped_card(vec![box_view.into()]));
                }
                drivers::DriverInstallStatus::ReadyToInstall { title, plan } => {
                    let (detail, show_install_btn) = match &plan.kind {
                        drivers::DriverInstallKind::Executable {
                            exe_path,
                            signed,
                            is_bios,
                        } => {
                            let fname = exe_path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| "setup.exe".into());
                            let msg = if *is_bios {
                                tf(
                                    "BIOS / firmware update: {0}. Plug in your charger and do not turn off the laptop during installation.",
                                    &[&fname],
                                )
                            } else if *signed {
                                tf("Installer ready: {0} (digital signature verified)", &[&fname])
                            } else {
                                tf(
                                    "Installer ready: {0} (unsigned — install only if you trust this package)",
                                    &[&fname],
                                )
                            };
                            (msg, true)
                        }
                        drivers::DriverInstallKind::InfDrivers { inf_count, .. } => {
                            let cs = inf_count.to_string();
                            (
                                tf(
                                    "Extracted {0} driver package(s) (.inf). Ready to install into Windows Driver Store.",
                                    &[&cs],
                                ),
                                true,
                            )
                        }
                        drivers::DriverInstallKind::FolderOnly { .. } => (
                            t("Archive extracted. No automatic installer was detected; open the folder to review the files."),
                            false,
                        ),
                    };

                    let mut btns: Vec<View> = Vec::new();
                    if show_install_btn {
                        btns.push(
                            Button::new()
                                .style(ButtonStyle::Accent)
                                .height(32.0)
                                .content(t("Install"))
                                .on_click(ctx.message(MainMsg::ConfirmDriverInstall))
                                .into(),
                        );
                    }
                    btns.push(
                        Button::new()
                            .style(if show_install_btn {
                                ButtonStyle::Default
                            } else {
                                ButtonStyle::Accent
                            })
                            .height(32.0)
                            .content(t("Open folder"))
                            .on_click(ctx.message(MainMsg::OpenPath(
                                plan.open_dir.to_string_lossy().to_string(),
                            )))
                            .into(),
                    );
                    btns.push(
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .height(32.0)
                            .content(t("Cancel"))
                            .on_click(ctx.message(MainMsg::CancelDriverInstall))
                            .into(),
                    );

                    let confirm_box = StackPanel::new()
                        .spacing(8.0)
                        .margin(Thickness::new(18.0, 14.0, 18.0, 14.0))
                        .children((
                            TextBlock::new()
                                .text(format!("{} — {title}", t("Ready to install")))
                                .font_size(14.5)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text(detail)
                                .font_size(12.5)
                                .foreground(c.secondary)
                                .text_wrapping(TextWrapping::Wrap),
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(8.0)
                                .margin(Thickness::new(0.0, 4.0, 0.0, 0.0))
                                .children(btns),
                        ));
                    v.push(grouped_card(vec![confirm_box.into()]));
                }
                drivers::DriverInstallStatus::Installing { title } => {
                    let header = Grid::new()
                        .columns([GridLength::Auto, GridLength::Star(1.0)])
                        .column_spacing(12.0)
                        .children((
                            ProgressRing::new()
                                .width(18.0)
                                .height(18.0)
                                .is_active(true)
                                .is_indeterminate(true)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(0),
                            TextBlock::new()
                                .text(tf("Installing {0}…", &[title]))
                                .font_size(14.0)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(1),
                        ));
                    let box_view = StackPanel::new()
                        .spacing(10.0)
                        .margin(Thickness::new(18.0, 14.0, 18.0, 14.0))
                        .children((header, ProgressBar::new().is_indeterminate(true)));
                    v.push(grouped_card(vec![box_view.into()]));
                }
            }

            if let Some(cat) = &self.driver_catalog {
                for confirmed in [true, false] {
                    let rows: Vec<View> = cat
                        .packages
                        .iter()
                        .filter(|pkg| {
                            matches!(pkg.action, drivers::PackageAction::Update(_)) == confirmed
                        })
                        .map(|pkg| {
                            let detail = match &pkg.action {
                                drivers::PackageAction::Update(local) => {
                                    tf("Installed {0} · HONOR {1}", &[local, &pkg.version])
                                }
                                drivers::PackageAction::Verify(Some(local)) => tf(
                                    "Driver {0} · HONOR package date {1}",
                                    &[local, &pkg.version],
                                ),
                                drivers::PackageAction::Verify(None) => {
                                    tf("Installed version unknown · HONOR {0}", &[&pkg.version])
                                }
                            };
                            button_row(
                                &drivers::package_name(&pkg.title, &pkg.version),
                                Some(&detail),
                                &t("Get"),
                                !install_busy,
                                c,
                                ctx.message(MainMsg::DownloadDriver {
                                    url: pkg.download_url.clone(),
                                    title: pkg.title.clone(),
                                    category: pkg.category.clone(),
                                    version: pkg.version.clone(),
                                }),
                            )
                        })
                        .collect();
                    if !rows.is_empty() {
                        let label = if confirmed {
                            t("Updates available")
                        } else {
                            t("Check versions manually")
                        };
                        v.push(section_title(&label));
                        v.push(grouped_card_with_dividers(rows, c));
                    }
                }
                if !cat.installed.is_empty() {
                    let newer = cat.installed.iter().filter(|item| item.newer).count();
                    let same = cat.installed.len() - newer;
                    let summary = tf(
                        "Matching versions: {0} · Newer on this PC: {1}",
                        &[&same.to_string(), &newer.to_string()],
                    );
                    let mut rows = vec![spoiler_row(
                        Some("\u{E73E}"),
                        &t("Already installed"),
                        Some(&summary),
                        None,
                        self.installed_drivers_expanded,
                        c,
                        ctx.message(MainMsg::ToggleInstalledDrivers),
                    )];
                    if self.installed_drivers_expanded {
                        for item in &cat.installed {
                            let detail = tf(
                                "Installed {0} · HONOR {1}",
                                &[&item.installed_version, &item.catalog_version],
                            );
                            let status = if item.newer {
                                t("Newer on this PC")
                            } else {
                                t("Up to date")
                            };
                            rows.push(info_row(
                                None,
                                &drivers::package_name(&item.title, &item.catalog_version),
                                Some(&detail),
                                Some(&status),
                                c,
                            ));
                        }
                    }
                    v.push(grouped_card_with_dividers(rows, c));
                }
            }
            v
        };

        out.push(section_title(&t("Backup for a clean reinstall")));
        let backup_card: View = match drivers::backup_status() {
            drivers::DriverBackupStatus::Running {
                exported,
                total,
                current_name,
                eta_seconds: _,
            } => {
                let determinate = total > 0 && exported > 0;
                let pct = if determinate {
                    ((exported as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                let pct_label = if determinate {
                    format!("{}%", pct.round() as u32)
                } else {
                    String::new()
                };

                let detail = if !determinate {
                    t("Preparing driver list…")
                } else {
                    let e_s = exported.to_string();
                    let t_s = total.to_string();
                    let mut parts = vec![tf("{0} of {1}", &[&e_s, &t_s])];
                    if !current_name.is_empty() {
                        parts.push(current_name);
                    }
                    parts.join(" · ")
                };

                let header = Grid::new()
                    .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(12.0)
                    .children((
                        ProgressRing::new()
                            .width(18.0)
                            .height(18.0)
                            .is_active(true)
                            .is_indeterminate(true)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(0),
                        TextBlock::new()
                            .text(t("Backing up drivers…"))
                            .font_size(14.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(1),
                        TextBlock::new()
                            .text(pct_label)
                            .font_size(13.0)
                            .foreground(c.secondary)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(2),
                    ));

                let bar: ProgressBar = if determinate {
                    ProgressBar::new()
                        .minimum(0.0)
                        .maximum(100.0)
                        .value(pct)
                        .is_indeterminate(false)
                } else {
                    ProgressBar::new().is_indeterminate(true)
                };

                let content = StackPanel::new()
                    .spacing(10.0)
                    .margin(Thickness::new(18.0, 14.0, 18.0, 14.0))
                    .children((
                        header,
                        bar,
                        TextBlock::new()
                            .text(detail)
                            .font_size(12.0)
                            .foreground(c.secondary)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                grouped_card(vec![content.into()])
            }
            drivers::DriverBackupStatus::Done { dir, exported } => {
                let count_s = exported.to_string();
                let title = tf("Drivers backed up ({0})", &[&count_s]);
                grouped_card_with_dividers(
                    vec![
                        action_row(
                            Some("\u{E73E}"),
                            &title,
                            Some(&dir),
                            Some(&t("Open folder")),
                            c,
                            ctx.message(MainMsg::OpenPath(dir.clone())),
                        ),
                        action_row(
                            Some("\u{E896}"),
                            &t("Back up drivers"),
                            Some(&t(
                                "Exports all installed third-party drivers to a backup folder.",
                            )),
                            Some(&t("Back up again")),
                            c,
                            ctx.message(MainMsg::BackupDrivers),
                        ),
                        action_row(
                            Some("\u{E898}"),
                            &t("Restore drivers"),
                            Some(&t("Installs backed-up drivers from a folder.")),
                            None,
                            c,
                            ctx.message(MainMsg::RestoreDrivers),
                        ),
                    ],
                    c,
                )
            }
            drivers::DriverBackupStatus::Error(err) => grouped_card_with_dividers(
                vec![
                    info_row(
                        Some("\u{E7BA}"),
                        &t("Driver backup failed"),
                        Some(&err),
                        None,
                        c,
                    ),
                    action_row(
                        Some("\u{E896}"),
                        &t("Back up drivers"),
                        Some(&t(
                            "Exports all installed third-party drivers to a backup folder.",
                        )),
                        Some(&t("Back up again")),
                        c,
                        ctx.message(MainMsg::BackupDrivers),
                    ),
                    action_row(
                        Some("\u{E898}"),
                        &t("Restore drivers"),
                        Some(&t("Installs backed-up drivers from a folder.")),
                        None,
                        c,
                        ctx.message(MainMsg::RestoreDrivers),
                    ),
                ],
                c,
            ),
            drivers::DriverBackupStatus::Idle => grouped_card_with_dividers(
                vec![
                    action_row(
                        Some("\u{E896}"),
                        &t("Back up drivers"),
                        Some(&t(
                            "Exports all installed third-party drivers to a backup folder.",
                        )),
                        None,
                        c,
                        ctx.message(MainMsg::BackupDrivers),
                    ),
                    action_row(
                        Some("\u{E898}"),
                        &t("Restore drivers"),
                        Some(&t("Installs backed-up drivers from a folder.")),
                        None,
                        c,
                        ctx.message(MainMsg::RestoreDrivers),
                    ),
                ],
                c,
            ),
        };
        out.push(backup_card);
        out
    }

    pub(super) fn render_system(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let s = &self.snap;
        if self.tray_customize_open {
            return self.render_tray_customize(ctx, c);
        }
        let mut out = Vec::new();

        // Device section (Touchscreen + Camera)
        let mut device_rows = Vec::new();
        if s.touchscreen_supported {
            device_rows.push(toggle_row(
                None,
                &t("Touchscreen"),
                Some(&t("Turn the touchscreen on or off.")),
                !s.touchscreen_off,
                true,
                c,
                ctx.callback(MainMsg::ToggleTouchscreen),
            ));
        }
        device_rows.push(toggle_row(
            None,
            &t("Camera"),
            None,
            !s.camera_off,
            true,
            c,
            ctx.callback(MainMsg::ToggleCamera),
        ));
        if let Some(mic_muted) = s.mic_muted {
            device_rows.push(toggle_row(
                None,
                &t("Microphone"),
                None,
                !mic_muted,
                true,
                c,
                ctx.callback(MainMsg::ToggleMic),
            ));
        }
        device_rows.push(toggle_row(
            None,
            &t("Touchpad"),
            None,
            s.touchpad_enabled,
            true,
            c,
            ctx.callback(MainMsg::ToggleTouchpadEnabled),
        ));
        device_rows.push(toggle_row(
            None,
            &t("Disable touchpad when mouse is connected"),
            None,
            s.touchpad_disable_with_mouse,
            true,
            c,
            ctx.callback(MainMsg::ToggleTouchpadMouse),
        ));
        if let Some(wifi_on) = s.wifi_enabled {
            device_rows.push(toggle_row(
                None,
                &t("Wi-Fi"),
                Some(&t("Turns the laptop's wireless network adapter on or off.")),
                wifi_on,
                true,
                c,
                ctx.callback(MainMsg::ToggleWifi),
            ));
        }
        if s.lid_power_on_supported {
            device_rows.push(toggle_row(
                None,
                &t("Power on when opening lid"),
                Some(&t("Hardware BIOS setting (GPLO/SPLO): turns the laptop on automatically when you open the lid.")),
                s.lid_power_on_enabled,
                true,
                c,
                ctx.callback(MainMsg::ToggleLidPowerOn),
            ));
        }
        device_rows.push(toggle_row(
            None,
            &t("On-screen popups (OSD)"),
            Some(&t(
                "Show floating pill notifications for hotkeys, power and device toggles.",
            )),
            s.osd_enabled,
            true,
            c,
            ctx.callback(MainMsg::ToggleOsdEnabled),
        ));
        device_rows.push(toggle_row(
            None,
            &t("Core Isolation (VBS)"),
            Some(&t(
                "Turning VBS off can boost gaming FPS by 5–10%. Requires a restart.",
            )),
            s.vbs_enabled,
            true,
            c,
            ctx.callback(MainMsg::ToggleVbs),
        ));
        if !device_rows.is_empty() {
            out.push(section_title(&t("Device")));
            out.push(grouped_card_with_dividers(device_rows, c));
        }

        // Language
        let lang = s.app.language.as_str();
        out.push(section_title(&t("Language")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Same as Windows"),
                    Some(&t(
                        "Russian or Simplified Chinese when Windows uses it, otherwise English.",
                    )),
                    lang == "Auto",
                    c,
                    ctx.message(MainMsg::LangSelect("Auto")),
                ),
                choice_row(
                    "English",
                    None,
                    lang == "English",
                    c,
                    ctx.message(MainMsg::LangSelect("English")),
                ),
                choice_row(
                    "Русский",
                    None,
                    lang == "Russian",
                    c,
                    ctx.message(MainMsg::LangSelect("Russian")),
                ),
                choice_row(
                    "简体中文",
                    None,
                    lang == "Chinese",
                    c,
                    ctx.message(MainMsg::LangSelect("Chinese")),
                ),
            ],
            c,
        ));

        // Tray menu style section
        let tray_style = s.app.tray_menu_style.as_str();
        out.push(section_title(&t("Tray menu")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Large"),
                    Some(&t("Modern menu with larger items.")),
                    tray_style != "standard",
                    c,
                    ctx.message(MainMsg::TrayMenuStyle("large")),
                ),
                choice_row(
                    &t("Standard"),
                    Some(&t("Compact classic Windows context menu.")),
                    tray_style == "standard",
                    c,
                    ctx.message(MainMsg::TrayMenuStyle("standard")),
                ),
                action_row(
                    Some("\u{E713}"),
                    &t("Customize"),
                    Some(&t("Choose which items appear in the tray context menu.")),
                    None,
                    c,
                    ctx.message(MainMsg::OpenTrayCustomize(true)),
                ),
            ],
            c,
        ));

        // Theme section
        let cur_theme = s.app.theme.as_str();
        out.push(section_title(&t("Theme")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Same as Windows"),
                    None,
                    cur_theme == "system",
                    c,
                    ctx.message(MainMsg::ThemeSelect("system")),
                ),
                choice_row(
                    &t("Light"),
                    None,
                    cur_theme == "light",
                    c,
                    ctx.message(MainMsg::ThemeSelect("light")),
                ),
                choice_row(
                    &t("Dark"),
                    None,
                    cur_theme == "dark",
                    c,
                    ctx.message(MainMsg::ThemeSelect("dark")),
                ),
            ],
            c,
        ));

        // Window backdrop section
        let cur_backdrop = s.app.backdrop.as_str();
        out.push(section_title(&t("Window backdrop")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    "Acrylic",
                    Some(&t("Translucent blur behind the window.")),
                    cur_backdrop == "acrylic",
                    c,
                    ctx.message(MainMsg::BackdropSelect("acrylic")),
                ),
                choice_row(
                    "Mica",
                    Some(&t("Windows 11 material tinted by your wallpaper.")),
                    cur_backdrop == "mica",
                    c,
                    ctx.message(MainMsg::BackdropSelect("mica")),
                ),
                choice_row(
                    &t("Solid background"),
                    Some(&t("Opaque background with no blur.")),
                    cur_backdrop == "none",
                    c,
                    ctx.message(MainMsg::BackdropSelect("none")),
                ),
            ],
            c,
        ));

        // PC Manager compatibility section
        let compat = &s.pc_manager_compat;
        let mut compat_rows = vec![
            choice_row(
                &t("Full control"),
                Some(&t("H-Super handles all Fn hotkeys and OSD popups directly.")),
                compat.mode == "full",
                c,
                ctx.message(MainMsg::PcManagerCompatMode("full")),
            ),
            choice_row(
                &t("Auto (coexist with PC Manager)"),
                Some(&t("Yields Fn/OSD handling when HONOR or HUAWEI PC Manager is running, keeping Honor Connect / Huawei Share working.")),
                compat.mode == "auto",
                c,
                ctx.message(MainMsg::PcManagerCompatMode("auto")),
            ),
            choice_row(
                &t("Always yield Fn/OSD"),
                Some(&t("Lets PC Manager handle all Fn hotkeys and OSD popups.")),
                compat.mode == "yield",
                c,
                ctx.message(MainMsg::PcManagerCompatMode("yield")),
            ),
            toggle_row(
                None,
                &t("HONOR / HUAWEI PC Manager background services"),
                Some(&t("Turn off to disable OEM services, scheduled tasks and background processes, or turn on to restore Honor Connect / Huawei Share.")),
                s.oem_services_active,
                true,
                c,
                ctx.callback(MainMsg::ToggleOemServices),
            ),
        ];
        if s.qax_services_installed {
            compat_rows.push(toggle_row(
                None,
                &t("QiAnXin antivirus services (QAXDefender)"),
                Some(&t("Managed separately from PC Manager so you can stop or restore OEM antivirus services on their own.")),
                s.qax_services_running,
                true,
                c,
                ctx.callback(MainMsg::ToggleQaxServices),
            ));
        }
        out.push(section_title(&t("PC Manager compatibility")));
        out.push(grouped_card_with_dividers(compat_rows, c));

        // Service actions
        out.push(section_title(&t("Service tools")));
        out.push(grouped_card_with_dividers(
            vec![
                action_row(
                    Some("\u{E7E8}"),
                    &t("Disable all background activity"),
                    Some(&t("Turns off clipboard history, app auto-profiles, keyboard schedule and battery auto-saver in one click.")),
                    None,
                    c,
                    ctx.message(MainMsg::DisableAllBackground),
                ),
                action_row(
                    Some("\u{E7F4}"),
                    &t("Reset graphics driver"),
                    Some(&t("Sends Win+Ctrl+Shift+B to recover HDMI/USB-C audio or display glitches without rebooting.")),
                    None,
                    c,
                    ctx.message(MainMsg::ResetGpuDriver),
                ),
                action_row(
                    Some("\u{E777}"),
                    &t("Reboot to UEFI firmware"),
                    Some(&t("Restarts the laptop directly into BIOS / UEFI setup.")),
                    None,
                    c,
                    ctx.message(MainMsg::RebootToUefi),
                ),
            ],
            c,
        ));

        // App
        let mut app_rows = vec![
            toggle_row(
                Some("\u{E7E8}"),
                &t("Start with Windows"),
                Some(&t("Opens in the tray when you sign in, with admin rights and no UAC prompt.")),
                s.app.autostart,
                true,
                c,
                ctx.callback(MainMsg::ToggleStartup),
            ),
            action_row(
                Some("\u{E74E}"),
                &t("Back up settings"),
                Some(&t("Saves every choice to a small file, for a Windows reinstall.")),
                None,
                c,
                ctx.message(MainMsg::BackupSettings),
            ),
            action_row(
                Some("\u{E777}"),
                &t("Restore settings"),
                Some(&t("Reads such a file and applies its choices to the laptop.")),
                None,
                c,
                ctx.message(MainMsg::RestoreSettings),
            ),
            action_row(
                Some("\u{E9D9}"),
                &t("Copy diagnostics"),
                Some(&t("Versions, laptop, what works, settings and the end of the log, for a bug report. No serial number; nothing is sent.")),
                None,
                c,
                ctx.message(MainMsg::CopyDiagnostics),
            ),
            toggle_row(
                Some("\u{E895}"),
                &t("Tell me about new versions"),
                Some(&t("Once a week, asks GitHub whether a newer version is out. Sends only the app's version and downloads nothing.")),
                s.app.update_check,
                true,
                c,
                ctx.callback(MainMsg::ToggleUpdateCheck),
            ),
        ];
        if self.update_url.is_some() {
            if let Some(upd) = &self.update_status {
                let upd_btn = if self.update_installing {
                    t("Updating…")
                } else {
                    t("Install update")
                };
                app_rows.push(action_row(
                    Some("\u{E896}"),
                    upd,
                    Some(&t("Downloads HSuper.exe from GitHub, verifies SHA-256, and launches the updater.")),
                    Some(&upd_btn),
                    c,
                    ctx.message(MainMsg::InstallUpdateNow),
                ));
                app_rows.push(action_row(
                    Some("\u{E8A7}"),
                    &t("Open release page"),
                    Some(&t("Opens the release page on GitHub: download the new exe there and run it to update.")),
                    Some(&t("Update")),
                    c,
                    ctx.message(MainMsg::OpenUpdateRelease),
                ));
            }
        } else {
            app_rows.push(action_row(
                Some("\u{E896}"),
                &t("Check again"),
                None,
                self.update_status.as_deref(),
                c,
                ctx.message(MainMsg::CheckUpdates),
            ));
        }
        app_rows.push(info_row(
            Some("\u{E946}"),
            &t("Version"),
            None,
            Some(&s.app.version),
            c,
        ));
        out.push(section_title(&t("App")));
        out.push(grouped_card_with_dividers(app_rows, c));

        // About
        out.push(section_title(&t("About")));
        out.push(grouped_card_with_dividers(
            vec![
                info_row(
                    Some("\u{E946}"),
                    &t("Unofficial software"),
                    Some(&t("Unofficial tool for HONOR & HUAWEI laptops. Not made, endorsed or supported by HONOR or HUAWEI. HONOR, HUAWEI, MagicBook and MateBook are trademarks of their owners.")),
                    None,
                    c,
                ),
                action_row(
                    Some("\u{E734}"),
                    &t("Credits"),
                    Some(&t("Built in pure Rust to replace HONOR & HUAWEI PC Manager's bloatware. Inspired by art14-helper (hrach-gevorgyan) and G-Helper (seerge).")),
                    Some("GitHub"),
                    c,
                    ctx.message(MainMsg::OpenRepository),
                ),
                info_row(
                    Some("\u{E8A5}"),
                    &t("License"),
                    Some(&t("Free software under the GNU General Public License v3: use, study, change and share it; versions you share stay free too. Comes with no warranty.")),
                    None,
                    c,
                ),
            ],
            c,
        ));

        // Uninstall card
        out.push(grouped_card(vec![action_row(
            Some("\u{E74D}"),
            &t("Uninstall"),
            Some(&t(
                "Removes the app with its autostart and settings. You confirm first.",
            )),
            None,
            c,
            ctx.message(MainMsg::OpenUninstall),
        )]));

        out
    }

    pub(super) fn render_tray_customize(
        &self,
        ctx: &mut ViewContext<Self>,
        c: UiColors,
    ) -> Vec<View> {
        use crate::ui::tray_menu::{item_placement, TrayPlacement};
        let s = &self.snap;

        let mut items: Vec<(&'static str, String, &'static str)> = vec![
            ("performance", t("Power mode"), "\u{EC4A}"),
            ("cpu_turbo", t("CPU Turbo Boost"), "\u{E950}"),
            ("charge", t("Charge limit"), "\u{E83F}"),
        ];
        if s.cooling.supported {
            items.push(("cooling", t("Turbo fan"), "\u{E945}"));
        }
        if s.gpu_mux.supported {
            items.push(("gpu", t("Graphics"), "\u{F211}"));
        }
        items.push(("display", t("Display"), "\u{E7F4}"));
        items.push(("shadow_boost", t("Shadow boost"), "\u{E706}"));
        items.push(("black_curtain", t("Black curtain"), "\u{E708}"));
        items.push(("external_only", t("External display only"), "\u{E7F4}"));
        if s.keyboard.supported {
            items.push(("keyboard", t("Keyboard"), "\u{E765}"));
        }
        items.push(("fn", t("Fn lock"), "\u{E72E}"));
        if s.touchpad.present {
            items.push(("touchpad", t("Touchpad"), "\u{E962}"));
        }
        if s.touchscreen_supported {
            items.push(("touchscreen", t("Touchscreen"), "\u{E7C9}"));
        }
        if s.sound.spatial_supported {
            items.push(("sound", t("Sound"), "\u{E767}"));
        }
        items.extend([
            ("keep_awake", t("Keep awake"), "\u{EC32}"),
            ("clipboard", t("Clipboard"), "\u{E77F}"),
            ("drivers", t("Drivers"), "\u{E895}"),
            ("startup", t("Start with Windows"), "\u{E7E8}"),
        ]);

        let choices = vec![t("Main menu"), t("More menu"), t("Hide from menu")];
        let rows: Vec<View> = items
            .into_iter()
            .map(|(id, label, icon)| {
                let cur = item_placement(id);
                let selected = Some(match cur {
                    TrayPlacement::Main => 0,
                    TrayPlacement::More => 1,
                    TrayPlacement::Hidden => 2,
                });
                let title = TextBlock::new()
                    .text(label)
                    .font_size(14.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(1);
                let select = ComboBox::new()
                    .min_width(185.0)
                    .items_source(choices.clone())
                    .selected_index(selected)
                    .on_selection_changed(ctx.callback(move |idx: Option<usize>| {
                        let placement = match idx {
                            Some(1) => TrayPlacement::More,
                            Some(2) => TrayPlacement::Hidden,
                            _ => TrayPlacement::Main,
                        };
                        MainMsg::SetTrayPlacement { id, placement }
                    }))
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(2);

                Border::new()
                    .padding(Thickness::xy(16.0, 10.0))
                    .content(
                        Grid::new()
                            .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                            .column_spacing(12.0)
                            .children((
                                FontIcon::new()
                                    .glyph(icon)
                                    .font_size(16.0)
                                    .foreground(c.secondary)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .grid_column(0),
                                title,
                                select,
                            )),
                    )
                    .into()
            })
            .collect();

        vec![
            grouped_card_with_dividers(rows, c),
            grouped_card(vec![info_row(
                Some("\u{E946}"),
                &t("Items set to More appear inside the collapsible 'More settings' submenu. Settings and Exit are always shown."),
                None,
                None,
                c,
            )]),
        ]
    }
}

fn driver_status_title(
    loading: bool,
    catalog: Option<&drivers::DriverCatalogResult>,
    last_failed: bool,
) -> String {
    if loading {
        t("Checking for updates…")
    } else if last_failed {
        t("Update check incomplete")
    } else if let Some(cat) = catalog {
        let n = cat
            .packages
            .iter()
            .filter(|pkg| matches!(pkg.action, drivers::PackageAction::Update(_)))
            .count();
        if n == 0 && !cat.packages.is_empty() {
            t("Check versions manually")
        } else if n == 0 {
            if cat.offering_code.is_some()
                && cat.checked_categories > 0
                && cat.failed_categories.is_empty()
            {
                t("Everything is up to date")
            } else {
                t("Update check incomplete")
            }
        } else if n == 1 {
            t("1 update available")
        } else {
            let ns = n.to_string();
            tf("{0} updates available", &[&ns])
        }
    } else {
        t("Reading installed drivers…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_pkg(name: &str) -> drivers::DriverPackage {
        drivers::DriverPackage {
            title: name.into(),
            category: "Graphics".into(),
            version: "1.0.0.1".into(),
            action: drivers::PackageAction::Update("1.0.0.0".into()),
            release_date: None,
            download_url: "https://update.platform.hihonorcloud.com/p.exe".into(),
        }
    }

    #[test]
    fn driver_status_title_distinguishes_incomplete_check_from_up_to_date() {
        assert_eq!(
            driver_status_title(true, None, false),
            t("Checking for updates…")
        );
        assert_eq!(
            driver_status_title(false, None, false),
            t("Reading installed drivers…")
        );

        let clean = drivers::DriverCatalogResult {
            installed: Vec::new(),
            offering_code: Some("X".into()),
            packages: Vec::new(),
            checked_categories: 5,
            failed_categories: Vec::new(),
        };
        assert_eq!(
            driver_status_title(false, Some(&clean), false),
            t("Everything is up to date")
        );
        let mut uncertain = clean.clone();
        let mut unknown = dummy_pkg("Unknown");
        unknown.action = drivers::PackageAction::Verify(None);
        uncertain.packages.push(unknown);
        assert_eq!(
            driver_status_title(false, Some(&uncertain), false),
            t("Check versions manually")
        );
        let mut dated = dummy_pkg("Fingerprint");
        dated.action = drivers::PackageAction::Verify(Some("3.4.151.130".into()));
        uncertain.packages.push(dated);
        assert_eq!(
            driver_status_title(false, Some(&uncertain), false),
            t("Check versions manually")
        );
        uncertain.packages.push(dummy_pkg("Known"));
        assert_eq!(
            driver_status_title(false, Some(&uncertain), false),
            t("1 update available")
        );
        // Stale cached result after failed retry must NOT say "Everything is up to date"
        assert_eq!(
            driver_status_title(false, Some(&clean), true),
            t("Update check incomplete")
        );

        // Missing offering_code or 0 checked categories must NOT say "Everything is up to date"
        let missing_offering = drivers::DriverCatalogResult {
            installed: Vec::new(),
            offering_code: None,
            packages: Vec::new(),
            checked_categories: 0,
            failed_categories: Vec::new(),
        };
        assert_eq!(
            driver_status_title(false, Some(&missing_offering), false),
            t("Update check incomplete")
        );
        let zero_checked = drivers::DriverCatalogResult {
            installed: Vec::new(),
            offering_code: Some("X".into()),
            packages: Vec::new(),
            checked_categories: 0,
            failed_categories: Vec::new(),
        };
        assert_eq!(
            driver_status_title(false, Some(&zero_checked), false),
            t("Update check incomplete")
        );

        let incomplete = drivers::DriverCatalogResult {
            installed: Vec::new(),
            offering_code: Some("X".into()),
            packages: Vec::new(),
            checked_categories: 3,
            failed_categories: vec!["Audio".into()],
        };
        assert_eq!(
            driver_status_title(false, Some(&incomplete), false),
            t("Update check incomplete")
        );

        let one = drivers::DriverCatalogResult {
            installed: Vec::new(),
            offering_code: Some("X".into()),
            packages: vec![dummy_pkg("A")],
            checked_categories: 5,
            failed_categories: Vec::new(),
        };
        assert_eq!(
            driver_status_title(false, Some(&one), false),
            t("1 update available")
        );

        let two = drivers::DriverCatalogResult {
            installed: Vec::new(),
            offering_code: Some("X".into()),
            packages: vec![dummy_pkg("A"), dummy_pkg("B")],
            checked_categories: 4,
            failed_categories: vec!["Audio".into()],
        };
        assert_eq!(
            driver_status_title(false, Some(&two), false),
            tf("{0} updates available", &["2"])
        );
    }
}
