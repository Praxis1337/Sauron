//! The idle reminder: a red glass pill with a padlock that closes as the
//! seconds run out.
use super::super::{island::REMINDER, model::Clock};
use super::{
    canvas::{rounded_mask, Canvas, Fonts},
    compose::{frost, lay_part, sheen},
    palette,
};
use crate::{
    glass_card::{
        motion::{Kind, Shape},
        At, Room,
    },
    theme::{alpha, mix, rgb},
};
use iced::Color;
use std::time::{Duration, Instant};
use tiny_skia::{IntRect, Pixmap};

/// The pill in its window, which has room for it to spring past its size.
const ROOM: Room = Room {
    width: 330.,
    tallest: 80.,
    radius: 40.,
    side: 14.,
    at: At::Middle,
    tint: (210, 210),
};

/// The reminder on screen: when it came, how long it counts, and since when
/// it goes.
pub struct Notice {
    since: Instant,
    lasts: f32,
    left: u64,
    testing: bool,
    going: Option<Instant>,
}

impl Notice {
    pub fn new(now: Instant, left: u64) -> Self {
        Self {
            since: now,
            lasts: left.max(1) as f32,
            left,
            testing: false,
            going: None,
        }
    }

    pub fn counts(&mut self, left: u64, testing: bool) {
        (self.left, self.testing) = (left, testing);
    }

    /// The person is back: it folds away.
    pub fn go(&mut self, now: Instant) {
        self.going.get_or_insert(now);
    }

    pub fn is_going(&self) -> bool {
        self.going.is_some()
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
            secs(self.since, self.going.unwrap_or(now))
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
    let (red, danger) = if k.dark {
        (rgb(0x5c160e), rgb(0xffab9f))
    } else {
        (rgb(0xffd6ce), rgb(0xa3200f))
    };
    let mask = rounded_mask(w, h, x, y, shape.w, shape.h, shape.r);
    let mut g = Canvas::new(fonts, w, h);
    if let Some(b) = backdrop {
        g.img = frost(b, w, h, mask.as_ref(), 1.);
    }
    let tint = if backdrop.is_some() { 0.82 } else { 1. };
    g.rect(x, y, shape.w, shape.h, shape.r, alpha(red, tint));
    let edge = if k.dark { 0.16 } else { 0.6 };
    let edge = alpha(Color::WHITE, edge);
    g.ring(x, y, shape.w, shape.h, shape.r, 1., edge);
    sheen(&mut g.img, x, y, shape.w, shape.h, shape.r, 1.);
    if words > 0. {
        let mut out = g.img;
        let mut g = Canvas::new(g.fonts, w, h);
        let (left, mid) = (((w as f32 - ROOM.width) / 2.) as i32, h / 2);
        let lock = (left + 42, mid);
        g.circle(lock.0 as f32, lock.1 as f32, 27., alpha(danger, 0.16));
        padlock(&mut g, lock, n.closed(now, motion), danger);
        g.bold = true;
        let line = format!("Idle in {} s", n.left.max(1));
        g.text(&line, left + 86, mid - 11, 18, k.text);
        g.bold = false;
        let how = if n.testing {
            "Just a preview."
        } else {
            "Move the pointer to stay."
        };
        let soft = mix(k.secondary, k.text, 0.35);
        g.text(how, left + 86, mid + 13, 13, soft);
        if let Some(all) = IntRect::from_xywh(0, 0, w as u32, h as u32) {
            lay_part(&mut out, &g.img, all, words, 6., 0., mask.as_ref());
        }
        return faded(out, opacity);
    }
    faded(g.img, opacity)
}

/// A padlock round `(x, y)`, its bow up until it has `closed`.
fn padlock(g: &mut Canvas, (x, y): (i32, i32), closed: f32, color: Color) {
    let (x, y) = (x as f32, y as f32);
    let up = 6. * (1. - closed);
    let (r, top) = (6., y - 6. - up);
    let mut bow = vec![(x - r, y)];
    bow.extend((0..=24).map(|i| {
        let a = std::f32::consts::PI * i as f32 / 24.;
        (x - r * a.cos(), top - r * a.sin())
    }));
    // Its free end leaves the lock while it's open.
    bow.push((x + r, y - up));
    g.outline(&bow, 3., color);
    g.rect(x - 11., y - 2., 22., 16., 4., color);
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
        n.counts(5, false);
        assert!((n.closed(after(1.), false) - 2. / 3.).abs() < 0.01);
        let mut fonts = Fonts::new();
        let there = notice(&mut fonts, &n, None, after(2.), &m);
        assert!(there.pixel(REMINDER.0 as u32 / 2, 12).unwrap().alpha() == 255);
        n.go(after(3.));
        assert!(!n.gone(after(3.1)) && n.gone(after(4.)));
        let away = notice(&mut fonts, &n, None, after(4.), &m);
        assert!(away.data().iter().all(|&v| v == 0));
    }
}
