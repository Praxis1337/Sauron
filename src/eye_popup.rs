//! Always-on-top 20-second eye-break reminder window (`sauron --eye-break dark|light`),
//! a card on live glass ([`glass_card`]) with soft colours that drift slowly
//! while the break lasts, and nothing on it to look at: the eyes go far away.
//!
//! Runs as a lightweight separate process (same pattern as `popup.rs`) that
//! never takes the keyboard, so the reminder reaches the user even when Sauron
//! is minimized or in the background.
//! Exit codes report what the user chose:
//! - `0`: break finished or skipped (reset to configured interval)
//! - `20`: postpone 10 minutes
//! - `21`: postpone 30 minutes
//! - `22`: postpone 40 minutes
//!
//! `sauron --eye-break dark|light warn` is the small note shown 30 seconds
//! before, a pill at the top of the screen: it exits with `0` when the 30 s are
//! up, `23` for "Start now", or `20` for "Snooze 10 min".

use crate::{
    glass_card::{self, glass::rounded, pill, soft, At, Band, Card, Event, Room, Stage, BUTTON_H},
    popup::TURNS,
    theme::{alpha, pad, serif_font, ui_font, Colors},
};
use iced::{
    alignment,
    font::Weight,
    futures::channel::mpsc::{unbounded, UnboundedSender},
    widget::{column, container, image::Handle, mouse_area, row, stack, text, Space},
    Alignment, Element, Length, Subscription, Task,
};
use sauron::eye_comfort::{BREAK_DURATION_SECS, WARNING_SECS};
use std::{
    path::Path,
    process::{ExitCode, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};
use tiny_skia::{
    FillRule, GradientStop, LineCap, Mask, Paint, PathBuilder, Pixmap, Point, RadialGradient, Rect,
    SpreadMode, Stroke, Transform,
};

pub const CODE_DONE: i32 = 0;
pub const CODE_POSTPONE_10: i32 = 20;
pub const CODE_POSTPONE_30: i32 = 21;
pub const CODE_POSTPONE_40: i32 = 22;
pub const CODE_START_NOW: i32 = 23;

static EXIT_CODE: AtomicI32 = AtomicI32::new(CODE_DONE);

/// Outcome chosen by the user in the eye-break popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EyeBreakChoice {
    /// Break completed (20s elapsed) or dismissed cleanly.
    Done,
    /// Postpone the next reminder by `mins` minutes.
    Postpone(u16),
}

/// What the user did with the note before a break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningChoice {
    /// The 30 seconds ran out, or "Start now": the break begins.
    Start,
    /// "Snooze": the next break in `mins` minutes.
    Snooze(u16),
}

/// Wait for a card to close; meanwhile it isn't taken for a program
/// taking screenshots.
fn wait_for(mut card: std::process::Child) -> std::io::Result<std::process::ExitStatus> {
    let _own = sauron::screenshots::own_card(&card);
    card.wait()
}

