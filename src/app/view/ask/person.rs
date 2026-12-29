//! Face and phone unlock, the login keyring behind them, and Attendo.

use super::{App, AskMsg, Msg};
use super::{End, Light, Line, Part, Question, Ring, Sign, Step, Typed};
use crate::app::{halo, FaceCheck};
use sauron::vault;
use std::path::Path;

const SAFE: &str = "Your folder password is saved here. Lock your screen when you leave.";

impl App {
    /// "Good to know" about a saved face that was changed.
    pub(super) fn about_the_change(&self) -> Vec<String> {
        let change = self.face_changed.unwrap_or_default();
        let (cleared, logged) = (change.cleared, change.logged);
        [
            Some("Another program or person may have replaced it, or it got damaged. Sauron can’t tell which."),
            Some(if cleared {
                "The password saved for face unlock was deleted."
            } else {
                "The password saved for face unlock couldn’t be deleted yet. Sauron keeps trying."
            }),
            logged.then_some("It’s in the activity log, with the time Sauron noticed."),
        ]
        .into_iter()
        .flatten()
        .map(str::to_owned)
        .collect()
    }

    /// Something other than Sauron changed the saved face: said as soon as
    /// it's noticed, then what to do about it.
    pub(super) fn ask_face_changed(&self) -> Question {
        if self.ask.step == Step::FaceSafe {
            return self.ask_face_steps();
        }
        let open = self.something_open();
        let mut q = Question::new(
            "changed",
            Sign::Face,
            "Your saved face was changed",
            if open {
                "Sauron didn’t change it, so face unlock is now off. Your folders are open: if this wasn’t you, lock them."
            } else if self.has_encrypted_folders() && self.phone_enrolled {
                "Sauron didn’t change it, so face unlock is now off. Your folders are locked, and only your password or your phone opens them."
            } else if self.has_encrypted_folders() {
                "Sauron didn’t change it, so face unlock is now off. Your folders are locked, and only your password opens them."
            } else {
                "Sauron didn’t change it, so face unlock is now off."
            },
        )
        .lit(Light::Amber)
        .no("Later", Msg::Close)
        .yes("What to do next", Msg::FaceMakeSafe);
        if open {
            // Beside a third button there's no room for more.
            q = q
                .mid("Lock everything", Msg::LockAll)
                .yes("Next", Msg::FaceMakeSafe);
        }
        q.more = self.about_the_change();
        q.error = self.ask_error();
        if self.busy {
            q.at_work("Locking your folders");
        }
        q
    }

    fn ask_face_steps(&self) -> Question {
        let changed = self.face_pass_changed;
        let password = self.has_encrypted_folders();
        let mut first = Line::step(
            1,
            "Change your folder password",
            "Whoever changed your face could have read it",
        );
        if changed {
            first = Line::new(Sign::Tick, first.title, "Done", End::Nothing);
        }
        let mut lines = Vec::from_iter(password.then_some(first));
        lines.push(Line::step(
            if password { 2 } else { 1 },
            "Enroll your face again",
            if self.camera_on {
                "This turns face unlock back on"
            } else {
                "Turn your camera on first"
            },
        ));
        let mut q = Question::new(
            "changed:safe",
            Sign::Key,
            "Make face unlock safe again",
            if changed || !password {
                "Your new face takes the place of the changed one."
            } else {
                "If you don’t know why your face changed, do both."
            },
        )
        .part(Part::Lines(lines))
        .no("Later", Msg::Close);
        if changed || !password {
            q = q.yes("Enroll again…", Msg::FaceAgain);
            if !self.camera_on {
                q.not_yet();
            }
        } else {
            q = q.yes("Change password…", Msg::ChangePassword).more(&[
                "Until you enroll again, your folder password opens your folders.",
                "If you know why it changed, enroll again in Settings, under Encryption.",
            ]);
            if self.phone_enrolled {
                q = q.more(&["Changing the password also turns phone unlock off. You pair your phone again after."]);
            }
        }
        q
    }

