//! Popups that only tell something, in the questions' shape: how folders are
//! kept safe, the ways to stop encrypting, resting your eyes, Discord.

use super::{App, Msg};
use super::{Choice, End, Light, Line, Part, Question, Sign};
use sauron::vault;

impl App {
    /// "How it works", from Settings › Encryption.
    pub(super) fn ask_how_kept(&self) -> Question {
        let mut q = Question::new(
            "about:kept",
            Sign::Lock,
            "How your folders are kept safe",
            "Locked files are scrambled. Nobody can read them without you, even from a copy of your home folder.",
        )
        .lit(Light::Green)
        .more(&[
            "When a folder is open, your files are back in their usual place, and your programs can read them.",
            "Your password opens everything. Sauron remembers it for 3 minutes after you unlock, then forgets it.",
            "Phone unlock keeps a copy of it here that only your phone can open. Face unlock keeps one that anyone at your open session could read.",
            "If you forget your password and use neither, your files can’t be recovered.",
        ])
        .yes("Done", Msg::Close);
        if let Some(version) = self.helper_version {
            q = q.more(&[&format!("Uses gocryptfs {version}.")]);
        }
        q
    }

    /// Whether anything encrypted can be turned back into normal files.
    pub(in crate::app::view) fn can_remove(&self) -> bool {
        let managed = |d| vault::managed(&self.p, d);
        self.helper_ready && !self.busy && self.c.encrypt_dirs.iter().any(|d| managed(d))
    }

    /// Whether there is anything to erase, even what can't be opened.
    pub(in crate::app::view) fn can_erase(&self) -> bool {
        !self.busy
            && (self.count != Ok(0)
                || self
                    .c
                    .encrypt_dirs
                    .iter()
                    .any(|d| vault::managed(&self.p, d))
                || !self.orphans(&self.c.encrypt_dirs).is_empty())
    }

    /// The three ways to stop, each its own question.
    pub(super) fn ask_stop(&self) -> Question {
        let open = |on: bool, msg: Msg| End::Go(on.then_some(msg));
        let too = self.by_unlock(
            "Phone and face unlock turn off too.",
            "Phone unlock turns off too.",
            "Face unlock turns off too.",
        );
        let mut forgot = Line::new(
            Sign::Trash,
            "I forgot my password",
            "Deletes the encrypted files for good.",
            open(self.can_erase(), Msg::ErasePrompt),
        );
        forgot.red = true;
        Question::new(
            "about:stop",
            Sign::Open,
            "Stop encrypting?",
            "Your files go back to normal, where anyone who can open your home folder can read them.",
        )
        .part(Part::Lines(vec![
            Line::new(
                Sign::Folder,
                "Some of them",
                "You choose which. The others stay encrypted.",
                open(self.can_remove(), Msg::RemoveSelectPrompt),
            ),
            Line::new(
                Sign::Open,
                "All of them",
                too.unwrap_or_else(|| "Nothing is lost.".into()),
                open(self.can_remove(), Msg::RemoveAllPrompt),
            ),
            forgot,
        ]))
        .no("Cancel", Msg::Close)
    }

    /// "How it works", from the Eyes page.
    pub(super) fn ask_eyes(&self) -> Question {
        Question::new(
            "about:eyes",
            Sign::Eye,
            "Rest your eyes",
            format!(
                "Every {} minutes, look at something far away for 20 seconds.",
                self.c.eye_comfort.interval_mins
            ),
        )
        // Only where the pill can be slid.
        .more(if self.pill_slides() {
            &["You can dim from the top bar, too: point at the time, then slide."]
        } else {
            &[]
        })
        .more(&[
            "Far away is about 6 metres, or out of the window. Blink slowly a few times.",
            "Locking your screen for 20 seconds or more starts the timer over.",
            "Dimming never makes the screen fully dark, so you can always read.",
        ])
        .yes("Done", Msg::Close)
    }

    pub(super) fn ask_discord(&self) -> Question {
        let copied = self
            .discord_copied_at
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
        let mut q = Question::new(
            "about:discord",
            Sign::Chat,
            "Join us on Discord",
            "Report a bug, suggest an idea, or help build Sauron.",
        )
        .lit(Light::Violet)
        .no("Close", Msg::Close)
        .yes("Open Discord", Msg::OpenUrl(crate::app::DISCORD_INVITE));
        let (now, other) = if copied {
            ("Copied", "Copy link")
        } else {
            ("Copy link", "Copied")
        };
        q.mid = Choice::new(now, Msg::CopyDiscordLink);
        q.mid_else = Some(other);
        q
    }
}
