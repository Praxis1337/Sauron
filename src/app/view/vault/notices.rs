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
/// the right, or `under` it where there's little room. `colour` is the
/// icon's, and tints the glass.
fn notice<'a>(
    k: Colors,
    colour: Color,
    glyph: Icon,
    words: Column<'a, Msg>,
    actions: Option<El<'a>>,
    under: bool,
) -> El<'a> {
    let mut line = row![
        icon(glyph, 18).color(colour),
        words.spacing(3).width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let mut all = Column::new().spacing(10);
    match actions {
        Some(actions) if under => {
            let below = container(actions).padding(iced::Padding::default().left(28));
            all = all.push(line).push(below);
        }
        Some(actions) => {
            line = line.push(actions);
            all = all.push(line);
        }
        None => all = all.push(line),
    }
    glass::tile(
        k,
        16.,
        Some(k.tint(colour)),
        container(all).padding(14).width(Length::Fill),
    )
}

/// A notice's title and what it says.
fn says<'a>(k: Colors, title: impl ToString, text: impl ToString) -> Column<'a, Msg> {
    column![strong(title, 13, k.text), label(text, 12, k.secondary)]
}

impl App {
    /// How wide the Vault page's list is, beside the picked item.
    pub(super) fn vault_list_width(&self) -> f32 {
        let content = self.content_width();
        let side = if content < 720. {
            super::super::INSPECTOR_NARROW
        } else {
            super::super::INSPECTOR
        };
        content - side - 24.
    }

    /// Notices put their buttons under their words.
    fn notices_tight(&self) -> bool {
        self.vault_list_width() < 340.
    }

    /// The program that encrypts is missing or refused, and Sauron can
    /// install it: "Install" is then the page's one solid button.
    pub(in crate::app::view) fn install_first(&self) -> bool {
        self.helper_can_install && (self.helper_refused.is_some() || !self.helper_ready)
    }

