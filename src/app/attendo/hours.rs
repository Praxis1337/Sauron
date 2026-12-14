//! Calendar totals shared by Home, Log time and the desktop clock.
//! The watcher and its lock intervals always remain local to Sauron.
use super::{App, Report, SavedDays, TodayRow};
use chrono::{Datelike, NaiveDate};
use sauron::logtime::{DayStatus, SegmentKind, Snapshot, WeekSlot, WeekView};

#[derive(Clone, Copy, Default)]
pub(in crate::app) struct Hours {
    pub days: [u64; 31],
    pub imported: [bool; 31],
    /// Past days Attendo explicitly marked `counted == Some(false)`.
    pub uncounted: [bool; 31],
    pub month: u64,
    pub week: WeekView,
    /// Calendar date represented by each slot in `week.slots`.
    pub slot_dates: [NaiveDate; 7],
    /// Days-ago (`0..=30`) for each past/today slot in `week.slots`, or `None`
    /// for upcoming days (or dates older than 30 days).
    pub slot_ago: [Option<u8>; 7],
    /// Effective first weekday (`0` = Mon .. `6` = Sun) shown by `week`.
    pub week_start: u8,
    /// When following Attendo: the period's first counted day and the day
    /// its last bar falls on.
    pub period_range: Option<(NaiveDate, NaiveDate)>,
    /// When following Attendo on Log time: the period before, as days ago
    /// of its counted days, oldest first (`None` where it reaches past the
    /// days kept here).
    pub previous: Option<[Option<u8>; 7]>,
    /// When following Attendo: the period's days Attendo didn't count, and
    /// their hours. They aren't bars, but their hours are in the total.
    pub not_counted: (u8, u64),
}

/// The hours of `date`'s own row already inside `report.total`: the portal
/// adds a day's hours to the period's total once it publishes the day's row,
/// counted or not.
fn in_total_on(report: &Report, date: NaiveDate) -> Option<u64> {
    if report.as_of != date {
        return None;
    }
    match report.today_row {
        TodayRow::Row { seconds, .. } => Some(seconds.unwrap_or(0)),
        TodayRow::Absent => None,
        TodayRow::Unknown => finalized_guess(report),
    }
}

/// Whether `report.as_of`'s own row counts it as one of the period's days:
/// `None` while the portal hasn't published the row.
fn counted_on_as_of(report: &Report) -> Option<bool> {
    match report.today_row {
        TodayRow::Row { counted, .. } => Some(counted == Some(true)),
        TodayRow::Absent => None,
        TodayRow::Unknown => finalized_guess(report).map(|_| true),
    }
}

/// For summaries saved before the portal's row for the day was sent: the
/// day's seconds, when the counted days before it plus one make Attendo's
/// count and its last counted reading is the day's.
fn finalized_guess(report: &Report) -> Option<u64> {
    let day = report.as_of;
    if report.counted == 0 || (day - report.start).num_days() > i64::from(day.day0().max(14)) {
        return None;
    }
    let past_counted = report
        .history
        .iter()
        .filter(|d| report.start <= d.date && d.date < day && d.counted == Some(true))
        .count();
    if past_counted + 1 != report.counted {
        return None;
    }
    report
        .today
        .filter(|&t| !report.estimate && report.daily[report.counted - 1] == Some(t))
}

/// What Attendo recorded for a past date: whether it counted, and its hours
/// if the row has them. `None`: no row (a day not there, or not published).
type Recorded = Option<(bool, Option<u64>)>;

/// The report's own row for a date before `as_of`.
fn recorded(report: &Report, date: NaiveDate) -> Recorded {
    report
        .day(date)
        .filter(|d| d.seconds.is_some() || d.counted.is_some())
        .map(|d| (d.counted == Some(true), d.seconds))
}

/// The 7 bars of an Attendo period, laid out the way Attendo counts it.
struct PeriodWeek {
    week: WeekView,
    slot_dates: [NaiveDate; 7],
    slot_ago: [Option<u8>; 7],
    /// First day of the period and the day its 7th bar falls on.
    range: (NaiveDate, NaiveDate),
    /// The period's days Attendo didn't count, and their hours (in the total).
    not_counted: (u8, u64),
}

/// How far back a period's days are looked up.
const PERIOD_LOOKBACK_DAYS: i64 = 62;

