use super::{
    install_log, merge_saved_service_entries, parse_saved_service_state, registry,
    start_mode_arg_for,
};
use windows::core::{Owned, PCWSTR};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::Services::*;

const SNAPSHOT: &str = "Setup.DisabledQaxServices";
pub(super) const NAMES: [&str; 2] = ["QAXDefender.SDK", "QaxEngManager"];
const RECOVERY: &str = r"SOFTWARE\HSuperRollback";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Error {
    Unavailable = 51001,
    StartupUnknown = 51002,
    StillActive = 51003,
    NotRestored = 51004,
}

impl Error {
    pub fn from_code(code: u32) -> Option<Self> {
        [
            Self::Unavailable,
            Self::StartupUnknown,
            Self::StillActive,
            Self::NotRestored,
        ]
        .into_iter()
        .find(|&error| error as u32 == code)
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "QiAnXin service settings unavailable",
            Self::StartupUnknown => "Could not confirm QiAnXin startup settings",
            Self::StillActive => {
                "Startup disabled. Could not confirm that all QiAnXin services stopped."
            }
            Self::NotRestored => "QiAnXin restore not confirmed. Original settings retained.",
        }
    }
}

impl From<String> for Error {
    fn from(detail: String) -> Self {
        install_log(&format!("QiAnXin recovery settings: {detail}"));
        Self::Unavailable
    }
}

fn snapshot() -> Result<Option<String>, Error> {
    let machine = registry::query_string(HKEY_LOCAL_MACHINE, RECOVERY, SNAPSHOT)?;
    recovery_record(machine, || {
        registry::try_read_hkcu_string(registry::H_SUPER_KEY, SNAPSHOT)
    })
}

fn recovery_record(
    machine: Option<String>,
    legacy: impl FnOnce() -> Result<Option<String>, String>,
) -> Result<Option<String>, Error> {
    let saved = match machine {
        Some(record) if record.is_empty() => None,
        Some(record) => Some(record),
        None => legacy()?,
    };
    if saved.as_deref().is_some_and(|s| !valid_snapshot(s)) {
        return Err(Error::Unavailable);
    }
    Ok(saved)
}

fn store(saved: Option<&str>) -> Result<(), Error> {
    let saved = Some(saved.unwrap_or_default());
    registry::set_string(HKEY_LOCAL_MACHINE, RECOVERY, SNAPSHOT, saved)?;
    if registry::query_string(HKEY_LOCAL_MACHINE, RECOVERY, SNAPSHOT)?.as_deref() != saved {
        return Err(Error::Unavailable);
    }
    registry::write_hkcu_string(registry::H_SUPER_KEY, SNAPSHOT, None).map_err(Error::from)
}

