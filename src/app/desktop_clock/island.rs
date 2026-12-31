//! The timer on the top bar as an island: a capsule that springs to fit what
//! it shows and, like one shape, grows into a short alert, then folds back.
//! Pure state and timing, so it can be tested; the drawing is in `paint` and
//! the windows in `x11`.
use super::moment::Sign;
use std::time::{Duration, Instant};

/// How tall an alert grows.
pub const ALERT_H: f32 = 38.;
/// The card the island grows into on a click: the notifications beside the
/// month's calendar and the day's time, as in GNOME's own.
pub const CAL: (f32, f32) = (LIST_W + CAL_COL, 427.);
/// The calendar's column, on the card's right.
pub const CAL_COL: f32 = 284.;
/// The card for what's playing, grown out of the capsule's Now zone (with
/// room for the Now card's tabs at its top: without them it's 224 tall).
pub const MEDIA: (f32, f32) = (420., 262.);
/// The Focus timer's card: its ring, the task, and its buttons.
pub const FOCUS: (f32, f32) = (396., 182.);
/// A notification's banner, one line to peek: its height, and the widest
/// it gets.
pub const PEEK_H: f32 = 34.;
pub const PEEK_MOST: f32 = 440.;
/// The banner opened under the pointer, with its buttons.
pub const NOTICE: (f32, f32) = (400., 104.);
/// What the island asks: its card's width, and its height with one line of
/// text; a second line makes it as much taller.
pub const ASK: (f32, f32) = (390., 112.);
pub const ASK_LINE: f32 = 17.;
/// The width of the notifications' column, on the card's left.
pub const LIST_W: f32 = 360.;
/// The tallest a card gets, and how far one may spring past that.
pub const CARD_MOST: f32 = 432.;
pub const CARD_ROOM: f32 = 440.;
/// The grown window's size: room for the biggest card, and for its shadow
/// round it.
pub const GROWN_H: i32 = 480;
pub const GROWN_W: i32 = 740;
/// The idle reminder's window, above the bottom of the screen: its pill,
/// and room for it to spring open and for its shadow.
pub const REMINDER: (i32, i32) = (410, 140);

/// How long the tabs' highlight takes to glide to the new one.
const GLIDE: f32 = 0.42;
/// How far a page slides as the tabs switch.
pub const SLIDE: f32 = 40.;

/// How long the capsule's width springs to a new one.
const WIDTH_SPRING: f32 = 0.5;
/// The music bars spring out after a beat (delay, length), and tuck away
/// (length).
const BUBBLE_IN: (f32, f32) = (0.05, 0.55);
const BUBBLE_OUT: f32 = 0.3;
/// How long the bars count as moving: a little past the longer of the two.
const BUBBLE_MOVES: f32 = 0.65;
const _: () = assert!(BUBBLE_MOVES > BUBBLE_IN.0 + BUBBLE_IN.1 && BUBBLE_MOVES > BUBBLE_OUT);
/// How long the Status zone's sign takes to come out of the blur, and the
/// one before it to go.
const SIGN_COMES: f32 = 0.6;
const SIGN_GOES: f32 = 0.3;
/// How long the volume's line takes to melt in over the bars, and out.
const LEVEL_MELTS: f32 = 0.3;
/// The light round a sign that breathes once: how long it opens, stays and
/// sinks; and how long after the sign it starts.
const BREATH: (f32, f32, f32) = (0.32, 0.15, 0.95);
const BREATH_AFTER: Duration = Duration::from_millis(280);
/// How long it takes to dim for GNOME's overview, and to light up after.
const DIMS: f32 = 0.3;
/// How long a card takes to fold as the overview opens.
const FOLD_AWAY: f32 = 0.2;
/// How long the grown shape takes to move to where it's going.
pub const MORPH_FOR: f32 = 0.8;
/// Long enough ago that anything started then is done moving.
const SETTLED: Duration = Duration::from_secs(5);

/// Something worth a moment of the island's attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    /// The idle reminder is counting down (stays while it lasts).
    Idle,
}

/// What the island is grown into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Compact,
    Alert(Alert),
    /// Grown into the calendar card on a click.
    Card,
    /// Grown into what's playing, with its buttons.
    Media,
    /// Grown into the Focus timer, with its buttons.
    Focus,
    /// A notification's banner, one line, for a few seconds.
    Notice,
    /// The banner opened under the pointer, with its buttons.
    NoticeFull,
    /// Something Sauron asks, with its buttons (an alert, an eye break, a
    /// Share offer): it stays until it's answered.
    Ask,
}

impl Mode {
    /// One of the cards a click opens: the pages behind the tabs.
    pub fn is_card(self) -> bool {
        matches!(self, Mode::Card | Mode::Focus | Mode::Media)
    }

    /// A banner, peeking or opened.
    pub fn is_banner(self) -> bool {
        matches!(self, Mode::Notice | Mode::NoticeFull)
    }

    /// The card's place among the tabs, left to right.
    fn page(self) -> Option<i8> {
        match self {
            Mode::Card => Some(0),
            Mode::Focus => Some(1),
            Mode::Media => Some(2),
            _ => None,
        }
    }
}

