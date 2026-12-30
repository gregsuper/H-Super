use super::*;
use chrono::Datelike;

impl MainWindow {
    pub(super) fn render_home(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        let s = &self.snap;
        let pct = s.power.percent.unwrap_or(0);
        let pct_txt = s
            .power
            .percent
            .map(|v| format!("{v}%"))
            .unwrap_or_else(|| "—".into());

        // Compact battery line: status + live watts / charger watts (wear goes on limit_line)
        let mut battery_line = if s.power.charging {
            t("Charging")
        } else if s.power.plugged_in {
            t("Plugged in")
        } else if let Some(secs) = s.power.seconds_left {
            let total_mins = secs / 60;
            let hrs = total_mins / 60;
            let mins = total_mins % 60;
            if hrs >= 1 {
                let hs = hrs.to_string();
                let ms = mins.to_string();
                tf("On battery · {0} h {1} min left", &[&hs, &ms])
            } else {
                let ms = mins.to_string();
                tf("On battery · {0} min left", &[&ms])
            }
        } else {
            t("On battery")
        };
        if let Some(w) = s.battery_watts {
            if w.abs() >= 0.05 {
                let ws = format!("{:.1}", w.abs());
                battery_line.push_str(" · ");
                battery_line.push_str(&tf("{0:0.0} W", &[&ws]));
            }
        }
        if s.power.plugged_in {
            if s.power.charging {
                if let (Some(cur_pct), Some(bh), Some(w)) =
                    (s.power.percent, &s.battery_health, s.battery_watts)
                {
                    let target_pct = charge_target_percent(
                        s.charge.once,
                        s.charge.current.as_deref().or(s.charge.chosen.as_deref()),
                    );
                    if let Some(total_mins) =
                        estimate_charge_minutes(cur_pct, target_pct, bh.full_mwh, w)
                    {
                        let target_s = target_pct.to_string();
                        if total_mins >= 60 {
                            let hs = (total_mins / 60).to_string();
                            let ms = (total_mins % 60).to_string();
                            battery_line.push_str(" · ");
                            battery_line
                                .push_str(&tf("{0} h {1} min to {2}%", &[&hs, &ms, &target_s]));
                        } else if total_mins > 0 {
                            let ms = total_mins.to_string();
                            battery_line.push_str(" · ");
                            battery_line.push_str(&tf("{0} min to {1}%", &[&ms, &target_s]));
                        }
                    }
                }
            }
            if let Some(cw) = s.sensors.charger_watts {
                let cws = cw.to_string();
                battery_line.push_str(" · ");
                battery_line.push_str(&tf("Charger {0} W", &[&cws]));
            }
        } else if s.power.seconds_left.is_none() {
            if let (Some(cur_pct), Some(bh), Some(w)) = (
                s.power.percent.map(|v| v as f64),
                &s.battery_health,
                s.battery_watts,
            ) {
                let rate_mw = w.abs() * 1000.0;
                if rate_mw >= 1500.0 && bh.full_mwh > 0 {
                    let rem_mwh = (bh.full_mwh as f64) * (cur_pct / 100.0);
                    let mins = ((rem_mwh / rate_mw) * 60.0).round() as u32;
                    if mins >= 60 {
                        let hs = (mins / 60).to_string();
                        let ms = (mins % 60).to_string();
                        battery_line.push_str(" · ");
                        battery_line.push_str(&tf("~{0} h {1} min", &[&hs, &ms]));
                    } else if mins > 0 {
                        let ms = mins.to_string();
                        battery_line.push_str(" · ");
                        battery_line.push_str(&tf("~{0} min", &[&ms]));
                    }
                }
            }
        }

        let mut limit_line = if s.charge.once {
            t("Charging to 100% once, then the limit")
        } else {
            match s.charge.current.as_deref().or(s.charge.chosen.as_deref()) {
                Some("Off") => t("No charge limit"),
                Some("Home") => tf("Charge limit {0}", &["40–70%"]),
                Some("Office") => tf("Charge limit {0}", &["70–90%"]),
                Some("Travel") => tf("Charge limit {0}", &["95–100%"]),
                _ => t("Charge limit not read yet"),
            }
        };
        if let Some(bh) = &s.battery_health {
            let wear = 100u32.saturating_sub(bh.health_percent);
            let ws = wear.to_string();
            limit_line.push_str(" · ");
            limit_line.push_str(&tf("wear {0}%", &[&ws]));
        }

        let battery_ring = Grid::new().width(76.0).height(76.0).children((
            ProgressRing::new()
                .is_indeterminate(false)
                .minimum(0.0)
                .maximum(100.0)
                .value(pct as f64)
                .width(76.0)
                .height(76.0),
            TextBlock::new()
                .text(pct_txt)
                .font_size(17.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center),
        ));

        let device_card = Border::new()
            .background(Brush::Theme(ThemeBrush::CardBackground))
            .border_brush(Brush::Theme(ThemeBrush::CardStroke))
            .border_thickness(Thickness::uniform(1.0))
            .corner_radius(8.0)
            .padding(Thickness::new(24.0, 22.0, 24.0, 22.0))
            .content(
                Grid::new()
                    .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(20.0)
                    .children((
                        FontIcon::new()
                            .glyph("\u{E7F8}")
                            .font_size(44.0)
                            .foreground(c.accent)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(0),
                        StackPanel::new()
                            .spacing(4.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(1)
                            .children((
                                TextBlock::new()
                                    .text(s.specs.laptop_name.clone())
                                    .font_size(20.0)
                                    .font_weight(FontWeight::SEMI_BOLD),
                                TextBlock::new()
                                    .text(s.specs.laptop_details.clone())
                                    .font_size(13.0)
                                    .foreground(c.tertiary),
                            )),
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(22.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(2)
                            .children((
                                StackPanel::new()
                                    .spacing(4.0)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .children((
                                        TextBlock::new()
                                            .text(battery_line)
                                            .font_size(14.0)
                                            .horizontal_alignment(HorizontalAlignment::Right),
                                        TextBlock::new()
                                            .text(limit_line)
                                            .font_size(13.0)
                                            .foreground(c.tertiary)
                                            .horizontal_alignment(HorizontalAlignment::Right),
                                    )),
                                battery_ring,
                            )),
                    )),
            )
            .into();

        // Quick settings tiles
        let awake_val = if s.keep_awake.remote_mode {
            t("Remote mode")
        } else if !s.keep_awake.active {
            t("Off")
        } else if let Some(iso) = &s.keep_awake.until_iso {
            if iso == "until turned off" {
                t("On")
            } else if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(iso) {
                let local = dt.with_timezone(&chrono::Local).format("%H:%M").to_string();
                tf("Until {0:t}", &[&local])
            } else {
                t("On")
            }
        } else {
            t("On")
        };
        let kb_val = t(s.keyboard.current.as_deref().unwrap_or("Off"));
        let rate_val = if s.display.auto_rate {
            t("Auto")
        } else if let Some(hz) = s.display.info.as_ref().and_then(|i| i.current_hz) {
            let hzs = hz.to_string();
            tf("{0} Hz", &[&hzs])
        } else {
            "—".to_string()
        };
        let color_val = match s.display.color_mode.as_str() {
            "sRGB" => "sRGB".to_string(),
            "DisplayP3" => "P3".to_string(),
            "AdobeRGB" => "Adobe RGB".to_string(),
            _ => t("Native"),
        };
        let perf_val = match s.performance.honor_mode.as_str() {
            "Performance" => t("Performance§honor"),
            "Hunter" => t("Hunter"),
            _ => t("Balanced§honor"),
        };
        let fn_is_media = s.keyboard.fn_mode.as_deref() == Some("Media");
        let fn_val = if s.keyboard.fn_mode.is_none() {
            "—".into()
        } else if fn_is_media {
            t("Media keys")
        } else {
            short_name(&t("Standard F-keys (F5 = reload)"))
        };
        let (hk_tile_title, hk_tile_val) = if s.hotkeys.f11_f12_supported {
            let f12_lbl = hotkey_action_label(&s.hotkeys.f12_action);
            (t("F10 – F12 keys"), format!("F12: {f12_lbl}"))
        } else {
            let f10_lbl = hotkey_action_label(&s.hotkeys.f10_action);
            (t("F10 key"), format!("F10: {f10_lbl}"))
        };

        let charge_val = if s.charge.once {
            t("100% once")
        } else {
            match s.charge.current.as_deref().or(s.charge.chosen.as_deref()) {
                Some("Home") => t("Home§charge"),
                Some("Office") => t("Office"),
                Some("Travel") => t("Travel"),
                Some("Off") => t("Off"),
                _ => "—".to_string(),
            }
        };

        let mut quick_items: Vec<View> = Vec::new();
        let mut tiles_data: Vec<(&str, String, String, bool, Callback<()>)> = vec![
            (
                "\u{EC4A}",
                t("Power mode"),
                perf_val,
                false,
                ctx.message(MainMsg::Navigate(Some("performance".into()))),
            ),
            (
                "\u{E83F}",
                t("Charge limit"),
                charge_val,
                false,
                ctx.message(MainMsg::Navigate(Some("charge".into()))),
            ),
        ];
        if s.cooling.supported {
            let cool_val = if s.cooling.fan_full {
                t("Turbo fan")
            } else if s.cooling.custom_curve_enabled {
                t("Custom curve")
            } else {
                t("Auto")
            };
            tiles_data.push((
                "\u{E945}",
                t("Cooling"),
                cool_val,
                false,
                ctx.message(MainMsg::Navigate(Some("cooling".into()))),
            ));
        }
        if s.keyboard.supported {
            tiles_data.push((
                "\u{E765}",
                t("Keyboard light"),
                kb_val,
                false,
                ctx.message(MainMsg::Navigate(Some("keyboard".into()))),
            ));
        }
        tiles_data.push((
            "\u{E7F4}",
            t("Refresh rate"),
            rate_val,
            false,
            ctx.message(MainMsg::Navigate(Some("display".into()))),
        ));
        if s.display.color_supported {
            tiles_data.push((
                "\u{E790}",
                t("Color mode"),
                color_val,
                false,
                ctx.message(MainMsg::Navigate(Some("display".into()))),
            ));
        }
        tiles_data.extend([
            (
                "\u{EC32}",
                t("Keep awake"),
                awake_val,
                false,
                ctx.message(MainMsg::Navigate(Some("awake".into()))),
            ),
            (
                "\u{E72E}",
                t("Top row keys"),
                fn_val,
                true,
                ctx.message(MainMsg::FnMode(if fn_is_media {
                    "Standard"
                } else {
                    "Media"
                })),
            ),
            (
                "\u{E8A7}",
                hk_tile_title,
                hk_tile_val,
                false,
                ctx.message(MainMsg::Navigate(Some("hotkeys".into()))),
            ),
        ]);

        if s.sound.spatial_supported {
            let is_spatial = s.sound.spatial_audio.unwrap_or(false);
            tiles_data.push((
                "\u{E767}",
                t("Sound"),
                if is_spatial {
                    t("Spatial")
                } else {
                    t("Stereo")
                },
                true,
                ctx.message(MainMsg::SetSpatialAudio(!is_spatial)),
            ));
        }

        if let Some(is_on) = s.touchscreen_enabled {
            tiles_data.push((
                "\u{E7C9}",
                t("Touchscreen"),
                if is_on { t("On") } else { t("Off") },
                true,
                ctx.message(MainMsg::ToggleTouchscreen(!is_on)),
            ));
        }

        let trailing_odd = if tiles_data.len() % 2 == 1 {
            tiles_data.pop()
        } else {
            None
        };
        let num_rows = tiles_data.len().div_ceil(2);
        let row_defs = vec![GridLength::Auto; num_rows];
        for (idx, (glyph, title, val, switches, cb)) in tiles_data.into_iter().enumerate() {
            let col = (idx % 2) as i32;
            let row = (idx / 2) as i32;
            quick_items.push(quick_tile(glyph, &title, &val, switches, col, row, c, cb));
        }
        let pairs_grid = Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
            .column_spacing(10.0)
            .row_spacing(10.0)
            .rows(row_defs)
            .children(quick_items);
        let quick_grid: View = if let Some((glyph, title, val, switches, cb)) = trailing_odd {
            let centered_row = Grid::new()
                .columns([
                    GridLength::Star(1.0),
                    GridLength::Star(2.0),
                    GridLength::Star(1.0),
                ])
                .children((quick_tile(glyph, &title, &val, switches, 1, 0, c, cb),));
            StackPanel::new()
                .spacing(10.0)
                .children((pairs_grid, centered_row))
                .into()
        } else {
            pairs_grid.into()
        };

        // Hardware 2x2 summary
        let cpu_parts: Vec<String> = [
            s.sensors.cpu_temp_c.map(|v| format!("{v}°C")),
            s.sensors.cpu_load_pct.map(|v| format!("{v}%")),
        ]
        .into_iter()
        .flatten()
        .collect();
        let cpu_t = if cpu_parts.is_empty() {
            "—".into()
        } else {
            cpu_parts.join(" · ")
        };
        let fans = match (s.sensors.fan1_rpm, s.sensors.fan2_rpm) {
            (Some(a), Some(b)) if a > 0 || b > 0 => {
                let a_s = a.to_string();
                let b_s = b.to_string();
                Some(tf("{0} / {1} rpm", &[&a_s, &b_s]))
            }
            (Some(0), _) => Some(t("Off")),
            (Some(a), _) => {
                let a_s = a.to_string();
                Some(tf("{0} rpm", &[&a_s]))
            }
            _ => None,
        };
        let gpu_temp = if s.sensors.dgpu_power_state == "sleeping" {
            Some(t("Sleeping"))
        } else {
            s.sensors.gpu_temp_c.map(|g| format!("{g}°C"))
        };
        let gpu_parts: Vec<String> = [gpu_temp, fans].into_iter().flatten().collect();
        let gpu_val = if gpu_parts.is_empty() {
            "—".into()
        } else {
            gpu_parts.join(" · ")
        };

        let bat_val = if let Some(bh) = &s.battery_health {
            let hp = bh.health_percent.to_string();
            if let Some(cycles) = bh.cycles {
                let cs = cycles.to_string();
                tf("{0}% · {1} cycles", &[&hp, &cs])
            } else {
                format!("{hp}%")
            }
        } else {
            s.power
                .percent
                .map(|p| format!("{p}%"))
                .unwrap_or_else(|| "—".into())
        };

        let mut mem_parts = Vec::new();
        if let Some(st) = &s.specs.storage_text {
            mem_parts.push(st.clone());
        }
        if let Some(ram) = s.specs.ram_gb {
            let rs = ram.to_string();
            mem_parts.push(tf("{0} GB RAM", &[&rs]));
        }
        if let Some(vram) = s.specs.vram_gb {
            let vs = vram.to_string();
            mem_parts.push(tf("{0} GB VRAM", &[&vs]));
        }
        let mem_val = if mem_parts.is_empty() {
            "—".into()
        } else {
            mem_parts.join(" · ")
        };

        let hw_card: View = Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
            .rows([GridLength::Auto, GridLength::Auto])
            .column_spacing(10.0)
            .row_spacing(10.0)
            .children((
                hw_cell("\u{E9D9}", &s.specs.cpu_name, &cpu_t, 0, 0, c),
                hw_cell("\u{E7F4}", &s.specs.gpu_name, &gpu_val, 1, 0, c),
                hw_cell("\u{E83F}", &t("Battery"), &bat_val, 0, 1, c),
                hw_cell("\u{E95F}", &t("Storage & memory"), &mem_val, 1, 1, c),
            ))
            .into();

        // Contextual daily tip
        let tip_text = home_tip(s);
        let tip_card = grouped_card(vec![info_row(Some("\u{E82F}"), &tip_text, None, None, c)]);

        let mut out = Vec::new();
        if !s.app.elevated {
            out.push(grouped_card(vec![info_row(
                Some("\u{E7BA}"),
                &t("Administrator rights are needed to talk to the laptop BIOS."),
                Some(&t("Restart with admin rights")),
                None,
                c,
            )]));
        } else if self.refreshes.loaded(Probe::Machine) && !s.bios_wmi_available {
            out.push(grouped_card(vec![info_row(
                Some("\u{E7BA}"),
                &t("BIOS WMI driver (HnOsd / HwOsd) not found."),
                Some(&t("Install the manufacturer's OSD / Hotkey driver from Drivers to enable charge limit, Fn keys and sensors.")),
                None,
                c,
            )]));
        }
        out.extend([
            device_card,
            section_title(&t("Quick settings")),
            quick_grid,
            section_title(&t("Hardware")),
            hw_card,
            tip_card,
        ]);
        out
    }
}

fn home_tip(s: &AppSnapshot) -> String {
    let charge_off = s.charge.current.as_deref().or(s.charge.chosen.as_deref()) == Some("Off");
    if charge_off {
        return t("The charge limit is off. If the laptop is plugged in most of the day, Home (40–70%) is kinder to the battery.");
    }
    if let Some(info) = &s.display.info {
        if !s.power.plugged_in
            && !s.display.auto_rate
            && info.highest_hz > 60
            && info.current_hz == Some(info.highest_hz)
        {
            return t("You're on battery at the highest refresh rate. Auto drops to 60 Hz on battery and saves power.");
        }
    }
    let tips = [
        "Left-click the tray icon for this window, right-click it for the quick menu.",
        "Going to reinstall Windows? Back up your drivers on the Drivers page first.",
        "On Auto, the keyboard light turns on in the dark and off in bright light, by itself.",
        "sRGB shows websites and photos as intended; P3 is wider, for photo and video work.",
        "Knock twice on the touchpad with a knuckle to save a screenshot to Pictures\\Screenshots.",
    ];
    let day = chrono::Local::now().ordinal() as usize;
    t(tips[day % tips.len()])
}

fn charge_target_percent(once: bool, preset: Option<&str>) -> u8 {
    if once {
        100
    } else {
        match preset {
            Some("Home") => 70,
            Some("Office") => 90,
            _ => 100,
        }
    }
}

fn estimate_charge_minutes(cur_pct: u8, target_pct: u8, full_mwh: u32, watts: f64) -> Option<u32> {
    let rate_mw = watts.abs() * 1000.0;
    if rate_mw < 1500.0 || full_mwh == 0 || target_pct <= cur_pct {
        return None;
    }
    let rem_mwh = (full_mwh as f64) * ((target_pct - cur_pct) as f64 / 100.0);
    Some(((rem_mwh / rate_mw) * 60.0).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_charge_target_percent_with_once_override() {
        assert_eq!(charge_target_percent(false, Some("Home")), 70);
        assert_eq!(charge_target_percent(false, Some("Office")), 90);
        assert_eq!(charge_target_percent(false, Some("Travel")), 100);
        assert_eq!(charge_target_percent(false, None), 100);
        assert_eq!(charge_target_percent(true, Some("Home")), 100);
        assert_eq!(charge_target_percent(true, Some("Office")), 100);
    }

    #[test]
    fn estimates_charge_eta_respecting_limit_and_edge_cases() {
        // 75 Wh battery at 50% charging to Home 70% (15 Wh remaining) at 30 W => 30 min
        assert_eq!(estimate_charge_minutes(50, 70, 75_000, 30.0), Some(30));
        // Already at or above limit => None
        assert_eq!(estimate_charge_minutes(70, 70, 75_000, 30.0), None);
        assert_eq!(estimate_charge_minutes(85, 70, 75_000, 30.0), None);
        // Trickle charge below 1.5 W or zero capacity => None
        assert_eq!(estimate_charge_minutes(50, 100, 75_000, 0.8), None);
        assert_eq!(estimate_charge_minutes(50, 100, 0, 45.0), None);
    }
}
