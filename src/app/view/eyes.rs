//! The Eyes page: a card of light, slid to dim the screen, with its colour
//! in a corner; and a line about breaks, with the rest under it, one press
//! away.

use super::super::{
    glow::{Light, Side},
    settle::{mix, Look, Settling},
    App, Msg,
};
use super::{slide::Slide, widgets::*, El};
use crate::theme::{alpha, boxed, pad, ui_font, Btn, Colors};
use iced::{
    font::Weight,
    mouse,
    widget::{button, canvas, column, container, row, scrollable, tooltip, Row, Space, Stack},
    Alignment, Color, Length, Point, Rectangle, Renderer, Theme,
};
use sauron::eye_comfort::{format_countdown, EyeTint, INTERVAL_OPTIONS};
use std::time::Instant;

/// The widest the page gets, with the room its scrollbar has.
const WIDEST: f32 = 760.;
const BAR: f32 = 14.;
/// How tall what's under the line about breaks is.
const MORE: f32 = 54.;
/// The ring at the start of that line, and the room after it.
const RING: f32 = 42.;
const GAP: f32 = 16.;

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

/// How big things are, in this window.
#[derive(Clone, Copy, Debug)]
struct Form {
    narrow: bool,
    light: f32,
    title: f32,
    line: f32,
    side: f32,
}

impl Form {
    fn new(card: f32, window: f32) -> Self {
        let small = card < 600. || window < 600.;
        let pick = |small_one, one| if small { small_one } else { one };
        Self {
            narrow: card < 600.,
            light: pick(206., 290.),
            title: pick(38., 46.),
            line: pick(74., 84.),
            side: pick(18., 24.),
        }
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

    /// How the page should look now.
    pub(in crate::app) fn eyes_look(&self) -> Look {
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
            light: if ec.tint != EyeTint::Neutral {
                let (r, g, b) = ec.tint.rgb();
                let strong = 0.5 + 0.5 * f32::from(ec.tint_strength) / 100.;
                mix([240., 190., 150.], [r, g, b].map(f32::from), strong)
            } else {
                [236., 150., 112.]
            },
            colours: yes(self.eyes.colours),
            full: match breaks {
                Breaks::Off => 0.,
                Breaks::Counting => self.eyes.timer.progress(),
                Breaks::Soon | Breaks::On => 1.,
            },
            lit: yes(matches!(breaks, Breaks::Soon | Breaks::On)),
            more: yes(self.eyes.more && breaks != Breaks::On),
            later: yes(self.eyes.later && breaks != Breaks::Off),
            rest: yes(breaks == Breaks::On),
        }
    }

