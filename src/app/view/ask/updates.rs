//! Updates: looking for one, offering it, installing it, and the question
//! before moving to Dev.

use super::{App, Msg};
use super::{Light, Part, Question, Sign};
use sauron::updates::{installed, Channel, INSTALLING, RESTARTING};

const SIGNED: &str = "Sauron only installs updates signed by the people who make it.";

impl App {
    /// The last try to install the release on offer went wrong.
    fn install_failed(&self) -> bool {
        let said = &self.update_status;
        !self.update_checking
            && !said.is_empty()
            && !said.starts_with("Version ")
            && said != "Up to date"
    }

    pub(super) fn ask_update(&self) -> Question {
        let Some(release) = &self.update_release else {
            return self.ask_look();
        };
        if self.update_busy {
            return self.ask_installing();
        }
        let free = !self.busy && !self.installing_helper && !self.update_checking;
        let mut q = if self.install_failed() {
            let mut q = Question::new(
                "update:failed",
                Sign::Stop,
                "The update didn’t install",
                "Nothing changed, so you can try again.",
            )
            .lit(Light::Amber)
            .more(&[&self.update_status.replace('\'', "’")])
            .yes("Try again", Msg::DownloadUpdate);
            q.more_name = "Details";
            q
        } else {
            let mut q = Question::new(
                "update:ready",
                Sign::Down,
                format!("Sauron {} is ready", release.version),
                "It takes a moment, and your files stay as they are.",
            )
            .yes("Update", Msg::DownloadUpdate);
            q.notes = release
                .notes
                .iter()
                .map(|note| match note.split_once(": ") {
                    Some((name, rest)) if name.len() <= 40 => (name.to_owned(), rest.to_owned()),
                    _ => (String::new(), note.clone()),
                })
                .collect();
            q.more_name = "What’s new";
            q
        }
        .no("Later", Msg::UpdateLater);
        if self.busy {
            if let Some(later) = &mut q.no {
                later.msg = None;
            }
        }
        if !free {
            q.not_yet();
        }
        q
    }

    /// No release in hand: looking for one, or what that found.
    fn ask_look(&self) -> Question {
        let version = installed();
        let channel = match self.c.update_channel {
            Channel::Stable => "Beta",
            Channel::Dev => "Dev",
        };
        let often = format!("You’re on {channel}. Sauron looks for updates by itself too.");
        if self.update_checking {
            let mut q = Question::new(
                "update:look",
                Sign::Again,
                "Looking for updates",
                "This takes a moment.",
            )
            .no("Close", Msg::Close);
            q.working = true;
            q
        } else if self.update_status == "Up to date" {
            Question::new(
                "update:latest",
                Sign::Tick,
                "You have the latest version",
                format!("This is Sauron {version}."),
            )
            .lit(Light::Green)
            .more(&[SIGNED, &often])
            .no("Look again", Msg::CheckUpdates)
            .yes("Done", Msg::Close)
        } else if self.update_status.is_empty() {
            Question::new(
                "update:idle",
                Sign::Down,
                "Look for updates?",
                format!("You have Sauron {version}."),
            )
            .more(&[SIGNED, &often])
            .no("Close", Msg::Close)
            .yes("Look now", Msg::CheckUpdates)
        } else {
            let mut q = Question::new(
                "update:unreached",
                Sign::Stop,
                "Couldn’t look for updates",
                "Your version still works. Try again in a moment.",
            )
            .lit(Light::Amber)
            .more(&[&self.update_status.replace('\'', "’"), SIGNED])
            .no("Close", Msg::Close)
            .yes("Try again", Msg::CheckUpdates);
            q.more_name = "Details";
            q
        }
    }

    /// The install as it goes: nothing to press.
    fn ask_installing(&self) -> Question {
        let stage = self.update_stage.load(std::sync::atomic::Ordering::Relaxed);
        let (sign, title) = match (stage, self.downloaded()) {
            (RESTARTING, _) => (Sign::Again, "Restarting Sauron…".into()),
            (INSTALLING, _) => (Sign::Down, "Installing…".into()),
            (_, Some(part)) => (
                Sign::Down,
                format!("Downloading {}%", (part * 100.).floor() as u8),
            ),
            (_, None) => (Sign::Down, "Downloading…".to_owned()),
        };
        let mut q = Question::new(
            "update:installing",
            sign,
            title,
            "Your folders stay as they are. Sauron comes back by itself.",
        );
        if !matches!(stage, INSTALLING | RESTARTING) {
            q = q.part(Part::Download);
        }
        q.working = true;
        q.counts = true;
        q
    }

    /// Before moving to the builds with the newest features.
    pub(super) fn ask_dev(&self) -> Question {
        Question::new(
            "update:dev",
            Sign::App,
            "Switch to Dev?",
            "You get new features first, but they’re less tested and can break.",
        )
        .lit(Light::Amber)
        .part(Part::Note(
            None,
            "On Dev, updates install by themselves, without asking.".into(),
        ))
        .more(&["You can come back any time. Beta updates then start again once Beta has caught up with your version."])
        .no("Stay on Beta", Msg::Close)
        .yes("Switch to Dev", Msg::Toggle(super::super::super::Switch::DevBuilds, true))
    }
}