/// An Attendo period is 7 *counted* days, not a calendar week. A day counts
/// when Attendo marks it counted; a day you weren't there has no row. Every
/// day's hours count toward the period's total and goal, counted or not, so
/// a period can span any number of calendar days.
///
/// The bars are the period's counted days in order, then today, then the
/// days still to count: today's bar is the period's day `counted + 1`, so on
/// the 7th counted day it is the last bar. Days that didn't count add their
/// hours to the total and are reported in `not_counted`.
///
/// A day after the report (Attendo hasn't published it yet) with local time
/// stands in as a counted day until the next refresh says otherwise.
fn period_week(
    report: &Report,
    today: NaiveDate,
    days: &[u64; 31],
    today_tracked: bool,
    attendo: impl Fn(NaiveDate) -> Recorded,
) -> PeriodWeek {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        /// Counted by Attendo: a bar, its hours in `report.total`.
        Counted,
        /// Recorded but not counted: no bar, its hours in `report.total`.
        NotCounted,
        /// After the report: a bar, its hours local, not in the total.
        Pending,
    }
    struct Entry {
        date: NaiveDate,
        secs: Option<u64>,
        kind: Kind,
        /// Whether `date` is the day's real date, not a stand-in.
        dated: bool,
    }
    let one_day = chrono::Duration::days(1);
    let ago_of = |date: NaiveDate| {
        u8::try_from((today - date).num_days())
            .ok()
            .filter(|a| (1..=30).contains(a))
    };
    let local = |date: NaiveDate| ago_of(date).map_or(0, |a| days[usize::from(a)]);

    let mut past = Vec::new();
    let mut date = report
        .start
        .max(today - chrono::Duration::days(PERIOD_LOOKBACK_DAYS));
    while date < today {
        let entry = |kind, secs| Entry {
            date,
            secs,
            kind,
            dated: true,
        };
        let pending = Some(local(date))
            .filter(|&s| s > 0)
            .map(|s| entry(Kind::Pending, Some(s)));
        let found = if date < report.as_of {
            attendo(date).map(|(counted, secs)| {
                entry(
                    if counted {
                        Kind::Counted
                    } else {
                        Kind::NotCounted
                    },
                    secs,
                )
            })
        } else if date == report.as_of {
            match counted_on_as_of(report) {
                Some(counted) => Some(entry(
                    if counted {
                        Kind::Counted
                    } else {
                        Kind::NotCounted
                    },
                    in_total_on(report, date),
                )),
                None => pending,
            }
        } else {
            pending
        };
        past.extend(found);
        date += one_day;
    }

    // Attendo's count is the truth for the days it published: drop counted
    // dates beyond it (oldest first) and, should the history miss some, put
    // stand-ins first.
    let published = |e: &Entry| e.kind == Kind::Counted;
    let past_counted = report
        .counted
        .saturating_sub(usize::from(
            report.as_of == today && counted_on_as_of(report) == Some(true),
        ))
        .min(7);
    let mut extra = past
        .iter()
        .filter(|e| published(e))
        .count()
        .saturating_sub(past_counted);
    past.retain(|e| {
        let drop = published(e) && extra > 0;
        extra -= usize::from(drop);
        !drop
    });
    let missing = past_counted - past.iter().filter(|e| published(e)).count();
    let first = past.first().map_or(today, |e| e.date);
    let stand_ins = (0..missing).map(|i| Entry {
        date: first - chrono::Duration::days((missing - i) as i64),
        secs: None,
        kind: Kind::Counted,
        dated: false,
    });
    let mut past: Vec<Entry> = stand_ins.chain(past).collect();
    // Counted days take the day's own reading, else Attendo's period list,
    // else local time.
    for (nth, entry) in past.iter_mut().filter(|e| published(e)).enumerate() {
        entry.secs = entry
            .secs
            .filter(|_| entry.dated)
            .or(report.daily[nth])
            .or(Some(local(entry.date)));
    }

    // Seven counted days close a period: the next day starts a new one.
    let bar = |e: &Entry| e.kind != Kind::NotCounted;
    let mut bars = 0;
    let mut cut = 0;
    for (i, entry) in past.iter().enumerate() {
        if bar(entry) {
            bars += 1;
            if bars % 7 == 0 {
                cut = i + 1;
            }
        }
    }
    let closed = cut > 0;
    let current = &past[cut..];

    let mut slots = [WeekSlot::default(); 7];
    let mut slot_dates = [today; 7];
    let mut slot_ago = [None; 7];
    let mut today_idx = 0;
    for entry in current.iter().filter(|e| bar(e)) {
        slots[today_idx] = WeekSlot {
            weekday: entry.date.weekday().num_days_from_monday() as u8,
            active_secs: entry.secs.unwrap_or(0),
            status: DayStatus::Counted,
        };
        slot_dates[today_idx] = entry.date;
        slot_ago[today_idx] = ago_of(entry.date).filter(|_| entry.dated);
        today_idx += 1;
    }
    slots[today_idx] = WeekSlot {
        weekday: today.weekday().num_days_from_monday() as u8,
        active_secs: days[0],
        status: DayStatus::Today,
    };
    slot_dates[today_idx] = today;
    slot_ago[today_idx] = Some(0);
    for i in (today_idx + 1)..7 {
        let date = today + chrono::Duration::days((i - today_idx) as i64);
        slots[i] = WeekSlot {
            weekday: date.weekday().num_days_from_monday() as u8,
            active_secs: 0,
            status: DayStatus::Upcoming,
        };
        slot_dates[i] = date;
    }

    let secs_of = |kind| -> u64 {
        current
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.secs.unwrap_or(0))
            .sum()
    };
    let not_counted = current
        .iter()
        .filter(|e| e.kind == Kind::NotCounted)
        .count();
    // Attendo's own total for the days it published (counted or not), then
    // local time for the days it hasn't yet, then today. A period that
    // closed since the report is counted from its days.
    let total_secs = if closed {
        current.iter().map(|e| e.secs.unwrap_or(0)).sum::<u64>()
    } else {
        report
            .total
            .saturating_sub(in_total_on(report, today).unwrap_or(0))
            + secs_of(Kind::Pending)
    } + days[0];
    let tracked_days = (today_idx + not_counted + usize::from(today_tracked || days[0] > 0)) as u64;
    let first = current.first().map_or(today, |e| e.date);
    PeriodWeek {
        week: WeekView {
            slots,
            total_secs,
            avg_secs: total_secs / tracked_days.max(1),
            has_untracked_past: false,
        },
        slot_dates,
        slot_ago,
        range: (first, slot_dates[6]),
        not_counted: (not_counted.min(255) as u8, secs_of(Kind::NotCounted)),
    }
}

/// Today's confirmed Attendo reading plus local activity since it was taken.
/// Attendo's estimate is never used: it isn't accurate.
fn confirmed_today(snap: &Snapshot, report: &Report, today: NaiveDate) -> Option<u64> {
    let recorded = report
        .today
        .filter(|_| report.as_of == today && !report.estimate)?;
    let since: u64 = snap
        .today_segments
        .iter()
        .filter(|s| s.kind == SegmentKind::InUse && s.end > report.today_at)
        .map(|s| (s.end - s.start.max(report.today_at)) as u64)
        .sum();
    Some((recorded + since).min(86400))
}