/// Spawn `sauron --eye-break dark|light warn` and wait for it.
pub fn show_warning(program: &Path, dark: bool, calm: bool) -> Result<WarningChoice, String> {
    let mode = if dark { "dark" } else { "light" };
    let status = glass_card::command(program, calm)
        .args(["--eye-break", mode, "warn"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(wait_for)
        .map_err(|e| format!("Could not open the eye-break note: {e}"))?;
    match status.code() {
        Some(CODE_POSTPONE_10) => Ok(WarningChoice::Snooze(10)),
        Some(CODE_DONE | CODE_START_NOW) | None => Ok(WarningChoice::Start),
        Some(code) => Err(format!("Eye-break note exited with code {code}")),
    }
}

/// Spawn `sauron --eye-break dark|light` and wait for the user's choice.
/// Without `later` it can't be put off.
pub fn show(program: &Path, dark: bool, calm: bool, later: bool) -> Result<EyeBreakChoice, String> {
    let mode = if dark { "dark" } else { "light" };
    let status = glass_card::command(program, calm)
        .args(["--eye-break", mode])
        .args((!later).then_some("once"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(wait_for)
        .map_err(|e| format!("Could not open eye-break window: {e}"))?;
    match status.code() {
        Some(CODE_DONE) => Ok(EyeBreakChoice::Done),
        Some(CODE_POSTPONE_10) => Ok(EyeBreakChoice::Postpone(10)),
        Some(CODE_POSTPONE_30) => Ok(EyeBreakChoice::Postpone(30)),
        Some(CODE_POSTPONE_40) => Ok(EyeBreakChoice::Postpone(40)),
        Some(code) => Err(format!("Eye-break window exited with code {code}")),
        None => Ok(EyeBreakChoice::Done),
    }
}

/// How often what counts down is drawn again: smoothly, or with Reduce
/// motion only as the seconds change.
fn step(calm: bool) -> Duration {
    Duration::from_millis(if calm { 200 } else { 33 })
}

/// Counting starts once the window can be seen, but no later than this.
const SEEN_BY: Duration = Duration::from_secs(4);

#[derive(Clone, Debug)]
enum Msg {
    Window(Event),
    Tick,
    /// Done with it, with this exit code.
    Finish(i32),
    /// Asked for later: when?
    Later,
    /// Pressed outside the buttons: move the window.
    Drag,
}

impl From<Event> for Msg {
    fn from(event: Event) -> Self {
        Msg::Window(event)
    }
}

/// Counts down from when the window is first seen.
struct Countdown {
    lasts: u32,
    since: Option<Instant>,
    /// How much of it has passed, 0 to 1, when last looked at.
    gone: f32,
}

impl Countdown {
    fn new(lasts: u32) -> Self {
        Self {
            lasts,
            since: None,
            gone: 0.,
        }
    }

    /// Look at the time again; true when it's up.
    fn look(&mut self, opened: Instant, seen: bool, now: Instant) -> bool {
        if self.since.is_none() && (seen || now >= opened + SEEN_BY) {
            self.since = Some(now);
        }
        let passed = self
            .since
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.gone = (passed.as_secs_f32() / self.lasts as f32).min(1.);
        passed >= Duration::from_secs(self.lasts.into())
    }

    fn left(&self) -> u32 {
        ((1. - self.gone) * self.lasts as f32).ceil() as u32
    }

    /// The seconds passed.
    fn passed(&self) -> f32 {
        self.gone * self.lasts as f32
    }
}

/// Entry point when launched as `sauron --eye-break dark|light warn`: the
/// pill at the top of the screen, 30 seconds before a break.
pub fn run_warning(mode: &str) -> ExitCode {
    let calm = glass_card::from_app();
    let (out, heard) = unbounded();
    ended(glass_card::run(
        Note::new(mode != "light", calm, out),
        heard,
    ))
}

/// Entry point when launched as `sauron --eye-break dark|light`, with `once`
/// after it when it can't be put off.
pub fn run(mode: &str, can_wait: bool) -> ExitCode {
    let calm = glass_card::from_app();
    let (out, heard) = unbounded();
    ended(glass_card::run(
        Break::new(mode != "light", calm, can_wait, out),
        heard,
    ))
}

/// What the person chose, as the exit code the main app reads.
fn ended(run: iced::Result) -> ExitCode {
    match run {
        Ok(()) => ExitCode::from(EXIT_CODE.load(Ordering::SeqCst) as u8),
        Err(_) => ExitCode::from(1),
    }
}

/// The pill, in points.
const NOTE_W: f32 = 400.;
const NOTE_H: f32 = 64.;
const RING: f32 = 42.;

const NOTE: Room = Room {
    width: NOTE_W,
    tallest: NOTE_H,
    radius: NOTE_H / 2.,
    side: 12.,
    // Clear of the top bar.
    at: At::Top(44.),
    tint: (184, 204),
};

struct Note {
    stage: Stage<Msg>,
    time: Countdown,
    ring: Handle,
}

impl Note {
    fn new(dark: bool, calm: bool, out: UnboundedSender<Msg>) -> Self {
        let mut note = Self {
            stage: Stage::new(NOTE, dark, calm, out),
            time: Countdown::new(WARNING_SECS),
            ring: Handle::from_rgba(1, 1, vec![0; 4]),
        };
        note.draw(1.);
        note
    }

    fn draw(&mut self, scale: f32) {
        self.ring = ring(self.time.gone, scale, self.stage.colors()).unwrap_or(self.ring.clone());
    }
}

impl Card for Note {
    type Msg = Msg;
    const TITLE: &'static str = "Sauron · Eye break soon";
    const ID: &'static str = "sauron-eye-break";

    fn stage(&self) -> &Stage<Msg> {
        &self.stage
    }

    fn stage_mut(&mut self) -> &mut Stage<Msg> {
        &mut self.stage
    }

    fn height(&self) -> f32 {
        NOTE_H
    }

    fn bands(&self) -> Vec<Band> {
        vec![Band { y: 0., h: NOTE_H }]
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Window(event) => {
                if let Event::Raw(_, scale) = event {
                    self.draw(scale);
                }
                return self.heard(event);
            }
            _ if self.stage.leaving() => {}
            Msg::Tick => {
                let seen = self.stage.still();
                if self.time.look(self.stage.started, seen, Instant::now()) {
                    return finish(self, CODE_DONE);
                }
                self.draw(self.stage.scale());
            }
            Msg::Finish(code) => return finish(self, code),
            Msg::Drag => self.stage.drag(),
            Msg::Later => {}
        }
        Task::none()
    }

    fn watch(&self) -> Subscription<Msg> {
        iced::time::every(step(self.stage.calm)).map(|_| Msg::Tick)
    }

    fn words(&self) -> Element<'_, Msg> {
        let k = self.stage.colors();
        let bold = |s: String, size| {
            text(s)
                .size(size)
                .font(ui_font(Weight::Semibold))
                .color(k.text)
                .wrapping(text::Wrapping::None)
        };
        let ring = stack![
            iced::widget::image(self.ring.clone())
                .width(RING)
                .height(RING),
            container(bold(self.time.left().to_string(), 14.))
                .center_x(RING)
                .center_y(RING),
        ];
        let all = row![
            ring,
            bold("Eye break soon".into(), 14.),
            Space::new().width(Length::Fill),
            pill(k, "Snooze", Msg::Finish(CODE_POSTPONE_10), false, 15.),
            pill(k, "Start", Msg::Finish(CODE_START_NOW), true, 15.),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let all = container(all)
            .width(NOTE_W)
            .height(NOTE_H)
            .padding(pad(0., 14., 0., 11.))
            .align_y(alignment::Vertical::Center);
        mouse_area(all).on_press(Msg::Drag).into()
    }
}

/// Close it, with `code` for the main app.
fn finish<C: Card<Msg = Msg>>(card: &mut C, code: i32) -> Task<Msg> {
    EXIT_CODE.store(code, Ordering::SeqCst);
    card.leave()
}

/// The break's card, in points.
const CARD_W: f32 = 400.;
const COLOURS_H: f32 = 210.;
const SIDE: f32 = 22.;
const RADIUS: f32 = 24.;
const TOP: f32 = 16.;
const TITLE_H: f32 = 34.;
const LINE_H: f32 = 18.;
const GAP: f32 = 16.;
const BOTTOM: f32 = 20.;
const WORDS: f32 = TITLE_H + LINE_H;
const CARD_H: f32 = COLOURS_H + TOP + WORDS + GAP + BUTTON_H + BOTTOM;

const BREAK: Room = Room {
    width: CARD_W,
    tallest: CARD_H,
    radius: RADIUS,
    side: SIDE,
    at: At::Middle,
    tint: (184, 204),
};

struct Break {
    stage: Stage<Msg>,
    time: Countdown,
    colours: Handle,
    /// It can be put off.
    can_wait: bool,
    /// When "Later" was pressed: how much later?
    later: Option<Instant>,
}

impl Break {
    fn new(dark: bool, calm: bool, can_wait: bool, out: UnboundedSender<Msg>) -> Self {
        let mut it = Self {
            stage: Stage::new(BREAK, dark, calm, out),
            time: Countdown::new(BREAK_DURATION_SECS),
            colours: Handle::from_rgba(1, 1, vec![0; 4]),
            can_wait,
            later: None,
        };
        it.draw(1.);
        it
    }

    fn draw(&mut self, scale: f32) {
        let wash = if self.stage.calm {
            Wash::STILL
        } else {
            Wash::at(self.time.passed(), self.time.lasts as f32)
        };
        self.colours = colours(wash, scale).unwrap_or(self.colours.clone());
    }

    /// The seconds left. A new number rises in as the last one leaves.
    fn seconds(&self) -> Element<'_, Msg> {
        let ink = self.stage.colors().text;
        let left = self.time.left();
        let number = |n: u32, down: f32, there: f32| {
            container(
                text(n.to_string())
                    .size(62)
                    .font(serif_font())
                    .color(alpha(ink, there)),
            )
            .padding(pad(NUMBER_Y + down, 0., 0., SIDE))
        };
        let since = self.time.passed().fract();
        if self.stage.calm || left == self.time.lasts || since >= ROLL {
            return number(left, 0., 1.).into();
        }
        let (gone, come) = (
            ease_out(since / (ROLL * 0.6)),
            ease_out((since - ROLL * 0.2) / (ROLL * 0.8)),
        );
        stack![
            number(left + 1, -NUMBER_RISE * gone, 1. - gone),
            number(left, NUMBER_RISE * (1. - come), come),
        ]
        .into()
    }
}

impl Card for Break {
    type Msg = Msg;
    const TITLE: &'static str = "Sauron · Eye Break";
    const ID: &'static str = "sauron-eye-break";

    fn stage(&self) -> &Stage<Msg> {
        &self.stage
    }

    fn stage_mut(&mut self) -> &mut Stage<Msg> {
        &mut self.stage
    }

    fn height(&self) -> f32 {
        CARD_H
    }

    fn bands(&self) -> Vec<Band> {
        let band = |y, h| Band { y, h };
        let words = COLOURS_H + TOP;
        vec![
            band(0., COLOURS_H),
            band(words, WORDS),
            band(words + WORDS + GAP, BUTTON_H),
        ]
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Window(event) => {
                if let Event::Raw(_, scale) = event {
                    self.draw(scale);
                }
                return self.heard(event);
            }
            _ if self.stage.leaving() => {}
            Msg::Tick => {
                let seen = self.stage.still();
                if self.time.look(self.stage.started, seen, Instant::now()) {
                    return finish(self, CODE_DONE);
                }
                self.draw(self.stage.scale());
            }
            // The other half of a double-click on Later isn't an answer: the
            // buttons that took its place are under it.
            Msg::Finish(_) if self.later.is_some_and(|at| at.elapsed() < TURNS) => {}
            Msg::Finish(code) => return finish(self, code),
            Msg::Later => self.go(|it| it.later = Some(Instant::now())),
            Msg::Drag => self.stage.drag(),
        }
        Task::none()
    }

    fn watch(&self) -> Subscription<Msg> {
        iced::time::every(step(self.stage.calm)).map(|_| Msg::Tick)
    }

    fn words(&self) -> Element<'_, Msg> {
        let k = self.stage.colors();
        let top = stack![
            iced::widget::image(self.colours.clone())
                .width(CARD_W)
                .height(COLOURS_H),
            self.seconds(),
        ];
        let title = text("Look at something far away")
            .size(25)
            .font(serif_font())
            .color(k.text)
            .wrapping(text::Wrapping::None);
        let line = text("About 6 m, and blink gently.").size(13).color(soft(k));
        let buttons = if self.later.is_some() {
            row![
                pill(k, "10 min", Msg::Finish(CODE_POSTPONE_10), false, 16.),
                pill(k, "30 min", Msg::Finish(CODE_POSTPONE_30), false, 16.),
                pill(k, "40 min", Msg::Finish(CODE_POSTPONE_40), false, 16.),
            ]
        } else {
            row![]
                .push(
                    self.can_wait
                        .then(|| pill(k, "Later", Msg::Later, false, 18.)),
                )
                .push(pill(k, "Done", Msg::Finish(CODE_DONE), true, 18.))
        };
        let body = column![
            container(title).height(TITLE_H),
            container(line).height(LINE_H),
            Space::new().height(GAP),
            buttons.spacing(8),
        ]
        .width(CARD_W - 2. * SIDE);
        let card = column![top, container(body).padding(pad(TOP, SIDE, BOTTOM, SIDE))];
        mouse_area(card).on_press(Msg::Drag).into()
    }
}

