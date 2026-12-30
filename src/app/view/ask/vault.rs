//! Encrypting received files, removing encryption, the folder password and
//! the backups from setup.

use super::{App, Msg};
use super::{Choice, End, Light, Line, Mark, Part, Question, Sign, Typed};
use crate::app::VaultPick;
use sauron::vault;
use std::path::{Path, PathBuf};

const TRASH: &str =
    "Files you deleted from it that are still in the trash are lost. Browser caches aren’t kept either.";
const COPYING: &str = "Copying and checking each one. This can take a while.";
/// Damaged files shown by name.
const SHOWN: usize = 3;

impl App {
    pub(super) fn ask_receive(&self, path: &Path) -> Question {
        let had = self.ask.had_files;
        let mut q = Question::new(
            "receive",
            Sign::Share,
            "Encrypt files you receive?",
            "New ones are saved in this folder, encrypted. While it’s locked, you can’t receive any.",
        )
        .part(Part::Paths(Sign::Folder, vec![self.short(path)]));
        if had {
            q = q.part(Part::Note(
                None,
                "Files already here get encrypted too. A normal copy is kept until you delete it."
                    .into(),
            ));
        }
        q = q
            .part(Part::Field(Typed::Password))
            .more(&["It opens right away, and your open apps stay open."])
            .no("Cancel", Msg::Close)
            .yes("Encrypt", Msg::Confirm);
        if self.phone_enrolled {
            q.parts.push(Part::Note(
                Some(Sign::Phone),
                "You’ll need to pair your phone again.".into(),
            ));
        }
        if !had {
            q = q.more(&["Files you received before stay where they are."]);
        }
        q = q.more(&["You can turn this off again in Settings, under Share."]);
        q.error = if self.error == vault::NO_BACKUP {
            Some("There’s no room for that copy. Move the files out, then try again.".into())
        } else {
            self.ask_error()
        };
        if self.busy {
            q.at_work("Encrypting the folder");
        }
        q
    }

    pub(super) fn ask_change_password(&self) -> Question {
        let mut q = Question::new(
            "change",
            Sign::Key,
            "Change your folder password",
            "It changes for every encrypted folder at once. Old copies of your files still open with the old password.",
        )
        .part(Part::Field(Typed::Current))
        .part(Part::Field(Typed::New))
        .part(Part::Field(Typed::NewAgain))
        .more(&[
            "Does someone know the old password, and maybe have an old copy of your files? Then remove all encryption and protect your folders again. That gives them a new key.",
            "Otherwise the key stays the same: only the password that opens it changes. Open folders stay open.",
        ])
        .no("Cancel", Msg::Close)
        .yes("Change", Msg::Confirm);
        if let Some(line) = self.by_unlock(
            "Phone and face unlock turn off. Set them up again after.",
            "Phone unlock turns off. Set it up again after.",
            "Face unlock turns off. Set it up again after.",
        ) {
            q.parts.push(Part::Note(Some(Sign::Again), line));
        }
        q.error = self.ask_error().map(|e| {
            if e == super::WRONG {
                "That isn’t your current password. Type all three again.".into()
            } else {
                e
            }
        });
        if self.busy {
            q.at_work("Changing your password");
        }
        q
    }

    pub(super) fn ask_pick(&self) -> Question {
        let mut lines = Vec::new();
        for (pick, name, folders) in self.protected_items() {
            let open = !folders.is_empty() && folders.iter().all(|f| self.shows_open(f));
            let state = match self.plain_in(&folders) {
                _ if open => "Unlocked",
                Some(_) => "Not encrypted",
                None => "Locked",
            };
            let place = match folders.as_slice() {
                [one] => self.short(one),
                many => format!("{} folders", many.len()),
            };
            let sign = match pick {
                VaultPick::Browser(_) => Sign::Globe,
                VaultPick::Folder(_) => Sign::Folder,
            };
            let on = self.remove_picked.contains(&pick);
            let end = End::Switch(
                on,
                Self::remove_flip_key(&pick),
                Msg::RemoveSelectToggle(pick, !on),
            );
            lines.push(Line::new(sign, name, format!("{state} · {place}"), end));
        }
        if lines.is_empty() {
            return Question::new(
                "pick:none",
                Sign::Open,
                "Nothing is encrypted",
                "There’s nothing to turn back into normal files.",
            )
            .yes("Done", Msg::Close);
        }
        let picked = lines.iter().any(|l| matches!(l.end, End::Switch(true, ..)));
        let mut q = Question::new(
            "pick",
            Sign::Open,
            "What should go back to normal?",
            "What you pick becomes normal, unencrypted files. The rest stays encrypted.",
        )
        .part(Part::Lines(lines))
        .no("Cancel", Msg::Close)
        .yes("Continue", Msg::RemoveSelectConfirm);
        q.error = self.ask_error();
        if !picked {
            q.not_yet();
        }
        q
    }

