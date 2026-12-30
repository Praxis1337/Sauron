//! Session active-time ("Log time") tracking, storage, and calculation.
//!
//! Tracks how long the user is actively logged into campus workstations while
//! subtracting intervals where the screen is locked. Designed for 42/1337
//! clusters where `$HOME` is an iSCSI disk mounted on one post at a time:
//!
//! 1. **Campus `42-lock` (`/run/42-lock/seat0.json`)**: Primary source of lock
//!    intervals on 42/1337 posts, matching the school lock supervisor's exact
//!    timestamps even if Sauron started mid-session.
//! 2. **Logind & D-Bus fallback**: Reads logind's session properties over
//!    D-Bus (`loginctl` only when the bus can't be asked) and
//!    `org.gnome.ScreenSaver` when `seat0.json` is absent.
//! 3. **Multi-machine logout recovery**: Combines `SIGTERM`/`SIGHUP` graceful
//!    shutdown hooks, same-host `/var/log/wtmp` lookup, instant `fsync` on lock
//!    transitions, and 20-second `fsync` heartbeats (`last_seen_at`) so moving
//!    between workstations ("Force login here" or power loss) never loses or
//!    inflates active time.

pub mod calc;
pub mod logind;
pub mod seat;
pub mod store;
pub mod watcher;

#[cfg(test)]
mod logind_tests;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

/// Subdirectory under `AppPaths::data_dir` (`~/.local/share/sauron/logtime`).
pub const DIR_NAME: &str = "logtime";

/// Heartbeat interval while unlocked (`fsync`'d to `$HOME`).
pub const HEARTBEAT_SECS: i64 = 20;

/// Campus `ft_lock.conf` forced delog timeout (`TIMEOUT_DELOG_FORCED_MINUTES=42`).
pub const CAMPUS_DELOG_CAP_SECS: i64 = 42 * 60;

/// Short 3-letter names for `weekday` `0..=6` (`Mon`..`Sun`).
pub const WEEKDAY_NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Single-letter initials for `weekday` `0..=6` (`M`..`S`).
pub const WEEKDAY_LETTERS: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];

/// How lock/unlock state is observed for a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// `/run/42-lock/seat0.json` written by the campus lock supervisor.
    Campus42Lock,
    /// `systemd-logind` (`LockedHint`) / `org.gnome.ScreenSaver` D-Bus.
    LogindDbus,
    /// Independent heartbeat-only fallback ("Plan B").
    #[default]
    Heartbeat,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Campus42Lock => "42-lock",
            Self::LogindDbus => "logind",
            Self::Heartbeat => "heartbeat",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "42-lock" => Self::Campus42Lock,
            "logind" => Self::LogindDbus,
            _ => Self::Heartbeat,
        }
    }
}

/// How a session's `logout_at` timestamp was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogoutKind {
    /// Sauron caught session shutdown (`SIGTERM`/`SIGHUP` or Quit) before `$HOME` unmounted.
    Graceful,
    /// Recovered on the same host from `/var/log/wtmp` (`DEAD_PROCESS` or `BOOT_TIME`).
    Wtmp,
    /// Closed by another post (or next start) after leaving the previous post locked.
    SwitchWhileLocked,
    /// Closed by another post (or next start) using the last `fsync`'d active heartbeat.
    SwitchWhileActive,
}

impl LogoutKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Graceful => "graceful",
            Self::Wtmp => "wtmp",
            Self::SwitchWhileLocked => "switch_while_locked",
            Self::SwitchWhileActive => "switch_while_active",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Graceful => "logged out",
            Self::Wtmp => "logged out (wtmp)",
            Self::SwitchWhileLocked => "closed after lock",
            Self::SwitchWhileActive => "switched post",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "graceful" => Some(Self::Graceful),
            "wtmp" => Some(Self::Wtmp),
            "switch_while_locked" => Some(Self::SwitchWhileLocked),
            "switch_while_active" => Some(Self::SwitchWhileActive),
            _ => None,
        }
    }
}

/// Raw record of one login session on one workstation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRecord {
    /// Stable unique identifier: `<host>-<session>-<login_at>`.
    pub id: String,
    pub host: String,
    pub session: String,
    pub tty: String,
    pub source: Source,
    /// Unix timestamp (seconds) when the desktop session started.
    pub login_at: i64,
    /// Unix timestamp (seconds) of the latest `fsync`'d checkpoint.
    pub last_seen_at: i64,
    /// Unix timestamp (seconds) when the session ended (`None` while still open).
    pub logout_at: Option<i64>,
    pub logout_kind: Option<LogoutKind>,
    /// Screen-lock intervals `(start_sec, end_sec)`. `end_sec == None` means currently locked.
    pub locks: Vec<(i64, Option<i64>)>,
}

impl SessionRecord {
    pub fn is_locked(&self) -> bool {
        self.logout_at.is_none() && self.locks.last().is_some_and(|(_, end)| end.is_none())
    }

