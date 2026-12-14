//! Log time. The summary always reflects the current week. Older days,
//! portal records and clock settings open in focused sheets.
use super::{
    widgets::{
        btn, chart_segments, dot, ease_in_out, ease_out, fill_w, label, since, strong, switch,
    },
    El,
};
use crate::{
    app::{
        attendo::{Command, Hours, Status},
        desktop_clock::Change,
        glass,
        types::LogRange,
        App, Msg, TimelineView,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, button_paint, fill, mix, pad, serif_font, ui_font, Btn, Colors},
};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone, Timelike};
use iced::{
    alignment, font, mouse,
    widget::{
        button,
        canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke},
        column, container, mouse_area, row, text, Column, Row, Space,
    },
    Alignment, Border, Color, Event, Length, Point, Rectangle, Renderer, Size, Theme,
};
use sauron::logtime::{format_hm, SegmentKind, TimelineSegment, WEEKDAY_NAMES};

fn offset(today: NaiveDate, start: u8) -> u32 {
    (today.weekday().num_days_from_monday() + 7 - u32::from(start % 7)) % 7
}

fn heading<'a>(k: Colors, name: impl ToString) -> El<'a> {
    row![
        text(name.to_string())
            .font(serif_font())
            .size(28)
            .color(k.text),
        fill_w(),
        btn(k, Btn::Plain, Some(Icon::X), "", Some(Msg::Close)).padding(7)
    ]
    .align_y(Alignment::Center)
    .into()
}

fn value<'a>(k: Colors, seconds: u64, size: u16) -> El<'a> {
    text(format_hm(seconds, true))
        .font(serif_font())
        .size(f32::from(size))
        .color(k.text)
        .into()
}

/// An uncounted day: a dashed outline at the hours tracked, drawn behind
/// nothing, so the week shows the day without adding it to the total.
struct GhostBar {
    color: Color,
}
impl canvas::Program<Msg> for GhostBar {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        use canvas::{stroke, LineDash};
        let mut frame = Frame::new(renderer, bounds.size());
        let w = (bounds.width - 1.5).max(1.);
        let h = (bounds.height - 1.5).max(1.);
        let rect = CanvasPath::rounded_rectangle(
            Point::new(0.75, 0.75),
            Size::new(w, h),
            6f32.min(w / 2.).min(h / 2.).into(),
        );
        frame.stroke(
            &rect,
            Stroke {
                style: stroke::Style::Solid(self.color),
                width: 1.5,
                line_dash: LineDash {
                    segments: &[4., 3.],
                    offset: 0,
                },
                ..Default::default()
            },
        );
        vec![frame.into_geometry()]
    }
}

fn ghost_bar<'a>(k: Colors, width: f32, height: f32) -> El<'a> {
    clean_canvas(
        canvas::Canvas::new(GhostBar { color: k.tertiary })
            .width(width)
            .height(height.max(6.)),
    )
}

/// A weekday name struck through, for a day Attendo didn't count.
fn struck<'a>(name: String, size: u16, color: Color) -> El<'a> {
    let span: iced::widget::text::Span<'a, (), iced::Font> = iced::widget::span(name)
        .strikethrough(true)
        .color(color)
        .size(f32::from(size));
    iced::widget::rich_text([span]).into()
}

struct GoalRing {
    k: Colors,
    fraction: f32,
}
impl canvas::Program<Msg> for GoalRing {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        use canvas::{path::Arc, stroke::LineCap};
        use std::f32::consts::{FRAC_PI_2, TAU};
        let mut frame = Frame::new(renderer, bounds.size());
        let size = bounds.width.min(bounds.height);
        if size < 1. {
            return vec![];
        }
        let center = frame.center();
        let radius = size * 0.415;
        let pen = Stroke::default()
            .with_width(size * 0.077)
            .with_line_cap(LineCap::Round);
        frame.stroke(
            &CanvasPath::circle(center, radius),
            pen.with_color(self.k.control_edge),
        );
        if self.fraction > 0. {
            let path = CanvasPath::new(|b| {
                b.arc(Arc {
                    center,
                    radius,
                    start_angle: iced::Radians(-FRAC_PI_2),
                    end_angle: iced::Radians(TAU * self.fraction - FRAC_PI_2),
                })
            });
            frame.stroke(&path, pen.with_color(self.k.accent));
        }
        vec![frame.into_geometry()]
    }
}

