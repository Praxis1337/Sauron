//! The Today card's calendar: the month, what Attendo says of each day, the
//! day picked, and Attendo's period, which opens on a page of its own; and
//! their hits.
use super::super::{
    island::{Island, Mode, Shape, CAL, CAL_COL, CARD_MOST, LIST_W},
    model::{Clock, DayLog, Frame, Sample, Totals},
    turning::CalNow,
};
use super::{
    bloom::{melting, Melts},
    canvas::{fit, Canvas},
    card_left,
    compose::{fading_line, put},
    glass,
    list::{Laid, LIST_SHIFT},
    need,
};
use crate::app::attendo::{counted_on_as_of, Report, Status, TodayRow};
use crate::icons::Icon;
use crate::theme::{mix, Colors};
use chrono::{Datelike, NaiveDate};
use iced::Color;
use sauron::logtime::{format_hm, WEEKDAY_NAMES};
use std::time::Instant;
use tiny_skia::{Mask, Pixmap};

/// What the calendar card shows: the month on screen and the day picked,
/// or Attendo's page; and what's under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    /// The first of the month shown.
    pub month: NaiveDate,
    pub pick: NaiveDate,
    /// Attendo's page is open.
    pub page: bool,
    pub hover: Option<CalHit>,
    /// What the tile at the bottom is.
    tile: Tile,
    /// "Count in Attendo" shows for the day picked, and can be pressed.
    counts: bool,
}

/// The tile at the bottom of the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tile {
    /// This week's hours: Attendo isn't followed, or hasn't said a thing.
    Week,
    /// Attendo's period: it opens its page.
    Period,
    /// Attendo's session ran out: the way back in.
    SignIn,
}

