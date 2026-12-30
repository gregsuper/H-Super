use crate::features::{charge_limit, keyboard_light, performance_mode};
use crate::hardware::bios;
use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32;
use serde::Serialize;

const MAX_PLAUSIBLE_RPM: u16 = 8000;
const CPU_ZONE: u8 = 0x00;
const BATTERY_ZONE: u8 = 0x0E;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SensorSnapshot {
    pub elevated: bool,
    pub fan1_rpm: Option<u16>,
    pub fan2_rpm: Option<u16>,
    pub fan1_target_rpm: Option<u16>,
    pub fan2_target_rpm: Option<u16>,
    pub cpu_temp_c: Option<u8>,
    pub cpu_load_pct: Option<u8>,
    pub battery_temp_c: Option<u8>,
    pub gpu_temp_c: Option<u32>,
    pub gpu_power_w: Option<f32>,
    pub gpu_clock_mhz: Option<u32>,
    pub gpu_util_pct: Option<u8>,
    pub dgpu_power_state: String,
    pub keyboard_light: Option<String>,
    pub charge_start: Option<u8>,
    pub charge_end: Option<u8>,
    pub performance_mode: Option<String>,
    pub charger_watts: Option<u16>,
}

pub fn decode_fan(reply: &[u8]) -> (Option<u16>, Option<u16>) {
    let actual = bios::word(reply, 1).filter(|&rpm| rpm <= MAX_PLAUSIBLE_RPM);
    let target = bios::word(reply, 3);
    (actual, target)
}

pub fn read_fan(index: u8) -> (Option<u16>, Option<u16>) {
    bios::try_run(bios::command(0x02, 0x08, &[index]))
        .map(|r| decode_fan(&r))
        .unwrap_or((None, None))
}

fn read_temperature(zone: u8) -> Option<u8> {
    bios::try_run(bios::command(0x02, 0x02, &[zone])).and_then(|r| bios::byte(&r, 2))
}

pub fn decode_charger_watts(reply: &[u8]) -> Option<u16> {
    bios::word(reply, 1)
        .filter(|&v| (5..=400).contains(&v))
        .or_else(|| {
            bios::byte(reply, 1)
                .map(u16::from)
                .filter(|&v| (5..=250).contains(&v))
        })
}

pub fn read_charger_watts() -> Option<u16> {
    if !win32::get_power_state().plugged_in {
        return None;
    }
    let mut best: Option<u16> = None;
    for slot in [0x00u8, 0x01, 0x10, 0x11] {
        if let Some(reply) = bios::try_run(bios::command(0x02, 0x09, &[slot])) {
            if let Some(v) = decode_charger_watts(&reply) {
                best = Some(best.map_or(v, |prev| prev.max(v)));
            }
        }
    }
    best
}

pub fn read_cpu_temp() -> Option<u8> {
    read_temperature(CPU_ZONE).filter(|&t| t > 0 && t < 125)
}

pub fn read_gpu() -> (win32::DgpuPowerState, win32::NvidiaGpuTelemetry) {
    let state = win32::read_dgpu_power_state();
    let telemetry = if state == win32::DgpuPowerState::Active {
        win32::read_nvidia_gpu_telemetry()
    } else {
        win32::NvidiaGpuTelemetry::default()
    };
    (state, telemetry)
}

pub struct ControlSample {
    charge: (Option<u8>, Option<u8>),
    light: Option<String>,
    performance: Result<Option<&'static str>, bios::BiosError>,
    previous_charge: Option<String>,
    previous_light: Option<String>,
    previous_performance: String,
}

impl ControlSample {
    pub fn read() -> Self {
        Self {
            previous_charge: registry::read_hkcu_string(H_SUPER_KEY, "Charge.Current"),
            previous_light: registry::read_hkcu_string(H_SUPER_KEY, "Light.Current"),
            previous_performance: performance_mode::current_stored_state(),
            charge: charge_limit::read_ec_window(),
            light: keyboard_light::read_effective_mode(),
            performance: performance_mode::read_from_bios(),
        }
    }

    // A hotkey, profile or schedule can change a control during the firmware reads.
    pub fn publish(&self) {
        let mut changed = false;
        let mut publish = |key, before: &Option<String>, observed: Option<&str>| {
            if observed.is_some()
                && observed != before.as_deref()
                && registry::read_hkcu_string(H_SUPER_KEY, key) == *before
            {
                changed |= registry::write_hkcu_string(H_SUPER_KEY, key, observed).is_ok();
            }
        };
        if let (Some(start), Some(end)) = self.charge {
            publish(
                "Charge.Current",
                &self.previous_charge,
                charge_limit::from_range(start, end),
            );
        }
        publish("Light.Current", &self.previous_light, self.light.as_deref());
        if self.previous_performance == performance_mode::current_stored_state() {
            performance_mode::publish_bios_mode(&self.performance);
            changed |=
                matches!(self.performance, Ok(Some(mode)) if mode != self.previous_performance);
        }
        if changed {
            crate::ui::tray_menu::refresh();
        }
    }
}

