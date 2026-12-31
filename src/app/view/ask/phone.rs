//! Phone unlock: setting it up, and waiting for the phone wherever it
//! stands in for the folder password.

use super::{App, Light, Msg, Pairing, Part, Question, Ring, Sign, Typed};
use crate::app::{PhoneRun, PhoneStep};
use sauron::phone::Stage;
use std::time::Duration;

/// The setup's dots, and the height its code has.
const DOTS: u8 = 3;
const CODE: u16 = 216;
/// Connecting this long isn't usual: say what can slow it down.
const SLOW: Duration = Duration::from_secs(8);

impl App {
    pub(super) fn ask_phone_setup(&self, step: PhoneStep) -> Question {
        match step {
            PhoneStep::Done => {
                Question::setup(
                    "phone:done",
                    (DOTS, DOTS),
                    Sign::Tick,
                    "Your phone is ready",
                    "Next time, choose Use phone when Sauron asks for your password.",
                )
                .blooms()
                .more(&["On your phone, it’s a passkey called Sauron. If you ever turn phone unlock off, delete it there too."])
                .yes("Done", Msg::Close)
            }
            _ if !self.has_encrypted_folders() => {
                let mut q = Question::setup(
                    "phone:none",
                    (0, DOTS),
                    Sign::Lock,
                    "Set up encrypted folders first",
                    "Your phone opens encrypted folders, and there are none yet. Come back here once you have one.",
                )
                .no("Not now", Msg::Close)
                .yes("Protect a folder", Msg::BrowserGuide(None));
                q.dots = None;
                q
            }
            PhoneStep::Start => Question::about(
                "phone:start",
                DOTS,
                "Unlock with your phone",
                vec![
                    (
                        Sign::Phone,
                        "Your phone holds the key",
                        "Your folder password is sealed on this computer. Only your phone can open it.".into(),
                    ),
                    (
                        Sign::Finger,
                        "You approve each time",
                        "With your fingerprint, face or screen lock, on the phone itself.".into(),
                    ),
                    (
                        Sign::Key,
                        "Your password still works",
                        "Change it, or protect something new, and you pair your phone again.".into(),
                    ),
                ],
            )
            .more(&[
                "Works with recent Android phones, and iPhones with iOS 18 or later. This computer needs Bluetooth: it checks that your phone is really nearby.",
                "The password is sealed with AES-256-GCM. Your phone saves a passkey called Sauron, and what they say to each other is encrypted.",
                "Music on Bluetooth headphones connected to this computer can slow the connection down.",
            ])
            .no("Cancel", Msg::Close)
            .yes("Continue", Msg::PhoneStepNext),
            // The phone answered: the password is being sealed.
            PhoneStep::Password if self.ask.pairing == Some(Pairing::Sealing) => {
                let mut q = wait(true, "Almost there", "Sealing your folder password for your phone.");
                q.working = true;
                q
            }
            PhoneStep::Password => {
                let mut q = Question::setup(
                    "phone:password",
                    (1, DOTS),
                    Sign::Key,
                    "Your folder password",
                    "Type it once. Sauron checks it, then your phone can open your folders for you.",
                )
                .part(Part::Field(Typed::Password))
                .no("Back", Msg::PhoneStepBack)
                .yes("Continue", Msg::Confirm);
                q.error = self.ask_error();
                if self.ask.pairing == Some(Pairing::Checking) {
                    q.at_work("Checking your password");
                } else if self.busy {
                    // Something else: a browser locking.
                    q.hold();
                }
                q
            }
        }
    }

