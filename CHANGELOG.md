# Changelog

All notable changes to **H-Super** will be documented in this file.

## [Unreleased]

## [1.2.2] - 2026-12-25

### Installation and recovery
- Updates verify the staged executable before replacing the installed file. A copy or replacement failure leaves the installed executable intact.
- The uninstall wizard waits for the tray to restore application profiles. Uninstall also restores saved Turbo settings and brightness, keeps driver backups and logs, and reports incomplete OEM recovery.
- Updates remember the selected PC Manager compatibility mode. Setup reports errors in autostart, OEM changes and scheduled cleanup.
- Import checks setting types before writing and preserves a one-time full charge. Keyboard backlight changes retry after a transient failure.
- Driver checks flag malformed catalog rows and distinguish device models with matching versions. GPU switching through UAC now reports the actual restart requirement.
- H-Super compares the complete installed version for identified HONOR components, including NVIDIA graphics, Intel WLAN and the HonorCamera extension. The Drivers page separates confirmed updates, packages requiring manual verification and installed versions that match or exceed the catalog.

### Changed
- **Setup, OEM snapshots & settings backup predictability**:
  - Deferred initial startup defaults and Win32 bridge initialization until after the Setup/Update wizard confirms, preserving existing `Start with Windows` and compatibility mode choices during updates while keeping **Disable PC Manager and OEM OSD services** enabled by default on fresh installs.
  - Snapshots of disabled OEM services (including original running state, skipping services whose `Start` value cannot be read rather than guessing `Auto`), scheduled tasks (`Setup.DisabledOemTasks`), and `Run` registry entries (`Setup.DisabledOemRun`, preserving `String` vs `ExpandString` types) are captured (with exit-code verification), persisted, and verified *before* modifying the system, merged non-destructively across updates and reinstalls (always prioritizing earliest un-restored `HSuperRollback` entries) without clearing service recovery rules, and restored automatically on uninstall (retaining any un-restored entries in a separate `HKCU\Software\HSuperRollback` key before deleting app settings, and never auto-starting previously stopped Manual services).
  - Switched settings backup/restore (`backup.rs`) to an explicit allow-list of portable user preferences (never exporting hardware probes, setup snapshots, or transient automation states) with out-of-range/per-key error reporting on import, and fixed `export_hkcu_json` `ERROR_MORE_DATA` handling for registry strings larger than 4 KB.
- **Documentation accuracy**:
  - Clarified **Windows 11 (x64)** + **Windows App Runtime 2.x** (`>= 2.6.4`) runtime requirements, HONOR vs HUAWEI verification scope and Drivers behavior, `0x04 0x0E/0x0F` / `0x02 0x19` / `0x03 0x17` ACPI-WMI references, `~3.3 MB` binary size, and OEM restore details across `README.md`, `docs/GUIDE.md`, `docs/ARCHITECTURE.md`, and `docs/HARDWARE.md`.

### Fixed
- **Reversible App Auto-Profiles & Alt+Tab stability**:
  - App profiles wait two seconds before restoring settings on focus loss. Profile changes and restores run in sequence so a late restore cannot overwrite the next profile. Only failed fields retry on refocus. When switching between profiles, H-Super restores the settings the new profile no longer controls and keeps the original values until restoration succeeds.
  - Profile refresh rates are temporary. A manual selection takes precedence for the current app, and the app's rate takes precedence over automatic AC/battery switching. Failed restores retry on the next maintenance tick.
- **Separate AC/DC CPU Turbo & conflict-free App Profiles / Battery Auto-Saver**:
  - `set_turbo_mode` now applies only to the currently active power source (AC or DC) instead of overwriting both, and `read_turbo_raw()` requires all four AC/DC `PERFBOOSTMODE`/`PROCFREQMAX` values instead of substituting `0` on read errors.
  - App profiles and Battery Auto-Saver share separate AC and battery Turbo settings for each Windows power scheme. All four values are read against the same GUID. H-Super preserves unreadable snapshots, rolls back partial writes and retries on the same scheme or after a switch. Migration from 1.2.1 preserves existing nonzero frequency limits.
  - Auto-Saver applies immediately when enabled on battery. It preserves manual brightness changes, retries failed restores and never raises a low brightness level when dimming.