    /// Face unlock in Settings, after the saved face was changed.
    fn ask_face_was_changed(&self) -> Question {
        let mut q = Question::new(
            "face:changed",
            Sign::Face,
            "Face unlock is off",
            if self.camera_on {
                "Your saved face was changed, and not by Sauron. Enroll again to turn it back on."
            } else {
                "Your saved face was changed, and not by Sauron. Turn your camera on to enroll again."
            },
        )
        .lit(Light::Amber)
        .no("Done", Msg::Close)
        .yes("Enroll again…", Msg::FaceAgain);
        if self.has_encrypted_folders() && !self.face_pass_changed {
            q = q.part(Part::Note(
                Some(Sign::Key),
                "Don’t know why it changed? Change your folder password first.".into(),
            ));
        }
        q.link = super::Choice::new("Forget my face…", Msg::ForgetFacePrompt);
        if !self.camera_on {
            q.not_yet();
        }
        q
    }

    /// A face is saved and no password, and Sauron can't vouch for the face.
    fn ask_face_unsure(&self) -> Question {
        let mut q = Question::new(
            "face:unsure",
            Sign::Face,
            "Face unlock is off",
            if self.camera_on {
                "Your face was saved a while ago, and Sauron can’t be sure it’s still yours. Enroll again to turn it on."
            } else {
                "Turn your camera on, then enroll your face again to use it."
            },
        )
        .no("Done", Msg::Close)
        .yes("Enroll again…", Msg::FaceAgain);
        q.link = super::Choice::new("Forget my face…", Msg::ForgetFacePrompt);
        if !self.camera_on {
            q.not_yet();
        }
        q
    }

    /// Face unlock in Settings: on or off, and what can be done about it.
    pub(super) fn ask_face(&self) -> Question {
        if self.face_changed.is_some() {
            return self.ask_face_was_changed();
        }
        match self.halo {
            // The password was wrong (or then left empty), so the camera never looked: it's
            // asked for again, with the error under it.
            Some((halo::Kind::Failed, _, FaceCheck::Enable))
                if matches!(
                    self.ask_error().as_deref(),
                    Some(super::WRONG | super::EMPTY)
                ) => {}
            Some((kind, _, FaceCheck::Enable)) => return self.ask_face_check(kind),
            _ => (),
        }
        if self.ask.step == Step::FaceOff {
            return self.ask_face_off();
        }
        if !self.face_enrolled {
            return Question::new(
                "face:none",
                Sign::Face,
                "No face is saved",
                "Set up face unlock to open your folders by looking at the camera.",
            )
            .no("Done", Msg::Close)
            .yes("Set up", Msg::FaceSetup);
        }
        if !self.has_encrypted_folders() {
            return Question::new(
                "face:empty",
                Sign::Face,
                "Face unlock is off",
                "Your face is saved. Encrypt a folder first, then turn it on here.",
            )
            .no("Forget my face…", Msg::ForgetFacePrompt)
            .yes("Done", Msg::Close);
        }
        match &self.ask.face {
            Some(Ok(true)) => self.ask_face_on(),
            Some(Ok(false)) if self.face_unsure() => self.ask_face_unsure(),
            Some(Ok(false)) => self.ask_face_turn_on(),
            Some(Err(e)) if e == vault::face::KEYRING_LOCKED => Question::new(
                "face:ring",
                Sign::Key,
                "Face unlock can’t work now",
                "This computer’s password store is locked. Your folder password still opens your folders.",
            )
            .lit(Light::Amber)
            .no("Done", Msg::Close)
            .yes("Fix it…", Msg::ResetKeyringPrompt),
            Some(Err(e)) => {
                let mut q = Question::new(
                    "face:broken",
                    Sign::Face,
                    "Face unlock can’t work now",
                    "Sauron couldn’t read what’s saved for it. Your folder password still opens your folders.",
                )
                .lit(Light::Amber)
                .no("Done", Msg::Close)
                .yes("Reset face unlock…", Msg::ResetFacePrompt);
                q.error = Some(super::plain(e, &self.p.home_dir));
                q
            }
            None => {
                let mut q = Question::new(
                    "face:asking",
                    Sign::Face,
                    "Face unlock",
                    "One moment…",
                )
                .no("Done", Msg::Close);
                q.working = true;
                q
            }
        }
    }

