use super::*;
use std::cell::{Cell, RefCell};

impl MainWindow {
    pub(super) fn handle_metrics(&mut self, msg: MainMsg) {
        match msg {
            MainMsg::ToggleHwinfoExport(on) => {
                if let Err(e) = crate::features::metrics::set_hwinfo_export(on) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.snap.metrics.hwinfo_export = on;
                }
            }
            MainMsg::MetricsCsvFlushChanged(Some(idx)) => {
                const FLUSH_CHOICES: [u32; 5] = [0, 60, 300, 1800, 3600];
                if let Some(&secs) = FLUSH_CHOICES.get(idx) {
                    if let Err(e) = crate::features::metrics::set_csv_flush_secs(secs) {
                        self.error = Some(e);
                    } else {
                        self.error = None;
                        self.snap.metrics = crate::features::metrics::read_state();
                    }
                }
            }
            MainMsg::MetricsCsvFlushChanged(None) => {}
            MainMsg::ToggleMetricsRecording => {
                if crate::features::metrics::read_state().recording {
                    crate::features::metrics::stop_recording();
                } else {
                    crate::features::metrics::start_recording();
                }
                self.snap.power = win32::get_power_state();
                self.snap.sensors = crate::hardware::sensors::read_all();
                self.snap.metrics = crate::features::metrics::read_state();
            }
            MainMsg::MetricsToggleCompact(compact) => {
                self.metrics_compact = compact;
            }
            MainMsg::MetricsInterval(secs) => {
                if let Err(e) = crate::features::metrics::set_interval_secs(secs) {
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.snap.metrics.interval_secs = secs;
                }
            }
            MainMsg::OpenMetricsFolder => {
                let dir = crate::features::metrics::metrics_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = win32::open_shell_target(&dir.to_string_lossy());
            }
            MainMsg::ClearMetricsHistory => {
                crate::features::metrics::clear_history();
                self.snap.metrics = crate::features::metrics::read_state();
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn render_metrics(&self, ctx: &mut ViewContext<Self>, c: UiColors) -> Vec<View> {
        use crate::features::metrics::{
            build_rolling_window, iter_series_stats, nice_y_bounds, series_stats, CHART_BARS,
        };
        let m = &self.snap.metrics;
        let samples = &m.samples;
        let dark = self.snap.app.effective_dark;
        let mut out = Vec::new();

        // 1) Clean single-bar header + compact toolbar (Interval + rolling window span + Layout view)
        let rec = m.recording;
        let cnt_str = samples.len().to_string();
        let status_txt = if rec {
            tf("Recording · {0} samples", &[&cnt_str])
        } else {
            tf("Idle · {0} samples", &[&cnt_str])
        };

        let dot = Border::new()
            .width(8.0)
            .height(8.0)
            .corner_radius(CornerRadius::uniform(4.0))
            .vertical_alignment(VerticalAlignment::Center)
            .background(if rec {
                Brush::Solid(Color {
                    a: 255,
                    r: 0x39,
                    g: 0xD0,
                    b: 0x8A,
                })
            } else {
                c.tertiary
            });

        let rec_btn = Button::new()
            .style(ButtonStyle::Accent)
            .height(34.0)
            .padding(Thickness::new(14.0, 0.0, 14.0, 0.0))
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        FontIcon::new()
                            .glyph(if rec { "\u{E71A}" } else { "\u{E768}" })
                            .font_size(12.0)
                            .vertical_alignment(VerticalAlignment::Center),
                        TextBlock::new()
                            .text(if rec {
                                t("Stop")
                            } else {
                                t("Start collection")
                            })
                            .vertical_alignment(VerticalAlignment::Center),
                    )),
            )
            .on_click(ctx.message(MainMsg::ToggleMetricsRecording));

        let clr_btn = Button::new()
            .style(ButtonStyle::Default)
            .width(34.0)
            .height(34.0)
            .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
            .horizontal_content_alignment(HorizontalAlignment::Center)
            .is_enabled(!samples.is_empty() || m.storage_exists)
            .content(
                FontIcon::new()
                    .glyph("\u{E74D}")
                    .font_size(14.0)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .vertical_alignment(VerticalAlignment::Center),
            )
            .on_click(ctx.message(MainMsg::ClearMetricsHistory));

        let top_bar = Border::new()
            .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
            .content(
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(12.0)
                    .children((
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(0)
                            .children((
                                dot,
                                TextBlock::new()
                                    .text(status_txt)
                                    .font_size(13.5)
                                    .font_weight(FontWeight::SEMI_BOLD),
                            )),
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(1)
                            .children((rec_btn, clr_btn)),
                    )),
            )
            .into();

        let interval_choices: &[u32] = &[1, 3, 5, 10, 30];
        let mut interval_btns: Vec<View> = Vec::with_capacity(interval_choices.len());
        for &secs in interval_choices {
            let active = m.interval_secs == secs;
            let lbl = tf("{0} s", &[&secs.to_string()]);
            interval_btns.push(
                Button::new()
                    .style(if active {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Subtle
                    })
                    .height(28.0)
                    .padding(Thickness::new(9.0, 2.0, 9.0, 2.0))
                    .content(lbl)
                    .on_click(ctx.message(MainMsg::MetricsInterval(secs)))
                    .into(),
            );
        }

