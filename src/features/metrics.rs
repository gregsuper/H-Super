use crate::hardware::sensors::{self, SensorSnapshot};
use crate::native::{
    registry::{self, H_SUPER_KEY},
    win32, wmi,
};
use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

pub const MAX_MEMORY_SAMPLES: usize = 3600;
pub const CHART_BARS: usize = 48;
pub const CHART_PAD_Y: f64 = 6.0;
const HWINFO_ROOT: &str = r"Software\HWiNFO64\Sensors\Custom\H-Super";

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MetricSample {
    pub ts: i64,
    #[serde(default)]
    pub time_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_temp_c: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_load_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_clock_ghz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_temp_c: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_power_w: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_clock_mhz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_load_pct: Option<f32>,
    #[serde(default)]
    pub dgpu_sleeping: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan1_rpm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan2_rpm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_watts_mag: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_watts_signed: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_temp_c: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charger_watts: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_used_gb: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_total_gb: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsState {
    pub recording: bool,
    pub interval_secs: u32,
    pub csv_flush_secs: u32,
    pub hwinfo_export: bool,
    pub storage_exists: bool,
    pub samples: Vec<MetricSample>,
}

#[derive(Debug, Clone)]
pub struct ChartWindow {
    pub buckets: Vec<Option<MetricSample>>,
    pub x_ticks: Vec<String>,
    pub start_label: String,
    pub end_label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartFillSlice {
    pub x: f64,
    pub y_top: f64,
    pub width: f64,
    pub height: f64,
    pub upper_height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartSegment {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartPoint {
    pub col: usize,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartGeometry {
    pub slices: Vec<ChartFillSlice>,
    pub segments: Vec<ChartSegment>,
    pub vertices: Vec<ChartPoint>,
    pub solo_point: Option<ChartPoint>,
}

#[derive(Default)]
struct MetricsStore {
    recording: bool,
    generation: u64,
    interval_gen: u64,
    interval_secs: u32,
    csv_flush_secs: u32,
    hwinfo_export: bool,
    pending_csv: Vec<MetricSample>,
    samples: VecDeque<MetricSample>,
}

static STORE: OnceLock<(Mutex<MetricsStore>, Condvar)> = OnceLock::new();
static UI_REFRESH_CB: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn register_ui_refresh<F: Fn() + Send + Sync + 'static>(f: F) {
    let _ = UI_REFRESH_CB.set(Box::new(f));
}

fn notify_ui_refresh() {
    if let Some(cb) = UI_REFRESH_CB.get() {
        cb();
    }
}

pub fn normalize_interval(secs: u32) -> u32 {
    match secs {
        1 | 3 | 5 | 10 | 30 => secs,
        _ => 5,
    }
}

pub fn normalize_csv_flush(secs: u32) -> u32 {
    match secs {
        0 | 60 | 300 | 1800 | 3600 => secs,
        _ => 0,
    }
}

fn store() -> &'static (Mutex<MetricsStore>, Condvar) {
    STORE.get_or_init(|| {
        let legacy_csv =
            registry::read_hkcu_flag(H_SUPER_KEY, "App.MetricsCsvLog").unwrap_or(false);
        let flush_secs = registry::read_hkcu_dword(H_SUPER_KEY, "App.MetricsCsvFlushSecs")
            .map(normalize_csv_flush)
            .unwrap_or(if legacy_csv { 60 } else { 0 });
        (
            Mutex::new(MetricsStore {
                recording: false,
                generation: 0,
                interval_gen: 0,
                interval_secs: normalize_interval(
                    registry::read_hkcu_dword(H_SUPER_KEY, "App.MetricsIntervalSecs").unwrap_or(5),
                ),
                csv_flush_secs: flush_secs,
                hwinfo_export: registry::read_hkcu_flag(H_SUPER_KEY, "App.HwinfoExport")
                    .unwrap_or(false),
                pending_csv: Vec::new(),
                samples: VecDeque::new(),
            }),
            Condvar::new(),
        )
    })
}

pub fn metrics_dir() -> PathBuf {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("HSuper")
        .join("Metrics")
}

fn format_ts_local(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0) {
        chrono::LocalResult::Single(dt) => dt.format("%H:%M:%S").to_string(),
        _ => {
            let secs = ts.rem_euclid(86_400);
            format!(
                "{:02}:{:02}:{:02}",
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60
            )
        }
    }
}

fn date_for_ts(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0) {
        chrono::LocalResult::Single(dt) => dt.format("%Y-%m-%d").to_string(),
        _ => Local::now().format("%Y-%m-%d").to_string(),
    }
}

fn fmt_opt(val: Option<f32>, dec: usize) -> String {
    match val {
        Some(v) if dec == 0 => format!("{v:.0}"),
        Some(v) if dec == 2 => format!("{v:.2}"),
        Some(v) => format!("{v:.1}"),
        None => String::new(),
    }
}

fn append_csv_batch(items: &[MetricSample]) {
    append_csv_batch_in(&metrics_dir(), items);
}

fn append_csv_batch_in(dir: &Path, items: &[MetricSample]) {
    if items.is_empty() {
        return;
    }
    if fs::create_dir_all(dir).is_err() {
        return;
    }

    let mut idx = 0usize;
    while idx < items.len() {
        let day = date_for_ts(items[idx].ts);
        let path = dir.join(format!("session_{day}.csv"));
        let write_header =
            !path.exists() || fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(true);
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
            let mut w = BufWriter::new(file);
            if write_header {
                let _ = writeln!(
                    w,
                    "timestamp,cpu_temp_c,cpu_load_pct,cpu_clock_ghz,fan1_rpm,fan2_rpm,battery_pct,battery_watts,battery_temp_c,charger_watts,ram_used_gb,gpu_temp_c,gpu_load_pct,gpu_power_w,gpu_clock_mhz"
                );
            }
            while idx < items.len() && date_for_ts(items[idx].ts) == day {
                let s = &items[idx];
                let _ = writeln!(
                    w,
                    "{day} {},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                    s.time_label,
                    fmt_opt(s.cpu_temp_c, 1),
                    fmt_opt(s.cpu_load_pct, 1),
                    fmt_opt(s.cpu_clock_ghz, 2),
                    fmt_opt(s.fan1_rpm, 0),
                    fmt_opt(s.fan2_rpm, 0),
                    fmt_opt(s.battery_pct, 0),
                    fmt_opt(s.battery_watts_signed, 2),
                    fmt_opt(s.battery_temp_c, 1),
                    fmt_opt(s.charger_watts, 0),
                    fmt_opt(s.ram_used_gb, 2),
                    fmt_opt(s.gpu_temp_c, 1),
                    fmt_opt(s.gpu_load_pct, 0),
                    fmt_opt(s.gpu_power_w, 1),
                    fmt_opt(s.gpu_clock_mhz, 0),
                );
                idx += 1;
            }
            let _ = w.flush();
        } else {
            idx += 1;
        }
    }
}

