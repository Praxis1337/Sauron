//! Calendar totals shared by Home, Log time and the desktop clock.
//! The watcher and its lock intervals always remain local to Sauron.
use super::{App, Report};
use chrono::{Datelike, NaiveDate};
use sauron::logtime::{SegmentKind, Snapshot, WeekView};

#[derive(Clone, Copy, Default)]
pub(in crate::app) struct Hours {
    pub days: [u64; 31],
    pub imported: [bool; 31],
    pub month: u64,
    pub week: WeekView,
}

impl Hours {
    #[cfg(test)]
    fn resolve(snap: &Snapshot, today: NaiveDate, start: u8, report: Option<&Report>) -> Self {
        Self::resolve_as(snap, today, start, report, true)
    }

    /// `follow`: use Attendo's period and counted days for the week, not
    /// the local week start and Sauron's own days.
    fn resolve_as(
        snap: &Snapshot,
        today: NaiveDate,
        start: u8,
        report: Option<&Report>,
        follow: bool,
    ) -> Self {
        let mut days = std::array::from_fn(|i| snap.timelines[i].active_secs);
        let mut week_days = snap.trailing_7_days;
        days[0] = snap.today_secs.max(week_days[0].0);
        let mut month = snap.month_secs;
        let mut imported = [false; 31];
        let Some(report) = report.filter(|r| r.as_of <= today) else {
            return Self {
                days,
                imported,
                month,
                week: snap.week_for(start),
            };
        };

        // A portal period may span more than one calendar week. Only dated
        // readings can be placed on the chart. Never distribute a period total.
        for day in &report.history {
            let ago = (today - day.date).num_days();
            if !(1..=30).contains(&ago) {
                continue;
            }
            let i = ago as usize;
            let secs = match (day.counted, day.seconds) {
                (Some(false), _) => 0,
                (_, Some(secs)) => secs,
                (_, None) => continue,
            };
            if i < today.day() as usize {
                month = month.saturating_sub(days[i]) + secs;
            }
            days[i] = secs;
            imported[i] = true;
            if let Some(slot) = week_days.get_mut(i) {
                *slot = (secs, day.counted != Some(false));
            }
        }

        // Only count local activity after the reading. Earlier local time may
        // already be included in it. Keep the local total if the portal lags.
        if let Some(recorded) = report
            .today
            .filter(|_| report.as_of == today && !report.estimate)
        {
            let since: u64 = snap
                .today_segments
                .iter()
                .filter(|s| s.kind == SegmentKind::InUse && s.end > report.today_at)
                .map(|s| (s.end - s.start.max(report.today_at)) as u64)
                .sum();
            let total = (recorded + since).min(86400);
            if total > days[0] {
                month += total - days[0];
                days[0] = total;
                imported[0] = true;
            }
        }
        week_days[0].0 = days[0];
        // Linked to Attendo, the week is Attendo's: its period's start day,
        // and only the days it counted. A day it didn't count (or hasn't
        // reported) shows nothing, whatever Sauron saw locally.
        let current = report.start <= today && today <= report.end
            || report.as_of >= today.pred_opt().unwrap_or(today);
        let local_start = start;
        let start = if report.start <= today && today <= report.end {
            report.start.weekday().num_days_from_monday() as u8
        } else {
            start
        };
        let start = if follow { start } else { local_start };
        if current && follow {
            for (i, slot) in week_days.iter_mut().enumerate().skip(1) {
                let Some(date) = today.checked_sub_days(chrono::Days::new(i as u64)) else {
                    continue;
                };
                *slot = match report.day(date) {
                    Some(day) if day.counted == Some(true) => (day.seconds.unwrap_or(0), true),
                    _ => (0, false),
                };
            }
        }
        let week = WeekView::from_days(
            today.weekday().num_days_from_monday() as u8,
            start,
            week_days,
        );
        Self {
            days,
            imported,
            month,
            week,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use sauron::logtime::TimelineSegment;

    fn report(rows: &str) -> Report {
        Report::parse(&format!(
            "2026-12-09 2026-12-15 71100 108000 115200 13320 1 4 19800 21600 13500 16200 0 0 0\n{rows}"
        )).unwrap()
    }

    #[test]
    fn dated_hours_replace_overlaps_and_skip_uncounted_days() {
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
        let mut r = report("2026-12-13\n2026-12-12 18000 1 0 0 Lunch\n2026-12-11 7200 0 1 1 Dinner\n2026-12-10 -1 ? ? ? Lunch\n2026-12-09 3000 ? ? ? —");
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(&hours.days[..5], &[0, 18000, 0, 1200, 3000]);
        assert_eq!(&hours.imported[..5], &[false, true, true, false, true]);
        assert_eq!(hours.month, 22200);
        // The week is Attendo's: its period starts Wednesday (whatever start
        // was asked for), and only the days it counted show. Unknown days
        // and local-only time don't.
        assert_eq!(hours.week.total_secs, 18000);
        assert_eq!(hours.week.slots[0].weekday, 2, "starts on Wednesday");
        assert_eq!(
            Hours::resolve(&snap, r.as_of, 5, Some(&r)).week.total_secs,
            18000
        );
        r.history[1].counted = Some(true);
        assert_eq!(
            Hours::resolve(&snap, r.as_of, 0, Some(&r)).week.total_secs,
            25200
        );
        assert_eq!(
            Hours::resolve(&snap, r.as_of, 0, None).week.total_secs,
            3600
        );
        // Not following Attendo's week: the local week start, and dated
        // Attendo hours with Sauron's own days in between.
        let own = Hours::resolve_as(&snap, r.as_of, 0, Some(&r), false).week;
        assert_eq!(own.slots[0].weekday, 0, "starts on Monday");
        assert_eq!(own.total_secs, 18000 + 7200 + 1200 + 3000);
        assert_eq!(snap, local);
    }

    #[test]
    fn today_only_adds_active_time_after_confirmed_reading() {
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
        let mut r = report("2026-12-13");
        r.today_at = 100;
        r.today = Some(200);
        let total = |r: &Report, date| Hours::resolve(&snap, date, 0, Some(r));
        assert_eq!(total(&r, r.as_of).days[0], 150);
        r.estimate = false;
        let hours = total(&r, r.as_of);
        assert_eq!(hours.days[0], 250);
        assert_eq!(hours.month, 250);
        assert_eq!(hours.week.total_secs, 250);
        assert_eq!(total(&r, r.as_of.succ_opt().unwrap()).days[0], 150);
        assert_eq!(total(&r, r.as_of.pred_opt().unwrap()).days[0], 150);
        r.today = Some(30);
        assert_eq!(total(&r, r.as_of).days[0], 150);
    }

    #[test]
    fn month_and_week_use_independent_calendar_boundaries() {
        let snap = Snapshot::default();
        let r = report("2026-12-31\n2026-12-01 1800 1 ? ? —\n2026-12-30 5400 1 ? ? —");
        let hours = Hours::resolve(&snap, r.as_of, 0, Some(&r));
        assert_eq!(hours.days[30], 1800);
        assert_eq!(hours.month, 7200);
        assert_eq!(hours.week.total_secs, 5400);
        let jan = Hours::resolve(&snap, r.as_of.succ_opt().unwrap(), 0, Some(&r));
        assert_eq!(jan.month, 0);
        assert_eq!(jan.week.total_secs, 5400);
    }
}