        let cw = build_rolling_window(samples, CHART_BARS);
        let range_txt = if samples.is_empty() {
            String::new()
        } else {
            format!("{} – {}", cw.start_label, cw.end_label)
        };

        let layout_switch = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(1)
            .children((
                Button::new()
                    .style(if self.metrics_compact {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Default
                    })
                    .width(30.0)
                    .height(28.0)
                    .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
                    .horizontal_content_alignment(HorizontalAlignment::Center)
                    .content(FontIcon::new().glyph("\u{F0E2}").font_size(13.0))
                    .on_click(ctx.message(MainMsg::MetricsToggleCompact(true))),
                Button::new()
                    .style(if !self.metrics_compact {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Default
                    })
                    .width(30.0)
                    .height(28.0)
                    .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
                    .horizontal_content_alignment(HorizontalAlignment::Center)
                    .content(FontIcon::new().glyph("\u{E8FD}").font_size(13.0))
                    .on_click(ctx.message(MainMsg::MetricsToggleCompact(false))),
            ));

        let left_toolbar = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .children((
                TextBlock::new()
                    .text(t("Interval"))
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .children(interval_btns),
                TextBlock::new()
                    .text(range_txt)
                    .font_size(12.0)
                    .foreground(c.tertiary)
                    .margin(Thickness::new(4.0, 0.0, 0.0, 0.0))
                    .vertical_alignment(VerticalAlignment::Center),
            ));

        let toolbar_row = Border::new()
            .padding(Thickness::new(16.0, 10.0, 16.0, 10.0))
            .content(
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(10.0)
                    .children((left_toolbar, layout_switch)),
            )
            .into();

        out.push(grouped_card_with_dividers(vec![top_bar, toolbar_row], c));

        // 2) Rolling Real-Time Sensor Tiles isolated per-card as Components for instant <1ms hover
        let buckets = &cw.buckets;
        let time_labels: Vec<String> = buckets
            .iter()
            .map(|slot| {
                slot.as_ref()
                    .map(|s| s.time_label.clone())
                    .unwrap_or_default()
            })
            .collect();
        let empty_label = if rec {
            t("Waiting for sample…")
        } else {
            t("No data")
        };
        let is_wide = !self.metrics_compact;
        let dgpu_sleeping = self.snap.sensors.dgpu_power_state == "sleeping";

        let build_tile = |id: &'static str,
                          glyph: &str,
                          title: &str,
                          unit_label: &str,
                          decimals: usize,
                          min_span: f32,
                          fixed_0_100: bool,
                          rgb: (u8, u8, u8),
                          extract: fn(&crate::features::metrics::MetricSample) -> Option<f32>|
         -> View {
            let win_vals: Vec<Option<f32>> = buckets
                .iter()
                .map(|slot| slot.as_ref().and_then(extract))
                .collect();
            let win_stats = series_stats(&win_vals);
            let (y_min, y_max, y_ticks) = match win_stats {
                Some((mn, _, _, mx)) => nice_y_bounds(mn, mx, min_span, fixed_0_100),
                None => (0.0, 100.0, [100.0, 67.0, 33.0, 0.0]),
            };

            let fmt_num = |v: f32| -> String {
                if decimals >= 2 {
                    format!("{:.2}", v)
                } else if decimals == 1 {
                    format!("{:.1}", v)
                } else {
                    format!("{:.0}", v)
                }
            };

            let session_stats_txt = match iter_series_stats(samples.iter().map(extract)) {
                Some((mn, avg, _, mx)) => tf(
                    "Min {0} · Avg {1} · Max {2}",
                    &[&fmt_num(mn), &fmt_num(avg), &fmt_num(mx)],
                ),
                None => String::new(),
            };

            let sleep_cols: Vec<bool> = if id == "gpu_temp" {
                buckets
                    .iter()
                    .map(|slot| slot.as_ref().is_some_and(|s| s.dgpu_sleeping))
                    .collect()
            } else {
                Vec::new()
            };
            let sleeping_now = id == "gpu_temp" && dgpu_sleeping;
            let cur_val_str = if sleeping_now {
                t("Sleeping")
            } else {
                win_stats
                    .map(|(_, _, cur, _)| fmt_num(cur))
                    .unwrap_or_else(|| "—".to_string())
            };

            component::<MetricTile>(
                id,
                MetricTileInput {
                    glyph: glyph.to_string(),
                    title: title.to_string(),
                    stats_summary: session_stats_txt,
                    cur_val_str,
                    unit_label: unit_label.to_string(),
                    empty_label: empty_label.clone(),
                    sleeping_now,
                    is_wide,
                    dark,
                    time_labels: time_labels.clone(),
                    vals: win_vals,
                    sleep_cols,
                    y_min,
                    y_max,
                    y_ticks,
                    x_ticks: cw.x_ticks.clone(),
                    rgb,
                    decimals,
                    ui_colors: c,
                },
            )
            .into()
        };

        let unit_rpm = t("rpm");
        let unit_watts = t("W§unit");
        let unit_gb = t("GB§unit");
        let unit_ghz = t("GHz§unit");
        let unit_mhz = t("MHz§unit");