    pub(super) fn eyes(&self, k: Colors) -> El<'_> {
        let form = Form::new(
            self.content_width().min(WIDEST) - BAR,
            self.window_size.height,
        );
        // Not followed yet (a page drawn before any message): it's there.
        let goal = self.eyes_look();
        let look = if self.eyes.looks.is_at(goal) {
            self.eyes.looks.look(Instant::now())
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
            link(k.secondary, "How it works", Some(Msg::EyeShowInfo)),
        ]
        .spacing(12)
        .align_y(Alignment::End);
        let cards = column![
            self.light_card(k.faded(1. - 0.65 * look.rest), look, &form),
            self.breaks_card(k, look, &form),
        ]
        .spacing(12);
        scrollable(
            container(column![header, cards].spacing(20))
                .max_width(WIDEST)
                .padding(pad(0., BAR, 20., 0.)),
        )
        .id(super::page_scroll())
        .direction(crate::theme::slim())
        .style(crate::theme::rail(k))
        .into()
    }

    /// The screen: a card of light to slide, its switch and its colour.
    fn light_card(&self, k: Colors, look: Look, form: &Form) -> El<'static> {
        let ec = &self.c.eye_comfort;
        let (title, under) = if ec.dim_enabled {
            (
                format!("Dimmed {}%", ec.dim_level),
                "Slide anywhere on the light.",
            )
        } else {
            ("Not dimmed".to_string(), "Slide to soften your screen.")
        };
        let words = column![
            serif(title, form.title, k.text),
            label(under, 14, alpha(k.text, 0.84)),
        ]
        .spacing(4);
        let flip = switch(
            k,
            ec.dim_enabled,
            20,
            self.flip("eye_dim"),
            Msg::EyeDimToggle,
        );
        let corner: El<'static> = if look.on < 0.01 {
            Space::new().into()
        } else if self.eyes.colours {
            colours(k.faded(look.on * look.colours), ec.tint)
        } else {
            chosen(k.faded(look.on * (1. - look.colours)), ec.tint)
        };
        let over = column![
            row![
                words,
                fill_w(),
                container(flip).padding(pad(4., 0., 0., 0.))
            ],
            Space::new().height(Length::Fill),
            row![fill_w(), corner],
        ]
        .height(form.light)
        .padding(pad(
            form.side - 4.,
            form.side,
            form.side - 4.,
            form.side + 4.,
        ));
        let light = Slide {
            k,
            look,
            height: form.light,
            level: if ec.dim_enabled { ec.dim_level } else { 0 },
            held: self.eyes.held,
        };
        let card = Stack::new().push(light.view()).push(over);
        if self.breaks() == Breaks::On {
            // It waits for the break to end.
            let shut = Space::new().width(Length::Fill).height(Length::Fill);
            return card.push(iced::widget::opaque(shut)).into();
        }
        card.into()
    }

    /// Breaks, on one line: how long to the next one, and their switch.
    /// Pressed, it shows the rest.
    fn breaks_card(&self, k: Colors, look: Look, form: &Form) -> El<'static> {
        let ec = &self.c.eye_comfort;
        let breaks = self.breaks();
        let (title, under) = match breaks {
            Breaks::On => ("Look far away".to_string(), "Your break is on.".to_string()),
            Breaks::Soon => (
                "Break soon".to_string(),
                "Get ready to look far away.".to_string(),
            ),
            Breaks::Counting => (
                format!(
                    "{} to your break",
                    format_countdown(self.eyes.timer.remaining_secs())
                ),
                format!(
                    "Every {} minutes, look far away for 20 seconds.",
                    ec.interval_mins
                ),
            ),
            Breaks::Off => (
                "Breaks are off".to_string(),
                "Look far away for 20 seconds, now and then.".to_string(),
            ),
        };
        let light = Light {
            reach: 0.62,
            level: 0.42 * look.lit,
        };
        let said = light.lifted(k);
        let words = column![
            serif(title, if form.narrow { 22. } else { 24. }, k.text),
            label(under, 13, said.secondary),
        ]
        .spacing(1)
        .width(Length::Fill);
        let still = breaks == Breaks::On;
        let mut line = row![super::focus::ring(look.full, k.accent, k, RING, 2.5), words]
            .spacing(GAP)
            .align_y(Alignment::Center);
        if !still {
            line = line.push(arrow(look.more, said.secondary));
        }
        let line = button(container(line).center_y(Length::Fill))
            .width(Length::Fill)
            .height(form.line)
            .padding(pad(0., GAP, 0., form.side))
            .on_press_maybe((!still).then_some(Msg::EyeMore(!self.eyes.more)))
            .style(|_: &Theme, _| button::Style::default());
        let mut top = Row::new().push(line).align_y(Alignment::Center);
        if !still {
            let flip = switch(
                k,
                ec.reminder_enabled,
                20,
                self.flip("eye_reminder"),
                Msg::EyeReminderToggle,
            );
            top = top.push(container(flip).padding(pad(0., form.side, 0., 0.)));
        }
        let mut card = column![top];
        if look.more > 0.01 {
            let more = container(self.more_breaks(k.faded(look.more), look, form))
                .height(MORE * look.more)
                .width(Length::Fill)
                .clip(true);
            card = card.push(more);
        }
        let back = light.on(k.group, k.accent, Side::Left);
        container(card)
            .width(Length::Fill)
            .style(move |_: &Theme| container::Style {
                background: Some(back),
                ..boxed(k.group, k.card_edge, 1., 20.)(&Theme::Dark)
            })
            .into()
    }

    /// How often breaks come, one now, and putting the next one off.
    fn more_breaks(&self, k: Colors, look: Look, form: &Form) -> El<'static> {
        let ec = &self.c.eye_comfort;
        let breaks = self.breaks();
        let mut line = Row::new().spacing(8).align_y(Alignment::Center);
        if self.eyes.later && breaks != Breaks::Off {
            let k = k.faded(look.later);
            line = line.push(label("Next break in", 13, k.text));
            for mins in INTERVAL_OPTIONS {
                // Never sooner than it would have been.
                if mins >= 30 || (breaks != Breaks::Soon && mins == ec.interval_mins) {
                    let to = Some(Msg::EyePostpone(mins));
                    line = line.push(btn(k, Btn::Push, None, &format!("{mins} min"), to));
                }
            }
            line =
                line.push(fill_w())
                    .push(link(k.secondary, "Cancel", Some(Msg::EyeLater(false))));
        } else {
            let k = k.faded(1. - look.later);
            if breaks == Breaks::Counting {
                let every = ["20 min", "30", "40"]
                    .into_iter()
                    .zip(INTERVAL_OPTIONS)
                    .map(|(name, mins)| (name, Msg::EyeInterval(mins), mins == ec.interval_mins))
                    .collect();
                line = line.push(chart_segments(k, every, self.slid("eye-every"), 168.));
            }
            if breaks != Breaks::Off {
                let later = Some(Msg::EyeLater(true));
                line = line
                    .push(fill_w())
                    .push(btn(k, Btn::Push, None, "Put it off", later));
            }
            // While the note before one is up, that's where to start it.
            if breaks != Breaks::Soon {
                let now = (!self.eyes.popup_open).then_some(Msg::EyeTakeBreakNow);
                line = line.push(btn(k, Btn::Push, None, "Take a break now", now));
            }
        }
        // Under the words, where there's room for it.
        let left = if form.narrow {
            form.side
        } else {
            form.side + RING + GAP
        };
        container(line)
            .width(Length::Fill)
            .padding(pad(0., form.side, 0., left))
            .into()
    }
}