fn any_csv_exists() -> bool {
    let dir = metrics_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return false;
    };
    rd.flatten()
        .any(|e| e.path().extension().is_some_and(|ext| ext == "csv"))
}

pub fn push_sample_into(buf: &mut VecDeque<MetricSample>, sample: MetricSample) {
    if buf.len() >= MAX_MEMORY_SAMPLES {
        buf.pop_front();
    }
    buf.push_back(sample);
}

fn sample_from_sensors(
    now: DateTime<Local>,
    s: &SensorSnapshot,
    pwr: &win32::PowerState,
    bw: Option<f64>,
    ram: Option<(u8, f32, f32)>,
    cpu_clock_ghz: Option<f32>,
) -> MetricSample {
    let dgpu_sleeping = s.dgpu_power_state == "sleeping";
    MetricSample {
        ts: now.timestamp(),
        time_label: now.format("%H:%M:%S").to_string(),
        cpu_temp_c: s.cpu_temp_c.map(f32::from),
        cpu_load_pct: s.cpu_load_pct.map(f32::from),
        cpu_clock_ghz,
        gpu_temp_c: if dgpu_sleeping {
            None
        } else {
            s.gpu_temp_c.map(|v| v as f32)
        },
        gpu_power_w: if dgpu_sleeping {
            Some(0.0)
        } else {
            s.gpu_power_w
        },
        gpu_clock_mhz: if dgpu_sleeping {
            Some(0.0)
        } else {
            s.gpu_clock_mhz.map(|v| v as f32)
        },
        gpu_load_pct: if dgpu_sleeping {
            Some(0.0)
        } else {
            s.gpu_util_pct.map(f32::from)
        },
        dgpu_sleeping,
        fan1_rpm: s.fan1_rpm.map(f32::from),
        fan2_rpm: s.fan2_rpm.map(f32::from),
        battery_pct: pwr.percent.map(f32::from),
        battery_watts_mag: bw.map(|w| w.abs() as f32),
        battery_watts_signed: bw.map(|w| w as f32),
        battery_temp_c: s.battery_temp_c.map(f32::from),
        charger_watts: s.charger_watts.map(f32::from),
        ram_pct: ram.map(|(pct, _, _)| f32::from(pct)),
        ram_used_gb: ram.map(|(_, u, _)| u),
        ram_total_gb: ram.map(|(_, _, t)| t),
    }
}

fn capture_one_sample() -> (MetricSample, SensorSnapshot, Option<f64>) {
    let s = sensors::read_all();
    let pwr = win32::get_power_state();
    let bw = wmi::query_battery_watts();
    let ram = win32::memory_usage();
    let cpu_clock_ghz = win32::read_cpu_clock_ghz();
    let sample = sample_from_sensors(Local::now(), &s, &pwr, bw, ram, cpu_clock_ghz);
    (sample, s, bw)
}

pub fn start_recording() {
    let (lock, cvar) = store();
    let gen = {
        let mut st = lock.lock().unwrap();
        if st.recording {
            return;
        }
        st.recording = true;
        st.generation = st.generation.wrapping_add(1);
        st.generation
    };
    cvar.notify_all();

    std::thread::spawn(move || {
        let mut last_flush = std::time::Instant::now();
        let mut next_deadline = std::time::Instant::now();
        loop {
            let (sample, raw_sensors, bw) = capture_one_sample();
            let (flush_batch, hwinfo, iv_gen, iv_secs) = {
                let mut st = lock.lock().unwrap();
                if !st.recording || st.generation != gen {
                    break;
                }
                push_sample_into(&mut st.samples, sample.clone());
                let batch = if st.csv_flush_secs > 0 {
                    st.pending_csv.push(sample);
                    if last_flush.elapsed() >= Duration::from_secs(u64::from(st.csv_flush_secs))
                        || st.pending_csv.len() >= 7200
                    {
                        last_flush = std::time::Instant::now();
                        Some(std::mem::take(&mut st.pending_csv))
                    } else {
                        None
                    }
                } else {
                    None
                };
                (batch, st.hwinfo_export, st.interval_gen, st.interval_secs)
            };
            if hwinfo {
                export_hwinfo(&raw_sensors, bw);
            }
            if let Some(items) = flush_batch {
                append_csv_batch(&items);
            }
            notify_ui_refresh();

            let interval = Duration::from_secs(u64::from(iv_secs));
            let now = std::time::Instant::now();
            next_deadline += interval;
            if next_deadline <= now {
                next_deadline = now + interval;
            }
            let wait_for = next_deadline.saturating_duration_since(now);

            let mut st = lock.lock().unwrap();
            let res = cvar.wait_timeout_while(st, wait_for, |s| {
                s.recording && s.generation == gen && s.interval_gen == iv_gen
            });
            st = res.unwrap_or_else(|e| e.into_inner()).0;
            if !st.recording || st.generation != gen {
                break;
            }
            if st.interval_gen != iv_gen {
                next_deadline = std::time::Instant::now();
            }
        }
    });
}

pub fn clear_hwinfo_sensors() {
    registry::delete_hkcu_tree(HWINFO_ROOT);
}