impl Calendar {
    /// This month, with today picked.
    pub fn today(date: NaiveDate) -> Self {
        Self {
            month: date.with_day(1).unwrap_or(date),
            pick: date,
            page: false,
            hover: None,
            tile: Tile::Week,
            counts: false,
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
    /// Whether it's anywhere but on today.
    fn strayed(self, today: NaiveDate) -> bool {
        let home = Self::today(today);
        (self.month, self.pick) != (home.month, home.pick)
    }
    /// Brought up to date with what the app knows: what the tile is, and
    /// whether the day picked can still be counted. A page there's nothing
    /// for any more closes.
    pub fn learn(self, frame: &Frame) -> Self {
        let account = &frame.attendo;
        let report = report_of(frame);
        let tile = if account.needs_sign_in() {
            Tile::SignIn
        } else if report.is_some() {
            Tile::Period
        } else {
            Tile::Week
        };
        let countable = report
            .and_then(|r| r.day(self.pick))
            .is_some_and(|d| d.can_review());
        Self {
            tile,
            counts: countable && !account.needs_sign_in() && !account.busy(),
            page: self.page && report.is_some(),
            ..self
        }
    }
    /// What a click on `hit` leaves on show.
    pub fn click(self, hit: CalHit, today: NaiveDate) -> Self {
        match hit {
            CalHit::Previous => self.turn(-1, today),
            CalHit::Next => self.turn(1, today),
            CalHit::Today => Self {
                month: Self::today(today).month,
                pick: today,
                ..self
            },
            CalHit::Day(day) if day <= today => Self { pick: day, ..self },
            CalHit::Period => Self { page: true, ..self },
            CalHit::Back => Self {
                page: false,
                ..self
            },
            CalHit::Day(_) | CalHit::Count | CalHit::SignIn | CalHit::Settings => self,
        }
    }
    /// The same, with what's under the pointer lit: nothing that a click
    /// does nothing on.
    pub fn over(self, hit: Option<CalHit>, today: NaiveDate) -> Self {
        let hover = hit.filter(|hit| match hit {
            CalHit::Previous => self.can_turn(-1, today),
            CalHit::Next => self.can_turn(1, today),
            CalHit::Today => self.strayed(today),
            CalHit::Day(day) => *day <= today,
            _ => true,
        });
        Self { hover, ..self }
    }
}

/// What a click on the calendar lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalHit {
    Previous,
    Next,
    /// Back to this month and today.
    Today,
    Day(NaiveDate),
    /// Count the day picked, in Attendo's window.
    Count,
    /// Attendo's tile: its page.
    Period,
    /// Sign in to Attendo again.
    SignIn,
    /// Off Attendo's page.
    Back,
    /// The gear: Settings › Island, in Sauron's window.
    Settings,
}

// The calendar's column's layout, from its top left.
/// The month's title line, level with the notifications'.
const TITLE_Y: f32 = 27.;
/// Where words start, and the tiles' sides.
const WORDS: f32 = 20.;
const TILES: f32 = 10.;
/// Back, today and next in one pill, left of the gear: their centres, and
/// how wide each is.
const ARROWS: [f32; 3] = [173., 199., 225.];
const ARROW_W: f32 = 26.;
/// The gear at the header's right, on both pages: its middle, how far round
/// it is drawn (as tall as the arrows' pill), and how far it takes clicks.
const GEAR: (f32, f32, f32) = (258., 12., 14.);
/// The weekday letters' line.
const LETTERS_Y: f32 = 58.;
/// The grid's left edge and top, and one cell's width, height and the room
/// after it.
const GRID: (f32, f32, f32, f32, f32) = (18., 69., 32., 30., 4.);
/// The room between the grid's rows.
const GRID_ROW_GAP: f32 = 2.;
/// The circle a day's number sits in, at the top of its cell.
const DISC: f32 = 13.;
/// The day's tile and the one at the bottom: how far up from the column's
/// bottom each starts, and how tall it is.
const DAY_TILE: (f32, f32) = (156., 78.);
const FOOT_TILE: (f32, f32) = (70., 60.);
/// "Count in Attendo", on the day's tile: how far down it, its width and
/// height.
const COUNT: (f32, f32, f32) = (29., 124., 26.);
/// The corners of the tiles.
const TILE_R: f32 = 16.;
/// The way back from Attendo's page: its middle, and how far round it.
const BACK: (f32, f32) = (25., 13.);
/// The period's ring on its page: its middle's height and its radius.
const DIAL: (f32, f32) = (114., 53.);

/// How many weeks the month shown touches, Monday first.
fn weeks(month: NaiveDate) -> u32 {
    let lead = month.weekday().num_days_from_monday();
    let days = month
        .checked_add_months(chrono::Months::new(1))
        .map_or(31, |next| (next - month).num_days() as u32);
    (lead + days).div_ceil(7)
}

/// The calendar's column's height, as tall as the month shown needs.
pub fn cal_height(cal: Calendar) -> f32 {
    let (_, gy, _, ch, _) = GRID;
    gy + weeks(cal.month) as f32 * (ch + GRID_ROW_GAP) + 10. + DAY_TILE.0
}

/// The Today card's width and height, its calendar `cal_h` tall: the
/// notifications' column (`list`) is as tall as they need up to the most a
/// card may be.
pub(super) fn day_size(list: bool, laid: &Laid, cal_h: f32) -> (f32, f32) {
    if !list {
        return (CAL_COL, cal_h);
    }
    let h = laid.h - LIST_SHIFT;
    (CAL.0, h.max(cal_h).min(CARD_MOST))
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

/// Where day `date` of `month` sits, Monday first: its cell's top left.
fn cell(month: NaiveDate, date: NaiveDate) -> (f32, f32) {
    let (gx, gy, cw, ch, gap) = GRID;
    let i = month.weekday().num_days_from_monday() + date.day0();
    (
        gx + (i % 7) as f32 * (cw + gap),
        gy + (i / 7) as f32 * (ch + GRID_ROW_GAP),
    )
}

/// Where the day picked sits, when it's in the month shown.
pub fn picked_at(cal: Calendar) -> Option<(f32, f32)> {
    let same = (cal.pick.year(), cal.pick.month()) == (cal.month.year(), cal.month.month());
    same.then(|| cell(cal.month, cal.pick))
}

/// The days of `month`, in order.
fn days_of(month: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    month
        .iter_days()
        .take_while(move |d| d.month() == month.month())
}

/// What's under `(x, y)` in the grown window, on the open Today card's
/// calendar (`list`: with the notifications beside it).
pub fn cal_hit(capsule: Shape, cal: Calendar, list: bool, x: f32, y: f32) -> Option<CalHit> {
    let (lx, ly) = (x - cal_left(capsule, list), y);
    if !(0. ..CAL_COL).contains(&lx) {
        return None;
    }
    if (lx - GEAR.0).abs() < GEAR.2 && (ly - TITLE_Y).abs() < GEAR.2 {
        return Some(CalHit::Settings);
    }
    if cal.page {
        let near = (lx - BACK.0).hypot(ly - TITLE_Y) <= BACK.1 + 3.;
        return near.then_some(CalHit::Back);
    }
    if (ly - TITLE_Y).abs() < 14. {
        let arrows = [CalHit::Previous, CalHit::Today, CalHit::Next];
        let on = ARROWS.iter().position(|a| (lx - a).abs() < ARROW_W / 2.);
        return on.map(|i| arrows[i]);
    }
    let h = cal_height(cal);
    if (TILES..CAL_COL - TILES).contains(&lx) {
        let top = h - FOOT_TILE.0;
        if (top..top + FOOT_TILE.1).contains(&ly) {
            return match cal.tile {
                Tile::Week => None,
                Tile::Period => Some(CalHit::Period),
                Tile::SignIn => Some(CalHit::SignIn),
            };
        }
        let top = h - DAY_TILE.0 + COUNT.0;
        let left = CAL_COL - TILES - 10. - COUNT.1;
        let on = lx >= left && (top..top + COUNT.2).contains(&ly);
        if cal.counts && on {
            return Some(CalHit::Count);
        }
    }
    let (_, _, cw, ch, _) = GRID;
    days_of(cal.month)
        .find(|&date| {
            let (cx, cy) = cell(cal.month, date);
            (cx..cx + cw).contains(&lx) && (cy..cy + ch).contains(&ly)
        })
        .map(CalHit::Day)
}

/// Attendo's report, while it's connected.
fn report_of(frame: &Frame) -> Option<&Report> {
    let account = &frame.attendo;
    account.report.as_deref().filter(|_| account.linked)
}

/// One day as the calendar shows it, if there's anything to show: today
/// live, the last month from Log time (Attendo's hours where it has them),
/// older days from what Attendo said of them.
fn day_log(m: &Clock, sample: &Sample, t: &Totals, date: NaiveDate) -> Option<DayLog> {
    let ago = (sample.date - date).num_days();
    match ago {
        0 => Some(DayLog {
            active: t.active,
            ..sample.days[0]
        }),
        1..=30 => Some(sample.days[ago as usize]),
        31.. => {
            let day = m.frame.days.get(&date)?;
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

/// How a day stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    /// It's still going.
    Today,
    Counted,
    /// Attendo left it out, but it can still be counted.
    CanCount,
    NotCounted,
    /// Time was logged, and Attendo says nothing of it.
    Logged,
    Nothing,
    /// Too long ago for Sauron to say.
    Unknown,
}

/// Whether Attendo counted `date`, and if it still can: from its report,
/// or what's kept of the ones before.
fn counted(m: &Clock, date: NaiveDate) -> Option<(bool, bool)> {
    let r = report_of(&m.frame)?;
    if let Some(day) = r.day(date).filter(|d| d.attended()) {
        return Some((day.counted?, day.can_review()));
    }
    // The report's own day isn't among those before it.
    let counted = match r.today_row {
        TodayRow::Row { counted, .. } if r.as_of == date => counted,
        _ => m.frame.days.get(&date).and_then(|d| d.counted),
    };
    Some((counted?, false))
}

impl Standing {
    fn of(m: &Clock, date: NaiveDate, today: NaiveDate, log: Option<DayLog>) -> Self {
        if date == today {
            return Self::Today;
        }
        match counted(m, date) {
            Some((true, _)) => Self::Counted,
            Some((_, true)) => Self::CanCount,
            Some(_) => Self::NotCounted,
            None => match log {
                Some(d) if d.uncounted => Self::NotCounted,
                Some(d) if d.active > 0 => Self::Logged,
                Some(_) => Self::Nothing,
                None => Self::Unknown,
            },
        }
    }

    /// Whether it's held against a goal: a day that isn't counted, or had no
    /// time, has none to reach.
    fn has_goal(self) -> bool {
        matches!(self, Self::Today | Self::Counted | Self::Logged)
    }

    /// In words, on the day's tile.
    fn says(self) -> &'static str {
        match self {
            Self::Today => "Counting now",
            Self::Counted => "Counted",
            Self::CanCount => "Can still count",
            Self::NotCounted => "Not counted",
            Self::Logged => "",
            Self::Nothing => "No time",
            Self::Unknown => "Too far back",
        }
    }
}

/// Attendo's period, as the tile and its page show it.
struct Period {
    total: u64,
    goal: u64,
    /// The days counted, of 7.
    done: usize,
    /// Today is one of them already.
    today_counted: bool,
    start: NaiveDate,
    previous: Option<u64>,
}

impl Period {
    /// Live, as Log time counts it, when the week follows Attendo; as last
    /// reported otherwise.
    fn of(m: &Clock, sample: &Sample, t: &Totals) -> Option<Self> {
        let r = report_of(&m.frame)?;
        // As the count itself has it, so today isn't in it twice.
        let today_counted = today_counted(&m.frame, sample.date);
        Some(match sample.so_far {
            Some((start, done)) => Self {
                total: t.week.total_secs,
                goal: m.frame.weekly_goal_secs(),
                done: done.min(7),
                today_counted,
                start,
                // A period that began since the report isn't the one its
                // "last" came before.
                previous: r.previous.filter(|_| start <= r.as_of),
            },
            None => Self {
                total: r.total,
                goal: r.target.unwrap_or_else(|| m.frame.weekly_goal_secs()),
                done: r.counted.min(7),
                today_counted,
                start: r.start,
                previous: r.previous,
            },
        })
    }

    fn part(&self) -> f32 {
        (self.total as f32 / self.goal.max(1) as f32).min(1.)
    }
}

/// Whether Attendo counted `today` already.
pub fn today_counted(frame: &Frame, today: NaiveDate) -> bool {
    report_of(frame).is_some_and(|r| r.as_of == today && counted_on_as_of(r) == Some(true))
}

/// When Attendo's hours were read: "13:04", or "26 Dec" on another day.
fn read_at(r: &Report, today: NaiveDate) -> String {
    if r.as_of == today {
        r.updated.format("%H:%M").to_string()
    } else {
        r.as_of.format("%-d %b").to_string()
    }
}

/// A goal, short: "30h", "4h 17m".
pub(super) fn goal_text(secs: u64) -> String {
    format_hm(secs, false).replace("h 0m", "h")
}

/// Everything the calendar card is drawn from.
pub(super) struct Here<'a> {
    pub(super) m: &'a Clock,
    pub(super) k: &'a Colors,
    pub(super) t: &'a Totals,
    pub(super) sample: &'a Sample,
    pub(super) island: &'a Island,
    pub(super) look: &'a CalNow,
    /// The notifications are on its left: a line between, as tall as the
    /// card.
    pub(super) list: bool,
    pub(super) card_h: f32,
    /// The calendar's column's top left.
    pub(super) at: (f32, f32),
    pub(super) now: Instant,
}

/// The card's colours for the calendar.
struct Tones {
    /// The accent, a little lighter on dark glass.
    warm: Color,
    good: Color,
    /// What can still be done something about.
    can: Color,
    /// White on dark glass, black on light, for fills.
    veil: Color,
}

impl Tones {
    fn of(k: &Colors) -> Self {
        let lift = |c: Color, by: f32| if k.dark { mix(c, Color::WHITE, by) } else { c };
        Self {
            warm: lift(k.accent, 0.12),
            good: lift(k.success, 0.12),
            can: lift(k.warning, 0.2),
            veil: if k.dark { Color::WHITE } else { Color::BLACK },
        }
    }
    fn faint(&self, a: f32) -> Color {
        Color { a, ..self.veil }
    }
}

type Row = fn(&mut Canvas, &Here, &Tones);
/// The calendar's rows and Attendo's page's, top to bottom.
const MONTH_ROWS: [Row; 5] = [head, letters, days, day_tile, foot_tile];
const PERIOD_ROWS: [Row; 3] = [period_head, dial, period_facts];

/// The calendar's column: each row rising in after the one before as the
/// card opens; one page melting into the other when it's switched.
pub(super) fn cal_rows(out: &mut Pixmap, g: &mut Canvas, h: &Here, mask: Option<&Mask>) {
    let motion = h.m.frame.prefs.motion;
    let (ox, oy) = h.at;
    let centre = (ox + CAL_COL / 2., oy + h.look.height / 2.);
    let tones = Tones::of(h.k);
    let row = |i: usize| h.island.row(Mode::Card, i, h.now, motion);
    if h.list {
        put(out, g, (row(0), 0.), centre, mask, &mut |c| {
            fading_line(&mut c.img, ox, oy + 14., h.card_h - 28., tones.faint(0.12));
        });
    }
    let rows = |page: bool| -> &'static [Row] {
        if page {
            &PERIOD_ROWS
        } else {
            &MONTH_ROWS
        }
    };
    let page = &h.look.page;
    if page.is_whole() {
        for (i, draw) in rows(h.look.cal.page).iter().enumerate() {
            put(out, g, (row(i.min(3)), 0.), centre, mask, &mut |c| {
                draw(c, h, &tones)
            });
        }
        return;
    }
    let by = Melts {
        far: 0.,
        goes: 8.,
        comes: 10.,
    };
    let area = (ox + 1., oy, CAL_COL - 1., h.look.height);
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        melting(c, area, page, &h.look.cal.page, &by, 1., &mut |c, page| {
            for draw in rows(*page) {
                draw(c, h, &tones);
            }
        });
    });
}

