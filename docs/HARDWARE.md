# Hardware Reference

Everything **H-Super** communicates with on **HONOR MagicBook** and **HUAWEI MateBook** laptops (2019–2026), verified live on two **HONOR** laptops: modern HONOR (`DarwinB` / `DRB-P`, BIOS `3.04`, Core Ultra 9 285H + RTX 5070 Laptop GPU) and a legacy Huawei PC Manager platform HONOR (`HBB-WX9`, BIOS `1.32`, Core i5-10210U + MX350). Compatibility with HUAWEI MateBook models shares the `HwOsd` / Win32 / HID layer and awaits hardware confirmation.

## BIOS (ACPI-WMI)

The manufacturer's BIOS interface is the WMI method `OemWMIMethod.OemWMIfun` in `root\wmi`, instance `HWMI_0` (provided by the official `HnOsd` or `HwOsd` ACPI/WMI driver). Calling it requires administrator privileges.

- **Input:** 64 bytes (`[u8; 64]`). Byte `0` is the group, byte `1` is the command, bytes `2..` are command arguments.
- **Reply:** byte `0` is status (`0x00` = success), remaining bytes carry the response payload.

| Feature | Group | Command | Arguments | Reply |
| --- | --- | --- | --- | --- |
| Charge window, write | `0x03` | `0x10` | `start %`, `end %` | — |
| Charge window, read | `0x03` | `0x11` | — | `byte 1` start %, `byte 2` end % |
| Performance mode, write | `0x04` | `0x0F` | mode (`0` Smart/Balanced, `1` Performance, `3` Hunter) | — |
| Performance mode, read | `0x04` | `0x0E` | — | `byte 1`: mode (`0` / `1` / `3`) |
| GPU/CPU power & thermal limits | `0x03` | `0x17` | `0xFF`, `tgp - 60`, `temp_c`, `cpu_w` | `code 0` on supported Custom Mode (`02 19`) BIOSes; omitted (`code 1`) on `DRB-P` BIOS `3.04` |
| GPU MUX mode (BIOS / runtime) | `0x06` | `0x3A` / `0x29` / `0x2A` | BIOS (`1` Discrete, `3` Hybrid) / hot-plug (`0` unplug, `1` plug) | current MUX / runtime dGPU state |
| Temperature | `0x02` | `0x02` | zone (`0x00` CPU, `0x0E` battery) | `byte 2`: °C |
| Fan speed | `0x02` | `0x08` | fan (`0` or `1`) | `bytes 1–2`: RPM (16-bit LE), `bytes 3–4`: target RPM |
| Fan dust-clean support | `0x02` | `0x08` | — | `byte 5`: non-zero if dust clean is supported |
| Custom fan curve support | `0x02` | `0x19` | — | `byte 1`: non-zero if custom curve is supported |
| Full-speed fan / Dust clean | `0x02` | `0x02` | subcommand (`0x2D <0\|1>` for dust clean) | — |
| Touchpad toggle | `0x02` | `0x10` | `0` off, `1` on | — (falls back to HID PnP if BIOS refuses) |
| Fn lock, read | `0x04` | `0x06` | — | byte 1: `1` standard F-keys, `2` media keys |
| Fn lock, write | `0x04` | `0x07` | `1` standard F-keys, `2` media keys | — |
| Microphone LED | `0x04` | `0x0B` | `0` off, `1` on | — |
| Keyboard idle timeout, read | `0x06` | `0x12` | — | bytes 1–2: seconds (16-bit LE) |
| Keyboard idle timeout, write | `0x06` | `0x11` | seconds (16-bit LE; `0` = stay on) | — |
| Keyboard mode, read | `0x06` | `0x13` | — | `byte 1`: mode (`0x02` off, `0x03` dim, `0x04` bright, `0x10` auto; `0x00` = unsupported) |
| Keyboard mode, write | `0x06` | `0x14` | mode code | — |
| Keyboard Auto level | `0x06` | `0x15` | `0–100 %` | — |
| Brightness step (left edge) | `0x06` | `0x35` | `0` up, `1` down | — (native firmware step + Windows OSD) |
| Legacy Huawei keyboard read/write | `0x02` | `0x06` / `0x07` | `\GLIV` / `\SLIV` legacy levels | fallback when `06 13` is absent |

### Hardware quirks handled automatically

