//! Eyes on the pill: its glass is lit in the dimming's colour while the
//! screen is dimmed, and a line under the time fills until the next break.
//! With the pointer resting on the time, the hours turn into "Dim 40%" and
//! "Break 12m", and the pill is a slider: slid left or right it dims less or
//! more, a click turns either on or off. Left, the hours are back.
//!
//! Here: what the pointer does and how it all moves, on a clock that's
//! passed in. `paint::pill` draws it from [`Lit`].
use super::{
    bloom::{Colour, Melting},
    island::ease,
    model::{Eyes, EyesCmd},
};
use sauron::eye_comfort::DIM_AT_FIRST;
use std::time::{Duration, Instant};

/// How long the pointer rests on the time before the words change, and how
/// long it's away before they change back.
const OPENS: Duration = Duration::from_millis(300);
const SHUTS: Duration = Duration::from_millis(350);
/// How long the words take to melt away, wait to come, and come.
const MELTS: (f32, f32, f32) = (0.26, 0.09, 0.36);
/// How far the pointer moves before a press is a slide.
const SLIDES: i32 = 5;
/// How long it shows itself, once the pill said how to get to it.
const SHOWS: Duration = Duration::from_millis(3600);
/// How long its words take to be read, coming by themselves.
const COMES: Duration = Duration::from_millis(700);
/// What was chosen here shows until the app has it too, or this long.
const TRUSTS: Duration = Duration::from_millis(1000);
/// A slide is told and drawn once a frame at most.
const FRAME: Duration = Duration::from_millis(16);
/// One notch of the wheel.
const NOTCH: u8 = 5;
/// The least dimming that comes back once it was slid down to nothing: less
/// would hardly look on.
const BACK_TO: u8 = 10;

/// The level a slide to nothing goes back to, from `level`.
fn back(level: u8) -> u8 {
    match level {
        0 => DIM_AT_FIRST,
        level => level.max(BACK_TO),
    }
}

/// What's beside the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Row {
    /// The hours, and the date.
    #[default]
    Hours,
    /// "Dim 40%", "Break 12m".
    Open,
    /// The level alone, while it's slid.
    Held,
}

/// The two words that can be clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Dim,
    Breaks,
}

/// A number on its way.
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: f32,
    to: f32,
    at: Instant,
    takes: f32,
}

impl Glide {
    fn at(v: f32, now: Instant) -> Self {
        Self {
            from: v,
            to: v,
            at: now,
            takes: 0.,
        }
    }

    fn now(&self, now: Instant) -> f32 {
        if self.takes <= 0. {
            return self.to;
        }
        let t = now.saturating_duration_since(self.at).as_secs_f32();
        self.from + (self.to - self.from) * ease(t / self.takes)
    }

    /// Off to `to`, there in `takes` seconds (0: at once).
    fn go(&mut self, to: f32, takes: f32, now: Instant) {
        if (to - self.to).abs() > 1e-4 {
            *self = Self {
                from: self.now(now),
                to,
                at: now,
                takes,
            };
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.takes > 0. && now.saturating_duration_since(self.at).as_secs_f32() < self.takes + 0.03
    }
}

/// The pill held, and slid once it moved enough.
#[derive(Clone, Copy, Debug)]
struct Hand {
    x: i32,
    /// The word it was pressed on; none on the time, or the sign after it.
    part: Option<Part>,
    /// The level it was at, and the one a slide to nothing goes back to.
    from: u8,
    back: u8,
    slid: bool,
}

/// How Eyes looks on the pill at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Lit {
    pub says: Eyes,
    pub tone: Colour,
    /// How strongly all of the glass is lit, and the part of it that's
    /// filled (each from 0 to 1), and how far across that goes.
    pub glow: f32,
    pub fill: f32,
    pub share: f32,
    /// How much its light and its handle keep off the pill's start, where
    /// they'd hardly show: not while it's slid.
    pub off: f32,
    /// How much it's dimming at all, for the time's own tone.
    pub dim: f32,
    /// The line under the time: how much it's there, and how far it is.
    pub line: f32,
    pub done: f32,
    /// What's beside the time: how far it has come, and what's left of the
    /// last.
    pub row: Row,
    pub come: f32,
    pub was: Option<(Row, f32)>,
    /// The handle, and the light behind each word under the pointer.
    pub grip: f32,
    pub hot: [f32; 2],
}