/// An arrow's head in the middle of `(x, y)`, pointing `by`'s way.
fn arrow(c: &mut Canvas, x: f32, y: f32, by: f32, tone: Color) {
    let d = by * 2.2;
    let points = [(x - d, y - 4.4), (x + d, y), (x - d, y + 4.4)];
    c.outline(&points, 1.7, tone);
}

/// The gear at the header's right: Settings › Island.
fn gear(c: &mut Canvas, h: &Here, tones: &Tones) {
    let (ox, oy) = h.at;
    let (x, y) = (ox + GEAR.0, oy + TITLE_Y);
    let lit = h.look.cal.hover == Some(CalHit::Settings);
    c.circle(x, y, GEAR.1, tones.faint(if lit { 0.2 } else { 0.09 }));
    let ink = if lit { h.k.text } else { h.k.secondary };
    c.icon(Icon::Settings, x as i32, y as i32, 16, ink);
}

/// The month and its year, and the pill that turns it: back, today, next.
fn head(c: &mut Canvas, h: &Here, tones: &Tones) {
    let (k, cal, today) = (h.k, h.look.cal, h.sample.date);
    let (ox, oy) = h.at;
    let y = oy + TITLE_Y;
    let by = Melts {
        far: 8.,
        goes: 5.,
        comes: 7.,
    };
    let room = (ox + WORDS, y - 11., ARROWS[0] - ARROW_W - WORDS, 22.);
    melting(
        c,
        room,
        &h.look.month,
        &cal.month,
        &by,
        1.,
        &mut |c, month| {
            let name = month.format("%B").to_string();
            let x = ox + WORDS;
            c.text(&name, x as i32, y as i32, 15, k.text);
            let nx = x + c.width(&name, 15) + 5.;
            let year = month.year().to_string();
            c.text(&year, nx as i32, y as i32, 14, k.secondary);
        },
    );
    let (left, wide) = (ox + ARROWS[0] - ARROW_W / 2., 3. * ARROW_W);
    c.rect(left, y - 12., wide, 24., 12., tones.faint(0.09));
    let parts = [
        (CalHit::Previous, cal.can_turn(-1, today)),
        (CalHit::Today, cal.strayed(today)),
        (CalHit::Next, cal.can_turn(1, today)),
    ];
    for ((hit, on), x) in parts.into_iter().zip(ARROWS) {
        let x = ox + x;
        if on && cal.hover == Some(hit) {
            c.rect(
                x - ARROW_W / 2.,
                y - 12.,
                ARROW_W,
                24.,
                12.,
                tones.faint(0.14),
            );
        }
        let tone = if on { k.text } else { tones.faint(0.25) };
        match hit {
            CalHit::Previous => arrow(c, x, y, -1., tone),
            CalHit::Next => arrow(c, x, y, 1., tone),
            _ => c.circle(x, y, 2.5, tone),
        }
    }
    gear(c, h, tones);
}

