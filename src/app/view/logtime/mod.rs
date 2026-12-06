//! The Log Time tab: Today / This week / month summary cards, the weekly bar
//! chart, and the Today timeline (`In use` vs striped
//! `Locked`), zoomed to the session or showing the whole day.

use super::{
    widgets::{caption, dot, ease_in_out, fill_w, hline, label, since, strong},
    El,
};
use crate::{
    app::{glass, App, Msg, TimelineView},
    layers::clean_canvas,
    theme::{alpha, boxed, button_paint, fill, mix, pad, rgb, serif_font, ui_font, Btn, Colors},
};
use chrono::{Duration, Local, NaiveDate, TimeZone, Timelike};
use iced::{
    alignment, font, mouse,
    widget::{
        button,
        canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke},
        column, container, mouse_area,
        overlay::menu,
        pick_list, row, text, tooltip, Row, Space,
    },
    Alignment, Background, Border, Color, Event, Length, Point, Rectangle, Renderer, Shadow, Size,
    Theme,
};
use sauron::logtime::{
    format_hm, DayBreakdown, DayStatus, SegmentKind, TimelineSegment, WeekSlot, WeekView,
    WEEKDAY_NAMES,
};

/// How tightly the Log time page is laid out, so it always fits the window's
/// height (the page doesn't scroll): roomy when there's space, then smaller
/// type and spacing, then without secondary lines.
#[derive(Clone, Copy)]
struct Fit {
    title: f32,
    subtitle: bool,
    top: f32,
    gap: f32,
    card_pad: [u16; 2],
    big: f32,
    card_sub: bool,
    bar_max: f32,
    day_dates: bool,
    panel_pad: [u16; 2],
    footer: bool,
}

impl App {
    fn logtime_fit(&self) -> Fit {
        let h = self.window_size.height;
        if h >= FIT_FULL {
            Fit {
                title: 40.,
                subtitle: true,
                top: 28.,
                gap: 14.,
                card_pad: [16, 20],
                big: 32.,
                card_sub: true,
                bar_max: 84.,
                day_dates: true,
                panel_pad: [16, 22],
                footer: true,
            }
        } else if h >= FIT_COMPACT {
            Fit {
                title: 34.,
                subtitle: true,
                top: 14.,
                gap: 10.,
                card_pad: [12, 18],
                big: 28.,
                card_sub: true,
                bar_max: 56.,
                day_dates: true,
                panel_pad: [12, 18],
                footer: false,
            }
        } else {
            Fit {
                title: 30.,
                subtitle: false,
                top: 6.,
                gap: 8.,
                card_pad: [9, 16],
                big: 24.,
                card_sub: false,
                bar_max: 38.,
                day_dates: false,
                panel_pad: [10, 16],
                footer: false,
            }
        }
    }

    pub(in crate::app::view) fn log_time(&self, k: Colors) -> El<'_> {
        let fit = self.logtime_fit();
        let snap = &self.logtime.snap;
        let week = snap.week_for(self.c.week_start);
        let now = Local::now();
        let today = now.date_naive();

