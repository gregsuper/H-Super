use super::to_wide;
use std::ptr::null_mut;
use crate::native::registry;
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{HWND, LUID};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_UPDATEREGISTRY, DEVMODEW,
    DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS,
};
pub fn is_system_dark_mode() -> bool {
    registry::read_hkcu_dword(
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "AppsUseLightTheme",
    )
    .map(|v| v == 0)
    .unwrap_or(false)
}

/// Applies Windows 11 DWM Acrylic / Mica backdrop & dark title/border attribute on an HWND.
pub fn apply_dwm_backdrop(hwnd_val: isize, dark: bool, backdrop: &str) {
    let hwnd = HWND(hwnd_val as *mut _);
    let dark_val: i32 = if dark { 1 } else { 0 };
    // DWMSBT_NONE = 1, DWMSBT_MAINWINDOW (Mica) = 2, DWMSBT_TRANSIENTWINDOW (Acrylic) = 3, DWMSBT_TABBEDWINDOW = 4
    let sb_val: i32 = match backdrop {
        "mica" => 2,
        "tabbed" => 4,
        "none" => 1,
        _ => 3,
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &sb_val as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

pub struct BuiltInDisplay {
    pub gdi_name: String,
    pub adapter_luid: LUID,
    pub target_id: u32,
}

pub fn find_builtin_display() -> Option<BuiltInDisplay> {
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) }.0 != 0 {
        return None;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    if unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    }
    .0 != 0
    {
        return None;
    }
    let active_paths: Vec<_> = paths.into_iter().take(path_count as usize).collect();
    let mut fallback: Option<BuiltInDisplay> = None;
    let resolve_source = |path: &DISPLAYCONFIG_PATH_INFO| -> Option<BuiltInDisplay> {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } == 0 {
            let gdi = String::from_utf16_lossy(
                source.viewGdiDeviceName.split(|&c| c == 0).next().unwrap_or(&[]),
            );
            Some(BuiltInDisplay {
                gdi_name: gdi,
                adapter_luid: path.targetInfo.adapterId,
                target_id: path.targetInfo.id,
            })
        } else {
            None
        }
    };
    for path in &active_paths {
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } != 0 {
            continue;
        }
        // 6 = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
        let is_internal = target.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            || target.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            || target.outputTechnology.0 == 6;
        if is_internal {
            if let Some(d) = resolve_source(path) {
                return Some(d);
            }
        } else if fallback.is_none() && active_paths.len() == 1 {
            // In Discrete GPU (MUX) mode, some NVIDIA drivers report the sole built-in eDP panel
            // as external DisplayPort — fall back safely when only 1 display is active.
            fallback = resolve_source(path);
        }
    }
    fallback
}

pub fn display_rates() -> (Option<u32>, Vec<u32>) {
    let Some(panel) = find_builtin_display() else {
        return (None, Vec::new());
    };
    let wgdi = to_wide(&panel.gdi_name);
    let mut cur_mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let current = if unsafe { EnumDisplaySettingsW(PCWSTR(wgdi.as_ptr()), ENUM_CURRENT_SETTINGS, &mut cur_mode) }.as_bool() {
        Some(cur_mode.dmDisplayFrequency)
    } else {
        None
    };

    let mut available = Vec::new();
    let mut idx = 0u32;
    let cur_w = cur_mode.dmPelsWidth;
    let cur_h = cur_mode.dmPelsHeight;
    loop {
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !unsafe { EnumDisplaySettingsW(PCWSTR(wgdi.as_ptr()), windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_MODE(idx), &mut mode) }.as_bool() {
            break;
        }
        let same_res = cur_w == 0 || cur_h == 0 || (mode.dmPelsWidth == cur_w && mode.dmPelsHeight == cur_h);
        if same_res && mode.dmDisplayFrequency >= 40 && !available.contains(&mode.dmDisplayFrequency) {
            available.push(mode.dmDisplayFrequency);
        }
        idx += 1;
    }
    if available.is_empty() {
        if let Some(c) = current {
            available.push(c);
        }
    }
    available.sort_unstable_by(|a, b| b.cmp(a));
    (current, available)
}

