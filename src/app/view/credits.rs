//! Settings › General's last group, "By Praxis Club": a row for each
//! person, with their picture, their title and a button to their GitHub.
//! How the rows arrive and glow is in `app::credits`; this lays them out.

use super::super::{
    credits::{self, Event, Moment, Person, Round, Snow, Title, PEOPLE},
    App, Msg,
};
use super::{widgets::*, El};
use crate::{
    icons::Icon,
    theme::{mix, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    font::Weight,
    gradient::Linear,
    widget::{canvas, column, container, image, row, text, text::Wrapping, Space, Stack},
    Alignment, Border, Color, ContentFit, Length, Radians, Shadow, Theme, Vector,
};
use std::time::Instant;

/// Between the picture and the words.
const GAP: f32 = 12.;
/// How much taller a row is with its button under its words.
const BUTTON_UNDER: f32 = 38.;
/// About how wide the GitHub button is.
const BUTTON: f32 = 96.;

/// `c`, as much of it as `shows`.
fn part(c: Color, shows: f32) -> Color {
    Color {
        a: c.a * shows,
        ..c
    }
}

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

/// A person's title beside their name, as much of it as `shows`. The
/// sponsor's has snow falling in it, `snow` seconds along.
fn title<'a>(k: Colors, who: &Person, shows: f32, snow: f32) -> El<'a> {
    if who.look != Title::Snow {
        let (ink, fill, edge) = title_colours(k, who.look);
        return container(strong(who.title, 10, part(ink, shows)).wrapping(Wrapping::None))
            .padding([1, 7])
            .style(crate::theme::boxed(
                part(fill, shows),
                part(edge, shows),
                1.,
                999.,
            ))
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
        .add_stop(0., part(rgb(0x4a7399), shows))
        .add_stop(1., part(rgb(0x2f5078), shows));
    let pill = word(Color::TRANSPARENT).style(move |_: &Theme| container::Style {
        background: Some(winter.into()),
        border: Border {
            color: Color {
                a: 0.4 * shows,
                ..rgb(0xd7ecff)
            },
            width: 1.,
            radius: 999.0.into(),
        },
        shadow: Shadow {
            color: Color {
                a: 0.3 * shows,
                ..rgb(0x9fd0ff)
            },
            offset: Vector::ZERO,
            blur_radius: 10.,
        },
        ..Default::default()
    });
    let falling = crate::layers::clean_canvas(
        canvas(Snow { t: snow, shows })
            .width(Length::Fill)
            .height(Length::Fill),
    );
    Stack::new()
        .push(pill)
        .push(falling)
        .push(word(part(Color::WHITE, shows)))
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
    /// The rows of "By Praxis Club", as they show now.
    pub(super) fn credit_rows(&self, k: Colors) -> Vec<El<'_>> {
        let now = Instant::now();
        let since = self.credits_since();
        let calm = self.calm();
        // The card the rows are on is this wide, near enough: the light
        // is stretched over the row it's under.
        let width = self.settings_row_width() + 26.;
        let under = room(width, false) < TIGHT;
        let height = credits::ROW + if under { BUTTON_UNDER } else { 0. };
        let last = PEOPLE.len() - 1;
        PEOPLE
            .iter()
            .enumerate()
            .map(|(i, who)| {
                let round = Round {
                    top: i == 0,
                    bottom: i == last,
                };
                let moment = self.credits.moment(i, since, now, calm);
                let light = self
                    .credits
                    .light(i, moment, (width, height), round, k.dark);
                let row = credit(k, i, who, moment, under, light);
                // Told again on each visit to the page: `since` is its key.
                crate::layers::watch(
                    row,
                    since,
                    move |shown| {
                        Msg::Credits(if shown {
                            Event::Shown(i)
                        } else {
                            Event::Hidden(i)
                        })
                    },
                    move |over| Msg::Credits(Event::Over(i, over)),
                )
            })
            .collect()
    }
}

/// One person's row: the picture, the words and the button, over the
/// light. `under` puts the button under the words, in a narrow window.
fn credit<'a>(
    k: Colors,
    i: usize,
    who: &'static Person,
    m: Moment,
    under: bool,
    light: Option<iced::widget::image::Handle>,
) -> El<'a> {
    let words = m.words();
    let name = strong(who.name, 14, part(k.text, words));
    let title = title(k, who, words, m.snow);
    let head = row![name, title].spacing(8).align_y(Alignment::Center);
    let identity = column![
        head,
        // On the light, the quieter line comes forward to stay readable.
        label(
            who.handle,
            11,
            part(mix(k.secondary, k.text, m.lift()), words),
        ),
    ]
    .spacing(2)
    .width(Length::Fill);
    // The picture has room round it for its blur, taken from the row's
    // own padding: the row is no bigger for it.
    let shows = m.picture();
    let face: El = match (shows > 0.01)
        .then(|| credits::portrait(i, m.blur()))
        .flatten()
    {
        Some(picture) => image(picture)
            .width(credits::BOX)
            .height(credits::BOX)
            .opacity(shows)
            .into(),
        None => Space::new().width(credits::BOX).height(credits::BOX).into(),
    };
    let github = btn(
        k,
        Btn::Push,
        Some(Icon::ExternalLink),
        "GitHub",
        Some(Msg::OpenUrl(who.url)),
    );
    let gap = GAP - credits::MARGIN;
    let padding = pad(0., credits::PAD_X, 0., credits::PAD_X - credits::MARGIN);
    let body: El = if under {
        let body = column![
            row![face, identity]
                .spacing(gap)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            container(github).padding(pad(0., 0., credits::PAD_Y, credits::MARGIN)),
        ]
        .padding(padding)
        .width(Length::Fill);
        body.into()
    } else {
        let body = row![
            face,
            identity,
            container(github).padding(pad(0., 0., 0., GAP - gap))
        ]
        .spacing(gap)
        .align_y(Alignment::Center)
        .padding(padding);
        body.into()
    };
    let row = Stack::new().push(body);
    // The light is stretched over the row, whatever its size turns out.
    match light {
        Some(light) => row
            .push_under(
                image(light)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Fill),
            )
            .into(),
        None => row.into(),
    }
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
