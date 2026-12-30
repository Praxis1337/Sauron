//! Settings › Encryption: the ways to unlock, each on or off, then what's
//! encrypted and how to stop. How it works, and the ways to stop, are popups
//! (`view::ask`).

use super::Groups;
use crate::{
    app::{
        signs::Sign,
        view::{ask, widgets::*, El},
        App, Msg,
    },
    theme::{alpha, Btn, Colors},
};
use iced::{
    widget::{column, container, row},
    Alignment, Length,
};

/// Whether a way to unlock is on; `None` when it isn't set up.
fn state<'a>(k: Colors, on: Option<bool>) -> El<'a> {
    let (words, ink, colour) = match on {
        Some(true) => ("On", k.success, k.success),
        Some(false) => ("Off", k.secondary, k.tertiary),
        None => ("Not set up", k.secondary, k.tertiary),
    };
    row![dot(colour, 7.), strong(words, 11, ink)]
        .spacing(5)
        .align_y(Alignment::Center)
        .into()
}

/// A row with a sign before it, and marks beside its name.
fn way<'a>(
    k: Colors,
    sign: Sign,
    name: &str,
    marks: Vec<El<'a>>,
    detail: String,
    control: Option<El<'a>>,
) -> El<'a> {
    let name = marks.into_iter().fold(
        row![strong(name, 13, k.text)]
            .spacing(8)
            .align_y(Alignment::Center),
        |name, mark| name.push(mark),
    );
    row![
        ask::small_sign(sign, 20, alpha(k.secondary, 1.)),
        column![name, label(detail, 12, k.secondary)]
            .spacing(2)
            .width(Length::Fill),
    ]
    .push(control)
    .spacing(12)
    .align_y(Alignment::Center)
    .padding([10, 14])
    .into()
}

impl App {
    /// Settings › Encryption: the ways to unlock, and what's encrypted.
    pub(super) fn encryption_settings(&self, k: Colors) -> Groups<'_> {
        let encrypted = self.has_encrypted_folders();
        let push = |name: &str, on: bool, msg: Msg| -> Option<El<'_>> {
            Some(btn(k, Btn::Push, None, name, on.then_some(msg)).into())
        };
        let idle = !self.busy;
        // What's known about face unlock: on, off, or why it can't be read.
        let face = self.ask.face.as_ref().filter(|_| self.face_enrolled);
        let face_on = matches!(face, Some(Ok(true)));

        let turns_off = match (self.phone_enrolled, face_on) {
            (true, true) => " Changing it turns phone and face unlock off.",
            (true, false) => " Changing it turns phone unlock off.",
            (false, true) => " Changing it turns face unlock off.",
            (false, false) => "",
        };
        let password = if encrypted {
            way(
                k,
                Sign::Key,
                "Folder password",
                Vec::new(),
                format!("Always works.{turns_off}"),
                push("Change…", self.can_remove(), Msg::ChangePassword),
            )
        } else {
            way(
                k,
                Sign::Key,
                "Folder password",
                Vec::new(),
                "You choose it when you protect your first folder.".into(),
                None,
            )
        };
        let phone = way(
            k,
            Sign::Phone,
            "Phone",
            vec![state(k, self.phone_enrolled.then_some(true))],
            if self.phone_enrolled {
                "Approve on your phone."
            } else {
                "Approve with your fingerprint or face, on your phone."
            }
            .into(),
            if self.phone_enrolled {
                push("Turn off…", idle, Msg::PhoneRemove)
            } else {
                push("Set up…", idle && encrypted, Msg::PhoneSetup)
            },
        );
        let (on, detail, button) = match face {
            _ if self.face_changed.is_some() => (
                Some(Some(false)),
                "Your saved face was changed, and not by Sauron.",
                push("Fix…", idle, Msg::FaceSettings),
            ),
            _ if !self.face_enrolled => (
                Some(None),
                "Look at the camera instead of typing.",
                push("Set up…", idle, Msg::FaceSetup),
            ),
            // Nothing to unlock yet, but the saved face can be forgotten.
            _ if !encrypted => (
                Some(Some(false)),
                "Your face is still saved.",
                push("Manage…", idle, Msg::FaceSettings),
            ),
            Some(Ok(true)) => (
                Some(Some(true)),
                "Look at the camera.",
                push("Manage…", idle, Msg::FaceSettings),
            ),
            Some(Err(_)) => (
                None,
                "It can't work now. Your password still does.",
                push("Fix…", idle, Msg::FaceSettings),
            ),
            // Being looked at.
            None => (
                None,
                "Your face is saved.",
                push("Manage…", idle, Msg::FaceSettings),
            ),
            Some(Ok(false)) => (
                Some(Some(false)),
                "Your face is still saved.",
                push("Turn on…", idle, Msg::FaceSettings),
            ),
        };
        let mut marks: Vec<El<'_>> = on.map(|on| state(k, on)).into_iter().collect();
        marks.extend(self.new_mark(k, crate::app::types::section::ENCRYPTION));
        let face = way(k, Sign::Face, "Face", marks, detail.into(), button);

        let names: Vec<String> = self
            .protected_items()
            .into_iter()
            .map(|(_, name, _)| name)
            .collect();
        let stop = |detail: &str| {
            way(
                k,
                Sign::Open,
                "Stop encrypting",
                Vec::new(),
                detail.into(),
                push(
                    "Choose…",
                    self.can_remove() || self.can_erase(),
                    Msg::ShowStop,
                ),
            )
        };
        let folders = if encrypted {
            let all = match names.as_slice() {
                [] => "Your folders".to_owned(),
                [a, b, c, rest @ ..] if !rest.is_empty() => {
                    format!("{a}, {b}, {c} and {} more", rest.len())
                }
                few => ask::list(few),
            };
            vec![
                way(
                    k,
                    Sign::Folder,
                    &all,
                    Vec::new(),
                    "Encrypted on your account.".into(),
                    push("Protect more…", idle, Msg::BrowserGuide(None)),
                ),
                stop("Turn some or all of them back into normal files."),
            ]
        } else {
            // Solid, unless the notice above has "Install", solid too.
            let kind = if self.install_first() {
                Btn::Push
            } else {
                Btn::Primary
            };
            let protect = btn(
                k,
                kind,
                None,
                "Protect…",
                idle.then_some(Msg::BrowserGuide(None)),
            );
            let row = |name: &str, detail: &str| {
                way(
                    k,
                    Sign::Folder,
                    name,
                    Vec::new(),
                    detail.into(),
                    Some(container(protect).into()),
                )
            };
            // Folders whose encrypted files were deleted stay closed until
            // they start fresh, or all of it is erased.
            if self.orphans(&self.c.encrypt_dirs).is_empty() {
                vec![row(
                    "Nothing is encrypted yet",
                    "Protect a browser or a folder so nobody else can read it.",
                )]
            } else {
                vec![
                    row(
                        "Your encrypted files were deleted",
                        "The Vault page can start each folder fresh.",
                    ),
                    stop("Forget what's left of them."),
                ]
            }
        };
        vec![
            ("Unlock with", vec![password, phone, face]),
            ("Your folders", folders),
        ]
    }
}
