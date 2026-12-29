//! The idle reminder: a clear glass pill at the bottom of the screen. Its
//! ring empties and its padlock closes as the seconds run out, and red light
//! grows under it; the person back, the light turns green, the padlock
//! opens, and it says so before it folds away.
use super::super::{
    bloom::Melting,
    island::{ease, REMINDER},
    model::Clock,
    moment::LEAF,
    spark::Spark,
};
use super::{
    bloom::{behind_words, glow, melting, spark, Melts},
    canvas::{rounded_mask, Canvas, Fonts},
    compose::{frost, lay, lay_part, rim, shadow, sheen, Drawn},
    palette, veil,
};
use crate::{
    glass_card::{
        motion::{Kind, Shape},
        At, Room,
    },
    theme::{alpha, mix, rgb, Colors},
};
use iced::Color;
use std::time::{Duration, Instant};
use tiny_skia::{IntRect, Pixmap};

/// The pill in its window, which has room for it to spring past its size
/// and for its shadow.
const ROOM: Room = Room {
    width: 310.,
    tallest: 76.,
    radius: 38.,
    side: 14.,
    at: At::Middle,
    tint: (210, 210),
};
/// The ring round the padlock: its middle from the pill's left, its radius.
const RING: (f32, f32) = (38., 24.);
/// Where its words start.
const TEXT: f32 = 80.;
/// The red light: round the padlock, and on the right near the end.
const RED: [[f32; 3]; 2] = [[214., 62., 44.], [190., 70., 50.]];
/// How long "You're back" stays, and how long the change to it takes.
const BACK: Duration = Duration::from_millis(1700);
const TURNS: f32 = 0.45;
/// How long a new number takes to come out of the blur.
const TICKS: f32 = 0.35;

/// The reminder on screen: when it came, how long it counts, and since when
/// the person is back, and it goes.
pub struct Notice {
    since: Instant,
    lasts: f32,
    left: u64,
    /// When its number last changed.
    ticked: Instant,
    testing: bool,
    back: Option<Instant>,
    going: Option<Instant>,
}

impl Notice {
    pub fn new(now: Instant, left: u64) -> Self {
        Self {
            since: now,
            lasts: left.max(1) as f32,
            left,
            ticked: now,
            testing: false,
            back: None,
            going: None,
        }
    }

    pub fn counts(&mut self, left: u64, testing: bool, now: Instant) {
        if left != self.left {
            self.ticked = now;
        }
        (self.left, self.testing) = (left, testing);
    }

    /// It's over. The person came `back`: it says so first, then folds
    /// away. Only a preview, or the time is up: it folds at once.
    pub fn go(&mut self, back: bool, now: Instant) {
        if self.is_going() {
            return;
        }
        if back && !self.testing {
            self.back = Some(now);
        } else {
            self.going = Some(now);
        }
    }

    /// Time going by: once it has said it, it folds away.
    pub fn tick(&mut self, now: Instant) {
        if self.going.is_none() {
            self.going = self.back.map(|at| at + BACK).filter(|end| now >= *end);
        }
    }

    /// It no longer counts: the person is back, or it's folding away.
    pub fn is_going(&self) -> bool {
        self.going.is_some() || self.back.is_some()
    }

    /// How far it has turned to "You're back", 0 to 1.
    fn turned(&self, now: Instant) -> f32 {
        self.back.map_or(0., |at| ease(secs(at, now) / TURNS))
    }

    pub fn gone(&self, now: Instant) -> bool {
        self.going.is_some_and(|at| Kind::Fold.over(secs(at, now)))
    }

    /// Its shape, how much of its words are in, and its opacity.
    fn stands(&self, now: Instant, motion: bool) -> (Shape, f32, f32) {
        let (pill, card) = (Shape::pill(ROOM), Shape::card(ROOM, ROOM.tallest));
        let open = |now| {
            let t = secs(self.since, now);
            if !motion || Kind::Open.over(t) {
                return (card, 1., 1.);
            }
            (
                Kind::Open.shape(pill, card, t),
                Kind::Open.coming(0, t),
                Kind::Open.opacity(0., t),
            )
        };
        let Some(at) = self.going else {
            return open(now);
        };
        let ((shape, words, opacity), t) = (open(at), secs(at, now));
        (
            Kind::Fold.shape(shape, pill, t),
            words * Kind::Fold.going(t),
            Kind::Fold.opacity(opacity, t),
        )
    }

    /// How far the padlock has closed, 0 to 1.
    fn closed(&self, now: Instant, motion: bool) -> f32 {
        let passed = if motion {
            secs(self.since, self.back.or(self.going).unwrap_or(now))
        } else {
            self.lasts - self.left as f32
        };
        (passed / self.lasts).clamp(0., 1.)
    }
}

fn secs(from: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(from)
        .max(Duration::ZERO)
        .as_secs_f32()
}

