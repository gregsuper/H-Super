use crate::native::registry::{self, H_SUPER_KEY};
use crate::native::win32::{self, DisplayInfo};
use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayState {
    pub info: Option<DisplayInfo>,
    pub auto_rate: bool,
    pub skip_auto_rate_fullscreen: bool,
    pub saved_rate: Option<u32>,
    pub color_mode: String,
    pub native_white: bool,
    pub color_supported: bool,
    pub external_monitor_connected: bool,
    pub external_only: bool,
    pub black_curtain_active: bool,
    pub drr_enabled: bool,
    /// "off" | "soft" | "strong"
    pub shadow_boost: String,
    /// "off" | "cool" | "standard" | "warm"
    pub eye_care: String,
    pub custom_icc_name: Option<String>,
}

pub fn is_color_supported() -> bool {
    static HAS_INTEL_CLIB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let has_intel = *HAS_INTEL_CLIB.get_or_init(|| unsafe {
        windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::w!("ControlLib.dll"))
            .is_ok()
    });
    has_intel && crate::features::gpu_mux::read_status().effective_mode != "Discrete"
}

pub fn read_state() -> DisplayState {
    let info = win32::get_built_in_display_info();
    let auto_rate = registry::read_hkcu_flag(H_SUPER_KEY, "Display.AutoRate").unwrap_or(false);
    let skip_auto_rate_fullscreen =
        registry::read_hkcu_flag(H_SUPER_KEY, "Display.SkipAutoRateInFullscreen").unwrap_or(true);
    let saved_rate = registry::read_hkcu_dword(H_SUPER_KEY, "Display.RefreshRate");
    let color_mode = match registry::read_hkcu_dword(H_SUPER_KEY, "Display.ColorMode") {
        Some(1) => "sRGB",
        Some(2) => "DisplayP3",
        Some(3) => "AdobeRGB",
        _ => "Native",
    }
    .to_string();
    let native_white = registry::read_hkcu_flag(H_SUPER_KEY, "Display.NativeWhite").unwrap_or(true);

    DisplayState {
        info,
        auto_rate,
        skip_auto_rate_fullscreen,
        saved_rate,
        color_mode,
        native_white,
        color_supported: is_color_supported(),
        external_monitor_connected: is_external_monitor_connected(),
        external_only: is_external_only_active(),
        black_curtain_active: is_black_curtain_active(),
        drr_enabled: is_drr_enabled(),
        shadow_boost: current_shadow_boost(),
        eye_care: current_eye_care(),
        custom_icc_name: registry::read_hkcu_string(H_SUPER_KEY, "Display.CustomIccName"),
    }
}

pub fn set_refresh_rate(hz: u32) -> Result<(), String> {
    super::app_profiles::change_refresh_choice(false, Some(hz), || {
        win32::set_built_in_refresh_rate(hz)?;
        registry::write_hkcu_flag(H_SUPER_KEY, "Display.AutoRate", Some(false))?;
        registry::write_hkcu_dword(H_SUPER_KEY, "Display.RefreshRate", Some(hz))
    })
}

/// Temporarily switches the built-in refresh rate (e.g. for an app profile)
/// without overwriting `Display.AutoRate` or the user's saved `Display.RefreshRate`.
pub fn apply_temporary_refresh_rate(hz: u32) -> Result<(), String> {
    win32::set_temporary_refresh_rate(hz)
}

pub fn next_refresh_rate(available: &[u32], current: Option<u32>) -> Option<u32> {
    let mut rates = available.to_vec();
    rates.sort_unstable();
    rates.dedup();
    if rates.is_empty() {
        return None;
    }
    let cur = current.unwrap_or(rates[0]);
    Some(match rates.iter().position(|&r| r == cur) {
        Some(idx) => rates[(idx + 1) % rates.len()],
        None => rates[0],
    })
}

