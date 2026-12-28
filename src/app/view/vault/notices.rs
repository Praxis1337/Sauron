//! The Vault page's notices: gocryptfs refused, missing or outdated, a
//! folder whose encryption didn't finish, a backup left from setup, and an
//! old face to enroll again.

use super::super::super::{glass, App, Msg};
use super::super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{Btn, Colors},
};
use iced::{
    widget::{column, container, row, Column},
    Alignment, Color, Length,
};
use sauron::vault;
use std::path::Path;

/// One notice: an icon, `words` beside it, and what can be done about it on
/// the right. `colour` is the icon's, and tints the glass.
fn notice<'a>(
    k: Colors,
    colour: Color,
    glyph: Icon,
    words: Column<'a, Msg>,
    actions: Option<El<'a>>,
) -> El<'a> {
    let mut line = row![
        icon(glyph, 18).color(colour),
        words.spacing(3).width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if let Some(actions) = actions {
        line = line.push(actions);
    }
    glass::tile(
        k,
        16.,
        Some(k.tint(colour)),
        container(line).padding(14).width(Length::Fill),
    )
}

/// A notice's title and what it says.
fn says<'a>(k: Colors, title: impl ToString, text: impl ToString) -> Column<'a, Msg> {
    column![strong(title, 13, k.text), label(text, 12, k.secondary)]
}

impl App {
    /// What is wrong with the gocryptfs copy, if anything is.
    pub(super) fn helper_notice<'a>(&self, k: Colors) -> Option<El<'a>> {
        let install = || {
            self.helper_can_install.then(|| {
                btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Install",
                    Some(Msg::InstallGocryptfs),
                )
                .into()
            })
        };
        if let (Some(reason), false) = (&self.helper_refused, self.installing_helper) {
            let words = says(
                k,
                "Sauron refused your gocryptfs copy",
                format!("{reason}. It receives your folder password, so it must belong to you and be writable only by you. Installing replaces it with a fresh copy."),
            );
            Some(notice(k, k.danger, Icon::AlertTriangle, words, install()))
        } else if !self.helper_ready && !self.installing_helper {
            let words = says(
                k,
                "gocryptfs is not installed",
                "Encrypted folders need gocryptfs. Install the verified official release here, or use your package manager.",
            );
            Some(notice(k, k.warning, Icon::AlertCircle, words, install()))
        } else if self.helper_outdated {
            let ver = self
                .helper_version
                .map(|v| v.to_string())
                .unwrap_or_default();
            let (a, b, c) = vault::MIN_GOCRYPTFS_VERSION;
            let detail = match self.helper_update {
                Some(next) => format!(
                    "Sauron recommends gocryptfs {a}.{b}.{c} or newer. Version {next} is available."
                ),
                None => format!(
                    "Sauron recommends gocryptfs {a}.{b}.{c} or newer. Update it with your package manager."
                ),
            };
            let update = self.helper_update.map(|_| {
                btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    if self.installing_helper {
                        "Updating…"
                    } else {
                        "Update"
                    },
                    (!self.installing_helper && !self.busy).then_some(Msg::UpdateGocryptfs),
                )
                .into()
            });
            let words = says(k, format!("gocryptfs {ver} is outdated"), detail);
            Some(notice(k, k.warning, Icon::AlertTriangle, words, update))
        } else {
            None
        }
    }

    /// A folder moved to the local disk whose encryption stopped half-way.
    pub(super) fn unfinished_notice<'a>(&self, k: Colors, left: &vault::Unfinished) -> El<'a> {
        let name = left
            .folder
            .as_deref()
            .map_or("a folder".into(), |dir| tilde_path(&self.p.home_dir, dir));
        let mut actions = Column::new().spacing(6);
        if left.here {
            if let Some(dir) = &left.folder {
                actions = actions.push(btn(
                    k,
                    Btn::Primary,
                    None,
                    "Finish encrypting…",
                    (!self.busy).then_some(Msg::BrowserGuide(None)),
                ));
                // Refused unless the folder has all of it.
                if !left.emptied {
                    actions = actions.push(btn(
                        k,
                        Btn::Destructive,
                        None,
                        "Delete backup",
                        Some(Msg::DeleteBackup(dir.clone())),
                    ));
                }
            }
            actions = actions.push(btn(
                k,
                Btn::Push,
                Some(Icon::ExternalLink),
                "Show in Files",
                Some(Msg::OpenFolder(left.backup.clone())),
            ));
        }
        let words = says(k, format!("Encrypting {name} didn't finish"), left.advice());
        notice(k, k.warning, Icon::AlertCircle, words, Some(actions.into()))
    }

    /// The unencrypted copy of `dir` kept from setup.
    pub(super) fn backup_notice<'a>(&self, k: Colors, dir: &Path, backup: &Path) -> El<'a> {
        let words = says(
            k,
            format!(
                "Unencrypted backup of {} still exists",
                tilde_path(&self.p.home_dir, dir)
            ),
            if backup.starts_with(&self.p.local_disk) {
                "It's only on this computer's local disk: the school may clear it, and administrators can read it. Upload it somewhere safe, then delete it."
            } else {
                "This unencrypted copy from setup is not protected: anyone who can read your home folder, including the school's administrators, can open it. Check your unlocked files, then delete it."
            },
        )
        .push(mono(backup.display(), k.secondary));
        let actions = column![
            btn(
                k,
                Btn::Push,
                Some(Icon::ExternalLink),
                "Show in Files",
                Some(Msg::ReviewBackup(dir.to_path_buf())),
            ),
            btn(
                k,
                Btn::Destructive,
                None,
                "Delete backup",
                Some(Msg::DeleteBackup(dir.to_path_buf())),
            ),
        ]
        .spacing(6);
        notice(k, k.warning, Icon::AlertCircle, words, Some(actions.into()))
    }

    /// The face was enrolled with older models: offer to do it again.
    pub(super) fn face_again_notice<'a>(&self, k: Colors) -> El<'a> {
        let words = says(
            k,
            "Enroll your face again",
            "Sauron has newer face models that recognise you better.",
        );
        let actions = row![
            btn(k, Btn::Plain, None, "Not now", Some(Msg::FaceAgainLater)),
            btn(
                k,
                Btn::Primary,
                None,
                "Enroll",
                (!self.busy).then_some(Msg::FaceAgain),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        notice(k, k.accent, Icon::FaceId, words, Some(actions.into()))
    }
}