    /// Files that can't be decrypted: go on without them?
    fn ask_damaged(&self, damaged: &vault::DamagedFiles) -> Question {
        let n = damaged.files.len();
        let name = self.folder_display_name(&damaged.folder);
        let folders = damaged.folders.len();
        let what = vault::folders_and_files(folders, n.saturating_sub(folders));
        let title = format!("{what} can’t be opened");
        let (they, them) = if n == 1 {
            ("It’s", "it")
        } else {
            ("They’re", "them")
        };
        let gone = if n == 1 { "it’s" } else { "they’re" };
        let mut q = Question::new(
            "damaged",
            Sign::Gone,
            title,
            format!("{they} damaged. Everything else in {name} is fine and can go back to normal."),
        )
        .lit(Light::Rose)
        .part(Part::Paths(
            if folders == n {
                Sign::Folder
            } else {
                Sign::File
            },
            damaged.files.iter().take(SHOWN).cloned().collect(),
        ));
        if n > SHOWN {
            q = q.part(Part::Note(None, format!("And {} more.", n - SHOWN)));
        }
        q = q
            .part(Part::Field(Typed::Password))
            .more(&[if folders > 0 {
                "You can also unlock the folder and look at what’s damaged yourself, then try again."
            } else if n == 1 {
                "You can also unlock the folder, delete the damaged file yourself, then try again."
            } else {
                "You can also unlock the folder, delete the damaged files yourself, then try again."
            }])
            .no("Cancel", Msg::Close)
            .yes(format!("Go on without {them}"), Msg::RemoveSkippingDamaged);
        q.warn = Some(if folders > 0 {
            "Everything in a folder left out stays out. Its encrypted files are kept.".into()
        } else {
            q = q.gone_for_good();
            format!("If you go on without {them}, {gone} gone for good.")
        });
        q.error = self.ask_error();
        q.help = self.close_help();
        if self.busy {
            q.at_work("Restoring your files");
            q.detail = COPYING.into();
        }
        q
    }

    /// "Close … first", with a way to do it from here.
    fn close_help(&self) -> Option<Choice> {
        if self.close_pids.is_empty() || !self.error.starts_with("Close ") {
            return None;
        }
        Choice::new(
            if self.close_pids.len() == 1 {
                "Close it for me"
            } else {
                "Close for me"
            },
            Msg::CloseUsers,
        )
    }

    /// What of removing encryption is done, when it stopped halfway.
    fn halfway(&self, left: &[String]) -> Option<String> {
        if self.ask.restored.is_empty() || left.is_empty() {
            return None;
        }
        let are = |names: &[String]| if names.len() == 1 { "is" } else { "are" };
        let done = &self.ask.restored;
        Some(format!(
            "{} {} back to normal. {} {} still encrypted.",
            super::list(done),
            are(done),
            super::list(left),
            are(left)
        ))
    }

