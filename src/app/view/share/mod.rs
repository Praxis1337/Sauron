//! Cluster Share view: header, dashed drop zone / text composer, and responsive
//! two-column layout (`POSTS NEARBY` and `TRANSFERS`).

mod peers;
mod transfers;

use super::{widgets::*, El};
use crate::{
    app::{update::share::ShareState, App, Msg},
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, entry_paint, fill, pad, rail, slim, Btn, Colors},
};
use iced::{
    alignment,
    widget::{
        canvas, column, container, row, scrollable, text_editor, text_input, Column, Row, Stack,
    },
    Alignment, Color, Length, Point, Rectangle, Renderer, Theme,
};
use sauron::share::format_bytes;

/// Dashed rounded card outline for the drop zone.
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

/// The snippet's field, painted like the one-line ones.
fn snippet_paint(k: Colors) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |theme, status| {
        let status = match status {
            text_editor::Status::Focused { is_hovered } => {
                text_input::Status::Focused { is_hovered }
            }
            _ => text_input::Status::Active,
        };
        let entry = entry_paint(k)(theme, status);
        text_editor::Style {
            background: entry.background,
            border: entry.border,
            placeholder: entry.placeholder,
            value: entry.value,
            selection: entry.selection,
        }
    }
}

/// The next thing to do on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// Answer this offer.
    Accept(u64),
    /// Send to the post whose code is asked for.
    SendWithCode,
    /// Send to the posts picked.
    SendToPicked,
    /// Choose what to send.
    Choose,
}

/// What comes next, and so the page's only solid button. None when it could
/// be any of several: something to send, but no post picked yet.
fn next(share: &ShareState) -> Option<Next> {
    if let Some(offer) = share.pending_offer() {
        Some(Next::Accept(offer.id))
    } else if share.pin_target.is_some() {
        Some(Next::SendWithCode)
    } else if share.has_ready_payload() {
        (!share.selected_peers.is_empty()).then_some(Next::SendToPicked)
    } else {
        (!share.text_mode).then_some(Next::Choose)
    }
}

impl App {
    /// The look of the button that does `what`: solid when that's next.
    fn share_btn(&self, what: Next) -> Btn {
        if next(&self.share) == Some(what) {
            Btn::Primary
        } else {
            Btn::Push
        }
    }

    /// Share on the cluster: dashed drop zone above two equal-height cards
    /// (`POSTS NEARBY` and `TRANSFERS`).
    pub(in crate::app::view) fn share(&self, k: Colors) -> El<'_> {
        let cluster_tag = sauron::share::parse_post_coords(&self.share.local_host)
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

        let title_col = container(super::widgets::page_intro(
            k,
            "Share",
            "Send big files straight to another post over the local network. They never leave the cluster.",
        ))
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
            let notice_box = super::widgets::message_bar(
                k,
                if *is_err {
                    super::widgets::Tone::Danger
                } else {
                    super::widgets::Tone::Info
                },
                None,
                msg,
                None,
                None,
            );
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
            .id(super::page_scroll())
            .width(Length::Fill)
            .height(Length::Fill)
            .direction(slim())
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
            let back_link = link(
                k,
                "Back to files & folders",
                Some(Msg::ShareToggleTextMode(false)),
            );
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
                // Three lines; more scrolls.
                crate::wheel::by_lines(
                    text_editor(&self.share.text_editor)
                        .placeholder("Paste a command, URL, or note to send encrypted…")
                        .on_action(Msg::ShareTextEdit)
                        .size(13)
                        .padding([8, 12])
                        .height(Length::Fixed(68.))
                        .style(snippet_paint(k))
                ),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Clear",
                    (!self.share.text_input.is_empty()).then_some(Msg::ShareClearStaged),
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            inner = inner.push(top).push(input_row);
        } else {
            let folder_link = link(
                k,
                "choose a folder…",
                (!self.share.choosing).then_some(Msg::ShareChooseFolder),
            );
            let text_link = link(
                k,
                "send a text snippet…",
                Some(Msg::ShareToggleTextMode(true)),
            );

            let sub_links = row![
                label("or", 12, k.tertiary),
                folder_link,
                label("·", 12, k.tertiary),
                text_link,
            ]
            .spacing(1)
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
                self.share_btn(Next::Choose),
                None,
                "Choose files…",
                (!self.share.choosing).then_some(Msg::ShareChooseFiles),
            );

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
                    chip_row =
                        chip_row.push(icon_btn(k, Icon::X, 11, Some(Msg::ShareRemoveStaged(idx))));
                    chips = chips.push(
                        container(chip_row)
                            .padding(pad(1., 3., 1., 10.))
                            .style(boxed(k.group, k.separator, 1., 999.)),
                    );
                }
                let clear = quiet_link(k, "Clear", Some(Msg::ShareClearStaged));
                inner = inner.push(
                    row![
                        scrollable(chips)
                            .style(rail(k))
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::update::share::ShareTransfer;
    use sauron::share::{PeerInfo, TransferDirection, TransferState};

    #[test]
    fn one_button_at_most_is_solid() {
        let mut share = ShareState::new(std::path::Path::new("/home/me"), &Default::default());
        assert_eq!(next(&share), Some(Next::Choose));
        // Posts picked, but nothing to send them yet.
        let post = PeerInfo {
            host: "c1r2p3".into(),
            user: "someone".into(),
            ip: std::net::Ipv4Addr::new(10, 11, 2, 3).into(),
            tcp_port: 4242,
            relation: "cluster 1".into(),
            receiving: true,
        };
        share.selected_peers.insert(post.ip);
        assert_eq!(next(&share), Some(Next::Choose));

        share.text_mode = true;
        assert_eq!(next(&share), None, "there are no files to choose");
        share.set_text("ls -l".into());
        assert_eq!(next(&share), Some(Next::SendToPicked));
        share.selected_peers.clear();
        assert_eq!(next(&share), None, "any post can be next");

        share.selected_peers.insert(post.ip);
        share.pin_target = Some(post);
        assert_eq!(next(&share), Some(Next::SendWithCode));

        // Offers come before it all, one at a time.
        for id in [2, 4] {
            share.transfers.push(ShareTransfer {
                id,
                direction: TransferDirection::Receive,
                peer_host: "c1r2p3".into(),
                name: "notes.txt".into(),
                is_dir: false,
                is_text: false,
                file_count: 1,
                total_bytes: 10,
                left_out: Vec::new(),
                state: TransferState::PendingAccept,
            });
        }
        assert_eq!(next(&share), Some(Next::Accept(2)));
        share.transfers[0].state = TransferState::Connecting;
        assert_eq!(next(&share), Some(Next::Accept(4)));
    }
}
