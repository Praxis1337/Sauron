//! Stationary, animated Cluster Share card shown on the Home page.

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
use beaucold::{
    cli::Tab,
    share::{crypto::format_pin, format_bytes, TransferDirection, TransferState},
};
use iced::{
    alignment,
    widget::{button, canvas, column, container, row, Space, Stack},
    Alignment, Color, Length, Theme,
};

/// Fixed height shared by the three compact tool cards on Home so the Share
/// box never shifts or resizes when transfers start, progress, or finish.
pub(super) const HOME_TILE_HEIGHT: f32 = 160.0;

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
) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
    move |_, status| {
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
        let bg = match status {
            button::Status::Hovered | button::Status::Pressed => {
                mix(base_bg, shade, if k.dark { 0.06 } else { 0.03 })
            }
            _ => base_bg,
        };
        button::Style {
            background: Some(bg.into()),
            text_color: k.text,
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
    /// Stationary, animated Home card for Cluster Share (fixed 160px height
    /// with live upload/download progress, radar listening state, incoming
    /// offers, and completion checkmark inside the icon badge).
    pub(super) fn home_share_card(&self, k: Colors, t: f32) -> El<'_> {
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

        let badge = clean_canvas(
            canvas(ShareBadgeCanvas {
                kind: badge_kind,
                t,
                k,
            })
            .width(40)
            .height(40),
        );

        let mut top_row = row![badge, fill_w()].align_y(Alignment::Center);
        if let Some(chip) = top_chip {
            top_row = top_row.push(chip);
        }

        let mut title_row = row![strong("Share", 14, k.text), fill_w()].align_y(Alignment::Center);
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
            single_line(primary_line, 12, k.secondary)
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let rail_slot: El<'_> = match rail_mode {
            Some(mode) => clean_canvas(
                canvas(ShareProgressRail {
                    mode,
                    t,
                    track: k.track,
                })
                .width(Length::Fill)
                .height(4),
            ),
            None => Space::new().height(4).into(),
        };

        let body = column![
            top_row,
            Space::new().height(Length::Fill),
            column![
                title_row,
                status_row,
                single_line(secondary_line, 11, secondary_color),
            ]
            .spacing(3),
            Space::new().height(7),
            rail_slot,
        ]
        .height(Length::Fill);

        let card_btn = button(body)
            .width(Length::Fill)
            .height(HOME_TILE_HEIGHT)
            .padding(16)
            .on_press(Msg::Tab(Tab::Share))
            .style(share_card_paint(k, card_tone, t));

        if beam.is_none() && !clickable_pin {
            return card_btn.into();
        }

        let mut layers = Stack::new().push(card_btn);

        if let Some((beam_color, inbound)) = beam {
            let beam_overlay = container(clean_canvas(
                canvas(ShareTopBeam {
                    color: beam_color,
                    inbound,
                    t,
                })
                .width(Length::Fill)
                .height(2),
            ))
            .width(Length::Fill)
            .padding(pad(0., 14., 0., 14.));
            layers = layers.push(beam_overlay);
        }

        if clickable_pin {
            let copied = self
                .share
                .pin_copied_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
            let pin_color = if copied { k.success } else { k.accent };
            let pin_inner: El<'_> = if copied {
                row![
                    icon(Icon::Check, 10).color(k.success),
                    strong("Copied", 11, k.success),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .into()
            } else {
                mono(format_pin(&self.share.pin), k.accent).size(11).into()
            };
            let pin_btn = button(container(pin_inner).padding([3, 9]).style(boxed(
                alpha(pin_color, if k.dark { 0.16 } else { 0.13 }),
                alpha(pin_color, if k.dark { 0.40 } else { 0.34 }),
                1.0,
                999.0,
            )))
            .padding(0)
            .on_press(Msg::ShareCopyPin)
            .style(button_paint(k, Btn::Plain));

            let pin_overlay = container(
                container(pin_btn)
                    .height(40)
                    .align_y(alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .padding(pad(16., 16., 0., 0.))
            .align_x(alignment::Horizontal::Right);
            layers = layers.push(pin_overlay);
        }

        layers.width(Length::Fill).height(HOME_TILE_HEIGHT).into()
    }
}