/// How the Status zone's sign looks at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignNow {
    /// How far it has come out of the blur (0 to 1), and what's left of the
    /// one before.
    pub come: f32,
    pub was: Option<(Sign, f32)>,
    /// How strong the light round it is as it breathes (0 to 1).
    pub breath: f32,
}

impl SignNow {
    /// Simply there.
    pub const STILL: Self = Self {
        come: 1.,
        was: None,
        breath: 0.,
    };
}

/// Where the grown window sits around the pill, on the monitor that holds
/// it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The window's top left corner, from the monitor's.
    pub x: i32,
    pub y: i32,
    /// How far right of the window's middle the pill's middle is: by the
    /// monitor's side the window stays on it, and the pill is off its
    /// middle.
    pub shift: f32,
    /// Which way the shapes grow from the pill.
    pub grow: Grow,
}

/// Which way the island's shapes grow from the pill, and from where in
/// the grown window: down from the pill's top edge, or up from its bottom
/// edge when the pill is low on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grow {
    pub up: bool,
    /// The pill's edge they grow from, down from the window's top.
    pub edge: f32,
}

impl Grow {
    /// Down from the window's top, the pill's top there (as the window is
    /// wherever there's room).
    pub const DOWN: Grow = Grow {
        up: false,
        edge: 0.,
    };
    /// Up from the window's bottom, the pill's bottom there.
    #[cfg(test)]
    pub const UP: Grow = Grow {
        up: true,
        edge: GROWN_H as f32,
    };

    /// The top of a shape `h` tall in the window: on the pill's edge,
    /// moved in only as far as it takes to stay in the window (and so on
    /// the monitor), when the monitor is too small for it either way.
    pub fn top(self, h: f32) -> f32 {
        let top = if self.up { self.edge - h } else { self.edge };
        top.min(GROWN_H as f32 - h).max(0.)
    }
}

/// Where the grown window goes for the pill's window `(x, y, w, h)` on a
/// monitor `w × h`: over the pill's middle and down from its top, kept on
/// the monitor sideways; up from its bottom when there's no room below.
/// When there's room neither way (a small display, the pill in its
/// middle) it grows the way with more room, the window kept on the
/// monitor.
pub fn spot((x, y, w, h): (i32, i32, i32, i32), (mw, mh): (i32, i32)) -> Spot {
    let middle = x + w / 2 - GROWN_W / 2;
    let gx = if mw < GROWN_W {
        // Narrower than the window: its card fits, the shadow doesn't. The
        // window is on the side of the monitor the pill is nearer to, so the
        // card, kept in the window, is kept on the monitor too.
        if middle < (mw - GROWN_W) / 2 {
            0
        } else {
            mw - GROWN_W
        }
    } else {
        middle.min(mw - GROWN_W).max(0)
    };
    let shift = (middle - gx) as f32;
    let (below, above) = (mh - y, y + h);
    let room = CARD_ROOM as i32;
    let up = below < room && (above >= room || above > below);
    let (gy, edge) = if up {
        let gy = (y + h - GROWN_H).max(0).min(mh - GROWN_H);
        (gy, y + h - gy)
    } else {
        let gy = y.min(mh - GROWN_H);
        (gy, y - gy)
    };
    Spot {
        x: gx,
        y: gy,
        shift,
        grow: Grow {
            up,
            edge: edge as f32,
        },
    }
}

/// A rounded rectangle's size, from the island's top (or, grown up, from
/// its bottom). `x`: how far its middle is from the window's middle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub x: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// Springs past the end a little (about 4%) and settles: CSS's
/// `cubic-bezier(.3, 1.32, .45, 1)`, close enough.
pub fn spring(t: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    if t >= 1. {
        return 1.;
    }
    let (c1, c3) = (1.1_f32, 2.1_f32);
    1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2)
}

/// Eases out without overshoot.
pub fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

fn secs(now: Instant, at: Instant) -> f32 {
    now.saturating_duration_since(at).as_secs_f32()
}

/// A moment long enough before `now` that anything started then is done.
fn long_ago(now: Instant) -> Instant {
    now.checked_sub(SETTLED).unwrap_or(now)
}

/// How far something is out: it springs in, and eases back out.
fn out_by((out, at): (bool, Instant), now: Instant, motion: bool) -> f32 {
    let t = secs(now, at);
    match (out, motion) {
        (_, false) => f32::from(u8::from(out)),
        (true, _) => spring((t - BUBBLE_IN.0) / BUBBLE_IN.1),
        (false, _) => 1. - ease(t / BUBBLE_OUT),
    }
}

/// How long the pointer stays before the island says the other hours, or goes
/// before it says the first again; and how long the light that comes with
/// them lasts (seconds).
const PEEK_WAITS: Duration = Duration::from_millis(110);
const PEEK_LIGHT: f32 = 1.7;

/// The island under the pointer: whether it is, how far what it says then
/// has come (0 to 1), and how strong the light with it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peek {
    pub on: bool,
    pub come: f32,
    pub light: f32,
}

