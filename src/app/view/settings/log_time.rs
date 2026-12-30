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
    widget::{container, row},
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
        // Off at its limit, where it would change nothing.
        let step = |name: &str, change: Change| {
            let mut after = p;
            change.apply(&mut after);
            let msg = (after != p).then_some(Msg::Clock(change));
            btn(k, Btn::Push, None, name, msg)
        };
        // The value has a width of its own, so the buttons stay put.
        let stepper = |less: Change, value: String, more: Change| -> El<'_> {
            row![
                step("−", less),
                container(label(value, 13, k.text)).center_x(84),
                step("+", more)
            ]
            .spacing(4)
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
        let names: &[&str] = if account.linked {
            &["Sign in again", "Refresh", "Syncing…"]
        } else {
            &["Connect Attendo", "Signing in…"]
        };
        let main = btn_steady(
            k,
            Btn::Push,
            None,
            account.button(),
            names,
            (!account.busy()).then_some(Msg::Attendo(account.command())),
        );
        let stacked = self.stack(260.);
        let actions = if account.can_disconnect() {
            let disconnect = btn(
                k,
                Btn::Plain,
                None,
                "Disconnect",
                (!account.busy()).then_some(Msg::AttendoAskDisconnect),
            );
            // The row is held at the left when it's stacked, else at the right.
            // The main one goes there, so it stays put when the other one
            // comes or goes.
            if stacked {
                row![main, disconnect].spacing(6)
            } else {
                row![disconnect, main].spacing(6)
            }
        } else {
            row![main]
        };
        let attendo = vec![setting_wide_marked(
            k,
            "1337 Attendo",
            self.new_mark(k, crate::app::types::section::LOG_TIME),
            Some(description),
            actions.into(),
            stacked,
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
                    Change::Goal(-30),
                    sauron::logtime::format_hm(p.weekly_goal_secs(), true),
                    Change::Goal(30),
                ),
                self.stack(190.),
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
                        Change::Idle(p.idle_mins.saturating_sub(1)),
                        format!("{} min", p.idle_mins),
                        Change::Idle(p.idle_mins + 1),
                    ),
                    self.stack(190.),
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
