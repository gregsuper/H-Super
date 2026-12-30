use crate::features::{charge_limit, cooling, display, power_tuning, touchpad};
use crate::hardware::privileged;
use crate::i18n::t;
use crate::maintenance::autostart;
use crate::native::{registry, win32};
use crate::ui::osd_window::{post_popup, PopupIcon};
use std::sync::{mpsc, LazyLock};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() -> bool + Send>;

fn worker(
    interval: Duration,
    tick: impl Fn() + Send + 'static,
    refresh: impl Fn() + Send + 'static,
) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::spawn(move || {
        let mut next = Instant::now() + interval;
        loop {
            let wait = next.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                tick();
                next = Instant::now() + interval;
                continue;
            }
            match rx.recv_timeout(wait) {
                Ok(job) => {
                    if job() {
                        refresh();
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    tx
}

pub(super) fn enqueue(job: impl FnOnce() -> bool + Send + 'static) {
    static WORKER: LazyLock<mpsc::Sender<Job>> = LazyLock::new(|| {
        worker(
            Duration::from_secs(60),
            super::run_scheduled_tasks,
            super::notify_refresh,
        )
    });
    WORKER.send(Box::new(job)).unwrap();
}

pub fn submit(job: impl FnOnce() + Send + 'static) {
    enqueue(move || {
        job();
        true
    });
}

pub fn tray_setting(key: &str) -> Result<(), String> {
    let privileged = |name, value| privileged::run_action(name, value, true);
    match key {
        "chg_home" => charge_limit::choose_preset("Home"),
        "chg_office" => charge_limit::choose_preset("Office"),
        "chg_travel" => charge_limit::choose_preset("Travel"),
        "chg_off" => charge_limit::choose_preset("Off"),
        "chg_once" => {
            let once =
                registry::read_hkcu_flag(registry::H_SUPER_KEY, "Charge.Once").unwrap_or(false);
            charge_limit::set_charge_once(!once, win32::get_power_state().plugged_in)
        }
        "kb_off" => privileged("keyboard-light", "Off"),
        "kb_dim" => privileged("keyboard-light", "Dim"),
        "kb_bright" => privileged("keyboard-light", "Bright"),
        "kb_auto" => privileged("keyboard-light", "Auto"),
        "kb_idle_0" => privileged("keyboard-light-timeout", "0"),
        "kb_idle_15" => privileged("keyboard-light-timeout", "15"),
        "kb_idle_30" => privileged("keyboard-light-timeout", "30"),
        "kb_idle_60" => privileged("keyboard-light-timeout", "60"),
        "kb_idle_300" => privileged("keyboard-light-timeout", "300"),
        "fn_std" => privileged("fn-mode", "Standard"),
        "fn_media" => privileged("fn-mode", "Media"),
        "snd_spatial" => privileged("spatial-audio", "true"),
        "snd_stereo" => privileged("spatial-audio", "false"),
        "disp_auto" => display::set_auto_rate(true),
        "disp_curtain" => {
            display::show_black_curtain();
            Ok(())
        }
        "disp_ext" => display::set_external_only(!display::is_external_only_active()),
        "shadow_off" => display::set_shadow_boost("off"),
        "shadow_soft" => display::set_shadow_boost("soft"),
        "shadow_strong" => display::set_shadow_boost("strong"),
        "turbo_full" => power_tuning::set_turbo_mode("full"),
        "turbo_gaming" => power_tuning::set_turbo_mode("gaming"),
        "turbo_eff" => power_tuning::set_turbo_mode("efficient"),
        "turbo_off" => power_tuning::set_turbo_mode("off"),
        "col_native" => display::set_color_mode("Native"),
        "col_srgb" => display::set_color_mode("sRGB"),
        "col_p3" => display::set_color_mode("DisplayP3"),
        "col_adobe" => display::set_color_mode("AdobeRGB"),
        "col_white" => {
            let white = registry::read_hkcu_flag(registry::H_SUPER_KEY, "Display.NativeWhite")
                .unwrap_or(true);
            display::set_native_white(!white)
        }
        "perf_smart" => privileged("performance-mode", "Smart"),
        "perf_perf" => privileged("performance-mode", "Performance"),
        "perf_hunter" => privileged("performance-mode", "Hunter"),
        "win_eff" => win32::set_power_overlay_mode("Efficiency"),
        "win_bal" => win32::set_power_overlay_mode("Balanced"),
        "win_perf" => win32::set_power_overlay_mode("Performance"),
        "gpu_hybrid" => switch_gpu("Hybrid"),
        "gpu_smart" => switch_gpu("Smart"),
        "gpu_integrated" => switch_gpu("Integrated"),
        "gpu_discrete" => switch_gpu("Discrete"),
        "fan_turbo" => {
            let next = !cooling::read_state().fan_full;
            privileged("fan-full", if next { "true" } else { "false" })?;
            post_popup(
                PopupIcon::Info,
                t(if next {
                    "Turbo fan on"
                } else {
                    "Turbo fan off"
                }),
                None,
                None,
            );
            Ok(())
        }
        "touch_toggle" => {
            let off =
                !crate::features::touchscreen::enabled().ok_or("Touchscreen device not found.")?;
            privileged("touchscreen-off", if off { "false" } else { "true" })
        }
        "tp_soft" => touchpad::set_vibration("Soft"),
        "tp_med" => touchpad::set_vibration("Medium"),
        "tp_strong" => touchpad::set_vibration("Strong"),
        "startup" => privileged(
            "startup-enabled",
            if autostart::is_enabled() {
                "false"
            } else {
                "true"
            },
        ),
        _ => {
            let hz = key
                .strip_prefix("disp_hz_")
                .and_then(|hz| hz.parse().ok())
                .ok_or_else(|| format!("Unknown tray action: {key}"))?;
            display::set_refresh_rate(hz)
        }
    }
}

fn switch_gpu(mode: &str) -> Result<(), String> {
    if privileged::apply_gpu_mode(mode)? {
        post_popup(
            PopupIcon::Info,
            t("Graphics"),
            Some(t("Restart your laptop to apply the graphics mode.")),
            None,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn periodic_work_runs_without_a_window_and_never_overlaps_a_setting() {
        let (ticks, observed) = mpsc::channel();
        let (entered, running) = mpsc::channel();
        let (release, ready) = mpsc::channel();
        let timeout = Duration::from_secs(3);
        let interval = Duration::from_millis(20);
        let queue = worker(
            interval,
            move || {
                let _ = ticks.send(std::thread::current().id());
            },
            || panic!("unnecessary refresh"),
        );
        let idle = observed.recv_timeout(timeout).unwrap();
        queue
            .send(Box::new(move || {
                entered.send(std::thread::current().id()).unwrap();
                ready.recv_timeout(timeout).unwrap();
                false
            }))
            .unwrap();
        assert_eq!(running.recv_timeout(timeout).unwrap(), idle);
        observed.try_iter().for_each(drop);
        assert_eq!(
            observed.recv_timeout(interval * 2),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        release.send(()).unwrap();
        assert_eq!(observed.recv_timeout(timeout).unwrap(), idle);
    }

    #[test]
    fn completed_settings_refresh_in_order_even_after_the_window_closes() {
        let (refresh, updates) = mpsc::channel();
        let (window, closed) = mpsc::channel();
        let (started, running) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let timeout = Duration::from_secs(3);
        let state = Arc::new(Mutex::new(false));
        let observed = state.clone();
        let queue = worker(
            Duration::from_secs(60),
            || {},
            move || {
                refresh.send(*observed.lock().unwrap()).unwrap();
            },
        );
        let first = state.clone();
        queue
            .send(Box::new(move || {
                started.send(()).unwrap();
                release.recv_timeout(timeout).unwrap();
                *first.lock().unwrap() = true;
                assert!(window.send(()).is_err());
                true
            }))
            .unwrap();
        running.recv_timeout(timeout).unwrap();
        drop(closed);
        queue
            .send(Box::new(move || {
                let mut checked = state.lock().unwrap();
                *checked = !*checked;
                true
            }))
            .unwrap();
        assert!(updates.try_recv().is_err());
        resume.send(()).unwrap();
        assert!(updates.recv_timeout(timeout).unwrap());
        assert!(!updates.recv_timeout(timeout).unwrap());
    }
}
