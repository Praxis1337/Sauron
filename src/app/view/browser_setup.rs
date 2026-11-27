#![allow(unused_imports)]
use super::super::{
    glass, halo, qr, story, App, FaceCheck, Guide, Modal, Msg, PhoneFill, PhoneRun, PhoneStep,
    Setup, Switch, UnlockHow, VaultPick,
};
use super::{
    widgets::*, Detector, El, BAR, INSPECTOR, INSPECTOR_NARROW, MAX_CONTENT, SETTINGS_NAV, SIDEBAR,
    SIDEBAR_COMPACT,
};
use crate::{
    icons::{icon, Icon},
    layers::Layers,
    theme::{
        alpha, bar_paint, boxed, button_paint, entry_paint, fill, pad, rail, rgb, ui_font, Btn,
        Colors,
    },
};
use beaucold::{
    cli::Tab,
    config::{SecurityPreset, ThemeMode},
    vault::{self, Mode},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, canvas, column, container, image, mouse_area, progress_bar, row, scrollable, text,
        text_input, Column, Row, Space,
    },
    Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme,
};
use std::{path::Path, path::PathBuf, time::Instant};

impl App {
    /// The guided face unlock setup: what it is and stores, then download,
    /// enroll and turn on, one step at a time.
    /// The browser protection setup: explanations with little animations,
    /// the choice of browsers, the space check, the password, the work and
    /// the result.
    pub(super) fn browser_setup(&self, k: Colors, step: Guide) -> El<'_> {
        let title = |s: &str| strong(s, 17, k.text);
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
                    t: self.t(),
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
        let back = btn(k, Btn::Push, None, "Back", idle.then_some(Msg::GuideBack));
        let cancel = btn(k, Btn::Push, None, "Cancel", idle.then_some(Msg::Close));
        let next = |label: &'static str, ready: bool| {
            btn(
                k,
                Btn::Primary,
                None,
                label,
                (ready && idle).then_some(Msg::GuideNext),
            )
        };
        let mut body = Column::new()
            .spacing(12)
            .push(
                row![
                    icon(Icon::ShieldLock, 22).color(k.accent),
                    title("Protect browsers & folders")
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(bar)
            .push(hline(k));
        let disk = self
            .p
            .local_disk
            .join("beaucold-backups")
            .display()
            .to_string();
        match step {
            Guide::Vault => {
                body = body
                    .push(story(story::Scene::Vault))
                    .push(strong("How encrypted folders work", 14, k.text))
                    .push(fact(Icon::Lock, "Locked", "Your files are stored scrambled with your password. Without it they're unreadable, to other students, to anyone with a copy of your home folder, and to the school's backups.".into()))
                    .push(fact(Icon::LockOpen, "Unlocked", "Enter your password (or use face unlock) and the files are back at their usual place, readable as normal, for as long as you need them.".into()))
                    .push(fact(Icon::Key, "Your password", "It's never saved anywhere unless you turn on face unlock. Forget it and the files can't be recovered, so choose one you'll remember.".into()))
                    .push(row![fill_w(), cancel, next("Next", true)].spacing(8));
            }
            Guide::Browsers => {
                body = body
                    .push(story(story::Scene::Browser))
                    .push(strong("Why protect your browser", 14, k.text))
                    .push(fact(Icon::Key, "What's inside", "Your saved passwords, logged-in sessions (cookies), history and autofill all live in the browser's profile folder. Whoever copies it can be you on every site.".into()))
                    .push(fact(Icon::World, "Using it", "Open the browser as usual. If its profile is locked, BeauCold asks for your password or face first, then opens it. When you close the browser, its profile locks again and its cache is cleared.".into()))
                    .push(fact(Icon::Trash, "Caches stay out", "Cached pages are left out of the encrypted copy (the browser rebuilds them), which keeps it small and fast, and they're deleted every time it locks.".into()))
                    .push(row![fill_w(), back, next("Next", true)].spacing(8));
            }
            Guide::Choose => {
                let locked = self.count != Ok(0);
                body = body.push(para(
                    "Choose the browsers to protect. Close them before going on.",
                ));
                if locked {
                    body = body.push(label("Your encrypted folders are locked. Unlock them first, then start this setup again.", 12, k.warning))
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
                                btn(
                                    k,
                                    Btn::Plain,
                                    Some(Icon::X),
                                    "",
                                    idle.then_some(Msg::GuideDropFolder(i))
                                )
                                .padding([2, 4]),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .into(),
                    );
                }
                let mut typed = field(k, "~/Private", &self.dir);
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
                let any = !self.guide_picked.is_empty() || !self.guide_folders.is_empty();
                body = body
                    .push(group(k, list))
                    .push(row![fill_w(), back, next("Next", any && !locked)].spacing(8));
            }
            Guide::Check => {
                let names = self.guide_names().join(" and ");
                let running: Vec<&str> = self
                    .guide_open
                    .iter()
                    .filter_map(|(id, _)| {
                        beaucold::browsers::BROWSERS
                            .iter()
                            .find(|b| b.id == *id)
                            .map(|b| b.name)
                    })
                    .collect();
                let (glyph, heading, text, ok) = match &self.guide_plan {
                    None => (
                        Icon::Refresh,
                        "Checking the space…",
                        format!("Measuring {names} and the free space at home and on this computer's local disk."),
                        false,
                    ),
                    Some(Ok(vault::SpacePlan::BackupAfter)) => (
                        Icon::Download,
                        "There's room for everything",
                        format!("{names} will be encrypted in your home folder. The unencrypted original then moves to this computer's local disk as a backup, in {disk}. That backup is only on this computer, the school may clear it, and administrators can read it: upload it somewhere safe, then delete it. BeauCold reminds you until you do."),
                        true,
                    ),
                    Some(Ok(vault::SpacePlan::MoveFirst)) => (
                        Icon::Download,
                        "Your home folder is short of space",
                        format!("{names}'s data first moves to this computer's local disk ({disk}), then is encrypted from there into your home folder. The copy on the local disk stays as your backup: upload it somewhere safe, then delete it."),
                        true,
                    ),
                    Some(Ok(vault::SpacePlan::NoBackup)) => (
                        Icon::AlertTriangle,
                        "No backup",
                        "The originals will be deleted once the encrypted copy is checked.".into(),
                        true,
                    ),
                    Some(Err(e)) if e == vault::NO_BACKUP => (
                        Icon::AlertTriangle,
                        "No room for a backup",
                        e.to_string(),
                        true,
                    ),
                    Some(Err(e)) => (Icon::AlertTriangle, "Can't go on", e.clone(), false),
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
                            Some(Msg::GuideCloseBrowsers),
                        ));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(row![fill_w(), back, next("Next", ok)].spacing(8));
            }
            Guide::Password => {
                let first_time = !self.has_encrypted_folders();
                body = body.push(para(if first_time {
                    "Choose your folder password. You'll use it (or your face) to open your protected browsers and folders."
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
                body = body.push(row![fill_w(), back, next("Protect", true)].spacing(8));
            }
            Guide::Working => {
                body = body
                    .push(story(story::Scene::Working))
                    .push(strong(format!("Protecting {}…", self.guide_names().join(" and ")), 14, k.text))
                    .push(para("Copying the browser data into encrypted storage, checking every byte, then putting the original in the backup. Don't open the browsers until this finishes."))
                    .push(self.working_bar(k));
            }
            Guide::Done => {
                let names = self.guide_names().join(" and ");
                body = body
                    .push(story(story::Scene::Done))
                    .push(strong(format!("{names} protected"), 14, k.text))
                    .push(fact(Icon::World, "Open them as usual", "From the dock, the app menu or a link. When a protected browser's data is locked, BeauCold asks for your password or face first.".into()))
                    .push(fact(Icon::Lock, "Closing locks them", "When you close the browser, its data locks again and its cache is cleared.".into()));
                for note in &self.guide_notes {
                    body = body.push(fact(Icon::AlertCircle, "Your backup", note.clone()));
                }
                body = body.push(
                    row![
                        fill_w(),
                        btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
                    ]
                    .spacing(8),
                );
            }
        }
        body.into()
    }
}
