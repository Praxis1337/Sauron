//! Unlocking and locking, and what is in the way of either.

use super::{list, once, Choice, End, Light, Line, Part, Question, Sign, Typed};
use super::{App, AskMsg, Msg};
use crate::app::{
    vault_state::{browser_itself, browser_own, browser_title, path_label},
    UnlockHow,
};
use sauron::{browsers::Browser, vault, vault::Mode};
use std::path::{Path, PathBuf};

const SAVE_FIRST: &str = "Save your work first: what isn’t saved may be lost.";
const STUCK: &str = "It didn’t close. Close it yourself, or try again.";

impl App {
    /// The browser whose data `folder` is.
    fn browser_of(&self, folder: &Path) -> Option<&'static Browser> {
        sauron::browsers::for_profile(&self.p.home_dir, folder)
    }

    pub(super) fn ask_unlock(&self) -> Question {
        let one = self.unlock_only.as_ref().map(|(name, _)| name.clone());
        let waiting = self.pending_browser.as_ref().and_then(|(id, _)| {
            let b = sauron::browsers::BROWSERS.iter().find(|b| b.id == *id)?;
            Some(browser_title(b))
        });
        let opens = one.as_deref().filter(|name| waiting == Some(name));
        if let Some(path) = vault::occupied_path(&self.error).filter(|_| !self.busy) {
            return self.ask_in_the_way(&path, one.is_none());
        }
        if self.error == vault::face::PASSWORD_NOT_SAVED && !self.busy {
            return Question::new(
                "unlock:half",
                Sign::Face,
                "Face unlock isn’t finished",
                "Your face is saved, but not your folder password. Finish the setup and type it once.",
            )
            .lit(Light::Amber)
            .no("Use password", Msg::FaceUsePassword)
            .yes("Finish setup", Msg::FinishFaceSetup);
        }
        if self.error == vault::face::FACE_CHANGED && !self.busy {
            let mut q = Question::new(
                "unlock:changed",
                Sign::Face,
                "Your saved face was changed",
                if one.is_some() || self.something_open() {
                    "Sauron didn’t change it, so face unlock is now off. This is still locked: open it with your password."
                } else {
                    "Sauron didn’t change it, so face unlock is now off. Your folders are still locked: open them with your password."
                },
            )
            .lit(Light::Amber)
            .no("Not now", Msg::Close)
            .yes("Use password", Msg::FaceUsePassword);
            q.more = self.about_the_change();
            return q;
        }
        let keyring = self.error == vault::face::KEYRING_LOCKED;
        let paused = self.face_paused();
        let detail = if keyring {
            "Face unlock can’t help now: this computer’s password store is locked. Your folder password still works.".into()
        } else if paused {
            "Face unlock is paused after 5 failed tries. Your folder password turns it back on."
                .into()
        } else if self.face_changed.is_some() {
            "Face unlock is off: your saved face was changed. Your folder password still works."
                .into()
        } else if self.face_enrolled && !self.camera_on && self.camera_hidden {
            "Your camera is covered. Open it to use your face.".into()
        } else if self.face_enrolled && !self.camera_on {
            "Your camera is off. Turn it on with its key or switch to use your face.".into()
        } else if let Some(name) = opens {
            format!("{name} opens right after. The others stay as they are.")
        } else if one.is_some() {
            "Only this one opens. The others stay as they are.".into()
        } else {
            "Your folder password opens all of them.".to_string()
        };
        let title = match &one {
            Some(name) => format!("Unlock {name}"),
            None => "Unlock your folders".into(),
        };
        let mut q = Question::new("unlock", Sign::Open, title, detail)
            .part(Part::Field(Typed::Password))
            .no(if one.is_some() { "Cancel" } else { "Not now" }, Msg::Close)
            .yes("Unlock", Msg::Confirm);
        q.link = if keyring {
            Choice::new("Fix face unlock…", Msg::ResetKeyringPrompt)
        } else {
            Choice::new("Forgot password?", Msg::ErasePrompt)
        };
        if self.face_enrolled && !paused && !keyring {
            q = q.mid("Use face", Msg::FaceUnlock);
            if !self.camera_on {
                q.mid.as_mut().unwrap().msg = None;
            }
        }
        if !keyring && !paused && self.error != vault::face::CAMERA_OFF {
            q.error = self.ask_error();
        }
        if self.password_can_wait() {
            // The camera given up for the password is still stopping: it
            // can be typed, and sent, meanwhile.
            let send = q.yes.clone();
            if self.confirm_waiting {
                q.at_work("Stopping the camera");
            } else {
                q.hold();
                q.yes = send;
            }
        } else if self.busy {
            let opening = match one {
                Some(name) => format!("Opening {name}"),
                None => "Opening your folders".into(),
            };
            if self.unlock_pending_how == Some(UnlockHow::Phone) {
                q.sign = Sign::Phone;
                q.detail = format!("{opening}.");
                q.at_work("Approved");
                q = q.lit(Light::Green);
            } else {
                q.at_work(opening);
            }
        }
        q
    }

    /// A locked folder has files in it, so it can't be unlocked.
    fn ask_in_the_way(&self, path: &Path, all: bool) -> Question {
        let name = self.folder_display_name(path);
        let so = if all {
            "none of your folders opened"
        } else {
            "it can’t be unlocked"
        };
        let mut q = Question::new(
            if all { "unlock:stop" } else { "unlock:files" },
            Sign::Folder,
            "Files are in the way",
            format!("They appeared in {name} while it was locked, so {so}. Move them out, or delete them."),
        )
        .lit(Light::Amber)
        .part(Part::Paths(Sign::Folder, vec![self.short(path)]))
        .no("Cancel", Msg::Close)
        .mid("Show in Files", Msg::OpenFolder(path.to_owned()))
        .yes("Try again", Msg::Ask(AskMsg::Retry));
        q.link = Choice::new("Delete them…", Msg::ClearFolderAsk(path.to_owned()));
        q
    }

    /// Who keeps everything from locking, by name: a browser for its own
    /// data, a program anywhere else.
    pub(in crate::app) fn in_use_names(
        &self,
        busy: &[(PathBuf, Vec<(u32, String)>)],
    ) -> Vec<String> {
        once(busy.iter().flat_map(|(folder, users)| {
            let programs = self.programs_in(folder, users).into_iter();
            programs.map(|(name, _)| name)
        }))
    }

    /// The programs using `folder`, each once, and whether it's the browser
    /// whose data that is. Whatever else uses its data is named too: it's
    /// asked to close as well.
    fn programs_in(&self, folder: &Path, users: &[(u32, String)]) -> Vec<(String, bool)> {
        let running = self.browser_of(folder).filter(|b| browser_itself(b, users));
        let others = users
            .iter()
            .filter(|(_, name)| running.is_none_or(|b| !browser_own(b, name)));
        let itself = running.map(|b| (browser_title(b).to_string(), true));
        let others = once(others.map(|(_, name)| name.clone()));
        itself
            .into_iter()
            .chain(others.into_iter().map(|name| (name, false)))
            .collect()
    }

    pub(super) fn ask_lock_all(&self) -> Question {
        let names = self.in_use_names(&self.ask.users);
        let one = names.len() == 1;
        let mut rows: Vec<Line> = Vec::new();
        for (folder, users) in &self.ask.users {
            for (name, own) in self.programs_in(folder, users) {
                let (sign, place) = match self.browser_of(folder) {
                    Some(_) if own => (Sign::Globe, "Its own data".to_string()),
                    Some(b) => (Sign::App, format!("{}’s data", browser_title(b))),
                    None => (Sign::App, self.short(folder)),
                };
                match rows.iter_mut().find(|r| r.title == name) {
                    Some(row) if row.detail != place => {
                        row.detail = format!("{}, {place}", row.detail);
                    }
                    Some(_) => (),
                    None => rows.push(Line::new(sign, name, place, End::Nothing)),
                }
            }
        }
        if self.lock_busy_closing.is_some() {
            return self
                .ask_closing(
                    "lock:closing",
                    Sign::App,
                    format!("Closing {}", list(&names)),
                    if one {
                        "Your folders lock as soon as it’s closed."
                    } else {
                        "Your folders lock as soon as they’re closed."
                    },
                )
                .part(Part::Lines(rows));
        }
        let stuck = self.ask.stuck;
        let title = match (stuck, one) {
            (true, true) => format!("{} is still open", names[0]),
            (true, false) => format!("{} are still open", list(&names)),
            (false, true) => format!("Close {} to lock", names[0]),
            (false, false) => "Close these to lock".into(),
        };
        let has = if one { "It has" } else { "They have" };
        let mut q = Question::new(
            "lock",
            Sign::App,
            title,
            format!("{has} files open in your folders. {SAVE_FIRST}"),
        )
        .lit(Light::Amber)
        .part(Part::Lines(rows))
        .no("Cancel", Msg::Close)
        .yes(
            if one {
                "Close it and lock"
            } else {
                "Close them and lock"
            },
            Msg::Confirm,
        );
        if stuck {
            q.error = Some(if one {
                STUCK.into()
            } else {
                "They didn’t close. Close them yourself, or try again.".into()
            });
        }
        q
    }

    /// Waiting for programs to close; it can be left at any time.
    fn ask_closing(&self, page: &'static str, sign: Sign, title: String, detail: &str) -> Question {
        let mut q = Question::new(page, sign, title, detail)
            .lit(Light::Amber)
            .no("Stop waiting", Msg::Close);
        q.working = true;
        q
    }

    pub(super) fn ask_lock_busy(&self, name: &str, folders: &[PathBuf]) -> Question {
        let users = &self.lock_busy_users;
        let browser = folders.first().and_then(|f| self.browser_of(f));
        let running = browser.filter(|b| browser_itself(b, users));
        // Besides the browser itself, when it runs.
        let programs = once(
            users
                .iter()
                .filter(|(_, n)| running.is_none_or(|b| !browser_own(b, n)))
                .map(|(_, n)| n.clone()),
        );
        let one = programs.len() + usize::from(running.is_some()) <= 1;
        let sign = match (running, browser) {
            (Some(_), _) => Sign::Globe,
            (None, Some(_)) => Sign::App,
            (None, None) => Sign::Folder,
        };
        let who = match running {
            Some(_) => list(&[&[name.to_string()], &programs[..]].concat()),
            None => list(&programs),
        };
        if self.lock_busy_closing.is_some() {
            let what = if browser.is_some() {
                "Its data locks".to_string()
            } else {
                format!("{name} locks")
            };
            let (closed, it) = if one {
                ("it’s", "it")
            } else {
                ("they’re", "them")
            };
            return self
                .ask_closing(
                    "busy:closing",
                    sign,
                    format!("Closing {who}"),
                    &format!("{what} as soon as {closed} closed."),
                )
                .part(Part::Note(
                    None,
                    format!("Or close {it} yourself: Sauron locks it right after."),
                ));
        }
        if running.is_some() && one {
            let mut q = Question::new(
                "busy",
                sign,
                format!("{name} is still open"),
                "Close it to lock its data. Anything you haven’t saved in it, like a form or a download, may be lost.",
            )
            .lit(Light::Amber)
            .no("Cancel", Msg::Close)
            .yes(format!("Close {name} and lock"), Msg::Confirm);
            if self.ask.stuck {
                q.error = Some(format!(
                    "{name} didn’t close. Close it yourself, or try again."
                ));
            }
            q.parts.push(Part::Note(
                None,
                "Or close it yourself: Sauron locks it right after.".into(),
            ));
            return q;
        }
        let itself = running.map(|_| {
            let own = "The browser itself".to_string();
            Line::new(Sign::Globe, name.to_string(), own, End::Nothing)
        });
        let rows = itself
            .into_iter()
            .chain(programs.iter().map(|program| {
                let n = users.iter().filter(|(_, name)| name == program).count();
                let many = if n == 1 {
                    "1 process".to_string()
                } else {
                    format!("{n} processes")
                };
                Line::new(Sign::App, program.clone(), many, End::Nothing)
            }))
            .collect();
        let (title, detail) = match (browser, one) {
            (Some(_), _) if running.is_some() => (
                format!("{name} is still open"),
                format!("These have its files open. {SAVE_FIRST}"),
            ),
            (Some(_), true) => (
                format!("{name}’s data is in use"),
                format!("{name} is closed, but this has its files open. {SAVE_FIRST}"),
            ),
            (Some(_), false) => (
                format!("{name}’s data is in use"),
                format!("{name} is closed, but these have its files open. {SAVE_FIRST}"),
            ),
            (None, true) => (
                format!("{name} is in use"),
                format!("This has files open in it. {SAVE_FIRST}"),
            ),
            (None, false) => (
                format!("{name} is in use"),
                format!("These have files open in it. {SAVE_FIRST}"),
            ),
        };
        let (them, yes) = if one {
            ("it", "Close it and lock")
        } else {
            ("them", "Close them and lock")
        };
        let mut q = Question::new("busy:programs", sign, title, detail)
            .lit(Light::Amber)
            .part(Part::Lines(rows))
            .no("Cancel", Msg::Close)
            .yes(yes, Msg::Confirm);
        if self.ask.stuck {
            q.error = Some(if one {
                STUCK.into()
            } else {
                "They didn’t close. Close them yourself, or try again.".into()
            });
        }
        q.parts.push(Part::Note(
            None,
            format!("Or close {them} yourself: Sauron locks it right after."),
        ));
        q
    }

    pub(super) fn ask_start_fresh(&self, name: &str, folders: &[PathBuf]) -> Question {
        // Put back from the trash meanwhile: there's nothing to reset.
        if !self.busy && folders.iter().all(|f| vault::managed(&self.p, f)) {
            return Question::new(
                "fresh:back",
                Sign::Folder,
                format!("{name}’s files are back"),
                "Its encrypted files are in place again, so there’s nothing to reset. Unlock it instead.",
            )
            .no("Close", Msg::Close)
            .yes(
                format!("Unlock {name}"),
                Msg::UnlockItem(name.into(), folders.to_vec(), UnlockHow::Password),
            );
        }
        let mut q = Question::new(
            "fresh",
            Sign::Gone,
            format!("{name}’s encrypted files are gone"),
            format!("If they’re in your Trash, cancel and put them back first. Or start fresh: {name} will be empty, and not encrypted until you protect it again."),
        )
        .lit(Light::Amber)
        .more(&[
            "They were deleted from Sauron’s vault folder, so there’s nothing left to unlock.",
            "Starting fresh deletes nothing, and your other items aren’t affected.",
        ])
        .no("Cancel", Msg::Close)
        .yes("Start fresh", Msg::Confirm);
        q.error = self.ask_error();
        if self.busy {
            q.at_work(format!("Resetting {name}"));
        }
        q
    }

    pub(super) fn ask_elsewhere(&self, id: &str, args: &[String], host: &str) -> Question {
        let name = sauron::browsers::BROWSERS
            .iter()
            .find(|b| b.id == id)
            .map_or("This browser", browser_title);
        Question::new(
            "away",
            Sign::Screen,
            format!("{name} may be open on {host}"),
            "If it is, opening it here too can damage its data. Close it there first.",
        )
        .lit(Light::Amber)
        .more(&[
            &format!(
                "{name} leaves a note saying which computer uses its data, and it names {host}."
            ),
            "If you’re sure it’s closed there, opening it here is safe.",
            &format!("If you cancel, {name}’s data stays unlocked until you lock it."),
        ])
        .no("Cancel", Msg::Close)
        .yes(
            "Open anyway",
            Msg::OpenBrowserAnyway(id.into(), args.to_vec()),
        )
    }

    pub(super) fn ask_clear(&self, path: &Path, count: usize) -> Question {
        let name = self.folder_display_name(path);
        let detail = if count == 1 {
            "This appeared while it was locked and isn’t encrypted, so it may be the only copy. Your encrypted files stay safe."
        } else {
            "These appeared while it was locked and aren’t encrypted, so they may be the only copies. Your encrypted files stay safe."
        };
        let mut q = Question::new(
            "clear",
            Sign::Trash,
            format!("Delete what’s in {name}?"),
            detail,
        )
        .lit(Light::Rose)
        .gone_for_good()
        .part(Part::Paths(Sign::Folder, vec![self.short(path)]))
        .part(Part::Field(Typed::Password))
        .more(&[
            "Sauron checks the folder again before it deletes anything.",
            "Usually a program started too early and wrote there. A folder inside counts as one item.",
            &format!("{name} unlocks by itself right after."),
        ])
        .no("Cancel", Msg::Close)
        .yes("Delete", Msg::Confirm);
        q.warn = Some(match count {
            0 => "Everything inside will be deleted for good.".into(),
            1 => "1 item will be deleted for good.".into(),
            n => format!("{n} items will be deleted for good."),
        });
        q.error = self.ask_error();
        if self.busy {
            q.at_work("Deleting");
        }
        q
    }

    pub(super) fn ask_erase(&self) -> Question {
        let open = once(
            self.open_dirs
                .union(&self.moved_open)
                .map(|f| self.folder_display_name(f)),
        );
        if !open.is_empty() && !self.busy {
            let one = open.len() == 1;
            let copy = "Copy what you want to keep to a normal folder first, then come back.";
            let (title, detail) = if one {
                (
                    format!("Lock {} first", open[0]),
                    format!("It’s unlocked, and may not open again once locked. {copy}"),
                )
            } else {
                let who = if open.len() > 3 {
                    format!("{} of them", open.len())
                } else {
                    list(&open)
                };
                (
                    "Lock your folders first".into(),
                    format!("{who} are unlocked, and may not open again once locked. {copy}"),
                )
            };
            return Question::new("erase:open", Sign::Open, title, detail)
                .lit(Light::Amber)
                .no("Cancel", Msg::Close)
                .yes(
                    if one {
                        "Show it in the Vault"
                    } else {
                        "Show them in the Vault"
                    },
                    Msg::Ask(AskMsg::ToVault),
                );
        }
        let still = self
            .by_unlock(
                " If your face or phone still opens them, copy your files out first.",
                " If your phone still opens them, copy your files out first.",
                " If your face still opens them, copy your files out first.",
            )
            .unwrap_or_default();
        let forgotten = self
            .by_unlock(
                " The saved face unlock password and your paired phone are forgotten. Your face stays saved.",
                " Your paired phone is forgotten.",
                " The saved face unlock password is forgotten. Your face stays saved.",
            );
        let mut q = Question::new(
            "erase",
            Sign::Stop,
            "Erase the whole vault?",
            format!("Every protected folder and browser ends up empty.{still}"),
        )
        .gone_for_good()
        .part(Part::Field(Typed::Word))
        .more(&[
            "Only do this if you forgot your password. If you know it, choose Remove all encryption in Settings instead: it keeps your files.",
            "The folders stay, empty, and you can use them again. A backup you kept from setup isn’t touched.",
        ])
        .no("Cancel", Msg::Close)
        .yes("Erase", Msg::Confirm);
        if let Some(line) = forgotten {
            q.more.push(line.trim().into());
        }
        q.warn = Some("Nobody can get these files back, not even with the password.".into());
        q.error = self.ask_error();
        if self.erase_confirm.trim() != "ERASE" {
            q.not_yet();
        }
        if self.busy {
            q.at_work("Erasing");
        }
        q
    }

    pub(super) fn ask_risky(&self, path: &Path, warnings: &[String]) -> Question {
        let name = path_label(path);
        let apps = warnings.iter().any(|w| w.contains("apps or desktop"));
        let hidden = warnings.iter().any(|w| w.contains("hidden configuration"));
        let detail = match (apps, hidden) {
            (true, false) => "It may hold apps or shortcuts. They can stop showing or opening until you unlock it.".to_string(),
            (true, true) => "It holds apps, and it’s a hidden settings folder. Those apps, and tools that use it, can stop working until you unlock it.".into(),
            (false, true) => "It’s a hidden settings folder. While it’s locked, tools that use it, like ssh, git or gpg, stop working.".into(),
            (false, false) => warnings.join(" "),
        };
        Question::new("risky", Sign::Folder, format!("Add {name} anyway?"), detail)
            .lit(Light::Amber)
            .part(Part::Paths(Sign::Folder, vec![self.short(path)]))
            .part(Part::Note(
                None,
                "Nothing is encrypted yet. You can still take it off the list.".into(),
            ))
            .no("Back", Msg::SkipAddFolder)
            .yes("Add anyway", Msg::ConfirmAddFolder(path.to_owned()))
    }

    /// The unlock sheet's mode, when it is open.
    pub(in crate::app) fn unlock_mode(&self) -> Option<Mode> {
        match self.modal {
            Some(super::Modal::Pass(mode)) if mode.decrypting() => Some(mode),
            _ => None,
        }
    }
}
