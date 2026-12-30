//! The first-time Log time setup popup, in three steps.

use super::super::{widgets::*, El};
use crate::{
    app::{story, App, LogTimeStep, Msg},
    icons::{icon, Icon},
    theme::{fill, pad, Btn, Colors},
};
use iced::{
    alignment,
    widget::{column, container, row, Row, Space},
    Alignment, Length,
};

impl App {
    /// Guided 3-step first-time Log time setup popup: animated story stage,
    /// how tracking works, honest limitations, and week-start picker.
    pub(in crate::app::view) fn logtime_setup(&self, k: Colors, step: LogTimeStep) -> El<'_> {
        let idx = match step {
            LogTimeStep::HowItWorks => 0,
            LogTimeStep::Limitations => 1,
            LogTimeStep::WeekStart => 2,
        };
        let badge = container(icon(Icon::Clock, 14).color(k.accent))
            .width(26)
            .height(26)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(k.tint(k.accent), 8.));
        let head = row![
            badge,
            strong("Log time", 15, k.text),
            fill_w(),
            label(format!("Step {} of 3", idx + 1), 12, k.tertiary),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let mut segs = Row::new().spacing(6);
        for i in 0..3 {
            let col = if i < idx {
                k.success
            } else if i == idx {
                k.accent
            } else {
                k.separator
            };
            segs = segs.push(
                container(Space::new().width(Length::Fill).height(4))
                    .width(Length::FillPortion(1))
                    .style(fill(col, 2.)),
            );
        }
        let header = column![head, segs].spacing(10);

        let scene = match step {
            LogTimeStep::HowItWorks => story::Scene::LogTimeTrack,
            LogTimeStep::Limitations => story::Scene::LogTimeLimits,
            LogTimeStep::WeekStart => story::Scene::LogTimeWeek {
                week_start: self.c.week_start,
                today_weekday: self.logtime.snap.today_weekday,
                // Reduce motion shows the chart settled.
                since_change_ms: if self.calm() {
                    10_000
                } else {
                    self.logtime
                        .week_changed_at
                        .elapsed()
                        .as_millis()
                        .min(10_000) as u32
                },
            },
        };
        let stage = self.phone_stage(k, scene);
        let slide = (1. - ease_out(since(self.logtime.step_changed_at, 0.22))) * 10.;

        let step_body: El<'_> = match step {
            LogTimeStep::HowItWorks => column![
                stage,
                self.phone_fact(
                    k,
                    Icon::Clock,
                    k.accent,
                    "Counts only active time",
                    "Reads your post's lock supervisor so every screen-locked interval is subtracted automatically.",
                ),
                self.phone_fact(
                    k,
                    Icon::Desktop,
                    k.success,
                    "Splits midnights & merges posts",
                    "Overnight sessions split cleanly at 00:00, and switching cluster posts never double-counts.",
                ),
                self.phone_fact(
                    k,
                    Icon::ShieldLock,
                    k.accent,
                    "Stored privately in your $HOME",
                    "History stays in your own account directory and follows you across every workstation.",
                ),
            ]
            .spacing(12)
            .into(),
            LogTimeStep::Limitations => column![
                stage,
                self.phone_fact(
                    k,
                    Icon::AlertCircle,
                    k.warning,
                    "Import from Attendo",
                    "Connect Attendo to import daily hours. Every day's hours count toward your goal; a period ends after 7 counted days.",
                ),
                self.phone_fact(
                    k,
                    Icon::Pause,
                    k.warning,
                    "Local timelines",
                    "Sauron records session and lock times while running. Attendo provides daily totals only.",
                ),
                self.phone_fact(
                    k,
                    Icon::Users,
                    k.accent,
                    "Early preview — help us calibrate",
                    "Log time is brand new; if you notice a mismatch with Intra, report it on the PRAXIS club Discord.",
                ),
            ]
            .spacing(12)
            .into(),
            LogTimeStep::WeekStart => column![
                stage,
                column![
                    strong("When does your logtime week start?", 14, k.text)
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                    label(
                        "Pick the first day of your 7-day cycle — watch the chart above update live.",
                        12,
                        k.secondary,
                    )
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                ]
                .spacing(4),
                container(super::week_start_pills(k, self.c.week_start))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                label(
                    "You can also change this anytime right on the Log time page.",
                    11,
                    k.tertiary,
                )
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
            ]
            .spacing(12)
            .into(),
        };

        column![header, container(step_body).padding(pad(slide, 0., 0., 0.)),]
            .spacing(14)
            .into()
    }

    /// The setup's buttons, kept in view under it.
    pub(in crate::app::view) fn logtime_setup_foot(&self, k: Colors, step: LogTimeStep) -> El<'_> {
        let left_btn = if step == LogTimeStep::HowItWorks {
            btn(k, Btn::Push, None, "Skip", Some(Msg::LogTimeSetupDone))
        } else {
            btn(k, Btn::Push, None, "Back", Some(Msg::LogTimeStepBack))
        };
        let right_btn = if step == LogTimeStep::WeekStart {
            btn(
                k,
                Btn::Primary,
                Some(Icon::Check),
                "Start tracking",
                Some(Msg::LogTimeSetupDone),
            )
        } else {
            btn(k, Btn::Primary, None, "Next", Some(Msg::LogTimeStepNext))
        };
        row![fill_w(), left_btn, right_btn]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
    }
}