        let mut tiles = vec![
            build_tile(
                "cpu_temp",
                "\u{E9CA}",
                &t("CPU temperature"),
                "°C",
                0,
                25.0,
                false,
                (0xF5, 0xB2, 0x38),
                |s| s.cpu_temp_c,
            ),
            build_tile(
                "cpu_load",
                "\u{E950}",
                &t("CPU load"),
                "%",
                0,
                100.0,
                true,
                (0x29, 0xC7, 0xE8),
                |s| s.cpu_load_pct,
            ),
            build_tile(
                "cpu_clock",
                "\u{E945}",
                &t("CPU clock"),
                &unit_ghz,
                2,
                1.0,
                false,
                (0x74, 0xE2, 0x91),
                |s| s.cpu_clock_ghz,
            ),
            build_tile(
                "fan1",
                "\u{E945}",
                &t("Fan 1"),
                &unit_rpm,
                0,
                600.0,
                false,
                (0x39, 0xD0, 0x8A),
                |s| s.fan1_rpm,
            ),
            build_tile(
                "fan2",
                "\u{E945}",
                &t("Fan 2"),
                &unit_rpm,
                0,
                600.0,
                false,
                (0x39, 0xD0, 0x8A),
                |s| s.fan2_rpm,
            ),
            build_tile(
                "battery_pct",
                "\u{E83F}",
                &t("Battery level"),
                "%",
                0,
                10.0,
                false,
                (0x34, 0xD3, 0x99),
                |s| s.battery_pct,
            ),
            build_tile(
                "battery",
                "\u{E945}",
                &t("Battery power"),
                &unit_watts,
                1,
                12.0,
                false,
                (0xA8, 0x79, 0xF7),
                |s| s.battery_watts_mag,
            ),
            build_tile(
                "battery_temp",
                "\u{E9CA}",
                &t("Battery temperature"),
                "°C",
                0,
                15.0,
                false,
                (0xF5, 0x9E, 0x0B),
                |s| s.battery_temp_c,
            ),
            build_tile(
                "ram",
                "\u{E964}",
                &t("Memory"),
                &unit_gb,
                1,
                0.8,
                false,
                (0x58, 0xAE, 0xFF),
                |s| s.ram_used_gb,
            ),
        ];

        let has_charger_samples = samples.iter().any(|s| s.charger_watts.is_some());
        if has_charger_samples || self.snap.sensors.charger_watts.is_some() {
            tiles.push(build_tile(
                "charger",
                "\u{E83E}",
                &t("Charger power"),
                &unit_watts,
                0,
                30.0,
                false,
                (0x22, 0xD3, 0xEE),
                |s| s.charger_watts,
            ));
        }

        let has_gpu_samples = samples.iter().any(|s| {
            s.gpu_temp_c.is_some_and(|v| v > 0.0)
                || s.gpu_power_w.is_some_and(|v| v > 0.0)
                || s.gpu_clock_mhz.is_some_and(|v| v > 0.0)
                || s.gpu_load_pct.is_some_and(|v| v > 0.0)
        });
        let dgpu_active = self.snap.sensors.dgpu_power_state == "active"
            || self.snap.sensors.gpu_temp_c.is_some();
        if has_gpu_samples || dgpu_active {
            tiles.push(build_tile(
                "gpu_temp",
                "\u{F211}",
                &t("dGPU temperature"),
                "°C",
                0,
                25.0,
                false,
                (0xFF, 0x78, 0x5A),
                |s| if s.dgpu_sleeping { None } else { s.gpu_temp_c },
            ));
            tiles.push(build_tile(
                "gpu_load",
                "\u{F211}",
                &t("dGPU load"),
                "%",
                0,
                100.0,
                true,
                (0xFB, 0x92, 0x3C),
                |s| s.gpu_load_pct,
            ));
            tiles.push(build_tile(
                "gpu_power",
                "\u{E945}",
                &t("dGPU power"),
                &unit_watts,
                1,
                15.0,
                false,
                (0xFB, 0x71, 0x85),
                |s| s.gpu_power_w,
            ));
            tiles.push(build_tile(
                "gpu_clock",
                "\u{EC4A}",
                &t("dGPU clock"),
                &unit_mhz,
                0,
                400.0,
                false,
                (0xF4, 0x72, 0xB6),
                |s| s.gpu_clock_mhz,
            ));
        }

        if is_wide {
            for view in tiles {
                out.push(grouped_card(vec![view]));
            }
        } else {
            let mut pending_half: Option<View> = None;
            for view in tiles {
                if let Some(left) = pending_half.take() {
                    out.push(
                        Grid::new()
                            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                            .column_spacing(12.0)
                            .children((
                                Border::new()
                                    .grid_column(0)
                                    .content(grouped_card(vec![left])),
                                Border::new()
                                    .grid_column(1)
                                    .content(grouped_card(vec![view])),
                            ))
                            .into(),
                    );
                } else {
                    pending_half = Some(view);
                }
            }
            if let Some(rem) = pending_half.take() {
                // Center odd final card neatly like Home quick tiles
                out.push(
                    Grid::new()
                        .columns([
                            GridLength::Star(1.0),
                            GridLength::Star(2.0),
                            GridLength::Star(1.0),
                        ])
                        .children((Border::new()
                            .grid_column(1)
                            .content(grouped_card(vec![rem])),))
                        .into(),
                );
            }
        }

