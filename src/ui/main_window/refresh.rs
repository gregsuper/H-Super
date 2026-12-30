use super::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use Probe::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Reading,
    Reread,
    Superseded,
}

#[derive(Default)]
struct Feed {
    pending: Option<Pending>,
    last: Option<Instant>,
    writes: usize,
}

impl Feed {
    fn request(&mut self, changed: bool) -> bool {
        if self.writes != 0 {
            return false;
        }
        if let Some(pending) = &mut self.pending {
            if changed && *pending == Pending::Reading {
                *pending = Pending::Reread;
            }
            return false;
        }
        self.pending = Some(Pending::Reading);
        true
    }

    fn invalidate(&mut self) {
        if self.pending.is_some() {
            self.pending = Some(Pending::Superseded);
        }
    }

    fn receive(&mut self, reading: Reading, snapshot: &mut AppSnapshot) -> bool {
        let pending = self.pending.take();
        if pending != Some(Pending::Superseded) {
            reading(snapshot);
            self.last = Some(Instant::now());
        }
        pending != Some(Pending::Reading)
    }
}

#[derive(Default)]
pub(super) struct Refresh {
    feeds: HashMap<Probe, Feed>,
    completed: Arc<Mutex<Vec<(Probe, Reading)>>>,
}

fn settings(page: &str) -> &'static [Probe] {
    match page {
        "home" => &[Controls, Panel, Touchscreen],
        "display" => &[Panel, Power, External],
        "performance" => &[Controls, Panel, Power],
        "charge" => &[Controls, Power, Charge],
        "keyboard" => &[Machine, Controls],
        "fn" | "hotkeys" => &[Controls],
        "cooling" => &[Controls],
        "gpu" => &[Controls, Graphics],
        "system" => &[System, Touchscreen],
        "awake" => &[Lid],
        "audio" => &[Audio],
        _ => &[],
    }
}

fn samples(page: &str) -> &'static [Probe] {
    match page {
        "home" => &[Cpu, Fans, Gpu, Charger, Battery, Health, Controls, Panel],
        "cooling" => &[Cpu, Fans, Gpu, Controls],
        "gpu" => &[Gpu, Controls, Graphics],
        "performance" => &[Charger],
        "charge" => &[Health],
        "metrics" => &[Gpu, Charger],
        _ => &[],
    }
}

pub(super) fn polls(page: &str) -> bool {
    // Metrics owns its recording interval. It only needs live tile visibility on entry/toggle.
    page != "metrics" && !samples(page).is_empty()
}

impl Refresh {
    pub(super) fn ready(&self, page: &str) -> bool {
        match page {
            "home" | "fn" | "hotkeys" => true,
            "system" => self.loaded(System),
            _ => settings(page)
                .iter()
                .all(|&probe| probe == External || self.loaded(probe)),
        }
    }

    pub(super) fn loaded(&self, probe: Probe) -> bool {
        self.feeds
            .get(&probe)
            .is_some_and(|feed| feed.last.is_some())
    }

    pub(super) fn writing(&self, probe: Probe) -> bool {
        self.feeds.get(&probe).is_some_and(|feed| feed.writes > 0)
    }

    pub(super) fn begin_write(&mut self, probe: Probe) {
        let feed = self.feeds.entry(probe).or_default();
        feed.writes += 1;
        feed.invalidate();
    }

    pub(super) fn end_write(&mut self, probe: Probe) {
        self.feeds.get_mut(&probe).unwrap().writes -= 1;
    }

    pub(super) fn invalidate_settings(&mut self, page: &str) {
        for &probe in settings(page) {
            if !matches!(probe, Machine | External) {
                self.feeds.entry(probe).or_default().invalidate();
            }
        }
    }

    pub(super) fn settings_restored(&mut self) {
        // An import replaces values on other pages too. Do not allow editing a stale group.
        for (probe, feed) in &mut self.feeds {
            if matches!(
                probe,
                Controls | Panel | Power | Graphics | System | Touchscreen | Charge | Audio | Lid
            ) {
                feed.invalidate();
                feed.last = None;
            }
        }
    }

    pub(super) fn request(
        &mut self,
        probe: Probe,
        changed: bool,
        ctx: &ComponentContext<MainWindow>,
    ) {
        let done = ctx.completion();
        self.start(probe, changed, Probe::read, move || {
            let _ = done.complete(MainMsg::MeasurementsReady);
        });
    }

