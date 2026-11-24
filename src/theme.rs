//! macOS-inspired look: system colors, grouped lists, push buttons and switches.
use beaucold::config::ThemeMode;
use iced::{
    widget::{button, container, progress_bar, scrollable, text_input, toggler},
    Background, Border, Color, Theme,
};

/// Interface font: Apple's SF Pro when it is installed (it can't be bundled),
/// otherwise the bundled Fira Sans.
static UI_FAMILY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn choose_fonts() -> &'static str {
    UI_FAMILY.get_or_init(|| {
        let installed = |family: &str| {
            beaucold::tools::command("fc-list")
                .args(["-q", family])
                .status()
                .is_ok_and(|s| s.success())
        };
        for candidate in ["SF Pro Text", "Inter", "Cantarell", "Liberation Sans"] {
            if installed(candidate) {
                return candidate;
            }
        }
        "DejaVu Sans"
    })
}

pub fn ui_font(weight: iced::font::Weight) -> iced::Font {
    iced::Font {
        weight,
        ..iced::Font::with_name(choose_fonts())
    }
}

pub fn rgb(n: u32) -> Color {
    Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

pub fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

/// Linear blend from `a` (t = 0) to `b` (t = 1).
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0., 1.);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub dark: bool,
    /// Content area behind grouped lists.
    pub window: Color,
    /// Rounded grouped-list background.
    pub group: Color,
    pub separator: Color,
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub accent: Color,
    pub danger: Color,
    pub success: Color,
    pub warning: Color,
    pub control_edge: Color,
    /// Segmented-control track.
    pub track: Color,
    pub field: Color,
    pub field_edge: Color,
}

impl Colors {
    pub fn new(mode: ThemeMode) -> Self {
        let dark = mode == ThemeMode::Dark;
        let c = |d, l| rgb(if dark { d } else { l });
        Self {
            dark,
            window: c(0x1a1829, 0xf6ebe2),
            group: c(0x28263a, 0xffffff),
            separator: c(0x3a384c, 0xe4ddd6),
            text: c(0xf5f4fa, 0x1c1712),
            secondary: c(0xa6a4b8, 0x574d44),
            tertiary: c(0x706e82, 0x7e7267),
            accent: c(0x2f7cf6, 0x1d66b5),
            danger: c(0xff453a, 0xd93025),
            success: c(0x30d158, 0x177245),
            warning: c(0xff9f0a, 0xa85d00),
            control_edge: c(0x48465a, 0xd1c8bf),
            track: c(0x323046, 0xe6ddd5),
            field: c(0x1c1a2b, 0xffffff),
            field_edge: c(0x48465a, 0xd4cbc2),
        }
    }
    /// Soft tint of a status color, used behind text of that color.
    pub fn tint(&self, c: Color) -> Color {
        alpha(c, if self.dark { 0.18 } else { 0.13 })
    }
}

/// Padding with its four sides given (top, right, bottom, left).
pub fn pad(top: f32, right: f32, bottom: f32, left: f32) -> iced::Padding {
    iced::Padding {
        top,
        right,
        bottom,
        left,
    }
}

/// A container style: background, edge and corner radius.
pub fn boxed(
    bg: Color,
    edge: Color,
    width: f32,
    radius: f32,
) -> impl Fn(&Theme) -> container::Style + Copy {
    move |_| container::Style {
        background: Some(bg.into()),
        border: Border {
            color: edge,
            width,
            radius: radius.into(),
        },
        ..Default::default()
    }
}

pub fn fill(bg: Color, radius: f32) -> impl Fn(&Theme) -> container::Style + Copy {
    boxed(bg, Color::TRANSPARENT, 0., radius)
}

#[derive(Clone, Copy)]
pub enum Btn {
    /// Standard bordered push button.
    Push,
    /// The one blue default button on a screen.
    Primary,
    Destructive,
    /// Selectable frosted row card (Vault item or Settings section).
    Card(bool),
    /// Subtle action row card ("+ Protect a browser or folder").
    AddRow,
    /// Text-only, for icon buttons and links.
    Plain,
    /// Window control circle.
    Light(Color),
    /// Segmented-control segment.
    Segment(bool),
}

