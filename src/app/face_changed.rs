//! The saved face, checked while Sauron runs: when to look, and what to say
//! when something other than Sauron changed it (see `vault::face::change`).

use super::view::ask::Step;
use super::{notify_urgent, off_runtime_result, App, Modal, Msg};
use iced::Task;
use sauron::vault::{self, face::FaceCheckup};
use std::time::{Duration, Instant};

/// Writes come in twos and threes: looked at once they're over.
const SETTLES: Duration = Duration::from_secs(1);
/// The keyring was locked or busy: tried again this much later.
const LATER: Duration = Duration::from_secs(60);

impl App {
    /// Check the saved face `after` this long, or sooner if that's due: a
    /// file written over and over never puts the check off.
    pub(super) fn check_face_in(&mut self, after: Duration) {
        let at = Instant::now() + after;
        self.face_check_due = Some(self.face_check_due.map_or(at, |due| due.min(at)));
    }

    /// Sauron's keyring file was written.
    pub(super) fn face_touched(&mut self) {
        self.check_face_in(SETTLES);
    }

    /// On the tick: a check that is due starts, never beside a vault job.
    pub(super) fn tick_face_check(&mut self) -> Task<Msg> {
        let due = self.face_check_due.is_some_and(|at| Instant::now() >= at);
        if !due || self.face_checking || self.busy {
            return Task::none();
        }
        self.face_check_due = None;
        if cfg!(test) || !vault::face::worth_checking(&self.p) {
            return Task::none();
        }
        self.face_checking = true;
        let (paths, audit) = (self.p.clone(), self.audit.clone());
        Task::perform(
            off_runtime_result("saved face check", move || {
                Ok(vault::face::check_now(&paths, Some(&audit)))
            }),
            Msg::FaceChecked,
        )
    }

    pub(super) fn face_checked(&mut self, found: Result<FaceCheckup, String>) {
        self.face_checking = false;
        if matches!(found, Ok(FaceCheckup::Later) | Err(_)) {
            self.check_face_in(LATER);
        }
        self.refresh_face();
    }

    /// Whether the saved face was changed by something other than Sauron.
    /// Until it's enrolled again, there is no face to unlock with.
    pub(super) fn read_face_change(&mut self) {
        let before = std::mem::replace(&mut self.face_changed, vault::face::change(&self.p));
        let Some(change) = self.face_changed else {
            self.face_told = false;
            self.face_notified = false;
            self.face_pass_changed = false;
            return;
        };
        // The saved password is still there, or it isn't logged yet.
        if !(change.cleared && change.logged) {
            self.check_face_in(LATER);
        }
        self.face_enrolled = false;
        self.face_old = false;
        self.ask.face = None;
        if before.is_none() {
            self.entry(
                "Your saved face was changed, and not by Sauron. Face unlock is off.".into(),
            );
        }
    }

    /// Nothing says the saved face is still the person's: turning face
    /// unlock on takes enrolling again.
    pub(super) fn face_unsure(&self) -> bool {
        #[cfg(test)]
        return self.face_unsure_override;
        #[cfg(not(test))]
        !vault::face::trusted(&self.p)
    }

    /// The person answered the warning.
    pub(super) fn face_change_answered(&mut self) {
        vault::face::change_seen(&self.p);
        self.read_face_change();
    }

    /// What to do about it: the folder password first, then a new face.
    pub(super) fn open_face_steps(&mut self) {
        self.face_change_answered();
        self.open(Modal::FaceChanged);
        self.ask.step = Step::FaceSafe;
    }

    /// On the tick: say it once nothing else is asked, until it's answered.
    /// Told in the unlock popup already, only what to do is left, once the
    /// folders are open. A notification says it when nobody would see that.
    pub(super) fn tick_face_changed(&mut self) -> Task<Msg> {
        if self.face_changed.is_none_or(|change| change.seen) {
            return Task::none();
        }
        let free = self.modal.is_none()
            && self.welcome.as_ref().is_none_or(|w| w.news)
            && self.palette.is_none()
            && self.phone.is_none()
            && !self.busy
            && !self.update_blocks()
            && !self.hidden;
        if free && !self.face_told {
            self.open(Modal::FaceChanged);
        } else if free && self.something_open() {
            self.open_face_steps();
        }
        if self.focused && !self.hidden && matches!(self.modal, Some(Modal::FaceChanged)) {
            // Seen here: no need to say it outside too.
            self.face_notified = true;
        }
        if self.face_told || std::mem::replace(&mut self.face_notified, true) {
            return Task::none();
        }
        notify_urgent(vec![
            "Your saved face was changed, and not by Sauron. Face unlock is off. Open Sauron to see what to do.".into(),
        ])
    }
}
