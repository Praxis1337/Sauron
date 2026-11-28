//! The Log Time tab: Today / This week / This month summary cards, weekly bar
//! chart, and segmented Today timeline (`In use` vs striped `Locked`).

use super::{
    widgets::{caption, dot, fill_w, label, strong},
    El,
};
use crate::{
    app::{glass, App, Msg, TimelineHalf},
    layers::clean_canvas,
    theme::{
        alpha, boxed, button_paint, fill, mix, pad, rail, rgb, serif_font, ui_font, Btn, Colors,
    },
};
use beaucold::logtime::{
    format_hm, DayStatus, SegmentKind, TimelineSegment, WeekView, WEEKDAY_NAMES,
};
use chrono::{Duration, Local, NaiveDate, TimeZone, Timelike};
use iced::{
    alignment, font, mouse,
    widget::{
        button,
        canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke},
        column, container, row, scrollable, text, Row, Space,
    },
    Alignment, Color, Event, Length, Point, Rectangle, Renderer, Size, Theme,
};

impl App {
    pub(in crate::app::view) fn log_time(&self, k: Colors) -> El<'_> {
        let snap = &self.logtime.snap;
        let week = snap.week_for(self.c.week_start);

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
            format_hm(week.total_secs, true),
            label(
                format!(
                    "This week · from {}",
                    WEEKDAY_NAMES[(self.c.week_start % 7) as usize]
                ),
                12,
                k.secondary,
            )
            .into(),
        );
        let month_card = stat_card(
            k,
            format_hm(snap.month_secs, true),
            label("This month", 12, k.secondary).into(),
        );

        let top_cards: El<'_> = if self.content_width() < 560. {
            column![today_card, week_card, month_card]
                .spacing(10)
                .into()
        } else {
            row![today_card, week_card, month_card].spacing(12).into()
        };

        // 2. THIS WEEK bar chart card (with week-start selector & untracked day indicator)
        let week_chart_card =
            build_week_card(k, &week, self.c.week_start, self.content_width() < 640.);

        // 3. TODAY timeline card (two switchable 12h windows: 08:00–20:00 and 20:00–08:00)
        let timeline_segs = if snap.timeline_segments.is_empty() {
            &snap.today_segments
        } else {
            &snap.timeline_segments
        };
        let today_timeline_card = build_today_card(
            k,
            snap.today_first_start,
            snap.today_locked_secs,
            timeline_segs,
            self.logtime.timeline_half,
        );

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
            container(
                row![
                    label("Counted on this post while BeauCold runs.", 12, k.tertiary),
                    fill_w(),
                    button(label("How it works", 12, k.secondary))
                        .padding([2, 6])
                        .on_press(Msg::LogTimeShowSetup)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .align_y(Alignment::Center),
            )
            .padding(pad(20., 0., 16., 2.)),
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
}

/// Reusable 7-day pill selector (`Sun`..`Sat`) shared by the Log time tab and
/// Step 3 of the first-time Log time setup popup.
pub(in crate::app::view) fn week_start_pills<'a>(k: Colors, week_start: u8) -> El<'a> {
    let active_ws = week_start % 7;
    let picker_bg = if k.dark { rgb(0x272624) } else { rgb(0xf2efe6) };
    let mut pills = Row::new().spacing(2).align_y(Alignment::Center);
    for &d in &[6u8, 0, 1, 2, 3, 4, 5] {
        let selected = d == active_ws;
        let lbl: El<'a> = if selected {
            strong(WEEKDAY_NAMES[d as usize], 11, k.text).into()
        } else {
            label(WEEKDAY_NAMES[d as usize], 11, k.secondary).into()
        };
        pills = pills.push(
            button(lbl)
                .padding([4, 8])
                .on_press(Msg::LogTimeSetWeekStart(d))
                .style(button_paint(k, Btn::Nav(selected))),
        );
    }
    container(pills)
        .padding(3)
        .style(fill(picker_bg, 10.))
        .into()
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

fn format_day_bar_dur(secs: u64) -> String {
    let total_mins = secs / 60;
    let h = total_mins / 60;
    let m = total_mins % 60;
    if h > 0 && m > 0 {
        format!("{h}h {m}m")
    } else if h > 0 {
        format!("{h}h")
    } else if m > 0 {
        format!("{m}m")
    } else {
        "0m".to_string()
    }
}