    fn ask_face_on(&self) -> Question {
        let off = !self.camera_on;
        let go = |msg| End::Go(Some(msg));
        let menu = Part::Lines(vec![
            Line::new(
                Sign::Again,
                "Enroll again",
                if off {
                    "Turn your camera on first"
                } else {
                    "Save your face anew"
                },
                End::Go((!off).then_some(Msg::FaceAgain)),
            ),
            Line::new(
                Sign::Face,
                "Forget my face",
                "And the saved password",
                go(Msg::ForgetFacePrompt),
            ),
            Line::new(
                Sign::Cross,
                "Turn it off",
                "Your face stays saved",
                go(Msg::Ask(AskMsg::TurnFaceOff)),
            ),
        ]);
        let mut q = if off {
            Question::new(
                "face:cam",
                Sign::Face,
                "Your camera is off",
                "Turn it on with its key or its switch to use face unlock.",
            )
            .lit(Light::Amber)
        } else if self.face_old {
            Question::new(
                "face:old",
                Sign::Face,
                "Face unlock can be better",
                "Yours still works. Enroll again and Sauron recognises you from more angles.",
            )
            .lit(Light::Green)
        } else {
            Question::new(
                "face:on",
                Sign::Face,
                "Face unlock is on",
                "Your folder password is saved on this computer. Anyone at your open session can read it, so lock your screen when you leave.",
            )
            .lit(Light::Green)
        }
        .part(menu)
        .no("Done", Msg::Close);
        if off || self.face_old {
            q = q.part(Part::Note(None, SAFE.into()));
        }
        q.link = super::Choice::new("Not working?", Msg::ResetFacePrompt);
        q.error = self.ask_error();
        q
    }

    fn ask_face_turn_on(&self) -> Question {
        let mut q = Question::new(
            "face:off",
            Sign::Face,
            "Face unlock is off",
            if self.camera_on {
                "Your face is saved. Type your folder password once to turn it on."
            } else {
                "Your face is saved, but your camera is off. Turn it on with its key or its switch first."
            },
        )
        .part(Part::Field(Typed::Password))
        .no("Done", Msg::Close)
        .yes("Turn on", Msg::Confirm);
        q.after.push(Part::Note(
            None,
            "It’s then saved on this computer, where anyone at your open session can read it."
                .into(),
        ));
        q.link = super::Choice::new("Forget my face…", Msg::ForgetFacePrompt);
        q.error = self.ask_error();
        if !self.camera_on {
            q.not_yet();
        }
        if self.busy {
            q.at_work("One moment");
        }
        q
    }

    /// Turning it on takes one look at the camera.
    fn ask_face_check(&self, kind: halo::Kind) -> Question {
        let (title, line) = self.face_words(kind, FaceCheck::Enable);
        let curly = |s: &str| s.replace('\'', "’");
        if kind == halo::Kind::Failed {
            // Not a face check that failed, but the password before it.
            let detail = super::plain(&curly(&line), &self.p.home_dir);
            return Question::new("face:miss", Sign::Face, curly(title), detail)
                .lit(Light::Amber)
                .no("Done", Msg::Close)
                .yes("Try again", Msg::FaceSettings);
        }
        let mut q = Question::new("face:look", Sign::Face, curly(title), curly(&line));
        q.ring = Ring::Check;
        q.light = match kind {
            halo::Kind::Hidden => Light::Amber,
            halo::Kind::Matched => Light::Green,
            _ => Light::Warm,
        };
        q
    }

    fn ask_face_off(&self) -> Question {
        let mut q = Question::new(
            "face:stop",
            Sign::Face,
            "Turn face unlock off?",
            "Sauron forgets the saved password. To turn it on again after Sauron restarts, you enroll your face once more.",
        )
        .no("Back", Msg::Ask(AskMsg::Back))
        .yes("Turn off", Msg::FaceForget);
        q.parts.extend(self.password_part());
        q.error = self.ask_error();
        if self.busy {
            q.at_work("Turning it off");
        }
        q
    }

