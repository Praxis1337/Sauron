//! The island and the top bar: whether its window is the docked one, why it
//! can't dock, and what the bug report was told. After it couldn't dock, the
//! bar is tried again: a window over the bar is waited out, so the island
//! doesn't jump up under it and back; anything else is tried again less and
//! less often, then let be. `serve` does the X calls.
use super::trace::Placed;
use std::time::{Duration, Instant};
use x11rb::protocol::xproto::Window;

const FIRST: Duration = Duration::from_secs(1);
const MOST: Duration = Duration::from_secs(60);
/// How often the docked island's hit area on the bar is looked at.
const LOOK: Duration = Duration::from_secs(1);

/// Where docking stands. Whether there's a bar to dock on is
/// `Clock::can_dock`, which a drag reads too.
pub(super) struct Dock {
    /// Why it can't dock, for the bug report.
    why_not: Option<String>,
    /// Where the bug report was last told it is.
    told: Option<Placed>,
    /// Whether the pill's window is the docked one. Set before the window is
    /// attached to the bar, so after a failure it's made again, floating.
    pub(super) window_docked: bool,
    /// After docking failed: when it's tried again.
    retry: Option<Redock>,
    /// When the docked pill's hit area on the bar is next looked at.
    next_look: Instant,
}

impl Dock {
    /// `why_not` when there's no bar to dock on from the start.
    pub(super) fn new(why_not: Option<String>, now: Instant) -> Self {
        Self {
            why_not,
            told: None,
            window_docked: false,
            retry: None,
            next_look: now,
        }
    }

    /// Whether to try the bar again now, after a failure; `cover` looks at
    /// what's over the bar.
    pub(super) fn try_again(
        &mut self,
        now: Instant,
        cover: impl FnOnce() -> Option<Window>,
    ) -> bool {
        self.retry.as_mut().is_some_and(|r| r.due(now, cover))
    }

    /// Attaching to the bar failed at `now`, with `cover` over the bar.
    pub(super) fn failed(&mut self, why: String, cover: Option<Window>, now: Instant) {
        self.why_not = Some(why);
        self.retry = Redock::after(self.retry.take(), cover, now);
    }

    /// The pill is on the bar, and takes its clicks there.
    pub(super) fn attached(&mut self) {
        self.retry = None;
        self.why_not = None;
    }

    /// Where the island is now, if the bug report hasn't been told yet.
    pub(super) fn placed(&mut self, docked: bool) -> Option<Placed> {
        let at = if docked {
            Placed::TopBar
        } else {
            Placed::Floating(self.why_not.clone())
        };
        if self.told.as_ref() == Some(&at) {
            return None;
        }
        self.told = Some(at.clone());
        Some(at)
    }

    /// Whether the docked pill's hit area is to be looked at now: once a
    /// second.
    pub(super) fn look_due(&mut self, now: Instant) -> bool {
        if !self.window_docked || now < self.next_look {
            return false;
        }
        self.next_look = now + LOOK;
        true
    }
}

/// When the bar is tried again.
struct Redock {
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
    fn after(before: Option<Self>, cover: Option<Window>, now: Instant) -> Option<Self> {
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
    fn due(&mut self, now: Instant, cover: impl FnOnce() -> Option<Window>) -> bool {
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

    fn floating(why: &str) -> Option<Placed> {
        Some(Placed::Floating(Some(why.into())))
    }

    /// The steps `serve` takes, in its order.
    #[test]
    fn a_failed_dock_floats_says_why_and_docks_again() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut d = Dock::new(None, t);
        assert!(!d.try_again(t + s(9), || None), "nothing failed yet");
        // The window is made for the bar, but can't be attached to it.
        d.window_docked = true;
        d.failed("covered".into(), Some(7), t);
        // The next pass floats: the window doesn't fit that, so it's made again.
        assert!(d.window_docked);
        d.window_docked = false;
        assert_eq!(d.placed(false), floating("covered"));
        assert_eq!(d.placed(false), None, "told once");
        // Tried again once the bar is free, and failed for another reason.
        assert!(!d.try_again(t + s(1), || Some(7)), "still covered");
        assert!(d.try_again(t + s(2), || None));
        d.window_docked = true;
        d.failed("no clock".into(), None, t + s(2));
        d.window_docked = false;
        assert_eq!(d.placed(false), floating("no clock"));
        assert!(!d.try_again(t + s(3), || None), "waits longer each time");
        // Tried again, and docked.
        assert!(d.try_again(t + s(4), || None));
        d.window_docked = true;
        d.attached();
        assert_eq!(d.placed(true), Some(Placed::TopBar));
        assert_eq!(d.placed(true), None, "told once");
        assert!(!d.try_again(t + s(99), || None), "nothing left to try");
        // Dragged off the bar: no reason left over from before.
        d.window_docked = false;
        assert_eq!(d.placed(false), Some(Placed::Floating(None)));
        // The next failure starts from the shortest wait again.
        d.failed("no clock".into(), None, t + s(100));
        assert!(d.try_again(t + s(101), || None));
    }

    #[test]
    fn a_desktop_with_no_bar_says_so_and_is_not_tried_again() {
        let t = Instant::now();
        let mut d = Dock::new(Some("no bar".into()), t);
        assert_eq!(d.placed(false), floating("no bar"));
        assert!(!d.try_again(t + MOST, || None));
    }

    #[test]
    fn the_hit_area_is_looked_at_once_a_second_while_docked() {
        let t = Instant::now();
        let mut d = Dock::new(None, t);
        assert!(!d.look_due(t), "floating");
        d.window_docked = true;
        assert!(d.look_due(t), "at once");
        assert!(!d.look_due(t + LOOK / 2));
        assert!(d.look_due(t + LOOK));
    }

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
