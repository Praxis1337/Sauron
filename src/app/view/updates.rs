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
    /// The update pop-up while no newer release is known: the installed
    /// version and a way to check.
    pub(super) fn update_check_sheet(&self, k: Colors) -> El<'_> {
        let emblem = container(icon(Icon::Snowflake, 26).color(k.accent))
            .width(50)
            .height(50)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(boxed(k.tint(k.accent), alpha(k.accent, 0.35), 0.75, 14.));
        let status = if self.update_status.is_empty() {
            "BeauCold only installs releases signed by its maintainers."
        } else {
            self.update_status.as_str()
        };
        let mut content = column![
            emblem,
            strong("Software update", 16, k.text),
            mono(
                format!("BeauCold {}", beaucold::updates::installed()),
                k.secondary
            )
            .size(12),
        ]
        .spacing(8)
        .width(Length::Fill)
        .align_x(Alignment::Center);
        if self.update_checking {
            content = content.push(
                container(column![label(status, 12, k.text), self.working_bar(k)].spacing(8))
                    .width(Length::Fill)
                    .padding([10, 12])
                    .style(boxed(k.window, k.separator, 0.5, 8.)),
            );
        } else {
            content = content.push(
                label(status, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        let actions = row![
            fill_w(),
            btn(k, Btn::Push, None, "Close", Some(Msg::Close)),
            btn(
                k,
                Btn::Primary,
                Some(Icon::Refresh),
                "Check for updates",
                (!self.update_busy && !self.update_checking).then_some(Msg::CheckUpdates),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        container(column![content, actions].spacing(16))
            .padding(pad(22., 22., 20., 22.))
            .into()
    }

    /// Style A update popup: full-bleed hero banner from R2 when available,
    /// falling back to a centered Snowflake hero, above a grouped changelog.
    pub(super) fn update_sheet(&self, k: Colors) -> El<'_> {
        if self.update_release.is_none() {
            return self.update_check_sheet(k);
        }
        let (version, build, notes) = self
            .update_release
            .as_ref()
            .map(|r| (r.version.as_str(), r.build, r.notes.as_slice()))
            .unwrap_or_default();
        let installed = beaucold::updates::installed();
        let version_pill = container(
            row![
                mono(installed, k.secondary).size(11),
                label("→", 11, k.accent),
                mono(version, k.text).size(11),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([3, 10])
        .style(boxed(k.window, k.separator, 0.5, 999.));
        let signed_pill = |text_label: &str| {
            container(
                row![
                    icon(Icon::Verified, 12).color(k.success),
                    label(text_label, 11, k.success).font(ui_font(Weight::Medium)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 9])
            .style(fill(k.tint(k.success), 999.))
        };

        let mut root = Column::new().width(Length::Fill);
        let mut content = Column::new().spacing(14).width(Length::Fill);

        if let Some(handle) = &self.update_banner {
            let hero = image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(126.))
                .content_fit(iced::ContentFit::Cover);
            root = root.push(hero).push(hline(k));
            let header = row![
                row![
                    strong(format!("BeauCold {version}"), 16, k.text),
                    signed_pill("Signed"),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                fill_w(),
                version_pill,
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            content = content.push(header);
        } else {
            let emblem = container(icon(Icon::Snowflake, 26).color(k.accent))
                .width(50)
                .height(50)
                .align_x(iced::alignment::Horizontal::Center)
                .align_y(iced::alignment::Vertical::Center)
                .style(boxed(k.tint(k.accent), alpha(k.accent, 0.35), 0.75, 14.));
            let badges = row![version_pill, signed_pill("Signed release")]
                .spacing(8)
                .align_y(Alignment::Center);
            let fallback_hero = column![
                emblem,
                strong(format!("BeauCold {version}"), 16, k.text),
                badges,
            ]
            .spacing(8)
            .width(Length::Fill)
            .align_x(Alignment::Center);
            content = content.push(container(fallback_hero).padding(pad(6., 0., 2., 0.)));
        }

        let mut changes = Column::new().spacing(7).width(Length::Fill);
        if notes.is_empty() {
            let empty = "Signed release ready to install. No release notes for this build.";
            changes = changes.push(
                label(empty, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        } else {
            for note in notes {
                changes = changes.push(
                    row![label("•", 13, k.accent), label(note, 12, k.text)]
                        .spacing(8)
                        .align_y(Alignment::Start),
                );
            }
        }
        let notes_header = row![
            strong("What's new", 12, k.secondary),
            fill_w(),
            mono(format!("build #{build}"), k.tertiary).size(11),
        ]
        .align_y(Alignment::Center);
        let notes_list = container(scrollable(container(changes).padding([10, 12])).style(rail(k)))
            .max_height(170.);
        let notes_card = container(column![
            container(notes_header).padding([8, 12]),
            hline(k),
            notes_list,
        ])
        .width(Length::Fill)
        .style(boxed(k.window, k.separator, 0.5, 10.));
        content = content.push(notes_card);

        if self.update_busy || self.update_checking {
            let progress = container(
                column![label(&self.update_status, 12, k.text), self.working_bar(k)].spacing(8),
            )
            .width(Length::Fill)
            .padding([10, 12])
            .style(boxed(k.window, k.separator, 0.5, 8.));
            content = content.push(progress);
        } else if self.update_release.is_some()
            && !self.update_status.is_empty()
            && !self.update_status.starts_with("Version ")
        {
            let err_box = container(
                row![
                    icon(Icon::AlertTriangle, 14).color(k.danger),
                    label(&self.update_status, 12, k.danger),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(fill(k.tint(k.danger), 8.));
            content = content.push(err_box);
        }

        let idle =
            !self.busy && !self.installing_helper && !self.update_busy && !self.update_checking;
        let install_label = if self.update_busy {
            "Installing…"
        } else {
            "Install and restart"
        };
        let actions = row![
            fill_w(),
            btn(
                k,
                Btn::Push,
                None,
                "Later",
                idle.then_some(Msg::UpdateLater),
            ),
            btn(
                k,
                Btn::Primary,
                Some(Icon::Download),
                install_label,
                idle.then_some(Msg::DownloadUpdate),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        content = content.push(actions);

        root.push(container(content).padding(pad(16., 22., 20., 22.)))
            .into()
    }
}
