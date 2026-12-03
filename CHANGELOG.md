# Changelog

All notable changes to **H-Super** will be documented in this file.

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
