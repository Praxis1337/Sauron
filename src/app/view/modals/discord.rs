//! The PRAXIS Club Discord popup.

use super::super::super::{App, Msg};
use super::super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, fill, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, Column},
    Alignment, Length, Theme,
};

impl App {
    /// PRAXIS Club Discord popup: invites users to contribute, request
    /// features, or report bugs, with copyable link and direct browser launch.
    pub(super) fn discord_sheet(&self, k: Colors) -> El<'_> {
        let discord = if k.dark { rgb(0x7280ff) } else { rgb(0x5865f2) };
        let badge_bg = crate::theme::mix(k.group, discord, if k.dark { 0.16 } else { 0.12 });
        let badge = container(mini_glyph(MiniKind::Discord(badge_bg), 22., discord))
            .width(44)
            .height(44)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(badge_bg, 12.));
        let header = row![
            badge,
            column![
                strong("PRAXIS Club Discord", 15, k.text),
                label(
                    "Contribute, request features, or report a bug",
                    12,
                    k.secondary
                ),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let topic = |heading: &'static str, detail: &'static str| -> El<'_> {
            let text_col = Column::new()
                .spacing(3)
                .push(strong(heading, 12, k.text))
                .push(label(detail, 11, k.tertiary));
            container(text_col)
                .width(Length::FillPortion(1))
                .padding([10, 10])
                .style(boxed(k.window, k.separator, 1., 12.))
                .into()
        };
        let topics = row![
            topic("Bug reports", "Glitches, crashes & fixes"),
            topic("Features", "Ideas & improvements"),
            topic("Contribute", "Code, testing & PRs"),
        ]
        .spacing(8);

        let copied = self
            .discord_copied_at
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
        let copy_fg = if copied { k.success } else { k.accent };
        let copy_bg = k.tint(copy_fg);
        let copy_label: El<'_> = if copied {
            row![
                icon(Icon::Check, 11).color(copy_fg),
                strong("Copied", 11, copy_fg)
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
        } else {
            strong("Copy link", 11, copy_fg).into()
        };
        let copy_btn = button(copy_label)
            .padding([5, 10])
            .on_press(Msg::CopyDiscordLink)
            .style(move |_: &Theme, status| {
                let bg = match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        alpha(copy_fg, if k.dark { 0.28 } else { 0.20 })
                    }
                    _ => copy_bg,
                };
                button::Style {
                    background: Some(bg.into()),
                    text_color: copy_fg,
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            });
        let url = mono(crate::app::DISCORD_INVITE, k.text).width(Length::Fill);
        let invite_row = row![url, copy_btn].spacing(8).align_y(Alignment::Center);
        let invite_box = container(invite_row)
            .width(Length::Fill)
            .padding([8, 12])
            .style(boxed(k.window, k.separator, 1., 12.));

        let close_btn = btn(k, Btn::Push, None, "Done", Some(Msg::Close));
        let open_btn = btn(
            k,
            Btn::Primary,
            Some(Icon::ExternalLink),
            "Open Discord",
            Some(Msg::OpenUrl(crate::app::DISCORD_INVITE)),
        );
        let actions = row![close_btn, fill_w(), open_btn]
            .spacing(8)
            .align_y(Alignment::Center);

        column![
            header,
            label(
                "Do you want to contribute to Sauron, suggest a new feature, or report a bug? Head over to our community channels on the PRAXIS club Discord.",
                13,
                k.secondary,
            ),
            topics,
            invite_box,
            actions,
        ]
        .spacing(14)
        .into()
    }
}