/// The colours to choose from, side by side.
fn colours(k: Colors, on: EyeTint) -> El<'static> {
    let all = EyeTint::ALL
        .into_iter()
        .fold(Row::new().spacing(2), |all, one| {
            all.push(colour(k, one, one == on, 34.))
        });
    container(all).padding(4).style(corner(k, false)).into()
}

/// The colour that's on, and its name. Pressed, it shows them all.
fn chosen(k: Colors, tint: EyeTint) -> El<'static> {
    let name = row![dot(k, tint), strong(tint.label(), 13, k.text)]
        .spacing(9)
        .align_y(Alignment::Center);
    button(container(name).center_y(Length::Fill))
        .height(42)
        .padding(pad(0., 15., 0., 11.))
        .on_press(Msg::EyeColours(true))
        .style(move |theme: &Theme, status| {
            let over = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let look = corner(k, over)(theme);
            button::Style {
                background: look.background,
                border: look.border,
                ..Default::default()
            }
        })
        .into()
}

/// What the colours lie on: some of the light comes through.
fn corner(k: Colors, over: bool) -> impl Fn(&Theme) -> container::Style {
    boxed(
        alpha(k.group, if over { 0.95 } else { 0.78 }),
        alpha(k.text, 0.14),
        1.,
        21.,
    )
}

/// A round spot of this colour.
fn dot(k: Colors, tint: EyeTint) -> El<'static> {
    let ink = match (tint, k.dark) {
        (EyeTint::Neutral, true) => [214., 203., 189.],
        (EyeTint::Neutral, false) => [143., 133., 121.],
        _ => {
            let (r, g, b) = tint.rgb();
            [r, g, b].map(f32::from)
        }
    };
    let group = [k.group.r, k.group.g, k.group.b].map(|v| v * 255.);
    let [r, g, b] = mix(group, ink, 0.86).map(|v| v / 255.);
    let edge = if k.dark { Color::WHITE } else { Color::BLACK };
    container(Space::new().width(20).height(20))
        .style(boxed(
            Color {
                r,
                g,
                b,
                a: k.text.a,
            },
            alpha(edge, 0.12 * k.text.a),
            1.,
            10.,
        ))
        .into()
}

/// A colour to choose, in a square `big` points a side.
fn colour(k: Colors, tint: EyeTint, on: bool, big: f32) -> El<'static> {
    let dot = button(container(dot(k, tint)).center(Length::Fill))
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

/// Points right, and down once what's under it shows.
struct Arrow {
    ink: Color,
    down: f32,
}

impl canvas::Program<Msg> for Arrow {
    type State = ();

