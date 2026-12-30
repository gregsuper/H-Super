# Hardware Test Checklist

Run through this checklist on a real HONOR or HUAWEI laptop before cutting a release or after modifying hardware, installer, or OSD code.

## 1. Automated checks first

```powershell
cargo test
cargo build --release
.\target\release\HSuper.exe --self-test
```

- All unit tests pass with **0 warnings**.
- `--self-test` exits `0` with all 9 checks `[PASS]` (including `Wi-Fi adapter (native)` and trimmed working set `< 5 MB`).
- Inspect `(Get-Item .\target\release\HSuper.exe).VersionInfo` — verify `ProductName = H-Super`, `OriginalFilename = HSuper.exe`, and clean ASCII `FileDescription`.

## 2. Install & Update

- Run `HSuper.exe` from outside `C:\Program Files\HSuper`.
- Verify the setup wizard renders cleanly with no overlapping text even on small screens / 150–175% DPI.
- Install with **Start with Windows** checked:
  - `C:\Program Files\HSuper\HSuper.exe` is created.
  - Task Scheduler task `HSuper` exists and runs elevated at logon.
  - Start menu shortcut `H-Super` exists.
  - Conflicting HONOR/HUAWEI PC Manager and OEM OSD services/tasks are stopped and disabled (while `HiSuite` and Windows `hns` remain untouched).
  - App launches in the tray immediately with no UAC prompt.
- Run `HSuper.exe` again to verify **Update** mode stops the previous instance cleanly, replaces the binary without file-lock errors, and preserves settings.

## 3. BIOS & Capabilities

- Open **Home**: verify laptop model, BIOS version, CPU, GPU, RAM, temperatures, and fan RPM appear cleanly (no missing-WMI banner on supported laptops).
- On non-dGPU / legacy models (`HBB-WX9`): verify **Hunter** mode is hidden, unsupported cooling/backlight controls are dimmed with clear notices, and no errors pop up.

## 4. Keys, Hotkeys & Touchpad

- `F7`: toggles microphone mute + LED + Direct2D OSD.
- `F8`: toggles camera privacy + OSD (test during a live camera preview if available).
- `F9`: toggles Wi-Fi + OSD and matches the System page toggle.
- `F10` / `F11` / `F12`: trigger configured actions (including expanded drawer options) or stay dimmed on legacy hardware-handled models.
- **Win-key lock & Custom binds**: verify `Block standalone Win` vs `Block all Win`, `Ctrl+Win` shortcut toggle, custom 1–3 key chords, and Numpad media pack (hidden on laptops without Numpad).
- Touchpad toggle: turns touchpad off and on (both BIOS `02 10` models and HID PnP fallback models like `HBB-WX9`).
- On Goodix HID models: test vibration strength, left-edge brightness, right-edge volume, and knuckle double-tap screenshot.

## 5. Keyboard Backlight

- On WMI-capable models (`DarwinB`): switch Off / Dim / Bright / Auto, idle timeout, and `Fn+Space` OSD sync.
- Start in the tray without opening the main window. Cross a schedule boundary with the keyboard lit and confirm it turns off and the tray selection follows. Repeat across sleep and wake.
- Change brightness with `Fn+Space`, sleep and wake in the same slot, then cross the next boundary. Verify the manual choice holds only until the boundary. Lock or run on low battery with Smart backlight enabled and confirm wake does not relight the keyboard until suppression ends.
- On EC-only models (`HBB-WX9`): confirm Keyboard page shows the F3 hardware notice and Home tile / tray submenu are hidden.

## 6. Charger, Sleep & Battery

- Switch charge limit presets (**Home**, **Office**, **Travel**, **Off**) and verify **Charge to 100% once**.
- Unplug and replug charger: verify Home wattage, ETA, and charger wattage update, and Performance/Hunter status reflects AC/battery state.
- Put laptop to sleep and wake: verify charge limit, keyboard light, and Goodix touchpad settings survive resume.
- Click **Battery report**: verify HTML report generates and opens in browser.

## 7. Display, Sound, Graphics & Cooling

- Switch refresh rates, **Auto** (AC vs battery), **Skip in fullscreen**, **Eye Care presets**, external monitor **DDC/CI brightness**, and `Fn+R` (if supported).
- On iGPU models with Intel `ControlLib.dll`: test Color Mode switching; test custom `.icc`/`.icm` profile or Shadow Boost.
- On **Sound**: test switching/cycling audio outputs, Spatial/Stereo speakers, and Realtek mic scenes (when supported).
- On NVIDIA dGPU models: verify passive `Sleeping` vs live NVML telemetry, NVAPI FPS limit / power mode, and GPU MUX status.
- On supported cooling models: test Full-speed fan, custom curve presets, Fan noise diagnostics, and Fan dust cleaning.

## 8. Metrics, Windows, Settings & Efficiency

- On **Metrics**: click **Start**, verify smooth chart updates (`1s–30s`), compact vs wide layout, `<1 ms` hover tooltips, `0` continuity across dGPU sleep without waking it, CSV log flush/clear, and HWiNFO64 registry toggle; verify `0%` background overhead when **Stopped**.
- Switch Light / Dark theme, Mica / Acrylic / None backdrop, and `EN` / `RU` / `ZH` languages.
- Test both WinUI and Classic Win32 tray menus and the 3-way `ComboBox` placement (*Main / More / Hidden*).
- With both menu styles, change a charge preset and close the main window before it finishes. Right-click during the write and again after completion. The menu must open without waiting and show the applied preset on the next open. Repeat from the tray with the window closed; cancel an elevation prompt and check that the previous selection remains.
- Close main window to tray, wait 10 seconds, check Task Manager: process shows **Efficiency mode** (green leaf on Windows 11), `0%` CPU, and low working set.
- Re-open main window: verify Efficiency mode turns off immediately and UI feels snappy.
- Test **Settings -> Backup / Restore**, **Copy diagnostics**, and **Check again** (GitHub release check + 1-click updater).

## 9. Drivers

- Open **Drivers**: verify catalog loads, download progress bar & percentage update cleanly, `.zip` (including nested archives) extracts automatically, confirmation card shows digital signature / BIOS warning or `.inf` count before install, and driver backup / `.inf` restore complete cleanly.

## 10. Uninstall

- Run **Settings -> Uninstall** (or Windows **Apps -> H-Super**):
  - `C:\Program Files\HSuper` is removed.
  - Task Scheduler task `HSuper`, Start menu shortcut, and Uninstall registry entry are removed.
  - Disabled OEM services are re-enabled.
  - If **Keep my settings** was off, `HKCU\Software\HSuper` is deleted.