/// Cycles to the next supported refresh rate (e.g. 60 -> 90 -> 120 -> 60) for Fn+R.
pub fn cycle_refresh_rate() -> Result<u32, String> {
    let info = win32::get_built_in_display_info()
        .ok_or_else(|| "Built-in display not found".to_string())?;
    let next = next_refresh_rate(&info.available_hz, info.current_hz)
        .ok_or_else(|| "No refresh rates available".to_string())?;
    set_refresh_rate(next)?;
    Ok(next)
}

pub fn set_auto_rate(auto: bool) -> Result<(), String> {
    super::app_profiles::change_refresh_choice(auto, None, || {
        registry::write_hkcu_flag(H_SUPER_KEY, "Display.AutoRate", Some(auto))?;
        if auto {
            apply_auto_rate_now(false)?;
        }
        Ok(())
    })
}

pub fn set_skip_auto_rate_fullscreen(skip: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Display.SkipAutoRateInFullscreen", Some(skip))
}

pub fn should_skip_auto_rate(skip_fullscreen: bool, is_fullscreen: bool) -> bool {
    skip_fullscreen && is_fullscreen
}

/// Applies the AC/battery target refresh rate when `Display.AutoRate` is enabled.
/// When `respect_fullscreen` is true (power plug/unplug & resume events), skips switching
/// if a fullscreen D3D game or presentation app is active so frames are not dropped.
pub fn apply_auto_rate_now(respect_fullscreen: bool) -> Result<(), String> {
    if registry::try_read_hkcu_dword(H_SUPER_KEY, "Display.AutoRate")?.unwrap_or(0) == 0 {
        return Ok(());
    }
    if respect_fullscreen {
        let skip_fs = registry::read_hkcu_flag(H_SUPER_KEY, "Display.SkipAutoRateInFullscreen")
            .unwrap_or(true);
        if should_skip_auto_rate(skip_fs, win32::is_fullscreen_app_active()) {
            crate::maintenance::logger::info(
                "Skipping auto refresh rate switch while fullscreen app is active",
            );
            return Ok(());
        }
    }
    let info = win32::get_built_in_display_info().ok_or("Built-in display not found")?;
    let wanted = if win32::get_power_state().plugged_in {
        info.highest_hz
    } else {
        60
    };
    if wanted == 0 {
        return Err("No refresh rate available for the built-in display".into());
    }
    if info.current_hz == Some(wanted) {
        return Ok(());
    }
    win32::set_built_in_refresh_rate(wanted)
}

pub fn color_mode_to_dword(mode: &str) -> u32 {
    match mode.to_ascii_lowercase().as_str() {
        "srgb" => 1,
        "displayp3" | "p3" => 2,
        "adobergb" => 3,
        _ => 0,
    }
}

pub fn dword_to_color_mode(val: Option<u32>) -> &'static str {
    match val {
        Some(1) => "sRGB",
        Some(2) => "DisplayP3",
        Some(3) => "AdobeRGB",
        _ => "Native",
    }
}

pub fn set_color_mode(mode: &str) -> Result<(), String> {
    registry::write_hkcu_dword(
        H_SUPER_KEY,
        "Display.ColorMode",
        Some(color_mode_to_dword(mode)),
    )
}

pub fn set_native_white(on: bool) -> Result<(), String> {
    registry::write_hkcu_flag(H_SUPER_KEY, "Display.NativeWhite", Some(on))
}

static BLACK_CURTAIN_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn is_black_curtain_active() -> bool {
    BLACK_CURTAIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
}

/// Checks if at least one external monitor is currently attached (using DisplayConfig).
pub fn is_external_monitor_connected() -> bool {
    use windows::Win32::Devices::Display::{
        GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, QDC_ALL_PATHS,
    };
    const INTERNAL: i32 = 0x8000_0000u32 as i32; // DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
    const OTHER_INTERNAL: i32 = 11; // DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
    const LVDS: i32 = 6;
    const UDI_EMBEDDED: i32 = 13;

    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut path_count, &mut mode_count).is_err()
            || path_count == 0
        {
            return false;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ALL_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return false;
        }
        paths[..path_count as usize].iter().any(|p| {
            let tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY = p.targetInfo.outputTechnology;
            p.targetInfo.targetAvailable.as_bool()
                && !matches!(tech.0, INTERNAL | OTHER_INTERNAL | LVDS | UDI_EMBEDDED)
        })
    }
}

