//! The dial on the Eyes page: a ring of light to turn, to dim the screen.
//! With breaks on, a thin ring inside it fills until the next one; on a
//! break only that ring stays.
//!
//! This file has how it looks now ([`Look`]), its way there and its rest
//! ([`Settling`]), and its soft light. iced can blur nothing itself, so the
//! light is a small picture, drawn when it changes and spread out. The rings
//! themselves are drawn sharp by `view/dial.rs`.

use iced::widget::image::Handle;
use std::{
    collections::HashMap,
    f32::consts::TAU,
    sync::Mutex,
    time::{Duration, Instant},
};

/// The dial is drawn on a sheet this many units a side, its middle in the
/// middle. Its light spills over by [`SPILL`] on every side.
pub const SHEET: f32 = 380.;
pub const SPILL: f32 = 32.;
/// How far the thick ring and the thin one are from the middle.
pub const THICK: f32 = 138.;
pub const THIN: f32 = 108.;
/// The thick ring goes from the sun to the moon: where it starts, in degrees
/// clockwise from the right, and how far it goes.
pub const START: f32 = 145.;
pub const SWEEP: f32 = 250.;

type Rgb = [f32; 3];

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| between(a[i], b[i], t))
}

/// `t` of the way from `a` to `b`.
pub fn between(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How strong the thick ring's light is this far along: all of it at the
/// sun, a glimmer at the moon.
pub fn strength(along: f32) -> f32 {
    1. - 0.72 * along
}

/// How the dial looks. Everything but its colour goes from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How far it's turned: the dimming.
    pub level: f32,
    /// Dimming is on.
    pub on: f32,
    /// The colour of its light, each part to 255.
    pub light: Rgb,
    /// How full the thin ring is: the time since the last break.
    pub full: f32,
    /// The thin ring is there: breaks are on.
    pub breaks: f32,
    /// A break is on: only the thin ring stays.
    pub rest: f32,
}

impl Look {
    fn each(self, to: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            level: f(self.level, to.level),
            on: f(self.on, to.on),
            light: [0, 1, 2].map(|i| f(self.light[i], to.light[i])),
            full: f(self.full, to.full),
            breaks: f(self.breaks, to.breaks),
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

/// How long the dial takes to get where it goes.
const MOVES: Duration = Duration::from_millis(620);

/// The dial on its way from one look to the next, or at rest.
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

    /// It looks different from now on. `held`: the ring is in the person's
    /// hand, and follows it at once. `still`: it's there at once.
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
            // Only how far it's turned; the rest goes on as it was.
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

/// A light to paint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glow {
    /// Round the thick ring, turned this far.
    Thick(f32),
    /// Round the thin ring, this full, and this far into a break.
    Thin(f32, f32),
    /// Round the knob, on a sheet of its own.
    Knob,
}

/// A pixel of a light covers this many units.
const COARSE: f32 = 3.;
/// The knob's light is this many pixels across.
const KNOB: usize = 48;

type Key = (u8, u16, u8, [u8; 3]);
/// The lights of the open page.
static KEPT: Mutex<Option<HashMap<Key, Handle>>> = Mutex::new(None);

/// The page is left: its lights go.
pub fn forget() {
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// `glow` in this colour, painted the first time it's asked for. A second of
/// the countdown changes nothing the eye could see, so it's painted in steps.
pub fn light(glow: Glow, colour: Rgb) -> Handle {
    let ink = colour.map(|v| v.round().clamp(0., 255.) as u8);
    let steps = |t: f32, n: f32| (t.clamp(0., 1.) * n).round();
    let key = match glow {
        Glow::Thick(turned) => (0, steps(turned, 400.) as u16, 0, ink),
        Glow::Thin(full, rest) => (1, steps(full, 240.) as u16, steps(rest, 40.) as u8, ink),
        Glow::Knob => (2, 0, 0, ink),
    };
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.get_or_insert_default();
    // Turned for a while: the old ones go.
    if kept.len() > 160 {
        kept.clear();
    }
    kept.entry(key)
        .or_insert_with(|| {
            let (side, cover) = match glow {
                Glow::Thick(_) => band(THICK, 26., (START, SWEEP), f32::from(key.1) / 400., 13.),
                Glow::Thin(..) => {
                    let (full, rest) = (f32::from(key.1) / 240., f32::from(key.2) / 40.);
                    let (wide, soft) = (between(12., 34., rest), between(9., 24., rest));
                    band(THIN, wide, (-90., 360.), full, soft)
                }
                Glow::Knob => (KNOB, knob()),
            };
            let mut rgba = Vec::with_capacity(cover.len() * 4);
            for (i, a) in cover.into_iter().enumerate() {
                // Between two strengths, some pixels take one and some the
                // other: spread out, no bands show.
                let (x, y) = (i % side, i / side);
                let grain = ((x * 7 + y * 13 + (x ^ y) * 5) % 16) as f32 / 16.;
                rgba.extend(ink);
                rgba.push((a * 255. + grain).clamp(0., 255.) as u8);
            }
            Handle::from_rgba(side as u32, side as u32, rgba)
        })
        .clone()
}

/// Part of a ring, blurred: how much of it each pixel has. `along` is where
/// it starts and how far all of it goes, in degrees; `part` of that is lit.
/// The thick ring's light fades along the way.
fn band(
    radius: f32,
    wide: f32,
    (start, sweep): (f32, f32),
    part: f32,
    soft: f32,
) -> (usize, Vec<f32>) {
    let side = ((SHEET + 2. * SPILL) / COARSE) as usize;
    let half = side as f32 / 2.;
    let mut cover = vec![0.; side * side];
    for (i, cover) in cover.iter_mut().enumerate() {
        let x = ((i % side) as f32 + 0.5 - half) * COARSE;
        let y = ((i / side) as f32 + 0.5 - half) * COARSE;
        let on = ((wide / 2. - (x.hypot(y) - radius).abs()) / COARSE + 0.5).clamp(0., 1.);
        let along = (y.atan2(x).to_degrees() - start).rem_euclid(360.) / sweep;
        if on > 0. && part > 0. && along <= part {
            *cover = on * if sweep < 360. { strength(along) } else { 1. };
        }
    }
    (side, blurred(&cover, side, soft / COARSE))
}

/// A square picture `side` pixels across, blurred along one way and then the
/// other.
fn blurred(cover: &[f32], side: usize, soft: f32) -> Vec<f32> {
    let reach = (soft * 3.).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=2 * reach)
        .map(|i| (-(i as f32 - reach as f32).powi(2) / (2. * soft * soft)).exp())
        .collect();
    let all: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|v| *v /= all);
    // Each pass also swaps rows and columns, so two of them end upright.
    let pass = |from: &[f32]| {
        let mut to = vec![0.; from.len()];
        for (row, line) in from.chunks(side).enumerate() {
            for at in 0..side {
                let first = at.saturating_sub(reach);
                let last = (at + reach).min(side - 1);
                to[at * side + row] = line[first..=last]
                    .iter()
                    .zip(&kernel[first + reach - at..])
                    .map(|(v, k)| v * k)
                    .sum();
            }
        }
        to
    };
    pass(&pass(cover))
}

