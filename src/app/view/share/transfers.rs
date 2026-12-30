//! `TRANSFERS` card: incoming offers, active file/folder progress rows,
//! received text snippets with 1-click Copy, and Retry/Resume controls.

use super::Next;
use crate::{
    app::{
        glass,
        update::share::ShareTransfer,
        view::{widgets::*, El},
        App, Msg,
    },
    icons::{icon, Icon},
    theme::{alpha, bar_paint, boxed, pad, rail, slim, ui_font, Btn, Colors},
};
use iced::{
    font::Weight,
    widget::{column, container, progress_bar, row, scrollable, Column},
    Alignment, Color, Length,
};
use sauron::share::{format_bytes, format_eta, left_out_text, TransferDirection, TransferState};

impl App {
    pub(super) fn share_transfers_card(&self, k: Colors) -> El<'_> {
        let has_done = self.share.has_done();
        let clear_btn = link(k, "Clear done", has_done.then_some(Msg::ShareClearDone));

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
        let display_name = truncate_middle(&tr.name, 26);
        // It takes the room that's left, so a long one gives way to the
        // buttons after it.
        let name_label = |color: Color| {
            let name = one_line(&display_name, 13., color, Some(ui_font(Weight::Semibold)));
            if tr.is_text {
                row![icon(Icon::FileText, 12).color(k.accent), name]
                    .spacing(6)
                    .align_y(Alignment::Center)
            } else {
                row![name]
            }
        };

        match &tr.state {
            TransferState::Connecting => column![
                row![name_label(k.text), peer_tag]
                    .spacing(8)
                    .align_y(Alignment::Center),
                progress_bar(0.0..=1.0, 0.12)
                    .girth(5)
                    .style(bar_paint(k.track, alpha(k.accent, 0.65))),
                row![
                    label(
                        match tr.direction {
                            TransferDirection::Send => {
                                format!("Connecting to {} · verifying code…", tr.peer_host)
                            }
                            TransferDirection::Receive => "Getting ready to receive…".into(),
                        },
                        11,
                        k.accent,
                    )
                    .width(Length::Fill),
                    quiet_link(k, "Cancel", Some(Msg::ShareCancel(tr.id))),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(7)
            .into(),

            TransferState::WaitingAccept => column![
                row![name_label(k.text), peer_tag]
                    .spacing(8)
                    .align_y(Alignment::Center),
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
                    )
                    .width(Length::Fill),
                    quiet_link(k, "Cancel", Some(Msg::ShareCancel(tr.id))),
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
                        peer_tag,
                        icon_btn(k, Icon::X, 11, Some(Msg::ShareCancel(tr.id))),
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
                    row![name_label(k.text), peer_tag]
                        .spacing(8)
                        .align_y(Alignment::Center),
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
                        ),
                        btn(
                            k,
                            self.share_btn(Next::Accept(tr.id)),
                            None,
                            "Accept",
                            Some(Msg::ShareAccept(tr.id))
                        ),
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
                    let preview = truncate_tail(snippet.trim(), 180);
                    let copy_btn = btn_steady(
                        k,
                        Btn::Push,
                        None,
                        if copied { "Copied" } else { "Copy" },
                        &["Copy", "Copied"],
                        Some(Msg::ShareCopyText(tr.id)),
                    );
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
                    line = line.push(icon_btn(
                        k,
                        Icon::FolderOpen,
                        14,
                        Some(Msg::OpenFolder(open_dir)),
                    ));
                }
                // Never only "sent" when some of the folder wasn't.
                match left_out_text(&tr.left_out) {
                    Some(left_out) => column![
                        line,
                        label(left_out, 11, k.warning)
                            .width(Length::Fill)
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(4)
                    .into(),
                    None => line.into(),
                }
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
                    err_row = err_row.push(btn(
                        k,
                        Btn::Push,
                        Some(Icon::Refresh),
                        btn_label,
                        Some(Msg::ShareRetry(tr.id)),
                    ));
                }
                column![
                    row![name_label(k.text), peer_tag]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    err_row,
                ]
                .spacing(6)
                .into()
            }

            TransferState::Cancelled => {
                let mut line = row![name_label(k.secondary), label("cancelled", 12, k.tertiary),]
                    .spacing(8)
                    .align_y(Alignment::Center);
                if self.share.can_retry(tr.id) {
                    line = line.push(btn(
                        k,
                        Btn::Push,
                        Some(Icon::Refresh),
                        "Retry",
                        Some(Msg::ShareRetry(tr.id)),
                    ));
                }
                line.into()
            }
        }
    }
}