/// Capsule corners: iced clamps the radius to half the height.
const PILL: f32 = 999.;

fn button_active(k: Colors, kind: Btn) -> button::Style {
    // Frosted white pills on glass, like the window controls of the panels.
    let frost = if k.dark {
        Color::from_rgba(1., 1., 1., 0.11)
    } else {
        Color::from_rgba(1., 1., 1., 0.68)
    };
    let rim = if k.dark {
        Color::from_rgba(1., 1., 1., 0.20)
    } else {
        Color::from_rgba(1., 1., 1., 0.88)
    };
    let (bg, fg, edge, border_w, radius) = match kind {
        Btn::Push => (Some(frost), k.text, rim, 1., PILL),
        Btn::Primary => (
            Some(if k.dark {
                k.accent
            } else {
                Color::from_rgba8(16, 98, 180, 0.92)
            }),
            Color::WHITE,
            alpha(Color::WHITE, if k.dark { 0.40 } else { 0.75 }),
            1.,
            PILL,
        ),
        Btn::Destructive => (
            Some(k.danger),
            Color::WHITE,
            alpha(Color::WHITE, 0.35),
            1.,
            PILL,
        ),
        Btn::Card(true) => (
            None,
            k.text,
            alpha(k.accent, if k.dark { 0.80 } else { 0.60 }),
            2.,
            16.,
        ),
        Btn::Card(false) => (
            None,
            k.text,
            if k.dark {
                Color::from_rgba(1., 1., 1., 0.14)
            } else {
                Color::from_rgba(1., 1., 1., 0.82)
            },
            1.,
            16.,
        ),
        Btn::AddRow => (
            None,
            if k.dark {
                k.text
            } else {
                mix(k.text, k.secondary, 0.35)
            },
            if k.dark {
                Color::from_rgba(1., 1., 1., 0.22)
            } else {
                alpha(k.secondary, 0.32)
            },
            1.,
            16.,
        ),
        Btn::Plain => (None, k.secondary, Color::TRANSPARENT, 0., PILL),
        Btn::Light(c) => (
            Some(c),
            alpha(Color::BLACK, 0.55),
            alpha(Color::BLACK, 0.12),
            1.,
            6.,
        ),
        Btn::Segment(true) => (
            Some(if k.dark {
                Color::from_rgba(1., 1., 1., 0.22)
            } else {
                Color::from_rgba(1., 1., 1., 0.88)
            }),
            k.text,
            if k.dark {
                Color::from_rgba(1., 1., 1., 0.28)
            } else {
                Color::from_rgba(1., 1., 1., 0.95)
            },
            1.,
            PILL,
        ),
        Btn::Segment(false) => (
            None,
            if k.dark {
                k.secondary
            } else {
                mix(k.text, k.secondary, 0.4)
            },
            Color::TRANSPARENT,
            0.,
            PILL,
        ),
    };
    // A soft lift under raised buttons; the main one glows in its colour.
    let shadow = match kind {
        Btn::Primary => iced::Shadow {
            color: alpha(k.accent, 0.36),
            offset: iced::Vector::new(0., 6.),
            blur_radius: 18.,
        },
        Btn::Push | Btn::Segment(true) => iced::Shadow {
            color: if k.dark {
                Color::from_rgba(0., 0., 0., 0.28)
            } else {
                Color::from_rgba(0.31, 0.16, 0.08, 0.09)
            },
            offset: iced::Vector::new(0., 2.),
            blur_radius: 8.,
        },
        Btn::Card(_) | Btn::AddRow => iced::Shadow::default(),
        _ => iced::Shadow::default(),
    };
    button::Style {
        background: bg.map(Background::from),
        text_color: fg,
        border: Border {
            color: edge,
            width: border_w,
            radius: radius.into(),
        },
        shadow,
        ..Default::default()
    }
}

