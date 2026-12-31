//! Settings › Island's preview: GNOME's top bar over the wallpaper, with
//! the island as the row under the pointer (or the switch just flipped)
//! makes it. The island itself is drawn by its own painter
//! (`desktop_clock::preview`), so the preview shows what the island would.
//! Its numbers and names are examples; the clock is the real one.

use super::super::{
    desktop_clock::{docked_height, island_picture, AskKind, Doing, Scene},
    glass,
    types::IslandRow,
    welcome, App,
};
use super::El;
use crate::{
    icons::{icon, Icon},
    theme::{alpha, pad, ui_font, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{container, image, row, text, Space, Stack},
    Alignment, Color, Length, Theme,
};
use sauron::config::{ThemeMode, TimerShows};

/// The preview's height: room for what the island asks (its tallest
/// shape) under the top bar, above the line that says what it is.
const DESK_H: f32 = 180.;
/// The top bar's height.
pub(super) const BAR_H: i32 = 26;
/// How far under the top bar a floating island sits.
const FLOATS: f32 = 6.;
/// Kept free at each side of the island.
const SIDES: f32 = 6.;
/// The preview's corners.
pub(super) const CORNER: f32 = 14.;

/// GNOME's top bar is dark whatever the theme: its labels are light.
const BAR_INK: Color = Color::from_rgb(0.96, 0.955, 0.937);

/// Whether GNOME's own clock shows in its top bar: only a docked island
/// sits over it. Off, or floating under the bar, it leaves the clock be.
fn gnome_clock_shows(island_on: bool, docked: bool) -> bool {
    !(island_on && docked)
}

/// GNOME's top bar, its corners as round as the picture's under it, with
/// `left` at its start and `middle` where its clock is, `there` as much as they are.
pub(super) fn top_bar<'a>(left: &'static str, middle: Option<El<'a>>, there: f32) -> El<'a> {
    let ends = row![
        text(left).size(11).color(alpha(BAR_INK, 0.8 * there)),
        Space::new().width(Length::Fill),
        icon(Icon::Power, 12).color(alpha(BAR_INK, 0.8 * there)),
    ]
    .align_y(Alignment::Center);
    let bar = container(ends)
        .width(Length::Fill)
        .height(BAR_H as f32)
        .padding([0, 12])
        .align_y(alignment::Vertical::Center)
        .style(move |_: &Theme| container::Style {
            background: Some(Color::from_rgba(0., 0., 0., 0.6 * there).into()),
            border: iced::Border {
                radius: iced::border::Radius {
                    top_left: CORNER,
                    top_right: CORNER,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        });
    let middle = middle.map(|m| {
        container(m)
            .width(Length::Fill)
            .height(BAR_H as f32)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
    });
    Stack::new().push(bar).push(middle).into()
}

impl App {
    /// The preview: the wallpaper, GNOME's top bar, the island as the row
    /// picked makes it, and a line saying what that is.
    pub(super) fn island_preview(&self, k: Colors) -> El<'_> {
        let (row, since_when) = self.island_preview;
        let p = self.c.desktop_clock;
        let (doing, says) = self.island_doing(row);
        let desk = image(
            self.island_desk
                .picture
                .clone()
                .unwrap_or_else(welcome::still),
        )
        .width(Length::Fill)
        .height(DESK_H)
        .content_fit(iced::ContentFit::Cover)
        .border_radius(CORNER);
        let wall = chrono::Local::now();
        let gnome_s = gnome_clock_shows(doing.is_some(), p.docked).then(|| {
            text(self.island_desk.clock.format(wall))
                .size(12)
                .color(BAR_INK)
                .font(ui_font(Weight::Medium))
                .into()
        });
        let mut layers = Stack::new()
            .push(desk)
            .push(top_bar("Activities", gnome_s, 1.));
        let island = doing.and_then(|doing| {
            let scene = Scene {
                prefs: p,
                light: self.appearance() == ThemeMode::Light,
                accent: self.c.accent,
                clock: self.island_desk.clock,
                bar: BAR_H,
                doing,
                eyes: self.island_eyes(),
                frost: self.island_desk.frost.clone(),
            };
            let moved = (!self.calm()).then(|| since_when.elapsed());
            island_picture(&scene, wall, moved)
        });
        if let Some(picture) = island {
            // In the top bar, over GNOME's clock, or floating a little
            // under it. At its own size: in a preview too narrow for it,
            // all of it is made smaller instead of being cut.
            let top = if p.docked {
                (BAR_H - docked_height(BAR_H, 1.)) as f32 / 2.
            } else {
                BAR_H as f32 + FLOATS
            };
            layers = layers.push(
                container(image(picture))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center)
                    .padding(pad(top, SIDES, 0., SIDES)),
            );
        }
        let says = container(text(says).size(12).color(k.text))
            .padding([5, 11])
            .style(glass::float_style(k, 12., None, true));
        layers = layers.push(
            container(says)
                .width(Length::Fill)
                .height(DESK_H)
                .align_y(alignment::Vertical::Bottom)
                .padding(10),
        );
        container(layers)
            .width(Length::Fill)
            .height(DESK_H)
            .clip(true)
            .into()
    }

    /// What the island is doing for `row` with the settings as they are
    /// (None when it's off), and what the preview says about it. Only
    /// what the island would really show: no banner in Do not disturb,
    /// nothing of a tool whose switch is off.
    fn island_doing(&self, row: IslandRow) -> (Option<Doing>, &'static str) {
        let p = self.c.desktop_clock;
        let tools = p.tools;
        if !p.enabled {
            let says = if row == IslandRow::Show {
                "Off: GNOME's own clock shows instead"
            } else {
                "The island is off"
            };
            return (None, says);
        }
        let asks = |kind: AskKind| {
            let (ask, live) = self.island_example(kind, self.island_preview.1);
            ask.map_or(Doing::Nothing, |ask| Doing::Asks(ask, live))
        };
        let banner = if p.notifications && !p.dnd {
            Doing::Banner
        } else {
            Doing::Nothing
        };
        let (doing, says) = match row {
            IslandRow::Show if p.docked => {
                (Doing::Nothing, "The island: the time and your Log time")
            }
            IslandRow::Show => (Doing::Nothing, "The island: your Log time"),
            IslandRow::Dock if p.docked => (Doing::Nothing, "In the top bar, over GNOME's clock"),
            IslandRow::Dock => (Doing::Nothing, "Floating: drag it anywhere"),
            IslandRow::Timer => (
                Doing::Nothing,
                match p.shows {
                    TimerShows::Today => "Today's time so far",
                    TimerShows::ToGo => "What's left of today's target",
                    TimerShows::Week => "The week's total so far",
                },
            ),
            IslandRow::Swap if p.total_first => (
                Doing::Nothing,
                "The total first, the timer under the pointer",
            ),
            IslandRow::Swap => (
                Doing::Nothing,
                "The timer first, the total under the pointer",
            ),
            IslandRow::Seconds if p.seconds => (Doing::Nothing, "The timer counts the seconds"),
            IslandRow::Seconds => (Doing::Nothing, "The timer counts the minutes"),
            IslandRow::Notifications if !p.notifications => {
                (Doing::Nothing, "Off: GNOME shows its own banners")
            }
            IslandRow::Notifications if p.dnd => {
                (banner, "Do not disturb is on: banners wait in the list")
            }
            IslandRow::Notifications => (banner, "A banner grows out of the island"),
            IslandRow::Dnd if p.dnd => (banner, "Do not disturb: the moon, and banners wait"),
            IslandRow::Dnd => (banner, "Banners show as they arrive"),
            IslandRow::Focus if tools.focus => (Doing::Focus, "The Focus timer, while it runs"),
            IslandRow::Focus => (Doing::Nothing, "Off: the timer stays in the app"),
            IslandRow::Breaks if tools.breaks => {
                (asks(AskKind::Break), "The note before an eye break")
            }
            IslandRow::Breaks => (Doing::Nothing, "Off: the warning uses its own window"),
            IslandRow::Privacy if tools.privacy => {
                (Doing::Camera, "A green camera while one is in use")
            }
            IslandRow::Privacy => (Doing::Nothing, "Off: only in Monitor"),
            IslandRow::Alerts if tools.alerts => {
                (asks(AskKind::Alert), "A Monitor alert, answered in place")
            }
            IslandRow::Alerts => (Doing::Nothing, "Off: alerts open their own window"),
            IslandRow::Share if tools.share => {
                (asks(AskKind::Share), "A Share offer from another post")
            }
            IslandRow::Share => (Doing::Nothing, "Off: offers open in the app"),
            IslandRow::Calls if p.pause_in_calls => (
                Doing::Music(Some("Paused for your call")),
                "Music pauses for a call, and resumes after",
            ),
            IslandRow::Calls => (Doing::Music(None), "Off: music plays on during calls"),
            IslandRow::OneAtATime if p.one_at_a_time => (
                Doing::Music(Some("Spotify paused")),
                "You start a video, and the music pauses",
            ),
            IslandRow::OneAtATime => (Doing::Music(None), "Off: everything plays together"),
        };
        (Some(doing), says)
    }
}

#[cfg(test)]
mod tests {
    use super::gnome_clock_shows;

    #[test]
    fn gnome_s_clock_shows_unless_the_island_is_docked_over_it() {
        assert!(
            !gnome_clock_shows(true, true),
            "docked: the island covers it"
        );
        assert!(
            gnome_clock_shows(true, false),
            "floating: it stays in the bar"
        );
        assert!(gnome_clock_shows(false, true), "off: GNOME's clock shows");
        assert!(gnome_clock_shows(false, false));
    }
}
