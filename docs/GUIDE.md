# User Guide

## The app

**H-Super** lives in the Windows system tray. Left-click its tray icon to open the main window; right-click for quick toggles (performance mode, charge limit, keyboard backlight, refresh rate, touchpad, Wi-Fi, Keep Awake, drivers, and settings). You can choose between the modern WinUI tray menu or a classic Win32 menu in **Settings**.

### Pages

- **Home**: Live overview of your laptop — battery percentage, charging/plugged-in state, wattage, ETA to the active charge limit, battery wear %, charger wattage, performance mode, CPU/GPU temperatures, fan RPM, and quick-setting tiles. If the OEM WMI BIOS driver (`HnOsd`/`HwOsd`) is missing, a clear warning banner is shown at the top.
- **Battery & Power**:
  - **Charge limit**: **Home** (40–70%), **Office** (70–90%), **Travel** (95–100%), or **Off** (0–100%), plus **Charge Turbo** on supported models. Charging begins below the lower threshold and stops at the upper threshold.
  - **Charge to 100% once**: Temporarily lifts the limit for a trip and automatically restores your chosen preset once full or unplugged.
  - **Performance mode**: **Balanced**, **Performance**, and **Hunter** (shown only on dGPU laptops that support Hunter mode), **CPU Turbo Boost** (*Full / Gaming ≤ 3.6 GHz / Efficient / Off*), **iGPU power mode**, and **BIOS Power Unlock**.
  - **Autonomy & App Auto-Profiles**: **Sleep protection (`S0 → S4`)**, **Battery Saver threshold**, **Extended Battery Auto-Saver**, **App Auto-Profiles (`.exe`)**, Windows power overlay schemes, lid-close behavior on AC/battery, and one-click HTML **Battery report** (`powercfg /batteryreport`).
- **Graphics** *(NVIDIA dGPU models)*:
  - **GPU MUX**: Switch between Hybrid and Discrete GPU modes (requires a reboot to take effect).
  - **Live NVML readout**: Real-time GPU power draw (W) and graphics clock (MHz).
  - **NVAPI controls**: Core/Memory clock offsets (clamped to safe ranges), global FPS cap, and NVIDIA power management mode.
  - **Power and temperature limits** follow the Hunter Camp configuration for the detected laptop GPU. The RTX 5060 and 5070 Laptop range is 60–100 W for GPU and 30–140 W for CPU. For the RTX 5070 Ti Laptop it is 60–115 W and 30–160 W. Both use 75–87°C for the GPU temperature limit. These are control ranges, not recommended settings.
  - Controls require elevated access, an HONOR platform with a detected GPU MUX and BIOS Custom Mode support (`02 19`), one recognized NVIDIA laptop GPU, and confirmation that the GPU is present. On models whose BIOS omits `02 19` / `03 17` (such as `DRB-P` BIOS `3.04`), this card displays **"Not supported by this laptop's BIOS."** without attempting writes. When supported, saved values above the detected maximum are capped for display, and opening the page does not apply them.
- **Cooling**:
  - **Custom fan curves** (CPU & GPU) with safe presets and monotonic curve validation (dimmed if BIOS does not support custom curves).
  - **Full-speed cooling**, **Fan dust cleaning** (auto-dimmed when unsupported by BIOS `02 08[5]`), and **Fan noise diagnostics** with 1-click fixes.
- **Display**:
  - **Refresh rate**: Switch between supported panel rates (e.g. 165 / 120 / 100 / 75 / 60 Hz), enable **Auto** (fastest on AC, 60 Hz on battery) with optional **Fullscreen / game exclusion**, **Windows Dynamic Refresh Rate (DRR)**, and **Adaptive brightness (ALS)**.
  - **External monitor brightness**: Hardware DDC/CI brightness sliders for connected external monitors.
  - **Color & Eye Care**: Intel `ControlLib.dll` color profiles & native white, **Eye Care presets** (*Off / Cool / Standard / Warm*), **Per-User WCS `.icc`/`.icm` profiles**, **Shooter Shadow Boost** (*Off / Soft / Strong*), **Black curtain**, and **External display only** toggle.
- **Keyboard**:
  - **Keyboard backlight**: Off, Dim, Bright, or Auto (ambient light sensor), idle timeout, night schedule, and **Smart backlight** (auto-off on screen lock and `≤ 20%` battery). On legacy EC-only laptops where `F3` is hardware-controlled (such as `HBB-WX9`), the page displays a clear hardware notice and hides unused tiles/tray submenus.
