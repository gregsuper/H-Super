# Architecture

**H-Super** is a single-binary, pure-Rust Windows application (`edition = 2021`) built directly on `windows-rs` (0.58) and `windows-reactor` (0.101).

## Goals

- **Zero runtime bloat**: No .NET runtime, no Electron, no WebView2, and no background Windows services. One ~3.3 MB `HSuper.exe` handles the UI, tray, OSD, metrics, installer, and elevated helper modes.
- **Near-zero idle footprint**: Event-driven WMI/power listeners, persistent COM/WMI worker session, adaptive sensor polling (3 s active -> 10 s idle), Windows 11 EcoQoS Efficiency Mode, and `EmptyWorkingSet` when hidden in the tray (~0.2 MB working set).
- **Multi-model resilience**: Probe hardware capabilities instead of hardcoding one laptop, fall back gracefully on older HONOR/HUAWEI platforms, and never crash if optional vendor DLLs (`nvapi64.dll`, `nvml.dll`, `ControlLib.dll`) or OEM WMI drivers are absent.

## Folders

```text
src/
├── main.rs            # Entry point, CLI dispatch, single-instance mutex, panic hook
├── reactor.rs         # HSuperApp lifecycle, Win32 message bridge, power resume, EcoQoS
├── state.rs           # AppSnapshot & registry-backed settings state
├── i18n.rs            # Embedded JSON localization (EN / RU / ZH) + parity tests
├── hardware/          # Low-level hardware & vendor abstraction
│   ├── bios.rs        # 6-byte OemWMIMethod command encoder/decoder
│   ├── sensors.rs     # CPU/GPU temps, fan RPM, charger watts, NVML telemetry
│   ├── vendor.rs      # HONOR vs HUAWEI model classification & metadata
│   └── privileged.rs  # Elevated `--set-*` helper command dispatcher
├── native/            # OS & driver FFI wrappers
│   ├── wmi.rs         # Persistent OemWmiSession worker + OemWMIEvent listener
│   ├── win32/         # Modular Win32 APIs (power, gpu, display_input, hid_dialogs, process)
│   ├── battery.rs     # IOCTL_BATTERY_* capacity, wear, cycle count, charge rate
│   ├── registry.rs    # HKCU\Software\HSuper & HKLM hardware registry helpers
│   └── hardening.rs   # DLL search-path hardening
├── features/          # Feature modules (charge_limit, performance_mode, power_tuning,
│                      # cooling, fan_diagnostics, gpu_mux, gpu_oc, display, external_display,
│                      # keyboard_light, fn_lock, hotkeys, custom_binds, win_key_lock,
│                      # touchpad, audio, devices, metrics, keep_awake, clipboard,
│                      # app_profiles, pc_manager_compat, schedule, drivers)
├── maintenance/       # installer, autostart, updater, backup, logger, self_test
└── ui/                # main_window/ (home, power_cooling, input_display, metrics, system_tools),
                       # setup_window, osd_window, clipboard_window, tray_menu, widgets.rs
assets/
├── icon.ico           # App & tray icon
├── osd/*.alpha        # Embedded 48x48 alpha masks for Direct2D OSD power icons
└── i18n/{ru,zh}.json  # Russian and Simplified Chinese translation tables
```

## One exe, several jobs

`HSuper.exe` switches behavior based on CLI arguments and whether it is running from `C:\Program Files\HSuper\HSuper.exe`:

| Invocation | Behavior |
| --- | --- |
| `HSuper.exe` (outside `Program Files\HSuper`) | Launches the **Setup wizard** (Install if not installed, Update if another copy is already installed). |
| `HSuper.exe --tray` (installed copy) | Starts silently in the system tray in EcoQoS Efficiency Mode (used by Task Scheduler at logon). |
| `HSuper.exe` (installed copy) | Opens the main window — or signals `Local\HSuperShow` to bring the already-running instance to the front. |
| `HSuper.exe --install <start>,<rec>[,<oem>]` | Runs elevated installation silently (e.g. `1,1,1` = start with Windows + recommended + disable OEM services). |
| `HSuper.exe --uninstall <keep>,<reset>` | Runs elevated uninstallation silently (e.g. `0,0` = remove settings, leave charge limit as-is). |
| `HSuper.exe --set-<feature> <value>` | Executes a single privileged hardware/registry action and exits. |
| `HSuper.exe --self-test` | Runs non-destructive runtime diagnostics (WMI, specs, battery, display, i18n, Direct2D, Wi-Fi, memory) and exits `0`/`1`. |

## Threads & persistent WMI session

