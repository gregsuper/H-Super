# Changelog

All notable changes to **H-Super** will be documented in this file.

## [1.0.4] - 2026-12-05

### Fixed
- **Instant display resolution & DPI change handling**:
  - Added `WM_DISPLAYCHANGE` (`0x007E`) and `WM_DPICHANGED` (`0x02E0`) handling in `reactor.rs` so display settings, refresh rates, tray state, and the main window update immediately when screen resolution, scaling, or monitor layout changes.
  - Added `monitor_dpi_scale` (`MonitorFromPoint` + `GetDpiForMonitor`) for OSD positioning, `centered_placement`, and the clipboard sidebar instead of relying on stale hidden-window or system-boot DPI values, and invalidated OSD blur/DC caches on display changes.
  - Added live repositioning (`reposition_if_open`) and `WM_DISPLAYCHANGE`/`WM_DPICHANGED` handling to the clipboard sidebar so an open panel immediately adapts to the new work area and DPI.

## [1.0.3] - 2026-12-04

### Fixed
- **Hotkey & OSD responsiveness under high CPU load**:
  - Switched Task Scheduler autostart priority from `<Priority>7</Priority>` (`Below Normal`) to `<Priority>5</Priority>` (`Normal`) and enforced `NORMAL_PRIORITY_CLASS` at startup so existing installations also upgrade immediately.
  - Kept process-wide `EcoQoS` and tray working-set trimming (~0.2 MB RAM) while opting latency-critical threads (UI/OSD message loop, `OemWMIEvent` listener, and `OemWMIfun` worker) out of `EcoQoS` (`ThreadPowerThrottling` `StateMask = 0`, `THREAD_PRIORITY_ABOVE_NORMAL` for WMI threads) so hotkeys and OSD no longer stall when CPU usage is 80–90%.
  - Made `F7` mic mute OSD non-blocking: the OSD popup now posts immediately after toggling CoreAudio mute while the BIOS LED update (`0x04, 0x0B`) runs asynchronously.

## [1.0.2] - 2026-12-04

### Added
- **Touchpad left-edge brightness gesture (`0x03`)**: Sliding along the left edge of supported Goodix touchpads now steps display brightness via native HONOR ACPI-WMI (`06 35 <0|1>`, triggering Windows' built-in brightness OSD) with a WMI brightness fallback (±3%).
- **Driver backup restore**: Added **Restore drivers** on the Drivers page to install backed-up `.inf` driver packages from a folder via `pnputil /add-driver *.inf /subdirs /install` (handling reboot-required exit code `3010`).
- **Authenticode verification for downloaded drivers**: Downloaded `.exe`, `.msi`, and `.cab` driver installers are now verified with `wintrust.dll!WinVerifyTrust` before launch.

### Fixed
- **Goodix HID sleep/disconnect recovery**: Touchpad event reader threads now automatically re-open the HID device handle after sleep or driver restarts instead of exiting permanently.
- **Short driver token matching**: Short keywords (`<= 4` characters, e.g. `NPU`) are now matched as whole words so they do not false-match inside unrelated device names.

## [1.0.1] - 2026-12-03

Initial public release of the pure-Rust **H-Super** (`HSuper.exe`).

### Added
- **Pure Rust rewrite** built directly on `windows-rs`, `windows-reactor` (WinUI 3 / Mica / Acrylic), and Direct2D — zero .NET / Electron runtime overhead.
- **Battery & Power**: EC charge limit presets (Home / Office / Travel), one-time full charge, live battery wattage/wear/ETA, Performance & Hunter modes (auto-hidden on unsupported models), and charger wattage detection.
- **Graphics & Cooling**: GPU MUX switcher, NVML live GPU power & clock readout, NVAPI DRS & P-State controls, custom CPU/GPU fan curves, Full-speed fan toggle, and Fan dust cleaning.
- **Display, Keyboard & Input**: Refresh rate switcher + AC/battery auto-rate, Intel color profiles, keyboard backlight levels/timeout/schedule (with legacy `\GLIV`/`\SLIV` fallback and auto-probe for EC-only models), touchpad toggle (BIOS + HID PnP fallback), touchpad vibration & edge gestures, Fn-lock, and F10/F11/F12 hotkey actions.
- **Native Direct2D OSD**: Blurred overlays for hotkeys, power modes (including switch-failed icon), camera, Wi-Fi, Win-key lock, and USB-C PD/video/charger warnings.
- **System & Maintenance**: Native `GetIfTable2` Wi-Fi toggle, Keep Awake, native clipboard history sidebar, HONOR/HUAWEI driver update checker & driver backup, settings export/import, one-click diagnostics copy, built-in installer/uninstaller (cleanly disabling OEM PC Manager/OSD services), weekly GitHub release update check, and `--self-test`.
- **Efficiency**: Persistent OEM WMI worker session, adaptive 3s/10s sensor polling backoff, Windows 11 EcoQoS Efficiency Mode, and automatic working set trim in tray (~0.2 MB working set).
- **Localization**: Full English, Russian, and Simplified Chinese support verified by automated tests.