    pub(super) fn ask_remove(&self, name: &str, folders: &[PathBuf]) -> Question {
        if let Some(damaged) = &self.remove_damaged {
            return self.ask_damaged(damaged);
        }
        let names = super::once(folders.iter().map(|f| self.folder_display_name(f)));
        let many = names.len() > 1;
        // Nothing encrypted is left after it.
        let last = !self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| !folders.contains(d) && vault::managed(&self.p, d));
        let halfway = self.halfway(&names);
        let detail = halfway.clone().unwrap_or_else(|| {
            if many {
                "Their files go back to normal, unencrypted, in the same places. Close what’s using them first."
            } else {
                "Its files go back to normal, unencrypted, in the same place. Close what’s using it first."
            }
            .into()
        });
        // What's done already isn't in the name any more.
        let name = match (&halfway, names.as_slice()) {
            (None, _) => name.to_string(),
            (_, few @ ([_] | [_, _])) => super::list(few),
            (_, all) => format!("{} items", all.len()),
        };
        let mut q = Question::new(
            "remove",
            Sign::Open,
            format!("Remove encryption from {name}?"),
            detail,
        )
        .part(Part::Paths(
            Sign::Folder,
            folders.iter().map(|f| self.short(f)).collect(),
        ))
        .part(Part::Field(Typed::Password))
        .more(&["Every copy is checked before its encrypted files are deleted. It can’t be stopped once it starts."])
        .no("Cancel", Msg::Close)
        .yes(
            if halfway.is_some() {
                "Try again"
            } else {
                "Remove encryption"
            },
            Msg::Confirm,
        );
        if last {
            if let Some(line) = self.by_unlock(
                "Phone and face unlock turn off.",
                "Phone unlock turns off.",
                "Face unlock turns off.",
            ) {
                q.parts.push(Part::Note(Some(Sign::Again), line));
            }
        } else {
            if self.phone_enrolled {
                q.parts.push(Part::Note(
                    Some(Sign::Phone),
                    "You’ll need to pair your phone again.".into(),
                ));
            }
            q = q.more(&[if many {
                "Your other items stay encrypted. These are done one at a time."
            } else {
                "Your other items stay encrypted."
            }]);
        }
        q = q.more(&[TRASH, "A backup you kept from setup isn’t touched."]);
        q.error = self.ask_error();
        q.help = self.close_help();
        if self.busy {
            q.at_work("Restoring your files");
            q.detail = COPYING.into();
        }
        q
    }

    pub(super) fn ask_remove_all(&self) -> Question {
        if let Some(damaged) = &self.remove_damaged {
            return self.ask_damaged(damaged);
        }
        let names: Vec<String> = self
            .protected_items()
            .into_iter()
            .map(|(_, name, _)| name)
            .collect();
        let halfway = self.halfway(&names);
        let detail = halfway.clone().unwrap_or_else(|| match names.as_slice() {
            [one] => format!("{one} goes back to normal, unencrypted files in its usual place. Close what’s using it first."),
            [] => "Your folder list is cleared.".into(),
            all => format!("All {} go back to normal, unencrypted files in their usual places. Close what’s using them first.", all.len()),
        });
        let one = names.len() == 1;
        let mut q = Question::new("all", Sign::Open, "Remove all encryption?", detail)
            .part(Part::Field(Typed::Password))
            .more(&[
                if one {
                    "The copy is checked before its encrypted files are deleted."
                } else {
                    "They’re done one at a time. Each copy is checked before its encrypted files are deleted."
                },
                "There must be room for a normal copy. It can’t be stopped once it starts.",
                TRASH,
                if self.face_enrolled {
                    "A backup you kept from setup isn’t touched, and your face stays saved."
                } else {
                    "A backup you kept from setup isn’t touched."
                },
            ])
            .no("Cancel", Msg::Close)
            .yes(
                if halfway.is_some() {
                    "Try again"
                } else {
                    "Remove all"
                },
                Msg::Confirm,
            );
        let line = if halfway.is_some() && self.ask.had_phone && !self.phone_enrolled {
            Some(if self.face_enrolled {
                "Phone unlock is off now. Face unlock turns off at the end.".to_string()
            } else {
                "Phone unlock is off now.".into()
            })
        } else {
            self.by_unlock(
                "Phone and face unlock turn off.",
                "Phone unlock turns off.",
                "Face unlock turns off.",
            )
        };
        if let Some(line) = line {
            q.parts.push(Part::Note(Some(Sign::Again), line));
        }
        q.error = self.ask_error();
        q.help = self.close_help();
        if self.busy {
            q.at_work("Restoring your files");
            q.detail = COPYING.into();
        }
        q
    }

    pub(super) fn ask_delete_backup(&self, folder: &Path) -> Question {
        let name = self.folder_display_name(folder);
        let detail = if self.is_unfinished(folder) {
            "Sauron made it before encrypting, which didn’t finish. It’s only deleted if your folder has everything that’s in it."
        } else {
            "It’s the unencrypted one from setup. Your encrypted folder stays. Unlock that folder first and check all your files are in it."
        };
        let mut q = Question::new(
            "copy",
            Sign::Disk,
            format!("Delete the backup of {name}?"),
            detail,
        )
        .lit(Light::Rose)
        .gone_for_good()
        .more(&[
            "Files deleted from a shared disk can sometimes still be recovered.",
            "Copies made before you encrypted may stay in your school’s server backups.",
        ])
        .no("Cancel", Msg::Close)
        .yes("Delete", Msg::Confirm);
        // The backup's own place, never the folder's.
        let backup = self.backups.iter().find(|(dir, _)| dir == folder);
        let backup = backup
            .map(|(_, at)| at.clone())
            .or_else(|| vault::retained_backup(&self.p, folder));
        if let Some(at) = backup {
            q.parts
                .push(Part::Paths(Sign::Folder, vec![self.short(&at)]));
        }
        q.parts.extend(self.password_part());
        q.warn = Some("The copy is deleted for good.".into());
        q.error = if self.error.contains("doesn't have everything") {
            Some(format!(
                "Not deleted: {name} doesn’t have everything that’s in this backup."
            ))
        } else {
            self.ask_error()
        };
        if self.busy {
            q.at_work("Deleting the backup");
        }
        q
    }
}

impl Line {
    /// A step to do, by its number.
    pub(super) fn step(n: u8, title: &str, detail: &str) -> Self {
        Self {
            dot: None,
            mark: Mark::Number(n),
            title: title.into(),
            detail: detail.into(),
            end: End::Nothing,
            red: false,
        }
    }
}
