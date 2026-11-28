//! Iced state & update handlers for the Log Time tab and school calibration tools.

use crate::app::{off_runtime_result, App, Msg};
use beaucold::logtime::{
    format_hm, format_hms,
    seat::current_unix_secs,
    store::{month_key, Store},
    watcher::ShutdownHandle,
    EventKind, Snapshot,
};
use chrono::{Local, TimeZone};
use iced::Task;
use std::time::Instant;

pub struct LogTimeState {
    pub snap: Snapshot,
    pub shutdown: Option<ShutdownHandle>,
    pub admin_input: String,
    pub feedback: Option<(String, Instant)>,
}

impl LogTimeState {
    pub fn new(data_dir: &std::path::Path) -> Self {
        // Load persisted archived sessions immediately so even before the background
        // watcher's first tick arrives (and in unit tests), historical totals exist.
        let now = current_unix_secs();
        let (snap, admin_input) = match Store::open(data_dir) {
            Ok(store) => {
                let archived = store.load_recent_archived(now);
                let month = month_key(now);
                let admin = store.load_admin_month_mins(&month);
                let input = admin
                    .map(|m| format!("{}:{:02}", m / 60, m % 60))
                    .unwrap_or_default();
                let snap = beaucold::logtime::calc::compute_snapshot(
                    &archived,
                    None,
                    now,
                    store.events_log.clone(),
                    admin,
                );
                (snap, input)
            }
            Err(_) => (Snapshot::default(), String::new()),
        };
        Self {
            snap,
            shutdown: None,
            admin_input,
            feedback: None,
        }
    }
}

/// Parse user-typed administration hours (`"72h 05m"`, `"72:05"`, `"72.5"`, or `"72"`) into total minutes.
pub fn parse_admin_hours_to_mins(input: &str) -> Option<u64> {
    let s = input.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    if let Some((h_str, m_str)) = s.split_once(':') {
        let h: u64 = h_str.trim().parse().ok()?;
        let m: u64 = m_str.trim().trim_end_matches('m').trim().parse().ok()?;
        if m >= 60 {
            return None;
        }
        return Some(h.saturating_mul(60).saturating_add(m));
    }
    if s.contains('h') || s.contains('m') {
        let mut h = 0u64;
        let mut m = 0u64;
        let rest = if let Some((h_part, after_h)) = s.split_once('h') {
            h = h_part.trim().parse().ok()?;
            after_h.trim()
        } else {
            s.as_str()
        };
        if !rest.is_empty() {
            let m_clean = rest.trim_end_matches('m').trim();
            if !m_clean.is_empty() {
                m = m_clean.parse().ok()?;
            }
        }
        return Some(h.saturating_mul(60).saturating_add(m));
    }
    let hours: f64 = s.parse().ok()?;
    if !hours.is_finite() || hours < 0.0 || hours > 10_000.0 {
        return None;
    }
    Some((hours * 60.0).round() as u64)
}