fn letters(c: &mut Canvas, h: &Here, _: &Tones) {
    let (gx, _, cw, _, gap) = GRID;
    let (ox, oy) = h.at;
    for (col, name) in WEEKDAY_NAMES.iter().enumerate() {
        let x = ox + gx + col as f32 * (cw + gap) + cw / 2.;
        c.center(
            &name[..1],
            x as i32,
            (oy + LETTERS_Y) as i32,
            11,
            h.k.secondary,
        );
    }
}

/// The month's days: a soft band over the period, today in a full circle, a
/// ring round the day picked, and under each what Attendo says of it.
fn days(c: &mut Canvas, h: &Here, tones: &Tones) {
    let (ox, oy) = h.at;
    let (gx, gy, cw, ch, gap) = GRID;
    let month = h.look.cal.month;
    let by = Melts {
        far: 18.,
        goes: 7.,
        comes: 9.,
    };
    let rows = weeks(month).max(h.look.month.old.as_ref().map_or(0, |(m, _)| weeks(*m)));
    let area = (
        ox + gx,
        oy + gy,
        7. * (cw + gap) - gap,
        rows as f32 * (ch + GRID_ROW_GAP),
    );
    melting(c, area, &h.look.month, &month, &by, 1., &mut |c, month| {
        month_days(c, h, tones, *month)
    });
    let (x, y, a) = h.look.ring;
    if a > 0. {
        let left = ox + x + cw / 2. - DISC;
        let ring = Color {
            a: 0.85 * a.min(1.),
            ..h.k.text
        };
        c.ring(left, oy + y, 2. * DISC, 2. * DISC, DISC, 1.6, ring);
    }
}

fn month_days(c: &mut Canvas, h: &Here, tones: &Tones, month: NaiveDate) {
    let (m, k, today) = (h.m, h.k, h.sample.date);
    let (ox, oy) = h.at;
    let (_, _, cw, _, _) = GRID;
    let (base, _) = glass(k);
    // The period so far, one piece for each week it's in.
    if let Some(p) = Period::of(m, h.sample, h.t) {
        let mut pieces: Vec<(f32, f32, f32)> = Vec::new();
        for day in days_of(month).filter(|d| (p.start..=today).contains(d)) {
            let (x, y) = cell(month, day);
            match pieces.last_mut().filter(|last| last.2 == y) {
                Some(last) => last.1 = x,
                None => pieces.push((x, x, y)),
            }
        }
        for (from, to, y) in pieces {
            let x = ox + from + cw / 2. - DISC;
            let wide = to - from + 2. * DISC;
            c.rect(x, oy + y, wide, 2. * DISC, DISC, tones.faint(0.085));
        }
    }
    for day in days_of(month) {
        let (x, y) = cell(month, day);
        let (mx, top) = (ox + x + cw / 2., oy + y);
        let (is_today, future) = (day == today, day > today);
        if is_today {
            c.circle(mx, top + DISC, DISC, k.accent);
        } else if h.look.cal.hover == Some(CalHit::Day(day)) {
            c.circle(mx, top + DISC, DISC, tones.faint(0.12));
        }
        let number = match day.weekday().num_days_from_monday() {
            _ if is_today => Color::WHITE,
            _ if future => mix(base, k.text, 0.5),
            5 | 6 => mix(base, k.text, 0.78),
            _ => k.text,
        };
        c.bold = is_today;
        let number_at = (mx as i32, (top + DISC) as i32);
        c.center(&day.day().to_string(), number_at.0, number_at.1, 13, number);
        c.bold = false;
        if is_today || future {
            continue;
        }
        let log = day_log(m, h.sample, h.t, day);
        let under = top + 28.;
        match Standing::of(m, day, today, log) {
            Standing::Counted => c.circle(mx, under, 2., tones.good),
            Standing::CanCount => c.ring(mx - 3., under - 3., 6., 6., 3., 1.5, tones.can),
            // Without Attendo to say it: green when it reached its share.
            Standing::Logged
                if report_of(&m.frame).is_none()
                    && log.is_some_and(|d| d.active >= daily_goal(m)) =>
            {
                c.circle(mx, under, 2., tones.good)
            }
            Standing::Logged => c.circle(mx, under, 2., tones.faint(0.45)),
            _ => {}
        }
    }
}

