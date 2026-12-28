//! Trying the top bar again after the island couldn't dock on it. A window
//! over the bar is waited out, so the island doesn't jump up under it and
//! back; anything else is tried again less and less often, then let be.
use std::time::{Duration, Instant};
use x11rb::protocol::xproto::Window;

const FIRST: Duration = Duration::from_secs(1);
const MOST: Duration = Duration::from_secs(60);

pub(super) struct Redock {
    /// The window that was over the bar, if that's what failed.
    cover: Option<Window>,
    next: Instant,
    wait: Duration,
}

impl Redock {
    /// Docking failed at `now` with `cover` over the bar; `before` is the
    /// failure before it, with no success between. None once it has failed
    /// long enough with nothing over the bar to wait for: each try shows on
    /// the bar for a moment, so it isn't tried for ever.
    pub(super) fn after(before: Option<Self>, cover: Option<Window>, now: Instant) -> Option<Self> {
        let last = before.map(|b| b.wait);
        if cover.is_none() && last == Some(MOST) {
            return None;
        }
        let wait = last.map_or(FIRST, |w| (w * 2).min(MOST));
        Some(Self {
            cover,
            next: now + wait,
            wait,
        })
    }

    /// Whether to try again now; `cover` looks at what's over the bar.
    pub(super) fn due(&mut self, now: Instant, cover: impl FnOnce() -> Option<Window>) -> bool {
        if now < self.next {
            return false;
        }
        if self.cover.is_some() && cover() == self.cover {
            self.next = now + FIRST;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_covered_bar_is_waited_out() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut r = Redock::after(None, Some(7), t).unwrap();
        assert!(!r.due(t, || None), "not at once");
        assert!(!r.due(t + s(1), || Some(7)), "still covered");
        assert!(!r.due(t + s(1), || None), "looked at once a second");
        assert!(r.due(t + s(2), || None), "uncovered");
    }

    #[test]
    fn other_failures_are_tried_less_and_less_often_then_let_be() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut r = None;
        for wait in [1, 2, 4, 8, 16, 32, 60] {
            r = Redock::after(r, None, t);
            let r = r.as_mut().unwrap();
            assert!(!r.due(t + s(wait - 1), || None), "{wait}");
            assert!(r.due(t + s(wait), || Some(7)), "{wait}");
        }
        // A window over the bar is still waited for: that shows nothing.
        let last = || {
            Some(Redock {
                cover: None,
                next: t,
                wait: MOST,
            })
        };
        assert!(Redock::after(last(), Some(7), t).is_some());
        assert!(Redock::after(r, None, t).is_none());
    }
}