impl App {
    pub(super) fn log_time(&self, k: Colors) -> El<'_> {
        let snap = &self.logtime.snap;
        let hours = self.log_time_hours();
        let week = hours.week;
        let goal = self.weekly_goal_secs().max(1);
        let fraction = (week.total_secs as f32 / goal as f32).min(1.);
        let small = self.window_size.height < 665.;
        let narrow = self.content_width() < 615.;
        let size = if small || narrow { 32 } else { 46 };
        let ring = if narrow || small { 64. } else { 88. };
        let t = ease_out(since(self.tab_changed, 0.88));
        let dial = iced::widget::stack![
            clean_canvas(
                canvas::Canvas::new(GoalRing {
                    k,
                    fraction: fraction * t
                })
                .width(ring)
                .height(ring)
            ),
            container(strong(
                format!("{}%", (week.total_secs.min(goal) * 100) / goal),
                if narrow { 14 } else { 15 },
                k.text
            ))
            .center(ring)
        ];
        // The shared page heading, as on every page.
        let header = row![
            super::widgets::page_intro_sized(
                k,
                "Log time",
                "Time your session was in use. Locked time doesn't count.",
                if small { 32. } else { 40. },
            ),
            fill_w(),
            btn(
                k,
                Btn::Push,
                Some(Icon::Desktop),
                "Desktop clock",
                Some(Msg::LogTimeClock)
            )
        ]
        .align_y(Alignment::End);
        let status: String = if snap.currently_locked {
            "Screen locked".into()
        } else if hours.imported[0] {
            "Synced with Attendo".into()
        } else if let Some(at) = snap.today_first_start {
            format!("Counting since {}", format_clock(at))
        } else {
            "Waiting for a session".into()
        };
        // Today's share of what the week's goal still needs.
        let prefs = self.c.desktop_clock;
        let need = prefs
            .show_need
            .then(|| week.today_need(goal, prefs.need_weekdays))
            .flatten();
        let status = match need {
            Some(need) if hours.days[0] < need => {
                format!("{status} · {} to go", format_hm(need - hours.days[0], true))
            }
            _ => status,
        };
        let today = button(
            column![
                strong("TODAY", 11, k.secondary),
                value(k, hours.days[0], size),
                row![
                    dot(
                        if snap.currently_locked {
                            k.warning
                        } else {
                            k.accent
                        },
                        7.
                    ),
                    label(status, 12, k.secondary)
                ]
                .spacing(7)
                .align_y(Alignment::Center)
            ]
            .spacing(5),
        )
        .padding([5, 6])
        .width(Length::FillPortion(43))
        .style(button_paint(k, Btn::Plain))
        .on_press(Msg::LogTimeSelectDay(None));
        let weekly = button(
            row![
                column![
                    strong(
                        if hours.extended_period() {
                            "THIS PERIOD"
                        } else {
                            "THIS WEEK"
                        },
                        11,
                        k.accent,
                    ),
                    value(k, week.total_secs, size),
                    label(week.goal_detail(goal), 12, k.secondary)
                ]
                .spacing(5),
                fill_w(),
                dial
            ]
            .align_y(Alignment::Center),
        )
        .padding(pad(5., 6., 5., if narrow { 10. } else { 36. }))
        .width(Length::FillPortion(57))
        .style(button_paint(k, Btn::Plain))
        .on_press(Msg::LogTimeClock);
        let pair = row![
            today,
            container(Space::new().width(1).height(ring)).style(fill(k.card_edge, 0.)),
            weekly
        ]
        .align_y(Alignment::Center);
        let footer = row![
            label("Select a day to see your session.", 12, k.tertiary),
            fill_w(),
            btn(
                k,
                Btn::Plain,
                Some(Icon::InfoCircle),
                "How it works",
                Some(Msg::LogTimeShowSetup)
            )
            .padding(4)
        ]
        .align_y(Alignment::Center);
        let gap = if small { 8. } else { 15. };
        let body = column![
            header,
            pair,
            self.activity(k, small, &hours),
            self.attendo_row(k, small),
            footer
        ]
        .spacing(gap)
        .max_width(840);
        container(body).center(Length::Fill).into()
    }

    fn activity(&self, k: Colors, small: bool, hours: &Hours) -> El<'_> {
        let state = &self.logtime;
        let today = state.calendar_date();
        let month = state.range == LogRange::Month;
        let previous = state.range == LogRange::Previous;
        let week_start = hours.week_start;
        let back = offset(today, week_start) + if previous { 7 } else { 0 };
        // Following Attendo, ‹ is the period before this one: its counted
        // days, wherever they fell.
        let earlier = hours.previous.filter(|_| previous).map(|p| {
            p.iter()
                .flatten()
                .map(|&a| today - Duration::days(a.into()))
                .collect::<Vec<_>>()
        });
        let (first, last) = match (hours.period_range.filter(|_| !month && !previous), &earlier) {
            (Some(range), _) => range,
            (None, Some(dates)) if !dates.is_empty() => (dates[0], dates[dates.len() - 1]),
            _ => {
                let first = today - Duration::days(back.into());
                (first, first + Duration::days(6))
            }
        };
        let title = if month {
            today.format("%B").to_string()
        } else if earlier.as_ref().is_some_and(|d| d.is_empty()) {
            "No earlier period".to_owned()
        } else {
            format!(
                "{} – {}",
                first.format("%b %-d"),
                last.format(if first.month() == last.month() {
                    "%-d"
                } else {
                    "%b %-d"
                })
            )
        };
        let mut header = row![strong(title, 15, k.text)]
            .spacing(6)
            .align_y(Alignment::Center);
        if !month {
            for (glyph, range, enabled) in [
                ("‹", LogRange::Previous, !previous),
                ("›", LogRange::Week, previous),
            ] {
                header = header.push(
                    button(label(
                        glyph,
                        19,
                        if enabled { k.secondary } else { k.tertiary },
                    ))
                    .padding([0, 7])
                    .style(button_paint(k, Btn::Plain))
                    .on_press_maybe(enabled.then_some(Msg::LogTimeRange(range))),
                );
            }
        }
        let controls = chart_segments(
            k,
            vec![
                ("Week", Msg::LogTimeRange(LogRange::Week), !month),
                ("Month", Msg::LogTimeRange(LogRange::Month), month),
            ],
            self.slid("log-range"),
            148.,
        );
        let height = (self.window_size.height - 440.).clamp(108., 196.);
        let chart = if month {
            self.month_calendar(k, today, height, hours)
        } else if previous {
            self.log_previous_week_bars(k, week_start, back, height, hours)
        } else {
            self.log_week_bars(k, height, hours)
        };
        glass::panel(
            k,
            16.,
            None,
            container(
                column![header.push(fill_w()).push(controls), chart].spacing(if small {
                    7
                } else {
                    14
                }),
            )
            .width(Length::Fill)
            .padding(if small { [10, 16] } else { [18, 24] }),
        )
    }

    fn log_week_bars(&self, k: Colors, height: f32, hours: &Hours) -> El<'_> {
        let state = &self.logtime;
        let show_dates = hours.has_skipped_days();
        let max = (0..7)
            .map(|i| match hours.slot_ago[i].map(usize::from) {
                Some(a) if hours.uncounted[a] => hours.days[a],
                _ => hours.week.slots[i].active_secs,
            })
            .max()
            .unwrap_or(0)
            .max(3600);
        let t = since(state.week_changed_at, 0.63).min(since(self.tab_changed, 0.78));
        let width = if self.content_width() < 620. {
            31.
        } else {
            47.
        };
        let mut bars = Row::new().spacing(4);
        for (i, slot) in hours.week.slots.into_iter().enumerate() {
            let ago = hours.slot_ago[i].map(usize::from);
            let active = slot.status == sauron::logtime::DayStatus::Today;
            let upcoming = slot.status == sauron::logtime::DayStatus::Upcoming;
            let hovered = state.hover_bar == Some(i);
            let uncounted = ago.is_some_and(|a| hours.uncounted[a]);
            let recorded = !upcoming
                && !uncounted
                && (slot.active_secs > 0
                    || ago.is_some_and(|a| {
                        hours.imported[a] || state.snap.timelines[a].gross_secs > 0
                    }));
            let seconds = slot.active_secs;
            let tone = if active {
                k.accent
            } else if hovered {
                k.secondary
            } else if recorded {
                k.tertiary
            } else {
                k.card_edge
            };
            let progress = ease_out((t - i as f32 * 0.047) / 0.71);
            let bar_h = if upcoming || uncounted {
                0.
            } else {
                (seconds as f32 / max as f32 * (height - 54.) * progress).max(3.)
            };
            let ghost = ago.filter(|_| uncounted).map_or(0, |a| hours.days[a]);
            let amount = if hovered && uncounted {
                "Not counted".into()
            } else if uncounted && ghost > 0 {
                format_day_bar_dur(ghost)
            } else if active || (hovered && recorded) {
                format_day_bar_dur(seconds)
            } else if hovered && !upcoming {
                "—".into()
            } else {
                String::new()
            };
            let shape: El<'_> = if uncounted {
                ghost_bar(
                    k,
                    width,
                    ghost as f32 / max as f32 * (height - 54.) * progress,
                )
            } else {
                container(Space::new().width(width).height(bar_h))
                    .style(fill(tone, 6.))
                    .into()
            };
            let day_name = WEEKDAY_NAMES[(slot.weekday % 7) as usize];
            let name = if show_dates {
                format!("{day_name} {}", hours.slot_dates[i].day())
            } else {
                day_name.to_owned()
            };
            let label_color = if active {
                k.accent
            } else if !upcoming && !uncounted {
                k.secondary
            } else {
                k.tertiary
            };
            let name_size = if show_dates && width < 35. { 10 } else { 12 };
            let slot_col = column![
                Space::new().height(Length::Fill),
                strong(
                    amount,
                    if width < 35. { 10 } else { 12 },
                    if active {
                        k.accent
                    } else if uncounted {
                        k.tertiary
                    } else {
                        k.text
                    }
                ),
                container(shape).padding([4, 0]),
                if uncounted {
                    struck(name, name_size, label_color)
                } else {
                    label(name, name_size, label_color).into()
                }
            ]
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .height(height);
            let hit = button(slot_col)
                .padding(0)
                .width(Length::Fill)
                .style(button_paint(k, Btn::Plain))
                .on_press_maybe(ago.map(|a| Msg::LogTimeSelectDay(Some(a as u8))));
            bars = bars.push(
                mouse_area(hit)
                    .on_enter(Msg::LogTimeHoverBar(Some(i)))
                    .on_exit(Msg::LogTimeHoverBar(None)),
            );
        }
        bars.width(Length::Fill).into()
    }

    fn log_previous_week_bars(
        &self,
        k: Colors,
        week_start: u8,
        back: u32,
        height: f32,
        hours: &Hours,
    ) -> El<'_> {
        let state = &self.logtime;
        let today = state.calendar_date();
        // Following Attendo: the period before's counted days. Otherwise the
        // calendar week before.
        let slots: [Option<usize>; 7] = match hours.previous {
            Some(days) => days.map(|a| a.map(usize::from)),
            None => std::array::from_fn(|i| (back as usize).checked_sub(i)),
        };
        let dated = hours.previous.is_some();
        let show_dates = dated && {
            let mut dates = slots.iter().flatten();
            match (dates.next(), dates.next_back()) {
                (Some(&a), Some(&b)) => a - b != 6,
                _ => false,
            }
        };
        let max = slots
            .iter()
            .flatten()
            .map(|&a| hours.days[a])
            .max()
            .unwrap_or(0)
            .max(3600);
        let t = since(state.week_changed_at, 0.63).min(since(self.tab_changed, 0.78));
        let width = if self.content_width() < 620. {
            31.
        } else {
            47.
        };
        let mut bars = Row::new().spacing(4);
        for (i, ago) in slots.into_iter().enumerate() {
            let active = ago == Some(0);
            let hovered = state.hover_bar == Some(i);
            let uncounted = ago.is_some_and(|a| hours.uncounted[a]);
            let recorded = ago.is_some_and(|a| {
                !uncounted && (hours.imported[a] || state.snap.timelines[a].gross_secs > 0)
            });
            let seconds = ago.map_or(0, |a| hours.days[a]);
            let tone = if active {
                k.accent
            } else if hovered {
                k.secondary
            } else if recorded {
                k.tertiary
            } else {
                k.card_edge
            };
            let progress = ease_out((t - i as f32 * 0.047) / 0.71);
            let bar_h = if ago.is_none() || uncounted {
                0.
            } else {
                (seconds as f32 / max as f32 * (height - 54.) * progress).max(3.)
            };
            let amount = if hovered && uncounted {
                "Not counted".into()
            } else if active || (hovered && recorded) || (uncounted && seconds > 0) {
                format_day_bar_dur(seconds)
            } else if hovered && ago.is_some() {
                "—".into()
            } else {
                String::new()
            };
            let shape: El<'_> = if uncounted {
                ghost_bar(
                    k,
                    width,
                    seconds as f32 / max as f32 * (height - 54.) * progress,
                )
            } else {
                container(Space::new().width(width).height(bar_h))
                    .style(fill(tone, 6.))
                    .into()
            };
            let name = match ago.filter(|_| dated) {
                Some(a) => {
                    let date = today - Duration::days(a as i64);
                    let day = WEEKDAY_NAMES[date.weekday().num_days_from_monday() as usize];
                    if show_dates {
                        format!("{day} {}", date.day())
                    } else {
                        day.to_owned()
                    }
                }
                None if dated => String::new(),
                None => WEEKDAY_NAMES[(week_start as usize + i) % 7].to_owned(),
            };
            let label_color = if active {
                k.accent
            } else if ago.is_some() && !uncounted {
                k.secondary
            } else {
                k.tertiary
            };
            let slot = column![
                Space::new().height(Length::Fill),
                strong(
                    amount,
                    if width < 35. { 10 } else { 12 },
                    if active {
                        k.accent
                    } else if uncounted {
                        k.tertiary
                    } else {
                        k.text
                    }
                ),
                container(shape).padding([4, 0]),
                if uncounted {
                    struck(name.to_owned(), 12, label_color)
                } else {
                    label(name, 12, label_color).into()
                }
            ]
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .height(height);
            let hit = button(slot)
                .padding(0)
                .width(Length::Fill)
                .style(button_paint(k, Btn::Plain))
                .on_press_maybe(ago.map(|a| Msg::LogTimeSelectDay(Some(a as u8))));
            bars = bars.push(
                mouse_area(hit)
                    .on_enter(Msg::LogTimeHoverBar(Some(i)))
                    .on_exit(Msg::LogTimeHoverBar(None)),
            );
        }
        bars.width(Length::Fill).into()
    }

    fn month_calendar(&self, k: Colors, today: NaiveDate, height: f32, hours: &Hours) -> El<'_> {
        let first = today.with_day(1).unwrap();
        let lead = offset(first, self.c.week_start);
        let next = (first + Duration::days(32)).with_day(1).unwrap();
        let count = (next - first).num_days() as u32;
        let rows = (lead + count).div_ceil(7);
        let h = ((height - 2. * rows as f32) / (rows + 1) as f32).floor();
        let active = (0..today.day() as usize)
            .filter(|&i| hours.days[i] > 0 && !hours.uncounted[i])
            .count();
        let summary = column![
            value(
                k,
                hours.month,
                if self.content_width() < 620. { 24 } else { 34 }
            ),
            label(
                format!("{active} active day{}", if active == 1 { "" } else { "s" }),
                12,
                k.secondary
            )
        ]
        .spacing(6);
        let mut grid = Column::new().spacing(2).width(Length::FillPortion(3));
        let mut names = Row::new().spacing(3);
        for i in 0..7 {
            let name = WEEKDAY_NAMES[(i + self.c.week_start as usize) % 7];
            names = names.push(
                container(label(&name[..1], 11, k.secondary))
                    .center_x(Length::Fill)
                    .height(h),
            );
        }
        grid = grid.push(names);
        for week in 0..rows {
            let mut line = Row::new().spacing(3);
            for index in 0..7 {
                let n = (week * 7 + index + 1).saturating_sub(lead);
                if n == 0 || n > count {
                    line = line.push(Space::new().width(Length::Fill));
                    continue;
                }
                let ago = today.day().checked_sub(n);
                let uncounted = ago.is_some_and(|a| hours.uncounted[a as usize]);
                let seconds = ago
                    .filter(|_| !uncounted)
                    .map_or(0, |a| hours.days[a as usize]);
                let intensity = (seconds as f32 / 36000.).min(0.68)
                    * ease_out(since(self.logtime.week_changed_at, 0.4));
                let bg = if uncounted {
                    Color::TRANSPARENT
                } else {
                    mix(k.chip, k.accent, intensity)
                };
                let color = if ago.is_none() || uncounted {
                    k.tertiary
                } else {
                    k.text
                };
                let cell = button(container(label(n, 11, color)).center(Length::Fill))
                    .width(Length::Fill)
                    .height(h)
                    .padding(0)
                    .on_press_maybe(ago.map(|a| Msg::LogTimeSelectDay(Some(a as u8))))
                    .style(move |_, status| button::Style {
                        background: Some(bg.into()),
                        border: Border {
                            radius: 5.into(),
                            color: k.accent,
                            width: if ago == Some(0) || status == button::Status::Hovered {
                                1.
                            } else {
                                0.
                            },
                        },
                        ..Default::default()
                    });
                // Not counted: an outline instead of a filled day.
                line = line.push(if uncounted {
                    iced::widget::stack![
                        clean_canvas(
                            canvas::Canvas::new(GhostBar { color: k.tertiary })
                                .width(Length::Fill)
                                .height(h)
                        ),
                        cell
                    ]
                    .width(Length::Fill)
                    .into()
                } else {
                    El::from(cell)
                });
            }
            grid = grid.push(line);
        }
        row![container(summary).center_x(Length::FillPortion(2)), grid]
            .spacing(8)
            .height(height)
            .align_y(Alignment::Center)
            .into()
    }
    fn attendo_row(&self, k: Colors, small: bool) -> El<'_> {
        let view = &self.attendo.view;
        let yesterday = self.logtime.calendar_date() - Duration::days(1);
        let (tone, summary) = match (&view.report, view.status) {
            (_, _) if view.busy() => (k.accent, view.button()),
            (_, Status::Login) => (k.warning, "Sign in again"),
            (Some(report), _)
                if report
                    .day(yesterday)
                    .is_some_and(|d| d.counted == Some(false)) =>
            {
                (k.warning, "Yesterday wasn’t counted")
            }
            (Some(_), Status::Offline | Status::Saved) => (k.tertiary, "Showing saved hours"),
            (Some(_), Status::Ready) => (k.success, "Synced · View history"),
            (None, Status::Off) if !view.linked => (k.tertiary, "Connect Attendo"),
            (_, Status::Blocked) => (k.warning, "Redirect blocked"),
            (_, Status::Unavailable) => (k.warning, "Helper unavailable"),
            (_, Status::Format) => (k.warning, "Profile format error"),
            (_, Status::Renderer) => (k.warning, "Web process stopped"),
            (_, Status::Tls) => (k.warning, "Certificate error"),
            (_, Status::Timeout) => (k.warning, "Timed out"),
            _ => (k.warning, "Check connection"),
        };
        button(
            row![
                icon(Icon::Verified, 19).color(k.accent),
                strong("Attendo", 14, k.text),
                fill_w(),
                dot(tone, 6.),
                label(summary, 12, k.secondary),
                icon(Icon::ChevronRight, 16).color(k.secondary)
            ]
            .spacing(9)
            .align_y(Alignment::Center),
        )
        .padding(if small { [10, 17] } else { [18, 22] })
        .width(Length::Fill)
        .style(button_paint(k, Btn::Card(false)))
        .on_press(Msg::LogTimeHistory {
            previous: false,
            index: 0,
        })
        .into()
    }

    pub(super) fn log_clock_sheet(&self, k: Colors) -> El<'_> {
        let p = self.c.desktop_clock;
        let step = |name, delta| {
            btn(
                k,
                Btn::Push,
                None,
                name,
                Some(Msg::Clock(Change::Goal(delta))),
            )
            .padding([5, 11])
        };
        let goal_row: El<'_> = if let Some(target) = self.attendo_goal_secs() {
            row![
                label("Weekly goal", 13, k.text),
                fill_w(),
                strong(format_hm(target, true), 13, k.text),
                label("· Attendo", 12, k.secondary),
            ]
            .align_y(Alignment::Center)
            .spacing(6)
            .into()
        } else {
            row![
                label("Weekly goal", 13, k.text),
                fill_w(),
                step("−", -30),
                strong(format_hm(p.weekly_goal_secs(), true), 13, k.text),
                step("+", 30)
            ]
            .align_y(Alignment::Center)
            .spacing(10)
            .into()
        };
        column![
            heading(k, "Desktop clock"),
            goal_row,
            row![
                label("Show desktop clock", 13, k.text),
                fill_w(),
                switch(k, p.enabled, 18, 1., |on| Msg::Clock(Change::Enable(on)))
            ]
            .align_y(Alignment::Center),
            row![
                label("Keep in top bar", 13, k.text),
                fill_w(),
                switch(k, p.docked, 18, 1., |_| Msg::Clock(Change::Dock))
            ]
            .align_y(Alignment::Center),
            label("Week starts on", 12, k.secondary),
            week_start_pills(k, self.c.week_start),
            row![
                label(self.clock_status(), 12, k.secondary).width(Length::Fill),
                btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(16)
        .into()
    }

    pub(super) fn history_sheet(&self, k: Colors, previous: bool, index: u8) -> El<'_> {
        let account = &self.attendo.view;
        let action = btn(
            k,
            Btn::Push,
            None,
            account.button(),
            (!account.busy()).then_some(Msg::Attendo(account.command())),
        );
        let mut content = column![heading(k, "Attendo history")].spacing(12);
        let Some(report) = &account.report else {
            return content
                .push(label(account.message(), 13, k.secondary))
                .push(action)
                .into();
        };
        // The same numbers as the bars: what Attendo counted, plus the days
        // it hasn't read yet.
        let hours = self.log_time_hours();
        let summary = if hours.period_range.is_some() {
            let counted = hours
                .week
                .slots
                .iter()
                .filter(|s| s.status == sauron::logtime::DayStatus::Counted)
                .count();
            format!(
                "This period · {} · {counted} of 7 days counted",
                format_hm(hours.week.total_secs, true)
            )
        } else {
            format!(
                "This period · {} · {} of 7 days counted",
                format_hm(report.total, true),
                report.counted
            )
        };
        content = content.push(
            row![label(summary, 12, k.secondary), fill_w(), action].align_y(Alignment::Center),
        );
        if account.status != Status::Ready {
            content = content.push(label(account.message(), 12, k.secondary));
        }
        let select = |previous, index| Msg::LogTimeHistory { previous, index };
        content = content.push(chart_segments(
            k,
            vec![
                ("Last 7 days", select(false, 0), !previous),
                ("7 days before", select(true, 0), previous),
            ],
            self.slid("log-history"),
            404.,
        ));
        // Resolve cached history by the actual calendar date, never by row
        // position. The 7 days before never overlap the last 7: the portal
        // keeps two weeks of days.
        let today = self.logtime.calendar_date();
        let last = today - Duration::days(if previous { 8 } else { 1 });
        let mut rows = Column::new().spacing(1);
        for i in 0..7 {
            let date = last - Duration::days(i64::from(i));
            let day = report.day(date);
            let time = day
                .and_then(|d| d.seconds)
                .map_or_else(|| "—".into(), |s| format_hm(s, true));
            let tone = match day.and_then(|d| d.counted) {
                Some(true) => k.success,
                Some(false) => k.warning,
                None => k.tertiary,
            };
            let line = row![
                label(
                    date.format("%a, %b %-d"),
                    12,
                    if i == index { k.accent } else { k.text }
                )
                .width(120),
                label(time, 12, k.secondary),
                fill_w(),
                label(day.map_or("No report", |d| d.status()), 12, tone),
                icon(Icon::ChevronRight, 13).color(k.tertiary)
            ]
            .align_y(Alignment::Center)
            .spacing(8);
            rows = rows.push(
                button(line)
                    .width(Length::Fill)
                    .padding([7, 10])
                    .style(button_paint(k, Btn::Nav(i == index)))
                    .on_press(select(previous, i)),
            );
        }
        let date = last - Duration::days(i64::from(index));
        let day = report.day(date);
        let info = day.map_or_else(
            || "No report".to_owned(),
            |d| format!("{} · {}", d.sponsorship(), d.status()),
        );
        let meals = day
            .and_then(|d| d.meals.as_deref())
            .unwrap_or("Not reported");
        let mut detail = column![
            row![
                strong(date.format("%a, %b %-d"), 13, k.text),
                fill_w(),
                label(info, 12, k.secondary)
            ]
            .align_y(Alignment::Center),
            label(format!("Meals · {meals}"), 12, k.secondary)
        ]
        .spacing(10);
        if account.command() == Command::Refresh {
            let eligible = day.is_some_and(|d| d.can_review());
            detail = detail.push(btn(
                k,
                if eligible { Btn::Primary } else { Btn::Push },
                Some(Icon::ExternalLink),
                if eligible {
                    "Count in Attendo"
                } else {
                    "View profile"
                },
                (!account.busy()).then_some(Msg::Attendo(Command::Profile)),
            ));
        }
        content
            .push(rows)
            .push(
                container(detail)
                    .padding(14)
                    .width(Length::Fill)
                    .style(fill(k.card_inset, 12.)),
            )
            .push(row![
                label("Today’s meals pending", 11, k.secondary),
                fill_w(),
                label(
                    format!(
                        "Updated {} · {}",
                        report.as_of.format("%b %-d"),
                        report.updated.format("%H:%M")
                    ),
                    11,
                    k.tertiary
                )
            ])
            .into()
    }
}
/// Reusable 7-day pill selector (`Sun`..`Sat`) used by Step 3 of the
/// first-time Log time setup popup.
pub(in crate::app::view) fn week_start_pills<'a>(k: Colors, week_start: u8) -> El<'a> {
    let active_ws = week_start % 7;
    let picker_bg = k.chip;
    let mut pills = Row::new().spacing(2).align_y(Alignment::Center);
    for &d in &WEEK_ORDER {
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

/// Weekdays in picker order, Sunday first (`0` = Mon .. `6` = Sun).
const WEEK_ORDER: [u8; 7] = [6, 0, 1, 2, 3, 4, 5];
fn format_day_bar_dur(secs: u64) -> String {
    let total_mins = secs / 60;
    let h = total_mins / 60;
    let m = total_mins % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}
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
    pub(super) fn session_sheet(&self, k: Colors) -> El<'_> {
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
        let mut content = column![heading(k, heading_text)].spacing(10);
        let i = usize::from(ago);
        let report = self.attendo.view.report.as_deref();
        let record = report.and_then(|r| r.day(target_date));
        let saved = self.attendo.days.get(&target_date).copied();
        let uncounted = hours.uncounted[i];
        let attendo_day = hours.imported[i] || uncounted;
        if attendo_day {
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
                    Some(false) => "Uncounted",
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
                            format!("{} · left out of This week", format_hm(hours.days[i], true)),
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
                        (!self.attendo.view.busy()
                            && self.attendo.view.command() == Command::Refresh)
                            .then_some(Msg::Attendo(Command::Profile)),
                    ));
                }
            }
            if !segments.is_empty() {
                content = content.push(strong("Local session", 12, k.secondary));
            }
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
}
// ---------------------------------------------------------------------------
// Canvas renderers for Today's chart_segments timeline bar & striped legend swatch
// ---------------------------------------------------------------------------