/// Nothing of it: only the hours.
impl Default for Lit {
    fn default() -> Self {
        Self {
            says: Eyes::default(),
            tone: [0.; 3],
            glow: 0.,
            fill: 0.,
            share: 0.,
            off: 0.,
            dim: 0.,
            line: 0.,
            done: 0.,
            row: Row::Hours,
            come: 1.,
            was: None,
            grip: 0.,
            hot: [0.; 2],
        }
    }
}

impl Lit {
    /// How it looks at rest.
    pub fn still(says: Eyes) -> Self {
        Self {
            says,
            tone: says.colour(),
            glow: glow(&says, Row::Hours),
            dim: f32::from(u8::from(says.dim)),
            share: share(&says),
            off: f32::from(u8::from(says.dim)),
            line: f32::from(u8::from(says.next.is_some())),
            done: done(&says),
            ..Self::default()
        }
    }

    pub fn melting(&self) -> Melting<Row> {
        Melting {
            come: self.come,
            old: self.was,
            dir: 0.,
        }
    }
}

fn share(e: &Eyes) -> f32 {
    if e.dim {
        f32::from(e.level) / 100.
    } else {
        0.
    }
}

fn done(e: &Eyes) -> f32 {
    e.next.map_or(0., |n| f32::from(n.done) / 100.)
}

/// How strongly the glass is lit: more the darker the screen, and hardly
/// once the pill is the slider, whose fill shows it.
fn glow(e: &Eyes, row: Row) -> f32 {
    match (e.dim, row) {
        (false, _) => 0.,
        (true, Row::Hours) => 0.22 + 0.3 * share(e),
        (true, _) => 0.12,
    }
}

/// Eyes on the pill, as the island's worker keeps it.
pub struct EyesPill {
    motion: bool,
    /// What it shows: the app's, with what was just chosen here over it.
    says: Eyes,
    mine: Option<(bool, u8, Instant)>,
    row: Row,
    was: Row,
    turned: Instant,
    /// Whether the pointer asks for the words, and since when.
    asked: (bool, Instant),
    /// Showing itself, until then, with no pointer on it.
    showing: Option<Instant>,
    hand: Option<Hand>,
    hot: Option<Part>,
    /// Where the wheel's way down began: what it goes back to from nothing.
    rolled: Option<u8>,
    /// What the app is still to be told, and when next.
    owed: Option<EyesCmd>,
    frame: Instant,
    /// What was last drawn.
    drawn: (Eyes, Row, Option<Part>),
    tone: [Glide; 3],
    glow: Glide,
    fill: Glide,
    share: Glide,
    off: Glide,
    dim: Glide,
    line: Glide,
    done: Glide,
    hots: [Glide; 2],
}

impl EyesPill {
    pub fn new(now: Instant) -> Self {
        let zero = Glide::at(0., now);
        Self {
            motion: true,
            says: Eyes::default(),
            mine: None,
            row: Row::Hours,
            was: Row::Hours,
            turned: now.checked_sub(Duration::from_secs(9)).unwrap_or(now),
            asked: (false, now),
            showing: None,
            hand: None,
            hot: None,
            rolled: None,
            owed: None,
            frame: now,
            drawn: Default::default(),
            tone: Eyes::default().colour().map(|v| Glide::at(v, now)),
            glow: zero,
            fill: zero,
            share: zero,
            off: zero,
            dim: zero,
            line: zero,
            done: zero,
            hots: [zero; 2],
        }
    }

    pub fn set_motion(&mut self, motion: bool) {
        self.motion = motion;
    }

    /// The words are there: the pill can be slid.
    pub fn open(&self) -> bool {
        self.row != Row::Hours
    }

    /// The pill is in the person's hand.
    pub fn held(&self) -> bool {
        self.hand.is_some()
    }

    fn turn(&mut self, row: Row, now: Instant) {
        if row != self.row {
            self.was = std::mem::replace(&mut self.row, row);
            self.turned = now;
        }
        if row == Row::Hours {
            self.rolled = None;
        }
    }