pub fn stop_recording() {
    let (lock, cvar) = store();
    let flush_batch = {
        let mut st = lock.lock().unwrap();
        st.recording = false;
        st.generation = st.generation.wrapping_add(1);
        if st.csv_flush_secs > 0 && !st.pending_csv.is_empty() {
            Some(std::mem::take(&mut st.pending_csv))
        } else {
            None
        }
    };
    cvar.notify_all();
    if let Some(items) = flush_batch {
        append_csv_batch(&items);
    }
    clear_hwinfo_sensors();
}

pub fn set_interval_secs(secs: u32) -> Result<(), String> {
    let norm = normalize_interval(secs);
    registry::write_hkcu_dword(H_SUPER_KEY, "App.MetricsIntervalSecs", Some(norm))?;
    let (lock, cvar) = store();
    {
        let mut st = lock.lock().unwrap();
        st.interval_secs = norm;
        st.interval_gen = st.interval_gen.wrapping_add(1);
    }
    cvar.notify_all();
    Ok(())
}

pub fn set_csv_flush_secs(secs: u32) -> Result<(), String> {
    let norm = normalize_csv_flush(secs);
    registry::write_hkcu_dword(H_SUPER_KEY, "App.MetricsCsvFlushSecs", Some(norm))?;
    let (lock, _) = store();
    let flush_items = {
        let mut st = lock.lock().unwrap();
        let was = st.csv_flush_secs;
        st.csv_flush_secs = norm;
        if norm == 0 {
            st.pending_csv.clear();
            None
        } else if was == 0 && !st.samples.is_empty() && st.pending_csv.is_empty() {
            let tail: Vec<_> = st.samples.iter().rev().take(60).cloned().collect();
            Some(tail.into_iter().rev().collect())
        } else if !st.pending_csv.is_empty() {
            Some(std::mem::take(&mut st.pending_csv))
        } else {
            None
        }
    };
    if let Some(items) = flush_items {
        append_csv_batch(&items);
    }
    Ok(())
}

pub fn set_hwinfo_export(enabled: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "App.HwinfoExport", Some(enabled))?;
    let (lock, _) = store();
    {
        let mut st = lock.lock().unwrap();
        st.hwinfo_export = enabled;
    }
    if !enabled {
        clear_hwinfo_sensors();
    }
    Ok(())
}

pub fn clear_history() {
    let (lock, _) = store();
    {
        let mut st = lock.lock().unwrap();
        st.samples.clear();
        st.pending_csv.clear();
    }
    clear_hwinfo_sensors();
    if let Ok(rd) = fs::read_dir(metrics_dir()) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e == "csv" || e == "jsonl") {
                let _ = fs::remove_file(p);
            }
        }
    }
}

pub fn read_state() -> MetricsState {
    let (lock, _) = store();
    let st = lock.lock().unwrap();
    MetricsState {
        recording: st.recording,
        interval_secs: st.interval_secs,
        csv_flush_secs: st.csv_flush_secs,
        hwinfo_export: st.hwinfo_export,
        storage_exists: any_csv_exists(),
        samples: st.samples.iter().cloned().collect(),
    }
}

pub fn iter_series_stats(vals: impl Iterator<Item = Option<f32>>) -> Option<(f32, f32, f32, f32)> {
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    let mut sum = 0.0f32;
    let mut count = 0usize;
    let mut cur_v = None;
    for v in vals.flatten() {
        min_v = min_v.min(v);
        max_v = max_v.max(v);
        sum += v;
        count += 1;
        cur_v = Some(v);
    }
    cur_v.map(|c| (min_v, sum / count.max(1) as f32, c, max_v))
}

pub fn series_stats(vals: &[Option<f32>]) -> Option<(f32, f32, f32, f32)> {
    iter_series_stats(vals.iter().copied())
}

/// Builds a clean right-aligned rolling window of the latest `max_bars` samples,
/// flowing naturally from right to left just like Task Manager / Activity Monitor.
pub fn build_rolling_window(samples: &[MetricSample], max_bars: usize) -> ChartWindow {
    if samples.is_empty() || max_bars == 0 {
        return ChartWindow {
            buckets: vec![None; max_bars],
            x_ticks: Vec::new(),
            start_label: String::new(),
            end_label: String::new(),
        };
    }

    let take_n = samples.len().min(max_bars);
    let tail = &samples[samples.len() - take_n..];
    let offset = max_bars - take_n;
    let mut buckets = vec![None; max_bars];
    for (idx, smp) in tail.iter().enumerate() {
        buckets[offset + idx] = Some(smp.clone());
    }

    let first = tail.first().unwrap();
    let last = tail.last().unwrap();
    let span = (last.ts - first.ts).max(1);
    let fmt_axis = |ts: i64| -> String {
        let full = format_ts_local(ts);
        if span <= 180 {
            full
        } else {
            full.get(..5).unwrap_or(&full).to_string()
        }
    };

    let x_ticks: Vec<String> = (0..=5)
        .map(|i| {
            let slot = (i * (max_bars - 1)) / 5;
            if let Some(smp) = &buckets[slot] {
                fmt_axis(smp.ts)
            } else {
                String::new()
            }
        })
        .collect();

    ChartWindow {
        buckets,
        x_ticks,
        start_label: first.time_label.clone(),
        end_label: last.time_label.clone(),
    }
}

/// Computes clean `[y_min, y_max]` and 4 evenly-spaced Y-axis tick values (top to bottom).
pub fn nice_y_bounds(
    min_v: f32,
    max_v: f32,
    min_span: f32,
    fixed_0_100: bool,
) -> (f32, f32, [f32; 4]) {
    if fixed_0_100 {
        return (0.0, 100.0, [100.0, 67.0, 33.0, 0.0]);
    }

    let raw_span = (max_v - min_v).max(min_span);
    let pad = (raw_span * 0.16).max(0.4);
    let lo_target = (min_v - pad).max(0.0);
    let hi_target = max_v + pad;
    let rough_step = ((hi_target - lo_target) / 3.0).max(0.1);

    let step = if rough_step <= 0.25 {
        0.2
    } else if rough_step <= 0.6 {
        0.5
    } else if rough_step <= 1.2 {
        1.0
    } else if rough_step <= 2.5 {
        2.0
    } else if rough_step <= 6.0 {
        5.0
    } else if rough_step <= 12.0 {
        10.0
    } else if rough_step <= 30.0 {
        25.0
    } else if rough_step <= 60.0 {
        50.0
    } else if rough_step <= 125.0 {
        100.0
    } else if rough_step <= 300.0 {
        250.0
    } else {
        500.0
    };

    let y_min = ((lo_target / step).floor() * step).max(0.0);
    let mut y_max = (hi_target / step).ceil() * step;
    if y_max <= y_min + step * 2.5 {
        y_max = y_min + step * 3.0;
    }
    let s = (y_max - y_min) / 3.0;
    (y_min, y_max, [y_max, y_min + s * 2.0, y_min + s, y_min])
}

