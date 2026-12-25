//! The timer on the top bar as an island: a capsule that springs to fit what
//! it shows and, like one shape, grows into a short alert, then folds back.
//! Pure state and timing, so it can be tested; the drawing is in `paint` and
//! the windows in `x11`.
use std::time::{Duration, Instant};

/// How long a short alert stays before the island folds back.
pub const ALERT_FOR: Duration = Duration::from_millis(2600);
/// How tall an alert grows.
pub const ALERT_H: f32 = 38.;
/// The card the island grows into on a click: the notifications beside the
/// month's calendar and the day's time, as in GNOME's own.
pub const CAL: (f32, f32) = (LIST_W + CAL_COL, 384.);
/// The calendar's column, on the card's right.
pub const CAL_COL: f32 = 284.;
/// The card for what's playing, grown out of the capsule's Now zone (with
/// room for the Now card's tabs at its top: without them it's 224 tall).
pub const MEDIA: (f32, f32) = (420., 262.);
/// The strip the Now zone grows into when the pointer rests on it while
/// music plays: the cover, the title and the buttons.
pub const STRIP: (f32, f32) = (420., 44.);
/// The Focus timer's card: its ring, the task, and its buttons.
pub const FOCUS: (f32, f32) = (400., 184.);
/// A notification's banner, one line to peek: its height, and the widest
/// it gets.
pub const PEEK_H: f32 = 34.;
pub const PEEK_MOST: f32 = 440.;
/// The banner opened under the pointer, with its buttons.
pub const NOTICE: (f32, f32) = (400., 104.);
/// The width of the notifications' column, on the card's left.
pub const LIST_W: f32 = 360.;
/// The grown window's size: room for the calendar's card, the biggest. It
/// is a little bigger than the card, so the spring can overshoot.
pub const GROWN_H: i32 = 440;
pub const GROWN_W: i32 = 680;
/// The idle reminder's window, above the bottom of the screen: its pill,
/// and room for it to spring open.
pub const REMINDER: (i32, i32) = (370, 100);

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
/// The unread dot pops in for this long, and its ripple spreads after a
/// beat (delay, length of each of its two rings).
const DOT_POP: f32 = 0.5;
const RIPPLE: (f32, f32) = (0.2, 0.9);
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
    /// The week's goal was just reached.
    Goal,
    /// Today's share of the goal was just reached.
    Today,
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
    /// The pointer resting on the Now zone while music plays: a strip with
    /// the cover, the title and the buttons. Not a card: it opens one.
    Strip,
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
    let gx = middle.min(mw - GROWN_W).max(0);
    let shift = (middle - gx) as f32;
    let (below, above) = (mh - y, y + h);
    let up = below < GROWN_H && (above >= GROWN_H || above > below);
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

pub struct Island {
    /// The capsule's width: moving from, to, and since when.
    width: (f32, f32, Instant),
    /// When the island started: the gauge's surface and the pulse keep
    /// time from here.
    pub content_at: Instant,
    alert: Option<(Alert, Instant)>,
    /// The last week left and whether today's target was met, to see a change.
    last: Option<(u64, bool)>,
    /// The grown shape: what it is now, what it was, from which shape, since when.
    pub mode: Mode,
    pub was: Mode,
    from: Shape,
    pub since: Instant,
    /// The music bars in the capsule's Now zone: whether they're out,
    /// since when.
    bubble: (bool, Instant),
    /// The unread dot by the clock: whether it's on, since when.
    dot: (bool, Instant),
    /// Whether GNOME's overview is open: cards fold quickly for it.
    hurry: bool,
    /// Dimmed for the overview: how far from, whether it is, since when.
    away: (f32, bool, Instant),
}