/// Returns true when the current display topology is External-Only (internal panel disabled).
pub fn is_external_only_active() -> bool {
    use windows::Win32::Devices::Display::{
        GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TOPOLOGY_EXTERNAL, DISPLAYCONFIG_TOPOLOGY_ID,
        QDC_DATABASE_CURRENT,
    };
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    let mut topology = DISPLAYCONFIG_TOPOLOGY_ID(0);
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut path_count, &mut mode_count)
            .is_err()
        {
            return false;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_DATABASE_CURRENT,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            Some(&mut topology),
        )
        .is_err()
        {
            return false;
        }
        topology == DISPLAYCONFIG_TOPOLOGY_EXTERNAL
    }
}

/// Switches between External-Only (`external_only = true`) and Extend (`external_only = false`).
pub fn set_external_only(external_only: bool) -> Result<(), String> {
    use windows::Win32::Devices::Display::{
        SetDisplayConfig, SDC_APPLY, SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_EXTERNAL,
    };
    if external_only && !is_external_monitor_connected() {
        return Err("No external monitor connected".into());
    }
    let flags = SDC_APPLY
        | if external_only {
            SDC_TOPOLOGY_EXTERNAL
        } else {
            SDC_TOPOLOGY_EXTEND
        };
    let rc = unsafe { SetDisplayConfig(None, None, flags) };
    if rc != 0 {
        return Err(format!("SetDisplayConfig failed: {rc}"));
    }
    Ok(())
}

/// Shows a fullscreen black curtain overlay at 0% brightness without putting the laptop to sleep.
/// Any keypress or mouse click dismisses the curtain and restores brightness.
pub fn show_black_curtain() {
    use std::sync::atomic::Ordering;
    if BLACK_CURTAIN_ACTIVE.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        run_black_curtain_window();
        BLACK_CURTAIN_ACTIVE.store(false, Ordering::SeqCst);
        crate::reactor::notify_refresh();
    });
}

fn run_black_curtain_window() {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetSystemMetrics, PostQuitMessage, RegisterClassW, SetForegroundWindow, ShowCursor,
        ShowWindow, TranslateMessage, MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW, WM_ACTIVATEAPP, WM_KEYDOWN, WM_LBUTTONDOWN,
        WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_POPUP,
    };

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_ACTIVATEAPP if wparam.0 == 0 => {
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    let prev_brightness = crate::native::wmi::read_display_brightness();
    let _ = crate::native::wmi::set_display_brightness(0);

    unsafe {
        let hinst = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
        let class_name = w!("HSuperBlackCurtain");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1920);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1080);

        if let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!(""),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            hinst,
            None,
        ) {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            ShowCursor(false);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            ShowCursor(true);
        }
    }

    if let Some(b) = prev_brightness {
        let _ = crate::native::wmi::set_display_brightness(b);
    }
}

// ---- Windows 11 Dynamic Refresh Rate (DRR) ----

const DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE: u32 = 0x0000_0008;

/// Returns true if Windows Dynamic Refresh Rate (DRR) is active on the built-in display path.
pub fn is_drr_enabled() -> bool {
    use windows::Win32::Devices::Display::{
        GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, QDC_ONLY_ACTIVE_PATHS,
    };
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .is_err()
            || path_count == 0
        {
            return false;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return false;
        }
        paths[..path_count as usize]
            .iter()
            .any(|p| (p.flags & DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE) != 0)
    }
}