fn calendar_slot_dates(today: NaiveDate, week: &WeekView) -> ([NaiveDate; 7], [Option<u8>; 7]) {
    let today_idx = week
        .slots
        .iter()
        .position(|s| s.status == DayStatus::Today)
        .unwrap_or(0);
    let slot_dates =
        std::array::from_fn(|i| today + chrono::Duration::days(i as i64 - today_idx as i64));
    let slot_ago = std::array::from_fn(|i| (i <= today_idx).then(|| (today_idx - i) as u8));
    (slot_dates, slot_ago)
}

impl Hours {
    #[cfg(test)]
    fn resolve(snap: &Snapshot, today: NaiveDate, start: u8, report: Option<&Report>) -> Self {
        Self::resolve_as(snap, today, start, report, true)
    }

    /// Whether `week` represents an Attendo period spanning more than 7
    /// calendar days.
    pub fn extended_period(&self) -> bool {
        self.period_range
            .is_some_and(|(s, e)| (e - s).num_days() >= 7)
    }

    /// Whether uncounted/empty days were skipped between slots in `week`.
    pub fn has_skipped_days(&self) -> bool {
        (self.slot_dates[6] - self.slot_dates[0]).num_days() != 6
    }

    /// Map `self.uncounted` onto the 7 slots of `self.week`.
    pub fn week_uncounted(&self) -> [bool; 7] {
        std::array::from_fn(|i| {
            self.slot_ago[i].is_some_and(|ago| self.uncounted[usize::from(ago)])
        })
    }

    /// Clickable days-ago for desktop clock overview slots (matching
    /// `Sample::days_ago` semantics).
    pub fn clock_slot_ago(&self) -> [Option<u8>; 7] {
        std::array::from_fn(|i| {
            let slot = self.week.slots[i];
            let ago = self.slot_ago[i]?;
            (matches!(slot.status, DayStatus::Today | DayStatus::Counted)
                || self.uncounted[usize::from(ago)])
            .then_some(ago)
        })
    }

    /// The Log time page. Past days use the saved Attendo readings: a
    /// counted day shows Attendo's number, any other day the higher of
    /// Attendo and local. A day Attendo didn't count (`uncounted`) still adds
    /// its hours: Attendo counts every day's hours toward the goal.
    ///
    /// `follow`: the bars are Attendo's current period (see `period_week`).
    /// Otherwise they are the calendar week from `start`.
    pub(in crate::app) fn resolve_log(
        snap: &Snapshot,
        today: NaiveDate,
        start: u8,
        report: Option<&Report>,
        saved: &SavedDays,
        follow: bool,
    ) -> Self {
        let start = start % 7;
        let mut days: [u64; 31] = std::array::from_fn(|i| snap.timelines[i].active_secs);
        days[0] = snap.today_secs.max(snap.trailing_7_days[0].0);
        let local = days;
        let mut imported = [false; 31];
        let mut uncounted = [false; 31];
        let mut tracked: [bool; 31] =
            std::array::from_fn(|i| snap.trailing_7_days.get(i).is_some_and(|d| d.1));
        for ago in 1..=30usize {
            let date = today - chrono::Duration::days(ago as i64);
            let Some(day) = saved.get(&date) else {
                continue;
            };
            match (day.counted, day.seconds) {
                (Some(true), Some(secs)) => {
                    days[ago] = secs;
                    imported[ago] = true;
                    tracked[ago] = true;
                }
                (Some(false), secs) => {
                    uncounted[ago] = true;
                    if let Some(secs) = secs.filter(|&s| s > local[ago]) {
                        days[ago] = secs;
                        imported[ago] = true;
                    }
                    tracked[ago] |= days[ago] > 0;
                }
                (_, Some(secs)) if secs > local[ago] => {
                    days[ago] = secs;
                    imported[ago] = true;
                    tracked[ago] = true;
                }
                _ => {}
            }
        }
        if let Some(total) = report
            .and_then(|r| confirmed_today(snap, r, today))
            .filter(|&t| t > days[0])
        {
            days[0] = total;
            imported[0] = true;
        }
        let mut month = snap.month_secs;
        for i in 0..(today.day() as usize).min(31) {
            month = month.saturating_sub(local[i]) + days[i];
        }
        let week_days = std::array::from_fn(|i| (days[i], tracked[i] || days[i] > 0));
        if let Some(report) = report.filter(|r| follow && r.start <= today && r.as_of <= today) {
            let attendo = |date: NaiveDate| match saved.get(&date) {
                Some(day) if day.seconds.is_some() || day.counted.is_some() => {
                    Some((day.counted == Some(true), day.seconds))
                }
                _ => recorded(report, date),
            };
            let period = period_week(report, today, &days, tracked[0], attendo);
            // The period before: the 7 counted days before this one began.
            let mut previous = Vec::new();
            let mut ago = (today - period.range.0).num_days() + 1;
            while previous.len() < 7 && ago <= 30 {
                if attendo(today - chrono::Duration::days(ago)).is_some_and(|(c, _)| c) {
                    previous.push(Some(ago as u8));
                }
                ago += 1;
            }
            previous.resize(7, None);
            previous.reverse();
            return Self {
                days,
                imported,
                uncounted,
                month,
                week: period.week,
                slot_dates: period.slot_dates,
                slot_ago: period.slot_ago,
                week_start: period.week.slots[0].weekday,
                period_range: Some(period.range),
                previous: previous.try_into().ok(),
                not_counted: period.not_counted,
            };
        }
        let week = WeekView::from_days(snap.today_weekday, start, week_days);
        let (slot_dates, slot_ago) = calendar_slot_dates(today, &week);
        Self {
            days,
            imported,
            uncounted,
            month,
            week,
            slot_dates,
            slot_ago,
            week_start: start,
            period_range: None,
            previous: None,
            not_counted: (0, 0),
        }
    }

