use super::super::{glass, update::share::ShareTransfer, App, Msg};
use super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, bar_paint, boxed, button_paint, entry_paint, fill, pad, rail, Btn, Colors},
};
use beaucold::share::{
    crypto::format_pin, format_bytes, format_eta, transfer::free_space_bytes, PeerInfo,
    TransferDirection, TransferState,
};
use iced::{
    alignment,
    widget::{
        button, canvas, column, container, progress_bar, row, scrollable, text, text_input, Column,
        Row, Space, Stack,
    },
    Alignment, Color, Length, Point, Rectangle, Renderer, Theme,
};

/// Dashed rounded card outline for the drop zone, matching the LAN Share mockup.
struct DashedBorder {
    color: Color,
    radius: f32,
    width: f32,
}

impl canvas::Program<Msg> for DashedBorder {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{stroke, Frame, LineDash, Path, Stroke};
        let mut frame = Frame::new(renderer, bounds.size());
        let inset = self.width * 0.5 + 0.5;
        let w = (bounds.width - inset * 2.).max(1.);
        let h = (bounds.height - inset * 2.).max(1.);
        let r = self.radius.min(w * 0.5).min(h * 0.5);
        let (x, y) = (inset, inset);
        let rect = Path::new(|b| {
            b.move_to(Point::new(x + r, y));
            b.line_to(Point::new(x + w - r, y));
            b.arc_to(Point::new(x + w, y), Point::new(x + w, y + r), r);
            b.line_to(Point::new(x + w, y + h - r));
            b.arc_to(Point::new(x + w, y + h), Point::new(x + w - r, y + h), r);
            b.line_to(Point::new(x + r, y + h));
            b.arc_to(Point::new(x, y + h), Point::new(x, y + h - r), r);
            b.line_to(Point::new(x, y + r));
            b.arc_to(Point::new(x, y), Point::new(x + r, y), r);
            b.close();
        });
        frame.stroke(
            &rect,
            Stroke {
                style: stroke::Style::Solid(self.color),
                width: self.width,
                line_cap: stroke::LineCap::Round,
                line_dash: LineDash {
                    segments: &[4.5, 4.5],
                    offset: 0,
                },
                ..Default::default()
            },
        );
        vec![frame.into_geometry()]
    }
}

