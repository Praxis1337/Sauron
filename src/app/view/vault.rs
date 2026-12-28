use super::super::{
    glass,
    glow::{Light, Opened, Side},
    App, Modal, Msg, UnlockHow, VaultPick,
};
use super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, button_paint, fill, mix, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, image, row, Column, Row, Space},
    Alignment, Color, Length, Theme,
};
use sauron::vault::{self, Mode};
use std::path::PathBuf;

impl App {
    // ------------------------------------------------------------------ Vault

    /// Browsers and standalone folders shown on the Vault split view.
    pub(in crate::app) fn vault_lists(&self) -> (Vec<VaultBrowserSpec>, Vec<(usize, PathBuf)>) {
        let mut browsers = Vec::new();
        for b in sauron::browsers::BROWSERS {
            let measured = self.browsers.iter().find(|info| info.browser.id == b.id);
            let folders: Vec<PathBuf> = match measured {
                Some(info) if !info.folders.is_empty() => info.folders.clone(),
                _ => vault::browser_folders_in(&self.c.encrypt_dirs, &self.p.home_dir, b),
            };
            if !folders.is_empty() {
                let whole = vault::covers_profile(&folders, &self.p.home_dir, b);
                let size = measured.and_then(|info| info.size);
                browsers.push((b, folders, whole, true, size));
            }
        }
        let folders: Vec<(usize, PathBuf)> = self
            .c
            .encrypt_dirs
            .iter()
            .enumerate()
            .filter(|(_, d)| sauron::browsers::for_profile(&self.p.home_dir, d).is_none())
            .map(|(i, d)| (i, d.clone()))
            .collect();

        // Nothing protected yet: surface installed browsers so the person can
        // inspect and protect one right away.
        if browsers.is_empty() && folders.is_empty() {
            for info in &self.browsers {
                browsers.push((info.browser, Vec::new(), false, false, info.size));
            }
        }
        (browsers, folders)
    }

    pub(super) fn active_vault_pick(
        &self,
        browsers: &[VaultBrowserSpec],
        folders: &[(usize, PathBuf)],
    ) -> Option<VaultPick> {
        if let Some(current) = &self.vault_selected {
            let valid = match current {
                VaultPick::Browser(id) => browsers.iter().any(|(b, ..)| b.id == *id),
                VaultPick::Folder(path) => folders.iter().any(|(_, p)| p == path),
            };
            if valid {
                return Some(current.clone());
            }
        }
        browsers
            .first()
            .map(|(b, ..)| VaultPick::Browser(b.id))
            .or_else(|| folders.first().map(|(_, p)| VaultPick::Folder(p.clone())))
    }

    /// One round swatch per accent colour; the chosen one has a ring.
    pub(super) fn accent_swatches<'a>(&self, k: Colors) -> El<'a> {
        let mut swatches = Row::new().spacing(8).align_y(Alignment::Center);
        for accent in sauron::config::Accent::ALL {
            let (d, l) = crate::theme::accent_colors(accent);
            let color = rgb(if k.dark { d } else { l });
            let on = self.c.accent == accent;
            swatches = swatches.push(
                button(Space::new().width(18).height(18))
                    .padding(0)
                    .on_press(Msg::SetAccent(accent))
                    .style(move |_: &Theme, status| button::Style {
                        background: Some(color.into()),
                        border: iced::Border {
                            color: if on {
                                k.text
                            } else if status == button::Status::Hovered {
                                alpha(k.text, 0.35)
                            } else {
                                Color::TRANSPARENT
                            },
                            width: if on { 2.5 } else { 2. },
                            radius: 999.into(),
                        },
                        ..Default::default()
                    }),
            );
        }
        swatches.into()
    }

