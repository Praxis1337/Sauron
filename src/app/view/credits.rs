//! Settings › General's last group, "By Praxis Club": a row for each
//! person, with their picture, their title and a button to their GitHub.
//! Who they are, and the snow, is in `app::credits`; this lays them out.

use super::super::{
    credits::{self, Person, Snow, Title, PEOPLE},
    App, Msg,
};
use super::{widgets::*, El};
use crate::{
    icons::Icon,
    theme::{pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    font::Weight,
    gradient::Linear,
    widget::{canvas, column, container, image, row, text, text::Wrapping, Space, Stack},
    Alignment, Border, Color, Length, Radians, Theme,
};

/// Between the picture and the words.
const GAP: f32 = 12.;
/// About how wide the GitHub button is.
const BUTTON: f32 = 96.;

/// A title's words, its fill and its edge.
fn title_colours(k: Colors, look: Title) -> (Color, Color, Color) {
    let (ink, fill) = match (look, k.dark) {
        (Title::Gold, true) => (0xffd9a0, 0xffd08a),
        (Title::Gold, false) => (0x7d5200, 0xc98a1a),
        (_, true) => (0x8fbcff, 0x4a8cf0),
        (_, false) => (0x1f5fc4, 0x2f6fd6),
    };
    let (soft, edge) = if k.dark { (0.18, 0.38) } else { (0.12, 0.3) };
    let fill = rgb(fill);
    (
        rgb(ink),
        Color { a: soft, ..fill },
        Color { a: edge, ..fill },
    )
}

/// A person's title beside their name. The sponsor's has snow in it, that
/// falls while it `moves`.
fn title<'a>(k: Colors, who: &Person, moves: bool) -> El<'a> {
    if who.look != Title::Snow {
        let (ink, fill, edge) = title_colours(k, who.look);
        return container(strong(who.title, 10, ink).wrapping(Wrapping::None))
            .padding([1, 7])
            .style(crate::theme::boxed(fill, edge, 1., 999.))
            .into();
    }
    // The same word twice: under the snow it only makes room, over it
    // it's the one that's read.
    let word = |ink: Color| {
        container(
            text(who.title)
                .size(11)
                .color(ink)
                .font(ui_font(Weight::Semibold))
                .wrapping(Wrapping::None),
        )
        .padding(pad(1., 11., 2., 11.))
    };
    let winter = Linear::new(Radians(std::f32::consts::PI))
        .add_stop(0., rgb(0x4a7399))
        .add_stop(1., rgb(0x2f5078));
    let pill = word(Color::TRANSPARENT).style(move |_: &Theme| container::Style {
        background: Some(winter.into()),
        border: Border {
            color: Color {
                a: 0.4,
                ..rgb(0xd7ecff)
            },
            width: 1.,
            radius: 999.0.into(),
        },
        ..Default::default()
    });
    let falling = crate::layers::clean_canvas(
        canvas(Snow { moves })
            .width(Length::Fill)
            .height(Length::Fill),
    );
    Stack::new()
        .push(pill)
        .push(falling)
        .push(word(Color::WHITE))
        .into()
}

/// The words need this much room beside the button, for the longest name
/// and title on one line; with less, the button goes under them.
const TIGHT: f32 = 248.;

/// The room for the words on a card this wide.
fn room(width: f32, under: bool) -> f32 {
    width - 2. * credits::PAD_X - credits::FACE - GAP - if under { 0. } else { GAP + BUTTON }
}

impl App {
    /// The rows of "By Praxis Club".
    pub(super) fn credit_rows(&self, k: Colors) -> Vec<El<'_>> {
        // The snow falls only where it can be seen, in the window in front.
        let moves = !self.calm()
            && self.focused
            && self.modal.is_none()
            && self.welcome.is_none()
            && !self.palette_showing();
        // The card the rows are on is this wide, near enough.
        let width = self.settings_row_width() + 26.;
        let under = room(width, false) < TIGHT;
        PEOPLE
            .iter()
            .enumerate()
            .map(|(i, who)| credit(k, i, who, under, moves))
            .collect()
    }
}

/// One person's row: the picture, the words and the button. `under` puts
/// the button under the words, in a narrow window.
fn credit<'a>(k: Colors, i: usize, who: &'static Person, under: bool, moves: bool) -> El<'a> {
    let identity = column![
        row![strong(who.name, 14, k.text), title(k, who, moves)]
            .spacing(8)
            .align_y(Alignment::Center),
        label(who.handle, 11, k.secondary),
    ]
    .spacing(2)
    .width(Length::Fill);
    let face: El = match credits::portrait(i) {
        Some(picture) => image(picture)
            .width(credits::FACE)
            .height(credits::FACE)
            .into(),
        None => Space::new().width(credits::FACE).into(),
    };
    let github = btn(
        k,
        Btn::Push,
        Some(Icon::ExternalLink),
        "GitHub",
        Some(Msg::OpenUrl(who.url)),
    );
    let who = row![face, identity]
        .spacing(GAP)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    let body: El = if under {
        column![who, github].spacing(credits::PAD_Y).into()
    } else {
        row![who, github]
            .spacing(GAP)
            .align_y(Alignment::Center)
            .into()
    };
    container(body)
        .padding([credits::PAD_Y, credits::PAD_X])
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// About how wide a person's name and title are, side by side: a little
    /// over, so that they're never squeezed.
    fn name_and_title(who: &Person) -> f32 {
        let chars = |s: &str| s.chars().count() as f32;
        let title = match who.look {
            Title::Snow => chars(who.title) * 11. * 0.58 + 24.,
            _ => chars(who.title) * 10. * 0.58 + 16.,
        };
        chars(who.name) * 14. * 0.58 + 8. + title
    }

    #[test]
    fn the_rows_fit_the_card_they_are_on() {
        let under = |width: f32| room(width, false) < TIGHT;
        // The window as it first opens, and wider: the button beside the
        // words.
        assert!(!under(436.) && !under(700.));
        // The narrowest card there is (a 920 px window with its section
        // list): the button goes under the words.
        assert!(under(377.));
        // A name and its title always have the room to be on one line.
        let widest = PEOPLE.iter().map(name_and_title).fold(0., f32::max);
        for width in 377..900 {
            let width = width as f32;
            assert!(widest <= room(width, under(width)), "{width}");
        }
    }
}