- **Keyboard backlight schedule & sleep resume**:
  - Manual backlight changes (UI, `Fn+Space`, and legacy fallback paths) now explicitly pause the active schedule slot (including overnight windows crossing midnight) until the next schedule boundary, while automatic changes (schedule ticks, screen lock `Win+L`, low battery, and sleep resume) never pause the schedule.
  - Backlight schedule ticks stay suppressed while `Win+L` lock or low-battery shutdown is active, overlapping restrictions share a single pre-suppression baseline (`Light.BeforeSuppression`), disabling either option while active lifts suppression immediately, startup queries the real Windows session lock state via `WTSQuerySessionInformationW(WTSSessionInfoEx)` and clears stale `Light.LockActive` flags only when the session is confirmed unlocked (failing closed for `Locked`/`Unknown` without disturbing low-battery suppression), and lifting the last restriction recomputes the active schedule slot (respecting manual pause).
  - Waking from sleep also reconciles `"Charge to 100% once"` / `Charge.Chosen`.
  - Fixed a tray menu bug where toggling **Native white** read `"Color.NativeWhite"` instead of `"Display.NativeWhite"`.
- **Unified `"Charge to 100% once"` state machine**:
  - Consolidated startup, sleep resume, AC/DC unplug, and 100%-reached handling into one state machine so `"Charge to 100% once"` reliably restores the chosen preset without getting stuck or resetting early.
- **GPU MUX safety, fail-closed display verification & NVML recovery**:
  - Serialized MUX transitions under `MUX_LOCK` and added fail-closed active NVIDIA display detection (`VEN_10DE` across all active `QueryDisplayConfig` paths; if display or adapter verification fails, unplugging is blocked instead of proceeding blindly).
  - Distinguished `Some(0)`, `Some(1)`, and unknown (`None`) BIOS/runtime GPU states instead of assuming Hybrid or active dGPU (including rejecting `(None, Unknown)` in `is_dgpu_confirmed_active()`), and unified runtime GPU switch handling across manual modes (`Hybrid` / `Integrated` / `Smart`) and automatic AC/DC switching so immediate command refusals, timeouts, and missing replies always invalidate cache, re-check runtime state, resume NVML when the dGPU remains active, and avoid saving unconfirmed `Gpu.Mode` values.
- **Driver catalog partial failures, strict status & component matching**:
  - Validated `catalogList` / `detailList` payloads, tracked `checked_categories` and `failed_categories`, and marked stale cached results after failed retries so **"Everything is up to date"** only appears after a verified complete check (otherwise showing **"Update check incomplete"** and warning banners).
  - Separated Wi-Fi/WLAN (excluding Bluetooth class/devices), Ethernet/LAN, Audio, Bluetooth/BT, Graphics (Intel/NVIDIA/AMD), and vendor checks so unrelated devices never hide updates.
- **Metrics dGPU sleep visualization & CSV battery sign**:
  - Excluded sleeping (`D3cold`) dGPU temperature samples from `Min / Avg / Max` session statistics while keeping activity metrics at `0`, added a **Sleeping** header status, subtle muted dashed `D3cold` sleep zones on the dGPU temperature chart, `Sleeping` hover tooltips, and aligned line/hover gap handling (never bridging across sleep intervals or wide sensor gaps), and preserved charge/discharge sign (`battery_watts_signed`) in CSV exports.
- Expanded the automated test suite from 140 to **194** tests. Coverage includes Turbo snapshots, power scheme changes, delayed profile restores, manual refresh choices, brightness recovery after WMI errors, registry and backup handling, failed updates, uninstall recovery, driver matching, GPU switching, keyboard lighting, metrics and translation parity.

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
