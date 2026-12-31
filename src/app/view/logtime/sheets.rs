//! Log time's days of the week to choose from, for the first-time setup
//! (`ask::start`) and for "Your week" (`ask::hours`).

use crate::app::Msg;
use sauron::logtime::WEEKDAY_NAMES;

/// Weekdays in picker order, Sunday first (`0` = Mon .. `6` = Sun).
const WEEK_ORDER: [u8; 7] = [6, 0, 1, 2, 3, 4, 5];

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