/// A tile's glass, `(top, height)` down the column.
fn tile(c: &mut Canvas, h: &Here, tones: &Tones, (top, high): (f32, f32), a: f32) {
    let (ox, oy) = h.at;
    let (x, y, w) = (ox + TILES, oy + top, CAL_COL - 2. * TILES);
    if let Some(p) = super::canvas::smooth_path(x, y, w, high, TILE_R) {
        c.fill(&p, tones.faint(a));
    }
}

/// The sign beside a day's standing, its middle at `(x, y)`.
fn sign(c: &mut Canvas, how: Standing, (x, y): (f32, f32), tone: Color) {
    match how {
        Standing::Today => c.circle(x, y, 2.6, tone),
        Standing::Counted => {
            let points = [(x - 4.2, y + 0.5), (x - 1.4, y + 3.3), (x + 4.2, y - 2.8)];
            c.outline(&points, 1.7, tone)
        }
        Standing::CanCount => {
            c.outline(&[(x, y - 4.), (x, y + 0.8)], 1.7, tone);
            c.circle(x, y + 4., 1.1, tone)
        }
        Standing::NotCounted | Standing::Nothing | Standing::Unknown => {
            c.outline(&[(x - 3.6, y), (x + 3.6, y)], 1.7, tone)
        }
        Standing::Logged => {}
    }
}

/// How full a day's bar is, and its colour.
fn day_bar(h: &Here, tones: &Tones, day: NaiveDate) -> (f32, Color) {
    let (m, today) = (h.m, h.sample.date);
    let Some(log) = day_log(m, h.sample, h.t, day) else {
        return (0., tones.faint(0.45));
    };
    let goal = day_goal(h, day);
    let tone = if !Standing::of(m, day, today, Some(log)).has_goal() {
        tones.faint(0.45)
    } else if log.active >= goal && day != today {
        tones.good
    } else {
        tones.warm
    };
    ((log.active as f32 / goal.max(1) as f32).min(1.), tone)
}

/// What a day is held against: today's need, else its share of the goal.
fn day_goal(h: &Here, day: NaiveDate) -> u64 {
    let share = daily_goal(h.m);
    if day == h.sample.date {
        need(h.m, h.t).unwrap_or(share)
    } else {
        share
    }
}

/// The day picked: its name, how it stands, its hours, and a thin bar.
fn day_tile(c: &mut Canvas, h: &Here, tones: &Tones) {
    let (ox, oy) = h.at;
    let top = h.look.height - DAY_TILE.0;
    tile(c, h, tones, (top, DAY_TILE.1), 0.075);
    let (left, right) = (ox + TILES + 12., ox + CAL_COL - TILES - 12.);
    let y = oy + top;
    let by = Melts {
        far: 6.,
        goes: 5.,
        comes: 7.,
    };
    let area = (left, y + 6., right - left, 50.);
    let pick = h.look.cal.pick;
    melting(c, area, &h.look.pick, &pick, &by, 1., &mut |c, day| {
        day_words(c, h, tones, *day, (left, right, y))
    });
    // Its bar glides from the last day's length.
    let bar = y + DAY_TILE.1 - 15.;
    c.rect(left, bar, right - left, 5., 2.5, tones.faint(0.14));
    let ((first, second, part), far) = h.look.filled;
    let between =
        |a: (f32, Color), b: (f32, Color), t: f32| (a.0 + (b.0 - a.0) * t, mix(a.1, b.1, t));
    let was = between(day_bar(h, tones, first), day_bar(h, tones, second), part);
    let (long, tone) = between(was, day_bar(h, tones, pick), far);
    let long = long * (right - left);
    if long > 0.5 {
        c.rect(left, bar, long.max(5.), 5., 2.5, tone);
    }
}

