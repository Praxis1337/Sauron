//! The Settings page: the section list (or tabs, when narrow) and the
//! chosen section, built as groups of rows under captions.
//!
//! Sections, in [`SECTIONS`] order: General, Protection, Encryption and
//! Share are built in `settings`; Log time, Island, Focus and Notes, and
//! Keyboard each have their own `*_settings` builder.

use super::super::{glass, App, Msg, Switch};
use super::{widgets::*, El, SETTINGS_NAV};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, image, row, text, Column, Row, Space},
    Alignment, Color, Length,
};
use sauron::{
    config::{SecurityPreset, ThemeMode},
    vault::{self},
};

/// The Settings sections in order (`settings_section` is an index into
/// this): icon, title, and the short name on a tab.
const SECTIONS: [(Icon, &str, &str); 8] = [
    (Icon::Settings, "General", "General"),
    (Icon::Shield, "Protection", "Protection"),
    (Icon::Lock, "Encryption", "Encryption"),
    (Icon::Download, "Share", "Share"),
    (Icon::Clock, "Log time", "Log time"),
    (Icon::Desktop, "Island", "Island"),
    (Icon::Target, "Focus and Notes", "Focus"),
    (Icon::Keyboard, "Keyboard", "Keys"),
];

/// Where "Update channel" is in General's rows.
const GENERAL_CHANNEL_ROW: usize = 4;

/// The Settings sections with something this version added: their new rows
/// carry a "New" mark until the section has been seen once.
const NEW_IN: [usize; 4] = {
    use crate::app::types::section::{ENCRYPTION, GENERAL, ISLAND, LOG_TIME};
    [GENERAL, ENCRYPTION, LOG_TIME, ISLAND]
};
/// The dot on a section (and on Settings in the sidebar) with new marks.
pub(super) const NEW_DOT: f32 = 7.;

impl App {
    /// Whether Settings section `section` still has "New" marks to show:
    /// not seen yet, or seen during this visit. Island's are on rows shown
    /// only while the island is on.
    pub(in crate::app) fn new_marks_in(&self, section: usize) -> bool {
        use crate::app::types::section::ISLAND;
        let now = sauron::config::new_marks_bit(section)
            .is_some_and(|bit| self.marks_seen_now & bit != 0);
        NEW_IN.contains(&section)
            && (section != ISLAND || self.c.desktop_clock.enabled)
            && (now || self.c.new_marks_unseen(section))
    }

    /// Whether any section still has: the dot on Settings in the sidebar.
    pub(in crate::app) fn new_marks_anywhere(&self) -> bool {
        NEW_IN.into_iter().any(|s| self.new_marks_in(s))
    }

    /// How long the section on screen has been open (seconds), while its
    /// marks still glint: for a little while after it opens, and never
    /// with Reduce motion. The glint keeps time from there, so it starts
    /// as the section opens and ends at rest.
    fn new_marks_glint(&self) -> Option<f32> {
        let open_for = self.tab_changed.max(self.section_changed).elapsed();
        (!self.calm() && self.new_marks_in(self.settings_section) && open_for < GLINT_FOR)
            .then_some(open_for.as_secs_f32())
    }

    /// Whether the marks on screen are still glinting.
    pub(in crate::app) fn new_marks_glinting(&self) -> bool {
        self.new_marks_glint().is_some()
    }