        // Status pill beside the title: counting, or the screen is locked.
        let status_pill: El<'_> = if snap.currently_locked {
            status_pill(k, k.warning, "Screen locked".to_string())
        } else if let Some(ts) = snap.today_first_start {
            status_pill(k, k.accent, format!("Counting since {}", format_clock(ts)))
        } else {
            Space::new().into()
        };

        // 1. Top 3 stat cards: Today, This week, this month.
        let today_sub = today_vs_average(snap.today_secs, week.avg_secs, snap.currently_locked);
        let today_card = stat_card(
            k,
            "TODAY",
            format_hm(snap.today_secs, true),
            today_sub,
            true,
            (0, self.logtime.hover_card),
            fit,
        );
        let week_card = stat_card(
            k,
            "THIS WEEK",
            format_hm(week.total_secs, true),
            week_range(&week, today),
            false,
            (1, self.logtime.hover_card),
            fit,
        );
        let month_card = stat_card(
            k,
            &now.format("%B").to_string(),
            format_hm(snap.month_secs, true),
            format!("{} 1 – today", now.format("%b")),
            false,
            (2, self.logtime.hover_card),
            fit,
        );

        let top_cards: El<'_> = if self.content_width() < 560. {
            column![today_card, week_card, month_card]
                .spacing(10)
                .into()
        } else {
            row![today_card, week_card, month_card].spacing(12).into()
        };

        // 2. THIS WEEK bar chart card.
        let week_chart_card = self.week_card(k, &week, today);

        // 3. TODAY timeline card.
        let today_timeline_card = self.today_card(k);

        let how = || -> El<'_> {
            button(label("How it works", 12, k.secondary))
                .padding([2, 6])
                .on_press(Msg::LogTimeShowSetup)
                .style(button_paint(k, Btn::Plain))
                .into()
        };
        let mut title = column![text("Log time.")
            .size(fit.title)
            .color(k.text)
            .font(serif_font())];
        if fit.subtitle {
            title = title.push(
                container(label(
                    "Time your session was in use. Locked time doesn't count.",
                    14,
                    k.secondary,
                ))
                .padding(pad(4., 0., 0., 1.)),
            );
        }
        // Without the footer, "How it works" sits beside the status pill.
        let mut header = row![title, fill_w()].align_y(Alignment::End).spacing(12);
        if !fit.footer {
            header = header.push(how());
        }
        header = header.push(status_pill);

        let mut content = column![
            header,
            container(top_cards).padding(pad(fit.gap + 4., 0., 0., 0.)),
            container(week_chart_card).padding(pad(fit.gap, 0., 0., 0.)),
            container(today_timeline_card).padding(pad(fit.gap, 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(fit.top, 20., 8., 20.));
        if fit.footer {
            content = content.push(
                container(
                    row![
                        label("Counted on this post while Sauron runs.", 12, k.tertiary),
                        fill_w(),
                        how(),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding(pad(18., 0., 8., 2.)),
            );
        }

        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Left)
            .into()
    }
}

/// Reusable 7-day pill selector (`Sun`..`Sat`) used by Step 3 of the
/// first-time Log time setup popup.
pub(in crate::app::view) fn week_start_pills<'a>(k: Colors, week_start: u8) -> El<'a> {
    let active_ws = week_start % 7;
    let picker_bg = if k.dark { rgb(0x272624) } else { rgb(0xf2efe6) };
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

/// A weekday for the compact "Week starts" drop-down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WeekDay(u8);

impl std::fmt::Display for WeekDay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(WEEKDAY_NAMES[(self.0 % 7) as usize])
    }
}

const WEEK_DAYS: [WeekDay; 7] = [
    WeekDay(6),
    WeekDay(0),
    WeekDay(1),
    WeekDay(2),
    WeekDay(3),
    WeekDay(4),
    WeekDay(5),
];

fn week_start_dropdown<'a>(k: Colors, week_start: u8) -> El<'a> {
    let field_bg = if k.dark { rgb(0x272624) } else { rgb(0xf2efe6) };
    let edge = if k.dark { rgb(0x3a3936) } else { rgb(0xe3ded2) };
    let menu_bg = if k.dark { rgb(0x2f2e2c) } else { Color::WHITE };
    let hover_bg = if k.dark { rgb(0x45443f) } else { rgb(0xefebe1) };
    pick_list(
        &WEEK_DAYS[..],
        Some(WeekDay(week_start % 7)),
        |d: WeekDay| Msg::LogTimeSetWeekStart(d.0),
    )
    .text_size(12)
    .padding([4, 10])
    .font(ui_font(font::Weight::Medium))
    .style(move |_: &Theme, status| pick_list::Style {
        text_color: k.text,
        placeholder_color: k.tertiary,
        handle_color: k.secondary,
        background: Background::Color(match status {
            pick_list::Status::Active => field_bg,
            _ => hover_bg,
        }),
        border: Border {
            color: edge,
            width: 1.,
            radius: 8.0.into(),
        },
    })
    .menu_style(move |_: &Theme| menu::Style {
        background: Background::Color(menu_bg),
        border: Border {
            color: edge,
            width: 1.,
            radius: 8.0.into(),
        },
        text_color: k.text,
        selected_text_color: k.text,
        selected_background: Background::Color(hover_bg),
        shadow: Shadow::default(),
    })
    .into()
}