fn button_hovered(k: Colors, kind: Btn) -> button::Style {
    let mut a = button_active(k, kind);
    let shade = if k.dark { Color::WHITE } else { Color::BLACK };
    a.background = Some(
        match (kind, a.background) {
            (Btn::Segment(false), _) => alpha(shade, 0.06),
            (Btn::Card(false) | Btn::AddRow, _) => {
                Color::from_rgba(1., 1., 1., if k.dark { 0.07 } else { 0.22 })
            }
            (Btn::Card(true), _) => Color::from_rgba(1., 1., 1., if k.dark { 0.05 } else { 0.12 }),
            (Btn::Plain, _) => Color::TRANSPARENT,
            (_, Some(Background::Color(c))) => mix(c, shade, 0.08),
            _ => Color::TRANSPARENT,
        }
        .into(),
    );
    if matches!(kind, Btn::Plain | Btn::Segment(false)) {
        a.text_color = k.text;
    }
    a
}

/// A button style for `kind`, in every state.
pub fn button_paint(
    k: Colors,
    kind: Btn,
) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
    move |_, status| match status {
        button::Status::Active => button_active(k, kind),
        button::Status::Hovered => button_hovered(k, kind),
        button::Status::Pressed => {
            let mut a = button_hovered(k, kind);
            if let Some(Background::Color(c)) = a.background {
                a.background = Some(mix(c, Color::BLACK, 0.1).into());
            }
            a
        }
        button::Status::Disabled => {
            let mut a = button_active(k, kind);
            a.text_color = alpha(a.text_color, 0.4);
            if let Some(Background::Color(c)) = a.background {
                a.background = Some(alpha(c, c.a * 0.5).into());
            }
            a
        }
    }
}

pub fn switch_paint(k: Colors) -> impl Fn(&Theme, toggler::Status) -> toggler::Style + Copy {
    move |_, status| {
        let on = match status {
            toggler::Status::Active { is_toggled }
            | toggler::Status::Hovered { is_toggled }
            | toggler::Status::Disabled { is_toggled } => is_toggled,
        };
        toggler::Style {
            background: if on { k.accent } else { k.control_edge }.into(),
            background_border_width: 0.,
            background_border_color: Color::TRANSPARENT,
            foreground: Color::WHITE.into(),
            foreground_border_width: 0.5,
            foreground_border_color: alpha(Color::BLACK, 0.12),
            text_color: None,
            border_radius: None,
            padding_ratio: 0.1,
        }
    }
}

pub fn entry_paint(k: Colors) -> impl Fn(&Theme, text_input::Status) -> text_input::Style + Copy {
    move |_, status| {
        let mut a = text_input::Style {
            background: alpha(k.field, if k.dark { 0.55 } else { 0.8 }).into(),
            border: Border {
                color: k.field_edge,
                width: 0.5,
                radius: 10.into(),
            },
            icon: k.secondary,
            placeholder: k.tertiary,
            value: k.text,
            selection: alpha(k.accent, 0.35),
        };
        if let text_input::Status::Focused { .. } = status {
            a.border.color = alpha(k.accent, 0.8);
            a.border.width = 2.;
        }
        a
    }
}

pub fn rail(k: Colors) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style + Copy {
    move |theme, status| {
        let on_rail = matches!(
            status,
            scrollable::Status::Hovered {
                is_vertical_scrollbar_hovered: true,
                ..
            } | scrollable::Status::Dragged {
                is_vertical_scrollbar_dragged: true,
                ..
            }
        );
        let rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: if on_rail {
                    k.secondary
                } else {
                    alpha(k.secondary, 0.45)
                }
                .into(),
                border: Border {
                    radius: 4.into(),
                    ..Border::default()
                },
            },
        };
        scrollable::Style {
            container: Default::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            auto_scroll: scrollable::default(theme, status).auto_scroll,
        }
    }
}

pub fn bar_paint(track: Color, bar: Color) -> impl Fn(&Theme) -> progress_bar::Style + Copy {
    move |_| progress_bar::Style {
        background: track.into(),
        bar: bar.into(),
        border: Border {
            radius: 2.into(),
            ..Border::default()
        },
    }
}
