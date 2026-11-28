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
    /// The top of an update dialog: the release's verified banner (when
    /// `use_banner` is true and one was published), or a still of the welcome
    /// washes with a small caption and a serif title over it.
    pub(super) fn update_hero<'a>(
        &self,
        kicker: String,
        title: String,
        height: f32,
        use_banner: bool,
    ) -> El<'a> {
        let radius = iced::border::Radius {
            top_left: 18.,
            top_right: 18.,
            bottom_right: 0.,
            bottom_left: 0.,
        };
        let custom_banner = use_banner.then(|| self.update_banner.clone()).flatten();
        let has_banner = custom_banner.is_some();
        // Match the 880x252 banner aspect ratio on the 460px sheet (~132px tall)
        // so left/right artwork and text are never cropped off.
        let hero_h = if has_banner { 132. } else { height };
        let mut picture = image(custom_banner.unwrap_or_else(super::super::welcome::still))
            .width(Length::Fill)
            .height(hero_h)
            .content_fit(iced::ContentFit::Cover);
        // Custom banners already have only their top two corners alpha-masked in
        // `prepare_banner()`; iced's image border_radius rounds all four corners.
        if !has_banner {
            picture = picture.border_radius(radius);
        }
        let close = button(icon(Icon::X, 13).color(Color::WHITE))
            .padding(8)
            .on_press_maybe((!self.update_busy).then_some(Msg::Close))
            .style(|_: &Theme, _| button::Style {
                background: Some(Color::from_rgba(0., 0., 0., 0.22).into()),
                border: iced::Border {
                    radius: 8.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        let mut stack = iced::widget::Stack::new().push(picture);
        if !has_banner {
            let words = column![
                text(kicker.to_uppercase())
                    .size(11)
                    .font(ui_font(Weight::Semibold))
                    .color(Color::from_rgb8(0xe9, 0xd9, 0xc6)),
                text(title)
                    .size(32)
                    .font(crate::theme::serif_font())
                    .color(Color::WHITE),
            ]
            .spacing(4);
            stack = stack.push(
                container(words)
                    .width(Length::Fill)
                    .height(hero_h)
                    .align_y(alignment::Vertical::Bottom)
                    .padding(pad(0., 24., 20., 24.)),
            );
        }
        stack
            .push(
                container(close)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Right)
                    .padding(14),
            )
            .into()
    }

    /// The update dialog without a release in hand: checking, up to date,
    /// or a check that failed.
    pub(super) fn update_check_sheet(&self, k: Colors) -> El<'_> {
        let installed = beaucold::updates::installed();
        let ring = |glyph: Icon, color: Color| -> El<'_> {
            container(icon(glyph, 28).color(color))
                .width(64)
                .height(64)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(alpha(color, 0.16), 32.))
                .into()
        };
        let serif = |s: String| -> El<'_> {
            text(s)
                .size(28)
                .font(crate::theme::serif_font())
                .color(k.text)
                .into()
        };
        let centred = |s: String| -> El<'_> {
            label(s, 13, k.secondary)
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        };
        let up_to_date = self.update_status == "Up to date";
        let failed = !self.update_checking && !self.update_status.is_empty() && !up_to_date;
        let (top, title, detail): (El, String, String) = if self.update_checking {
            (
                ring(Icon::Refresh, k.accent),
                "Checking for updates…".into(),
                "Looking for a newer signed release.".into(),
            )
        } else if up_to_date {
            (
                ring(Icon::Check, k.success),
                "You're up to date.".into(),
                format!("BeauCold {installed} is the newest version."),
            )
        } else if failed {
            (
                ring(Icon::AlertTriangle, k.danger),
                "Couldn't check for updates.".into(),
                self.update_status.clone(),
            )
        } else {
            (
                ring(Icon::Download, k.accent),
                "Software update".into(),
                format!("You have BeauCold {installed}."),
            )
        };
        let mut content = column![top, serif(title), centred(detail)]
            .spacing(10)
            .width(Length::Fill)
            .align_x(Alignment::Center);
        if self.update_checking {
            content = content.push(container(self.working_bar(k)).padding(pad(6., 40., 0., 40.)));
        } else {
            content = content.push(
                container(
                    row![
                        icon(Icon::Verified, 12).color(k.success),
                        label("Signed releases only", 11, k.secondary)
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([4, 10])
                .style(glass::card(k, 8., None)),
            );
        }
        let idle = !self.update_busy && !self.update_checking;
        let actions = row![
            btn(
                k,
                Btn::Push,
                Some(Icon::Refresh),
                if up_to_date || failed {
                    "Check again"
                } else {
                    "Check for updates"
                },
                idle.then_some(Msg::CheckUpdates),
            ),
            btn(k, Btn::Primary, None, "Done", Some(Msg::Close)),
        ]
        .spacing(8);
        container(
            column![
                content,
                container(actions)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center)
            ]
            .spacing(20),
        )
        .padding(pad(28., 24., 22., 24.))
        .into()
    }

    /// The update dialog with a release in hand: what's new and Install,
    /// or the install's steps while it runs.
    pub(super) fn update_sheet(&self, k: Colors) -> El<'_> {
        let Some(release) = self.update_release.as_ref() else {
            return self.update_check_sheet(k);
        };
        let installed = beaucold::updates::installed();
        if self.update_busy {
            return self.update_progress(k, &release.version);
        }
        let chip = |s: String, new: bool| -> El<'_> {
            container(mono(s, if new { k.accent } else { k.text }).size(12))
                .padding([4, 9])
                .style(glass::card(k, 8., new.then_some(alpha(k.accent, 0.14))))
                .into()
        };
        let versions = row![
            chip(installed.to_string(), false),
            icon(Icon::ChevronRight, 13).color(k.tertiary),
            chip(release.version.clone(), true),
            fill_w(),
            icon(Icon::Verified, 13).color(k.success),
            label("Signed by the comrades", 12, k.success),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        // Each note as clean text; "Title: detail" notes get a bold title.
        let mut items = Column::new().spacing(10);
        if release.notes.is_empty() {
            items = items.push(label(
                "No notes were published with this release.",
                12,
                k.secondary,
            ));
        }
        for note in &release.notes {
            let (title, detail) = match note.split_once(": ") {
                Some((t, d)) if t.len() <= 40 => (Some(t), d),
                _ => (None, note.as_str()),
            };
            let mut words = Column::new().spacing(2).width(Length::Fill);
            if let Some(t) = title {
                words = words.push(strong(t, 13, k.text));
            }
            words = words.push(label(
                detail,
                12,
                if title.is_some() { k.secondary } else { k.text },
            ));
            items = items.push(words);
        }
        let notes = container(scrollable(items).style(rail(k))).max_height(190.);
        let mut body = column![
            versions,
            row![
                caption(k, "What's new"),
                fill_w(),
                mono(format!("build {}", release.build), k.tertiary).size(11)
            ]
            .align_y(Alignment::Center)
            .padding(pad(8., 0., 0., 0.)),
            notes,
        ]
        .spacing(10);
        if !self.update_status.is_empty()
            && !self.update_status.starts_with("Version ")
            && self.update_status != "Up to date"
        {
            body = body.push(
                container(
                    row![
                        icon(Icon::AlertTriangle, 14).color(k.danger),
                        label(&self.update_status, 12, k.danger),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(fill(k.tint(k.danger), 10.)),
            );
        }
        let idle = !self.busy && !self.installing_helper && !self.update_checking;
        body = body.push(
            row![
                btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Install and restart",
                    idle.then_some(Msg::DownloadUpdate)
                ),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Later",
                    idle.then_some(Msg::UpdateLater)
                ),
            ]
            .spacing(8)
            .padding(pad(8., 0., 0., 0.)),
        );
        column![
            self.update_hero(
                "New version".into(),
                format!("BeauCold {}", release.version),
                150.,
                true,
            ),
            container(body).padding(pad(18., 22., 20., 22.)),
        ]
        .into()
    }

    /// The install's steps, the current one lit and moving.
    pub(super) fn update_progress(&self, k: Colors, version: &str) -> El<'_> {
        use beaucold::updates::{INSTALLING, RESTARTING};
        let stage = self.update_stage.load(std::sync::atomic::Ordering::Relaxed);
        // Downloading checks the signature at its end, so both light together.
        let current = match stage {
            RESTARTING => 3,
            INSTALLING => 2,
            _ => 0,
        };
        let names = [
            "Downloading",
            "Signature checked",
            "Installing",
            "Restarting BeauCold",
        ];
        let mut steps = Column::new().spacing(4);
        for (i, name) in names.into_iter().enumerate() {
            let done = i < current;
            let now = i == current;
            let badge: El = if done {
                container(icon(Icon::Check, 12).color(k.success))
                    .width(24)
                    .height(24)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(fill(alpha(k.success, 0.18), 12.))
                    .into()
            } else {
                container(strong(
                    i + 1,
                    11,
                    if now { Color::WHITE } else { k.tertiary },
                ))
                .width(24)
                .height(24)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(if now {
                    fill(k.accent, 12.)
                } else {
                    fill(alpha(k.text, 0.06), 12.)
                })
                .into()
            };
            let mut words = Column::new().spacing(6).width(Length::Fill).push(if now {
                strong(name, 13, k.text)
            } else {
                label(name, 13, if done { k.text } else { k.secondary })
            });
            if now {
                words = words.push(self.working_bar(k));
            }
            steps = steps.push(
                row![badge, words]
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .padding([6, 0]),
            );
        }
        column![
            self.update_hero(
                format!("Updating to {version}"),
                "Almost there.".into(),
                110.,
                false,
            ),
            container(
                column![
                    steps,
                    label(
                        "Your folders stay as they are. BeauCold restarts by itself when it's done.",
                        12,
                        k.secondary
                    ),
                ]
                .spacing(14)
            )
            .padding(pad(18., 22., 22., 22.)),
        ]
        .into()
    }
}