/// Toggles Windows 11 Dynamic Refresh Rate (DRR) on active internal display paths.
pub fn set_drr_enabled(enabled: bool) -> Result<(), String> {
    use windows::Win32::Devices::Display::{
        GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, QDC_ONLY_ACTIVE_PATHS, SDC_ALLOW_CHANGES, SDC_APPLY,
        SDC_SAVE_TO_DATABASE, SDC_USE_SUPPLIED_DISPLAY_CONFIG,
    };
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    unsafe {
        let sz_rc =
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count);
        if sz_rc.0 != 0 {
            return Err(format!("GetDisplayConfigBufferSizes failed: {}", sz_rc.0));
        }
        if path_count == 0 {
            return Err("No active display paths found".into());
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let q_rc = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        );
        if q_rc.0 != 0 {
            return Err(format!("QueryDisplayConfig failed: {}", q_rc.0));
        }

        for p in &mut paths[..path_count as usize] {
            if enabled {
                p.flags |= DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            } else {
                p.flags &= !DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            }
        }
        let rc = SetDisplayConfig(
            Some(&paths[..path_count as usize]),
            Some(&modes[..mode_count as usize]),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE | SDC_ALLOW_CHANGES,
        );
        if rc != 0 {
            return Err(format!(
                "Windows DRR is not supported on this display/driver (code {rc})"
            ));
        }
    }
    Ok(())
}

// ---- Unified 1D GDI Gamma Pipeline: Shooter Shadow Boost + Eye Care Presets ----

#[derive(Default)]
struct GammaState {
    shadow_boost: String,
    eye_care: String,
    baseline: Option<Vec<u16>>,
}

static GAMMA_STATE: std::sync::OnceLock<std::sync::Mutex<GammaState>> = std::sync::OnceLock::new();

fn gamma_state() -> &'static std::sync::Mutex<GammaState> {
    GAMMA_STATE.get_or_init(|| {
        let eye_care = registry::read_hkcu_string(H_SUPER_KEY, "Display.EyeCare")
            .map(|s| normalize_eye_care(&s).to_string())
            .unwrap_or_else(|| "off".to_string());
        std::sync::Mutex::new(GammaState {
            shadow_boost: "off".to_string(),
            eye_care,
            baseline: None,
        })
    })
}

pub fn normalize_eye_care(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "cool" => "cool",
        "standard" => "standard",
        "warm" => "warm",
        _ => "off",
    }
}

pub fn eye_care_gains(mode: &str) -> (f64, f64, f64) {
    match normalize_eye_care(mode) {
        "cool" => (0.92019, 0.92026, 0.92598),
        "standard" => (1.0, 1.0, 0.92598),
        "warm" => (1.0, 1.0, 0.8645),
        _ => (1.0, 1.0, 1.0),
    }
}

pub fn current_shadow_boost() -> String {
    gamma_state()
        .lock()
        .map(|g| g.shadow_boost.clone())
        .unwrap_or_else(|_| "off".into())
}

pub fn current_eye_care() -> String {
    gamma_state()
        .lock()
        .map(|g| g.eye_care.clone())
        .unwrap_or_else(|_| "off".into())
}

