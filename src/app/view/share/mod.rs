//! Cluster Share view: header, dashed drop zone / text composer, and responsive
//! two-column layout (`POSTS NEARBY` and `TRANSFERS`).

mod peers;
mod transfers;

use super::{widgets::*, El};
use crate::{
    app::{App, Msg},
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, button_paint, entry_paint, fill, pad, rail, slim, Btn, Colors},
};
use iced::{
    alignment,
    widget::{
        button, canvas, column, container, row, scrollable, text_editor, text_input, Column, Row,
        Stack,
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

impl App {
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
