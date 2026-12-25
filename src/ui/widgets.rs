use windows_reactor::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct UiColors {
    pub(crate) accent: Brush,
    pub(crate) secondary: Brush,
    pub(crate) tertiary: Brush,
    pub(crate) divider: Brush,
    pub(crate) control_stroke: Brush,
}

impl UiColors {
    pub(crate) fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                accent: Brush::Solid(Color {
                    a: 255,
                    r: 0x4C,
                    g: 0xC2,
                    b: 0xFF,
                }),
                secondary: Brush::Solid(Color {
                    a: 255,
                    r: 0xC5,
                    g: 0xC5,
                    b: 0xC5,
                }),
                tertiary: Brush::Solid(Color {
                    a: 255,
                    r: 0x9A,
                    g: 0x9A,
                    b: 0x9A,
                }),
                divider: Brush::Solid(Color {
                    a: 255,
                    r: 0x3A,
                    g: 0x3A,
                    b: 0x3A,
                }),
                control_stroke: Brush::Solid(Color {
                    a: 255,
                    r: 0x9F,
                    g: 0x9F,
                    b: 0x9F,
                }),
            }
        } else {
            Self {
                accent: Brush::Solid(Color {
                    a: 255,
                    r: 0x00,
                    g: 0x5F,
                    b: 0xB8,
                }),
                secondary: Brush::Solid(Color {
                    a: 255,
                    r: 0x5D,
                    g: 0x5D,
                    b: 0x5D,
                }),
                tertiary: Brush::Solid(Color {
                    a: 255,
                    r: 0x76,
                    g: 0x76,
                    b: 0x76,
                }),
                divider: Brush::Solid(Color {
                    a: 255,
                    r: 0xE0,
                    g: 0xE0,
                    b: 0xE0,
                }),
                control_stroke: Brush::Solid(Color {
                    a: 255,
                    r: 0x87,
                    g: 0x87,
                    b: 0x87,
                }),
            }
        }
    }
}

pub(crate) fn section_title(title: &str) -> View {
    TextBlock::new()
        .text(title)
        .font_size(14.0)
        .font_weight(FontWeight::SEMI_BOLD)
        .margin(Thickness::new(0.0, 4.0, 0.0, 0.0))
        .into()
}

pub(crate) fn grouped_card(children: Vec<View>) -> View {
    Border::new()
        .background(Brush::Theme(ThemeBrush::CardBackground))
        .border_brush(Brush::Theme(ThemeBrush::CardStroke))
        .border_thickness(Thickness::uniform(1.0))
        .corner_radius(8.0)
        .content(StackPanel::new().children(children))
        .into()
}

pub(crate) fn grouped_card_with_dividers(rows: Vec<View>, c: UiColors) -> View {
    let mut children = Vec::with_capacity(rows.len() * 2);
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            children.push(Border::new().height(1.0).background(c.divider).into());
        }
        children.push(row);
    }
    grouped_card(children)
}