    fn draw(
        &self,
        (): &(),
        pen: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(pen, bounds.size());
        let (y, x) = (self.down * std::f32::consts::FRAC_PI_2).sin_cos();
        let middle = frame.center();
        let at = |along: f32, up: f32| {
            Point::new(middle.x + along * x - up * y, middle.y + along * y + up * x)
        };
        let path = canvas::Path::new(|b| {
            b.move_to(at(-2., -4.));
            b.line_to(at(2., 0.));
            b.line_to(at(-2., 4.));
        });
        let stroke = canvas::Stroke::default()
            .with_color(self.ink)
            .with_width(1.6)
            .with_line_cap(canvas::LineCap::Round)
            .with_line_join(canvas::LineJoin::Round);
        frame.stroke(&path, stroke);
        vec![frame.into_geometry()]
    }
}

fn arrow(down: f32, ink: Color) -> El<'static> {
    crate::layers::clean_canvas(canvas(Arrow { ink, down }).width(14).height(14))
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
    use sauron::eye_comfort::{DIM_AT_FIRST, TINT_AT_FIRST};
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
        for (dim, tint, colours) in [
            (false, EyeTint::Neutral, false),
            (true, EyeTint::Neutral, false),
            (true, EyeTint::CoolBlue, false),
            (true, EyeTint::CoolBlue, true),
        ] {
            app.c.eye_comfort.dim_enabled = dim;
            app.c.eye_comfort.dim_level = 100;
            app.c.eye_comfort.tint = tint;
            app.eyes.colours = colours;
            for (more, later) in [(false, false), (true, false), (true, true)] {
                (app.eyes.more, app.eyes.later) = (more, later);
                let said = format!("dimming {dim}, {tint:?}, more {more}, later {later}");
                for on in [false, true] {
                    app.c.eye_comfort.reminder_enabled = on;
                    app.eyes.timer.reset(now);
                    check(app, &format!("breaks {on}, {said}"));
                }
                app.eyes.timer.break_active = true;
                check(app, &format!("soon, {said}"));
                app.eyes.timer.start_break();
                check(app, &format!("on, {said}"));
                app.eyes.timer.reset(now);
            }
        }
    }

    #[test]
    fn everything_has_room_in_every_window() {
        let (mut app, home) = eyes_app("eyes-room");
        let k = app.k();
        let pen = renderer();
        // The widths a page has, down to the smallest window's.
        for card in (493..=746).step_by(11) {
            let form = Form::new(card as f32, 900.);
            states(&mut app, |app, state| {
                let look = app.eyes_look();
                let tall = |mut part: El<'static>, wide: f32| {
                    let mut tree = Tree::new(&part);
                    let room = Limits::new(iced::Size::ZERO, iced::Size::new(wide, 2000.));
                    part.as_widget_mut().layout(&mut tree, &pen, &room).size()
                };
                assert_eq!(
                    tall(app.light_card(k, look, &form), card as f32).height,
                    form.light
                );
                let line = tall(app.breaks_card(k, look, &form), card as f32).height;
                assert_eq!(line, form.line + MORE * look.more, "{state} in {card}");
                // What's under the line fits in it: a word without room would
                // go to a second row.
                let more = tall(app.more_breaks(k, look, &form), card as f32);
                assert!(more.height <= MORE - 16., "{state} in {card}: {more:?}");
            });
        }
        for size in [(780., 520.), (980., 640.), (1920., 1080.)] {
            app.window_size = size.into();
            states(&mut app, |app, _| drop(app.eyes(app.k())));
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn sliding_the_light_dims_at_once() {
        let (mut app, home) = eyes_app("eyes-slide");
        let _ = app.update(Msg::Tick);
        let _ = app.update(Msg::EyePull(40));
        assert!(app.c.eye_comfort.dim_enabled && app.c.eye_comfort.dim_level == 40);
        assert_eq!(app.eyes.looks.look(Instant::now()).level, 0.4, "at once");
        // Slid all the way back: off.
        let _ = app.update(Msg::EyePull(0));
        let _ = app.update(Msg::EyeLetGo);
        assert!(!app.c.eye_comfort.dim_enabled && !app.eyes.held);
        // On again by its switch, from nothing: a little.
        let _ = app.update(Msg::EyeDimToggle(true));
        assert_eq!(app.c.eye_comfort.dim_level, DIM_AT_FIRST);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_colour_is_two_presses_away() {
        let (mut app, home) = eyes_app("eyes-colour");
        let _ = app.update(Msg::EyeDimToggle(true));
        let was = app.eyes_look().light;
        let _ = app.update(Msg::EyeColours(true));
        assert_eq!(app.eyes_look().colours, 1.);
        // Even with its strength saved at nothing, it's seen.
        app.c.eye_comfort.tint_strength = 0;
        let _ = app.update(Msg::EyeTint(EyeTint::CoolBlue));
        assert_eq!(app.c.eye_comfort.tint_strength, TINT_AT_FIRST);
        let light = app.eyes_look().light;
        assert!(light != was && light[2] > light[0] && !app.eyes.colours);
        // One that was saved is kept.
        app.c.eye_comfort.tint_strength = 80;
        let _ = app.update(Msg::EyeTint(EyeTint::Candle));
        assert_eq!(app.c.eye_comfort.tint_strength, 80);
        // Sliding, or turning it off, puts them away.
        for msg in [Msg::EyePull(30), Msg::EyeDimToggle(false)] {
            let _ = app.update(Msg::EyeColours(true));
            let _ = app.update(msg);
            assert!(!app.eyes.colours);
        }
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
        let _ = app.update(Msg::EyeMore(true));
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::EyeTakeBreakNow);
        assert!(!app.eyes.held && !app.eyes.later && !app.eyes.more);
        let done = crate::eye_popup::EyeBreakChoice::Done;
        let _ = app.update(Msg::EyeBreakClosed(Ok(done)));
        // Put off from the note itself: the page's choices close.
        app.eyes.timer.break_active = true;
        let _ = app.update(Msg::EyeLater(true));
        let snooze = crate::eye_popup::WarningChoice::Snooze(10);
        let _ = app.update(Msg::EyeWarningClosed(Ok(snooze)));
        assert!(!app.eyes.later && app.eyes.timer.remaining_secs() == 600);
        // Opened again, it starts from how often.
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::EyeMore(false));
        let _ = app.update(Msg::EyeMore(true));
        assert!(app.eyes.more && !app.eyes.later);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_break_can_be_put_off_or_taken_from_the_page() {
        let (mut app, home) = eyes_app("eyes-later");
        let _ = app.update(Msg::EyeReminderToggle(true));
        assert_eq!(app.breaks(), Breaks::Counting);
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::EyePostpone(40));
        assert!(!app.eyes.later && app.eyes.timer.remaining_secs() == 2400);
        assert_eq!(app.eyes_look().full, 0., "the ring starts over");
        // One can be taken with breaks off, too.
        let _ = app.update(Msg::EyeReminderToggle(false));
        let _ = app.update(Msg::EyeTakeBreakNow);
        let look = app.eyes_look();
        assert_eq!(app.breaks(), Breaks::On);
        assert_eq!((look.full, look.lit, look.rest), (1., 1., 1.));
        let done = crate::eye_popup::EyeBreakChoice::Done;
        let _ = app.update(Msg::EyeBreakClosed(Ok(done)));
        let look = app.eyes_look();
        assert_eq!((app.breaks(), look.lit, look.rest), (Breaks::Off, 0., 0.));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_page_rests_and_is_forgotten_once_left() {
        let (mut app, home) = eyes_app("eyes-rest");
        app.system_calm = false;
        let _ = app.update(Msg::Tick);
        assert!(!app.eyes.looks.moving(), "it opens where it is");
        let _ = app.update(Msg::EyeDimToggle(true));
        assert!(app.eyes.looks.moving());
        std::thread::sleep(Duration::from_millis(650));
        // A second passing starts nothing.
        let _ = app.update(Msg::EyeReminderToggle(true));
        std::thread::sleep(Duration::from_millis(650));
        let next = Instant::now() + Duration::from_secs(1);
        app.eyes.timer.advance(next, true, false);
        let _ = app.update(Msg::EyeLetGo);
        assert!(!app.eyes.looks.moving());
        // Out of focus nothing would be drawn on the way.
        app.focused = false;
        let _ = app.update(Msg::EyeMore(true));
        assert!(!app.eyes.looks.moving() && app.eyes.more);
        let _ = app.update(Msg::EyeLater(true));
        let _ = app.update(Msg::EyeColours(true));
        let _ = app.update(Msg::Tab(sauron::cli::Tab::Home));
        assert!(!app.eyes.on_page && !app.eyes.later);
        assert!(!app.eyes.more && !app.eyes.colours);
        std::fs::remove_dir_all(home).unwrap();
    }
}
