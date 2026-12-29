//! Log time's days of the week to choose from, for the first-time setup and
//! for "Your week" (`ask::hours`).

use super::super::{
    widgets::{label, strong},
    El,
};
use crate::{
    app::Msg,
    theme::{button_paint, fill, Btn, Colors},
};
use iced::{
    widget::{button, container, Row},
    Alignment,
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
/// first-time setup.
pub(in crate::app::view) fn week_start_pills<'a>(k: Colors, week_start: u8) -> El<'a> {
    let active_ws = week_start % 7;
    let picker_bg = k.chip;
    let mut pills = Row::new().spacing(2).align_y(Alignment::Center);
    for &d in &WEEK_ORDER {
        let selected = d == active_ws;
        let lbl: El<'a> = if selected {
            strong(WEEKDAY_NAMES[d as usize], 11, k.text).into()
        } else {
            label(WEEKDAY_NAMES[d as usize], 11, k.secondary).into()
        };
        pills = pills.push(
            button(lbl)
                .padding([4, 8])
                .on_press(Msg::LogTimeSetWeekStart(d))
                .style(button_paint(k, Btn::Nav(selected))),
        );
    }
    container(pills)
        .padding(3)
        .style(fill(picker_bg, 10.))
        .into()
}

/// Weekdays in picker order, Sunday first (`0` = Mon .. `6` = Sun).
const WEEK_ORDER: [u8; 7] = [6, 0, 1, 2, 3, 4, 5];
