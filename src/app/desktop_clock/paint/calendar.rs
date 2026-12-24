//! The Today card's calendar: the month, each day's time logged, the day
//! picked and this week, and their hits.
use super::super::{
    island::{Island, Mode, Shape, CAL, CAL_COL, GROWN_H, LIST_W},
    model::{Clock, DayLog, Sample, Totals},
};
use super::{
    canvas::Canvas,
    card_left,
    compose::put,
    faint,
    list::{Laid, LIST_SHIFT},
    look::Look,
    need,
};
use crate::theme::{mix, Colors};
use chrono::{Datelike, NaiveDate};
use iced::Color;
use sauron::logtime::{format_hm, DayStatus, WEEKDAY_NAMES};
use std::time::Instant;
use tiny_skia::{Mask, Pixmap};

/// What the calendar card shows: the month on screen and the day picked,
/// and which month arrow the pointer is over (`-1`, `1`, or `0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    /// The first of the month shown.
    pub month: NaiveDate,
    pub pick: NaiveDate,
    pub hover: i8,
    /// Attendo's session ran out: "Sign in again" at the bottom, and
    /// whether the pointer is on it.
    pub sign_in: Option<bool>,
}

impl Calendar {
    /// This month, with today picked.
    pub fn today(date: NaiveDate) -> Self {
        Self {
            month: date.with_day(1).unwrap_or(date),
            pick: date,
            hover: 0,
            sign_in: None,
        }
    }
    /// The month `by` months from the one shown, kept between a year back
    /// and the month of `today`.
    pub fn turn(self, by: i32, today: NaiveDate) -> Self {
        let latest = Self::today(today).month;
        let earliest = latest
            .checked_sub_months(chrono::Months::new(12))
            .unwrap_or(latest);
        let month = if by < 0 {
            self.month.checked_sub_months(chrono::Months::new(1))
        } else {
            self.month.checked_add_months(chrono::Months::new(1))
        }
        .unwrap_or(self.month)
        .clamp(earliest, latest);
        Self { month, ..self }
    }
    fn can_turn(self, by: i32, today: NaiveDate) -> bool {
        self.turn(by, today).month != self.month
    }
}

// The calendar's column's layout, from its top left. Under the grid,
// `Below`.
/// The month's title line.
const TITLE_Y: f32 = 26.;
/// The arrows' centres.
const ARROWS: (f32, f32) = (218., 246.);
/// The weekday letters' line.
const LETTERS_Y: f32 = 50.;
/// The grid's left edge and top, and one cell's width, height and the room
/// after it.
const GRID: (f32, f32, f32, f32, f32) = (18., 60., 32., 30., 4.);
/// The room between the grid's rows.
const GRID_ROW_GAP: f32 = 2.;

/// The room "Sign in again" takes under the bars, and its button's height.
const SIGN_IN_H: f32 = 42.;
const SIGN_IN_BUTTON: f32 = 30.;

/// Under the month's grid, as many weeks as it has: the day picked's line,
/// this week's, the bottom of its bars, and the column's height.
struct Below {
    day: f32,
    week: f32,
    base: f32,
    /// The top of "Sign in again", when it's there.
    sign_in: f32,
    h: f32,
}

impl Below {
    fn of(cal: Calendar, start: u8) -> Self {
        let (_, gy, _, ch, _) = GRID;
        let lead = column(cal.month.weekday().num_days_from_monday(), start);
        let days = cal
            .month
            .checked_add_months(chrono::Months::new(1))
            .map_or(31, |next| (next - cal.month).num_days() as u32);
        let weeks = (lead + days).div_ceil(7);
        let day = gy + weeks as f32 * (ch + GRID_ROW_GAP) + 22.;
        let base = day + 40. + 42.;
        Below {
            day,
            week: day + 40.,
            base,
            sign_in: base + 28.,
            h: base + 28. + if cal.sign_in.is_some() { SIGN_IN_H } else { 0. },
        }
    }
}

