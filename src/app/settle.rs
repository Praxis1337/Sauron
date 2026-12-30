//! How the Eyes page looks now ([`Look`]), and its way there and its rest
//! ([`Settling`]). The page has one card of light, slid to dim the screen,
//! and a line about breaks under it. `view/slide.rs` draws the light.

use std::time::{Duration, Instant};

type Rgb = [f32; 3];

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| between(a[i], b[i], t))
}

/// `t` of the way from `a` to `b`.
fn between(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How the page looks. Everything but the light's colour goes from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// How far the light reaches: the dimming.
    pub level: f32,
    /// Dimming is on.
    pub on: f32,
    /// The colour of the light, each part to 255.
    pub light: Rgb,
    /// The colours to choose from show, in place of the one that's on.
    pub colours: f32,
    /// How full the ring is: the time since the last break.
    pub full: f32,
    /// The line about breaks is lit: one is near, or on.
    pub lit: f32,
    /// What's under that line shows.
    pub more: f32,
    /// There, how long to put the break off shows.
    pub later: f32,
    /// A break is on: the light goes quiet.
    pub rest: f32,
}

impl Look {
    fn each(self, to: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            level: f(self.level, to.level),
            on: f(self.on, to.on),
            light: [0, 1, 2].map(|i| f(self.light[i], to.light[i])),
            colours: f(self.colours, to.colours),
            full: f(self.full, to.full),
            lit: f(self.lit, to.lit),
            more: f(self.more, to.more),
            later: f(self.later, to.later),
            rest: f(self.rest, to.rest),
        }
    }

    /// Whether going there is only time passing, a second or so of it.
    fn drifts_to(self, to: Self) -> bool {
        (self.full - to.full).abs() < 0.02
            && Self {
                full: to.full,
                ..self
            } == to
    }
}

/// How long the page takes to get where it goes.
const MOVES: Duration = Duration::from_millis(620);

/// The page on its way from one look to the next, or at rest.
#[derive(Clone, Copy, Debug)]
pub struct Settling {
    from: Look,
    to: Look,
    at: Instant,
}

impl Settling {
    pub fn new(to: Look) -> Self {
        let now = Instant::now();
        Self {
            from: to,
            to,
            at: now.checked_sub(MOVES).unwrap_or(now),
        }
    }

    pub fn moving(&self) -> bool {
        self.from != self.to && self.at.elapsed() < MOVES
    }

    pub fn is_at(&self, to: Look) -> bool {
        self.to == to
    }

    pub fn look(&self, now: Instant) -> Look {
        let t = now.saturating_duration_since(self.at).as_secs_f32() / MOVES.as_secs_f32();
        if t >= 1. {
            return self.to;
        }
        let t = 1. - (1. - t).powi(3);
        self.from.each(self.to, |a, b| between(a, b, t))
    }

    /// It looks different from now on. `held`: the light is in the
    /// person's hand, and follows it at once. `still`: it's there at once.
    pub fn go(&mut self, to: Look, now: Instant, held: bool, still: bool) {
        if still {
            if self.moving() || !self.is_at(to) {
                *self = Self::new(to);
            }
            return;
        }
        if self.is_at(to) {
            return;
        }
        if held {
            // Only how far it reaches; the rest goes on as it was.
            (self.from.level, self.to.level) = (to.level, to.level);
        }
        if self.to.drifts_to(to) {
            self.to = to;
            if now.saturating_duration_since(self.at) >= MOVES {
                self.from = to;
            }
            return;
        }
        (self.from, self.to, self.at) = (self.look(now), to, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: Look = Look {
        level: 0.,
        on: 0.,
        light: [236., 150., 112.],
        colours: 0.,
        full: 0.,
        lit: 0.,
        more: 0.,
        later: 0.,
        rest: 0.,
    };

    #[test]
    fn it_goes_there_softly_and_then_rests() {
        let mut s = Settling::new(OFF);
        assert!(!s.moving());
        let now = Instant::now();
        let half = Look {
            level: 0.5,
            on: 1.,
            ..OFF
        };
        s.go(half, now, false, false);
        assert!(s.moving() && s.look(now) == OFF);
        let level = s.look(now + MOVES / 2).level;
        assert!(level > 0.25 && level < 0.5);
        assert_eq!(s.look(now + MOVES), half);
        // At once without animations.
        s.go(OFF, now + MOVES, false, true);
        assert!(!s.moving() && s.look(now) == OFF);
        // On its way when nothing can be drawn any more: it's there, too.
        s.go(half, Instant::now(), false, false);
        assert!(s.moving());
        s.go(half, Instant::now(), false, true);
        assert!(!s.moving() && s.look(Instant::now()) == half);
    }

    #[test]
    fn the_light_in_the_hand_follows_at_once_and_a_second_moves_nothing() {
        let mut s = Settling::new(Look { on: 1., ..OFF });
        let now = Instant::now();
        for level in [0.1, 0.4, 0.2] {
            let to = Look {
                level,
                on: 1.,
                ..OFF
            };
            s.go(to, now, true, false);
            assert_eq!(s.look(now).level, level);
        }
        assert!(!s.moving());
        let later = Look {
            level: 0.2,
            on: 1.,
            full: 1. / 1200.,
            ..OFF
        };
        s.go(later, now, false, false);
        assert!(!s.moving() && s.look(now) == later);
    }
}
