//! How the Today card's calendar moves from one look to the next: the month
//! and the day picked melt into the new ones, the ring round the day glides
//! to it, Attendo's page comes in through the blur, and the card's height
//! follows. Pure state and timing; the drawing is in `paint::calendar`.
use super::{
    bloom::{Melt, Melting, SETTLES},
    island::{ease, spring},
    paint::{cal_height, picked_at, Calendar},
};
use chrono::NaiveDate;
use std::time::Instant;

/// How long the ring round the day picked takes to glide to another, and to
/// come or go.
const GLIDES: f32 = 0.42;
const APPEARS: f32 = 0.25;
/// How long the card takes to its new height, and a bar to its new length.
const RESIZES: f32 = 0.35;
const FILLS: f32 = 0.5;
/// How long the period's ring takes to fill as its page opens.
const SWEEPS: f32 = 0.8;

/// The ring round the day picked: where it is in the grid, and how much of
/// it is there.
type Ring = (f32, f32, f32);

/// Where the day's bar sets off from: how far it had gone from one day's
/// length to another's when a new one was picked.
type Past = (NaiveDate, NaiveDate, f32);

pub struct Turning {
    motion: bool,
    month: Melt<NaiveDate>,
    pick: Melt<NaiveDate>,
    page: Melt<bool>,
    ring: (Ring, Ring, Instant),
    height: (f32, f32, Instant),
    /// The day picked before, and since when it isn't.
    was: (Past, Instant),
    /// When Attendo's page last opened.
    opened: Instant,
}

impl Turning {
    /// At rest on `cal`.
    pub fn new(cal: Calendar, today: NaiveDate, now: Instant) -> Self {
        let past = now.checked_sub(SETTLES).unwrap_or(now);
        let ring = ring_of(cal, today).unwrap_or_default();
        let h = cal_height(cal);
        Self {
            motion: false,
            month: Melt::done(now),
            pick: Melt::done(now),
            page: Melt::done(now),
            ring: (ring, ring, past),
            height: (h, h, past),
            was: ((cal.pick, cal.pick, 1.), past),
            opened: past,
        }
    }

    /// The calendar went from `old` to `new`.
    pub fn turn(
        &mut self,
        old: Calendar,
        new: Calendar,
        today: NaiveDate,
        now: Instant,
        motion: bool,
    ) {
        if !motion {
            *self = Self::new(new, today, now);
            return;
        }
        self.motion = true;
        let way = |forward: bool| if forward { 1. } else { -1. };
        if new.month != old.month {
            self.month
                .start(old.month, way(new.month > old.month), 0.03, now);
            self.height = (self.height(now), cal_height(new), now);
        }
        if new.pick != old.pick {
            self.pick
                .start(old.pick, way(new.pick > old.pick), 0.04, now);
            let ((_, was, _), far) = self.filled(now);
            let from = if far < 1. {
                (was, old.pick, far)
            } else {
                (old.pick, old.pick, 1.)
            };
            self.was = (from, now);
        }
        if new.page != old.page {
            self.page.start(old.page, 0., 0., now);
            // It fills once, as the page opens.
            if new.page {
                self.opened = now;
            }
        }
        if new.month != old.month || new.pick != old.pick {
            let here = self.ring(now);
            let from_nothing = |to: Ring| (to.0, to.1, 0.);
            self.ring = match ring_of(new, today) {
                // Another month's days are elsewhere: it comes in there.
                Some(to) if new.month != old.month || here.2 < 0.05 => (from_nothing(to), to, now),
                Some(to) => (here, to, now),
                None => (here, from_nothing(here), now),
            };
        }
    }

    fn ring(&self, now: Instant) -> Ring {
        let (from, to, at) = self.ring;
        let t = secs(now, at);
        let far = spring(t / GLIDES);
        (
            from.0 + (to.0 - from.0) * far,
            from.1 + (to.1 - from.1) * far,
            from.2 + (to.2 - from.2) * ease(t / APPEARS),
        )
    }

    fn filled(&self, now: Instant) -> (Past, f32) {
        (self.was.0, ease(secs(now, self.was.1) / FILLS))
    }

    fn height(&self, now: Instant) -> f32 {
        let (from, to, at) = self.height;
        from + (to - from) * ease(secs(now, at) / RESIZES)
    }

    /// Whether any of it moves, and is to be drawn again at once.
    pub fn moving(&self, now: Instant) -> bool {
        let still = |at: Instant| now.saturating_duration_since(at) < SETTLES;
        self.motion
            && (still(self.ring.2)
                || still(self.height.2)
                || still(self.was.1)
                || still(self.opened)
                || !self.page.melting(now).is_whole())
    }

    /// How `cal`, the calendar it last turned to, looks now.
    pub fn now(&self, cal: Calendar, now: Instant) -> CalNow {
        CalNow {
            cal,
            month: self.month.melting(now),
            pick: self.pick.melting(now),
            page: self.page.melting(now),
            ring: self.ring(now),
            height: self.height(now),
            filled: self.filled(now),
            swept: ease(secs(now, self.opened) / SWEEPS),
        }
    }
}