/// What a click on the calendar lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalHit {
    Previous,
    Next,
    Day(NaiveDate),
    /// Sign in to Attendo again.
    SignIn,
}

/// The Today card's width and height: as tall as the month shown, with the
/// notifications' column (`list`) as tall as they need up to the window's
/// room.
pub(super) fn day_size(list: bool, laid: &Laid, cal: Calendar, start: u8) -> (f32, f32) {
    let col = Below::of(cal, start).h;
    if !list {
        return (CAL_COL, col);
    }
    let h = laid.h - LIST_SHIFT;
    (CAL.0, h.max(col).min(GROWN_H as f32 - 8.))
}

/// The Today card's left edge in the grown window.
pub(super) fn day_left(capsule: Shape, list: bool) -> f32 {
    card_left(capsule, if list { CAL.0 } else { CAL_COL })
}

/// The calendar's column's left edge: right of the notifications.
pub(super) fn cal_left(capsule: Shape, list: bool) -> f32 {
    day_left(capsule, list) + if list { LIST_W } else { 0. }
}

/// Whether `x` in the grown window is on the Today card's notifications.
pub fn on_list(capsule: Shape, list: bool, x: f32) -> bool {
    let lx = x - day_left(capsule, list);
    list && (0. ..LIST_W).contains(&lx)
}

/// Which column a weekday (`0` = Monday) takes, the week starting on `start`.
fn column(weekday: u32, start: u8) -> u32 {
    (weekday + 7 - u32::from(start)) % 7
}

/// Where day `date` of the month shown sits: its cell's top left.
fn cell(cal: Calendar, start: u8, date: NaiveDate) -> (f32, f32) {
    let (gx, gy, cw, ch, gap) = GRID;
    let lead = column(cal.month.weekday().num_days_from_monday(), start);
    let i = lead + date.day0();
    (
        gx + (i % 7) as f32 * (cw + gap),
        gy + (i / 7) as f32 * (ch + GRID_ROW_GAP),
    )
}

/// What's under `(x, y)` in the grown window, on the open Today card's
/// calendar (`list`: with the notifications beside it).
pub fn cal_hit(
    capsule: Shape,
    cal: Calendar,
    start: u8,
    list: bool,
    x: f32,
    y: f32,
) -> Option<CalHit> {
    let (lx, ly) = (x - cal_left(capsule, list), y);
    if (ly - TITLE_Y).abs() < 13. {
        if (lx - ARROWS.0).abs() < 13. {
            return Some(CalHit::Previous);
        }
        if (lx - ARROWS.1).abs() < 13. {
            return Some(CalHit::Next);
        }
    }
    if cal.sign_in.is_some() {
        let top = Below::of(cal, start).sign_in;
        if (GRID.0..CAL_COL - GRID.0).contains(&lx) && (top..top + SIGN_IN_BUTTON).contains(&ly) {
            return Some(CalHit::SignIn);
        }
    }
    let (_, _, cw, ch, _) = GRID;
    let mut date = cal.month;
    while date.month() == cal.month.month() {
        let (cx, cy) = cell(cal, start, date);
        if (cx..cx + cw).contains(&lx) && (cy..cy + ch).contains(&ly) {
            return Some(CalHit::Day(date));
        }
        date = date.succ_opt()?;
    }
    None
}

/// One day as the calendar shows it, if there's anything to show: today
/// live, the last month from Log time (Attendo's hours where it has them),
/// older days from Attendo's own history.
fn day_log(m: &Clock, sample: &Sample, t: &Totals, date: NaiveDate) -> Option<DayLog> {
    let ago = (sample.date - date).num_days();
    match ago {
        0 => Some(DayLog {
            active: t.active,
            ..sample.days[0]
        }),
        1..=30 => Some(sample.days[ago as usize]),
        31.. => {
            let report = m
                .frame
                .attendo
                .report
                .as_deref()
                .filter(|_| m.frame.attendo.linked)?;
            let day = report.history.iter().find(|d| d.date == date)?;
            Some(DayLog {
                active: day.seconds?,
                uncounted: day.counted == Some(false),
                ..Default::default()
            })
        }
        _ => None,
    }
}

