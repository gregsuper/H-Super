use crate::i18n::{t, tf};
use crate::maintenance::installer;
use crate::native::win32;
use crate::state::read_appearance;
use std::path::PathBuf;
use windows_reactor::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupMode {
    Install,
    Update,
    Uninstall,
}

#[derive(Clone, PartialEq)]
pub struct SetupInput {
    pub mode: SetupMode,
    pub icon_path: PathBuf,
    pub logo_path: PathBuf,
    pub on_exit: Callback<()>,
}

#[derive(Clone)]
pub enum SetupMsg {
    ToggleAutostart(bool),
    ToggleRecommended(bool),
    ToggleDisableOem(bool),
    ToggleKeepSettings(bool),
    ToggleResetCharge(bool),
    RunPrimary,
    Cancel,
    Finished(Result<(), String>),
}

pub struct SetupWindow {
    start_with_windows: bool,
    recommended: bool,
    disable_oem: bool,
    keep_settings: bool,
    reset_charge: bool,
    working: bool,
    done_message: Option<String>,
    error: Option<String>,
}

impl Drop for SetupWindow {
    fn drop(&mut self) {
        if !installer::is_installed_copy() {
            // Standalone installer process: exit immediately to avoid WinUI 3 DLL_PROCESS_DETACH crash on X-close
            unsafe {
                let _ = windows::Win32::System::Threading::TerminateProcess(
                    windows::Win32::System::Threading::GetCurrentProcess(),
                    0,
                );
            }
        } else {
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(1200));
                win32::trim_working_set();
            });
        }
    }
}

impl Component for SetupWindow {
    type Input = SetupInput;
    type Message = SetupMsg;

    fn create(input: &SetupInput, _ctx: &ComponentContext<Self>) -> Self {
        win32::set_efficiency_mode(false);
        let (start_with_windows, recommended, disable_oem) = initial_setup_flags(
            input.mode,
            crate::maintenance::autostart::is_enabled(),
            &crate::features::pc_manager_compat::read_mode(),
        );
        Self {
            start_with_windows,
            recommended,
            disable_oem,
            keep_settings: false,
            reset_charge: false,
            working: false,
            done_message: None,
            error: None,
        }
    }

    fn update(&mut self, msg: SetupMsg, ctx: &ComponentContext<Self>) {
        match msg {
            SetupMsg::ToggleAutostart(v) => self.start_with_windows = v,
            SetupMsg::ToggleRecommended(v) => self.recommended = v,
            SetupMsg::ToggleDisableOem(v) => self.disable_oem = v,
            SetupMsg::ToggleKeepSettings(v) => self.keep_settings = v,
            SetupMsg::ToggleResetCharge(v) => self.reset_charge = v,
            SetupMsg::Cancel => {
                if self.working {
                    return;
                }
                ctx.input().on_exit.call(());
            }
            SetupMsg::RunPrimary => {
                if self.working || self.done_message.is_some() {
                    return;
                }
                self.working = true;
                self.error = None;
                let mode = ctx.input().mode;
                let start = self.start_with_windows;
                let rec = self.recommended;
                let disable_oem = self.disable_oem;
                let keep = self.keep_settings;
                let reset = self.reset_charge;
                let done = ctx.completion();
                std::thread::spawn(move || {
                    let res = match mode {
                        SetupMode::Install | SetupMode::Update => {
                            let s = if start { "1" } else { "0" };
                            let r = if rec { "1" } else { "0" };
                            let d = if disable_oem { "1" } else { "0" };
                            if win32::is_elevated() {
                                installer::install_local(start, rec, disable_oem)
                            } else {
                                win32::run_elevated_self(&format!("--install {s},{r},{d}"))
                                    .and_then(|code| {
                                        if code == 0 {
                                            Ok(())
                                        } else {
                                            Err(format!(
                                                "Installer exited with code {code}. See {}",
                                                installer::install_dir()
                                                    .join("Logs/HSuper.log")
                                                    .display()
                                            ))
                                        }
                                    })
                            }
                        }
                        SetupMode::Uninstall => {
                            let k = if keep { "1" } else { "0" };
                            let r = if reset { "1" } else { "0" };
                            if win32::is_elevated() {
                                installer::uninstall_local(keep, reset)
                            } else {
                                win32::run_elevated_self(&format!("--uninstall {k},{r}")).and_then(
                                    |code| {
                                        if code == 0 {
                                            Ok(())
                                        } else {
                                            Err(format!(
                                                "Uninstaller exited with code {code}. See {}",
                                                installer::install_dir()
                                                    .join("Logs/HSuper.log")
                                                    .display()
                                            ))
                                        }
                                    },
                                )
                            }
                        }
                    };
                    let _ = done.complete(SetupMsg::Finished(res));
                });
            }
            SetupMsg::Finished(res) => {
                self.working = false;
                match res {
                    Ok(()) => {
                        let msg = match ctx.input().mode {
                            SetupMode::Install => tf(
                                "{0} is installed and running in the tray. Left-click its icon to open it; it's also in the Start menu.",
                                &["H-Super"],
                            ),
                            SetupMode::Update => tf(
                                "{0} is updated and running in the tray.",
                                &["H-Super"],
                            ),
                            SetupMode::Uninstall => tf(
                                "{0} removal is scheduled. Close this window to finish. Backups are preserved.",
                                &["H-Super"],
                            ),
                        };
                        self.done_message = Some(msg);
                    }
                    Err(e) => self.error = Some(tf("That didn't work: {0}", &[&e])),
                }
            }
        }
    }

