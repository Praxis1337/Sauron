//! The message at the bottom of the page: what was just done, or what went
//! wrong. Handlers only set `App::notice`; this follows it.

use super::App;
use std::time::{Duration, Instant};

/// A setting was saved: the control itself shows that, so nothing is said.
pub(super) const SAVED: &str = "Settings saved";

/// How long a message comes and goes.
const COMES: f32 = 0.35;
const GOES: f32 = 0.45;

pub(super) struct Said {
    pub text: String,
    /// Something went wrong, or can't be done: red, and it stays longer.
    pub bad: bool,
    pub at: Instant,
    /// Something covers the page: it shows once that's gone.
    pub waiting: bool,
}

impl Said {
    fn new(text: &str, at: Instant) -> Self {
        Self {
            text: text.to_owned(),
            bad: is_trouble(text),
            at,
            waiting: false,
        }
    }

    /// How long it stays: long enough to read.
    fn stays(&self) -> Duration {
        let base = if self.bad { 8. } else { 3.4 };
        let long = self.text.chars().count().saturating_sub(50) as f32;
        Duration::from_secs_f32((base + long * 0.05).min(20.))
    }

    fn over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) >= self.stays()
    }

    /// How much of it shows now.
    pub fn level(&self, calm: bool) -> f32 {
        if self.waiting {
            return 0.;
        }
        let age = self.at.elapsed().as_secs_f32();
        let left = self.stays().as_secs_f32() - age;
        if calm {
            return if left > 0. { 1. } else { 0. };
        }
        let x = (age / COMES).min(left / GOES).clamp(0., 1.);
        x * x * (3. - 2. * x)
    }

    /// It is coming, or about to go. (The app looks at the time once a
    /// second, so its frames begin a second before it goes.)
    pub fn moving(&self) -> bool {
        let age = self.at.elapsed().as_secs_f32();
        let left = self.stays().as_secs_f32() - age;
        !self.waiting && (age < COMES || (left > 0. && left < GOES + 1.1))
    }
}

/// Whether a message is about something that went wrong. Messages come from
/// everywhere as plain sentences, so it's told from their words.
fn is_trouble(text: &str) -> bool {
    const SIGNS: &[&str] = &[
        "can't",
        "can’t",
        "couldn't",
        "couldn’t",
        "could not",
        "cannot",
        "wasn't",
        "won't",
        "didn't",
        "isn't there",
        "not saved",
        "failed",
        "unavailable",
        "must be",
        "already exists",
        "no longer",
        "wait for",
        "wrong password",
        "error",
        "refused",
        "denied",
        "log in there",
        "enter a ",
        "released builds only",
        "was not",
        "missing",
        "not found",
        "deleted elsewhere",
        "outdated",
        "still open",
        "in use",
        "isn't installed",
        "in your browser.",
        "in your file manager",
        "operation is running",
        "unexpectedly",
        "interrupted",
        "too old",
        "stays locked",
        "refusing",
        "expected directory",
        "expected regular file",
    ];
    let lower = text.to_lowercase();
    SIGNS.iter().any(|sign| lower.contains(sign))
}

impl App {
    /// After every message: something new to say shows at the bottom of the
    /// page. What covers the page makes it wait.
    pub(super) fn follow_said(&mut self, now: Instant) {
        if self.update_depth > 0 {
            return;
        }
        if self.said_last != self.notice {
            self.said_last.clone_from(&self.notice);
            if self.notice == SAVED {
                // What went wrong was put right.
                self.said.take_if(|said| said.bad);
            } else if !self.notice.is_empty() {
                self.said = Some(Said::new(&self.notice, now));
            }
        }
        let covered = self.hidden || self.modal.is_some() || self.welcome.is_some();
        let Some(said) = &mut self.said else {
            return;
        };
        // Good news nobody could see isn't told later, when it may no longer
        // be true.
        let over = if covered {
            said.waiting = true;
            self.hidden && !said.bad
        } else if std::mem::take(&mut said.waiting) {
            said.at = now;
            false
        } else {
            said.over(now)
        };
        if over {
            // The same words again are said again.
            if self.notice == said.text {
                self.notice.clear();
                self.said_last.clear();
            }
            self.said = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouble_is_told_from_good_news() {
        for bad in [
            "Couldn't lock Documents",
            "The port must be a whole number from 1 to 65535.",
            "Port 80 already exists.",
            "Wrong password.",
            "Not saved: no room (settings.ini)",
            "Wait for the active encrypted Share transfer to finish (or cancel it) before locking your Vault.",
            "The original backup is no longer at the recorded path.",
            "Your settings can't be read (settings.ini).",
            "Firefox isn't installed.",
            "Open https://github.com in your browser.",
            "Open /home/me/Docs in your file manager.",
            "Another vault operation is running.",
            "Unlocking was interrupted.",
            "gocryptfs stopped unexpectedly.",
            "This gocryptfs is too old for Sauron.",
            "Docs stays locked until this is put right.",
            "Refusing symlink at /home/me/settings.ini",
        ] {
            assert!(is_trouble(bad), "{bad}");
        }
        for good in [
            "Folder password changed.",
            "Documents is open.",
            "Everything is locked.",
            "Next eye break postponed to 30 min.",
            "Folder password changed. Phone unlock was turned off: set it up again in Settings.",
            "Deleted 2 items",
            "Unlock to open Firefox.",
            "All protected items are already locked.",
            "Start at login is on. This desktop has no GNOME favourites to pin to.",
        ] {
            assert!(!is_trouble(good), "{good}");
        }
    }

    #[test]
    fn a_message_comes_stays_and_goes() {
        let ago = |s: f32| Said {
            at: Instant::now() - Duration::from_secs_f32(s),
            ..Said::new("Folder password changed.", Instant::now())
        };
        assert!(ago(0.).level(false) < 0.1 && ago(0.).moving());
        assert_eq!(ago(1.5).level(false), 1.);
        assert!(!ago(1.5).moving(), "at rest, it asks for no frames");
        assert!(ago(3.2).level(false) < 1. && ago(3.2).moving());
        assert_eq!(ago(9.).level(false), 0.);
        assert!(!ago(9.).moving() && ago(9.).over(Instant::now()));
        assert_eq!(ago(0.).level(true), 1., "Reduce motion: there at once");
        let bad = Said::new("Couldn't lock Documents", Instant::now());
        assert!(bad.stays() > ago(0.).stays());
    }
}