impl SensorSnapshot {
    pub fn update_gpu(&mut self, state: win32::DgpuPowerState, gpu: win32::NvidiaGpuTelemetry) {
        if state == win32::DgpuPowerState::Unknown && !self.dgpu_power_state.is_empty() {
            return;
        }
        self.dgpu_power_state = state.as_str().to_string();
        if state == win32::DgpuPowerState::Active {
            self.gpu_temp_c = gpu.temp_c.or(self.gpu_temp_c);
            self.gpu_power_w = gpu.power_w.or(self.gpu_power_w);
            self.gpu_clock_mhz = gpu.clock_mhz.or(self.gpu_clock_mhz);
            self.gpu_util_pct = gpu.util_pct.or(self.gpu_util_pct);
        } else {
            self.gpu_temp_c = None;
            self.gpu_power_w = None;
            self.gpu_clock_mhz = None;
            self.gpu_util_pct = None;
        }
    }
}

pub fn read_all() -> SensorSnapshot {
    let (state, gpu) = read_gpu();
    let mut result = SensorSnapshot {
        elevated: win32::is_elevated(),
        cpu_load_pct: win32::read_cpu_load_percent(),
        ..Default::default()
    };
    result.update_gpu(state, gpu);
    if result.elevated {
        (result.fan1_rpm, result.fan1_target_rpm) = read_fan(0);
        (result.fan2_rpm, result.fan2_target_rpm) = read_fan(1);
        let controls = ControlSample::read();
        controls.publish();
        (result.charge_start, result.charge_end) = controls.charge;
        result.keyboard_light = controls.light;
        result.performance_mode = controls.performance.ok().flatten().map(str::to_string);
        result.cpu_temp_c = read_cpu_temp();
        result.battery_temp_c = read_temperature(BATTERY_ZONE).filter(|&t| t > 0 && t < 125);
        result.charger_watts = read_charger_watts();
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_read_errors_retain_last_temperature_but_sleep_clears_it() {
        use win32::{DgpuPowerState, NvidiaGpuTelemetry};
        let mut sensors = SensorSnapshot::default();
        sensors.update_gpu(
            DgpuPowerState::Active,
            NvidiaGpuTelemetry {
                temp_c: Some(42),
                ..Default::default()
            },
        );
        sensors.update_gpu(DgpuPowerState::Active, NvidiaGpuTelemetry::default());
        sensors.update_gpu(DgpuPowerState::Unknown, NvidiaGpuTelemetry::default());
        assert_eq!(sensors.gpu_temp_c, Some(42));
        sensors.update_gpu(DgpuPowerState::Sleeping, NvidiaGpuTelemetry::default());
        assert_eq!(sensors.gpu_temp_c, None);
        assert_eq!(sensors.dgpu_power_state, "sleeping");
    }

    #[test]
    fn decodes_plausible_fan_rpm_and_filters_garbage() {
        // status=0, actual=2400 (0x0960), target=2600 (0x0A28)
        let reply = [0x00, 0x60, 0x09, 0x28, 0x0A];
        assert_eq!(decode_fan(&reply), (Some(2400), Some(2600)));

        // > 8000 RPM is filtered out as invalid sensor reading
        let bogus = [0x00, 0xFF, 0xFF, 0x00, 0x00];
        assert_eq!(decode_fan(&bogus), (None, Some(0)));

        // 0 RPM (fan stopped) is valid
        let stopped = [0x00, 0x00, 0x00, 0x00, 0x00];
        assert_eq!(decode_fan(&stopped), (Some(0), Some(0)));

        // Short reply
        assert_eq!(decode_fan(&[0x00, 0x10]), (None, None));
    }

    #[test]
    fn decodes_charger_watts_from_word_or_byte() {
        // 100W in little-endian u16
        assert_eq!(decode_charger_watts(&[0x00, 100, 0x00]), Some(100));
        // 240W in little-endian u16
        assert_eq!(decode_charger_watts(&[0x00, 240, 0x00]), Some(240));
        // 300W (0x012C) in little-endian u16
        assert_eq!(decode_charger_watts(&[0x00, 0x2C, 0x01]), Some(300));
        // Word out of range (>400), falls back to byte[1] if 5..=250
        assert_eq!(decode_charger_watts(&[0x00, 65, 0xFF]), Some(65));
        // Below 5W is ignored
        assert_eq!(decode_charger_watts(&[0x00, 0, 0]), None);
        assert_eq!(decode_charger_watts(&[0x00, 4, 0]), None);
        // Empty reply
        assert_eq!(decode_charger_watts(&[]), None);
    }
}
