//! How the card moves: as the island does. It springs open from a small
//! pill, its parts come in one after another out of a blur, it springs to a
//! new height when it shows something else, and folds back into the pill to
//! leave. Pure timing, with the island's own curves.
use super::Room;
use crate::app::{ease, spring};

/// The pill the card opens from and folds into, in points.
const PILL: (f32, f32) = (190., 40.);

/// The card's shape, in points: centred across the window, `y` from the
/// top of the room the tallest card takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

impl Shape {
    pub fn card(room: Room, height: f32) -> Self {
        Self {
            y: room.top_of(height),
            w: room.width,
            h: height,
            r: room.radius,
        }
    }

    pub fn pill(room: Room) -> Self {
        Self {
            y: (room.tallest - PILL.1) / 2.,
            w: PILL.0,
            h: PILL.1,
            r: PILL.1 / 2.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    /// From one thing shown to another.
    Change,
    Fold,
}

/// All of these take `t`, the seconds since the motion began.
impl Kind {
    /// It opens wide first, then tall, and folds the other way.
    pub fn shape(self, f: Shape, to: Shape, t: f32) -> Shape {
        let (w, h) = match self {
            Kind::Open => (spring(t / 0.5), spring((t - 0.07) / 0.56)),
            Kind::Change => (spring(t / 0.48), spring((t - 0.02) / 0.48)),
            Kind::Fold => (ease((t - 0.05) / 0.4), ease(t / 0.36)),
        };
        let go = |a: f32, b: f32, p: f32| a + (b - a) * p;
        Shape {
            y: go(f.y, to.y, h),
            w: go(f.w, to.w, w),
            h: go(f.h, to.h, h).max(8.),
            r: go(f.r, to.r, h.min(1.)),
        }
    }

    /// How far the `nth` part to arrive has come in.
    pub fn coming(self, nth: usize, t: f32) -> f32 {
        let n = nth as f32;
        match self {
            Kind::Open => ease((t - 0.18 - 0.055 * n) / 0.36),
            Kind::Change => ease((t - 0.06 - 0.04 * n) / 0.3),
            Kind::Fold => 0.,
        }
    }

    /// How much is left of a part that goes.
    pub fn going(self, t: f32) -> f32 {
        1. - ease(t / 0.16)
    }

    /// The whole card's opacity, from `had`.
    pub fn opacity(self, had: f32, t: f32) -> f32 {
        match self {
            Kind::Fold => had * (1. - ease((t - 0.2) / 0.24)),
            _ => had + (1. - had) * ease(t / 0.2),
        }
    }

    pub fn over(self, t: f32) -> bool {
        t >= match self {
            Kind::Open => 0.8,
            Kind::Change => 0.55,
            Kind::Fold => 0.45,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_card::{At, MARGIN};

    const ROOM: Room = Room {
        width: 460.,
        tallest: 600.,
        radius: 24.,
        side: 22.,
        at: At::Middle,
        tint: (184, 204),
    };

    #[test]
    fn every_motion_ends_exactly_where_it_goes() {
        let (small, tall) = (Shape::card(ROOM, 200.), Shape::card(ROOM, ROOM.tallest));
        for (kind, from, to) in [
            (Kind::Open, Shape::pill(ROOM), tall),
            (Kind::Change, tall, small),
            (Kind::Fold, small, Shape::pill(ROOM)),
        ] {
            assert_eq!(kind.shape(from, to, 0.), from);
            let end = (0..).map(|i| i as f32 / 60.).find(|&t| kind.over(t));
            let end = end.unwrap();
            let last = kind.shape(from, to, end);
            for (a, b) in [
                (last.y, to.y),
                (last.w, to.w),
                (last.h, to.h),
                (last.r, to.r),
            ] {
                assert!((a - b).abs() < 0.01, "{kind:?}: {last:?} for {to:?}");
            }
            if kind == Kind::Fold {
                assert_eq!((kind.going(end), kind.opacity(1., end)), (0., 0.));
            } else {
                // Four parts at most: banner, words, notes, buttons.
                assert_eq!((kind.coming(3, end), kind.opacity(0., end)), (1., 1.));
            }
        }
    }

    #[test]
    fn it_springs_past_its_size_but_stays_inside_its_window() {
        let to = Shape::card(ROOM, ROOM.tallest);
        let all = (0..60).map(|i| Kind::Open.shape(Shape::pill(ROOM), to, i as f32 / 60.));
        let (w, h) = all.fold((0f32, 0f32), |m, s| (m.0.max(s.w), m.1.max(s.h)));
        assert!(w > to.w && h > to.h, "{w} × {h}");
        let room = 2. * MARGIN;
        assert!(w < to.w + room && h < to.h + room, "{w} × {h}");
    }
}
