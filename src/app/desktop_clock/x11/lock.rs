//! The lock screen going away. The app hears of an unlock up to two seconds
//! late, with the desktop's own clock back on its bar at once: so while the
//! app says it's locked, the window over the screen is watched, and the
//! island comes back with just the time as soon as it goes. A lock screen
//! that was never seen is waited out: the island never shows over one.
use std::time::{Duration, Instant};

/// How often it's looked at while the session is locked.
const LOOK: Duration = Duration::from_millis(200);

pub(super) struct LockWatch {
    seen: bool,
    lifted: bool,
    pub(super) next: Instant,
}

impl LockWatch {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            seen: false,
            lifted: false,
            next: now,
        }
    }

    /// Whether to look now.
    pub(super) fn due(&mut self, now: Instant) -> bool {
        let due = now >= self.next;
        if due {
            self.next = now + LOOK;
        }
        due
    }

    /// What's over the bar: nothing, or a window and whether it fills the
    /// monitor; `gnome` is GNOME's own lock screen, which is no window.
    pub(super) fn look(&mut self, gnome: bool, over: Option<bool>) {
        if gnome || over == Some(true) {
            self.seen = true;
        }
        self.lifted = self.seen && !gnome && over.is_none();
    }

    /// The lock screen was there and is gone.
    pub(super) fn lifted(&self) -> bool {
        self.lifted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_island_is_back_as_the_lock_screen_goes_and_never_over_it() {
        let now = Instant::now();
        let mut w = LockWatch::new(now);
        assert!(w.due(now) && !w.due(now));
        assert!(w.due(now + LOOK));
        // Not up yet, or one that can't be seen: waited out.
        w.look(false, None);
        assert!(!w.lifted());
        // A menu over the bar isn't one.
        w.look(false, Some(false));
        w.look(false, None);
        assert!(!w.lifted());
        w.look(false, Some(true));
        assert!(!w.lifted());
        w.look(false, None);
        assert!(w.lifted());
        // Locked again before the app heard of either.
        w.look(false, Some(true));
        assert!(!w.lifted());
        // GNOME's own.
        let mut w = LockWatch::new(now);
        w.look(true, None);
        assert!(!w.lifted());
        w.look(false, None);
        assert!(w.lifted());
    }
}