fn knob() -> Vec<f32> {
    let half = KNOB as f32 / 2.;
    (0..KNOB * KNOB)
        .map(|i| {
            let x = (i % KNOB) as f32 + 0.5 - half;
            let y = (i / KNOB) as f32 + 0.5 - half;
            let away = (x.hypot(y) / half).min(1.);
            // Half of a wave: no edge anywhere.
            (0.5 + 0.5 * (away * TAU / 2.).cos()).powf(1.6)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: Look = Look {
        level: 0.,
        on: 0.,
        light: [236., 150., 112.],
        full: 0.,
        breaks: 0.,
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
    fn the_ring_in_the_hand_follows_at_once_and_a_second_moves_nothing() {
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

    /// How strong a light is at a place on the sheet.
    fn at(cover: &(usize, Vec<f32>), radius: f32, degrees: f32) -> f32 {
        let (side, cover) = cover;
        let angle = degrees.to_radians();
        let spot = |v: f32| ((v * radius + SHEET / 2. + SPILL) / COARSE) as usize;
        cover[spot(angle.sin()) * side + spot(angle.cos())]
    }

    #[test]
    fn the_light_is_where_the_ring_is_lit_and_fades_along_it() {
        let half = band(THICK, 26., (START, SWEEP), 0.5, 13.);
        let on = |t: f32| at(&half, THICK, START + SWEEP * t);
        assert!(on(0.1) > on(0.3) && on(0.3) > 0.3);
        assert!(on(0.7) < 0.02, "not past the knob");
        assert!(at(&half, 60., START + SWEEP * 0.2) < 0.02, "nor inside");
        let none = band(THICK, 26., (START, SWEEP), 0., 13.);
        assert!(none.1.iter().all(|v| *v == 0.));
        // Even the widest light stays on its sheet.
        for light in [
            band(THICK, 26., (START, SWEEP), 1., 13.),
            band(THIN, 34., (-90., 360.), 1., 24.),
        ] {
            let side = light.0;
            for i in 0..side {
                for edge in [i, i * side, i * side + side - 1, (side - 1) * side + i] {
                    assert!(light.1[edge] < 0.012, "{}", light.1[edge]);
                }
            }
        }
    }

    #[test]
    fn a_second_of_the_countdown_paints_nothing_new() {
        let id = |full: f32| light(Glow::Thin(full, 0.), [1., 2., 3.]).id();
        assert_eq!(id(0.5), id(0.5 + 1. / 1200.));
        assert_ne!(id(0.5), id(0.6));
    }
}