/// Builds a 256×3 (768-element) 16-bit GDI gamma ramp composing Shadow Boost with Eye Care tint.
pub fn build_display_gamma_ramp(shadow_level: &str, eye_care_mode: &str) -> Vec<u16> {
    let mut ramp = vec![0u16; 768];
    let lower = shadow_level.trim().to_ascii_lowercase();
    let eye = normalize_eye_care(eye_care_mode);
    let (r_gain, g_gain, b_gain) = eye_care_gains(eye);
    let has_shadow = lower == "soft" || lower == "strong";

    let (gamma, gamma_weight, toe_lift) = if lower == "strong" {
        (0.62_f64, 0.78_f64, 0.085_f64)
    } else {
        (0.78_f64, 0.72_f64, 0.045_f64)
    };
    let linear_weight = 1.0 - gamma_weight;

    let mut prev_r: u16 = 0;
    let mut prev_g: u16 = 0;
    let mut prev_b: u16 = 0;
    for i in 0..256 {
        let x = i as f64 / 255.0;
        let base_y = if has_shadow {
            if i == 255 {
                1.0
            } else {
                (x.powf(gamma) * gamma_weight + x * linear_weight + toe_lift * (1.0 - x).powi(3))
                    .clamp(0.0, 1.0)
            }
        } else {
            x
        };
        let encode = |v: f64, prev: &mut u16| -> u16 {
            let scaled = (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
            let mono = scaled.max(*prev);
            *prev = mono;
            mono
        };
        ramp[i] = encode(base_y * r_gain, &mut prev_r);
        ramp[256 + i] = encode(base_y * g_gain, &mut prev_g);
        ramp[512 + i] = encode(base_y * b_gain, &mut prev_b);
    }
    ramp
}

/// Builds a 256×3 (768-element) 16-bit GDI gamma ramp lifting dark shadows while preserving white (65535).
pub fn build_shadow_boost_ramp(level: &str) -> Vec<u16> {
    build_display_gamma_ramp(level, "off")
}

fn apply_gamma_locked(
    guard: &mut GammaState,
    next_shadow: &str,
    next_eye: &str,
) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};

    #[link(name = "gdi32")]
    extern "system" {
        fn GetDeviceGammaRamp(hdc: *mut std::ffi::c_void, lp_ramp: *mut u16) -> i32;
        fn SetDeviceGammaRamp(hdc: *mut std::ffi::c_void, lp_ramp: *const u16) -> i32;
    }

    let dev_name = win32::get_built_in_display_info()
        .map(|i| i.gdi_name)
        .unwrap_or_else(|| r"\\.\DISPLAY1".into());
    let dev_w: Vec<u16> = dev_name.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let hdc = CreateDCW(PCWSTR::null(), PCWSTR(dev_w.as_ptr()), PCWSTR::null(), None);
        if hdc.is_invalid() {
            return Err("Could not open built-in display DC".into());
        }
        if next_shadow == "off" && next_eye == "off" {
            let restore = guard
                .baseline
                .take()
                .unwrap_or_else(|| build_display_gamma_ramp("off", "off"));
            let ok = SetDeviceGammaRamp(hdc.0, restore.as_ptr()) != 0;
            let _ = DeleteDC(hdc);
            if !ok {
                return Err("SetDeviceGammaRamp failed to restore gamma".into());
            }
            guard.shadow_boost = "off".into();
            guard.eye_care = "off".into();
            return Ok(());
        }

        if guard.baseline.is_none() {
            let mut baseline = vec![0u16; 768];
            if GetDeviceGammaRamp(hdc.0, baseline.as_mut_ptr()) != 0 {
                guard.baseline = Some(baseline);
            }
        }
        let ramp = build_display_gamma_ramp(next_shadow, next_eye);
        let ok = SetDeviceGammaRamp(hdc.0, ramp.as_ptr()) != 0;
        let _ = DeleteDC(hdc);
        if !ok {
            return Err("Display driver blocked 1D gamma ramp (e.g. HDR/ACM active)".into());
        }
        guard.shadow_boost = next_shadow.into();
        guard.eye_care = next_eye.into();
    }
    Ok(())
}

pub fn set_shadow_boost(level: &str) -> Result<(), String> {
    let canonical = match level.trim().to_ascii_lowercase().as_str() {
        "soft" => "soft",
        "strong" => "strong",
        _ => "off",
    };
    let mut guard = gamma_state()
        .lock()
        .map_err(|_| "Display gamma lock poisoned".to_string())?;
    let eye = guard.eye_care.clone();
    apply_gamma_locked(&mut guard, canonical, &eye)
}

pub fn set_eye_care(mode: &str) -> Result<(), String> {
    let canonical = normalize_eye_care(mode);
    registry::write_hkcu_string(H_SUPER_KEY, "Display.EyeCare", Some(canonical))?;
    let mut guard = gamma_state()
        .lock()
        .map_err(|_| "Display gamma lock poisoned".to_string())?;
    let shadow = guard.shadow_boost.clone();
    apply_gamma_locked(&mut guard, &shadow, canonical)
}