fn day_words(
    c: &mut Canvas,
    h: &Here,
    tones: &Tones,
    day: NaiveDate,
    (left, right, y): (f32, f32, f32),
) {
    let (m, k, today) = (h.m, h.k, h.sample.date);
    let log = day_log(m, h.sample, h.t, day);
    let how = Standing::of(m, day, today, log);
    // How it stands, on the right, with its sign.
    let says = how.says();
    let line = y + 18.;
    let mut end = right;
    if !says.is_empty() {
        let (tone, words) = match how {
            Standing::Today => (tones.warm, k.text),
            Standing::Counted => (tones.good, tones.good),
            Standing::CanCount => (tones.can, tones.can),
            _ => (k.secondary, k.secondary),
        };
        let x = right - c.width(says, 12);
        c.text(says, x as i32, line as i32, 12, words);
        sign(c, how, (x - 11., line), tone);
        end = x - 18.;
    }
    let name = if day == today {
        "Today".to_owned()
    } else {
        day.format("%A %-d %b").to_string()
    };
    c.bold = true;
    let name = fit(c, &name, 13, end - 10. - left);
    c.text(&name, left as i32, line as i32, 13, k.text);
    // Its hours, against its goal when it has one.
    let line = y + 42.;
    let hours = log.map_or_else(|| "—".to_owned(), |d| format_hm(d.active, true));
    c.text(&hours, left as i32, line as i32, 20, k.text);
    let x = left + c.width(&hours, 20) + 7.;
    c.bold = false;
    if how.has_goal() && log.is_some() {
        // "~": worked out from an old report, so it may be off.
        let about = if day == today && m.frame.target_guessed(today) {
            "~"
        } else {
            ""
        };
        let of = format!("of {about}{}", goal_text(day_goal(h, day)));
        c.text(&of, x as i32, (line + 2.) as i32, 12, k.secondary);
    }
    if how == Standing::CanCount && !m.frame.attendo.needs_sign_in() {
        // Attendo does one thing at a time: until it's free, what it does.
        let account = &m.frame.attendo;
        let label = match account.status {
            Status::Reviewing => "Opening…",
            _ if account.busy() => account.button(),
            _ => "Count in Attendo",
        };
        let lit = h.look.cal.hover == Some(CalHit::Count);
        let fill = match (account.busy(), lit) {
            (true, _) => tones.faint(0.14),
            (_, true) if k.dark => mix(tones.can, Color::WHITE, 0.25),
            (_, true) => mix(tones.can, Color::BLACK, 0.15),
            _ => tones.can,
        };
        let ink = match account.busy() {
            true => k.secondary,
            false if k.dark => Color::from_rgb8(43, 26, 6),
            false => Color::WHITE,
        };
        let (down, w, high) = COUNT;
        c.rect(right + 2. - w, y + down, w, high, high / 2., fill);
        c.bold = true;
        let middle = (right + 2. - w / 2., y + down + high / 2.);
        c.center(label, middle.0 as i32, middle.1 as i32, 12, ink);
        c.bold = false;
    }
}

/// The tile at the bottom: Attendo's period, which opens its page; the way
/// back in when the session ran out; or simply this week.
fn foot_tile(c: &mut Canvas, h: &Here, tones: &Tones) {
    let (m, k, cal) = (h.m, h.k, h.look.cal);
    let (ox, oy) = h.at;
    let top = h.look.height - FOOT_TILE.0;
    let lit = matches!(cal.hover, Some(CalHit::Period | CalHit::SignIn));
    tile(
        c,
        h,
        tones,
        (top, FOOT_TILE.1),
        if lit { 0.13 } else { 0.075 },
    );
    let y = oy + top;
    let period = Period::of(m, h.sample, h.t);
    let (total, goal) = match &period {
        Some(p) => (p.total, p.goal),
        None => (h.t.week.total_secs, m.frame.weekly_goal_secs()),
    };
    let part = (total as f32 / goal.max(1) as f32).min(1.);
    let tone = match cal.tile {
        Tile::SignIn => tones.faint(0.4),
        _ if total >= goal => tones.good,
        _ => tones.warm,
    };
    let (rx, ry) = (ox + TILES + 30., y + 30.);
    c.round_arc(rx, ry, 15., 1., 5., tones.faint(0.14));
    c.round_arc(rx, ry, 15., part, 5., tone);
    let left = ox + TILES + 60.;
    let most = CAL_COL - TILES - 26. - (TILES + 60.);
    let (first, second) = (y + 21., y + 40.);
    let below = match (cal.tile, &period) {
        (Tile::SignIn, _) => match report_of(&m.frame) {
            Some(r) if r.as_of == h.sample.date => {
                format!("Showing hours saved at {}", read_at(r, h.sample.date))
            }
            Some(r) => format!("Showing hours saved {}", read_at(r, h.sample.date)),
            None => "Your session ran out".to_owned(),
        },
        _ if m.frame.attendo.status == Status::SigningIn => m.frame.attendo.button().to_owned(),
        (_, Some(p)) => format!("{} of 7 days counted", p.done),
        _ => "This week".to_owned(),
    };
    let below = fit(c, &below, 12, most);
    c.text(&below, left as i32, second as i32, 12, k.secondary);
    c.bold = true;
    if cal.tile == Tile::SignIn {
        c.text("Sign in to Attendo", left as i32, first as i32, 14, k.text);
        c.bold = false;
    } else {
        let hours = format_hm(total, true);
        c.text(&hours, left as i32, first as i32, 14, k.text);
        let x = left + c.width(&hours, 14) + 6.;
        c.bold = false;
        let of = format!("of {}", goal_text(goal));
        c.text(&of, x as i32, (first + 1.) as i32, 12, k.secondary);
    }
    if cal.tile != Tile::Week {
        arrow(c, ox + CAL_COL - TILES - 16., y + 30., 1., k.secondary);
    }
}

/// Attendo's page: its name, the way back, and when it was read.
fn period_head(c: &mut Canvas, h: &Here, tones: &Tones) {
    let (ox, oy) = h.at;
    let y = oy + TITLE_Y;
    let lit = h.look.cal.hover == Some(CalHit::Back);
    let fill = tones.faint(if lit { 0.2 } else { 0.09 });
    c.circle(ox + BACK.0, y, BACK.1, fill);
    arrow(c, ox + BACK.0, y, -1., h.k.text);
    c.text("Attendo", (ox + 48.) as i32, y as i32, 15, h.k.text);
    gear(c, h, tones);
    let account = &h.m.frame.attendo;
    let said = match report_of(&h.m.frame) {
        _ if account.busy() => account.button().to_owned(),
        Some(r) => format!("Synced {}", read_at(r, h.sample.date)),
        None => return,
    };
    let x = ox + GEAR.0 - GEAR.1 - 8. - c.width(&said, 12);
    c.text(&said, x as i32, y as i32, 12, h.k.secondary);
}

