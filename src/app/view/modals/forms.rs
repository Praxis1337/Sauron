//! The confirm forms that share one layout: a title, some lines, maybe a
//! password field, an error and the buttons. Most are about the Vault;
//! a few are about face unlock, phone unlock, a browser or Attendo.
//!
//! `form` picks the one for the open popup; the Focus task popup is in
//! [`super::focus_task`].

use super::super::super::{halo, App, Modal, Msg, VaultPick};
use super::super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, fill, Btn, Colors},
};
use iced::{
    alignment,
    widget::{column, container, row, Column},
    Alignment, Color, Length,
};
use sauron::vault::{self, Mode};
use std::path::{Path, PathBuf};

impl App {
    pub(super) fn form(&self, k: Colors, m: &Modal) -> El<'_> {
        match m {
            Modal::PhoneForget => self.phone_forget_form(k),
            Modal::RemoveSelect => self.remove_select_form(k),
            Modal::LockBusy(name, folders) => self.lock_busy_form(k, name, folders),
            Modal::RemoveEncryption(name, folders) => self.remove_encryption_form(k, name, folders),
            Modal::ShareVaultEnroll(path) => self.share_vault_enroll_form(k, path),
            Modal::FocusTask(id) => self.focus_task_form(k, *id),
            Modal::WarnAddFolder(path, warnings) => self.warn_add_folder_form(k, path, warnings),
            Modal::BrowserLockedElsewhere(id, args, host) => {
                self.browser_locked_elsewhere_form(k, id, args, host)
            }
            Modal::StartFresh(name, folders) => self.start_fresh_form(k, name, folders),
            Modal::ClearFolder(path, count) => self.clear_folder_form(k, path, *count),
            Modal::AttendoDisconnect => self.attendo_disconnect_form(k),
            Modal::DeleteBackup(path) => self.delete_backup_form(k, path),
            Modal::ForgetFace => self.forget_face_form(k),
            Modal::ResetFace => self.reset_face_form(k),
            Modal::ResetKeyring(..) => self.reset_keyring_form(k),
            Modal::KeyringReset(aside, ..) => self.keyring_reset_form(k, aside),
            Modal::LearnLook => self.learn_look_form(k),
            Modal::FaceSettings => self.face_settings_form(k),
            Modal::ChangePassword => self.change_password_form(k),
            Modal::Pass(mode) => self.pass_form(k, mode),
            Modal::RemoveAll => self.remove_all_form(k),
            Modal::EraseVault => self.erase_vault_form(k),
            // Routed by sheet(), never here: an empty body.
            Modal::PhoneSetup(_)
            | Modal::FaceSetup(_)
            | Modal::BrowserSetup(_)
            | Modal::Update
            | Modal::Status(_)
            | Modal::Discord
            | Modal::LogTimeSetup(_)
            | Modal::LogTimeDay
            | Modal::LogTimeClock
            | Modal::LogTimeHistory { .. }
            | Modal::EyeRuleInfo
            | Modal::Threat(..)
            | Modal::Session(_)
            | Modal::Foreign(_)
            | Modal::Program(_)
            | Modal::Screenshot(_)
            | Modal::Device(..)
            | Modal::Recording(_) => self.with_form_error(k, Column::new().spacing(12)),
        }
    }

    /// Turning phone unlock off.
    fn phone_forget_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        body = body
            .push(sheet_title(k, "Turn phone unlock off?"))
            .push(para(k, "Sauron forgets the password your phone unlocks. Afterwards, delete the Sauron passkey from your phone's passwords too."));
        if self.has_encrypted_folders() {
            body = body
                .push(para(k, "Enter your folder password to confirm it's you."))
                .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
        }
        body = self.push_error(k, body);
        body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (
                if self.busy {
                    "Turning off…"
                } else {
                    "Turn off"
                },
                Btn::Destructive,
                Msg::Confirm,
            ),
        ))
        .into()
    }

    /// Picking the items to remove encryption from.
    fn remove_select_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let items = self.protected_items();
        body = body
            .push(
                icon_title(k, Icon::LockOpen, 22, k.accent, "Remove encryption from items"),
            )
            .push(para(
                k,
                "Choose the browsers or folders to turn back into normal, unencrypted files. Every other protected item stays encrypted as it is.",
            ));
        let mut rows: Vec<El> = Vec::new();
        for (pick, name, folders) in &items {
            let picked = self.remove_picked.contains(pick);
            let open = !folders.is_empty() && folders.iter().all(|f| self.shows_open(f));
            let state = if open { "Unlocked" } else { "Locked" };
            let (badge, detail): (El, String) = match pick {
                VaultPick::Browser(id) => {
                    let badge = sauron::browsers::BROWSERS
                        .iter()
                        .find(|b| b.id == *id)
                        .map(|b| self.browser_badge(k, b, 30., 16., 8.))
                        .unwrap_or_else(|| icon(Icon::World, 20).color(k.accent).into());
                    let sub = if folders.len() == 1 {
                        format!("{state} · {}", tilde_path(&self.p.home_dir, &folders[0]))
                    } else {
                        format!("{state} · {} folders", folders.len())
                    };
                    (badge, sub)
                }
                VaultPick::Folder(dir) => {
                    let (bg, fg) = folder_palette(k);
                    let badge = container(icon(Icon::Folder, 16).color(fg))
                        .width(30)
                        .height(30)
                        .align_x(alignment::Horizontal::Center)
                        .align_y(alignment::Vertical::Center)
                        .style(fill(bg, 8.))
                        .into();
                    (
                        badge,
                        format!("{state} · {}", tilde_path(&self.p.home_dir, dir)),
                    )
                }
            };
            let key = Self::remove_flip_key(pick);
            let pick_clone = pick.clone();
            rows.push(
                container(
                    row![
                        badge,
                        column![strong(name, 13, k.text), label(detail, 11, k.secondary)]
                            .spacing(2)
                            .width(Length::Fill),
                        switch(k, picked, 16, self.flip(&key), move |on| {
                            Msg::RemoveSelectToggle(pick_clone.clone(), on)
                        }),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([8, 12])
                .into(),
            );
        }
        if rows.is_empty() {
            rows.push(
                container(para(k, "No encrypted folders are set up right now."))
                    .padding([8, 12])
                    .into(),
            );
        }
        body = body.push(group(k, rows));
        body = self.push_error(k, body);
        let selected = self.remove_picked.len();
        let next_label = if selected == 0 {
            "Continue".to_string()
        } else if selected == 1 {
            "Continue (1 item)".to_string()
        } else {
            format!("Continue ({selected} items)")
        };
        body.push(
            row![
                fill_w(),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Cancel",
                    (!self.busy).then_some(Msg::Close),
                ),
                btn(
                    k,
                    Btn::Primary,
                    None,
                    &next_label,
                    (selected > 0 && !self.busy).then_some(Msg::RemoveSelectConfirm),
                ),
            ]
            .spacing(8),
        )
        .into()
    }

    /// An item programs keep from locking, and who they are.
    fn lock_busy_form(&self, k: Colors, name: &str, folders: &[PathBuf]) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let browser = folders
            .first()
            .and_then(|f| sauron::browsers::for_profile(&self.p.home_dir, f));
        let heading = if browser.is_some() {
            format!("{name} is still open")
        } else {
            format!("{name} is in use")
        };
        body = body.push(icon_title(k, Icon::Lock, 22, k.warning, &heading));
        body = body.push(para(k, &match browser {
            Some(b) => format!(
                "Close it to lock its data. Anything you haven't saved in {} (a form, a download) may be lost.",
                b.name
            ),
            None => format!(
                "These programs have files open in {name}. Close them to lock it: save your work in them first."
            ),
        }));
        // Who: the browser once, with how many processes it runs;
        // otherwise each program with its count.
        let mut counts: Vec<(String, usize)> = Vec::new();
        for (_, prog) in &self.lock_busy_users {
            let shown = browser.map_or_else(|| prog.clone(), |b| b.name.to_string());
            match counts.iter_mut().find(|(n, _)| *n == shown) {
                Some((_, c)) => *c += 1,
                None => counts.push((shown, 1)),
            }
        }
        let mut who = Column::new().spacing(6);
        for (prog, count) in counts {
            who = who.push(
                row![
                    dot(k.warning, 7.),
                    label(prog, 13, k.text).width(Length::Fill),
                    label(
                        if count == 1 {
                            "1 process".to_string()
                        } else {
                            format!("{count} processes")
                        },
                        12,
                        k.secondary
                    ),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        body = body.push(
            container(who)
                .padding([10, 12])
                .width(Length::Fill)
                .style(fill(k.card_inset, 12.)),
        );
        body = body.push(if self.lock_busy_closing.is_some() {
            self.working_row(
                k,
                format!(
                    "Closing {}…",
                    crate::app::update::lock_busy_who(&self.p, folders, &self.lock_busy_users)
                ),
            )
        } else {
            iced::Element::from(
                row![
                    dot(k.warning, 7.),
                    label(
                        "Or close it yourself: Sauron locks it as soon as it's closed.",
                        12,
                        k.secondary
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
        });
        body = self.push_error(k, body);
        let cta = match browser {
            Some(b) => format!("Close {} and lock", b.name),
            None => "Close them and lock".to_string(),
        };
        body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (
                if self.lock_busy_closing.is_some() {
                    "Closing…"
                } else {
                    &cta
                },
                Btn::Primary,
                Msg::Confirm,
            ),
        ))
        .into()
    }

    /// Removing encryption from one item.
    fn remove_encryption_form(&self, k: Colors, name: &str, folders: &[PathBuf]) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let plural = folders.len() != 1;
        body = body.push(icon_title(
            k,
            Icon::LockOpen,
            22,
            k.accent,
            &format!("Remove encryption from {name}?"),
        ));
        let mut paths_col = Column::new().spacing(4);
        for folder in folders {
            paths_col = paths_col.push(
                row![
                    icon(Icon::Folder, 13).color(k.secondary),
                    mono(tilde_path(&self.p.home_dir, folder), k.text),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        body = body
            .push(paths_col)
            .push(para(k, if plural {
                "Close apps using these folders. Sauron checks free space, restores your latest files as normal unencrypted files, verifies every copy, then deletes their encrypted storage."
            } else {
                "Close apps using this folder. Sauron checks free space, restores your latest files here as normal unencrypted files, verifies the copy, then deletes this folder's encrypted storage."
            }))
            .push(para(k, "Your other encrypted items stay protected as they are. Any original backup from setup stays in its own folder."))
            .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
        if self.busy {
            body = body.push(self.working_row(k, "Restoring your files…"));
        }
        if let Some(damaged) = &self.remove_damaged {
            body = body.push(self.damaged_files_box(k, damaged, false));
        }
        body = self.push_error(k, body);
        if let Some(close) = self.close_users_button(k) {
            body = body.push(close);
        }
        body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (
                if self.busy {
                    "Restoring…"
                } else {
                    "Remove encryption"
                },
                Btn::Destructive,
                Msg::Confirm,
            ),
        ))
        .into()
    }

    /// Encrypting the Share folder with the Vault.
    fn share_vault_enroll_form(&self, k: Colors, path: &Path) -> El<'_> {
        let mut body = Column::new().spacing(12);
        body = body
            .push(
                icon_title(k, Icon::ShieldLock, 20, k.accent, "Encrypt Share files with Vault"),
            )
            .push(mono(path.display(), k.text))
            .push(para(k, "Sauron will create and encrypt this folder with gocryptfs using your existing Vault password, then unlock it immediately without closing your open apps."))
            .push(para(k, "When you lock your Vault, received Share files stay encrypted on disk and unreadable until unlocked."))
            .push(self.secret(k, "Folder password", &self.pass, Msg::Pass))
            .push(self.buttons(
                k,
                ("Cancel", Msg::Close),
                (
                    if self.busy {
                        "Encrypting…"
                    } else {
                        "Enable encryption"
                    },
                    Btn::Primary,
                    Msg::Confirm,
                ),
            ));
        self.with_form_error(k, body)
    }

    /// A risky folder about to be added.
    fn warn_add_folder_form(&self, k: Colors, path: &Path, warnings: &[String]) -> El<'_> {
        let mut body = Column::new().spacing(12);
        body = body
            .push(sheet_title(k, "Encrypt this folder?"))
            .push(mono(tilde_path(&self.p.home_dir, path), k.text));
        for w in warnings {
            body = body.push(para(k, w));
        }
        body = body.push(self.buttons(
            k,
            ("Cancel", Msg::SkipAddFolder),
            (
                "Add anyway",
                Btn::Primary,
                Msg::ConfirmAddFolder(path.to_path_buf()),
            ),
        ));
        self.with_form_error(k, body)
    }

    /// A browser whose lock names another computer.
    fn browser_locked_elsewhere_form(
        &self,
        k: Colors,
        id: &str,
        args: &[String],
        host: &str,
    ) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let name = sauron::browsers::BROWSERS
            .iter()
            .find(|b| b.id == id)
            .map_or("The browser", |b| b.name);
        body = body
            .push(sheet_title(
                k,
                format!("{name} may still be open on {host}"),
            ))
            .push(para(
                k,
                "If it is, opening it here can damage the profile. Open anyway?",
            ))
            .push(self.buttons(
                k,
                ("Cancel", Msg::Close),
                (
                    "Open anyway",
                    Btn::Primary,
                    Msg::OpenBrowserAnyway(id.to_string(), args.to_vec()),
                ),
            ));
        self.with_form_error(k, body)
    }

    /// An item whose encrypted data was deleted by hand.
    fn start_fresh_form(&self, k: Colors, name: &str, folders: &[PathBuf]) -> El<'_> {
        let mut body = Column::new().spacing(12);
        body = body.push(sheet_title(
            k,
            format!("{name}'s encrypted data is missing"),
        ));
        for folder in folders {
            body = body.push(mono(tilde_path(&self.p.home_dir, folder), k.text));
        }
        body = body
            .push(para(k, &format!("Its encrypted files were deleted from {}, so there is nothing left to unlock. If they're still in your Trash, choose Cancel and restore them from there first.", tilde_path(&self.p.home_dir, &self.p.vault_dir))))
            .push(para(k, &format!("Otherwise, start fresh: {name} opens as new and empty, and isn't encrypted until you protect it again. Your other items aren't affected.")));
        body = self.push_error(k, body);
        let confirm = if self.busy {
            "Resetting…"
        } else {
            "Start fresh"
        };
        body = body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (confirm, Btn::Primary, Msg::Confirm),
        ));
        self.with_form_error(k, body)
    }

    /// Deleting what appeared inside a locked folder.
    fn clear_folder_form(&self, k: Colors, path: &Path, count: usize) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let items = if count > 0 {
            format!("{count} item{}", if count == 1 { "" } else { "s" })
        } else {
            "Everything inside this folder".into()
        };
        body = body
            .push(sheet_title(k, "Delete what's in this folder?"))
            .push(mono(tilde_path(&self.p.home_dir, path), k.text))
            .push(para(k, "Sauron checks again before deleting: the folder must be locked, its import finished, and its encrypted files safe in your vault. Those are never touched."))
            .push(para(k, "What's inside it now appeared while it was locked, usually written by a program started too early. It isn't encrypted and isn't part of your vault."))
            .push(strong(
                format!("{items} will be deleted for good. This can't be undone."),
                13,
                k.danger,
            ));
        body = body.push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
        body = self.push_error(k, body);
        body = body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (
                if self.busy {
                    "Deleting…"
                } else {
                    "Delete them"
                },
                Btn::Destructive,
                Msg::Confirm,
            ),
        ));
        self.with_form_error(k, body)
    }

    /// Disconnecting Attendo: keep or erase the hours. While a sync runs,
    /// the choice waits for it: a Disconnect can't start until it's done.
    fn attendo_disconnect_form(&self, k: Colors) -> El<'_> {
        let syncing = self.attendo.view.busy();
        let choose = |erase| (!syncing).then_some(Msg::AttendoDisconnect(erase));
        let mut body = Column::new().spacing(12);
        body = body
            .push(sheet_title(k, "Disconnect Attendo?"))
            .push(para(k, "Sauron signs out of 42 on this computer. The hours it imported from Attendo can stay, so Log time keeps your past days when you connect again."))
            .push(para(k, "Erase them if another 42 account will use Attendo on this computer."));
        if syncing {
            body = body.push(para(
                k,
                "Syncing with Attendo… You can choose once it's done.",
            ));
        }
        body = body.push(
            row![
                fill_w(),
                btn(k, Btn::Plain, None, "Cancel", Some(Msg::Close)),
                btn(k, Btn::Destructive, None, "Erase hours", choose(true)),
                btn(k, Btn::Push, None, "Keep hours", choose(false)),
            ]
            .spacing(8),
        );
        self.with_form_error(k, body)
    }

    /// Deleting the unencrypted backup kept from setup.
    fn delete_backup_form(&self, k: Colors, path: &Path) -> El<'_> {
        let what = if self.is_unfinished(path) {
            "This permanently deletes the copy Sauron made before encrypting this folder, which didn't finish. It's only deleted if the folder has everything that's in it."
        } else {
            "This permanently deletes the unencrypted copy Sauron kept when you set up encryption. Your encrypted folder is not touched. Unlock it first and check your files are all there."
        };
        let mut body = Column::new().spacing(12);
        body = body
            .push(sheet_title(k, "Delete the original backup?"))
            .push(mono(path.display(), k.text))
            .push(para(k, what))
            .push(para(k, "Files deleted from a shared disk can sometimes still be recovered, and copies made before encryption may remain in your school's server backups."));
        if self.has_encrypted_folders() {
            body = body.push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
        }
        body = self.push_error(k, body);
        body = body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (
                if self.busy {
                    "Deleting…"
                } else {
                    "Delete backup"
                },
                Btn::Destructive,
                Msg::Confirm,
            ),
        ));
        self.with_form_error(k, body)
    }

    /// Forgetting the enrolled face.
    fn forget_face_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let (title, what) = if self.face_again {
            (
                "Enroll your face again",
                "Sauron forgets your old face, then guides you through a new one. Until you finish, unlock with your folder password.",
            )
        } else {
            (
                "Forget your enrolled face?",
                "This deletes your face profile and clears the saved face-unlock password from your keyring. Use your folder password until you set face unlock up again.",
            )
        };
        body = body.push(sheet_title(k, title)).push(para(k, what));
        if self.has_encrypted_folders() {
            // Only you may remove your face: otherwise someone at your
            // unlocked desk could swap in theirs.
            body = body
                .push(para(k, "Enter your folder password to confirm it's you."))
                .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
        }
        body = self.push_error(k, body);
        let confirm = if self.busy {
            "Forgetting…"
        } else if self.face_again {
            "Forget and continue"
        } else {
            "Forget face"
        };
        body.push(self.buttons(
            k,
            ("Cancel", Msg::FaceSettings),
            (confirm, Btn::Destructive, Msg::Confirm),
        ))
        .into()
    }

    /// Starting face unlock over when its keyring can't be opened.
    fn reset_face_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new()
            .spacing(12)
            .push(sheet_title(k, "Reset face unlock?"))
            .push(para(k, "Use this when face unlock can't open its keyring and Forget face doesn't work either, for example after your login keyring was reset."))
            .push(para(k, "This deletes Sauron's own keyring with your face profile and the saved folder password. Your encrypted folders, their password and other apps' saved passwords stay as they are. You can then set up face unlock again."));
        if self.has_encrypted_folders() {
            body = body
                .push(para(k, "Enter your folder password to confirm it's you."))
                .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
        }
        body = self.push_error(k, body);
        let confirm = if self.busy {
            "Resetting…"
        } else {
            "Reset face unlock"
        };
        body.push(self.buttons(
            k,
            ("Cancel", Msg::FaceSettings),
            (confirm, Btn::Destructive, Msg::Confirm),
        ))
        .into()
    }

    /// Setting the locked login keyring aside. Unlocking it loses nothing, so
    /// that comes first; then what a reset costs, keeps and needs next.
    fn reset_keyring_form(&self, k: Colors) -> El<'_> {
        let unlock = container(
            row![
                icon(Icon::LockOpen, 18).color(k.secondary),
                column![
                    strong("Know your previous intra password?", 13, k.text),
                    para(k, "Unlock the keyring and lose nothing."),
                ]
                .spacing(2)
                .width(Length::Fill),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Unlock…",
                    (!self.busy).then_some(Msg::UnlockKeyringInstead),
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding([11, 13])
        .width(Length::Fill)
        .style(boxed(k.card_inset, k.card_edge, 1., 12.));
        let points = column![
            sheet_point(
                k,
                icon(Icon::AlertTriangle, 18).color(k.danger),
                strong("You may lose passwords saved in browsers", 13, k.danger),
                "Chrome, Brave and other apps can sign you out.",
            ),
            sheet_point(
                k,
                icon(Icon::Check, 18).color(k.success),
                strong("Your encrypted folders stay safe", 13, k.text),
                "The old keyring is also kept as a backup.",
            ),
            sheet_point(
                k,
                icon(Icon::FaceId, 18).color(k.secondary),
                strong(
                    "Then log out, log back in and set up face unlock",
                    13,
                    k.text
                ),
                "Your new keyring uses your current intra password.",
            ),
        ]
        .spacing(16);
        let mut body = Column::new()
            .spacing(16)
            .push(icon_title(
                k,
                Icon::Key,
                20,
                k.accent,
                "Reset your login keyring?",
            ))
            .push(unlock)
            .push(points);
        if self.has_encrypted_folders() {
            body = body.push(
                column![
                    strong("Confirm it's you", 13, k.text),
                    self.secret(k, "Folder password", &self.pass, Msg::Pass),
                ]
                .spacing(7),
            );
        }
        body = self.push_error(k, body);
        let confirm = if self.busy {
            "Resetting…"
        } else {
            "Reset keyring"
        };
        body.push(self.buttons(
            k,
            ("Cancel", Msg::ResetKeyringBack),
            (confirm, Btn::Destructive, Msg::Confirm),
        ))
        .into()
    }

    /// The login keyring was set aside: what to do next.
    fn keyring_reset_form(&self, k: Colors, aside: &Path) -> El<'_> {
        let number = |n: &'static str| {
            container(strong(n, 12, k.text))
                .center_x(22)
                .center_y(22)
                .style(fill(k.chip, 11.))
        };
        let steps = column![
            sheet_point(
                k,
                number("1"),
                strong("Log out and back in", 13, k.text),
                "This creates your new keyring.",
            ),
            sheet_point(
                k,
                number("2"),
                strong("Set up face unlock again", 13, k.text),
                "In Settings. Until then, use your folder password.",
            ),
        ]
        .spacing(16);
        let backup = container(
            mono(tilde_path(&self.p.home_dir, aside), k.secondary)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
        )
        .padding([10, 11])
        .width(Length::Fill)
        .style(boxed(k.field, k.field_edge, 1., 8.));
        Column::new()
            .spacing(16)
            .push(icon_title(
                k,
                Icon::Check,
                20,
                k.success,
                "Keyring reset. Two steps left",
            ))
            .push(steps)
            .push(column![strong("Backup of the old keyring", 13, k.text), backup].spacing(7))
            .push(self.buttons(
                k,
                ("Done", Msg::Close),
                ("Unlock folders", Btn::Primary, Msg::ResetKeyringBack),
            ))
            .into()
    }

    /// "Was this you?" after a face check that nearly passed, with the
    /// picture the camera took.
    fn learn_look_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12).push(icon_title(
            k,
            Icon::FaceId,
            22,
            k.accent,
            "Was this you?",
        ));
        if let Some(picture) = self.look_picture.clone() {
            body = body.push(
                container(iced::widget::image(picture).width(120).height(120))
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
            );
        }
        body
            .push(para(k, "Face unlock couldn't confirm it was you just now, though several pictures looked like your face. This is the one the infrared camera took. Was it you? Learning this look helps face unlock recognise you."))
            .push(para(k, "If it wasn't you, or you aren't sure, choose No: nothing is learned and what the camera saw is forgotten. The picture is never saved."))
            .push(self.buttons(
                k,
                ("No", Msg::LearnLook(false)),
                (
                    if self.busy {
                        "Learning…"
                    } else {
                        "Yes, it was me"
                    },
                    Btn::Primary,
                    Msg::LearnLook(true),
                ),
            ))
            .into()
    }

    /// Face unlock settings.
    fn face_settings_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        body = body
            .push(icon_title(k, Icon::FaceId, 22, k.accent, "Face unlock"))
            .push(para(
                k,
                if self.face_enrolled {
                    "A face is enrolled on this computer."
                } else {
                    "Enroll your face with the infrared camera first."
                },
            ));
        if self.face_enrolled && self.halo.is_none() && self.face_old {
            body = body.push(
                row![
                    icon(Icon::InfoCircle, 16).color(k.accent),
                    label("Your face was enrolled with Sauron's older face models. Forget face and enroll again to use the new ones, which recognise you better from more angles and tell people apart far more reliably. Then turn face unlock on again with your folder password.", 12, k.text)
                        .width(Length::Fill),
                ]
                .spacing(8),
            );
        }
        if let Some(check) = self.halo_block(k) {
            body = body.push(check);
        } else if !self.camera_on {
            body = body.push(self.camera_warning(k));
        }
        body = body
            .push(row![
                btn(k, Btn::Push, None, "Enroll face", (!self.busy && !self.face_enrolled && self.camera_on).then_some(Msg::FaceEnroll)),
                btn(k, Btn::Push, None, "Forget face", (!self.busy && self.face_enrolled).then_some(Msg::ForgetFacePrompt)),
                btn(k, Btn::Push, None, "Forget saved password", (!self.busy).then_some(Msg::FaceForget)),
            ].spacing(8))
            .push(para(k, "Saves your folder password in the desktop keyring so the camera can unlock your folders. Anyone using your unlocked session, and any program running as you, can read it from there: lock your screen with ft_lock whenever you step away."))
            .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
        if !self.error.is_empty() && self.halo.is_none() {
            body = body.push(label(&self.error, 12, k.danger));
        }
        if self.face_enrolled {
            body = body.push(
                btn(
                    k,
                    Btn::Plain,
                    None,
                    "Not working? Reset face unlock…",
                    (!self.busy).then_some(Msg::ResetFacePrompt),
                )
                .padding([0, 0]),
            );
        }
        body.push(self.buttons(
            k,
            ("Done", Msg::Close),
            ("Enable face unlock", Btn::Primary, Msg::Confirm),
        ))
        .into()
    }

    /// Changing the folder password.
    fn change_password_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        body = body
            .push(sheet_title(k, "Change folder password"))
            .push(para(k, "Uses your current password to change the password for every encrypted folder."))
            .push(para(k, "Your files keep the same encryption key; only the password that opens it changes. If someone may know your old password and could have a copy of your files from before (for example a server backup), choose Remove all encryption and set the folders up again instead: that gives them a new key."))
            .push(self.secret(k, "Current password", &self.current_password, Msg::CurrentPassword))
            .push(self.secret(k, "New password", &self.pass, Msg::Pass))
            .push(self.secret(k, "Confirm new password", &self.again, Msg::Again));
        body = self.push_error(k, body);
        body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            ("Change password", Btn::Primary, Msg::Confirm),
        ))
        .into()
    }

    /// Unlocking or locking the folders with the password.
    fn pass_form(&self, k: Colors, mode: &Mode) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let one = self.unlock_only.as_ref().filter(|_| mode.decrypting());
        let one_heading = one.map(|(name, _)| format!("Unlock {name}"));
        let one_text = one.map(|(name, _)| {
            format!("Enter your folder password to open {name} only. Your other items stay locked.")
        });
        let (glyph, heading, explanation) = match mode {
            _ if one.is_some() => (
                Icon::LockOpen,
                one_heading.as_deref().unwrap_or_default(),
                one_text.as_deref().unwrap_or_default(),
            ),
            Mode::Startup => (
                Icon::LockOpen,
                "Unlock your encrypted folders",
                "Opens your protected folders at their usual paths, or recovers an older archive.",
            ),
            Mode::Decrypt => (
                Icon::LockOpen,
                "Unlock encrypted folders",
                "Enter your folder password to open your folders.",
            ),
            Mode::Encrypt => (
                Icon::Lock,
                "Lock folders",
                "Close apps using these folders before they're locked.",
            ),
        };
        body = body
            .push(icon_title(k, glyph, 22, k.accent, heading))
            .push(para(k, explanation));
        // Said beside its button, above the password field.
        let keyring_locked =
            mode.decrypting() && self.face_enrolled && self.error == vault::face::KEYRING_LOCKED;
        if mode.decrypting() && self.face_enrolled {
            if let Some(check) = self.halo_block(k) {
                body = body.push(check);
            } else if !self.camera_on {
                body = body.push(self.camera_warning(k));
            }
            // While the camera looks, its light says it all.
            if self.error == vault::face::PASSWORD_NOT_SAVED {
                // Retrying can't help; finishing setup can.
                body = body.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::FaceId),
                    "Finish setup",
                    (!self.busy).then_some(Msg::FinishFaceSetup),
                ));
            } else if keyring_locked {
                // Retrying can't help until the keyring is open or replaced,
                // and only the person may do either.
                body = body.push(label(&self.error, 12, k.danger)).push(btn(
                    k,
                    Btn::Push,
                    None,
                    "Reset keyring…",
                    (!self.busy).then_some(Msg::ResetKeyringPrompt),
                ));
            } else if !self.busy || self.halo.is_none() {
                let again = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                body = body.push(btn(
                    k,
                    Btn::Push,
                    Some(Icon::FaceId),
                    if again {
                        "Try again"
                    } else {
                        "Unlock with face"
                    },
                    (!self.busy && self.camera_on).then_some(Msg::FaceUnlock),
                ));
            }
        }
        if mode.decrypting() {
            body = body.push(
                btn(
                    k,
                    Btn::Plain,
                    None,
                    "Forgot your password?",
                    (!self.busy).then_some(Msg::ErasePrompt),
                )
                .padding([0, 0]),
            );
        }
        if self.needs_passphrase(*mode)
            || (*mode == Mode::Encrypt && self.c.encrypt_dirs.is_empty())
        {
            body = body.push(self.secret(k, "Password", &self.pass, Msg::Pass));
            if !mode.decrypting() {
                body = body.push(self.secret(k, "Confirm password", &self.again, Msg::Again));
            }
        }
        // A camera that takes its time to stop is only worth a word once
        // the password waits for it.
        if self.busy && (!self.face_stopping || self.confirm_waiting) {
            body = body.push(self.working_row(
                k,
                if self.face_stopping {
                    "Stopping the camera…"
                } else if keyring_locked {
                    "Waiting for the system dialog…"
                } else if mode.decrypting() {
                    if one.is_some() {
                        "Opening folder…"
                    } else {
                        "Opening folders…"
                    }
                } else {
                    "Locking folders…"
                },
            ));
        }
        if !keyring_locked {
            body = self.push_error(k, body);
        }
        // A locked folder with files in it can't be unlocked: offer to look
        // at them, to move them out, or to clear it (after a warning, and
        // only if it's locked).
        if let Some(path) = vault::occupied_path(&self.error) {
            body = body.push(
                row![
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::ExternalLink),
                        "Show in Files",
                        Some(Msg::OpenFolder(path.clone())),
                    ),
                    btn(
                        k,
                        Btn::Destructive,
                        Some(Icon::Trash),
                        "Clear folder…",
                        (!self.busy).then_some(Msg::ClearFolderAsk(path)),
                    ),
                ]
                .spacing(8),
            );
        }
        // Programs keep folders from locking: offer to close them.
        if let Some(close) = self.close_users_button(k) {
            body = body.push(close);
        }
        // No room for a backup: only a typed DELETE goes ahead.
        if self.no_backup_asked && *mode == Mode::Encrypt {
            let mut word = field(
                k,
                "Type DELETE to encrypt without a backup",
                &self.erase_confirm,
            );
            if !self.busy {
                word = word.on_input(Msg::EraseText).on_submit(Msg::Confirm);
            }
            body = body.push(word);
        }
        let confirm = match mode {
            Mode::Startup | Mode::Decrypt => "Unlock",
            Mode::Encrypt => "Lock",
        };
        body.push(self.buttons(
            k,
            (
                if *mode == Mode::Startup {
                    "Not now"
                } else {
                    "Cancel"
                },
                Msg::Close,
            ),
            (confirm, Btn::Primary, Msg::Confirm),
        ))
        .into()
    }

    /// Removing all encryption.
    fn remove_all_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let folders = self
            .c
            .encrypt_dirs
            .iter()
            .filter(|d| vault::managed(&self.p, d))
            .count();
        body = body
            .push(icon_title(k, Icon::LockOpen, 22, k.accent, "Remove all encryption?"))
            .push(para(k, &format!(
                "Sauron restores {} as normal, unencrypted files at {} usual place, checks every copy, then deletes the encrypted storage and clears your folder list and saved face-unlock password.",
                if folders == 1 { "your encrypted folder".to_string() } else { format!("all {folders} encrypted folders") },
                if folders == 1 { "its" } else { "their" },
            )))
            .push(para(k, "Close apps using these folders first. There has to be enough free space for a full copy. Original backups from setup stay where they are."))
            .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
        if self.busy {
            body = body.push(self.working_row(k, "Restoring your files…"));
        }
        if let Some(damaged) = &self.remove_damaged {
            body = body.push(self.damaged_files_box(k, damaged, true));
        }
        body = self.push_error(k, body);
        body.push(self.buttons(
            k,
            ("Cancel", Msg::Close),
            (
                if self.busy {
                    "Restoring…"
                } else {
                    "Remove all encryption"
                },
                Btn::Destructive,
                Msg::Confirm,
            ),
        ))
        .into()
    }

    /// Erasing the vault after a forgotten password.
    fn erase_vault_form(&self, k: Colors) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let mut confirm = field(k, "Type ERASE to confirm", &self.erase_confirm);
        if !self.busy {
            confirm = confirm.on_input(Msg::EraseText).on_submit(Msg::Confirm);
        }
        body = body
            .push(icon_title(k, Icon::AlertTriangle, 22, k.danger, "Erase the vault?"))
            .push(label("This permanently deletes every encrypted file. Nobody can get them back, not even with the password.", 13, k.danger))
            .push(para(k, "Use this only if you forgot your password. Your folders stay in place but become empty, and your folder list and saved face-unlock password are cleared. Original backups from setup are kept."))
            .push(para(k, "If a folder is unlocked right now, copy its files somewhere else first. Sauron won't erase while a folder is open."))
            .push(confirm);
        body = self.push_error(k, body);
        let ready = self.erase_confirm.trim() == "ERASE" && !self.busy;
        body.push(
            row![
                fill_w(),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Cancel",
                    (!self.busy).then_some(Msg::Close)
                ),
                btn(
                    k,
                    Btn::Destructive,
                    Some(Icon::Trash),
                    if self.busy {
                        "Erasing…"
                    } else {
                        "Erase vault"
                    },
                    ready.then_some(Msg::Confirm)
                ),
            ]
            .spacing(8),
        )
        .into()
    }

    /// A form's last line: the error, unless the face ring already shows it.
    pub(super) fn with_form_error<'a>(&self, k: Colors, mut body: Column<'a, Msg>) -> El<'a> {
        if !self.error.is_empty() && self.halo.is_none() {
            body = body.push(label(&self.error, 12, k.danger));
        }
        body.into()
    }

    /// `body` with the error under it, when there is one.
    fn push_error<'a>(&self, k: Colors, body: Column<'a, Msg>) -> Column<'a, Msg> {
        if self.error.is_empty() {
            body
        } else {
            body.push(label(&self.error, 12, k.danger))
        }
    }

    /// The working bar with what is going on beside it.
    fn working_row(&self, k: Colors, what: impl ToString) -> El<'_> {
        row![
            container(self.working_bar(k)).width(Length::Fill),
            label(what, 12, k.secondary),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
    }

    /// "Close them for me", when programs keep folders from locking.
    fn close_users_button<'a>(&self, k: Colors) -> Option<El<'a>> {
        (!self.close_pids.is_empty() && self.error.starts_with("Close ")).then(|| {
            btn(
                k,
                Btn::Push,
                Some(Icon::X),
                "Close them for me",
                Some(Msg::CloseUsers),
            )
            .into()
        })
    }

    fn damaged_files_box(&self, k: Colors, damaged: &vault::DamagedFiles, all: bool) -> El<'_> {
        let count = damaged.files.len();
        let mut list = Column::new().spacing(4);
        list = list
            .push(strong(
                if count == 1 {
                    "1 damaged file could not be decrypted".to_string()
                } else {
                    format!("{count} damaged files could not be decrypted")
                },
                12,
                k.danger,
            ))
            .push(label(
                "Your other files are intact. You can unlock this folder to delete the damaged files yourself, or enter your password above and skip them to restore every healthy file.",
                11,
                k.secondary,
            ));
        for rel in damaged.files.iter().take(6) {
            list = list.push(
                mono(
                    tilde_path(&self.p.home_dir, &damaged.folder.join(rel)),
                    k.text,
                )
                .size(11),
            );
        }
        if count > 6 {
            list = list.push(label(format!("… and {} more", count - 6), 11, k.tertiary));
        }
        let suffix = if all {
            "remove all encryption"
        } else {
            "remove encryption"
        };
        list = list.push(btn(
            k,
            Btn::Destructive,
            Some(Icon::AlertTriangle),
            &if count == 1 {
                format!("Skip 1 damaged file & {suffix}")
            } else {
                format!("Skip {count} damaged files & {suffix}")
            },
            (!self.busy).then_some(Msg::RemoveSkippingDamaged),
        ));
        container(list)
            .width(Length::Fill)
            .padding([10, 12])
            .style(boxed(alpha(k.danger, 0.08), alpha(k.danger, 0.28), 1., 10.))
            .into()
    }
}

/// A form's heading with its icon before it.
fn icon_title<'a>(k: Colors, glyph: Icon, size: u16, color: Color, title: &str) -> El<'a> {
    row![icon(glyph, size).color(color), sheet_title(k, title)]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

/// One point of a form: its mark, a short title and a line under it.
fn sheet_point<'a>(
    k: Colors,
    mark: impl Into<El<'a>>,
    title: iced::widget::Text<'a>,
    detail: &str,
) -> El<'a> {
    row![
        container(mark).center_x(22),
        column![title, para(k, detail)]
            .spacing(2)
            .width(Length::Fill),
    ]
    .spacing(10)
    .into()
}

/// A paragraph of a form's explanation.
pub(super) fn para<'a>(k: Colors, s: &str) -> iced::widget::Text<'a> {
    label(s, 12, k.secondary)
}