pub fn reapply_gamma() {
    if let Ok(mut guard) = gamma_state().lock() {
        let s = guard.shadow_boost.clone();
        let e = guard.eye_care.clone();
        if s != "off" || e != "off" {
            let _ = apply_gamma_locked(&mut guard, &s, &e);
        }
    }
}

// ---- Per-User WCS .icc / .icm Color Profile Association ----

/// Installs and associates an `.icc`/`.icm` profile for the current user on the built-in display
/// via `mscms.dll` (works without Intel `ControlLib.dll` and on AMD/NVIDIA displays).
pub fn apply_custom_icc_profile(path: &str) -> Result<String, String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let p = std::path::Path::new(path);
    if !p.is_file() {
        return Err("Selected ICC/ICM file does not exist".into());
    }
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| "Invalid ICC/ICM file name".to_string())?;
    let dev_name = win32::get_built_in_display_info()
        .map(|i| i.gdi_name)
        .unwrap_or_else(|| r"\\.\DISPLAY1".into());

    type InstallFn = unsafe extern "system" fn(*const u16, *const u16) -> i32;
    type UsePerUserFn = unsafe extern "system" fn(*const u16, u32, i32) -> i32;
    type AssocFn = unsafe extern "system" fn(u32, *const u16, *const u16) -> i32;
    type SetDefFn = unsafe extern "system" fn(u32, *const u16, i32, i32, u32, *const u16) -> i32;

    const WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER: u32 = 1;
    const CLASS_MONITOR: u32 = 0x6D6E_7472; // 'mntr'
    const CPT_ICC: i32 = 0;
    const CPST_PERCEPTUAL: i32 = 0;

    unsafe {
        let dll_w: Vec<u16> = "mscms.dll"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hmod = LoadLibraryW(PCWSTR(dll_w.as_ptr()))
            .map_err(|e| format!("Failed to load mscms.dll: {e}"))?;
        let install: InstallFn = std::mem::transmute(
            GetProcAddress(hmod, windows::core::s!("InstallColorProfileW"))
                .ok_or_else(|| "InstallColorProfileW missing".to_string())?,
        );
        let use_per_user: Option<UsePerUserFn> =
            GetProcAddress(hmod, windows::core::s!("WcsSetUsePerUserProfiles"))
                .map(|p| std::mem::transmute(p));
        let assoc: AssocFn = std::mem::transmute(
            GetProcAddress(
                hmod,
                windows::core::s!("WcsAssociateColorProfileWithDevice"),
            )
            .ok_or_else(|| "WcsAssociateColorProfileWithDevice missing".to_string())?,
        );
        let set_def: Option<SetDefFn> =
            GetProcAddress(hmod, windows::core::s!("WcsSetDefaultColorProfile"))
                .map(|p| std::mem::transmute(p));

        let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let name_w: Vec<u16> = file_name.encode_utf16().chain(std::iter::once(0)).collect();
        let dev_w: Vec<u16> = dev_name.encode_utf16().chain(std::iter::once(0)).collect();

        let _ = install(std::ptr::null(), path_w.as_ptr());
        if let Some(f) = use_per_user {
            let _ = f(dev_w.as_ptr(), CLASS_MONITOR, 1);
        }
        if assoc(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            name_w.as_ptr(),
            dev_w.as_ptr(),
        ) == 0
        {
            return Err("Could not associate color profile with built-in display".into());
        }
        if let Some(f) = set_def {
            let _ = f(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                dev_w.as_ptr(),
                CPT_ICC,
                CPST_PERCEPTUAL,
                0,
                name_w.as_ptr(),
            );
        }
    }

    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Display.CustomIccName", Some(&file_name));
    Ok(file_name)
}