    pub(super) fn ask_forget_face(&self) -> Question {
        if self.face_again {
            let changed = self.face_changed.is_some();
            let mut q = Question::new(
                "forget:again",
                Sign::Again,
                "Enroll your face again",
                if changed {
                    "Sauron deletes the changed face first, then guides you through a new one."
                } else {
                    "Sauron forgets it first, then guides you through a new one. Until you finish, use your folder password."
                },
            )
            .no("Cancel", Msg::FaceSettings)
            .yes("Continue", Msg::Confirm);
            if !changed {
                q = q.gone_for_good().yes("Forget and continue", Msg::Confirm);
                q.warn = Some("Your old face can’t be brought back.".into());
            }
            q.parts.extend(self.password_part());
            self.offer_repair(&mut q);
            if self.busy {
                q.at_work(if changed {
                    "Deleting the changed face"
                } else {
                    "Forgetting the old face"
                });
            }
            return q;
        }
        let some = self.has_encrypted_folders();
        let mut q = Question::new(
            "forget",
            Sign::Face,
            "Forget your face?",
            if some {
                "You’ll use your folder password until you enroll again."
            } else {
                "To use face unlock, you’ll enroll again."
            },
        )
        .lit(Light::Rose)
        .gone_for_good()
        .no("Back", Msg::FaceSettings)
        .yes("Forget face", Msg::Confirm);
        q = if some {
            q.more(&[
                "Your face and the saved password are deleted from this computer. Your folders and phone unlock stay as they are.",
                "Sauron asks for your password so nobody at your open session can swap in their own face.",
            ])
        } else {
            q.more(&["Your face is deleted from this computer."])
        };
        q.parts.extend(self.password_part());
        self.offer_repair(&mut q);
        if self.busy {
            q.at_work("Forgetting your face");
        }
        q
    }

    /// Why the face couldn't be forgotten, and the way on when trying again
    /// won't help: a changed face has no other page that offers it.
    fn offer_repair(&self, q: &mut Question) {
        if self.error.contains("keyring can't be opened") {
            q.error = Some("Sauron can’t open your saved face. Reset face unlock instead.".into());
            q.help = super::Choice::new("Reset face unlock…", Msg::ResetFacePrompt);
        } else if self.error.contains(sauron::face::keyring::LOCKED) {
            q.error = Some("Your login keyring is locked, and your face is in there.".into());
            q.help = super::Choice::new("Fix it…", Msg::ResetKeyringPrompt);
        } else {
            q.error = self.ask_error();
        }
    }

    pub(super) fn ask_reset_face(&self) -> Question {
        let mut q = Question::new(
            "redo",
            Sign::Again,
            "Reset face unlock?",
            "Your saved face and password are deleted, then you enroll again. For when “Forget my face” doesn’t work.",
        )
        .lit(Light::Rose)
        .gone_for_good()
        .more(&[
            "Sauron deletes its own keyring without opening it, with your face and the saved password inside.",
            "This can be needed after your login keyring was reset.",
        ])
        .no("Back", Msg::FaceSettings)
        .yes("Reset", Msg::Confirm);
        q.parts.extend(self.password_part());
        q.after.push(Part::Note(
            Some(Sign::Lock),
            "Your folders and other apps’ passwords stay.".into(),
        ));
        q.error = self.ask_error();
        if self.busy {
            q.at_work("Resetting face unlock");
        }
        q
    }

    pub(super) fn ask_was_it_you(&self) -> Question {
        let picture = self.look_picture.is_some();
        let learn = "If it was you, Sauron learns this look and it can open your folders. If you’re not sure, choose No.";
        let mut q = Question::new(
            "you",
            Sign::Face,
            if picture {
                "Was this you?"
            } else {
                "Was that you at the camera?"
            },
            if picture {
                learn.to_string()
            } else {
                format!("Face unlock wasn’t sure just now. {learn}")
            },
        )
        .more(&[
            "Face unlock nearly recognised you, but not enough to be sure.",
            "The picture is never saved. Choose No and Sauron forgets what the camera saw.",
        ])
        .no("No", Msg::LearnLook(false))
        .yes("Yes, it was me", Msg::LearnLook(true));
        if picture {
            q.ring = Ring::Photo;
        }
        if self.busy {
            q.at_work("Learning this look");
        }
        q
    }

