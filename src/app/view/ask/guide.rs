//! Protecting browsers and folders: what it is, what to protect, whether
//! there's room, the password, the work, and how it went.

use super::{list, Choice, End, Light, Line, Mark, Part, Question, Sign, Typed};
use super::{App, AskMsg, Msg};
use crate::app::{view::widgets::tilde_path, Guide};
use sauron::vault::{self, Mode, SpacePlan};

const DOTS: u8 = 4;

impl App {
    pub(super) fn ask_guide(&self, step: Guide) -> Question {
        match step {
            Guide::Intro => guide_intro(),
            Guide::Choose => self.ask_what(),
            Guide::Check => self.ask_space(),
            Guide::Password => self.ask_guide_password(),
            Guide::Working => {
                let names = self.guide_names();
                let them = if names.len() > 1 { "them" } else { "it" };
                let mut q = Question::setup(
                    "guide:work",
                    (DOTS, DOTS),
                    Sign::Lock,
                    format!("Protecting {}", list(&names)),
                    format!(
                        "Copying, then checking every byte. Don’t open {them} until this finishes."
                    ),
                )
                .soft(8);
                q.working = true;
                q
            }
            Guide::Done => self.ask_protected(),
        }
    }

    /// The browsers here, and folders chosen by hand.
    fn ask_what(&self) -> Question {
        // Locked folders don't stop browsers being added beside them; only
        // an old-style vault does.
        let old = self.legacy_vault;
        let free = !self.busy && !old;
        let mut rows = Vec::new();
        for info in &self.browsers {
            let id = info.browser.id;
            let picked = self.guide_picked.contains(id);
            let (says, usable) = match (&info.folders[..], info.size) {
                ([_, ..], _) if !info.whole => (
                    "Partly protected by hand. Remove that encryption first.".into(),
                    false,
                ),
                ([_, ..], _) => ("Already protected".into(), false),
                ([], Some(bytes)) => (super::room((bytes >> 20).max(1)), free),
                ([], None) => ("Open it once first".into(), false),
            };
            let end = if usable {
                End::Switch(picked, id.into(), Msg::GuidePick(id, !picked))
            } else {
                End::Nothing
            };
            let mut row = Line::new(Sign::Globe, info.browser.name, says, end);
            row.mark = match &info.icon {
                Some(file) => Mark::Icon(file.clone()),
                None if usable => Mark::Sign(Sign::Globe),
                None => Mark::Faint(Sign::Globe),
            };
            rows.push(row);
        }
        for (i, folder) in self.guide_folders.iter().enumerate() {
            let name = folder.file_name().map_or_else(
                || folder.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let end = if self.busy {
                End::Nothing
            } else {
                End::Drop(Msg::GuideDropFolder(i))
            };
            let at = tilde_path(&self.p.home_dir, folder);
            rows.push(Line::new(Sign::Folder, name, at, end));
        }
        let choose = Choice {
            name: "Choose…".into(),
            msg: (free && !self.choosing_folder).then_some(Msg::GuideChooseFolder),
        };
        // A path typed by hand takes its place, a click away.
        if !self.ask.more {
            rows.push(Line::new(
                Sign::Folder,
                "A folder",
                "Any folder in your home",
                End::Button(choose),
            ));
        }
        let mut q = Question::about(
            "guide:choose",
            DOTS,
            "What should Sauron protect?",
            Vec::new(),
        );
        q.dots = Some((1, DOTS));
        q.parts = vec![Part::Lines(rows)];
        if self.ask.more {
            q = q.part(Part::Field(Typed::Path));
        }
        q.link = Some(Choice {
            name: if self.ask.more {
                "Choose a folder"
            } else {
                "Type a path"
            }
            .into(),
            msg: Some(Msg::Ask(AskMsg::More)),
        });
        q.error = self.ask_error();
        if old {
            q = q.part(Part::Note(
                Some(Sign::Lock),
                "An older vault is still locked. Unlock it first, so it moves over, then start this setup again.".into(),
            ));
            q.help = Choice::new("Unlock folders", Msg::Open(Mode::Decrypt));
        }
        q = q.no("Back", Msg::GuideBack).yes("Continue", Msg::GuideNext);
        if self.busy {
            q.hold();
        } else if old
            || self.choosing_folder
            || (self.guide_picked.is_empty() && self.guide_folders.is_empty())
        {
            q.not_yet();
        }
        q
    }

    /// Room for it all, and nothing using it.
    fn ask_space(&self) -> Question {
        let page = |sign, title: String, detail: String| {
            Question::setup("guide:check", (2, DOTS), sign, title, detail)
                .no("Back", Msg::GuideBack)
        };
        let Some(plan) = &self.guide_plan else {
            let mut q = page(
                Sign::Disk,
                "Checking the space".into(),
                "At home, and on this computer’s local disk.".into(),
            )
            .soft(8)
            .yes("Continue", Msg::GuideNext);
            q.working = true;
            q.not_yet();
            return q;
        };
        let bare = matches!(plan, Err(e) if e == vault::NO_BACKUP);
        if let Err(e) = plan {
            if !bare {
                let (title, detail) = if e == vault::NO_SPACE {
                    (
                        "There’s no space to do this",
                        "Neither your home folder nor this computer’s disk has room. Free some space, then come back.".into(),
                    )
                } else if e.is_empty() {
                    (
                        "Can’t go on",
                        "Something went wrong while checking. Go back and try again.".into(),
                    )
                } else {
                    ("Can’t go on", super::plain(e, &self.p.home_dir))
                };
                return page(Sign::Stop, title.into(), detail).lit(Light::Amber);
            }
        }
        let open: Vec<String> = self
            .guide_open
            .iter()
            .filter_map(|(id, _)| sauron::browsers::BROWSERS.iter().find(|b| b.id == *id))
            .map(|b| b.name.to_owned())
            .collect();
        if !open.is_empty() {
            let names = list(&open);
            let (they, their, them) = if open.len() > 1 {
                ("They’re", "their", "them".to_owned())
            } else {
                ("It’s", "its", names.clone())
            };
            let mut q = page(
                Sign::Globe,
                format!("Close {names} first"),
                format!("{they} running, and {their} files can’t change while Sauron copies them."),
            )
            .lit(Light::Amber)
            .yes(format!("Close {them}"), Msg::GuideCloseBrowsers);
            // Once is enough while they close.
            if self.error.starts_with("Closing") {
                q.at_work(format!("Closing {names}"));
                q = q.no("Back", Msg::GuideBack);
            }
            return q;
        }
        let kept = self.p.local_disk.join("sauron-backups");
        let mut q = match plan {
            Ok(SpacePlan::BackupAfter) => page(
                Sign::Disk,
                "There’s room for everything".into(),
                "Your originals become a backup on this computer’s disk. The school can read or clear it, so save it somewhere safe, then delete it.".into(),
            ),
            Ok(SpacePlan::MoveFirst) => page(
                Sign::Disk,
                "Your home folder is short of space".into(),
                "So the files move to this computer’s disk first, and stay there as your backup. The school can read or clear it: save it somewhere safe.".into(),
            ),
            Ok(SpacePlan::NoBackup) | Err(_) => page(
                Sign::Stop,
                "No room for a backup".into(),
                "Your originals are deleted once the encrypted copy is checked. They can’t be brought back.".into(),
            )
            .lit(Light::Amber),
        };
        if !matches!(plan, Ok(SpacePlan::NoBackup) | Err(_)) {
            q.facts = vec![("Your backup goes to".into(), kept.display().to_string())];
            q.more = vec!["Sauron reminds you of it until it’s gone.".into()];
        }
        q = q.yes("Continue", Msg::GuideNext);
        if bare {
            q = q.part(Part::Field(Typed::Delete));
            if self.erase_confirm.trim() != "DELETE" {
                q.not_yet();
            }
        }
        q.error = self.ask_error();
        if self.busy {
            q.hold();
        }
        q
    }

    fn ask_guide_password(&self) -> Question {
        let first = !self.has_encrypted_folders();
        let (title, detail) = if first {
            (
                "Choose a folder password",
                "You’ll use it to open what’s protected. Pick one you’ll remember.",
            )
        } else {
            (
                "Your folder password",
                "The one you already use for your encrypted folders.",
            )
        };
        let mut q = Question::setup("guide:password", (3, DOTS), Sign::Key, title, detail);
        q.parts = if first {
            vec![Part::Field(Typed::New), Part::Field(Typed::NewAgain)]
        } else {
            vec![Part::Field(Typed::Password)]
        };
        q.error = self.ask_error();
        q = q.no("Back", Msg::GuideBack).yes("Protect", Msg::GuideNext);
        if self.busy {
            q.hold();
        }
        q
    }

    fn ask_protected(&self) -> Question {
        let names = self.guide_names();
        let browsers: Vec<String> = self.guide_browsers().map(|b| b.name.to_owned()).collect();
        let folders = !self.guide_folders.is_empty();
        let (are, them) = if names.len() > 1 {
            ("are", "them")
        } else {
            ("is", "it")
        };
        // Browsers lock by themselves; a folder stays open until told.
        let detail = match (&browsers[..], folders) {
            ([], _) if names.len() > 1 => {
                "They’re open now. Lock them in the Vault when you’re done.".to_owned()
            }
            ([], _) => "It’s open now. Lock it in the Vault when you’re done.".to_owned(),
            ([one], true) => format!("Open them as usual. {one} locks again when you close it, and you lock folders in the Vault."),
            (_, true) => "Open them as usual. A browser locks again when you close it, and you lock folders in the Vault.".to_owned(),
            ([one], false) => format!("Open {them} as usual. {one} locks again when you close it."),
            _ => "Open them as usual. Each locks again when you close it.".to_owned(),
        };
        let mut q = Question::setup(
            "guide:done",
            (DOTS, DOTS),
            Sign::Lock,
            format!("{} {are} protected", list(&names)),
            detail,
        )
        .blooms()
        .yes("Done", Msg::Close);
        if self.ask.had_phone && !self.phone_enrolled {
            q = q
                .part(Part::Note(
                    Some(Sign::Phone),
                    "What’s protected has changed, so pair your phone again.".into(),
                ))
                .mid("Pair phone", Msg::PhoneSetup);
        }
        // What became of the originals, once for all of them; anything else
        // is said as it came.
        let (mut kept, mut deleted) = (false, Vec::new());
        for note in &self.guide_notes {
            let copy = note
                .strip_prefix("An unencrypted backup of ")
                .and_then(|rest| rest.split_once(". It's only on this computer"))
                .and_then(|(where_, _)| where_.split_once(" is at "));
            if let Some((of, at)) = copy {
                let of = std::path::Path::new(of);
                q.facts.push((
                    format!("Backup of {}", tilde_path(&self.p.home_dir, of)),
                    at.to_owned(),
                ));
                q.more_name = "Details";
                kept = true;
            } else if let Some((of, _)) = note.split_once(" is encrypted. As you chose, ") {
                deleted.push(tilde_path(&self.p.home_dir, std::path::Path::new(of)));
            } else if !note.contains("pair your phone again") {
                q = q.part(Part::Note(None, note.replace('\'', "’")));
            }
        }
        let mut say = |says: String| {
            q.parts.push(Part::Note(Some(Sign::Disk), says));
        };
        if kept {
            say("Your backup is on this computer. Move it somewhere safe.".into());
        }
        // Some were kept, some weren't: which.
        if kept && !deleted.is_empty() {
            say(format!("There’s no backup of {}.", list(&deleted)));
        } else if !deleted.is_empty() {
            say("As you chose, there’s no backup of your originals.".into());
        }
        q
    }
}

fn guide_intro() -> Question {
    Question::about(
        "guide:intro",
        DOTS,
        "Protect browsers and folders",
        vec![
            (
                Sign::Globe,
                "What’s inside is yours",
                "Files you keep private, or a browser’s passwords and history. Locked, nobody else can read them.".into(),
            ),
            (
                Sign::Lock,
                "Open them as usual",
                "Sauron asks for your password, phone or face first. A browser locks again when you close it.".into(),
            ),
            (
                Sign::Key,
                "Remember your password",
                "Forget it and the files can’t be recovered. Nobody can reset it.".into(),
            ),
        ],
    )
    .more(&[
        "Locked files are stored scrambled with your password. Other students, a copy of your home folder and the school’s backups can’t read them.",
        "Sauron forgets your password 3 minutes after you unlock. It’s saved only if you turn on phone or face unlock.",
        "Cached pages are left out and deleted each time a browser locks, which keeps the protected copy small and fast.",
    ])
    .no("Cancel", Msg::Close)
    .yes("Continue", Msg::GuideNext)
}
