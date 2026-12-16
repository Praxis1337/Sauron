//! The Attendo summary: the period's hours, today's reading and the recent
//! days, as profile.py prints them, and the parser that reads that text.
use chrono::{Datelike, Local, NaiveDate, NaiveTime};

/// Longest summary accepted, from the helper or from the saved file.
pub(super) const SUMMARY_LIMIT: u64 = 4096;
/// The most seconds one day can hold.
pub(super) const DAY_SECS: u64 = 86_400;
/// The most seconds one week can hold.
const WEEK_SECS: u64 = 604_800;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub date: NaiveDate,
    pub seconds: Option<u64>,
    pub counted: Option<bool>,
    pub sponsored: Option<bool>,
    pub can_count: Option<bool>,
    pub meals: Option<String>,
}

impl Day {
    pub fn can_review(&self) -> bool {
        self.counted == Some(false) && self.can_count == Some(true)
    }

    pub fn status(&self) -> &'static str {
        match self.counted {
            Some(true) => "Counted",
            Some(false) if self.can_review() => "Can count",
            Some(false) => "Uncounted",
            None => "Unknown",
        }
    }

    pub fn sponsorship(&self) -> &'static str {
        match self.sponsored {
            Some(true) => "Sponsored",
            Some(false) => "Not sponsored",
            None => "Unreported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub total: u64,
    /// The portal's goal for a period, when it shows one.
    pub target: Option<u64>,
    pub previous: Option<u64>,
    pub today: Option<u64>,
    pub estimate: bool,
    // When this same-day reading was first observed, for live local increments.
    pub(super) today_at: i64,
    pub counted: usize,
    pub daily: [Option<u64>; 7],
    /// The `as_of` day's own row in the period, once the portal publishes
    /// it: its hours are then part of `total`.
    pub today_row: TodayRow,
    pub as_of: NaiveDate,
    pub history: Vec<Day>,
    pub updated: NaiveTime,
    /// Whether this reading was saved on the computer (the snapshot and the
    /// day file). When it wasn't, the last saved ones are kept as they were.
    pub stored: bool,
}

/// What the portal said about the report's own day (`as_of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodayRow {
    /// A summary saved before this was sent.
    Unknown,
    /// No row yet: the day's hours aren't in the period's total.
    Absent,
    /// The day's row: its hours are in the total; `counted` says whether
    /// the day counts as one of the period's seven.
    Row {
        seconds: Option<u64>,
        counted: Option<bool>,
    },
}

