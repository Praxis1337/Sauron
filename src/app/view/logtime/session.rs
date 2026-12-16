//! The session popup: one day's Attendo lines, then its timeline of in
//! use and locked stretches.

use super::super::{
    widgets::{btn, chart_segments, ease_in_out, fill_w, label, since, strong},
    El,
};
use crate::{
    app::{attendo::Command, attendo::Hours, App, Msg, TimelineView},
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, fill, pad, Btn, Colors},
};
use chrono::{Duration, Local, NaiveDate, TimeZone, Timelike};
use iced::{
    alignment,
    widget::{canvas, column, container, row, Column, Row, Space},
    Alignment, Length,
};
use sauron::logtime::{format_hm, DayTimeline, TimelineSegment};

use super::{
    drawings::{format_clock, StripedSwatch, TimelineProgram, TIMELINE_CANVAS_H},
    heading,
};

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

impl App {
    pub(in crate::app::view) fn session_sheet(&self, k: Colors) -> El<'_> {
        let snap = &self.logtime.snap;
        let ago = self.logtime.selected_days_ago.unwrap_or(0);
        let now_dt = Local::now();
        let now_ts = now_dt.timestamp();
        let target_date = self.logtime.calendar_date() - Duration::days(i64::from(ago));
        let is_past_day = ago != 0;
        let day = &snap.timelines[usize::from(ago)];
        let heading_text = if is_past_day {
            target_date.format("%a, %b %-d").to_string()
        } else {
            "Today’s session".into()
        };
        let first_start = day.first_start;
        let (in_use_secs, locked_secs) = (day.active_secs, day.locked_secs);
        let segments = day.segments.as_slice();
        let hosts = &day.hosts;
        let hours = self.log_time_hours();
        let mut content = column![heading(k, heading_text, true)].spacing(10);
        let i = usize::from(ago);
        let uncounted = hours.uncounted[i];
        let attendo_day = hours.imported[i] || uncounted;
        if attendo_day {
            content = self.session_attendo_rows(k, content, ago, target_date, &hours, day);
        }
        if segments.is_empty() {
            let note = if attendo_day {
                "Attendo reports daily totals only. No local timeline is available."
            } else {
                "No session recorded on this day."
            };
            return content.push(label(note, 13, k.secondary)).into();
        }
        let view = self.logtime.timeline_view.unwrap_or(TimelineView::Session);
        let view_from = self.logtime.view_from;
        let t = ease_in_out(since(self.logtime.view_changed_at, 0.34));
        let day_midnight = local_hour_ts(target_date, 0)
            .unwrap_or_else(|| now_ts - (now_dt.num_seconds_from_midnight() as i64));
        let next_midnight =
            local_hour_ts(target_date + Duration::days(1), 0).unwrap_or(day_midnight + 24 * 3600);
        // For past days, anchor the Session window to that day's last segment
        // and place the live "now" marker outside the window so it stays hidden.
        let ref_end = if is_past_day {
            segments
                .iter()
                .map(|s| s.end)
                .max()
                .unwrap_or(day_midnight + 12 * 3600)
        } else {
            now_ts
        };
        let canvas_now = if is_past_day {
            next_midnight + 3600
        } else {
            now_ts
        };

        let window = |v: TimelineView| match v {
            TimelineView::Session => session_window(segments, first_start, ref_end, day_midnight),
            TimelineView::FullDay => (day_midnight, next_midnight),
        };
        // After a switch the window slides from the old range to the new one, so
        // the stretches and the now line glide into place.
        let (to_start, to_end) = window(view);
        let (from_start, from_end) = window(view_from);
        let lerp = |a: i64, b: i64| a + ((b - a) as f64 * f64::from(t)).round() as i64;
        let (win_start, win_end) = (lerp(from_start, to_start), lerp(from_end, to_end));
        let tick_at = |i: i64| to_start + (to_end - to_start) * i / 4;
        let ticks: [String; 5] = match view {
            TimelineView::FullDay => {
                ["00:00", "06:00", "12:00", "18:00", "24:00"].map(String::from)
            }
            TimelineView::Session => [0, 1, 2, 3, 4].map(|i| format_clock(tick_at(i))),
        };

        let range_switch = chart_segments(
            k,
            vec![
                (
                    "Session",
                    Msg::LogTimeTimelineView(TimelineView::Session),
                    view == TimelineView::Session,
                ),
                (
                    "Full day",
                    Msg::LogTimeTimelineView(TimelineView::FullDay),
                    view == TimelineView::FullDay,
                ),
            ],
            self.slid("log-session"),
            161.,
        );
        let period = format!(
            "{} – {}",
            format_clock(first_start.unwrap_or(ref_end)),
            format_clock(ref_end)
        );
        let top =
            row![label(period, 12, k.secondary), fill_w(), range_switch].align_y(Alignment::Center);
        let bar_canvas = clean_canvas(
            canvas::Canvas::new(TimelineProgram {
                k,
                win_start,
                win_end,
                now: canvas_now,
                segments: segments.to_vec(),
            })
            .width(Length::Fill)
            .height(Length::Fixed(TIMELINE_CANVAS_H)),
        );