pub struct Island {
    /// The capsule's width: moving from, to, and since when.
    width: (f32, f32, Instant),
    /// The same for the capsule beside it (0 while there's none); nothing
    /// before the first is known.
    side: Option<(f32, f32, Instant)>,
    /// Under the pointer, saying the other hours: whether it is, and since
    /// when; and what was asked for last, which comes a moment later.
    peek: (bool, Instant),
    asked: (bool, Instant),
    /// When the island started: the pulse and the music's bars keep
    /// time from here.
    pub content_at: Instant,
    /// The grown shape: what it is now, what it was, from which shape, since when.
    pub mode: Mode,
    pub was: Mode,
    from: Shape,
    pub since: Instant,
    /// The music bars in the capsule's Now zone: whether they're out,
    /// since when.
    bubble: (bool, Instant),
    /// The Status zone's sign, the one before it, and since when.
    sign: (Option<Sign>, Option<Sign>, Instant),
    /// The volume's line in the bars' place: whether it's there, the level
    /// it last had (percent), and since when.
    level: (bool, u8, Instant),
    /// When the light round it last started to breathe.
    breath: Instant,
    /// Whether GNOME's overview is open: cards fold quickly for it.
    hurry: bool,
    /// Dimmed for the overview: how far from, whether it is, since when.
    away: (f32, bool, Instant),
}

impl Island {
    pub fn new(now: Instant) -> Self {
        Self {
            width: (0., 0., now),
            side: None,
            peek: (false, long_ago(now)),
            asked: (false, long_ago(now)),
            content_at: now,
            mode: Mode::Compact,
            was: Mode::Compact,
            from: Shape::default(),
            since: long_ago(now),
            bubble: (false, long_ago(now)),
            sign: (None, None, long_ago(now)),
            level: (false, 0, long_ago(now)),
            breath: long_ago(now),
            hurry: false,
            away: (0., false, long_ago(now)),
        }
    }

    /// The capsule's width now. Without motion it jumps.
    pub fn width(&self, now: Instant, motion: bool) -> f32 {
        let (from, to, at) = self.width;
        if !motion || from == 0. {
            return to;
        }
        from + (to - from) * spring(secs(now, at) / WIDTH_SPRING)
    }

    /// Aim for a new width; the capsule springs there from where it is.
    pub fn aim(&mut self, to: f32, now: Instant, motion: bool) {
        if (to - self.width.1).abs() < 0.5 {
            return;
        }
        let from = if self.width.1 == 0. {
            0.
        } else {
            self.width(now, motion)
        };
        self.width = (from, to, now);
    }

    /// Aim the capsule beside it for a width: it comes out of the island,
    /// and goes back into it.
    pub fn aim_side(&mut self, to: f32, now: Instant, motion: bool) {
        self.side = match self.side {
            None => Some((to, to, long_ago(now))),
            Some(s) if (to - s.1).abs() < 0.5 => Some(s),
            Some(_) => Some((self.side_width(now, motion), to, now)),
        };
    }

    /// How wide the capsule beside it is now.
    pub fn side_width(&self, now: Instant, motion: bool) -> f32 {
        let Some((from, to, at)) = self.side else {
            return 0.;
        };
        if !motion {
            return to;
        }
        let t = secs(now, at) / WIDTH_SPRING;
        let done = if to > 0. { spring(t) } else { ease(t * 1.6) };
        (from + (to - from) * done).max(0.)
    }

    /// The pointer is on the island's own part, or isn't. Passing by does
    /// nothing: it has to stay a moment.
    pub fn ask_peek(&mut self, on: bool, now: Instant) {
        if on != self.asked.0 {
            self.asked = (on, now);
        }
    }

    /// Time going by. Whether what it says changes.
    pub fn tick_peek(&mut self, now: Instant) -> bool {
        let due = self.asked.0 != self.peek.0 && now >= self.asked.1 + PEEK_WAITS;
        if due {
            self.peek = (self.asked.0, now);
        }
        due
    }

    /// When [`Self::tick_peek`] next has something to do.
    pub fn next_peek(&self) -> Option<Instant> {
        (self.asked.0 != self.peek.0).then(|| self.asked.1 + PEEK_WAITS)
    }

    /// How that stands.
    pub fn peek(&self, now: Instant, motion: bool) -> Peek {
        let (on, at) = self.peek;
        let t = if motion { secs(now, at) } else { 9. };
        let lit = (t / PEEK_LIGHT).min(1.);
        Peek {
            on,
            come: ease((t - 0.04) / 0.36),
            light: if on {
                (lit * std::f32::consts::PI).sin()
            } else {
                0.
            },
        }
    }

    /// The alert to show now, if any.
    pub fn alert(&self, idle: bool) -> Option<Alert> {
        idle.then_some(Alert::Idle)
    }

    /// Bring out or tuck away the music bars as something starts or stops
    /// playing.
    pub fn set_bubble(&mut self, out: bool, now: Instant) {
        if out != self.bubble.0 {
            self.bubble = (out, now);
        }
    }

    /// How far the music bars are out: 0 tucked away, 1 fully there.
    pub fn bubble(&self, now: Instant, motion: bool) -> f32 {
        out_by(self.bubble, now, motion)
    }

    /// The Status zone's sign now. A new one comes out of the blur; the
    /// camera's, the screen's and the moon's then breathe once.
    pub fn set_sign(&mut self, sign: Option<Sign>, now: Instant) {
        if sign == self.sign.0 {
            return;
        }
        self.sign = (sign, self.sign.0.filter(|_| sign.is_some()), now);
        if matches!(sign, Some(Sign::Camera | Sign::Screen | Sign::Moon)) {
            self.breath = now + BREATH_AFTER;
        }
    }