    /// The clock was moved by this many seconds: so are the times it gave.
    pub(super) fn shift(&mut self, by: i64) {
        self.login_at += by;
        self.last_seen_at += by;
        for (from, to) in &mut self.locks {
            *from += by;
            if let Some(to) = to {
                *to += by;
            }
        }
    }
}

/// Kind of chronological session event written to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    Login {
        source: Source,
    },
    Lock,
    Unlock {
        locked_secs: u64,
    },
    Logout {
        kind: LogoutKind,
        active_secs: u64,
        locked_secs: u64,
    },
}

/// A single chronological event (Login, Lock, Unlock, or Logout).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionEvent {
    pub at: i64,
    pub host: String,
    pub session: String,
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentKind {
    InUse,
    Locked,
}

/// Contiguous segment on Today's timeline bar (`start`..`end` in Unix seconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineSegment {
    pub start: i64,
    pub end: i64,
    pub kind: SegmentKind,
}

/// Per-day summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayBreakdown {
    /// `"YYYY-MM-DD"` in local time.
    pub date: String,
    pub active_secs: u64,
    pub locked_secs: u64,
    pub gross_secs: u64,
    pub hosts: Vec<String>,
}

/// A single local calendar day, including its posts and locked intervals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DayTimeline {
    pub active_secs: u64,
    pub locked_secs: u64,
    pub gross_secs: u64,
    pub first_start: Option<i64>,
    pub segments: Vec<TimelineSegment>,
    pub hosts: Vec<String>,
}

/// Tracking state of a day inside the student's 7-day week window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DayStatus {
    /// Today (currently active day, highlighted in accent).
    Today,
    /// Past day where Sauron recorded session activity.
    Counted,
    /// Past day where Sauron had no recorded session (app wasn't active that day).
    Untracked,
    /// Future day later in this week (`day > today`).
    #[default]
    Upcoming,
}

/// One column in the 7-day `THIS WEEK` chart, ordered starting from `week_start`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeekSlot {
    /// `0` = Mon .. `6` = Sun.
    pub weekday: u8,
    pub active_secs: u64,
    pub status: DayStatus,
}

/// Computed 7-day week view for a chosen `week_start` (`0` = Mon .. `6` = Sun).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeekView {
    pub slots: [WeekSlot; 7],
    pub total_secs: u64,
    pub avg_secs: u64,
    pub has_untracked_past: bool,
}

/// Complete computed state delivered to the UI whenever session/lock state updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Wall time at which these totals were computed, before delivery to the UI.
    pub as_of: i64,
    pub currently_locked: bool,
    pub current_host: String,
    pub current_session: String,
    pub current_source: Source,
    /// Today's weekday (`0` = Mon .. `6` = Sun).
    pub today_weekday: u8,
    /// Trailing 7 days indexed by `days_ago` (`0` = today .. `6` = 6 days ago):
    /// `(active_secs, tracked_any_session)`.
    pub trailing_7_days: [(u64, bool); 7],
    /// Current month and previous week, indexed by days ago (zero is today).
    pub timelines: [DayTimeline; 31],
    pub today_secs: u64,
    pub today_locked_secs: u64,
    pub today_gross_secs: u64,
    pub today_first_start: Option<i64>,
    /// Default Monday-start week total (kept for convenience; UI uses `week_for`).
    pub week_secs: u64,
    pub week_days: [u64; 7],
    pub week_avg_secs: u64,
    pub month_secs: u64,
    pub today_segments: Vec<TimelineSegment>,
    /// Segments covering `yesterday 20:00..now` so the 12h Night (`20:00–08:00`)
    /// and Day (`08:00–20:00`) timeline windows both render seamlessly across midnight.
    pub timeline_segments: Vec<TimelineSegment>,
    pub recent_events: Vec<SessionEvent>,
    pub recent_days: Vec<DayBreakdown>,
    pub events_log_path: PathBuf,
    pub admin_month_mins: Option<u64>,
    /// Whether the session is being kept on disk.
    pub saving: Saving,
}

/// Whether this session's hours reach the disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Saving {
    #[default]
    Fine,
    /// They do, but the home folder has little room left.
    Low,
    /// The last save failed: the home folder is full.
    Full,
    /// The last save failed for another reason.
    Failed,
}

impl Saving {
    /// Room under which the home folder is running out, and over which it's
    /// fine again: apart, so it doesn't go back and forth.
    const LOW: u64 = 50 << 20;
    const ROOMY: u64 = 100 << 20;
    /// Under this a failed save is put down to the lack of room.
    const NONE: u64 = 1 << 20;

