use super::*;

impl MainWindow {
    fn dispatch_gpu_oc(&mut self, core: i32, mem: i32, ctx: &ComponentContext<Self>) {
        self.gpu_oc_in_flight = true;
        let arg = format!("{core},{mem}");
        let done = ctx.completion();
        std::thread::spawn(move || {
            let res = privileged::run_action("gpu-oc", &arg, true);
            let _ = done.complete(MainMsg::GpuOcDone(res));
        });
    }

    pub(super) fn handle_power_cooling(&mut self, msg: MainMsg, ctx: &ComponentContext<Self>) {
        match msg {
            MainMsg::ToggleLidAc(on) => {
                if let Err(e) = win32::set_lid_keep_running(false, on) {
                    self.error = Some(e);
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleLidDc(on) => {
                if let Err(e) = win32::set_lid_keep_running(true, on) {
                    self.error = Some(e);
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleLidPowerOn(on) => {
                let val = if on { "true" } else { "false" };
                self.run_priv("lid-power-on", val, ctx);
            }
            MainMsg::ChargePreset(preset) => {
                self.refreshes.begin_write(Probe::Controls);
                // Optimistically update UI immediately; BIOS Off preset sleeps 1s in background
                self.snap.charge.current = Some(preset.to_string());
                self.snap.charge.chosen = Some(preset.to_string());
                self.snap.charge.once = false;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = privileged::run_action("charge-limit", preset, true);
                    if res.is_ok() {
                        charge_limit::save_chosen(preset);
                    }
                    let _ = done.complete(MainMsg::ChargePresetDone { preset, res });
                });
            }
            MainMsg::ChargePresetDone { preset: _, res } => {
                self.refreshes.end_write(Probe::Controls);
                if let Err(e) = res {
                    self.error = Some(t(&e));
                } else {
                    self.error = None;
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleChargeOnce(on) => {
                self.refreshes.begin_write(Probe::Controls);
                // Optimistically flip the switch immediately so it never freezes for 2-3s
                self.snap.charge.once = on;
                let pl = win32::get_power_state().plugged_in;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = charge_limit::set_charge_once(on, pl);
                    let _ = done.complete(MainMsg::ChargeOnceDone(res));
                });
            }
            MainMsg::ChargeOnceDone(res) => {
                self.refreshes.end_write(Probe::Controls);
                if let Err(e) = res {
                    self.error = Some(t(&e));
                } else {
                    self.error = None;
                }
                self.refresh(ctx);
            }
            MainMsg::ToggleChargeTurbo(on) => {
                let val = if on { "true" } else { "false" };
                self.run_priv("charge-turbo", val, ctx);
            }
            MainMsg::OpenBatteryReport => {
                if self.battery_report_loading {
                    return;
                }
                self.battery_report_loading = true;
                self.error = None;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = win32::open_battery_report();
                    let _ = done.complete(MainMsg::BatteryReportDone(res));
                });
            }
            MainMsg::BatteryReportDone(res) => {
                self.battery_report_loading = false;
                match res {
                    Ok(()) => {
                        self.battery_report_dps_blocked = false;
                        self.error = None;
                    }
                    Err(e) if e == "DPS_DISABLED" => {
                        self.battery_report_dps_blocked = true;
                        self.error = Some(t(
                            "Diagnostic Policy Service (DPS) is disabled; enable it below to build a battery report.",
                        ));
                    }
                    Err(e) => {
                        self.error = Some(t(&e));
                    }
                }
                self.refresh(ctx);
            }
            MainMsg::EnableDpsAndRetryReport => {
                if self.battery_report_loading {
                    return;
                }
                self.battery_report_loading = true;
                self.error = None;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = privileged::run_action("enable-dps", "true", true)
                        .and_then(|()| win32::open_battery_report());
                    let _ = done.complete(MainMsg::EnableDpsRetryDone(res));
                });
            }
            MainMsg::EnableDpsRetryDone(res) => {
                self.battery_report_loading = false;
                match res {
                    Ok(()) => {
                        self.battery_report_dps_blocked = false;
                        self.error = None;
                    }
                    Err(e) => self.error = Some(t(&e)),
                }
                self.refresh(ctx);
            }
            MainMsg::PerfMode(val) => {
                self.snap.performance.honor_mode = val.to_string();
                self.run_priv_async(Probe::Controls, "performance-mode", val, ctx);
            }
            MainMsg::WinPowerMode(val) => {
                if let Err(e) = win32::set_power_overlay_mode(val) {
                    self.error = Some(e);
                } else {
                    self.refresh(ctx);
                }
            }
            MainMsg::TogglePowerUnlock(on) => {
                let val = if on { "true" } else { "false" };
                self.run_priv("power-unlock", val, ctx);
            }
            MainMsg::IgpuMode(mode) => {
                if let Err(e) = crate::features::power_tuning::set_igpu_mode(mode) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::CpuTurboMode(mode) => {
                if let Err(e) = crate::features::power_tuning::set_turbo_mode(mode) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::SleepHibernateDc(secs) => {
                if let Err(e) = crate::features::power_tuning::set_sleep_hibernate_dc_secs(secs) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::BatterySaverThreshold(pct) => {
                if let Err(e) = crate::features::power_tuning::set_battery_saver_threshold(pct) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleAutoSaver(on) => {
                let pt = &self.snap.power_tuning;
                if let Err(e) = crate::features::power_tuning::set_auto_saver(
                    on,
                    pt.auto_saver_disable_turbo,
                    pt.auto_saver_dim_delta,
                ) {
                    self.error = Some(e);
                } else {
                    self.snap.power_tuning.auto_saver_enabled = on;
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleAutoSaverTurbo(on) => {
                let pt = &self.snap.power_tuning;
                if let Err(e) = crate::features::power_tuning::set_auto_saver(
                    pt.auto_saver_enabled,
                    on,
                    pt.auto_saver_dim_delta,
                ) {
                    self.error = Some(e);
                } else {
                    self.snap.power_tuning.auto_saver_disable_turbo = on;
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::AutoSaverDimDelta(delta) => {
                let pt = &self.snap.power_tuning;
                if let Err(e) = crate::features::power_tuning::set_auto_saver(
                    pt.auto_saver_enabled,
                    pt.auto_saver_disable_turbo,
                    delta,
                ) {
                    self.error = Some(e);
                } else {
                    self.snap.power_tuning.auto_saver_dim_delta = delta;
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleAppProfiles(on) => {
                if let Err(e) = crate::features::app_profiles::set_enabled(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::AddAppProfile => {
                let title = t("Choose a game or app (.exe)");
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let path = win32::pick_program_file(&title);
                    let _ = done.complete(MainMsg::AppProfilePicked(path));
                });
            }
            MainMsg::AppProfilePicked(path) => {
                if let Some(p) = path {
                    let highest_hz = self.snap.display.info.as_ref().map(|i| i.highest_hz);
                    let perf = if self.snap.performance.hunter_supported {
                        Some("Hunter".to_string())
                    } else if self.snap.performance.honor_supported {
                        Some("Performance".to_string())
                    } else {
                        None
                    };
                    let rule = crate::features::app_profiles::AppProfileRule {
                        exe_name: p,
                        performance_mode: perf,
                        turbo_mode: Some("gaming".into()),
                        refresh_hz: highest_hz,
                        color_mode: None,
                    };
                    if let Err(e) = crate::features::app_profiles::upsert_rule(rule) {
                        self.error = Some(e);
                    } else {
                        self.error = None;
                        self.refresh(ctx);
                    }
                }
            }
            MainMsg::RemoveAppProfile(exe) => {
                if let Err(e) = crate::features::app_profiles::remove_rule(&exe) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.refresh(ctx);
                }
            }
            MainMsg::ToggleFanFull(on) => {
                self.snap.cooling.fan_full = on;
                self.run_priv_async(
                    Probe::Controls,
                    "fan-full",
                    if on { "true" } else { "false" },
                    ctx,
                );
                osd_window::post_popup(
                    osd_window::PopupIcon::Info,
                    t(if on { "Turbo fan on" } else { "Turbo fan off" }),
                    None,
                    None,
                );
            }
            MainMsg::ToggleFanClean(on) => {
                self.snap.cooling.fan_clean_active = on;
                self.run_priv_async(
                    Probe::Controls,
                    "fan-clean",
                    if on { "true" } else { "false" },
                    ctx,
                );
            }
            MainMsg::ToggleCustomCurve(on) => {
                self.snap.cooling.custom_curve_enabled = on;
                if on {
                    self.snap.cooling.fan_full = false;
                }
                self.run_priv_async(
                    Probe::Controls,
                    "fan-custom",
                    if on { "true" } else { "false" },
                    ctx,
                );
            }
            MainMsg::FanPreset(preset) => {
                self.snap.cooling.curve_preset = preset.to_string();
                self.snap.cooling.custom_curve_enabled = true;
                self.snap.cooling.fan_full = false;
                self.snap.cooling.curve_cpu = match preset {
                    "quiet" => crate::features::cooling::QUIET_CURVE,
                    "cool" => crate::features::cooling::COOL_CURVE,
                    _ => crate::features::cooling::DEFAULT_CURVE,
                };
                self.run_priv_async(Probe::Controls, "fan-preset", preset, ctx);
            }
            MainMsg::FanCurvePoint { idx, value } => {
                if idx < 10 {
                    let mut pts = self.snap.cooling.curve_cpu;
                    pts[idx] = value;
                    self.snap.cooling.curve_cpu = crate::features::cooling::sanitize_curve(pts);
                    self.snap.cooling.curve_preset = "custom".to_string();
                    let arg = format!("{idx}:{value}");
                    self.run_priv_async(Probe::Controls, "fan-point", &arg, ctx);
                }
            }
            MainMsg::RunFanDiagnostics => {
                if !self.fan_diag_loading {
                    self.fan_diag_loading = true;
                    let done = ctx.completion();
                    std::thread::spawn(move || {
                        let rep = crate::features::fan_diagnostics::run_diagnostics();
                        let _ = done.complete(MainMsg::FanDiagnosticsDone(rep));
                    });
                }
            }
            MainMsg::FanDiagnosticsDone(rep) => {
                self.fan_diag_loading = false;
                self.fan_diag_report = Some(rep);
            }
            MainMsg::ApplyFanDiagFix(fix_id) => {
                if let Err(e) = crate::features::fan_diagnostics::apply_fix(&fix_id) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.info = Some(t("Fix applied."));
                    let done = ctx.completion();
                    std::thread::spawn(move || {
                        let rep = crate::features::fan_diagnostics::run_diagnostics();
                        let _ = done.complete(MainMsg::FanDiagnosticsDone(rep));
                    });
                    self.refresh(ctx);
                }
            }
            MainMsg::GpuMode(mode) => {
                if self.gpu_switching || self.gpu_power_pending {
                    return;
                }
                self.gpu_switching = true;
                self.refreshes.begin_write(Probe::Controls);
                self.error = None;
                self.info = None;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = privileged::apply_gpu_mode(mode);
                    let _ = done.complete(MainMsg::GpuModeDone(res));
                });
            }
            MainMsg::GpuModeDone(res) => {
                self.refreshes.end_write(Probe::Controls);
                self.gpu_switching = false;
                match res {
                    Ok(needs_reboot) => {
                        if needs_reboot {
                            self.gpu_reboot_needed = true;
                            self.info = Some(t("Restart your laptop to apply the graphics mode."));
                        } else {
                            self.gpu_reboot_needed = false;
                        }
                        self.refresh(ctx);
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            MainMsg::GpuOcClocks { core, mem } => {
                if self.gpu_oc_timer.is_none() && !self.gpu_oc_in_flight {
                    self.refreshes.begin_write(Probe::Graphics);
                }
                let c_mhz = core.clamp(
                    crate::features::gpu_oc::CORE_MIN_MHZ,
                    crate::features::gpu_oc::CORE_MAX_MHZ,
                );
                let m_mhz = mem.clamp(
                    crate::features::gpu_oc::MEM_MIN_MHZ,
                    crate::features::gpu_oc::MEM_MAX_MHZ,
                );
                self.error = None;
                self.snap.gpu_oc.core_offset_mhz = c_mhz;
                self.snap.gpu_oc.mem_offset_mhz = m_mhz;
                if self.gpu_oc_in_flight {
                    self.gpu_oc_queued = Some((c_mhz, m_mhz));
                } else {
                    self.gpu_oc_timer =
                        Some(ctx.set_timeout(Duration::from_millis(250), MainMsg::FlushGpuOc));
                }
            }
            MainMsg::FlushGpuOc => {
                self.gpu_oc_timer = None;
                if self.gpu_oc_in_flight {
                    return;
                }
                let core = self.snap.gpu_oc.core_offset_mhz;
                let mem = self.snap.gpu_oc.mem_offset_mhz;
                self.dispatch_gpu_oc(core, mem, ctx);
            }
            MainMsg::GpuOcDone(res) => {
                self.gpu_oc_in_flight = false;
                if let Some((q_core, q_mem)) = self.gpu_oc_queued.take() {
                    self.dispatch_gpu_oc(q_core, q_mem, ctx);
                    return;
                }
                self.refreshes.end_write(Probe::Graphics);
                match res {
                    Ok(()) => self.error = None,
                    Err(e) => {
                        crate::maintenance::logger::warn(&format!("GpuOcDone failed: {e}"));
                        self.error = Some(t(&e));
                        self.refreshes.request(Probe::Graphics, true, ctx);
                    }
                }
            }
            MainMsg::ToggleGpuOcBoot(on) => {
                crate::features::gpu_oc::set_apply_on_boot(on);
                self.snap.gpu_oc.apply_on_boot = on;
                self.refreshes.invalidate_settings(&self.page);
            }
            MainMsg::GpuPowerLimits { tgp, temp, cpu } => {
                if self.gpu_power_pending || self.gpu_switching {
                    return;
                }
                let Some(limits) = self.snap.gpu_oc.power_limits else {
                    self.error = Some(t("Power limits could not be verified for this laptop."));
                    return;
                };
                if let Err(e) = limits.validate(tgp, temp, cpu) {
                    self.error = Some(e);
                    return;
                }
                self.gpu_power_pending = true;
                self.refreshes.begin_write(Probe::Graphics);
                self.error = None;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let result =
                        privileged::run_action("gpu-power", &format!("{tgp},{temp},{cpu}"), true)
                            .map(|()| (tgp, temp, cpu));
                    let _ = done.complete(MainMsg::GpuPowerDone(result));
                });
            }
            MainMsg::GpuPowerDone(result) => {
                self.refreshes.end_write(Probe::Graphics);
                self.gpu_power_pending = false;
                match result {
                    Ok(limits) => {
                        let gpu = &mut self.snap.gpu_oc;
                        (gpu.max_tgp_w, gpu.max_temp_c, gpu.cpu_wattage_w) = limits;
                    }
                    Err(e) => {
                        crate::maintenance::logger::warn(&format!("GPU power limits failed: {e}"));
                        self.error = Some(t(&e));
                    }
                }
            }
            MainMsg::NvFpsLimit(fps) => {
                self.snap.gpu_oc.fps_limit = fps;
                let arg = fps.to_string();
                self.run_priv_async(Probe::Graphics, "nv-fps-limit", &arg, ctx);
            }
            MainMsg::NvPowerMode(mode) => {
                self.snap.gpu_oc.nv_power_mode = mode.to_string();
                self.run_priv_async(Probe::Graphics, "nv-power-mode", mode, ctx);
            }
            MainMsg::ResetGpuDriver => {
                if let Err(e) = win32::reset_gpu_driver() {
                    self.error = Some(e);
                } else {
                    self.info = Some(t("Graphics driver reset triggered (Win+Ctrl+Shift+B)."));
                }
            }
            MainMsg::RebootNow => {
                if let Err(e) = win32::reboot_system() {
                    self.error = Some(e);
                }
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn render_charge(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let s = &self.snap;
        let cur = s.charge.current.as_deref().or(s.charge.chosen.as_deref());
        let presets = vec![
            choice_row(
                &t("Home · 40–70%"),
                Some(&t("Best for a laptop that lives on the charger: the battery stays in its gentlest range.")),
                cur == Some("Home"),
                c,
                ctx.message(MainMsg::ChargePreset("Home")),
            ),
            choice_row(
                &t("Office · 70–90%"),
                Some(&t("More charge for meetings away from the desk, still easier on the battery.")),
                cur == Some("Office"),
                c,
                ctx.message(MainMsg::ChargePreset("Office")),
            ),
            choice_row(
                &t("Travel · 95–100%"),
                Some(&t("Full battery for a day on the road.")),
                cur == Some("Travel"),
                c,
                ctx.message(MainMsg::ChargePreset("Travel")),
            ),
            choice_row(
                &t("Off · always 100%"),
                Some(&t("No limit: the battery charges fully every time.")),
                cur == Some("Off"),
                c,
                ctx.message(MainMsg::ChargePreset("Off")),
            ),
        ];

        let usable_once = s.charge.once
            || matches!(
                s.charge.chosen.as_deref(),
                Some("Home" | "Office" | "Travel")
            );
        let once_desc = if usable_once {
            t("A full battery this one time, for a trip. The limit comes back by itself when you unplug.")
        } else {
            t("Pick Home, Office or Travel first: this charges fully once, then goes back to that limit.")
        };

        let mut bat_rows = Vec::new();
        if let Some(bh) = &s.battery_health {
            let full_wh = format!("{:.1}", bh.full_mwh as f64 / 1000.0);
            let des_wh = format!("{:.1}", bh.designed_mwh as f64 / 1000.0);
            let mut detail = tf(
                "{0:0.0} Wh at full charge of {1:0.0} Wh designed",
                &[&full_wh, &des_wh],
            );
            if let Some(cycles) = bh.cycles {
                let cs = cycles.to_string();
                detail.push_str(&tf("; {0} charge cycles", &[&cs]));
            }
            let pct_str = format!("{}%", bh.health_percent);
            bat_rows.push(info_row(
                Some("\u{EB51}"),
                &t("Battery health"),
                Some(&detail),
                Some(&pct_str),
                c,
            ));
        }
        if self.battery_report_loading {
            bat_rows.push(info_row(
                Some("\u{E9F9}"),
                &t("Battery report"),
                Some(&t("This takes a few seconds.")),
                None,
                c,
            ));
        } else {
            bat_rows.push(action_row(
                Some("\u{E9F9}"),
                &t("Battery report"),
                Some(&t("Windows' detailed history: capacity over time, recent use and battery life, in the browser.")),
                None,
                c,
                ctx.message(MainMsg::OpenBatteryReport),
            ));
            if s.dps_disabled || self.battery_report_dps_blocked {
                bat_rows.push(action_row(
                    Some("\u{E7BA}"),
                    &t("Enable Diagnostics service and retry"),
                    Some(&t("Diagnostic Policy Service (DPS) is disabled; Windows needs it to build a battery report.")),
                    None,
                    c,
                    ctx.message(MainMsg::EnableDpsAndRetryReport),
                ));
            }
        }

        let mut charge_extras = vec![toggle_row(
            None,
            &t("Charge to 100% once"),
            Some(&once_desc),
            s.charge.once,
            usable_once,
            c,
            ctx.callback(MainMsg::ToggleChargeOnce),
        )];
        if s.charge.turbo_supported {
            charge_extras.push(toggle_row(
                None,
                &t("Charge Turbo"),
                Some(&t(
                    "Faster charging when supported by BIOS; generates extra heat.",
                )),
                s.charge.turbo_enabled,
                true,
                c,
                ctx.callback(MainMsg::ToggleChargeTurbo),
            ));
        }

        let pt = &s.power_tuning;
        let sleep_rows = vec![
            choice_row(
                &t("Off"),
                None,
                pt.sleep_hibernate_dc_secs == 0,
                c,
                ctx.message(MainMsg::SleepHibernateDc(0)),
            ),
            choice_row(
                &t("After 30 minutes"),
                None,
                pt.sleep_hibernate_dc_secs == 1800,
                c,
                ctx.message(MainMsg::SleepHibernateDc(1800)),
            ),
            choice_row(
                &t("After 1 hour"),
                None,
                pt.sleep_hibernate_dc_secs == 3600,
                c,
                ctx.message(MainMsg::SleepHibernateDc(3600)),
            ),
            choice_row(
                &t("After 2 hours"),
                None,
                pt.sleep_hibernate_dc_secs >= 7200,
                c,
                ctx.message(MainMsg::SleepHibernateDc(7200)),
            ),
        ];

        let saver_thresh_rows = vec![
            choice_row(
                &t("Off"),
                None,
                pt.battery_saver_threshold == 0,
                c,
                ctx.message(MainMsg::BatterySaverThreshold(0)),
            ),
            choice_row(
                "20%",
                None,
                pt.battery_saver_threshold == 20,
                c,
                ctx.message(MainMsg::BatterySaverThreshold(20)),
            ),
            choice_row(
                "30%",
                None,
                pt.battery_saver_threshold == 30,
                c,
                ctx.message(MainMsg::BatterySaverThreshold(30)),
            ),
            choice_row(
                &t("Always"),
                None,
                pt.battery_saver_threshold >= 100,
                c,
                ctx.message(MainMsg::BatterySaverThreshold(100)),
            ),
        ];

        let auto_saver_rows = vec![
            toggle_row(
                None,
                &t("Battery Auto-Saver"),
                Some(&t(
                    "Automatically reduces power draw on battery and restores settings on AC.",
                )),
                pt.auto_saver_enabled,
                true,
                c,
                ctx.callback(MainMsg::ToggleAutoSaver),
            ),
            toggle_row(
                None,
                &t("Disable CPU Turbo Boost on battery"),
                None,
                pt.auto_saver_disable_turbo,
                pt.auto_saver_enabled,
                c,
                ctx.callback(MainMsg::ToggleAutoSaverTurbo),
            ),
            choice_row(
                &t("No brightness reduction"),
                None,
                pt.auto_saver_dim_delta == 0,
                c,
                ctx.message(MainMsg::AutoSaverDimDelta(0)),
            ),
            choice_row(
                &t("Dim screen by 15%"),
                None,
                pt.auto_saver_dim_delta == 15,
                c,
                ctx.message(MainMsg::AutoSaverDimDelta(15)),
            ),
            choice_row(
                &t("Dim screen by 20%"),
                None,
                pt.auto_saver_dim_delta == 20,
                c,
                ctx.message(MainMsg::AutoSaverDimDelta(20)),
            ),
            choice_row(
                &t("Dim screen by 30%"),
                None,
                pt.auto_saver_dim_delta >= 30,
                c,
                ctx.message(MainMsg::AutoSaverDimDelta(30)),
            ),
        ];

        let mut out = vec![
            grouped_card_with_dividers(presets, c),
            grouped_card_with_dividers(charge_extras, c),
            section_title(&t("Sleep protection (S0 → S4 on battery)")),
            grouped_card_with_dividers(sleep_rows, c),
            section_title(&t("Windows Battery Saver threshold")),
            grouped_card_with_dividers(saver_thresh_rows, c),
            section_title(&t("Battery Auto-Saver")),
            grouped_card_with_dividers(auto_saver_rows, c),
            section_title(&t("Battery")),
            grouped_card_with_dividers(bat_rows, c),
        ];
        if self.battery_report_loading {
            out.push(ProgressBar::new().is_indeterminate(true).into());
        }
        out
    }

    pub(super) fn render_power_mode(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let p = &self.snap.performance;
        let mut out = Vec::new();
        if p.honor_supported {
            out.push(section_title(&t("Performance mode (Fn+P)")));
            let mut perf_rows = vec![
                choice_row(
                    &t("Balanced§honor"),
                    Some(&t("Default balanced laptop power mode.")),
                    p.honor_mode == "Smart",
                    c,
                    ctx.message(MainMsg::PerfMode("Smart")),
                ),
                choice_row(
                    &t("Performance§honor"),
                    Some(&t(
                        "Unlocks higher power limits on AC power (requires 20% battery).",
                    )),
                    p.honor_mode == "Performance",
                    c,
                    ctx.message(MainMsg::PerfMode("Performance")),
                ),
            ];
            if p.hunter_supported {
                perf_rows.push(choice_row(
                    &t("Hunter"),
                    Some(&t(
                        "Maximum performance mode on models with 3 modes (Fn+P).",
                    )),
                    p.honor_mode == "Hunter",
                    c,
                    ctx.message(MainMsg::PerfMode("Hunter")),
                ));
            }
            out.push(grouped_card_with_dividers(perf_rows, c));

            let mode_block_reason = if !self.snap.power.plugged_in {
                Some(if p.hunter_supported {
                    t("Connect the charger to use Performance / Hunter mode.")
                } else {
                    t("Connect the charger to use Performance mode.")
                })
            } else if self.snap.power.percent.is_some_and(|pct| pct < 20) {
                Some(if p.hunter_supported {
                    t("Charge the battery above 20% to use Performance / Hunter mode.")
                } else {
                    t("Charge the battery above 20% to use Performance mode.")
                })
            } else if p.hunter_supported && self.snap.sensors.charger_watts.is_some_and(|w| w < 90)
            {
                Some(t(
                    "Connect the original high-wattage charger to use Hunter mode.",
                ))
            } else {
                None
            };
            if let Some(reason) = mode_block_reason {
                let hdr = if p.hunter_supported {
                    t("Why Hunter mode may be unavailable")
                } else {
                    t("Why Performance mode may be unavailable")
                };
                out.push(grouped_card(vec![info_row(
                    Some("\u{E7BA}"),
                    &hdr,
                    Some(&reason),
                    None,
                    c,
                )]));
            }
        }

        if let Some(win_cur) = &p.windows_mode {
            let hdr = if self.snap.power.plugged_in {
                t("Windows power mode (on AC)")
            } else {
                t("Windows power mode (on battery)")
            };
            out.push(section_title(&hdr));
            out.push(grouped_card_with_dividers(
                vec![
                    choice_row(
                        &t("Best power efficiency"),
                        Some(&t(
                            "Longest battery life, quiet and cool; apps may feel slower.",
                        )),
                        win_cur == "Efficiency",
                        c,
                        ctx.message(MainMsg::WinPowerMode("Efficiency")),
                    ),
                    choice_row(
                        &t("Balanced"),
                        Some(&t(
                            "Speed when needed, savings when not. Right for most of the time.",
                        )),
                        win_cur == "Balanced",
                        c,
                        ctx.message(MainMsg::WinPowerMode("Balanced")),
                    ),
                    choice_row(
                        &t("Best performance"),
                        Some(&t(
                            "Full speed for heavy work and games; uses more power and gets warmer.",
                        )),
                        win_cur == "Performance",
                        c,
                        ctx.message(MainMsg::WinPowerMode("Performance")),
                    ),
                ],
                c,
            ));
            let power_tip = t("Fn+P controls hardware power limits and fan curves in BIOS. The Windows mode adjusts how aggressively the OS boosts the CPU — stored separately for AC and battery.");
            out.push(grouped_card(vec![info_row(
                Some("\u{E82F}"),
                &power_tip,
                None,
                None,
                c,
            )]));
        }

        // CPU Turbo Boost (powrprof.dll)
        let cur_turbo = self.snap.power_tuning.turbo_mode.as_str();
        out.push(section_title(&t("CPU Turbo Boost")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Full"),
                    Some(&t("Unrestricted CPU boost clocks for maximum single-core speed.")),
                    cur_turbo == "full",
                    c,
                    ctx.message(MainMsg::CpuTurboMode("full")),
                ),
                choice_row(
                    &t("Gaming (≤ 3.6 GHz)"),
                    Some(&t("Caps peak CPU frequency to cut heat and fan noise without hurting game smoothness.")),
                    cur_turbo == "gaming",
                    c,
                    ctx.message(MainMsg::CpuTurboMode("gaming")),
                ),
                choice_row(
                    &t("Efficient"),
                    Some(&t("Boosts only when needed for cooler, quieter everyday use.")),
                    cur_turbo == "efficient",
                    c,
                    ctx.message(MainMsg::CpuTurboMode("efficient")),
                ),
                choice_row(
                    &t("Off"),
                    Some(&t("Disables CPU Turbo Boost for lowest temperatures and longest battery life.")),
                    cur_turbo == "off",
                    c,
                    ctx.message(MainMsg::CpuTurboMode("off")),
                ),
            ],
            c,
        ));

        // Integrated GPU (iGPU) power mode & BIOS Power Unlock
        let cur_igpu = self.snap.power_tuning.igpu_mode.as_str();
        out.push(section_title(&t("Integrated GPU (iGPU) power")));
        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Max battery"),
                    Some(&t(
                        "Keeps Intel/AMD integrated graphics in power-saving mode.",
                    )),
                    cur_igpu == "battery",
                    c,
                    ctx.message(MainMsg::IgpuMode("battery")),
                ),
                choice_row(
                    &t("Balanced"),
                    None,
                    cur_igpu == "balanced",
                    c,
                    ctx.message(MainMsg::IgpuMode("balanced")),
                ),
                choice_row(
                    &t("Max performance"),
                    Some(&t(
                        "Prioritizes iGPU clocks for smoother UI and light gaming.",
                    )),
                    cur_igpu == "performance",
                    c,
                    ctx.message(MainMsg::IgpuMode("performance")),
                ),
            ],
            c,
        ));
        if self.snap.bios_wmi_available {
            out.push(grouped_card(vec![toggle_row(
                Some("\u{E945}"),
                &t("BIOS Power Unlock"),
                Some(&t(
                    "Unlocks extended BIOS power limits (0x04 0x0F) on supported models.",
                )),
                self.snap.power_unlock_enabled,
                true,
                c,
                ctx.callback(MainMsg::TogglePowerUnlock),
            )]));
        }

        // App Auto-Profiles (.exe)
        let ap = &self.snap.app_profiles;
        let mut ap_rows = vec![toggle_row(
            Some("\u{E7FC}"),
            &t("App auto-profiles (.exe)"),
            Some(&t("Automatically switches power mode, Turbo Boost and refresh rate when a chosen game or app is focused.")),
            ap.enabled,
            true,
            c,
            ctx.callback(MainMsg::ToggleAppProfiles),
        )];
        if let Some(ref active) = ap.active_exe {
            ap_rows.push(info_row(
                Some("\u{E768}"),
                &t("Active profile"),
                None,
                Some(active),
                c,
            ));
        }
        for rule in &ap.rules {
            let mut desc_parts = Vec::new();
            if let Some(ref pm) = rule.performance_mode {
                desc_parts.push(pm.clone());
            }
            if let Some(ref tb) = rule.turbo_mode {
                desc_parts.push(format!("Turbo: {tb}"));
            }
            if let Some(hz) = rule.refresh_hz {
                desc_parts.push(format!("{hz} Hz"));
            }
            let desc = desc_parts.join(" · ");
            ap_rows.push(action_row(
                Some("\u{E74D}"),
                &rule.exe_name,
                if desc.is_empty() {
                    None
                } else {
                    Some(desc.as_str())
                },
                Some(&t("Remove")),
                c,
                ctx.message(MainMsg::RemoveAppProfile(rule.exe_name.clone())),
            ));
        }
        ap_rows.push(action_row(
            Some("\u{E710}"),
            &t("Add game or app (.exe)"),
            Some(&t("Applies Gaming Turbo, high performance and max refresh rate while the app is active.")),
            None,
            c,
            ctx.message(MainMsg::AddAppProfile),
        ));
        out.push(section_title(&t("App auto-profiles")));
        out.push(grouped_card_with_dividers(ap_rows, c));

        out
    }

    pub(super) fn render_cooling(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let cs = &self.snap.cooling;
        let sens = &self.snap.sensors;

        let cpu_val = match (sens.cpu_temp_c, sens.fan1_rpm) {
            (Some(tc), Some(rpm)) => format!("{tc}°C · {rpm} rpm"),
            (Some(tc), None) => format!("{tc}°C"),
            (None, Some(rpm)) => format!("{rpm} rpm"),
            (None, None) => "—".into(),
        };
        let gpu_val = if sens.dgpu_power_state == "sleeping" {
            match sens.fan2_rpm {
                Some(rpm) => format!("{} · {rpm} rpm", t("Sleeping")),
                None => t("Sleeping"),
            }
        } else {
            match (sens.gpu_temp_c, sens.fan2_rpm) {
                (Some(tc), Some(rpm)) => format!("{tc}°C · {rpm} rpm"),
                (Some(tc), None) => format!("{tc}°C"),
                (None, Some(rpm)) => format!("{rpm} rpm"),
                (None, None) => "—".into(),
            }
        };

        let mut out = vec![
            grouped_card_with_dividers(
                vec![
                    info_row(Some("\u{E950}"), "CPU", None, Some(&cpu_val), c),
                    info_row(Some("\u{F211}"), "GPU", None, Some(&gpu_val), c),
                ],
                c,
            ),
            grouped_card(vec![toggle_row(
                Some("\u{E945}"),
                &t("Turbo fan"),
                Some(&t(
                    "Runs both fans at full speed immediately for maximum cooling.",
                )),
                cs.fan_full,
                true,
                c,
                ctx.callback(MainMsg::ToggleFanFull),
            )]),
        ];

        if cs.custom_curve_supported {
            out.push(section_title(&t("Custom fan curve")));
            let mut curve_rows = vec![toggle_row(
                Some("\u{E9D9}"),
                &t("Use custom fan curve"),
                Some(&t(
                    "Overrides the BIOS fan table with your own temperature-to-speed curve.",
                )),
                cs.custom_curve_enabled,
                !cs.fan_full,
                c,
                ctx.callback(MainMsg::ToggleCustomCurve),
            )];

            let preset_btns = StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .margin(Thickness::new(18.0, 12.0, 18.0, 12.0))
                .children((
                    Button::new()
                        .style(if cs.curve_preset == "quiet" {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Default
                        })
                        .content(t("Quiet"))
                        .on_click(ctx.message(MainMsg::FanPreset("quiet"))),
                    Button::new()
                        .style(if cs.curve_preset == "default" {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Default
                        })
                        .content(t("Factory"))
                        .on_click(ctx.message(MainMsg::FanPreset("default"))),
                    Button::new()
                        .style(if cs.curve_preset == "cool" {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Default
                        })
                        .content(t("Cool"))
                        .on_click(ctx.message(MainMsg::FanPreset("cool"))),
                ));
            curve_rows.push(preset_btns.into());
            out.push(grouped_card_with_dividers(curve_rows, c));

            let mut pt_rows = Vec::with_capacity(10);
            for (idx, &cur_p) in cs.curve_cpu.iter().enumerate() {
                let temp_c = crate::features::cooling::CURVE_TEMPS_C[idx];
                let min_p = crate::features::cooling::MIN_CURVE[idx];
                let down_val = cur_p.saturating_sub(5).max(min_p);
                let up_val = cur_p.saturating_add(5).min(100);
                let label = format!("{temp_c}°C");
                let sub = tf("Min {0}%", &[&min_p.to_string()]);
                let val_str = format!("{cur_p}%");
                pt_rows.push(stepper_row(
                    &label,
                    Some(&sub),
                    &val_str,
                    cur_p > min_p,
                    cur_p < 100,
                    c,
                    ctx.message(MainMsg::FanCurvePoint {
                        idx,
                        value: down_val,
                    }),
                    ctx.message(MainMsg::FanCurvePoint { idx, value: up_val }),
                ));
            }
            out.push(grouped_card_with_dividers(pt_rows, c));
        }

        // Fan Noise Diagnostics
        let diag_btn = if self.fan_diag_loading {
            t("Scanning…")
        } else {
            t("Run")
        };
        let mut diag_rows = vec![action_row(
            Some("\u{E9D9}"),
            &t("Analyze fan noise"),
            Some(&t(
                "Checks dGPU sleep state, CPU min state, PCIe ASPM, and background load.",
            )),
            Some(&diag_btn),
            c,
            ctx.message(MainMsg::RunFanDiagnostics),
        )];
        if let Some(ref rep) = self.fan_diag_report {
            for f in &rep.findings {
                let icon = if f.severity == "warning" {
                    "\u{E7BA}"
                } else {
                    "\u{E73E}"
                };
                if let Some(ref fix_id) = f.fix_id {
                    diag_rows.push(action_row(
                        Some(icon),
                        &f.title,
                        Some(&f.detail),
                        Some(&t("Fix")),
                        c,
                        ctx.message(MainMsg::ApplyFanDiagFix(fix_id.clone())),
                    ));
                } else {
                    diag_rows.push(info_row(Some(icon), &f.title, Some(&f.detail), None, c));
                }
            }
        }
        out.push(section_title(&t("Fan noise diagnostics")));
        out.push(grouped_card_with_dividers(diag_rows, c));

        out
    }

    pub(super) fn render_gpu(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let g = &self.snap.gpu_mux;
        let cur = g.effective_mode.as_str();

        let state_val = if self.gpu_switching {
            t("Switching graphics mode…")
        } else if g.bios_setup == Some(crate::features::gpu_mux::BIOS_DISCRETE) {
            t("Discrete GPU only")
        } else if g.runtime_state == Some(0) {
            t("Discrete GPU off (iGPU only)")
        } else {
            t("Discrete GPU active")
        };

        let mut gpu_sub_parts = vec![self.snap.specs.gpu_name.clone()];
        if g.is_dgpu_active() {
            let mut tel_parts = Vec::new();
            if let Some(tc) = self.snap.sensors.gpu_temp_c {
                tel_parts.push(format!("{tc}°C"));
            }
            if let Some(pw) = self.snap.sensors.gpu_power_w {
                let ps = format!("{pw:.1}");
                tel_parts.push(tf("{0:0.0} W", &[&ps]));
            }
            if let Some(clk) = self.snap.sensors.gpu_clock_mhz {
                tel_parts.push(format!("{clk} MHz"));
            }
            if !tel_parts.is_empty() {
                gpu_sub_parts.push(tel_parts.join(" · "));
            }
        }
        let gpu_sub = gpu_sub_parts.join(" — ");

        let mut out = vec![grouped_card(vec![info_row(
            Some("\u{E7F4}"),
            &t("Current GPU state"),
            Some(&gpu_sub),
            Some(&state_val),
            c,
        )])];

        if self.gpu_switching {
            out.push(ProgressBar::new().is_indeterminate(true).into());
        }

        if self.gpu_reboot_needed {
            out.push(grouped_card(vec![button_row(
                &t("Restart required"),
                Some(&t("Restart your laptop to apply the graphics mode.")),
                &t("Restart now"),
                true,
                c,
                ctx.message(MainMsg::RebootNow),
            )]));
        }

        out.push(grouped_card_with_dividers(
            vec![
                choice_row(
                    &t("Dual GPU mode"),
                    Some(&t("Balance between performance and battery life. Switches dynamically without reboot.")),
                    cur == "Hybrid",
                    c,
                    ctx.message(MainMsg::GpuMode("Hybrid")),
                ),
                choice_row(
                    &t("Smart GPU mode"),
                    Some(&t("Automatically turns off the discrete GPU on battery and enables it on AC power.")),
                    cur == "Smart",
                    c,
                    ctx.message(MainMsg::GpuMode("Smart")),
                ),
                choice_row(
                    &t("Integrated GPU only"),
                    Some(&t("Disables the discrete GPU for maximum battery life without reboot.")),
                    cur == "Integrated",
                    c,
                    ctx.message(MainMsg::GpuMode("Integrated")),
                ),
                choice_row(
                    &t("Discrete GPU only"),
                    Some(&t("Maximum performance for games and heavy workloads. Requires a restart.")),
                    cur == "Discrete",
                    c,
                    ctx.message(MainMsg::GpuMode("Discrete")),
                ),
            ],
            c,
        ));

        // Cooling (Turbo fan + Fan dust cleaning) — dimmed when unsupported by BIOS
        let cooling_ok = self.snap.cooling.supported;
        let clean_ok = self.snap.cooling.fan_clean_supported;
        out.push(section_title(&t("Cooling")));
        let turbo_sub = if cooling_ok {
            t("Runs both fans at full speed immediately for maximum cooling.")
        } else {
            t("Not supported by this laptop's BIOS.")
        };
        let clean_sub = if clean_ok {
            t("Reverses / pulses fans at high speed to clear dust from the heatsink.")
        } else {
            t("Not supported by this laptop's BIOS.")
        };
        out.push(dimmed_card(
            vec![
                toggle_row(
                    Some("\u{E945}"),
                    &t("Turbo fan"),
                    Some(&turbo_sub),
                    self.snap.cooling.fan_full,
                    cooling_ok,
                    c,
                    ctx.callback(MainMsg::ToggleFanFull),
                ),
                toggle_row(
                    Some("\u{E74D}"),
                    &t("Fan dust cleaning"),
                    Some(&clean_sub),
                    self.snap.cooling.fan_clean_active,
                    clean_ok,
                    c,
                    ctx.callback(MainMsg::ToggleFanClean),
                ),
            ],
            cooling_ok || clean_ok,
            c,
        ));

        // NVIDIA overclock — dimmed when unsupported or dGPU is off
        let oc = &self.snap.gpu_oc;
        let oc_ok = oc.nvapi_supported && oc.dgpu_active;
        out.push(section_title(&t("NVIDIA overclock")));
        let core = oc.core_offset_mhz;
        let mem = oc.mem_offset_mhz;
        let core_str = format!("+{core} MHz");
        let mem_str = format!("+{mem} MHz");
        let mut oc_rows = Vec::new();
        if !oc_ok {
            let reason = if !oc.nvapi_supported {
                t("Not supported on this GPU.")
            } else {
                t("Enable the discrete GPU to adjust overclocking.")
            };
            oc_rows.push(info_row(Some("\u{E946}"), &reason, None, None, c));
        }
        oc_rows.extend([
            stepper_row(
                &t("Core clock offset"),
                Some(&t("Range 0 to +200 MHz (step 25 MHz).")),
                &core_str,
                oc_ok && core > crate::features::gpu_oc::CORE_MIN_MHZ,
                oc_ok && core < crate::features::gpu_oc::CORE_MAX_MHZ,
                c,
                ctx.message(MainMsg::GpuOcClocks {
                    core: (core - 25).max(0),
                    mem,
                }),
                ctx.message(MainMsg::GpuOcClocks {
                    core: (core + 25).min(crate::features::gpu_oc::CORE_MAX_MHZ),
                    mem,
                }),
            ),
            stepper_row(
                &t("Memory clock offset"),
                Some(&t("Range 0 to +500 MHz (step 50 MHz).")),
                &mem_str,
                oc_ok && mem > crate::features::gpu_oc::MEM_MIN_MHZ,
                oc_ok && mem < crate::features::gpu_oc::MEM_MAX_MHZ,
                c,
                ctx.message(MainMsg::GpuOcClocks {
                    core,
                    mem: (mem - 50).max(0),
                }),
                ctx.message(MainMsg::GpuOcClocks {
                    core,
                    mem: (mem + 50).min(crate::features::gpu_oc::MEM_MAX_MHZ),
                }),
            ),
            button_row(
                &t("Factory preset"),
                Some(&t("+150 MHz core · +300 MHz memory")),
                &t("Apply"),
                oc_ok && !(core == 150 && mem == 300),
                c,
                ctx.message(MainMsg::GpuOcClocks {
                    core: 150,
                    mem: 300,
                }),
            ),
            button_row(
                &t("Reset overclock"),
                Some(&t("Restore stock GPU clocks (0 / 0).")),
                &t("Reset"),
                oc_ok && (core != 0 || mem != 0),
                c,
                ctx.message(MainMsg::GpuOcClocks { core: 0, mem: 0 }),
            ),
            toggle_row(
                None,
                &t("Apply overclock on startup"),
                None,
                oc.apply_on_boot,
                oc_ok,
                c,
                ctx.callback(MainMsg::ToggleGpuOcBoot),
            ),
        ]);
        out.push(dimmed_card(oc_rows, oc_ok, c));

        out.push(section_title(&t("Power & thermal limits")));
        if let Some(limits) = oc.power_limits {
            use crate::features::gpu_oc::{CPU_MIN_W, TGP_MIN_W};
            let range = |min: u32, max: u32| {
                tf(
                    "Range {0} to {1} W (step 5 W).",
                    &[&min.to_string(), &max.to_string()],
                )
            };
            let pwr_ok = oc.dgpu_active && !self.gpu_switching && !self.gpu_power_pending;
            let mut pwr_rows = Vec::new();
            if !oc.dgpu_active {
                let reason = t("Could not confirm that the discrete GPU is active.");
                pwr_rows.push(info_row(Some("\u{E946}"), &reason, None, None, c));
            }
            let tgp = oc.max_tgp_w;
            let temp = oc.max_temp_c;
            let cpu = oc.cpu_wattage_w;
            let tgp_str = format!("{tgp} W");
            let temp_str = format!("{temp}°C");
            let cpu_str = format!("{cpu} W");
            pwr_rows.extend([
                stepper_row(
                    &t("Max GPU power (TGP)"),
                    Some(&range(TGP_MIN_W, limits.tgp_max_w)),
                    &tgp_str,
                    pwr_ok && tgp > TGP_MIN_W,
                    pwr_ok && tgp < limits.tgp_max_w,
                    c,
                    ctx.message(MainMsg::GpuPowerLimits {
                        tgp: tgp.saturating_sub(5).max(TGP_MIN_W),
                        temp,
                        cpu,
                    }),
                    ctx.message(MainMsg::GpuPowerLimits {
                        tgp: (tgp + 5).min(limits.tgp_max_w),
                        temp,
                        cpu,
                    }),
                ),
                stepper_row(
                    &t("GPU temperature limit"),
                    Some(&t("Range 75 to 87°C.")),
                    &temp_str,
                    pwr_ok && temp > crate::features::gpu_oc::TEMP_MIN_C,
                    pwr_ok && temp < crate::features::gpu_oc::TEMP_MAX_C,
                    c,
                    ctx.message(MainMsg::GpuPowerLimits {
                        tgp,
                        temp: temp
                            .saturating_sub(1)
                            .max(crate::features::gpu_oc::TEMP_MIN_C),
                        cpu,
                    }),
                    ctx.message(MainMsg::GpuPowerLimits {
                        tgp,
                        temp: (temp + 1).min(crate::features::gpu_oc::TEMP_MAX_C),
                        cpu,
                    }),
                ),
                stepper_row(
                    &t("CPU power limit"),
                    Some(&range(CPU_MIN_W, limits.cpu_max_w)),
                    &cpu_str,
                    pwr_ok && cpu > CPU_MIN_W,
                    pwr_ok && cpu < limits.cpu_max_w,
                    c,
                    ctx.message(MainMsg::GpuPowerLimits {
                        tgp,
                        temp,
                        cpu: cpu.saturating_sub(5).max(CPU_MIN_W),
                    }),
                    ctx.message(MainMsg::GpuPowerLimits {
                        tgp,
                        temp,
                        cpu: (cpu + 5).min(limits.cpu_max_w),
                    }),
                ),
            ]);
            out.push(dimmed_card(pwr_rows, pwr_ok, c));
        } else {
            let reason = if !self.snap.app.elevated {
                t("Administrator rights are needed to talk to the laptop BIOS.")
            } else if !self.snap.cooling.custom_curve_supported {
                t("Not supported by this laptop's BIOS.")
            } else if g.runtime_state == Some(0) {
                t("Enable the discrete GPU to adjust power limits.")
            } else {
                t("Power limits could not be verified for this laptop.")
            };
            out.push(grouped_card(vec![info_row(
                Some("\u{E946}"),
                &reason,
                None,
                None,
                c,
            )]));
        }

        // NVIDIA driver settings (Global FPS limit + Power management mode)
        out.push(section_title(&t("NVIDIA driver settings")));
        let choices = crate::features::gpu_oc::FPS_LIMIT_CHOICES;
        let cur_fps = oc.fps_limit;
        let fps_idx = choices.iter().position(|&v| v == cur_fps).unwrap_or(0);
        let fps_label = if cur_fps == 0 {
            t("Off")
        } else {
            format!("{cur_fps} FPS")
        };
        let dec_fps = if fps_idx > 0 { choices[fps_idx - 1] } else { 0 };
        let inc_fps = if fps_idx + 1 < choices.len() {
            choices[fps_idx + 1]
        } else {
            *choices.last().unwrap_or(&240)
        };
        let mut drv_rows = Vec::new();
        if !oc_ok {
            let reason = if !oc.nvapi_supported {
                t("Not supported on this GPU.")
            } else {
                t("Enable the discrete GPU to change NVIDIA driver settings.")
            };
            drv_rows.push(info_row(Some("\u{E946}"), &reason, None, None, c));
        }
        drv_rows.extend([
            stepper_row(
                &t("Global FPS limit"),
                Some(&t(
                    "Caps frame rate in games and menus to reduce heat and noise.",
                )),
                &fps_label,
                oc_ok && fps_idx > 0,
                oc_ok && fps_idx + 1 < choices.len(),
                c,
                ctx.message(MainMsg::NvFpsLimit(dec_fps)),
                ctx.message(MainMsg::NvFpsLimit(inc_fps)),
            ),
            choice_row(
                &t("NVIDIA power: Optimal"),
                Some(&t(
                    "Saves power on desktop and boosts automatically in games.",
                )),
                oc.nv_power_mode != "max",
                c,
                ctx.message(MainMsg::NvPowerMode("optimal")),
            ),
            choice_row(
                &t("NVIDIA power: Maximum performance"),
                Some(&t("Keeps GPU clocks high for lowest latency in games.")),
                oc.nv_power_mode == "max",
                c,
                ctx.message(MainMsg::NvPowerMode("max")),
            ),
        ]);
        out.push(dimmed_card(drv_rows, oc_ok, c));

        out
    }
}
