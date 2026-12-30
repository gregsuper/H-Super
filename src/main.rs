#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod features;
pub mod hardware;
pub mod i18n;
pub mod maintenance;
pub mod native;
pub mod reactor;
pub mod state;
pub mod ui;

use hardware::privileged;
use maintenance::{installer, logger};
use native::{hardening, win32};

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliAction {
    Install {
        start: bool,
        recommended: bool,
        disable_oem: Option<bool>,
        raw_opts: String,
    },
    Uninstall {
        keep_settings: bool,
        reset_charge: bool,
        raw_opts: String,
    },
    Set {
        name: String,
        value: String,
    },
    SelfTest,
    RunApp {
        start_in_tray: bool,
        no_elevate: bool,
    },
}

fn parse_cli_args(args: &[String]) -> CliAction {
    if let Some(first) = args.first() {
        if first == "--install" {
            let raw_opts = args.get(1).cloned().unwrap_or_else(|| "1,1".to_string());
            let mut parts = raw_opts.split(',');
            let start = parts.next().unwrap_or("1") == "1";
            let recommended = parts.next().unwrap_or("1") == "1";
            let disable_oem = parts.next().map(|v| v == "1");
            return CliAction::Install {
                start,
                recommended,
                disable_oem,
                raw_opts,
            };
        }
        if first == "--uninstall" {
            let raw_opts = args.get(1).cloned().unwrap_or_else(|| "0,0".to_string());
            let mut parts = raw_opts.split(',');
            let keep_settings = parts.next().unwrap_or("0") == "1";
            let reset_charge = parts.next().unwrap_or("0") == "1";
            return CliAction::Uninstall {
                keep_settings,
                reset_charge,
                raw_opts,
            };
        }
        if let Some(name) = first.strip_prefix("--set-") {
            return CliAction::Set {
                name: name.to_string(),
                value: args.get(1).cloned().unwrap_or_default(),
            };
        }
        if first == "--self-test" {
            return CliAction::SelfTest;
        }
    }
    CliAction::RunApp {
        start_in_tray: args.iter().any(|a| a == "--tray"),
        no_elevate: args.iter().any(|a| a == "--no-elevate"),
    }
}

fn main() {
    let elevated = win32::is_elevated();
    let _ = hardening::apply(elevated);
    win32::ensure_normal_priority();
    let args: Vec<String> = std::env::args().skip(1).collect();
    logger::init(elevated, &args);
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic payload".to_string()
        };
        logger::error(&format!("PANIC at {loc}: {payload}"));
    }));

    if args.first().is_some_and(|s| s == "--uninstall-ui") {
        if win32::acquire_single_instance("Local\\HSuperSetupInstance") {
            reactor::run_uninstall_ui();
        }
        return;
    }

    let (start_in_tray, no_elevate) = match parse_cli_args(&args) {
        CliAction::Install {
            start,
            recommended,
            disable_oem,
            raw_opts,
        } => {
            let disable_oem = disable_oem
                .unwrap_or_else(|| crate::features::pc_manager_compat::read_mode() == "full");
            if !win32::is_elevated() {
                match win32::run_elevated_self(&format!("--install {raw_opts}")) {
                    Ok(code) => std::process::exit(code as i32),
                    Err(e) => {
                        eprintln!("Error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            match installer::install_local(start, recommended, disable_oem) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    installer::install_log(&format!("Install error: {e}"));
                    eprintln!("Install error: {e}");
                    std::process::exit(1);
                }
            }
        }
        CliAction::Uninstall {
            keep_settings,
            reset_charge,
            raw_opts,
        } => {
            if !win32::is_elevated() {
                match win32::run_elevated_self(&format!("--uninstall {raw_opts}")) {
                    Ok(code) => std::process::exit(code as i32),
                    Err(e) => {
                        eprintln!("Error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            match installer::uninstall_local(keep_settings, reset_charge) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    installer::install_log(&format!("Uninstall error: {e}"));
                    eprintln!("Uninstall error: {e}");
                    std::process::exit(1);
                }
            }
        }
        CliAction::Set { name, value } if name == "gpu-mode-result" => {
            let code = match crate::features::gpu_mux::apply_mode(&value) {
                Ok(true) => privileged::GPU_REBOOT_REQUIRED,
                Ok(false) => 0,
                Err(_) => 1,
            };
            std::process::exit(code as i32);
        }
        CliAction::Set { name, value } => match privileged::run_local(&name, &value) {
            Ok(()) => std::process::exit(0),
            Err(err) => {
                eprintln!("Error: {}", err.message());
                std::process::exit(err.exit_code());
            }
        },
        CliAction::SelfTest => std::process::exit(maintenance::self_test::run()),
        CliAction::RunApp {
            start_in_tray,
            no_elevate,
        } => (start_in_tray, no_elevate),
    };

    if installer::is_installed_copy() {
        if !start_in_tray && win32::is_single_instance_running("Local\\HSuperSingleInstance") {
            logger::info("Another installed instance is already running; focusing existing window");
            win32::signal_show_event("Local\\HSuperShow");
            std::process::exit(0);
        }
        if !elevated && !start_in_tray && !no_elevate {
            let joined = args.join(" ");
            if win32::spawn_elevated_self(&joined) {
                std::process::exit(0);
            }
        }
        let mut acquired = win32::acquire_single_instance("Local\\HSuperSingleInstance");
        if !acquired && start_in_tray {
            // During an update (especially from an older build), wait up to ~5s for the previous
            // instance to release its mutex before giving up.
            for _ in 0..35 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                if win32::acquire_single_instance("Local\\HSuperSingleInstance") {
                    acquired = true;
                    break;
                }
            }
        }
        if !acquired {
            logger::info("Another installed instance is already running; exiting");
            if !start_in_tray {
                win32::signal_show_event("Local\\HSuperShow");
            }
            std::process::exit(0);
        }
    } else if !win32::acquire_single_instance("Local\\HSuperSetupInstance") {
        std::process::exit(0);
    }

    reactor::run(start_in_tray);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_cli_install_uninstall_set_and_app_flags() {
        assert_eq!(
            parse_cli_args(&vec_s(&["--install", "1,0,1"])),
            CliAction::Install {
                start: true,
                recommended: false,
                disable_oem: Some(true),
                raw_opts: "1,0,1".into(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--install", "0,1"])),
            CliAction::Install {
                start: false,
                recommended: true,
                disable_oem: None,
                raw_opts: "0,1".into(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--install"])),
            CliAction::Install {
                start: true,
                recommended: true,
                disable_oem: None,
                raw_opts: "1,1".into(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--uninstall", "1,1"])),
            CliAction::Uninstall {
                keep_settings: true,
                reset_charge: true,
                raw_opts: "1,1".into(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--uninstall"])),
            CliAction::Uninstall {
                keep_settings: false,
                reset_charge: false,
                raw_opts: "0,0".into(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--set-charge-limit", "Home"])),
            CliAction::Set {
                name: "charge-limit".into(),
                value: "Home".into(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--set-touchpad"])),
            CliAction::Set {
                name: "touchpad".into(),
                value: String::new(),
            }
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--self-test"])),
            CliAction::SelfTest
        );
        assert_eq!(
            parse_cli_args(&vec_s(&["--tray", "--no-elevate"])),
            CliAction::RunApp {
                start_in_tray: true,
                no_elevate: true,
            }
        );
        assert_eq!(
            parse_cli_args(&[]),
            CliAction::RunApp {
                start_in_tray: false,
                no_elevate: false,
            }
        );
    }
}