        if dgpu_sleeping && !has_gpu_samples {
            out.push(grouped_card(vec![info_row(
                Some("\u{E708}"),
                &t("Discrete GPU is sleeping"),
                None,
                None,
                c,
            )]));
        }

        // 3) Lightweight CSV log cadence & HWiNFO64 export options
        let flush_items = vec![
            t("Off"),
            t("Every minute"),
            t("Every 5 minutes"),
            t("Every 30 minutes"),
            t("Every hour"),
        ];
        let flush_sel = match m.csv_flush_secs {
            60 => Some(1),
            300 => Some(2),
            1800 => Some(3),
            3600 => Some(4),
            _ => Some(0),
        };
        let csv_flush_row: View = Border::new()
            .padding(Thickness::new(18.0, 12.0, 18.0, 12.0))
            .content(
                Grid::new()
                    .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(14.0)
                    .children((
                        FontIcon::new()
                            .glyph("\u{E74E}")
                            .font_size(16.0)
                            .foreground(c.secondary)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(0),
                        StackPanel::new()
                            .spacing(2.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(1)
                            .children((
                                TextBlock::new()
                                    .text(t("Save logs"))
                                    .font_size(14.0)
                                    .font_weight(FontWeight::SEMI_BOLD),
                                TextBlock::new()
                                    .text(t("Buffers samples in memory and flushes to %LocalAppData%\\HSuper\\Metrics\\session_YYYY-MM-DD.csv on the chosen schedule (and on Stop)."))
                                    .font_size(12.0)
                                    .foreground(c.secondary)
                                    .text_wrapping(TextWrapping::Wrap),
                            )),
                        ComboBox::new()
                            .min_width(175.0)
                            .items_source(flush_items)
                            .selected_index(flush_sel)
                            .vertical_alignment(VerticalAlignment::Center)
                            .grid_column(2)
                            .on_selection_changed(ctx.callback(MainMsg::MetricsCsvFlushChanged)),
                    )),
            )
            .into();

        let mut storage_rows = vec![
            csv_flush_row,
            toggle_row(
                Some("\u{E9D9}"),
                &t("Export sensors to HWiNFO64"),
                Some(&t("Writes passive EC temperatures, fan speeds and battery watts to HKCU\\Software\\HWiNFO64\\Sensors\\Custom\\H-Super without waking the dGPU.")),
                m.hwinfo_export,
                true,
                c,
                ctx.callback(MainMsg::ToggleHwinfoExport),
            ),
        ];
        if m.storage_exists || m.csv_flush_secs > 0 {
            storage_rows.push(action_row(
                Some("\u{E8B7}"),
                &t("Open metrics folder"),
                None,
                None,
                c,
                ctx.message(MainMsg::OpenMetricsFolder),
            ));
        }
        out.push(section_title(&t("Telemetry export")));
        out.push(grouped_card_with_dividers(storage_rows, c));

        out
    }
}

#[derive(Clone, PartialEq)]
struct MetricTileInput {
    glyph: String,
    title: String,
    stats_summary: String,
    cur_val_str: String,
    unit_label: String,
    empty_label: String,
    sleeping_now: bool,
    is_wide: bool,
    dark: bool,
    time_labels: Vec<String>,
    vals: Vec<Option<f32>>,
    sleep_cols: Vec<bool>,
    y_min: f32,
    y_max: f32,
    y_ticks: [f32; 4],
    x_ticks: Vec<String>,
    rgb: (u8, u8, u8),
    decimals: usize,
    ui_colors: UiColors,
}

#[derive(Clone)]
enum MetricTileMsg {
    HoverCol(usize),
    ClearHover,
    PlotResized,
    SlotOpened(usize),
}

type RasterKey = (u32, u32, bool, bool, u32, u32, Vec<Option<u32>>, Vec<bool>);

#[derive(Default)]
struct RasterPlotState {
    slots: [Option<EncodedImage>; 2],
    active_slot: usize,
    pending_slot: Option<usize>,
    last_key: Option<RasterKey>,
}

struct MetricTile {
    hover_col: Option<usize>,
    last_hover_sent: Rc<Cell<Option<usize>>>,
    plot_width: Rc<Cell<f64>>,
    plot_scale: Rc<Cell<f64>>,
    plot_host_ref: ElementRef<Grid>,
    _plot_host_obs: ElementObservation,
    raster: RefCell<RasterPlotState>,
    slot_opened_cbs: [Callback<()>; 2],
    hit_overlay_view: View,
}

