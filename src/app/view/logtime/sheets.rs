//! Log time's days of the week to choose from, for the first-time setup and
//! for "Your week" (`ask::hours`).

use super::super::El;
use crate::{
    app::Msg,
    theme::{alpha, fill, ui_font, Colors},
};
use iced::{
    font::Weight,
    widget::{button, container, text, Row},
    Color, Length, Theme,
};
use sauron::logtime::WEEKDAY_NAMES;

/// The week's first day, to choose: each day, what choosing it does, and
/// whether it's the one.
pub(in crate::app::view) fn week_days(first: u8) -> Vec<(&'static str, Msg, bool)> {
    WEEK_ORDER
        .iter()
        .map(|&d| {
            let name = WEEKDAY_NAMES[usize::from(d)];
            (name, Msg::LogTimeSetWeekStart(d), d == first % 7)
        })
        .collect()
}

/// The 7-day pill picker (`Sun`..`Sat`) for the week's first day, in step 3 of the
/// first-time setup. Its days look as they do in "Your week".
pub(in crate::app::view) fn week_start_pills<'a>(k: Colors, week_start: u8) -> El<'a> {
    let mut pills = Row::new().spacing(4);
    for (name, msg, on) in week_days(week_start) {
        let name = text(name).size(12).font(ui_font(Weight::Semibold));
        pills = pills.push(
            button(container(name).center_x(Length::Fill))
                .width(44)
                .padding([6, 0])
                .on_press(msg)
                .style(move |_: &Theme, status| button::Style {
                    background: match status {
                        _ if on => Some(k.accent.into()),
                        button::Status::Hovered | button::Status::Pressed => {
                            Some(alpha(k.text, 0.07).into())
                        }
                        _ => None,
                    },
                    // The white fades with the popup, as the rest does.
                    text_color: if on {
                        alpha(Color::WHITE, k.window.a)
                    } else {
                        k.text
                    },
                    border: iced::border::rounded(12),
                    ..Default::default()
                }),
        );
    }
    container(pills).padding(3).style(fill(k.chip, 15.)).into()
}

/// Weekdays in picker order, Sunday first (`0` = Mon .. `6` = Sun).
const WEEK_ORDER: [u8; 7] = [6, 0, 1, 2, 3, 4, 5];