/// A day's share of the weekly goal: spread over the weekdays, or the
/// whole week, as today's need is.
fn daily_goal(m: &Clock) -> u64 {
    let days = if m.frame.prefs.need_weekdays { 5 } else { 7 };
    (m.frame.weekly_goal_secs() / days).max(60)
}

/// Everything the calendar card is drawn from.
pub(super) struct Here<'a> {
    pub(super) m: &'a Clock,
    pub(super) k: &'a Colors,
    pub(super) l: &'a Look,
    pub(super) t: &'a Totals,
    pub(super) sample: &'a Sample,
    pub(super) island: &'a Island,
    pub(super) cal: Calendar,
    /// The notifications are on its left: a line between.
    pub(super) list: bool,
    /// The calendar's column's top left.
    pub(super) at: (f32, f32),
    pub(super) now: Instant,
}

/// The calendar's rows, each rising in after the one before: the month,
/// each day with a thin bar of the time logged; under it the day picked
/// (today, live) and this week.
pub(super) fn cal_rows(out: &mut Pixmap, g: &mut Canvas, h: &Here, mask: Option<&Mask>) {
    let (m, k, t, sample) = (h.m, h.k, h.t, h.sample);
    let motion = m.frame.prefs.motion;
    let (ox, oy) = h.at;
    let start = t.week.slots[0].weekday;
    let below = Below::of(h.cal, start);
    let centre = (ox + CAL_COL / 2., oy + below.h / 2.);
    let today = sample.date;
    let warm = h.l.tone;
    let good = mix(k.success, Color::WHITE, 0.12);
    let row = |i: usize| h.island.row(Mode::Card, i, h.now, motion);
    let daily = daily_goal(m);
    let pick = h.cal.pick;
    let picked = day_log(m, sample, t, pick).filter(|_| pick <= today);
    let target = if pick == today {
        need(m, t).unwrap_or(daily)
    } else {
        daily
    };
    let rx = ox + GRID.0;
    let rw = CAL_COL - 2. * GRID.0;

    // The line from the notifications; the month's name and its arrow
    // buttons.
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        if h.list {
            c.rect(ox, oy + 16., 1., below.h - 32., 0.5, faint(0.08));
        }
        c.text(
            &h.cal.month.format("%B %Y").to_string(),
            (ox + GRID.0) as i32,
            (oy + TITLE_Y) as i32,
            14,
            k.text,
        );
        for (by, x) in [(-1, ARROWS.0), (1, ARROWS.1)] {
            let on = h.cal.can_turn(by, today);
            let hot = on && h.cal.hover == by as i8;
            let (cx, cy, d) = (ox + x, oy + TITLE_Y, by as f32 * 2.6);
            // A round button: lit under the pointer, empty when it can't go.
            if on {
                let fill = faint(if hot { 0.2 } else { 0.08 });
                c.rect(cx - 12., cy - 12., 24., 24., 12., fill);
            }
            let col = match (on, hot) {
                (true, true) => k.text,
                (true, false) => k.secondary,
                _ => faint(0.18),
            };
            c.outline(
                &[(cx - d, cy - 5.), (cx + d, cy), (cx - d, cy + 5.)],
                1.7,
                col,
            );
        }
    });

    // The weekday letters; the day's time against its share of the goal.
    put(out, g, (row(1), 0.), centre, mask, &mut |c| {
        let (gx, _, cw, _, gap) = GRID;
        for col in 0..7u32 {
            let weekday = (u32::from(start) + col) % 7;
            let letter = &WEEKDAY_NAMES[weekday as usize][..1];
            let x = ox + gx + col as f32 * (cw + gap) + cw / 2.;
            c.center(letter, x as i32, (oy + LETTERS_Y) as i32, 11, k.secondary);
        }
        // The day picked: today, or its date, with what's known of it.
        let mut label = if pick == today {
            "Today".to_owned()
        } else {
            pick.format("%a %-d %b").to_string()
        };
        if picked.is_none() {
            label.push_str(if pick > today {
                " · not yet"
            } else {
                " · no time"
            });
        } else if picked.is_some_and(|d| d.uncounted) {
            label.push_str(" · not counted");
        }
        let y = oy + below.day;
        c.text(&label, rx as i32, y as i32, 13, k.text);
        if let Some(d) = picked {
            // "~": worked out from an old report, so it may be off.
            let about = if pick == today && m.frame.target_guessed(today) {
                "~"
            } else {
                ""
            };
            let of = format!(
                "of {about}{}",
                format_hm(target, false).replace("h 0m", "h")
            );
            let ow = c.width(&of, 12);
            let value = format_hm(d.active, true);
            let vw = c.width(&value, 13);
            c.text(&of, (rx + rw - ow) as i32, y as i32, 12, k.secondary);
            c.text(
                &value,
                (rx + rw - ow - 6. - vw) as i32,
                y as i32,
                13,
                k.text,
            );
            let by = y + 12.;
            c.rect(rx, by, rw, 7., 3.5, faint(0.12));
            let frac = (d.active as f32 / target.max(1) as f32).min(1.);
            if frac > 0. {
                let tone = if d.active >= target { good } else { warm };
                c.rect(rx, by, (rw * frac).max(7.), 7., 3.5, tone);
            }
        }
    });

    // The days.
    put(out, g, (row(2), 0.), centre, mask, &mut |c| {
        let (_, _, cw, ch, _) = GRID;
        let mut date = h.cal.month;
        while date.month() == h.cal.month.month() {
            let (cx, cy) = cell(h.cal, start, date);
            let (x, y) = (ox + cx, oy + cy);
            if date == pick {
                c.rect(x, y, cw, ch, 9., faint(0.12));
            }
            if date == today {
                c.ring(x, y, cw, ch, 9., 1.2, warm);
            }
            let future = date > today;
            let number = if future { k.secondary } else { k.text };
            c.center(
                &date.day().to_string(),
                (x + cw / 2.) as i32,
                (y + 12.) as i32,
                12,
                number,
            );
            if let Some(d) = day_log(m, sample, t, date).filter(|d| !future && d.active > 0) {
                let (bx, by) = (x + cw / 2. - 8., y + 21.);
                c.rect(bx, by, 16., 3., 1.5, faint(0.12));
                let frac = (d.active as f32 / daily as f32).min(1.);
                let tone = if d.uncounted {
                    faint(0.4)
                } else if d.active >= daily {
                    good
                } else {
                    warm
                };
                c.rect(bx, by, (16. * frac).max(3.), 3., 1.5, tone);
            }
            let Some(next) = date.succ_opt() else { break };
            date = next;
        }
    });

    // This week: its total against the goal, and a bar for each day.
    put(out, g, (row(3), 0.), centre, mask, &mut |c| {
        let goal = m.frame.weekly_goal_secs();
        let y = oy + below.week;
        c.text("This week", rx as i32, y as i32, 12, k.secondary);
        let of = format!(
            "of {}  ·  {}%",
            format_hm(goal, false).replace("h 0m", "h"),
            t.percent
        );
        let ow = c.width(&of, 12);
        let total = format_hm(t.week.total_secs, true);
        let tw = c.width(&total, 13);
        c.text(&of, (rx + rw - ow) as i32, y as i32, 12, k.secondary);
        c.text(
            &total,
            (rx + rw - ow - 6. - tw) as i32,
            y as i32,
            13,
            k.text,
        );
        let col = rw / 7.;
        let base = oy + below.base;
        for (i, slot) in t.week.slots.iter().enumerate() {
            let cx = rx + col * (i as f32 + 0.5);
            let frac = (slot.active_secs as f32 / daily as f32).min(1.);
            let bh = (24. * frac).max(3.);
            let tone = match slot.status {
                DayStatus::Today => warm,
                DayStatus::Upcoming => faint(0.08),
                _ if slot.active_secs >= daily => good,
                _ => faint(0.28),
            };
            c.rect(cx - 9., base - bh, 18., bh, 4., tone);
            let letter = &WEEKDAY_NAMES[usize::from(slot.weekday) % 7][..1];
            c.center(letter, cx as i32, (base + 13.) as i32, 11, k.secondary);
        }
        // Attendo's session ran out: the way back in.
        if let Some(hot) = h.cal.sign_in {
            let tone = mix(k.warning, Color::WHITE, 0.2);
            let fill = Color {
                a: if hot { 0.34 } else { 0.2 },
                ..tone
            };
            let y = oy + below.sign_in;
            c.button(
                rx,
                y,
                rw,
                SIGN_IN_BUTTON,
                "Attendo expired  ·  Sign in again",
                fill,
                k.text,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::desktop_clock::island;

    #[test]
    fn the_calendar_turns_months_and_picks_days() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let today = d(2026, 12, 14);
        let cal = Calendar::today(today);
        assert_eq!((cal.month, cal.pick), (d(2026, 12, 1), today));
        assert_eq!(cal.turn(1, today), cal, "never past this month");
        assert_eq!(cal.turn(-1, today).month, d(2026, 11, 1));
        let mut far = cal;
        for _ in 0..20 {
            far = far.turn(-1, today);
        }
        assert_eq!(far.month, d(2025, 12, 1), "a year back at most");
        assert!(!far.can_turn(-1, today) && far.can_turn(1, today));

        // December 2026 starts on a Tuesday: with Monday first it's in the
        // second column.
        assert_eq!(
            cell(cal, 0, d(2026, 12, 1)),
            (GRID.0 + GRID.2 + GRID.4, GRID.1)
        );
        // With Sunday first, the third.
        assert_eq!(
            cell(cal, 6, d(2026, 12, 1)).0,
            GRID.0 + 2. * (GRID.2 + GRID.4)
        );
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        // On the card's right, beside the notifications; the whole card
        // without them.
        for list in [true, false] {
            let left = cal_left(capsule, list);
            let (x, y) = cell(cal, 0, d(2026, 12, 14));
            assert_eq!(
                cal_hit(capsule, cal, 0, list, left + x + 10., y + 10.),
                Some(CalHit::Day(d(2026, 12, 14)))
            );
            assert_eq!(
                cal_hit(capsule, cal, 0, list, left + ARROWS.0, TITLE_Y),
                Some(CalHit::Previous)
            );
            assert_eq!(
                cal_hit(capsule, cal, 0, list, left + ARROWS.1 + 2., TITLE_Y - 3.),
                Some(CalHit::Next)
            );
            let below = Below::of(cal, 0);
            assert_eq!(cal_hit(capsule, cal, 0, list, left + 40., below.day), None);
            assert!(!on_list(capsule, list, left + 10.));
            assert_eq!(on_list(capsule, list, left - 10.), list);
        }
        // Under the grid, as many weeks as the month has: December 2026,
        // Monday first, has five; August 2026 six.
        let (_, gy, _, ch, _) = GRID;
        let five = Below::of(cal, 0);
        assert_eq!(five.day, gy + 5. * (ch + GRID_ROW_GAP) + 22.);
        let august = Calendar::today(d(2026, 8, 31));
        let six = Below::of(august, 0);
        assert_eq!(six.h - five.h, ch + GRID_ROW_GAP);
        assert!(six.h <= island::CAL.1);
        // Attendo's session ran out: a button under the bars, in reach.
        let expired = Calendar {
            sign_in: Some(false),
            ..august
        };
        let with = Below::of(expired, 0);
        assert!(with.h > six.h && with.h <= island::GROWN_H as f32 - 8.);
        let at = |cal, y| cal_hit(capsule, cal, 0, false, cal_left(capsule, false) + 140., y);
        assert_eq!(at(expired, with.sign_in + 15.), Some(CalHit::SignIn));
        assert_eq!(at(august, with.sign_in + 15.), None);
        assert!(ARROWS.1 + 13. <= island::CAL_COL);
    }
}
