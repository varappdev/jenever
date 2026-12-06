//! Jenever's look: a building-instructions booklet. Numbered step panels, a
//! bright blue rail, and yellow kept for the next thing to do (Launch,
//! Set up, or a step still open). It comes as a dark booklet (night-blue
//! pages) and a light one (pale blue-grey pages, white panels) and follows
//! the desktop's colour scheme.

use iced::font::Weight;
use iced::theme::Palette;
use iced::widget::{button, container, pick_list, progress_bar, scrollable, text_input};
use iced::{Background, Border, Color, Font, Theme, color};

/// The colours of one variant of the booklet.
pub struct Colors {
    pub ground: Color,
    pub panel: Color,
    pub raised: Color,
    pub raised_hover: Color,
    pub raised_pressed: Color,
    pub input: Color,
    pub edge: Color,
    pub edge_strong: Color,
    pub ink: Color,
    pub muted: Color,
    pub placeholder: Color,
    /// Finished steps' numerals and callouts.
    pub done: Color,
    pub red: Color,
    pub error_ground: Color,
    pub warning_ground: Color,
    /// The open step: its ground, edge and numeral.
    pub open_ground: Color,
    pub open_edge: Color,
    pub open_numeral: Color,
    pub open_muted: Color,
}

pub const DARK: Colors = Colors {
    ground: color!(0x0e1726),
    panel: color!(0x172235),
    raised: color!(0x1f2d44),
    raised_hover: color!(0x283a58),
    raised_pressed: color!(0x1a263a),
    input: color!(0x0a111d),
    edge: color!(0x2a3a55),
    edge_strong: color!(0x3a5078),
    ink: color!(0xf3f5f8),
    muted: color!(0x9aa8bd),
    placeholder: color!(0x8593a8),
    done: color!(0x6aa6ff),
    red: color!(0xe5323b),
    error_ground: color!(0x3a1620),
    warning_ground: color!(0x3a3110),
    open_ground: YELLOW,
    open_edge: color!(0xe6b800),
    open_numeral: YELLOW_INK,
    open_muted: color!(0x4a3f12),
};

pub const LIGHT: Colors = Colors {
    ground: color!(0xe6edf5),
    panel: color!(0xffffff),
    raised: color!(0xeef2f8),
    raised_hover: color!(0xe1e8f2),
    raised_pressed: color!(0xd3dce9),
    input: color!(0xf7f9fc),
    edge: color!(0xc9d4e3),
    edge_strong: color!(0x9fb0c8),
    ink: color!(0x151a22),
    muted: color!(0x526075),
    placeholder: color!(0x5c6a7f),
    done: color!(0x0b57c9),
    red: color!(0xd01e26),
    error_ground: color!(0xfde8e9),
    warning_ground: color!(0xfff6cc),
    open_ground: YELLOW,
    open_edge: color!(0xe6b800),
    open_numeral: YELLOW_INK,
    open_muted: color!(0x4a3f12),
};

/// The rail: the same blue in both variants, dark enough for white text.
pub const RAIL: Color = color!(0x1c64d8);
pub const YELLOW: Color = color!(0xffcd03);
pub const YELLOW_INK: Color = color!(0x14110a);
/// Status lights on the rail.
pub const GREEN: Color = color!(0x4cc38a);

/// The colours for a theme made by [`theme`].
pub fn colors(theme: &Theme) -> &'static Colors {
    if theme.extended_palette().is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// The booklet for the desktop's scheme; dark when it is unknown.
pub fn theme(dark: bool) -> Theme {
    let c = if dark { &DARK } else { &LIGHT };
    Theme::custom(
        if dark {
            "Jenever dark"
        } else {
            "Jenever light"
        },
        Palette {
            background: c.ground,
            text: c.ink,
            primary: RAIL,
            success: if dark { GREEN } else { color!(0x1a8a55) },
            warning: YELLOW,
            danger: c.red,
        },
    )
}

/// The face everything is set in; loaded from `assets/fonts`.
pub const ARCHIVO: Font = Font::with_name("Archivo");
/// Step numerals, page titles and the brand.
pub const BLACK: Font = Font {
    weight: Weight::Black,
    ..ARCHIVO
};
/// Step titles, group titles and callouts.
pub const EXTRABOLD: Font = Font {
    weight: Weight::ExtraBold,
    ..ARCHIVO
};
/// Row titles and labels.
pub const SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..ARCHIVO
};

pub const RADIUS: f32 = 6.0;

fn faded(color: Color) -> Color {
    Color {
        a: color.a * 0.4,
        ..color
    }
}

fn filled(
    status: button::Status,
    base: Color,
    hover: Color,
    pressed: Color,
    ink: Color,
) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Active => (base, ink),
        button::Status::Hovered => (hover, ink),
        button::Status::Pressed => (pressed, ink),
        button::Status::Disabled => (faded(base), faded(ink)),
    };
    button::Style {
        background: Some(background.into()),
        text_color,
        border: Border::default().rounded(RADIUS),
        ..button::Style::default()
    }
}

/// The next thing to do: Launch, Set up, or an open step's action.
pub fn next(_: &Theme, status: button::Status) -> button::Style {
    filled(
        status,
        YELLOW,
        color!(0xffd93d),
        color!(0xe6b800),
        YELLOW_INK,
    )
}

/// The open step's action: the step is already yellow, so its button is
/// ink with yellow letters.
pub fn open_action(_: &Theme, status: button::Status) -> button::Style {
    filled(
        status,
        YELLOW_INK,
        color!(0x2e2a1d),
        color!(0x000000),
        YELLOW,
    )
}

pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let c = colors(theme);
    let mut style = filled(status, c.raised, c.raised_hover, c.raised_pressed, c.ink);
    style.border = style.border.width(1.5).color(match status {
        button::Status::Disabled => faded(c.edge_strong),
        _ => c.edge_strong,
    });
    style
}

pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    let red = colors(theme).red;
    filled(
        status,
        red,
        color!(0xef4a52),
        color!(0xb3161d),
        Color::WHITE,
    )
}

pub fn text(theme: &Theme, status: button::Status) -> button::Style {
    let c = colors(theme);
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Some(c.raised.into()),
        _ => None,
    };
    button::Style {
        background,
        text_color: if status == button::Status::Disabled {
            faded(c.ink)
        } else {
            c.ink
        },
        border: Border::default().rounded(RADIUS),
        ..button::Style::default()
    }
}

/// A sidebar entry other than the current page, on the blue rail.
pub fn nav(_: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Some(
            Color {
                a: 0.16,
                ..Color::WHITE
            }
            .into(),
        ),
        _ => None,
    };
    button::Style {
        background,
        text_color: Color::WHITE,
        border: Border::default().rounded(RADIUS),
        ..button::Style::default()
    }
}

/// The current page in the sidebar: a yellow tab on the blue rail.
pub fn nav_on(_: &Theme, _: button::Status) -> button::Style {
    button::Style {
        background: Some(YELLOW.into()),
        text_color: YELLOW_INK,
        border: Border::default().rounded(RADIUS),
        ..button::Style::default()
    }
}

/// Descriptions, paths and other secondary text.
pub fn muted(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(colors(theme).muted),
    }
}

/// Secondary text inside the open step.
pub fn open_muted(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(colors(theme).open_muted),
    }
}

pub fn rail(_: &Theme) -> container::Style {
    container::Style::default().background(RAIL)
}

/// A step or a group of rows.
pub fn panel(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.panel)
        .border(Border::default().rounded(RADIUS).width(2).color(c.edge))
}

/// The step still to do: a yellow slab with dark ink.
pub fn open_step(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.open_ground)
        .color(YELLOW_INK)
        .border(
            Border::default()
                .rounded(RADIUS)
                .width(2)
                .color(c.open_edge),
        )
}

/// The rule under a group's title: a heavy line in the ink colour, as a
/// booklet sets off a section.
pub fn section_rule(theme: &Theme) -> iced::widget::rule::Style {
    rule_of(colors(theme).ink)
}

/// The rule between rows.
pub fn row_rule(theme: &Theme) -> iced::widget::rule::Style {
    rule_of(colors(theme).edge)
}

fn rule_of(color: Color) -> iced::widget::rule::Style {
    iced::widget::rule::Style {
        color,
        radius: 0.0.into(),
        fill_mode: iced::widget::rule::FillMode::Full,
        snap: true,
    }
}

/// The page's scrollbar: no rail, a thin scroller in the edge colour.
pub fn scroll(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let c = colors(theme);
    let mut style = scrollable::default(theme, status);
    let hovered = matches!(
        status,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        } | scrollable::Status::Dragged {
            is_vertical_scrollbar_dragged: true,
            ..
        }
    );
    style.vertical_rail.background = None;
    style.vertical_rail.border = Border::default();
    style.vertical_rail.scroller.background =
        Background::Color(if hovered { c.muted } else { c.edge_strong });
    style.vertical_rail.scroller.border = Border::default().rounded(999);
    style
}

/// A job in progress, above every page.
pub fn progress_card(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.panel)
        .border(Border::default().rounded(RADIUS).width(2).color(YELLOW))
}

/// A parts callout: a small outlined box naming what a step put in place.
pub fn callout(ok: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let c = colors(theme);
        let ink = if ok { c.done } else { c.muted };
        container::Style::default()
            .color(ink)
            .border(Border::default().rounded(3).width(1.5).color(ink))
    }
}

/// Code and JSON.
pub fn well(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.input)
        .border(Border::default().rounded(RADIUS).width(1).color(c.edge))
}

pub fn error_banner(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.error_ground)
        .color(c.ink)
        .border(Border::default().rounded(RADIUS).width(2).color(c.red))
}

pub fn notice(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.raised)
        .color(c.ink)
        .border(
            Border::default()
                .rounded(RADIUS)
                .width(2)
                .color(c.edge_strong),
        )
}

pub fn warning_banner(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style::default()
        .background(c.warning_ground)
        .color(c.ink)
        .border(Border::default().rounded(RADIUS).width(2).color(YELLOW))
}

/// A small filled circle in a status colour.
pub fn dot(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        container::Style::default()
            .background(color)
            .border(Border::default().rounded(999))
    }
}

pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let c = colors(theme);
    let edge = match status {
        text_input::Status::Focused { .. } => c.done,
        text_input::Status::Hovered => c.edge_strong,
        _ => c.edge,
    };
    text_input::Style {
        background: Background::Color(c.input),
        border: Border::default().rounded(RADIUS).width(1.5).color(edge),
        icon: c.muted,
        placeholder: c.placeholder,
        value: if matches!(status, text_input::Status::Disabled) {
            c.muted
        } else {
            c.ink
        },
        selection: Color { a: 0.35, ..RAIL },
    }
}

pub fn pick(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let c = colors(theme);
    let edge = match status {
        pick_list::Status::Opened { .. } => c.done,
        pick_list::Status::Hovered => c.edge_strong,
        _ => c.edge,
    };
    pick_list::Style {
        text_color: c.ink,
        placeholder_color: c.muted,
        handle_color: c.ink,
        background: Background::Color(c.input),
        border: Border::default().rounded(RADIUS).width(1.5).color(edge),
    }
}

pub fn progress(theme: &Theme) -> progress_bar::Style {
    progress_bar::Style {
        background: Background::Color(colors(theme).edge),
        bar: Background::Color(YELLOW),
        border: Border::default().rounded(3),
    }
}
