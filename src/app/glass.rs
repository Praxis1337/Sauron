//! Sauron's card styles and page headings.

use super::Msg;
use crate::theme::Colors;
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
