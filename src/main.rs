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

    if let Some(first) = args.first() {
        if first == "--install" {
            let opts = args.get(1).map(String::as_str).unwrap_or("1,1");
            let mut parts = opts.split(',');
            let start = parts.next().unwrap_or("1") == "1";
            let rec = parts.next().unwrap_or("1") == "1";
            let disable_oem = match parts.next() {
                Some(v) => v == "1",
                None => crate::features::pc_manager_compat::read_mode() == "full",
            };
            if !win32::is_elevated() {
                match win32::run_elevated_self(&format!("--install {opts}")) {
                    Ok(code) => std::process::exit(code as i32),
                    Err(e) => {
                        eprintln!("Error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            match installer::install_local(start, rec, disable_oem) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("Install error: {e}");
                    std::process::exit(1);
                }
            }
        }
        if first == "--uninstall" {
            let opts = args.get(1).map(String::as_str).unwrap_or("0,0");
            let mut parts = opts.split(',');
            let keep = parts.next().unwrap_or("0") == "1";
            let reset = parts.next().unwrap_or("0") == "1";
            if !win32::is_elevated() {
                match win32::run_elevated_self(&format!("--uninstall {opts}")) {
                    Ok(code) => std::process::exit(code as i32),
                    Err(e) => {
                        eprintln!("Error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            match installer::uninstall_local(keep, reset) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("Uninstall error: {e}");
                    std::process::exit(1);
                }
            }
        }
        if let Some(name) = first.strip_prefix("--set-") {
            let value = args.get(1).map(String::as_str).unwrap_or("");
            match privileged::run_local(name, value) {
                Ok(()) => std::process::exit(0),
                Err(err) => {
                    eprintln!("Error: {err}");
                    std::process::exit(1);
                }
            }
        }
        if first == "--self-test" {
            std::process::exit(maintenance::self_test::run());
        }
    }

    let start_in_tray = args.iter().any(|a| a == "--tray");
    if installer::is_installed_copy() {
        let _ = std::fs::remove_file(installer::install_dir().join("HSuper.exe.old"));
        if !start_in_tray && win32::is_single_instance_running("Local\\HSuperSingleInstance") {
            logger::info("Another installed instance is already running; focusing existing window");
            win32::signal_show_event("Local\\HSuperShow");
            std::process::exit(0);
        }
        if !elevated && !start_in_tray && !args.iter().any(|a| a == "--no-elevate") {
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
