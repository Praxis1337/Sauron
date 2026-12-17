//! Connections of ignored hosts (42's telemetry, the Bocal, hosts the
//! person chose to ignore) are counted, not logged one by one: they were
//! most of the audit log, each line written and synced to disk on the
//! window's thread, pushing real events out of the capped log. Instead,
//! one line per reason each hour, and when Sauron stops:
//! `ignored_connections: [ignored: 42-CRC telemetry] 37 connections in the last 60 min`.
//! Their closing is not counted (each one closes once).

use sauron::{audit::AuditLogger, face::session::since_boot};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// How often the counts are written out.
pub(in crate::app) const SUMMARY_EVERY: Duration = Duration::from_secs(60 * 60);
/// How soon a write that failed (a full disk) is tried again; the counts
/// are kept meanwhile.
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);
/// The audit event of a summary. Starting with `ignored_`, it stays out of
/// bug reports like the per-connection lines did.
pub(in crate::app) const SUMMARY_EVENT: &str = "ignored_connections";
/// The shutdown hook that writes what's left however Sauron stops: from
/// outside (the session ending, `pkill`), Ctrl+C, a panic. A quit writes
/// them first, leaving the hook nothing to do.
const STOP_HOOK: &str = "ignored-connections";

/// Ignored connections since the last summary, by reason. Shared with the
/// shutdown hook, which runs on its own thread.
#[derive(Clone, Default)]
pub(in crate::app) struct IgnoredTally(Arc<Mutex<Counts>>);

/// Times are since boot, counting time suspended, so "the last 60 min"
/// stays true across a night asleep.
#[derive(Default)]
struct Counts {
    by_reason: BTreeMap<String, u64>,
    /// When the first connection since the last summary was counted.
    since: Option<Duration>,
    /// When the counts are to be written.
    due_at: Option<Duration>,
    /// The shutdown hook is registered.
    hooked: bool,
}

impl IgnoredTally {
    fn lock(&self) -> MutexGuard<'_, Counts> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Count one connection ignored for `reason`. The first one also makes
    /// sure the counts are written however Sauron stops.
    pub(in crate::app) fn count(&self, reason: &str, audit: &AuditLogger) {
        let first = {
            let mut counts = self.lock();
            *counts.by_reason.entry(reason.to_owned()).or_default() += 1;
            if counts.since.is_none() {
                let now = since_boot();
                counts.since = Some(now);
                counts.due_at = Some(now.saturating_add(SUMMARY_EVERY));
            }
            !std::mem::replace(&mut counts.hooked, true)
        };
        // Tests never register process-wide hooks (another test may run them).
        if first && !cfg!(test) {
            let (tally, audit) = (self.clone(), audit.clone());
            sauron::shutdown::on_exit(STOP_HOOK, move || {
                let _ = tally.write(&audit);
            });
        }
    }

    /// Whether the counts are due to be written (an hour since the first,
    /// or a while after a write that failed).
    pub(in crate::app) fn due(&self) -> bool {
        self.lock().due_at.is_some_and(|at| since_boot() >= at)
    }

    /// Write one line per reason and start counting afresh. What could
    /// not be written is kept, to be tried again.
    pub(in crate::app) fn write(&self, audit: &AuditLogger) -> Result<(), String> {
        self.write_at(audit, since_boot())
    }

    fn write_at(&self, audit: &AuditLogger, now: Duration) -> Result<(), String> {
        let Some((since, counts)) = self.take() else {
            return Ok(());
        };
        let minutes = minutes_between(since, now);
        let mut left = counts.into_iter();
        while let Some((reason, n)) = left.next() {
            if let Err(e) = audit.log_event(SUMMARY_EVENT, &line(&reason, n, minutes)) {
                self.put_back(since, std::iter::once((reason, n)).chain(left), now);
                return Err(e.to_string());
            }
        }
        Ok(())
    }

    /// The counts and when they began, emptied.
    fn take(&self) -> Option<(Duration, BTreeMap<String, u64>)> {
        let mut counts = self.lock();
        counts.due_at = None;
        let since = counts.since.take()?;
        Some((since, std::mem::take(&mut counts.by_reason)))
    }