    fn start(
        &mut self,
        probe: Probe,
        changed: bool,
        read: impl FnOnce(Probe) -> Reading + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) {
        let feed = self.feeds.entry(probe).or_default();
        if probe == Machine && (feed.last.is_some() || feed.pending.is_some()) {
            return;
        }
        if probe == Health
            && feed
                .last
                .is_some_and(|at| at.elapsed() < Duration::from_secs(600))
        {
            return;
        }
        if feed.request(changed) {
            let completed = Arc::clone(&self.completed);
            std::thread::spawn(move || {
                let reading = read(probe);
                let mut results = completed.lock().unwrap();
                results.push((probe, reading));
                let first = results.len() == 1;
                drop(results);
                if first {
                    wake();
                }
            });
        }
    }

    fn receive(&mut self, snapshot: &mut AppSnapshot, page: &str) -> Vec<Probe> {
        let results = std::mem::take(&mut *self.completed.lock().unwrap());
        let mut again = Vec::new();
        for (probe, reading) in results {
            let feed = self.feeds.get_mut(&probe).unwrap();
            if feed.receive(reading, snapshot)
                && (settings(page).contains(&probe) || samples(page).contains(&probe))
            {
                again.push(probe);
            }
        }
        again
    }

    fn update_power(&mut self, snap: &mut AppSnapshot, power: win32::PowerState) {
        if snap.power.plugged_in != power.plugged_in {
            snap.battery_watts = None;
            snap.sensors.charger_watts = None;
            for probe in [Battery, Charger] {
                self.feeds.entry(probe).or_default().invalidate();
            }
        }
        snap.power = power;
    }
}

impl MainWindow {
    pub(super) fn sample(&mut self, ctx: &ComponentContext<Self>) {
        self.snap.keep_awake = keep_awake::snapshot();
        self.refreshes
            .update_power(&mut self.snap, win32::get_power_state());
        for &probe in samples(&self.page) {
            self.refreshes.request(probe, false, ctx);
        }
    }

    pub(super) fn load_page(&mut self, ctx: &ComponentContext<Self>) {
        if self.last_seq != ctx.input().refresh_seq {
            self.last_seq = ctx.input().refresh_seq;
            if !self.refreshes.writing(Controls) {
                self.snap.hotkeys = read_hotkeys();
                self.snap.read_control_settings();
            }
            self.snap.read_preferences();
        }
        if self.page == "drivers" && self.driver_catalog.is_none() && !self.drivers_loading {
            self.start_drivers(ctx);
        }
        if self.page == "metrics" {
            self.snap.metrics = crate::features::metrics::read_state();
        }
        for &probe in settings(&self.page) {
            self.refreshes.request(probe, true, ctx);
        }
        self.sample(ctx);
    }