pub(super) fn preserve_legacy_snapshot() -> Result<(), Error> {
    if registry::query_string(HKEY_LOCAL_MACHINE, RECOVERY, SNAPSHOT)?.is_none() {
        if let Some(legacy) = snapshot()? {
            store(Some(&legacy))?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
struct Service {
    name: &'static str,
    start: u32,
    delayed: bool,
    running: Option<bool>,
}

pub(super) fn running(name: &str) -> Option<bool> {
    let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    let mut status = SERVICE_STATUS::default();
    unsafe {
        let manager = Owned::new(OpenSCManagerW(None, None, SC_MANAGER_CONNECT).ok()?);
        let service =
            Owned::new(OpenServiceW(*manager, PCWSTR(wide.as_ptr()), SERVICE_QUERY_STATUS).ok()?);
        QueryServiceStatus(*service, &mut status).ok()?;
    }
    match status.dwCurrentState {
        SERVICE_RUNNING => Some(true),
        SERVICE_STOPPED => Some(false),
        _ => None,
    }
}

fn settled(mut read: impl FnMut() -> Vec<Service>, mut wait: impl FnMut()) -> Vec<Service> {
    let mut actual = read();
    for _ in 0..20 {
        if actual.iter().all(|s| s.running.is_some()) {
            break;
        }
        wait();
        actual = read();
    }
    actual
}

fn readback() -> Vec<Service> {
    let actual = settled(services, || {
        std::thread::sleep(std::time::Duration::from_millis(250))
    });
    install_log(&format!("QiAnXin service readback: {actual:?}"));
    actual
}

fn services() -> Vec<Service> {
    service_entries(running)
}

pub fn configuration() -> Status {
    Status {
        services: service_entries(|_| None),
        needs_restore: snapshot().ok().map(|record| record.is_some()),
    }
}

fn service_entries(activity: impl Fn(&str) -> Option<bool>) -> Vec<Service> {
    NAMES
        .into_iter()
        .filter_map(|name| {
            let key = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
            Some(Service {
                name,
                start: registry::read_hklm_dword(&key, "Start")?,
                delayed: registry::read_hklm_dword(&key, "DelayedAutostart") == Some(1),
                running: activity(name),
            })
        })
        .collect()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    services: Vec<Service>,
    pub needs_restore: Option<bool>,
}

impl Status {
    pub fn enabled(&self) -> Option<bool> {
        let enabled = self.services.first()?.start != 4;
        self.services
            .iter()
            .all(|s| (s.start != 4) == enabled)
            .then_some(enabled)
    }

    pub fn startup_label(&self) -> &'static str {
        match self.enabled() {
            Some(true) => "Startup enabled",
            Some(false) => "Startup disabled",
            None => "Startup partially enabled",
        }
    }
}

fn valid_snapshot(saved: &str) -> bool {
    saved.split(';').all(|entry| {
        let Some((name, data)) = entry.split_once('=') else {
            return false;
        };
        NAMES.contains(&name)
            && matches!(
                data.split(':').collect::<Vec<_>>().as_slice(),
                ["2" | "3" | "4", "0" | "1"] | ["2" | "3" | "4", "0" | "1", "0" | "1"]
            )
    })
}

fn recovery_entries(current: &[Service]) -> Result<String, Error> {
    if current.is_empty() {
        return Err(Error::Unavailable);
    }
    let entries: Result<Vec<_>, Error> = current
        .iter()
        .map(|s| {
            let active = s.running.ok_or(Error::Unavailable)?;
            Ok(format!(
                "{}={}:{}:{}",
                s.name,
                s.start,
                u8::from(s.delayed),
                u8::from(active)
            ))
        })
        .collect();
    Ok(entries?.join(";"))
}

pub(super) fn save() -> Result<Vec<&'static str>, Error> {
    let current = services();
    let entries = recovery_entries(&current)?;
    let existing = snapshot()?.filter(|saved| !restored(saved, &current));
    let saved = merge_saved_service_entries(existing.as_deref(), &entries);
    if !valid_snapshot(&saved) {
        return Err(Error::Unavailable);
    }
    store(Some(&saved))?;
    Ok(current.into_iter().map(|s| s.name).collect())
}

pub(super) fn check_result(expected: &[&str]) -> Result<(), Error> {
    let actual = readback();
    if snapshot()?.is_some_and(|saved| restored(&saved, &actual)) {
        store(None)?;
    }
    verify(expected, &actual)
}

fn verify(expected: &[&str], actual: &[Service]) -> Result<(), Error> {
    if !expected
        .iter()
        .all(|name| actual.iter().any(|s| s.name == *name && s.start == 4))
    {
        return Err(Error::StartupUnknown);
    }
    if actual.iter().any(|s| s.running != Some(false)) {
        return Err(Error::StillActive);
    }
    Ok(())
}

fn restored(saved: &str, actual: &[Service]) -> bool {
    saved.split(';').all(|entry| {
        let Some(state) = parse_saved_service_state(entry) else {
            return false;
        };
        actual.iter().any(|s| {
            s.name == state.name
                && start_mode_arg_for(s.start, s.delayed) == state.start_mode
                && (!state.was_running || state.start_mode == "disabled" || s.running == Some(true))
        })
    })
}

pub(super) fn restore() -> Result<(), Error> {
    let saved = snapshot()?.ok_or(Error::Unavailable)?;
    if !restored(&saved, &services()) {
        let failed = super::restore_services(&saved);
        if !failed.is_empty() {
            install_log(&format!("QiAnXin restore command failures: {failed:?}"));
        }
        if !restored(&saved, &readback()) {
            return Err(Error::NotRestored);
        }
    }
    store(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(index: usize, start: u32, running: Option<bool>) -> Service {
        Service {
            name: NAMES[index],
            start,
            running,
            delayed: false,
        }
    }

    #[test]
    #[ignore = "reads local Windows service status"]
    fn local_service_readback() {
        let actual = services();
        assert!(!actual.is_empty());
        assert!(actual.iter().all(|s| s.running.is_some()));
    }

    #[test]
    fn a_machine_record_supersedes_other_accounts_even_after_recovery() {
        let legacy = || Ok(Some("QaxEngManager=3:0".into()));
        let machine = Some("QaxEngManager=2:0:1".to_string());
        assert_eq!(recovery_record(None, legacy).unwrap(), legacy().unwrap());
        assert_eq!(recovery_record(machine.clone(), legacy).unwrap(), machine);
        assert_eq!(recovery_record(Some(String::new()), legacy).unwrap(), None);
        assert_eq!(
            recovery_record(Some("bad".into()), legacy),
            Err(Error::Unavailable)
        );
    }

    #[test]
    fn pending_results_settle_or_time_out_before_confirmation() {
        for state in [false, true] {
            let mut values = [None, None, Some(state)].into_iter();
            let mut waits = 0;
            let actual = settled(
                || vec![service(0, 3, values.next().unwrap())],
                || waits += 1,
            );
            assert_eq!(waits, 2);
            assert_eq!(actual[0].running, Some(state));
        }
        let mut waits = 0;
        let actual = settled(|| vec![service(0, 4, None)], || waits += 1);
        assert_eq!(waits, 20);
        assert!(verify(&NAMES[..1], &actual).is_err());
    }

    #[test]
    fn startup_and_runtime_are_independent() {
        let mut state = Status {
            services: vec![service(0, 4, Some(false)), service(1, 4, Some(true))],
            needs_restore: Some(true),
        };
        assert_eq!(state.enabled(), Some(false));
        assert_eq!(state.services[1].running, Some(true));
        assert!(verify(&NAMES, &state.services).is_err());
        state.services[1].running = None;
        assert!(verify(&NAMES, &state.services).is_err());
        state.services[1].running = Some(false);
        assert!(verify(&NAMES, &state.services).is_ok());
        state.services[0].start = 3;
        assert_eq!(state.enabled(), None);
        assert!(verify(&NAMES, &state.services).is_err());
        state.services[1].start = 2;
        assert_eq!(state.enabled(), Some(true));
        assert!(state.services.iter().all(|s| s.running == Some(false)));
        assert!(verify(&NAMES, &state.services[..1]).is_err());
    }

    #[test]
    fn new_recovery_records_require_confirmed_activity() {
        assert_eq!(recovery_entries(&[]), Err(Error::Unavailable));
        let mut states = [service(0, 2, None), service(1, 3, Some(false))];
        for delayed in [false, true] {
            states[0].delayed = delayed;
            states[0].running = None;
            assert_eq!(recovery_entries(&states), Err(Error::Unavailable));
            for active in [false, true] {
                states[0].running = Some(active);
                let saved = recovery_entries(&states).unwrap();
                assert!(valid_snapshot(&saved));
                assert!(restored(&saved, &states));
            }
        }
    }

    #[test]
    fn recovery_needs_every_original_setting_and_confirmed_activity() {
        let legacy = "QAXDefender.SDK=3:0;QaxEngManager=3:0";
        let saved = "QAXDefender.SDK=3:0:0;QaxEngManager=3:0:1";
        assert!(valid_snapshot(legacy) && valid_snapshot(saved));
        for bad in ["", "other=3:0", "QaxEngManager=bad", "QaxEngManager=3:0:2"] {
            assert!(!valid_snapshot(bad));
        }
        let mut actual = [service(0, 3, Some(false)), service(1, 3, Some(false))];
        assert!(restored(legacy, &actual));
        assert!(!restored(saved, &actual));
        actual[1].running = Some(true);
        assert!(restored(saved, &actual));
        assert!(!restored(saved, &actual[..1]));
        actual[0].start = 4;
        assert!(!restored(saved, &actual));
    }
}