    fn view(&self, input: &SetupInput, ctx: &mut ViewContext<Self>) -> View {
        let (_, backdrop, dark) = read_appearance();
        let secondary_brush = if dark {
            Brush::Solid(Color {
                a: 255,
                r: 0xC5,
                g: 0xC5,
                b: 0xC5,
            })
        } else {
            Brush::Solid(Color {
                a: 255,
                r: 0x5D,
                g: 0x5D,
                b: 0x5D,
            })
        };
        let tertiary_brush = if dark {
            Brush::Solid(Color {
                a: 255,
                r: 0x9A,
                g: 0x9A,
                b: 0x9A,
            })
        } else {
            Brush::Solid(Color {
                a: 255,
                r: 0x76,
                g: 0x76,
                b: 0x76,
            })
        };
        let divider_brush = if dark {
            Brush::Solid(Color {
                a: 255,
                r: 0x3A,
                g: 0x3A,
                b: 0x3A,
            })
        } else {
            Brush::Solid(Color {
                a: 255,
                r: 0xE0,
                g: 0xE0,
                b: 0xE0,
            })
        };

        let h = match input.mode {
            SetupMode::Update => 500.0,
            SetupMode::Install => 650.0,
            SetupMode::Uninstall => 500.0,
        };
        ctx.window_title(tf("{0} setup", &["H-Super"]));
        ctx.window_visuals(
            WindowVisuals::new()
                .icon(input.icon_path.to_string_lossy().as_ref())
                .backdrop(match backdrop.as_str() {
                    "acrylic" => SystemBackdrop::Acrylic,
                    "none" => SystemBackdrop::None,
                    _ => SystemBackdrop::Mica,
                })
                .theme(if dark {
                    WindowTheme::Dark
                } else {
                    WindowTheme::Light
                })
                .maximizable(false)
                .initial_placement(crate::ui::osd_window::centered_placement(560.0, h))
                .constraints(WindowConstraints {
                    min_width: Some(520.0),
                    min_height: Some(380.0),
                    ..Default::default()
                }),
        );

        let in_progress_or_done = self.working || self.done_message.is_some();

        let (title, subtitle, primary_label) = if in_progress_or_done
            && input.mode != SetupMode::Uninstall
        {
            (
                tf("Installing {0}", &["H-Super"]),
                t("This takes a few seconds."),
                t("Open"),
            )
        } else {
            match input.mode {
                SetupMode::Install => (
                    tf("Install {0}", &["H-Super"]),
                    t("Charge limit, keyboard light, touchpad, display colors and driver updates for HONOR & HUAWEI laptops."),
                    t("Install"),
                ),
                SetupMode::Update => (
                    tf("Update {0}", &["H-Super"]),
                    t("Another version is installed. Your settings stay as they are."),
                    t("Update"),
                ),
                SetupMode::Uninstall => (
                    tf("Uninstall {0}", &["H-Super"]),
                    t("Temporary profiles will be restored before removal. A one-time full charge will end."),
                    t("Uninstall"),
                ),
            }
        };

        let icon_view: View = match Image::new().source_file(&input.logo_path) {
            Ok(img) => img
                .width(40.0)
                .height(40.0)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
            Err(_) => FontIcon::new()
                .glyph("\u{E7F8}")
                .font_size(32.0)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        };

        let header = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(16.0)
            .children((
                icon_view,
                TextBlock::new()
                    .text(title)
                    .font_size(24.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .vertical_alignment(VerticalAlignment::Center),
            ));

        let mut top_items: Vec<View> = Vec::new();
        top_items.push(header.into());
        top_items.push(
            TextBlock::new()
                .text(subtitle)
                .font_size(14.0)
                .foreground(secondary_brush)
                .text_wrapping(TextWrapping::Wrap)
                .into(),
        );

        if !in_progress_or_done {
            match input.mode {
                SetupMode::Install => {
                    top_items.push(grouped_card(vec![
                        setup_toggle_row(
                            &t("Start with Windows"),
                            &t("Opens in the tray when you sign in, without a UAC prompt."),
                            self.start_with_windows,
                            true,
                            secondary_brush,
                            ctx.callback(SetupMsg::ToggleAutostart),
                        ),
                        divider(divider_brush),
                        setup_toggle_row(
                            &t("Apply recommended settings"),
                            &t("Charge limit Home, keyboard light Auto, refresh rate Auto, P3 colors with native white. All can be changed later."),
                            self.recommended,
                            true,
                            secondary_brush,
                            ctx.callback(SetupMsg::ToggleRecommended),
                        ),
                        divider(divider_brush),
                        setup_toggle_row(
                            &t("Disable PC Manager and OEM OSD services"),
                            &t("Recommended for full control. Turn off to keep Honor Connect / Huawei Share working in compatibility mode."),
                            self.disable_oem,
                            true,
                            secondary_brush,
                            ctx.callback(SetupMsg::ToggleDisableOem),
                        ),
                    ]));
                    if self.disable_oem {
                        top_items.push(
                            TextBlock::new()
                                .text(t("PC Manager and OEM OSD services will be disabled during installation. In some cases, restoring them later may require reinstalling the manufacturer's original app."))
                                .font_size(12.0)
                                .foreground(tertiary_brush)
                                .text_wrapping(TextWrapping::Wrap)
                                .into(),
                        );
                    }
                }
                SetupMode::Update => {
                    top_items.push(grouped_card(vec![setup_toggle_row(
                        &t("Disable PC Manager and OEM OSD services"),
                        &t("Recommended for full control. Turn off to keep Honor Connect / Huawei Share working in compatibility mode."),
                        self.disable_oem,
                        true,
                        secondary_brush,
                        ctx.callback(SetupMsg::ToggleDisableOem),
                    )]));
                    if self.disable_oem {
                        top_items.push(
                            TextBlock::new()
                                .text(t("PC Manager and OEM OSD services will be disabled during installation. In some cases, restoring them later may require reinstalling the manufacturer's original app."))
                                .font_size(12.0)
                                .foreground(tertiary_brush)
                                .text_wrapping(TextWrapping::Wrap)
                                .into(),
                        );
                    }
                }
                SetupMode::Uninstall => {
                    top_items.push(grouped_card(vec![
                        setup_toggle_row(
                            &t("Keep my settings"),
                            &t("Keep preferences for reinstalling. Backups and logs stay on disk either way."),
                            self.keep_settings,
                            true,
                            secondary_brush,
                            ctx.callback(SetupMsg::ToggleKeepSettings),
                        ),
                        divider(divider_brush),
                        setup_toggle_row(
                            &t("Turn off the charge limit"),
                            &t("Lets the battery charge to 100% again."),
                            self.reset_charge,
                            true,
                            secondary_brush,
                            ctx.callback(SetupMsg::ToggleResetCharge),
                        ),
                    ]));
                }
            }
        }

        if let Some(done_msg) = &self.done_message {
            top_items.push(
                TextBlock::new()
                    .text(done_msg.clone())
                    .font_size(14.0)
                    .margin(Thickness::new(0.0, 14.0, 0.0, 0.0))
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        }

        if self.working {
            top_items.push(
                ProgressBar::new()
                    .is_indeterminate(true)
                    .margin(Thickness::new(0.0, 14.0, 0.0, 0.0))
                    .into(),
            );
        }

        if let Some(err) = &self.error {
            top_items.push(
                InfoBar::new()
                    .is_open(true)
                    .is_closable(false)
                    .severity(InfoBarSeverity::Error)
                    .message(err.clone())
                    .into(),
            );
        }

        let mut bottom_items: Vec<View> = Vec::new();
        if input.mode != SetupMode::Uninstall {
            bottom_items.push(
                TextBlock::new()
                    .text(t("Unofficial tool for HONOR & HUAWEI laptops. Not made, endorsed or supported by HONOR or HUAWEI. HONOR, HUAWEI, MagicBook and MateBook are trademarks of their owners."))
                    .font_size(12.0)
                    .foreground(tertiary_brush)
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        }

        let buttons_row: View = if in_progress_or_done {
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .horizontal_alignment(HorizontalAlignment::Right)
                .children((Button::new()
                    .style(ButtonStyle::Accent)
                    .min_width(120.0)
                    .height(36.0)
                    .is_enabled(!self.working)
                    .content(t("Close"))
                    .on_click(ctx.message(SetupMsg::Cancel)),))
                .into()
        } else {
            let primary = Button::new()
                .style(ButtonStyle::Accent)
                .min_width(120.0)
                .height(36.0)
                .content(primary_label)
                .on_click(ctx.message(SetupMsg::RunPrimary));
            let cancel = Button::new()
                .min_width(120.0)
                .height(36.0)
                .content(t("Cancel"))
                .on_click(ctx.message(SetupMsg::Cancel));

            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .horizontal_alignment(HorizontalAlignment::Right)
                .spacing(12.0)
                .children((primary, cancel))
                .into()
        };

        bottom_items.push(buttons_row);

        Border::new()
            .padding(Thickness::new(32.0, 28.0, 32.0, 28.0))
            .content(
                Grid::new()
                    .rows([GridLength::Star(1.0), GridLength::Auto])
                    .row_spacing(12.0)
                    .children((
                        ScrollViewer::new()
                            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                            .grid_row(0)
                            .content(
                                StackPanel::new()
                                    .spacing(14.0)
                                    .margin(Thickness::new(0.0, 0.0, 4.0, 4.0))
                                    .children(top_items),
                            ),
                        StackPanel::new()
                            .spacing(14.0)
                            .grid_row(1)
                            .children(bottom_items),
                    )),
            )
            .into()
    }
}

fn grouped_card(children: Vec<View>) -> View {
    Border::new()
        .background(Brush::Theme(ThemeBrush::CardBackground))
        .border_brush(Brush::Theme(ThemeBrush::CardStroke))
        .border_thickness(Thickness::uniform(1.0))
        .corner_radius(8.0)
        .content(StackPanel::new().children(children))
        .into()
}

fn divider(brush: Brush) -> View {
    Border::new().height(1.0).background(brush).into()
}

fn setup_toggle_row(
    title: &str,
    secondary: &str,
    is_on: bool,
    enabled: bool,
    secondary_brush: Brush,
    on_toggled: Callback<bool>,
) -> View {
    Border::new()
        .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
        .content(
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(16.0)
                .children((
                    StackPanel::new()
                        .spacing(3.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(0)
                        .children((
                            TextBlock::new().text(title).font_size(14.0),
                            TextBlock::new()
                                .text(secondary)
                                .font_size(12.0)
                                .foreground(secondary_brush)
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                    ToggleSwitch::new()
                        .is_on(is_on)
                        .is_enabled(enabled)
                        .on_content("")
                        .off_content("")
                        .min_width(0.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .on_toggled(on_toggled)
                        .grid_column(1),
                )),
        )
        .into()
}

fn initial_setup_flags(
    mode: SetupMode,
    autostart_enabled: bool,
    compat_mode: &str,
) -> (bool, bool, bool) {
    let is_update = mode == SetupMode::Update;
    let disable_oem = if is_update {
        compat_mode == "full"
    } else {
        true
    };
    let start_with_windows = if is_update { autostart_enabled } else { true };
    (start_with_windows, !is_update, disable_oem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_install_and_update_wizard_defaults_safely() {
        // Fresh install: autostart on, recommended on, disable_oem on by default
        assert_eq!(
            initial_setup_flags(SetupMode::Install, false, "auto"),
            (true, true, true)
        );
        // Update preserves user's autostart & compatibility mode and skips recommended defaults
        assert_eq!(
            initial_setup_flags(SetupMode::Update, false, "auto"),
            (false, false, false)
        );
        assert_eq!(
            initial_setup_flags(SetupMode::Update, true, "full"),
            (true, false, true)
        );
    }
}
