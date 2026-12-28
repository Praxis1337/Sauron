//! Settings › Encryption: gocryptfs, the ways to unlock, and taking the
//! encryption off.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg,
    },
    icons::Icon,
    theme::{Btn, Colors},
};
use iced::widget::row;
use sauron::vault;

impl App {
    /// Settings › Encryption: gocryptfs, the ways to unlock, and undoing it
    /// all.
    pub(super) fn encryption_settings(&self, k: Colors) -> Groups<'_> {
        let any_managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let unlock = vec![
            setting(
                k,
                "Phone unlock",
                Some(if self.phone_enrolled {
                    "On: approve on your phone instead of typing your password".into()
                } else {
                    "Use your phone as a security key".into()
                }),
                if self.phone_enrolled {
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Key),
                        "Turn off…",
                        (!self.busy).then_some(Msg::PhoneRemove),
                    )
                } else {
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Key),
                        "Set up…",
                        (!self.busy).then_some(Msg::PhoneSetup),
                    )
                }
                .into(),
            ),
            setting_marked(
                k,
                "Face unlock",
                self.new_mark(k, crate::app::types::section::ENCRYPTION),
                Some(if self.face_enrolled {
                    "Face enrolled".into()
                } else {
                    "Not set up".into()
                }),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::FaceId),
                    if self.face_enrolled {
                        "Manage…"
                    } else {
                        "Set up…"
                    },
                    (!self.busy).then_some(if self.face_enrolled {
                        Msg::FaceSettings
                    } else {
                        Msg::FaceSetup
                    }),
                )
                .into(),
            ),
            setting(
                k,
                "Folder password",
                Some("Changes the password for every encrypted folder.".into()),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Key),
                    "Change…",
                    (self.helper_ready && any_managed && !self.installing_helper && !self.busy)
                        .then_some(Msg::ChangePassword),
                )
                .into(),
            ),
        ];
        let danger = vec![
            setting(
                k,
                "Remove encryption from items",
                Some(
                    "Choose specific browsers or folders to turn back into normal files, leaving the rest encrypted."
                        .into(),
                ),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Choose…",
                    (any_managed && self.helper_ready && !self.busy)
                        .then_some(Msg::RemoveSelectPrompt),
                )
                .into(),
            ),
            setting(
                k,
                "Remove all encryption",
                Some(
                    "Turns every encrypted folder back into normal files. Needs your password."
                        .into(),
                ),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Remove all…",
                    (any_managed && self.helper_ready && !self.busy)
                        .then_some(Msg::RemoveAllPrompt),
                )
                .into(),
            ),
            setting(
                k,
                "Erase vault",
                Some("Forgot your password? Deletes all encrypted files for good.".into()),
                btn(
                    k,
                    Btn::Destructive,
                    Some(Icon::Trash),
                    "Erase…",
                    ((any_managed
                        || self.count != Ok(0)
                        || !self.orphans(&self.c.encrypt_dirs).is_empty())
                        && !self.busy)
                        .then_some(Msg::ErasePrompt),
                )
                .into(),
            ),
        ];
        vec![
            ("Engine", vec![self.gocryptfs_row(k)]),
            ("Unlock with", unlock),
            ("Danger zone", danger),
        ]
    }

    /// The program that encrypts folders: installed, updated and set up here.
    fn gocryptfs_row(&self, k: Colors) -> El<'_> {
        let helper_controls: El = if self.installing_helper {
            let text = if self.helper_updating {
                "Updating…"
            } else {
                "Installing…"
            };
            btn(k, Btn::Push, None, text, None).into()
        } else if !self.helper_ready {
            btn(k, Btn::Push, None, "Install", Some(Msg::InstallGocryptfs)).into()
        } else if self.helper_update.is_some() {
            let kind = if self.helper_outdated {
                Btn::Primary
            } else {
                Btn::Push
            };
            let update_btn = btn(
                k,
                kind,
                Some(Icon::Download),
                "Update",
                (!self.busy).then_some(Msg::UpdateGocryptfs),
            );
            let setup_btn = btn(
                k,
                Btn::Push,
                None,
                "Set up folders",
                Some(Msg::InstallGocryptfs),
            );
            row![update_btn, setup_btn].spacing(6).into()
        } else {
            btn(
                k,
                Btn::Push,
                None,
                "Set up folders",
                Some(Msg::InstallGocryptfs),
            )
            .into()
        };
        let helper_sub = if self.helper_ready
            || self.installing_helper
            || self.helper_refused.is_some()
            || self.helper_status.starts_with("Installation failed")
            || self.helper_status.starts_with("Update failed")
        {
            self.helper_status.clone()
        } else {
            "Not installed. Encrypted folders need it.".into()
        };
        setting(k, "gocryptfs", Some(helper_sub), helper_controls)
    }
}
