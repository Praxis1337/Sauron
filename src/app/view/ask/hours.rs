//! Log time's popups: one day, the days Attendo counted, and your week.

use super::super::logtime::week_days;
use super::{App, AskMsg, Msg, Step};
use super::{Choice, DayRow, End, Light, Line, Part, Question, Sign};
use crate::app::{
    attendo::{Command, Day, Report, Status, TodayRow, NO_MEAL},
    desktop_clock::Change,
};
use chrono::{Duration, NaiveDate};
use sauron::logtime::format_hm;

/// "today", "on Monday", "on December 21".
fn on_day(date: NaiveDate, ago: u8) -> String {
    match ago {
        0 => "today".into(),
        1..=6 => date.format("on %A").to_string(),
        _ => date.format("on %B %-d").to_string(),
    }
}

/// "Sunday, December 27".
fn whole_day(date: NaiveDate) -> String {
    date.format("%A, %B %-d").to_string()
}

impl App {
    /// "Count it in Attendo", when that can be done now.
    fn count_it(&self) -> Option<Choice> {
        let view = &self.attendo.view;
        (view.command() == Command::Refresh).then(|| Choice {
            name: "Count it in Attendo".into(),
            msg: (!view.busy()).then_some(Msg::Attendo(Command::Profile)),
        })
    }

    /// One day: its hours, what Attendo says, and its timeline.
    pub(super) fn ask_day(&self) -> Question {
        let ago = self.logtime.selected_days_ago.unwrap_or(0);
        let i = usize::from(ago);
        let date = self.logtime.calendar_date() - Duration::days(i64::from(ago));
        let day = &self.logtime.snap.timelines[i];
        let hours = self.log_time_hours();
        let report = self.attendo.view.report.as_deref();
        let record = report.and_then(|r| r.day(date)).filter(|d| d.attended());
        let meals = if ago == 0 {
            report.and_then(|r| meals_so_far(r, date))
        } else {
            report
                .and_then(|r| reported(r, date))
                .and_then(|day| day.meals)
        };
        let saved = self.attendo.days.get(&date).copied();
        let counted = record.map_or(saved.and_then(|d| d.counted), |d| d.counted);
        let reported = record.map_or(saved.and_then(|d| d.seconds), |d| d.seconds);
        let attendo = hours.imported[i] || hours.uncounted[i];
        let timeline = self.day_timeline(ago, date);

        if timeline.is_none() && !attendo {
            let (title, detail) = if ago == 0 {
                (
                    "Nothing yet today".into(),
                    "Sauron counts while your session is in use.",
                )
            } else {
                (whole_day(date), "No hours were recorded on this day.")
            };
            let mut q = Question::new("day:none", Sign::Clock, title, detail)
                .lit(Light::Quiet)
                .yes("Done", Msg::Close);
            // Attendo may know of a meal all the same.
            q.more_name = "Details";
            q.facts.extend(meals.map(|meals| ("Meals".into(), meals)));
            return q;
        }
        let (light, detail) = if ago == 0 {
            let clock = |at: i64| super::super::logtime::clock(at);
            let says = match day.first_start {
                Some(at) if self.logtime.snap.currently_locked => {
                    format!(
                        "You started at {}. It’s locked now, so it isn’t counting.",
                        clock(at)
                    )
                }
                Some(at) => format!("You started at {} and are still counting.", clock(at)),
                None => "These hours come from Attendo.".into(),
            };
            (Light::Warm, says)
        } else if hours.uncounted[i] || counted == Some(false) {
            (
                Light::Amber,
                "Attendo didn’t count this day. It still counts toward your goal.".into(),
            )
        } else if counted == Some(true) {
            (Light::Green, "Attendo counted this day.".into())
        } else if attendo {
            let says = "Attendo hasn’t said yet whether it counts this day.";
            (Light::Warm, says.into())
        } else {
            (Light::Warm, "Tracked by Sauron.".into())
        };
        let title = format!("{} {}", format_hm(hours.days[i], true), on_day(date, ago));
        let mut q = Question::new("day", Sign::Clock, title, detail)
            .lit(light)
            .yes("Done", Msg::Close);
        q.counts = ago == 0;
        q.more_name = "Details";
        if attendo {
            if let Some(secs) = reported {
                q.facts.push(("Attendo".into(), format_hm(secs, true)));
            }
            q.facts
                .push(("Tracked here".into(), format_hm(day.active_secs, true)));
        }
        if let Some(record) = record {
            if let Some(sponsored) = record.sponsored {
                let says = if sponsored { "Yes" } else { "No" };
                q.facts.push(("Sponsored".into(), says.into()));
            }
            if record.can_review() {
                q.no = self.count_it();
            }
        }
        if let Some(meals) = meals {
            q.facts.push(("Meals".into(), meals));
        }
        if !day.hosts.is_empty() {
            let name = if day.hosts.len() == 1 {
                "Computer"
            } else {
                "Computers"
            };
            q.facts.push((name.into(), day.hosts.join(", ")));
        }
        match timeline {
            Some(timeline) => q.part(Part::Timeline(Box::new(timeline))),
            None => q.part(Part::Note(
                None,
                "Attendo gives a day’s total only, so there’s no timeline.".into(),
            )),
        }
    }