fn sync_raster_plot(
    raster: &mut RasterPlotState,
    input: &MetricTileInput,
    plot_w: f64,
    scale: f64,
) {
    use crate::features::metrics::render_chart_png;

    if !input.vals.iter().any(|v| v.is_some()) && !input.sleep_cols.iter().any(|&b| b) {
        raster.slots = [None, None];
        raster.active_slot = 0;
        raster.pending_slot = None;
        raster.last_key = None;
        return;
    }

    let chart_h = if input.is_wide { 112.0 } else { 90.0 };
    let sc = scale.clamp(1.0, 4.0);
    let px_w = ((plot_w * sc).round() as u32).clamp(64, 2400);
    let px_h = ((chart_h * sc).round() as u32).clamp(48, 600);
    let key: RasterKey = (
        px_w,
        px_h,
        input.dark,
        input.is_wide,
        input.y_min.to_bits(),
        input.y_max.to_bits(),
        input.vals.iter().map(|v| v.map(f32::to_bits)).collect(),
        input.sleep_cols.clone(),
    );

    if raster.last_key.as_ref() == Some(&key) {
        return;
    }

    let png = render_chart_png(
        px_w,
        px_h,
        sc as f32,
        input.dark,
        &input.vals,
        &input.sleep_cols,
        input.y_min,
        input.y_max,
        input.rgb,
    );
    let img = EncodedImage::new(png);
    raster.last_key = Some(key);

    if raster.slots[raster.active_slot].is_none() {
        raster.slots[0] = Some(img);
        raster.slots[1] = None;
        raster.active_slot = 0;
        raster.pending_slot = None;
    } else {
        let target = 1 - raster.active_slot;
        raster.slots[target] = Some(img);
        raster.pending_slot = Some(target);
    }
}

impl Component for MetricTile {
    type Input = MetricTileInput;
    type Message = MetricTileMsg;

    fn create(input: &Self::Input, ctx: &ComponentContext<Self>) -> Self {
        use crate::features::metrics::CHART_BARS;

        let init_w = if input.is_wide { 560.0 } else { 250.0 };
        let plot_width = Rc::new(Cell::new(init_w));
        let plot_scale = Rc::new(Cell::new(1.0));
        let last_hover_sent = Rc::new(Cell::new(None));
        let plot_host_ref = ElementRef::<Grid>::new();

        let pw_obs = Rc::clone(&plot_width);
        let ps_obs = Rc::clone(&plot_scale);
        let resize_tx = ctx.sender();
        let last_notified = Rc::new(Cell::new((0.0f64, 1.0f64)));
        let _plot_host_obs = plot_host_ref.observe_composition_host(move |ev| {
            let (new_w, new_sc) = match ev {
                CompositionHostEvent::Ready { width, scale, .. }
                | CompositionHostEvent::Metrics { width, scale, .. } => (width, scale),
            };
            let sc = if new_sc.is_finite() && new_sc > 0.5 {
                new_sc
            } else {
                1.0
            };
            if new_w.is_finite() && new_w > 60.0 {
                pw_obs.set(new_w);
                ps_obs.set(sc);
                let (prev_w, prev_sc) = last_notified.get();
                if (new_w - prev_w).abs() > 2.0 || (sc - prev_sc).abs() > 0.05 {
                    last_notified.set((new_w, sc));
                    let _ = resize_tx.send(MetricTileMsg::PlotResized);
                }
            }
        });

        let pw_move = Rc::clone(&plot_width);
        let hover_state_move = Rc::clone(&last_hover_sent);
        let hover_tx_move = ctx.sender();
        let move_cb = RoutedCallback::new(move |info: PointerEventInfo| -> bool {
            if is_scrolling_recently() {
                if hover_state_move.take().is_some() {
                    let _ = hover_tx_move.send(MetricTileMsg::ClearHover);
                }
                return false;
            }
            let w = pw_move.get().max(1.0);
            let frac = (info.x / w).clamp(0.0, 0.9999);
            let col = (frac * CHART_BARS as f64) as usize;
            if hover_state_move.get() != Some(col) {
                hover_state_move.set(Some(col));
                let _ = hover_tx_move.send(MetricTileMsg::HoverCol(col));
            }
            false
        });

        let hover_state_exit = Rc::clone(&last_hover_sent);
        let hover_tx_exit = ctx.sender();
        let exit_cb = RoutedCallback::new(move |_info: PointerEventInfo| -> bool {
            if hover_state_exit.take().is_some() {
                let _ = hover_tx_exit.send(MetricTileMsg::ClearHover);
            }
            false
        });

        // Single transparent hit layer replaces 48 Border elements + 96 COM listeners per card.
        let hit_overlay_view: View = Border::new()
            .background(Brush::Solid(Color {
                a: 1,
                r: 0,
                g: 0,
                b: 0,
            }))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .vertical_alignment(VerticalAlignment::Stretch)
            .on_pointer_moved(move_cb)
            .on_pointer_exited(exit_cb)
            .into();

        let slot_opened_cbs = [
            ctx.message(MetricTileMsg::SlotOpened(0)),
            ctx.message(MetricTileMsg::SlotOpened(1)),
        ];

        let mut raster = RasterPlotState::default();
        sync_raster_plot(&mut raster, input, init_w, 1.0);

        Self {
            hover_col: None,
            last_hover_sent,
            plot_width,
            plot_scale,
            plot_host_ref,
            _plot_host_obs,
            raster: RefCell::new(raster),
            slot_opened_cbs,
            hit_overlay_view,
        }
    }

    fn input_changed(&mut self, input: &Self::Input, _ctx: &ComponentContext<Self>) {
        let w = self.plot_width.get().max(60.0);
        let sc = self.plot_scale.get();
        sync_raster_plot(&mut self.raster.borrow_mut(), input, w, sc);
    }

