# Third-Party Notices

**H-Super** is licensed under the GNU General Public License v3.0 (see [LICENSE](LICENSE)).
It statically links the following open-source Rust crates (listed in `Cargo.toml` / `Cargo.lock`):

| Crate | License | Purpose |
| --- | --- | --- |
| [`windows`](https://crates.io/crates/windows) | MIT OR Apache-2.0 | Official Microsoft Win32, COM, WMI, Direct2D, DirectWrite, DXGI, and WinHTTP bindings |
| [`windows-reactor`](https://crates.io/crates/windows-reactor) | MIT OR Apache-2.0 | Declarative native Windows UI framework (WinUI 3 / Mica / Acrylic / Tray) |
| [`serde`](https://crates.io/crates/serde) & [`serde_json`](https://crates.io/crates/serde_json) | MIT OR Apache-2.0 | Serialization for settings snapshots, i18n JSON tables, and update/driver catalogs |
| [`chrono`](https://crates.io/crates/chrono) | MIT OR Apache-2.0 | Local timestamps for logging, schedules, and diagnostics |
| [`embed-resource`](https://crates.io/crates/embed-resource) | MIT | Build-time embedding of `app.rc`, `app.manifest`, icon, and `VS_VERSION_INFO` |

## Inspiration & Acknowledgments

- **[art14-helper](https://github.com/hrach-gevorgyan/art14-helper)** by `hrach-gevorgyan` (GPL-3.0) — original HONOR MagicBook ACPI-WMI / Goodix HID research and UX concept.
- **[G-Helper](https://github.com/seerge/g-helper)** by `seerge` (GPL-3.0) — lightweight single-executable OEM control center philosophy and naming inspiration.

## Runtime OS / Driver Interfaces

At runtime, H-Super dynamically calls standard Windows DLLs (`kernel32.dll`, `user32.dll`, `iphlpapi.dll`, `d2d1.dll`, `dwrite.dll`, `winhttp.dll`, `powrprof.dll`, etc.) and optional vendor user-mode libraries already installed by your graphics driver (`nvapi64.dll`, `nvml.dll`, Intel `ControlLib.dll`). None of these vendor DLLs are bundled with H-Super.