- **Keys & Fn**:
  - **Fn lock**: Switch between standard F-keys and media keys.
  - **Win-key lock**: Normal, Block standalone Win, or Block all Win + combinations (with optional `Ctrl+Win` shortcut).
  - **F10 / F11 / F12 actions**: Map keys to primary actions or expand **Show more** for extra system/media actions, apps, Black curtain, or External-only. On legacy hardware-handled models, F11/F12 are dimmed automatically and unlock if live WMI events are detected.
  - **Custom keybinds**: Configure up to 10 global 1–3 key chords (plus an optional **Numpad media pack** when a Numpad is detected).
- **Touchpad**:
  - **Touchpad toggle**: Uses BIOS `02 10` with an automatic HID Touch Pad PnP fallback (`HID_DEVICE_UP:000D_U:0005`) for models where BIOS refuses software toggling.
  - **Goodix HID features**: Press sensitivity, haptic vibration strength, left-edge brightness swipe, right-edge volume swipe, and knuckle double-tap screenshot.
- **Sound**:
  - Switch or cycle **Audio output** devices, pick **Realtek APO microphone pickup scenes** (*Single person / Group / Surroundings*), and switch speakers between **Spatial** and **Stereo**.
- **Metrics**:
  - Press **Start** / **Stop** to record live CPU, fan, battery, charger, memory, and dGPU charts at `1s / 3s / 5s / 10s / 30s` intervals, switch between compact grid and wide layout, hover any point for exact timestamped values, optionally save CSV batches (`Off` to `Every hour`) or export to **HWiNFO64**, and clear logs anytime. Zero polling overhead when stopped, and dGPU sleep stays tracked cleanly at `0` without waking an idle card.
- **Keep Awake**:
  - Keep the system (and optionally the screen) awake for 30 min–4 hours or indefinitely, plus Remote mode (awake with screen off / lid closed).
- **Clipboard (`Ctrl+Alt+V`)**:
  - Custom native Direct2D slide-out sidebar storing both **text and images** (decodes DIB bitmaps into crisp thumbnails with automatic deduplication, bounded memory cache, and one-click restore).
- **Drivers**: On HONOR laptops, check official driver & BIOS updates with live download progress, automatic nested `.zip` unpacking, and an explicit confirmation card (digital signature status, BIOS charger warning, or `.inf` count) before launching an installer or installing `.inf` packages via `pnputil`; also supports full driver backup and restore. On HUAWEI MateBook models, opens the official HUAWEI Support website.
  - **Updates available** counts packages with a newer catalog version. **Check versions manually** lists packages whose installed version could not be verified. Check the device and version before using **Get**.
  - Expand **Already installed** to compare local versions with HONOR's catalog. Equal and newer installed versions have no download button. The check uses the local Windows driver inventory and connected device extensions.
- **Settings**:
  - **Appearance**: Theme (**System** / **Light** / **Dark**) and window backdrop (**Mica** / **Acrylic** / **None**), applied across the app, clipboard sidebar, and OSD popups.
  - **Tray menu**: Choose between **Modern (WinUI)** and **Classic (Win32)** menu styles, and place each module into **Main menu**, **More menu**, or **Hide from menu**.
  - **Compatibility, System & Maintenance**: PC Manager compatibility mode, Wi-Fi / Camera / Mic / Touchscreen toggles, **Disable all background activity**, **Reset graphics driver**, **Reboot to UEFI**, `EN` / `RU` / `ZH` language, Settings export/import (`.txt`), Copy diagnostics, Weekly GitHub update check + 1-click SHA-256 updater, and Uninstall.
  - **QiAnXin services**: Startup settings and current activity are shown separately. A service can still be running after its startup setting changes. If restoration cannot be confirmed, H-Super keeps the original settings so you can retry.

## Popups

H-Super's Direct2D on-screen popups appear near the bottom center of the screen, never steal focus, and pass mouse clicks through:

- **Hotkeys & gestures**: F7 microphone mute, F8 camera privacy, F9 Wi-Fi toggle, Fn+Space keyboard light, touchpad toggle, Win-key lock, Fn+R refresh rate, knuckle screenshot.
- **Power & warnings**: Balanced / Performance / Hunter mode changes, Performance/Hunter switch-failed (`openfail`), magnetic camera attach/detach, and USB-C PD port / video-out / low-power charger warnings.
- Changing a setting directly inside H-Super's main window or tray menu does not spam redundant popups.

## Install, update, uninstall

