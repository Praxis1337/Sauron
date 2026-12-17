//! The near-miss memory: a failed check that was probably the owner, kept
//! in memory for a short while so the folder password can teach the look.
use super::lock;
use crate::face::{preview::Preview, Engine};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// A failed face check that was probably the owner looking different.
/// The fingerprint is wiped from memory when the miss is dropped.
#[derive(Clone, Debug)]
pub struct Miss {
    pub at: Instant,
    /// [`since_boot`] when it happened, to notice a suspend since.
    pub booted: Duration,
    pub engine: Engine,
    pub score: f32,
    pub fingerprint: Zeroizing<Vec<f32>>,
    /// The camera's picture of that look, for "Was this you?". Only ever
    /// in memory, and wiped when dropped.
    pub picture: Option<Preview>,
}

/// More suspended time than this between a miss and now means the computer
/// slept: the miss is dropped, whoever comes back may be someone else.
const SLEEP_SLACK: Duration = Duration::from_secs(5);

impl Miss {
    /// A near miss happening now.
    pub fn new(engine: Engine, score: f32, fingerprint: Zeroizing<Vec<f32>>) -> Self {
        Self {
            at: Instant::now(),
            booted: since_boot(),
            engine,
            score,
            fingerprint,
            picture: None,
        }
    }

    /// The same miss, with the picture the camera took of it.
    pub fn with_picture(self, picture: Option<Preview>) -> Self {
        Self { picture, ..self }
    }

    /// Happened within `within`, with no suspend since. [`Instant`] stops
    /// while the computer sleeps; the boot clock doesn't, so a gap between
    /// the two is time spent suspended.
    pub fn fresh(&self, within: Duration) -> bool {
        let awake = self.at.elapsed();
        let total = since_boot().saturating_sub(self.booted);
        self.booted != Duration::MAX
            && awake <= within
            && total <= within
            && total.saturating_sub(awake) <= SLEEP_SLACK
    }
}

/// Time since boot, counting time suspended (`CLOCK_BOOTTIME`).
pub fn since_boot() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec for the call to fill.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) } != 0 {
        return Duration::MAX;
    }
    Duration::new(
        t.tv_sec.max(0) as u64,
        t.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// The last failed check's near miss, kept in memory only.
static MISS: Mutex<Option<Miss>> = Mutex::new(None);

/// Take the last near miss if it happened within `within` and the computer
/// hasn't slept since. A stale one is dropped either way.
pub fn take_miss(within: Duration) -> Option<Miss> {
    lock(&MISS).take().filter(|m| m.fresh(within))
}

/// Drop the near miss once it is older than `within` or the computer slept;
/// checked on the app's regular tick, so it never lingers unused.
pub fn expire_miss(within: Duration) {
    let mut miss = lock(&MISS);
    if miss.as_ref().is_some_and(|m| !m.fresh(within)) {
        *miss = None;
    }
}

/// Whether a near miss is remembered.
pub fn has_miss() -> bool {
    lock(&MISS).is_some()
}

/// Forget any near miss (wiping it): the screen locked, the unlock was
/// cancelled, Sauron is quitting, or a check that isn't an unlock (the
/// detailed log's) must never teach face unlock a look.
pub fn forget_miss() {
    *lock(&MISS) = None;
}

/// Remember a near miss (for tests of what happens next).
pub fn remember_miss(miss: Miss) {
    *lock(&MISS) = Some(miss);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_near_miss_goes_stale_with_time_or_a_suspend() {
        let miss = |ago: Duration, slept: Duration| Miss {
            at: Instant::now() - ago,
            // Clamped: a runner just started may have been up for less.
            booted: since_boot().saturating_sub(ago + slept),
            engine: Engine::ArcFace,
            score: 0.35,
            fingerprint: Zeroizing::new(vec![1.; 512]),
            picture: None,
        };
        let within = Duration::from_secs(120);
        assert!(miss(Duration::ZERO, Duration::ZERO).fresh(within));
        assert!(miss(Duration::from_secs(60), Duration::ZERO).fresh(within));
        assert!(!miss(Duration::from_secs(300), Duration::ZERO).fresh(within));
        // The monotonic clock says seconds ago, the boot clock a minute:
        // the computer slept in between.
        assert!(!miss(Duration::from_secs(1), Duration::from_secs(60)).fresh(within));
    }
}