    /// What the program that encrypts needs, if anything. In Settings
    /// (`all`), an update that can wait shows too.
    pub(in crate::app::view) fn program_notice<'a>(&self, k: Colors, all: bool) -> Option<El<'a>> {
        let under = !all && self.notices_tight();
        let failed = self.helper_status.contains(" failed");
        let quick = "It takes a few seconds. Your folders stay as they are.";
        let press = |kind: Btn, name: &str, msg: Msg| -> El<'a> {
            btn(k, kind, None, name, (!self.busy).then_some(msg)).into()
        };
        if self.installing_helper {
            let words = says(k, "Getting encryption ready…", quick);
            return Some(notice(k, k.accent, Icon::Download, words, None, under));
        }
        if self.helper_refused.is_some() || !self.helper_ready {
            let words = match (&self.helper_refused, self.helper_can_install) {
                (Some(_), true) if failed => {
                    says(k, "Encryption isn't safe to use", &self.helper_status)
                }
                (Some(reason), can) => {
                    let end = if reason.ends_with('.') { "" } else { "." };
                    let fresh = if can {
                        " Installing puts a fresh copy in its place."
                    } else {
                        ""
                    };
                    says(
                        k,
                        "Encryption isn't safe to use",
                        format!("The program that encrypts gets your password. {reason}{end}{fresh}"),
                    )
                }
                (None, true) if failed => says(k, "Encryption isn't installed yet", &self.helper_status),
                (None, true) => says(
                    k,
                    "Encryption isn't installed yet",
                    "Your folders need it to open. It takes a few seconds.",
                ),
                (None, false) => says(
                    k,
                    "Encryption isn't installed yet",
                    "Your folders need a program called gocryptfs. Install it with your package manager.",
                ),
            };
            let install = self
                .helper_can_install
                .then(|| press(Btn::Primary, "Install", Msg::InstallGocryptfs));
            let colour = if self.helper_refused.is_some() {
                k.danger
            } else {
                k.warning
            };
            return Some(notice(
                k,
                colour,
                Icon::AlertTriangle,
                words,
                install,
                under,
            ));
        }
        let update = self.helper_update.is_some();
        if self.helper_outdated {
            let text = if failed {
                self.helper_status.as_str()
            } else if update {
                quick
            } else {
                "Your copy of gocryptfs is old. Update it with your package manager."
            };
            let words = says(k, "Encryption needs an update", text);
            let button = update.then(|| press(Btn::Push, "Update", Msg::UpdateGocryptfs));
            return Some(notice(
                k,
                k.warning,
                Icon::AlertTriangle,
                words,
                button,
                under,
            ));
        }
        (all && update).then(|| {
            let text = if failed {
                self.helper_status.as_str()
            } else {
                quick
            };
            let words = says(k, "An update for encryption is ready", text);
            let button = press(Btn::Push, "Update", Msg::UpdateGocryptfs);
            notice(k, k.accent, Icon::Download, words, Some(button), under)
        })
    }

    /// A folder moved to the local disk whose encryption stopped half-way.
    pub(super) fn unfinished_notice<'a>(&self, k: Colors, left: &vault::Unfinished) -> El<'a> {
        let under = self.notices_tight();
        let name = left
            .folder
            .as_deref()
            .map_or("a folder".into(), |dir| tilde_path(&self.p.home_dir, dir));
        let mut can: Vec<(&str, Option<Msg>)> = Vec::new();
        if left.here {
            if let Some(dir) = &left.folder {
                can.push((
                    "Finish encrypting…",
                    (!self.busy).then_some(Msg::BrowserGuide(None)),
                ));
                // Refused unless the folder has all of it.
                if !left.emptied {
                    can.push((
                        "Delete copy…",
                        (!self.busy).then(|| Msg::DeleteBackup(dir.clone())),
                    ));
                }
            }
            can.push(("Show in Files", Some(Msg::OpenFolder(left.backup.clone()))));
        }
        // One under the other, as wide as the widest.
        let names: Vec<&str> = can.iter().map(|(name, _)| *name).collect();
        let mut actions = Column::new().spacing(6);
        for (name, msg) in can {
            actions = actions.push(btn_steady(k, Btn::Push, None, name, &names, msg));
        }
        let words = says(k, format!("Encrypting {name} didn't finish"), left.advice());
        notice(
            k,
            k.warning,
            Icon::AlertCircle,
            words,
            Some(actions.into()),
            under,
        )
    }

    /// The unencrypted copy of `dir` kept from setup.
    pub(super) fn backup_notice<'a>(&self, k: Colors, dir: &Path, backup: &Path) -> El<'a> {
        let under = self.notices_tight();
        let name = self.folder_display_name(dir);
        let words = says(
            k,
            format!("A normal copy of {name} is still here"),
            if backup.starts_with(&self.p.local_disk) {
                "It's only on this computer. The school may clear it, and administrators can read it. Save it somewhere safe, then delete it."
            } else {
                "Anyone who can open your home folder can read it."
            },
        );
        let actions = row![
            btn(
                k,
                Btn::Push,
                None,
                "Show",
                Some(Msg::ReviewBackup(dir.to_path_buf())),
            ),
            btn(
                k,
                Btn::Push,
                None,
                "Delete…",
                (!self.busy).then(|| Msg::DeleteBackup(dir.to_path_buf())),
            ),
        ]
        .spacing(6);
        notice(
            k,
            k.warning,
            Icon::AlertCircle,
            words,
            Some(actions.into()),
            under,
        )
    }

    /// The face was enrolled with older models: offer to do it again.
    pub(super) fn face_again_notice<'a>(&self, k: Colors) -> El<'a> {
        let under = self.notices_tight();
        let words = says(
            k,
            "Enroll your face again",
            "Sauron has newer face models that recognise you better.",
        );
        let actions = row![
            btn(k, Btn::Plain, None, "Not now", Some(Msg::FaceAgainLater)),
            btn(
                k,
                Btn::Push,
                None,
                "Enroll",
                (!self.busy).then_some(Msg::FaceAgain),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        notice(
            k,
            k.accent,
            Icon::FaceId,
            words,
            Some(actions.into()),
            under,
        )
    }
}