/// How the calendar looks at one moment.
pub struct CalNow {
    pub cal: Calendar,
    pub month: Melting<NaiveDate>,
    pub pick: Melting<NaiveDate>,
    pub page: Melting<bool>,
    /// The ring round the day picked: its cell's top left from the
    /// column's, and how much of it is there.
    pub ring: Ring,
    /// The calendar's column's height.
    pub height: f32,
    /// Where the day's bar set off from, and how far it has gone to the
    /// new one's.
    pub filled: (Past, f32),
    /// How far the period's ring has filled since its page opened.
    pub swept: f32,
}

impl CalNow {
    /// `cal` at rest.
    pub fn still(cal: Calendar, today: NaiveDate) -> Self {
        let now = Instant::now();
        let mut still = Turning::new(cal, today, now).now(cal, now);
        (still.filled.1, still.swept) = (1., 1.);
        still
    }
}

/// Where the ring goes on `cal`: round the day picked, when it's in the
/// month shown (today has its own circle).
fn ring_of(cal: Calendar, today: NaiveDate) -> Option<Ring> {
    let (x, y) = picked_at(cal).filter(|_| cal.pick != today)?;
    Some((x, y, 1.))
}

fn secs(now: Instant, at: Instant) -> f32 {
    now.saturating_duration_since(at).as_secs_f32()
}

#[cfg(test)]
mod tests {
    use super::super::paint::CalHit;
    use super::*;
    use std::time::Duration;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    #[test]
    fn the_calendar_melts_glides_and_settles() {
        let (t0, today) = (Instant::now(), d(12, 27));
        let at = |ms| t0 + Duration::from_millis(ms);
        let cal = Calendar::today(today);
        let mut turning = Turning::new(cal, today, t0);
        assert!(!turning.moving(t0));
        assert_eq!(turning.now(cal, t0).ring.2, 0., "today has its circle");

        // A day picked: its ring comes in on it.
        let one = cal.click(CalHit::Day(d(12, 23)), today);
        turning.turn(cal, one, today, t0, true);
        assert!(turning.moving(at(100)));
        let (x, y) = picked_at(one).unwrap();
        let mid = turning.now(one, at(100));
        assert_eq!((mid.ring.0, mid.ring.1), (x, y), "it doesn't fly in");
        assert!(mid.ring.2 > 0. && mid.pick.old.is_some());
        assert_eq!(turning.now(one, at(900)).ring, (x, y, 1.));
        assert!(!turning.moving(at(900)));

        // Another: it glides there.
        let two = cal.click(CalHit::Day(d(12, 24)), today);
        turning.turn(one, two, today, at(1000), true);
        let mid = turning.now(two, at(1080)).ring;
        let to = picked_at(two).unwrap();
        assert!(mid.0 > x && mid.0 < to.0 && mid.2 == 1.);

        // Another month: the height follows, and the ring goes with the
        // month it was in.
        let back = two.turn(-1, today);
        turning.turn(two, back, today, at(2000), true);
        let mid = turning.now(back, at(2100));
        assert!(mid.month.old.is_some() && mid.pick.old.is_none());
        let (h0, h1) = (cal_height(two), cal_height(back));
        assert!(h1 > h0 && mid.height > h0 && mid.height < h1);
        let settled = turning.now(back, at(3000));
        assert_eq!((settled.height, settled.ring.2), (h1, 0.));
        assert!(settled.month.is_whole());
    }

    #[test]
    fn attendo_s_page_fills_its_ring_once_and_a_bar_never_jumps() {
        let (t0, today) = (Instant::now(), d(12, 27));
        let at = |ms| t0 + Duration::from_millis(ms);
        let cal = Calendar::today(today);
        let mut turning = Turning::new(cal, today, t0);
        let mut page = cal;
        page.page = true;
        turning.turn(cal, page, today, t0, true);
        assert!(turning.now(page, at(50)).swept < 0.5);
        assert_eq!(turning.now(page, at(900)).swept, 1.);
        // On the way back it stays full as it melts away.
        turning.turn(page, cal, today, at(2000), true);
        let mid = turning.now(cal, at(2050));
        assert!(mid.swept == 1. && !mid.page.is_whole());
        assert!(turning.moving(at(2050)));
        assert!(!turning.moving(at(3000)) && turning.now(cal, at(3000)).page.is_whole());

        // Picked while the bar is on its way: it goes on from there.
        let pick = |day| cal.click(CalHit::Day(d(12, day)), today);
        turning.turn(cal, pick(20), today, at(4000), true);
        let (_, far) = turning.now(pick(20), at(4100)).filled;
        turning.turn(pick(20), pick(21), today, at(4100), true);
        let look = turning.now(pick(21), at(4100));
        assert_eq!(look.filled, ((today, d(12, 20), far), 0.));
        turning.turn(pick(21), pick(22), today, at(5000), true);
        assert_eq!(turning.now(pick(22), at(5000)).filled.0 .2, 1.);
    }

    #[test]
    fn without_motion_it_jumps() {
        let (now, today) = (Instant::now(), d(12, 27));
        let cal = Calendar::today(today);
        let mut turning = Turning::new(cal, today, now);
        let next = cal
            .turn(-1, today)
            .click(CalHit::Day(d(11, 4)), today)
            .click(CalHit::Period, today);
        turning.turn(cal, next, today, now, false);
        let look = turning.now(next, now);
        assert!(look.month.is_whole() && look.pick.is_whole() && look.page.is_whole());
        assert_eq!((look.height, look.ring.2), (cal_height(next), 1.));
        assert_eq!((look.filled.1, look.swept), (1., 1.));
        assert!(!turning.moving(now));
    }
}
