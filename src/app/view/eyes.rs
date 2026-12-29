//! The Eyes page: a dial whose ring is turned to dim the screen, its colours
//! in the gap under it, and the time to the next break in the middle. What
//! the two do is beside it: the screen on the left, breaks on the right.

use super::super::{
    dial::{mix, Look, Settling, SHEET, THICK},
    App, Msg,
};
use super::{dial::Dial, widgets::*, El};
use crate::theme::{alpha, boxed, choose_fonts, link_ink, pad, slide_paint, ui_font, Btn, Colors};
use iced::{
    font::Weight,
    widget::{button, column, container, row, scrollable, tooltip, Column, Row, Space, Stack},
    Alignment, Color, Length, Theme,
};
use sauron::eye_comfort::{format_countdown, EyeTint, INTERVAL_OPTIONS};
use std::time::Instant;

/// The widest the page gets, with the room its scrollbar has.
const WIDEST: f32 = 760.;
const BAR: f32 = 14.;
/// The dial at its biggest.
const DIAL: f32 = 384.;

/// How long the island takes to show its slider, words first.
const SHOWING: std::time::Duration = std::time::Duration::from_secs(8);

/// What the breaks are doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Breaks {
    Off,
    /// Counting down to the next one.
    Counting,
    /// The note before a break is up.
    Soon,
    /// It's on, in its own window.
    On,
}

/// How a card this wide is laid out: its sides, the dial between the two
/// columns, and where these start.
#[derive(Clone, Copy, Debug)]
struct Form {
    height: f32,
    side: f32,
    dial: f32,
    top: f32,
    narrow: bool,
}

impl Form {
    fn new(card: f32) -> Self {
        let narrow = card < 720.;
        let (height, edge) = if narrow { (430., 14.) } else { (456., 24.) };
        let least = if narrow { 130. } else { 150. };
        let room = card - 2. * edge;
        let dial = (room - 2. * least).clamp(200., DIAL);
        Self {
            height,
            side: ((room - dial) / 2.).max(100.),
            dial,
            // A little under the top of the ring.
            top: (height - dial) / 2. + 0.12 * dial + 21.,
            narrow,
        }
    }

    /// `says` on as many lines as it takes in a column.
    fn lines(&self, says: &str) -> Vec<String> {
        let each = if choose_fonts() == "DejaVu Sans" {
            7.9
        } else {
            6.7
        };
        crate::popup::balanced(says, (self.side / each) as usize)
    }
}

impl App {
    fn breaks(&self) -> Breaks {
        let timer = &self.eyes.timer;
        match (timer.break_active, timer.remaining_secs()) {
            (true, 0) => Breaks::On,
            _ if !self.c.eye_comfort.reminder_enabled => Breaks::Off,
            (true, _) => Breaks::Soon,
            _ => Breaks::Counting,
        }
    }

    /// How the dial should look now.
    pub(in crate::app) fn dial(&self) -> Look {
        let ec = &self.c.eye_comfort;
        let breaks = self.breaks();
        let yes = |is: bool| f32::from(u8::from(is));
        Look {
            level: if ec.dim_enabled {
                f32::from(ec.dim_level) / 100.
            } else {
                0.
            },
            on: yes(ec.dim_enabled),
            light: if ec.dim_enabled && ec.tint != EyeTint::Neutral {
                let (r, g, b) = ec.tint.rgb();
                let strong = 0.5 + 0.5 * f32::from(ec.tint_strength) / 100.;
                mix([240., 190., 150.], [r, g, b].map(f32::from), strong)
            } else {
                [236., 150., 112.]
            },
            full: match breaks {
                Breaks::Off => 0.,
                Breaks::Counting => self.eyes.timer.progress(),
                Breaks::Soon | Breaks::On => 1.,
            },
            breaks: yes(breaks != Breaks::Off),
            rest: yes(breaks == Breaks::On),
        }
    }