    fn update(&mut self, msg: Self::Message, _ctx: &ComponentContext<Self>) {
        match msg {
            MetricTileMsg::HoverCol(col) => {
                if !is_scrolling_recently() {
                    self.hover_col = Some(col);
                } else {
                    self.hover_col = None;
                    self.last_hover_sent.set(None);
                }
            }
            MetricTileMsg::ClearHover => {
                self.hover_col = None;
                self.last_hover_sent.set(None);
            }
            MetricTileMsg::PlotResized => {}
            MetricTileMsg::SlotOpened(slot) => {
                let mut r = self.raster.borrow_mut();
                if r.slots[slot].is_some()
                    && (r.pending_slot == Some(slot) || r.active_slot != slot)
                {
                    r.active_slot = slot;
                    r.pending_slot = None;
                }
            }
        }
    }

    fn view(&self, input: &Self::Input, _ctx: &mut ViewContext<Self>) -> View {
        use crate::features::metrics::{
            hover_point_for_labels_with_sleep, val_to_y, CHART_BARS, CHART_PAD_Y,
        };

        let c = &input.ui_colors;
        let (r, g, b) = input.rgb;
        let line_color = Color { a: 255, r, g, b };
        let line_brush = Brush::Solid(line_color);
        let chart_h = if input.is_wide { 112.0 } else { 90.0 };
        let plot_w = self.plot_width.get().max(60.0);
        let plot_sc = self.plot_scale.get();
        sync_raster_plot(&mut self.raster.borrow_mut(), input, plot_w, plot_sc);

        enum HoverKind {
            Value(usize, String, f32),
            Sleeping(usize, String),
        }

        let hovered_point = if is_scrolling_recently() {
            None
        } else {
            self.hover_col.and_then(|col| {
                let is_sleep_col = input.vals.get(col).and_then(|v| *v).is_none()
                    && input.sleep_cols.get(col).copied().unwrap_or(false);
                if is_sleep_col {
                    let lbl = input
                        .time_labels
                        .get(col)
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default();
                    Some(HoverKind::Sleeping(col, lbl))
                } else {
                    hover_point_for_labels_with_sleep(
                        &input.time_labels,
                        &input.vals,
                        &input.sleep_cols,
                        col,
                    )
                    .map(|(hv, lbl)| HoverKind::Value(col, lbl.to_string(), hv))
                }
            })
        };

        let fmt_val = |v: f32| -> String {
            if input.decimals >= 2 {
                format!("{v:.2}")
            } else if input.decimals == 1 {
                format!("{v:.1}")
            } else {
                format!("{v:.0}")
            }
        };

        let (big_val, show_unit, hover_ts, is_sleep_display) = match &hovered_point {
            Some(HoverKind::Value(_, ts_lbl, hv)) => {
                (fmt_val(*hv), true, Some(ts_lbl.clone()), false)
            }
            Some(HoverKind::Sleeping(_, ts_lbl)) => {
                let ts_opt = if ts_lbl.is_empty() {
                    None
                } else {
                    Some(ts_lbl.clone())
                };
                (t("Sleeping"), false, ts_opt, true)
            }
            None => (
                input.cur_val_str.clone(),
                !input.sleeping_now,
                None,
                input.sleeping_now,
            ),
        };

        let title_row = Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
            .column_spacing(8.0)
            .is_hit_test_visible(false)
            .children((
                FontIcon::new()
                    .glyph(input.glyph.clone())
                    .font_size(15.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(0),
                TextBlock::new()
                    .text(input.title.clone())
                    .font_size(13.5)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(1),
                TextBlock::new()
                    .text(input.stats_summary.clone())
                    .font_size(11.0)
                    .foreground(c.tertiary)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(2),
            ));

        let big_tb = TextBlock::new()
            .text(big_val)
            .font_size(if is_sleep_display { 21.0 } else { 25.0 })
            .font_weight(FontWeight::SEMI_BOLD)
            .foreground(if hover_ts.is_some() && !is_sleep_display {
                line_brush
            } else if is_sleep_display {
                c.secondary
            } else {
                Brush::Theme(ThemeBrush::PrimaryText)
            })
            .vertical_alignment(VerticalAlignment::Bottom);

        let ts_badge = TextBlock::new()
            .text(hover_ts.map(|ts| format!("· {ts}")).unwrap_or_default())
            .font_size(12.0)
            .foreground(if is_sleep_display {
                c.secondary
            } else {
                line_brush
            })
            .margin(Thickness::new(4.0, 0.0, 0.0, 4.0))
            .vertical_alignment(VerticalAlignment::Bottom);

        let val_row = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .is_hit_test_visible(false)
            .children((
                big_tb,
                TextBlock::new()
                    .text(if show_unit {
                        input.unit_label.clone()
                    } else {
                        String::new()
                    })
                    .font_size(13.0)
                    .foreground(c.secondary)
                    .margin(Thickness::new(0.0, 0.0, 0.0, 4.0))
                    .vertical_alignment(VerticalAlignment::Bottom),
                ts_badge,
            ));

        let fmt_y = |v: f32| -> String {
            if input.decimals > 0 {
                format!("{v:.1}")
            } else {
                format!("{v:.0}")
            }
        };

        let y_axis_col = Grid::new()
            .height(chart_h)
            .min_width(38.0)
            .is_hit_test_visible(false)
            .rows([
                GridLength::Star(1.0),
                GridLength::Star(1.0),
                GridLength::Star(1.0),
                GridLength::Star(1.0),
            ])
            .grid_column(0)
            .children((
                TextBlock::new()
                    .text(fmt_y(input.y_ticks[0]))
                    .font_size(10.5)
                    .foreground(c.tertiary)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Top)
                    .grid_row(0),
                TextBlock::new()
                    .text(fmt_y(input.y_ticks[1]))
                    .font_size(10.5)
                    .foreground(c.tertiary)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_row(1),
                TextBlock::new()
                    .text(fmt_y(input.y_ticks[2]))
                    .font_size(10.5)
                    .foreground(c.tertiary)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_row(2),
                TextBlock::new()
                    .text(fmt_y(input.y_ticks[3]))
                    .font_size(10.5)
                    .foreground(c.tertiary)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .grid_row(3),
            ));

        let (has_plot, slot0_src, slot1_src, active_slot) = {
            let rb = self.raster.borrow();
            (
                rb.slots[0].is_some() || rb.slots[1].is_some(),
                rb.slots[0].clone(),
                rb.slots[1].clone(),
                rb.active_slot,
            )
        };

        let chart_content: View = if has_plot {
            let plot_span = (chart_h - 2.0 * CHART_PAD_Y).max(8.0);
            let build_slot_img = |slot_idx: usize, src: Option<EncodedImage>| -> View {
                let mut img = Image::new()
                    .height(chart_h)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .vertical_alignment(VerticalAlignment::Stretch)
                    .stretch(Stretch::Fill)
                    .is_hit_test_visible(false)
                    .opacity(if active_slot == slot_idx { 1.0 } else { 0.0 })
                    .on_opened(self.slot_opened_cbs[slot_idx].clone());
                if let Some(s) = src {
                    img = img.source_data(s);
                }
                img.into()
            };
            let raster_layer: View = Grid::new()
                .is_hit_test_visible(false)
                .keyed_children([
                    keyed("s0", build_slot_img(0, slot0_src)),
                    keyed("s1", build_slot_img(1, slot1_src)),
                ])
                .into();

            let mut layers: Vec<View> = Vec::with_capacity(4);
            layers.push(raster_layer);

            if let Some(hover) = hovered_point {
                let (hc, y_px, dot_rgb, pill_text) = match hover {
                    HoverKind::Value(hc, ts_txt, hv) => (
                        hc,
                        val_to_y(hv, input.y_min, input.y_max, chart_h),
                        (r, g, b),
                        format!("{ts_txt} · {} {}", fmt_val(hv), input.unit_label),
                    ),
                    HoverKind::Sleeping(hc, ts_txt) => {
                        let sleep_lbl = t("Sleeping");
                        let text = if ts_txt.is_empty() {
                            sleep_lbl
                        } else {
                            format!("{ts_txt} · {sleep_lbl}")
                        };
                        (
                            hc,
                            (chart_h - CHART_PAD_Y - 1.5).max(CHART_PAD_Y + 4.0),
                            (148u8, 163u8, 184u8),
                            text,
                        )
                    }
                };
                let (dr, dg, db) = dot_rgb;
                let dot_brush = Brush::Solid(Color {
                    a: 255,
                    r: dr,
                    g: dg,
                    b: db,
                });
                let x_px = ((hc as f64 + 0.5) / CHART_BARS as f64) * plot_w;
                let guide_brush = Brush::Solid(Color {
                    a: if input.dark { 80 } else { 70 },
                    r: if input.dark { 255 } else { 0 },
                    g: if input.dark { 255 } else { 0 },
                    b: if input.dark { 255 } else { 0 },
                });
                let (halo_sz, core_sz) = if hc >= 1 && hc + 1 < CHART_BARS {
                    (12.0, 8.0)
                } else {
                    (7.5, 5.5)
                };

                let hover_layer: View = Grid::new()
                    .is_hit_test_visible(false)
                    .children((
                        Border::new()
                            .width(1.2)
                            .height(plot_span)
                            .vertical_alignment(VerticalAlignment::Top)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .margin(Thickness::new(
                                (x_px - 0.6).clamp(0.0, (plot_w - 1.2).max(0.0)),
                                CHART_PAD_Y,
                                0.0,
                                0.0,
                            ))
                            .background(guide_brush),
                        Ellipse::new()
                            .width(halo_sz)
                            .height(halo_sz)
                            .fill(Brush::Solid(Color {
                                a: 72,
                                r: dr,
                                g: dg,
                                b: db,
                            }))
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .vertical_alignment(VerticalAlignment::Top)
                            .margin(Thickness::new(
                                (x_px - halo_sz * 0.5).clamp(0.0, (plot_w - halo_sz).max(0.0)),
                                (y_px - halo_sz * 0.5).clamp(0.0, chart_h - halo_sz),
                                0.0,
                                0.0,
                            )),
                        Ellipse::new()
                            .width(core_sz)
                            .height(core_sz)
                            .fill(dot_brush)
                            .stroke(Brush::Theme(ThemeBrush::CardBackground))
                            .stroke_thickness(1.8)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .vertical_alignment(VerticalAlignment::Top)
                            .margin(Thickness::new(
                                (x_px - core_sz * 0.5).clamp(0.0, (plot_w - core_sz).max(0.0)),
                                (y_px - core_sz * 0.5).clamp(0.0, chart_h - core_sz),
                                0.0,
                                0.0,
                            )),
                    ))
                    .into();
                layers.push(hover_layer);

                let left_w = (hc as f64).max(0.001);
                let right_w = ((CHART_BARS - 1 - hc) as f64).max(0.001);
                let pill_top = if y_px >= 34.0 {
                    (y_px - 30.0).max(2.0)
                } else {
                    (y_px + 10.0).min(chart_h - 24.0)
                };
                let badge_layer: View = Grid::new()
                    .is_hit_test_visible(false)
                    .columns([
                        GridLength::Star(left_w),
                        GridLength::Auto,
                        GridLength::Star(right_w),
                    ])
                    .children((Border::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Top)
                        .margin(Thickness::new(0.0, pill_top, 0.0, 0.0))
                        .padding(Thickness::new(8.0, 3.0, 8.0, 3.0))
                        .corner_radius(CornerRadius::uniform(5.0))
                        .background(Brush::Solid(Color {
                            a: if input.dark { 232 } else { 242 },
                            r: if input.dark { 26 } else { 255 },
                            g: if input.dark { 31 } else { 255 },
                            b: if input.dark { 39 } else { 255 },
                        }))
                        .border_thickness(Thickness::uniform(1.0))
                        .border_brush(Brush::Solid(Color {
                            a: 120,
                            r: dr,
                            g: dg,
                            b: db,
                        }))
                        .content(
                            TextBlock::new()
                                .text(pill_text)
                                .font_size(11.0)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .foreground(Brush::Theme(ThemeBrush::PrimaryText)),
                        ),))
                    .into();
                layers.push(badge_layer);
            }

            layers.push(self.hit_overlay_view.clone());

            Grid::new()
                .height(chart_h)
                .grid_column(1)
                .element_ref(&self.plot_host_ref)
                .children(layers)
                .into()
        } else {
            Grid::new()
                .height(chart_h)
                .grid_column(1)
                .element_ref(&self.plot_host_ref)
                .children((Border::new()
                    .height(chart_h)
                    .is_hit_test_visible(false)
                    .corner_radius(CornerRadius::uniform(6.0))
                    .border_thickness(Thickness::uniform(1.0))
                    .border_brush(c.divider)
                    .content(
                        TextBlock::new()
                            .text(input.empty_label.clone())
                            .font_size(12.0)
                            .foreground(c.tertiary)
                            .horizontal_alignment(HorizontalAlignment::Center)
                            .vertical_alignment(VerticalAlignment::Center),
                    ),))
                .into()
        };