/// The period's hours in a ring, and a circle for each of its seven days.
fn dial(c: &mut Canvas, h: &Here, tones: &Tones) {
    let Some(p) = Period::of(h.m, h.sample, h.t) else {
        return;
    };
    let (ox, oy) = h.at;
    let (x, y, r) = (ox + CAL_COL / 2., oy + DIAL.0, DIAL.1);
    let tone = if p.total >= p.goal {
        tones.good
    } else {
        tones.warm
    };
    c.round_arc(x, y, r, 1., 11., tones.faint(0.12));
    c.round_arc(x, y, r, p.part() * h.look.swept, 11., tone);
    c.bold = true;
    let hours = format_hm(p.total, true);
    // Past 99 hours it's smaller, to stay inside the ring.
    let size = if hours.len() > 7 { 16 } else { 19 };
    c.center(&hours, x as i32, (y - 7.) as i32, size, h.k.text);
    c.bold = false;
    let of = format!("of {}", goal_text(p.goal));
    c.center(&of, x as i32, (y + 13.) as i32, 12, h.k.secondary);
    // Seven circles: counted, today under way, still to come.
    let y = oy + 198.;
    for i in 0..7 {
        let x = x + (i as f32 - 3.) * 29.;
        if i < p.done {
            c.circle(x, y, 10., mix(tones.good, Color::BLACK, 0.3));
            let points = [(x - 3.6, y + 0.4), (x - 1.1, y + 2.9), (x + 3.7, y - 2.5)];
            c.outline(&points, 1.8, Color::WHITE);
        } else if i == p.done && !p.today_counted {
            c.ring(x - 10., y - 10., 20., 20., 10., 2., tones.warm);
            c.circle(x, y, 3., tones.warm);
        } else {
            c.ring(x - 10., y - 10., 20., 20., 10., 1.5, tones.faint(0.24));
        }
    }
    let says = format!("{} of 7 days counted", p.done);
    let says_at = (x as i32, (oy + 224.) as i32);
    c.center(
        &says,
        says_at.0,
        says_at.1,
        12,
        mix(h.k.secondary, h.k.text, 0.5),
    );
}