- **Install**: Requires Windows 11 (x64) and Windows App Runtime 2.x (`>= 2.6.4`; prompted automatically if missing). Run `HSuper.exe`, keep **Start with Windows** checked, and click **Install**. It installs to `C:\Program Files\HSuper\HSuper.exe`, registers an elevated Task Scheduler autostart task (`HSuper`), disables conflicting HONOR/HUAWEI PC Manager and OEM OSD services/tasks (unless you uncheck **Disable PC Manager and OEM OSD services**), and starts in the tray.
- **Update**: Run a newer `HSuper.exe` and click **Update**. The running copy exits cleanly, `HSuper.exe` is replaced, all settings in `HKCU\Software\HSuper` stay intact, and the new version starts in the tray.
- **Built-in update verification** requires `SHA256SUMS.txt` from the same GitHub release and exactly one matching entry for `HSuper.exe`. When the GitHub API supplies the release, H-Super also checks both asset sizes. The fallback release page still requires the checksum. If verification fails, the installer stays closed. Retry after the release files are available. A checksum verifies file integrity and does not replace a publisher signature.
- **Uninstall** opens a separate wizard from **H-Super → Settings → Uninstall** or **Windows Settings → Apps → H-Super**. The wizard closes the tray and restores temporary profiles, Turbo settings, display brightness and saved OEM settings before removal. A one-time full charge ends and the saved charge limit returns unless you choose to turn it off. Close the wizard to finish removing the executable.
- **Keep my settings** controls the preferences in the registry. Backups, logs and recorded metrics remain on disk either way. Check `%ProgramFiles%\HSuper\Backups\Drivers` and `%LOCALAPPDATA%\HSuper\Backups\Drivers` for driver backups.
- If setup reports a restoration failure, retry after resolving the error. Leave the recovery data in place. The installation log is in `%ProgramFiles%\HSuper\Logs\HSuper.log`.
- Import validates the file before writing preferences. Importing settings during a one-time full charge keeps it active. If you import a new charge preset, that preset takes effect when the one-time charge ends.

> [!NOTE]
> During installation, HONOR / HUAWEI PC Manager services, scheduled tasks, and OEM Run entries are disabled by default so they do not conflict with H-Super's hotkeys and OSD (if you want Honor Connect / Huawei Share to keep working, uncheck **Disable PC Manager and OEM OSD services** during install). H-Super snapshots captured OEM service startup types, scheduled tasks, and Run entries and restores them on uninstall, though in some configurations restoring the manufacturer's app in full may still require reinstalling PC Manager from HONOR/HUAWEI's support site.

## Recommended settings

When **Apply recommended settings** is checked during first install, H-Super applies a balanced starting profile (every setting can be changed at any time):

- Charge limit: **Home** (40–70%)
- Keyboard backlight: **Auto** (if supported by your laptop)
- Refresh rate: **Auto** (fastest on AC, 60 Hz on battery)
- Color mode: **Display P3** with native white (if Intel `ControlLib.dll` is active)

## Privacy and safety

- **No telemetry, no accounts, no ads, no silent downloads.**
- Settings are stored locally in `HKCU\Software\HSuper`. Logs are stored locally in `C:\Program Files\HSuper\Logs\HSuper.log`.
- **Drivers** queries only official HONOR/HUAWEI update endpoints with model, BIOS/driver versions, OS version, and language — never your serial number.
- **Tell me about new versions** queries `https://api.github.com/repos/gregsuper/H-Super/releases/latest` at most once per week and shows an **Update** link if a newer tag is available.

## FAQ

**Why does Windows SmartScreen warn about `HSuper.exe`?**
H-Super is free, open-source software without a paid commercial code-signing certificate. Click **More info -> Run anyway**, and optionally verify the SHA-256 hash against `SHA256SUMS.txt` on GitHub Releases.

**Why is Hunter mode missing on my laptop?**
Hunter mode is only available on laptops whose BIOS / dGPU platform supports it. On iGPU-only or older models, H-Super hides Hunter mode automatically.

**Why is Keyboard Backlight dimmed on my MagicBook (`HBB-WX9`, etc.)?**
Some models control keyboard backlight purely inside the Embedded Controller (`F3` key) without exposing a software WMI interface. H-Super probes the BIOS at startup and dims software controls when the hardware does not support them.

**Why does Color Mode say it is unavailable?**
Intel `ControlLib.dll` only controls panels attached to the Intel integrated GPU. In Discrete GPU MUX mode (or on non-Intel iGPUs), Color Mode is dimmed automatically.

**Why doesn't Performance or Hunter mode turn on right now?**
Most HONOR/HUAWEI BIOSes require AC power, at least 20% battery, and a sufficiently rated charger (typically ≥90 W) before allowing Performance/Hunter mode.
