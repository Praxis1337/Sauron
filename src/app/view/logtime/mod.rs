//! The Log Time tab: Today / This week / This month summary cards, weekly bar
//! chart, segmented Today timeline (`In use` vs striped `Locked`), chronological
//! Login / Lock / Unlock / Logout event list, and school Intra calibration panel.

use super::{
    widgets::{btn, caption, dot, field, fill_w, hline, label, mono, strong},
    El,
};
use crate::{
    app::{glass, App, Msg},
    icons::Icon,
    layers::clean_canvas,
    theme::{alpha, fill, pad, rail, rgb, serif_font, Btn, Colors},
};
use beaucold::logtime::{
    format_hm, format_hms, EventKind, SegmentKind, SessionEvent, TimelineSegment,
};
use chrono::{Datelike, Local, TimeZone, Timelike};
use iced::{
    alignment, mouse,
    widget::{
        canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke},
        column, container, row, scrollable, text, Column, Row, Space,
    },
    Alignment, Color, Length, Point, Rectangle, Renderer, Size, Theme,
};

impl App {
    pub(in crate::app::view) fn log_time(&self, k: Colors) -> El<'_> {
        let snap = &self.logtime.snap;

        // 1. Top 3 stat cards: Today, This week, This month
        let (today_dot_color, today_sub) = if snap.currently_locked {
            (k.warning, "Today · screen locked")
        } else {
            (k.accent, "Today · counting now")
        };
        let today_card = stat_card(
            k,
            format_hm(snap.today_secs, true),
            row![dot(today_dot_color, 7.), label(today_sub, 12, k.secondary)]
                .spacing(6)
                .align_y(Alignment::Center)
                .into(),
        );
        let week_card = stat_card(
            k,
            format_hm(snap.week_secs, true),
            label("This week", 12, k.secondary).into(),
        );
        let month_sub: El<'_> = if let Some(admin_mins) = snap.admin_month_mins {
            let our_mins = (snap.month_secs / 60) as i64;
            let diff = our_mins - (admin_mins as i64);
            let (tag, col) = if diff == 0 {
                ("Matches Intra".to_string(), k.success)
            } else if diff > 0 {
                (
                    format!("+{} vs Intra", format_hm((diff as u64) * 60, false)),
                    k.accent,
                )
            } else {
                (
                    format!("-{} vs Intra", format_hm((diff.unsigned_abs()) * 60, false)),
                    k.warning,
                )
            };
            row![
                label("This month", 12, k.secondary),
                fill_w(),
                container(strong(tag, 10, col))
                    .padding([2, 6])
                    .style(fill(alpha(col, 0.14), 999.)),
            ]
            .align_y(Alignment::Center)
            .into()
        } else {
            label("This month", 12, k.secondary).into()
        };
        let month_card = stat_card(k, format_hm(snap.month_secs, true), month_sub);

        let top_cards: El<'_> = if self.content_width() < 560. {
            column![today_card, week_card, month_card]
                .spacing(10)
                .into()
        } else {
            row![today_card, week_card, month_card].spacing(12).into()
        };

        // 2. THIS WEEK bar chart card
        let week_chart_card = build_week_card(k, &snap.week_days, snap.week_avg_secs);

        // 3. TODAY timeline card
        let today_timeline_card = build_today_card(
            k,
            snap.today_first_start,
            snap.today_locked_secs,
            &snap.today_segments,
        );

        // 4. School calibration & session event log card
        let events_card = self.build_events_and_calibration_card(k);

        let footer_note = if snap.current_host.is_empty() {
            "Counted across your posts while BeauCold runs.".to_string()
        } else {
            format!(
                "Active on {} ({}) · synced across posts in your home folder.",
                snap.current_host,
                snap.current_source.as_str()
            )
        };

        let content = column![
            text("Log time.").size(40).color(k.text).font(serif_font()),
            container(label(
                "Time your session was in use. Locked time doesn't count.",
                14,
                k.secondary
            ))
            .padding(pad(6., 0., 0., 1.)),
            container(top_cards).padding(pad(24., 0., 0., 0.)),
            container(week_chart_card).padding(pad(14., 0., 0., 0.)),
            container(today_timeline_card).padding(pad(14., 0., 0., 0.)),
            container(events_card).padding(pad(14., 0., 0., 0.)),
            container(label(footer_note, 12, k.tertiary)).padding(pad(18., 0., 16., 2.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 16., 20.));

        scrollable(
            container(content)
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Left),
        )
        .height(Length::Fill)
        .style(rail(k))
        .into()
    }

    fn build_events_and_calibration_card(&self, k: Colors) -> El<'_> {
        let snap = &self.logtime.snap;

        // Top header: SESSIONS & CALIBRATION + action buttons
        let header = row![
            caption(k, "SESSIONS & SCHOOL CALIBRATION"),
            fill_w(),
            btn(
                k,
                Btn::Push,
                Some(Icon::List),
                "Copy summary",
                Some(Msg::LogTimeCopySummary),
            ),
            btn(
                k,
                Btn::Push,
                Some(Icon::ExternalLink),
                "Open events.log",
                Some(Msg::LogTimeOpenLog),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        // Today gross vs locked vs active breakdown strip
        let summary_strip = container(
            row![
                metric_pill(k, "Gross today", format_hms(snap.today_gross_secs), k.text),
                container(Space::new().width(1).height(26)).style(fill(k.separator, 0.)),
                metric_pill(
                    k,
                    "Locked (cut)",
                    format_hms(snap.today_locked_secs),
                    k.secondary
                ),
                container(Space::new().width(1).height(26)).style(fill(k.separator, 0.)),
                metric_pill(k, "Net active", format_hms(snap.today_secs), k.accent),
            ]
            .spacing(18)
            .align_y(Alignment::Center),
        )
        .padding([10, 14])
        .width(Length::Fill)
        .style(fill(alpha(k.track, 0.55), 10.));

        // Intra comparison input row
        let admin_input = field(k, "Intra month (e.g. 72:05)", &self.logtime.admin_input)
            .on_input(Msg::LogTimeAdminInput)
            .on_submit(Msg::LogTimeSaveAdmin)
            .width(Length::Fixed(185.));

        let mut calib_row = row![
            column![
                strong("Compare with school Intra", 12, k.text),
                label(
                    "Enter the monthly hours shown by the administration to track any delta.",
                    11,
                    k.tertiary
                ),
            ]
            .spacing(2)
            .width(Length::Fill),
            admin_input,
            btn(k, Btn::Push, None, "Save", Some(Msg::LogTimeSaveAdmin)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if snap.admin_month_mins.is_some() {
            calib_row = calib_row.push(btn(
                k,
                Btn::Plain,
                Some(Icon::X),
                "",
                Some(Msg::LogTimeClearAdmin),
            ));
        }

        let mut col = column![header, summary_strip, calib_row].spacing(14);

        if let Some((msg, at)) = &self.logtime.feedback {
            if at.elapsed().as_secs() < 6 {
                col = col.push(label(msg, 11, k.accent));
            }
        }

        col = col.push(hline(k));
        col = col.push(caption(k, "RECENT LOGIN · LOCK · LOGOUT EVENTS"));

        if snap.recent_events.is_empty() {
            col = col.push(label(
                "Session events will appear here as you log in, lock the screen, and log out.",
                12,
                k.tertiary,
            ));
        } else {
            let mut list = Column::new().spacing(6);
            for ev in snap.recent_events.iter().take(16) {
                list = list.push(render_event_row(k, ev));
            }
            col = col.push(list);
        }

        glass::panel(
            k,
            16.,
            None,
            container(col).padding([18, 22]).width(Length::Fill),
        )
    }
}

fn stat_card<'a>(k: Colors, big: String, sub: El<'a>) -> El<'a> {
    glass::panel(
        k,
        16.,
        None,
        container(column![text(big).size(32).color(k.text).font(serif_font()), sub,].spacing(6))
            .padding([18, 20])
            .width(Length::Fill),
    )
}

