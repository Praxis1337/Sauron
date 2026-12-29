//! Settings › Log time: Attendo, the weekly goal, today's target and the
//! idle reminder.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg,
    },
    theme::{Btn, Colors},
};
use iced::{
    widget::{row, Row},
    Alignment,
};

impl App {
    /// Settings › Log time: Attendo, the week and today's target, and the
    /// idle reminder.
    pub(super) fn log_time_settings(&self, k: Colors) -> Groups<'_> {
        use crate::app::attendo::Status;
        use crate::app::desktop_clock::Change;
        use sauron::config::ClockPrefs;
        let p = self.c.desktop_clock;
        let button = |title: &str, msg: Msg| btn(k, Btn::Push, None, title, Some(msg));
        let stepper = |less: Msg, value: String, more: Msg| -> El<'_> {
            row![
                button("−", less),
                label(value, 13, k.text),
                button("+", more)
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into()
        };

        let account = &self.attendo.view;
        let description = if let Some(report) = account
            .report
            .as_ref()
            .filter(|_| account.status == Status::Ready)
        {
            // The same numbers as Log time's: Attendo's counted days, the
            // days it hasn't read yet and today.
            let hours = self.log_time_hours();
            let updated = report.updated.format("%H:%M");
            if hours.period_range.is_some() {
                format!(
                    "{} this period · {} · Updated {updated}",
                    sauron::logtime::format_hm(hours.week.total_secs, true),
                    hours.week.goal_detail(self.weekly_goal_secs()),
                )
            } else {
                // Not following its period: only what Attendo counted.
                format!(
                    "{} counted this period · Updated {updated}",
                    sauron::logtime::format_hm(report.total, true),
                )
            }
        } else {
            account.message().into_owned()
        };
        let mut actions = Row::new().spacing(6).push(btn(
            k,
            Btn::Push,
            None,
            account.button(),
            (!account.busy()).then_some(Msg::Attendo(account.command())),
        ));
        if account.can_disconnect() {
            actions = actions.push(btn(
                k,
                Btn::Plain,
                None,
                "Disconnect",
                (!account.busy()).then_some(Msg::AttendoAskDisconnect),
            ));
        }
        let attendo = vec![setting_wide_marked(
            k,
            "1337 Attendo",
            self.new_mark(k, crate::app::types::section::LOG_TIME),
            Some(description),
            actions.into(),
            self.stack(210.),
        )];

        let goal_setting = if let Some(target) = self.attendo_goal_secs() {
            setting_wide(
                k,
                "Weekly goal",
                Some("Synced from your Attendo profile. Disconnect to set manually.".into()),
                row![
                    strong(sauron::logtime::format_hm(target, true), 13, k.text),
                    label("· Attendo", 12, k.secondary),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into(),
                self.stack(175.),
            )
        } else {
            setting_wide(
                k,
                "Weekly goal",
                Some("Attendo's target when linked.".into()),
                stepper(
                    Msg::Clock(Change::Goal(-30)),
                    sauron::logtime::format_hm(p.weekly_goal_secs(), true),
                    Msg::Clock(Change::Goal(30)),
                ),
                self.stack(175.),
            )
        };

        let week =
            vec![
            setting(
                k,
                "Follow Attendo's week",
                Some(
                    "Use Attendo's period: 7 counted days. Days not counted still add their hours."
                        .into(),
                ),
                switch(k, p.follow_attendo, 18, self.flip_clock(Change::FollowAttendo(true)), |v| {
                    Msg::Clock(Change::FollowAttendo(v))
                }),
            ),
            goal_setting,
        ];

        let mut target = vec![setting(
            k,
            "Show what's left today",
            Some("The rest of the goal, spread over the days left.".into()),
            switch(
                k,
                p.show_need,
                18,
                self.flip_clock(Change::ShowNeed(true)),
                |v| Msg::Clock(Change::ShowNeed(v)),
            ),
        )];
        if p.show_need {
            target.push(setting_wide(
                k,
                "Spread over",
                Some("Days you plan to log.".into()),
                segmented(
                    k,
                    vec![
                        (
                            "Every day",
                            Msg::Clock(Change::NeedWeekdays(false)),
                            !p.need_weekdays,
                        ),
                        (
                            "Weekdays",
                            Msg::Clock(Change::NeedWeekdays(true)),
                            p.need_weekdays,
                        ),
                    ],
                    self.slid("clock.weekdays"),
                    None,
                ),
                self.stack(segmented_width(&["Every day", "Weekdays"])),
            ));
        }

        let mut reminder = Vec::new();
        if p.enabled {
            reminder.push(setting(
                k,
                "Idle reminder",
                Some(
                    "Draws a border before your screen would count as idle. It doesn't lock your screen."
                        .into(),
                ),
                switch(k, p.reminder, 18, self.flip_clock(Change::Reminder(true)), |v| {
                    Msg::Clock(Change::Reminder(v))
                }),
            ));
            if p.reminder {
                reminder.push(setting_wide(
                    k,
                    "Idle after",
                    Some("No keyboard or mouse for this long.".into()),
                    stepper(
                        Msg::Clock(Change::Idle(p.idle_mins.saturating_sub(1))),
                        format!("{} min", p.idle_mins),
                        Msg::Clock(Change::Idle(p.idle_mins + 1)),
                    ),
                    self.stack(175.),
                ));
                let starts = u32::from(p.idle_mins) * 60
                    - u32::from(ClockPrefs::warns_for(p.idle_mins, p.warn_secs));
                let warn = ClockPrefs::WARN_CHOICES
                    .into_iter()
                    .map(|v| {
                        (
                            ["10 s", "15 s", "30 s", "60 s"][ClockPrefs::WARN_CHOICES
                                .iter()
                                .position(|c| *c == v)
                                .unwrap_or(0)],
                            Msg::Clock(Change::Warn(v)),
                            p.warn_secs == v,
                        )
                    })
                    .collect();
                reminder.push(setting_wide(
                    k,
                    "Warn for",
                    Some(format!(
                        "The border starts at {}:{:02} idle.",
                        starts / 60,
                        starts % 60
                    )),
                    segmented(k, warn, self.slid("clock.warn"), None),
                    self.stack(segmented_width(&["10 s", "15 s", "30 s", "60 s"])),
                ));
            }
            reminder.push(setting(
                k,
                "Preview idle reminder",
                Some(
                    if self.calm() {
                        "See how it looks."
                    } else {
                        "Try the animation."
                    }
                    .into(),
                ),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Test alert",
                    self.clock_ready().then_some(Msg::ClockTest),
                )
                .into(),
            ));
        }

        let mut groups = vec![
            ("Attendo", attendo),
            ("Week", week),
            ("Today's target", target),
        ];
        if !reminder.is_empty() {
            groups.push(("Idle reminder", reminder));
        }
        groups
    }
}