    /// Attendo's last two weeks: the days, then one of them.
    pub(super) fn ask_attendo_days(&self, previous: bool, index: Option<u8>) -> Question {
        let account = &self.attendo.view;
        let message = account.message().replace('\'', "’");
        let trouble = account.trouble();
        let saved = account.report.is_some();
        if account.busy() && !saved {
            let mut q = Question::new("attendo:busy", Sign::Seal, account.button(), message)
                .no("Close", Msg::Close);
            q.working = true;
            return q;
        }
        if !saved || (trouble && self.ask.step != Step::SavedDays) {
            let mut q = if !account.linked {
                Question::new(
                    "attendo:connect",
                    Sign::Seal,
                    "Connect Attendo",
                    "Sign in with your 42 account, and Sauron shows the hours Attendo counted.",
                )
                .more(&["You sign in on Attendo’s own page, in a window of its own."])
                .no("Not now", Msg::Close)
                .yes("Sign in", Msg::Attendo(account.command()))
            } else if account.needs_sign_in() {
                Question::new(
                    "attendo:again",
                    Sign::Seal,
                    "Sign in to Attendo again",
                    if saved {
                        "It signed you out. Your saved hours still show until you’re back."
                    } else {
                        "It signed you out, so no hours come in until you’re back."
                    },
                )
                .lit(Light::Amber)
                .no("Not now", Msg::Close)
                .yes("Sign in", Msg::Attendo(account.command()))
            } else if trouble {
                Question::new(
                    "attendo:trouble",
                    Sign::Stop,
                    "Couldn’t read Attendo",
                    if saved {
                        "Your saved hours still show. Try again in a moment."
                    } else {
                        "Try again in a moment."
                    },
                )
                .lit(Light::Amber)
                .no("Close", Msg::Close)
                .yes("Try again", Msg::Attendo(account.command()))
            } else {
                Question::new(
                    "attendo:first",
                    Sign::Seal,
                    "No hours from Attendo yet",
                    "Read them now, or wait: Sauron looks from time to time.",
                )
                .no("Close", Msg::Close)
                .yes("Read them", Msg::Attendo(account.command()))
            };
            // A first sign-in that didn't work: why, in view.
            if trouble && !account.linked && account.status != Status::Login {
                q = q.part(Part::Note(None, message.clone()));
            }
            // What went wrong, unless the question already says it.
            if trouble && !account.needs_sign_in() && account.linked {
                q.facts = vec![("What happened".into(), message)];
                q.more_name = "Details";
            }
            if saved {
                // With the saved days a click away, the details go in view.
                for (_, says) in std::mem::take(&mut q.facts) {
                    q = q.part(Part::Note(None, says));
                }
                q.more.clear();
                q.link = Choice::new("Saved days", Msg::Ask(AskMsg::SavedDays));
            }
            return q;
        }
        let Some(report) = &account.report else {
            unreachable!("said above")
        };
        // By the actual date, never by a row's place. The 7 days before
        // never overlap the last 7: the portal keeps two weeks of days.
        let today = self.logtime.calendar_date();
        let last = today - Duration::days(if previous { 8 } else { 1 });
        let select = |previous, index| Msg::LogTimeHistory { previous, index };
        if let Some(i) = index {
            let date = last - Duration::days(i64::from(i.min(6)));
            let day = reported(report, date);
            let day = day.as_ref();
            let time = day.and_then(|d| d.seconds).map(|s| format_hm(s, true));
            let (light, says) = match (day.and_then(|d| d.counted), time) {
                (Some(true), Some(t)) => (Light::Green, format!("Attendo counted {t}.")),
                (Some(true), None) => (Light::Green, "Attendo counted this day.".into()),
                (Some(false), Some(t)) => (
                    Light::Amber,
                    format!("Attendo saw {t}, but didn’t count this day."),
                ),
                (Some(false), None) => (Light::Amber, "Attendo didn’t count this day.".into()),
                (None, Some(t)) => (Light::Warm, format!("Attendo saw {t}.")),
                (None, None) => (
                    Light::Quiet,
                    "Attendo has no hours for this day.".to_owned(),
                ),
            };
            let mut q = Question::new("attendo:day", Sign::Calendar, whole_day(date), says)
                .lit(light)
                .yes("Done", Msg::Ask(AskMsg::Done));
            if let Some(day) = day {
                let mut lines = vec![Line::new(
                    Sign::Cup,
                    "Meals",
                    day.meals.as_deref().unwrap_or("Not reported"),
                    End::Nothing,
                )];
                if day.sponsored.is_some() {
                    lines.push(Line::new(
                        Sign::Seal,
                        "Sponsorship",
                        day.sponsorship(),
                        End::Nothing,
                    ));
                }
                q = q.part(Part::Lines(lines));
                if day.can_review() {
                    q.no = self.count_it();
                }
            }
            q.link = Choice::new("‹ All days", select(previous, None));
            return q;
        }
        // The same hours as the bars, the days Attendo hasn't read yet with
        // them; the count is its own.
        let hours = self.log_time_hours();
        let total = match hours.so_far {
            Some(_) => hours.week.total_secs,
            None => report.total,
        };
        let counted = self.days_counted().unwrap_or(report.counted);
        let read = if report.as_of == today {
            format!("at {}", report.updated.format("%H:%M"))
        } else {
            format!(
                "on {} at {}",
                report.as_of.format("%B %-d"),
                report.updated.format("%H:%M")
            )
        };
        let rows = (0..7u8).map(|i| {
            let date = last - Duration::days(i64::from(i));
            let day = reported(report, date);
            let day = day.as_ref();
            DayRow {
                name: date.format("%a, %b %-d").to_string(),
                time: day
                    .and_then(|d| d.seconds)
                    .map_or_else(|| "—".into(), |s| format_hm(s, true)),
                status: match day {
                    None => "No report",
                    Some(d) if !d.attended() => "No hours",
                    Some(d) if d.counted == Some(false) && !d.can_review() => "Not counted",
                    Some(d) => d.status(),
                },
                light: match day.and_then(|d| d.counted) {
                    Some(true) => Light::Green,
                    Some(false) => Light::Amber,
                    None => Light::Quiet,
                },
                msg: select(previous, Some(i)),
            }
        });
        let mut q = Question::new(
            "attendo:days",
            Sign::Seal,
            format!("{counted} of 7 days counted"),
            format!(
                "{} this period. Read from Attendo {read}.",
                format_hm(total, true)
            ),
        )
        .lit(if trouble { Light::Amber } else { Light::Green })
        .part(Part::Segments(
            "log-history",
            vec![
                ("Last 7 days", select(false, None), !previous),
                ("7 days before", select(true, None), previous),
            ],
        ))
        .part(Part::Days(rows.collect()))
        .yes("Done", Msg::Ask(AskMsg::Done));
        if trouble || !report.stored {
            q = q.part(Part::Note(None, message));
        }
        let idle = !account.busy();
        q.no = Some(Choice {
            name: match account.command() {
                _ if !idle => account.button().into(),
                Command::Refresh => "Read again".into(),
                _ => "Sign in".into(),
            },
            msg: idle.then(|| Msg::Attendo(account.command())),
        });
        if account.command() == Command::Refresh {
            q.link = Some(Choice {
                name: "Open Attendo".into(),
                msg: idle.then_some(Msg::Attendo(Command::Profile)),
            });
        }
        q
    }

