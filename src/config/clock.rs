//! Desktop clock preferences. Placement is relative to the usable primary monitor.
use super::{parse_bool, trim_ascii_bytes, ConfigError};
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockPrefs {
    pub enabled: bool,
    pub pinned: bool,
    pub docked: bool,
    pub seconds: bool,
    pub motion: bool,
    pub attendo_linked: bool,
    pub weekly_goal_mins: u16,
    /// Thousandths of the available travel, excluding the pill itself.
    pub position: (u16, u16),
    pub reminder: bool,
    pub idle_mins: u16,
}

impl Default for ClockPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            pinned: false,
            docked: true,
            seconds: true,
            motion: true,
            attendo_linked: false,
            weekly_goal_mins: Self::DEFAULT_WEEKLY_GOAL_MINS,
            position: (800, 20),
            reminder: false,
            idle_mins: 5,
        }
    }
}

impl ClockPrefs {
    pub const DEFAULT_WEEKLY_GOAL_MINS: u16 = 30 * 60;
    pub const MAX_WEEKLY_GOAL_MINS: u16 = 7 * 24 * 60;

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
            "clock_pinned" => self.pinned = parse_bool(value, line)?,
            "clock_docked" => self.docked = parse_bool(value, line)?,
            "clock_seconds" => self.seconds = parse_bool(value, line)?,
            "clock_motion" => self.motion = parse_bool(value, line)?,
            "clock_attendo_linked" => self.attendo_linked = parse_bool(value, line)?,
            // The old clock_goal_mins was a daily target. Leave it behind on upgrade.
            "clock_weekly_goal_mins" => {
                self.weekly_goal_mins = number(60, Self::MAX_WEEKLY_GOAL_MINS)?
            }
            "clock_x" => self.position.0 = number(0, 1000)?,
            "clock_y" => self.position.1 = number(0, 1000)?,
            "clock_reminder" => self.reminder = parse_bool(value, line)?,
            "clock_idle_mins" => self.idle_mins = number(1, 60)?,
            _ => {}
        }
        Ok(())
    }
    pub(super) fn write(&self, out: &mut Vec<u8>) {
        for (key, value) in [
            ("enabled", self.enabled),
            ("pinned", self.pinned),
            ("docked", self.docked),
            ("seconds", self.seconds),
            ("motion", self.motion),
            ("reminder", self.reminder),
            ("attendo_linked", self.attendo_linked),
        ] {
            let _ = writeln!(out, "clock_{key}={value}");
        }
        for (key, value) in [
            ("weekly_goal_mins", self.weekly_goal_mins),
            ("x", self.position.0),
            ("y", self.position.1),
            ("idle_mins", self.idle_mins),
        ] {
            let _ = writeln!(out, "clock_{key}={value}");
        }
    }
}