impl Report {
    /// Reads the format documented at the top of profile.py; change both
    /// together.
    pub(super) fn parse(line: &str) -> Option<Self> {
        if line.len() as u64 > SUMMARY_LIMIT {
            return None;
        }
        let mut lines = line.lines();
        let mut parts = lines.next()?.split_ascii_whitespace();
        let start = parts.next()?.parse::<NaiveDate>().ok()?;
        let end = parts.next()?.parse::<NaiveDate>().ok()?;
        if end < start {
            return None;
        }
        fn number(s: &str, max: u64) -> Option<u64> {
            s.parse().ok().filter(|v| *v <= max)
        }
        fn optional(s: &str, max: u64) -> Option<Option<u64>> {
            if s == "-1" {
                Some(None)
            } else {
                Some(Some(number(s, max)?))
            }
        }
        let total = number(parts.next()?, WEEK_SECS)?;
        // The profile helper sends zero when the portal omits its target:
        // then the person's own goal applies, not one made up for Attendo.
        let target = Some(number(parts.next()?, WEEK_SECS)?).filter(|&t| t > 0);
        let previous = optional(parts.next()?, WEEK_SECS)?;
        let today = optional(parts.next()?, DAY_SECS)?;
        let estimate = number(parts.next()?, 1)? == 1;
        let counted = number(parts.next()?, 7)? as usize;
        let mut daily = [None; 7];
        for day in &mut daily {
            *day = optional(parts.next()?, DAY_SECS)?;
        }
        fn flag(value: &str) -> Option<Option<bool>> {
            match value {
                "?" => Some(None),
                "0" => Some(Some(false)),
                "1" => Some(Some(true)),
                _ => None,
            }
        }
        let today_row = match (parts.next(), parts.next()) {
            (None, _) => TodayRow::Unknown,
            (Some("-"), Some("?")) => TodayRow::Absent,
            (Some(seconds), Some(counted)) => TodayRow::Row {
                seconds: optional(seconds, DAY_SECS)?,
                counted: flag(counted)?,
            },
            (Some(_), None) => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        let as_of: NaiveDate = lines.next()?.parse().ok()?;
        let mut history = Vec::new();
        for line in lines {
            let mut row = line.splitn(6, ' ');
            let date = row.next()?.parse::<NaiveDate>().ok()?;
            if !(1..=i64::from(as_of.day0().max(14))).contains(&(as_of - date).num_days())
                || history.iter().any(|day: &Day| day.date == date)
            {
                return None;
            }
            let seconds = optional(row.next()?, DAY_SECS)?;
            let counted = flag(row.next()?)?;
            let sponsored = flag(row.next()?)?;
            let can_count = flag(row.next()?)?;
            let meals = row.next()?;
            if meals.is_empty() || meals.len() > 100 || meals.chars().any(char::is_control) {
                return None;
            }
            history.push(Day {
                date,
                seconds,
                counted,
                sponsored,
                can_count,
                meals: (meals != "—").then(|| meals.to_owned()),
            });
        }
        Some(Self {
            as_of,
            history,
            start,
            end,
            total,
            target,
            previous,
            today,
            estimate,
            today_at: Local::now().timestamp(),
            counted,
            daily,
            today_row,
            updated: Local::now().time(),
            stored: true,
        })
    }
    pub fn day(&self, date: NaiveDate) -> Option<&Day> {
        self.history.iter().find(|day| day.date == date)
    }
}

/// A real-shaped summary for tests: a period with four counted days.
#[cfg(test)]
pub(super) const SAMPLE: &str =
    "2026-12-09 2026-12-15 71100 108000 115200 13320 1 4 19800 21600 13500 16200 0 0 0\n2026-12-13";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_s_own_row_is_read_and_older_summaries_still_load() {
        let head = "2026-12-09 2026-12-13 0 0 -1 -1 1 0 -1 -1 -1 -1 -1 -1 -1";
        let row = |extra: &str| Report::parse(&format!("{head}{extra}\n2026-12-14"));
        assert_eq!(row("").unwrap().today_row, TodayRow::Unknown);
        assert_eq!(row(" - ?").unwrap().today_row, TodayRow::Absent);
        assert_eq!(
            row(" 10800 1").unwrap().today_row,
            TodayRow::Row {
                seconds: Some(10800),
                counted: Some(true)
            }
        );
        assert_eq!(
            row(" -1 0").unwrap().today_row,
            TodayRow::Row {
                seconds: None,
                counted: Some(false)
            }
        );
        for bad in [" 10800", " - 1", " 99999 1", " 3600 x", " 3600 1 extra"] {
            assert!(row(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn reported_hours_stay_separate_from_today_and_local_time() {
        let r = Report::parse(SAMPLE).unwrap();
        assert_eq!(r.total, 71100);
        assert_eq!(r.today, Some(13320));
        assert!(r.estimate);
        assert_eq!(r.previous, Some(115200));
        assert_eq!(r.target, Some(108000));
        // No target on the portal: none from Attendo, so the person's own
        // goal applies.
        let missing = Report::parse(&SAMPLE.replace("108000", "0")).unwrap();
        assert_eq!(missing.target, None);
    }
    #[test]
    fn rejects_inconsistent_or_malformed_responses() {
        for bad in [
            SAMPLE.replace("2026-12-15", "2026-12-01"),
            SAMPLE.replace(" 4 ", " 8 "),
            SAMPLE.replace("71100", "nan"),
            SAMPLE.replace("19800", "86401"),
            format!("{SAMPLE} extra"),
            "login".into(),
        ] {
            assert!(Report::parse(&bad).is_none());
        }
    }
    #[test]
    fn day_status_requires_an_explicit_offer_and_a_completed_day() {
        let line = "2026-12-12 0 0 1 1 Lunch · Dinner";
        let data = format!("{SAMPLE}\n{line}");
        let r = Report::parse(&data).unwrap();
        let day = r.day(r.as_of.pred_opt().unwrap()).unwrap();
        assert_eq!(day.sponsorship(), "Sponsored");
        assert_eq!(day.meals.as_deref(), Some("Lunch · Dinner"));
        assert!(day.can_review());
        assert_eq!(day.seconds, Some(0));
        assert_eq!(r.counted, 4);
        for flags in ["1 1 1", "0 ? ?", "0 1 0"] {
            let r = Report::parse(&data.replace("0 1 1 Lunch", &format!("{flags} Lunch"))).unwrap();
            assert!(!r.history[0].can_review());
        }
        for bad in [
            format!("{data}\n{line}"),
            data.replace("12-12", "12-13"),
            data.replace("12-12", "11-28"),
            data.replace("12-12", "11-12"),
            data.replace("1 Lunch", "3 Lunch"),
        ] {
            assert!(Report::parse(&bad).is_none());
        }
    }
}