- **Charge windows**: Home `40–70%`, Office `70–90%`, Travel `95–100%`, Off `0–100%`. Turning the limit off writes an empty window (`0, 0`) first, then `0, 100` a second later, which is how the EC accepts a full window. After wake from sleep/hibernate (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`), H-Super re-applies BIOS settings in case the EC reset them.
- **Keyboard backlight on legacy models (`HBB-WX9`)**: On EC-only models where `06 13`, `06 14`, `02 06`, and `02 07` all return zeros, `F3` controls the backlight directly in hardware. H-Super detects this on startup, caches `Light.AutoSupported = 0`, shows a hardware notice on the Keyboard page, and hides unused Home tiles and tray submenus.
- **Hunter mode gating**: Automatically hidden when the laptop has no GPU MUX and BIOS does not advertise Hunter support.

## BIOS events (`OemWMIEvent`)

The same firmware raises `OemWMIEvent` in `root\wmi`. The low 16 bits of its `Force` property contain the event code (debounced at 400 ms to suppress duplicate firmware pulses).

| Code | Source / Meaning | H-Super behavior |
| --- | --- | --- |
| `0x281` / `0x282` | Brightness down / up | Ignored (Windows renders its own brightness flyout) |
| `0x283` / `0x2A3` | Touchpad enabled / disabled by firmware | Shows Touchpad OSD popup |
| `0x287` | `F7` Microphone mute key | Toggles default capture device mute, updates mic LED, shows OSD |
| `0x288` | `F8` Camera privacy key | Toggles `CameraStatus` privacy switch (works mid-call), shows OSD |
| `0x289` | `F9` Wi-Fi key (Huawei/HONOR) | Toggles Wi-Fi adapter via native API, shows Wi-Fi OSD |
| `0x28A` | `F10` Hotkey (media key mode) | Runs configured F10 action (default: open H-Super) |
| `0x28B` | `F11` Hotkey (media key mode) | Runs configured F11 action (auto-unlocks F11 on legacy models if observed) |
| `0x28C` / `0x28D` | Win-key lock ON / OFF | Shows Win-lock OSD popup |
| `0x28E` | `F12` Hotkey | Runs configured F12 action (default: Screen Snip `ms-screenclip:`) |
| `0x293` / `0x2C2` | USB-C PD port error (standard / Thunderbolt) | Shows USB-C port warning OSD |
| `0x294` | USB-C video-out not supported on this port | Shows video-out warning OSD |
| `0x296` | Under-powered / non-standard charger | Shows low-power charger warning OSD |
| `0x2A0` / `0x2A1` | Performance mode closed / opened | Updates mode state, shows power OSD |
| `0x2A5` / `0x2A6` | Performance switch failed / non-standard charger | Shows `PowerFail` (`openfail`) OSD warning |
| `0x2B1`–`0x2B4` | `Fn+Space` keyboard light: off / dim / bright / auto | Syncs mode & schedule, shows keyboard light OSD |
| `0x2BC` / `0x2BD` | Huawei camera ON / OFF | Shows camera OSD popup |
| `0x2C0` | Huawei `Fn+R` refresh rate key | Cycles supported built-in refresh rates, shows OSD |
| `0x2E0` / `0x2E1` | Magnetic camera detached / attached | Shows camera OSD (with reminder if F8 privacy is still on) |

## Touchpad (HID & PnP fallback)

- **Goodix vendor HID** (`usage page 0xFF00`, `usage 0x01`, VID/PID `27C6:0F9A` or `35CC:0104`): accepts 3-byte output reports `0E <cmd> <val>` (`0x01` press sensitivity, `0x02` vibration, `0x07` left-edge brightness swipe, `0x08` right-edge volume swipe, `0x0B` knuckle double-tap) and emits input reports (`0x03` left swipe, `0x04` right swipe, `0x06` knuckle double-tap). Settings are re-applied after sleep resume.
- **Locale-independent HID PnP fallback**: On laptops where BIOS `02 10` refuses software touchpad toggling (e.g. `HBB-WX9`), H-Super toggles the HID Precision Touchpad device matched by hardware ID `HID_DEVICE_UP:000D_U:0005`.

## Registry

| Key | Value | Purpose |
| --- | --- | --- |
| `HKCU\Software\HSuper` | — | All H-Super user preferences, capability caches, custom keybinds, and update check timestamps |
| `HKCU\Software\HWiNFO64\Sensors\Custom\H-Super` | `Name` / `Value` | Optional custom sensor export (`CPU`, `Battery`, `dGPU`, `Fan 1/2`, `Watts`) read by HWiNFO64 |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\HSuper` | — | Windows Apps & Features uninstall entry |
| `HKLM\SOFTWARE\HONOR\ASvidDMFT\Settings` | `CameraStatus` | `1` normal video, `0` black privacy frames (read per-frame by HONOR camera driver) |
| `HKLM\SOFTWARE\AwinicAPO\mode` | `mode` | Speaker processing (`11` spatial, `1` stereo) |
| `HKLM\SOFTWARE\HonorAPO` | `HonorAlgoMode` | Same for HONOR's audio APO driver |

## Display & Graphics

- **Refresh rate**: Enumerates built-in panel modes (including Discrete GPU MUX fallback when no internal iGPU path is active) and switches via `ChangeDisplaySettingsExW` (optionally skipping automatic switches while a fullscreen app is active via `SHQueryUserNotificationState`).
- **External monitor brightness (DDC/CI)**: Enumerates active non-internal monitors via `QueryDisplayConfig` / `EnumDisplayMonitors` and controls hardware VCP brightness over `dxva2.dll` (`GetPhysicalMonitorsFromHMONITOR`, `GetMonitorCapabilities`, `GetMonitorBrightness`, `SetMonitorBrightness`).
- **Color modes, Eye Care & Shadow Boost**: Dynamically loads Intel `ControlLib.dll` when the panel is driven by the Intel iGPU; applies GDI `SetDeviceGammaRamp` curves cleanly for Eye Care (`cool`/`standard`/`warm`) and Shadow Boost (`soft`/`strong`) plus `mscms.dll` per-user `.icc`/`.icm` profiles.
- **NVIDIA NVML (`nvml.dll`)**: Dynamically loaded to read live GPU temperature (°C), utilization (%), power draw (W), and graphics clock (MHz), strictly gated behind `CM_POWER_DATA` `D0`/`D3cold` sleep checks so an idle dGPU is never woken during telemetry polling.
- **NVIDIA NVAPI (`nvapi64.dll`)**: Dynamically loaded for DRS settings (`NVDRS_SETTING_V1` size `0x3020`, version `0x0001_3020`, `u32CurrentValue` at `0x201C`) — global FPS cap and power management mode — plus P-State 2.0 clock offsets clamped to safe ranges.
  *(Note: NVIDIA Smooth Motion `0xB0D384C0` is restricted by NVIDIA to signed NDA `nvapi_pepQueryInterface` and returns `-160` on public NVAPI, so it is intentionally omitted from the UI.)*

## Networking, Power & Battery

- **Wi-Fi status**: Direct `iphlpapi.dll!GetIfTable2` (`MIB_IF_ROW2`, size `1352`, `PhysicalMediumType == 9` IEEE 802.11, `HardwareInterface` bit, `AdminStatus == 1`) — sub-millisecond, zero child processes.
- **Battery IOCTLs**: `IOCTL_BATTERY_QUERY_TAG` (`0x294040`), `IOCTL_BATTERY_QUERY_INFORMATION` (`0x294044`) for design/full capacity & cycle count, and `IOCTL_BATTERY_QUERY_STATUS` (`0x29404C`) for live capacity & charge/discharge rate (mW). No admin rights required.
- **Power overlay & lid**: `PowerGetEffectiveOverlayScheme` / `PowerSetActiveOverlayScheme`, active power plan lid-close subgroup `4f971e89-eebd-4455-a8de-9e59040e7347` / setting `5ca83367-6e45-459f-a27b-476b1d01c936`, and `SetThreadExecutionState` for Keep Awake / Remote mode.

## Audio & Microphone (`src/features/audio.rs`)

- **Playback endpoints**: Enumerates active CoreAudio render devices via `IMMDeviceEnumerator` and switches the Windows default console/multimedia/communications endpoint using `IPolicyConfig`.
- **Microphone scenes**: Reads and updates Realtek Audio APO spatial/beamforming pickup scene codes (`Single = 2`, `Group = 3`, `Ambient = 19`) when supported by the system codec.

## Manufacturer update servers

The Drivers page queries HONOR's official update platform (`update.platform.hihonorcloud.com`) and support catalog with laptop model, BIOS/driver versions, Windows version, and display language (never serial numbers). Downloads stream over HTTPS via `WinHTTP` with live byte progress, are restricted to trusted manufacturer domains, automatically unpack outer and nested `.zip` archives (`Expand-Archive` + `canonicalize` Zip-Slip containment), verify `.exe`/`.msi`/`.cab` installers with `WinVerifyTrust` (Authenticode), and wait for explicit user confirmation before launching the installer or importing `.inf` drivers via elevated `pnputil`.