/// Maximum column delta (`ri - li`) across which chart lines and hover interpolation bridge a
/// brief transient sensor gap (up to 2 missing buckets); wider gaps and confirmed sleep intervals
/// stay visually and interactively open.
pub const CHART_MAX_BRIDGE_COLS: usize = 3;

pub(crate) fn can_bridge_cols(c1: usize, c2: usize, sleep_cols: &[bool]) -> bool {
    if c2 <= c1 || c2.saturating_sub(c1) > CHART_MAX_BRIDGE_COLS {
        return false;
    }
    if sleep_cols.is_empty() {
        return true;
    }
    !((c1 + 1)..c2).any(|col| sleep_cols.get(col).copied().unwrap_or(false))
}

fn hover_val_and_slot_with_sleep(
    vals: &[Option<f32>],
    sleep_cols: &[bool],
    col: usize,
) -> Option<(f32, usize)> {
    if col >= vals.len() {
        return None;
    }
    if let Some(v) = vals[col] {
        return Some((v, col));
    }
    if sleep_cols.get(col).copied().unwrap_or(false) {
        return None;
    }
    let left = (0..col).rev().find_map(|i| vals[i].map(|v| (i, v)));
    let right = ((col + 1)..vals.len()).find_map(|i| vals[i].map(|v| (i, v)));
    match (left, right) {
        (Some((li, lv)), Some((ri, rv))) if can_bridge_cols(li, ri, sleep_cols) => {
            let t = (col - li) as f32 / (ri - li) as f32;
            let val = lv + (rv - lv) * t;
            let nearest = if col - li <= ri - col { li } else { ri };
            Some((val, nearest))
        }
        _ => None,
    }
}

fn hover_val_and_slot(vals: &[Option<f32>], col: usize) -> Option<(f32, usize)> {
    hover_val_and_slot_with_sleep(vals, &[], col)
}

/// Interpolates the metric value at `col` cleanly between neighboring populated buckets,
/// returning `(value, timestamp_label)` when `col` lies inside the plotted range.
pub fn hover_point_at<'a>(
    buckets: &'a [Option<MetricSample>],
    vals: &[Option<f32>],
    col: usize,
) -> Option<(f32, &'a str)> {
    if col >= buckets.len() {
        return None;
    }
    let (val, slot) = hover_val_and_slot(vals, col)?;
    let ts_lbl = buckets
        .get(slot)
        .and_then(|b| b.as_ref())
        .map(|s| s.time_label.as_str())
        .unwrap_or("");
    Some((val, ts_lbl))
}

/// Same interpolation as [`hover_point_at`] backed by lightweight per-column label strings.
pub fn hover_point_for_labels<'a>(
    labels: &'a [String],
    vals: &[Option<f32>],
    col: usize,
) -> Option<(f32, &'a str)> {
    hover_point_for_labels_with_sleep(labels, vals, &[], col)
}

/// Same as [`hover_point_for_labels`] while refusing to bridge across confirmed sleep columns.
pub fn hover_point_for_labels_with_sleep<'a>(
    labels: &'a [String],
    vals: &[Option<f32>],
    sleep_cols: &[bool],
    col: usize,
) -> Option<(f32, &'a str)> {
    let (val, slot) = hover_val_and_slot_with_sleep(vals, sleep_cols, col)?;
    let ts_lbl = labels.get(slot).map(String::as_str).unwrap_or("");
    Some((val, ts_lbl))
}

/// Maps a metric value into canvas/plot Y coordinates aligned with `CHART_PAD_Y`.
pub fn val_to_y(val: f32, y_min: f32, y_max: f32, height: f64) -> f64 {
    let plot_h = (height - 2.0 * CHART_PAD_Y).max(8.0);
    let span = f64::from((y_max - y_min).max(0.01));
    let norm = ((f64::from(val) - f64::from(y_min)) / span).clamp(0.0, 1.0);
    CHART_PAD_Y + plot_h * (1.0 - norm)
}

