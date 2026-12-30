//! Stationary, animated Cluster Share card shown on the Home page.

use super::cards::{card_head, single_line};
use super::share_canvas::{RailMode, ShareProgressRail, ShareTopBeam};
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, mix, pad, Colors},
};
use iced::{
    alignment,
    widget::{button, canvas, column, container, row, Column, Space, Stack},
    Alignment, Border, Color, Length, Theme,
};
use sauron::{
    home_layout::Widget,
    share::{crypto::format_pin, format_bytes, TransferDirection, TransferState},
};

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
        let base_bg = k.card;
        let (edge, shadow) = match tone {
            TileTone::Normal => (k.card_edge, iced::Shadow::default()),
            TileTone::Accent => (
                alpha(k.accent, if k.dark { 0.42 } else { 0.34 }),
                iced::Shadow::default(),
            ),
            TileTone::Success => (
                alpha(k.success, if k.dark { 0.42 } else { 0.34 }),
                iced::Shadow::default(),
            ),
            TileTone::OfferGlow => {
                let pulse = 0.5 + 0.5 * (t * 2.8).sin();
                (
                    alpha(k.accent, if k.dark { 0.34 } else { 0.28 } + pulse * 0.28),
                    iced::Shadow::default(),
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

impl App {
    /// The animated Share widget: live upload/download progress, incoming
    /// offers, and what was just sent or saved, under the shared card
    /// header. Square and Wide: the header, the status line and the rail.
    pub(super) fn home_share_card(
        &self,
        k: Colors,
        t: f32,
        shape: sauron::home_layout::Shape,
        h: f32,
        look: super::grid::TileLook,
    ) -> El<'_> {
        use sauron::home_layout::Shape;
        // Reduce motion holds the decorations still (`deco` is their time);
        // a bar that can't tell how far along it is keeps moving.
        let calm = self.calm();
        let deco = if calm { 0. } else { t };
        let vault_on = self.share_uses_vault();
        let vault_locked = self.share_vault_locked();
        let peer_count = self.share.peers.len();
        let recv_peers = self.share.peers.iter().filter(|p| p.receiving).count();
        let pending_n = self.share.pending_offers();

        let pulse_alpha = if calm {
            1.
        } else {
            0.70 + 0.30 * (t * 3.4).sin().abs()
        };

        // The value in the header, and the status beside the name.
        let short: &'static str;
        let status: String;
        let card_tone: TileTone;
        let beam: Option<(Color, bool)>;
        let rail_mode: Option<RailMode>;
        let dot_color: Color;
        let primary_line: String;
        let secondary_line: String;
        let secondary_color: Color;
        let mut clickable_pin = false;

        if let Some(tr) = self.share.active_transfer() {
            let is_recv = tr.direction == TransferDirection::Receive;
            let active_color = if is_recv { k.success } else { k.accent };
            short = if is_recv { "Receiving" } else { "Sending" };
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
                    status = if has_total {
                        format!("{arrow} {pct}%")
                    } else {
                        format!("{arrow} Live")
                    };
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
                    status = "Waiting".to_string();
                    primary_line = format!("Waiting · {name}");
                    secondary_line = format!("for {} to accept", tr.peer_host);
                    rail_mode = Some(RailMode::Indeterminate {
                        color: active_color,
                    });
                }
                _ => {
                    status = if is_recv { "Starting" } else { "Pairing" }.to_string();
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
            short = "New offer";
            card_tone = TileTone::OfferGlow;
            beam = None;
            rail_mode = None;
            dot_color = alpha(k.accent, pulse_alpha);
            status = if pending_n == 1 {
                "1 offer".to_string()
            } else {
                format!("{pending_n} offers")
            };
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
            short = "Done";
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = Some(RailMode::Done { color: k.success });
            dot_color = k.success;
            status = if is_recv { "Saved" } else { "Sent" }.to_string();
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
            } else if done.left_out > 0 {
                format!("sent to {} · {} left out", done.peer_host, done.left_out)
            } else {
                format!(
                    "sent · {} to {}",
                    format_bytes(done.total_bytes),
                    done.peer_host
                )
            };
            secondary_color = k.tertiary;
        } else if self.share.receiving {
            short = "Listening";
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.success;
            // The code is the control instead.
            status = String::new();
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
            short = "Receive off";
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.success;
            status = truncate_tail(&self.share.local_host, 12);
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
            short = "Receive off";
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.tertiary;
            status = truncate_tail(&self.share.local_host, 12);
            primary_line = "Ready · receive off".to_string();
            secondary_line = "Encrypted cluster LAN".to_string();
            secondary_color = k.tertiary;
        }

        // Lit while something needs a look: a transfer or an offer.
        let lit = self.share.active_transfer().is_some() || self.share.pending_offer().is_some();
        // Whether the Vault takes what comes in, after the line under it.
        let secondary_line = match (vault_on, vault_locked) {
            // Listening already says so.
            (true, true) if secondary_line.starts_with("Vault locked") => secondary_line,
            (true, true) => format!("{secondary_line} · Vault locked"),
            (true, false) => format!("{secondary_line} · Vault"),
            _ => secondary_line,
        };
        // The code shows while listening; in Customize it isn't a button,
        // the whole widget is held.
        let has_pin = clickable_pin;
        let clickable_pin = clickable_pin && !look.editing;

        // Square, Wide and Large (but during its transfer) don't show the
        // line under, so the dot line ends with the Vault's state. It never
        // clips; the text before it gives way.
        let vault_tag_shown = vault_on
            && match shape {
                Shape::Square | Shape::Wide => true,
                Shape::Large => self.share.active_transfer().is_none(),
                Shape::Tall => false,
            };
        let mut status_row = row![
            dot(dot_color, 7.),
            single_line(primary_line.clone(), 12, k.secondary)
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if vault_tag_shown {
            let (word, color) = if vault_locked {
                ("Vault locked", k.warning)
            } else {
                ("Vault", k.success)
            };
            status_row = status_row.push(
                row![
                    icon(Icon::Lock, 10).color(color),
                    label(word, 11, color).wrapping(iced::widget::text::Wrapping::None),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            );
        }

        let rail = |height: f32| -> El<'_> {
            match rail_mode {
                Some(mode) => clean_canvas(
                    canvas(ShareProgressRail {
                        mode,
                        t: if matches!(mode, RailMode::Indeterminate { .. }) {
                            t
                        } else {
                            deco
                        },
                        track: k.track,
                    })
                    .width(Length::Fill)
                    .height(height),
                ),
                None => Space::new().height(height).into(),
            }
        };

        // The code, as a button that copies it. As wide and high while it says
        // "Copied", so nothing beside or under it moves.
        let copied = self
            .share
            .pin_copied_at
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
        let pin_text = format_pin(&self.share.pin);
        let pin_button = |size: f32, wide: f32, high: f32| -> El<'_> {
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
            button(container(inner).center(Length::Fill))
                .width(wide)
                .height(high)
                .padding(0)
                .on_press_maybe(clickable_pin.then_some(Msg::ShareCopyPin))
                .style(move |_: &Theme, status| {
                    let lit = match status {
                        button::Status::Hovered => 0.08,
                        button::Status::Pressed => 0.14,
                        _ => 0.,
                    };
                    button::Style {
                        background: Some(
                            alpha(pin_color, if k.dark { 0.16 } else { 0.13 } + lit).into(),
                        ),
                        border: Border {
                            color: alpha(pin_color, if k.dark { 0.40 } else { 0.34 } + lit),
                            width: 1.,
                            radius: 999.into(),
                        },
                        ..Default::default()
                    }
                })
                .into()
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
                    .style(boxed(k.chip, Color::TRANSPARENT, 0., 9.))
                    .into()
            } else {
                r.into()
            }
        };

        // The header every card shares; the code is its control in the
        // small shapes (Tall and Large show it in the body).
        let control = match shape {
            Shape::Square | Shape::Wide => has_pin.then(|| pin_button(11., 68., 24.)),
            Shape::Tall | Shape::Large => None,
        };
        let head = card_head(
            k,
            Widget::Share,
            lit,
            &status,
            control,
            Some(short.to_string()),
        );

        let body: El<'_> = match shape {
            // Wide: the header, the status line and the rail.
            Shape::Wide => column![head, status_row, rail(4.)]
                .spacing(6)
                .height(Length::Fill)
                .into(),
            // Tall: the code in large type and who's nearby.
            Shape::Tall => {
                let code: El<'_> = if has_pin {
                    column![
                        label("Your code", 11, k.tertiary),
                        pin_button(18., 100., 30.)
                    ]
                    .spacing(4)
                    .into()
                } else {
                    column![
                        label("Your code", 11, k.tertiary),
                        mono("— — —", k.tertiary).size(15),
                    ]
                    .spacing(4)
                    .into()
                };
                // Rows of 22 px under the header, the code and the line
                // at the bottom; "+N more" takes a row of its own.
                let mut room = (((h - 254.) / 22.).floor() as usize).clamp(1, 8);
                if peers.len() > room {
                    room = room.saturating_sub(1);
                }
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
                    head,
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
                    column![
                        label("Your code", 11, k.tertiary),
                        pin_button(14., 82., 26.)
                    ]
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
                    row![head.push(status_row), code]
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
            Shape::Square => column![
                head,
                Space::new().height(Length::Fill),
                status_row,
                Space::new().height(7),
                rail(4.),
            ]
            .height(Length::Fill)
            .into(),
        };

        let card = container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(16)
            .clip(true)
            .style(share_card_paint(k, card_tone, deco, look));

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
                        // Held still mid-card, where it shows whole.
                        t: if calm { 0.5 / 0.56 } else { t },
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
