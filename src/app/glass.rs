//! Sauron's card styles, the floating glass of popups and the palette,
//! and page headings.

use super::Msg;
use crate::theme::{mix, Colors};
use iced::widget::container;
use iced::Color;
use iced::{Element, Theme};

/// The card look: white on the warm page (graphite in dark mode), a thin
/// warm border, no shadow.
fn card_style(k: Colors, radius: f32, tint: Option<Color>) -> container::Style {
    container::Style {
        background: Some(tint.unwrap_or(k.card).into()),
        border: iced::Border {
            color: k.card_edge,
            width: 1.,
            radius: radius.into(),
        },
        ..Default::default()
    }
}

/// `content` on a card with corners of `radius`. `tint` colours it (an
/// alert, a selection); `None` is the plain card.
pub fn panel<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    container(content)
        .style(move |_: &Theme| card_style(k, radius, tint))
        .into()
}

/// What floats over the blurred page (popups, the palette): the island's
/// glass, warm charcoal (warm white in light mode) let partly through, with
/// a thin hairline edge and a soft shadow. `tint` colours it a little (an
/// alert). Without a blurred page behind (a hidden window, a software
/// renderer) it's nearly solid, so text never sits on the sharp page.
/// It fades with `k` (as the palette does when it closes).
pub fn float_style(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    frosted: bool,
) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let fade = k.window.a;
        let (base, edge) = if k.dark {
            (
                Color::from_rgb8(31, 27, 25),
                Color::from_rgba(1., 1., 1., 0.13),
            )
        } else {
            (
                Color::from_rgb8(249, 246, 242),
                Color::from_rgba(0., 0., 0., 0.1),
            )
        };
        // The tint's alpha (0..=1) is how far the glass leans to it.
        let (base, edge) = match tint {
            Some(t) => (mix(base, Color { a: 1., ..t }, t.a), Color { a: 0.35, ..t }),
            None => (base, edge),
        };
        let through = match (frosted, k.dark) {
            (false, _) => 0.97,
            (true, true) => 0.74,
            (true, false) => 0.8,
        };
        container::Style {
            background: Some(
                Color {
                    a: through * fade,
                    ..base
                }
                .into(),
            ),
            border: iced::Border {
                color: Color {
                    a: edge.a * fade,
                    ..edge
                },
                width: 1.,
                radius: radius.into(),
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0., 0., 0., if k.dark { 0.4 } else { 0.16 } * fade),
                offset: iced::Vector::new(0., 14.),
                blur_radius: 40.,
            },
            ..Default::default()
        }
    }
}

/// `content` floating on the island's glass; see [`float_style`].
pub fn float<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    frosted: bool,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    container(content)
        .style(float_style(k, radius, tint, frosted))
        .into()
}

/// The same card, for rows and tiles.
pub fn tile<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    panel(k, radius, tint, content)
}

/// The card look as a container style, for groups inside a card: a touch
/// warmer than the card so they read as a group.
pub fn card(k: Colors, radius: f32, tint: Option<Color>) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let mut style = card_style(k, radius, tint);
        if tint.is_none() {
            style.background = Some(k.card_inset.into());
        }
        style
    }
}

/// A page heading (`Monitor`, `Vault`, `Settings`): a large serif.
pub fn title<'a>(k: Colors, label: &'static str) -> Element<'a, Msg> {
    iced::widget::text(label)
        .size(40)
        .color(k.text)
        .font(crate::theme::serif_font())
        .into()
}