    /// How many of its 7 days Attendo counted so far, with those it hasn't
    /// read yet.
    pub(super) fn days_counted(&self) -> Option<usize> {
        let so_far = self.log_time_hours().so_far.map(|(_, counted)| counted);
        so_far.or(self.attendo.view.report.as_ref().map(|r| r.counted))
    }

    /// "Your week": the goal, and the day it starts on.
    pub(super) fn ask_week(&self) -> Question {
        let goal = |detail: &str, end| Line::new(Sign::Clock, "Weekly goal", detail, end);
        // Attendo's own period has its first day; a calendar week, yours.
        let own_days = self.log_time_hours().period_range.is_none();
        let target = self.attendo_goal_secs();
        let says = match (target.is_some(), own_days) {
            (true, false) => "Attendo sets your goal and the days it counts.",
            (true, true) => "Attendo sets your goal, and you choose the day it starts.",
            (false, false) => "How many hours you aim for. Attendo sets the days it counts.",
            (false, true) => "How many hours you aim for, and the day it starts.",
        };
        let step = |minutes| Msg::Clock(Change::Goal(minutes));
        let row = match target {
            Some(secs) => goal("From Attendo", End::Value(format_hm(secs, true))),
            None => goal(
                "What you aim for",
                End::Step(
                    step(-30),
                    format_hm(self.c.desktop_clock.weekly_goal_secs(), true),
                    step(30),
                ),
            ),
        };
        let mut q =
            Question::new("week", Sign::Calendar, "Your week", says).part(Part::Lines(vec![row]));
        if own_days {
            q = q.part(Part::Pick("It starts on", week_days(self.c.week_start)));
        }
        q.link = Choice::new("Island settings", Msg::IslandSettings);
        q.yes("Done", Msg::Close)
    }
}

/// What Attendo's report says of `date`. Its own day isn't among those before
/// it, but may have a row of its own.
fn reported(report: &Report, date: NaiveDate) -> Option<Day> {
    if let Some(day) = report.day(date) {
        return Some(day.clone());
    }
    if report.as_of != date {
        return None;
    }
    // The day went on after the report: a meal missing then isn't missed.
    let meals = report.today_meals.clone().filter(|m| m != NO_MEAL);
    let (seconds, counted) = match report.today_row {
        TodayRow::Row { seconds, counted } => (seconds, counted),
        _ if meals.is_some() => (None, None),
        _ => return None,
    };
    Some(Day {
        date,
        seconds,
        counted,
        sponsored: None,
        can_count: None,
        meals,
    })
}

/// Today's meals, when the report is today's.
fn meals_so_far(report: &Report, today: NaiveDate) -> Option<String> {
    let meals = report.today_meals.as_deref();
    let meals = meals.filter(|_| report.as_of == today)?;
    Some(if meals == NO_MEAL { "None yet" } else { meals }.into())
}