    /// The volume is shown in the bars' place, or not any more.
    pub fn set_level(&mut self, level: Option<u8>, now: Instant) {
        let (on, last, at) = self.level;
        let at = if on == level.is_some() { at } else { now };
        self.level = (level.is_some(), level.unwrap_or(last), at);
    }

    /// The level shown, and how far its line has melted in (0 to 1).
    pub fn level(&self, now: Instant, motion: bool) -> Option<(u8, f32)> {
        let (on, level, at) = self.level;
        let t = if motion {
            ease(secs(now, at) / LEVEL_MELTS)
        } else {
            1.
        };
        let come = if on { t } else { 1. - t };
        (come > 0.).then_some((level, come))
    }

    /// The light round the sign opens and sinks once: a message came in Do
    /// not disturb.
    pub fn breathe(&mut self, now: Instant) {
        self.breath = now;
    }

    /// How the sign looks now.
    pub fn sign(&self, now: Instant, motion: bool) -> SignNow {
        let (_, was, at) = self.sign;
        if !motion {
            return SignNow::STILL;
        }
        let t = secs(now, at);
        let gone = ease(t / SIGN_GOES);
        let (up, stays, sinks) = BREATH;
        let b = if now < self.breath {
            0.
        } else {
            secs(now, self.breath)
        };
        let breath = ease(b / up) * (1. - ease((b - up - stays) / sinks));
        SignNow {
            come: ease(t / SIGN_COMES),
            was: was.filter(|_| gone < 1.).map(|s| (s, 1. - gone)),
            breath,
        }
    }

    /// Dim for GNOME's overview, or light up after it, from however dim it
    /// is. Grown, it folds first.
    pub fn set_away(&mut self, away: bool, now: Instant, motion: bool) {
        self.hurry = away;
        let dims = away && !self.grown(now, motion);
        if dims != self.away.1 {
            self.away = (self.dimmed(now, motion), dims, now);
        }
    }

    /// How dim it is for the overview: 0 lit, 1 dimmed.
    pub fn dimmed(&self, now: Instant, motion: bool) -> f32 {
        let (from, dims, at) = self.away;
        let to = f32::from(u8::from(dims));
        if !motion {
            return to;
        }
        from + (to - from) * ease(secs(now, at) / DIMS)
    }

    /// Whether it's only to be seen, until it's fully lit again: what it
    /// asks and its banners wait.
    pub fn is_away(&self, now: Instant, motion: bool) -> bool {
        self.hurry || self.dimmed(now, motion) > 0.
    }

    /// Whether the tabs are switching from one card to another.
    pub fn switching(&self) -> bool {
        self.was != self.mode && self.was.is_card() && self.mode.is_card()
    }

    /// Which way the pages move: 1 to a tab on the right, -1 to the left.
    fn direction(&self) -> f32 {
        match (self.was.page(), self.mode.page()) {
            (Some(a), Some(b)) if b < a => -1.,
            _ => 1.,
        }
    }

    /// How a card's page sits as the tabs switch: its opacity and how far
    /// it's slid sideways. The new page comes in from the side it's on, the
    /// old one leaves the other way. Otherwise it's simply in place.
    pub fn slide(&self, card: Mode, now: Instant, motion: bool) -> (f32, f32) {
        if !self.switching() {
            return (1., 0.);
        }
        // Without motion the new page simply replaces the old one: the old
        // one is gone at once, or both would stay drawn, one over the other.
        if !motion {
            return if card == self.mode {
                (1., 0.)
            } else {
                (0., 0.)
            };
        }
        let t = secs(now, self.since);
        let dir = self.direction();
        if card == self.mode {
            let p = ease((t - 0.05) / 0.38);
            (ease((t - 0.05) / 0.3), dir * SLIDE * (1. - p))
        } else if card == self.was {
            let q = ease(t / 0.24);
            (1. - q, -dir * SLIDE * q)
        } else {
            (0., 0.)
        }
    }

    /// The tabs' highlight: the tab it glides from, and how far it is
    /// (springing a little past).
    pub fn glide(&self, now: Instant, motion: bool) -> (Mode, f32) {
        if !self.switching() || !motion {
            return (self.mode, 1.);
        }
        (self.was, spring(secs(now, self.since) / GLIDE))
    }

    /// Whether it's folding for the overview.
    fn folding_away(&self) -> bool {
        self.hurry && self.mode == Mode::Compact
    }

    /// Timings of a change, as (delay, length) for the width and the
    /// height: a card opens wide first, then tall, and folds the other way;
    /// between two cards it reshapes all at once.
    fn timing(&self) -> ((f32, f32), (f32, f32)) {
        match (self.was, self.mode) {
            _ if self.folding_away() => ((0., FOLD_AWAY), (0., FOLD_AWAY)),
            _ if self.switching() => ((0., 0.48), (0.02, 0.48)),
            (_, m) if m.is_card() => ((0., 0.5), (0.07, 0.56)),
            (m, _) if m.is_card() => ((0.05, 0.4), (0., 0.36)),
            _ => ((0., 0.5), (0.08, 0.55)),
        }
    }

