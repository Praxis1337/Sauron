//! How often an open card's glass is read again, and whether a change
//! behind it shows through. Pure timing and geometry, so it can be tested.
use super::pointer::Rect;
use std::time::{Duration, Instant};

/// The glass is read at least this often while a card is open: a window
/// moving over it, or one minimised, sends no Damage. Reading it also
/// brings the card's own live parts up to date (the day's bars, a running
/// timer), as it always has.
pub(super) const GLASS_POLL: Duration = Duration::from_secs(1);
/// A change behind the card is followed at most this often: 5 times a
/// second. The glass is blurred about 15 px, and each read pulls the
/// windows' pictures back from the X server.
pub(super) const GLASS_FOLLOW: Duration = Duration::from_millis(200);
/// The same for the floating pill's glass, a small one that's always there.
const PILL_POLL: Duration = Duration::from_secs(2);
const PILL_FOLLOW: Duration = Duration::from_millis(500);
/// An eye break's countdown ring moves on this often: 10 times a second.
pub(super) const RING: Duration = Duration::from_millis(100);

/// Why the glass is read now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GlassRead {
    /// Something changed behind the card.
    Follow,
    /// The second's look, whatever happened behind.
    Poll,
}

/// When an open card's glass is next read.
pub(super) struct GlassPace {
    /// How often it's read at least, and how often a change is followed at
    /// most.
    poll: Duration,
    follow: Duration,
    /// Something behind the card changed since the last read.
    dirty: bool,
    /// A change was let be since the last read: it didn't show through the
    /// card as it was then. Damage says where a window changed as a box
    /// that only grows until the glass is read, so later changes inside
    /// that box send nothing: if the card then takes a new shape over it,
    /// the glass is read again to see them.
    missed: bool,
    next_poll: Instant,
    next_follow: Instant,
}

impl GlassPace {
    pub(super) fn new(now: Instant) -> Self {
        Self::every(GLASS_POLL, GLASS_FOLLOW, now)
    }

    /// The floating pill's: slower, as it's always on screen.
    pub(super) fn pill(now: Instant) -> Self {
        Self::every(PILL_POLL, PILL_FOLLOW, now)
    }

    fn every(poll: Duration, follow: Duration, now: Instant) -> Self {
        Self {
            poll,
            follow,
            dirty: false,
            missed: false,
            next_poll: now,
            next_follow: now,
        }
    }

    /// Something behind the card changed where it shows through.
    pub(super) fn damaged(&mut self) {
        self.dirty = true;
    }

    /// Something behind changed, out of the card's reach as it is now.
    pub(super) fn ignored(&mut self) {
        self.missed = true;
    }

    /// The card is going to a new shape or place: a change let be before
    /// may lie under it now, and the next ones there would send nothing.
    pub(super) fn reshaped(&mut self) {
        if self.missed {
            self.missed = false;
            self.dirty = true;
        }
    }

    /// Whether the glass is read now, and why. The poll wins when both
    /// are due: it also redraws the card's live parts.
    pub(super) fn due(&self, now: Instant) -> Option<GlassRead> {
        if now >= self.next_poll {
            Some(GlassRead::Poll)
        } else if self.dirty && now >= self.next_follow {
            Some(GlassRead::Follow)
        } else {
            None
        }
    }

    /// The glass was read now. A read that redrew the card counts as the
    /// second's look; one that found nothing new leaves the poll where it
    /// was, so the card's live parts still move on each second.
    pub(super) fn read(&mut self, now: Instant, why: GlassRead, redrawn: bool) {
        // Reading it clears every window's box: the next change anywhere
        // is told again.
        self.dirty = false;
        self.missed = false;
        self.next_follow = now + self.follow;
        if why == GlassRead::Poll || redrawn {
            self.next_poll = now + self.poll;
        }
    }

    /// When the loop should next wake for it.
    pub(super) fn next(&self) -> Instant {
        if self.dirty {
            self.next_poll.min(self.next_follow)
        } else {
            self.next_poll
        }
    }
}

/// Whether a change at `damage` (root coordinates) can show through the
/// glass: it lies in the frosted `region` (the grown window), within
/// `reach` of one of the `cards` drawn on it. The blur carries a change
/// that far into the card, so a change any farther leaves the card's
/// pixels exactly as they were.
pub(super) fn shows_through(damage: Rect, region: Rect, cards: &[Rect], reach: i32) -> bool {
    let Some(inside) = overlap(damage, region) else {
        return false;
    };
    cards
        .iter()
        .filter(|c| c.2 > 0 && c.3 > 0)
        .any(|&(x, y, w, h)| {
            let near = (x - reach, y - reach, w + 2 * reach, h + 2 * reach);
            overlap(inside, near).is_some()
        })
}