    /// How saving goes, from the last save (`failed`), the room left in
    /// bytes, if known, and how it went `before`.
    pub fn of(failed: bool, free: Option<u64>, before: Self) -> Self {
        let free = free.unwrap_or(u64::MAX);
        match failed {
            true if free < Self::NONE => Self::Full,
            true => Self::Failed,
            false if free < Self::LOW => Self::Low,
            false if free < Self::ROOMY && before != Self::Fine => Self::Low,
            false => Self::Fine,
        }
    }

    /// Hours are being lost.
    pub fn losing(self) -> bool {
        self >= Self::Full
    }
}

impl Snapshot {
    /// Compute the 7-day week view starting on `week_start` (`0` = Mon .. `6` = Sun) in O(1).
    pub fn week_for(&self, week_start: u8) -> WeekView {
        let mut days = self.trailing_7_days;
        days[0].0 = self.today_secs.max(days[0].0);
        WeekView::from_days(self.today_weekday, week_start, days)
    }
}

impl WeekView {
    /// Build a calendar week from daily seconds and tracking flags, newest first.
    pub fn from_days(today_weekday: u8, week_start: u8, days: [(u64, bool); 7]) -> Self {
        let ws = week_start % 7;
        let today_w = today_weekday % 7;
        let days_since_start = ((today_w + 7 - ws) % 7) as usize;

        let mut slots = [WeekSlot::default(); 7];
        let mut total_secs = 0u64;
        let mut tracked_days = 0u64;
        let mut has_untracked_past = false;

        for (i, slot) in slots.iter_mut().enumerate() {
            let weekday = (ws + i as u8) % 7;
            if i < days_since_start {
                let ago = days_since_start - i;
                let (secs, tracked) = days[ago];
                let status = if tracked {
                    tracked_days += 1;
                    DayStatus::Counted
                } else {
                    has_untracked_past = true;
                    DayStatus::Untracked
                };
                *slot = WeekSlot {
                    weekday,
                    active_secs: secs,
                    status,
                };
                total_secs += secs;
            } else if i == days_since_start {
                let (secs, tracked) = days[0];
                if tracked || secs > 0 {
                    tracked_days += 1;
                }
                *slot = WeekSlot {
                    weekday,
                    active_secs: secs,
                    status: DayStatus::Today,
                };
                total_secs += secs;
            } else {
                *slot = WeekSlot {
                    weekday,
                    active_secs: 0,
                    status: DayStatus::Upcoming,
                };
            }
        }

        let avg_secs = total_secs / tracked_days.max(1);
        WeekView {
            slots,
            total_secs,
            avg_secs,
            has_untracked_past,
        }
    }

    /// The dates covered by the selected week, including upcoming days.
    pub fn date_range(&self, today: chrono::NaiveDate) -> String {
        let i = self
            .slots
            .iter()
            .position(|s| s.status == DayStatus::Today)
            .unwrap_or(0);
        let first = today - chrono::Duration::days(i as i64);
        let last = first + chrono::Duration::days(6);
        format!("{} – {}", first.format("%b %-d"), last.format("%b %-d"))
    }

    /// Round remaining time up so a partial minute never reads as complete.
    /// Today's share of what's left of `goal_secs`: the rest of the week's
    /// goal spread evenly over today and the days still to come, counting
    /// what today already has. `weekdays`: only Monday to Friday get a
    /// share, so a weekend day needs nothing. `None` once the week's goal
    /// is reached, or today gets no share.
    pub fn today_need(&self, goal_secs: u64, weekdays: bool) -> Option<u64> {
        let i = self
            .slots
            .iter()
            .position(|s| s.status == DayStatus::Today)?;
        let counts = |s: &WeekSlot| !weekdays || s.weekday < 5;
        if !counts(&self.slots[i]) {
            return None;
        }
        let before = self.total_secs - self.slots[i].active_secs.min(self.total_secs);
        let left = goal_secs.checked_sub(before).filter(|v| *v > 0)?;
        let days = self.slots[i..].iter().filter(|s| counts(s)).count() as u64;
        // Rounded up to the minute, so doing it is never a minute short.
        Some(left.div_ceil(days).div_ceil(60) * 60)
    }

    pub fn goal_detail(&self, goal_secs: u64) -> String {
        let goal = format_hm(goal_secs, false).replace("h 0m", "h");
        let mins = goal_secs.saturating_sub(self.total_secs).div_ceil(60);
        match mins {
            0 => format!("{goal} goal reached"),
            1..=59 => format!("{mins}m left of {goal}"),
            _ => format!("{} left of {goal}", format_hm(mins * 60, true)),
        }
    }
}

/// Format a duration as `"Xh YYm"` (or `"Xh Ym"` when `pad_mins == false`).
pub fn format_hm(secs: u64, pad_mins: bool) -> String {
    let total_mins = secs / 60;
    let h = total_mins / 60;
    let m = total_mins % 60;
    if pad_mins && h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{h}h {m}m")
    }
}

/// Format a precise duration including seconds for logs (`"4h 12m 09s"` / `"44m 34s"` / `"18s"`).
pub fn format_hms(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}
