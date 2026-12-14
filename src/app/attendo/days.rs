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

/// Fold a report's completed days into `days`, field by field: the newest
/// reading of a field wins, and a field a reading doesn't have (hours not
/// shown, say) keeps what was saved. Rows with neither carry nothing.
pub fn merge(days: &mut SavedDays, report: &Report) -> bool {
    let mut changed = false;
    for day in &report.history {
        if day.date >= report.as_of || (day.seconds.is_none() && day.counted.is_none()) {
            continue;
        }
        let old = days.get(&day.date).copied().unwrap_or_default();
        let saved = Saved {
            seconds: day.seconds.or(old.seconds),
            counted: day.counted.or(old.counted),
        };
        if days.insert(day.date, saved) != Some(saved) {
            changed = true;
        }
    }
    changed | prune(days, report.as_of)
}

/// Drop days older than `KEEP_DAYS` before `today`.
fn prune(days: &mut SavedDays, today: NaiveDate) -> bool {
    let Some(cutoff) = today.checked_sub_signed(chrono::Duration::days(KEEP_DAYS)) else {
        return false;
    };
    let before = days.len();
    days.retain(|date, _| *date >= cutoff);
    days.len() != before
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

/// The saved days. A missing file is none yet; a file that can't be read
/// (foreign, too open, oversized, an I/O error) is an error, so it is never
/// replaced by a file holding only what the portal still shows.
pub fn load(root: &Path) -> std::io::Result<SavedDays> {
    use std::io::{Error, ErrorKind};
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(FILE))
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(SavedDays::new()),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    let owner = root.metadata()?.uid();
    if !meta.is_file() || meta.uid() != owner || meta.mode() & 0o077 != 0 || meta.len() > LIMIT {
        return Err(Error::new(ErrorKind::InvalidData, "not a private day file"));
    }
    let mut text = String::new();
    file.take(LIMIT).read_to_string(&mut text)?;
    let mut days = parse(&text);
    prune(&mut days, chrono::Local::now().date_naive());
    Ok(days)
}

/// Remove every saved day (Disconnect, when asked to erase them).
pub fn erase(root: &Path) -> std::io::Result<()> {
    match fs::remove_file(root.join(FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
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
pub fn store(root: &Path, report: &Report) -> std::io::Result<()> {
    let mut days = load(root)?;
    if merge(&mut days, report) {
        save(root, &days)?;
    }
    Ok(())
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
        assert_eq!(load(&dir).unwrap(), days);
        erase(&dir).unwrap();
        assert!(load(&dir).unwrap().is_empty());
        erase(&dir).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_partial_reading_keeps_what_was_saved() {
        let mut days = SavedDays::new();
        let full = Report::parse_for_test(
            "2026-12-09 2026-12-15 0 0 -1 -1 1 0 -1 -1 -1 -1 -1 -1 -1\n2026-12-13\n2026-12-12 10800 1 ? ? —",
        )
        .unwrap();
        merge(&mut days, &full);
        // The same day, read again with only its counted flag.
        let partial = Report::parse_for_test(
            "2026-12-09 2026-12-15 0 0 -1 -1 1 0 -1 -1 -1 -1 -1 -1 -1\n2026-12-13\n2026-12-12 -1 1 ? ? —",
        )
        .unwrap();
        assert!(!merge(&mut days, &partial), "nothing new");
        let day = days[&NaiveDate::from_ymd_opt(2026, 12, 12).unwrap()];
        assert_eq!(day.seconds, Some(10800));
        assert_eq!(day.counted, Some(true));
    }

    #[test]
    fn an_unreadable_file_is_never_replaced() {
        let dir = std::env::temp_dir().join(format!("sauron-days-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // Restored from a backup with the wrong mode: readable by others.
        fs::write(dir.join(FILE), "2026-12-01 3600 1\n").unwrap();
        fs::set_permissions(
            dir.join(FILE),
            std::os::unix::fs::PermissionsExt::from_mode(0o644),
        )
        .unwrap();
        assert!(load(&dir).is_err());
        let r = Report::parse_for_test(
            "2026-12-09 2026-12-15 0 0 -1 -1 1 0 -1 -1 -1 -1 -1 -1 -1\n2026-12-13\n2026-12-12 10800 1 ? ? —",
        )
        .unwrap();
        assert!(store(&dir, &r).is_err());
        assert_eq!(
            fs::read_to_string(dir.join(FILE)).unwrap(),
            "2026-12-01 3600 1\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