/// Where two rectangles overlap, if they do.
pub(super) fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let (left, top) = (a.0.max(b.0), a.1.max(b.1));
    let (right, bottom) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (right > left && bottom > top).then_some((left, top, right - left, bottom - top))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_near_the_card_shows_through() {
        // The grown window at (100, 50), 680 × 440, on a monitor at
        // (1920, 0); a card 400 wide and 184 tall at its top middle.
        let region = (2020, 50, 680, 440);
        let card = (2160, 50, 400, 184);
        let hit = |d| shows_through(d, region, &[card], 54);
        // Under the card, on its edge, and just inside the blur's reach.
        assert!(hit((2300, 100, 10, 10)));
        assert!(hit((2100, 200, 61, 1)), "touches the card's left edge");
        assert!(hit((2080, 280, 30, 10)), "within reach below the card");
        // Below the card's reach, beside the window, and over the card but
        // outside the grown window (the frost never sees it).
        assert!(!hit((2300, 300, 50, 50)));
        assert!(!hit((1900, 60, 100, 100)));
        assert!(!hit((2300, 0, 50, 50)), "above the window");
        // A whole window that covers it all does.
        assert!(hit((1920, 0, 1920, 1080)));
        // No card drawn yet: nothing shows through.
        assert!(!shows_through(
            (2300, 100, 10, 10),
            region,
            &[(0, 0, 0, 0)],
            54
        ));
        // Where it's springing to counts too.
        assert!(shows_through(
            (2300, 300, 10, 10),
            region,
            &[(2300, 50, 40, 20), card_goal()],
            0
        ));
    }

    fn card_goal() -> Rect {
        (2160, 50, 400, 384)
    }

    #[test]
    fn rectangles_overlap_only_when_they_share_pixels() {
        assert_eq!(overlap((0, 0, 10, 10), (5, 5, 10, 10)), Some((5, 5, 5, 5)));
        assert_eq!(overlap((0, 0, 10, 10), (10, 0, 5, 5)), None, "side by side");
        assert_eq!(overlap((0, 0, 10, 10), (0, 0, 0, 0)), None);
    }

    #[test]
    fn changes_behind_are_followed_at_most_five_times_a_second() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut p = GlassPace::new(t0);
        // Opened: read at once, then once a second.
        assert_eq!(p.due(t0), Some(GlassRead::Poll));
        p.read(t0, GlassRead::Poll, true);
        assert_eq!(p.due(ms(500)), None);
        assert_eq!(p.next(), ms(1000));
        // A video behind it: a change every frame, read every 200 ms.
        let mut reads = 0;
        for frame in 1..=60 {
            let now = ms(frame * 1000 / 60);
            p.damaged();
            if let Some(why) = p.due(now) {
                reads += 1;
                p.read(now, why, true);
            }
        }
        assert_eq!(reads, 5, "five reads in the second");
        assert!(p.next() > ms(1000), "redrawn reads put the poll off");
    }

    #[test]
    fn a_read_that_found_nothing_new_keeps_the_poll() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut p = GlassPace::new(t0);
        p.read(t0, GlassRead::Poll, true);
        p.damaged();
        assert_eq!(p.next(), ms(200));
        assert_eq!(p.due(ms(300)), Some(GlassRead::Follow));
        // The same glass as before: no redraw, the poll stays at 1 s.
        p.read(ms(300), GlassRead::Follow, false);
        assert_eq!(p.next(), ms(1000));
        assert_eq!(p.due(ms(1000)), Some(GlassRead::Poll));
        // Quiet behind it: nothing until the next second.
        p.read(ms(1000), GlassRead::Poll, false);
        assert_eq!(p.due(ms(1999)), None);
        assert_eq!(p.due(ms(2000)), Some(GlassRead::Poll));
    }

    #[test]
    fn a_change_let_be_is_read_once_the_card_changes_shape() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        // The grown window at (100, 50); the Focus card small at its top,
        // the Today card reaching much lower.
        let region = (100, 50, 680, 440);
        let focus = (290, 50, 300, 120);
        let today = (190, 50, 500, 380);
        // A video playing low in the window, far below the Focus card.
        let video = (300, 350, 200, 60);
        let mut p = GlassPace::new(t0);
        p.read(t0, GlassRead::Poll, true);
        assert!(!shows_through(video, region, &[focus], 54));
        p.ignored();
        assert_eq!(p.due(ms(300)), None, "let be while the card is small");
        // The Today tab: the card springs over the video. Its next frames
        // send nothing (the box already holds them), so the glass is read
        // as soon as the spring is over, not at the second's look.
        assert!(shows_through(video, region, &[today], 54));
        p.reshaped();
        assert_eq!(p.next(), ms(200));
        assert_eq!(p.due(ms(700)), Some(GlassRead::Follow));
        p.read(ms(700), GlassRead::Follow, true);
        // Once read, the boxes start again: nothing more to catch up on.
        p.reshaped();
        assert_eq!(p.due(ms(1000)), None);
    }

    #[test]
    fn a_new_shape_with_nothing_let_be_reads_nothing() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut p = GlassPace::new(t0);
        p.read(t0, GlassRead::Poll, true);
        p.reshaped();
        assert_eq!(p.due(ms(500)), None);
        // A change let be, then a read (the second's look) before the card
        // changes: the read cleared the box, so the new shape reads nothing.
        p.ignored();
        p.read(ms(1000), GlassRead::Poll, true);
        p.reshaped();
        assert_eq!(p.due(ms(1500)), None);
    }
}