    /// What the middle of the dial says.
    fn dial_says(&self) -> (Vec<String>, &'static str) {
        let ec = &self.c.eye_comfort;
        let one = |words: &str| vec![words.to_string()];
        match self.breaks() {
            Breaks::On => (vec!["Look".into(), "far away".into()], "your break is on"),
            Breaks::Soon => (one("Soon"), "time for a break"),
            Breaks::Counting => (
                vec![format_countdown(self.eyes.timer.remaining_secs())],
                "to your break",
            ),
            Breaks::Off if ec.dim_enabled => (vec![format!("{}%", ec.dim_level)], "dimmed"),
            Breaks::Off => (one("Off"), "turn the ring to dim"),
        }
    }

    pub(super) fn eyes(&self, k: Colors) -> El<'_> {
        let ec = &self.c.eye_comfort;
        let form = Form::new(self.content_width().min(WIDEST) - BAR);
        // Not followed yet (a page drawn before any message): it's there.
        let goal = self.dial();
        let look = if self.eyes.dial.is_at(goal) {
            self.eyes.dial.look(Instant::now())
        } else {
            Settling::new(goal).look(Instant::now())
        };
        let header = row![
            container(page_intro(
                k,
                "Eyes",
                "Soften your screen, and rest your eyes.",
            ))
            .width(Length::Fill),
            link(link_ink(k), "How it works", Some(Msg::EyeShowInfo)),
        ]
        .spacing(12)
        .align_y(Alignment::End);