        let plot_grid = Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0)])
            .column_spacing(8.0)
            .children((y_axis_col, chart_content));

        let mut children: Vec<View> = vec![title_row.into(), val_row.into(), plot_grid.into()];
        if input.x_ticks.len() == 6 {
            let x_axis = Grid::new()
                .margin(Thickness::new(46.0, 0.0, 0.0, 0.0))
                .is_hit_test_visible(false)
                .columns([
                    GridLength::Star(1.0),
                    GridLength::Star(1.0),
                    GridLength::Star(1.0),
                    GridLength::Star(1.0),
                    GridLength::Star(1.0),
                    GridLength::Star(1.0),
                ])
                .children((
                    TextBlock::new()
                        .text(input.x_ticks[0].clone())
                        .font_size(10.5)
                        .foreground(c.tertiary)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .grid_column(0),
                    TextBlock::new()
                        .text(input.x_ticks[1].clone())
                        .font_size(10.5)
                        .foreground(c.tertiary)
                        .horizontal_alignment(HorizontalAlignment::Center)
                        .grid_column(1),
                    TextBlock::new()
                        .text(input.x_ticks[2].clone())
                        .font_size(10.5)
                        .foreground(c.tertiary)
                        .horizontal_alignment(HorizontalAlignment::Center)
                        .grid_column(2),
                    TextBlock::new()
                        .text(input.x_ticks[3].clone())
                        .font_size(10.5)
                        .foreground(c.tertiary)
                        .horizontal_alignment(HorizontalAlignment::Center)
                        .grid_column(3),
                    TextBlock::new()
                        .text(input.x_ticks[4].clone())
                        .font_size(10.5)
                        .foreground(c.tertiary)
                        .horizontal_alignment(HorizontalAlignment::Center)
                        .grid_column(4),
                    TextBlock::new()
                        .text(input.x_ticks[5].clone())
                        .font_size(10.5)
                        .foreground(c.tertiary)
                        .horizontal_alignment(HorizontalAlignment::Right)
                        .grid_column(5),
                ));
            children.push(x_axis.into());
        }

        Border::new()
            .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
            .content(StackPanel::new().spacing(6.0).children(children))
            .into()
    }
}