    pub(super) fn measured(&mut self, ctx: &ComponentContext<Self>) {
        for probe in self.refreshes.receive(&mut self.snap, &self.page) {
            self.refreshes.request(probe, false, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn only_the_display_page_requests_ddc_and_no_page_waits_for_it() {
        let mut refresh = Refresh::default();
        for page in [
            "home",
            "cooling",
            "charge",
            "gpu",
            "performance",
            "metrics",
            "hotkeys",
            "system",
        ] {
            assert!(!settings(page).contains(&External));
            assert!(!samples(page).contains(&External));
        }
        assert!(settings("display").contains(&External));
        assert!(refresh.ready("home"));
        assert!(refresh.ready("hotkeys"));
        for probe in [Panel, Power] {
            refresh.feeds.entry(probe).or_default().last = Some(Instant::now());
        }
        assert!(refresh.ready("display"));
    }

    #[test]
    fn blocked_display_does_not_hold_other_readers_or_capture() {
        let mut refresh = Refresh::default();
        let mut snap = AppSnapshot::initial();
        let (started, waiting) = channel();
        let (release, blocked) = channel();
        let (wake, ready) = channel();
        let deadline = Duration::from_secs(2);
        let display_wake = wake.clone();
        refresh.start(
            External,
            true,
            move |_| {
                started.send(()).unwrap();
                blocked.recv().unwrap();
                Box::new(|_| {})
            },
            move || display_wake.send(()).unwrap(),
        );
        waiting.recv_timeout(deadline).unwrap();
        for (probe, value) in [(Cpu, 55), (Fans, 1800), (Battery, 12)] {
            let notify = wake.clone();
            refresh.start(
                probe,
                false,
                move |source| {
                    Box::new(move |s| match source {
                        Cpu => s.sensors.cpu_temp_c = Some(value as u8),
                        Fans => s.sensors.fan1_rpm = Some(value),
                        Battery => s.battery_watts = Some(f64::from(value)),
                        _ => unreachable!(),
                    })
                },
                move || notify.send(()).unwrap(),
            );
            ready.recv_timeout(deadline).unwrap();
            assert!(refresh.receive(&mut snap, "home").is_empty());
        }
        assert_eq!(snap.sensors.cpu_temp_c, Some(55));
        assert_eq!(snap.sensors.fan1_rpm, Some(1800));
        assert_eq!(snap.battery_watts, Some(12.0));
        custom_binds::start_capture(Some(1));
        snap.hotkeys = read_hotkeys();
        assert!(snap.hotkeys.custom_binds.capturing);
        assert_eq!(snap.hotkeys.custom_binds.capture_target, Some(1));
        release.send(()).unwrap();
        ready.recv_timeout(deadline).unwrap();
        assert!(refresh.receive(&mut snap, "hotkeys").is_empty());
        assert!(snap.hotkeys.custom_binds.capturing);
        custom_binds::cancel_capture();
        assert!(!read_hotkeys().custom_binds.capturing);
    }

    #[test]
    fn repeated_notifications_publish_then_reread_once_without_overlapping() {
        let mut feed = Feed::default();
        let mut snap = AppSnapshot::initial();
        assert!(feed.request(false));
        for _ in 0..100 {
            assert!(!feed.request(true));
        }
        assert!(feed.receive(Box::new(|s| s.battery_watts = Some(9.0)), &mut snap));
        assert_eq!(snap.battery_watts, Some(9.0));
        assert!(feed.request(false));
        assert!(!feed.request(false));
        assert!(!feed.receive(Box::new(|_| {}), &mut snap));
    }

    #[test]
    fn restoring_settings_invalidates_off_page_controls_but_not_measurements() {
        let mut refresh = Refresh::default();
        let mut snap = AppSnapshot::initial();
        for probe in [Controls, Graphics, Cpu] {
            refresh.feeds.entry(probe).or_default().last = Some(Instant::now());
        }
        assert!(refresh.ready("gpu"));
        assert!(refresh.feeds.get_mut(&Graphics).unwrap().request(false));
        refresh.settings_restored();
        assert!(refresh.loaded(Cpu));
        assert!(!refresh.ready("gpu"));
        refresh.completed.lock().unwrap().push((
            Graphics,
            Box::new(|_| panic!("published a pre-import power limit")),
        ));
        assert_eq!(refresh.receive(&mut snap, "gpu"), [Graphics]);
        assert!(!refresh.loaded(Graphics));
        for &probe in settings("gpu") {
            assert!(refresh.feeds.get_mut(&probe).unwrap().request(true));
            refresh
                .completed
                .lock()
                .unwrap()
                .push((probe, Box::new(|_| {})));
        }
        assert!(refresh.receive(&mut snap, "gpu").is_empty());
        assert!(refresh.ready("gpu"));
    }

    #[test]
    fn entering_metrics_after_plugging_in_replaces_the_old_charger_read_once() {
        let mut refresh = Refresh::default();
        let mut snap = AppSnapshot::initial();
        snap.power.plugged_in = false;
        assert!(refresh.feeds.entry(Charger).or_default().request(false));
        let mut ac = snap.power.clone();
        ac.plugged_in = true;
        refresh.update_power(&mut snap, ac);
        refresh
            .completed
            .lock()
            .unwrap()
            .push((Charger, Box::new(|_| panic!("published a pre-AC reading"))));
        assert_eq!(refresh.receive(&mut snap, "metrics"), [Charger]);
        assert!(refresh.feeds.get_mut(&Charger).unwrap().request(false));
        refresh
            .completed
            .lock()
            .unwrap()
            .push((Charger, Box::new(|s| s.sensors.charger_watts = Some(100))));
        assert!(refresh.receive(&mut snap, "metrics").is_empty());
        assert_eq!(snap.sensors.charger_watts, Some(100));
        assert!(!polls("metrics"));
    }

    #[test]
    fn a_pre_edit_read_cannot_replace_new_controls() {
        let mut refresh = Refresh::default();
        let mut snap = AppSnapshot::initial();
        assert!(refresh.feeds.entry(Controls).or_default().request(false));
        refresh.begin_write(Controls);
        snap.keyboard.current = Some("Dim".into());
        assert!(!refresh.feeds.get_mut(&Controls).unwrap().request(true));
        refresh.end_write(Controls);
        refresh.completed.lock().unwrap().push((
            Controls,
            Box::new(|_| panic!("published a superseded control sample")),
        ));
        assert_eq!(refresh.receive(&mut snap, "keyboard"), [Controls]);
        assert_eq!(snap.keyboard.current.as_deref(), Some("Dim"));
    }
}