        let dial = Dial {
            k,
            look,
            side: form.dial,
            level: if ec.dim_enabled { ec.dim_level } else { 0 },
            held: self.eyes.held,
            says: self.dial_says(),
        };
        let mut middle = Stack::new().push(dial.view());
        // What's around the dial goes for a break.
        let there = 1. - look.rest;
        if look.on * there > 0.01 {
            middle = middle.push(self.colours(k.faded(look.on * there), form.dial));
        }
        let side = |body: Option<El<'static>>| {
            container(body.unwrap_or_else(|| Space::new().into()))
                .width(form.side)
                .height(form.height)
                .padding(pad(form.top, 0., 0., 0.))
        };
        let (screen, breaks) = if there > 0.01 {
            let mut k = k.faded(there);
            if ec.dim_enabled && ec.dim_level > 60 {
                // Dimmed this much, what's faint can't be read.
                k.secondary = k.text;
            }
            (
                Some(self.screen_side(k, &form)),
                Some(self.breaks_side(k, &form)),
            )
        } else {
            (None, None)
        };
        let card = row![
            side(screen),
            container(middle).center_y(form.height),
            side(breaks),
        ];
        let mut card = Stack::new().push(
            container(card)
                .center_x(Length::Fill)
                .height(form.height)
                .style(boxed(k.group, k.card_edge, 1., 20.)),
        );
        if self.breaks() == Breaks::On {
            // On their way out, they can't be pressed.
            let over = Space::new().width(Length::Fill).height(Length::Fill);
            card = card.push(iced::widget::opaque(over));
        }
        let mut page = column![header, card].spacing(20);
        if there > 0.01 && self.pill_slides() {
            page = page.push(self.on_the_island(k.faded(there)));
        }
        scrollable(
            container(page)
                .max_width(WIDEST)
                .padding(pad(0., BAR, 20., 0.)),
        )
        .id(super::page_scroll())
        .direction(crate::theme::slim())
        .style(crate::theme::rail(k))
        .into()
    }

    /// The same from the island's pill, for who doesn't know: a line, and
    /// the pill shows it.
    fn on_the_island(&self, k: Colors) -> El<'static> {
        let ec = &self.c.eye_comfort;
        let dark = ec.dim_enabled && ec.dim_level > 60;
        let ink = if dark { k.text } else { k.secondary };
        // Not again while it's at it, nor while it asks something.
        let at_it = |t: Instant| t.elapsed() < SHOWING;
        let can = self.pill_can_teach() && !self.eyes.taught.is_some_and(at_it);
        let show = can.then_some(Msg::EyeShowSlider);
        let line = row![
            label(
                "In the top bar too: point at the time, then slide.",
                13,
                ink
            ),
            link(link_ink(k), "Show me", show),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        container(line).center_x(Length::Fill).into()
    }

    /// The colours, in the ring's gap, and the name of the one that's on.
    fn colours(&self, k: Colors, dial: f32) -> El<'static> {
        let s = dial / SHEET;
        let tint = self.c.eye_comfort.tint;
        let place = |i: usize| {
            // From the sun's side to the moon's, round the lowest place.
            let angle = (90. + 33.75 - 13.5 * i as f32).to_radians();
            let radius = THICK + 4.;
            (
                (SHEET / 2. + radius * angle.cos()) * s,
                (SHEET / 2. + radius * angle.sin()) * s,
            )
        };
        // As big as the room between two of them.
        let big = (29.8 * s).min(30.);
        let mut dots = Row::new().push(Space::new().width(place(0).0 - big / 2.));
        for (i, one) in EyeTint::ALL.into_iter().enumerate() {
            let (x, y) = place(i);
            let wide = if i + 1 < EyeTint::ALL.len() {
                place(i + 1).0 - x
            } else {
                big
            };
            let dot = container(colour(k, one, one == tint, big))
                .width(wide)
                .padding(pad(y - big / 2., 0., 0., 0.));
            dots = dots.push(dot);
        }
        let name = container(label(tint.label(), 13, k.secondary)).center_x(dial);
        column![container(dots).height(0.922 * dial), name].into()
    }

    /// The screen: dimming on or off, and how strong its colour is.
    fn screen_side(&self, k: Colors, form: &Form) -> El<'static> {
        let ec = &self.c.eye_comfort;
        let flip = switch(
            k,
            ec.dim_enabled,
            18,
            self.flip("eye_dim"),
            Msg::EyeDimToggle,
        );
        let mut side = titled(k, form, "Screen", flip);
        if ec.dim_enabled {
            side = side.push(says(k, form, &format!("Dimmed {}%", ec.dim_level)));
        } else if ec.reminder_enabled {
            side = side.push(says(k, form, "Turn the ring to dim."));
        } else {
            side = side.push(says(k, form, "Makes every program softer."));
        }
        if ec.dim_enabled && ec.tint != EyeTint::Neutral {
            let slider = iced::widget::slider(0..=100, ec.tint_strength, Msg::EyeTintStrength)
                .width(Length::Fill)
                .height(22)
                .step(1u8)
                .style(slide_paint(k));
            let head = row![
                strong("Strength", 13, k.text),
                fill_w(),
                label(format!("{}%", ec.tint_strength), 13, k.secondary)
            ];
            side = side
                .push(container(column![head, slider].spacing(5)).padding(pad(15., 0., 0., 0.)));
        }
        side.into()
    }

    /// Breaks: on or off, how often, one now, and putting the next one off.
    fn breaks_side(&self, k: Colors, form: &Form) -> El<'static> {
        let ec = &self.c.eye_comfort;
        let flip = switch(
            k,
            ec.reminder_enabled,
            18,
            self.flip("eye_reminder"),
            Msg::EyeReminderToggle,
        );
        let side = titled(k, form, "Breaks", flip);
        let take = || {
            let now = (!self.eyes.popup_open).then_some(Msg::EyeTakeBreakNow);
            link(link_ink(k), "Take a break now", now)
        };
        let below = |gap: f32, what: El<'static>| container(what).padding(pad(gap, 0., 0., 0.));
        let breaks = self.breaks();
        if !ec.reminder_enabled {
            return side
                .push(says(k, form, "Look far away for 20 seconds."))
                .push(below(16., take()))
                .into();
        }
        if self.eyes.later {
            let mut times = INTERVAL_OPTIONS
                .into_iter()
                .filter(|mins| *mins >= 30 || (breaks != Breaks::Soon && *mins == ec.interval_mins))
                .map(|mins| {
                    btn_wide(
                        k,
                        Btn::Push,
                        None,
                        &format!("In {mins} min"),
                        Some(Msg::EyePostpone(mins)),
                    )
                })
                .fold(Column::new().spacing(7), Column::push);
            times = times.push(below(
                5.,
                link(k.secondary, "Cancel", Some(Msg::EyeLater(false))),
            ));
            return side
                .push(below(13., strong("Your next break", 13, k.text).into()))
                .push(below(9., times.into()))
                .into();
        }
        let later = link(k.secondary, "Put it off", Some(Msg::EyeLater(true)));
        if breaks == Breaks::Soon {
            return side.push(below(14., later)).into();
        }
        let every = ["20 min", "30", "40"]
            .into_iter()
            .zip(INTERVAL_OPTIONS)
            .map(|(name, mins)| (name, Msg::EyeInterval(mins), mins == ec.interval_mins))
            .collect();
        let every = chart_segments(k, every, self.slid("eye-every"), form.side);
        side.push(below(13., every))
            .push(below(16., take()))
            .push(below(12., later))
            .into()
    }
}

