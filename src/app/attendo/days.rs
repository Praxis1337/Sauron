//! Completed days Attendo reported, kept in a private local file so Log time
//! keeps them after a disconnect and past the portal's 14-day history.
//! One line per date: `YYYY-MM-DD <seconds|-1> <counted 1|0|?>`.
use super::Report;
use chrono::NaiveDate;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const FILE: &str = "attendo-days.tsv";
const LIMIT: u64 = 64 * 1024;
/// Days older than this (from the newest reading) are dropped on save.
const KEEP_DAYS: i64 = 400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub seconds: Option<u64>,
    pub counted: Option<bool>,
}

pub type SavedDays = BTreeMap<NaiveDate, Saved>;

/// Fold a report's completed days into `days`. The newest reading for a date
/// wins. Rows with neither hours nor a counted flag carry nothing to keep.
pub fn merge(days: &mut SavedDays, report: &Report) -> bool {
    let mut changed = false;
    for day in &report.history {
        if day.date >= report.as_of || (day.seconds.is_none() && day.counted.is_none()) {
            continue;
        }
        let saved = Saved {
            seconds: day.seconds,
            counted: day.counted,
        };
        if days.insert(day.date, saved) != Some(saved) {
            changed = true;
        }
    }
    if let Some(cutoff) = report
        .as_of
        .checked_sub_signed(chrono::Duration::days(KEEP_DAYS))
    {
        let before = days.len();
        days.retain(|date, _| *date >= cutoff);
        changed |= days.len() != before;
    }
    changed
}

fn parse(text: &str) -> SavedDays {
    let mut days = SavedDays::new();
    for line in text.lines() {
        let mut parts = line.split_ascii_whitespace();
        let (Some(date), Some(secs), Some(flag), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(date) = date.parse::<NaiveDate>() else {
            continue;
        };
        let seconds = match secs {
            "-1" => None,
            s => match s.parse::<u64>() {
                Ok(v) if v <= 86400 => Some(v),
                _ => continue,
            },
        };
        let counted = match flag {
            "1" => Some(true),
            "0" => Some(false),
            "?" => None,
            _ => continue,
        };
        days.insert(date, Saved { seconds, counted });
    }
    days
}

fn render(days: &SavedDays) -> String {
    let mut out = String::new();
    for (date, day) in days {
        let secs = day.seconds.map_or_else(|| "-1".into(), |s| s.to_string());
        let flag = match day.counted {
            Some(true) => "1",
            Some(false) => "0",
            None => "?",
        };
        out.push_str(&format!("{date} {secs} {flag}\n"));
    }
    out
}

/// A missing, foreign or oversized file reads as no saved days.
pub fn load(root: &Path) -> SavedDays {
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(FILE))
    else {
        return SavedDays::new();
    };
    let Ok(meta) = file.metadata() else {
        return SavedDays::new();
    };
    let owner = root.metadata().map(|m| m.uid()).ok();
    if !meta.is_file()
        || Some(meta.uid()) != owner
        || meta.mode() & 0o077 != 0
        || meta.len() > LIMIT
    {
        return SavedDays::new();
    }
    let mut text = String::new();
    if file.take(LIMIT).read_to_string(&mut text).is_err() {
        return SavedDays::new();
    }
    parse(&text)
}

pub fn save(root: &Path, days: &SavedDays) -> std::io::Result<()> {
    let temp = root.join("attendo-days.tmp");
    let _ = fs::remove_file(&temp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = file
        .write_all(render(days).as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&temp, root.join(FILE)));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// Merge a fresh report into the file. Called off the UI thread.
pub fn store(root: &Path, report: &Report) {
    let mut days = load(root);
    if merge(&mut days, report) {
        let _ = save(root, &days);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_newest_reading_wins() {
        let mut days = SavedDays::new();
        let r = Report::parse_for_test(
            "2026-12-09 2026-12-15 0 0 -1 -1 1 0 -1 -1 -1 -1 -1 -1 -1\n2026-12-13\n2026-12-12 18000 1 0 0 —\n2026-12-11 7200 0 ? ? —\n2026-12-10 -1 ? ? ? Lunch",
        )
        .unwrap();
        assert!(merge(&mut days, &r));
        assert!(!merge(&mut days, &r), "same report changes nothing");
        assert_eq!(days.len(), 2, "the row without hours or status is skipped");
        let text = render(&days);
        assert_eq!(text, "2026-12-11 7200 0\n2026-12-12 18000 1\n");
        assert_eq!(parse(&text), days);
        assert_eq!(
            parse("junk\n2026-12-01 99999 1\n2026-12-02 60 x\n").len(),
            0
        );
    }

    #[test]
    fn save_and_load_private_file() {
        let dir = std::env::temp_dir().join(format!("sauron-days-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut days = SavedDays::new();
        days.insert(
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            Saved {
                seconds: Some(3600),
                counted: Some(true),
            },
        );
        save(&dir, &days).unwrap();
        let meta = fs::metadata(dir.join(FILE)).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o600);
        assert_eq!(load(&dir), days);
        let _ = fs::remove_dir_all(&dir);
    }
}