/// The reminder's picture, over `backdrop` (the screen behind it, frosted).
pub fn notice(
    fonts: &mut Fonts,
    n: &Notice,
    backdrop: Option<&Pixmap>,
    now: Instant,
    m: &Clock,
) -> Pixmap {
    let (w, h) = REMINDER;
    let k = palette(m);
    let motion = m.frame.prefs.motion;
    let (shape, words, opacity) = n.stands(now, motion);
    let (x, y) = (
        (w as f32 - shape.w) / 2.,
        (h as f32 - ROOM.tallest) / 2. + shape.y,
    );
    let round = (x, y, shape.w, shape.h, shape.r);
    let mask = rounded_mask(w, h, x, y, shape.w, shape.h, shape.r);
    let mut g = Canvas::new(fonts, w, h);
    if let Some(b) = backdrop {
        g.img = frost(b, w, h, mask.as_ref(), 1.);
    }
    let (glass, open) = if k.dark {
        (rgb(0x30201e), 0.62)
    } else {
        (rgb(0xfff6f3), 0.72)
    };
    let tint = if backdrop.is_some() { open } else { 1. };
    g.rect(x, y, shape.w, shape.h, shape.r, alpha(glass, tint));
    let left = (w as f32 - ROOM.width) / 2.;
    let lock = (left + RING.0, h as f32 / 2.);
    lights(&mut g, n, &k, (lock, left), now, motion, |g, layer| {
        lay(&mut g.img, Drawn::whole(&layer), words, mask.as_ref())
    });
    if k.dark {
        rim(&mut g.img, round, 1.);
    } else {
        g.ring(
            x,
            y,
            shape.w,
            shape.h,
            shape.r,
            1.,
            alpha(Color::WHITE, 0.6),
        );
        sheen(&mut g.img, x, y, shape.w, shape.h, shape.r, 1.);
    }
    if words > 0. {
        let mut out = g.img;
        let mut g = Canvas::new(g.fonts, w, h);
        let turned = n.turned(now);
        padlock_ring(&mut g, &k, lock, n.closed(now, motion), turned);
        says(&mut g, n, &k, (left + TEXT, lock.1), now, motion);
        if let Some(all) = IntRect::from_xywh(0, 0, w as u32, h as u32) {
            lay_part(&mut out, &g.img, all, words, 6., 0., mask.as_ref());
        }
        shadow(&mut out, round, 1.);
        return faded(out, opacity);
    }
    shadow(&mut g.img, round, 1.);
    faded(g.img, opacity)
}

/// The light under it, laid in by `lay`: red round the padlock, stronger as
/// the seconds run out, and near the end from the right too; green, once,
/// when the person is back.
fn lights(
    g: &mut Canvas,
    n: &Notice,
    k: &Colors,
    (lock, left): ((f32, f32), f32),
    now: Instant,
    motion: bool,
    lay: impl FnOnce(&mut Canvas, Pixmap),
) {
    let (w, h) = REMINDER;
    let Some(mut layer) = Pixmap::new(w as u32, h as u32) else {
        return;
    };
    let (p, stays) = (n.closed(now, motion), 1. - n.turned(now));
    let [near, far] = RED.map(|c| behind_words(c, k.dark));
    glow(&mut layer, lock, 120., near, (0.4 + 0.5 * p) * stays);
    let right = (left + 215., lock.1 + 6.);
    glow(&mut layer, right, 150., far, 0.75 * p * p * stays);
    if let Some(l) = n.back.and_then(|at| Spark::opens(LEAF, at).lit(now)) {
        let all = (0., 0., w as f32, h as f32);
        spark(&mut layer, k, &l, (lock, 140.), all, 1., None);
    }
    lay(g, layer);
}

/// The padlock in its ring, its middle at `(x, y)`: the ring as much of the
/// way round as there's time left; whole, green, and the padlock open, as
/// far as the person is back.
fn padlock_ring(g: &mut Canvas, k: &Colors, (x, y): (f32, f32), closed: f32, back: f32) {
    let (red, green) = if k.dark {
        (rgb(0xff8d78), rgb(0x8fd9a6))
    } else {
        (rgb(0xc23a22), rgb(0x1f8a50))
    };
    let r = RING.1;
    g.round_arc(x, y, r, 1., 3.5, veil(k, 0.16));
    let left = 1. - closed;
    let round = left + (1. - left) * back;
    g.round_arc(x, y, r, round, 3.5, mix(red, green, back));
    let up = 5.5 * (1. - closed * (1. - back));
    let (r, top) = (5., y - 5.5 - up);
    let mut bow = vec![(x - r, y)];
    bow.extend((0..=24).map(|i| {
        let a = std::f32::consts::PI * i as f32 / 24.;
        (x - r * a.cos(), top - r * a.sin())
    }));
    // Its free end leaves the lock while it's open.
    bow.push((x + r, y - 1. - up));
    g.outline(&bow, 2.8, k.text);
    g.rect(x - 9., y - 1., 18., 13., 3.5, k.text);
}