/// The top of a column: what it's about, and its switch.
fn titled(k: Colors, form: &Form, title: &str, flip: El<'static>) -> Column<'static, Msg> {
    let size = if form.narrow { 20. } else { 23. };
    let top = row![serif(title, size, k.text), fill_w(), flip].align_y(Alignment::Center);
    Column::new().width(form.side).push(top)
}

/// A line or two under a title.
fn says(k: Colors, form: &Form, says: &str) -> El<'static> {
    let size = if form.narrow { 12 } else { 13 };
    form.lines(says)
        .into_iter()
        .map(|line| label(line, size, k.secondary).wrapping(iced::widget::text::Wrapping::None))
        .fold(Column::new().padding(pad(5., 0., 0., 0.)), Column::push)
        .into()
}

/// A colour to choose, in a square `big` points a side.
fn colour(k: Colors, tint: EyeTint, on: bool, big: f32) -> El<'static> {
    let ink = match (tint, k.dark) {
        (EyeTint::Neutral, true) => [214., 203., 189.],
        (EyeTint::Neutral, false) => [143., 133., 121.],
        _ => {
            let (r, g, b) = tint.rgb();
            [r, g, b].map(f32::from)
        }
    };
    let group = [k.group.r, k.group.g, k.group.b].map(|v| v * 255.);
    let [r, g, b] = mix(group, ink, 0.82).map(|v| v / 255.);
    let round = big * 0.6;
    let edge = if k.dark { Color::WHITE } else { Color::BLACK };
    let dot = container(Space::new().width(round).height(round)).style(boxed(
        Color {
            r,
            g,
            b,
            a: k.text.a,
        },
        alpha(edge, 0.12 * k.text.a),
        1.,
        round / 2.,
    ));
    let dot = button(container(dot).center(Length::Fill))
        .width(big)
        .height(big)
        .padding(0)
        .on_press(Msg::EyeTint(tint))
        .style(move |_: &Theme, status| button::Style {
            border: iced::Border {
                color: match status {
                    _ if on => k.text,
                    button::Status::Hovered | button::Status::Pressed => k.control_edge,
                    _ => Color::TRANSPARENT,
                },
                width: 2.,
                radius: (big / 2.).into(),
            },
            ..Default::default()
        });
    // Its name, as the sidebar's icons have theirs.
    let name = container(strong(tint.label(), 11, k.tooltip_text))
        .padding([4, 8])
        .style(boxed(k.tooltip, k.tooltip_edge, 1., 8.));
    tooltip(dot, name, tooltip::Position::Top).gap(4).into()
}