- **UI / Reactor thread**: Runs the `windows-reactor` WinUI 3 event loop for the main window, setup window, and tray icon.
- **Scheduled work**: The application's device control worker checks a one-minute deadline between commands, even when the main window has never opened. It orders automatic actions with manual settings. On startup and after wake it checks session and battery suppression before resolving the current backlight schedule against the device. A manual change pauses the current slot; a temporary shutoff keeps the chosen brightness for restoration.
- **Tray menu**: Both menu styles use the last complete menu. A background reader combines overlapping refresh requests; it never holds the menu lock during device calls. Shared device settings run in order on a separate application worker, which signals completion even after the window closes. Keep Awake handles both commands and expiry on its own thread because Windows ties execution requests to the calling thread.
- **Main window**: Navigation and shortcut capture use local state. Page-specific workers read temperatures, fans, GPU telemetry and battery data independently. Each source has one outstanding read; completed readings are applied together without waiting for slower sources. Only the Display page requests external monitor brightness over DDC/CI. The shared BIOS transport still serializes firmware commands.
- **Hidden Win32 message bridge (`HSuperReactorBridge`)**: Receives `WM_POWERBROADCAST` (`PBT_APMPOWERSTATUSCHANGE`, `PBT_APMRESUMEAUTOMATIC`, `PBT_APMRESUMESUSPEND`), classic tray menu messages, and cross-thread refresh/OSD notifications.
- **Persistent `OemWmiSession` worker (`src/native/wmi.rs`)**: Holds an open COM/WMI `IWbemServices` connection, `OemWMIMethod` signature, and `BSTR` names on a dedicated MTA thread. All BIOS queries serialize over a channel, avoiding repeated `CoInitializeEx` + `ConnectServer` + `GetObject` overhead, with automatic reconnect on WMI error.
- **`OemWMIEvent` listener & input hooks**: Subscribes to `root\wmi` hardware hotkey/OSD events with 400 ms debounce; dedicated low-level keyboard hook thread (`WH_KEYBOARD_LL`) handles **Win-key lock** (`Ctrl+Win` chord) and user-defined 1–3 key **Custom keybinds** with injected-replay suppression.
- **On-demand Metrics sampler (`src/features/metrics.rs`)**: Runs only while the user starts recording (`1s–30s`), renders double-buffered RGBA PNG graphs off the UI controls for `<1 ms` hover, flushes optional CSV logs on schedule, and mirrors active sensors to `HKCU\Software\HWiNFO64\Sensors\Custom\H-Super`.
- **Single-instance / Quit waiters**: Background wait threads on `Local\HSuperShow` and `Local\HSuperQuit` so re-launching `HSuper.exe` focuses the window and updates shut down the old process cleanly.
- **Short-lived background workers**: Async streaming driver downloads & nested `.zip` unpacking, driver backups, battery report generation, and weekly GitHub release checks run off the UI thread and report back via `ctx.completion()`.

## Hardware access

- **BIOS / EC**: `root\wmi` `OemWMIMethod.OemWMIfun` (64-byte buffer) and `OemWMIEvent`.
- **Battery**: Direct `DeviceIoControl` (`IOCTL_BATTERY_QUERY_TAG`, `IOCTL_BATTERY_QUERY_INFORMATION`, `IOCTL_BATTERY_QUERY_STATUS`) — no admin rights needed.
- **Wi-Fi**: Native `iphlpapi.dll!GetIfTable2` (`MIB_IF_ROW2`, `PhysicalMediumType == 9`) for sub-millisecond adapter status without spawning PowerShell.
- **GPU**: Dynamic `LoadLibraryW` for `nvml.dll` (live power/clock) and `nvapi64.dll` (DRS profiles & P-State 2.0 offsets).
- **Display & Color**: `ChangeDisplaySettingsExW`, `DisplayConfig`, GDI 1D gamma ramps (Shadow Boost & Eye Care), `mscms.dll` per-user `.icc`/`.icm` profiles, `dxva2.dll` external monitor DDC/CI brightness, and dynamic Intel `ControlLib.dll`.
- **Audio**: `MMDeviceEnumerator` + `IPolicyConfig` endpoint switching (`src/features/audio.rs`) and Realtek APO microphone scene configuration.
- **Touchpad**: BIOS `02 10`, Goodix vendor HID (`0xFF00/0x01`), and `HID_DEVICE_UP:000D_U:0005` PnP fallback.

## User interface & Direct2D OSD

- **Main & Setup windows**: Built with `windows-reactor` (native WinUI 3 controls + Mica/Acrylic/Solid backdrop + Dark/Light themes).
- **OSD (`src/ui/osd_window.rs`)**: Dedicated layered Win32 window rendered with Direct2D + DirectWrite and embedded 48×48 alpha masks (`assets/osd/*.alpha`), giving crisp, DPI-aware overlays with zero WinUI window-creation overhead.
- **Clipboard sidebar (`src/ui/clipboard_window.rs`)**: Native Win32 + Direct2D slide-in overlay listening to `AddClipboardFormatListener`.

## Startup & EcoQoS

1. `main.rs` enables DLL hardening, initializes `HSuper.log`, and installs a `std::panic::set_hook` so any panic is recorded before `panic = "abort"`.
2. Installed copies acquire `Local\HSuperSingleInstance` (with a ~5 s grace retry when started with `--tray` during an in-place update).
3. In `--tray` mode, `HSuperApp::create` immediately engages Windows 11 EcoQoS (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`), trims the working set after 2 s, and schedules a delayed weekly GitHub update check if enabled.
4. Opening the main window disables EcoQoS. Live pages poll every 3 s in the foreground. An inactive window checks for foreground activation every 10 s without polling sensors or trimming memory. Closing the window stops its refresh timer, trims memory, and re-engages EcoQoS.

## Build and test

```powershell
cargo test
cargo build --release
.\target\release\HSuper.exe --self-test
```

`Cargo.toml` configures `[profile.release]` with `lto = true`, `codegen-units = 1`, `opt-level = "s"`, `strip = true`, and `panic = "abort"`, producing a ~3.3 MB standalone executable.
