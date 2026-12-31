//! Your session and its three areas, and an alert when it shows inside
//! Sauron.

use super::super::monitor::AREAS;
use super::{App, Modal, Msg};
use super::{Choice, End, Light, Line, Part, Question, Sign};
use sauron::devices::Device;

/// Each area's sign, and what to say when nothing is up: with alerts that
/// open by themselves, and without.
const CALM: [(Sign, &str, &str); 3] = [
    (
        Sign::Screen,
        "Sauron tells you if someone reaches your session from another computer.",
        "If someone reaches your session from another computer, it shows here.",
    ),
    (
        Sign::App,
        "Sauron tells you if a program does something you didn’t ask for.",
        "If a program does something you didn’t ask for, it shows here.",
    ),
    (
        Sign::Camera,
        "Sauron tells you if your camera, microphone or screen is used.",
        "If your camera, microphone or screen is used, it shows here.",
    ),
];

/// The most events an area lists: the log has the rest.
const LISTED: usize = 4;

/// "2 things to review".
fn to_review(n: u32) -> String {
    match n {
        1 => "1 thing to review".into(),
        n => format!("{n} things to review"),
    }
}

impl App {
    /// "Your session": how each area is, one click from its own popup.
    pub(super) fn ask_session(&self) -> Question {
        let n = self.to_review();
        let limited = self.limited_coverage();
        let (sign, light, title, detail) = if !self.c.monitoring {
            (
                Sign::Pause,
                Light::Quiet,
                "Checks are paused".to_owned(),
                "Resume them to hear about anything unusual.",
            )
        } else if n > 0 {
            let marked = "Open the one that’s marked.";
            (Sign::Stop, Light::Amber, to_review(n), marked)
        } else if !self.active() {
            (
                Sign::Pause,
                Light::Quiet,
                "Nothing is being checked".into(),
                "Every check is off. Open one to turn it on.",
            )
        } else if let Some((_, title, says)) = self.still_going_on() {
            (Sign::Stop, Light::Amber, title.into(), says)
        } else if limited {
            (
                Sign::Shield,
                Light::Amber,
                "All good, as far as Sauron can see".into(),
                "Some checks can’t run here, so a few things may go unnoticed.",
            )
        } else {
            (
                Sign::Shield,
                Light::Green,
                "All good on this post".into(),
                "Nothing unusual right now.",
            )
        };
        let rows = (0..3).map(|i| {
            let (state, light) = self.area_words(i);
            let mut row = Line::new(
                CALM[i].0,
                AREAS[i].1,
                state,
                End::Go(Some(Msg::Status(Some(i)))),
            );
            row.dot = Some(light);
            row
        });
        let q = Question::new("session", sign, title, detail)
            .lit(light)
            .part(Part::Lines(rows.collect()));
        if self.c.monitoring {
            q.yes("Done", Msg::Close)
        } else {
            q.no("Close", Msg::Close)
                .yes("Resume checks", Msg::ResumeChecks)
        }
    }

