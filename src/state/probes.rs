use super::AppSnapshot;
use crate::features::{
    app_profiles, audio, charge_limit, cooling, devices, display, external_display, gpu_oc,
    keyboard_light, pc_manager_compat, power_tuning, touchpad,
};
use crate::hardware::{bios, sensors, specs};
use crate::maintenance::{autostart, installer};
use crate::native::{win32, wmi};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Probe {
    Machine,
    Controls,
    Cpu,
    Fans,
    Gpu,
    Charger,
    Battery,
    Health,
    Panel,
    External,
    Audio,
    Power,
    Graphics,
    System,
    Touchscreen,
    Charge,
    Lid,
}

pub type Reading = Box<dyn FnOnce(&mut AppSnapshot) + Send>;

impl Probe {
    pub fn read(self) -> Reading {
        match self {
            Self::Machine => {
                let specs = specs::read_specs();
                let bios = bios::is_wmi_present();
                let keyboard = keyboard_light::is_supported();
                let touchpad = touchpad::is_present();
                Box::new(move |s| {
                    s.specs = specs;
                    s.bios_wmi_available = bios;
                    s.keyboard.supported = keyboard;
                    s.touchpad.present = touchpad;
                })
            }
            Self::Controls => {
                let controls = win32::is_elevated().then(sensors::ControlSample::read);
                let fn_mode = crate::features::fn_lock::read_mode();
                let idle_seconds = keyboard_light::get_idle_timeout();
                let cooling = cooling::read_state();
                let gpu_mux = devices::read_gpu_mux_status();
                Box::new(move |s| {
                    if let Some(sample) = controls {
                        sample.publish();
                    }
                    s.cooling = cooling;
                    s.gpu_mux = gpu_mux;
                    s.keyboard.fn_mode = fn_mode;
                    s.keyboard.idle_seconds = idle_seconds;
                    s.read_control_settings();
                })
            }
            Self::Cpu => {
                let temp = sensors::read_cpu_temp();
                let load = win32::read_cpu_load_percent();
                Box::new(move |s| {
                    s.sensors.cpu_temp_c = temp.or(s.sensors.cpu_temp_c);
                    s.sensors.cpu_load_pct = load.or(s.sensors.cpu_load_pct);
                })
            }
            Self::Fans => {
                let first = sensors::read_fan(0).0;
                let second = sensors::read_fan(1).0;
                Box::new(move |s| {
                    s.sensors.fan1_rpm = first.or(s.sensors.fan1_rpm);
                    s.sensors.fan2_rpm = second.or(s.sensors.fan2_rpm);
                })
            }
            Self::Gpu => {
                let (state, gpu) = sensors::read_gpu();
                Box::new(move |s| s.sensors.update_gpu(state, gpu))
            }
            Self::Charger => {
                let watts = sensors::read_charger_watts();
                Box::new(move |s| {
                    if s.power.plugged_in {
                        s.sensors.charger_watts = watts.or(s.sensors.charger_watts);
                    }
                })
            }
            Self::Battery => {
                let watts = wmi::query_battery_watts();
                Box::new(move |s| s.battery_watts = watts.or(s.battery_watts))
            }
            Self::Health => {
                let health = win32::read_battery_health();
                Box::new(move |s| {
                    if let Some(health) = health {
                        s.battery_health = Some(health);
                    }
                })
            }
            Self::Panel => {
                let panel = display::read_state();
                let hdr = win32::is_hdr_active();
                Box::new(move |s| {
                    s.display = panel;
                    s.hdr_active = hdr;
                })
            }
            Self::External => {
                let monitors = external_display::probe_all();
                Box::new(move |s| s.external_monitors = monitors)
            }
            Self::Audio => {
                let supported = audio::is_mic_scene_supported();
                let scene = audio::read_mic_scene();
                let outputs = audio::list_output_endpoints();
                Box::new(move |s| {
                    s.sound.mic_scene_supported = supported;
                    s.sound.mic_scene = scene;
                    s.sound.outputs = outputs;
                })
            }
            Self::Power => {
                let tuning = power_tuning::read_state();
                let profiles = app_profiles::read_state();
                let windows_mode = win32::get_power_overlay_mode().map(str::to_string);
                Box::new(move |s| {
                    s.power_tuning = tuning;
                    s.app_profiles = profiles;
                    s.performance.windows_mode = windows_mode;
                })
            }
            Self::Graphics => {
                let gpu = gpu_oc::read_state();
                Box::new(move |s| s.gpu_oc = gpu)
            }
            Self::Touchscreen => {
                let enabled = crate::features::touchscreen::enabled();
                Box::new(move |s| s.touchscreen_enabled = enabled)
            }
            Self::System => {
                let autostart = autostart::is_enabled();
                let oem = installer::is_oem_services_active();
                let qax_installed = installer::is_security_services_installed();
                let qax_running = installer::is_security_services_running();
                let compat = pc_manager_compat::read_state();
                let mic_muted = devices::is_mic_muted();
                let wifi = devices::is_wifi_enabled();
                let touchpad = devices::is_touchpad_enabled();
                let lid = devices::read_lid_power_on();
                Box::new(move |s| {
                    s.app.autostart = autostart;
                    s.oem_services_active = oem;
                    s.qax_services_installed = qax_installed;
                    s.qax_services_running = qax_running;
                    s.pc_manager_compat = compat;
                    s.mic_muted = mic_muted;
                    s.wifi_enabled = wifi;
                    s.touchpad_enabled = touchpad;
                    (s.lid_power_on_supported, s.lid_power_on_enabled) = lid;
                })
            }
            Self::Charge => {
                let turbo = charge_limit::read_charge_turbo();
                let disabled = win32::is_service_disabled("DPS");
                Box::new(move |s| {
                    (s.charge.turbo_supported, s.charge.turbo_enabled) = turbo;
                    s.dps_disabled = disabled;
                })
            }
            Self::Lid => {
                let lid = win32::get_lid_keep_running();
                Box::new(move |s| (s.lid_keep_ac, s.lid_keep_dc) = lid)
            }
        }
    }
}