impl Island {
    pub fn new(now: Instant) -> Self {
        Self {
            width: (0., 0., now),
            content_at: now,
            alert: None,
            last: None,
            mode: Mode::Compact,
            was: Mode::Compact,
            from: Shape::default(),
            since: long_ago(now),
            bubble: (false, long_ago(now)),
            dot: (false, long_ago(now)),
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

    /// Look at the latest totals: an alert starts when the week's goal or
    /// today's target is newly met. The first look only remembers.
    pub fn notice(&mut self, left: u64, today_done: bool, now: Instant) {
        if let Some((was_left, was_done)) = self.last {
            if was_left > 0 && left == 0 {
                self.alert = Some((Alert::Goal, now));
            } else if !was_done && today_done {
                self.alert = Some((Alert::Today, now));
            }
        }
        self.last = Some((left, today_done));
    }

    /// The alert to show now, if any. The idle countdown wins over the rest.
    pub fn alert(&self, idle: bool, now: Instant) -> Option<Alert> {
        if idle {
            return Some(Alert::Idle);
        }
        self.alert
            .filter(|(_, at)| now.saturating_duration_since(*at) < ALERT_FOR)
            .map(|(a, _)| a)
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

    /// Light or put out the unread dot. It pops in, with a ripple.
    pub fn set_dot(&mut self, on: bool, now: Instant) {
        if on != self.dot.0 {
            self.dot = (on, now);
        }
    }

    /// The dot's size (1 in place; it springs past on its way in), and how
    /// far its ripple has spread (0 to 1), while one runs. Off, it's 0.
    pub fn dot(&self, now: Instant, motion: bool) -> (f32, Option<f32>) {
        let (on, at) = self.dot;
        if !on {
            return (0., None);
        }
        if !motion {
            return (1., None);
        }
        let t = secs(now, at);
        // A stronger spring than the shapes': it pops.
        let pop = if t >= DOT_POP {
            1.
        } else {
            let u = t / DOT_POP;
            1. + 2.8 * (u - 1.).powi(3) + 1.8 * (u - 1.).powi(2)
        };
        // Two rings spread out after a beat.
        let r = (t - RIPPLE.0) / RIPPLE.1;
        let ripple = (0. ..2.).contains(&r).then(|| r.fract());
        (pop.max(0.), ripple)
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
    /// unread dot and its ripple, the grown shape, or an alert running out.
    pub fn moving(&self, now: Instant, motion: bool) -> bool {
        motion
            && (secs(now, self.width.2) < WIDTH_SPRING + 0.05
                || secs(now, self.bubble.1) < BUBBLE_MOVES
                // Both rings spread, then a little more.
                || self.dot.0 && secs(now, self.dot.1) < RIPPLE.0 + 2. * RIPPLE.1 + 0.1
                || secs(now, self.away.2) < DIMS + 0.05
                || self.morphing(now, motion))
            || self
                .alert
                .is_some_and(|(_, at)| secs(now, at) < ALERT_FOR.as_secs_f32() + 0.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn alerts_start_on_a_change_and_fold_back() {
        let now = Instant::now();
        let mut i = Island::new(now);
        // Already met when the clock starts: nothing to announce.
        i.notice(0, true, now);
        assert_eq!(i.alert(false, now), None);
        let mut i = Island::new(now);
        i.notice(600, false, now);
        i.notice(600, true, now);
        assert_eq!(i.alert(false, now), Some(Alert::Today));
        i.notice(0, true, now);
        assert_eq!(i.alert(false, now), Some(Alert::Goal));
        assert_eq!(i.alert(true, now), Some(Alert::Idle), "idle wins");
        assert_eq!(i.alert(false, now + ALERT_FOR), None);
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
        i.set_mode(Mode::Alert(Alert::Goal), capsule, now);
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
        assert_eq!(i.layer(Mode::Alert(Alert::Goal), later, true), 1.);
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
    fn the_unread_dot_pops_in_with_a_ripple() {
        let now = Instant::now();
        let mut i = Island::new(now);
        assert_eq!(i.dot(now, true), (0., None));
        i.set_dot(true, now);
        assert_eq!(i.dot(now, true).0, 0., "it starts small");
        let peak = (0..60)
            .map(|ms| i.dot(now + Duration::from_millis(ms * 10), true).0)
            .fold(0., f32::max);
        assert!(peak > 1.05, "it pops past its size ({peak})");
        assert!(i.dot(now + Duration::from_millis(400), true).1.is_some());
        assert_eq!(i.dot(now + Duration::from_secs(3), true), (1., None));
        assert!(i.moving(now + Duration::from_millis(600), true));
        assert_eq!(i.dot(now, false), (1., None), "without motion it's there");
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
        assert_eq!((s.x, s.y, s.shift), (730 + 230 - 340, 300, 0.));
        assert_eq!(s.grow, Grow::DOWN);
        // By the right edge: the window stays on the monitor, and the pill
        // is right of its middle by as much as it moved.
        let s = spot((1920 - pw - 8, 300, pw, ph), monitor);
        assert_eq!(s.x + GROWN_W, 1920);
        assert_eq!(s.shift, (1920 - 8 - 230 - 1920 + 340) as f32);
        // By the left edge, the other way.
        let s = spot((8, 300, pw, ph), monitor);
        assert_eq!((s.x, s.shift), (0, (8 + 230 - 340) as f32));
        // Low on the screen: it grows up, its bottom on the pill's bottom.
        let s = spot((730, 1080 - 48, pw, ph), monitor);
        assert_eq!(s.grow, Grow::UP);
        assert_eq!(s.y + GROWN_H, 1080 - 48 + ph, "the pill's bottom edge");
        // Just room below: still down.
        let s = spot((730, 1080 - GROWN_H, pw, ph), monitor);
        assert_eq!((s.y, s.grow), (1080 - GROWN_H, Grow::DOWN));
        // Room neither way, more above: up from the pill's bottom, the
        // window kept on the monitor.
        let s = spot((730, 300, pw, ph), (1920, 590));
        assert_eq!((s.y, s.grow.up, s.grow.edge), (0, true, 338.));
        // More below: down from the pill's top.
        let s = spot((730, 200, pw, ph), (1920, 590));
        assert_eq!((s.y, s.grow.up, s.grow.edge), (150, false, 50.));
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
