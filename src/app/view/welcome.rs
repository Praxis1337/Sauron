#![allow(unused_imports)]
use super::super::{
    glass, halo, qr, story, welcome, App, FaceCheck, Guide, Modal, Msg, PhoneFill, PhoneRun,
    PhoneStep, Setup, Switch, UnlockHow, VaultPick,
};
use super::{
    widgets::*, Detector, El, BAR, INSPECTOR, INSPECTOR_NARROW, MAX_CONTENT, SETTINGS_NAV, SIDEBAR,
    SIDEBAR_COMPACT, WINDOW_RADIUS,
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
    /// The welcome screen leaving: its snapshot melts into a blurred copy
    /// while everything fades away and drifts slightly closer.
    pub(super) fn welcome_blur<'a>(
        &self,
        w: &welcome::Welcome,
        (sharp, soft): &(iced::widget::image::Handle, iced::widget::image::Handle),
    ) -> El<'a> {
        let t = w
            .leaving
            .map_or(0., |at| at.elapsed().as_secs_f32() / welcome::LEAVE);
        // Blurs quickly, then fades.
        let blur = ease_out(t / 0.45);
        let gone = ease_out((t - 0.15) / 0.85);
        let zoom = 1. + 0.04 * ease_out(t);
        let layer = |handle: &iced::widget::image::Handle, opacity: f32| -> El<'a> {
            image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(iced::ContentFit::Fill)
                .opacity(opacity)
                .scale(zoom)
                .into()
        };
        iced::widget::Stack::new()
            .push(layer(soft, 1. - gone))
            .push(layer(sharp, (1. - blur) * (1. - gone)))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// The welcome screen: warm washes drifting in, then the words, each
    /// easing up into place, then the button. It fades and settles in
    /// instead of appearing at once, and fades out when it's done.
    pub(super) fn welcome_view(&self, w: &welcome::Welcome) -> El<'_> {
        let t = w.start.elapsed().as_secs_f32();
        let appear = ease_out(t / 0.8);
        let leave = w.leaving.map_or(0., |at| {
            ease_out(at.elapsed().as_secs_f32() / welcome::LEAVE)
        });
        let shown = appear * (1. - leave);
        let picture = image(welcome::frame(t))
            .content_fit(iced::ContentFit::Cover)
            .width(Length::Fill)
            .height(Length::Fill)
            .opacity(shown)
            // Settles from slightly zoomed in; drifts on a little as it leaves.
            .scale(1.06 - 0.06 * appear + 0.03 * leave)
            .border_radius(WINDOW_RADIUS);
        let sans = ui_font(Weight::Medium);
        let serif = crate::theme::serif_font();
        // The reveal: the title glides down from slightly larger into place,
        // then the line under it and the button follow.
        let kicker = ease_out((t - 0.5) / 0.9) * shown;
        let title_in = ease_out((t - 0.7) / 1.3);
        let sub_in = ease_out((t - 1.5) / 0.9);
        let button_alpha = ease_out((t - 3.2) / 0.8) * shown;
        // What's new, one card after another.
        let highlight =
            |i: usize, glyph: Icon, title: &'static str, detail: &'static str| -> El<'_> {
                let p = ease_out((t - 2.0 - i as f32 * 0.18) / 0.8) * shown;
                let card = container(
                    column![
                        icon(glyph, 16).color(Color::from_rgba8(0xe8, 0x96, 0x7a, p)),
                        text(title)
                            .size(13)
                            .font(ui_font(Weight::Semibold))
                            .color(Color::from_rgba8(245, 240, 230, p)),
                        text(detail)
                            .size(12)
                            .color(Color::from_rgba8(190, 180, 166, p)),
                    ]
                    .spacing(5),
                )
                .width(Length::Fill)
                // The same height for all, however their lines wrap.
                .height(104)
                .padding([12, 14])
                .style(move |_: &Theme| container::Style {
                    background: Some(Color::from_rgba(1., 1., 1., 0.06 * p).into()),
                    border: iced::Border {
                        color: Color::from_rgba(1., 1., 1., 0.10 * p),
                        width: 1.,
                        radius: 12.into(),
                    },
                    ..Default::default()
                });
                // Each card settles upward as it appears.
                container(card)
                    .padding(pad((1. - p) * 10., 0., 0., 0.))
                    .into()
            };
        let cards = vec![
            highlight(
                0,
                Icon::Desktop,
                "New look",
                "A calm design, rounded window and warm themes.",
            ),
            highlight(
                1,
                Icon::Radar,
                "Home & Monitor",
                "Your post at a glance, details when you need them.",
            ),
            highlight(
                2,
                Icon::Settings,
                "Your colour",
                "Pick an accent; controls now move smoothly.",
            ),
            highlight(
                3,
                Icon::Lock,
                "Clearer unlocking",
                "Plain errors, and stray files cleared safely.",
            ),
        ];
        // Four across, or two by two in a small window.
        let per_row = if self.window_size.width < 820. { 2 } else { 4 };
        let highlights = container(
            container(grid_of(cards, per_row)).max_width(if per_row == 4 { 760. } else { 400. }),
        )
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Center);
        let accent = self.k().accent;
        let start = button(
            text("Get started")
                .size(14)
                .font(ui_font(Weight::Semibold))
                .color(Color::from_rgba(1., 1., 1., button_alpha)),
        )
        .padding([10, 24])
        .on_press_maybe((button_alpha > 0.5 && w.leaving.is_none()).then_some(Msg::WelcomeDone))
        .style(move |_: &Theme, status| button::Style {
            background: Some(
                alpha(
                    if status == button::Status::Hovered {
                        crate::theme::mix(accent, Color::WHITE, 0.1)
                    } else {
                        accent
                    },
                    button_alpha,
                )
                .into(),
            ),
            border: iced::Border {
                radius: 10.into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let version = beaucold::updates::installed().to_uppercase();
        let lines = column![
            text(format!("BEAUCOLD {version}"))
                .size(13)
                .font(sans)
                .color(Color::from_rgba8(190, 172, 150, kicker)),
            // A fixed-height slot, so nothing moves while the title shrinks.
            container(
                text("The UI overhaul.")
                    .size(64. * (1.14 - 0.14 * title_in))
                    .font(serif)
                    .color(Color::from_rgba8(245, 240, 230, title_in * shown)),
            )
            .height(100)
            .align_y(alignment::Vertical::Center),
            container(
                text("A calmer home for your post on the cluster.")
                    .size(16)
                    .font(sans)
                    .color(Color::from_rgba8(200, 190, 176, sub_in * shown)),
            )
            .padding(pad((1. - sub_in) * 10., 0., 0., 0.)),
            container(highlights).padding(pad(26., 0., 0., 0.)),
            container(start).padding(pad(22., 0., 0., 0.)),
        ]
        .spacing(8)
        .align_x(Alignment::Center)
        .width(Length::Fill);
        iced::widget::Stack::new()
            .push(picture)
            .push(
                container(lines)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_y(alignment::Vertical::Center)
                    .padding([0, 40]),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}
