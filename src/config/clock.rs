//! The island's preferences (it began as the desktop clock, hence the
//! `clock_` keys). Placement is relative to the usable primary monitor.
use super::{parse_bool, trim_ascii_bytes, ConfigError};
use std::io::Write;

/// What the timer on the top bar shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimerShows {
    /// Today's time so far.
    #[default]
    Today,
    /// What's left of today's share of the weekly goal.
    ToGo,
    /// The week's total so far.
    Week,
}

impl TimerShows {
    pub const ALL: [Self; 3] = [Self::Today, Self::ToGo, Self::Week];
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::ToGo => "To go",
            Self::Week => "Week",
        }
    }
    fn number(self) -> u16 {
        self as u16
    }
}

/// Sauron's other tools that show in the island, each on its own switch.
/// Off, that tool keeps to its own window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IslandTools {
    /// The Focus timer's countdown in the Now zone.
    pub focus: bool,
    /// The note before an eye break, with Start now and Snooze.
    pub breaks: bool,
    /// A chip in the Status zone while the camera or the screen is in use.
    pub privacy: bool,
    /// Monitor's alerts; its alert window still opens when the island
    /// can't be seen.
    pub alerts: bool,
    /// Share's offers, to accept or decline, and a file's progress.
    pub share: bool,
}

impl Default for IslandTools {
    fn default() -> Self {
        Self {
            focus: true,
            breaks: true,
            privacy: true,
            alerts: true,
            share: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockPrefs {
    pub enabled: bool,
    pub docked: bool,
    pub seconds: bool,
    /// Runtime only: set by App::sync_clock from App::calm and never
    /// saved. Don't add it back to `write`.
    pub motion: bool,
    pub attendo_linked: bool,
    pub weekly_goal_mins: u16,
    /// Thousandths of the available travel, excluding the pill itself.
    pub position: (u16, u16),
    pub reminder: bool,
    pub idle_mins: u16,
    /// Seconds of warning before the idle mark (one of `WARN_CHOICES`).
    pub warn_secs: u16,
    /// Linked to Attendo, use its period and counted days for the week.
    pub follow_attendo: bool,
    /// Show today's share of what the weekly goal still needs.
    pub show_need: bool,
    /// Spread that share over weekdays only.
    pub need_weekdays: bool,
    pub shows: TimerShows,
    /// The island says the week's total, and the timer's hours under the
    /// pointer: the two swapped. `clock_timer_first`, which was the other way
    /// round and off at first, isn't read any more: everybody had it saved,
    /// chosen or not.
    pub total_first: bool,
    /// Closed the timer's former panel on a click away. Nothing uses it
    /// now; kept so settings written by earlier versions read the same.
    pub click_away: bool,
    /// The island shows every app's notifications in place of GNOME's
    /// banners.
    pub notifications: bool,
    /// Do not disturb: banners wait in the list. The island's own switch
    /// and this are one; GNOME's setting follows them.
    pub dnd: bool,
    pub tools: IslandTools,
    /// Music pauses while an app uses the microphone, and resumes after.
    pub pause_in_calls: bool,
    /// Starting something new pauses what was playing, until it ends.
    pub one_at_a_time: bool,
}

impl Default for ClockPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            docked: true,
            seconds: false,
            motion: true,
            attendo_linked: false,
            weekly_goal_mins: Self::DEFAULT_WEEKLY_GOAL_MINS,
            position: (800, 20),
            reminder: false,
            idle_mins: 5,
            warn_secs: 15,
            follow_attendo: true,
            show_need: true,
            need_weekdays: false,
            shows: TimerShows::Today,
            total_first: false,
            click_away: true,
            notifications: true,
            dnd: false,
            tools: IslandTools::default(),
            pause_in_calls: true,
            one_at_a_time: true,
        }
    }
}

impl ClockPrefs {
    pub const DEFAULT_WEEKLY_GOAL_MINS: u16 = 30 * 60;
    pub const MAX_WEEKLY_GOAL_MINS: u16 = 7 * 24 * 60;
    pub const WARN_CHOICES: [u16; 4] = [10, 15, 30, 60];

    /// How long the idle warning runs, in seconds: as chosen, but never
    /// more than half the idle time, so it can't show while someone types.
    pub fn warns_for(idle_mins: u16, warn_secs: u16) -> u16 {
        warn_secs.min(idle_mins.saturating_mul(30))
    }

