//! The 3-minute in-memory password grace window: arm, read, expire and
//! wipe the cached folder password.

use super::App;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

impl App {
    /// Time left in the 3-minute in-memory password grace window, if active.
    pub(in crate::app) fn pass_grace_remaining(&self) -> Option<Duration> {
        let (_, at) = self.pass_grace.as_ref()?;
        super::PASS_GRACE.checked_sub(at.elapsed())
    }

    /// Return a copy of the cached folder password if the 3-minute grace window
    /// is still active; otherwise zeroize and clear any expired entry.
    pub(super) fn cached_pass(&mut self) -> Option<Zeroizing<String>> {
        if let Some((pass, at)) = &self.pass_grace {
            if at.elapsed() < super::PASS_GRACE && !pass.is_empty() {
                return Some(Zeroizing::new((**pass).clone()));
            }
        }
        self.expire_pass_grace();
        None
    }

    /// Proactively wipe an expired cached password from RAM.
    pub(super) fn expire_pass_grace(&mut self) {
        if let Some((_, at)) = &self.pass_grace {
            if at.elapsed() >= super::PASS_GRACE {
                if let Some((mut pw, _)) = self.pass_grace.take() {
                    pw.zeroize();
                }
            }
        }
    }

    /// Arm (or refresh) the 3-minute in-memory password grace window.
    pub(super) fn arm_pass_grace(&mut self, pass: Zeroizing<String>) {
        if let Some((mut old, _)) = self.pass_grace.take() {
            old.zeroize();
        }
        if !pass.is_empty() {
            self.pass_grace = Some((pass, Instant::now()));
        }
    }

    /// Immediately zeroize and drop both active and pending cached passwords.
    pub(super) fn clear_pass_grace(&mut self) {
        if let Some((mut pw, _)) = self.pass_grace.take() {
            pw.zeroize();
        }
        self.clear_pending_grace();
    }

    pub(super) fn clear_pending_grace(&mut self) {
        if let Some(mut pw) = self.pending_grace_pass.take() {
            pw.zeroize();
        }
    }

    pub(super) fn commit_pending_grace(&mut self) {
        if let Some(pw) = self.pending_grace_pass.take() {
            self.arm_pass_grace(pw);
        }
    }
}
