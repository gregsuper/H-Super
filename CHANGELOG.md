# Changelog

All notable changes to **H-Super** will be documented in this file.

## [1.2.1] - 2026-12-25

### Fixed
- Fixed an `nvml.dll` `0xc0000005` access violation during dGPU PCIe/power transitions and sleep resume by polling NVML strictly in `D0` (`Active`), pairing `nvmlInit_v2`/`nvmlShutdown` cleanly across `D3cold` cycles, consolidating all four telemetry reads under one lock without duplicate error retries, and pausing NVML across suspend/resume and display changes.
- Built-in updates require a matching SHA-256 entry for HSuper.exe from the same release. Missing, malformed, duplicate or mismatched checksums block installation.
- Power controls now use separate Hunter Camp ranges for RTX 5060/5070 Laptop and RTX 5070 Ti Laptop, require Custom Mode (`02 19`) BIOS support (displaying a clear unsupported-by-BIOS message when firmware lacks `03 17`), and reject unsupported devices and out-of-range values before writing to the BIOS.
- Eliminated UI freezes on GPU overclocking `+`/`-` buttons by serializing NVAPI access under one lock/session with 250 ms debounce and request coalescing, fixed `is_nvapi_supported()` permanently caching `false` if the dGPU was sleeping (`D3cold`) or switching at startup, stabilized active dGPU detection for overclock/power cards, pinned `InfoBar` error/status banners above the scroll area so lower-card errors remain visible, and added explicit charger-required messaging and warning logs when BIOS rejects power limits on battery.

## [1.2.0] - 2026-12-22

### Added
- **On-demand Metrics page**:
  - Live pre-rasterized RGBA PNG charts (zero-flicker double-buffered display) with `<1 ms` hover tooltips across CPU (temperature, load, clock), Fan 1 & Fan 2 RPM, Battery (level, power, temperature), Charger wattage, Memory, and dGPU (temperature, load, power, clock).
  - Explicit **Start / Stop** recording (`0%` background overhead when stopped), selectable `1s / 3s / 5s / 10s / 30s` intervals, compact grid vs wide card layout toggle, optional CSV batch logging (`Off / 1m / 5m / 30m / 1h`), **HWiNFO64** Custom Sensor registry export, and **Clear logs** cleanup.
  - Continuous `0` handling for all 4 dGPU sensors during `D3cold` sleep while keeping GPU tiles hidden until dGPU becomes active at least once.
- **Sound & Audio controls**:
  - Quick **Audio output** switcher and cycle action across active Windows playback devices (Speakers, Headphones, Bluetooth) with OSD indicator.
  - **Realtek APO microphone pickup scenes** (*Single person / Group / Surroundings*) alongside **Spatial vs Stereo** speaker modes.
- **Display additions**:
  - **Eye Care presets** (*Off / Cool / Standard / Warm*).
  - **External monitor brightness (DDC/CI)** sliders via `dxva2.dll` directly on the Display page.
  - **Skip auto refresh rate in fullscreen apps and games** toggle so active games/videos are not interrupted.
- **Win-key Lock & Custom Keybinds (`Keys & Fn`)**:
  - Software **Win-key lock** (*Normal / Block standalone Win / Block all Win + combos*) with optional `Ctrl+Win` shortcut toggle and OSD feedback.
  - Up to **10 custom global keybinds** supporting 1–3 key chords (`WH_KEYBOARD_LL`), including media controls, volume/brightness, audio output switching, and a 1-click **Numpad media pack** (hidden automatically on laptops without a hardware Numpad).
  - Collapsible extra hotkey actions drawer for `F10`/`F11`/`F12` so primary bindings stay clean.
- **Driver Downloader UI, Nested Extraction & Confirmation**:
  - Live `ProgressRing` / `ProgressBar` download progress (MB & `%`), automatic `.zip` extraction (including nested archives up to 2 levels with `canonicalize` Zip-Slip checks), installer priority detection (`.exe`/`.msi` vs `.inf` count), Authenticode verification, BIOS charger warning, and explicit **Install / Open folder / Cancel** confirmation card (using built-in `pnputil` elevation for `.inf` bundles), plus `YYYYMMDD` firmware date matching (`DriverDate`) and local confirmed package tracking (`Drivers.InstalledPackages`) so firmware updaters do not repeat after reboot.
- **UI & Architecture**:
  - Clickable **H-Super** sidebar header linking directly to the GitHub repository.
  - Modularized `src/native/win32/`, `src/ui/main_window/`, and shared `src/ui/widgets.rs` helpers; unit test suite expanded to 134 tests.

## [1.1.2] - 2026-12-20

### Changed
- **Tray Menu Constructor UI**: replaced the 3 placement buttons per row with a clean `ComboBox` selector (*Main menu / More menu / Hide from menu*).

