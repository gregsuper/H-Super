use super::*;

impl MainWindow {
    fn edit_schedule(
        &mut self,
        ctx: &ComponentContext<Self>,
        edit: impl FnOnce() + Send + 'static,
    ) {
        self.run_control(Probe::Controls, ctx, move || {
            edit();
            schedule::tick();
            Ok(())
        });
    }

    pub(super) fn handle_input_display(&mut self, msg: MainMsg, ctx: &ComponentContext<Self>) {
        match msg {
            MainMsg::KbLight(val) => {
                self.snap.keyboard.current = Some(val.to_string());
                self.run_control(Probe::Controls, ctx, move || {
                    privileged::run_action("keyboard-light", val, true)
                });
            }
            MainMsg::KbTimeout(val) => {
                if let Ok(secs) = val.parse::<u16>() {
                    self.snap.keyboard.idle_seconds = Some(secs);
                }
                self.run_control(Probe::Controls, ctx, move || {
                    privileged::run_action("keyboard-light-timeout", val, true)
                });
            }
            MainMsg::ToggleKbSchedule(on) => {
                self.snap.keyboard.schedule_enabled = on;
                self.edit_schedule(ctx, move || schedule::set_enabled(on));
            }
            MainMsg::KbScheduleStart(Some(h)) => {
                self.snap.keyboard.schedule_start_hour = h as u32;
                self.edit_schedule(ctx, move || schedule::set_start_hour(h as u32));
            }
            MainMsg::KbScheduleStart(None) => {}
            MainMsg::KbScheduleEnd(Some(h)) => {
                self.snap.keyboard.schedule_end_hour = h as u32;
                self.edit_schedule(ctx, move || schedule::set_end_hour(h as u32));
            }
            MainMsg::KbScheduleEnd(None) => {}
            MainMsg::KbScheduleLevel(lvl) => {
                self.snap.keyboard.schedule_level = lvl.into();
                self.edit_schedule(ctx, move || schedule::set_level(lvl));
            }
            MainMsg::ToggleKbOffOnLock(on) => {
                self.snap.keyboard.off_on_lock = on;
                self.run_control(Probe::Controls, ctx, move || {
                    crate::features::keyboard_light::set_off_on_lock(on)
                });
            }
            MainMsg::ToggleKbOffOnLowBattery(on) => {
                self.snap.keyboard.off_on_low_battery = on;
                self.run_control(Probe::Controls, ctx, move || {
                    crate::features::keyboard_light::set_off_on_low_battery(on)
                });
            }
            MainMsg::FnMode(val) => {
                self.snap.keyboard.fn_mode = Some(val.to_string());
                self.run_control(Probe::Controls, ctx, move || {
                    privileged::run_action("fn-mode", val, true)
                });
            }
            MainMsg::WinLockMode(mode) => {
                if let Err(e) = crate::features::win_key_lock::set_mode(mode, false) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleWinLockShortcut(on) => {
                if let Err(e) = crate::features::win_key_lock::set_ctrl_win_shortcut(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::HotkeySelect { key, action } => {
                if let Err(e) = hotkeys::set_hotkey(key, action, None) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::HotkeyChooseProgram(key) => {
                let title = t("Program to open");
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let path = win32::pick_program_file(&title);
                    let _ = done.complete(MainMsg::HotkeyProgramPicked { key, path });
                });
            }
            MainMsg::HotkeyProgramPicked { key, path } => {
                if let Some(p) = path {
                    if let Err(e) = hotkeys::set_hotkey(key, "Custom", Some(&p)) {
                        self.error = Some(e);
                    } else {
                        self.refresh(ctx);
                    }
                }
            }
            MainMsg::ToggleHotkeyMore(key) => {
                let idx = match key {
                    "F10" => 0,
                    "F11" => 1,
                    _ => 2,
                };
                self.hotkey_more_expanded[idx] = !self.hotkey_more_expanded[idx];
            }
            MainMsg::ToggleCustomBinds(on) => {
                custom_binds::cancel_capture();
                if let Err(e) = custom_binds::set_enabled(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                }
            }
            MainMsg::StartCustomBindCapture(target) => {
                self.error = None;
                custom_binds::start_capture(target);
            }
            MainMsg::CancelCustomBindCapture => {
                custom_binds::cancel_capture();
            }
            MainMsg::CustomBindActionChanged { index, selected } => {
                let Some(sel) = selected else {
                    return;
                };
                let all_actions: Vec<&str> = HOTKEY_PRIMARY_IDS
                    .iter()
                    .skip(1)
                    .chain(HOTKEY_EXTRA_IDS.iter())
                    .map(|&(id, _)| id)
                    .chain(std::iter::once("Custom"))
                    .collect();
                let Some(&act) = all_actions.get(sel) else {
                    return;
                };
                if act == "Custom" {
                    let title = t("Program to open");
                    let done = ctx.completion();
                    std::thread::spawn(move || {
                        let path = win32::pick_program_file(&title);
                        let _ = done.complete(MainMsg::CustomBindProgramPicked { index, path });
                    });
                } else if let Err(e) = custom_binds::update_bind_action(index, act, None) {
                    self.error = Some(e);
                }
            }
            MainMsg::CustomBindProgramPicked { index, path } => {
                if let Some(p) = path {
                    if let Err(e) = custom_binds::update_bind_action(index, "Custom", Some(&p)) {
                        self.error = Some(e);
                    }
                }
            }
            MainMsg::RemoveCustomBind(index) => {
                custom_binds::cancel_capture();
                if let Err(e) = custom_binds::remove_bind(index) {
                    self.error = Some(e);
                }
            }
            MainMsg::AddNumpadMediaPack => {
                if let Err(e) = custom_binds::add_numpad_media_pack() {
                    self.error = Some(e);
                } else {
                    self.error = None;
                }
            }
            MainMsg::TouchpadVibration(v) => {
                self.run_control(Probe::Controls, ctx, move || touchpad::set_vibration(v));
            }
            MainMsg::TouchpadPress(v) => {
                if let Err(e) = touchpad::set_press(v) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::TouchpadBrightnessEdge(on) => {
                if let Err(e) = touchpad::set_edge("brightness", on) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::TouchpadVolumeEdge(on) => {
                if let Err(e) = touchpad::set_edge("volume", on) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::TouchpadKnuckle(on) => {
                if let Err(e) = touchpad::set_knuckle_screenshot(on) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::TouchpadWindowCorners(on) => {
                if let Err(e) = touchpad::set_window_corners(on) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::SetSpatialAudio(spatial) => {
                self.run_control(Probe::Audio, ctx, move || {
                    privileged::run_action(
                        "spatial-audio",
                        if spatial { "true" } else { "false" },
                        true,
                    )
                });
            }
            MainMsg::SetAudioOutput(id) => {
                if let Err(e) = crate::features::audio::set_default_output(&id) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::CycleAudioOutput => {
                if let Err(e) = crate::features::audio::cycle_output_device() {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::SetMicScene(scene) => {
                if let Err(e) = crate::features::audio::set_mic_scene(scene) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::DisplayRateHz(opt_hz) => {
                self.run_control(Probe::Panel, ctx, move || match opt_hz {
                    Some(hz) => display::set_refresh_rate(hz),
                    None => display::set_auto_rate(true),
                });
            }
            MainMsg::ToggleSkipAutoRateFullscreen(on) => {
                if let Err(e) = display::set_skip_auto_rate_fullscreen(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleSyncExternalBrightness(on) => {
                if let Err(e) = crate::features::external_display::set_sync_enabled(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ExternalMonitorBrightness {
                device_name,
                physical_index,
                percent,
            } => {
                self.refreshes.begin_write(Probe::External);
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let result = crate::features::external_display::set_brightness(
                        &device_name,
                        physical_index,
                        percent,
                    );
                    let _ =
                        done.complete(MainMsg::BrightnessDone(device_name, physical_index, result));
                });
            }
            MainMsg::BrightnessDone(device_name, physical_index, result) => {
                self.refreshes.end_write(Probe::External);
                match result {
                    Ok(actual) => {
                        self.error = None;
                        if let Some(mon) = self.snap.external_monitors.iter_mut().find(|m| {
                            m.device_name == device_name && m.physical_index == physical_index
                        }) {
                            mon.percent = actual;
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
                if self.page == "display" {
                    self.refreshes.request(Probe::External, true, ctx);
                }
            }
            MainMsg::ColorMode(mode) => {
                self.run_control(Probe::Panel, ctx, move || display::set_color_mode(mode));
            }
            MainMsg::ToggleNativeWhite(on) => {
                self.run_control(Probe::Panel, ctx, move || display::set_native_white(on));
            }
            MainMsg::ToggleAdaptiveBrightness(on) => {
                if let Err(e) = crate::features::power_tuning::set_adaptive_brightness(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleDrr(on) => {
                self.run_control(Probe::Panel, ctx, move || display::set_drr_enabled(on));
            }
            MainMsg::ShadowBoost(level) => {
                self.run_control(Probe::Panel, ctx, move || display::set_shadow_boost(level));
            }
            MainMsg::EyeCareMode(mode) => {
                self.run_control(Probe::Panel, ctx, move || display::set_eye_care(mode));
            }
            MainMsg::PickIccProfile => {
                let title = t("Choose color profile (.icc / .icm)");
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let path = win32::pick_icc_file(&title);
                    let _ = done.complete(MainMsg::IccProfilePicked(path));
                });
            }
            MainMsg::IccProfilePicked(path) => {
                if let Some(p) = path {
                    match display::apply_custom_icc_profile(&p) {
                        Ok(name) => {
                            self.error = None;
                            self.info = Some(tf("Color profile applied: {0}", &[&name]));
                            self.refresh(ctx);
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            MainMsg::ResetIccProfile => {
                if let Err(e) = display::reset_custom_icc_profile() {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleExternalOnly(on) => {
                self.run_control(Probe::Panel, ctx, move || display::set_external_only(on));
            }
            MainMsg::ShowBlackCurtain => {
                crate::reactor::controls::submit(display::show_black_curtain);
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn render_keyboard(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let kb = &self.snap.keyboard;
        let cur = kb.current.as_deref();
        let mut bright_rows = vec![
            choice_row(
                &t("Off"),
                None,
                cur == Some("Off"),
                c,
                ctx.message(MainMsg::KbLight("Off")),
            ),
            choice_row(
                &t("Dim"),
                None,
                cur == Some("Dim"),
                c,
                ctx.message(MainMsg::KbLight("Dim")),
            ),
            choice_row(
                &t("Bright"),
                None,
                cur == Some("Bright"),
                c,
                ctx.message(MainMsg::KbLight("Bright")),
            ),
        ];
        if kb.auto_supported {
            bright_rows.push(choice_row(
                &t("Auto"),
                Some(&t(
                    "Follows the room's light: on in the dark, off in bright light.",
                )),
                cur == Some("Auto"),
                c,
                ctx.message(MainMsg::KbLight("Auto")),
            ));
        }

        let idle_rows = vec![
            choice_row(
                &t("Stay on"),
                None,
                kb.idle_seconds == Some(0),
                c,
                ctx.message(MainMsg::KbTimeout("0")),
            ),
            choice_row(
                &t("After 15 s"),
                None,
                kb.idle_seconds == Some(15),
                c,
                ctx.message(MainMsg::KbTimeout("15")),
            ),
            choice_row(
                &t("After 30 s"),
                None,
                kb.idle_seconds == Some(30),
                c,
                ctx.message(MainMsg::KbTimeout("30")),
            ),
            choice_row(
                &t("After 1 min"),
                None,
                kb.idle_seconds == Some(60),
                c,
                ctx.message(MainMsg::KbTimeout("60")),
            ),
            choice_row(
                &t("After 5 min"),
                None,
                kb.idle_seconds == Some(300),
                c,
                ctx.message(MainMsg::KbTimeout("300")),
            ),
        ];

        let hours: Vec<String> = (0..24).map(|h| format!("{h:02}:00")).collect();
        let sched_rows = vec![
            toggle_row(
                None,
                &t("Enabled"),
                Some(&t("Turns the keyboard light on and off at whole hours.")),
                kb.schedule_enabled,
                true,
                c,
                ctx.callback(MainMsg::ToggleKbSchedule),
            ),
            combo_row(
                &t("Turn on at"),
                hours.clone(),
                Some((kb.schedule_start_hour % 24) as usize),
                ctx.callback(MainMsg::KbScheduleStart),
            ),
            combo_row(
                &t("Turn off at"),
                hours,
                Some((kb.schedule_end_hour % 24) as usize),
                ctx.callback(MainMsg::KbScheduleEnd),
            ),
            choice_row(
                &format!("{}: {}", t("Scheduled brightness"), t("Dim")),
                None,
                kb.schedule_level == "Dim",
                c,
                ctx.message(MainMsg::KbScheduleLevel("Dim")),
            ),
            choice_row(
                &format!("{}: {}", t("Scheduled brightness"), t("Bright")),
                None,
                kb.schedule_level == "Bright",
                c,
                ctx.message(MainMsg::KbScheduleLevel("Bright")),
            ),
        ];

        let mut items = Vec::new();
        if !kb.supported {
            items.push(grouped_card_with_dividers(
                vec![info_row(
                    Some("\u{E7BA}"),
                    &t("Keyboard backlight is controlled by hardware (F3) on this model."),
                    None,
                    None,
                    c,
                )],
                c,
            ));
        }
        items.push(section_title(&t("Brightness")));
        items.push(dimmed_card(bright_rows, kb.supported, c));
        items.push(section_title(&t("Turn off when idle")));
        items.push(dimmed_card(idle_rows, kb.supported, c));
        items.push(section_title(&t("Schedule")));
        items.push(dimmed_card(sched_rows, kb.supported, c));
        let smart_rows = vec![
            toggle_row(
                None,
                &t("Turn off when screen is locked (Win+L)"),
                Some(&t(
                    "Automatically turns off keyboard backlight on lock and restores it on unlock.",
                )),
                kb.off_on_lock,
                kb.supported,
                c,
                ctx.callback(MainMsg::ToggleKbOffOnLock),
            ),
            toggle_row(
                None,
                &t("Turn off on low battery (≤ 20%)"),
                Some(&t(
                    "Saves power when battery drops to 20% or below and restores on AC.",
                )),
                kb.off_on_low_battery,
                kb.supported,
                c,
                ctx.callback(MainMsg::ToggleKbOffOnLowBattery),
            ),
        ];
        items.push(section_title(&t("Smart backlight")));
        items.push(dimmed_card(smart_rows, kb.supported, c));
        items
    }

    pub(super) fn render_hotkeys(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let hk = &self.snap.hotkeys;
        let fn_cur = self.snap.keyboard.fn_mode.as_deref();
        let mut out = vec![
            section_title(&t("Fn lock")),
            grouped_card_with_dividers(
                vec![
                    choice_row(
                        &t("Standard F-keys (F5 = reload)"),
                        Some(&t(
                            "F1-F12 work as F-keys. Hold Fn for volume, brightness and so on.",
                        )),
                        fn_cur == Some("Standard"),
                        c,
                        ctx.message(MainMsg::FnMode("Standard")),
                    ),
                    choice_row(
                        &t("Media keys (F5 = volume)"),
                        Some(&t(
                            "Keys change volume, brightness and so on. Hold Fn for F1-F12.",
                        )),
                        fn_cur == Some("Media"),
                        c,
                        ctx.message(MainMsg::FnMode("Media")),
                    ),
                ],
                c,
            ),
        ];
        let wl = &hk.win_lock;
        out.push(section_title(&t("Windows key (Gaming lock)")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Enabled"),
                    Some(&t("Standard Windows key behavior.")),
                    wl.mode == "normal",
                    c,
                    ctx.message(MainMsg::WinLockMode("normal")),
                ),
                choice_row(
                    &t("Disable single press"),
                    Some(&t("Blocks the Start menu on accidental single taps while keeping Win+Shift+S, Win+G and Win+Tab working.")),
                    wl.mode == "block_standalone",
                    c,
                    ctx.message(MainMsg::WinLockMode("block_standalone")),
                ),
                choice_row(
                    &t("Disable completely"),
                    Some(&t("Blocks both left and right Windows keys in games.")),
                    wl.mode == "block_all",
                    c,
                    ctx.message(MainMsg::WinLockMode("block_all")),
                ),
                toggle_row(
                    None,
                    &t("Toggle with Ctrl + Win"),
                    Some(&t("Lets you toggle Windows key lock without affecting Ctrl+Win+Arrow / D desktop shortcuts.")),
                    wl.ctrl_win_shortcut,
                    true,
                    c,
                    ctx.callback(MainMsg::ToggleWinLockShortcut),
                ),
            ],
            c,
        ));
        for (idx, (key, cur, cmd)) in [
            ("F10", hk.f10_action.as_str(), hk.f10_command.as_deref()),
            ("F11", hk.f11_action.as_str(), hk.f11_command.as_deref()),
            ("F12", hk.f12_action.as_str(), hk.f12_command.as_deref()),
        ]
        .into_iter()
        .enumerate()
        {
            let key_supported = key == "F10" || hk.f11_f12_supported;
            let header = if key == "F11" {
                t("F11 / YOYO")
            } else {
                key.to_string()
            };
            out.push(section_title(&header));
            let mut rows: Vec<View> = Vec::new();
            if !key_supported {
                rows.push(info_row(
                    Some("\u{E7BA}"),
                    &t("Hardware PrtScr / Ins key on this model."),
                    None,
                    None,
                    c,
                ));
            }
            for &(action, label) in HOTKEY_PRIMARY_IDS {
                rows.push(choice_row(
                    &t(label),
                    None,
                    cur == action,
                    c,
                    ctx.message(MainMsg::HotkeySelect { key, action }),
                ));
            }
            let extra_selected_label = HOTKEY_EXTRA_IDS
                .iter()
                .find(|&&(action, _)| cur == action)
                .map(|&(_, label)| t(label));
            let expanded = self.hotkey_more_expanded[idx];
            rows.push(spoiler_row(
                None,
                &t("More actions"),
                Some(&t(
                    "Screen off, lock screen, pin window, brightness and media controls",
                )),
                if expanded {
                    None
                } else {
                    extra_selected_label.as_deref()
                },
                expanded,
                c,
                ctx.message(MainMsg::ToggleHotkeyMore(key)),
            ));
            if expanded {
                for &(action, label) in HOTKEY_EXTRA_IDS {
                    rows.push(choice_row(
                        &t(label),
                        None,
                        cur == action,
                        c,
                        ctx.message(MainMsg::HotkeySelect { key, action }),
                    ));
                }
            }
            let custom_label = if cur == "Custom" {
                if let Some(path) = cmd {
                    let fname = std::path::Path::new(path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.to_string());
                    tf("Program: {0}", &[&fname])
                } else {
                    t("Choose a program…")
                }
            } else {
                t("Choose a program…")
            };
            rows.push(choice_row(
                &custom_label,
                if cur == "Custom" { cmd } else { None },
                cur == "Custom",
                c,
                ctx.message(MainMsg::HotkeyChooseProgram(key)),
            ));
            out.push(dimmed_card(rows, key_supported, c));
        }

        // Custom arbitrary key / Numpad chord interception (up to 10 binds)
        let cb = &hk.custom_binds;
        let mut custom_rows = vec![toggle_row(
            Some("\u{E765}"),
            &t("Intercept custom keys and combinations"),
            Some(&t("Up to 10 shortcuts (including Numpad Del + PgUp / PgDn / Plus). Uses a system keyboard hook only when turned on.")),
            cb.enabled,
            true,
            c,
            ctx.callback(MainMsg::ToggleCustomBinds),
        )];
        if cb.enabled {
            let action_pairs: Vec<(&str, String)> = HOTKEY_PRIMARY_IDS
                .iter()
                .skip(1)
                .chain(HOTKEY_EXTRA_IDS.iter())
                .map(|&(id, lbl)| (id, t(lbl)))
                .chain(std::iter::once(("Custom", t("Choose a program…"))))
                .collect();
            let action_labels_base: Vec<String> =
                action_pairs.iter().map(|(_, l)| l.clone()).collect();

            for (idx, bind) in cb.binds.iter().enumerate() {
                let is_rec_here = cb.capturing && cb.capture_target == Some(idx);
                let combo_label = if is_rec_here {
                    cb.capture_preview
                        .clone()
                        .unwrap_or_else(|| t("Press keys…"))
                } else {
                    custom_binds::format_combo(&bind.modifiers, &bind.trigger)
                };
                let key_btn = Button::new()
                    .style(if is_rec_here {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Default
                    })
                    .min_width(170.0)
                    .height(32.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(0)
                    .content(combo_label)
                    .on_click(ctx.message(if is_rec_here {
                        MainMsg::CancelCustomBindCapture
                    } else {
                        MainMsg::StartCustomBindCapture(Some(idx))
                    }));

                let mut row_labels = action_labels_base.clone();
                if bind.action == "Custom" {
                    if let Some(ref p) = bind.command {
                        if let Some(last) = row_labels.last_mut() {
                            let fname = std::path::Path::new(p)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| p.clone());
                            *last = tf("Program: {0}", &[&fname]);
                        }
                    }
                }
                let sel_idx = action_pairs.iter().position(|(id, _)| *id == bind.action);
                let action_combo = ComboBox::new()
                    .min_width(210.0)
                    .items_source(row_labels)
                    .selected_index(sel_idx)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(1)
                    .on_selection_changed(ctx.callback(move |selected| {
                        MainMsg::CustomBindActionChanged {
                            index: idx,
                            selected,
                        }
                    }));

                let del_btn = Button::new()
                    .style(ButtonStyle::Subtle)
                    .width(36.0)
                    .height(34.0)
                    .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
                    .vertical_alignment(VerticalAlignment::Center)
                    .horizontal_content_alignment(HorizontalAlignment::Center)
                    .grid_column(2)
                    .content(
                        FontIcon::new()
                            .glyph("\u{E74D}")
                            .font_size(14.0)
                            .foreground(c.secondary)
                            .horizontal_alignment(HorizontalAlignment::Center)
                            .vertical_alignment(VerticalAlignment::Center),
                    )
                    .on_click(ctx.message(MainMsg::RemoveCustomBind(idx)));

                custom_rows.push(
                    Border::new()
                        .padding(Thickness::new(18.0, 10.0, 18.0, 10.0))
                        .content(
                            Grid::new()
                                .columns([
                                    GridLength::Star(1.0),
                                    GridLength::Auto,
                                    GridLength::Auto,
                                ])
                                .column_spacing(10.0)
                                .children((key_btn, action_combo, del_btn)),
                        )
                        .into(),
                );
            }

            if cb.capturing && cb.capture_target.is_none() {
                let live_txt = cb
                    .capture_preview
                    .as_deref()
                    .unwrap_or(&t("Press a key or combination (Esc to cancel)…"))
                    .to_string();
                let cancel_btn = Button::new()
                    .style(ButtonStyle::Default)
                    .min_width(96.0)
                    .height(32.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(1)
                    .content(t("Cancel"))
                    .on_click(ctx.message(MainMsg::CancelCustomBindCapture));
                custom_rows.push(
                    Border::new()
                        .padding(Thickness::new(18.0, 12.0, 18.0, 12.0))
                        .content(
                            Grid::new()
                                .columns([GridLength::Star(1.0), GridLength::Auto])
                                .column_spacing(12.0)
                                .children((
                                    TextBlock::new()
                                        .text(live_txt)
                                        .font_size(14.0)
                                        .foreground(c.accent)
                                        .vertical_alignment(VerticalAlignment::Center)
                                        .grid_column(0),
                                    cancel_btn,
                                )),
                        )
                        .into(),
                );
            } else if cb.binds.len() < custom_binds::MAX_CUSTOM_BINDS {
                let count_badge =
                    format!("{} / {}", cb.binds.len(), custom_binds::MAX_CUSTOM_BINDS);
                custom_rows.push(action_row(
                    Some("\u{E710}"),
                    &t("Add shortcut"),
                    Some(&t("Hold 1–2 keys (like Ctrl+Alt or Del Num) and press another key, or tap one key.")),
                    Some(&count_badge),
                    c,
                    ctx.message(MainMsg::StartCustomBindCapture(None)),
                ));
                if cb.binds.is_empty() {
                    custom_rows.push(action_row(
                        Some("\u{E8F1}"),
                        &t("Add Numpad media pack"),
                        Some(&t("Adds Del (Num) + PgUp / PgDn / Plus for next track, previous track, and play / pause.")),
                        None,
                        c,
                        ctx.message(MainMsg::AddNumpadMediaPack),
                    ));
                }
            }
        }
        out.push(section_title(&t("Custom hotkeys")));
        out.push(grouped_card_with_dividers(custom_rows, c));
        out
    }

    pub(super) fn render_touchpad(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let tp = &self.snap.touchpad;
        let vib = tp.vibration.as_deref();
        let press = tp.press_sensitivity.as_deref();
        vec![
            section_title(&t("Vibration")),
            grouped_card_with_dividers(
                vec![
                    choice_row(&t("Soft"), None, vib == Some("Soft"), c, ctx.message(MainMsg::TouchpadVibration("Soft"))),
                    choice_row(&t("Medium"), None, vib == Some("Medium"), c, ctx.message(MainMsg::TouchpadVibration("Medium"))),
                    choice_row(&t("Strong"), None, vib == Some("Strong"), c, ctx.message(MainMsg::TouchpadVibration("Strong"))),
                ],
                c,
            ),
            section_title(&t("Press")),
            grouped_card_with_dividers(
                vec![
                    choice_row(
                        &t("Less sensitive"),
                        Some(&t("A click needs a firmer press.")),
                        press == Some("LessSensitive"),
                        c,
                        ctx.message(MainMsg::TouchpadPress("LessSensitive")),
                    ),
                    choice_row(
                        &t("More sensitive"),
                        Some(&t("A light press is enough to click.")),
                        press == Some("MoreSensitive"),
                        c,
                        ctx.message(MainMsg::TouchpadPress("MoreSensitive")),
                    ),
                ],
                c,
            ),
            section_title(&t("Gestures")),
            grouped_card_with_dividers(
                vec![
                    toggle_row(
                        None,
                        &t("Brightness on the left edge"),
                        Some(&t("Slide one finger up or down along the left edge.")),
                        tp.brightness_edge,
                        true,
                        c,
                        ctx.callback(MainMsg::TouchpadBrightnessEdge),
                    ),
                    toggle_row(
                        None,
                        &t("Volume on the right edge"),
                        Some(&t("Slide one finger up or down along the right edge.")),
                        tp.volume_edge,
                        true,
                        c,
                        ctx.callback(MainMsg::TouchpadVolumeEdge),
                    ),
                    toggle_row(
                        None,
                        &t("Knuckle double-tap takes a screenshot"),
                        Some(&t("Knock twice on the touchpad with a knuckle; the whole screen is saved to Pictures\\Screenshots.")),
                        tp.knuckle_screenshot,
                        true,
                        c,
                        ctx.callback(MainMsg::TouchpadKnuckle),
                    ),
                    toggle_row(
                        None,
                        &t("Top corners minimize or close the window"),
                        Some(&t("Tap the top-left corner of the touchpad to minimize the active window, or top-right to close it.")),
                        tp.window_corners,
                        true,
                        c,
                        ctx.callback(MainMsg::TouchpadWindowCorners),
                    ),
                ],
                c,
            ),
        ]
    }

    pub(super) fn render_sound(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let snd = &self.snap.sound;
        let mut out = Vec::new();

        // Output device switcher
        let mut output_rows: Vec<View> = Vec::new();
        if snd.outputs.is_empty() {
            output_rows.push(info_row(
                Some("\u{E767}"),
                &t("No active audio outputs found."),
                None,
                None,
                c,
            ));
        } else {
            for ep in &snd.outputs {
                let kind_lbl = t(&ep.kind);
                output_rows.push(choice_row(
                    &ep.name,
                    Some(&kind_lbl),
                    ep.is_default,
                    c,
                    ctx.message(MainMsg::SetAudioOutput(ep.id.clone())),
                ));
            }
            if snd.outputs.len() > 1 {
                output_rows.push(action_row(
                    Some("\u{E8AB}"),
                    &t("Cycle audio output"),
                    None,
                    None,
                    c,
                    ctx.message(MainMsg::CycleAudioOutput),
                ));
            }
        }
        out.push(section_title(&t("Audio output")));
        out.push(grouped_card_with_dividers(output_rows, c));

        // Realtek APO Microphone pickup scenes
        if snd.mic_scene_supported {
            let cur_scene = snd.mic_scene.as_deref();
            out.push(section_title(&t("Microphone scene (Realtek)")));
            out.push(grouped_card_with_dividers(
                vec![
                    choice_row(
                        &t("Single person"),
                        Some(&t(
                            "Focuses on the cone in front of the laptop and filters room noise.",
                        )),
                        cur_scene == Some("Single"),
                        c,
                        ctx.message(MainMsg::SetMicScene("Single")),
                    ),
                    choice_row(
                        &t("Group"),
                        Some(&t("360° pickup with uniform noise reduction for meetings.")),
                        cur_scene == Some("Group"),
                        c,
                        ctx.message(MainMsg::SetMicScene("Group")),
                    ),
                    choice_row(
                        &t("Surroundings"),
                        Some(&t(
                            "Turns off noise reduction to capture everything around.",
                        )),
                        cur_scene == Some("Ambient"),
                        c,
                        ctx.message(MainMsg::SetMicScene("Ambient")),
                    ),
                ],
                c,
            ));
        }

        // Spatial vs Stereo
        if snd.spatial_supported {
            let spatial = snd.spatial_audio;
            out.push(section_title(&t("Sound mode")));
            out.push(grouped_card_with_dividers(
                vec![
                    choice_row(
                        &t("Spatial"),
                        Some(&t("Wider, more room-filling sound from the speakers: good for films and games.")),
                        spatial == Some(true),
                        c,
                        ctx.message(MainMsg::SetSpatialAudio(true)),
                    ),
                    choice_row(
                        &t("Stereo"),
                        Some(&t("Plain left and right, as recorded: good for music and calls.")),
                        spatial == Some(false),
                        c,
                        ctx.message(MainMsg::SetSpatialAudio(false)),
                    ),
                ],
                c,
            ));
        }

        out
    }

    pub(super) fn render_display(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let d = &self.snap.display;
        let highest = d.info.as_ref().map(|i| i.highest_hz).unwrap_or(120);
        let cur_hz = d.info.as_ref().and_then(|i| i.current_hz);
        let mut rates = d
            .info
            .as_ref()
            .map(|i| i.available_hz.clone())
            .unwrap_or_default();
        if rates.is_empty() {
            rates = vec![highest, 60];
            rates.sort_unstable_by(|a, b| b.cmp(a));
            rates.dedup();
        }

        let mut rate_rows: Vec<View> = rates
            .iter()
            .map(|&hz| {
                let hzs = hz.to_string();
                let desc = if hz == highest && rates.len() > 1 {
                    Some(tf(
                        "The panel's fastest rate, {0} Hz: the smoothest motion.",
                        &[&hzs],
                    ))
                } else if hz == 60 {
                    Some(t("Uses less battery and runs cooler."))
                } else {
                    None
                };
                choice_row(
                    &tf("{0} Hz", &[&hzs]),
                    desc.as_deref(),
                    !d.auto_rate && cur_hz == Some(hz),
                    c,
                    ctx.message(MainMsg::DisplayRateHz(Some(hz))),
                )
            })
            .collect();

        rate_rows.push(choice_row(
            &t("Auto: max on charger, 60 Hz on battery"),
            Some(&t("Follows the power source, and comes back after sleep.")),
            d.auto_rate,
            c,
            ctx.message(MainMsg::DisplayRateHz(None)),
        ));
        rate_rows.push(toggle_row(
            None,
            &t("Keep current rate in fullscreen apps and games"),
            Some(&t("Skips automatic refresh rate switching while a fullscreen game or video is active.")),
            d.skip_auto_rate_fullscreen,
            d.auto_rate,
            c,
            ctx.callback(MainMsg::ToggleSkipAutoRateFullscreen),
        ));

        let mut out = vec![
            section_title(&t("Refresh rate")),
            grouped_card_with_dividers(rate_rows, c),
        ];

        if !self.snap.external_monitors.is_empty() {
            let mut ext_rows = Vec::new();
            let mut any_ddcci = false;
            for mon in &self.snap.external_monitors {
                if mon.supports_brightness {
                    let pct = mon.percent;
                    any_ddcci = true;
                    let val_str = format!("{pct}%");
                    let dn_dec = mon.device_name.clone();
                    let dn_inc = mon.device_name.clone();
                    let idx = mon.physical_index;
                    ext_rows.push(stepper_row(
                        &mon.display_name,
                        Some(&t("Hardware brightness via DDC/CI.")),
                        &val_str,
                        pct > 0 && !self.refreshes.writing(Probe::External),
                        pct < 100 && !self.refreshes.writing(Probe::External),
                        c,
                        ctx.message(MainMsg::ExternalMonitorBrightness {
                            device_name: dn_dec,
                            physical_index: idx,
                            percent: pct.saturating_sub(10),
                        }),
                        ctx.message(MainMsg::ExternalMonitorBrightness {
                            device_name: dn_inc,
                            physical_index: idx,
                            percent: (pct + 10).min(100),
                        }),
                    ));
                } else {
                    ext_rows.push(info_row(
                        Some("\u{E7F4}"),
                        &mon.display_name,
                        Some(&t("Monitor does not report DDC/CI brightness.")),
                        None,
                        c,
                    ));
                }
            }
            if any_ddcci {
                ext_rows.push(toggle_row(
                    Some("\u{E706}"),
                    &t("Sync brightness with laptop screen"),
                    Some(&t(
                        "Adjusts external monitor brightness together with the built-in display.",
                    )),
                    self.snap.sync_external_brightness,
                    true,
                    c,
                    ctx.callback(MainMsg::ToggleSyncExternalBrightness),
                ));
            }
            out.push(section_title(&t("External monitors (DDC/CI)")));
            out.push(grouped_card_with_dividers(ext_rows, c));
        }

        if self.snap.hdr_active {
            out.push(grouped_card(vec![info_row(
                Some("\u{E946}"),
                &t("Color modes: turn off HDR to use"),
                Some(&t("sRGB and P3 need SDR. Turn HDR off in Windows Settings > Display and the chosen mode returns by itself.")),
                None,
                c,
            )]));
        } else {
            let color_rows = vec![
                choice_row(
                    &t("Native"),
                    Some(&t("Everything the panel can show: the most vivid.")),
                    d.color_mode == "Native",
                    c,
                    ctx.message(MainMsg::ColorMode("Native")),
                ),
                choice_row(
                    "sRGB",
                    Some(&t("Calibrated sRGB: true colors for the web, photos and office work.")),
                    d.color_mode == "sRGB",
                    c,
                    ctx.message(MainMsg::ColorMode("sRGB")),
                ),
                choice_row(
                    "P3",
                    Some(&t("Calibrated Display P3: wide, true colors for photo and video work.")),
                    d.color_mode == "DisplayP3",
                    c,
                    ctx.message(MainMsg::ColorMode("DisplayP3")),
                ),
                choice_row(
                    "Adobe RGB",
                    Some(&t("Calibrated Adobe RGB, the space many photographers edit print work in. The panel covers about 96% of it.")),
                    d.color_mode == "AdobeRGB",
                    c,
                    ctx.message(MainMsg::ColorMode("AdobeRGB")),
                ),
                toggle_row(
                    None,
                    &t("Keep native white"),
                    Some(&t("Calibrated colors with the panel's own cool white instead of a warmer one. Off: standard D65 white, the most accurate.")),
                    d.native_white,
                    true,
                    c,
                    ctx.callback(MainMsg::ToggleNativeWhite),
                ),
            ];
            out.push(section_title(&t("Color mode")));
            if !d.color_supported {
                let mut rows = vec![info_row(
                    Some("\u{E946}"),
                    &t("Color calibration requires Intel graphics driver (Hybrid mode)."),
                    None,
                    None,
                    c,
                )];
                rows.extend(color_rows);
                out.push(dimmed_card(rows, false, c));
            } else {
                out.push(grouped_card_with_dividers(color_rows, c));
            }
        }

        // Screen tools: Black curtain, External-only display, DRR, ALS, Shadow boost, Custom ICC
        let mut screen_tools = vec![
            toggle_row(
                Some("\u{E7F4}"),
                &t("Windows Dynamic Refresh Rate (DRR)"),
                Some(&t("Lets Windows dynamically adjust refresh rate between 60 Hz and max Hz.")),
                d.drr_enabled,
                true,
                c,
                ctx.callback(MainMsg::ToggleDrr),
            ),
            toggle_row(
                Some("\u{E706}"),
                &t("Adaptive brightness (ALS)"),
                Some(&t("Adjusts screen brightness automatically using the ambient light sensor.")),
                self.snap.power_tuning.adaptive_brightness,
                true,
                c,
                ctx.callback(MainMsg::ToggleAdaptiveBrightness),
            ),
            action_row(
                Some("\u{E708}"),
                &t("Black curtain"),
                Some(&t("Turns screen black at 0% brightness without sleep. Press any key or click to exit.")),
                None,
                c,
                ctx.message(MainMsg::ShowBlackCurtain),
            ),
        ];
        if d.external_monitor_connected || d.external_only {
            screen_tools.push(toggle_row(
                Some("\u{E7F4}"),
                &t("External display only"),
                Some(&t(
                    "Turns off the built-in laptop panel while an external monitor is connected.",
                )),
                d.external_only,
                true,
                c,
                ctx.callback(MainMsg::ToggleExternalOnly),
            ));
        }
        out.push(section_title(&t("Screen tools")));
        out.push(grouped_card_with_dividers(screen_tools, c));

        // Eye Care color temperature presets
        out.push(section_title(&t("Eye care")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Off"),
                    None,
                    d.eye_care == "off",
                    c,
                    ctx.message(MainMsg::EyeCareMode("off")),
                ),
                choice_row(
                    &t("Cool"),
                    Some(&t(
                        "Slightly softens blue light while keeping crisp whites.",
                    )),
                    d.eye_care == "cool",
                    c,
                    ctx.message(MainMsg::EyeCareMode("cool")),
                ),
                choice_row(
                    &t("Standard"),
                    Some(&t(
                        "Balanced blue light filter calibrated to HONOR PC Manager.",
                    )),
                    d.eye_care == "standard",
                    c,
                    ctx.message(MainMsg::EyeCareMode("standard")),
                ),
                choice_row(
                    &t("Warm"),
                    Some(&t("Warmer amber tone for comfortable evening reading.")),
                    d.eye_care == "warm",
                    c,
                    ctx.message(MainMsg::EyeCareMode("warm")),
                ),
            ],
            c,
        ));

        // Shooter Shadow Boost
        out.push(section_title(&t("Shadow boost")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Off"),
                    None,
                    d.shadow_boost == "off",
                    c,
                    ctx.message(MainMsg::ShadowBoost("off")),
                ),
                choice_row(
                    &t("Soft"),
                    Some(&t(
                        "Gently lifts dark areas in games without washing out bright highlights.",
                    )),
                    d.shadow_boost == "soft",
                    c,
                    ctx.message(MainMsg::ShadowBoost("soft")),
                ),
                choice_row(
                    &t("Strong"),
                    Some(&t("Stronger shadow visibility for dark shooters.")),
                    d.shadow_boost == "strong",
                    c,
                    ctx.message(MainMsg::ShadowBoost("strong")),
                ),
            ],
            c,
        ));

        // Per-User WCS .icc / .icm color profile (works on Intel/AMD/NVIDIA)
        let mut icc_rows = vec![action_row(
            Some("\u{E790}"),
            &t("Load .icc / .icm profile"),
            Some(&t(
                "Applies a custom per-user Windows color profile on Intel, AMD or NVIDIA.",
            )),
            d.custom_icc_name.as_deref(),
            c,
            ctx.message(MainMsg::PickIccProfile),
        )];
        if d.custom_icc_name.is_some() {
            icc_rows.push(action_row(
                Some("\u{E777}"),
                &t("Remove custom color profile"),
                None,
                None,
                c,
                ctx.message(MainMsg::ResetIccProfile),
            ));
        }
        out.push(section_title(&t("Custom ICC profile")));
        out.push(grouped_card_with_dividers(icc_rows, c));

        out
    }
}