    /// One of the areas: what to review, or how it is.
    pub(super) fn ask_area(&self, area: usize) -> Question {
        let area = area.min(2);
        let (sign, tells, shows) = CALM[area];
        let name = AREAS[area].1;
        let n = self.review[area];
        if n > 0 {
            return self.ask_review(area, n);
        }
        let page = ["area:remote", "area:programs", "area:devices"][area];
        let (state, light) = self.area_words(area);
        let small = name.to_lowercase();
        if !self.c.monitoring {
            return Question::new(
                "area:paused",
                Sign::Pause,
                "Checks are paused",
                format!("Sauron won’t tell you about {small} until you resume them."),
            )
            .lit(Light::Quiet)
            .no("Close", Msg::Close)
            .yes("Resume checks", Msg::ResumeChecks);
        }
        if !self.area_on(area) {
            return Question::new(
                "area:off",
                sign,
                "This check is off",
                format!("Sauron won’t tell you about {small} until you turn it on."),
            )
            .lit(Light::Quiet)
            .no("Close", Msg::Close)
            .yes("Turn it on", Msg::WatchArea(area));
        }
        let used = match (self.camera_in_use, self.microphone_in_use) {
            _ if area != 2 => None,
            (true, true) => Some((Sign::Camera, "Your camera and microphone are on")),
            (true, false) => Some((Sign::Camera, "Your camera is on")),
            (false, true) => Some((Sign::Mic, "Your microphone is on")),
            (false, false) => None,
        };
        let q = match used {
            Some((sign, title)) => Question::new(
                page,
                sign,
                title,
                "A program is using it now. It shows here until it stops.",
            ),
            None if self.still_there(area) => {
                let says = if area == 0 {
                    "You marked it as seen. It shows here until they leave."
                } else {
                    "You marked it as seen. It shows here until it stops."
                };
                Question::new(page, Sign::Stop, state, says)
            }
            None if self.limited_area(area) => Question::new(
                page,
                sign,
                state,
                "They can’t work on this post, so a few things may go unnoticed.",
            ),
            None => {
                let says = if self.c.auto_alert_modal {
                    tells
                } else {
                    shows
                };
                Question::new(page, sign, state, says)
            }
        };
        let stats = self.areas[area];
        let mut q = q
            .lit(light)
            .more(&["You choose what Sauron watches in Settings, under Protection."])
            .no("Settings", Msg::StatusSettings)
            .yes("Done", Msg::Close);
        q.facts = vec![
            (
                "Today".into(),
                match stats.today() {
                    0 => "Nothing".into(),
                    1 => "1 time".into(),
                    n => format!("{n} times"),
                },
            ),
            (
                "Last time".into(),
                stats.last().map_or_else(
                    || "Never".into(),
                    |at| {
                        if at.date_naive() == chrono::Local::now().date_naive() {
                            at.format("Today at %H:%M").to_string()
                        } else {
                            at.format("%-d %B").to_string()
                        }
                    },
                ),
            ),
        ];
        q
    }

    /// What happened in an area since it was last looked at.
    fn ask_review(&self, area: usize, n: u32) -> Question {
        let since = self.areas[area].last().map_or_else(String::new, |at| {
            if at.date_naive() == chrono::Local::now().date_naive() {
                ", today".into()
            } else {
                at.format(", last on %-d %B").to_string()
            }
        });
        let events: Vec<Line> = self
            .happened
            .iter()
            .rev()
            .filter(|h| h.area == area)
            .take(LISTED)
            .map(|h| Line::new(h.sign, &h.title, &h.says, End::Nothing))
            .collect();
        let rest = (n as usize).saturating_sub(events.len());
        let mut q = Question::new(
            "area:review",
            CALM[area].0,
            to_review(n),
            format!("{}{since}.", AREAS[area].1),
        )
        .lit(Light::Amber)
        .yes("Mark as seen", Msg::AckArea(area));
        q = if self.something_open() && !self.busy {
            q.no("Lock everything", Msg::LockAll)
        } else {
            q.no("Close", Msg::Close)
        };
        q.link = Choice::new("Activity log", Msg::OpenAuditLog);
        if !events.is_empty() {
            q = q.part(Part::Lines(events));
        }
        match rest {
            0 => q,
            1 => q.part(Part::Note(None, "1 more is in the activity log.".into())),
            n => q.part(Part::Note(
                None,
                format!("{n} more are in the activity log."),
            )),
        }
    }

    /// An alert, where its own window couldn't open.
    pub(super) fn ask_alert(&self, m: &Modal) -> Question {
        let told = self.alert_told(m).unwrap_or_default();
        let mut q = Question::new("alert", alert_sign(m), told.title, told.says)
            .lit(Light::Amber)
            .yes("OK", Msg::Close);
        q.facts = told.facts;
        q.more_name = "Details";
        match self.pending.len() {
            0 => q.no("See activity", Msg::ShowActivity),
            n => q
                .part(Part::Note(None, format!("{n} more after this one.")))
                .no("Dismiss all", Msg::DismissAlerts),
        }
    }
}

/// An alert's sign, as in its window.
fn alert_sign(m: &Modal) -> Sign {
    match m {
        Modal::Session(_) | Modal::Foreign(_) => Sign::Person,
        Modal::Program(_) => Sign::App,
        Modal::Device(Device::Camera, _) => Sign::Camera,
        Modal::Device(..) => Sign::Mic,
        _ => Sign::Screen,
    }
}