    /// Time going by. `app`: Eyes as the app last said; `on_time`, `on_pill`:
    /// where the pointer is; `free`: nothing else has the pill. Whether
    /// anything shown changed.
    pub fn tick(
        &mut self,
        app: Eyes,
        (on_time, on_pill): (bool, bool),
        free: bool,
        now: Instant,
    ) -> bool {
        self.showing.take_if(|until| !free || now >= *until);
        if !free {
            // Something else has it: let go where it is.
            self.hand = None;
            self.asked = (false, now);
            self.turn(Row::Hours, now);
        } else if self.hand.is_none() {
            let points = if self.open() { on_pill } else { on_time };
            let wants = points || self.showing.is_some();
            if wants != self.asked.0 {
                self.asked = (wants, now);
            }
            let waits = if wants { OPENS } else { SHUTS };
            if wants != self.open() && now >= self.asked.1 + waits {
                self.turn(if wants { Row::Open } else { Row::Hours }, now);
            } else if self.row == Row::Held {
                self.turn(Row::Open, now);
            }
        }
        if !self.open() || self.hand.is_some_and(|h| h.slid) {
            self.hot = None;
        }
        // The app has what was chosen here, or never will.
        let same = |(on, level, _)| (app.dim, app.level) == (on, level);
        let held = self.hand.is_some() || self.owed.is_some();
        self.mine
            .take_if(|m| !held && (same(*m) || now >= m.2 + TRUSTS));
        self.says = app;
        if let Some((dim, level, _)) = self.mine {
            (self.says.dim, self.says.level) = (dim, level);
        }
        self.aim(now);
        let shows = (self.says, self.row, self.hot);
        // Slid, it's drawn once a frame at most, as it's told.
        if shows == self.drawn || self.held() && now < self.frame {
            return false;
        }
        self.drawn = shows;
        true
    }

    /// Everything goes where it should be.
    fn aim(&mut self, now: Instant) {
        let e = self.says;
        let slow = |s: f32| if self.motion { s } else { 0. };
        let slid = self.row == Row::Held;
        for (t, to) in self.tone.iter_mut().zip(e.colour()) {
            t.go(to, slow(0.5), now);
        }
        self.glow.go(glow(&e, self.row), slow(0.5), now);
        self.dim.go(f32::from(u8::from(e.dim)), slow(0.4), now);
        let fill = e.dim && self.open();
        self.fill.go(f32::from(u8::from(fill)), slow(0.4), now);
        // In the hand it's where the pointer is.
        self.share
            .go(share(&e), if slid { 0. } else { slow(0.6) }, now);
        let off = f32::from(u8::from(e.dim && !slid));
        self.off.go(off, if slid { 0. } else { slow(0.6) }, now);
        let line = f32::from(u8::from(e.next.is_some()));
        self.line.go(line, slow(0.4), now);
        // Minute by minute it only steps; a break put off, or the line just
        // come, glides.
        let far = (done(&e) - self.done.to).abs() > 0.05;
        if e.next.is_some() {
            self.done
                .go(done(&e), if far { slow(0.6) } else { 0. }, now);
        }
        for (h, part) in self.hots.iter_mut().zip([Part::Dim, Part::Breaks]) {
            let on = self.hot == Some(part);
            h.go(f32::from(u8::from(on)), slow(0.2), now);
        }
    }

    /// Turn into the slider by itself for a few seconds, for someone who
    /// doesn't know of it.
    pub fn show(&mut self, now: Instant) {
        self.showing = Some(now + SHOWS);
        // At once: nobody's pointer is passing by.
        self.asked = (true, now.checked_sub(OPENS).unwrap_or(now));
    }

    /// Whether a press on one of the words is meant for it: not while they
    /// come by themselves, under a pointer that was going for the hours.
    pub fn takes(&self, now: Instant) -> bool {
        let came = now.saturating_duration_since(self.turned) >= COMES;
        self.open() && (self.showing.is_none() || came)
    }

    /// The part under the pointer.
    pub fn point(&mut self, part: Option<Part>) {
        self.hot = part.filter(|_| self.open());
    }

    /// Pressed at `x`: on one of the words, or on the time (none).
    pub fn press(&mut self, part: Option<Part>, x: i32) {
        let e = self.says;
        self.rolled = None;
        self.hand = Some(Hand {
            x,
            part,
            from: if e.dim { e.level } else { 0 },
            // Off, a slide up and back down leaves what it remembers.
            back: if e.dim || e.level == 0 {
                back(e.level)
            } else {
                e.level
            },
            slid: false,
        });
    }