fn status_pill<'a>(k: Colors, tone: Color, text_str: String) -> El<'a> {
    container(
        row![dot(tone, 8.), label(text_str, 13, k.text)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([6, 12])
    .style(boxed(
        alpha(tone, if k.dark { 0.14 } else { 0.10 }),
        alpha(tone, if k.dark { 0.36 } else { 0.30 }),
        1.,
        999.,
    ))
    .into()
}

/// "59m under your average", "Right on your average", or the live state
/// while there is no average yet.
fn today_vs_average(today_secs: u64, avg_secs: u64, locked: bool) -> String {
    if avg_secs < 60 {
        return if locked {
            "Screen locked".to_string()
        } else {
            "Counting now".to_string()
        };
    }
    let diff = today_secs as i64 - avg_secs as i64;
    if diff.abs() < 60 {
        "Right on your average".to_string()
    } else if diff < 0 {
        format!("{} under your average", format_day_bar_dur((-diff) as u64))
    } else {
        format!("{} over your average", format_day_bar_dur(diff as u64))
    }
}

/// The dates the week view covers, e.g. `Nov 26 – Dec 2`.
fn week_range(week: &WeekView, today: NaiveDate) -> String {
    let today_idx = week
        .slots
        .iter()
        .position(|s| s.status == DayStatus::Today)
        .unwrap_or(0) as i64;
    let first = today - Duration::days(today_idx);
    let last = first + Duration::days(6);
    format!("{} – {}", first.format("%b %-d"), last.format("%b %-d"))
}

fn stat_card<'a>(
    k: Colors,
    cap: &str,
    big: String,
    sub: String,
    highlight: bool,
    (idx, hovered): (u8, Option<u8>),
    fit: Fit,
) -> El<'a> {
    let is_hovered = hovered == Some(idx);
    let cap_color = if highlight {
        mix(k.accent, k.text, 0.35)
    } else {
        k.secondary
    };
    let mut lines = column![
        strong(cap.to_uppercase(), 11, cap_color),
        text(big).size(fit.big).color(k.text).font(serif_font()),
    ]
    .spacing(if fit.card_sub { 4 } else { 2 });
    if fit.card_sub {
        lines = lines.push(label(sub, 12, k.secondary));
    }
    let body = container(lines).padding(fit.card_pad).width(Length::Fill);

    let base = if k.dark {
        Color::from_rgb8(48, 48, 46)
    } else {
        Color::WHITE
    };
    let card: El<'a> = if highlight {
        container(body)
            .style(boxed(
                mix(base, k.accent, if k.dark { 0.06 } else { 0.04 }),
                alpha(
                    k.accent,
                    match (is_hovered, k.dark) {
                        (true, true) => 0.62,
                        (true, false) => 0.55,
                        (false, true) => 0.38,
                        (false, false) => 0.32,
                    },
                ),
                1.,
                16.,
            ))
            .into()
    } else if is_hovered {
        // The same card, its edge a step lighter while the mouse is over it.
        let edge = if k.dark { rgb(0x55544f) } else { rgb(0xd2ccbe) };
        container(body).style(boxed(base, edge, 1., 16.)).into()
    } else {
        glass::panel(k, 16., None, body)
    };
    mouse_area(card)
        .on_enter(Msg::LogTimeHoverCard(Some(idx)))
        .on_exit(Msg::LogTimeHoverCard(None))
        .into()
}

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

const BAR_VALUE_H: f32 = 22.;
/// Window heights from which the page is laid out roomy, or compact; below
/// the second it is tight (see [`Fit`]).
const FIT_FULL: f32 = 760.;
const FIT_COMPACT: f32 = 650.;

/// The time the tallest bar stands for: the longest day or the average,
/// and at least an hour.
fn week_max_secs(week: &WeekView) -> f32 {
    week.slots
        .iter()
        .map(|s| s.active_secs)
        .max()
        .unwrap_or(0)
        .max(week.avg_secs)
        .max(3600) as f32
}

/// A week bar's height: tracked days in proportion, an "off" box for days
/// Sauron missed, a thin stub for empty and upcoming days.
fn slot_bar_h(slot: &WeekSlot, max_secs: f32, bar_max: f32) -> f32 {
    match slot.status {
        DayStatus::Today | DayStatus::Counted if slot.active_secs > 0 => {
            ((slot.active_secs as f32 / max_secs) * bar_max).clamp(6., bar_max)
        }
        DayStatus::Untracked => (bar_max / 3.).clamp(14., 28.),
        _ => 4.,
    }
}