    /// Return counts a write failed on, added to any counted since, and
    /// try again after [`RETRY_AFTER`].
    fn put_back(&self, since: Duration, rest: impl Iterator<Item = (String, u64)>, now: Duration) {
        let mut counts = self.lock();
        for (reason, n) in rest {
            *counts.by_reason.entry(reason).or_default() += n;
        }
        counts.since = Some(counts.since.map_or(since, |later| later.min(since)));
        counts.due_at = Some(now.saturating_add(RETRY_AFTER));
    }

    /// Pretend the first connection was counted `ago`, for tests.
    #[cfg(test)]
    pub(in crate::app) fn backdate(&self, ago: Duration) {
        let mut counts = self.lock();
        counts.since = counts.since.map(|at| at.saturating_sub(ago));
        counts.due_at = counts.due_at.map(|at| at.saturating_sub(ago));
    }
}

/// Whole minutes, at least one, so a short run doesn't say "0 min".
fn minutes_between(since: Duration, now: Duration) -> u64 {
    now.saturating_sub(since).as_secs().div_ceil(60).max(1)
}

fn line(reason: &str, n: u64, minutes: u64) -> String {
    let noun = if n == 1 { "connection" } else { "connections" };
    format!("[ignored: {reason}] {n} {noun} in the last {minutes} min")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A log in a temp folder, and what it holds.
    fn temp_log(name: &str) -> (AuditLogger, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("sauron-ignored-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (AuditLogger::new(dir.join("audit.log")), dir)
    }

    fn summaries(dir: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("audit.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                l.split_once("] ignored_connections: ")
                    .map(|(_, d)| d.to_owned())
            })
            .collect()
    }

    #[test]
    fn counts_by_reason_into_one_line_each() {
        let (audit, dir) = temp_log("lines");
        let tally = IgnoredTally::default();
        for _ in 0..37 {
            tally.count("42-CRC telemetry", &audit);
        }
        tally.count("School SSH", &audit);
        assert!(!tally.due());
        tally.backdate(SUMMARY_EVERY);
        assert!(tally.due());
        let since = tally.lock().since.unwrap();
        tally.write_at(&audit, since + SUMMARY_EVERY).unwrap();
        assert_eq!(
            summaries(&dir),
            [
                "[ignored: 42-CRC telemetry] 37 connections in the last 60 min",
                "[ignored: School SSH] 1 connection in the last 60 min",
            ]
        );
        // Counting starts afresh; nothing new, nothing to write.
        assert!(!tally.due());
        tally.write(&audit).unwrap();
        assert_eq!(summaries(&dir).len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn counts_a_write_failed_on_are_kept_and_tried_again() {
        // No folder to write in: every write fails.
        let broken = AuditLogger::new(std::path::PathBuf::from("audit.log"));
        let tally = IgnoredTally::default();
        tally.count("42-CRC telemetry", &broken);
        tally.count("42-CRC telemetry", &broken);
        tally.backdate(SUMMARY_EVERY);
        let since = tally.lock().since.unwrap();
        let failed_at = since + SUMMARY_EVERY;
        assert!(tally.write_at(&broken, failed_at).is_err());
        // Kept, with one more counted meanwhile, and not retried at once.
        tally.count("42-CRC telemetry", &broken);
        assert_eq!(tally.lock().due_at, Some(failed_at + RETRY_AFTER));
        let (audit, dir) = temp_log("retry");
        tally.write_at(&audit, failed_at + RETRY_AFTER).unwrap();
        assert_eq!(
            summaries(&dir),
            ["[ignored: 42-CRC telemetry] 3 connections in the last 65 min"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn minutes_count_whole_and_at_least_one() {
        let at = Duration::from_secs(1000);
        assert_eq!(minutes_between(at, at), 1);
        assert_eq!(minutes_between(at, at + Duration::from_secs(61)), 2);
        // A clock that went backwards says one minute, not nonsense.
        assert_eq!(minutes_between(at, Duration::ZERO), 1);
    }
}