/// Disassociates the custom Per-User `.icc`/`.icm` profile from the built-in display.
pub fn reset_custom_icc_profile() -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let Some(file_name) = registry::read_hkcu_string(H_SUPER_KEY, "Display.CustomIccName") else {
        return Ok(());
    };
    let dev_name = win32::get_built_in_display_info()
        .map(|i| i.gdi_name)
        .unwrap_or_else(|| r"\\.\DISPLAY1".into());

    type DisassocFn = unsafe extern "system" fn(u32, *const u16, *const u16) -> i32;
    const WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER: u32 = 1;

    unsafe {
        let dll_w: Vec<u16> = "mscms.dll"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        if let Ok(hmod) = LoadLibraryW(PCWSTR(dll_w.as_ptr())) {
            if let Some(p) = GetProcAddress(
                hmod,
                windows::core::s!("WcsDisassociateColorProfileFromDevice"),
            ) {
                let disassoc: DisassocFn = std::mem::transmute(p);
                let name_w: Vec<u16> = file_name.encode_utf16().chain(std::iter::once(0)).collect();
                let dev_w: Vec<u16> = dev_name.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = disassoc(
                    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                    name_w.as_ptr(),
                    dev_w.as_ptr(),
                );
            }
        }
    }
    let _ = registry::write_hkcu_string(H_SUPER_KEY, "Display.CustomIccName", None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_refresh_rates_sorted_and_deduplicated() {
        let rates = [165, 60, 120, 60, 165];
        assert_eq!(next_refresh_rate(&rates, Some(60)), Some(120));
        assert_eq!(next_refresh_rate(&rates, Some(120)), Some(165));
        assert_eq!(next_refresh_rate(&rates, Some(165)), Some(60));
        // Unknown current falls back to lowest
        assert_eq!(next_refresh_rate(&rates, Some(90)), Some(60));
        // Single rate stays on itself
        assert_eq!(next_refresh_rate(&[60], Some(60)), Some(60));
        // Empty list returns None
        assert_eq!(next_refresh_rate(&[], Some(60)), None);
    }

    #[test]
    fn maps_color_modes_roundtrip() {
        for (name, code) in [
            ("Native", 0),
            ("sRGB", 1),
            ("DisplayP3", 2),
            ("AdobeRGB", 3),
        ] {
            assert_eq!(color_mode_to_dword(name), code);
            assert_eq!(dword_to_color_mode(Some(code)), name);
        }
        assert_eq!(color_mode_to_dword("p3"), 2);
        assert_eq!(dword_to_color_mode(None), "Native");
        assert_eq!(dword_to_color_mode(Some(99)), "Native");
    }

    #[test]
    fn builds_monotonic_shadow_boost_ramps_preserving_white() {
        let off = build_shadow_boost_ramp("off");
        let soft = build_shadow_boost_ramp("soft");
        let strong = build_shadow_boost_ramp("strong");
        assert_eq!(off.len(), 768);
        assert_eq!(soft.len(), 768);
        assert_eq!(strong.len(), 768);

        // Dark tones lifted progressively: strong > soft > off
        assert!(strong[32] > soft[32]);
        assert!(soft[32] > off[32]);
        // Monotonic and white point preserved at 65535
        for ramp in [&off, &soft, &strong] {
            for i in 1..256 {
                assert!(ramp[i] >= ramp[i - 1]);
            }
            assert_eq!(ramp[255], 65535);
            assert_eq!(ramp[511], 65535);
            assert_eq!(ramp[767], 65535);
        }
    }

    #[test]
    fn skips_auto_rate_in_fullscreen_only_when_enabled() {
        assert!(should_skip_auto_rate(true, true));
        assert!(!should_skip_auto_rate(true, false));
        assert!(!should_skip_auto_rate(false, true));
        assert!(!should_skip_auto_rate(false, false));
    }

    #[test]
    fn composes_eye_care_and_shadow_boost_without_overwriting() {
        let warm = build_display_gamma_ramp("off", "warm");
        let warm_and_strong = build_display_gamma_ramp("strong", "warm");
        assert_eq!(warm[255], 65535);
        assert_eq!(warm[511], 65535);
        assert!(warm[767] < 60000); // Blue channel reduced cleanly in warm mode
        assert!(warm_and_strong[32] > warm[32]); // Shadow lift preserved while keeping warm tint
        assert!(warm_and_strong[767] < 60000);
    }
}
