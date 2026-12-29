//! `POSTS NEARBY` card: Receive toggle, 6-digit PIN & Vault save-dir strip,
//! manual discovery probe button, multi-post picker, peer rows, and inline PIN entry.

use crate::{
    app::{
        glass,
        view::{widgets::*, El},
        App, Msg,
    },
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, entry_paint, pad, rail, slim, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, scrollable, text_input, Column, Space},
    Alignment, Color, Length,
};
use sauron::share::{crypto::format_pin, format_bytes, transfer::free_space_bytes, PeerInfo};

impl App {
    pub(super) fn share_peers_card(&self, k: Colors) -> El<'_> {
        let receive_toggle = row![
            label("Receive", 12, k.secondary),
            switch(
                k,
                self.share.receiving,
                16,
                self.flip("share_receive"),
                Msg::ShareToggleReceive,
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let refreshing = self
            .share
            .last_refresh
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.2);
        let refresh_btn = button(
            row![
                icon(Icon::Refresh, 12).color(if refreshing { k.accent } else { k.secondary }),
                label(
                    if refreshing { "Checking…" } else { "Check" },
                    11,
                    if refreshing { k.accent } else { k.secondary },
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([3, 7])
        .on_press(Msg::ShareRefreshPeers)
        .style(button_paint(k, Btn::Plain));

        let header = row![
            caption(k, "Posts nearby"),
            refresh_btn,
            fill_w(),
            receive_toggle,
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mut list = Column::new().spacing(0);

        // When Receive is ON, show the one-time 6-digit SPAKE2 code + save location (with Vault status).
        if self.share.receiving {
            let save_dir = self.share_effective_save_dir();
            let vault_on = self.share_uses_vault();
            let vault_locked = self.share_vault_locked();
            let free = free_space_bytes(&save_dir)
                .map(|b| format!(" · {} free", format_bytes(b)))
                .unwrap_or_default();
            let copied = self
                .share
                .pin_copied_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
            let pin_btn = button(
                container(if copied {
                    row![
                        icon(Icon::Check, 12).color(k.success),
                        strong("Copied", 12, k.success),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                } else {
                    row![mono(format_pin(&self.share.pin), k.text).size(13)]
                        .align_y(Alignment::Center)
                })
                .padding([3, 10])
                .style(boxed(
                    k.window,
                    alpha(if copied { k.success } else { k.accent }, 0.45),
                    1.,
                    8.,
                )),
            )
            .padding(0)
            .on_press(Msg::ShareCopyPin)
            .style(button_paint(k, Btn::Plain));

            let save_row: El = if vault_on && vault_locked {
                row![
                    icon(Icon::Lock, 12).color(k.warning),
                    label(
                        format!("Vault locked · {}", save_dir.display()),
                        11,
                        k.warning,
                    )
                    .width(Length::Fill),
                    button(strong("Unlock", 11, k.accent))
                        .padding([1, 5])
                        .on_press(Msg::ShareUnlockVault)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            } else if vault_on {
                row![
                    icon(Icon::ShieldLock, 12).color(k.success),
                    label(
                        format!("Vault encrypted · {}{}", save_dir.display(), free),
                        11,
                        k.secondary,
                    )
                    .width(Length::Fill),
                    button(label("Change", 11, k.accent))
                        .padding([1, 4])
                        .on_press(Msg::ShareChooseSaveDir)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            } else {
                row![
                    label(
                        format!("Saves to {}{}", save_dir.display(), free),
                        11,
                        k.secondary,
                    )
                    .width(Length::Fill),
                    button(label("Change", 11, k.accent))
                        .padding([1, 4])
                        .on_press(Msg::ShareChooseSaveDir)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            };

            let mut strip_col = column![
                row![
                    icon(Icon::ShieldLock, 13).color(k.accent),
                    label("Receive code", 12, k.secondary),
                    fill_w(),
                    pin_btn,
                    button(icon(Icon::Refresh, 12).color(k.secondary))
                        .padding([4, 6])
                        .on_press(Msg::ShareRotatePin)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                save_row,
            ]
            .spacing(5);

            let meta_hint = if self.c.share_auto_accept {
                "Auto-accept on for paired posts · turns off after 15 min idle"
            } else {
                "Turns off automatically after 15 min idle"
            };
            strip_col = strip_col.push(label(meta_hint, 10, k.tertiary));

            let pin_strip = container(strip_col)
                .width(Length::Fill)
                .padding([9, 12])
                .style(boxed(alpha(k.accent, 0.08), alpha(k.accent, 0.22), 1., 10.));
            list = list.push(container(pin_strip).padding(pad(12., 0., 4., 0.)));
        }

        // Multi-post send action bar when 1+ peers are selected.
        let selected_count = self.share.selected_peers.len();
        if selected_count > 0 {
            let send_label = format!(
                "Send to {} post{}",
                selected_count,
                if selected_count == 1 { "" } else { "s" }
            );
            let batch_bar = container(
                row![
                    strong(
                        format!(
                            "{selected_count} post{} selected",
                            if selected_count == 1 { "" } else { "s" }
                        ),
                        12,
                        k.text,
                    ),
                    fill_w(),
                    button(label("Clear", 11, k.secondary))
                        .padding([4, 6])
                        .on_press(Msg::ShareClearPeerSelection)
                        .style(button_paint(k, Btn::Plain)),
                    btn(
                        k,
                        Btn::Primary,
                        None,
                        &send_label,
                        self.share
                            .has_ready_payload()
                            .then_some(Msg::ShareSendSelected),
                    )
                    .padding([5, 12]),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(boxed(alpha(k.accent, 0.10), alpha(k.accent, 0.28), 1., 10.));
            list = list.push(container(batch_bar).padding(pad(10., 0., 4., 0.)));
        }

        if self.share.peers.is_empty() {
            list = list.push(
                container(
                    column![
                        strong("No other posts seen yet", 13, k.secondary),
                        label(
                            format!(
                                "Open Sauron → Share on another post (this post is {}).",
                                self.share.local_host
                            ),
                            12,
                            k.tertiary,
                        ),
                    ]
                    .spacing(4),
                )
                .padding(pad(16., 0., 12., 0.)),
            );
        } else {
            let receiving_count = self.share.peers.iter().filter(|p| p.receiving).count();
            let show_multi_pick = receiving_count >= 2 || selected_count > 0;
            for (idx, peer) in self.share.peers.iter().enumerate() {
                if idx > 0 {
                    list = list.push(hline(k));
                }
                list = list.push(
                    container(self.share_peer_row(k, peer, show_multi_pick)).padding([12, 0]),
                );
            }
        }

        // Cross-cluster lookup pinned cleanly at the bottom of the tall card.
        let add_row = row![
            text_input("Other cluster post (e.g. c1r6p2)", &self.share.add_host)
                .on_input(Msg::ShareAddHostChanged)
                .on_submit(Msg::ShareAddHostSubmit)
                .size(12)
                .padding([6, 10])
                .style(entry_paint(k))
                .width(Length::Fill),
            btn(
                k,
                Btn::Push,
                None,
                "Find",
                (!self.share.add_host.trim().is_empty()).then_some(Msg::ShareAddHostSubmit),
            )
            .padding([6, 12]),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let body = column![
            header,
            container(hline(k)).padding(pad(12., 0., 0., 0.)),
            // Clear of the scrollbar, which would take the clicks.
            scrollable(
                container(list)
                    .width(Length::Fill)
                    .padding(pad(0., 16., 0., 0.))
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .direction(slim())
            .style(rail(k)),
            container(hline(k)).padding(pad(8., 0., 10., 0.)),
            add_row,
        ]
        .height(Length::Fill);

        glass::panel(
            k,
            16.,
            None,
            container(body)
                .padding([18, 20])
                .width(Length::Fill)
                .height(Length::Fill),
        )
    }

    fn share_peer_row<'a>(
        &'a self,
        k: Colors,
        peer: &'a PeerInfo,
        show_multi_pick: bool,
    ) -> El<'a> {
        let dot_color = if peer.receiving {
            k.success
        } else {
            k.tertiary
        };
        let sub = if peer.receiving {
            peer.relation.as_str()
        } else {
            "not receiving"
        };

        let is_selected = self.share.selected_peers.contains(&peer.ip);
        let circle_label = sauron::share::parse_post_coords(&peer.host)
            .map(|(c, _, _)| format!("C{c}"))
            .unwrap_or_else(|| {
                peer.user
                    .chars()
                    .next()
                    .or_else(|| peer.host.chars().next())
                    .unwrap_or('P')
                    .to_ascii_uppercase()
                    .to_string()
            });
        let circle_content: El = if is_selected {
            icon(Icon::Check, 13).color(Color::WHITE).into()
        } else {
            strong(
                circle_label,
                10,
                if peer.receiving {
                    k.success
                } else {
                    k.tertiary
                },
            )
            .into()
        };
        let circle_box = container(circle_content)
            .width(30)
            .height(30)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(if is_selected {
                boxed(k.accent, k.accent, 1., 999.)
            } else {
                boxed(
                    alpha(dot_color, if k.dark { 0.14 } else { 0.11 }),
                    alpha(dot_color, 0.35),
                    1.,
                    999.,
                )
            });

        let peer_circle: El = if peer.receiving && show_multi_pick {
            button(circle_box)
                .padding(0)
                .on_press(Msg::ShareTogglePeerSelect(peer.ip))
                .style(button_paint(k, Btn::Plain))
                .into()
        } else {
            circle_box.into()
        };

        let session_open = peer.receiving && self.share.verified_pins.contains_key(&peer.ip);
        let mut sub_row = row![
            mono(&peer.host, k.secondary).size(11),
            label(format!("· {sub}"), 11, k.tertiary),
        ]
        .spacing(5)
        .align_y(Alignment::Center);
        if session_open {
            sub_row = sub_row
                .push(label("·", 11, k.tertiary))
                .push(icon(Icon::ShieldLock, 11).color(k.success))
                .push(label("paired", 11, k.success));
        }

        let identity = if peer.user.is_empty() {
            column![
                row![
                    mono(
                        &peer.host,
                        if peer.receiving { k.text } else { k.secondary }
                    )
                    .size(13),
                    dot(dot_color, 6.),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                label(
                    if session_open {
                        format!("{sub} · paired")
                    } else {
                        sub.to_owned()
                    },
                    11,
                    if session_open { k.success } else { k.secondary }
                ),
            ]
            .spacing(1)
        } else {
            column![
                row![
                    strong(
                        &peer.user,
                        13,
                        if peer.receiving { k.text } else { k.secondary }
                    ),
                    dot(dot_color, 6.),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                sub_row,
            ]
            .spacing(1)
        };

        let mut line = row![peer_circle, identity, fill_w()]
            .spacing(10)
            .align_y(Alignment::Center);

        let is_pin_open = self
            .share
            .pin_target
            .as_ref()
            .is_some_and(|t| t.ip == peer.ip);

        if let Some(status) = self.share.peer_sending_label(&peer.host) {
            line = line.push(
                container(strong(status, 11, k.accent))
                    .padding([4, 10])
                    .style(boxed(alpha(k.accent, 0.12), alpha(k.accent, 0.28), 1., 8.)),
            );
        } else if peer.receiving && !is_pin_open {
            if show_multi_pick {
                let pick_btn = button(
                    container(if is_selected {
                        icon(Icon::Check, 10).color(Color::WHITE).into()
                    } else {
                        El::from(Space::new().width(10).height(10))
                    })
                    .width(18)
                    .height(18)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(if is_selected {
                        boxed(k.accent, k.accent, 1., 4.)
                    } else {
                        boxed(k.window, k.control_edge, 1., 4.)
                    }),
                )
                .padding([2, 2])
                .on_press(Msg::ShareTogglePeerSelect(peer.ip))
                .style(button_paint(k, Btn::Plain));
                line = line.push(pick_btn);
            }
            line = line.push(
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Send",
                    Some(Msg::ShareAskSend(peer.clone())),
                )
                .padding([6, 16]),
            );
        }

        if !is_pin_open {
            return line.into();
        }

        let mut pin_box = Column::new().spacing(6);
        if let Some(name) = self.share.asked_payload_name() {
            let name = truncate_middle(&name, 36);
            pin_box = pin_box.push(label(format!("To send: {name}"), 11, k.secondary));
        }
        pin_box = pin_box.push(
            row![
                text_input("6-digit code", &self.share.pin_input)
                    .on_input(Msg::SharePinChanged)
                    .on_submit(Msg::ShareConfirmSend)
                    .size(12)
                    .padding([6, 10])
                    .style(entry_paint(k))
                    .width(Length::Fixed(116.)),
                btn(k, Btn::Primary, None, "Send", Some(Msg::ShareConfirmSend)).padding([6, 16]),
                button(icon(Icon::X, 12).color(k.secondary))
                    .padding([6, 8])
                    .on_press(Msg::SharePinCancel)
                    .style(button_paint(k, Btn::Plain)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

        if let Some(err) = &self.share.pin_error {
            pin_box = pin_box.push(label(err, 11, k.danger));
        }

        column![line, container(pin_box).padding(pad(8., 0., 0., 17.))].into()
    }
}