const TIMELINE_BAR_Y: f32 = 28.;
const TIMELINE_BAR_H: f32 = 18.;
const TIMELINE_CANVAS_H: f32 = TIMELINE_BAR_Y + TIMELINE_BAR_H;

struct TimelineProgram {
    k: Colors,
    win_start: i64,
    win_end: i64,
    /// The current time, marked with a thin line when it falls in the window.
    now: i64,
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

        let locked_bg = self.k.card_edge;
        let stripe_col = if self.k.dark {
            alpha(Color::WHITE, 0.14)
        } else {
            self.k.control_edge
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
                        self.k.control_edge
                    } else {
                        locked_bg
                    };
                    let sc = if is_hov {
                        if self.k.dark {
                            alpha(Color::WHITE, 0.28)
                        } else {
                            alpha(self.k.tertiary, 0.55)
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

        if self.now > self.win_start && self.now < self.win_end {
            let span = (self.win_end - self.win_start) as f32;
            let x = (((self.now - self.win_start) as f32 / span) * w)
                .min(w - 1.)
                .max(1.);
            frame.fill(
                &CanvasPath::rectangle(Point::new(x - 1., y0 - 3.), Size::new(2., h + 6.)),
                self.k.text,
            );
        }

        if let Some((x0, x1, seg)) = hovered_span {
            let label_str = format_segment_tooltip(&seg);
            let pill_h = 22.0f32;
            let pill_w = ((label_str.chars().count() as f32) * 6.3 + 22.0)
                .clamp(120.0, (w - 4.0).max(120.0));
            // Not `clamp`: on a bar under 12 px wide it would panic.
            let cx = ((x0 + x1) * 0.5).min(w - 6.0).max(6.0);
            let px = (cx - pill_w * 0.5).clamp(2.0, (w - pill_w - 2.0).max(2.0));
            let py = 1.0f32;

            let pill_bg = self.k.tooltip;
            let pill_edge = self.k.tooltip_edge;
            let pill_fg = self.k.tooltip_text;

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
        let bg = self.k.card_edge;
        let stripe = if self.k.dark {
            alpha(Color::WHITE, 0.18)
        } else {
            self.k.control_edge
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
