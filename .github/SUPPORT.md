# Support

Need help with **H-Super**? Check the quick steps below before opening an issue.

## Quick Troubleshooting

- **Windows SmartScreen warning when running `HSuper.exe`**:
  H-Super is an open-source application built directly on GitHub Actions without a paid code-signing certificate. Click **More info -> Run anyway**, and optionally verify the file's SHA-256 checksum against `SHA256SUMS.txt` on the [Releases](https://github.com/gregsuper/H-Super/releases) page.
- **"BIOS driver not detected" banner on Home**:
  Install the manufacturer's OSD/Hotkey WMI driver (`HnOsd` / `HwOsd`) for your laptop model. H-Super communicates with the laptop EC through that driver.
- **A feature is dimmed or hidden**:
  H-Super automatically probes your laptop's BIOS capabilities. Features your specific hardware/BIOS does not support (for example, Hunter mode on non-dGPU models, software keyboard backlight on EC-only models like `HBB-WX9`, or Color Mode when running on a discrete GPU) are dimmed or hidden on purpose.
- **Restoring HONOR / HUAWEI PC Manager**:
  Run H-Super's uninstaller from **Settings -> Apps** (or inside H-Super -> **Settings -> Uninstall**). It re-enables OEM services recorded during installation. In some cases, reinstalling the manufacturer's original PC Manager package may still be needed.

## Collecting Diagnostics

Before opening a [Bug Report](https://github.com/gregsuper/H-Super/issues/new/choose):

1. Open **H-Super -> Settings -> Copy diagnostics** (copies hardware info, versions, settings, and log tail — **no serial numbers or personal data**).
2. You can also run `HSuper.exe --self-test` in PowerShell to verify WMI, battery, display, Direct2D, and Wi-Fi checks.
3. Log files are stored at `C:\Program Files\HSuper\Logs\HSuper.log` (or `%LOCALAPPDATA%\HSuper\HSuper.log`).
