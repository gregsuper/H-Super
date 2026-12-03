# Contributing to H-Super

Thank you for helping improve **H-Super**!

## Reporting a bug

1. Open **H-Super -> Settings -> Copy diagnostics** (copies model, BIOS/driver versions, settings, and log tail — no serial numbers).
2. Optionally run `HSuper.exe --self-test` in PowerShell to check WMI, battery, display, Direct2D, and Wi-Fi.
3. Open a [Bug Report](https://github.com/gregsuper/H-Super/issues/new/choose) with your laptop model, BIOS version, H-Super version, steps to reproduce, and diagnostics.

## Suggesting a feature or new laptop model

Open a [Feature Request](https://github.com/gregsuper/H-Super/issues/new/choose). If your laptop has a feature in HONOR/HUAWEI PC Manager that H-Super doesn't support yet, mention the exact model name, BIOS version, and how the feature behaves in the OEM app.

## Building

Prerequisites:
- Windows 10 / 11 (x64)
- Stable Rust toolchain (`x86_64-pc-windows-msvc`)
- Visual Studio Build Tools ("Desktop development with C++" + Windows SDK)

```powershell
# Run all unit tests (includes i18n key/placeholder parity and ABI checks)
cargo test

# Build release binary -> target\release\HSuper.exe
cargo build --release

# Run live non-destructive self-test
.\target\release\HSuper.exe --self-test
```

## Making a change

- Keep PRs focused on one topic and explain what hardware you tested on.
- Run `cargo test` and `cargo build --release` and ensure **zero compiler warnings**.
- Add unit tests for pure logic, parsers, encoders, and FFI struct layouts.
- When adding or editing user-visible strings (`t("...")` or `tf("...", &[...])`), update both `assets/i18n/ru.json` and `assets/i18n/zh.json`. The unit test `all_t_and_tf_keys_in_src_exist_in_ru_and_zh` enforces full parity automatically.
- Before a release or after touching hardware code, walk through [docs/HARDWARE_TEST.md](../docs/HARDWARE_TEST.md).

## Releasing

Releases are built and published automatically by [`.github/workflows/build.yml`](workflows/build.yml):

1. Bump the version in `Cargo.toml` and `app.rc` (`FILEVERSION`, `PRODUCTVERSION`, `FileVersion`, `ProductVersion`).
2. Update `CHANGELOG.md`.
3. Run `cargo test`, `cargo build --release`, and `.\target\release\HSuper.exe --self-test`.
4. Commit, tag, and push:
   ```powershell
   git tag v1.x.y
   git push origin main --tags
   ```
   GitHub Actions will run tests, build `HSuper.exe`, compute `SHA256SUMS.txt`, and publish the GitHub Release.

## Rules the app follows

- **Pure Rust, single exe, tiny footprint:** no runtime frameworks (.NET/Electron/WebView2), no background Windows services, no heavy dependencies.
- **No external process spawning on hot paths:** prefer native Win32/WMI/IOCTL/IPHelper/Direct2D APIs over `powershell.exe` or `cmd.exe`.
- **Probe, don't assume:** BIOS capabilities vary widely across 2019–2026 HONOR and HUAWEI models. Probe support at runtime and gracefully hide or dim unsupported features.
- **Respect privacy and user control:** zero telemetry, no silent downloads, no bundled OEM binaries, and never touch unrelated services (`HiSuite`, Windows `hns`).

## License

By contributing to H-Super, you agree that your contributions will be licensed under the [GNU General Public License v3.0](../LICENSE).