    /// `follow`: the bars are Attendo's current period (see `period_week`),
    /// which leaves out the days it didn't count.
    fn resolve_as(
        snap: &Snapshot,
        today: NaiveDate,
        start: u8,
        report: Option<&Report>,
        follow: bool,
    ) -> Self {
        let local_start = start % 7;
        let mut days = std::array::from_fn(|i| snap.timelines[i].active_secs);
        let mut week_days = snap.trailing_7_days;
        days[0] = snap.today_secs.max(week_days[0].0);
        let mut month = snap.month_secs;
        let mut imported = [false; 31];
        let mut uncounted = [false; 31];
        let Some(report) = report.filter(|r| r.as_of <= today) else {
            let week = snap.week_for(local_start);
            let (slot_dates, slot_ago) = calendar_slot_dates(today, &week);
            return Self {
                days,
                imported,
                uncounted,
                month,
                week,
                slot_dates,
                slot_ago,
                week_start: local_start,
                period_range: None,
                previous: None,
                not_counted: (0, 0),
            };
        };

        // A portal period may span more than one calendar week. Only dated
        // readings can be placed on the chart. Never distribute a period total.
        // A day Attendo didn't count still has its hours (they count toward
        // the goal); unreported or unknown days keep local Log time.
        for day in &report.history {
            let ago = (today - day.date).num_days();
            if !(1..=30).contains(&ago) {
                continue;
            }
            let i = ago as usize;
            let Some(secs) = day.seconds else {
                continue;
            };
            if i < today.day() as usize {
                month = month.saturating_sub(days[i]) + secs;
            }
            days[i] = secs;
            imported[i] = true;
            uncounted[i] = day.counted == Some(false);
            if let Some(slot) = week_days.get_mut(i) {
                *slot = (secs, true);
            }
        }

        if let Some(total) = confirmed_today(snap, report, today).filter(|&t| t > days[0]) {
            month += total - days[0];
            days[0] = total;
            imported[0] = true;
        }
        week_days[0].0 = days[0];

        if follow && report.start <= today {
            let attendo = |date| recorded(report, date);
            let period = period_week(report, today, &days, week_days[0].1, attendo);
            return Self {
                days,
                imported,
                uncounted,
                month,
                week: period.week,
                slot_dates: period.slot_dates,
                slot_ago: period.slot_ago,
                week_start: period.week.slots[0].weekday,
                period_range: Some(period.range),
                previous: None,
                not_counted: period.not_counted,
            };
        }

        let week = WeekView::from_days(
            today.weekday().num_days_from_monday() as u8,
            local_start,
            week_days,
        );
        let (slot_dates, slot_ago) = calendar_slot_dates(today, &week);
        Self {
            days,
            imported,
            uncounted,
            month,
            week,
            slot_dates,
            slot_ago,
            week_start: local_start,
            period_range: None,
            previous: None,
            not_counted: (0, 0),
        }
    }
}

impl App {
    pub(in crate::app) fn log_hours(&self) -> Hours {
        let account = &self.attendo.view;
        let report = account.report.as_deref().filter(|_| account.linked);
        Hours::resolve_as(
            &self.logtime.snap,
            self.logtime.calendar_date(),
            self.c.week_start,
            report,
            self.c.desktop_clock.follow_attendo,
        )
    }

    /// Hours for the Log time page and the desktop clock (Home keeps
    /// `log_hours`).
    pub(in crate::app) fn log_time_hours(&self) -> Hours {
        let account = &self.attendo.view;
        Hours::resolve_log(
            &self.logtime.snap,
            self.logtime.calendar_date(),
            self.c.week_start,
            account.report.as_deref().filter(|_| account.linked),
            &self.attendo.days,
            self.c.desktop_clock.follow_attendo,
        )
    }

    pub(in crate::app) fn attendo_goal_secs(&self) -> Option<u64> {
        self.attendo
            .view
            .report
            .as_deref()
            .filter(|_| self.attendo.view.linked)
            .and_then(|r| r.target)
    }

