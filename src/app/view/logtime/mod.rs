//! The Log Time tab: Today / This week / This month summary cards, weekly bar
//! chart, and segmented Today timeline (`In use` vs striped `Locked`).

use super::{
    widgets::{caption, dot, fill_w, label, strong},
    El,
};
use crate::{
    app::{glass, App, Msg},
    layers::clean_canvas,
    theme::{alpha, boxed, button_paint, fill, pad, rail, rgb, serif_font, Btn, Colors},
};
use beaucold::logtime::{
    format_hm, DayStatus, SegmentKind, TimelineSegment, WeekView, WEEKDAY_NAMES,
};
use chrono::{Local, TimeZone, Timelike};
use iced::{
    alignment, mouse,
    widget::{
        button,
        canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke},
        column, container, row, scrollable, text, Row, Space,
    },
    Alignment, Color, Length, Point, Rectangle, Renderer, Size, Theme,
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

        // 3. TODAY timeline card
        let today_timeline_card = build_today_card(
            k,
            snap.today_first_start,
            snap.today_locked_secs,
            &snap.today_segments,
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

    let mut bars = Row::new().spacing(18).align_y(Alignment::End);

    for slot in &week.slots {
        let name = WEEKDAY_NAMES[(slot.weekday % 7) as usize];
        let prop_h = ((slot.active_secs as f32 / max_secs) * BAR_MAX_H).clamp(14., BAR_MAX_H);

        let (bar_box, day_label): (El<'a>, El<'a>) = match slot.status {
            DayStatus::Today => {
                let h = if slot.active_secs == 0 { 10. } else { prop_h };
                let r = if slot.active_secs == 0 { 5. } else { 8. };
                (
                    container(Space::new().width(36).height(h))
                        .style(fill(k.accent, r))
                        .into(),
                    strong(name, 11, k.accent).into(),
                )
            }
            DayStatus::Counted => {
                let h = if slot.active_secs == 0 { 8. } else { prop_h };
                let r = if slot.active_secs == 0 { 4. } else { 8. };
                (
                    container(Space::new().width(36).height(h))
                        .style(fill(counted_bar_color, r))
                        .into(),
                    label(name, 11, k.secondary).into(),
                )
            }
            DayStatus::Untracked => (
                container(Space::new().width(36).height(14.))
                    .style(boxed(untracked_fill, untracked_edge, 1., 6.))
                    .into(),
                label(name, 11, untracked_text).into(),
            ),
            DayStatus::Upcoming => (
                container(Space::new().width(36).height(5.))
                    .style(fill(k.track, 2.5))
                    .into(),
                label(name, 11, k.tertiary).into(),
            ),
        };

        bars = bars.push(
            column![bar_box, day_label]
                .spacing(8)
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
                container(bars)
                    .height(BAR_MAX_H + 34.)
                    .align_y(alignment::Vertical::Bottom)
                    .padding(pad(14., 8., 0., 8.)),
                container(footer).padding(pad(8., 0., 0., 0.)),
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

    // Full 24-hour day window (00:00..24:00) since campus clusters are open 24/7.
    let win_start = day_midnight;
    let win_end = today
        .succ_opt()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
        .map(|dt| dt.timestamp())
        .unwrap_or(day_midnight + 24 * 3600);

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

    // 5 axis ticks placed at exact 0%, 25%, 50%, 75%, 100% of the 24h bar
    // (portions 1 + 2 + 2 + 2 + 1 = 8 so 06:00 centers at 2/8 and 18:00 at 6/8).
    let mut ticks_row = Row::new().width(Length::Fill);
    for (tick, portion, align) in [
        ("00:00", 1u16, alignment::Horizontal::Left),
        ("06:00", 2, alignment::Horizontal::Center),
        ("12:00", 2, alignment::Horizontal::Center),
        ("18:00", 2, alignment::Horizontal::Center),
        ("24:00", 1, alignment::Horizontal::Right),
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