/// Its two lines from `x`, its middle at `y`: the count, each number out of
/// a little blur, melting into "You're back".
fn says(g: &mut Canvas, n: &Notice, k: &Colors, (x, y): (f32, f32), now: Instant, motion: bool) {
    let soft = mix(k.secondary, k.text, 0.6);
    let (one, two) = ((y - 11.) as i32, (y + 12.) as i32);
    let tick = if motion && n.back.is_none() {
        0.74 + 0.26 * ease(secs(n.ticked, now) / TICKS)
    } else {
        1.
    };
    let mut draw = |g: &mut Canvas, back: &bool| {
        g.bold = true;
        if *back {
            g.text("You're back", x as i32, one, 18, k.text);
            g.bold = false;
            g.text("Your time keeps counting.", x as i32, two, 13, soft);
            return;
        }
        let number = n.left.max(1).to_string();
        g.text("Idle in", x as i32, one, 18, k.text);
        let at = x + g.width("Idle in ", 18);
        let wide = g.width(&number, 18);
        let m = Melting {
            come: tick,
            old: None,
            dir: 0.,
        };
        let by = Melts {
            far: 0.,
            goes: 0.,
            comes: 11.,
        };
        let place = (at, y - 22., wide, 22.);
        melting(g, place, &m, &(), &by, 1., &mut |g, ()| {
            g.text(&number, at as i32, one, 18, k.text)
        });
        let end = at + wide + g.width(" ", 18);
        g.text("s", end as i32, one, 18, k.text);
        g.bold = false;
        let how = if n.testing {
            "Just a preview."
        } else {
            "Move the pointer to stay."
        };
        g.text(how, x as i32, two, 13, soft);
    };
    let turned = n.turned(now);
    let m = Melting {
        come: if n.back.is_some() { turned } else { 1. },
        old: (n.back.is_some() && turned < 1.).then_some((false, 1. - turned)),
        dir: -1.,
    };
    let by = Melts {
        far: 6.,
        goes: 7.,
        comes: 8.,
    };
    let place = (x, y - 22., 225., 44.);
    melting(g, place, &m, &n.back.is_some(), &by, 1., &mut draw);
}

fn faded(mut img: Pixmap, opacity: f32) -> Pixmap {
    if opacity < 1. {
        for v in img.data_mut() {
            *v = (f32::from(*v) * opacity.max(0.)) as u8;
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_closes_its_lock_and_folds_away() {
        let mut m = Clock::new();
        m.frame.prefs.motion = true;
        let start = Instant::now();
        let after = |s: f32| start + Duration::from_secs_f32(s);
        let mut n = Notice::new(start, 15);
        assert!(n.stands(start, true).0.w < 200.);
        // It springs past its size, inside its window.
        for i in 0..60 {
            let s = n.stands(after(i as f32 / 60.), true).0;
            assert!(s.w <= REMINDER.0 as f32 && s.h <= REMINDER.1 as f32);
        }
        assert_eq!(n.stands(after(2.), true).0.w, ROOM.width);
        assert_eq!(n.stands(start, false).0.w, ROOM.width);
        assert_eq!(n.closed(after(15.), true), 1.);
        n.counts(5, false, start);
        assert!((n.closed(after(1.), false) - 2. / 3.).abs() < 0.01);
        let mut fonts = Fonts::new();
        let there = notice(&mut fonts, &n, None, after(2.), &m);
        let middle = there.pixel(REMINDER.0 as u32 / 2, REMINDER.1 as u32 / 2);
        assert!(middle.unwrap().alpha() == 255);
        // The time is up: it folds at once.
        n.go(false, after(3.));
        assert!(!n.gone(after(3.1)) && n.gone(after(4.)));
        let away = notice(&mut fonts, &n, None, after(4.), &m);
        assert!(away.data().iter().all(|&v| v == 0));
    }

    #[test]
    fn back_in_time_it_says_so_then_folds() {
        let start = Instant::now();
        let after = |s: f32| start + Duration::from_secs_f32(s);
        let mut n = Notice::new(start, 10);
        n.counts(4, false, after(6.));
        n.go(true, after(6.5));
        n.go(false, after(6.6));
        assert!(n.is_going() && n.turned(after(7.)) == 1.);
        n.tick(after(8.));
        assert!(!n.gone(after(8.1)), "still saying it");
        n.tick(after(8.3));
        assert!(!n.gone(after(8.4)) && n.gone(after(9.)));
        // A preview has nobody to welcome back.
        let mut n = Notice::new(start, 10);
        n.counts(4, true, after(6.));
        n.go(true, after(6.5));
        assert!(n.back.is_none() && n.gone(after(7.5)));
    }
}