/// The ring round the seconds left: what's `gone` opens it from the top.
fn ring(gone: f32, scale: f32, k: Colors) -> Option<Handle> {
    let px = (RING * scale).round() as u32;
    let mut out = Pixmap::new(px, px)?;
    let (mid, r) = (RING / 2., RING / 2. - 2.5);
    let arc = |from: f32, to: f32| {
        let mut p = PathBuilder::new();
        for i in 0..=72 {
            let a = (from + (to - from) * i as f32 / 72.) * std::f32::consts::TAU;
            let (x, y) = (mid + r * a.sin(), mid - r * a.cos());
            if i == 0 {
                p.move_to(x, y);
            } else {
                p.line_to(x, y);
            }
        }
        p.finish()
    };
    let stroke = Stroke {
        width: 3.5,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let place = Transform::from_scale(scale, scale);
    for (path, c) in [
        (arc(0., 1.), glass_card::track(k)),
        (arc(gone.min(0.999), 1.), k.accent),
    ] {
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color(tiny_skia::Color::from_rgba(c.r, c.g, c.b, c.a)?);
        out.stroke_path(&path?, &paint, &stroke, place, None);
    }
    Some(glass_card::glass::handle(out))
}

/// Where the seconds stand, how far a new number rises, and for how much of
/// its second.
const NUMBER_Y: f32 = 8.;
const NUMBER_RISE: f32 = 12.;
const ROLL: f32 = 0.42;

fn ease_out(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// How the colours are at a moment of the break.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wash {
    /// How far along their drift.
    turn: f32,
    /// How far they reach, and how strong they are, of all they can.
    reach: f32,
    strong: f32,
}

impl Wash {
    /// With Reduce motion.
    const STILL: Self = Self {
        turn: 0.,
        reach: 1.,
        strong: 1.,
    };
    /// They bloom once the card stands, swell and settle as slow breaths do,
    /// and sink into the glass before it folds, all in seconds.
    const BLOOM: f32 = 1.8;
    const BREATH: f32 = 5.;
    const SINK: f32 = 1.2;

    fn at(passed: f32, lasts: f32) -> Self {
        let bloom = ease_out(passed / Self::BLOOM);
        let breath = (passed / Self::BREATH * std::f32::consts::TAU).sin();
        let sink = ((lasts - passed) / Self::SINK).clamp(0., 1.);
        let sink = sink * sink * (3. - 2. * sink);
        // Calmer and calmer as it goes.
        let calmer = 1. - 0.25 * passed / lasts;
        Self {
            turn: passed * 0.32,
            reach: (0.6 + 0.4 * bloom) * (1. + 0.08 * breath),
            strong: (0.3 + 0.7 * bloom) * (1. + 0.12 * breath) * calmer * sink,
        }
    }
}

/// Where each colour rests on the picture, how far it reaches, what it is and
/// how strong.
const COLOURS: [(f32, f32, f32, [u8; 3], f32); 4] = [
    (70., 60., 200., [233, 109, 72], 0.8),
    (330., 40., 190., [116, 120, 222], 0.72),
    (210., 200., 200., [66, 160, 140], 0.62),
    (380., 190., 150., [240, 178, 92], 0.7),
];

/// Soft colours over the glass, as `wash` has them. They melt into the glass at the bottom, inside the
/// card's rounded top corners.
fn colours(wash: Wash, scale: f32) -> Option<Handle> {
    let px = |v: f32| (v * scale).round() as u32;
    let mut out = Pixmap::new(px(CARD_W), px(COLOURS_H))?;
    let at = Transform::from_scale(scale, scale);
    let all = Rect::from_xywh(0., 0., CARD_W, COLOURS_H)?;
    for (i, (x, y, reach, [r, g, b], strong)) in COLOURS.into_iter().enumerate() {
        let i = i as f32;
        let middle = Point::from_xy(
            x + 44. * (wash.turn + i * 1.9).sin(),
            y + 26. * (wash.turn * 1.3 + i * 2.4).cos(),
        );
        let strong = (strong * wash.strong).min(1.);
        let stop = |at, much: f32| {
            let a = (strong * much * 255.).round() as u8;
            GradientStop::new(at, tiny_skia::Color::from_rgba8(r, g, b, a))
        };
        let paint = Paint {
            shader: RadialGradient::new(
                middle,
                middle,
                reach * wash.reach,
                vec![stop(0., 1.), stop(0.5, 0.45), stop(1., 0.)],
                SpreadMode::Pad,
                Transform::identity(),
            )?,
            ..Paint::default()
        };
        out.fill_rect(all, &paint, at, None);
    }
    // Whole down to its middle, then less and less.
    let (w, h) = (out.width() as usize, out.height() as f32);
    for (y, row) in out.data_mut().chunks_exact_mut(w * 4).enumerate() {
        let left = (2. - 2. * (y as f32 + 0.5) / h).min(1.);
        for v in row {
            *v = (f32::from(*v) * left).round() as u8;
        }
    }
    let mut card = Mask::new(out.width(), out.height())?;
    let edge = rounded((0., 0., CARD_W, COLOURS_H + 2. * RADIUS), RADIUS)?;
    card.fill_path(&edge, FillRule::Winding, true, at);
    out.apply_mask(&card);
    Some(glass_card::glass::handle(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_card::tests::{as_tall_as_said, main_button_is_last, words_end_as_they_stand};

    #[test]
    fn the_break_and_its_note_are_as_tall_as_they_say() {
        as_tall_as_said(&Note::new(true, true, unbounded().0));
        as_tall_as_said(&Break::new(false, true, false, unbounded().0));
        let mut it = Break::new(false, true, true, unbounded().0);
        as_tall_as_said(&it);
        let _ = it.update(Msg::Later);
        assert!(it.later.is_some());
        as_tall_as_said(&it);
        words_end_as_they_stand(it);
        words_end_as_they_stand(Note::new(true, true, unbounded().0));
    }

    #[test]
    fn the_solid_button_is_last() {
        for dark in [true, false] {
            main_button_is_last(&Note::new(dark, true, unbounded().0));
            for can_wait in [true, false] {
                main_button_is_last(&Break::new(dark, true, can_wait, unbounded().0));
            }
        }
    }

    #[test]
    fn a_double_click_on_later_doesn_t_choose_how_much() {
        let mut it = Break::new(true, true, true, unbounded().0);
        let _ = it.update(Msg::Later);
        // "10 min" is now where Later was.
        let _ = it.update(Msg::Finish(CODE_POSTPONE_10));
        assert!(it.later.is_some() && !it.stage.leaving());
        // Pressed once it could be read, it's an answer.
        it.later = Instant::now().checked_sub(TURNS);
        let _ = it.update(Msg::Finish(CODE_POSTPONE_10));
        assert!(it.stage.leaving());
    }

    #[test]
    fn it_counts_from_when_it_can_be_seen() {
        let start = Instant::now();
        let after = |ms: u64| start + Duration::from_millis(ms);
        let mut time = Countdown::new(20);
        assert!(!time.look(start, false, after(900)));
        assert_eq!((time.left(), time.gone), (20, 0.));
        assert!(!time.look(start, true, after(1000)));
        assert!(!time.look(start, true, after(11_500)));
        assert_eq!(time.left(), 10);
        assert!(!time.look(start, true, after(20_900)));
        assert_eq!(time.left(), 1);
        assert!(time.look(start, true, after(21_000)));
        // Never seen: it doesn't wait forever.
        let mut time = Countdown::new(20);
        assert!(!time.look(start, false, after(4000)));
        assert!(time.look(start, false, after(24_000)));
    }

    #[test]
    fn the_colours_drift_and_melt_into_the_glass() {
        let picture = |passed| match colours(Wash::at(passed, 20.), 1.).unwrap() {
            Handle::Rgba { pixels, .. } => pixels,
            _ => unreachable!(),
        };
        let alpha = |p: &[u8], x: usize, y: usize| p[(y * CARD_W as usize + x) * 4 + 3];
        let (first, last) = (picture(2.), picture(15.));
        assert!(first != last);
        for p in [&first, &last] {
            // Its corners are the card's, and it ends without an edge.
            assert_eq!(alpha(p, 0, 0), 0);
            assert!((0..CARD_W as usize).any(|x| alpha(p, x, 60) > 100));
            assert!((0..CARD_W as usize).all(|x| alpha(p, x, COLOURS_H as usize - 1) < 4));
        }
    }

    #[test]
    fn the_colours_bloom_breathe_and_sink_without_a_jump() {
        let at = |passed| Wash::at(passed, 20.);
        assert!(at(0.).strong < 0.35 && at(2.).strong > 0.9);
        assert!(at(20.).strong == 0.);
        for i in 0..600 {
            let (a, b) = (at(i as f32 / 30.), at((i + 1) as f32 / 30.));
            assert!((a.strong - b.strong).abs() < 0.06 && (a.reach - b.reach).abs() < 0.04);
        }
    }

    #[test]
    fn reduce_motion_keeps_the_colours_still() {
        let bytes = |it: &Break| match &it.colours {
            Handle::Rgba { pixels, .. } => pixels.clone(),
            _ => unreachable!(),
        };
        for calm in [true, false] {
            let mut it = Break::new(true, calm, true, unbounded().0);
            let before = bytes(&it);
            it.time.gone = 0.5;
            it.draw(1.);
            assert_eq!(bytes(&it) == before, calm);
        }
    }
}
