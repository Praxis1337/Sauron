//! A light on one of the island's cards, from what was pressed or what it
//! asks: it opens once and sinks, or is drawn in and goes out. Pure state
//! and timing; `paint::bloom` draws the [`Lit`] it gives.
use super::{bloom::Colour, island::ease};
use std::time::{Duration, Instant};

/// How long one takes to open, stays, and takes to sink.
const OPENS: (f32, f32, f32) = (0.35, 0.4, 1.);
/// How long one takes to be drawn in, all of it.
const GATHERS: f32 = 1.1;

#[derive(Clone, Copy, Debug)]
pub struct Spark {
    tones: [Colour; 3],
    at: Instant,
    gathers: bool,
}

/// How one looks at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lit {
    pub tones: [Colour; 3],
    /// How strong, and how far out it reaches (0 to 1 each).
    pub level: f32,
    pub spread: f32,
}

impl Spark {
    /// It opens from where it is.
    pub fn opens(tones: [Colour; 3], now: Instant) -> Self {
        Self {
            tones,
            at: now,
            gathers: false,
        }
    }

    /// It's drawn in to there.
    pub fn gathers(tones: [Colour; 3], now: Instant) -> Self {
        Self {
            gathers: true,
            ..Self::opens(tones, now)
        }
    }

    /// How it looks now; none once it's over.
    pub fn lit(&self, now: Instant) -> Option<Lit> {
        let t = now.saturating_duration_since(self.at);
        if t >= Self::LASTS {
            return None;
        }
        let t = t.as_secs_f32();
        let (level, spread) = if self.gathers {
            let left = 1. - ease(t / GATHERS);
            let level = 0.75 * ease(t / 0.2) * (1. - ease((t - 0.5) / 0.6));
            (level, 0.15 + 0.85 * left)
        } else {
            let (up, stays, sinks) = OPENS;
            let level = 0.8 * ease(t / up) * (1. - ease((t - up - stays) / sinks));
            (level, 0.3 + 0.7 * ease(t / (up + stays)))
        };
        Some(Lit {
            tones: self.tones,
            level,
            spread,
        })
    }

    /// How long one lasts at most.
    const LASTS: Duration = Duration::from_millis(1750);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_and_sinks_or_is_drawn_in() {
        let t0 = Instant::now();
        let after = |ms| t0 + Duration::from_millis(ms);
        let tones = [[200., 90., 60.]; 3];
        let (open, close) = (Spark::opens(tones, t0), Spark::gathers(tones, t0));
        let at = |s: &Spark, ms| s.lit(after(ms)).unwrap();
        assert_eq!(at(&open, 0).level, 0., "from nothing");
        assert!(at(&open, 500).level > 0.7);
        assert!(at(&open, 700).spread > at(&open, 100).spread, "outwards");
        assert!(at(&close, 700).spread < at(&close, 100).spread, "inwards");
        for s in [open, close] {
            assert!(at(&s, 1749).level < 0.02, "gone before it's over");
            assert_eq!(s.lit(after(1750)), None);
        }
    }
}