fn metric_pill<'a>(k: Colors, title: &'static str, val: String, val_color: Color) -> El<'a> {
    column![label(title, 10, k.tertiary), strong(val, 13, val_color)]
        .spacing(2)
        .width(Length::Fill)
        .into()
}

fn build_week_card<'a>(k: Colors, week_days: &[u64; 7], week_avg_secs: u64) -> El<'a> {
    let today_idx = Local::now().date_naive().weekday().num_days_from_monday() as usize;
    let max_secs = (*week_days.iter().max().unwrap_or(&0)).max(4 * 3600) as f32;
    const BAR_MAX_H: f32 = 88.;
    const BAR_MIN_EMPTY: f32 = 6.;

    let past_bar_color = if k.dark { rgb(0x413f3b) } else { rgb(0xe5e0d4) };

    let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let mut bars = Row::new().spacing(18).align_y(Alignment::End);

    for (i, &secs) in week_days.iter().enumerate() {
        let is_today = i == today_idx;
        let h = if secs == 0 {
            BAR_MIN_EMPTY
        } else {
            ((secs as f32 / max_secs) * BAR_MAX_H).clamp(14., BAR_MAX_H)
        };
        let radius = if secs == 0 { 3. } else { 8. };
        let bar_color = if is_today {
            k.accent
        } else if secs > 0 {
            past_bar_color
        } else {
            k.track
        };
        let day_label: El<'a> = if is_today {
            strong(names[i], 11, k.accent).into()
        } else {
            label(names[i], 11, k.secondary).into()
        };
        bars = bars.push(
            column![
                container(Space::new().width(36).height(h)).style(fill(bar_color, radius)),
                day_label,
            ]
            .spacing(8)
            .align_x(Alignment::Center)
            .width(Length::Fill),
        );
    }

    let top = row![
        caption(k, "THIS WEEK"),
        fill_w(),
        label(
            format!("Average {} a day", format_hm(week_avg_secs, false)),
            12,
            k.secondary
        ),
    ]
    .align_y(Alignment::Center);

    glass::panel(
        k,
        16.,
        None,
        container(
            column![
                top,
                container(bars)
                    .height(BAR_MAX_H + 34.)
                    .align_y(alignment::Vertical::Bottom)
                    .padding(pad(14., 8., 0., 8.)),
            ]
            .spacing(8),
        )
        .padding([18, 22])
        .width(Length::Fill),
    )
}