    pub(in crate::app) fn weekly_goal_secs(&self) -> u64 {
        self.attendo_goal_secs()
            .unwrap_or_else(|| self.c.desktop_clock.weekly_goal_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sauron::logtime::TimelineSegment;

    fn report_with(
        start: &str,
        end: &str,
        total: u64,
        counted: usize,
        daily: [u64; 7],
        rows: &str,
    ) -> Report {
        Report::parse(&format!(
            "{start} {end} {total} 108000 115200 13320 1 {counted} {} {} {} {} {} {} {}\n{rows}",
            daily[0], daily[1], daily[2], daily[3], daily[4], daily[5], daily[6]
        ))
        .unwrap()
    }

    fn report(rows: &str) -> Report {
        report_with(
            "2026-12-09",
            "2026-12-15",
            18000,
            1,
            [18000, 0, 0, 0, 0, 0, 0],
            rows,
        )
    }

    #[test]
    fn not_counted_days_add_their_hours_and_days_without_a_row_add_nothing() {
        let mut snap = Snapshot {
            today_weekday: 6,
            month_secs: 3600,
            ..Default::default()
        };
        for i in 1..=3 {
            snap.timelines[i].active_secs = 1200;
            snap.trailing_7_days[i] = (1200, true);
        }
        let local = snap.clone();
        let mut r = report(
            "2026-12-13\n2026-12-12 18000 1 0 0 Lunch\n2026-12-11 7200 0 1 1 Dinner\n2026-12-10 -1 ? ? ? Lunch\n2026-12-09 3000 ? ? ? —",
        );
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        // Every day's hours count, counted or not (Dec 11).
        assert_eq!(&hours.days[..5], &[0, 18000, 7200, 1200, 3000]);
        assert_eq!(&hours.imported[..5], &[false, true, true, false, true]);
        assert_eq!(&hours.uncounted[..5], &[false, false, true, false, false]);
        // Local 3600 was Dec 10-12 (1200 each); Attendo's readings replace
        // Dec 11 and 12, and Dec 9 adds its 3000.
        assert_eq!(hours.month, 1200 + 18000 + 7200 + 3000);
        // The bars are Attendo's period: its one counted day (Sat Dec 12),
        // then today. Dec 9 and Dec 11 were recorded but not counted: no
        // bars, their hours in the period's total and its not-counted line.
        // Dec 10 has only a meal row: a day Attendo has no hours for, whose
        // local time isn't Attendo's.
        assert_eq!(hours.week.slots[0].weekday, 5, "Sat Dec 12");
        assert_eq!(hours.week.slots[1].status, DayStatus::Today);
        assert_eq!(hours.week_start, 5);
        assert_eq!(
            hours.slot_ago,
            [Some(1), Some(0), None, None, None, None, None]
        );
        assert_eq!(hours.not_counted, (2, 7200 + 3000));
        assert_eq!(hours.week.total_secs, 18000, "Attendo's period total");
        assert_eq!(
            Hours::resolve(&snap, r.as_of, 5, Some(&r)).week.total_secs,
            18000
        );
        // Marking Dec 11 as counted puts it back, in date order.
        r.history[1].counted = Some(true);
        r.total = 18000 + 7200;
        r.counted = 2;
        r.daily = [
            Some(7200),
            Some(18000),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
        ];
        let updated = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert!(!updated.has_skipped_days());
        assert_eq!(updated.week.slots[0].weekday, 4, "Fri Dec 11 is a bar");
        assert_eq!(updated.week.slots[2].status, DayStatus::Today);
        assert_eq!(updated.not_counted, (1, 3000));
        assert_eq!(updated.week.total_secs, 18000 + 7200);
        assert_eq!(
            Hours::resolve(&snap, r.as_of, 0, None).week.total_secs,
            3600
        );
        // Not following Attendo's week: local Monday-start calendar week.
        let own = Hours::resolve_as(&snap, r.as_of, 0, Some(&r), false);
        assert_eq!(own.week_start, 0, "starts on Monday");
        assert_eq!(own.week.slots[0].weekday, 0, "starts on Monday");
        assert_eq!(own.week.total_secs, 18000 + 7200 + 1200 + 3000);
        assert_eq!(snap, local);
    }

    #[test]
    fn a_long_period_shows_its_counted_days_and_adds_the_others_hours() {
        let mut snap = Snapshot {
            today_weekday: 1, // Tue Dec 8 (day 8 of a 10-day period Dec 1..Dec 10)
            today_secs: 3600,
            month_secs: 7200,
            ..Default::default()
        };
        // Yesterday (Dec 7), with no row: not there, though 1h of local time.
        snap.timelines[1].active_secs = 3600;
        snap.trailing_7_days[1] = (3600, true);
        // Period from Dec 1:
        // - Dec 1 (5h), Dec 2 (6h), Dec 4 (5h), Dec 5 (4h) counted
        // - Dec 3 and Dec 7: no row (not there) -> nothing
        // - Dec 6 (2h) not counted -> no bar, its hours in the total
        // - Dec 8 (today) -> 1h local
        let r = report_with(
            "2026-12-01",
            "2026-12-10",
            22 * 3600,
            4,
            [5 * 3600, 6 * 3600, 5 * 3600, 4 * 3600, 0, 0, 0],
            "2026-12-08\n2026-12-06 7200 0 0 1 —\n2026-12-05 14400 1 0 0 —\n2026-12-04 18000 1 0 0 —\n2026-12-02 21600 1 0 0 —\n2026-12-01 18000 1 0 0 —",
        );
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert!(hours.extended_period());
        assert!(hours.has_skipped_days());
        // The 4 counted days, then today (day 5), then 2 to come.
        assert_eq!(
            hours.slot_ago,
            [Some(7), Some(6), Some(4), Some(3), Some(0), None, None]
        );
        assert_eq!(hours.week.slots[0].active_secs, 5 * 3600);
        assert_eq!(hours.week.slots[1].active_secs, 6 * 3600);
        assert_eq!(hours.week.slots[2].active_secs, 5 * 3600);
        assert_eq!(hours.week.slots[3].active_secs, 4 * 3600);
        assert_eq!(hours.week.slots[4].status, DayStatus::Today);
        assert_eq!(hours.week.slots[5].status, DayStatus::Upcoming);
        assert_eq!(hours.not_counted, (1, 7200));
        // Attendo's total (the counted days and Dec 6), then today.
        assert_eq!(hours.week.total_secs, 23 * 3600);
        // Dec 6 keeps its hours for the month and history.
        assert!(hours.uncounted[2]);
        assert_eq!(hours.days[2], 7200);
    }

    #[test]
    fn seven_counted_days_close_the_period() {
        let snap = Snapshot {
            today_weekday: 1,
            today_secs: 1800,
            month_secs: 1800,
            ..Default::default()
        };
        let r = report_with(
            "2026-12-01",
            "2026-12-08",
            7 * 3600,
            7,
            [3600; 7],
            "2026-12-08\n2026-12-07 3600 1 0 0 —\n2026-12-06 3600 1 0 0 —\n2026-12-05 3600 1 0 0 —\n2026-12-04 3600 1 0 0 —\n2026-12-03 3600 1 0 0 —\n2026-12-02 3600 1 0 0 —\n2026-12-01 3600 1 0 0 —",
        );
        // Attendo shows no current period after its 7th counted day: today
        // is the first day of the next one.
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(hours.week.slots[0].status, DayStatus::Today);
        assert_eq!(hours.week.total_secs, 1800);
    }

    #[test]
    fn already_counted_today_is_not_double_counted_in_period_total() {
        let snap = Snapshot {
            today_weekday: 6,
            today_secs: 3600,
            month_secs: 3600,
            ..Default::default()
        };
        let mut r = report_with(
            "2026-12-09",
            "2026-12-15",
            21600, // 5h Dec 12 + 1h today already counted
            2,
            [18000, 3600, 0, 0, 0, 0, 0],
            "2026-12-13\n2026-12-12 18000 1 0 0 —",
        );
        r.today = Some(3600);
        r.estimate = false;
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(hours.week.slots[1].status, DayStatus::Today);
        assert_eq!(hours.week.total_secs, 21600);
    }

    #[test]
    fn today_follows_local_ignores_estimate_and_adds_active_time_after_confirmed_reading() {
        let snap = Snapshot {
            today_secs: 150,
            month_secs: 150,
            today_segments: vec![
                TimelineSegment {
                    start: 0,
                    end: 120,
                    kind: SegmentKind::InUse,
                },
                TimelineSegment {
                    start: 120,
                    end: 150,
                    kind: SegmentKind::Locked,
                },
                TimelineSegment {
                    start: 150,
                    end: 180,
                    kind: SegmentKind::InUse,
                },
            ],
            ..Default::default()
        };
        let mut r = report_with("2026-12-09", "2026-12-15", 0, 0, [0; 7], "2026-12-13");
        r.today_at = 100;
        r.today = Some(200);
        let total = |r: &Report, date| Hours::resolve(&snap, date, 0, Some(r));
        // Estimated today reading is never applied; local time is kept.
        assert_eq!(total(&r, r.as_of).days[0], 150);
        assert!(!total(&r, r.as_of).imported[0]);
        // Confirmed (non-estimated) reading uses max(local, confirmed + local since).
        r.estimate = false;
        let hours = total(&r, r.as_of);
        assert_eq!(hours.days[0], 250);
        assert!(hours.imported[0]);
        assert_eq!(hours.month, 250);
        assert_eq!(hours.week.total_secs, 250);
        assert_eq!(total(&r, r.as_of.succ_opt().unwrap()).days[0], 150);
        assert_eq!(total(&r, r.as_of.pred_opt().unwrap()).days[0], 150);
        r.today = Some(30);
        assert_eq!(total(&r, r.as_of).days[0], 150);
    }

    fn saved(rows: &[(&str, Option<u64>, Option<bool>)]) -> SavedDays {
        rows.iter()
            .map(|&(date, seconds, counted)| {
                (
                    date.parse().unwrap(),
                    super::super::days::Saved { seconds, counted },
                )
            })
            .collect()
    }

    #[test]
    fn log_time_week_keeps_weekdays_and_counts_every_day_s_hours() {
        // Thu Dec 10, week from Monday. Local: Mon 1h, Tue 3h20, Wed 7h.
        let mut snap = Snapshot {
            today_weekday: 3,
            today_secs: 600,
            month_secs: 600 + 3600 + 12000 + 25200,
            ..Default::default()
        };
        for (i, secs) in [(1, 25200), (2, 12000), (3, 3600)] {
            snap.timelines[i].active_secs = secs;
            snap.trailing_7_days[i] = (secs, true);
        }
        let today: NaiveDate = "2026-12-10".parse().unwrap();
        let days = saved(&[
            // Counted: Attendo's number even though local is higher.
            ("2026-12-09", Some(21600), Some(true)),
            // Not counted: the higher reading, in the totals all the same.
            ("2026-12-08", Some(7200), Some(false)),
            // Unknown status: the higher reading wins.
            ("2026-12-07", Some(18000), None),
        ]);
        let hours = Hours::resolve_log(&snap, today, 0, None, &days, true);
        assert_eq!(&hours.days[..4], &[600, 21600, 12000, 18000]);
        assert_eq!(&hours.imported[..4], &[false, true, false, true]);
        assert_eq!(&hours.uncounted[..4], &[false, false, true, false]);
        assert_eq!(hours.week_start, 0);
        assert_eq!(
            hours.slot_ago,
            [Some(3), Some(2), Some(1), Some(0), None, None, None]
        );
        assert_eq!(hours.week.slots[3].status, DayStatus::Today);
        assert_eq!(hours.week.slots[1].active_secs, 12000, "Tue counts");
        assert_eq!(
            hours.week_uncounted(),
            [false, true, false, false, false, false, false]
        );
        assert_eq!(hours.clock_slot_ago()[1], Some(2));
        assert_eq!(hours.week.total_secs, 18000 + 12000 + 21600 + 600);
        assert_eq!(hours.month, 18000 + 12000 + 21600 + 600);
        assert!(!hours.extended_period());
        // A lower unknown reading never replaces local time.
        let lower = saved(&[("2026-12-07", Some(60), None)]);
        assert_eq!(
            Hours::resolve_log(&snap, today, 0, None, &lower, true).days[3],
            3600
        );
    }

    #[test]
    fn local_time_on_days_without_a_row_never_closes_the_period() {
        // Mon Dec 7 .. Fri Dec 11 counted (2h each); Sat and Sun at home with
        // local time but no Attendo row; today is Mon Dec 14.
        let mut snap = Snapshot {
            today_weekday: 0,
            today_secs: 3600,
            month_secs: 3600,
            ..Default::default()
        };
        for i in [1, 2] {
            snap.timelines[i].active_secs = 1800;
            snap.trailing_7_days[i] = (1800, true);
        }
        let week = [
            "2026-12-07",
            "2026-12-08",
            "2026-12-09",
            "2026-12-10",
            "2026-12-11",
        ];
        let r = report_with(
            "2026-12-07",
            "2026-12-13",
            5 * 7200,
            5,
            [7200, 7200, 7200, 7200, 7200, 0, 0],
            &counted("2026-12-14", &week, 7200),
        );
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(hours.week.slots[5].status, DayStatus::Today, "day 6");
        assert_eq!(hours.week.total_secs, 5 * 7200 + 3600);
        assert_eq!(hours.not_counted, (0, 0));
    }

    #[test]
    fn a_counted_today_is_not_counted_again_after_midnight() {
        // On Dec 14 Attendo already published the day: 3h, counted, in its
        // total. It's now Dec 15, before the next refresh.
        let mut snap = Snapshot {
            today_weekday: 1,
            today_secs: 600,
            month_secs: 600 + 10800,
            ..Default::default()
        };
        snap.timelines[1].active_secs = 10800;
        snap.trailing_7_days[1] = (10800, true);
        let mut r = report_with(
            "2026-12-13",
            "2026-12-14",
            7200 + 10800,
            2,
            [7200, 10800, 0, 0, 0, 0, 0],
            "2026-12-14\n2026-12-13 7200 1 ? ? —",
        );
        r.today = Some(10800);
        r.estimate = false;
        let today: NaiveDate = "2026-12-15".parse().unwrap();
        for row in [
            TodayRow::Row {
                seconds: Some(10800),
                counted: Some(true),
            },
            // A summary from before the portal's row was sent: worked out.
            TodayRow::Unknown,
        ] {
            r.today_row = row;
            let hours = Hours::resolve(&snap, today, 0, Some(&r));
            assert_eq!(hours.week.total_secs, 7200 + 10800 + 600, "{row:?}");
            assert_eq!(hours.week.slots[1].active_secs, 10800);
            assert_eq!(hours.week.slots[2].status, DayStatus::Today);
        }
        // Not published yet that day: its local hours stand in, once.
        r.today_row = TodayRow::Absent;
        r.total = 7200;
        r.counted = 1;
        let hours = Hours::resolve(&snap, today, 0, Some(&r));
        assert_eq!(hours.week.total_secs, 7200 + 10800 + 600);
        assert_eq!(hours.week.slots[2].status, DayStatus::Today);
    }

    #[test]
    fn today_s_published_row_is_taken_out_of_the_total_once() {
        // Today's row is published, not counted (no meal yet): its 2h are
        // in Attendo's total, and today's own reading replaces them.
        let snap = Snapshot {
            today_weekday: 6,
            today_secs: 9000,
            month_secs: 9000,
            ..Default::default()
        };
        let mut r = report_with(
            "2026-12-12",
            "2026-12-13",
            18000 + 7200,
            1,
            [18000, 0, 0, 0, 0, 0, 0],
            "2026-12-13\n2026-12-12 18000 1 ? ? —",
        );
        r.today_row = TodayRow::Row {
            seconds: Some(7200),
            counted: Some(false),
        };
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(hours.week.total_secs, 18000 + 9000);
        assert_eq!(hours.week.slots[1].status, DayStatus::Today);
    }

    #[test]
    fn a_period_like_attendo_s_with_days_not_counted() {
        // As a real period from Sep 9: counted 7h, 12h, then Sep 11 (6h) not
        // counted, counted 10h and 1h, then 5h, 7h and 4h not counted. It's
        // Sep 17: today is the period's 5th counted day.
        let snap = Snapshot {
            today_weekday: 3,
            today_secs: 3600,
            month_secs: 3600,
            ..Default::default()
        };
        let rows = [
            ("2026-09-16", 4, 0),
            ("2026-09-15", 7, 0),
            ("2026-09-14", 5, 0),
            ("2026-09-13", 1, 1),
            ("2026-09-12", 10, 1),
            ("2026-09-11", 6, 0),
            ("2026-09-10", 12, 1),
            ("2026-09-09", 7, 1),
        ];
        let mut text = vec!["2026-09-17".to_owned()];
        text.extend(
            rows.iter()
                .map(|(d, h, c)| format!("{d} {} {c} ? ? —", h * 3600)),
        );
        let r = report_with(
            "2026-09-09",
            "2026-09-16",
            52 * 3600,
            4,
            [7 * 3600, 12 * 3600, 10 * 3600, 3600, 0, 0, 0],
            &text.join("\n"),
        );
        let today: NaiveDate = "2026-09-17".parse().unwrap();
        let hours = Hours::resolve(&snap, today, 0, Some(&r));
        assert_eq!(hours.week.slots[4].status, DayStatus::Today, "day 5");
        let bars: Vec<u64> = hours.week.slots[..4]
            .iter()
            .map(|s| s.active_secs / 3600)
            .collect();
        assert_eq!(bars, [7, 12, 10, 1]);
        assert_eq!(hours.not_counted, (4, 22 * 3600));
        assert_eq!(hours.week.total_secs, 52 * 3600 + 3600);
    }

    #[test]
    fn a_day_after_the_report_stands_in_until_attendo_reads_it() {
        // The report is from Dec 13 (offline since); Dec 14 had 3h locally.
        let mut snap = Snapshot {
            today_weekday: 1,
            today_secs: 600,
            month_secs: 600,
            ..Default::default()
        };
        snap.timelines[1].active_secs = 10800;
        let mut r = report_with(
            "2026-12-12",
            "2026-12-12",
            7200,
            1,
            [7200, 0, 0, 0, 0, 0, 0],
            "2026-12-13\n2026-12-12 7200 1 ? ? —",
        );
        r.today_row = TodayRow::Absent;
        let today: NaiveDate = "2026-12-15".parse().unwrap();
        let hours = Hours::resolve(&snap, today, 0, Some(&r));
        assert_eq!(hours.slot_ago[..3], [Some(3), Some(1), Some(0)]);
        assert_eq!(hours.week.total_secs, 7200 + 10800 + 600);
    }

    fn counted(from: &str, dates: &[&str], secs: u64) -> String {
        let mut rows = vec![from.to_owned()];
        rows.extend(dates.iter().rev().map(|d| format!("{d} {secs} 1 ? ? —")));
        rows.join("\n")
    }

    #[test]
    fn today_is_the_period_day_after_its_counted_days() {
        // Real Attendo profile on Mon Dec 14: the period began Wed Dec 9,
        // 5 days counted, and `end` is the last recorded day (yesterday).
        let mut snap = Snapshot {
            today_weekday: 0,
            today_secs: 3600,
            month_secs: 3600,
            ..Default::default()
        };
        let five = [
            "2026-12-09",
            "2026-12-10",
            "2026-12-11",
            "2026-12-12",
            "2026-12-13",
        ];
        let r = report_with(
            "2026-12-09",
            "2026-12-13",
            5 * 7200,
            5,
            [7200, 7200, 7200, 7200, 7200, 0, 0],
            &counted("2026-12-14", &five, 7200),
        );
        let none = SavedDays::new();
        let today = r.as_of;
        for hours in [
            Hours::resolve_log(&snap, today, 0, Some(&r), &none, true),
            Hours::resolve(&snap, today, 0, Some(&r)),
        ] {
            assert_eq!(
                hours.week.slots[5].status,
                DayStatus::Today,
                "day 6, not a new week"
            );
            assert_eq!(hours.week.slots[6].status, DayStatus::Upcoming);
            assert_eq!(hours.week_start, 2, "Wednesday");
            assert_eq!(hours.slot_dates[0], "2026-12-09".parse().unwrap());
            assert_eq!(
                hours.period_range,
                Some((hours.slot_dates[0], hours.slot_dates[6]))
            );
            assert_eq!(hours.week.total_secs, 5 * 7200 + 3600);
            assert!(!hours.extended_period());
            assert!(!hours.has_skipped_days());
        }
        // Not following Attendo: the user's own calendar week.
        let own = Hours::resolve_log(&snap, today, 0, Some(&r), &none, false);
        assert_eq!(own.week_start, 0);
        assert_eq!(own.week.slots[0].status, DayStatus::Today);

        // A weekend away (Sat Dec 5, Sun Dec 6): Tue Dec 1 .. Tue Dec 8
        // holds 6 counted days, so Wed Dec 9 is the period's last day and
        // its last bar. A week from the period's first weekday made it the
        // second bar; a week after its `end`, the first.
        snap.today_weekday = 2;
        let six = [
            "2026-12-02",
            "2026-12-03",
            "2026-12-04",
            "2026-12-07",
            "2026-12-08",
        ];
        let mut six: Vec<_> = six.into();
        six.insert(0, "2026-12-01");
        let r = report_with(
            "2026-12-01",
            "2026-12-08",
            6 * 7200,
            6,
            [7200, 7200, 7200, 7200, 7200, 7200, 0],
            &counted("2026-12-09", &six, 7200),
        );
        let today = r.as_of;
        for hours in [
            Hours::resolve_log(&snap, today, 0, Some(&r), &none, true),
            Hours::resolve(&snap, today, 0, Some(&r)),
        ] {
            assert_eq!(hours.week.slots[6].status, DayStatus::Today, "the last day");
            assert_eq!(hours.slot_dates[6], today);
            assert_eq!(hours.slot_dates[3], "2026-12-04".parse().unwrap());
            assert_eq!(hours.slot_dates[4], "2026-12-07".parse().unwrap());
            assert!(hours.has_skipped_days());
            assert!(hours.extended_period());
            assert_eq!(hours.week.total_secs, 6 * 7200 + 3600);
        }

        // Attendo hasn't read yesterday yet (a reading from the day before):
        // yesterday's local time still makes today the last day.
        let five_of_six = &six[..5];
        let mut stale = report_with(
            "2026-12-01",
            "2026-12-07",
            5 * 7200,
            5,
            [7200, 7200, 7200, 7200, 7200, 0, 0],
            &counted("2026-12-08", five_of_six, 7200),
        );
        stale.today = None;
        snap.timelines[1].active_secs = 5400;
        let hours = Hours::resolve_log(&snap, today, 0, Some(&stale), &none, true);
        assert_eq!(hours.week.slots[6].status, DayStatus::Today);
        assert_eq!(hours.slot_dates[5], "2026-12-08".parse().unwrap());
        assert_eq!(hours.week.total_secs, 5 * 7200 + 5400 + 3600);
    }

    #[test]
    fn log_time_today_ignores_the_estimate() {
        let snap = Snapshot {
            today_secs: 150,
            month_secs: 150,
            ..Default::default()
        };
        let mut r = report_with("2026-12-09", "2026-12-15", 0, 0, [0; 7], "2026-12-13");
        r.today_at = i64::MAX;
        r.today = Some(9000);
        let none = SavedDays::new();
        let hours = Hours::resolve_log(&snap, r.as_of, 0, Some(&r), &none, false);
        assert_eq!(hours.days[0], 150, "estimate ignored");
        r.estimate = false;
        let hours = Hours::resolve_log(&snap, r.as_of, 0, Some(&r), &none, false);
        assert_eq!(hours.days[0], 9000);
        assert!(hours.imported[0]);
        assert_eq!(hours.week.total_secs, 9000);
        assert_eq!(hours.month, 9000);
    }

    #[test]
    fn month_and_week_use_independent_calendar_boundaries() {
        let snap = Snapshot::default();
        let r = report_with(
            "2026-12-09",
            "2026-12-30",
            5400,
            1,
            [5400, 0, 0, 0, 0, 0, 0],
            "2026-12-31\n2026-12-01 1800 1 ? ? —\n2026-12-30 5400 1 ? ? —",
        );
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(hours.days[30], 1800);
        assert_eq!(hours.month, 7200);
        assert_eq!(hours.week.total_secs, 5400);
        let jan = Hours::resolve(&snap, r.as_of.succ_opt().unwrap(), 0, Some(&r));
        assert_eq!(jan.month, 0);
        assert_eq!(jan.week.total_secs, 5400);
    }
}