    /// The "New" mark for a row of `section`, while that section's marks
    /// haven't been seen.
    fn new_mark(&self, k: Colors, section: usize) -> Option<El<'_>> {
        self.new_marks_in(section)
            .then(|| new_chip(k, self.new_marks_glint()))
    }

    /// Settings › Island: the pill over the top bar, its timer, and the
    /// notifications it shows.
    fn island_settings<'a>(&'a self, k: Colors) -> Vec<(&'static str, Vec<El<'a>>)> {
        use crate::app::desktop_clock::Change;
        use crate::app::types::IslandRow;
        use sauron::config::TimerShows;
        let p = self.c.desktop_clock;
        let on = |v: bool, change: fn(bool) -> Change| {
            switch(k, v, 18, 1., move |v| Msg::Clock(change(v)))
        };
        // Each row tells the preview above when the pointer comes over it.
        let shows = |row: IslandRow, el: El<'a>| -> El<'a> {
            iced::widget::mouse_area(el)
                .on_enter(Msg::IslandPreview(row))
                .into()
        };
        let mut bar = vec![shows(
            IslandRow::Show,
            setting(
                k,
                "Show the island",
                Some(self.clock_status()),
                on(p.enabled, Change::Enable),
            ),
        )];
        if !p.enabled {
            return vec![("In the top bar", bar)];
        }
        bar.push(shows(
            IslandRow::Dock,
            setting(
                k,
                "Sit in the top bar",
                Some("Floats under it when the bar has no room.".into()),
                switch(k, p.docked, 18, 1., |_| Msg::Clock(Change::Dock)),
            ),
        ));
        bar.push(shows(
            IslandRow::Dock,
            setting(
                k,
                "Placement",
                Some("Drag the island to move it.".into()),
                btn(k, Btn::Push, None, "Reset", Some(Msg::Clock(Change::Reset))).into(),
            ),
        ));
        let choices = TimerShows::ALL
            .into_iter()
            .map(|v| (v.label(), Msg::Clock(Change::Shows(v)), p.shows == v))
            .collect();
        let timer = vec![
            shows(
                IslandRow::Timer,
                setting_wide(
                    k,
                    "Timer shows",
                    Some(
                        match p.shows {
                            TimerShows::Today => "Today's time so far.",
                            TimerShows::ToGo => "What's left of today's target.",
                            TimerShows::Week => "The week's total so far.",
                        }
                        .into(),
                    ),
                    segmented(k, choices, None, None),
                    self.stack(segmented_width(&["Today", "To go", "Week"])),
                ),
            ),
            shows(
                IslandRow::Seconds,
                setting(
                    k,
                    "Show seconds",
                    None,
                    switch(k, p.seconds, 18, 1., |_| Msg::Clock(Change::Seconds)),
                ),
            ),
        ];
        let mark = || self.new_mark(k, crate::app::types::section::ISLAND);
        let mut notes = vec![shows(
            IslandRow::Notifications,
            setting_marked(
                k,
                "Show notifications in the island",
                mark(),
                Some(
                    "Banners come from the island instead of GNOME, and wait in its list. Apps muted in GNOME stay muted."
                        .into(),
                ),
                on(p.notifications, Change::Notifications),
            ),
        )];
        if p.notifications {
            notes.push(shows(
                IslandRow::Dnd,
                setting_marked(
                    k,
                    "Do not disturb",
                    mark(),
                    Some(
                        "Banners wait in the list. The same switch as the moon in the island's list."
                            .into(),
                    ),
                    on(p.dnd, Change::Dnd),
                ),
            ));
        }
        let music = vec![
            shows(
                IslandRow::Calls,
                setting_marked(
                    k,
                    "Pause during calls",
                    mark(),
                    Some("While an app uses your microphone. Your music resumes after.".into()),
                    on(p.pause_in_calls, Change::PauseInCalls),
                ),
            ),
            shows(
                IslandRow::OneAtATime,
                setting_marked(
                    k,
                    "One at a time",
                    mark(),
                    Some("Starting something new pauses what was playing, until it ends.".into()),
                    on(p.one_at_a_time, Change::OneAtATime),
                ),
            ),
        ];
        use crate::app::desktop_clock::Tool;
        let tool = |name: &'static str, about: &'static str, t: Tool, v: bool| {
            let row = IslandRow::of(Change::Tool(t, v)).unwrap_or(IslandRow::Show);
            shows(
                row,
                setting_marked(
                    k,
                    name,
                    mark(),
                    Some(about.into()),
                    switch(k, v, 18, 1., move |v| Msg::Clock(Change::Tool(t, v))),
                ),
            )
        };
        let tools = p.tools;
        let also = vec![
            tool(
                "Focus timer",
                "Its countdown in the pill's Now zone while it runs.",
                Tool::Focus,
                tools.focus,
            ),
            tool(
                "Eye breaks",
                "The 30-second warning, with Start now and Snooze.",
                Tool::Breaks,
                tools.breaks,
            ),
            tool(
                "Camera and screen in use",
                "A chip in the pill's Status zone while an app uses them.",
                Tool::Privacy,
                tools.privacy,
            ),
            tool(
                "Monitor alerts",
                "Sauron's alert window still opens when the island can't be seen.",
                Tool::Alerts,
                tools.alerts,
            ),
            tool(
                "Share requests",
                "Accept or decline files without opening Sauron.",
                Tool::Share,
                tools.share,
            ),
        ];
        vec![
            ("In the top bar", bar),
            ("Timer", timer),
            ("Notifications", notes),
            ("Music", music),
            ("Also in the island", also),
        ]
    }

    /// Settings › Log time: Attendo, the week and today's target, and the
    /// idle reminder.
    fn log_time_settings(&self, k: Colors) -> Vec<(&'static str, Vec<El<'_>>)> {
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

        let week = vec![
            setting(
                k,
                "Follow Attendo's week",
                Some(
                    "Use Attendo's period: 7 counted days. Days not counted still add their hours."
                        .into(),
                ),
                switch(k, p.follow_attendo, 18, 1., |v| {
                    Msg::Clock(Change::FollowAttendo(v))
                }),
            ),
            goal_setting,
        ];

        let mut target = vec![setting(
            k,
            "Show what's left today",
            Some("The rest of the goal, spread over the days left.".into()),
            switch(k, p.show_need, 18, 1., |v| Msg::Clock(Change::ShowNeed(v))),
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
                    None,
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
                switch(k, p.reminder, 18, 1., |v| Msg::Clock(Change::Reminder(v))),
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
                let starts = u32::from(p.idle_mins) * 60 - u32::from(p.warn_secs);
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
                    segmented(k, warn, None, None),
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

    /// A setting row with an on/off switch for `key`. The switch slides
    /// when flipped (its flip key is the `Switch`'s name).
    fn toggle_row(&self, k: Colors, title: &str, sub: String, on: bool, key: Switch) -> El<'_> {
        self.toggle_row_marked(k, title, None, sub, on, key)
    }

    /// [`App::toggle_row`] with a mark beside its name.
    fn toggle_row_marked<'a>(
        &self,
        k: Colors,
        title: &str,
        mark: Option<El<'a>>,
        sub: String,
        on: bool,
        key: Switch,
    ) -> El<'a> {
        setting_marked(
            k,
            title,
            mark,
            Some(sub),
            switch(k, on, 18, self.flip(&format!("{key:?}")), move |v| {
                Msg::Toggle(key, v)
            }),
        )
    }

    /// The chosen Settings section: its title, then its groups of rows.
    pub(super) fn settings(&self, k: Colors) -> El<'_> {
        let preset_text = match self.c.preset {
            SecurityPreset::Relaxed => "Watches everything; activity feed only, no alert dialogs.",
            SecurityPreset::Normal => {
                "Alerts for SSH, VNC, remote tools, logins and other accounts."
            }
            SecurityPreset::Strict => "The same as Normal: every detector, with alert dialogs.",
            SecurityPreset::Custom => "Your own mix of detectors.",
        };
        let stack_preset = self.stack(segmented_width(&["Relaxed", "Normal", "Strict", "Custom"]));
        let preset = segmented(
            k,
            [
                ("Relaxed", SecurityPreset::Relaxed),
                ("Normal", SecurityPreset::Normal),
                ("Strict", SecurityPreset::Strict),
                ("Custom", SecurityPreset::Custom),
            ]
            .into_iter()
            .map(|(n, p)| (n, Msg::Preset(p), self.c.preset == p))
            .collect(),
            self.slid("preset"),
            stack_preset.then_some(self.settings_row_width()),
        );
        let protection: Vec<El> = vec![
                setting_wide(
                    k,
                    "Security level",
                    Some(preset_text.into()),
                    preset,
                    stack_preset,
                ),
                self.toggle_row(k, "Monitoring", "Watch for remote access while Sauron runs.".into(), self.c.monitoring, Switch::Monitoring),
                self.toggle_row(k, "Show alert dialogs", "Open a dialog for each new sign of being watched.".into(), self.c.auto_alert_modal, Switch::Alerts),
                self.toggle_row(k, "Camera and microphone alerts", "Warn when the camera or microphone turns on, even if its light stays off. You can leave it running.".into(), self.c.device_alerts, Switch::Devices),
                self.toggle_row(k, "Screenshot alerts", if self.screenshots_unavailable {
                        "Not available on this desktop (needs X11 with RECORD).".into()
                    } else {
                        "Warn when a program takes a picture of your screen. X11 can't block screenshots, so Sauron tells you instead.".into()
                    }, self.c.screenshot_alerts, Switch::Screenshots),
            ];

        let mut ignore_rows: Vec<El> = vec![
            self.toggle_row(
                k,
                "GitHub SSH",
                "Keep outgoing SSH to GitHub in logs without popups or notifications.".into(),
                self.c.allow_github_ssh,
                Switch::GitHubSsh,
            ),
            self.toggle_row(
                k,
                "42-CRC telemetry (10.23.1.31)",
                "Keep routine school telemetry in logs without popups or notifications.".into(),
                self.c.allow_crc_telemetry,
                Switch::CrcTelemetry,
            ),
            self.toggle_row(
                k,
                "Bocal (10.23.0.0/16)",
                "Keep routine campus Bocal SSH, sessions, and checks in logs without alerts."
                    .into(),
                self.c.allow_bocal,
                Switch::Bocal,
            ),
        ];
        for (target, name) in &self.c.ignored_hosts {
            ignore_rows.push(setting(
                k,
                target,
                Some(format!("{name} · logged silently")),
                btn(
                    k,
                    Btn::Plain,
                    Some(Icon::X),
                    "",
                    Some(Msg::DropIgnoreRule(target.clone())),
                )
                .padding([2, 4])
                .into(),
            ));
        }
        ignore_rows.push(
            row![
                field(k, "IP or subnet (e.g. 10.23.1.3)", &self.ignore_host)
                    .on_input(Msg::IgnoreHost)
                    .on_submit(Msg::SaveIgnoreRule),
                field(k, "Label (e.g. School server)", &self.ignore_label)
                    .on_input(Msg::IgnoreLabel)
                    .on_submit(Msg::SaveIgnoreRule),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Plus),
                    "Ignore",
                    Some(Msg::SaveIgnoreRule)
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .padding([8, 12])
            .into(),
        );

        let mut port_rows: Vec<El> = Vec::new();
        for (port, name) in &self.c.custom_ports {
            port_rows.push(setting(
                k,
                &format!("Port {port}"),
                Some(name.clone()),
                btn(k, Btn::Plain, Some(Icon::X), "", Some(Msg::DropRule(*port)))
                    .padding([2, 4])
                    .into(),
            ));
        }
        port_rows.push(
            row![
                field(k, "Port", &self.rule_port)
                    .on_input(Msg::RulePort)
                    .on_submit(Msg::SaveRule)
                    .width(80),
                field(k, "Label, like Lab display", &self.rule_label)
                    .on_input(Msg::RuleLabel)
                    .on_submit(Msg::SaveRule),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Plus),
                    "Add port",
                    Some(Msg::SaveRule)
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .padding([8, 12])
            .into(),
        );

        let any_managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let helper_controls: El = if self.installing_helper {
            let text = if self.helper_updating {
                "Updating…"
            } else {
                "Installing…"
            };
            btn(k, Btn::Push, None, text, None).into()
        } else if !self.helper_ready {
            btn(k, Btn::Push, None, "Install", Some(Msg::InstallGocryptfs)).into()
        } else if self.helper_update.is_some() {
            let kind = if self.helper_outdated {
                Btn::Primary
            } else {
                Btn::Push
            };
            let update_btn = btn(
                k,
                kind,
                Some(Icon::Download),
                "Update",
                (!self.busy).then_some(Msg::UpdateGocryptfs),
            );
            let setup_btn = btn(
                k,
                Btn::Push,
                None,
                "Set up folders",
                Some(Msg::InstallGocryptfs),
            );
            row![update_btn, setup_btn].spacing(6).into()
        } else {
            btn(
                k,
                Btn::Push,
                None,
                "Set up folders",
                Some(Msg::InstallGocryptfs),
            )
            .into()
        };
        let helper_sub = if self.helper_ready
            || self.installing_helper
            || self.helper_refused.is_some()
            || self.helper_status.starts_with("Installation failed")
            || self.helper_status.starts_with("Update failed")
        {
            self.helper_status.clone()
        } else {
            "Not installed. Encrypted folders need it.".into()
        };
        let encryption: Vec<El> = vec![
            setting(k, "gocryptfs", Some(helper_sub), helper_controls),
            setting_marked(
                k,
                "Face unlock",
                self.new_mark(k, crate::app::types::section::ENCRYPTION),
                Some(if self.face_enrolled {
                    "Face enrolled".into()
                } else {
                    "Not set up".into()
                }),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::FaceId),
                    if self.face_enrolled {
                        "Manage…"
                    } else {
                        "Set up…"
                    },
                    (!self.busy).then_some(if self.face_enrolled {
                        Msg::FaceSettings
                    } else {
                        Msg::FaceSetup
                    }),
                )
                .into(),
            ),
            setting(
                k,
                "Phone unlock",
                Some(if self.phone_enrolled {
                    "On: approve on your phone instead of typing your password".into()
                } else {
                    "Use your phone as a security key".into()
                }),
                if self.phone_enrolled {
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Key),
                        "Turn off…",
                        (!self.busy).then_some(Msg::PhoneRemove),
                    )
                } else {
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Key),
                        "Set up…",
                        (!self.busy).then_some(Msg::PhoneSetup),
                    )
                }
                .into(),
            ),
            setting(
                k,
                "Folder password",
                Some("Changes the password for every encrypted folder.".into()),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Key),
                    "Change…",
                    (self.helper_ready && any_managed && !self.installing_helper && !self.busy)
                        .then_some(Msg::ChangePassword),
                )
                .into(),
            ),
            setting(
                k,
                "Remove encryption from items",
                Some(
                    "Choose specific browsers or folders to turn back into normal files, leaving the rest encrypted."
                        .into(),
                ),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Choose…",
                    (any_managed && self.helper_ready && !self.busy)
                        .then_some(Msg::RemoveSelectPrompt),
                )
                .into(),
            ),
            setting(
                k,
                "Remove all encryption",
                Some(
                    "Turns every encrypted folder back into normal files. Needs your password."
                        .into(),
                ),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Remove all…",
                    (any_managed && self.helper_ready && !self.busy)
                        .then_some(Msg::RemoveAllPrompt),
                )
                .into(),
            ),
            setting(
                k,
                "Erase vault",
                Some("Forgot your password? Deletes all encrypted files for good.".into()),
                btn(
                    k,
                    Btn::Destructive,
                    Some(Icon::Trash),
                    "Erase…",
                    ((any_managed
                        || self.count != Ok(0)
                        || !self.orphans(&self.c.encrypt_dirs).is_empty())
                        && !self.busy)
                        .then_some(Msg::ErasePrompt),
                )
                .into(),
            ),
        ];

        let stack_theme = self.stack(segmented_width(&["Auto", "Light", "Dark"]));
        let appearance = segmented(
            k,
            [
                ("Auto", ThemeMode::System),
                ("Light", ThemeMode::Light),
                ("Dark", ThemeMode::Dark),
            ]
            .into_iter()
            .map(|(n, m)| (n, Msg::SetTheme(m), self.c.theme == m))
            .collect(),
            self.slid("theme"),
            stack_theme.then_some(self.settings_row_width()),
        );
        // Updates: the version running, its channel, and what the last check
        // found, all in place: checking spins, a ready update pulses, an
        // install shows its progress along the row, and every new status
        // line rises in.
        let released = sauron::updates::is_released();
        let dev_channel = self.c.update_channel == sauron::updates::Channel::Dev;
        let dev_build = sauron::updates::built_channel() == sauron::updates::Channel::Dev;
        let ready = self.update_release.is_some();
        let stage = self.update_stage.load(std::sync::atomic::Ordering::Relaxed);
        let (update_text, update_color) = if !released {
            (
                "Built on this post, so it doesn't update itself.".to_string(),
                k.secondary,
            )
        } else if self.update_busy {
            (
                match (stage, self.downloaded()) {
                    (sauron::updates::DOWNLOADING, Some(part)) => {
                        format!("Downloading… {}%", (part * 100.) as u32)
                    }
                    (sauron::updates::DOWNLOADING, None) => {
                        "Downloading and checking the signature…".into()
                    }
                    (sauron::updates::INSTALLING, _) => "Installing…".into(),
                    _ => "Installed. Restarting Sauron…".into(),
                },
                k.secondary,
            )
        } else if self.update_checking {
            (
                format!(
                    "Checking the {} channel…",
                    if dev_channel { "dev" } else { "beta" }
                ),
                k.secondary,
            )
        } else if let Some(error) = &self.update_failed {
            (error.clone(), k.danger)
        } else if let Some(release) = &self.update_release {
            (
                format!(
                    "{}{} is ready · signed",
                    if dev_build && !dev_channel {
                        "Beta "
                    } else {
                        ""
                    },
                    release.version
                ),
                k.accent,
            )
        } else if let Some(at) = self.update_checked_at {
            (
                match at.elapsed().as_secs() / 60 {
                    0 => "Up to date · checked just now".to_string(),
                    1 => "Up to date · checked 1 min ago".to_string(),
                    m if m < 60 => format!("Up to date · checked {m} min ago"),
                    m => format!("Up to date · checked {} h ago", m / 60),
                },
                k.secondary,
            )
        } else {
            ("Signed releases only".to_string(), k.secondary)
        };
        let (tag, tag_color) = if !released {
            ("LOCAL", k.secondary)
        } else if dev_build {
            ("DEV", k.accent)
        } else {
            ("BETA", k.success)
        };
        // The status line rises into place whenever it changes.
        let rise = ease_out(since(self.update_anim_at, 0.3));
        let status = container(label(update_text, 11, alpha(update_color, rise))).padding(pad(
            (1. - rise) * 4.,
            0.,
            0.,
            0.,
        ));
        let t = self.t();
        let working = self.update_checking || self.update_busy;
        let update_button: El = if working {
            // Busy: a spinner and what's happening; nothing to press.
            container(
                row![
                    spinner(k.secondary, 13., t),
                    label(
                        if self.update_checking {
                            "Checking…"
                        } else if stage == sauron::updates::RESTARTING {
                            "Restarting"
                        } else {
                            "Installing…"
                        },
                        13,
                        k.secondary,
                    ),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([6, 14])
            .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 8.))
            .into()
        } else if ready && released {
            // Ready: the Update button, with a soft pulse around it.
            // Reduce motion: a steady glow.
            let glow = if self.calm() {
                1.
            } else {
                0.5 - 0.5 * (t * std::f32::consts::TAU / 2.2).cos()
            };
            row![
                // The release notes, in the update pop-up.
                btn(k, Btn::Plain, None, "What's new", Some(Msg::ShowUpdates)),
                container(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Update",
                    Some(Msg::DownloadUpdate),
                ))
                .padding(3)
                .style(boxed(
                    Color::TRANSPARENT,
                    alpha(k.accent, 0.28 * glow),
                    3.,
                    11.,
                )),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
        } else {
            btn(
                k,
                Btn::Push,
                Some(Icon::Refresh),
                "Updates…",
                released.then_some(Msg::CheckUpdates),
            )
            .into()
        };
        let mut version_col = column![row![
            column![
                row![
                    label(
                        format!("Sauron {}", sauron::updates::installed()),
                        13,
                        k.text
                    ),
                    container(strong(tag, 10, tag_color))
                        .padding([1, 7])
                        .style(boxed(
                            alpha(tag_color, 0.12),
                            alpha(tag_color, 0.4),
                            1.,
                            999.
                        )),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                status,
            ]
            .spacing(2)
            .width(Length::Fill),
            update_button,
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([8, 12])];
        if self.update_busy {
            // The install's progress, along the row's bottom edge.
            version_col = version_col.push(container(self.install_bar(k)).padding([0, 12]));
        }
        let version_row: El = version_col.into();

        let fade = self.slid("channel").map_or(1., |(_, p)| ease_out(p));
        let channel_switch: El = if released {
            segmented(
                k,
                vec![
                    ("Beta", Msg::Toggle(Switch::DevBuilds, false), !dev_channel),
                    ("Dev", Msg::AskDevBuilds, dev_channel),
                ],
                self.slid("channel"),
                None,
            )
        } else {
            Space::new().width(0).into()
        };
        let channel_text = if !released {
            "Released builds only."
        } else if dev_channel {
            "Dev: the newest features from the dev branch, for testers. Less tested."
        } else {
            "Beta: tested releases. Choose Dev to get new features first."
        };
        // Laid out like every other setting (title, then its line right
        // under it), the line fading in fresh when the channel changes.
        let channel_row: El = row![
            column![
                label("Update channel", 13, k.text),
                container(label(channel_text, 11, alpha(k.secondary, fade))).padding(pad(
                    (1. - fade) * 3.,
                    0.,
                    0.,
                    0.
                )),
            ]
            .spacing(2)
            .width(Length::Fill),
            channel_switch,
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([8, 12])
        .into();
        let channel_row = if released && self.confirm_dev_builds {
            let warning = column![
                row![
                    icon(Icon::AlertTriangle, 16).color(k.warning),
                    strong("Switch to Dev builds?", 13, k.text),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                label(
                    "Dev builds get less testing. Features may break or Sauron may crash.",
                    12,
                    k.secondary
                ),
                label(
                    if self.c.auto_update {
                        "New ones install by themselves while Sauron's window is closed. You can turn that off."
                    } else {
                        "New ones are offered as they come out."
                    },
                    12,
                    k.secondary
                ),
                label(
                    "If you switch back, Beta updates resume once Beta has a higher build number.",
                    12,
                    k.secondary
                ),
                row![
                    btn(
                        k,
                        Btn::Push,
                        None,
                        "Stay on Beta",
                        Some(Msg::Toggle(Switch::DevBuilds, false))
                    ),
                    btn(
                        k,
                        Btn::Primary,
                        None,
                        "Switch to Dev",
                        Some(Msg::Toggle(Switch::DevBuilds, true))
                    ),
                ]
                .spacing(8)
                .width(Length::Fill)
                .wrap()
                .align_x(alignment::Horizontal::Right),
            ]
            .spacing(6)
            .padding(12);
            column![
                channel_row,
                container(container(warning).width(Length::Fill).style(boxed(
                    alpha(k.warning, 0.06),
                    alpha(k.warning, 0.2),
                    1.,
                    8.,
                )))
                .padding(pad(0., 12., 12., 12.)),
            ]
            .into()
        } else {
            channel_row
        };
        let mut general: Vec<El> = vec![
                setting_wide(k, "Appearance", None, appearance, stack_theme),
                setting_wide(
                    k,
                    "Accent colour",
                    None,
                    self.accent_swatches(k),
                    self.stack(6. * 18. + 5. * 8.),
                ),
                self.toggle_row_marked(
                    k,
                    "Reduce motion",
                    self.new_mark(k, crate::app::types::section::GENERAL),
                    "Pages, popups and the island change in place, without sliding or fading.".into(),
                    self.calm(),
                    Switch::ReduceMotion,
                ),
                version_row,
                channel_row,
                setting(
                    k,
                    "Start at login",
                    Some(if released {
                        "Opens in the background when you log in to a post.".into()
                    } else {
                        "Released builds only.".into()
                    }),
                    if released {
                        switch(
                            k,
                            self.c.start_at_login,
                            18,
                            self.flip(&format!("{:?}", Switch::StartAtLogin)),
                            |v| Msg::Toggle(Switch::StartAtLogin, v),
                        )
                    } else {
                        Space::new().width(0).into()
                    },
                ),
                setting(
                    k,
                    "GNOME dock & startup",
                    Some(if released {
                        "Pin Sauron to GNOME's favourites bar, refresh its app-list entry, and turn on Start at login.".into()
                    } else {
                        "Released builds only.".into()
                    }),
                    if released {
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Desktop),
                            "Pin & enable",
                            Some(Msg::PinFavoriteAndStartup),
                        )
                        .into()
                    } else {
                        Space::new().width(0).into()
                    },
                ),
                setting(
                    k,
                    "Turn off Sauron",
                    Some("Closing the window keeps Sauron running. Turning it off stops monitoring, Log time and Share until you open it again.".into()),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Power),
                        "Turn off",
                        (!self.busy).then_some(Msg::Quit),
                    )
                    .into(),
                ),
                setting(
                    k,
                    "Audit log",
                    Some("Full log of all monitored connections (including ignored ones), SSH commands, and alerts.".into()),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::List),
                        "Open…",
                        Some(Msg::OpenAuditLog),
                    )
                    .into(),
                ),
                setting(
                    k,
                    "Bug report",
                    Some("Version, login entries, CPU and memory per thread, system, settings, and app diagnostics (without monitoring audits), kept in Sauron's folder.".into()),
                    btn(k, Btn::Push, Some(Icon::List), "Open…", Some(Msg::BugReport)).into(),
                ),
            ];
        if released && dev_channel {
            // Right under the channel it belongs to.
            let at = GENERAL_CHANNEL_ROW + 1;
            general.insert(
                at,
                self.toggle_row(
                    k,
                    "Update automatically",
                    "Installs new Dev builds while Sauron's window is closed.".into(),
                    self.c.auto_update,
                    Switch::AutoUpdate,
                ),
            );
        }
        let detectors = vec![
            self.toggle_row(
                k,
                "Remote desktop (VNC)",
                "Ports 5900–5999 and reverse 5500.".into(),
                self.c.watch_vnc,
                Switch::Vnc,
            ),
            self.toggle_row(
                k,
                "SSH",
                "Port 22, for remote shells.".into(),
                self.c.watch_ssh,
                Switch::Ssh,
            ),
            self.toggle_row(
                k,
                "Remote tools",
                "AnyDesk, RustDesk, TeamViewer, NoMachine and 42's own services.".into(),
                self.c.watch_tools,
                Switch::Tools,
            ),
            self.toggle_row(
                k,
                "Sessions",
                "Remote logins and other accounts on this post.".into(),
                self.c.watch_sessions,
                Switch::Sessions,
            ),
            self.toggle_row(
                k,
                "Programs",
                "Screen-sharing and other suspicious programs.".into(),
                self.c.watch_processes,
                Switch::Processes,
            ),
        ];
        // The section is an index into SECTIONS.
        let (name, groups): (&str, Vec<(&str, Vec<El>)>) = match self.settings_section {
            4 => (SECTIONS[4].1, self.log_time_settings(k)),
            5 => (SECTIONS[5].1, self.island_settings(k)),
            6 => (SECTIONS[6].1, self.focus_settings(k)),
            7 => (SECTIONS[7].1, self.keyboard_settings(k)),
            2 => {
                let mut rows = encryption.into_iter();
                let mut take = |n: usize| (&mut rows).take(n).collect::<Vec<El>>();
                // gocryptfs, face, phone, password, remove items, remove all, erase.
                let engine = take(1);
                let mut face = take(1);
                let phone = take(1);
                let password = take(1);
                let danger = take(3);
                let mut unlock = phone;
                unlock.append(&mut face);
                unlock.extend(password);
                let sections = vec![
                    ("Engine", engine),
                    ("Unlock with", unlock),
                    ("Danger zone", danger),
                ];
                (SECTIONS[2].1, sections)
            }
            3 => {
                let save_dir = self.share_effective_save_dir();
                let save_sub = if self.share_uses_vault() {
                    format!("{} (Vault encrypted)", save_dir.display())
                } else {
                    save_dir.display().to_string()
                };
                let transfers = vec![
                    setting(
                        k,
                        "Save received files to",
                        Some(save_sub),
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Folder),
                            "Choose…",
                            (!self.share.choosing).then_some(Msg::ShareChooseSaveDir),
                        )
                        .into(),
                    ),
                    self.toggle_row(k, "Auto-accept from paired posts", "Once you accept a file under your current code, accept further files and snippets from that post automatically."
                                .into(), self.c.share_auto_accept, Switch::ShareAutoAccept),
                ];
                let privacy = vec![self.toggle_row(
                    k,
                    "Hide my username on cluster",
                    "Broadcast only this post's hostname (for example c2r9p4) to nearby posts."
                        .into(),
                    self.c.share_hide_user,
                    Switch::ShareHideUser,
                )];
                let mut sections = vec![("Transfers", transfers), ("Privacy", privacy)];
                // Keep an existing preference visible if the helper becomes unavailable.
                if self.c.share_encrypt_vault || self.share_vault_enabled() {
                    sections.push(("Vault encryption", vec![self.share_vault_setting_row(k)]));
                }
                (SECTIONS[3].1, sections)
            }
            0 => {
                let mut rows = general.into_iter();
                let look = (&mut rows).take(3).collect();
                let updates: Vec<El> = (&mut rows).take(2).collect();
                let running = (&mut rows).take(3).collect();
                let help = rows.collect();
                let stack_thanks = self.stack(110.);
                let maintainer = |handle: Option<image::Handle>,
                                  name: &'static str,
                                  role: &'static str,
                                  subtitle: &'static str,
                                  url: &'static str,
                                  always_blue: bool|
                 -> El<'_> {
                    let avatar: El = match handle {
                        Some(handle) => container(
                            image(handle)
                                .width(36)
                                .height(36)
                                .content_fit(iced::ContentFit::Cover),
                        )
                        .padding(1)
                        .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 999.))
                        .into(),
                        None => container(icon(Icon::Users, 16).color(k.secondary))
                            .width(38)
                            .height(38)
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .style(boxed(k.track, k.control_edge, 1., 999.))
                            .into(),
                    };
                    let (badge_fg, badge_bg, badge_edge) = if always_blue {
                        if k.dark {
                            (
                                rgb(0x74b0ff),
                                alpha(rgb(0x4a8cf0), 0.18),
                                alpha(rgb(0x4a8cf0), 0.38),
                            )
                        } else {
                            (
                                rgb(0x1f5fc4),
                                alpha(rgb(0x2f6fd6), 0.12),
                                alpha(rgb(0x2f6fd6), 0.30),
                            )
                        }
                    } else if k.dark {
                        (k.accent, alpha(k.accent, 0.18), alpha(k.accent, 0.38))
                    } else {
                        (k.accent, alpha(k.accent, 0.12), alpha(k.accent, 0.30))
                    };
                    let role_badge = container(strong(role, 11, badge_fg))
                        .padding([2, 8])
                        .style(boxed(badge_bg, badge_edge, 1., 999.));
                    let identity = column![
                        row![strong(name, 13, k.text), role_badge]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        label(subtitle, 11, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill);
                    let profile_btn = btn(
                        k,
                        Btn::Push,
                        Some(Icon::ExternalLink),
                        "GitHub",
                        Some(Msg::OpenUrl(url)),
                    );
                    if stack_thanks {
                        column![
                            row![avatar, identity]
                                .spacing(12)
                                .align_y(Alignment::Center)
                                .width(Length::Fill),
                            container(profile_btn).padding(pad(8., 0., 0., 0.)),
                        ]
                        .padding([10, 12])
                        .width(Length::Fill)
                        .into()
                    } else {
                        row![avatar, identity, profile_btn]
                            .spacing(12)
                            .align_y(Alignment::Center)
                            .padding([10, 12])
                            .into()
                    }
                };
                let thanks = vec![
                    maintainer(
                        mouad_avatar(),
                        "Mouad",
                        "The Big Brother",
                        "@mouad-suuu · github.com/mouad-suuu",
                        "https://github.com/mouad-suuu",
                        false,
                    ),
                    maintainer(
                        solarian_avatar(),
                        "Solarian",
                        "Minister of Foreign Affairs",
                        "@SolarianDuck · github.com/SolarianStar",
                        "https://github.com/SolarianStar",
                        true,
                    ),
                ];
                (
                    SECTIONS[0].1,
                    vec![
                        ("Look", look),
                        ("Updates", updates),
                        ("Running", running),
                        ("Help", help),
                        ("By Praxis Club", thanks),
                    ],
                )
            }
            _ => {
                let mut rows = protection.into_iter();
                let level = (&mut rows).take(1).collect();
                let watching = rows.collect();
                (
                    SECTIONS[1].1,
                    vec![
                        ("Security level", level),
                        ("Detectors", detectors),
                        ("Ignored connections", ignore_rows),
                        ("Custom TCP ports", port_rows),
                        ("Alerts", watching),
                    ],
                )
            }
        };
        let mut page = Column::new().push(section_title(k, name));
        for (cap, rows) in groups {
            page = page
                .push(container(caption(k, cap)).padding(pad(16., 0., 6., 0.)))
                .push(group(k, rows));
        }
        page.into()
    }

    /// Settings › Focus and Notes: the timer's lengths and where notes live.
    fn focus_settings(&self, k: Colors) -> Vec<(&'static str, Vec<El<'_>>)> {
        use crate::app::update::focus::FocusMsg;
        let sprint = self.c.focus_sprint_min;
        let presets = crate::app::focus::SPRINT_PRESETS;
        let lengths = segmented(
            k,
            vec![
                (
                    "25",
                    Msg::Flow(FocusMsg::Sprint(presets[0])),
                    sprint == presets[0],
                ),
                (
                    "45",
                    Msg::Flow(FocusMsg::Sprint(presets[1])),
                    sprint == presets[1],
                ),
                (
                    "60",
                    Msg::Flow(FocusMsg::Sprint(presets[2])),
                    sprint == presets[2],
                ),
                (
                    "90",
                    Msg::Flow(FocusMsg::Sprint(presets[3])),
                    sprint == presets[3],
                ),
            ],
            None,
            Some(200.),
        );
        let fo = &self.focus;
        let folder = fo.dir.display().to_string();
        let trash = match fo.trash.len() {
            0 => "Empty".to_string(),
            1 => "1 note".to_string(),
            n => format!("{n} notes"),
        };
        vec![
            (
                "Timer",
                vec![
                    setting(
                        k,
                        "Sprint length",
                        Some(format!(
                            "Minutes in one sprint{}.",
                            if presets.contains(&sprint) {
                                String::new()
                            } else {
                                format!(" (now {sprint}, set on the Focus page)")
                            }
                        )),
                        lengths,
                    ),
                    setting(
                        k,
                        "Pomodoro",
                        Some("Work and break, changed on the Focus page's Timer tab.".into()),
                        label(
                            format!(
                                "{} / {} min",
                                self.c.focus_pomo_work_min, self.c.focus_pomo_break_min
                            ),
                            12,
                            k.secondary,
                        )
                        .into(),
                    ),
                ],
            ),
            (
                "Notes",
                vec![
                    setting(
                        k,
                        "Notes folder",
                        Some(folder),
                        label("Markdown, opens in Obsidian", 12, k.secondary).into(),
                    ),
                    setting(
                        k,
                        "Trash",
                        Some(
                            "Deleted notes wait in the folder's .trash until you empty it.".into(),
                        ),
                        label(trash, 12, k.secondary).into(),
                    ),
                ],
            ),
        ]
    }

    /// Settings › Keyboard: every shortcut, in one list.
    fn keyboard_settings(&self, k: Colors) -> Vec<(&'static str, Vec<El<'_>>)> {
        let key = |keys: &'static str| -> El<'_> { super::widgets::keycap(k, keys) };
        let row_of = |what: &str, keys: &'static str| setting(k, what, None, key(keys));
        vec![
            (
                "Everywhere",
                vec![
                    row_of("Search pages, commands and notes", "Ctrl P"),
                    row_of("Go to page 1 to 9", "Ctrl 1–9"),
                    row_of("Back and forward", "Alt ← →"),
                    row_of("These shortcuts", "Ctrl /"),
                    row_of("Close a sheet or menu", "Esc"),
                ],
            ),
            (
                "Notes",
                vec![
                    row_of("New note", "Ctrl N"),
                    row_of("New folder", "Ctrl Shift N"),
                    row_of("Edit and Read", "Ctrl E"),
                    row_of("Rename the open note", "F2"),
                ],
            ),
        ]
    }

    /// Settings row for encrypting received Cluster Share files using Vault
    /// (`gocryptfs`).
    fn share_vault_setting_row(&self, k: Colors) -> El<'_> {
        let dir = self.share_vault_dir();
        let on = self.c.share_encrypt_vault;
        let locked = on && self.share_vault_locked();
        let sub = if on && !self.share_vault_enabled() {
            "Vault unavailable. Incoming files are blocked until Vault is available or you turn this off.".into()
        } else if !on {
            format!(
                "Save received Share files inside a gocryptfs Vault folder ({}) so they stay encrypted at rest when locked.",
                dir.display()
            )
        } else if locked {
            format!(
                "On ({}) · Vault is currently locked. Unlock Vault to save encrypted files.",
                dir.display()
            )
        } else {
            format!(
                "On ({}) · unlocked and encrypting received Share files with gocryptfs.",
                dir.display()
            )
        };
        let sw = switch(
            k,
            on,
            18,
            self.flip("share_vault_encrypt"),
            Msg::ShareToggleVaultEncrypt,
        );
        let control: El = if locked {
            row![
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Unlock",
                    (!self.busy).then_some(Msg::ShareUnlockVault),
                ),
                sw,
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            sw
        };
        setting(k, "Encrypt saved Share files (Vault)", Some(sub), control)
    }

    /// Settings: the section list on the left, the chosen section on the right.
    pub(super) fn settings_split(&self, k: Colors) -> El<'_> {
        let mut nav = Column::new().spacing(2);
        for (i, (glyph, name, _)) in SECTIONS.into_iter().enumerate() {
            let on = self.settings_section == i;
            let fg = if on && k.dark { Color::WHITE } else { k.text };
            let glyph_fg = match (on, k.dark) {
                (true, true) => Color::WHITE,
                (true, false) => k.accent,
                _ => k.secondary,
            };
            nav = nav.push(
                button(
                    row![
                        icon(glyph, 16).color(glyph_fg),
                        text(name)
                            .size(13)
                            .color(fg)
                            .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                            .width(Length::Fill),
                    ]
                    .push(self.new_marks_in(i).then(|| dot(k.accent, NEW_DOT)))
                    .spacing(11)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([10, 12])
                .on_press(Msg::SettingsSection(i))
                .style(button_paint(k, Btn::Nav(on))),
            );
        }
        // The chosen section slides in, like a page does.
        let slide = (1. - ease_out(since(self.section_changed, 0.22))) * 8.;
        // The island's preview sits on top of its rows, in view while they
        // scroll.
        let preview = (self.settings_section == crate::app::types::section::ISLAND)
            .then(|| self.island_preview(k));
        let panel = container(self.sheet_panel(k, preview, self.settings(k)))
            .padding(pad(slide, 0., 0., 0.));
        if self.settings_tabs() {
            // Narrow: the sections become tabs across the top.
            let mut tabs = Row::new().spacing(2);
            for (i, (_, _, name)) in SECTIONS.into_iter().enumerate() {
                let on = self.settings_section == i;
                let name = text(name)
                    .size(12)
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center);
                // Its new marks' dot sits in the tab's corner, as a long
                // name fills the tab.
                let tab = iced::widget::Stack::new()
                    .push(container(name).padding([7, 4]))
                    .push(self.new_marks_in(i).then(|| {
                        container(dot(k.accent, NEW_DOT - 2.))
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Right)
                            .padding([4, 4])
                    }));
                tabs = tabs.push(
                    button(tab)
                        .width(Length::Fill)
                        .padding(0)
                        .on_press(Msg::SettingsSection(i))
                        .style(button_paint(k, Btn::Nav(on))),
                );
            }
            return column![
                glass::title(k, "Settings"),
                container(
                    container(tabs)
                        .padding(3)
                        .style(fill(alpha(k.track, 0.7), 10.))
                )
                .padding(pad(14., 0., 12., 0.)),
                panel,
            ]
            .height(Length::Fill)
            .into();
        }
        let left = column![
            page_intro(
                k,
                "Settings",
                "How Sauron watches your post and protects your files.",
            ),
            container(nav).padding(pad(14., 0., 0., 0.)),
            Space::new().height(Length::Fill),
            container(label(
                format!("Sauron {}", sauron::updates::installed()),
                11,
                k.secondary
            ))
            .padding(pad(0., 0., 8., 12.)),
        ]
        .width(SETTINGS_NAV)
        .height(Length::Fill);
        row![left, panel].spacing(18).height(Length::Fill).into()
    }
}
