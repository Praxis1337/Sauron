//! The pointer and the island: dragging the pill, and whether the pointer
//! still holds an open card or a banner.
use crate::app::desktop_clock::model::Clock;
use std::time::{Duration, Instant};

/// The pill held down: where the press began (root), where the pill was
/// then, and whether it has moved enough to be a drag.
pub(super) struct Drag {
    pub(super) start: (i32, i32),
    pub(super) from: (i32, i32),
    pub(super) moved: bool,
}
impl Drag {
    /// The pointer is at (`x`, `y`) on the screen: the pill follows it,
    /// once it's moved enough to be a drag.
    pub(super) fn update(&mut self, x: i16, y: i16, m: &Clock, pos: &mut (i32, i32)) {
        let dx = i32::from(x) - self.start.0;
        let dy = i32::from(y) - self.start.1;
        // Docked, the island has its place on the top bar: a click there is
        // just a click.
        let docked = m.frame.prefs.docked && m.can_dock;
        if docked {
            return;
        }
        self.moved |= dx.abs().max(dy.abs()) >= 5;
        if self.moved {
            pos.0 = self.from.0 + dx;
            pos.1 = self.from.1 + dy;
        }
    }
}

/// A rectangle on screen: x, y, width, height.
pub(super) type Rect = (i32, i32, i32, i32);

/// Whether the point is on any of the rectangles, with `slack` pixels
/// around each.
pub(super) fn over_any((px, py): (i32, i32), rects: &[Rect], slack: i32) -> bool {
    rects.iter().any(|&(x, y, w, h)| {
        (x - slack..x + w + slack).contains(&px) && (y - slack..y + h + slack).contains(&py)
    })
}

/// How long the pointer stays off the island before it lets go.
const LET_GO: Duration = Duration::from_millis(200);

/// Whether the pointer still holds the island (an open card, a banner).
/// Only the pointer moving off it lets go, and only once it has stayed off
/// a moment, so brushing an edge doesn't count. The island moving away
/// from a pointer that stays still, as a card reshapes or the list
/// shrinks after a dismiss, isn't the pointer leaving.
#[derive(Default)]
pub(super) struct Hold {
    /// The pointer when last looked at.
    last: Option<(i32, i32)>,
    /// Whether the pointer has been on the island since it was let go.
    on: bool,
    /// Since when the pointer has moved off it.
    off_since: Option<Instant>,
}

impl Hold {
    pub(super) fn holds(&mut self, pointer: (i32, i32), over: bool, now: Instant) -> bool {
        let moved = self.last.is_some_and(|last| last != pointer);
        self.last = Some(pointer);
        if over {
            self.on = true;
            self.off_since = None;
            return true;
        }
        if !self.on {
            return false;
        }
        if moved {
            self.off_since.get_or_insert(now);
        }
        let gone = self
            .off_since
            .is_some_and(|at| now.saturating_duration_since(at) >= LET_GO);
        if gone {
            *self = Self {
                last: self.last,
                ..Self::default()
            };
        }
        !gone
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// The pointer holds the island as of now, wherever it is (a drag on
    /// it just let go, off it): it lets go only once it moves off.
    pub(super) fn keep(&mut self) {
        *self = Self {
            on: true,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_drag_respects_the_dock() {
        let mut m = Clock::new();
        let mut pos = (889, 27);
        let mut g = Drag {
            start: (960, 44),
            from: pos,
            moved: false,
        };
        // Docked on the top bar: it stays, and it's a click.
        m.frame.prefs.docked = true;
        g.update(840, 123, &m, &mut pos);
        assert!(!g.moved);
        assert_eq!(pos, (889, 27));
        m.frame.prefs.docked = false;
        g.update(840, 123, &m, &mut pos);
        assert!(g.moved);
        assert_eq!(pos, (769, 106));
    }

    #[test]
    fn where_the_island_is_going_holds_the_pointer() {
        // Mid-spring the card is drawn short, the pointer already where it
        // will be: it's on the island.
        let drawn = (100, 0, 400, 120);
        let goal = (100, 0, 400, 300);
        assert!(!over_any((300, 200), &[drawn], 6));
        assert!(over_any((300, 200), &[drawn, goal], 6));
        // A few pixels of slack around the edge, and no more.
        assert!(over_any((97, 50), &[drawn], 6));
        assert!(!over_any((93, 50), &[drawn], 6));
    }

    #[test]
    fn only_the_pointer_moving_off_lets_go() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut h = Hold::default();
        // Never on it: nothing to hold.
        assert!(!h.holds((10, 10), false, t));
        assert!(h.holds((10, 10), true, t));
        // The list shrinks away from a still pointer: still held.
        assert!(h.holds((10, 10), false, ms(16)));
        assert!(h.holds((10, 10), false, ms(2000)));
        // The pointer moves off: held a moment, then let go.
        assert!(h.holds((10, 40), false, ms(2016)));
        assert!(h.holds((10, 40), false, ms(2100)));
        assert!(!h.holds((10, 40), false, ms(2216)));
        assert!(!h.holds((10, 41), false, ms(2300)), "let go stays let go");
        // Back on it before the moment is up: still held, and the next
        // brush starts over.
        assert!(h.holds((10, 10), true, ms(3000)));
        assert!(h.holds((10, 50), false, ms(3016)));
        assert!(h.holds((10, 10), true, ms(3100)));
        assert!(h.holds((10, 50), false, ms(3116)));
        assert!(h.holds((10, 50), false, ms(3300)));
        h.reset();
        assert!(!h.holds((10, 50), false, ms(3316)));
        // A drag let go off it: still held, until the pointer moves off.
        h.keep();
        assert!(h.holds((10, 50), false, ms(4000)));
        assert!(h.holds((10, 50), false, ms(5000)));
        assert!(h.holds((10, 60), false, ms(5016)));
        assert!(!h.holds((10, 60), false, ms(5300)));
    }
}