impl App {
    fn week_card<'a>(&'a self, k: Colors, week: &WeekView, today: NaiveDate) -> El<'a> {
        let snap = &self.logtime.snap;
        let week_start = self.c.week_start;
        let hovered = self.logtime.hover_bar;
        let recent_days = &snap.recent_days[..];
        let today_locked_secs = snap.today_locked_secs;
        let from = &snap.week_for(self.logtime.week_from);
        let t = ease_in_out(since(self.logtime.week_changed_at, 0.3));
        // Bars and the average line morph from the previous week start's chart
        // (`from`) to this one as `t` runs 0 → 1; at rest `t` is 1.
        let max_secs = week_max_secs(week);
        let from_max = week_max_secs(from);
        let lerp = |a: f32, b: f32| a + (b - a) * t;

        let counted_bar_color = if k.dark { rgb(0x5a5751) } else { rgb(0xdcd6c8) };
        let untracked_fill = alpha(k.warning, if k.dark { 0.10 } else { 0.08 });
        let untracked_edge = alpha(k.warning, if k.dark { 0.58 } else { 0.48 });
        let untracked_text = alpha(k.warning, if k.dark { 0.90 } else { 0.85 });

        let today_slot_idx = week
            .slots
            .iter()
            .position(|s| s.status == DayStatus::Today)
            .unwrap_or(0);

        let fit = self.logtime_fit();
        let bar_max = fit.bar_max;
        let bar_area = bar_max + BAR_VALUE_H;
        let mut bars = Row::new().spacing(12).height(bar_area);
        let mut days = Row::new().spacing(12);

        let selected_ago = self.logtime.selected_days_ago;
        for (i, slot) in week.slots.iter().enumerate() {
            let name = WEEKDAY_NAMES[(slot.weekday % 7) as usize];
            let date = today + Duration::days(i as i64 - today_slot_idx as i64);
            let days_ago = today_slot_idx
                .checked_sub(i)
                .and_then(|d| u8::try_from(d).ok());
            let is_selected = match (slot.status, days_ago, selected_ago) {
                (DayStatus::Counted, Some(ago), Some(sel)) => ago == sel,
                (DayStatus::Today, _, None) => true,
                _ => false,
            };
            let is_hovered = hovered == Some(i);
            let date_str = date.format("%b %-d").to_string();
            let h = lerp(
                slot_bar_h(&from.slots[i], from_max, bar_max),
                slot_bar_h(slot, max_secs, bar_max),
            );
            let bar = |h: f32, c: Color, ring: bool| -> El<'a> {
                let c = if is_hovered {
                    mix(c, Color::WHITE, if k.dark { 0.16 } else { 0.12 })
                } else {
                    c
                };
                let radius = if h > 10. { 7. } else { 2. };
                let inner = container(Space::new().width(Length::Fill).height(h)).max_width(44);
                if ring {
                    inner.style(boxed(c, k.accent, 2., radius)).into()
                } else {
                    inner.style(fill(c, radius)).into()
                }
            };

            let (value, bar_box, day_label): (El<'a>, El<'a>, El<'a>) = match slot.status {
                DayStatus::Today => (
                    strong(format_day_bar_dur(slot.active_secs), 12, k.accent).into(),
                    bar(
                        h,
                        if selected_ago.is_some() {
                            alpha(k.accent, 0.55)
                        } else {
                            k.accent
                        },
                        false,
                    ),
                    strong(name, 13, k.accent).into(),
                ),
                DayStatus::Counted => (
                    strong(
                        format_day_bar_dur(slot.active_secs),
                        12,
                        if is_selected { k.accent } else { k.secondary },
                    )
                    .into(),
                    bar(
                        h,
                        if is_selected {
                            mix(counted_bar_color, k.accent, 0.55)
                        } else if slot.active_secs == 0 {
                            k.track
                        } else {
                            counted_bar_color
                        },
                        is_selected,
                    ),
                    strong(name, 13, if is_selected { k.accent } else { k.text }).into(),
                ),
                DayStatus::Untracked => (
                    label("off", 12, untracked_text).into(),
                    container(Space::new().width(Length::Fill).height(h))
                        .max_width(44)
                        .style(boxed(
                            if is_hovered {
                                alpha(k.warning, 0.22)
                            } else {
                                untracked_fill
                            },
                            untracked_edge,
                            1.,
                            7.,
                        ))
                        .into(),
                    strong(name, 13, untracked_text).into(),
                ),
                DayStatus::Upcoming => (
                    Space::new().into(),
                    bar(h, k.track, false),
                    label(name, 13, k.tertiary).into(),
                ),
            };

            let (tip_title, tip_body) =
                bar_tooltip_text(slot, date, week.avg_secs, recent_days, today_locked_secs);
            let tip = container(
                column![
                    strong(tip_title, 11, rgb(0xf5f4ef)),
                    label(tip_body, 11, rgb(0xc9c5bb)),
                ]
                .spacing(2),
            )
            .padding([6, 10])
            .style(boxed(
                if k.dark { rgb(0x1f1e1c) } else { rgb(0x26241f) },
                if k.dark { rgb(0x4a4945) } else { rgb(0x3a3834) },
                1.,
                7.,
            ));
            let bar_with_tip = tooltip(
                column![value, bar_box]
                    .spacing(6)
                    .align_x(Alignment::Center)
                    .width(Length::Fill),
                tip,
                tooltip::Position::Top,
            )
            .gap(6)
            .snap_within_viewport(true);

            let click_msg = match (slot.status, days_ago) {
                (DayStatus::Counted, Some(ago)) if (1..=6).contains(&ago) => {
                    Some(Msg::LogTimeSelectDay(Some(ago)))
                }
                (DayStatus::Today, _) if selected_ago.is_some() => {
                    Some(Msg::LogTimeSelectDay(None))
                }
                _ => None,
            };
            let mut area = mouse_area(
                container(bar_with_tip)
                    .height(Length::Fill)
                    .width(Length::Fill)
                    .align_y(alignment::Vertical::Bottom),
            )
            .on_enter(Msg::LogTimeHoverBar(Some(i)))
            .on_exit(Msg::LogTimeHoverBar(None));
            if let Some(msg) = click_msg {
                area = area.on_press(msg).interaction(mouse::Interaction::Pointer);
            }
            bars = bars.push(area);
            days = days.push(
                column![day_label]
                    .push(fit.day_dates.then(|| {
                        label(
                            date_str,
                            11,
                            if is_selected && selected_ago.is_some() {
                                k.accent
                            } else {
                                k.tertiary
                            },
                        )
                    }))
                    .spacing(2)
                    .align_x(Alignment::Center)
                    .width(Length::Fill),
            );
        }

        let chart: El<'a> = bars.into();

        // The "not tracked" key sits in the header row so the card stays short.
        let untracked_key: El<'a> = if week.has_untracked_past {
            container(
                row![
                    container(Space::new().width(11).height(11)).style(boxed(
                        untracked_fill,
                        untracked_edge,
                        1.,
                        3.
                    )),
                    label("Not tracked", 12, k.secondary),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding(pad(0., 10., 0., 0.))
            .into()
        } else {
            Space::new().into()
        };

        let top = row![
            caption(k, "THIS WEEK"),
            fill_w(),
            untracked_key,
            label("Week starts", 12, k.secondary),
            week_start_dropdown(k, week_start),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let body = column![
            top,
            container(chart).padding(pad(4., 0., 0., 0.)),
            hline(k),
            days,
        ]
        .spacing(8);

        glass::panel(
            k,
            16.,
            None,
            container(body).padding(fit.panel_pad).width(Length::Fill),
        )
    }
}