    /// Waiting for the phone: one page that follows it, from the code to
    /// its owner's approval.
    pub(super) fn ask_phone(&self, run: &PhoneRun) -> Question {
        let setup = run.fill.is_none();
        let second = run.codes > 1;
        let q = match (&run.failed, run.stage) {
            (Some(why), _) => {
                let (title, detail, what) = trouble(why);
                let mut q = wait(setup, title, detail).lit(Light::Amber);
                q.sign = Sign::Stop;
                q.facts
                    .extend(what.map(|what| ("What happened".into(), what)));
                q.more_name = "Details";
                let mut q = q.yes("Try again", Msg::PhoneAgain);
                if self.busy {
                    q.not_yet();
                }
                q
            }
            (None, Stage::Qr) if run.qr.is_some() => {
                let detail = if second {
                    "Your phone saved the passkey. Scan this new code to finish."
                } else if setup || self.phone_may_answer() {
                    "Open its camera and point it here, then tap the passkey prompt. Keep its Bluetooth on."
                } else {
                    // It only fills the password in: nothing is deleted, or
                    // turned on, by an approval alone.
                    "Open its camera, point it here and approve. Then you still press the button here yourself."
                };
                let title = if second {
                    "Almost done"
                } else {
                    "Scan this with your phone"
                };
                let mut q = wait(setup, title, detail);
                q.ring = Ring::Code;
                q
            }
            (None, Stage::Approve) => {
                let mut q = wait(
                    setup,
                    "Approve on your phone",
                    "Use your fingerprint, face or screen lock.",
                );
                q.working = true;
                q
            }
            (None, Stage::Error) => {
                let mut q = wait(
                    setup,
                    "Couldn’t reach your phone",
                    "Keep Bluetooth on, on the phone, and stay near this computer.",
                )
                .lit(Light::Amber);
                q.sign = Sign::Stop;
                q
            }
            (None, stage) => {
                let (title, detail) = if stage != Stage::Connecting {
                    ("Getting a code ready", "This takes a moment.")
                } else if run.stage_at.elapsed() > SLOW {
                    (
                        "Connecting to your phone",
                        "Taking long? Pause music on Bluetooth headphones connected to this computer.",
                    )
                } else {
                    ("Connecting to your phone", "This takes a few seconds.")
                };
                let mut q = wait(setup, title, detail).soft(5);
                q.working = true;
                q
            }
        };
        q.no(if setup { "Back" } else { "Cancel" }, Msg::PhoneCancel)
    }
}

fn wait(setup: bool, title: impl Into<String>, detail: impl Into<String>) -> Question {
    let mut q = Question::setup("phone:wait", (2, DOTS), Sign::Phone, title, detail);
    q.room = CODE;
    if !setup {
        q.dots = None;
    }
    q
}

/// Why the phone didn't do it: what to call it, what to do about it, and
/// what exactly went wrong when that says more.
fn trouble(why: &str) -> (&'static str, String, Option<String>) {
    // "Couldn't … (what the system said). What to do.", but for a
    // parenthesis that is part of the sentence.
    let said = |s: &str| s.replace('\'', "’");
    let (start, what, rest) = match (why.split_once(" ("), why.rfind(").")) {
        (Some((start, _)), Some(end)) if !why.contains("(the PRF feature)") => (
            said(start),
            Some(why[start.len() + 2..end].to_owned()),
            said(why[end + 2..].trim()),
        ),
        _ => (said(why), None, String::new()),
    };
    let title = if start.starts_with("Couldn’t reach") {
        "Couldn’t reach your phone"
    } else if start.contains("didn’t answer") {
        return (
            "Your phone didn’t answer",
            "Unlock it, keep it near this computer, then try again.".into(),
            None,
        );
    } else if start.contains("no Bluetooth") {
        "Bluetooth isn’t working here"
    } else if start.contains("didn’t approve") {
        "Your phone didn’t approve"
    } else {
        "That didn’t work"
    };
    let detail = match rest {
        rest if rest.is_empty() => format!("{}.", start.trim_end_matches('.')),
        // The title says the start already.
        rest if title.starts_with(start.as_str()) => rest,
        rest => format!("{start}. {rest}"),
    };
    (title, detail, what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouble_with_the_phone_is_said_plainly() {
        let (title, detail, what) = trouble("Couldn't reach your phone (Timeout(3)). Keep Bluetooth on, on the phone, and stay near this computer.");
        assert_eq!(title, "Couldn’t reach your phone");
        assert_eq!(
            detail,
            "Keep Bluetooth on, on the phone, and stay near this computer."
        );
        assert_eq!(what.as_deref(), Some("Timeout(3)"));
        let (title, detail, what) = trouble("Your phone saved the passkey but can't give Sauron the secret it needs (the PRF feature). Phone unlock needs a recent Android or iOS 18 or later. Delete the Sauron passkey from your phone.");
        assert_eq!(title, "That didn’t work");
        assert!(what.is_none() && detail.ends_with("Delete the Sauron passkey from your phone."));
        // Two things to say after what went wrong.
        let (_, detail, what) = trouble("Your phone didn't approve (Ctap(Denied)). Use the phone you set up. Delete the new Sauron passkey from your phone, then try again.");
        assert!(detail.starts_with("Use the phone you set up. Delete"));
        assert_eq!(what.as_deref(), Some("Ctap(Denied)"));
        let (title, ..) = trouble("This computer has no Bluetooth that Sauron can use, which phone unlock needs to find your phone.");
        assert_eq!(title, "Bluetooth isn’t working here");
        assert_eq!(
            trouble("Your phone didn't answer in time. Try again.").0,
            "Your phone didn’t answer"
        );
    }
}
