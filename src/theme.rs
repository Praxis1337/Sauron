//! macOS-inspired look: system colors, grouped lists, push buttons and switches.
use iced::{
    widget::{button, container, progress_bar, scrollable, slider, text_input},
    Background, Border, Color, Theme,
};
use sauron::config::ThemeMode;

/// Interface font: Apple's SF Pro when it is installed (it can't be bundled),
/// otherwise the bundled Fira Sans.
static UI_FAMILY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn choose_fonts() -> &'static str {
    UI_FAMILY.get_or_init(|| {
        let installed = |family: &str| {
            sauron::tools::command("fc-list")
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

static SERIF_FAMILY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The serif for page headings: the first one installed.
pub fn serif_font() -> iced::Font {
    iced::Font::with_name(SERIF_FAMILY.get_or_init(|| {
        for candidate in ["Newsreader", "Source Serif 4", "Liberation Serif"] {
            let found = sauron::tools::command("fc-list")
                .args(["-q", candidate])
                .status()
                .is_ok_and(|s| s.success());
            if found {
                return candidate;
            }
        }
        "DejaVu Serif"
    }))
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

/// `c` at `a` of its opacity: a colour already fading out (see
/// [`Colors::faded`]) fades on.
pub fn alpha(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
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
    /// The one raised surface: cards, tiles, menus.
    pub card: Color,
    /// The 1px warm border on every card and tile.
    pub card_edge: Color,
    /// A group inside a card, and the Notes paper.
    pub card_inset: Color,
    /// Chips, pills and small wells.
    pub chip: Color,
    pub sidebar: Color,
    pub sidebar_edge: Color,
    /// The selected page, note or row.
    pub nav_selected: Color,
    /// The pill that slides under the chosen segment.
    pub segment_pill: Color,
    /// A push button's soft fill.
    pub control_fill: Color,
    /// Tooltips, chart labels and the side tips (dark in both themes).
    pub tooltip: Color,
    pub tooltip_edge: Color,
    pub tooltip_text: Color,
}

/// The chosen accent, shared by every window of this process.
static ACCENT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Use `accent` from now on.
pub fn set_accent(accent: sauron::config::Accent) {
    let i = sauron::config::Accent::ALL
        .iter()
        .position(|a| *a == accent)
        .unwrap_or(0);
    ACCENT.store(i as u8, std::sync::atomic::Ordering::Relaxed);
}

pub fn accent() -> sauron::config::Accent {
    let i = ACCENT.load(std::sync::atomic::Ordering::Relaxed) as usize;
    sauron::config::Accent::ALL
        .get(i)
        .copied()
        .unwrap_or_default()
}

/// An accent's colour for dark and light mode: white text stays readable
/// on both.
pub fn accent_colors(accent: sauron::config::Accent) -> (u32, u32) {
    use sauron::config::Accent;
    match accent {
        Accent::Clay => (0xd97757, 0xc96442),
        Accent::Blue => (0x4a8cf0, 0x2f6fd6),
        Accent::Green => (0x4fa66a, 0x3f8a57),
        Accent::Purple => (0x9a7ff0, 0x7a5bd6),
        Accent::Pink => (0xe0679a, 0xc2457a),
        Accent::Graphite => (0x6b6962, 0x4a4945),
    }
}

impl Colors {
    /// The same colours at `t` of their opacity, for something fading out
    /// as a whole (iced has no opacity for a whole widget).
    pub fn faded(self, t: f32) -> Self {
        let t = t.clamp(0., 1.);
        let f = |c: Color| Color { a: c.a * t, ..c };
        Self {
            dark: self.dark,
            window: f(self.window),
            group: f(self.group),
            separator: f(self.separator),
            text: f(self.text),
            secondary: f(self.secondary),
            tertiary: f(self.tertiary),
            accent: f(self.accent),
            danger: f(self.danger),
            success: f(self.success),
            warning: f(self.warning),
            control_edge: f(self.control_edge),
            track: f(self.track),
            field: f(self.field),
            field_edge: f(self.field_edge),
            card: f(self.card),
            card_edge: f(self.card_edge),
            card_inset: f(self.card_inset),
            chip: f(self.chip),
            sidebar: f(self.sidebar),
            sidebar_edge: f(self.sidebar_edge),
            nav_selected: f(self.nav_selected),
            segment_pill: f(self.segment_pill),
            control_fill: f(self.control_fill),
            tooltip: f(self.tooltip),
            tooltip_edge: f(self.tooltip_edge),
            tooltip_text: f(self.tooltip_text),
        }
    }

    /// Undoes [`Colors::faded`]: how it all looks when it's whole again.
    pub fn whole(self) -> Self {
        match self.window.a {
            a if a >= 1. || a <= 0. => self,
            _ => Self::new(if self.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }),
        }
    }

    pub fn new(mode: ThemeMode) -> Self {
        let dark = mode == ThemeMode::Dark;
        let c = |d, l| rgb(if dark { d } else { l });
        Self {
            dark,
            window: c(0x262624, 0xf7f5ee),
            group: c(0x30302e, 0xffffff),
            separator: c(0x3a3936, 0xece7dc),
            text: c(0xf5f4ef, 0x26241f),
            secondary: c(0xa6a39a, 0x6a6458),
            tertiary: c(0x7d7a72, 0x8a8475),
            accent: {
                let (d, l) = accent_colors(accent());
                c(d, l)
            },
            danger: c(0xff7a6b, 0xb42318),
            success: c(0x6fbf7f, 0x4f9a62),
            warning: c(0xe0a050, 0xa85d00),
            control_edge: c(0x4a4945, 0xddd8ca),
            track: c(0x3a3936, 0xe6e1d5),
            field: c(0x1f1e1d, 0xffffff),
            field_edge: c(0x4a4945, 0xddd8ca),
            card: c(0x30302e, 0xffffff),
            card_edge: c(0x3a3936, 0xe8e3d7),
            card_inset: c(0x2a2a28, 0xfbfaf6),
            chip: c(0x3a3936, 0xf3efe5),
            sidebar: c(0x1f1e1d, 0xefece3),
            sidebar_edge: c(0x33322f, 0xe3dfd3),
            nav_selected: c(0x3a3936, 0xe3dfd2),
            segment_pill: c(0x4a4945, 0xffffff),
            control_fill: c(0x30302e, 0xfaf8f2),
            tooltip: c(0x1f1e1c, 0x26241f),
            tooltip_edge: c(0x4a4945, 0x3a3834),
            tooltip_text: c(0xf5f4ef, 0xf5f4ef),
        }
    }
    /// The red behind white words. [`Colors::danger`] is for red words: in
    /// the dark theme it's too light to read white on.
    pub fn danger_fill(&self) -> Color {
        rgb(if self.dark { 0xc2412f } else { 0xb42318 })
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
    /// A section in the Settings list; `true` while it is shown.
    Nav(bool),
    /// A large status button on the Monitor page; `true` when it needs a look.
    Tile(bool),
}

fn button_active(k: Colors, kind: Btn) -> button::Style {
    // Warm, quiet buttons: soft fills with a thin border, round ends.
    let soft = if k.dark { rgb(0x30302e) } else { rgb(0xfaf8f2) };
    let (bg, fg, edge, border_w, radius) = match kind {
        Btn::Push => (Some(soft), k.text, k.control_edge, 1., 999.),
        Btn::Primary => (Some(k.accent), Color::WHITE, k.accent, 1., 999.),
        Btn::Destructive => (
            Some(k.danger_fill()),
            Color::WHITE,
            k.danger_fill(),
            1.,
            999.,
        ),
        Btn::Card(true) => (
            Some(if k.dark { rgb(0x3a3936) } else { Color::WHITE }),
            k.text,
            k.accent,
            1.5,
            14.,
        ),
        Btn::Card(false) => (
            Some(if k.dark { rgb(0x30302e) } else { Color::WHITE }),
            k.text,
            if k.dark { rgb(0x3a3936) } else { rgb(0xe8e3d7) },
            1.,
            14.,
        ),
        Btn::Tile(alert) => (
            Some(match (alert, k.dark) {
                (true, false) => mix(Color::WHITE, k.accent, 0.07),
                (true, true) => mix(rgb(0x30302e), k.accent, 0.12),
                (false, false) => Color::WHITE,
                (false, true) => rgb(0x30302e),
            }),
            k.text,
            match (alert, k.dark) {
                (true, false) => mix(Color::WHITE, k.accent, 0.32),
                (true, true) => mix(rgb(0x3a3936), k.accent, 0.4),
                (false, false) => rgb(0xe8e3d7),
                (false, true) => rgb(0x3a3936),
            },
            1.,
            16.,
        ),
        Btn::AddRow => (None, k.secondary, k.control_edge, 1., 14.),
        Btn::Plain => (None, k.secondary, Color::TRANSPARENT, 0., 8.),
        Btn::Light(c) => (
            Some(c),
            alpha(Color::BLACK, 0.55),
            alpha(Color::BLACK, 0.12),
            1.,
            6.,
        ),
        Btn::Nav(true) => (
            Some(if k.dark { rgb(0x3a3936) } else { rgb(0xe3dfd2) }),
            k.text,
            Color::TRANSPARENT,
            0.,
            9.,
        ),
        Btn::Nav(false) => (None, k.secondary, Color::TRANSPARENT, 0., 9.),
    };
    // Flat: no shadows.
    let shadow = iced::Shadow::default();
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

/// A solid button's colour while it's pointed at: clearly deeper, and white
/// reads better on it. Graphite is nearly black already, so it lightens.
fn solid_hover(dark: bool, accent: sauron::config::Accent, fill: Color) -> Color {
    let (to, by) = match (accent, dark) {
        (sauron::config::Accent::Graphite, true) => (Color::WHITE, 0.09),
        (sauron::config::Accent::Graphite, false) => (Color::WHITE, 0.12),
        (_, true) => (Color::BLACK, 0.21),
        (_, false) => (Color::BLACK, RED_HOVER),
    };
    mix(fill, to, by)
}

/// How much deeper red gets while it's pointed at, in both themes.
const RED_HOVER: f32 = 0.14;

fn button_hovered(k: Colors, kind: Btn) -> button::Style {
    let mut a = button_active(k, kind);
    let shade = if k.dark { Color::WHITE } else { Color::BLACK };
    a.background = Some(
        match (kind, a.background) {
            (Btn::Nav(false), _) => alpha(shade, if k.dark { 0.05 } else { 0.04 }),
            (Btn::Nav(true), Some(Background::Color(c))) => {
                mix(c, shade, if k.dark { 0.02 } else { 0.015 })
            }
            (Btn::Primary, Some(Background::Color(c))) => solid_hover(k.dark, accent(), c),
            (Btn::Destructive, Some(Background::Color(c))) => mix(c, Color::BLACK, RED_HOVER),
            (Btn::AddRow, _) => alpha(shade, 0.03),
            (_, Some(Background::Color(c))) => mix(c, shade, if k.dark { 0.05 } else { 0.03 }),
            _ => Color::TRANSPARENT,
        }
        .into(),
    );
    if matches!(kind, Btn::Plain | Btn::Nav(false)) {
        a.text_color = k.text;
    }
    solid_edge(&mut a, kind);
    a
}

/// A solid button's edge is its own colour, or it would show as a ring.
fn solid_edge(a: &mut button::Style, kind: Btn) {
    if let (Btn::Primary | Btn::Destructive, Some(Background::Color(c))) = (kind, a.background) {
        a.border.color = c;
    }
}

/// A button style for `kind`, in every state.
pub fn button_paint(
    k: Colors,
    kind: Btn,
) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
    // On something fading, it fades with it: its own colours too.
    let left = k.window.a;
    let k = k.whole();
    move |_, status| {
        let mut style = button_in(k, kind, status);
        if left < 1. {
            if let Some(Background::Color(c)) = style.background {
                style.background = Some(alpha(c, left).into());
            }
            style.text_color = alpha(style.text_color, left);
            style.border.color = alpha(style.border.color, left);
        }
        style
    }
}

fn button_in(k: Colors, kind: Btn, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => button_active(k, kind),
        button::Status::Hovered => button_hovered(k, kind),
        // Only words or an icon: there's nothing behind them to press in.
        button::Status::Pressed if matches!(kind, Btn::Plain) => button_hovered(k, kind),
        button::Status::Pressed => {
            let mut a = button_hovered(k, kind);
            if let Some(Background::Color(c)) = a.background {
                a.background = Some(mix(c, Color::BLACK, 0.1).into());
            }
            solid_edge(&mut a, kind);
            a
        }
        // A solid one goes a quiet grey, the same for every colour, and its
        // words can still be read.
        button::Status::Disabled if matches!(kind, Btn::Primary | Btn::Destructive) => {
            let mut a = button_active(k, kind);
            a.background = Some(k.separator.into());
            a.text_color = k.secondary;
            a.border.color = Color::TRANSPARENT;
            a
        }
        button::Status::Disabled => {
            let mut a = button_active(k, kind);
            a.text_color = alpha(a.text_color, 0.4);
            if let Some(Background::Color(c)) = a.background {
                a.background = Some(alpha(c, 0.5).into());
            }
            // The edge goes with the rest, or it stays as a bright ring.
            a.border.color = alpha(a.border.color, 0.5);
            a
        }
    }
}

pub fn entry_paint(k: Colors) -> impl Fn(&Theme, text_input::Status) -> text_input::Style + Copy {
    move |_, status| {
        let mut a = text_input::Style {
            background: alpha(k.field, if k.dark { 0.55 } else { 0.8 }).into(),
            border: Border {
                color: k.field_edge,
                width: 1.,
                radius: 12.into(),
            },
            icon: k.secondary,
            placeholder: k.tertiary,
            value: k.text,
            selection: alpha(k.accent, 0.35),
        };
        if let text_input::Status::Focused { .. } = status {
            a.border.color = alpha(k.accent, 0.65);
            a.border.width = 1.5;
        }
        a
    }
}

/// Where a page's or a list's scrollbar sits: slim, and a little in from
/// the edge, clear of the card's round corners. Painted by [`rail`].
pub fn slim() -> scrollable::Direction {
    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(6)
            .scroller_width(6)
            .margin(5),
    )
}

/// The colour of words to press: the accent, unless it's too close to the
/// background to read.
pub fn link_ink(k: Colors) -> Color {
    if k.dark && accent() == sauron::config::Accent::Graphite {
        k.text
    } else {
        k.accent
    }
}

/// Only words, to press: in the accent, or `quiet`.
pub fn link_paint(
    k: Colors,
    quiet: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
    let ink = if quiet { k.secondary } else { link_ink(k) };
    move |_, status| button::Style {
        text_color: match status {
            button::Status::Active => ink,
            button::Status::Disabled => alpha(ink, 0.4),
            _ if quiet => k.text,
            _ => alpha(ink, 0.75),
        },
        ..Default::default()
    }
}

/// Only an icon, to press: a soft round spot comes up behind it.
pub fn icon_paint(k: Colors) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
    move |_, status| {
        let (ink, spot) = match status {
            button::Status::Active => (k.secondary, 0.),
            button::Status::Hovered => (k.text, 0.1),
            button::Status::Pressed => (k.text, 0.16),
            button::Status::Disabled => (alpha(k.secondary, 0.4), 0.),
        };
        button::Style {
            background: (spot > 0.).then(|| alpha(k.text, spot).into()),
            text_color: ink,
            border: Border {
                radius: 999.into(),
                ..Border::default()
            },
            ..Default::default()
        }
    }
}

/// The one slider: the accent up to a white knob, like the switches'.
pub fn slide_paint(k: Colors) -> impl Fn(&Theme, slider::Status) -> slider::Style + Copy {
    move |_, status| slider::Style {
        rail: slider::Rail {
            backgrounds: (k.accent.into(), k.control_edge.into()),
            width: 5.,
            border: Border {
                radius: 3.into(),
                ..Border::default()
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle {
                radius: match status {
                    slider::Status::Dragged => 10.5,
                    _ => 9.,
                },
            },
            background: alpha(Color::WHITE, k.window.a).into(),
            border_width: 1.,
            border_color: alpha(Color::BLACK, 0.18 * k.window.a),
        },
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

#[cfg(test)]
mod tests {
    use super::*;
    use button::Status::{Active, Disabled, Hovered, Pressed};

    const SOLID: [Btn; 2] = [Btn::Primary, Btn::Destructive];

    fn both(check: impl Fn(Colors)) {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            check(Colors::new(mode));
        }
    }

    #[test]
    fn buttons_are_round_and_flat() {
        both(|k| {
            for kind in [Btn::Push, Btn::Primary, Btn::Destructive] {
                for status in [Active, Hovered, Pressed, Disabled] {
                    let look = button_in(k, kind, status);
                    assert_eq!(look.border.radius, 999.into());
                    assert_eq!(look.shadow, iced::Shadow::default());
                }
            }
        });
    }

    #[test]
    fn one_that_cannot_be_pressed_fades_whole() {
        both(|k| {
            for kind in [Btn::Push, Btn::AddRow] {
                let (on, off) = (button_in(k, kind, Active), button_in(k, kind, Disabled));
                assert!(off.text_color.a < on.text_color.a);
                assert!(off.border.color.a < on.border.color.a, "its edge too");
            }
        });
    }

    /// How well two colours read on each other, from 1 to 21 (WCAG).
    fn contrast(a: Color, b: Color) -> f32 {
        let light = |c: Color| c.relative_luminance() + 0.05;
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    fn back(look: button::Style) -> Color {
        match look.background {
            Some(Background::Color(c)) => c,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_solid_one_that_cannot_be_pressed_is_grey_and_readable() {
        both(|k| {
            let [main, red] = SOLID.map(|kind| button_in(k, kind, Disabled));
            assert_eq!(main, red, "the same whatever its colour");
            assert_eq!(main.border.color.a, 0., "no ring round it");
            assert!(contrast(back(main), main.text_color) >= 4.5);
        });
    }

    #[test]
    fn white_reads_on_red_and_on_what_is_pointed_at() {
        both(|k| {
            for status in [Active, Hovered, Pressed] {
                let red = button_in(k, Btn::Destructive, status);
                assert!(contrast(back(red), red.text_color) >= 4.5, "{status:?}");
            }
            for accent in sauron::config::Accent::ALL {
                let (dark, light) = accent_colors(accent);
                let rest = rgb(if k.dark { dark } else { light });
                let hover = solid_hover(k.dark, accent, rest);
                let read = contrast(hover, Color::WHITE);
                assert!(read >= 4.45, "{accent:?}: {read}");
                assert!(contrast(hover, rest) >= 1.15, "{accent:?}: can be seen");
            }
        });
    }

    #[test]
    fn a_solid_button_never_has_a_ring() {
        both(|k| {
            for kind in SOLID {
                for status in [Active, Hovered, Pressed] {
                    let look = button_in(k, kind, status);
                    assert_eq!(look.border.color, back(look));
                }
            }
        });
    }

    #[test]
    fn words_and_icons_answer_the_pointer() {
        both(|k| {
            let theme = Theme::Dark;
            for quiet in [false, true] {
                let link = |status| link_paint(k, quiet)(&theme, status);
                assert_ne!(link(Active).text_color, link(Hovered).text_color);
                assert_eq!(link(Hovered), link(Pressed), "it doesn't blink");
                assert!(link(Disabled).text_color.a < link(Active).text_color.a);
                assert!(link(Pressed).background.is_none());
            }
            let icon = |status| icon_paint(k)(&theme, status);
            assert!(icon(Active).background.is_none());
            assert!(icon(Hovered).background.is_some());
            assert_ne!(icon(Hovered).background, icon(Pressed).background);
        });
    }

    #[test]
    fn what_fades_with_its_popup_fades_whole() {
        both(|k| {
            let gone = k.faded(0.);
            let look = link_paint(gone, false)(&Theme::Dark, Hovered);
            assert_eq!(look.text_color.a, 0.);
            for status in [Hovered, Pressed] {
                let look = icon_paint(gone)(&Theme::Dark, status);
                let Some(Background::Color(spot)) = look.background else {
                    panic!("{look:?}")
                };
                assert_eq!((look.text_color.a, spot.a), (0., 0.));
            }
        });
    }
}