/// Tooltip lines for a week bar: the day, then what it holds.
fn bar_tooltip_text(
    slot: &WeekSlot,
    date: NaiveDate,
    avg_secs: u64,
    recent_days: &[DayBreakdown],
    today_locked_secs: u64,
) -> (String, String) {
    let title = format!(
        "{}, {}",
        WEEKDAY_NAMES[(slot.weekday % 7) as usize],
        date.format("%b %-d")
    );
    let used = format_day_bar_dur(slot.active_secs);
    match slot.status {
        DayStatus::Today => {
            let mut body = format!("{used} in use so far");
            if today_locked_secs >= 60 {
                body.push_str(&format!(
                    " · {} locked",
                    format_hm(today_locked_secs, false)
                ));
            }
            (format!("{title} · today"), body)
        }
        DayStatus::Counted => {
            let mut body = format!("{used} in use");
            let key = date.format("%Y-%m-%d").to_string();
            if let Some(day) = recent_days.iter().find(|d| d.date == key) {
                if day.locked_secs >= 60 {
                    body.push_str(&format!(" · {} locked", format_hm(day.locked_secs, false)));
                }
            }
            if avg_secs >= 60 {
                let diff = slot.active_secs as i64 - avg_secs as i64;
                if diff.abs() >= 60 {
                    let sign = if diff > 0 { '+' } else { '−' };
                    body.push_str(&format!(
                        " · {sign}{} vs avg",
                        format_day_bar_dur(diff.unsigned_abs())
                    ));
                }
            }
            (title, body)
        }
        DayStatus::Untracked => (title, "Not tracked: Sauron wasn't running".to_string()),
        DayStatus::Upcoming => (title, "Still to come".to_string()),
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
    fn today_card<'a>(&'a self, k: Colors) -> El<'a> {
        let fit = self.logtime_fit();
        let snap = &self.logtime.snap;
        let selected_ago = self
            .logtime
            .selected_days_ago
            .filter(|&a| (1..=6).contains(&a));
        let now_dt = Local::now();
        let now_ts = now_dt.timestamp();
        let today = now_dt.date_naive();

        let (
            heading_text,
            is_past_day,
            target_date,
            first_start,
            in_use_secs,
            locked_secs,
            segments,
            hosts,
        ) = if let Some(ago) = selected_ago {
            let date = today - Duration::days(i64::from(ago));
            let day = &snap.trailing_7_timelines[ago as usize];
            let heading = date.format("%a · %b %-d").to_string().to_uppercase();
            (
                heading,
                true,
                date,
                day.first_start,
                day.active_secs,
                day.locked_secs,
                &day.segments[..],
                &day.hosts[..],
            )
        } else {
            let segs = if snap.timeline_segments.is_empty() {
                &snap.today_segments[..]
            } else {
                &snap.timeline_segments[..]
            };
            (
                "TODAY".to_string(),
                false,
                today,
                snap.today_first_start,
                snap.today_secs,
                snap.today_locked_secs,
                segs,
                &snap.trailing_7_timelines[0].hosts[..],
            )
        };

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

        let picker_bg = if k.dark { rgb(0x272624) } else { rgb(0xf2efe6) };
        let range_btn = |v: TimelineView, name: &'static str| -> El<'a> {
            let selected = view == v;
            let lbl: El<'a> = if selected {
                strong(name, 12, k.text).into()
            } else {
                label(name, 12, k.secondary).into()
            };
            button(lbl)
                .padding([4, 12])
                .on_press(Msg::LogTimeTimelineView(v))
                .style(button_paint(k, Btn::Nav(selected)))
                .into()
        };
        let range_switch = container(
            row![
                range_btn(TimelineView::Session, "Session"),
                range_btn(TimelineView::FullDay, "Full day"),
            ]
            .spacing(2)
            .align_y(Alignment::Center),
        )
        .padding(3)
        .style(fill(picker_bg, 999.));

        let mut top = Row::new().spacing(8).align_y(Alignment::Center);
        if is_past_day {
            top = top.push(strong(heading_text, 11, k.accent)).push(
                button(label("Back to Today", 11, k.secondary))
                    .padding([3, 9])
                    .on_press(Msg::LogTimeSelectDay(None))
                    .style(button_paint(k, Btn::Push)),
            );
        } else {
            top = top.push(caption(k, "TODAY"));
        }
        top = top.push(fill_w()).push(range_switch);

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

        glass::panel(
            k,
            16.,
            None,
            container(
                column![
                    top,
                    bar_canvas,
                    ticks_row,
                    container(legend).padding(pad(6., 0., 0., 0.)),
                ]
                .spacing(6),
            )
            .padding(fit.panel_pad)
            .width(Length::Fill),
        )
    }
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