    pub fn weekly_goal_secs(&self) -> u64 {
        u64::from(self.weekly_goal_mins) * 60
    }

    pub(super) fn read(&mut self, key: &str, value: &[u8], line: usize) -> Result<(), ConfigError> {
        let number = |min, max| {
            std::str::from_utf8(trim_ascii_bytes(value))
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(|| ConfigError::Parse {
                    line,
                    message: format!("invalid {key}"),
                })
        };
        match key {
            "clock_enabled" => self.enabled = parse_bool(value, line)?,
            // The pin went with the clock's former panel: nothing could
            // undo it, so a clock pinned then is left free to move.
            "clock_pinned" => {}
            "clock_docked" => self.docked = parse_bool(value, line)?,
            // The pill counted the seconds unless told not to. It's calm now
            // unless told to, whatever was saved then.
            "clock_seconds" => {}
            "clock_show_seconds" => self.seconds = parse_bool(value, line)?,
            // The island's own Animations switch: GNOME's decides now.
            "clock_motion" => {}
            "clock_attendo_linked" => self.attendo_linked = parse_bool(value, line)?,
            // The old clock_goal_mins was a daily target. Leave it behind on upgrade.
            "clock_weekly_goal_mins" => {
                self.weekly_goal_mins = number(60, Self::MAX_WEEKLY_GOAL_MINS)?
            }
            "clock_x" => self.position.0 = number(0, 1000)?,
            "clock_y" => self.position.1 = number(0, 1000)?,
            "clock_reminder" => self.reminder = parse_bool(value, line)?,
            "clock_idle_mins" => self.idle_mins = number(1, 60)?,
            "clock_warn_secs" => {
                let v = number(10, 60)?;
                if !Self::WARN_CHOICES.contains(&v) {
                    return Err(ConfigError::Parse {
                        line,
                        message: format!("invalid {key}"),
                    });
                }
                self.warn_secs = v
            }
            "clock_follow_attendo" => self.follow_attendo = parse_bool(value, line)?,
            "clock_show_need" => self.show_need = parse_bool(value, line)?,
            "clock_need_weekdays" => self.need_weekdays = parse_bool(value, line)?,
            "clock_total_first" => self.total_first = parse_bool(value, line)?,
            "clock_click_away" => self.click_away = parse_bool(value, line)?,
            "clock_notifications" => self.notifications = parse_bool(value, line)?,
            "clock_dnd" => self.dnd = parse_bool(value, line)?,
            "clock_show_focus" => self.tools.focus = parse_bool(value, line)?,
            "clock_show_breaks" => self.tools.breaks = parse_bool(value, line)?,
            "clock_show_privacy" => self.tools.privacy = parse_bool(value, line)?,
            "clock_show_alerts" => self.tools.alerts = parse_bool(value, line)?,
            "clock_show_share" => self.tools.share = parse_bool(value, line)?,
            "clock_pause_in_calls" => self.pause_in_calls = parse_bool(value, line)?,
            "clock_one_at_a_time" => self.one_at_a_time = parse_bool(value, line)?,
            "clock_shows" => {
                self.shows = TimerShows::ALL[usize::from(number(0, 2)?)];
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn write(&self, out: &mut Vec<u8>) {
        for (key, value) in [
            ("enabled", self.enabled),
            ("docked", self.docked),
            ("show_seconds", self.seconds),
            ("reminder", self.reminder),
            ("attendo_linked", self.attendo_linked),
            ("follow_attendo", self.follow_attendo),
            ("show_need", self.show_need),
            ("need_weekdays", self.need_weekdays),
            ("total_first", self.total_first),
            ("click_away", self.click_away),
            ("notifications", self.notifications),
            ("dnd", self.dnd),
            ("show_focus", self.tools.focus),
            ("show_breaks", self.tools.breaks),
            ("show_privacy", self.tools.privacy),
            ("show_alerts", self.tools.alerts),
            ("show_share", self.tools.share),
            ("pause_in_calls", self.pause_in_calls),
            ("one_at_a_time", self.one_at_a_time),
        ] {
            let _ = writeln!(out, "clock_{key}={value}");
        }
        for (key, value) in [
            ("weekly_goal_mins", self.weekly_goal_mins),
            ("x", self.position.0),
            ("y", self.position.1),
            ("idle_mins", self.idle_mins),
            ("warn_secs", self.warn_secs),
            ("shows", self.shows.number()),
        ] {
            let _ = writeln!(out, "clock_{key}={value}");
        }
    }
}