impl App {
    pub(super) fn handle_logtime(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::LogTimeUpdated(snap, handle) => {
                if self.logtime.admin_input.is_empty() {
                    if let Some(m) = snap.admin_month_mins {
                        self.logtime.admin_input = format!("{}:{:02}", m / 60, m % 60);
                    }
                }
                self.logtime.snap = snap;
                self.logtime.shutdown = Some(handle);
            }
            Msg::LogTimeAdminInput(val) => {
                self.logtime.admin_input = val;
            }
            Msg::LogTimeSaveAdmin => {
                let trimmed = self.logtime.admin_input.trim();
                let parsed = if trimmed.is_empty() {
                    Ok(None)
                } else {
                    parse_admin_hours_to_mins(trimmed)
                        .map(Some)
                        .ok_or_else(|| "Enter hours like 72:05, 72h 05m, or 72.5".to_string())
                };
                match parsed {
                    Ok(mins) => {
                        if let Ok(store) = Store::open(&self.p.data_dir) {
                            let month = month_key(current_unix_secs());
                            if store.save_admin_month_mins(&month, mins).is_ok() {
                                self.logtime.snap.admin_month_mins = mins;
                                let label = match mins {
                                    Some(m) => {
                                        format!(
                                            "Saved Intra reference ({}h {:02}m).",
                                            m / 60,
                                            m % 60
                                        )
                                    }
                                    None => "Cleared Intra reference.".into(),
                                };
                                self.logtime.feedback = Some((label, Instant::now()));
                            }
                        }
                    }
                    Err(e) => {
                        self.logtime.feedback = Some((e, Instant::now()));
                    }
                }
            }
            Msg::LogTimeClearAdmin => {
                self.logtime.admin_input.clear();
                if let Ok(store) = Store::open(&self.p.data_dir) {
                    let month = month_key(current_unix_secs());
                    let _ = store.save_admin_month_mins(&month, None);
                    self.logtime.snap.admin_month_mins = None;
                    self.logtime.feedback =
                        Some(("Cleared Intra reference.".into(), Instant::now()));
                }
            }
            Msg::LogTimeCopySummary => {
                let report = build_calibration_report(&self.logtime.snap);
                self.logtime.feedback = Some((
                    "Copied calibration summary to clipboard.".into(),
                    Instant::now(),
                ));
                return iced::clipboard::write(report);
            }
            Msg::LogTimeOpenLog => {
                let path = self.logtime.snap.events_log_path.clone();
                if path.as_os_str().is_empty() {
                    return Task::none();
                }
                return Task::perform(
                    off_runtime_result("open logtime log", move || {
                        if !path.exists() {
                            return Err("No session log file written yet.".into());
                        }
                        beaucold::tools::command("xdg-open")
                            .arg(&path)
                            .status()
                            .map_err(|e| e.to_string())
                            .and_then(|s| {
                                s.success()
                                    .then_some(())
                                    .ok_or_else(|| "Could not open events.log.".into())
                            })
                    }),
                    Msg::LogTimeLogOpened,
                );
            }
            Msg::LogTimeLogOpened(Err(e)) => {
                self.logtime.feedback = Some((e, Instant::now()));
            }
            Msg::LogTimeLogOpened(Ok(())) => (),
            _ => unreachable!(),
        }
        Task::none()
    }
}

fn build_calibration_report(snap: &Snapshot) -> String {
    let mut out = String::new();
    out.push_str("=== BeauCold Log Time Calibration Summary ===\n");
    out.push_str(&format!(
        "Today (active):   {}  (locked: {}, gross: {})\n",
        format_hms(snap.today_secs),
        format_hms(snap.today_locked_secs),
        format_hms(snap.today_gross_secs),
    ));
    out.push_str(&format!(
        "This week:        {}  (avg/day: {})\n",
        format_hm(snap.week_secs, true),
        format_hm(snap.week_avg_secs, false),
    ));
    out.push_str(&format!(
        "This month:       {}\n",
        format_hm(snap.month_secs, true)
    ));
    if let Some(admin_mins) = snap.admin_month_mins {
        let our_mins = (snap.month_secs / 60) as i64;
        let diff = our_mins - (admin_mins as i64);
        let sign = if diff >= 0 { "+" } else { "-" };
        let abs = diff.unsigned_abs();
        out.push_str(&format!(
            "Intra reference:  {}h {:02}m  (delta: {}{}h {:02}m)\n",
            admin_mins / 60,
            admin_mins % 60,
            sign,
            abs / 60,
            abs % 60
        ));
    }
    if !snap.recent_days.is_empty() {
        out.push_str("\n--- Recent Daily Breakdown ---\n");
        for d in &snap.recent_days {
            out.push_str(&format!(
                "{}  active={:<10} locked={:<10} gross={:<10} posts=[{}]\n",
                d.date,
                format_hms(d.active_secs),
                format_hms(d.locked_secs),
                format_hms(d.gross_secs),
                d.hosts.join(", "),
            ));
        }
    }
    if !snap.recent_events.is_empty() {
        out.push_str("\n--- Recent Session Events ---\n");
        for ev in snap.recent_events.iter().take(25) {
            let ts = Local
                .timestamp_opt(ev.at, 0)
                .single()
                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_else(|| ev.at.to_string());
            let detail = match &ev.kind {
                EventKind::Login { source } => format!("LOGIN   ({})", source.as_str()),
                EventKind::Lock => "LOCK".to_string(),
                EventKind::Unlock { locked_secs } => {
                    format!("UNLOCK  (locked {})", format_hms(*locked_secs))
                }
                EventKind::Logout {
                    kind,
                    active_secs,
                    locked_secs,
                } => format!(
                    "LOGOUT  ({}, active {}, locked {})",
                    kind.as_str(),
                    format_hms(*active_secs),
                    format_hms(*locked_secs)
                ),
            };
            out.push_str(&format!("{ts}  {:<10}  {detail}\n", ev.host));
        }
    }
    out
}
