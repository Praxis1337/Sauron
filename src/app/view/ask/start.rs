//! Log time's first visit: what it counts, Attendo, and the day the week
//! starts on when Attendo doesn't say.

use super::super::logtime::week_days;
use super::{App, AskMsg, Light, Msg, Part, Question, Ring, Sign};
use crate::app::{attendo::Status, LogTimeStep};

const DOTS: u8 = 3;

impl App {
    pub(super) fn ask_start(&self, step: LogTimeStep) -> Question {
        match step {
            LogTimeStep::Start => self.ask_about_hours(),
            LogTimeStep::Attendo => self.ask_connect(),
            LogTimeStep::Week => {
                let mut q = Question::setup(
                    "start:week",
                    (2, DOTS),
                    Sign::Calendar,
                    "When does your week start?",
                    "Used until you connect Attendo, which sets its own.",
                );
                q.ring = Ring::Week;
                q.part(Part::Pick("", week_days(self.c.week_start)))
                    .no("Back", Msg::LogTimeStepBack)
                    .yes("Continue", Msg::LogTimeStepNext)
            }
            LogTimeStep::Done => {
                let page = |title, detail| {
                    Question::setup("start:done", (DOTS, DOTS), Sign::Clock, title, detail)
                        .blooms()
                        .yes("Done", Msg::LogTimeSetupDone)
                };
                let account = &self.attendo.view;
                if !account.linked {
                    return page(
                        "Log time is on",
                        "It’s counting now. You can connect Attendo later, on the Log time page.",
                    );
                }
                let mut q = page(
                    "Attendo is connected",
                    "Your days and your goal come from Attendo. Sauron adds when you worked and when you were locked.",
                );
                if let Some(counted) = self.days_counted() {
                    q.ring = Ring::Days(counted.min(7) as u8);
                }
                q
            }
        }
    }

    /// What it counts; opened again later, that's all there is to it.
    fn ask_about_hours(&self) -> Question {
        let q = Question::about(
            "start:about",
            DOTS,
            "Your hours, counted for you",
            vec![
                (
                    Sign::Clock,
                    "Locked time never counts",
                    "Only the time your session is in use adds up.".into(),
                ),
                (
                    Sign::House,
                    "Your history stays yours",
                    "It’s kept in your home folder, so it follows you to every post.".into(),
                ),
                (
                    Sign::Talk,
                    "Something looks wrong?",
                    "Tell us on the PRAXIS club Discord.".into(),
                ),
            ],
        )
        .more(&[
            "A session that runs past midnight is split between the two days. Moving to another post never counts twice.",
            "Sauron notes when you worked and when your screen was locked, while it’s running. Attendo only gives a total for each day.",
        ]);
        if self.c.logtime_setup_seen {
            let mut q = q.yes("Done", Msg::LogTimeSetupDone);
            q.dots = None;
            return q;
        }
        q.no("Skip", Msg::LogTimeSetupDone)
            .yes("Continue", Msg::LogTimeStepNext)
    }

    fn ask_connect(&self) -> Question {
        let account = &self.attendo.view;
        let page = |title, detail: String| {
            Question::setup("start:attendo", (1, DOTS), Sign::Seal, title, detail)
                .no("Not now", Msg::LogTimeStepNext)
        };
        if account.busy() {
            let mut q = page(
                "Sign in to Attendo",
                "Its window is open. Sauron carries on by itself.".into(),
            )
            .soft(3);
            q.working = true;
            return q;
        }
        if !self.ask.tried {
            return page(
                "Connect Attendo",
                "It knows your counted days and your goal. Sauron follows them for you.".into(),
            )
            .soft(4)
            .yes("Connect", Msg::Ask(AskMsg::Connect));
        }
        let closed = matches!(account.status, Status::Off | Status::Login);
        let title = if closed || account.status == Status::Timeout {
            "Sign-in wasn’t finished"
        } else {
            "Couldn’t connect Attendo"
        };
        let mut q = page(
            title,
            if closed {
                "Its window was closed. Try again, or connect later from the Log time page.".into()
            } else {
                account.message().replace('\'', "’")
            },
        )
        .lit(Light::Amber)
        .yes("Try again", Msg::Ask(AskMsg::Connect));
        if !closed {
            q.sign = Sign::Stop;
        }
        q
    }
}