pub(crate) fn choice_row(
    title: &str,
    secondary: Option<&str>,
    selected: bool,
    c: UiColors,
    on_click: Callback<()>,
) -> View {
    let radio: View = if selected {
        Border::new()
            .width(18.0)
            .height(18.0)
            .corner_radius(9.0)
            .border_brush(c.accent)
            .border_thickness(Thickness::uniform(5.0))
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .into()
    } else {
        Border::new()
            .width(18.0)
            .height(18.0)
            .corner_radius(9.0)
            .border_brush(c.control_stroke)
            .border_thickness(Thickness::uniform(1.5))
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .into()
    };

    let text_col: View = if let Some(sub) = secondary {
        StackPanel::new()
            .spacing(2.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(1)
            .children((
                TextBlock::new().text(title).font_size(14.0),
                TextBlock::new()
                    .text(sub)
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        TextBlock::new()
            .text(title)
            .font_size(14.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(1)
            .into()
    };

    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .padding(Thickness::new(18.0, 13.0, 18.0, 13.0))
        .on_click(on_click)
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::Star(1.0)])
                .column_spacing(14.0)
                .children((radio, text_col)),
        )
        .into()
}

pub(crate) fn toggle_row(
    glyph: Option<&str>,
    title: &str,
    secondary: Option<&str>,
    is_on: bool,
    enabled: bool,
    c: UiColors,
    on_toggled: Callback<bool>,
) -> View {
    let text_col: View = if let Some(sub) = secondary {
        StackPanel::new()
            .spacing(2.0)
            .vertical_alignment(VerticalAlignment::Center)
            .children((
                TextBlock::new().text(title).font_size(14.0),
                TextBlock::new()
                    .text(sub)
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        TextBlock::new()
            .text(title)
            .font_size(14.0)
            .vertical_alignment(VerticalAlignment::Center)
            .into()
    };

    let left_content: View = if let Some(g) = glyph {
        Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0)])
            .column_spacing(14.0)
            .grid_column(0)
            .children((
                FontIcon::new()
                    .glyph(g)
                    .font_size(18.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(0),
                Border::new().grid_column(1).content(text_col),
            ))
            .into()
    } else {
        Border::new().grid_column(0).content(text_col).into()
    };

    Border::new()
        .padding(Thickness::new(18.0, 12.0, 18.0, 12.0))
        .content(
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(16.0)
                .children((
                    left_content,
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

pub(crate) fn action_row(
    glyph: Option<&str>,
    title: &str,
    secondary: Option<&str>,
    value: Option<&str>,
    c: UiColors,
    on_click: Callback<()>,
) -> View {
    action_row_with_chevron(glyph, title, secondary, value, "\u{E76C}", c, on_click)
}

pub(crate) fn spoiler_row(
    glyph: Option<&str>,
    title: &str,
    secondary: Option<&str>,
    value: Option<&str>,
    expanded: bool,
    c: UiColors,
    on_click: Callback<()>,
) -> View {
    action_row_with_chevron(
        glyph,
        title,
        secondary,
        value,
        if expanded { "\u{E70E}" } else { "\u{E70D}" },
        c,
        on_click,
    )
}

pub(crate) fn action_row_with_chevron(
    glyph: Option<&str>,
    title: &str,
    secondary: Option<&str>,
    value: Option<&str>,
    chevron_glyph: &str,
    c: UiColors,
    on_click: Callback<()>,
) -> View {
    let text_col: View = if let Some(sub) = secondary {
        StackPanel::new()
            .spacing(2.0)
            .vertical_alignment(VerticalAlignment::Center)
            .children((
                TextBlock::new().text(title).font_size(14.0),
                TextBlock::new()
                    .text(sub)
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        TextBlock::new()
            .text(title)
            .font_size(14.0)
            .vertical_alignment(VerticalAlignment::Center)
            .into()
    };

    let left_content: View = if let Some(g) = glyph {
        Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0)])
            .column_spacing(14.0)
            .grid_column(0)
            .children((
                FontIcon::new()
                    .glyph(g)
                    .font_size(18.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(0),
                Border::new().grid_column(1).content(text_col),
            ))
            .into()
    } else {
        Border::new().grid_column(0).content(text_col).into()
    };

    let right_content: View = if let Some(v) = value {
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(10.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(1)
            .children((
                TextBlock::new()
                    .text(v)
                    .font_size(13.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center),
                FontIcon::new()
                    .glyph(chevron_glyph)
                    .font_size(12.0)
                    .foreground(c.tertiary)
                    .vertical_alignment(VerticalAlignment::Center),
            ))
            .into()
    } else {
        FontIcon::new()
            .glyph(chevron_glyph)
            .font_size(12.0)
            .foreground(c.tertiary)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(1)
            .into()
    };

    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .padding(Thickness::new(18.0, 13.0, 18.0, 13.0))
        .on_click(on_click)
        .content(
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(12.0)
                .children((left_content, right_content)),
        )
        .into()
}

pub(crate) fn info_row(
    glyph: Option<&str>,
    title: &str,
    secondary: Option<&str>,
    value: Option<&str>,
    c: UiColors,
) -> View {
    let text_col: View = if let Some(sub) = secondary {
        StackPanel::new()
            .spacing(2.0)
            .vertical_alignment(VerticalAlignment::Center)
            .children((
                TextBlock::new()
                    .text(title)
                    .font_size(14.0)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text(sub)
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        TextBlock::new()
            .text(title)
            .font_size(14.0)
            .text_wrapping(TextWrapping::Wrap)
            .vertical_alignment(VerticalAlignment::Center)
            .into()
    };

    let left_content: View = if let Some(g) = glyph {
        Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0)])
            .column_spacing(14.0)
            .grid_column(0)
            .children((
                FontIcon::new()
                    .glyph(g)
                    .font_size(18.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(0),
                Border::new().grid_column(1).content(text_col),
            ))
            .into()
    } else {
        Border::new().grid_column(0).content(text_col).into()
    };

    let inner: View = if let Some(v) = value {
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .column_spacing(12.0)
            .children((
                left_content,
                TextBlock::new()
                    .text(v)
                    .font_size(14.0)
                    .foreground(c.secondary)
                    .vertical_alignment(VerticalAlignment::Center)
                    .grid_column(1),
            ))
            .into()
    } else {
        left_content
    };

    Border::new()
        .padding(Thickness::new(18.0, 13.0, 18.0, 13.0))
        .content(inner)
        .into()
}

pub(crate) fn combo_row(
    title: &str,
    items: Vec<String>,
    selected: Option<usize>,
    on_changed: Callback<Option<usize>>,
) -> View {
    Border::new()
        .padding(Thickness::new(18.0, 10.0, 18.0, 10.0))
        .content(
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(16.0)
                .children((
                    TextBlock::new()
                        .text(title)
                        .font_size(14.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(0),
                    ComboBox::new()
                        .min_width(120.0)
                        .items_source(items)
                        .selected_index(selected)
                        .on_selection_changed(on_changed)
                        .grid_column(1),
                )),
        )
        .into()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn quick_tile(
    glyph: &str,
    label: &str,
    value: &str,
    is_toggle: bool,
    col: i32,
    row: i32,
    c: UiColors,
    on_click: Callback<()>,
) -> View {
    let sign = if is_toggle { "\u{E8AB}" } else { "\u{E76C}" };
    Border::new()
        .background(Brush::Theme(ThemeBrush::CardBackground))
        .border_brush(Brush::Theme(ThemeBrush::CardStroke))
        .border_thickness(Thickness::uniform(1.0))
        .corner_radius(8.0)
        .grid_column(col)
        .grid_row(row)
        .content(
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .padding(Thickness::new(18.0, 14.0, 18.0, 14.0))
                .on_click(on_click)
                .content(
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(16.0)
                        .children((
                            FontIcon::new()
                                .glyph(glyph)
                                .font_size(20.0)
                                .foreground(c.accent)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(0),
                            StackPanel::new().spacing(2.0).grid_column(1).children((
                                TextBlock::new()
                                    .text(label)
                                    .font_size(13.0)
                                    .foreground(c.secondary),
                                TextBlock::new()
                                    .text(value)
                                    .font_size(15.0)
                                    .font_weight(FontWeight::SEMI_BOLD),
                            )),
                            FontIcon::new()
                                .glyph(sign)
                                .font_size(13.0)
                                .foreground(c.tertiary)
                                .vertical_alignment(VerticalAlignment::Center)
                                .grid_column(2),
                        )),
                ),
        )
        .into()
}

pub(crate) fn hw_cell(
    glyph: &str,
    title: &str,
    value: &str,
    col: i32,
    row: i32,
    c: UiColors,
) -> View {
    Border::new()
        .background(Brush::Theme(ThemeBrush::CardBackground))
        .border_brush(Brush::Theme(ThemeBrush::CardStroke))
        .border_thickness(Thickness::uniform(1.0))
        .corner_radius(8.0)
        .padding(Thickness::new(20.0, 16.0, 16.0, 16.0))
        .grid_column(col)
        .grid_row(row)
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::Star(1.0)])
                .column_spacing(14.0)
                .children((
                    FontIcon::new()
                        .glyph(glyph)
                        .font_size(18.0)
                        .foreground(c.secondary)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(0),
                    StackPanel::new().spacing(4.0).grid_column(1).children((
                        TextBlock::new()
                            .text(title)
                            .font_size(13.0)
                            .foreground(c.secondary),
                        TextBlock::new()
                            .text(value)
                            .font_size(16.0)
                            .font_weight(FontWeight::SEMI_BOLD),
                    )),
                )),
        )
        .into()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn stepper_row(
    title: &str,
    secondary: Option<&str>,
    value: &str,
    can_dec: bool,
    can_inc: bool,
    c: UiColors,
    on_dec: Callback<()>,
    on_inc: Callback<()>,
) -> View {
    let text_col: View = if let Some(sub) = secondary {
        StackPanel::new()
            .spacing(2.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .children((
                TextBlock::new().text(title).font_size(14.0),
                TextBlock::new()
                    .text(sub)
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        TextBlock::new()
            .text(title)
            .font_size(14.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .into()
    };

    let controls = StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(8.0)
        .vertical_alignment(VerticalAlignment::Center)
        .grid_column(1)
        .children((
            Button::new()
                .width(34.0)
                .height(30.0)
                .is_enabled(can_dec)
                .content("−")
                .on_click(on_dec),
            TextBlock::new()
                .text(value)
                .font_size(13.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .min_width(64.0)
                .text_alignment(TextAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center),
            Button::new()
                .width(34.0)
                .height(30.0)
                .is_enabled(can_inc)
                .content("+")
                .on_click(on_inc),
        ));

    Grid::new()
        .margin(Thickness::new(18.0, 10.0, 18.0, 10.0))
        .columns([GridLength::Star(1.0), GridLength::Auto])
        .column_spacing(12.0)
        .children((text_col, controls))
        .into()
}

pub(crate) fn dimmed_card(rows: Vec<View>, enabled: bool, c: UiColors) -> View {
    let mut children = Vec::with_capacity(rows.len() * 2);
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            children.push(Border::new().height(1.0).background(c.divider).into());
        }
        children.push(row);
    }
    Border::new()
        .background(Brush::Theme(ThemeBrush::CardBackground))
        .border_brush(Brush::Theme(ThemeBrush::CardStroke))
        .border_thickness(Thickness::uniform(1.0))
        .corner_radius(8.0)
        .opacity(if enabled { 1.0 } else { 0.45 })
        .content(StackPanel::new().children(children))
        .into()
}

pub(crate) fn button_row(
    title: &str,
    secondary: Option<&str>,
    btn_label: &str,
    enabled: bool,
    c: UiColors,
    on_click: Callback<()>,
) -> View {
    let text_col: View = if let Some(sub) = secondary {
        StackPanel::new()
            .spacing(2.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .children((
                TextBlock::new().text(title).font_size(14.0),
                TextBlock::new()
                    .text(sub)
                    .font_size(12.0)
                    .foreground(c.secondary)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        TextBlock::new()
            .text(title)
            .font_size(14.0)
            .vertical_alignment(VerticalAlignment::Center)
            .grid_column(0)
            .into()
    };

    let btn = Button::new()
        .min_width(96.0)
        .height(32.0)
        .is_enabled(enabled)
        .vertical_alignment(VerticalAlignment::Center)
        .grid_column(1)
        .content(btn_label.to_string())
        .on_click(on_click);

    Grid::new()
        .margin(Thickness::new(18.0, 11.0, 18.0, 11.0))
        .columns([GridLength::Star(1.0), GridLength::Auto])
        .column_spacing(12.0)
        .children((text_col, btn))
        .into()
}
