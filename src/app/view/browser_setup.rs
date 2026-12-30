use super::super::{story, App, Guide, Msg};
use super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{boxed, fill, Btn, Colors},
};
use iced::{
    widget::{column, container, row, Column, Row, Space},
    Alignment, Length,
};
use sauron::vault::{self, Mode};

impl App {
    /// The guided face unlock setup: what it is and stores, then download,
    /// enroll and turn on, one step at a time.
    /// The browser protection setup: explanations with little animations,
    /// the choice of browsers, the space check, the password, the work and
    /// the result.
    pub(super) fn browser_setup(&self, k: Colors, step: Guide) -> El<'_> {
        let para = |s: &str| label(s, 12, k.secondary);
        let current = match step {
            Guide::Vault | Guide::Browsers => 0,
            Guide::Choose => 1,
            Guide::Check => 2,
            Guide::Password | Guide::Working => 3,
            Guide::Done => 4,
        };
        let mut bar = Row::new().spacing(6).align_y(Alignment::Center);
        for (i, name) in ["Learn", "Choose", "Check", "Protect"]
            .into_iter()
            .enumerate()
        {
            let color = match i.cmp(&current) {
                std::cmp::Ordering::Less => k.success,
                std::cmp::Ordering::Equal => k.accent,
                std::cmp::Ordering::Greater => k.secondary,
            };
            let mark: El = if i < current {
                icon(Icon::Check, 12).color(color).into()
            } else {
                strong(i + 1, 11, color).into()
            };
            if i > 0 {
                bar = bar.push(
                    container(Space::new().width(Length::Fill).height(1))
                        .width(Length::Fill)
                        .style(fill(if i <= current { k.success } else { k.separator }, 0.)),
                );
            }
            bar = bar.push(
                row![
                    container(mark)
                        .width(20)
                        .height(20)
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center)
                        .style(boxed(k.tint(color), color, 1., 10.)),
                    strong(name, 12, color),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        let story = |scene: story::Scene| -> El {
            container(crate::layers::clean_canvas(
                iced::widget::canvas(story::Story {
                    scene,
                    // Reduce motion: one still picture, unless it means "busy".
                    t: match scene.still() {
                        Some(still) if self.calm() => still,
                        _ => self.t(),
                    },
                    k,
                })
                .width(Length::Fill)
                .height(story::HEIGHT),
            ))
            .style(boxed(k.window, k.separator, 0.5, 10.))
            .into()
        };
        let fact = |glyph: Icon, heading: &str, text: String| -> El {
            row![
                icon(glyph, 18).color(k.accent),
                column![strong(heading, 13, k.text), label(text, 12, k.secondary)]
                    .spacing(2)
                    .width(Length::Fill)
            ]
            .spacing(10)
            .into()
        };
        let idle = !self.busy;
        let mut body = Column::new()
            .spacing(12)
            .push(
                row![
                    icon(Icon::ShieldLock, 22).color(k.accent),
                    sheet_title(k, "Protect browsers & folders")
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(bar)
            .push(hline(k));
        let disk = self
            .p
            .local_disk
            .join("sauron-backups")
            .display()
            .to_string();
        match step {
            Guide::Vault => {
                body = body
                    .push(story(story::Scene::Vault))
                    .push(strong("How encrypted folders work", 14, k.text))
                    .push(fact(Icon::Lock, "Locked", "Locked files are scrambled. Nobody can read them without you: not other students, not from a copy of your home folder or the school's backups.".into()))
                    .push(fact(Icon::LockOpen, "Unlocked", "Use your password, phone or face, and your files are back in their usual place, for as long as you need them.".into()))
                    .push(fact(Icon::Key, "Your password", "Sauron remembers it for 3 minutes after you unlock, then forgets it. Phone and face unlock keep a copy on this computer. Without them, forget it and your files can't be recovered.".into()));
            }
            Guide::Browsers => {
                body = body
                    .push(story(story::Scene::Browser))
                    .push(strong("Why protect your browser", 14, k.text))
                    .push(fact(Icon::Key, "What's inside", "Your saved passwords, logged-in sessions (cookies), history and autofill all live in the browser's profile folder. Whoever copies it can be you on every site.".into()))
                    .push(fact(Icon::World, "Using it", "Open the browser as usual. If its profile is locked, Sauron asks for your password, phone or face first, then opens it. When you close the browser, its profile locks again and its cache is cleared.".into()))
                    .push(fact(Icon::Trash, "Caches stay out", "Cached pages are left out of the encrypted copy (the browser rebuilds them), which keeps it small and fast, and they're deleted every time it locks.".into()));
            }
            Guide::Choose => {
                // Locked folders don't stop browsers being added beside
                // them; only an old-style vault does.
                let locked = self.legacy_vault;
                body = body.push(para(
                    "Choose the browsers and folders to protect. Close what uses them before going on.",
                ));
                if locked {
                    body = body.push(label("An older encrypted vault is still locked. Unlock it first, so it moves over, then start this setup again.", 12, k.warning))
                        .push(btn(k, Btn::Push, Some(Icon::LockOpen), "Unlock folders", Some(Msg::Open(Mode::Decrypt))));
                }
                let mut list: Vec<El> = Vec::new();
                for info in &self.browsers {
                    let (browser, size) = (info.browser, &info.size);
                    let protected = !info.folders.is_empty();
                    let picked = self.guide_picked.contains(browser.id);
                    let (status, usable) = match (protected, size) {
                        (true, _) if !info.whole => (
                            "Partly protected by hand: remove that encryption first to protect all of it".to_string(),
                            false,
                        ),
                        (true, _) => ("Already protected".to_string(), false),
                        (false, Some(bytes)) => (
                            format!("{:.0} MB of browser data", *bytes as f64 / 1_048_576.0),
                            !locked,
                        ),
                        (false, None) => (
                            "Open it once first, so it creates its profile".to_string(),
                            false,
                        ),
                    };
                    let id = browser.id;
                    let toggle: El = if usable {
                        switch(k, picked, 16, self.flip(id), move |on| {
                            Msg::GuidePick(id, on)
                        })
                    } else if protected {
                        icon(Icon::Check, 16).color(k.success).into()
                    } else {
                        Space::new().width(0).height(0).into()
                    };
                    // The browser's own icon, when the system has one.
                    let badge: El = match &info.icon {
                        Some(file) => {
                            iced::widget::image(iced::widget::image::Handle::from_path(file))
                                .width(30)
                                .height(30)
                                .into()
                        }
                        None => icon(Icon::World, 22)
                            .color(if usable { k.accent } else { k.tertiary })
                            .into(),
                    };
                    list.push(
                        container(
                            row![
                                badge,
                                column![
                                    strong(browser.name, 13, k.text),
                                    label(status, 12, k.secondary)
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                toggle,
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .into(),
                    );
                }
                if list.is_empty() {
                    list.push(
                        container(para("No supported browser is installed."))
                            .padding([8, 12])
                            .into(),
                    );
                }
                // Folders chosen by hand: any other browser, or anything else.
                for (i, folder) in self.guide_folders.iter().enumerate() {
                    list.push(
                        container(
                            row![
                                container(icon(Icon::Folder, 22).color(k.accent))
                                    .width(30)
                                    .align_x(iced::alignment::Horizontal::Center),
                                column![
                                    strong(
                                        folder.file_name().map_or_else(
                                            || folder.display().to_string(),
                                            |n| n.to_string_lossy().into_owned()
                                        ),
                                        13,
                                        k.text
                                    ),
                                    mono(folder.display(), k.secondary).size(11),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                icon_btn(k, Icon::X, 12, idle.then_some(Msg::GuideDropFolder(i))),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .into(),
                    );
                }
                let mut typed = field(k, "~/Private", &self.dir).padding([7, 9]);
                if idle && !locked {
                    typed = typed.on_input(Msg::Path).on_submit(Msg::GuideAddTyped);
                }
                list.push(
                    container(
                        column![
                            row![
                                container(icon(Icon::FolderOpen, 22).color(k.secondary))
                                    .width(30)
                                    .align_x(iced::alignment::Horizontal::Center),
                                column![
                                    strong("Protect a folder", 13, k.text),
                                    label(
                                        "Any folder in your home, or another browser's profile",
                                        12,
                                        k.secondary
                                    ),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                btn(
                                    k,
                                    Btn::Push,
                                    Some(Icon::Folder),
                                    "Choose…",
                                    (idle && !locked && !self.choosing_folder)
                                        .then_some(Msg::GuideChooseFolder)
                                ),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                            row![
                                typed,
                                btn(
                                    k,
                                    Btn::Push,
                                    Some(Icon::Plus),
                                    "Add",
                                    (idle && !locked && !self.dir.trim().is_empty())
                                        .then_some(Msg::GuideAddTyped)
                                ),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        ]
                        .spacing(8),
                    )
                    .padding([8, 12])
                    .into(),
                );
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(group(k, list));
            }
            Guide::Check => {
                let names = self.guide_names().join(" and ");
                let running: Vec<&str> = self
                    .guide_open
                    .iter()
                    .filter_map(|(id, _)| {
                        sauron::browsers::BROWSERS
                            .iter()
                            .find(|b| b.id == *id)
                            .map(|b| b.name)
                    })
                    .collect();
                let (glyph, heading, text) = match &self.guide_plan {
                    None => (
                        Icon::Refresh,
                        "Checking the space…",
                        format!("Measuring {names} and the free space at home and on this computer's local disk."),
                    ),
                    Some(Ok(vault::SpacePlan::BackupAfter)) => (
                        Icon::Download,
                        "There's room for everything",
                        format!("{names} will be encrypted in your home folder. The unencrypted original then moves to this computer's local disk as a backup, in {disk}. That backup is only on this computer, the school may clear it, and administrators can read it: upload it somewhere safe, then delete it. Sauron reminds you until you do."),
                    ),
                    Some(Ok(vault::SpacePlan::MoveFirst)) => (
                        Icon::Download,
                        "Your home folder is short of space",
                        format!("{names}'s data first moves to this computer's local disk ({disk}), then is encrypted from there into your home folder. The copy on the local disk stays as your backup: upload it somewhere safe, then delete it."),
                    ),
                    Some(Ok(vault::SpacePlan::NoBackup)) => (
                        Icon::AlertTriangle,
                        "No backup",
                        "The originals will be deleted once the encrypted copy is checked.".into(),
                    ),
                    Some(Err(e)) if e == vault::NO_BACKUP => (
                        Icon::AlertTriangle,
                        "No room for a backup",
                        e.to_string(),
                    ),
                    Some(Err(e)) => (Icon::AlertTriangle, "Can't go on", e.clone()),
                };
                body = body.push(fact(glyph, heading, text));
                if matches!(&self.guide_plan, Some(Err(e)) if e == vault::NO_BACKUP) {
                    let mut word = field(
                        k,
                        "Type DELETE to go on without a backup",
                        &self.erase_confirm,
                    );
                    if idle {
                        word = word.on_input(Msg::EraseText).on_submit(Msg::GuideNext);
                    }
                    body = body.push(word);
                }
                if !running.is_empty() {
                    body = body
                        .push(label(
                            format!("Close {} first: it's running.", running.join(" and ")),
                            12,
                            k.warning,
                        ))
                        .push(btn(
                            k,
                            Btn::Push,
                            Some(Icon::X),
                            "Close it for me",
                            // Once is enough while they close.
                            (idle && !self.error.starts_with("Closing"))
                                .then_some(Msg::GuideCloseBrowsers),
                        ));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
            }
            Guide::Password => {
                let first_time = !self.has_encrypted_folders();
                body = body.push(para(if first_time {
                    "Choose your folder password. You'll use it, your phone or your face to open your protected browsers and folders."
                } else {
                    "Enter your folder password, the one you already use for your encrypted folders."
                }));
                body = body.push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                if first_time {
                    body = body.push(self.secret(k, "Confirm password", &self.again, Msg::Again));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
            }
            Guide::Working => {
                body = body
                    .push(story(story::Scene::Working))
                    .push(strong(format!("Protecting {}…", self.guide_names().join(" and ")), 14, k.text))
.push(para(if self.guide_picked.is_empty() {
                        "Copying your files into their encrypted folder and checking each one. Don't use them until this finishes."
                    } else {
                        "Copying everything into its encrypted folder and checking each file. Don't open the browsers until this finishes."
                    }))
                    .push(self.working_bar(k));
            }
            Guide::Done => {
                let names = self.guide_names().join(" and ");
                body = body.push(story(story::Scene::Done)).push(strong(
                    format!("{names} protected"),
                    14,
                    k.text,
                ));
                // Browsers lock by themselves; a folder stays open until told.
                if !self.guide_picked.is_empty() {
                    body = body
                        .push(fact(Icon::World, "Open them as usual", "From the dock, the app menu or a link. When a protected browser's data is locked, Sauron asks for your password, phone or face first.".into()))
                        .push(fact(Icon::Lock, "Closing locks them", "When you close the browser, its data locks again and its cache is cleared.".into()));
                }
                if !self.guide_folders.is_empty() {
                    body = body.push(fact(Icon::Lock, "Lock it when you're done", "Your folder is open now. Lock it from the Vault page; logging out locks it too.".into()));
                }
                for note in &self.guide_notes {
                    let name = if note.contains("no backup") {
                        "No backup"
                    } else {
                        "Your backup"
                    };
                    body = body.push(fact(Icon::AlertCircle, name, note.clone()));
                }
            }
        }
        body.into()
    }

    /// The setup's buttons, kept in view under it. None while it works.
    pub(super) fn browser_setup_foot(&self, k: Colors, step: Guide) -> Option<El<'_>> {
        let idle = !self.busy;
        let (back, name, ready) = match step {
            Guide::Vault => (("Cancel", Msg::Close), "Next", true),
            Guide::Choose => {
                let any = !self.guide_picked.is_empty() || !self.guide_folders.is_empty();
                (("Back", Msg::GuideBack), "Next", any && !self.legacy_vault)
            }
            Guide::Check => {
                let ok = match &self.guide_plan {
                    Some(Err(e)) => e == vault::NO_BACKUP,
                    plan => plan.is_some(),
                };
                (("Back", Msg::GuideBack), "Next", ok)
            }
            Guide::Browsers => (("Back", Msg::GuideBack), "Next", true),
            Guide::Password => (("Back", Msg::GuideBack), "Protect", true),
            Guide::Working => return None,
            Guide::Done => {
                let done = btn(k, Btn::Primary, None, "Done", Some(Msg::Close));
                return Some(row![fill_w(), done].into());
            }
        };
        let next = (ready && idle).then_some(Msg::GuideNext);
        Some(
            row![
                fill_w(),
                btn(k, Btn::Push, None, back.0, idle.then_some(back.1)),
                btn(k, Btn::Primary, None, name, next),
            ]
            .spacing(8)
            .into(),
        )
    }
}
