<div align="center">

<img src="docs/images/icon.png" width="96" alt="H-Super icon">

# H-Super

**A tiny, fast alternative to HONOR & HUAWEI PC Manager.**<br>
One ~3.3 MB exe in English, Russian, and Simplified Chinese. No background services, no telemetry, no ads, ~0.2 MB trimmed working set in the tray.

[![License: GPL v3](https://img.shields.io/badge/license-GPL%20v3-0b7a6b?style=flat-square)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11%20x64-0078d4?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-Pure%20Native-dea584?style=flat-square)

**[Download the latest release](https://github.com/gregsuper/H-Super/releases/latest)**

<img src="docs/images/preview.png" width="820" alt="The H-Super main window">

</div>

> [!NOTE]
> Unofficial open-source tool for HONOR & HUAWEI laptops. Not made, endorsed, or supported by HONOR or HUAWEI. HONOR, HUAWEI, MagicBook, and MateBook are trademarks of their respective owners, used here only to describe compatibility. Use at your own risk.

## At a glance

- **Tiny and quiet:** one ~3.3 MB native Rust executable (`HSuper.exe`; uses the system Windows App Runtime 2.x package). Uses a persistent WMI session, backs off sensor polling when idle, runs in Windows 11 Efficiency Mode (EcoQoS) in the tray, and trims its working set to ~0.2 MB.
- **Broad laptop support (2019–2026):** verified across modern **HONOR MagicBook** (including Core Ultra + RTX dGPU models with Hunter mode & GPU MUX) and older **HONOR** laptops on the HUAWEI PC Manager platform (`HBB-WX9`, `HwOsd` WMI/OSD events, HID PnP touchpad fallback, EC-only keyboard backlight auto-detection); **HUAWEI MateBook** compatibility uses the same `HwOsd` / Win32 / HID stack *(community reports welcome)*.
- **Private:** no telemetry, no accounts, no ads, no silent auto-downloads. Network requests happen only when you check for driver updates on the Drivers page or via the weekly GitHub release check (enabled by default; toggleable anytime in **Settings**).
- **Speaks your language:** English, Russian (`ru`), and Simplified Chinese (`zh`), following Windows or your choice in Settings.
- **Self-healing:** detects missing admin rights or missing OEM WMI driver (`HnOsd`/`HwOsd`), auto-repairs broken Task Scheduler tasks, re-applies BIOS/EC settings after sleep/hibernate resume, logs panics and shutdowns, and adapts UI controls to your laptop's actual BIOS capabilities.
- **Tested:** 194 automated unit tests (covering BIOS encoding, fan curves, model-specific power limits, NVAPI/NVML/battery/Wi-Fi/WTS ABI layouts, dGPU `D0`/`D3cold` power state parsing, CPU Turbo/iGPU/shadow boost curves, metrics PNG rasterizer & CSV logging, Win-key lock & 1–3 key chord hooks, audio endpoint sorting, DDC/CI scaling, tray menu routing, CLI flags, HKCU registry export >4 KB & backup key allow-list parity, OEM service & download/nested-zip/date-firmware/authenticode safety filters, diagnostics privacy, i18n key parity, and SHA-256/semver update checks) plus a built-in `--self-test` mode.

## Why

HONOR and HUAWEI PC Manager wrap a handful of useful hardware switches in multiple always-running background services, scheduled tasks, overlays, and promotional modules. **H-Super** keeps the hardware controls and drops the rest. It talks directly to the laptop's BIOS (`OemWMIMethod` / `OemWMIEvent`), battery IOCTLs, Goodix HID touchpad, Intel/NVIDIA display & GPU APIs, and Windows networking (`GetIfTable2`) — without .NET, Electron, or WebView2.

## Features

**Battery & Power**
- Hardware EC charge limit presets: **Home** (40–70%), **Office** (70–90%), **Travel** (95–100%), or **Off** (0–100%), plus **Charge Turbo** (`0x06 0x34/0x33`) on supported models.
- **Charge to 100% once** for a trip: automatically restores your chosen charge limit once full or unplugged.
- Live battery wattage, wear/health vs design capacity, cycle count, charge ETA to the active limit, charger wattage detection, and one-click native Windows battery report.
- Performance modes: **Balanced**, **Performance**, and **Hunter** (automatically hidden on models without dGPU/Hunter support), **CPU Turbo Boost** (*Full / Gaming ≤ 3.6 GHz / Efficient / Off*), **iGPU power mode** (Intel/AMD), and **BIOS Power Unlock** (`0x04 0x0F`).
- **Sleep protection (`S0 → S4` hibernate on battery)**, **Windows Battery Saver threshold**, **Extended Battery Auto-Saver** (auto Turbo off + screen dimming on battery), and **App Auto-Profiles (`.exe`)**.

**Graphics & Cooling** *(on supported models)*
- **GPU MUX** switching (Hybrid / Discrete) with reboot prompt, plus passive **dGPU sleep detection** (never wakes an idle NVIDIA GPU while polling telemetry).
- Live **NVIDIA NVML** GPU power (W) and clock (MHz) readout.
- **NVAPI** controls: Core / Memory clock offsets, global FPS limit, and NVIDIA power management mode.
- **Custom CPU & GPU fan curves** with built-in safe presets and monotonic validation, **Full-speed cooling**, **Fan dust cleaning**, and **Fan noise diagnostics** with 1-click fixes.

**Display**
- Refresh rate selector (e.g. 165 / 120 / 100 / 75 / 60 Hz), **Auto** mode (fastest on AC, 60 Hz on battery) with optional **Fullscreen / game exclusion**, **Windows Dynamic Refresh Rate (DRR)**, and **Adaptive brightness (ALS)**.
- **External monitor brightness (DDC/CI)**: hardware brightness sliders for connected external displays via `dxva2.dll` directly on the Display page.
- Color profiles & white balance via Intel `ControlLib.dll`, **Eye Care presets** (*Off / Cool / Standard / Warm*), **Per-User WCS `.icc`/`.icm` profiles** (works on Intel/AMD/NVIDIA), and **Shooter Shadow Boost** (*Off / Soft / Strong*).
- **Black curtain** (0% brightness blackout without sleep) and **External display only** toggle.

**Keyboard, Touchpad & Hotkeys**
- Keyboard backlight levels (**Off**, **Dim**, **Bright**, **Auto**), idle timeout, night schedule, and **Smart backlight** (auto-off on `Win+L` lock screen and `≤ 20%` battery). Automatically falls back to legacy Huawei `\GLIV`/`\SLIV` (`02 06`/`02 07`) and detects EC-only hardware `F3` models (`HBB-WX9`), dimming software controls and hiding unused tiles.
- **Fn lock** (standard F-keys vs media keys), **Win-key lock** (*Normal / Block standalone Win / Block all Win + combos*, plus optional `Ctrl+Win` toggle shortcut), and custom actions for **F10**, **F11**, and **F12** (with expandable extra actions, legacy model detection, and auto-unlock on live WMI events).
- **Custom keybinds**: up to 10 global 1–3 key chords (`WH_KEYBOARD_LL`) for apps, system actions, audio output cycling, Win-key lock, or media playback — plus a 1-click **Numpad media pack** (shown automatically when a Numpad is present).
- **F7** system-wide microphone mute + LED, **F8** camera privacy switch (even during active calls), **F9** native Wi-Fi toggle, and **Fn+R** refresh rate cycle.
- **Touchpad**: BIOS toggle with automatic locale-independent HID PnP fallback (`HID_DEVICE_UP:000D_U:0005`), vibration strength, press sensitivity, left-edge brightness / right-edge volume swipes, and knuckle double-tap screenshot.

**Sound & Metrics**
- **Sound**: one-click **Audio output** switcher and cycle action across active playback devices, **Realtek APO microphone scenes** (*Single person / Group / Surroundings*), and **Spatial vs Stereo** speaker mode.
- **Metrics**: on-demand real-time hardware charts (**Start / Stop**, `0%` battery impact when stopped) with selectable `1s–30s` intervals, compact 2-column or wide layout, instant hover tooltips, **dGPU D3cold sleep tracking** (keeps temperature, load, power, and clock aligned without waking an idle NVIDIA GPU), optional periodic CSV logging (`Off` to `Every hour`), **HWiNFO64** custom sensor export, and a 1-click log cleanup button.

**System, Appearance & Maintenance**
- **Appearance**: **System**, **Light**, and **Dark** themes with **Mica**, **Acrylic**, or **None** (solid) window backdrop — reflected across the main window, setup wizard, clipboard sidebar, and Direct2D OSD.
- **Two tray menu styles & 3-way constructor**: Switch between the modern **WinUI** tray menu and the **Classic Win32** context menu, and place each module in **Main**, **More** (collapsible submenu), or **Hidden** via a clean dropdown selector.
- **PC Manager Compatibility mode**: optionally keep HONOR/HUAWEI PC Manager running (preserving Honor Connect / Huawei Share) without duplicate Fn/OSD triggers.
- **BIOS Lid Power On** (`GPLO`/`SPLO`), **Keep Awake** timer (30 min to 4 hours or indefinite, optional screen-on and Remote lid-closed mode), **Disable all background activity**, **Reset graphics driver (`Win+Ctrl+Shift+B`)**, and **Reboot to UEFI**.
- **Custom Clipboard History Sidebar (`Ctrl+Alt+V`)**: Built-in slide-out Direct2D sidebar for both **text and images** (native DIB thumbnail decoding, deduplication, bounded 16 MB image cache, one-click restore, and Acrylic/Mica backdrop).
- **Drivers**: on HONOR laptops, check official driver & BIOS catalogs with live download progress, automatic outer/nested `.zip` extraction (Zip-Slip checked), Authenticode signature & BIOS charger verification prompt before launching installers, and one-click driver backup / `.inf` restore via `pnputil`; on HUAWEI MateBook models, opens the official HUAWEI Support website.
- **Settings & Maintenance**: export/import settings backup, one-click **Copy diagnostics** (no serial numbers), weekly GitHub release check (with `HTTP 403` rate-limit bypass) + **1-click SHA-256 verified update**, clickable header repository link, and clean uninstaller.

## Popups

<div align="center">
<img src="docs/images/popups.png" width="760" alt="H-Super Direct2D OSD popups in dark and light mode">
</div>

H-Super renders hardware-accelerated **Direct2D + DirectWrite** click-through OSD popups that match Windows 11's look and feel in both light and dark themes. They appear only when helpful: hardware keys and gestures (F7 mic, F8 camera, F9 Wi-Fi, Fn+Space backlight, touchpad toggle, Win-key lock, knuckle screenshot), power mode changes (including switch-failed warnings), magnetic camera attach/detach, and USB-C PD / video-out / under-powered charger warnings.

## Tray menu

<div align="center">
<img src="docs/images/tray.png" width="820" alt="H-Super tray menu customization and styles">
</div>

Switch between the modern **WinUI** tray menu and the **Classic Win32** context menu, and toggle individual items in **Settings -> Tray menu** to keep only the quick controls you actually use.

## Install

Requires **Windows 11 (x64)** and **Windows App Runtime 2.x** (`>= 2.6.4`; if missing, H-Super prompts to download it on startup) on an HONOR MagicBook or HUAWEI MateBook with the manufacturer's ACPI/WMI hotkey driver (`HnOsd` or `HwOsd`) installed.

> **Why Windows 11 (x64)?** H-Super's UI framework (`windows-reactor 0.101.0`) statically imports `TryCreatePackageDependency` and `AddPackageDependency` from `api-ms-win-appmodel-runtime-l1-1-5.dll` (minimum Windows 11 Build 22000). Running on Windows 10 has not been verified and is expected to fail at process startup until `windows-reactor` supports downlevel bootstrap or self-contained bundling.

1. Download **`HSuper.exe`** from [GitHub Releases](https://github.com/gregsuper/H-Super/releases/latest) and run it.
2. Keep **Start with Windows** and **Apply recommended settings** enabled, click **Install**, and accept the UAC prompt.

H-Super installs to `C:\Program Files\HSuper\HSuper.exe`, creates a Start Menu shortcut and elevated Task Scheduler entry (so it launches in the tray at sign-in without UAC prompts), and disables conflicting HONOR/HUAWEI PC Manager and OEM OSD services/tasks.

> **Note on HONOR Connect / Huawei Share:** By default, installation disables PC Manager background services (`MBAMainService`, `HwPCCoreService`, `OSDServer`, etc.), scheduled tasks, and OEM Run entries for full control over hotkeys and OSD (saving a snapshot of each before modifying). If you want to keep Honor Connect, Huawei Share, or Multi-Screen Collaboration active, uncheck **Disable PC Manager and OEM OSD services** in the setup wizard — H-Super will leave OEM services untouched and automatically enable **Auto** compatibility mode. Uninstalling H-Super restores captured OEM service startup states, scheduled tasks, and Run entries automatically.

- **To update:** download a newer `HSuper.exe`, run it, and click **Update** — all settings are preserved.
- To uninstall, open **H-Super → Settings → Uninstall** or **Windows Settings → Apps → H-Super**. Choose whether to keep preferences and reset the charge limit. Driver backups and logs stay on disk. If recovery fails, review the error and retry.

For scripts and automation (exit code `0` on success):

```powershell
# Install (start_with_windows=1, recommended=1, disable_oem_services=1)
.\HSuper.exe --install 1,1,1

# Uninstall (keep_settings=0, reset_charge_limit=0)
& "C:\Program Files\HSuper\HSuper.exe" --uninstall 0,0
```

> **About Windows SmartScreen:** `HSuper.exe` is intentionally not code-signed with a paid commercial certificate. Windows may show *"Windows protected your PC"* on first run — click **More info -> Run anyway**. Every official release is built transparently on GitHub Actions with a published `SHA256SUMS.txt`, or you can build it yourself from source below.

## Privacy

- **Zero telemetry, zero accounts, zero ads, zero silent self-updater.**
- **Drivers page:** on HONOR laptops, queries the official update catalog with your laptop model, BIOS/driver versions, Windows version, and display language — never your serial number or personal data. On HUAWEI laptops, opens the official HUAWEI Support website when clicked.
- **Update check:** **Tell me about new versions** is enabled by default and queries `https://api.github.com/repos/gregsuper/H-Super/releases/latest` at most once per week, comparing the tag locally. You can turn it off anytime in **Settings**; it never downloads or executes anything automatically.
- **Diagnostics:** **Settings -> Copy diagnostics** copies hardware/log details to your clipboard locally — nothing is ever sent over the network.
- H-Super bundles no proprietary HONOR or HUAWEI binaries.

## Tested Laptops

| Model | Specs / BIOS | Verified Capabilities |
| --- | --- | --- |
| **HONOR MagicBook Pro 16** (`DRB-P`) | Core Ultra 9 285H + RTX 5070 Laptop GPU, BIOS `3.04` | Charge limit, Balanced / Performance / Hunter, GPU MUX, NVML & NVAPI (Core/Mem OC, FPS cap, power mode), WMI keyboard backlight (`06_13`), 165 Hz display, OSD, Wi-Fi, Fn hotkeys. *(Firmware note: `DRB-P` BIOS `3.04` omits custom fan curves `02_19` and BIOS power limits `03_17`, so both show "Not supported by this laptop's BIOS.")* |
| **HONOR MagicBook Pro 2020/2022** (`HBB-WX9`) | Core i5-10210U + MX350, BIOS `1.32` (Huawei PC Manager platform) | Charge limit, Balanced / Performance, Huawei OSD events (`0x289` Wi-Fi, `0x28C/0x28D` Win-lock, `0x293/0x294/0x296/0x2C2` USB-C, `0x2BC/0x2BD` camera, `0x2C0` Fn+R), HID PnP touchpad fallback, EC-only keyboard backlight auto-detected |

Both physically verified models above are **HONOR** laptops (`HBB-WX9` runs the shared Huawei `HwOsd` / PC Manager ACPI layer). HUAWEI MateBook compatibility reports, new WMI event codes, and Windows 10 test results are welcome via [Issues](https://github.com/gregsuper/H-Super/issues).

## Build

Requires Windows 11 (x64) with Windows App Runtime 2.x (`>= 2.6.4`) to run, stable Rust (`x86_64-pc-windows-msvc`), and Visual Studio C++ Build Tools.

```powershell
cargo test
cargo build --release
.\target\release\HSuper.exe --self-test
```

The release binary is written to `target\release\HSuper.exe`. `--self-test` verifies WMI, specs/vendor, battery, built-in display, i18n tables, Direct2D + OSD masks, state snapshot JSON, native Wi-Fi detection, and trimmed process memory without modifying any settings.

## Documentation

| Document | Contents |
| --- | --- |
| [User Guide](docs/GUIDE.md) | Pages overview, popups, install/update/uninstall, recommended settings, privacy, FAQ |
| [Architecture](docs/ARCHITECTURE.md) | Crate layout, single-exe CLI modes, persistent WMI worker, EcoQoS, UI & startup |
| [Hardware Reference](docs/HARDWARE.md) | ACPI-WMI BIOS commands, event codes, Goodix HID touchpad, registry, display, NVML/NVAPI, battery IOCTLs |
| [Hardware Test Checklist](docs/HARDWARE_TEST.md) | Step-by-step verification checklist for testing on real laptops |
| [Accessibility](docs/ACCESSIBILITY.md) | Keyboard navigation, UI Automation, DPI scaling, known gaps, and plans |
| [Changelog](CHANGELOG.md) | Version history and release notes |
| [Contributing](.github/CONTRIBUTING.md) · [Security](.github/SECURITY.md) · [Support](.github/SUPPORT.md) | How to contribute, report vulnerabilities, or get help |

## Acknowledgments

**H-Super** is a clean-room rewrite in pure Rust expanded for the broader HONOR & HUAWEI laptop lineup, inspired by two great GPL-3.0 open-source projects:

- **[hrach-gevorgyan/art14-helper](https://github.com/hrach-gevorgyan/art14-helper)** — for the original HONOR MagicBook ACPI-WMI / Goodix HID research, charge presets, hotkey ideas, and Fluent UI layout inspiration.
- **[seerge/g-helper](https://github.com/seerge/g-helper)** — for pioneering the lightweight single-exe replacement philosophy for OEM laptop control centers (and inspiring the name **H-Super**).

## License

Free software under the [GNU General Public License v3.0](LICENSE): use, study, change, and share it; any version you distribute stays free with its source. Comes with no warranty. See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for crate licenses.
