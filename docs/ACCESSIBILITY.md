# Accessibility

**H-Super** is designed to work cleanly with keyboard navigation, screen readers, high-DPI displays, and reduced-transparency preferences on Windows 10 and 11.

## What works

- **Native WinUI 3 controls & UI Automation**: Navigation items, toggles, buttons, combo boxes, sliders, and info bars use standard Windows controls via `windows-reactor`, exposing native UI Automation trees for Narrator, NVDA, and JAWS.
- **Full keyboard access**: All pages, cards, toggles, and setup wizard actions can be operated with `Tab`, `Shift+Tab`, arrow keys, `Space`, and `Enter`.
- **Classic tray menu option**: In **Settings**, you can switch the tray menu between the modern WinUI menu and the classic Win32 context menu, which screen readers and keyboard-only users can navigate reliably with standard Windows menu shortcuts.
- **Per-Monitor DPI V2 scaling**: Declared in `app.manifest`. Both the main window, setup wizard (with scrollable content on small/high-DPI screens), and Direct2D OSD popups scale sharply from 100% to 250% DPI without overlapping text.
- **Theme & contrast**: Follows Windows Light/Dark mode (or manual override) and supports **Mica**, **Acrylic**, or **None** (solid background) for users who prefer reduced transparency.
- **Non-intrusive OSD popups**: Click-through (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`), never steal keyboard focus from the active window, and dismiss automatically.

## Known gaps

- **Direct2D OSD popups** are visual overlays and do not currently raise live UI Automation announcements for screen readers (for example, when toggling F7/F8/F9).
- **Custom fan curve editor** currently relies on mouse/slider adjustments and preset selection rather than a dedicated numeric table entry for each temperature point.
- **Clipboard sidebar** is rendered with custom Direct2D drawing and primarily targets mouse/click selection alongside keyboard close (`Esc`).

## Planned

- Expose optional UI Automation / Narrator announcements for OSD state changes.
- Add full keyboard navigation (`Up`/`Down`/`Enter`) inside the Clipboard history sidebar.
- Respect Windows' `SPI_GETCLIENTAREAANIMATION` setting to disable OSD fade animations when system animations are turned off.

## Reporting a barrier

If you run into an accessibility issue — missing focus ring, unreadable contrast, clipped text at high DPI, or screen-reader confusion — please open an issue at [gregsuper/H-Super/issues](https://github.com/gregsuper/H-Super/issues) with your Windows version, DPI scale, and assistive technology.