    /// The grown shape now, springing from where it was to `to`.
    pub fn shape(&self, to: Shape, now: Instant, motion: bool) -> Shape {
        if !motion {
            return to;
        }
        let ((wd, wl), (hd, hl)) = self.timing();
        let t = secs(now, self.since);
        // Growing springs past and settles; folding back eases straight in,
        // so it never pinches smaller than what it folds into.
        let curve = if self.mode == Mode::Compact {
            ease
        } else {
            spring
        };
        let sw = curve((t - wd) / wl);
        let sh = curve((t - hd) / hl);
        let f = self.from;
        Shape {
            x: f.x + (to.x - f.x) * sw,
            w: f.w + (to.w - f.w) * sw,
            h: (f.h + (to.h - f.h) * sh).max(8.),
            r: f.r + (to.r - f.r) * ease((t - hd) / hl),
        }
    }

    /// Grow into `mode`, starting from the shape it has now.
    pub fn set_mode(&mut self, mode: Mode, current: Shape, now: Instant) {
        if mode != self.mode {
            self.from = current;
            self.was = self.mode;
            self.mode = mode;
            self.since = now;
        }
    }

    /// The same mode with new content (the next banner): the shape stays,
    /// the new content comes in again.
    pub fn renew(&mut self, current: Shape, now: Instant) {
        self.from = current;
        self.was = self.mode;
        self.since = now;
    }

    /// Finish the change now: no folding back on screen.
    pub fn settle(&mut self) {
        self.since = long_ago(self.since);
    }

    /// Whether the grown shape is still moving to where it's going.
    pub fn morphing(&self, now: Instant, motion: bool) -> bool {
        let lasts = if self.folding_away() {
            FOLD_AWAY
        } else {
            MORPH_FOR
        };
        motion && secs(now, self.since) < lasts
    }

    /// Whether the grown window should be on screen: grown, or folding back.
    pub fn grown(&self, now: Instant, motion: bool) -> bool {
        self.mode != Mode::Compact || self.morphing(now, motion)
    }

    /// How far the content of `mode` has come in (1) or gone (0): what's
    /// arriving fades and sharpens in after a beat, what's leaving goes quickly.
    pub fn layer(&self, mode: Mode, now: Instant, motion: bool) -> f32 {
        if !motion {
            return if mode == self.mode { 1. } else { 0. };
        }
        let t = secs(now, self.since);
        if mode == self.mode {
            if self.folding_away() {
                return ease(t / FOLD_AWAY);
            }
            ease((t - 0.12) / 0.3)
        } else if mode == self.was {
            1. - ease(t / 0.16)
        } else {
            0.
        }
    }

    /// How far row `i` of a card has come in: one after another, as the
    /// shape settles. Between tabs they follow quicker, and the page
    /// leaving stays whole while it slides away (`slide` fades it).
    pub fn row(&self, card: Mode, i: usize, now: Instant, motion: bool) -> f32 {
        let switching = self.switching();
        if switching && card == self.was {
            return 1.;
        }
        if self.mode != card {
            return self.layer(card, now, motion);
        }
        if !motion {
            return 1.;
        }
        let t = secs(now, self.since);
        if switching {
            ease((t - 0.06 - 0.04 * i as f32) / 0.3)
        } else {
            ease((t - 0.18 - 0.055 * i as f32) / 0.36)
        }
    }

    /// Whether anything is still moving: the width, the music bars, the
    /// Status zone's sign and its light, or the grown shape.
    pub fn moving(&self, now: Instant, motion: bool) -> bool {
        motion
            && (secs(now, self.width.2) < WIDTH_SPRING + 0.05
                || self.side.is_some_and(|s| secs(now, s.2) < WIDTH_SPRING + 0.05)
                || secs(now, self.peek.1) < if self.peek.0 { PEEK_LIGHT } else { 0.45 }
                || secs(now, self.bubble.1) < BUBBLE_MOVES
                || secs(now, self.sign.2) < SIGN_COMES + 0.05
                || secs(now, self.level.2) < LEVEL_MELTS + 0.05
                // Also while it's still to start.
                || secs(now, self.breath) < BREATH.0 + BREATH.1 + BREATH.2 + 0.05
                || secs(now, self.away.2) < DIMS + 0.05
                || self.morphing(now, motion))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_changes_once_the_pointer_stays() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut i = Island::new(t0);
        i.ask_peek(true, at(0));
        assert!(!i.tick_peek(at(60)) && !i.peek(at(60), true).on);
        // Passed by: nothing.
        i.ask_peek(false, at(80));
        assert!(!i.tick_peek(at(400)) && i.next_peek().is_none());
        i.ask_peek(true, at(500));
        assert_eq!(i.next_peek(), Some(at(610)));
        assert!(i.tick_peek(at(610)));
        let p = i.peek(at(1400), true);
        assert!(p.on && p.come == 1. && p.light > 0.9);
        assert!(i.moving(at(2000), true) && !i.moving(at(2400), true));
    }