    pub(super) fn ask_keyring(&self) -> Question {
        match self.ask.step {
            Step::KeyringTyping => {
                let mut q = Question::new(
                    "ring:type",
                    Sign::Key,
                    "Type your old intra password",
                    if self.ask.from_face {
                        "In the window that just opened."
                    } else {
                        "In the window that just opened. Then look at the camera."
                    },
                )
                .no("Cancel", Msg::ResetKeyringBack);
                q.working = true;
                q
            }
            Step::KeyringReset => {
                let mut q = Question::new(
                    "ring:reset",
                    Sign::Again,
                    "Reset your login keyring?",
                    "Your saved face is deleted too. Then log out, log back in and set up face unlock again.",
                )
                .lit(Light::Rose)
                .gone_for_good()
                .more(&[
                    "The old keyring is kept as a backup, not deleted.",
                    "Chrome, Brave and other apps can sign you out. Your new keyring uses your current intra password.",
                ])
                .no("Back", Msg::Ask(AskMsg::Back))
                .yes("Reset keyring", Msg::Confirm);
                q.parts.extend(self.password_part());
                q.warn = Some("Browsers and other apps may lose saved passwords.".into());
                q.after.push(Part::Note(
                    Some(Sign::Lock),
                    "Your encrypted folders stay safe.".into(),
                ));
                q.error = self.ask_error();
                if self.busy {
                    q.at_work("Resetting your keyring");
                }
                q
            }
            _ => {
                let mut q = Question::new(
                    "ring",
                    Sign::Key,
                    "Your login keyring is locked",
                    "It keeps your apps’ saved passwords, and still uses your old intra password. If you know that one, unlock it and lose nothing.",
                )
                .lit(Light::Amber)
                .no("Cancel", Msg::ResetKeyringBack)
                .mid("I don’t know it", Msg::Ask(AskMsg::KeyringForgotten))
                .yes("Unlock…", Msg::UnlockKeyringInstead);
                q.error = self.ask_error();
                q
            }
        }
    }

    pub(super) fn ask_keyring_done(&self, aside: &Path) -> Question {
        let mut q = Question::new(
            "after",
            Sign::Tick,
            "Your keyring is reset",
            "Two things are left.",
        )
        .lit(Light::Green)
        .part(Part::Lines(vec![
            Line::step(1, "Log out, then back in", "This makes your new keyring"),
            Line::step(
                2,
                "Set up face unlock again",
                "In Settings. Until then, use your folder password",
            ),
        ]))
        .more(&[&format!(
            "The old keyring is kept here: {}",
            self.short(aside)
        )])
        .no("Done", Msg::Close)
        .yes("Unlock folders", Msg::ResetKeyringBack);
        q.more_name = "Where’s the old one?";
        q
    }

    pub(super) fn ask_phone_off(&self) -> Question {
        let mut q = Question::new(
            "phone",
            Sign::Phone,
            "Turn phone unlock off?",
            "Then delete the Sauron passkey from your phone’s passwords. Sauron can’t do that for you.",
        )
        .more(&[
            "Sauron forgets the password your phone unlocked. Your folder password still works.",
            "To use your phone again, you pair it from the start.",
        ])
        .no("Cancel", Msg::Close)
        .yes("Turn off", Msg::Confirm);
        q.parts.extend(self.password_part());
        q.error = self.ask_error();
        if self.busy {
            q.at_work("Turning it off");
        }
        q
    }

    pub(super) fn ask_attendo(&self) -> Question {
        use crate::app::attendo::Status;
        let erase = self.ask.erase_days;
        let leaving = self.attendo.view.status == Status::Disconnecting;
        let syncing = self.attendo.view.busy() && !leaving;
        let pick =
            |on: bool| (!self.attendo.view.busy()).then_some(Msg::Ask(AskMsg::EraseDays(on)));
        let mut q = Question::new(
            "attendo",
            Sign::Seal,
            "Disconnect Attendo?",
            if syncing {
                "It’s syncing now. You can choose once it’s done."
            } else {
                "Sauron forgets its own 42 sign-in. What about the past days it imported?"
            },
        )
        .part(Part::Lines(vec![
            Line::new(
                Sign::Clock,
                "Keep them",
                "You’ll connect the same account again",
                End::Radio(!erase, pick(false)),
            ),
            Line::new(
                Sign::Trash,
                "Erase them",
                "Someone else’s account will be used here",
                End::Radio(erase, pick(true)),
            ),
        ]))
        .more(&[
            "The time Sauron counted itself stays either way, and nothing changes on Attendo.",
            "Your weekly goal is set by hand again.",
        ])
        .no("Cancel", Msg::Close)
        .yes(
            if erase {
                "Disconnect and erase"
            } else {
                "Disconnect"
            },
            Msg::Confirm,
        );
        if erase {
            q.red = true;
            q.light = Light::Rose;
            q.parts
                .push(Part::Lost("Older days can’t be imported again.".into()));
        }
        q.error = self.ask_error();
        if syncing {
            q.not_yet();
        }
        if leaving {
            q.at_work("Disconnecting");
        }
        q
    }
}