fn build_week_card<'a>(k: Colors, week: &WeekView, week_start: u8, narrow: bool) -> El<'a> {
    let max_secs = week
        .slots
        .iter()
        .map(|s| s.active_secs)
        .max()
        .unwrap_or(0)
        .max(4 * 3600) as f32;
    const BAR_MAX_H: f32 = 88.;

    let counted_bar_color = if k.dark { rgb(0x4a4742) } else { rgb(0xe5e0d4) };
    let untracked_fill = alpha(k.warning, if k.dark { 0.20 } else { 0.14 });
    let untracked_edge = alpha(k.warning, if k.dark { 0.58 } else { 0.48 });
    let untracked_text = alpha(k.warning, if k.dark { 0.90 } else { 0.85 });

    let today = Local::now().date_naive();
    let today_slot_idx = week
        .slots
        .iter()
        .position(|s| s.status == DayStatus::Today)
        .unwrap_or(0);

    let mut bars = Row::new().spacing(12).align_y(Alignment::End);

    for (i, slot) in week.slots.iter().enumerate() {
        let name = WEEKDAY_NAMES[(slot.weekday % 7) as usize];
        let date_str = (today + Duration::days(i as i64 - today_slot_idx as i64))
            .format("%b %-d")
            .to_string();
        let prop_h = ((slot.active_secs as f32 / max_secs) * BAR_MAX_H).clamp(14., BAR_MAX_H);

        let (dur_label, bar_box, day_label): (El<'a>, El<'a>, El<'a>) = match slot.status {
            DayStatus::Today => {
                let h = if slot.active_secs == 0 { 10. } else { prop_h };
                let r = if slot.active_secs == 0 { 5. } else { 8. };
                (
                    strong(format_day_bar_dur(slot.active_secs), 11, k.accent).into(),
                    container(Space::new().width(36).height(h))
                        .style(fill(k.accent, r))
                        .into(),
                    strong(name, 12, k.accent).into(),
                )
            }
            DayStatus::Counted => {
                let h = if slot.active_secs == 0 { 8. } else { prop_h };
                let r = if slot.active_secs == 0 { 4. } else { 8. };
                (
                    label(format_day_bar_dur(slot.active_secs), 11, k.secondary).into(),
                    container(Space::new().width(36).height(h))
                        .style(fill(counted_bar_color, r))
                        .into(),
                    strong(name, 12, k.text).into(),
                )
            }
            DayStatus::Untracked => (
                label("—", 11, untracked_text).into(),
                container(Space::new().width(36).height(14.))
                    .style(boxed(untracked_fill, untracked_edge, 1., 6.))
                    .into(),
                label(name, 12, untracked_text).into(),
            ),
            DayStatus::Upcoming => (
                label("—", 11, k.tertiary).into(),
                container(Space::new().width(36).height(5.))
                    .style(fill(k.track, 2.5))
                    .into(),
                label(name, 12, k.secondary).into(),
            ),
        };

        bars = bars.push(
            column![
                dur_label,
                container(bar_box)
                    .height(BAR_MAX_H)
                    .align_y(alignment::Vertical::Bottom),
                column![day_label, label(date_str, 10, k.tertiary)]
                    .spacing(2)
                    .align_x(Alignment::Center),
            ]
            .spacing(10)
            .align_x(Alignment::Center)
            .width(Length::Fill),
        );
    }

    let top = row![
        caption(k, "THIS WEEK"),
        fill_w(),
        label(
            format!("Average {} a day", format_hm(week.avg_secs, false)),
            12,
            k.secondary
        ),
    ]
    .align_y(Alignment::Center);

    // Compact week-start day picker (`Sun`, `Mon`, `Tue`, `Wed`, `Thu`, `Fri`, `Sat`)
    let selector = row![
        label("Week starts", 11, k.tertiary),
        week_start_pills(k, week_start),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let footer: El<'a> = if week.has_untracked_past {
        let untracked_legend = row![
            container(Space::new().width(11).height(11)).style(boxed(
                untracked_fill,
                untracked_edge,
                1.,
                3.
            )),
            label("Not tracked (app wasn't active)", 11, k.secondary),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if narrow {
            column![selector, untracked_legend].spacing(8).into()
        } else {
            row![selector, fill_w(), untracked_legend]
                .align_y(Alignment::Center)
                .into()
        }
    } else {
        row![selector].align_y(Alignment::Center).into()
    };

    glass::panel(
        k,
        16.,
        None,
        container(
            column![
                top,
                container(bars).padding(pad(14., 4., 2., 4.)),
                container(footer).padding(pad(8., 0., 0., 0.)),
            ]
            .spacing(8),
        )
        .padding([18, 22])
        .width(Length::Fill),
    )
}

fn local_hour_ts(date: NaiveDate, hour: u32) -> Option<i64> {
    date.and_hms_opt(hour, 0, 0)
        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
        .map(|dt| dt.timestamp())
}

fn build_today_card<'a>(
    k: Colors,
    first_start: Option<i64>,
    locked_secs: u64,
    segments: &[TimelineSegment],
    selected_half: Option<TimelineHalf>,
) -> El<'a> {
    let now_dt = Local::now();
    let today = now_dt.date_naive();
    let hour = now_dt.hour();
    let day_midnight = local_hour_ts(today, 0)
        .unwrap_or_else(|| now_dt.timestamp() - (now_dt.num_seconds_from_midnight() as i64));

    // Default to whichever 12-hour half we are currently in (`08:00..20:00` vs `20:00..08:00`).
    let default_half = if (8..20).contains(&hour) {
        TimelineHalf::Day
    } else {
        TimelineHalf::Night
    };
    let active_half = selected_half.unwrap_or(default_half);

    let day_start = local_hour_ts(today, 8).unwrap_or(day_midnight + 8 * 3600);
    let day_end = local_hour_ts(today, 20).unwrap_or(day_midnight + 20 * 3600);
    let prev_night_start =
        local_hour_ts(today - Duration::days(1), 20).unwrap_or(day_midnight - 4 * 3600);
    let next_morning_end =
        local_hour_ts(today + Duration::days(1), 8).unwrap_or(day_midnight + 32 * 3600);

    let (win_start, win_end, ticks) = match active_half {
        TimelineHalf::Day => (
            day_start,
            day_end,
            ["08:00", "11:00", "14:00", "17:00", "20:00"],
        ),
        TimelineHalf::Night => {
            // Between 00:00..08:00 we are in the overnight window that started yesterday at 20:00.
            // During 08:00..20:00, if the user worked last night / early this morning, show that
            // overnight window; otherwise show tonight's 20:00..08:00 window.
            let has_prev_night = segments
                .iter()
                .any(|s| s.end > prev_night_start && s.start < day_start);
            let (ns, ne) = if hour < 8 || (hour < 20 && has_prev_night) {
                (prev_night_start, day_start)
            } else {
                (day_end, next_morning_end)
            };
            (ns, ne, ["20:00", "23:00", "02:00", "05:00", "08:00"])
        }
    };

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
        .height(Length::Fixed(TIMELINE_CANVAS_H)),
    );

    // 5 axis ticks placed at exact 0%, 25%, 50%, 75%, 100% of the 12h bar
    // (portions 1 + 2 + 2 + 2 + 1 = 8 so intermediate ticks align cleanly).
    let mut ticks_row = Row::new().width(Length::Fill);
    for (tick, portion, align) in [
        (ticks[0], 1u16, alignment::Horizontal::Left),
        (ticks[1], 2, alignment::Horizontal::Center),
        (ticks[2], 2, alignment::Horizontal::Center),
        (ticks[3], 2, alignment::Horizontal::Center),
        (ticks[4], 1, alignment::Horizontal::Right),
    ] {
        let tick_lbl = label(tick, 11, k.secondary);
        ticks_row = ticks_row.push(
            container(tick_lbl)
                .width(Length::FillPortion(portion))
                .align_x(align),
        );
    }

    let locked_legend = if locked_secs >= 60 {
        format!("Locked ({})", format_hm(locked_secs, false))
    } else {
        "Locked".to_string()
    };

    // Two minimal dot-switch buttons (click to switch between 08:00–20:00 and 20:00–08:00).
    let picker_bg = if k.dark { rgb(0x272624) } else { rgb(0xf2efe6) };
    let switch_dot = |half: TimelineHalf| -> El<'a> {
        let selected = active_half == half;
        let dot_color = if selected { k.accent } else { k.tertiary };
        button(dot(dot_color, 6.))
            .padding([5, 7])
            .on_press(Msg::LogTimeTimelineHalf(half))
            .style(button_paint(k, Btn::Nav(selected)))
            .into()
    };
    let window_switch = container(
        row![
            switch_dot(TimelineHalf::Day),
            switch_dot(TimelineHalf::Night),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding(3)
    .style(fill(picker_bg, 9.));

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
        fill_w(),
        window_switch,
    ]
    .spacing(16)
    .align_y(Alignment::Center);

    glass::panel(
        k,
        16.,
        None,
        container(
            column![
                top,
                bar_canvas,
                ticks_row,
                container(legend).padding(pad(4., 0., 0., 0.)),
            ]
            .spacing(6),
        )
        .padding([18, 22])
        .width(Length::Fill),
    )
}

