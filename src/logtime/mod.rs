//! Session active-time ("Log time") tracking, storage, and calculation.
//!
//! Tracks how long the user is actively logged into campus workstations while
//! subtracting intervals where the screen is locked. Designed for 42/1337
//! clusters where `$HOME` is an iSCSI disk mounted on one post at a time:
//!
//! 1. **Campus `42-lock` (`/run/42-lock/seat0.json`)**: Primary source of lock
//!    intervals on 42/1337 posts, matching the school lock supervisor's exact
//!    timestamps even if BeauCold started mid-session.
//! 2. **Logind & D-Bus fallback**: Uses `loginctl` session metadata and
//!    `org.gnome.ScreenSaver` when `seat0.json` is absent.
//! 3. **Multi-machine logout recovery**: Combines `SIGTERM`/`SIGHUP` graceful
//!    shutdown hooks, same-host `/var/log/wtmp` lookup, instant `fsync` on lock
//!    transitions, and 20-second `fsync` heartbeats (`last_seen_at`) so moving
//!    between workstations ("Force login here" or power loss) never loses or
//!    inflates active time.

pub mod calc;
pub mod seat;
pub mod store;
pub mod watcher;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

/// Subdirectory under `AppPaths::data_dir` (`~/.local/share/beaucold/logtime`).
pub const DIR_NAME: &str = "logtime";

/// Heartbeat interval while unlocked (`fsync`'d to `$HOME`).
pub const HEARTBEAT_SECS: i64 = 20;

/// Campus `ft_lock.conf` forced delog timeout (`TIMEOUT_DELOG_FORCED_MINUTES=42`).
pub const CAMPUS_DELOG_CAP_SECS: i64 = 42 * 60;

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

    pub fn from_str(s: &str) -> Self {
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
    /// BeauCold caught session shutdown (`SIGTERM`/`SIGHUP` or Quit) before `$HOME` unmounted.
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

    pub fn from_str(s: &str) -> Option<Self> {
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
}

/// Kind of chronological session event shown in the UI and calibration log.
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

/// Per-day summary used for calibration and comparison with school Intra numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayBreakdown {
    /// `"YYYY-MM-DD"` in local time.
    pub date: String,
    pub active_secs: u64,
    pub locked_secs: u64,
    pub gross_secs: u64,
    pub hosts: Vec<String>,
}

/// Complete computed state delivered to the UI whenever session/lock state updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub currently_locked: bool,
    pub current_host: String,
    pub current_session: String,
    pub current_source: Source,
    pub today_secs: u64,
    pub today_locked_secs: u64,
    pub today_gross_secs: u64,
    pub today_first_start: Option<i64>,
    pub week_secs: u64,
    /// Monday (`0`) through Sunday (`6`) active seconds for the current week.
    pub week_days: [u64; 7],
    /// Average active seconds per elapsed day of the current week (`Mon..=today`).
    pub week_avg_secs: u64,
    pub month_secs: u64,
    pub today_segments: Vec<TimelineSegment>,
    pub recent_events: Vec<SessionEvent>,
    pub recent_days: Vec<DayBreakdown>,
    pub events_log_path: PathBuf,
    /// Optional user-entered school/Intra reference hours (`"YYYY-MM"` -> minutes) for calibration.
    pub admin_month_mins: Option<u64>,
}

/// Format a duration as `"Xh YYm"` (or `"Xh Ym"` for `compact == true`).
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
