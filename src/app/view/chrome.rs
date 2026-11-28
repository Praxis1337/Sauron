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
    /// The sidebar: window controls, the name, the pages, and the state of
    /// monitoring at the bottom.
    pub(super) fn sidebar(&self, k: Colors) -> El<'_> {
        let mut nav = Column::new().spacing(2);
        for (tab, glyph, name) in [
            (Tab::Home, Icon::Desktop, "Home"),
            (Tab::Monitor, Icon::Radar, "Monitor"),
            (Tab::LogTime, Icon::Activity, "Log time"),
            (Tab::Vault, Icon::Lock, "Vault"),
            (Tab::Share, Icon::Download, "Share"),
            (Tab::Settings, Icon::Settings, "Settings"),
        ] {
            let on = self.tab == tab;
            if self.compact() {
                // Icons only; a dot marks unseen alerts.
                let mut glyph_row =
                    row![icon(glyph, 17).color(if on { k.text } else { k.secondary })]
                        .spacing(3)
                        .align_y(Alignment::Start);
                if tab == Tab::Monitor && self.unseen > 0 {
                    glyph_row = glyph_row.push(dot(k.accent, 6.));
                }
                if tab == Tab::Share && self.share.pending_offers() > 0 {
                    glyph_row = glyph_row.push(dot(k.accent, 6.));
                }
                nav = nav.push(
                    button(
                        container(glyph_row)
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .width(Length::Fill)
                    .padding([10, 0])
                    .on_press(Msg::Tab(tab))
                    .style(button_paint(k, Btn::Nav(on))),
                );
                continue;
            }
            let mut item = row![
                icon(glyph, 16).color(if on { k.text } else { k.secondary }),
                text(name)
                    .size(13)
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium })),
                fill_w(),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if tab == Tab::Monitor && self.unseen > 0 {
                item = item.push(
                    container(strong(self.unseen.min(99), 10, Color::WHITE))
                        .padding([1, 6])
                        .style(fill(k.accent, 999.)),
                );
            }
            if tab == Tab::Share && self.share.pending_offers() > 0 {
                item = item.push(
                    container(strong(
                        self.share.pending_offers().min(99),
                        10,
                        Color::WHITE,
                    ))
                    .padding([1, 6])
                    .style(fill(k.accent, 999.)),
                );
            }
            nav = nav.push(
                button(item)
                    .width(Length::Fill)
                    .padding([9, 10])
                    .on_press(Msg::Tab(tab))
                    .style(button_paint(k, Btn::Nav(on))),
            );
        }
        let brand = row![
            icon(Icon::Shield, 18).color(k.accent),
            text("BeauCold")
                .size(21)
                .color(k.text)
                .font(crate::theme::serif_font()),
        ]
        .spacing(9)
        .align_y(Alignment::Center);
        let compact = self.compact();
        let brand: El = if compact {
            container(icon(Icon::Shield, 18).color(k.accent))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            brand.into()
        };
        let edge_pad = if compact { 10. } else { 12. };
        let side_bg = if k.dark { rgb(0x1f1e1d) } else { rgb(0xefece3) };
        let edge = if k.dark { rgb(0x33322f) } else { rgb(0xe3dfd3) };
        let sep = container(Space::new().width(Length::Fill).height(1)).style(fill(edge, 0.));
        let divider = container(sep).padding(pad(4., 4., 4., 4.));
        let column = column![
            container(self.traffic_lights(k)).padding(pad(
                4.,
                if compact { 0. } else { 4. },
                20.,
                if compact { 0. } else { 4. }
            )),
            container(brand).padding(pad(0., 6., 18., if compact { 0. } else { 6. })),
            nav,
            Space::new().height(Length::Fill),
            self.discord_line(k, side_bg),
            divider,
            self.quiet_line(k),
        ]
        .height(Length::Fill)
        .padding(pad(10., edge_pad, 14., edge_pad));
        let side = container(column)
            .width(self.side_width())
            .height(Length::Fill)
            .style(move |_: &Theme| container::Style {
                background: Some(side_bg.into()),
                // Rounded where it meets the window's own corners.
                border: iced::Border {
                    radius: iced::border::Radius {
                        top_left: 12.,
                        top_right: 0.,
                        bottom_right: 0.,
                        bottom_left: 12.,
                    },
                    ..Default::default()
                },
                ..Default::default()
            });
        let line = container(Space::new().width(1).height(Length::Fill)).style(fill(edge, 0.));
        mouse_area(row![side, line])
            .on_press(Msg::TitlePress)
            .into()
    }

    /// Quiet sidebar row right above the status line for contributing, feature
    /// requests, and bug reports on the PRAXIS club Discord.
    pub(super) fn discord_line(&self, k: Colors, side_bg: Color) -> El<'_> {
        let discord = if k.dark { rgb(0x7280ff) } else { rgb(0x5865f2) };
        let content: El = if self.compact() {
            container(mini_glyph(MiniKind::Discord(side_bg), 16., discord))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            row![
                mini_glyph(MiniKind::Discord(side_bg), 15., discord),
                text("Contribute & bugs")
                    .size(12)
                    .color(k.secondary)
                    .font(ui_font(Weight::Medium)),
                fill_w(),
                icon(Icon::ExternalLink, 11).color(k.tertiary),
            ]
            .spacing(9)
            .align_y(Alignment::Center)
            .into()
        };
        button(content)
            .width(Length::Fill)
            .padding([8, 10])
            .on_press(Msg::ShowDiscord)
            .style(button_paint(k, Btn::Nav(false)))
            .into()
    }

    /// One quiet line at the bottom of the sidebar: is everything fine on
    /// this post? Opens the session's status.
    pub(super) fn quiet_line(&self, k: Colors) -> El<'_> {
        let (color, state) = if !self.active() {
            (k.tertiary, "Checks are paused".to_string())
        } else if self.unseen > 0 {
            (
                k.accent,
                format!(
                    "{} thing{} to review",
                    self.unseen,
                    if self.unseen == 1 { "" } else { "s" }
                ),
            )
        } else {
            (k.success, "All good on this post".to_string())
        };
        let content: El = if self.compact() {
            container(dot(color, 9.))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            row![dot(color, 7.), label(state, 12, k.secondary)]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
        };
        button(content)
            .width(Length::Fill)
            .padding([8, 10])
            .on_press(Msg::Status(None))
            .style(button_paint(k, Btn::Nav(false)))
            .into()
    }

    pub(super) fn traffic_lights(&self, k: Colors) -> El<'_> {
        let light = |color: u32, glyph: Icon, msg: Msg| -> El<'_> {
            let mark: El = if self.traffic_hover {
                icon(glyph, 9).color(alpha(Color::BLACK, 0.6)).into()
            } else {
                Space::new().width(0).height(0).into()
            };
            button(
                container(mark)
                    .width(12)
                    .height(12)
                    .align_x(iced::alignment::Horizontal::Center)
                    .align_y(iced::alignment::Vertical::Center),
            )
            .padding(0)
            .width(12)
            .height(12)
            .on_press(msg)
            .style(button_paint(k, Btn::Light(crate::theme::rgb(color))))
            .into()
        };
        mouse_area(
            row![
                light(0xff5f57, Icon::X, Msg::Background),
                light(0xfebc2e, Icon::Minus, Msg::Minimize),
                light(0x28c840, Icon::Plus, Msg::ToggleMaximize),
            ]
            .spacing(8),
        )
        .on_enter(Msg::TrafficHover(true))
        .on_exit(Msg::TrafficHover(false))
        .into()
    }

    pub(super) fn status_bar(&self, k: Colors) -> El<'_> {
        let note: El = if self.notice.is_empty() {
            Space::new().width(0).height(0).into()
        } else {
            row![
                icon(Icon::InfoCircle, 12).color(k.secondary),
                label(&self.notice, 11, k.secondary)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .into()
        };
        let grip = mouse_area(container(icon(Icon::Resize, 12).color(k.tertiary)).padding([4, 6]))
            .on_press(Msg::StartResize)
            .interaction(mouse::Interaction::Grab);
        container(row![note, fill_w(), grip].align_y(Alignment::Center))
            .width(Length::Fill)
            .padding(pad(2., 4., 2., 16.))
            .into()
    }

    /// An indeterminate bar while a lock or unlock is running.
    pub(super) fn working_bar(&self, k: Colors) -> El<'_> {
        let p = (self.t() / 1.3).fract();
        let lead = (ease_out(p) * 75.) as u16 + 1;
        let tail = 100u16.saturating_sub(lead + 24).max(1);
        container(row![
            Space::new().width(Length::FillPortion(lead)).height(4),
            container(Space::new().width(Length::Fill).height(4))
                .width(Length::FillPortion(24))
                .style(fill(k.accent, 2.)),
            Space::new().width(Length::FillPortion(tail)).height(4),
        ])
        .style(fill(k.separator, 2.))
        .into()
    }
}