fn build_today_card<'a>(
    k: Colors,
    first_start: Option<i64>,
    locked_secs: u64,
    segments: &[TimelineSegment],
) -> El<'a> {
    let now_dt = Local::now();
    let today = now_dt.date_naive();
    let day_midnight = today
        .and_hms_opt(0, 0, 0)
        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| now_dt.timestamp() - (now_dt.num_seconds_from_midnight() as i64));

    // Default timeline window 08:00..20:00, expanding automatically if the user
    // started earlier or worked past 20:00!
    let first_hour = first_start
        .and_then(|ts| Local.timestamp_opt(ts, 0).single())
        .map(|dt| dt.hour() as i64)
        .unwrap_or(8);
    let last_hour = segments
        .last()
        .and_then(|seg| Local.timestamp_opt(seg.end, 0).single())
        .map(|dt| (dt.hour() as i64) + i64::from(dt.minute() > 0 || dt.second() > 0))
        .unwrap_or(20);

    let start_hour = first_hour.min(8).clamp(0, 20);
    let end_hour = last_hour.max(20).clamp((start_hour + 4).min(24), 24);

    let win_start = day_midnight + start_hour * 3600;
    let win_end = day_midnight + end_hour * 3600;

    let started_str = match first_start.and_then(|ts| Local.timestamp_opt(ts, 0).single()) {
        Some(dt) => format!("Started {:02}:{:02}", dt.hour(), dt.minute()),
        None => "No session yet today".to_string(),
    };

    let top = row![
        caption(k, "TODAY"),
        fill_w(),
        strong(started_str, 12, k.secondary),
    ]
    .align_y(Alignment::Center);

    let bar_canvas = clean_canvas(
        canvas::Canvas::new(TimelineProgram {
            k,
            win_start,
            win_end,
            segments: segments.to_vec(),
        })
        .width(Length::Fill)
        .height(Length::Fixed(18.)),
    );

    // 5 evenly spaced axis ticks matching 08:00 .. 11:00 .. 14:00 .. 17:00 .. 20:00
    let span_mins = ((end_hour - start_hour) * 60).max(60);
    let mut ticks_row = Row::new().width(Length::Fill);
    for i in 0..5 {
        let mins = start_hour * 60 + (span_mins * i) / 4;
        let hh = mins / 60;
        let mm = mins % 60;
        let tick_lbl = label(format!("{hh:02}:{mm:02}"), 11, k.secondary);
        let align = match i {
            0 => alignment::Horizontal::Left,
            4 => alignment::Horizontal::Right,
            _ => alignment::Horizontal::Center,
        };
        ticks_row = ticks_row.push(container(tick_lbl).width(Length::Fill).align_x(align));
    }

    let locked_legend = if locked_secs >= 60 {
        format!("Locked ({})", format_hm(locked_secs, false))
    } else {
        "Locked".to_string()
    };

    let legend = row![
        row![
            container(Space::new().width(11).height(11)).style(fill(k.accent, 3.)),
            label("In use", 12, k.secondary),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
        row![
            clean_canvas(
                canvas::Canvas::new(StripedSwatch { k })
                    .width(Length::Fixed(12.))
                    .height(Length::Fixed(12.)),
            ),
            label(locked_legend, 12, k.secondary),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    ]
    .spacing(18)
    .align_y(Alignment::Center);

    glass::panel(
        k,
        16.,
        None,
        container(
            column![
                top,
                container(bar_canvas).padding(pad(8., 0., 0., 0.)),
                ticks_row,
                container(legend).padding(pad(4., 0., 0., 0.)),
            ]
            .spacing(8),
        )
        .padding([18, 22])
        .width(Length::Fill),
    )
}

fn render_event_row<'a>(k: Colors, ev: &SessionEvent) -> El<'a> {
    let now_today = Local::now().date_naive();
    let ts_text = Local
        .timestamp_opt(ev.at, 0)
        .single()
        .map(|dt| {
            if dt.date_naive() == now_today {
                format!(
                    "Today {:02}:{:02}:{:02}",
                    dt.hour(),
                    dt.minute(),
                    dt.second()
                )
            } else {
                dt.format("%b %d %H:%M:%S").to_string()
            }
        })
        .unwrap_or_else(|| ev.at.to_string());

    let (badge_color, title_str, detail_str) = match &ev.kind {
        EventKind::Login { source } => (
            k.success,
            "Logged in",
            format!("session {} · {}", ev.session, source.as_str()),
        ),
        EventKind::Lock => (
            k.warning,
            "Screen locked",
            format!("session {}", ev.session),
        ),
        EventKind::Unlock { locked_secs } => (
            k.accent,
            "Unlocked",
            format!("was locked {}", format_hms(*locked_secs)),
        ),
        EventKind::Logout {
            kind,
            active_secs,
            locked_secs,
        } => (
            k.tertiary,
            "Logged out",
            format!(
                "{} · active {} · locked {}",
                kind.label(),
                format_hm(*active_secs, true),
                format_hm(*locked_secs, false),
            ),
        ),
    };

    container(
        row![
            dot(badge_color, 7.),
            strong(title_str, 12, k.text),
            container(mono(ev.host.clone(), k.secondary))
                .padding([1, 6])
                .style(fill(k.track, 5.)),
            label(detail_str, 12, k.secondary),
            fill_w(),
            mono(ts_text, k.tertiary),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([7, 10])
    .width(Length::Fill)
    .style(fill(alpha(k.track, 0.35), 8.))
    .into()
}

// ---------------------------------------------------------------------------
// Canvas renderers for Today's segmented timeline bar & striped legend swatch
// ---------------------------------------------------------------------------

struct TimelineProgram {
    k: Colors,
    win_start: i64,
    win_end: i64,
    segments: Vec<TimelineSegment>,
}

impl canvas::Program<Msg> for TimelineProgram {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        if w <= 2. || h <= 2. || self.win_end <= self.win_start {
            return vec![frame.into_geometry()];
        }

        let r = (h * 0.5).min(9.);
        // Rounded track background
        let track = CanvasPath::rounded_rectangle(Point::ORIGIN, Size::new(w, h), r.into());
        frame.fill(&track, self.k.track);

        let locked_bg = if self.k.dark {
            rgb(0x3a3834)
        } else {
            rgb(0xe8e3d8)
        };
        let stripe_col = if self.k.dark {
            alpha(Color::WHITE, 0.14)
        } else {
            rgb(0xd5cfc2)
        };

        let span = (self.win_end - self.win_start) as f32;
        for seg in &self.segments {
            let s = seg.start.clamp(self.win_start, self.win_end);
            let e = seg.end.clamp(self.win_start, self.win_end);
            if e <= s {
                continue;
            }
            let x0 = ((s - self.win_start) as f32 / span) * w;
            let x1 = (((e - self.win_start) as f32 / span) * w)
                .max(x0 + 2.0)
                .min(w);
            let sw = x1 - x0;

            match seg.kind {
                SegmentKind::InUse => {
                    let rect = CanvasPath::rectangle(Point::new(x0, 0.), Size::new(sw, h));
                    frame.fill(&rect, self.k.accent);
                }
                SegmentKind::Locked => {
                    let rect = CanvasPath::rectangle(Point::new(x0, 0.), Size::new(sw, h));
                    frame.fill(&rect, locked_bg);
                    draw_clipped_stripes(&mut frame, x0, x1, h, stripe_col);
                }
            }
        }

        // Round the outer left & right caps cleanly over edge segments by masking
        // the 4 tiny corner triangles with `k.surface` (card background).
        let card_bg = if self.k.dark {
            Color::from_rgb8(48, 48, 46)
        } else {
            Color::WHITE
        };
        mask_pill_corners(&mut frame, w, h, r, card_bg);

        vec![frame.into_geometry()]
    }
}

fn draw_clipped_stripes(frame: &mut Frame, x0: f32, x1: f32, h: f32, color: Color) {
    let step = 8.0f32;
    let stroke = Stroke::default().with_color(color).with_width(2.2);
    let mut c = (x0 - h).floor();
    while c < x1 + h {
        // Line equation: x - y = c  =>  x(y) = c + y  for y in [0, h]
        // Clip to x in [x0, x1]: y in [x0 - c, x1 - c] intersected with [0, h]
        let ya = (x0 - c).max(0.0);
        let yb = (x1 - c).min(h);
        if yb > ya {
            let p0 = Point::new(c + ya, ya);
            let p1 = Point::new(c + yb, yb);
            frame.stroke(&CanvasPath::line(p0, p1), stroke);
        }
        c += step;
    }
}

fn mask_pill_corners(frame: &mut Frame, w: f32, h: f32, r: f32, bg: Color) {
    // Left top & bottom corners, right top & bottom corners outside radius `r`
    let steps = 10usize;
    for (cx, cy, sx, sy) in [
        (r, r, -1.0f32, -1.0f32),
        (r, h - r, -1.0, 1.0),
        (w - r, r, 1.0, -1.0),
        (w - r, h - r, 1.0, 1.0),
    ] {
        let corner_x = cx + sx * r;
        let corner_y = cy + sy * r;
        let path = CanvasPath::new(|b| {
            b.move_to(Point::new(corner_x, corner_y));
            b.line_to(Point::new(cx + sx * r, cy));
            for i in 1..=steps {
                let theta = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let px = cx + sx * r * theta.cos();
                let py = cy + sy * r * theta.sin();
                b.line_to(Point::new(px, py));
            }
            b.close();
        });
        frame.fill(&path, bg);
    }
}

struct StripedSwatch {
    k: Colors,
}

impl canvas::Program<Msg> for StripedSwatch {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let bg = if self.k.dark {
            rgb(0x3a3834)
        } else {
            rgb(0xe8e3d8)
        };
        let stripe = if self.k.dark {
            alpha(Color::WHITE, 0.18)
        } else {
            rgb(0xcfc8b9)
        };
        frame.fill(
            &CanvasPath::rounded_rectangle(Point::ORIGIN, Size::new(w, h), 6.0.into()),
            bg,
        );
        draw_clipped_stripes(&mut frame, 0.0, w, h, stripe);
        let card_bg = if self.k.dark {
            Color::from_rgb8(48, 48, 46)
        } else {
            Color::WHITE
        };
        mask_pill_corners(&mut frame, w, h, 6.0, card_bg);
        vec![frame.into_geometry()]
    }
}
