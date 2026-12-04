# Security Policy

## Supported Versions

Only the latest release on [GitHub Releases](https://github.com/gregsuper/H-Super/releases) receives security and reliability fixes.

## Privilege Model & Safety Boundaries

- **Installation location:** H-Super installs to `C:\Program Files\HSuper\HSuper.exe`, a directory writable only by administrators, and runs via a Task Scheduler entry registered for that exact path.
- **Process hardening:** applies DLL search-path hardening (`SetDefaultDllDirectories` / `SetDllDirectoryW("")`) on startup to prevent DLL sideloading from the current working directory.
- **Hardware access:** communicates with the laptop EC strictly through the manufacturer's signed ACPI/WMI driver (`root\WMI` -> `OemWMIMethod` / `OemWMIEvent`) and standard Windows user-mode APIs (`IOCTL_BATTERY_*`, `SetupAPI`/HID, `iphlpapi.dll`, `nvapi64.dll`, `nvml.dll`, Intel `ControlLib.dll`). H-Super ships **no** custom or unsigned kernel drivers.
- **Network & updates:** outbound HTTPS uses Windows `WinHTTP` with system certificate validation. Downloaded driver packages are restricted to trusted HONOR/HUAWEI domains and verified via `WinVerifyTrust` (Authenticode) before execution. H-Super never downloads or executes app updates silently; release links only open `https://` URLs in your default browser.

## Verifying Official Releases

Every official release on GitHub is built from source by GitHub Actions and includes `SHA256SUMS.txt`. You can verify your download in PowerShell:

```powershell
Get-FileHash .\HSuper.exe -Algorithm SHA256
```

Compare the output against `SHA256SUMS.txt` on the release page.

## Reporting a Vulnerability

If you discover a security vulnerability (such as privilege escalation, command injection, path traversal, or unsafe update/driver handling):

1. **Do not open a public GitHub issue.**
2. Use GitHub's **Private Vulnerability Reporting** under the **Security -> Advisories** tab at [gregsuper/H-Super](https://github.com/gregsuper/H-Super/security).
3. Provide affected version, reproduction steps, and potential impact.

We will acknowledge reports promptly and coordinate a fix before public disclosure.