    /// Set it to `level`, off at 0 with `back` kept for next time.
    fn set(&mut self, level: i32, back: u8, now: Instant) {
        let level = level.clamp(0, 100) as u8;
        // Off already: no less to go.
        if level == 0 && !self.says.dim {
            return;
        }
        let (dim, level) = (level > 0, if level > 0 { level } else { back });
        if (self.says.dim, self.says.level) == (dim, level) {
            return;
        }
        (self.says.dim, self.says.level) = (dim, level);
        self.mine = Some((dim, level, now));
        self.owed = Some(EyesCmd::Dim { on: dim, level });
    }

    /// The pointer moved to `x` with the pill held, which is `w` wide.
    /// Whether it's slid, now or before.
    pub fn slide(&mut self, x: i32, w: f32, now: Instant) -> bool {
        let Some(h) = &mut self.hand else {
            return false;
        };
        let dx = x - h.x;
        h.slid |= dx.abs() >= SLIDES;
        if !h.slid {
            return false;
        }
        let h = *h;
        // In hand, it no longer shows itself.
        self.showing = None;
        self.turn(Row::Held, now);
        let level = f32::from(h.from) + dx as f32 * 100. / w.max(1.);
        self.set(level.round() as i32, h.back, now);
        true
    }

    /// Whether letting go at `x` is a plain click on the time, or the sign
    /// after it: theirs, not the slider's.
    pub fn clicks_through(&self, x: i32) -> bool {
        let plain = |h: Hand| h.part.is_none() && !h.slid && (x - h.x).abs() < SLIDES;
        self.hand.is_some_and(plain)
    }

    /// Let go of, `on` the pill or off it: a slide leaves it there, a click
    /// on a word turns that on or off.
    pub fn release(&mut self, on: bool, now: Instant) {
        let Some(h) = self.hand.take() else { return };
        if h.slid {
            self.turn(Row::Open, now);
            return;
        }
        // Pulled off it first: never mind.
        let Some(part) = h.part.filter(|_| on) else {
            return;
        };
        match part {
            Part::Dim if self.says.dim => {
                let level = self.says.level;
                self.set(0, level, now);
            }
            Part::Dim => {
                // As the app's own switch does.
                let level = match self.says.level {
                    0 => DIM_AT_FIRST,
                    level => level,
                };
                self.set(level.into(), level, now);
            }
            Part::Breaks => self.owed = Some(EyesCmd::Breaks(self.says.next.is_none())),
        }
    }

    /// One notch of the wheel, up for darker.
    pub fn wheel(&mut self, up: bool, now: Instant) {
        if !self.open() || self.hand.is_some() {
            return;
        }
        let e = self.says;
        let level = if e.dim { i32::from(e.level) } else { 0 };
        if up {
            self.rolled = None;
            return self.set(level + i32::from(NOTCH), e.level, now);
        }
        if !e.dim {
            return;
        }
        let from = *self.rolled.get_or_insert(back(e.level));
        self.set(level - i32::from(NOTCH), from, now);
    }

    /// What the app is told now, once a frame at most while it's slid.
    pub fn told(&mut self, now: Instant) -> Option<EyesCmd> {
        if self.hand.is_some() && now < self.frame {
            return None;
        }
        self.frame = now + FRAME;
        self.owed.take()
    }

    /// When [`Self::tick`] or [`Self::told`] next has something to do by
    /// itself. (What's slid is both drawn and told then.)
    pub fn next(&self) -> Option<Instant> {
        let turns = (self.asked.0 != self.open() && self.hand.is_none())
            .then(|| self.asked.1 + if self.asked.0 { OPENS } else { SHUTS });
        let owed = self.owed.map(|_| self.frame);
        let trusts = self
            .mine
            .filter(|_| self.hand.is_none())
            .map(|m| m.2 + TRUSTS);
        [turns, owed, trusts, self.showing]
            .into_iter()
            .flatten()
            .min()
    }

