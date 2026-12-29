//! A day's timeline of in use and locked stretches, in the popup of that
//! day (`ask::hours`).

use super::super::{
    widgets::{chart_segments, ease_in_out, label, since},
    El,
};
use crate::{
    app::{App, Msg, TimelineView},
    layers::clean_canvas,
    theme::{fill, Colors},
};
use chrono::{Duration, Local, NaiveDate, TimeZone, Timelike};
use iced::{
    alignment,
    widget::{canvas, column, container, row, Row, Space},
    Alignment, Length,
};
use sauron::logtime::{format_hm, TimelineSegment};
use std::time::Instant;

use super::drawings::{format_clock, StripedSwatch, TimelineProgram, TIMELINE_CANVAS_H};

fn local_hour_ts(date: NaiveDate, hour: u32) -> Option<i64> {
    date.and_hms_opt(hour, 0, 0)
        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
        .map(|dt| dt.timestamp())
}

/// The window the Session view shows: from the top of the hour before the
/// first stretch to the top of the hour after now, at least four hours,
/// rounded up to whole multiples of four so the five ticks land on the hour.
fn session_window(
    segments: &[TimelineSegment],
    first_start: Option<i64>,
    now: i64,
    day_midnight: i64,
) -> (i64, i64) {
    let earliest = segments
        .iter()
        .filter(|s| s.end > day_midnight)
        .map(|s| s.start)
        .chain(first_start)
        .min()
        .unwrap_or(now - 3 * 3600)
        .min(now);
    let latest = segments.iter().map(|s| s.end).max().unwrap_or(now).max(now);
    let start = earliest - earliest.rem_euclid(3600) - 3600;
    let end_raw = latest + (3600 - latest.rem_euclid(3600)) % 3600;
    let hours = ((end_raw - start + 3599) / 3600).max(4);
    let hours = (hours + 3) / 4 * 4;
    (start, start + hours * 3600)
}

/// What a day's popup draws of its timeline.
#[derive(Clone)]
pub(in crate::app) struct Timeline {
    segments: Vec<TimelineSegment>,
    /// The time shown before the last switch, the time shown now, and when
    /// they were switched.
    from: (i64, i64),
    to: (i64, i64),
    moved: Instant,
    now: i64,
    ticks: [String; 5],
    /// The whole day shows, and not only the session.
    full: bool,
    /// The switch's pill, on its way since the last switch.
    slid: Option<(usize, Instant)>,
    in_use: u64,
    locked: u64,
}

impl App {
    /// The timeline of the day `ago` days back, when Sauron tracked it.
    pub(in crate::app::view) fn day_timeline(&self, ago: u8, date: NaiveDate) -> Option<Timeline> {
        let day = &self.logtime.snap.timelines[usize::from(ago)];
        let segments = &day.segments;
        let last = segments.iter().map(|s| s.end).max()?;
        let now = Local::now();
        let midnight = local_hour_ts(date, 0)
            .unwrap_or_else(|| now.timestamp() - i64::from(now.num_seconds_from_midnight()));
        let next = local_hour_ts(date + Duration::days(1), 0).unwrap_or(midnight + 24 * 3600);
        // A past day ends with its last stretch, and its "now" is past the
        // end, where it doesn't show.
        let (end, now) = if ago == 0 {
            (now.timestamp(), now.timestamp())
        } else {
            (last, next + 3600)
        };
        let window = |v: TimelineView| match v {
            TimelineView::Session => session_window(segments, day.first_start, end, midnight),
            TimelineView::FullDay => (midnight, next),
        };
        let view = self.logtime.timeline_view.unwrap_or(TimelineView::Session);
        let to = window(view);
        let ticks = match view {
            TimelineView::FullDay => {
                ["00:00", "06:00", "12:00", "18:00", "24:00"].map(String::from)
            }
            TimelineView::Session => {
                [0, 1, 2, 3, 4].map(|i| format_clock(to.0 + (to.1 - to.0) * i / 4))
            }
        };
        Some(Timeline {
            segments: segments.clone(),
            from: window(self.logtime.view_from),
            to,
            moved: self.logtime.view_changed_at,
            now,
            ticks,
            full: view == TimelineView::FullDay,
            slid: self
                .segment_moved
                .filter(|(key, ..)| *key == "log-session")
                .map(|(_, before, at)| (before, at)),
            in_use: day.active_secs,
            locked: day.locked_secs,
        })
    }
}

impl Timeline {
    pub(in crate::app::view) fn show<'a>(&self, k: Colors) -> El<'a> {
        // After a switch the window slides from the old range to the new
        // one, so the stretches and the now line glide into place.
        let t = f64::from(ease_in_out(since(self.moved, 0.34)));
        let lerp = |a: i64, b: i64| a + ((b - a) as f64 * t).round() as i64;
        let bar = clean_canvas(
            canvas::Canvas::new(TimelineProgram {
                k,
                win_start: lerp(self.from.0, self.to.0),
                win_end: lerp(self.from.1, self.to.1),
                now: self.now,
                segments: self.segments.clone(),
            })
            .width(Length::Fill)
            .height(Length::Fixed(TIMELINE_CANVAS_H)),
        );
        let views = [
            ("Session", TimelineView::Session, !self.full),
            ("Full day", TimelineView::FullDay, self.full),
        ]
        .map(|(name, view, on)| (name, Msg::LogTimeTimelineView(view), on));
        let slid = self.slid.map(|(before, at)| (before, since(at, 0.22)));
        // Ticks at exactly 0, 25, 50, 75 and 100% of the bar (portions
        // 1 + 2 + 2 + 2 + 1, so the ones between align cleanly).
        let mut ticks = Row::new().width(Length::Fill);
        for (i, tick) in self.ticks.iter().enumerate() {
            let (portion, align) = match i {
                0 => (1, alignment::Horizontal::Left),
                4 => (1, alignment::Horizontal::Right),
                _ => (2, alignment::Horizontal::Center),
            };
            ticks = ticks.push(
                container(label(tick, 11, k.secondary))
                    .width(Length::FillPortion(portion))
                    .align_x(align),
            );
        }
        let named = |swatch: El<'a>, name: &str, secs: u64| {
            row![
                swatch,
                label(
                    format!("{name} {}", format_hm(secs, false)),
                    12,
                    k.secondary
                )
            ]
            .spacing(7)
            .align_y(Alignment::Center)
        };
        let used = container(Space::new().width(11).height(11)).style(fill(k.accent, 3.));
        let locked = clean_canvas(
            canvas::Canvas::new(StripedSwatch { k })
                .width(Length::Fixed(12.))
                .height(Length::Fixed(12.)),
        );
        let legend = row![
            named(used.into(), "In use", self.in_use),
            named(locked, "Locked", self.locked)
        ]
        .spacing(18);
        column![
            container(chart_segments(k, views.into(), slid, 180.)).center_x(Length::Fill),
            bar,
            Space::new().height(4),
            ticks,
            Space::new().height(8),
            container(legend).center_x(Length::Fill),
        ]
        .into()
    }
}