    #[test]
    fn the_capsule_beside_it_comes_out_and_goes_back() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut i = Island::new(t0);
        i.aim_side(50., t0, true);
        assert_eq!(i.side_width(t0, true), 50., "the first is there at once");
        i.aim_side(0., at(100), true);
        let mid = i.side_width(at(200), true);
        assert!(mid > 0. && mid < 50., "{mid}");
        assert_eq!(i.side_width(at(1500), true), 0.);
        i.aim_side(80., at(2000), true);
        assert_eq!(i.side_width(at(2000), true), 0.);
        assert_eq!(i.side_width(at(4000), true), 80.);
    }

    #[test]
    fn the_island_springs_past_its_new_width_and_settles() {
        let now = Instant::now();
        let mut i = Island::new(now);
        i.aim(120., now, true);
        assert_eq!(i.width(now, true), 120., "the first width is taken at once");
        i.aim(200., now, true);
        let mid = i.width(now + Duration::from_millis(300), true);
        assert!(mid > 200., "it overshoots on the way ({mid})");
        assert_eq!(i.width(now + Duration::from_secs(1), true), 200.);
        assert!(i.moving(now + Duration::from_millis(100), true));
        assert!(!i.moving(now + Duration::from_secs(1), true));
        // Without motion it jumps.
        i.aim(150., now, false);
        assert_eq!(i.width(now, false), 150.);
    }

    #[test]
    fn it_dims_for_the_overview_and_lights_up_after() {
        let now = Instant::now();
        let after = |ms| now + Duration::from_millis(ms);
        let mut i = Island::new(now);
        assert!(!i.is_away(now, true));
        i.set_away(true, now, true);
        assert_eq!(i.dimmed(now, true), 0.);
        let half = i.dimmed(after(100), true);
        assert!((0.3..1.).contains(&half), "{half}");
        assert_eq!(i.dimmed(after(400), true), 1.);
        // Closed halfway: it lights up from where it is.
        i.set_away(false, after(100), true);
        assert!((i.dimmed(after(100), true) - half).abs() < 0.001);
        assert!(i.is_away(after(200), true), "what it asks still waits");
        assert_eq!(i.dimmed(after(700), true), 0.);
        assert!(!i.is_away(after(700), true));
        // Without motion it's dimmed, and lit, at once.
        i.set_away(true, after(800), false);
        assert_eq!(i.dimmed(after(800), false), 1.);
        i.set_away(false, after(900), false);
        assert_eq!(i.dimmed(after(900), false), 0.);
        assert!(!i.is_away(after(900), false));
    }

    #[test]
    fn an_open_card_folds_before_it_dims() {
        let now = Instant::now();
        let after = |ms| now + Duration::from_millis(ms);
        let mut i = Island::new(now);
        i.set_mode(Mode::Card, Shape::default(), now);
        i.set_away(true, after(1000), true);
        i.set_mode(Mode::Compact, Shape::default(), after(1000));
        i.set_away(true, after(1100), true);
        assert!(i.grown(after(1100), true));
        assert_eq!(i.dimmed(after(1190), true), 0.);
        assert!(i.is_away(after(1190), true));
        i.set_away(true, after(1210), true);
        assert!(!i.grown(after(1210), true));
        assert_eq!(i.dimmed(after(1600), true), 1.);
    }

    #[test]
    fn an_alert_grows_from_the_capsule_and_folds_back() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let capsule = Shape {
            x: 40.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let banner = Shape {
            x: 0.,
            w: 260.,
            h: ALERT_H,
            r: ALERT_H / 2.,
        };
        assert!(!i.grown(now, true));
        i.set_mode(Mode::Alert(Alert::Idle), capsule, now);
        assert!(i.grown(now, true));
        assert_eq!(
            i.shape(banner, now, true),
            capsule,
            "it starts as the capsule"
        );
        let early = i.shape(banner, now + Duration::from_millis(60), true);
        assert!(early.h < capsule.h + 1., "the height follows a beat later");
        let later = now + Duration::from_secs(1);
        assert_eq!(i.shape(banner, later, true), banner);
        assert_eq!(i.layer(Mode::Alert(Alert::Idle), later, true), 1.);
        // Folding back, then gone.
        i.set_mode(Mode::Compact, banner, later);
        assert!(i.grown(later + Duration::from_millis(300), true));
        assert!(!i.grown(later + Duration::from_secs(1), true));
        // Without motion every change is instant.
        i.set_mode(Mode::Alert(Alert::Idle), capsule, later);
        assert_eq!(i.shape(banner, later, false), banner);
    }

    #[test]
    fn the_card_grows_from_the_capsule_wide_first_then_tall() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let capsule = Shape {
            x: 60.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let card = Shape {
            x: 60.,
            w: CAL.0,
            h: CAL.1,
            r: 24.,
        };
        i.set_mode(Mode::Card, capsule, now);
        assert_eq!(
            i.shape(card, now, true),
            capsule,
            "it starts as the capsule"
        );
        let early = i.shape(card, now + Duration::from_millis(150), true);
        let wide = (early.w - capsule.w) / (card.w - capsule.w);
        let tall = (early.h - capsule.h) / (card.h - capsule.h);
        assert!(wide > tall, "width leads ({wide} vs {tall})");
        assert_eq!(
            i.row(Mode::Card, 0, now + Duration::from_millis(100), true),
            0.
        );
        let later = now + Duration::from_secs(1);
        assert_eq!(i.shape(card, later, true), card);
        assert_eq!(i.row(Mode::Card, 3, later, true), 1.);
        assert_eq!(
            i.row(Mode::Media, 3, later, true),
            0.,
            "the other card stays out"
        );
        i.set_mode(Mode::Compact, card, later);
        assert!(!i.grown(later + Duration::from_secs(1), true));
    }

    #[test]
    fn the_bubble_springs_out_and_tucks_back() {
        let now = Instant::now();
        let mut i = Island::new(now);
        assert_eq!(i.bubble(now, true), 0.);
        i.set_bubble(true, now);
        assert_eq!(i.bubble(now, true), 0., "it starts under the capsule");
        assert!(i.moving(now + Duration::from_millis(200), true));
        let peak = (0..60)
            .map(|ms| i.bubble(now + Duration::from_millis(ms * 10), true))
            .fold(0., f32::max);
        assert!(peak > 1., "it springs past its place ({peak})");
        let later = now + Duration::from_secs(1);
        assert_eq!(i.bubble(later, true), 1.);
        i.set_bubble(false, later);
        assert_eq!(i.bubble(later + Duration::from_secs(1), true), 0.);
        assert_eq!(i.bubble(later, false), 0., "without motion it jumps");
    }

    #[test]
    fn a_new_sign_comes_out_of_the_blur_and_breathes_once() {
        let now = Instant::now();
        let after = |ms| now + Duration::from_millis(ms);
        let mut i = Island::new(now);
        assert_eq!(i.sign(now, true), SignNow::STILL);
        i.set_sign(Some(Sign::Bell), now);
        assert_eq!(i.sign(now, true).come, 0., "it starts in the blur");
        assert!(i.moving(after(300), true));
        assert_eq!(i.sign(after(700), true), SignNow::STILL, "a bell is still");
        // The moon takes its place: the bell goes, then light breathes.
        i.set_sign(Some(Sign::Moon), after(1000));
        let mid = i.sign(after(1100), true);
        assert!(matches!(mid.was, Some((Sign::Bell, a)) if a > 0.));
        assert_eq!(mid.breath, 0., "after a beat");
        assert!(i.sign(after(1650), true).breath > 0.9);
        assert!(i.moving(after(2300), true));
        assert_eq!(i.sign(after(3000), true), SignNow::STILL);
        assert!(!i.moving(after(3000), true));
        // A message in Do not disturb.
        i.breathe(after(4000));
        assert!(i.sign(after(4350), true).breath > 0.9);
        assert_eq!(i.sign(after(4350), false), SignNow::STILL, "no motion");
        assert!(Mode::Focus.is_card() && !Mode::Notice.is_card());
        assert!(Mode::NoticeFull.is_banner() && !Mode::Card.is_banner());
        // A new banner in the same mode: the content comes in again.
        i.set_mode(
            Mode::Notice,
            Shape {
                x: 0.,
                w: 300.,
                h: 26.,
                r: 13.,
            },
            now,
        );
        let later = now + Duration::from_secs(1);
        assert_eq!(i.layer(Mode::Notice, later, true), 1.);
        i.renew(
            Shape {
                x: 0.,
                w: 320.,
                h: PEEK_H,
                r: PEEK_H / 2.,
            },
            later,
        );
        assert_eq!(i.layer(Mode::Notice, later, true), 0.);
        assert_eq!(i.mode, Mode::Notice);
    }

    #[test]
    fn switching_tabs_slides_the_pages_and_glides_the_highlight() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let card = Shape {
            x: 0.,
            w: CAL.0,
            h: CAL.1,
            r: 24.,
        };
        i.set_mode(Mode::Card, card, now);
        assert!(!i.switching(), "from the capsule it only opens");
        assert_eq!(i.slide(Mode::Card, now, true), (1., 0.));
        let at = now + Duration::from_secs(1);
        // Calendar to Focus: to the right.
        i.set_mode(Mode::Focus, card, at);
        assert!(i.switching());
        let (a, dx) = i.slide(Mode::Focus, at, true);
        assert_eq!((a, dx), (0., SLIDE), "the new page waits on the right");
        let (a, dx) = i.slide(Mode::Card, at + Duration::from_millis(120), true);
        assert!(a < 1. && dx < 0., "the old one leaves left ({a}, {dx})");
        assert_eq!(i.row(Mode::Card, 3, at, true), 1., "it leaves whole");
        let done = at + Duration::from_secs(1);
        assert_eq!(i.slide(Mode::Focus, done, true), (1., 0.));
        assert_eq!(i.slide(Mode::Card, done, true).0, 0.);
        assert_eq!(i.glide(at, true), (Mode::Card, 0.));
        assert_eq!(i.glide(done, true), (Mode::Card, 1.));
        // And back: from the left.
        i.set_mode(Mode::Card, card, done);
        assert!(i.slide(Mode::Card, done, true).1 < 0.);
        assert_eq!(i.slide(Mode::Card, done, false), (1., 0.), "or it jumps");
        assert_eq!(i.glide(done, false), (Mode::Card, 1.));
    }

    #[test]
    fn the_grown_window_stays_on_the_monitor_by_the_pill() {
        let (pw, ph) = (460, 38);
        let monitor = (1920, 1080);
        // In the middle: over the pill's middle, down from its top, as ever.
        let s = spot((730, 300, pw, ph), monitor);
        assert_eq!((s.x, s.y, s.shift), (730 + 230 - GROWN_W / 2, 300, 0.));
        assert_eq!(s.grow, Grow::DOWN);
        // By the right edge: the window stays on the monitor, and the pill
        // is right of its middle by as much as it moved.
        let s = spot((1920 - pw - 8, 300, pw, ph), monitor);
        assert_eq!(s.x + GROWN_W, 1920);
        assert_eq!(s.shift, (1920 - 8 - 230 - 1920 + GROWN_W / 2) as f32);
        // By the left edge, the other way.
        let s = spot((8, 300, pw, ph), monitor);
        assert_eq!((s.x, s.shift), (0, (8 + 230 - GROWN_W / 2) as f32));
        // Low on the screen: it grows up, its bottom on the pill's bottom.
        let s = spot((730, 1080 - 48, pw, ph), monitor);
        assert_eq!(s.grow, Grow::UP);
        assert_eq!(s.y + GROWN_H, 1080 - 48 + ph, "the pill's bottom edge");
        // Just room below: still down.
        let s = spot((730, 1080 - GROWN_H, pw, ph), monitor);
        assert_eq!((s.y, s.grow), (1080 - GROWN_H, Grow::DOWN));
        // Room for the card but not all its shadow: still down, the window
        // moved up a little.
        let s = spot((730, 1080 - 450, pw, ph), monitor);
        assert_eq!((s.y, s.grow.up), (1080 - GROWN_H, false));
        assert_eq!(s.y as f32 + s.grow.top(400.), 630., "on the pill's top");
        // Room neither way, more above: up from the pill's bottom, the
        // window kept on the monitor.
        let s = spot((730, 300, pw, ph), (1920, 590));
        assert_eq!((s.y, s.grow.up, s.grow.edge), (0, true, 338.));
        // A monitor narrower than the window: its card is still all on it.
        for x in [8, 60, (700 - pw) / 2, 180, 700 - pw - 8] {
            let s = spot((x, 0, pw, ph), (700, 900));
            let w = GROWN_W as f32;
            let in_window = ((w - CAL.0) / 2. + s.shift).clamp(1., w - 1. - CAL.0);
            let left = s.x as f32 + in_window;
            assert!(left >= 0. && left + CAL.0 <= 700., "{x}: {left}");
        }
        // More below: down from the pill's top.
        let s = spot((730, 200, pw, ph), (1920, 590));
        assert_eq!((s.y, s.grow.up, s.grow.edge), (590 - GROWN_H, false, 90.));
    }

    #[test]
    fn shapes_grow_from_the_pill_s_edge_and_stay_in_the_window() {
        let h = GROWN_H as f32;
        assert_eq!(Grow::DOWN.top(100.), 0.);
        assert_eq!(Grow::UP.top(100.), h - 100.);
        // On a small display, from the pill's edge in the window's middle,
        // as far as the window has room.
        let up = Grow {
            up: true,
            edge: 338.,
        };
        assert_eq!(up.top(38.), 300., "an alert on the pill");
        assert_eq!(up.top(384.), 0., "a card too tall: kept in");
        let down = Grow {
            up: false,
            edge: 50.,
        };
        assert_eq!(down.top(38.), 50.);
        assert_eq!(down.top(h), 0., "kept in");
    }

    #[test]
    fn without_motion_the_new_page_replaces_the_old_one_at_once() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let card = Shape {
            x: 0.,
            w: FOCUS.0,
            h: FOCUS.1,
            r: 24.,
        };
        i.set_mode(Mode::Focus, card, now);
        // Focus to Media, as the Now card's tabs (or the pill's zones) do.
        i.set_mode(Mode::Media, card, now);
        assert!(i.switching());
        for later in [Duration::ZERO, Duration::from_secs(10)] {
            let at = now + later;
            assert_eq!(i.slide(Mode::Media, at, false), (1., 0.));
            // The old page would be drawn whole (its rows are), so it must
            // not show at all.
            assert_eq!(i.row(Mode::Focus, 0, at, false), 1.);
            assert_eq!(
                i.slide(Mode::Focus, at, false).0,
                0.,
                "the old page is gone"
            );
            assert_eq!(i.slide(Mode::Card, at, false).0, 0.);
        }
    }

    #[test]
    fn a_card_folds_back_without_pinching() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let bubble = Shape {
            x: 180.,
            w: 28.,
            h: 28.,
            r: 14.,
        };
        let card = Shape {
            x: 0.,
            w: MEDIA.0,
            h: MEDIA.1,
            r: 28.,
        };
        i.set_mode(Mode::Media, bubble, now);
        let later = now + Duration::from_secs(1);
        assert_eq!(i.shape(card, later, true), card);
        i.set_mode(Mode::Compact, card, later);
        for ms in 0..80 {
            let s = i.shape(bubble, later + Duration::from_millis(ms * 10), true);
            assert!(s.w >= bubble.w - 0.01 && s.h >= bubble.h - 0.01, "{s:?}");
        }
    }
}