    fn since(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.turned).as_secs_f32()
    }

    pub fn moving(&self, now: Instant) -> bool {
        let (_, waits, comes) = MELTS;
        let glides = self.tone.iter().chain(&self.hots).chain([
            &self.glow,
            &self.fill,
            &self.share,
            &self.off,
            &self.dim,
            &self.line,
            &self.done,
        ]);
        self.motion
            && (self.since(now) < waits + comes + 0.03 || glides.into_iter().any(|g| g.moving(now)))
    }

    /// How it looks now.
    pub fn lit(&self, now: Instant) -> Lit {
        let (goes, waits, comes) = MELTS;
        let t = if self.motion { self.since(now) } else { 9. };
        let left = 1. - ease(t / goes);
        let open = |row: Row| f32::from(u8::from(row != Row::Hours));
        let come = ease((t - waits) / comes);
        Lit {
            says: self.says,
            tone: self.tone.map(|g| g.now(now)),
            glow: self.glow.now(now),
            fill: self.fill.now(now),
            share: self.share.now(now),
            off: self.off.now(now),
            dim: self.dim.now(now),
            line: self.line.now(now),
            done: self.done.now(now),
            row: self.row,
            come,
            was: (left > 0. && self.was != self.row).then_some((self.was, left)),
            grip: open(self.was) + (open(self.row) - open(self.was)) * come,
            hot: self.hots.map(|g| g.now(now)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::NextBreak;
    use super::*;

    fn eyes(dim: bool, level: u8, mins: Option<u8>) -> Eyes {
        Eyes {
            dim,
            level,
            next: mins.map(|mins| NextBreak { mins, done: 40 }),
            ..Eyes::default()
        }
    }

    const ON: (bool, bool) = (true, true);
    const OFF: (bool, bool) = (false, false);

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }

    /// Open, `app` as it was said, the pointer on the time since `t`.
    fn opened(app: Eyes, t: Instant) -> EyesPill {
        let mut p = EyesPill::new(t);
        p.tick(app, ON, true, t);
        assert!(p.tick(app, ON, true, ms(t, 300)));
        assert!(p.open());
        p
    }

    #[test]
    fn the_words_come_once_the_pointer_rests_on_the_time_and_go_after_it() {
        let t = Instant::now();
        let app = eyes(true, 40, Some(12));
        let mut p = EyesPill::new(t);
        // Passed by: nothing.
        p.tick(app, ON, true, t);
        p.tick(app, OFF, true, ms(t, 200));
        p.tick(app, OFF, true, ms(t, 900));
        assert!(!p.open() && p.next().is_none());
        p.tick(app, ON, true, ms(t, 1000));
        assert_eq!(p.next(), Some(ms(t, 1300)));
        assert!(p.tick(app, ON, true, ms(t, 1300)));
        // On the pill it stays, off the time too; left a moment, it goes.
        p.tick(app, (false, true), true, ms(t, 5000));
        p.tick(app, OFF, true, ms(t, 5100));
        p.tick(app, (false, true), true, ms(t, 5200));
        assert!(p.open());
        p.tick(app, OFF, true, ms(t, 5300));
        p.tick(app, OFF, true, ms(t, 5649));
        assert!(p.open());
        p.tick(app, OFF, true, ms(t, 5650));
        assert!(!p.open());
        // A card over it takes it at once.
        let mut p = opened(app, t);
        p.tick(app, ON, false, ms(t, 310));
        assert!(!p.open() && p.next().is_none());
    }

    #[test]
    fn sliding_dims_as_far_as_the_pill_goes_and_nothing_turns_it_off() {
        let t = Instant::now();
        let app = eyes(true, 40, None);
        let mut p = opened(app, t);
        p.press(Some(Part::Dim), 500);
        // Not a slide yet.
        p.slide(504, 250., ms(t, 400));
        assert_eq!((p.says.level, p.told(ms(t, 400))), (40, None));
        p.slide(550, 250., ms(t, 420));
        p.tick(app, ON, true, ms(t, 420));
        assert_eq!((p.says.level, p.row), (60, Row::Held));
        let dim = |on, level| Some(EyesCmd::Dim { on, level });
        assert_eq!(p.told(ms(t, 420)), dim(true, 60));
        // Once a frame at most.
        p.slide(553, 250., ms(t, 425));
        assert_eq!(p.told(ms(t, 425)), None);
        assert_eq!(p.told(ms(t, 440)), dim(true, 61));
        p.slide(5000, 250., ms(t, 460));
        assert_eq!(p.told(ms(t, 460)), dim(true, 100));
        // To nothing: off, and it knows where it was.
        p.slide(100, 250., ms(t, 480));
        assert_eq!(p.told(ms(t, 480)), dim(false, 40));
        p.release(true, ms(t, 490));
        p.tick(app, ON, true, ms(t, 490));
        assert!(!p.says.dim && p.row == Row::Open, "the app isn't there yet");
        // The app has it: from here on it's the app's.
        p.tick(eyes(false, 40, None), ON, true, ms(t, 500));
        assert!(p.mine.is_none());
        p.press(Some(Part::Dim), 500);
        p.release(true, ms(t, 600));
        assert_eq!(p.told(ms(t, 600)), dim(true, 40));
    }

    #[test]
    fn a_choice_the_app_never_takes_is_given_up() {
        let t = Instant::now();
        let app = eyes(false, 25, None);
        let mut p = opened(app, t);
        p.wheel(true, ms(t, 400));
        assert_eq!(
            p.told(ms(t, 400)),
            Some(EyesCmd::Dim { on: true, level: 5 })
        );
        p.tick(app, ON, true, ms(t, 500));
        assert!(p.says.dim);
        assert_eq!(p.next(), Some(ms(t, 1400)));
        p.tick(app, ON, true, ms(t, 1400));
        assert!(!p.says.dim && p.next().is_none());
    }

    #[test]
    fn a_click_turns_breaks_on_or_off() {
        let t = Instant::now();
        for (now, then) in [(Some(12), false), (None, true)] {
            let mut p = opened(eyes(false, 25, now), t);
            p.press(Some(Part::Breaks), 10);
            p.release(true, ms(t, 400));
            assert_eq!(p.told(ms(t, 400)), Some(EyesCmd::Breaks(then)));
            assert_eq!(p.told(ms(t, 500)), None);
        }
        // Not pressed on it: a slide let go of over it clicks nothing.
        let mut p = opened(eyes(true, 50, Some(12)), t);
        p.press(Some(Part::Breaks), 10);
        p.slide(30, 200., ms(t, 400));
        p.release(true, ms(t, 420));
        let dim = EyesCmd::Dim {
            on: true,
            level: 60,
        };
        assert_eq!(p.told(ms(t, 420)), Some(dim));
    }

    /// The pointer is on the time as the words come: pressed right there,
    /// the pill slides too, and a plain click is still the time's.
    #[test]
    fn it_slides_from_the_time_as_well() {
        let t = Instant::now();
        let app = eyes(true, 40, Some(12));
        let mut p = opened(app, t);
        p.press(None, 500);
        assert!(p.clicks_through(503) && !p.clicks_through(420));
        assert!(!p.slide(503, 250., ms(t, 400)));
        assert!(p.slide(425, 250., ms(t, 420)));
        assert!(!p.clicks_through(500), "slid, it's no click any more");
        p.release(false, ms(t, 440));
        let dim = |on, level| Some(EyesCmd::Dim { on, level });
        assert_eq!(p.told(ms(t, 440)), dim(true, 10));
        let mut p = opened(app, t);
        p.press(None, 500);
        p.release(true, ms(t, 440));
        assert_eq!(p.told(ms(t, 440)), None);
        assert!(p.open() && !p.held());
    }

    #[test]
    fn a_press_pulled_off_the_pill_clicks_nothing() {
        let t = Instant::now();
        for part in [Part::Dim, Part::Breaks] {
            let mut p = opened(eyes(true, 40, Some(12)), t);
            p.press(Some(part), 500);
            p.slide(502, 250., ms(t, 400));
            p.release(false, ms(t, 420));
            assert_eq!((p.told(ms(t, 420)), p.says.level), (None, 40));
            assert!(!p.held());
        }
    }

    #[test]
    fn the_level_it_had_comes_back() {
        let t = Instant::now();
        let dim = |on, level| Some(EyesCmd::Dim { on, level });
        // Rolled down to nothing, notch by notch.
        let mut p = opened(eyes(true, 40, None), t);
        for i in 0..9 {
            p.wheel(false, ms(t, 400 + i));
        }
        assert_eq!(p.told(ms(t, 420)), dim(false, 40));
        p.press(Some(Part::Dim), 10);
        p.release(true, ms(t, 440));
        assert_eq!(p.told(ms(t, 440)), dim(true, 40));
        // Up in between: from there.
        for up in [false, true, true, true] {
            p.wheel(up, ms(t, 450));
        }
        for _ in 0..20 {
            p.wheel(false, ms(t, 460));
        }
        assert_eq!(p.told(ms(t, 480)), dim(false, 50));
        // Off already, down is nothing at all.
        let mut p = opened(eyes(false, 5, None), t);
        p.wheel(false, ms(t, 400));
        p.press(None, 500);
        p.slide(400, 250., ms(t, 410));
        assert_eq!(p.told(ms(t, 420)), None);
        p.slide(550, 250., ms(t, 430));
        p.slide(400, 250., ms(t, 440));
        p.release(true, ms(t, 450));
        assert_eq!(p.told(ms(t, 450)), dim(false, 5));
        // A click brings back a faint one as it was, and the app's own when
        // there's none.
        for (level, comes) in [(5, 5), (0, DIM_AT_FIRST)] {
            let mut p = opened(eyes(false, level, None), t);
            p.press(Some(Part::Dim), 10);
            p.release(true, ms(t, 440));
            assert_eq!(p.told(ms(t, 440)), dim(true, comes));
        }
    }

    /// It shows itself for a few seconds, and stays for a pointer that came
    /// meanwhile; anything else over the pill ends it.
    #[test]
    fn it_shows_itself_for_a_moment() {
        let t = Instant::now();
        let app = eyes(true, 40, Some(12));
        let shown = || {
            let mut p = EyesPill::new(t);
            p.tick(app, OFF, true, t);
            p.show(t);
            p.tick(app, OFF, true, t);
            assert!(p.open() && p.told(t).is_none());
            // Pressed as they come, it's for what was there.
            assert!(!p.takes(ms(t, 400)) && p.takes(ms(t, 800)));
            assert_eq!(p.next(), Some(t + SHOWS));
            p
        };
        let end = t + SHOWS;
        let mut p = shown();
        p.tick(app, OFF, true, end);
        assert!(p.open());
        assert_eq!(p.next(), Some(end + SHUTS));
        p.tick(app, OFF, true, end + SHUTS);
        assert!(!p.open() && p.next().is_none());
        let mut p = shown();
        p.tick(app, (false, true), true, end);
        p.tick(app, (false, true), true, end + SHUTS * 2);
        assert!(p.open());
        // Slid meanwhile, a word can be clicked right after.
        let mut p = shown();
        p.press(None, 100);
        assert!(p.slide(120, 200., ms(t, 1000)));
        p.release(true, ms(t, 1500));
        assert!(p.takes(ms(t, 1600)));
        let mut p = shown();
        p.tick(app, OFF, false, ms(t, 900));
        p.tick(app, OFF, true, ms(t, 1000));
        p.tick(app, OFF, true, ms(t, 2000));
        assert!(!p.open() && p.next().is_none());
    }

    #[test]
    fn it_comes_to_rest() {
        let t = Instant::now();
        let app = eyes(true, 40, Some(12));
        let mut p = EyesPill::new(t);
        p.tick(app, OFF, true, t);
        assert!(p.moving(ms(t, 100)));
        assert!(!p.moving(ms(t, 700)));
        // A minute less only steps.
        let later = eyes(true, 40, Some(11));
        assert!(p.tick(later, OFF, true, ms(t, 800)));
        assert!(!p.moving(ms(t, 800)));
        let rest = p.lit(ms(t, 800));
        let still = Lit::still(later);
        assert_eq!(rest.says, still.says);
        for (a, b) in [
            (rest.glow, still.glow),
            (rest.share, still.share),
            (rest.off, still.off),
            (rest.done, still.done),
            (rest.line, still.line),
            (rest.come, still.come),
        ] {
            assert!((a - b).abs() < 1e-3, "{a} {b}");
        }
        assert!(rest.was.is_none() && rest.grip == 0.);
        // Without motion it's there at once.
        p.set_motion(false);
        p.tick(eyes(false, 40, None), OFF, true, ms(t, 900));
        assert!(!p.moving(ms(t, 900)) && p.lit(ms(t, 900)).glow == 0.);
    }
}