### Fixed
- **Start with Windows tray submenu placement**: fixed `Start with Windows` (`startup`) not appearing inside the *More settings* submenu when assigned to *More menu* in the Tray Menu Constructor.
- **Autostart on battery & multi-user Task Scheduler XML**:
  - Removed the invalid `<LogonType>InteractiveToken</LogonType>` tag alongside `<GroupId>S-1-5-32-545</GroupId>` in the Task Scheduler XML (`v1.1.1` failed XML validation and fell back to `schtasks /SC ONLOGON`, which blocked startup on battery and killed the app when unplugging AC).
  - Added warning logging if `schtasks /Create /XML` fails and automatic self-repair (`repair_task_if_needed`) when launching elevated so broken `v1.1.1` tasks heal automatically.

## [1.1.1] - 2026-12-11

### Fixed
- **Multi-user Windows autostart & Fast User Switching**:
  - Added `<GroupId>S-1-5-32-545</GroupId>` (`BUILTIN\Users`) to the Task Scheduler logon task (`\HSuper`) so `HSuper.exe --tray` launches in **every** user's session at sign-in instead of staying bound to the user who last installed or toggled autostart.
  - Stopped prompting UAC automatically during `--tray` startup for non-admin user accounts so standard users land cleanly in the tray without a password prompt on every logon.
  - Added active console session filtering (`ProcessIdToSessionId` + `WTSGetActiveConsoleSessionId`) for `OemWMIEvent` hotkeys, power/resume handlers, and schedule/battery timers so background switched-away user sessions do not interfere with the active user.

## [1.1.0] - 2026-12-07

### Added
- **Passive dGPU sleep detection without waking NVIDIA RTX**: reads `DEVPKEY_Device_PowerData` (`CM_POWER_DATA`) via SetupAPI/CfgMgr32 before touching `nvml.dll`, showing *Sleeping* in the UI instead of waking an idle discrete GPU.
- **New BIOS hardware controls**:
  - **Power on when opening lid** (`GPLO`/`SPLO` `0x06 0x1E`/`0x06 0x1D`, auto-hidden when unsupported).
  - **Charge Turbo** (`0x06 0x34`/`0x06 0x33`, auto-hidden when unsupported).
  - **BIOS Power Unlock** (`0x04 0x0F`).
- **CPU, iGPU & Battery autonomy tuning (`powrprof.dll`)**:
  - **CPU Turbo Boost** modes: *Full*, *Gaming (≤ 3.6 GHz)*, *Efficient*, and *Off*.
  - **Integrated GPU (iGPU) power mode**: *Max battery*, *Balanced*, and *Max performance* (Intel & AMD).
  - **Sleep protection (`S0 → S4` hibernate on battery)** (*Off / 30 min / 1 h / 2 h*) and **Windows Battery Saver threshold** (*Off / 20% / 30% / Always*).
  - **Extended Battery Auto-Saver**: automatically disables CPU Turbo Boost and/or dims screen brightness (`-15% / -20% / -30%` via native WMI) on battery and restores previous settings on AC.
- **Display & Screen tools**:
  - **Windows Dynamic Refresh Rate (DRR)** (`DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE`) and **Adaptive brightness (ALS)** toggles.
  - **Shooter Shadow Boost** (*Off / Soft / Strong* monotonic 1D GDI gamma ramp with automatic baseline restoration).
  - **Per-User WCS `.icc` / `.icm` color profiles** via `mscms.dll` (works on Intel, AMD, and NVIDIA without `ControlLib.dll`).
  - **Black curtain** (0% brightness fullscreen blackout without sleep, exit on any key/click) and **External display only** mode (also bindable to `Fn+F10–F12`).
- **Smart Keyboard Backlight**: auto-off on screen lock (`Win+L` via `WM_WTSSESSION_CHANGE`) and low battery (`≤ 20%`), with automatic restore.
- **App Auto-Profiles (`.exe`)**: zero-polling `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` rules to automatically switch power mode, Gaming Turbo, and refresh rate per game/app and restore on exit.
- **Fan Noise Diagnostics**: one-click check for awake dGPU on battery, high `PROCTHROTTLEMIN`, disabled `PCIe ASPM`, background CPU load/temps, and Charge Turbo, with 1-click fixes.
- **PC Manager Compatibility mode & Installer option**:
  - Added *Full control / Auto (coexist with PC Manager) / Always yield Fn/OSD* mode so users can keep Honor Connect / Huawei Share without duplicate hotkeys/OSD.
  - Added *"Disable PC Manager and OEM OSD services"* toggle in the Setup/Update wizard and optional 3rd CLI arg `--install <start>,<rec>,<disable_oem>`.
- **3-way Tray Menu Constructor with child submenu**: place each tray module in *Main*, *More* (collapsible submenu), or *Hidden*, plus quick tray controls for CPU Turbo Boost, Shadow boost, Black curtain, and External display only.
- **Service tools & 1-click SHA-256 updater**:
  - Added *Disable all background activity*, *Reset graphics driver (`Win+Ctrl+Shift+B`)*, and *Reboot to UEFI firmware* in *Settings -> Service tools*.
  - Added 1-click *Install update* with built-in FIPS 180-4 SHA-256 verification against `SHA256SUMS.txt`.

### Fixed
- **GitHub API `HTTP 403` rate-limit bypass**: update checks and 1-click downloads now automatically fall back to `https://github.com/gregsuper/H-Super/releases/latest` when `api.github.com` returns `HTTP 403`.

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