    /// The browser's own app icon, or our glyph on a tinted square when the
    /// desktop has none we can draw.
    pub(super) fn browser_badge<'a>(
        &self,
        k: Colors,
        browser: &sauron::browsers::Browser,
        size: f32,
        glyph: f32,
        radius: f32,
    ) -> El<'a> {
        if let Some(handle) = super::super::appicon::browser_icon(&self.p.home_dir, browser) {
            return container(image(handle).width(size * 0.9).height(size * 0.9))
                .width(size)
                .height(size)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .into();
        }
        let (badge_bg, badge_fg) = browser_palette(browser.id, k.dark);
        let glyph_el: El = if browser.id == "zen" {
            mini_glyph(MiniKind::ZenRing, glyph, badge_fg)
        } else {
            icon(Icon::World, glyph as u16).color(badge_fg).into()
        };
        container(glyph_el)
            .width(size)
            .height(size)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(badge_bg, radius))
            .into()
    }

    pub(super) fn vault(&self, k: Colors) -> El<'_> {
        let now = std::time::Instant::now();
        let (browsers, folders) = self.vault_lists();
        let active = self.active_vault_pick(&browsers, &folders);
        let op = match &self.modal {
            Some(Modal::Pass(m)) if self.busy => Some(*m),
            _ => None,
        };
        // While one item unlocks, only it shows "Unlocking…".
        let unlocking = |folders: &[PathBuf]| {
            self.unlock_only
                .as_ref()
                .is_none_or(|(_, only)| folders.iter().any(|f| only.contains(f)))
        };

        let unlock_all = btn(
            k,
            Btn::Push,
            Some(Icon::LockOpen),
            "Unlock all",
            (matches!(self.count, Ok(n) if n > 0) && !self.busy)
                .then_some(Msg::Open(Mode::Decrypt)),
        );
        let lock_all = btn(
            k,
            Btn::Push,
            Some(Icon::Lock),
            "Lock all",
            (self.something_open() && !self.busy).then_some(Msg::LockAll),
        );
        // How long the typed password is still remembered.
        let session: Option<El> = self.pass_grace_remaining().map(|rem| {
            let secs = rem.as_secs();
            let text_label = if secs >= 60 {
                format!("Session · {}m {:02}s", secs / 60, secs % 60)
            } else {
                format!("Session · {}s", secs.max(1))
            };
            container(
                row![
                    dot(k.success, 6.),
                    label(text_label, 11, k.secondary),
                    button(icon(Icon::X, 11).color(k.tertiary))
                        .padding([2, 4])
                        .on_press(Msg::ClearPassGrace)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([4, 10])
            .style(fill(
                alpha(k.success, if k.dark { 0.14 } else { 0.10 }),
                999.,
            ))
            .into()
        });
        let about = "Encrypted folders and browsers. Locked items can't be read without you.";
        let actions = row![unlock_all, lock_all]
            .spacing(8)
            .align_y(Alignment::Center);
        // The session comes and goes: it takes room neither from the title
        // nor from the page under it.
        let header: El = if self.content_width() < 700. {
            column![
                row![serif("Vault", 40., k.text), fill_w()]
                    .push(session)
                    .align_y(Alignment::Center),
                container(label(about, 14, k.secondary)).padding(pad(2., 4., 8., 1.)),
                actions,
            ]
            .into()
        } else {
            row![
                container(page_intro(k, "Vault", about)).width(Length::Fill),
                column![actions]
                    .push(session)
                    .spacing(8)
                    .align_x(Alignment::End),
            ]
            .spacing(12)
            .align_y(Alignment::Start)
            .into()
        };
        let mut page = Column::new().spacing(10).push(header);
        if let Some(b) = self.banner.as_ref().filter(|b| b.visible()) {
            page = page.push(self.vault_banner(k, b));
        }
        if self.face_old && !self.c.face_again_dismissed {
            page = page.push(self.face_again_card(k));
        }

        if !browsers.is_empty() {
            page = page.push(container(caption(k, "Browsers")).padding(pad(10., 0., 0., 0.)));
            for (browser, b_folders, whole, protected, size) in &browsers {
                let selected = active.as_ref() == Some(&VaultPick::Browser(browser.id));
                let opened = self.opened(b_folders);
                let open = *protected && opened == Opened::All;
                let partly = *protected && opened == Opened::Some;
                let (light, come) = self.vault_light(b_folders, now);
                let lit = light.lifted(k);
                let icon_box = self.browser_badge(k, browser, 40., 20., 12.);

                let missing = !self.orphans(b_folders).is_empty();
                let sub = if missing {
                    "Its encrypted files were deleted".to_string()
                } else if !protected {
                    match size {
                        Some(bytes) => {
                            format!("Not protected · {:.0} MB", *bytes as f64 / 1_048_576.0)
                        }
                        None => "Open it once to create its profile".to_string(),
                    }
                } else if !whole {
                    "Partly protected · only part of its profile is encrypted".to_string()
                } else if open {
                    "Open now".to_string()
                } else if partly {
                    "Part of its data is still open".to_string()
                } else {
                    "Locks when you close it".to_string()
                };

                let locking = b_folders.iter().any(|f| self.locking.contains(f));
                let (pill_state, pill_text) = match op {
                    _ if missing => (BadgeState::Neutral, "Data missing"),
                    _ if locking => (BadgeState::Locked, "Locking…"),
                    Some(Mode::Encrypt) if *protected => (BadgeState::Locked, "Locking…"),
                    Some(Mode::Decrypt | Mode::Startup) if *protected && unlocking(b_folders) => {
                        (BadgeState::Unlocked, "Unlocking…")
                    }
                    _ if !protected => (BadgeState::Neutral, "Unprotected"),
                    _ if open => (BadgeState::Unlocked, "Unlocked"),
                    _ if partly => (BadgeState::Unlocked, "Partly open"),
                    _ => (BadgeState::Locked, "Locked"),
                };

                let content = row![
                    icon_box,
                    column![
                        strong(browser_title(browser), 15, k.text),
                        label(sub, 12, lit.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    vault_badge(k, pill_state, pill_text, come),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                page = page.push(glass_card_button(
                    k,
                    selected,
                    [13, 16],
                    light,
                    content,
                    Some(Msg::SelectVault(VaultPick::Browser(browser.id))),
                ));
            }
        }

        if !folders.is_empty() {
            page = page.push(container(caption(k, "Folders")).padding(pad(10., 0., 0., 0.)));
            for (_, dir) in &folders {
                let selected = active.as_ref() == Some(&VaultPick::Folder(dir.clone()));
                let is_managed = vault::managed(&self.p, dir);
                let open = self.shows_open(dir);
                let (light, come) = self.vault_light(std::slice::from_ref(dir), now);
                let lit = light.lifted(k);
                let missing = is_managed && !open && !dir.exists();
                let (badge_bg, badge_fg) = folder_palette(k);
                let icon_box = container(
                    icon(
                        if missing {
                            Icon::AlertCircle
                        } else {
                            Icon::Folder
                        },
                        20,
                    )
                    .color(if missing { k.warning } else { badge_fg }),
                )
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(badge_bg, 12.));

                let title_str = dir.file_name().map_or_else(
                    || tilde_path(&self.p.home_dir, dir),
                    |n| n.to_string_lossy().into_owned(),
                );
                let sub_el: El = if missing {
                    label("Deleted while locked · unlock to restore", 12, k.warning).into()
                } else {
                    mono(tilde_path(&self.p.home_dir, dir), lit.secondary).into()
                };

                let locking = self.locking.contains(dir);
                let (pill_state, pill_text) = match op {
                    _ if vault::orphaned(&self.p, dir) => (BadgeState::Neutral, "Data missing"),
                    _ if locking => (BadgeState::Locked, "Locking…"),
                    Some(Mode::Encrypt) => (BadgeState::Locked, "Locking…"),
                    Some(Mode::Decrypt | Mode::Startup)
                        if is_managed && unlocking(std::slice::from_ref(dir)) =>
                    {
                        (BadgeState::Unlocked, "Unlocking…")
                    }
                    _ if !is_managed => (BadgeState::Neutral, "Not encrypted"),
                    _ if open => (BadgeState::Unlocked, "Unlocked"),
                    _ => (BadgeState::Locked, "Locked"),
                };

                let content = row![
                    icon_box,
                    column![strong(title_str, 15, k.text), sub_el]
                        .spacing(2)
                        .width(Length::Fill),
                    vault_badge(k, pill_state, pill_text, come),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                page = page.push(glass_card_button(
                    k,
                    selected,
                    [13, 16],
                    light,
                    content,
                    Some(Msg::SelectVault(VaultPick::Folder(dir.clone()))),
                ));
            }
        }

        if browsers.is_empty() && folders.is_empty() {
            page = page.push(glass::tile(
                k,
                16.,
                None,
                container(label(
                    "Nothing protected yet. Protect a browser profile or any folder inside your home folder below.",
                    13,
                    k.secondary,
                ))
                .padding([16, 18])
                .width(Length::Fill),
            ));
        }

        let add_row = glass::tile(
            k,
            16.,
            Some(if k.dark {
                Color::from_rgba8(42, 43, 51, 0.70)
            } else {
                Color::from_rgba(1., 1., 1., 0.50)
            }),
            button(
                container(
                    row![
                        icon(Icon::Plus, 15).color(k.text),
                        label("Protect a browser or folder", 14, k.text)
                            .font(ui_font(Weight::Medium)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding([12, 16])
            .on_press_maybe((!self.busy).then_some(Msg::BrowserGuide(None)))
            .style(button_paint(k, Btn::AddRow)),
        );
        page = page.push(add_row);

        if !self.dir_error.is_empty() {
            page = page.push(label(&self.dir_error, 12, k.danger));
        }

        if let (Some(reason), false) = (&self.helper_refused, self.installing_helper) {
            let mut banner = row![
                icon(Icon::AlertTriangle, 18).color(k.danger),
                column![
                    strong("Sauron refused your gocryptfs copy", 13, k.text),
                    label(
                        format!("{reason}. It receives your folder password, so it must belong to you and be writable only by you. Installing replaces it with a fresh copy."),
                        12,
                        k.secondary,
                    ),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if self.helper_can_install {
                banner = banner.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Install",
                    Some(Msg::InstallGocryptfs),
                ));
            }
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.danger)),
                container(banner).padding(14).width(Length::Fill),
            ));
        } else if !self.helper_ready && !self.installing_helper {
            let mut banner = row![
                icon(Icon::AlertCircle, 18).color(k.warning),
                column![
                    strong("gocryptfs is not installed", 13, k.text),
                    label(
                        "Encrypted folders need gocryptfs. Install the verified official release here, or use your package manager.",
                        12,
                        k.secondary,
                    ),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if self.helper_can_install {
                banner = banner.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Install",
                    Some(Msg::InstallGocryptfs),
                ));
            }
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(banner).padding(14).width(Length::Fill),
            ));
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
            let mut banner = row![
                icon(Icon::AlertTriangle, 18).color(k.warning),
                column![
                    strong(format!("gocryptfs {ver} is outdated"), 13, k.text),
                    label(detail, 12, k.secondary),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if self.helper_update.is_some() {
                let label_text = if self.installing_helper {
                    "Updating…"
                } else {
                    "Update"
                };
                banner = banner.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    label_text,
                    (!self.installing_helper && !self.busy).then_some(Msg::UpdateGocryptfs),
                ));
            }
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(banner).padding(14).width(Length::Fill),
            ));
        }

        for left in &self.unfinished {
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
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(
                    row![
                        icon(Icon::AlertCircle, 18).color(k.warning),
                        column![
                            strong(format!("Encrypting {name} didn't finish"), 13, k.text),
                            label(left.advice(), 12, k.secondary),
                        ]
                        .spacing(3)
                        .width(Length::Fill),
                        actions,
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding(14)
                .width(Length::Fill),
            ));
        }

        for (dir, backup) in &self.backups {
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(
                    row![
                        icon(Icon::AlertCircle, 18).color(k.warning),
                        column![
                            strong(
                                format!(
                                    "Unencrypted backup of {} still exists",
                                    tilde_path(&self.p.home_dir, dir)
                                ),
                                13,
                                k.text
                            ),
                            label(
                                if backup.starts_with(&self.p.local_disk) {
                                    "It's only on this computer's local disk: the school may clear it, and administrators can read it. Upload it somewhere safe, then delete it."
                                } else {
                                    "This unencrypted copy from setup is not protected: anyone who can read your home folder, including the school's administrators, can open it. Check your unlocked files, then delete it."
                                },
                                12,
                                k.secondary,
                            ),
                            mono(backup.display(), k.secondary),
                        ]
                        .spacing(3)
                        .width(Length::Fill),
                        column![
                            btn(
                                k,
                                Btn::Push,
                                Some(Icon::ExternalLink),
                                "Show in Files",
                                Some(Msg::ReviewBackup(dir.clone())),
                            ),
                            btn(
                                k,
                                Btn::Destructive,
                                None,
                                "Delete backup",
                                Some(Msg::DeleteBackup(dir.clone())),
                            ),
                        ]
                        .spacing(6),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding(14)
                .width(Length::Fill),
            ));
        }
        page.into()
    }

    /// The Vault's right-hand inspector: details for the selected browser or
    /// folder, 2×2 metadata cards, and phone / face / password actions.
    pub(super) fn vault_inspector<'a>(&'a self, k: Colors) -> El<'a> {
        let (browsers, folders) = self.vault_lists();
        let active = self.active_vault_pick(&browsers, &folders);

        let meta_tile = |title_str: &'static str, value_str: String| -> El<'a> {
            container(
                column![
                    label(title_str, 12, k.secondary),
                    strong(value_str, 14, k.text)
                        .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                ]
                .spacing(4),
            )
            .width(Length::FillPortion(1))
            .height(Length::Fill)
            .padding([12, 13])
            .clip(true)
            .style(glass::card(k, 14., None))
            .into()
        };

        let last_opened = |folders: &[PathBuf], open: bool| -> String {
            match folders.iter().find_map(|f| self.opened_how.get(f)) {
                Some(UnlockHow::Phone) => "With your phone".into(),
                Some(UnlockHow::Face) => "With your face".into(),
                Some(UnlockHow::Password) => "With password".into(),
                None if open => "Open now".into(),
                None => "Not since Sauron started".into(),
            }
        };

        let primary_pill = |glyph: Option<El<'a>>, txt: String, msg: Option<Msg>| -> El<'a> {
            let mut inner = Row::new().spacing(8).align_y(Alignment::Center);
            if let Some(g) = glyph {
                inner = inner.push(g);
            }
            inner = inner.push(strong(txt, 15, Color::WHITE));
            button(
                container(inner)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding([12, 18])
            .on_press_maybe(msg)
            .style(button_paint(k, Btn::Primary))
            .into()
        };

        let secondary_pair = |l_txt: &'static str,
                              l_msg: Option<Msg>,
                              r_txt: &'static str,
                              r_msg: Option<Msg>|
         -> El<'a> {
            let pill = |txt: &'static str, m: Option<Msg>| -> El<'a> {
                button(
                    container(label(txt, 14, k.text).font(ui_font(Weight::Medium)))
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                )
                .width(Length::FillPortion(1))
                .padding([10, 12])
                .on_press_maybe(m)
                .style(button_paint(k, Btn::Push))
                .into()
            };
            row![pill(l_txt, l_msg), pill(r_txt, r_msg)]
                .spacing(10)
                .into()
        };

        // Unlocks only this item (a browser: all its folders); the others
        // stay locked. "Unlock all" at the top opens everything.
        let locked_actions = |name: String, folders: Vec<PathBuf>| -> El<'a> {
            let unlock = |how: UnlockHow| {
                (!self.busy).then(|| Msg::UnlockItem(name.clone(), folders.clone(), how))
            };
            let face_msg = if self.face_enrolled {
                unlock(UnlockHow::Face)
            } else {
                (!self.busy).then_some(Msg::FaceSetup)
            };
            let phone_text = if name.chars().count() <= 14 {
                format!("Unlock {name} with phone")
            } else {
                "Unlock with phone".to_string()
            };
            column![
                row![
                    icon(Icon::InfoCircle, 13).color(k.secondary),
                    label(
                        format!("Only {name} opens. The others stay locked."),
                        12,
                        k.secondary
                    )
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
                primary_pill(
                    Some(mini_glyph(MiniKind::Phone, 18., Color::WHITE)),
                    phone_text,
                    unlock(UnlockHow::Phone),
                ),
                secondary_pair(
                    "Use face",
                    face_msg,
                    "Use password",
                    unlock(UnlockHow::Password)
                ),
                button(
                    container(
                        row![
                            icon(Icon::LockOpen, 13).color(k.secondary),
                            label("Remove encryption…", 13, k.secondary)
                                .font(ui_font(Weight::Medium)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .on_press_maybe(
                    (!self.busy).then(|| Msg::UnprotectItem(name.clone(), folders.clone())),
                )
                .style(button_paint(k, Btn::Plain)),
            ]
            .spacing(10)
            .into()
        };

        // Nothing left to unlock: the only way on is to start fresh.
        let orphan_actions = |what: String, name: String, orphans: Vec<PathBuf>| -> El<'a> {
            column![
                row![
                    icon(Icon::AlertCircle, 13).color(k.warning),
                    label(
                        format!("{name}'s encrypted files were deleted, so it can't be unlocked."),
                        12,
                        k.secondary
                    )
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
                primary_pill(
                    None,
                    what,
                    (!self.busy).then_some(Msg::UnprotectItem(name, orphans)),
                ),
            ]
            .spacing(10)
            .into()
        };

        match active {
            Some(VaultPick::Browser(id)) => {
                let Some((browser, b_folders, whole, protected, size)) =
                    browsers.into_iter().find(|(b, ..)| b.id == id)
                else {
                    return Space::new().into();
                };
                let open = protected
                    && !b_folders.is_empty()
                    && b_folders.iter().all(|f| self.shows_open(f));
                let header = row![
                    self.browser_badge(k, browser, 52., 26., 16.),
                    column![
                        section_title(k, browser_title(browser)),
                        label("Passwords, history and cookies", 13, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                let orphans = self.orphans(&b_folders);
                let status_val = if !protected {
                    "Unprotected".to_string()
                } else if !orphans.is_empty() {
                    "Data missing".into()
                } else if !whole {
                    if open {
                        "Partly open".into()
                    } else {
                        "Partly locked".into()
                    }
                } else if open {
                    "Unlocked".into()
                } else {
                    "Locked".into()
                };
                let profile = browser.profile_dir(&self.p.home_dir);
                let profile_str = short_meta_path(&tilde_path(&self.p.home_dir, &profile), 28);
                let grid = column![
                    row![
                        meta_tile("Status", status_val),
                        meta_tile("Profile", profile_str),
                    ]
                    .spacing(12)
                    .height(82),
                    row![
                        meta_tile(
                            "Last opened",
                            if protected {
                                last_opened(&b_folders, open)
                            } else {
                                "Not protected".into()
                            }
                        ),
                        meta_tile("On close", "Lock + clear cache".into()),
                    ]
                    .spacing(12)
                    .height(82),
                ]
                .spacing(12);

                let bottom: El = if !orphans.is_empty() {
                    orphan_actions(
                        "Reset browser…".into(),
                        browser_title(browser).to_owned(),
                        orphans,
                    )
                } else if !protected {
                    column![
                        primary_pill(
                            Some(icon(Icon::ShieldLock, 16).color(Color::WHITE).into()),
                            format!("Protect {}", browser_title(browser)),
                            (!self.busy && size.is_some())
                                .then_some(Msg::ProtectBrowser(browser.id)),
                        ),
                        button(
                            container(
                                label("Choose multiple…", 14, k.text)
                                    .font(ui_font(Weight::Medium))
                            )
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .on_press_maybe((!self.busy).then_some(Msg::BrowserGuide(None)))
                        .style(button_paint(k, Btn::Push)),
                    ]
                    .spacing(10)
                    .into()
                } else if open {
                    column![
                        primary_pill(
                            Some(icon(Icon::ExternalLink, 16).color(Color::WHITE).into()),
                            format!("Open {}", browser_title(browser)),
                            (!self.busy)
                                .then_some(Msg::OpenBrowser(browser.id.to_owned(), Vec::new())),
                        ),
                        secondary_pair(
                            if b_folders.iter().any(|f| self.locking.contains(f)) {
                                "Locking…"
                            } else {
                                "Lock now"
                            },
                            (!self.busy).then_some(Msg::LockItem(
                                browser_title(browser).to_owned(),
                                b_folders.clone(),
                            )),
                            "Unprotect…",
                            (!self.busy).then(|| Msg::UnprotectItem(
                                browser_title(browser).to_owned(),
                                b_folders,
                            )),
                        ),
                    ]
                    .spacing(10)
                    .into()
                } else {
                    locked_actions(browser_title(browser).to_owned(), b_folders)
                };

                column![header, grid, Space::new().height(Length::Fill), bottom]
                    .spacing(16)
                    .height(Length::Fill)
                    .into()
            }
            Some(VaultPick::Folder(dir)) => {
                let idx = folders
                    .iter()
                    .find(|(_, p)| p == &dir)
                    .map(|(i, _)| *i);
                let is_managed = vault::managed(&self.p, &dir);
                let open = self.shows_open(&dir);
                let missing = is_managed && !open && !dir.exists();
                let (badge_bg, badge_fg) = folder_palette(k);
                let title_str = dir.file_name().map_or_else(
                    || tilde_path(&self.p.home_dir, &dir),
                    |n| n.to_string_lossy().into_owned(),
                );
                let orphaned = vault::orphaned(&self.p, &dir);
                let sub_str = if orphaned {
                    "Encrypted files deleted"
                } else if !is_managed {
                    "Added · encrypt to protect its files"
                } else if missing {
                    "Folder deleted while locked · files safe"
                } else {
                    "Encrypted folder"
                };

                let header = row![
                    container(icon(Icon::Folder, 26).color(badge_fg))
                        .width(52)
                        .height(52)
                        .align_x(alignment::Horizontal::Center)
                        .align_y(alignment::Vertical::Center)
                        .style(fill(badge_bg, 16.)),
                    column![
                        section_title(k, &title_str),
                        label(sub_str, 13, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                let status_val = if orphaned {
                    "Data missing".to_string()
                } else if !is_managed {
                    "Not encrypted".to_string()
                } else if open {
                    "Unlocked".into()
                } else {
                    "Locked".into()
                };
                let folder_str = short_meta_path(&tilde_path(&self.p.home_dir, &dir), 28);
                let grid = column![
                    row![
                        meta_tile("Status", status_val),
                        meta_tile("Folder", folder_str),
                    ]
                    .spacing(12)
                    .height(82),
                    row![
                        meta_tile(
                            "Last opened",
                            if is_managed {
                                last_opened(std::slice::from_ref(&dir), open)
                            } else {
                                "Not yet".into()
                            }
                        ),
                        meta_tile("On close", format!("Lock {title_str} or Lock all")),
                    ]
                    .spacing(12)
                    .height(82),
                ]
                .spacing(12);

                let bottom: El = if orphaned {
                    orphan_actions("Reset folder…".into(), title_str, vec![dir])
                } else if !is_managed {
                    column![
                        primary_pill(
                            Some(icon(Icon::Lock, 16).color(Color::WHITE).into()),
                            "Encrypt folder…".into(),
                            (!self.busy).then_some(Msg::Open(Mode::Encrypt)),
                        ),
                        button(
                            container(
                                label("Remove from list", 14, k.text)
                                    .font(ui_font(Weight::Medium))
                            )
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .on_press_maybe((!self.busy).then_some(()).and(idx.map(Msg::Remove)))
                        .style(button_paint(k, Btn::Push)),
                    ]
                    .spacing(10)
                    .into()
                } else if open {
                    column![
                        primary_pill(
                            Some(icon(Icon::Lock, 16).color(Color::WHITE).into()),
                            if self.locking.contains(&dir) {
                                format!("Locking {title_str}…")
                            } else {
                                format!("Lock {title_str}")
                            },
                            (!self.busy).then_some(Msg::LockItem(
                                title_str.clone(),
                                vec![dir.clone()],
                            )),
                        ),
                        secondary_pair(
                            "Show in Files",
                            // Not at its path when it was moved while open.
                            self.open_dirs
                                .contains(&dir)
                                .then(|| Msg::OpenFolder(dir.clone())),
                            "Unprotect…",
                            (!self.busy)
                                .then(|| Msg::UnprotectItem(title_str.clone(), vec![dir])),
                        ),
                    ]
                    .spacing(10)
                    .into()
                } else {
                    locked_actions(title_str, vec![dir])
                };

                column![header, grid, Space::new().height(Length::Fill), bottom]
                    .spacing(16)
                    .height(Length::Fill)
                    .into()
            }
            None => column![
                container(icon(Icon::Shield, 26).color(k.accent))
                    .width(52)
                    .height(52)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(fill(k.tint(k.accent), 16.)),
                section_title(k, "Nothing protected yet"),
                label(
                    "Protect a browser profile or any folder in your home directory so nobody can read your cookies, sessions or private files while locked.",
                    13,
                    k.secondary,
                ),
                Space::new().height(Length::Fill),
                primary_pill(
                    Some(icon(Icon::Plus, 16).color(Color::WHITE).into()),
                    "Protect a browser or folder".into(),
                    (!self.busy).then_some(Msg::BrowserGuide(None)),
                ),
            ]
            .spacing(12)
            .height(Length::Fill)
            .into(),
        }
    }
}

/// Middle-truncate long paths so they stay within 2 lines inside Vault inspector tiles.
fn short_meta_path(path: &str, max_chars: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_chars {
        return path.to_owned();
    }
    let tail = (max_chars / 2).max(8);
    let head = max_chars.saturating_sub(tail + 1);
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

impl App {
    /// The face was enrolled with older models: offer to do it again.
    fn face_again_card<'a>(&self, k: Colors) -> El<'a> {
        let line = row![
            icon(Icon::FaceId, 18).color(k.accent),
            column![
                strong("Enroll your face again", 13, k.text),
                label(
                    "Sauron has newer face models that recognise you better.",
                    12,
                    k.secondary,
                ),
            ]
            .spacing(3)
            .width(Length::Fill),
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
        glass::tile(
            k,
            16.,
            Some(k.tint(k.accent)),
            container(line).padding(14).width(Length::Fill),
        )
    }

    /// What a lock (or other vault action) did, under the Vault header:
    /// green and fading for a success, red and staying (with "Try again")
    /// for a failure.
    fn vault_banner<'a>(&'a self, k: Colors, b: &'a super::super::Banner) -> El<'a> {
        super::widgets::message_bar(
            k,
            if b.ok {
                super::widgets::Tone::Success
            } else {
                super::widgets::Tone::Danger
            },
            Some(&b.title),
            &b.text,
            b.retry.clone().map(|m| ("Try again", m)),
            Some(Msg::DismissBanner),
        )
    }
}

/// A selectable card row, outlined in the accent colour while selected.
fn glass_card_button<'a>(
    k: Colors,
    selected: bool,
    pad_xy: [u16; 2],
    light: Light,
    content: impl Into<El<'a>>,
    msg: Option<Msg>,
) -> El<'a> {
    let paint = button_paint(k, Btn::Card(selected));
    button(content)
        .width(Length::Fill)
        .padding(pad_xy)
        .on_press_maybe(msg)
        .style(move |theme, status| {
            let mut style = paint(theme, status);
            if let Some(iced::Background::Color(card)) = style.background {
                style.background = Some(light.on(card, k.accent, Side::Right));
            }
            style
        })
        .into()
}

/// Pastel icon badge background & glyph colour for a browser.
fn browser_palette(id: &str, dark: bool) -> (Color, Color) {
    match id {
        "firefox" | "brave" | "opera" | "vivaldi" => {
            if dark {
                (Color::from_rgba8(251, 146, 60, 0.22), rgb(0xfdba74))
            } else {
                (rgb(0xffe2cc), rgb(0xc2410c))
            }
        }
        "librewolf" | "floorp" => {
            if dark {
                (Color::from_rgba8(167, 139, 250, 0.22), rgb(0xc4b5fd))
            } else {
                (rgb(0xe9defc), rgb(0x6d28d9))
            }
        }
        _ => {
            if dark {
                (Color::from_rgba8(96, 165, 250, 0.22), rgb(0x93c5fd))
            } else {
                (rgb(0xdde8ff), rgb(0x1d4ed8))
            }
        }
    }
}

/// How a Vault card's state pill is coloured.
#[derive(Clone, Copy)]
enum BadgeState {
    Locked,
    Unlocked,
    Neutral,
}

/// Its words fade in (`come`, 0 to 1) when they've just changed.
fn vault_badge<'a>(k: Colors, state: BadgeState, label_str: &str, come: f32) -> El<'a> {
    let (fg, bg) = match state {
        BadgeState::Locked => {
            if k.dark {
                (rgb(0xffd479), Color::from_rgba8(255, 185, 70, 0.22))
            } else {
                (rgb(0x8a4b00), Color::from_rgba8(255, 200, 120, 0.48))
            }
        }
        BadgeState::Unlocked => {
            if k.dark {
                (rgb(0x6ee7b7), Color::from_rgba8(74, 222, 128, 0.22))
            } else {
                (rgb(0x0f5b33), Color::from_rgba8(120, 220, 160, 0.48))
            }
        }
        BadgeState::Neutral => (k.secondary, alpha(k.secondary, 0.14)),
    };
    let fg = alpha(fg, come);
    let words = strong(label_str, 11, fg);
    let content: El = match state {
        BadgeState::Neutral => words.into(),
        BadgeState::Locked => lock_and(Icon::Lock, words, fg),
        BadgeState::Unlocked => lock_and(Icon::LockOpen, words, fg),
    };
    // On the card's own colour, whatever light is behind it.
    container(content)
        .padding([3, 9])
        .style(fill(mix(k.card, Color { a: 1., ..bg }, bg.a), 999.))
        .into()
}

fn lock_and<'a>(lock: Icon, words: iced::widget::Text<'a>, fg: Color) -> El<'a> {
    row![icon(lock, 11).color(fg), words]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
}

/// One browser row in the Vault split view: `(browser, folders, whole, protected, size)`.
type VaultBrowserSpec = (
    &'static sauron::browsers::Browser,
    Vec<PathBuf>,
    bool,
    bool,
    Option<u64>,
);