/// Builds pure synchronous geometry (adaptive translucent fill slices, line segments, and vertex
/// points) with X centered at `(col + 0.5) / n * width` so hover alignment matches pixel-for-pixel.
pub fn build_chart_geometry(
    width: f64,
    height: f64,
    vals: &[Option<f32>],
    y_min: f32,
    y_max: f32,
) -> ChartGeometry {
    let n = vals.len();
    if n == 0 {
        return ChartGeometry::default();
    }

    let base_y = (height - CHART_PAD_Y).max(CHART_PAD_Y + 4.0);
    let vertices: Vec<ChartPoint> = vals
        .iter()
        .enumerate()
        .filter_map(|(col, opt)| {
            opt.map(|v| ChartPoint {
                col,
                x: ((col as f64 + 0.5) / n as f64) * width,
                y: val_to_y(v, y_min, y_max, height),
            })
        })
        .collect();

    if vertices.is_empty() {
        return ChartGeometry::default();
    }
    if vertices.len() == 1 {
        return ChartGeometry {
            solo_point: Some(vertices[0].clone()),
            ..Default::default()
        };
    }

    let mut segments = Vec::with_capacity(vertices.len() - 1);
    let mut slices = Vec::with_capacity((vertices.len() - 1) * 4);
    for pair in vertices.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        segments.push(ChartSegment {
            x1: a.x,
            y1: a.y,
            x2: b.x,
            y2: b.y,
        });

        let dx = (b.x - a.x).max(0.1);
        let dy = b.y - a.y;
        let steps = ((dx / 12.0).max(dy.abs() / 16.0).ceil() as usize).clamp(1, 6);
        let step_w = dx / steps as f64;
        for s in 0..steps {
            let t0 = s as f64 / steps as f64;
            let tm = (s as f64 + 0.5) / steps as f64;
            let sx = a.x + dx * t0;
            let sy = a.y + dy * tm;
            let total_h = (base_y - sy).max(0.0);
            slices.push(ChartFillSlice {
                x: sx,
                y_top: sy,
                width: step_w + 0.65,
                height: total_h,
                upper_height: total_h * 0.52,
            });
        }
    }

    ChartGeometry {
        slices,
        segments,
        vertices,
        solo_point: None,
    }
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc = CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let crc = !crc32_update(crc32_update(!0u32, tag), payload);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn encode_rgba_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let row_bytes = 1 + (w as usize) * 4;
    let raw_len = row_bytes * (h as usize);
    let num_blocks = raw_len.div_ceil(65535).max(1);
    let mut idat = Vec::with_capacity(2 + raw_len + num_blocks * 5 + 4);
    idat.extend_from_slice(&[0x78, 0x01]);

    // Stream filter byte 0x00 + scanline pixels directly into stored DEFLATE blocks without extra copies.
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    let stride = (w as usize) * 4;

    let mut cur_y = 0usize;
    let mut cur_x_byte = 0usize; // 0 = filter byte, 1..=stride = pixel bytes
    let mut remaining = raw_len;
    while remaining > 0 {
        let block_len = remaining.min(65535);
        remaining -= block_len;
        let is_final = if remaining == 0 { 1u8 } else { 0u8 };
        let len16 = block_len as u16;
        idat.push(is_final);
        idat.extend_from_slice(&len16.to_le_bytes());
        idat.extend_from_slice(&(!len16).to_le_bytes());

        let mut left = block_len;
        while left > 0 {
            if cur_x_byte == 0 {
                idat.push(0);
                // s1 = (s1 + 0) % 65521 unchanged; s2 accumulates s1.
                s2 = (s2 + s1) % 65521;
                cur_x_byte = 1;
                left -= 1;
            } else {
                let row_off = cur_y * stride + (cur_x_byte - 1);
                let avail = (stride + 1) - cur_x_byte;
                let take = avail.min(left);
                let slice = &rgba[row_off..row_off + take];
                idat.extend_from_slice(slice);
                for &b in slice {
                    s1 = (s1 + u32::from(b)) % 65521;
                    s2 = (s2 + s1) % 65521;
                }
                cur_x_byte += take;
                left -= take;
                if cur_x_byte > stride {
                    cur_x_byte = 0;
                    cur_y += 1;
                }
            }
        }
    }

    let adler = (s2 << 16) | s1;
    idat.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(8 + 25 + idat.len() + 12 + 12);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&h.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &idat);
    png.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    png
}

#[inline]
fn blend_pixel(rgba: &mut [u8], idx: usize, r: u8, g: u8, b: u8, a: u8) {
    if a == 0 {
        return;
    }
    let da = u32::from(rgba[idx + 3]);
    if da == 0 {
        rgba[idx] = r;
        rgba[idx + 1] = g;
        rgba[idx + 2] = b;
        rgba[idx + 3] = a;
        return;
    }
    let sa = u32::from(a);
    let inv = 255 - sa;
    let out_a = sa + (da * inv + 127) / 255;
    if out_a == 0 {
        return;
    }
    rgba[idx] =
        ((u32::from(r) * sa + (u32::from(rgba[idx]) * da * inv) / 255) / out_a).min(255) as u8;
    rgba[idx + 1] =
        ((u32::from(g) * sa + (u32::from(rgba[idx + 1]) * da * inv) / 255) / out_a).min(255) as u8;
    rgba[idx + 2] =
        ((u32::from(b) * sa + (u32::from(rgba[idx + 2]) * da * inv) / 255) / out_a).min(255) as u8;
    rgba[idx + 3] = out_a.min(255) as u8;
}

