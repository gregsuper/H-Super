## What and why

<!-- What does this change, and what problem does it solve? Link the issue if there is one. -->

## Testing

- [ ] `cargo test` and `cargo build --release` pass with 0 warnings
- [ ] `HSuper.exe --self-test` passes
- [ ] Logic that needs no hardware has unit tests
- [ ] Tested on a laptop (model and BIOS version: ...), or no hardware is involved

## Checklist

- [ ] No unnecessary polling timers, no `powershell.exe` on hot paths, no new network use, no bundled HONOR/HUAWEI files
- [ ] Admin rights only through `hardware::privileged`, never a UAC prompt for background work
- [ ] New UI strings added to `assets/i18n/ru.json` and `assets/i18n/zh.json`
- [ ] `README.md`, `docs/`, or `CHANGELOG.md` updated if users will notice the change