/// Only words, to press.
fn link<'a>(ink: Color, name: &'static str, msg: Option<Msg>) -> El<'a> {
    button(
        iced::widget::text(name)
            .size(13)
            .font(ui_font(Weight::Semibold)),
    )
    .on_press_maybe(msg)
    .padding(0)
    .style(move |_: &Theme, status| button::Style {
        text_color: match status {
            button::Status::Disabled => alpha(ink, 0.4),
            button::Status::Hovered => alpha(ink, 0.8),
            _ => ink,
        },
        ..Default::default()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_card::tests::renderer;
    use iced::advanced::{layout::Limits, widget::Tree};
    use std::path::PathBuf;
    use std::time::Duration;

    fn eyes_app(name: &str) -> (App, PathBuf) {
        let home = std::env::temp_dir().join(format!("sg-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let paths = sauron::config::AppPaths::from_home(home.clone());
        let config = sauron::config::Config::default();
        let (mut app, _) = App::new((paths, config, sauron::cli::Tab::Eyes));
        app.welcome = None;
        app.modal = None;
        app.logtime.snap.currently_locked = false;
        (app, home)
    }

    /// Every state of the page.
    fn states(app: &mut App, mut check: impl FnMut(&App, &str)) {
        let now = Instant::now();
        for dim in [false, true] {
            app.c.eye_comfort.dim_enabled = dim;
            for tint in [EyeTint::Neutral, EyeTint::CoolBlue] {
                app.c.eye_comfort.tint = tint;
                for (rem, state) in [(false, "off"), (true, "counting"), (true, "later")] {
                    app.c.eye_comfort.reminder_enabled = rem;
                    app.eyes.timer.reset(now);
                    app.eyes.later = state == "later";
                    check(app, &format!("{state}, dimming {dim}, {tint:?}"));
                }
                app.eyes.timer.break_active = true;
                check(app, "soon, later");
                app.eyes.later = false;
                check(app, "soon");
                app.eyes.timer.start_break();
                check(app, "on");
                app.eyes.timer.reset(now);
            }
        }
    }

    #[test]
    fn everything_has_room_in_every_window() {
        let (mut app, home) = eyes_app("eyes-room");
        let k = app.k();
        let pen = renderer();
        for card in (540..=746).step_by(6) {
            let form = Form::new(card as f32);
            let left = card as f32 - 2. * form.side - form.dial;
            assert!((28. ..=48.).contains(&left.round()), "{form:?}");
            assert!(form.dial >= 250. && form.side >= 129., "{form:?}");
            states(&mut app, |app, state| {
                for mut side in [app.screen_side(k, &form), app.breaks_side(k, &form)] {
                    let mut tree = Tree::new(&side);
                    let room = Limits::new(iced::Size::ZERO, iced::Size::new(form.side, 2000.));
                    let node = side.as_widget_mut().layout(&mut tree, &pen, &room);
                    let tall = node.size().height;
                    assert!(
                        form.top + tall <= form.height - 16.,
                        "{state} in {card}: {tall} tall under {}",
                        form.top
                    );
                }
            });
        }
        for size in [(780., 520.), (980., 640.), (1920., 1080.)] {
            app.window_size = size.into();
            states(&mut app, |app, _| drop(app.eyes(app.k())));
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn turning_the_ring_dims_at_once() {
        let (mut app, home) = eyes_app("eyes-turn");
        let _ = app.update(Msg::Tick);
        assert_eq!(app.dial_says().1, "turn the ring to dim");
        let _ = app.update(Msg::EyePull(40));
        assert!(app.c.eye_comfort.dim_enabled && app.c.eye_comfort.dim_level == 40);
        assert_eq!(app.eyes.dial.look(Instant::now()).level, 0.4, "at once");
        assert_eq!(app.dial_says(), (vec!["40%".to_string()], "dimmed"));
        // Turned back to the sun: off.
        let _ = app.update(Msg::EyePull(0));
        let _ = app.update(Msg::EyeLetGo);
        assert!(!app.c.eye_comfort.dim_enabled && !app.eyes.held);
        // On again by its switch, from nothing: a little.
        let _ = app.update(Msg::EyeDimToggle(true));
        assert_eq!(app.c.eye_comfort.dim_level, 25);
        // A colour changes the ring's light.
        let was = app.dial().light;
        let _ = app.update(Msg::EyeTint(EyeTint::CoolBlue));
        let light = app.dial().light;
        assert!(light != was && light[2] > light[0]);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn nothing_stays_held_or_open_past_its_time() {
        let (mut app, home) = eyes_app("eyes-held");
        let _ = app.update(Msg::EyePull(30));
        let _ = app.update(Msg::EyeDimToggle(false));
        assert!(!app.eyes.held);
        // A break begins under the hand.
        let _ = app.update(Msg::EyeReminderToggle(true));
        let _ = app.update(Msg::EyePull(30));
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::EyeTakeBreakNow);
        assert!(!app.eyes.held && !app.eyes.later);
        let done = crate::eye_popup::EyeBreakChoice::Done;
        let _ = app.update(Msg::EyeBreakClosed(Ok(done)));
        // Put off from the note itself: the page's choices close.
        app.eyes.timer.break_active = true;
        let _ = app.update(Msg::EyeLater(true));
        let snooze = crate::eye_popup::WarningChoice::Snooze(10);
        let _ = app.update(Msg::EyeWarningClosed(Ok(snooze)));
        assert!(!app.eyes.later && app.eyes.timer.remaining_secs() == 600);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_break_can_be_put_off_or_taken_from_the_page() {
        let (mut app, home) = eyes_app("eyes-later");
        let _ = app.update(Msg::EyeReminderToggle(true));
        assert_eq!(app.breaks(), Breaks::Counting);
        assert_eq!(
            app.dial_says(),
            (vec!["20:00".to_string()], "to your break")
        );
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::EyePostpone(40));
        assert!(!app.eyes.later && app.eyes.timer.remaining_secs() == 2400);
        assert_eq!(app.dial().full, 0., "the thin ring starts over");
        // One can be taken with breaks off, too: only the thin ring stays.
        let _ = app.update(Msg::EyeReminderToggle(false));
        let _ = app.update(Msg::EyeTakeBreakNow);
        let look = app.dial();
        assert_eq!(app.breaks(), Breaks::On);
        assert_eq!((look.full, look.breaks, look.rest), (1., 1., 1.));
        assert_eq!(app.dial_says().0.len(), 2);
        let done = crate::eye_popup::EyeBreakChoice::Done;
        let _ = app.update(Msg::EyeBreakClosed(Ok(done)));
        assert_eq!((app.breaks(), app.dial().rest), (Breaks::Off, 0.));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_page_rests_and_is_forgotten_once_left() {
        let (mut app, home) = eyes_app("eyes-rest");
        app.system_calm = false;
        let _ = app.update(Msg::Tick);
        assert!(!app.eyes.dial.moving(), "it opens where it is");
        let _ = app.update(Msg::EyeReminderToggle(true));
        assert!(app.eyes.dial.moving());
        std::thread::sleep(Duration::from_millis(650));
        // A second passing starts nothing.
        let next = Instant::now() + Duration::from_secs(1);
        app.eyes.timer.advance(next, true, false);
        let _ = app.update(Msg::EyeLetGo);
        assert!(!app.eyes.dial.moving());
        // Out of focus nothing would be drawn on the way.
        app.focused = false;
        let _ = app.update(Msg::EyeReminderToggle(false));
        assert!(!app.eyes.dial.moving());
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::Tab(sauron::cli::Tab::Home));
        assert!(!app.eyes.on_page && !app.eyes.later);
        std::fs::remove_dir_all(home).unwrap();
    }
}
