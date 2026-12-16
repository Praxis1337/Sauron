//! Log time's small popups: "Your week" (goal and first day) and the
//! Attendo history, plus the first-day picker they share with the setup.

use super::super::{
    widgets::{btn, chart_segments, fill_w, label, strong},
    El,
};
use crate::{
    app::{
        attendo::{Command, Status},
        desktop_clock::Change,
        App, Msg,
    },
    icons::{icon, Icon},
    theme::{button_paint, fill, Btn, Colors},
};
use chrono::Duration;
use iced::{
    widget::{button, column, container, row, Column, Row},
    Alignment, Length,
};
use sauron::logtime::{format_hm, WEEKDAY_NAMES};

use super::heading;

impl App {
    /// "Your week": the weekly goal and the week's first day.
    pub(in crate::app::view) fn log_clock_sheet(&self, k: Colors) -> El<'_> {
        let p = self.c.desktop_clock;
        let step = |name, delta| {
            btn(
                k,
                Btn::Push,
                None,
                name,
                Some(Msg::Clock(Change::Goal(delta))),
            )
            .padding([5, 11])
        };
        let goal_row: El<'_> = if let Some(target) = self.attendo_goal_secs() {
            row![
                label("Weekly goal", 13, k.text),
                fill_w(),
                strong(format_hm(target, true), 13, k.text),
                label("· Attendo", 12, k.secondary),
            ]
            .align_y(Alignment::Center)
            .spacing(6)
            .into()
        } else {
            row![
                label("Weekly goal", 13, k.text),
                fill_w(),
                step("−", -30),
                strong(format_hm(p.weekly_goal_secs(), true), 13, k.text),
                step("+", 30)
            ]
            .align_y(Alignment::Center)
            .spacing(10)
            .into()
        };
        // The goal and the week's first day; the island has its own
        // settings page.
        column![
            heading(k, "Your week", false),
            goal_row,
            label("Week starts on", 12, k.secondary),
            week_start_pills(k, self.c.week_start),
            row![
                btn(
                    k,
                    Btn::Plain,
                    Some(Icon::ChevronRight),
                    "Island settings",
                    Some(Msg::IslandSettings)
                ),
                fill_w(),
                btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(16)
        .into()
    }

    /// Attendo's last two weeks, day by day.
    pub(in crate::app::view) fn history_sheet(
        &self,
        k: Colors,
        previous: bool,
        index: u8,
    ) -> El<'_> {
        let account = &self.attendo.view;
        let action = btn(
            k,
            Btn::Push,
            None,
            account.button(),
            (!account.busy()).then_some(Msg::Attendo(account.command())),
        );
        let mut content = column![heading(k, "Attendo history", true)].spacing(12);
        let Some(report) = &account.report else {
            return content
                .push(label(account.message(), 13, k.secondary))
                .push(action)
                .into();
        };
        // The same numbers as the bars: what Attendo counted, plus the days
        // it hasn't read yet.
        let hours = self.log_time_hours();
        let summary = if hours.period_range.is_some() {
            let counted = hours
                .week
                .slots
                .iter()
                .filter(|s| s.status == sauron::logtime::DayStatus::Counted)
                .count();
            format!(
                "This period · {} · {counted} of 7 days counted",
                format_hm(hours.week.total_secs, true)
            )
        } else {
            format!(
                "This period · {} · {} of 7 days counted",
                format_hm(report.total, true),
                report.counted
            )
        };
        content = content.push(
            row![label(summary, 12, k.secondary), fill_w(), action].align_y(Alignment::Center),
        );
        if account.status != Status::Ready {
            content = content.push(label(account.message(), 12, k.secondary));
        }
        let select = |previous, index| Msg::LogTimeHistory { previous, index };
        content = content.push(chart_segments(
            k,
            vec![
                ("Last 7 days", select(false, 0), !previous),
                ("7 days before", select(true, 0), previous),
            ],
            self.slid("log-history"),
            404.,
        ));
        // Resolve cached history by the actual calendar date, never by row
        // position. The 7 days before never overlap the last 7: the portal
        // keeps two weeks of days.
        let today = self.logtime.calendar_date();
        let last = today - Duration::days(if previous { 8 } else { 1 });
        let mut rows = Column::new().spacing(1);
        for i in 0..7 {
            let date = last - Duration::days(i64::from(i));
            let day = report.day(date);
            let time = day
                .and_then(|d| d.seconds)
                .map_or_else(|| "—".into(), |s| format_hm(s, true));
            let tone = match day.and_then(|d| d.counted) {
                Some(true) => k.success,
                Some(false) => k.warning,
                None => k.tertiary,
            };
            let line = row![
                label(
                    date.format("%a, %b %-d"),
                    12,
                    if i == index { k.accent } else { k.text }
                )
                .width(120),
                label(time, 12, k.secondary),
                fill_w(),
                label(day.map_or("No report", |d| d.status()), 12, tone),
                icon(Icon::ChevronRight, 13).color(k.tertiary)
            ]
            .align_y(Alignment::Center)
            .spacing(8);
            rows = rows.push(
                button(line)
                    .width(Length::Fill)
                    .padding([7, 10])
                    .style(button_paint(k, Btn::Nav(i == index)))
                    .on_press(select(previous, i)),
            );
        }
        let date = last - Duration::days(i64::from(index));
        let day = report.day(date);
        let info = day.map_or_else(
            || "No report".to_owned(),
            |d| format!("{} · {}", d.sponsorship(), d.status()),
        );
        let meals = day
            .and_then(|d| d.meals.as_deref())
            .unwrap_or("Not reported");
        let mut detail = column![
            row![
                strong(date.format("%a, %b %-d"), 13, k.text),
                fill_w(),
                label(info, 12, k.secondary)
            ]
            .align_y(Alignment::Center),
            label(format!("Meals · {meals}"), 12, k.secondary)
        ]
        .spacing(10);
        if account.command() == Command::Refresh {
            let eligible = day.is_some_and(|d| d.can_review());
            detail = detail.push(btn(
                k,
                if eligible { Btn::Primary } else { Btn::Push },
                Some(Icon::ExternalLink),
                if eligible {
                    "Count in Attendo"
                } else {
                    "View profile"
                },
                (!account.busy()).then_some(Msg::Attendo(Command::Profile)),
            ));
        }
        content
            .push(rows)
            .push(
                container(detail)
                    .padding(14)
                    .width(Length::Fill)
                    .style(fill(k.card_inset, 12.)),
            )
            .push(row![
                label("Today’s meals pending", 11, k.secondary),
                fill_w(),
                label(
                    format!(
                        "Updated {} · {}",
                        report.as_of.format("%b %-d"),
                        report.updated.format("%H:%M")
                    ),
                    11,
                    k.tertiary
                )
            ])
            .into()
    }
}

/// The 7-day pill picker (`Sun`..`Sat`) for the week's first day, used by
/// "Your week" and by step 3 of the first-time Log time setup popup.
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