impl App {
    /// Share on the cluster: matches the Hearth · LAN Share mockup with a dashed
    /// drop zone above two equal-height cards (`POSTS NEARBY` and `TRANSFERS`).
    pub(super) fn share(&self, k: Colors) -> El<'_> {
        let cluster_tag = beaucold::share::parse_post_coords(&self.share.local_host)
            .map(|(c, r, p)| format!("C{c} · R{r} · P{p}"))
            .unwrap_or_else(|| "LAN".into());
        let initial = self
            .share
            .local_user
            .chars()
            .next()
            .unwrap_or('P')
            .to_ascii_uppercase()
            .to_string();
        let post_circle = container(strong(initial, 13, k.accent))
            .width(34)
            .height(34)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(boxed(
                alpha(k.accent, 0.14),
                alpha(k.accent, 0.35),
                1.,
                999.,
            ));
        let user_line = if self.c.share_hide_user {
            row![
                strong(&self.share.local_user, 12, k.text),
                label("hidden", 10, k.tertiary),
                dot(
                    if self.share.receiving {
                        k.success
                    } else {
                        k.tertiary
                    },
                    6.,
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        } else {
            row![
                strong(&self.share.local_user, 12, k.text),
                dot(
                    if self.share.receiving {
                        k.success
                    } else {
                        k.tertiary
                    },
                    6.,
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        };
        let post_pill = container(
            row![
                post_circle,
                column![
                    user_line,
                    row![
                        mono(&self.share.local_host, k.secondary).size(11),
                        label(format!("· {cluster_tag}"), 11, k.tertiary),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                ]
                .spacing(1),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([6, 14])
        .style(boxed(k.group, k.separator, 1., 999.));

        let title_col = column![
            text("Share on the cluster.")
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(
                "Send big files straight to another post over the local network. They never leave the cluster.",
                14,
                k.secondary,
            ))
            .padding(pad(6., 0., 0., 1.)),
        ]
        .width(Length::Fill);

        let header: El = if self.content_width() < 680. {
            column![title_col, post_pill].spacing(10).into()
        } else {
            row![title_col, post_pill]
                .spacing(16)
                .align_y(Alignment::End)
                .into()
        };

        let drop_zone = self.share_drop_zone(k);
        let nearby_card = self.share_peers_card(k);
        let transfers_card = self.share_transfers_card(k);

        let mut page =
            column![header, container(drop_zone).padding(pad(20., 0., 0., 0.))].width(Length::Fill);

        if let Some((msg, is_err)) = &self.share.banner {
            let tone = if *is_err { k.danger } else { k.accent };
            let notice_box = container(
                row![
                    icon(
                        if *is_err {
                            Icon::AlertCircle
                        } else {
                            Icon::InfoCircle
                        },
                        14,
                    )
                    .color(tone),
                    label(msg, 12, k.text).width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([9, 14])
            .style(boxed(alpha(tone, 0.10), alpha(tone, 0.28), 1., 12.));
            page = page.push(container(notice_box).padding(pad(12., 0., 0., 0.)));
        }

        if self.content_width() < 740. {
            let stacked = column![nearby_card, transfers_card].spacing(16);
            page = page.push(container(stacked).padding(pad(18., 0., 16., 0.)));
            scrollable(
                container(page)
                    .width(Length::Fill)
                    .padding(pad(0., 6., 12., 0.)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(rail(k))
            .into()
        } else {
            let split = row![
                container(nearby_card)
                    .width(Length::FillPortion(1))
                    .height(Length::Fill),
                container(transfers_card)
                    .width(Length::FillPortion(1))
                    .height(Length::Fill),
            ]
            .spacing(18)
            .height(Length::Fill);
            page = page
                .push(
                    container(split)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .padding(pad(18., 0., 14., 0.)),
                )
                .height(Length::Fill);
            page.into()
        }
    }

    fn share_drop_zone(&self, k: Colors) -> El<'_> {
        let hovered = self.share.drag_hover;
        let glyph: El = if self.share.text_mode {
            icon(Icon::FileText, 20).color(k.accent).into()
        } else {
            mini_glyph(MiniKind::Upload, 20., k.accent)
        };
        let glyph_box = container(glyph)
            .width(46)
            .height(46)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(
                alpha(k.accent, if hovered { 0.24 } else { 0.14 }),
                12.,
            ));

        let mut inner = Column::new().spacing(12);

        if self.share.text_mode {
            let back_link = button(label("Back to files & folders", 12, k.accent))
                .padding(0)
                .on_press(Msg::ShareToggleTextMode(false))
                .style(button_paint(k, Btn::Plain));
            let char_stat = if self.share.text_input.is_empty() {
                "Encrypted end to end · no file saved on disk".to_string()
            } else {
                format!(
                    "{} ready — click Send on a post below",
                    format_bytes(self.share.text_input.len() as u64)
                )
            };
            let top = row![
                glyph_box,
                column![
                    strong("Send a text snippet", 15, k.text),
                    row![
                        label(char_stat, 12, k.secondary),
                        label("·", 12, k.tertiary),
                        back_link,
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(16)
            .align_y(Alignment::Center);

            let input_row = row![
                text_input(
                    "Paste a command, URL, or note to send encrypted…",
                    &self.share.text_input
                )
                .on_input(Msg::ShareTextChanged)
                .size(13)
                .padding([8, 12])
                .style(entry_paint(k))
                .width(Length::Fill),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Clear",
                    (!self.share.text_input.is_empty()).then_some(Msg::ShareClearStaged),
                )
                .padding([8, 14]),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            inner = inner.push(top).push(input_row);
        } else {
            let folder_link = button(label("choose a folder…", 12, k.accent))
                .padding(0)
                .on_press_maybe((!self.share.choosing).then_some(Msg::ShareChooseFolder))
                .style(button_paint(k, Btn::Plain));
            let text_link = button(label("send a text snippet…", 12, k.accent))
                .padding(0)
                .on_press(Msg::ShareToggleTextMode(true))
                .style(button_paint(k, Btn::Plain));

            let sub_links = row![
                label("or", 12, k.tertiary),
                folder_link,
                label("·", 12, k.tertiary),
                text_link,
            ]
            .spacing(5)
            .align_y(Alignment::Center);

            let copy = column![
                strong(
                    if hovered {
                        "Release to add to transfer"
                    } else {
                        "Drop files or folders here"
                    },
                    15,
                    k.text,
                ),
                label(
                    "Then pick the post to send them to. Transfers are encrypted end to end.",
                    12,
                    k.secondary,
                ),
                sub_links,
            ]
            .spacing(3)
            .width(Length::Fill);

            let choose_files = btn(
                k,
                Btn::Primary,
                None,
                "Choose files...",
                (!self.share.choosing).then_some(Msg::ShareChooseFiles),
            )
            .padding([10, 20]);

            let top_row: El = if self.content_width() < 620. {
                column![
                    row![glyph_box, copy].spacing(16).align_y(Alignment::Center),
                    choose_files,
                ]
                .spacing(12)
                .into()
            } else {
                row![glyph_box, copy, choose_files]
                    .spacing(16)
                    .align_y(Alignment::Center)
                    .into()
            };
            inner = inner.push(top_row);

            if !self.share.staged.is_empty() {
                let mut chips = Row::new().spacing(8).align_y(Alignment::Center);
                for (idx, item) in self.share.staged.iter().enumerate() {
                    let mut chip_row = Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(
                            icon(
                                if item.is_dir {
                                    Icon::Folder
                                } else {
                                    Icon::FileText
                                },
                                12,
                            )
                            .color(k.accent),
                        )
                        .push(strong(&item.name, 12, k.text));
                    if let Some(sz) = item.size {
                        chip_row = chip_row.push(label(format_bytes(sz), 11, k.secondary));
                    }
                    chip_row = chip_row.push(
                        button(icon(Icon::X, 11).color(k.secondary))
                            .padding([2, 4])
                            .on_press(Msg::ShareRemoveStaged(idx))
                            .style(button_paint(k, Btn::Plain)),
                    );
                    chips = chips.push(container(chip_row).padding([5, 10]).style(boxed(
                        k.group,
                        k.separator,
                        1.,
                        999.,
                    )));
                }
                let clear = button(label("Clear", 11, k.accent))
                    .padding([4, 8])
                    .on_press(Msg::ShareClearStaged)
                    .style(button_paint(k, Btn::Plain));
                inner = inner.push(
                    row![
                        scrollable(chips)
                            .direction(scrollable::Direction::Horizontal(
                                scrollable::Scrollbar::new().width(4).scroller_width(4),
                            ))
                            .width(Length::Fill),
                        clear,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }

        let bg = if hovered {
            alpha(k.accent, if k.dark { 0.14 } else { 0.08 })
        } else {
            alpha(k.group, if k.dark { 0.28 } else { 0.42 })
        };
        let dash_color = if hovered { k.accent } else { k.control_edge };

        let outline = clean_canvas(
            canvas(DashedBorder {
                color: dash_color,
                radius: 16.,
                width: if hovered { 1.8 } else { 1.1 },
            })
            .width(Length::Fill)
            .height(Length::Fill),
        );

        let body = container(inner)
            .width(Length::Fill)
            .padding([20, 24])
            .style(fill(bg, 16.));

        Stack::new().push(body).push(outline).into()
    }

    fn share_peers_card(&self, k: Colors) -> El<'_> {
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
                                "Open BeauCold → Share on another post (this post is {}).",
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
            scrollable(list)
                .width(Length::Fill)
                .height(Length::Fill)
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

        let is_selected = self.share.selected_peers.contains(&peer.host);
        let circle_label = beaucold::share::parse_post_coords(&peer.host)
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
                .on_press(Msg::ShareTogglePeerSelect(peer.host.clone()))
                .style(button_paint(k, Btn::Plain))
                .into()
        } else {
            circle_box.into()
        };

        let session_open = peer.receiving && self.share.verified_pins.contains_key(&peer.host);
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
                        boxed(k.accent, k.accent, 1., 5.)
                    } else {
                        boxed(k.window, k.control_edge, 1., 5.)
                    }),
                )
                .padding([2, 2])
                .on_press(Msg::ShareTogglePeerSelect(peer.host.clone()))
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

        let mut pin_box = Column::new().spacing(6).push(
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

    fn share_transfers_card(&self, k: Colors) -> El<'_> {
        let has_done = self.share.has_done();
        let clear_color = if has_done {
            k.accent
        } else {
            alpha(k.accent, 0.45)
        };
        let clear_btn = button(
            column![
                label("Clear done", 12, clear_color),
                container(Space::new().width(62).height(1))
                    .style(fill(alpha(clear_color, 0.65), 0.)),
            ]
            .spacing(1),
        )
        .padding([2, 2])
        .on_press_maybe(has_done.then_some(Msg::ShareClearDone))
        .style(button_paint(k, Btn::Plain));

        let header = row![caption(k, "Transfers"), fill_w(), clear_btn].align_y(Alignment::Center);

        let mut list = Column::new().spacing(0);

        if self.share.transfers.is_empty() {
            list = list.push(
                container(
                    column![
                        strong("No transfers yet", 13, k.secondary),
                        label(
                            "Active transfers, text snippets, and incoming offers appear here.",
                            12,
                            k.tertiary,
                        ),
                    ]
                    .spacing(4),
                )
                .padding(pad(16., 0., 12., 0.)),
            );
        } else {
            for (idx, tr) in self.share.transfers.iter().enumerate() {
                if idx > 0 {
                    list = list.push(hline(k));
                }
                list = list.push(container(self.share_transfer_row(k, tr)).padding([14, 0]));
            }
        }

        let body = column![
            header,
            container(hline(k)).padding(pad(12., 0., 0., 0.)),
            scrollable(list)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(rail(k)),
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

    fn share_transfer_row<'a>(&'a self, k: Colors, tr: &'a ShareTransfer) -> El<'a> {
        let dir_prefix = match tr.direction {
            TransferDirection::Send => "to ",
            TransferDirection::Receive => "from ",
        };
        let peer_tag = row![
            label(dir_prefix, 12, k.secondary),
            strong(&tr.peer_host, 12, k.text),
        ]
        .align_y(Alignment::Center);
        let display_name = short_name(&tr.name, 26);
        let name_label = |color: Color| {
            if tr.is_text {
                row![
                    icon(Icon::FileText, 12).color(k.accent),
                    strong(display_name.clone(), 13, color),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            } else {
                row![strong(display_name.clone(), 13, color)].align_y(Alignment::Center)
            }
        };

        match &tr.state {
            TransferState::Connecting => column![
                row![name_label(k.text), fill_w(), peer_tag].align_y(Alignment::Center),
                progress_bar(0.0..=1.0, 0.12)
                    .girth(5)
                    .style(bar_paint(k.track, alpha(k.accent, 0.65))),
                row![
                    label(
                        format!("Connecting to {} · verifying code…", tr.peer_host),
                        11,
                        k.accent,
                    ),
                    fill_w(),
                    button(label("Cancel", 11, k.secondary))
                        .padding([2, 6])
                        .on_press(Msg::ShareCancel(tr.id))
                        .style(button_paint(k, Btn::Plain)),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(7)
            .into(),

            TransferState::WaitingAccept => column![
                row![name_label(k.text), fill_w(), peer_tag].align_y(Alignment::Center),
                progress_bar(0.0..=1.0, 0.25)
                    .girth(5)
                    .style(bar_paint(k.track, alpha(k.accent, 0.8))),
                row![
                    label(
                        format!(
                            "{} · waiting for {} to accept…",
                            format_bytes(tr.total_bytes),
                            tr.peer_host
                        ),
                        11,
                        k.secondary,
                    ),
                    fill_w(),
                    button(label("Cancel", 11, k.secondary))
                        .padding([2, 6])
                        .on_press(Msg::ShareCancel(tr.id))
                        .style(button_paint(k, Btn::Plain)),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(7)
            .into(),

            TransferState::Active {
                done_bytes,
                bytes_per_sec,
            } => {
                let frac = if tr.total_bytes > 0 {
                    (*done_bytes as f32 / tr.total_bytes as f32).clamp(0., 1.)
                } else {
                    1.0
                };
                let speed = if *bytes_per_sec > 0 {
                    format!("{}/s", format_bytes(*bytes_per_sec))
                } else {
                    "starting…".into()
                };
                let eta = format_eta(tr.total_bytes.saturating_sub(*done_bytes), *bytes_per_sec);
                let right_stat = if eta.is_empty() {
                    speed
                } else {
                    format!("{speed} · {eta}")
                };
                column![
                    row![
                        name_label(k.text),
                        fill_w(),
                        peer_tag,
                        button(icon(Icon::X, 11).color(k.secondary))
                            .padding([2, 4])
                            .on_press(Msg::ShareCancel(tr.id))
                            .style(button_paint(k, Btn::Plain)),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    progress_bar(0.0..=1.0, frac)
                        .girth(5)
                        .style(bar_paint(k.track, k.accent)),
                    row![
                        label(
                            format!(
                                "{} of {}",
                                format_bytes(*done_bytes),
                                format_bytes(tr.total_bytes)
                            ),
                            11,
                            k.secondary,
                        ),
                        fill_w(),
                        label(right_stat, 11, k.secondary),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(7)
                .into()
            }

            TransferState::PendingAccept => {
                let what = if tr.is_text {
                    "a text snippet".into()
                } else if tr.is_dir && tr.file_count > 1 {
                    format!("a folder ({} files)", tr.file_count)
                } else if tr.is_dir {
                    "a folder".into()
                } else {
                    "a file".into()
                };
                column![
                    row![name_label(k.text), fill_w(), peer_tag].align_y(Alignment::Center),
                    row![
                        label(
                            format!(
                                "{} · wants to send you {what}",
                                format_bytes(tr.total_bytes)
                            ),
                            12,
                            k.secondary,
                        )
                        .width(Length::Fill),
                        btn(
                            k,
                            Btn::Push,
                            None,
                            "Decline",
                            Some(Msg::ShareDecline(tr.id))
                        )
                        .padding([6, 13]),
                        btn(
                            k,
                            Btn::Primary,
                            None,
                            "Accept",
                            Some(Msg::ShareAccept(tr.id))
                        )
                        .padding([6, 15]),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .into()
            }

            TransferState::Done {
                saved_to,
                received_text,
            } => {
                if let Some(snippet) = received_text {
                    let copied = self.share.is_text_copied(tr.id);
                    let preview = snippet_card_preview(snippet, 180);
                    let copy_btn = if copied {
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Check),
                            "Copied",
                            Some(Msg::ShareCopyText(tr.id)),
                        )
                        .padding([4, 10])
                    } else {
                        btn(
                            k,
                            Btn::Primary,
                            None,
                            "Copy",
                            Some(Msg::ShareCopyText(tr.id)),
                        )
                        .padding([4, 12])
                    };
                    return column![
                        row![
                            row![
                                icon(Icon::FileText, 12).color(k.accent),
                                strong("Text snippet", 13, k.text),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                            fill_w(),
                            peer_tag,
                        ]
                        .align_y(Alignment::Center),
                        container(
                            row![mono(preview, k.text).size(11).width(Length::Fill), copy_btn,]
                                .spacing(10)
                                .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([8, 10])
                        .style(boxed(k.window, k.separator, 1., 10.)),
                    ]
                    .spacing(7)
                    .into();
                }

                let verb = match tr.direction {
                    TransferDirection::Send => "sent",
                    TransferDirection::Receive => "saved",
                };
                let mut line = row![
                    name_label(k.text),
                    fill_w(),
                    label(
                        format!("{verb} · {}", format_bytes(tr.total_bytes)),
                        12,
                        k.secondary,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                if let Some(dest) = saved_to {
                    let open_dir = if dest.is_dir() {
                        dest.clone()
                    } else {
                        dest.parent().unwrap_or(dest).to_path_buf()
                    };
                    line = line.push(
                        button(icon(Icon::FolderOpen, 13).color(k.accent))
                            .padding([3, 6])
                            .on_press(Msg::OpenFolder(open_dir))
                            .style(button_paint(k, Btn::Plain)),
                    );
                }
                line.into()
            }

            TransferState::Failed(err) => {
                let mut err_row = row![label(err, 12, k.danger).width(Length::Fill)]
                    .spacing(8)
                    .align_y(Alignment::Center);
                if self.share.can_retry(tr.id) {
                    let btn_label = if self.share.is_resumable(tr.id) && !tr.is_text {
                        "Resume"
                    } else {
                        "Retry"
                    };
                    err_row = err_row.push(
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Refresh),
                            btn_label,
                            Some(Msg::ShareRetry(tr.id)),
                        )
                        .padding([4, 10]),
                    );
                }
                column![
                    row![name_label(k.text), fill_w(), peer_tag].align_y(Alignment::Center),
                    err_row,
                ]
                .spacing(6)
                .into()
            }

            TransferState::Cancelled => {
                let mut line = row![
                    name_label(k.secondary),
                    fill_w(),
                    label("cancelled", 12, k.tertiary),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                if self.share.can_retry(tr.id) {
                    line = line.push(
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Refresh),
                            "Retry",
                            Some(Msg::ShareRetry(tr.id)),
                        )
                        .padding([3, 10]),
                    );
                }
                line.into()
            }
        }
    }
}

/// Middle-truncate long filenames (`4aab188a5418…bf8483.jpg`) so the peer tag
/// and status on the right are never pushed off-screen.
fn short_name(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_owned();
    }
    let tail = (max_chars / 3).max(6);
    let head = max_chars.saturating_sub(tail + 1);
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

fn snippet_card_preview(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        trimmed.to_owned()
    } else {
        let head: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        format!("{head}…")
    }
}
