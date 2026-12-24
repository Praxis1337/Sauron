//! Log time. The summary always reflects the current week. Older days,
//! portal records and clock settings open in focused sheets.
//!
//! - this file: the page (week bars, month calendar, Attendo row).
//! - [`sheets`]: the "Your week" and Attendo history popups.
//! - [`session`]: the popup with one day's session timeline.
//! - [`setup`]: the first-time setup popup.
//! - [`drawings`]: the goal ring and the timeline bar (canvas drawings).

mod drawings;
mod session;
mod setup;
mod sheets;

use super::{
    widgets::{btn, chart_segments, dot, ease_out, fill_w, label, serif, since, strong},
    El,
};
use crate::{
    app::{
        attendo::{Hours, Status},
        glass,
        types::LogRange,
        App, Msg,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{button_paint, fill, mix, pad, Btn, Colors},
};
use chrono::{Datelike, Duration, NaiveDate};
use drawings::{format_clock, GoalRing};
use iced::{
    widget::{button, canvas, column, container, mouse_area, row, Column, Row, Space},
    Alignment, Border, Length,
};
use sauron::logtime::{format_hm, WEEKDAY_NAMES};
pub(in crate::app::view) use sheets::week_start_pills;

fn offset(today: NaiveDate, start: u8) -> u32 {
    (today.weekday().num_days_from_monday() + 7 - u32::from(start % 7)) % 7
}

/// A popup's title. `closable` adds the × for popups with no Done button.
fn heading<'a>(k: Colors, name: impl ToString, closable: bool) -> El<'a> {
    let title = row![serif(name, 28., k.text), fill_w()].align_y(Alignment::Center);
    if closable {
        title
            .push(btn(k, Btn::Plain, Some(Icon::X), "", Some(Msg::Close)).padding(7))
            .into()
    } else {
        title.into()
    }
}

fn value<'a>(k: Colors, seconds: u64, size: u16) -> El<'a> {
    serif(format_hm(seconds, true), f32::from(size), k.text).into()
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
                Some(Icon::Target),
                "Your week",
                Some(Msg::LogTimeClock)
            )
        ]
        .align_y(Alignment::End);
        let status: String = if snap.saving.losing() {
            "Not being saved".into()
        } else if snap.currently_locked {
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
                // "~": worked out from an old Attendo report.
                let guessed = prefs.follow_attendo
                    && self.attendo.view.outdated(self.logtime.calendar_date());
                let about = if guessed { "~" } else { "" };
                format!(
                    "{status} · {about}{} to go",
                    format_hm(need - hours.days[0], true)
                )
            }
            _ => status,
        };
        let today = button(
            column![
                strong("TODAY", 11, k.secondary),
                value(k, hours.days[0], size),
                row![
                    dot(
                        if snap.currently_locked || snap.saving.losing() {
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
        // No room to save the hours comes before the hint.
        let hint: El<'_> = match self.space_text() {
            Some((title, why)) => row![
                icon(Icon::AlertTriangle, 15).color(k.warning),
                label(format!("{title}. {why}"), 12, k.warning)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into(),
            None => label("Select a day to see your session.", 12, k.tertiary).into(),
        };
        let footer = row![
            hint,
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
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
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
        let mut content = column![header.push(fill_w()).push(controls), chart].spacing(if small {
            7
        } else {
            14
        });
        // Days Attendo didn't count this period: not bars, but their hours
        // are in the total.
        let (skipped, skipped_secs) = hours.not_counted;
        if !month && !previous && skipped > 0 {
            content = content.push(label(
                format!(
                    "+{} on {skipped} day{} not counted",
                    sauron::logtime::format_hm(skipped_secs, true),
                    if skipped == 1 { "" } else { "s" },
                ),
                12,
                k.secondary,
            ));
        }
        glass::panel(
            k,
            16.,
            None,
            container(content)
                .width(Length::Fill)
                .padding(if small { [10, 16] } else { [18, 24] }),
        )
    }

    fn log_week_bars(&self, k: Colors, height: f32, hours: &Hours) -> El<'_> {
        let state = &self.logtime;
        let show_dates = hours.has_skipped_days();
        let max = (0..7)
            .map(|i| hours.week.slots[i].active_secs)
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
            let bar_h = if upcoming {
                0.
            } else {
                (seconds as f32 / max as f32 * (height - 54.) * progress).max(3.)
            };
            // A day Attendo didn't count: its hours still count toward the
            // goal, so it's a bar like any other, only named as such.
            let amount = if hovered && uncounted {
                "Not counted".into()
            } else if active || (hovered && recorded) {
                format_day_bar_dur(seconds)
            } else if hovered && !upcoming {
                "—".into()
            } else {
                String::new()
            };
            let shape: El<'_> = container(Space::new().width(width).height(bar_h))
                .style(fill(tone, 6.))
                .into();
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
                label(name, name_size, label_color)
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
            let recorded =
                ago.is_some_and(|a| hours.imported[a] || state.snap.timelines[a].gross_secs > 0);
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
            let bar_h = if ago.is_none() {
                0.
            } else {
                (seconds as f32 / max as f32 * (height - 54.) * progress).max(3.)
            };
            let amount = if hovered && uncounted {
                "Not counted".into()
            } else if active || (hovered && recorded) {
                format_day_bar_dur(seconds)
            } else if hovered && ago.is_some() {
                "—".into()
            } else {
                String::new()
            };
            let shape: El<'_> = container(Space::new().width(width).height(bar_h))
                .style(fill(tone, 6.))
                .into();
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
                label(name, 12, label_color)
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
            .filter(|&i| hours.days[i] > 0)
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
                let seconds = ago.map_or(0, |a| hours.days[a as usize]);
                let intensity = (seconds as f32 / 36000.).min(0.68)
                    * ease_out(since(self.logtime.week_changed_at, 0.4));
                let bg = mix(k.chip, k.accent, intensity);
                let color = if ago.is_none() { k.tertiary } else { k.text };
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
                line = line.push(cell);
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
            (_, Status::Login) => (k.warning, "Session expired"),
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
        // The session ran out: signing in again is right here.
        let end: El<'_> = if view.needs_sign_in() {
            row![
                label(summary, 12, k.secondary),
                btn(
                    k,
                    Btn::Push,
                    None,
                    view.button(),
                    Some(Msg::Attendo(view.command())),
                )
            ]
            .spacing(9)
            .align_y(Alignment::Center)
            .into()
        } else {
            label(summary, 12, k.secondary).into()
        };
        button(
            row![
                icon(Icon::Verified, 19).color(k.accent),
                strong("Attendo", 14, k.text),
                fill_w(),
                dot(tone, 6.),
                end,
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
