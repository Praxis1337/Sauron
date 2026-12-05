//! Stationary, animated Cluster Share card shown on the Home page.

use super::grid::caps;
use super::share_canvas::{
    RailMode, ShareBadgeCanvas, ShareBadgeKind, ShareProgressRail, ShareTopBeam,
};
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, button_paint, mix, pad, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, canvas, column, container, row, Column, Row, Space, Stack},
    Alignment, Color, Length, Theme,
};
use sauron::share::{crypto::format_pin, format_bytes, TransferDirection, TransferState};

#[derive(Clone, Copy)]
enum TileTone {
    Normal,
    Accent,
    Success,
    OfferGlow,
}

fn share_card_paint(
    k: Colors,
    tone: TileTone,
    t: f32,
    look: super::grid::TileLook,
) -> impl Fn(&Theme) -> container::Style + Copy {
    move |_| {
        let base_bg = if k.dark { rgb(0x30302e) } else { Color::WHITE };
        let (edge, shadow) = match tone {
            TileTone::Normal => (
                if k.dark { rgb(0x3a3936) } else { rgb(0xe8e3d7) },
                iced::Shadow::default(),
            ),
            TileTone::Accent => (
                alpha(k.accent, if k.dark { 0.42 } else { 0.34 }),
                iced::Shadow {
                    color: alpha(k.accent, if k.dark { 0.16 } else { 0.12 }),
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
            ),
            TileTone::Success => (
                alpha(k.success, if k.dark { 0.42 } else { 0.34 }),
                iced::Shadow {
                    color: alpha(k.success, if k.dark { 0.15 } else { 0.12 }),
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
            ),
            TileTone::OfferGlow => {
                let pulse = 0.5 + 0.5 * (t * 2.8).sin();
                (
                    alpha(k.accent, if k.dark { 0.34 } else { 0.28 } + pulse * 0.28),
                    iced::Shadow {
                        color: alpha(k.accent, (if k.dark { 0.14 } else { 0.10 }) + pulse * 0.10),
                        offset: iced::Vector::new(0.0, 6.0),
                        blur_radius: 16.0 + pulse * 10.0,
                    },
                )
            }
        };
        let shade = if k.dark { Color::WHITE } else { Color::BLACK };
        let bg = if look.hovered {
            mix(base_bg, shade, if k.dark { 0.06 } else { 0.03 })
        } else {
            base_bg
        };
        let (edge, shadow) = look.edge_and_shadow(k, edge, shadow);
        container::Style {
            background: Some(bg.into()),
            text_color: Some(k.text),
            border: iced::Border {
                color: edge,
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow,
            ..Default::default()
        }
    }
}

fn compact_eta(remaining_bytes: u64, bytes_per_sec: u64) -> Option<String> {
    if bytes_per_sec == 0 || remaining_bytes == 0 {
        return None;
    }
    let secs = (remaining_bytes / bytes_per_sec).max(1);
    if secs < 60 {
        Some(format!("{secs} s left"))
    } else {
        Some(format!("{} min left", secs.div_ceil(60)))
    }
}

pub(super) fn single_line<'a>(s: impl ToString, size: u16, color: Color) -> El<'a> {
    container(label(s, size, color).wrapping(iced::widget::text::Wrapping::None))
        .width(Length::Fill)
        .clip(true)
        .into()
}

impl App {
    /// The animated Share widget: live upload/download progress, the radar
    /// while listening, incoming offers, and a check inside the badge when
    /// done. Square: badge on top, words below. Wide: a big badge beside
    /// the words.
    pub(super) fn home_share_card(
        &self,
        k: Colors,
        t: f32,
        shape: sauron::home_layout::Shape,
        h: f32,
        look: super::grid::TileLook,
    ) -> El<'_> {
        use sauron::home_layout::Shape;
        let vault_on = self.share_uses_vault();
        let vault_locked = self.share_vault_locked();
        let peer_count = self.share.peers.len();
        let recv_peers = self.share.peers.iter().filter(|p| p.receiving).count();
        let pending_n = self.share.pending_offers();

        let pill = |text_val: String, fg: Color, bg: Color, edge: Color, is_mono: bool| -> El<'_> {
            let content: El<'_> = if is_mono {
                mono(text_val, fg).size(11).into()
            } else {
                strong(text_val, 11, fg).into()
            };
            container(content)
                .padding([2, 8])
                .style(boxed(bg, edge, 1.0, 999.0))
                .into()
        };

        let host_bg = if k.dark { rgb(0x3a3936) } else { rgb(0xf3efe5) };
        let pulse_alpha = 0.70 + 0.30 * (t * 3.4).sin().abs();

        let badge_kind: ShareBadgeKind;
        let card_tone: TileTone;
        let beam: Option<(Color, bool)>;
        let rail_mode: Option<RailMode>;
        let top_chip: Option<El<'_>>;
        let dot_color: Color;
        let primary_line: String;
        let secondary_line: String;
        let secondary_color: Color;
        let mut clickable_pin = false;

        if let Some(tr) = self.share.active_transfer() {
            let is_recv = tr.direction == TransferDirection::Receive;
            let active_color = if is_recv { k.success } else { k.accent };
            let soft_bg = alpha(active_color, if k.dark { 0.16 } else { 0.13 });
            let soft_edge = alpha(active_color, if k.dark { 0.38 } else { 0.32 });
            badge_kind = if is_recv {
                ShareBadgeKind::Receiving
            } else {
                ShareBadgeKind::Sending
            };
            card_tone = if is_recv {
                TileTone::Success
            } else {
                TileTone::Accent
            };
            beam = Some((active_color, is_recv));
            dot_color = alpha(active_color, pulse_alpha);
            secondary_color = k.tertiary;

            let name = truncate_tail(&tr.name, 16);
            match tr.state {
                TransferState::Active {
                    done_bytes,
                    bytes_per_sec,
                } => {
                    let has_total = tr.total_bytes > 0;
                    let frac = if has_total {
                        (done_bytes as f32 / tr.total_bytes as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let pct = (frac * 100.0).round() as u32;
                    let arrow = if is_recv { "↓" } else { "↑" };
                    let chip_text = if has_total {
                        format!("{arrow} {pct}%")
                    } else if is_recv {
                        "↓ Live".to_string()
                    } else {
                        "↑ Live".to_string()
                    };
                    top_chip = Some(pill(chip_text, active_color, soft_bg, soft_edge, true));
                    primary_line = if is_recv {
                        format!("Receiving {name}")
                    } else {
                        format!("Sending {name}")
                    };
                    let mut parts = vec![format!(
                        "{} {}",
                        if is_recv { "from" } else { "to" },
                        tr.peer_host
                    )];
                    if bytes_per_sec > 0 {
                        parts.push(format!("{}/s", format_bytes(bytes_per_sec)));
                        if let Some(eta) =
                            compact_eta(tr.total_bytes.saturating_sub(done_bytes), bytes_per_sec)
                        {
                            parts.push(eta);
                        }
                    } else if has_total {
                        parts.push(format_bytes(done_bytes));
                    }
                    secondary_line = parts.join(" · ");
                    rail_mode = Some(if has_total {
                        RailMode::Progress {
                            frac,
                            color: active_color,
                            inbound: is_recv,
                        }
                    } else {
                        RailMode::Indeterminate {
                            color: active_color,
                        }
                    });
                }
                TransferState::WaitingAccept => {
                    top_chip = Some(pill(
                        "Waiting".to_string(),
                        active_color,
                        soft_bg,
                        soft_edge,
                        false,
                    ));
                    primary_line = format!("Waiting · {name}");
                    secondary_line = format!("for {} to accept", tr.peer_host);
                    rail_mode = Some(RailMode::Indeterminate {
                        color: active_color,
                    });
                }
                _ => {
                    top_chip = Some(pill(
                        if is_recv { "Starting" } else { "Pairing" }.to_string(),
                        active_color,
                        soft_bg,
                        soft_edge,
                        false,
                    ));
                    primary_line = if is_recv {
                        format!("Receiving {name}")
                    } else {
                        format!("Connecting · {name}")
                    };
                    secondary_line =
                        format!("{} {}", if is_recv { "from" } else { "to" }, tr.peer_host);
                    rail_mode = Some(RailMode::Indeterminate {
                        color: active_color,
                    });
                }
            }
        } else if let Some(offer) = self.share.pending_offer() {
            badge_kind = ShareBadgeKind::Offer;
            card_tone = TileTone::OfferGlow;
            beam = None;
            rail_mode = None;
            dot_color = alpha(k.accent, pulse_alpha);
            top_chip = Some(pill(
                if pending_n == 1 {
                    "1 offer".to_string()
                } else {
                    format!("{pending_n} offers")
                },
                Color::WHITE,
                k.accent,
                k.accent,
                false,
            ));
            let name = truncate_tail(&offer.name, 14);
            primary_line = if !offer.is_text && offer.total_bytes > 0 {
                format!("{name} ({})", format_bytes(offer.total_bytes))
            } else {
                name
            };
            secondary_line = format!("from {} · open to accept", offer.peer_host);
            secondary_color = k.tertiary;
        } else if let Some(done) = self.share.recent_done() {
            let is_recv = done.direction == TransferDirection::Receive;
            badge_kind = ShareBadgeKind::Done {
                elapsed: done.at.elapsed().as_secs_f32(),
            };
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = Some(RailMode::Done { color: k.success });
            dot_color = k.success;
            top_chip = Some(pill(
                if is_recv { "Saved" } else { "Sent" }.to_string(),
                k.success,
                alpha(k.success, if k.dark { 0.15 } else { 0.13 }),
                alpha(k.success, if k.dark { 0.36 } else { 0.30 }),
                false,
            ));
            primary_line = truncate_tail(&done.name, 20);
            secondary_line = if is_recv {
                if done.is_text {
                    format!("snippet from {}", done.peer_host)
                } else if done.saved_in_vault {
                    format!("saved to Vault · {}", format_bytes(done.total_bytes))
                } else {
                    format!("saved · {}", format_bytes(done.total_bytes))
                }
            } else if done.is_text {
                format!("sent snippet to {}", done.peer_host)
            } else {
                format!(
                    "sent · {} to {}",
                    format_bytes(done.total_bytes),
                    done.peer_host
                )
            };
            secondary_color = k.tertiary;
        } else if self.share.receiving {
            badge_kind = ShareBadgeKind::Listening;
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = alpha(k.success, pulse_alpha);
            top_chip = None;
            clickable_pin = !self.share.pin.is_empty();
            primary_line = if peer_count > 0 {
                format!("Listening · {peer_count} nearby")
            } else {
                "Listening for files".to_string()
            };
            if vault_on && vault_locked {
                secondary_line = "Vault locked · click to unlock".to_string();
                secondary_color = k.warning;
            } else if recv_peers > 0 {
                secondary_line = format!("{recv_peers} receiving · click code to copy");
                secondary_color = k.tertiary;
            } else {
                secondary_line = "Click code to copy".to_string();
                secondary_color = k.tertiary;
            }
        } else if peer_count > 0 {
            badge_kind = ShareBadgeKind::Nearby;
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.success;
            top_chip = Some(pill(
                truncate_tail(&self.share.local_host, 12),
                k.secondary,
                host_bg,
                k.separator,
                true,
            ));
            primary_line = format!(
                "{peer_count} post{} nearby",
                if peer_count == 1 { "" } else { "s" }
            );
            secondary_line = if recv_peers > 0 {
                format!("{recv_peers} receiving · receive off")
            } else {
                "Receive off · click to open".to_string()
            };
            secondary_color = k.tertiary;
        } else {
            badge_kind = ShareBadgeKind::Idle;
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.tertiary;
            top_chip = Some(pill(
                truncate_tail(&self.share.local_host, 12),
                k.tertiary,
                host_bg,
                k.separator,
                true,
            ));
            primary_line = "Ready · receive off".to_string();
            secondary_line = "Encrypted cluster LAN".to_string();
            secondary_color = k.tertiary;
        }

        let badge_size = match shape {
            Shape::Square | Shape::Tall => 40,
            Shape::Wide => 64,
            Shape::Large => 52,
        };
        let badge = clean_canvas(
            canvas(ShareBadgeCanvas {
                kind: badge_kind,
                t,
                k,
            })
            .width(badge_size)
            .height(badge_size),
        );
        // The code shows while listening; in Customize it isn't a button,
        // the whole widget is held.
        let has_pin = clickable_pin;
        let clickable_pin = clickable_pin && !look.editing;

        let mut title_row = row![strong("Share", 14, k.text)]
            .spacing(8)
            .align_y(Alignment::Center);
        if vault_on {
            let (tag_label, tag_color) = if vault_locked {
                ("Locked", k.warning)
            } else {
                ("Vault", k.success)
            };
            title_row = title_row.push(
                row![
                    icon(Icon::Lock, 10).color(tag_color),
                    label(tag_label, 10, tag_color),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            );
        }

        let status_row = row![
            dot(dot_color, 7.),
            single_line(primary_line.clone(), 12, k.secondary)
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let rail = |height: f32| -> El<'_> {
            match rail_mode {
                Some(mode) => clean_canvas(
                    canvas(ShareProgressRail {
                        mode,
                        t,
                        track: k.track,
                    })
                    .width(Length::Fill)
                    .height(height),
                ),
                None => Space::new().height(height).into(),
            }
        };

        // The code, as a button that copies it (or plain while customizing).
        let copied = self
            .share
            .pin_copied_at
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
        let pin_text = format_pin(&self.share.pin);
        let pin_button = |size: f32| -> El<'_> {
            let pin_color = if copied { k.success } else { k.accent };
            let inner: El<'_> = if copied {
                row![
                    icon(Icon::Check, 10).color(k.success),
                    strong("Copied", 11, k.success),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .into()
            } else {
                mono(pin_text.clone(), k.accent).size(size).into()
            };
            let chip = container(inner).padding([3, 9]).style(boxed(
                alpha(pin_color, if k.dark { 0.16 } else { 0.13 }),
                alpha(pin_color, if k.dark { 0.40 } else { 0.34 }),
                1.0,
                999.0,
            ));
            if clickable_pin {
                button(chip)
                    .padding(0)
                    .on_press(Msg::ShareCopyPin)
                    .style(button_paint(k, Btn::Plain))
                    .into()
            } else {
                chip.into()
            }
        };

        // Nearby posts, receiving ones first.
        let mut peers: Vec<&sauron::share::PeerInfo> = self.share.peers.iter().collect();
        peers.sort_by_key(|p| (!p.receiving, p.host.clone()));
        let peer_row = |p: &sauron::share::PeerInfo, boxed_row: bool| -> El<'_> {
            let r = row![
                dot(if p.receiving { k.success } else { k.tertiary }, 7.),
                container(
                    mono(truncate_tail(&p.host, 14), k.text)
                        .size(12)
                        .wrapping(iced::widget::text::Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true),
                label(
                    if p.receiving {
                        "receiving"
                    } else {
                        "receive off"
                    },
                    11,
                    k.tertiary
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if boxed_row {
                container(r)
                    .padding([5, 8])
                    .style(boxed(
                        if k.dark { rgb(0x2a2a28) } else { rgb(0xf3efe5) },
                        Color::TRANSPARENT,
                        0.,
                        9.,
                    ))
                    .into()
            } else {
                r.into()
            }
        };

        let body: El<'_> = match shape {
            // Wide: the status shares the title's line, who's nearby fills
            // the line under it (no empty space on top).
            Shape::Wide => {
                let mut head = row![title_row, dot(dot_color, 7.)]
                    .spacing(8)
                    .align_y(Alignment::Center);
                head = head.push(single_line(primary_line, 12, k.secondary));
                if has_pin {
                    head = head.push(pin_button(11.));
                } else if let Some(chip) = top_chip {
                    head = head.push(chip);
                }
                let mut nearby = Row::new().spacing(6).align_y(Alignment::Center);
                for p in peers.iter().take(3) {
                    nearby = nearby.push(
                        container(
                            row![
                                dot(if p.receiving { k.success } else { k.tertiary }, 6.),
                                mono(truncate_tail(&p.host, 10), k.secondary).size(10),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([3, 8])
                        .style(boxed(
                            k.track,
                            Color::TRANSPARENT,
                            0.,
                            999.,
                        )),
                    );
                }
                if peers.len() > 3 {
                    nearby =
                        nearby.push(label(format!("+{} more", peers.len() - 3), 11, k.tertiary));
                }
                let nearby: El<'_> = if peers.is_empty() {
                    label("Nobody nearby yet", 11, k.tertiary).into()
                } else {
                    container(nearby).clip(true).into()
                };
                row![
                    badge,
                    column![
                        head,
                        nearby,
                        single_line(secondary_line, 11, secondary_color),
                        rail(4.),
                    ]
                    .spacing(6)
                    .width(Length::Fill),
                ]
                .spacing(16)
                .align_y(Alignment::Center)
                .height(Length::Fill)
                .into()
            }
            // Tall: the code in large type and who's nearby.
            Shape::Tall => {
                let short = match badge_kind {
                    ShareBadgeKind::Sending => "Sending",
                    ShareBadgeKind::Receiving => "Receiving",
                    ShareBadgeKind::Listening => "Listening",
                    ShareBadgeKind::Offer => "Offer waiting",
                    ShareBadgeKind::Done { .. } => "Done",
                    ShareBadgeKind::Nearby | ShareBadgeKind::Idle => "Receive off",
                };
                let code: El<'_> = if has_pin {
                    column![label("Your code", 11, k.tertiary), pin_button(18.)]
                        .spacing(4)
                        .into()
                } else {
                    column![
                        label("Your code", 11, k.tertiary),
                        mono("— — —", k.tertiary).size(18),
                    ]
                    .spacing(4)
                    .into()
                };
                let room = (((h - 230.) / 22.).floor() as usize).clamp(1, 8);
                let mut list = Column::new().spacing(6);
                for p in peers.iter().take(room) {
                    list = list.push(peer_row(p, false));
                }
                if peers.is_empty() {
                    list = list.push(label("Nobody nearby yet", 11, k.tertiary));
                } else if peers.len() > room {
                    list = list.push(label(
                        format!("+{} more", peers.len() - room),
                        11,
                        k.tertiary,
                    ));
                }
                column![
                    row![
                        badge,
                        column![title_row, label(short, 11, k.tertiary)].spacing(2)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    Space::new().height(4),
                    code,
                    Space::new().height(4),
                    caps("Nearby", k.secondary),
                    list,
                    Space::new().height(Length::Fill),
                    rail(4.),
                    single_line(secondary_line, 11, secondary_color),
                ]
                .spacing(6)
                .height(Length::Fill)
                .into()
            }
            // Large: who's nearby beside a place to drop files.
            Shape::Large => {
                let code: El<'_> = if has_pin {
                    column![label("Your code", 11, k.tertiary), pin_button(14.)]
                        .spacing(4)
                        .align_x(Alignment::End)
                        .into()
                } else {
                    Space::new().into()
                };
                let room = (((h - 150.) / 34.).floor() as usize).clamp(1, 8);
                let mut list = Column::new().spacing(6);
                list = list.push(caps("Nearby", k.secondary));
                for p in peers.iter().take(room) {
                    list = list.push(peer_row(p, true));
                }
                if peers.is_empty() {
                    list = list.push(label("Nobody nearby yet", 11, k.tertiary));
                } else if peers.len() > room {
                    list = list.push(label(
                        format!("+{} more", peers.len() - room),
                        11,
                        k.tertiary,
                    ));
                }
                let hovering = self.share.drag_hover;
                let drop: El<'_> = if let Some(tr) = self.share.active_transfer() {
                    column![
                        container(strong(truncate_tail(&tr.name, 22), 13, k.text)),
                        label(secondary_line.clone(), 11, k.tertiary),
                        container(rail(6.)).width(Length::Fill),
                    ]
                    .spacing(8)
                    .align_x(Alignment::Center)
                    .into()
                } else {
                    column![
                        icon(Icon::Download, 20).color(if hovering {
                            k.accent
                        } else {
                            k.secondary
                        }),
                        label(
                            if hovering {
                                "Let go to send it"
                            } else {
                                "Drop a file here to send"
                            },
                            12,
                            if hovering { k.accent } else { k.secondary }
                        ),
                    ]
                    .spacing(6)
                    .align_x(Alignment::Center)
                    .into()
                };
                let drop_edge = if hovering { k.accent } else { k.control_edge };
                let drop_zone = container(drop)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(12)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(boxed(
                        if hovering {
                            alpha(k.accent, 0.08)
                        } else {
                            Color::TRANSPARENT
                        },
                        drop_edge,
                        1.5,
                        14.,
                    ));
                column![
                    row![
                        badge,
                        column![title_row, status_row]
                            .spacing(3)
                            .width(Length::Fill),
                        code,
                    ]
                    .spacing(14)
                    .align_y(Alignment::Center),
                    row![
                        container(list).width(Length::Fill).clip(true),
                        container(drop_zone).width(Length::Fill),
                    ]
                    .spacing(12)
                    .height(Length::Fill),
                ]
                .spacing(12)
                .height(Length::Fill)
                .into()
            }
            Shape::Square => {
                let mut top_row = row![badge, fill_w()].align_y(Alignment::Center);
                if has_pin {
                    top_row = top_row.push(pin_button(11.));
                } else if let Some(chip) = top_chip {
                    top_row = top_row.push(chip);
                }
                column![
                    top_row,
                    Space::new().height(Length::Fill),
                    column![title_row, status_row].spacing(3),
                    Space::new().height(7),
                    rail(4.),
                ]
                .height(Length::Fill)
                .into()
            }
        };

        let card = container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(16)
            .style(share_card_paint(k, card_tone, t, look));

        let Some((beam_color, inbound)) = beam else {
            return card.into();
        };
        Stack::new()
            .push(card)
            .push(
                container(clean_canvas(
                    canvas(ShareTopBeam {
                        color: beam_color,
                        inbound,
                        t,
                    })
                    .width(Length::Fill)
                    .height(2),
                ))
                .width(Length::Fill)
                .padding(pad(0., 14., 0., 14.)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}