// ---------------------------------------------------------------------------
// Canvas renderers for Today's segmented timeline bar & striped legend swatch
// ---------------------------------------------------------------------------

const TIMELINE_BAR_Y: f32 = 28.;
const TIMELINE_BAR_H: f32 = 18.;
const TIMELINE_CANVAS_H: f32 = TIMELINE_BAR_Y + TIMELINE_BAR_H;

struct TimelineProgram {
    k: Colors,
    win_start: i64,
    win_end: i64,
    segments: Vec<TimelineSegment>,
}

impl TimelineProgram {
    fn segment_x_range(&self, seg: &TimelineSegment, w: f32) -> Option<(f32, f32)> {
        let span = (self.win_end - self.win_start) as f32;
        if span <= 0. || w <= 2. {
            return None;
        }
        let s = seg.start.clamp(self.win_start, self.win_end);
        let e = seg.end.clamp(self.win_start, self.win_end);
        if e <= s {
            return None;
        }
        let x0 = ((s - self.win_start) as f32 / span) * w;
        let x1 = (((e - self.win_start) as f32 / span) * w)
            .max(x0 + 2.0)
            .min(w);
        Some((x0, x1))
    }

    fn hit_segment(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let pos = cursor.position_in(bounds)?;
        if pos.y < TIMELINE_BAR_Y - 4. || pos.y > TIMELINE_BAR_Y + TIMELINE_BAR_H + 4. {
            return None;
        }
        let w = bounds.width;
        let mut nearest: Option<(usize, f32)> = None;
        for (idx, seg) in self.segments.iter().enumerate() {
            let Some((x0, x1)) = self.segment_x_range(seg, w) else {
                continue;
            };
            if pos.x >= x0 && pos.x <= x1 {
                return Some(idx);
            }
            let dist = if pos.x < x0 { x0 - pos.x } else { pos.x - x1 };
            if dist <= 4.0 && nearest.is_none_or(|(_, best)| dist < best) {
                nearest = Some((idx, dist));
            }
        }
        nearest.map(|(idx, _)| idx)
    }
}