        // 5 axis ticks placed at exact 0%, 25%, 50%, 75%, 100% of the bar
        // (portions 1 + 2 + 2 + 2 + 1 = 8 so intermediate ticks align cleanly).
        let mut ticks_row = Row::new().width(Length::Fill);
        for (i, (portion, align)) in [
            (1u16, alignment::Horizontal::Left),
            (2, alignment::Horizontal::Center),
            (2, alignment::Horizontal::Center),
            (2, alignment::Horizontal::Center),
            (1, alignment::Horizontal::Right),
        ]
        .into_iter()
        .enumerate()
        {
            ticks_row = ticks_row.push(
                container(label(ticks[i].clone(), 11, k.secondary))
                    .width(Length::FillPortion(portion))
                    .align_x(align),
            );
        }

        let mut legend = row![
            row![
                container(Space::new().width(11).height(11)).style(fill(k.accent, 3.)),
                label(
                    format!("In use · {}", format_hm(in_use_secs, false)),
                    12,
                    k.secondary
                ),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
            row![
                clean_canvas(
                    canvas::Canvas::new(StripedSwatch { k })
                        .width(Length::Fixed(12.))
                        .height(Length::Fixed(12.)),
                ),
                label(
                    format!("Locked · {}", format_hm(locked_secs, false)),
                    12,
                    k.secondary
                ),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        ]
        .spacing(18)
        .align_y(Alignment::Center);
        if is_past_day && !hosts.is_empty() {
            legend = legend
                .push(fill_w())
                .push(label(hosts.join(", "), 11, k.tertiary));
        }

        content
            .push(top)
            .push(bar_canvas)
            .push(ticks_row)
            .push(container(legend).padding(pad(6., 0., 0., 0.)))
            .into()
    }

    /// The Attendo lines at the top of the session popup, for a day
    /// Attendo reported or Sauron saved a reading of.
    fn session_attendo_rows<'a>(
        &'a self,
        k: Colors,
        mut content: Column<'a, Msg>,
        ago: u8,
        target_date: NaiveDate,
        hours: &Hours,
        day: &DayTimeline,
    ) -> Column<'a, Msg> {
        let segments = day.segments.as_slice();
        let i = usize::from(ago);
        let report = self.attendo.view.report.as_deref();
        let record = report.and_then(|r| r.day(target_date));
        let saved = self.attendo.days.get(&target_date).copied();
        let uncounted = hours.uncounted[i];
        let counted = record.map_or(saved.and_then(|d| d.counted), |d| d.counted);
        let reported = record.map_or(saved.and_then(|d| d.seconds), |d| d.seconds);
        let note = if let Some(d) = record {
            [Some(d.status()), d.sponsored.map(|_| d.sponsorship())]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
        } else if ago == 0 {
            "Daily total with live tracking".to_string()
        } else {
            match counted {
                Some(true) => "Counted",
                Some(false) => "Not counted",
                None => "Saved reading",
            }
            .to_string()
        };
        let shown = if ago == 0 {
            Some(hours.days[i])
        } else {
            reported
        };
        content = content.push(
            row![
                icon(Icon::Verified, 17).color(k.accent),
                strong(
                    format!(
                        "Attendo · {}",
                        shown.map_or_else(|| "—".into(), |s| format_hm(s, true))
                    ),
                    14,
                    k.text
                ),
                fill_w(),
                label(note, 12, k.secondary)
            ]
            .align_y(Alignment::Center)
            .spacing(7),
        );
        if uncounted {
            content = content.push(
                row![
                    container(label("Not counted by Attendo", 12, k.secondary))
                        .padding([2, 8])
                        .style(fill(alpha(k.tertiary, 0.25), 6.)),
                    label(
                        format!(
                            "{} · still counts toward your goal",
                            format_hm(hours.days[i], true)
                        ),
                        12,
                        k.tertiary
                    )
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        } else if hours.imported[i] && ago != 0 && hours.days[i] != day.active_secs {
            content = content.push(label(
                format!(
                    "Tracked here · {}. Log time uses Attendo’s total.",
                    format_hm(day.active_secs, true)
                ),
                12,
                k.secondary,
            ));
        }
        if let Some(d) = record {
            if let Some(meals) = &d.meals {
                content = content.push(label(format!("Meals · {meals}"), 12, k.secondary));
            }
            if d.can_review() {
                content = content.push(btn(
                    k,
                    Btn::Push,
                    Some(Icon::ExternalLink),
                    "Count in Attendo",
                    (!self.attendo.view.busy() && self.attendo.view.command() == Command::Refresh)
                        .then_some(Msg::Attendo(Command::Profile)),
                ));
            }
        }
        if !segments.is_empty() {
            content = content.push(strong("Local session", 12, k.secondary));
        }
        content
    }
}