pub fn set_display_refresh_rate(hz: u32) -> Result<(), String> {
    let panel = find_builtin_display().ok_or_else(|| "Built-in display not found".to_string())?;
    let wgdi = to_wide(&panel.gdi_name);
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    if !unsafe { EnumDisplaySettingsW(PCWSTR(wgdi.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool() {
        return Err("Failed to query current display settings".into());
    }
    if mode.dmDisplayFrequency == hz {
        return Ok(());
    }
    mode.dmDisplayFrequency = hz;
    mode.dmFields = DM_DISPLAYFREQUENCY;
    let res = unsafe {
        ChangeDisplaySettingsExW(
            PCWSTR(wgdi.as_ptr()),
            Some(&mode),
            HWND::default(),
            CDS_UPDATEREGISTRY,
            None,
        )
    };
    if res.0 != 0 {
        return Err(format!("ChangeDisplaySettingsExW refused rate {hz} Hz (code {})", res.0));
    }
    Ok(())
}

pub fn is_hdr_active() -> bool {
    let Some(panel) = find_builtin_display() else {
        return false;
    };
    #[repr(C)]
    struct AdvancedColorInfo {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        flags: u32,
        color_encoding: u32,
        bits_per_color_channel: u32,
    }
    let mut info = AdvancedColorInfo {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: std::mem::size_of::<AdvancedColorInfo>() as u32,
            adapterId: panel.adapter_luid,
            id: panel.target_id,
        },
        flags: 0,
        color_encoding: 0,
        bits_per_color_channel: 0,
    };
    unsafe { DisplayConfigGetDeviceInfo(&mut info.header) == 0 && (info.flags & 0b110) == 0b010 }
}


#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub gdi_name: String,
    pub current_hz: Option<u32>,
    pub highest_hz: u32,
    pub available_hz: Vec<u32>,
}

pub fn get_built_in_display_info() -> Option<DisplayInfo> {
    let panel = find_builtin_display()?;
    let (current_hz, available_hz) = display_rates();
    let highest_hz = available_hz.iter().copied().max().unwrap_or(0);
    Some(DisplayInfo {
        gdi_name: panel.gdi_name,
        current_hz,
        highest_hz,
        available_hz,
    })
}

pub fn set_built_in_refresh_rate(hz: u32) -> Result<(), String> {
    set_display_refresh_rate(hz)
}

pub fn apps_use_light_theme() -> bool {
    !is_system_dark_mode()
}

pub fn apply_dwm_window_theme(hwnd: isize, dark: bool, backdrop: &str) {
    apply_dwm_backdrop(hwnd, dark, backdrop);
}


pub fn tap_key(vk: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Sends a neutral unassigned key tap (`0xE8`) with custom `dwExtraInfo` to mask standalone Win release.
pub fn send_win_mask_key(extra_info: usize) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    dwExtraInfo: extra_info,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    dwFlags: KEYEVENTF_KEYUP,
                    dwExtraInfo: extra_info,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Replays a single hardware key tap (marked as injected by `SendInput`) preserving extended-key flag.
pub fn replay_key_tap(vk: u16, scan: u16, extended: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };
    let down_flags = if extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        Default::default()
    };
    let up_flags = if extended {
        KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_KEYUP
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: down_flags,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: up_flags,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn turn_monitor_off() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, HWND_BROADCAST, SC_MONITORPOWER, WM_SYSCOMMAND,
    };
    unsafe {
        let _ = SendMessageW(
            HWND_BROADCAST,
            WM_SYSCOMMAND,
            WPARAM(SC_MONITORPOWER as usize),
            LPARAM(2),
        );
    }
}

pub fn lock_workstation() {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        if let Ok(u32_mod) = GetModuleHandleW(windows::core::w!("user32.dll")) {
            if let Some(p) = GetProcAddress(u32_mod, windows::core::s!("LockWorkStation")) {
                type LockFn = unsafe extern "system" fn() -> i32;
                let func: LockFn = std::mem::transmute(p);
                let _ = func();
            }
        }
    }
}

/// Toggles `WS_EX_TOPMOST` on the active foreground window; returns `Some(true)` if now pinned.
pub fn toggle_foreground_topmost() -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_NOTOPMOST,
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_TOPMOST,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let is_topmost = (ex_style & WS_EX_TOPMOST.0) != 0;
        let target_z = if is_topmost {
            HWND_NOTOPMOST
        } else {
            HWND_TOPMOST
        };
        if SetWindowPos(
            hwnd,
            target_z,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .is_ok()
        {
            Some(!is_topmost)
        } else {
            None
        }
    }
}

/// Minimizes (`minimize = true`) or closes the active top-level application window on touchpad corner press.
pub fn handle_active_window_corner(minimize: bool) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible, PostMessageW,
        GWL_EXSTYLE, GWL_STYLE, GW_OWNER, SC_MINIMIZE, WM_CLOSE, WM_SYSCOMMAND, WS_CHILD,
        WS_EX_TOOLWINDOW, WS_MINIMIZEBOX,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        if GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.0.is_null()) {
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (style & WS_CHILD.0) != 0 || (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return;
        }
        if minimize {
            if (style & WS_MINIMIZEBOX.0) != 0 {
                let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
            }
        } else {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn with_default_mic_volume<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce(&windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume) -> Result<T, String>,
{
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let should_uninit = hr.is_ok();

    let res = (|| -> Result<T, String> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }
            .map_err(|e| format!("No default capture device: {e}"))?;
        let vol: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| format!("IAudioEndpointVolume activate failed: {e}"))?;
        f(&vol)
    })();

    if should_uninit {
        unsafe { CoUninitialize() };
    }
    res
}

pub fn is_default_mic_muted() -> Option<bool> {
    with_default_mic_volume(|vol| {
        let muted = unsafe { vol.GetMute() }
            .map_err(|e| format!("GetMute failed: {e}"))?
            .as_bool();
        Ok(muted)
    })
    .ok()
}

pub fn set_default_mic_muted(muted: bool) -> Result<bool, String> {
    with_default_mic_volume(|vol| {
        unsafe { vol.SetMute(muted, null_mut()) }
            .map_err(|e| format!("SetMute failed: {e}"))?;
        Ok(muted)
    })
}

pub fn toggle_default_mic_mute() -> Result<bool, String> {
    with_default_mic_volume(|vol| {
        let current = unsafe { vol.GetMute() }
            .map_err(|e| format!("GetMute failed: {e}"))?
            .as_bool();
        let next = !current;
        unsafe { vol.SetMute(next, null_mut()) }
            .map_err(|e| format!("SetMute failed: {e}"))?;
        Ok(next)
    })
}

/// Returns true when a fullscreen D3D game or presentation mode is currently active
/// (`QUNS_RUNNING_D3D_FULL_SCREEN = 3` or `QUNS_PRESENTATION_MODE = 4`).
pub fn is_fullscreen_app_active() -> bool {
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    unsafe {
        match SHQueryUserNotificationState() {
            Ok(state) => {
                state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE
            }
            Err(_) => false,
        }
    }
}