fn format_clock(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0).single() {
        Some(dt) => format!("{:02}:{:02}", dt.hour(), dt.minute()),
        None => "--:--".to_string(),
    }
}

fn format_segment_tooltip(seg: &TimelineSegment) -> String {
    let kind = match seg.kind {
        SegmentKind::InUse => "In use",
        SegmentKind::Locked => "Locked",
    };
    let start = format_clock(seg.start);
    let end = format_clock(seg.end);
    let secs = (seg.end - seg.start).max(0) as u64;
    let dur = if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format_hm(secs, false)
    };
    format!("{kind} · {start} – {end} ({dur})")
}

impl canvas::Program<Msg> for TimelineProgram {
    type State = Option<usize>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Msg>> {
        if matches!(
            event,
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
        ) {
            let next = self.hit_segment(bounds, cursor);
            if *state != next {
                *state = next;
                return Some(canvas::Action::request_redraw());
            }
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.is_some() || self.hit_segment(bounds, cursor).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let y0 = TIMELINE_BAR_Y;
        let h = TIMELINE_BAR_H;
        if w <= 2. || bounds.height < TIMELINE_CANVAS_H - 1. || self.win_end <= self.win_start {
            return vec![frame.into_geometry()];
        }

        let hovered = self.hit_segment(bounds, cursor).or(*state);

        let r = (h * 0.5).min(9.);
        let track = CanvasPath::rounded_rectangle(Point::new(0., y0), Size::new(w, h), r.into());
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

        let mut hovered_span: Option<(f32, f32, TimelineSegment)> = None;

        for (idx, seg) in self.segments.iter().enumerate() {
            let Some((x0, x1)) = self.segment_x_range(seg, w) else {
                continue;
            };
            let sw = x1 - x0;
            let is_hov = hovered == Some(idx);
            if is_hov {
                hovered_span = Some((x0, x1, *seg));
            }

            match seg.kind {
                SegmentKind::InUse => {
                    let col = if is_hov {
                        mix(
                            self.k.accent,
                            Color::WHITE,
                            if self.k.dark { 0.18 } else { 0.14 },
                        )
                    } else {
                        self.k.accent
                    };
                    let rect = CanvasPath::rectangle(Point::new(x0, y0), Size::new(sw, h));
                    frame.fill(&rect, col);
                }
                SegmentKind::Locked => {
                    let bg = if is_hov {
                        if self.k.dark {
                            rgb(0x4a4742)
                        } else {
                            rgb(0xded8ca)
                        }
                    } else {
                        locked_bg
                    };
                    let sc = if is_hov {
                        if self.k.dark {
                            alpha(Color::WHITE, 0.28)
                        } else {
                            rgb(0xbcb5a6)
                        }
                    } else {
                        stripe_col
                    };
                    let rect = CanvasPath::rectangle(Point::new(x0, y0), Size::new(sw, h));
                    frame.fill(&rect, bg);
                    draw_clipped_stripes(&mut frame, x0, x1, y0, h, sc);
                }
            }
        }

        let card_bg = if self.k.dark {
            Color::from_rgb8(48, 48, 46)
        } else {
            Color::WHITE
        };
        mask_pill_corners(&mut frame, w, y0, h, r, card_bg);

        if let Some((x0, x1, seg)) = hovered_span {
            let label_str = format_segment_tooltip(&seg);
            let pill_h = 22.0f32;
            let pill_w = ((label_str.chars().count() as f32) * 6.3 + 22.0)
                .clamp(120.0, (w - 4.0).max(120.0));
            let cx = ((x0 + x1) * 0.5).clamp(6.0, w - 6.0);
            let px = (cx - pill_w * 0.5).clamp(2.0, (w - pill_w - 2.0).max(2.0));
            let py = 1.0f32;

            let pill_bg = if self.k.dark {
                rgb(0x22211f)
            } else {
                rgb(0x26241f)
            };
            let pill_edge = if self.k.dark {
                rgb(0x4a4945)
            } else {
                rgb(0x3a3834)
            };
            let pill_fg = rgb(0xf5f4ef);

            let pill = CanvasPath::rounded_rectangle(
                Point::new(px, py),
                Size::new(pill_w, pill_h),
                6.0.into(),
            );
            frame.fill(&pill, pill_bg);
            frame.stroke(
                &pill,
                Stroke::default().with_color(pill_edge).with_width(1.0),
            );

            let caret_x = cx.clamp(px + 8.0, px + pill_w - 8.0);
            let caret = CanvasPath::new(|b| {
                b.move_to(Point::new(caret_x - 4.0, py + pill_h - 0.5));
                b.line_to(Point::new(caret_x + 4.0, py + pill_h - 0.5));
                b.line_to(Point::new(caret_x, py + pill_h + 4.0));
                b.close();
            });
            frame.fill(&caret, pill_bg);

            frame.fill_text(canvas::Text {
                content: label_str,
                position: Point::new(px + pill_w * 0.5, py + pill_h * 0.5 + 0.5),
                color: pill_fg,
                size: 11.0.into(),
                font: ui_font(font::Weight::Medium),
                align_x: text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}

fn draw_clipped_stripes(frame: &mut Frame, x0: f32, x1: f32, y0: f32, h: f32, color: Color) {
    let step = 8.0f32;
    let stroke = Stroke::default().with_color(color).with_width(2.2);
    let mut c = (x0 - h).floor();
    while c < x1 + h {
        let ya = (x0 - c).max(0.0);
        let yb = (x1 - c).min(h);
        if yb > ya {
            let p0 = Point::new(c + ya, y0 + ya);
            let p1 = Point::new(c + yb, y0 + yb);
            frame.stroke(&CanvasPath::line(p0, p1), stroke);
        }
        c += step;
    }
}

fn mask_pill_corners(frame: &mut Frame, w: f32, y0: f32, h: f32, r: f32, bg: Color) {
    let steps = 10usize;
    for (cx, cy, sx, sy) in [
        (r, y0 + r, -1.0f32, -1.0f32),
        (r, y0 + h - r, -1.0, 1.0),
        (w - r, y0 + r, 1.0, -1.0),
        (w - r, y0 + h - r, 1.0, 1.0),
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
        draw_clipped_stripes(&mut frame, 0.0, w, 0.0, h, stripe);
        let card_bg = if self.k.dark {
            Color::from_rgb8(48, 48, 46)
        } else {
            Color::WHITE
        };
        mask_pill_corners(&mut frame, w, 0.0, h, 6.0, card_bg);
        vec![frame.into_geometry()]
    }
}