/// The period in numbers, at the page's bottom.
fn period_facts(c: &mut Canvas, h: &Here, tones: &Tones) {
    const LINE: f32 = 36.;
    let Some(p) = Period::of(h.m, h.sample, h.t) else {
        return;
    };
    // Up to the next minute, as Log time says it.
    let left = match p.goal.saturating_sub(p.total).div_ceil(60) * 60 {
        0 => "Reached".to_owned(),
        left => format_hm(left, true),
    };
    let mut facts = vec![
        ("Started", p.start.format("%a %-d %b").to_string()),
        ("Left to goal", left),
    ];
    if let Some(last) = p.previous {
        facts.push(("Last period", format_hm(last, true)));
    }
    let high = facts.len() as f32 * LINE;
    let top = h.look.height - TILES - high;
    tile(c, h, tones, (top, high), 0.075);
    let (ox, oy) = h.at;
    let (x, end) = (ox + TILES + 12., ox + CAL_COL - TILES - 12.);
    for (i, (name, value)) in facts.iter().enumerate() {
        let y = oy + top + (i as f32 + 0.5) * LINE;
        if i > 0 {
            c.rect(x, y - LINE / 2., end - x, 1., 0., tones.faint(0.08));
        }
        c.text(name, x as i32, y as i32, 13, h.k.text);
        let vx = end - c.width(value, 13);
        c.text(value, vx as i32, y as i32, 13, h.k.secondary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::attendo::{Day, Saved, View};
    use crate::app::desktop_clock::island;
    use std::sync::Arc;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    const CAPSULE: Shape = Shape {
        x: 0.,
        w: 300.,
        h: 28.,
        r: 14.,
    };

    #[test]
    fn the_calendar_turns_months_and_picks_days() {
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
        // The dot between the arrows comes back to today.
        assert!(!cal.strayed(today) && far.strayed(today));
        assert_eq!(far.click(CalHit::Today, today), cal);
        let picked = cal.click(CalHit::Day(d(2026, 12, 9)), today);
        assert_eq!(picked.pick, d(2026, 12, 9));
        assert_eq!(cal.click(CalHit::Day(d(2026, 12, 15)), today), cal);

        // December 2026 starts on a Tuesday: with Monday first it's in the
        // second column.
        assert_eq!(
            cell(cal.month, d(2026, 12, 1)),
            (GRID.0 + GRID.2 + GRID.4, GRID.1)
        );
        // On the card's right, beside the notifications; the whole card
        // without them.
        for list in [true, false] {
            let left = cal_left(CAPSULE, list);
            let hit = |x: f32, y: f32| cal_hit(CAPSULE, cal, list, left + x, y);
            let (x, y) = cell(cal.month, d(2026, 12, 14));
            assert_eq!(hit(x + 10., y + 10.), Some(CalHit::Day(d(2026, 12, 14))));
            assert_eq!(hit(ARROWS[0], TITLE_Y), Some(CalHit::Previous));
            assert_eq!(hit(ARROWS[1], TITLE_Y), Some(CalHit::Today));
            assert_eq!(hit(ARROWS[2] + 2., TITLE_Y - 3.), Some(CalHit::Next));
            for (x, y) in [(0., 0.), (-13., 13.), (13., -13.)] {
                let gear = hit(GEAR.0 + x, TITLE_Y + y);
                assert_eq!(gear, Some(CalHit::Settings));
            }
            assert_eq!(hit(40., cal_height(cal) - DAY_TILE.0 + 10.), None);
            assert!(!on_list(CAPSULE, list, left + 10.));
            assert_eq!(on_list(CAPSULE, list, left - 10.), list);
        }
        // As many weeks as the month has: December 2026, Monday first, has
        // five; August 2026 six.
        let august = Calendar::today(d(2026, 8, 31));
        let six = cal_height(august);
        assert_eq!(six - cal_height(cal), GRID.3 + GRID_ROW_GAP);
        assert_eq!(six, island::CAL.1);
        assert!(six <= CARD_MOST);
    }

    /// Only what a click does something on lights up.
    #[test]
    fn nothing_dead_lights_up_under_the_pointer() {
        let today = d(2026, 12, 14);
        let cal = Calendar::today(today);
        let over = |cal: Calendar, hit| cal.over(Some(hit), today).hover;
        assert_eq!(over(cal, CalHit::Next), None);
        assert_eq!(over(cal, CalHit::Today), None);
        assert_eq!(over(cal, CalHit::Settings), Some(CalHit::Settings));
        assert_eq!(cal.click(CalHit::Settings, today), cal);
        assert_eq!(over(cal, CalHit::Previous), Some(CalHit::Previous));
        assert_eq!(over(cal, CalHit::Day(d(2026, 12, 15))), None);
        let day = CalHit::Day(d(2026, 12, 11));
        assert_eq!(over(cal, day), Some(day));
        let back = cal.turn(-1, today);
        assert_eq!(over(back, CalHit::Next), Some(CalHit::Next));
        assert_eq!(over(back, CalHit::Today), Some(CalHit::Today));
    }

    /// Attendo connected, on the 14th: the 9th to the 12th counted, the
    /// 11th not but it still can be, the 10th not at all.
    fn frame() -> Frame {
        let day = |n, counted, can| Day {
            date: d(2026, 12, n),
            seconds: Some(4 * 3600),
            counted: Some(counted),
            sponsored: None,
            can_count: Some(can),
            meals: None,
        };
        let mut report = crate::app::attendo::sample_report();
        report.history = vec![
            day(9, true, false),
            day(10, false, false),
            day(11, false, true),
            day(12, true, false),
        ];
        let mut frame = Frame::first();
        frame.attendo = View {
            status: Status::Ready,
            report: Some(Arc::new(report)),
            linked: true,
            detail: None,
        };
        frame
    }

    #[test]
    fn the_tiles_open_attendo_count_a_day_and_sign_in() {
        let today = d(2026, 12, 14);
        let mut frame = frame();
        let at = |cal: Calendar, x: f32, y: f32| {
            let left = cal_left(CAPSULE, false);
            cal_hit(CAPSULE, cal, false, left + x, y)
        };
        let cal = Calendar::today(today);
        let h = cal_height(cal);
        let (foot, count) = (h - 40., h - DAY_TILE.0 + COUNT.0 + 10.);
        // Without Attendo it's this week's, and nothing to press.
        assert_eq!(at(cal, 140., foot), None);
        let cal = cal.learn(&frame);
        assert_eq!(at(cal, 140., foot), Some(CalHit::Period));
        assert_eq!(at(cal, 200., count), None, "today isn't asked about");

        // Only a day that can still be counted has the button.
        for (day, can) in [(9, false), (10, false), (11, true), (12, false)] {
            let cal = cal
                .click(CalHit::Day(d(2026, 12, day)), today)
                .learn(&frame);
            let want = can.then_some(CalHit::Count);
            assert_eq!(at(cal, 200., count), want, "the {day}th");
        }
        let eleventh = cal.click(CalHit::Day(d(2026, 12, 11)), today);
        frame.attendo.status = Status::Refreshing;
        let cal = eleventh.learn(&frame);
        assert_eq!(at(cal, 200., count), None, "not while it's syncing");

        // Its page: only the way back and the gear take clicks.
        let page = cal.click(CalHit::Period, today).learn(&frame);
        assert!(page.page);
        assert_eq!(at(page, BACK.0, TITLE_Y), Some(CalHit::Back));
        assert_eq!(at(page, GEAR.0, TITLE_Y), Some(CalHit::Settings));
        for y in [80., 150., count, foot] {
            assert_eq!(at(page, 140., y), None);
        }
        assert!(!page.click(CalHit::Back, today).page);

        // The session ran out: the tile is the way back in.
        frame.attendo.status = Status::Login;
        let cal = eleventh.learn(&frame);
        assert_eq!(at(cal, 140., foot), Some(CalHit::SignIn));
        assert_eq!(at(cal, 200., count), None);
        // Disconnected: the page closes.
        frame.attendo.linked = false;
        assert!(!page.learn(&frame).page);
    }

    #[test]
    fn a_day_stands_as_attendo_says() {
        let today = d(2026, 12, 14);
        let mut clock = Clock::new();
        clock.frame = frame();
        let log = |active, uncounted| {
            Some(DayLog {
                active,
                uncounted,
                ..Default::default()
            })
        };
        let of = |m: &Clock, day, log| Standing::of(m, d(2026, 12, day), today, log);
        assert_eq!(of(&clock, 14, None), Standing::Today);
        assert_eq!(of(&clock, 9, log(9, false)), Standing::Counted);
        assert_eq!(of(&clock, 10, log(9, true)), Standing::NotCounted);
        assert_eq!(of(&clock, 11, log(9, true)), Standing::CanCount);
        // No row of its own: what Log time has.
        assert_eq!(of(&clock, 13, log(9, false)), Standing::Logged);
        assert_eq!(of(&clock, 13, log(9, true)), Standing::NotCounted);
        assert_eq!(of(&clock, 13, log(0, false)), Standing::Nothing);
        // Past the report, what was kept of it; nothing said is unknown.
        let old = |counted, seconds| Saved { seconds, counted };
        clock.frame.days = Arc::new(
            [
                (d(2026, 12, 1), old(Some(true), Some(9))),
                (d(2026, 12, 2), old(Some(false), None)),
                (d(2026, 12, 9), old(Some(false), None)),
            ]
            .into(),
        );
        assert_eq!(of(&clock, 1, log(9, false)), Standing::Counted);
        assert_eq!(of(&clock, 2, None), Standing::NotCounted);
        assert_eq!(
            of(&clock, 9, log(9, false)),
            Standing::Counted,
            "its row wins"
        );
        assert_eq!(of(&clock, 3, None), Standing::Unknown);
        // The report's own day, once it's past.
        let row = |counted| TodayRow::Row {
            seconds: None,
            counted: Some(counted),
        };
        for (said, how) in [(true, Standing::Counted), (false, Standing::NotCounted)] {
            let r = Arc::make_mut(clock.frame.attendo.report.as_mut().unwrap());
            assert_eq!(r.as_of, d(2026, 12, 13));
            r.today_row = row(said);
            assert_eq!(of(&clock, 13, log(9, false)), how);
        }
        // Without Attendo, only that time was logged.
        clock.frame.attendo.linked = false;
        assert_eq!(of(&clock, 9, log(9, false)), Standing::Logged);
    }
}