/// Rasterizes the rolling chart (4 gridlines + vertical gradient fill + anti-aliased curve)
/// into an uncompressed RGBA PNG for zero-flicker GPU Image display.
#[allow(clippy::too_many_arguments)]
pub fn render_chart_png(
    width_px: u32,
    height_px: u32,
    scale: f32,
    dark: bool,
    vals: &[Option<f32>],
    sleep_cols: &[bool],
    y_min: f32,
    y_max: f32,
    rgb: (u8, u8, u8),
) -> Vec<u8> {
    let w = width_px.clamp(32, 2400);
    let h = height_px.clamp(24, 600);
    let sc = f64::from(scale.clamp(0.75, 4.0));
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];

    let pad_y = CHART_PAD_Y * sc;
    let plot_h = (f64::from(h) - 2.0 * pad_y).max(8.0);
    let base_y = pad_y + plot_h;
    let line_th = sc.round().max(1.0) as i32;
    let (gr, gg, gb, ga) = if dark {
        (255u8, 255u8, 255u8, 24u8)
    } else {
        (0u8, 0u8, 0u8, 20u8)
    };
    for step_idx in 0..=3 {
        let gy = (pad_y + plot_h * (step_idx as f64 / 3.0)).round() as i32;
        for dy in 0..line_th {
            let py = gy + dy;
            if py >= 0 && py < h as i32 {
                let row = (py as usize) * (w as usize) * 4;
                for x in 0..w as usize {
                    let i = row + x * 4;
                    rgba[i] = gr;
                    rgba[i + 1] = gg;
                    rgba[i + 2] = gb;
                    rgba[i + 3] = ga;
                }
            }
        }
    }

    let n = vals.len();
    if n == 0 {
        return encode_rgba_png(w, h, &rgba);
    }

    // Draw subtle sleep-state (D3cold) zones and muted dashed baseline for sleeping columns
    if !sleep_cols.is_empty() {
        let (sr, sg, sb) = if dark {
            (148u8, 163u8, 184u8)
        } else {
            (100u8, 116u8, 139u8)
        };
        let tint_a = if dark { 18u8 } else { 14u8 };
        let dash_a = if dark { 145u8 } else { 125u8 };
        let band_top = (base_y - plot_h * 0.16).max(pad_y).floor() as i32;
        let band_bot = base_y.ceil().min(f64::from(h - 1)) as i32;
        let dash_y0 = (base_y - 1.5 * sc).round().max(pad_y) as i32;
        let dash_th = (1.5 * sc).round().max(1.0) as i32;
        let dash_period = (5.0 * sc).round().max(3.0) as usize;
        for (col, val) in vals.iter().enumerate() {
            if val.is_none() && sleep_cols.get(col).copied().unwrap_or(false) {
                let x0 = ((col as f64 / n as f64) * f64::from(w)).floor() as usize;
                let x1 = (((col + 1) as f64 / n as f64) * f64::from(w))
                    .ceil()
                    .min(f64::from(w)) as usize;
                for py in band_top..=band_bot {
                    if py >= 0 && py < h as i32 {
                        let row = (py as usize) * (w as usize) * 4;
                        for px in x0..x1 {
                            blend_pixel(&mut rgba, row + px * 4, sr, sg, sb, tint_a);
                        }
                    }
                }
                for dy in 0..dash_th {
                    let py = dash_y0 + dy;
                    if py >= 0 && py < h as i32 {
                        let row = (py as usize) * (w as usize) * 4;
                        for px in x0..x1 {
                            if (px / dash_period).is_multiple_of(2) {
                                blend_pixel(&mut rgba, row + px * 4, sr, sg, sb, dash_a);
                            }
                        }
                    }
                }
            }
        }
    }

    let span = f64::from((y_max - y_min).max(0.01));
    let vertices: Vec<(usize, f64, f64)> = vals
        .iter()
        .enumerate()
        .filter_map(|(col, opt)| {
            opt.map(|v| {
                let vx = ((col as f64 + 0.5) / n as f64) * f64::from(w);
                let norm = ((f64::from(v) - f64::from(y_min)) / span).clamp(0.0, 1.0);
                let vy = pad_y + plot_h * (1.0 - norm);
                (col, vx, vy)
            })
        })
        .collect();

    if vertices.is_empty() {
        return encode_rgba_png(w, h, &rgba);
    }

    let (r, g, b) = rgb;
    let draw_dot = |rgba: &mut Vec<u8>, cx: f64, cy: f64, rad: f64| {
        let x0 = (cx - rad - 1.5).floor().max(0.0) as i32;
        let x1 = (cx + rad + 1.5).ceil().min(f64::from(w - 1)) as i32;
        let y0 = (cy - rad - 1.5).floor().max(0.0) as i32;
        let y1 = (cy + rad + 1.5).ceil().min(f64::from(h - 1)) as i32;
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = ((f64::from(px) + 0.5 - cx).powi(2) + (f64::from(py) + 0.5 - cy).powi(2))
                    .sqrt();
                let cov = (rad + 0.6 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
                    blend_pixel(rgba, idx, r, g, b, (cov * 255.0).round() as u8);
                }
            }
        }
    };

    // Connect points across brief transient sensor gaps (up to 2 missing buckets),
    // never bridging across confirmed dGPU sleep columns or wider true gaps.
    let top_alpha = if dark { 68.0 } else { 52.0 };
    let y_bot = base_y.ceil().min(f64::from(h - 1)) as i32;
    for pair in vertices.windows(2) {
        let (c1, x1, y1) = pair[0];
        let (c2, x2, y2) = pair[1];
        if !can_bridge_cols(c1, c2, sleep_cols) {
            continue;
        }
        let dx = (x2 - x1).max(0.001);
        let px0 = x1.floor().max(0.0) as i32;
        let px1 = x2.ceil().min(f64::from(w - 1)) as i32;
        for px in px0..=px1 {
            let t = ((f64::from(px) + 0.5 - x1) / dx).clamp(0.0, 1.0);
            let sy = y1 + (y2 - y1) * t;
            let fill_h = (base_y - sy).max(1.0);
            let py0 = sy.ceil().max(0.0) as i32;
            for py in py0..=y_bot {
                let frac = ((f64::from(py) + 0.5 - sy) / fill_h).clamp(0.0, 1.0);
                let a = (top_alpha * (1.0 - frac * 0.92)).round() as u8;
                let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                if a > rgba[idx + 3] {
                    rgba[idx + 3] = a;
                }
            }
        }
    }

    let half_t = (1.85 * sc * 0.5).max(0.75);
    let pad = (half_t + 1.5).ceil();
    for pair in vertices.windows(2) {
        let (c1, x1, y1) = pair[0];
        let (c2, x2, y2) = pair[1];
        if !can_bridge_cols(c1, c2, sleep_cols) {
            continue;
        }
        let vx = x2 - x1;
        let vy = y2 - y1;
        let len_sq = vx * vx + vy * vy;
        let px0 = (x1.min(x2) - pad).floor().max(0.0) as i32;
        let px1 = (x1.max(x2) + pad).ceil().min(f64::from(w - 1)) as i32;
        let py0 = (y1.min(y2) - pad).floor().max(0.0) as i32;
        let py1 = (y1.max(y2) + pad).ceil().min(f64::from(h - 1)) as i32;
        for py in py0..=py1 {
            let cy = f64::from(py) + 0.5;
            for px in px0..=px1 {
                let cx = f64::from(px) + 0.5;
                let proj = if len_sq > 1e-6 {
                    (((cx - x1) * vx + (cy - y1) * vy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let nx = x1 + vx * proj;
                let ny = y1 + vy * proj;
                let dist = ((cx - nx) * (cx - nx) + (cy - ny) * (cy - ny)).sqrt();
                let cov = (half_t + 0.65 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
                    blend_pixel(&mut rgba, idx, r, g, b, (cov * 255.0).round() as u8);
                }
            }
        }
    }

    for (i, &(col, cx, cy)) in vertices.iter().enumerate() {
        let linked_left = i > 0 && can_bridge_cols(vertices[i - 1].0, col, sleep_cols);
        let linked_right =
            i + 1 < vertices.len() && can_bridge_cols(col, vertices[i + 1].0, sleep_cols);
        if !linked_left && !linked_right {
            draw_dot(&mut rgba, cx, cy, 2.8 * sc);
        }
    }

    encode_rgba_png(w, h, &rgba)
}

fn write_hwinfo_sensor(leaf: &str, label: &str, value: Option<f64>) {
    let Some(val) = value else {
        return;
    };
    let path = format!(r"{HWINFO_ROOT}\{leaf}");
    let formatted = format!("{val:.1}");
    let _ = registry::write_hkcu_string(&path, "Name", Some(label));
    let _ = registry::write_hkcu_string(&path, "Value", Some(&formatted));
}

fn export_hwinfo(sensors: &SensorSnapshot, battery_watts: Option<f64>) {
    write_hwinfo_sensor(
        "Temp0",
        "CPU (H-Super EC)",
        sensors.cpu_temp_c.map(f64::from),
    );
    write_hwinfo_sensor(
        "Temp1",
        "Battery (H-Super EC)",
        sensors.battery_temp_c.map(f64::from),
    );
    if sensors.dgpu_power_state != "sleeping" {
        write_hwinfo_sensor("Temp2", "dGPU (H-Super)", sensors.gpu_temp_c.map(f64::from));
        write_hwinfo_sensor(
            "Power1",
            "dGPU Watts (H-Super)",
            sensors.gpu_power_w.map(f64::from),
        );
    }
    write_hwinfo_sensor(
        "Fan0",
        "Fan 1 (H-Super EC)",
        sensors.fan1_rpm.map(f64::from),
    );
    write_hwinfo_sensor(
        "Fan1",
        "Fan 2 (H-Super EC)",
        sensors.fan2_rpm.map(f64::from),
    );
    write_hwinfo_sensor("Power0", "Battery Watts (H-Super)", battery_watts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_series_min_avg_current_max() {
        let vals = [None, Some(40.0), Some(70.0), Some(40.0), None];
        let (min_v, avg_v, cur_v, max_v) = series_stats(&vals).unwrap();
        assert!((min_v - 40.0).abs() < 0.01);
        assert!((avg_v - 50.0).abs() < 0.01);
        assert!((cur_v - 40.0).abs() < 0.01);
        assert!((max_v - 70.0).abs() < 0.01);
        assert!(series_stats(&[None, None]).is_none());
    }

    #[test]
    fn evicts_oldest_samples_beyond_capacity() {
        let mut q = VecDeque::new();
        for i in 0..(MAX_MEMORY_SAMPLES + 15) {
            push_sample_into(
                &mut q,
                MetricSample {
                    ts: i as i64,
                    cpu_temp_c: Some(i as f32),
                    ..Default::default()
                },
            );
        }
        assert_eq!(q.len(), MAX_MEMORY_SAMPLES);
        assert_eq!(q.front().unwrap().cpu_temp_c, Some(15.0));
        assert_eq!(
            q.back().unwrap().cpu_temp_c,
            Some((MAX_MEMORY_SAMPLES + 14) as f32)
        );
    }

    #[test]
    fn rolling_window_right_aligns_partial_series_and_takes_latest_tail() {
        let partial: Vec<MetricSample> = (0..3)
            .map(|i| MetricSample {
                ts: 1_000 + i * 5,
                time_label: format!("t{i}"),
                cpu_temp_c: Some(50.0 + i as f32),
                ..Default::default()
            })
            .collect();
        let rw = build_rolling_window(&partial, 6);
        assert!(rw.buckets[0].is_none());
        assert!(rw.buckets[2].is_none());
        assert_eq!(rw.buckets[3].as_ref().unwrap().ts, 1_000);
        assert_eq!(rw.buckets[5].as_ref().unwrap().ts, 1_010);

        let full: Vec<MetricSample> = (0..10)
            .map(|i| MetricSample {
                ts: 1_000 + i * 5,
                time_label: format!("t{i}"),
                cpu_temp_c: Some(50.0 + i as f32),
                ..Default::default()
            })
            .collect();
        let rw_full = build_rolling_window(&full, 4);
        assert_eq!(rw_full.buckets[0].as_ref().unwrap().ts, 1_030);
        assert_eq!(rw_full.buckets[3].as_ref().unwrap().ts, 1_045);
    }

    #[test]
    fn interpolates_hover_and_builds_centered_chart_geometry() {
        let b = vec![
            Some(MetricSample {
                ts: 10,
                time_label: "14:00:00".into(),
                ..Default::default()
            }),
            None,
            Some(MetricSample {
                ts: 20,
                time_label: "14:00:10".into(),
                ..Default::default()
            }),
        ];
        let v = vec![Some(50.0), None, Some(70.0)];
        let (hv, lbl) = hover_point_at(&b, &v, 1).unwrap();
        assert!((hv - 60.0).abs() < 0.01);
        assert!(!lbl.is_empty());

        let geom = build_chart_geometry(300.0, 100.0, &v, 40.0, 70.0);
        assert_eq!(geom.segments.len(), 1);
        assert!((geom.vertices[0].x - 50.0).abs() < 0.01);
        assert!((geom.vertices[1].x - 250.0).abs() < 0.01);
        assert!(geom.slices.len() >= 3);
        let y_hover = val_to_y(hv, 40.0, 70.0, 100.0);
        let y_mid_seg = 0.5 * (geom.segments[0].y1 + geom.segments[0].y2);
        assert!((y_hover - y_mid_seg).abs() < 0.01);

        // Wide unbridged gaps (> CHART_MAX_BRIDGE_COLS) must NOT invent phantom hover points
        let wide_vals = vec![Some(60.0), None, None, None, Some(62.0)];
        let wide_labels: Vec<String> = (0..5).map(|i| format!("18:12:3{i}")).collect();
        assert!(hover_point_for_labels(&wide_labels, &wide_vals, 2).is_none());
        assert_eq!(
            hover_point_for_labels(&wide_labels, &wide_vals, 0),
            Some((60.0, "18:12:30"))
        );

        // Short confirmed sleep (60 °C -> sleep -> 65 °C) must NOT bridge across sleep columns
        let sleep_vals = vec![Some(60.0), None, Some(65.0)];
        let sleep_mask = vec![false, true, false];
        let no_sleep_mask = vec![false, false, false];
        assert!(!can_bridge_cols(0, 2, &sleep_mask));
        assert!(can_bridge_cols(0, 2, &no_sleep_mask));
        assert!(hover_val_and_slot_with_sleep(&sleep_vals, &sleep_mask, 1).is_none());
        let png_with_sleep = render_chart_png(
            120,
            60,
            1.0,
            true,
            &sleep_vals,
            &sleep_mask,
            50.0,
            70.0,
            (255, 120, 90),
        );
        let png_bridged = render_chart_png(
            120,
            60,
            1.0,
            true,
            &sleep_vals,
            &no_sleep_mask,
            50.0,
            70.0,
            (255, 120, 90),
        );
        assert_ne!(png_with_sleep, png_bridged);
    }

    #[test]
    fn renders_valid_rgba_png_with_ihdr_and_iend() {
        let vals = vec![Some(40.0), Some(60.0), Some(55.0), Some(70.0)];
        let png = render_chart_png(
            200,
            90,
            1.0,
            true,
            &vals,
            &[],
            30.0,
            80.0,
            (0x29, 0xC7, 0xE8),
        );
        assert_eq!(
            &png[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(
            u32::from_be_bytes([png[16], png[17], png[18], png[19]]),
            200
        );
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 90);
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));

        // Empty, sleep-only, and single-point edge cases still emit valid PNG frames
        let empty_png = render_chart_png(
            120,
            60,
            1.0,
            false,
            &[None, None],
            &[],
            0.0,
            100.0,
            (255, 0, 0),
        );
        assert_eq!(
            &empty_png[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        let sleep_png = render_chart_png(
            120,
            60,
            1.0,
            true,
            &[None, None, Some(55.0), None],
            &[true, true, false, true],
            40.0,
            70.0,
            (0xFF, 0x78, 0x5A),
        );
        assert_eq!(
            &sleep_png[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        assert_ne!(sleep_png, empty_png);
        let solo_png = render_chart_png(
            120,
            60,
            1.5,
            true,
            &[None, Some(50.0)],
            &[],
            0.0,
            100.0,
            (0, 255, 0),
        );
        assert_eq!(
            &solo_png[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
    }

    #[test]
    fn computes_nice_y_bounds_intervals_and_iter_stats() {
        assert_eq!(
            nice_y_bounds(0.0, 0.0, 100.0, true),
            (0.0, 100.0, [100.0, 67.0, 33.0, 0.0])
        );
        let (ymin, ymax, ticks) = nice_y_bounds(42.0, 42.0, 20.0, false);
        assert!(ymin < ymax);
        assert_eq!(ticks[0], ymax);
        assert_eq!(ticks[3], ymin);

        assert_eq!(normalize_interval(1), 1);
        assert_eq!(normalize_interval(99), 5);
        assert_eq!(normalize_csv_flush(300), 300);
        assert_eq!(normalize_csv_flush(42), 0);

        assert!(iter_series_stats([None, None].into_iter()).is_none());
        let (mn, avg, cur, mx) =
            iter_series_stats([None, Some(10.0), Some(30.0)].into_iter()).unwrap();
        assert_eq!((mn, avg, cur, mx), (10.0, 20.0, 30.0, 30.0));
    }

    #[test]
    fn appends_csv_batches_with_single_header_per_day() {
        let dir = std::env::temp_dir().join(format!("hsuper_metrics_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let s1 = MetricSample {
            ts: 1_700_000_000,
            time_label: "12:00:00".into(),
            cpu_temp_c: Some(55.5),
            battery_pct: Some(80.0),
            battery_watts_mag: Some(18.25),
            battery_watts_signed: Some(-18.25),
            ..Default::default()
        };
        let s2 = MetricSample {
            ts: 1_700_000_010,
            time_label: "12:00:10".into(),
            cpu_temp_c: Some(57.0),
            battery_watts_mag: Some(42.5),
            battery_watts_signed: Some(42.5),
            ..Default::default()
        };
        append_csv_batch_in(&dir, std::slice::from_ref(&s1));
        append_csv_batch_in(&dir, &[s2]);

        let day = date_for_ts(s1.ts);
        let csv_file = dir.join(format!("session_{day}.csv"));
        let text = fs::read_to_string(&csv_file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("timestamp,cpu_temp_c,"));
        assert!(lines[1].contains("12:00:00,55.5,"));
        assert!(lines[1].contains(",-18.25,"));
        assert!(lines[2].contains("12:00:10,57.0,"));
        assert!(lines[2].contains(",42.50,"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn excludes_sleeping_dgpu_temp_from_stats_while_zeroing_activity() {
        let mut s = SensorSnapshot {
            dgpu_power_state: "sleeping".into(),
            gpu_temp_c: Some(50),
            gpu_power_w: Some(15.0),
            gpu_clock_mhz: Some(1200),
            gpu_util_pct: Some(40),
            ..Default::default()
        };
        let pwr = win32::PowerState {
            plugged_in: true,
            charging: false,
            percent: Some(50),
            seconds_left: None,
        };
        let sleepy = sample_from_sensors(Local::now(), &s, &pwr, None, None, None);
        assert!(sleepy.dgpu_sleeping);
        assert_eq!(sleepy.gpu_temp_c, None);
        assert_eq!(sleepy.gpu_load_pct, Some(0.0));
        assert_eq!(sleepy.gpu_power_w, Some(0.0));
        assert_eq!(sleepy.gpu_clock_mhz, Some(0.0));

        s.dgpu_power_state = "active".into();
        let active = sample_from_sensors(Local::now(), &s, &pwr, None, None, None);
        assert!(!active.dgpu_sleeping);
        assert_eq!(active.gpu_temp_c, Some(50.0));
        assert_eq!(active.gpu_load_pct, Some(40.0));
        assert_eq!(active.gpu_power_w, Some(15.0));
        assert_eq!(active.gpu_clock_mhz, Some(1200.0));

        let temp_stats =
            iter_series_stats([sleepy.gpu_temp_c, active.gpu_temp_c].into_iter()).unwrap();
        assert_eq!(temp_stats, (50.0, 50.0, 50.0, 50.0));
    }
}
