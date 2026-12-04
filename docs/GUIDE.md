# User Guide

## The app

**H-Super** lives in the Windows system tray. Left-click its tray icon to open the main window; right-click for quick toggles (performance mode, charge limit, keyboard backlight, refresh rate, touchpad, Wi-Fi, Keep Awake, drivers, and settings). You can choose between the modern WinUI tray menu or a classic Win32 menu in **Settings**.

### Pages

- **Home**: Live overview of your laptop — battery percentage, charging/plugged-in state, wattage, ETA to the active charge limit, battery wear %, charger wattage, performance mode, CPU/GPU temperatures, fan RPM, and quick-setting tiles. If the OEM WMI BIOS driver (`HnOsd`/`HwOsd`) is missing, a clear warning banner is shown at the top.
- **Battery & Power**:
  - **Charge limit**: **Home** (40–70%), **Office** (70–90%), **Travel** (95–100%), or **Off** (0–100%). Charging begins below the lower threshold and stops at the upper threshold.
  - **Charge to 100% once**: Temporarily lifts the limit for a trip and automatically restores your chosen preset once full or unplugged.
  - **Performance mode**: **Balanced**, **Performance**, and **Hunter** (shown only on dGPU laptops that support Hunter mode). If Performance or Hunter cannot be activated (on battery, battery <20%, or charger <90 W), H-Super explains why.
  - **Windows power mode & Lid action**: Quick access to Windows power overlay schemes and lid-close behavior on AC/battery.
  - **Battery report**: Generates and opens Windows' native HTML battery report (`powercfg /batteryreport`).
- **Graphics** *(NVIDIA dGPU models)*:
  - **GPU MUX**: Switch between Hybrid and Discrete GPU modes (requires a reboot to take effect).
  - **Live NVML readout**: Real-time GPU power draw (W) and graphics clock (MHz).
  - **NVAPI controls**: Core/Memory clock offsets (clamped to safe ranges), global FPS cap, and NVIDIA power management mode.
- **Cooling**:
  - **Custom fan curves** (CPU & GPU) with safe presets and monotonic curve validation (dimmed if BIOS does not support custom curves).
  - **Full-speed cooling** and **Fan dust cleaning** (auto-dimmed when unsupported by BIOS `02 08[5]`).
- **Display**:
  - **Refresh rate**: Switch between supported panel rates (e.g. 165 / 120 / 100 / 75 / 60 Hz) or enable **Auto** (fastest on AC, 60 Hz on battery).
  - **Color mode**: Switch color profiles / white balance via Intel `ControlLib.dll`. Automatically dimmed when running in Discrete GPU mode or when `ControlLib.dll` is unavailable.
- **Keyboard**:
  - **Keyboard backlight**: Off, Dim, Bright, or Auto (ambient light sensor), idle timeout, and optional night schedule. On legacy EC-only laptops where `F3` is hardware-controlled (such as `HBB-WX9`), the page displays a clear hardware notice and hides unused tiles/tray submenus.
- **Keys & Fn**:
  - **Fn lock**: Switch between standard F-keys and media keys.
  - **F10 / F11 / F12 actions**: Map keys to H-Super, Screen Snip, Clipboard sidebar, or a custom app/command. On legacy hardware-handled models, F11/F12 are dimmed automatically and unlock if live WMI events are detected.
- **Touchpad & System**:
  - **Touchpad toggle**: Uses BIOS `02 10` with an automatic HID Touch Pad PnP fallback (`HID_DEVICE_UP:000D_U:0005`) for models where BIOS refuses software toggling.
  - **Goodix HID features**: Press sensitivity, haptic vibration strength, left-edge brightness swipe, right-edge volume swipe, and knuckle double-tap screenshot.
  - **Wi-Fi toggle**: Fast native adapter status (`GetIfTable2`) and toggle.
  - **Keep Awake**: Keep the system (and optionally the screen) awake for 30 min–4 hours or indefinitely, plus Remote mode (awake with screen off / lid closed).
  - **Clipboard history (`Ctrl+Alt+V`)**: Custom native Direct2D slide-out sidebar storing both **text and images** (decodes DIB bitmaps into crisp thumbnails with automatic deduplication, bounded memory cache, and one-click restore).
- **Drivers**: Check official HONOR / HUAWEI driver & BIOS updates (verified with `WinVerifyTrust` Authenticode before launch), and back up or restore third-party drivers via `pnputil` for a clean Windows reinstall.
- **Settings**:
  - **Appearance**: Theme (**System** / **Light** / **Dark**) and window backdrop (**Mica** / **Acrylic** / **None**), applied across the app, clipboard sidebar, and OSD popups.
  - **Tray menu**: Choose between **Modern (WinUI)** and **Classic (Win32)** menu styles, and customize which items appear in the tray context menu.
  - **Language & Maintenance**: `EN` / `RU` / `ZH`, Settings export/import (`.txt`), Copy diagnostics, Weekly GitHub update check, and Uninstall.

## Popups

H-Super's Direct2D on-screen popups appear near the bottom center of the screen, never steal focus, and pass mouse clicks through:

- **Hotkeys & gestures**: F7 microphone mute, F8 camera privacy, F9 Wi-Fi toggle, Fn+Space keyboard light, touchpad toggle, Win-key lock, Fn+R refresh rate, knuckle screenshot.
- **Power & warnings**: Balanced / Performance / Hunter mode changes, Performance/Hunter switch-failed (`openfail`), magnetic camera attach/detach, and USB-C PD port / video-out / low-power charger warnings.
- Changing a setting directly inside H-Super's main window or tray menu does not spam redundant popups.

## Install, update, uninstall

- **Install**: Run `HSuper.exe`, keep **Start with Windows** checked, and click **Install**. It installs to `C:\Program Files\HSuper\HSuper.exe`, registers an elevated Task Scheduler autostart task (`HSuper`), disables conflicting HONOR/HUAWEI PC Manager and OEM OSD services/tasks, and starts in the tray.
- **Update**: Run a newer `HSuper.exe` and click **Update**. The running copy exits cleanly, `HSuper.exe` is replaced, all settings in `HKCU\Software\HSuper` stay intact, and the new version starts in the tray.
- **Uninstall**: Open **H-Super -> Settings -> Uninstall** or Windows **Settings -> Apps -> H-Super**. You can choose whether to keep your settings and whether to reset the charge limit back to 100%. OEM services disabled during installation are re-enabled automatically.

> [!NOTE]
> During installation, HONOR / HUAWEI PC Manager and OEM OSD services are disabled so they do not conflict with H-Super's hotkeys and OSD. In some cases, restoring the manufacturer's app later may require reinstalling PC Manager from HONOR/HUAWEI's support site.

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
