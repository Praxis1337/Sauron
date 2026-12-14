//! Display-only projection. The session watcher is the sole owner of recorded time.
use chrono::{DateTime, Local, NaiveDate, TimeZone};
use sauron::{
    config::{Accent, ClockPrefs, TimerShows},
    logtime::{DayStatus, Snapshot, WeekView},
};
use std::time::{Duration, Instant};

pub const PANEL: (i32, i32) = (390, 476);
/// The timer's window: wide enough for the island's alerts. The island
/// itself is narrower and sits in its middle; the rest is see-through and
/// takes no clicks.
pub const PILL_W: i32 = 460;
/// The island's least width when docked: enough to cover the desktop's own
/// date and time under it.
pub const ISLAND_ROOM: i32 = 184;
pub const TEST_ALERT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Attendo,
    Settings,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pin,
    Tab(Page),
    Sync,
    Disconnect,
    Profile,
    History,
    Recent,
    Previous,
    Record(usize),
    Close,
    Day(usize),
    Alert,
    Disable,
    Dock,
    Seconds,
    Reminder,
    Motion,
    More,
    Less,
    Open,
    Shows(TimerShows),
    ClickAway,
}

/// The Settings page's rows: where the first starts, and each one's height.
pub const SETTINGS_TOP: i32 = 110;
pub const SETTINGS_ROW: i32 = 41;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Enable(bool),
    Reset,
    Position(u16, u16),
    Reminder(bool),
    Idle(u16),
    Motion(bool),
    Pin,
    Dock,
    Seconds,
    Goal(i16),
    Warn(u16),
    FollowAttendo(bool),
    ShowNeed(bool),
    NeedWeekdays(bool),
    Shows(TimerShows),
    ClickAway(bool),
}
impl Change {
    pub fn apply(self, p: &mut ClockPrefs) {
        match self {
            Self::Enable(v) => p.enabled = v,
            Self::Reset => {
                p.position = ClockPrefs::default().position;
                p.pinned = false;
                p.docked = ClockPrefs::default().docked;
            }
            Self::Position(x, y) if !p.pinned => p.position = (x.min(1000), y.min(1000)),
            Self::Position(..) => {}
            Self::Reminder(v) => p.reminder = v,
            Self::Idle(v) => p.idle_mins = v.clamp(1, 60),
            Self::Motion(v) => p.motion = v,
            Self::Pin => p.pinned = !p.pinned,
            Self::Dock => p.docked = !p.docked,
            Self::Seconds => p.seconds = !p.seconds,
            Self::Warn(v) if ClockPrefs::WARN_CHOICES.contains(&v) => p.warn_secs = v,
            Self::Warn(_) => {}
            Self::FollowAttendo(v) => p.follow_attendo = v,
            Self::ShowNeed(v) => p.show_need = v,
            Self::NeedWeekdays(v) => p.need_weekdays = v,
            Self::Shows(v) => p.shows = v,
            Self::ClickAway(v) => p.click_away = v,
            Self::Goal(step) => {
                p.weekly_goal_mins = p
                    .weekly_goal_mins
                    .saturating_add_signed(step)
                    .clamp(60, ClockPrefs::MAX_WEEKLY_GOAL_MINS)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    as_of: i64,
    received: Instant,
    received_wall: i64,
    pub date: NaiveDate,
    pub locked: u64,
    pub week: WeekView,
    pub today: usize,
    /// Calendar date represented by each slot in `week.slots`.
    pub slot_dates: [NaiveDate; 7],
    /// Days-ago (`0..=30`) for each clickable slot in `week.slots`.
    pub slot_ago: [Option<u8>; 7],
    /// Slots Attendo explicitly marked `counted == Some(false)`.
    pub uncounted: [bool; 7],
    /// Active Attendo period bounds when following Attendo's period.
    pub period_range: Option<(NaiveDate, NaiveDate)>,
    /// The last 31 days, by days ago (`0` is today), for the calendar.
    pub days: [DayLog; 31],
}

/// One day of the calendar: time logged (Attendo's, when it has the day),
/// time locked, when the first session began, and whether Attendo left the
/// day uncounted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayLog {
    pub active: u64,
    pub locked: u64,
    pub first: Option<i64>,
    pub uncounted: bool,
}
impl Sample {
    pub fn new(snap: &Snapshot, week: WeekView, received: Instant, wall: i64) -> Option<Self> {
        if snap.currently_locked || snap.current_session.is_empty() || snap.as_of <= 0 {
            return None;
        }
        let date = Local.timestamp_opt(snap.as_of, 0).single()?.date_naive();
        let today = week
            .slots
            .iter()
            .position(|s| s.status == DayStatus::Today)?;
        let slot_dates =
            std::array::from_fn(|i| date + chrono::Duration::days(i as i64 - today as i64));
        let slot_ago = std::array::from_fn(|i| {
            let slot = week.slots[i];
            (i <= today && matches!(slot.status, DayStatus::Today | DayStatus::Counted))
                .then(|| (today - i) as u8)
        });
        Some(Self {
            as_of: snap.as_of,
            received,
            received_wall: wall,
            date,
            locked: snap.today_locked_secs,
            today,
            week,
            slot_dates,
            slot_ago,
            uncounted: [false; 7],
            period_range: None,
            days: std::array::from_fn(|ago| {
                let day = &snap.timelines[ago];
                DayLog {
                    active: if ago == 0 {
                        day.active_secs.max(snap.today_secs)
                    } else {
                        day.active_secs
                    },
                    locked: if ago == 0 {
                        snap.today_locked_secs
                    } else {
                        day.locked_secs
                    },
                    first: if ago == 0 {
                        snap.today_first_start.or(day.first_start)
                    } else {
                        day.first_start
                    },
                    uncounted: false,
                }
            }),
        })
    }
    /// Each day's time as the Log time page counts it (Attendo's, for the
    /// days it has), and the days Attendo left uncounted.
    pub fn with_days(mut self, active: [u64; 31], uncounted: [bool; 31]) -> Self {
        for (ago, day) in self.days.iter_mut().enumerate().skip(1) {
            day.active = active[ago];
            day.uncounted = uncounted[ago];
        }
        self
    }
    pub fn with_attendo(
        mut self,
        slot_dates: [NaiveDate; 7],
        slot_ago: [Option<u8>; 7],
        uncounted: [bool; 7],
        period_range: Option<(NaiveDate, NaiveDate)>,
    ) -> Self {
        self.slot_dates = slot_dates;
        self.slot_ago = slot_ago;
        self.uncounted = uncounted;
        self.period_range = period_range;
        self
    }
    pub fn has_skipped_days(&self) -> bool {
        (self.slot_dates[6] - self.slot_dates[0]).num_days() != 6
    }
    pub fn project(
        &self,
        now: Instant,
        wall: DateTime<Local>,
        weekly_goal_secs: u64,
    ) -> Option<Totals> {
        let elapsed = now.saturating_duration_since(self.received).as_secs() as i64;
        let delta = wall.timestamp() - self.as_of;
        if !(0..=75).contains(&delta)
            || wall.date_naive() != self.date
            || (self.received_wall + elapsed).abs_diff(wall.timestamp()) > 2
        {
            return None;
        }
        let mut week = self.week;
        let slot = &mut week.slots[self.today];
        slot.active_secs += delta as u64;
        week.total_secs += delta as u64;
        let active = slot.active_secs;
        let left = weekly_goal_secs.saturating_sub(week.total_secs);
        Some(Totals {
            active,
            left,
            week,
            percent: if left == 0 {
                100
            } else {
                week.total_secs * 100 / weekly_goal_secs
            },
        })
    }
    pub fn days_ago(&self, index: usize) -> Option<u8> {
        *self.slot_ago.get(index)?
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Frame {
    pub sample: Option<Sample>,
    pub attendo: crate::app::attendo::View,
    pub prefs: ClockPrefs,
    pub light: bool,
    pub accent: Accent,
    pub test: Option<Instant>,
}
impl Frame {
    pub fn attendo_goal_secs(&self) -> Option<u64> {
        self.attendo
            .report
            .as_deref()
            .filter(|_| self.attendo.linked)
            .map(|r| r.target)
            .filter(|&t| t > 0)
    }

    pub fn weekly_goal_secs(&self) -> u64 {
        self.attendo_goal_secs()
            .unwrap_or_else(|| self.prefs.weekly_goal_secs())
    }
}
pub struct Totals {
    pub active: u64,
    pub left: u64,
    pub week: WeekView,
    pub percent: u64,
}
pub struct Clock {
    pub frame: Frame,
    pub opened: Instant,
    pub show: bool,
    pub page: Page,
    pub from: Page,
    pub hover: Option<Action>,
    pub warning: Option<Instant>,
    pub remaining: u64,
    pub testing: bool,
    pub can_dock: bool,
    pub history: bool,
    pub previous_week: bool,
    pub selected: usize,
}
impl Clock {
    pub fn new(now: Instant) -> Self {
        Self {
            frame: Frame::default(),
            opened: now,
            show: false,
            page: Page::Overview,
            from: Page::Overview,
            hover: None,
            warning: None,
            remaining: 0,
            testing: false,
            can_dock: true,
            history: false,
            previous_week: false,
            selected: 0,
        }
    }
    pub fn switch(&mut self, show: bool, page: Page, now: Instant) {
        self.from = if self.show { self.page } else { page };
        self.page = page;
        self.history = false;
        self.show = show;
        self.opened = now;
        self.hover = None;
    }
    pub fn pill_click(&mut self, now: Instant) {
        self.switch(!self.show, Page::Overview, now);
    }
    pub fn set_warning(&mut self, now: Instant, remaining: Option<u64>) -> bool {
        let old = (self.warning, self.remaining);
        self.remaining = remaining.unwrap_or_default();
        if self.remaining == 0 {
            self.warning = None;
        } else if self.warning.is_none() {
            self.warning = Some(now);
        }
        old != (self.warning, self.remaining)
    }
    pub fn animate(&self, now: Instant) -> bool {
        self.frame.prefs.motion
            && (self.warning.is_some()
                || (self.show && now.duration_since(self.opened).as_millis() < 810))
    }
    pub fn progress(&self, now: Instant, delay: f32, duration: f32) -> f32 {
        if !self.frame.prefs.motion {
            return 1.;
        }
        let t = ((now.duration_since(self.opened).as_secs_f32() - delay) / duration).clamp(0., 1.);
        1. - (1. - t).powi(3)
    }
    pub fn showing_history(&self) -> bool {
        self.page == Page::Attendo && self.history && self.frame.attendo.report.is_some()
    }

    // Newest first, never include today. Previous week follows Log time's first day.
    pub fn history_date(&self, as_of: NaiveDate, index: usize) -> NaiveDate {
        use chrono::Datelike;
        let offset = if self.previous_week {
            let first = self.frame.sample.map_or(0, |s| s.week.slots[0].weekday);
            (as_of.weekday().num_days_from_monday() + 7 - u32::from(first)) % 7
        } else {
            0
        };
        as_of - chrono::Duration::days(1 + i64::from(offset) + index as i64)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        use Action::*;
        match (x, y) {
            (16..=215, 12..=49) => Some(Open),
            (269..=301, 12..=49) => Some(Pin),
            (303..=335, 12..=49) => Some(Tab(Page::Settings)),
            (337..=376, 12..=49) => Some(Close),
            (18..=371, 424..=465) => Some(Tab(match x {
                18..=135 => Page::Overview,
                136..=253 => Page::Attendo,
                _ => Page::Settings,
            })),
            (270..=372, 63..=104) if self.page == Page::Settings => Some(Disable),
            _ if self.showing_history() => match (x, y) {
                (18..=102, 62..=101) => Some(History),
                (112..=242, 62..=101) => Some(Recent),
                (243..=372, 62..=101) => Some(Previous),
                (18..=371, 110..=298) => Some(Record(((y - 110) / 27) as usize)),
                (222..=371, 308..=346) if !self.frame.attendo.busy() => Some(Profile),
                _ => None,
            },
            (18..=371, 317..=358)
                if self.page == Page::Attendo && self.frame.attendo.report.is_some() =>
            {
                Some(History)
            }
            (20..=370, 363..=411) if self.page == Page::Attendo && !self.frame.attendo.busy() => {
                if self.frame.attendo.can_disconnect() && x >= 246 {
                    Some(Disconnect)
                } else {
                    Some(Sync)
                }
            }
            (38..=352, 285..=409) if self.page == Page::Overview => {
                Some(Day(((x - 38) / 45) as usize))
            }
            (18..=372, SETTINGS_TOP..=399) if self.page == Page::Settings => {
                match (y - SETTINGS_TOP) / SETTINGS_ROW {
                    0 => Some(Dock),
                    1 if self.frame.attendo_goal_secs().is_none() && (205..=250).contains(&x) => {
                        Some(Less)
                    }
                    1 if self.frame.attendo_goal_secs().is_none() && (310..=358).contains(&x) => {
                        Some(More)
                    }
                    2 if (198..=350).contains(&x) => {
                        Some(Shows(TimerShows::ALL[((x - 198) / 51).min(2) as usize]))
                    }
                    3 => Some(ClickAway),
                    4 => Some(Seconds),
                    5 if (199..=294).contains(&x) => Some(Alert),
                    5 => Some(Reminder),
                    6 => Some(Motion),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The last 15 seconds before a user-chosen idle reminder, independent of lock policy.
pub fn reminder(idle: Option<u32>, minutes: u16, warn_secs: u16) -> Option<u64> {
    let left = (u32::from(minutes) * 60_000).checked_sub(idle?)?;
    (1..=u32::from(warn_secs) * 1000)
        .contains(&left)
        .then(|| u64::from(left.div_ceil(1000)))
}

impl Clock {
    pub fn cycle_focus(&mut self, backwards: bool) {
        use Action::*;
        let mut actions = vec![Open, Pin, Close];
        match self.page {
            Page::Settings => {
                actions.extend([Disable, Dock]);
                if self.frame.attendo_goal_secs().is_none() {
                    actions.extend([Less, More]);
                }
                actions.extend(TimerShows::ALL.map(Shows));
                actions.extend([ClickAway, Seconds, Reminder, Alert, Motion])
            }
            Page::Attendo if self.showing_history() => {
                actions.extend([History, Recent, Previous]);
                actions.extend((0..7).map(Record));
                if !self.frame.attendo.busy() {
                    actions.push(Profile);
                }
            }
            Page::Attendo => {
                let account = &self.frame.attendo;
                if account.report.is_some() {
                    actions.push(History);
                }
                if !account.busy() {
                    actions.push(Sync);
                    if account.can_disconnect() {
                        actions.push(Disconnect);
                    }
                }
            }
            Page::Overview => {
                if let Some(sample) = self.frame.sample {
                    actions.extend((0..7).filter(|&i| sample.days_ago(i).is_some()).map(Day));
                }
            }
        }
        actions.extend([Tab(Page::Overview), Tab(Page::Attendo), Tab(Page::Settings)]);
        let n = actions.len();
        let current = actions.iter().position(|a| Some(*a) == self.hover);
        let index = if backwards {
            (current.unwrap_or(0) + n - 1) % n
        } else {
            (current.map_or(0, |i| i + 1)) % n
        };
        self.hover = Some(actions[index]);
    }

    pub fn activate(&mut self, action: Action, now: Instant) -> Option<super::Event> {
        use super::Event;
        use Action::*;
        let change = match action {
            Pin => Change::Pin,
            Dock if !self.can_dock && !self.frame.prefs.docked => return None,
            Dock => Change::Dock,
            Seconds => Change::Seconds,
            Shows(v) => Change::Shows(v),
            ClickAway => Change::ClickAway(!self.frame.prefs.click_away),
            Reminder => Change::Reminder(!self.frame.prefs.reminder),
            Motion => Change::Motion(!self.frame.prefs.motion),
            More => Change::Goal(30),
            Less => Change::Goal(-30),
            Tab(page) => {
                if self.page != page {
                    self.switch(true, page, now)
                }
                return None;
            }
            Sync => return Some(Event::Attendo(self.frame.attendo.command())),
            Profile => {
                self.switch(false, self.page, now);
                return Some(Event::Attendo(crate::app::attendo::Command::Profile));
            }
            Disconnect => return Some(Event::Attendo(crate::app::attendo::Command::Disconnect)),
            History | Recent | Previous | Record(_) => {
                self.frame.attendo.report.as_ref()?;
                if let Record(i) = action {
                    self.selected = i.min(6);
                } else {
                    if action == History {
                        self.history = !self.history;
                    }
                    self.previous_week = action == Previous;
                    self.selected = 0;
                    self.opened = now;
                    self.from = self.page;
                    self.hover = None;
                }
                return None;
            }
            Close => {
                self.switch(false, self.page, now);
                return None;
            }
            Disable => {
                self.switch(false, self.page, now);
                Change::Enable(false)
            }
            Alert => {
                self.switch(false, self.page, now);
                return Some(Event::Test);
            }
            Open | Day(_) => {
                let days = if let Day(i) = action {
                    self.frame.sample?.days_ago(i)?
                } else {
                    0
                };
                self.switch(false, self.page, now);
                return Some(Event::Open(days));
            }
        };
        Some(Event::Change(change))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    fn anchor_for(snap: &Snapshot, start: u8, received: Instant, wall: i64) -> Option<Sample> {
        Sample::new(snap, snap.week_for(start), received, wall)
    }

    fn sample(wall: DateTime<Local>) -> Snapshot {
        Snapshot {
            as_of: wall.timestamp(),
            current_session: "active".into(),
            today_weekday: wall.weekday().num_days_from_monday() as u8,
            today_secs: 13338,
            today_locked_secs: 1080,
            trailing_7_days: [
                (13338, true),
                (350 * 60, true),
                (276 * 60, true),
                (370 * 60, true),
                (312 * 60, true),
                (0, false),
                (0, false),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn attendo_history_excludes_today_and_uses_the_selected_week() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        let wall = Local.with_ymd_and_hms(2026, 12, 13, 16, 0, 0).unwrap();
        let today = wall.date_naive();
        assert_eq!(clock.history_date(today, 0).day(), 12);
        clock.previous_week = true;
        assert_eq!(clock.history_date(today, 0).day(), 6);
        assert_eq!(clock.history_date(today, 6).day(), 30);
        clock.frame.sample = anchor_for(&sample(wall), 6, start, wall.timestamp());
        assert_eq!(clock.history_date(today, 0).day(), 12);
        assert_eq!(clock.history_date(today, 6).day(), 6);
    }

    #[test]
    fn projects_once_and_replaces_the_sample() {
        let start = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 17, 24, 18).unwrap();
        let mut snap = sample(wall);
        let anchor = anchor_for(&snap, 0, start, wall.timestamp()).unwrap();
        for seconds in [0, 11, 59] {
            let t = anchor
                .project(
                    start + Duration::from_secs(seconds),
                    wall + chrono::Duration::seconds(seconds as i64),
                    108000,
                )
                .unwrap();
            assert_eq!(
                (t.active, t.week.total_secs, t.week.slots[4].active_secs),
                (13338 + seconds, 91818 + seconds, 13338 + seconds)
            );
            assert_eq!(t.left, 16182 - seconds);
            assert_eq!(t.percent, 85);
            assert_eq!(t.week.date_range(anchor.date), "Dec 7 – Dec 13");
        }
        // The next authoritative value can go down after a late lock correction.
        let later = wall + chrono::Duration::seconds(60);
        snap.as_of = later.timestamp();
        snap.today_secs += 20;
        let fresh = anchor_for(&snap, 6, start, later.timestamp()).unwrap();
        assert_eq!(fresh.today, 5);
        assert_eq!(fresh.days_ago(0), None);
        assert_eq!(fresh.days_ago(1), Some(4));
        assert_eq!(fresh.days_ago(6), None);
        let t = fresh.project(start, later, 25 * 3600).unwrap();
        assert_eq!((t.active, t.left, t.percent), (13358, 0, 100));
        assert_eq!(snap.today_secs, 13358);
    }

    #[test]
    fn weekly_goal_counts_prior_days_and_resets_on_the_selected_first_day() {
        let now = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 17, 24, 18).unwrap();
        let mut snap = sample(wall);
        snap.today_secs = 108000 - 78480 - 1;
        let goal = ClockPrefs::default().weekly_goal_secs();
        let anchor = anchor_for(&snap, 0, now, wall.timestamp()).unwrap();
        for (elapsed, left, percent) in [(0, 1, 99), (1, 0, 100), (2, 0, 100)] {
            let t = anchor
                .project(
                    now + Duration::from_secs(elapsed),
                    wall + chrono::Duration::seconds(elapsed as i64),
                    goal,
                )
                .unwrap();
            assert_eq!((t.left, t.percent), (left, percent));
            assert_eq!(t.week.total_secs, 107999 + elapsed);
            assert_eq!(
                t.week.goal_detail(goal),
                if elapsed == 0 {
                    "1m left of 30h"
                } else {
                    "30h goal reached"
                }
            );
        }
        // With Friday as the week start, only today's active seconds count.
        let friday = anchor_for(&snap, 4, now, wall.timestamp()).unwrap();
        let t = friday.project(now, wall, goal).unwrap();
        assert_eq!(t.week.total_secs, snap.today_secs);
        assert_eq!(t.left, goal - snap.today_secs);
    }

    #[test]
    fn waits_for_fresh_data_after_lock_sleep_clock_jump_or_midnight() {
        let now = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 23, 59, 50).unwrap();
        let mut snap = sample(wall);
        let anchor = anchor_for(&snap, 0, now, wall.timestamp()).unwrap();
        assert_eq!(anchor.project(now, wall, 108000).unwrap().left, 16182);
        for (mono, real) in [(0, 6), (0, -1), (10, 10), (1, 3600)] {
            assert!(anchor
                .project(
                    now + Duration::from_secs(mono),
                    wall + chrono::Duration::seconds(real),
                    108000
                )
                .is_none());
        }
        let earlier = wall - chrono::Duration::hours(5);
        let stale = anchor_for(&sample(earlier), 0, now, earlier.timestamp()).unwrap();
        assert!(stale
            .project(
                now + Duration::from_secs(76),
                earlier + chrono::Duration::seconds(76),
                108000
            )
            .is_none());
        snap.currently_locked = true;
        assert!(anchor_for(&snap, 0, now, wall.timestamp()).is_none());
        assert!(anchor_for(&Snapshot::default(), 0, now, wall.timestamp()).is_none());
    }

    #[test]
    fn alert_requires_a_valid_sample_inside_the_lead_window() {
        for (idle, result) in [
            (None, None),
            (Some(0), None),
            (Some(44999), None),
            (Some(45000), Some(15)),
            (Some(59999), Some(1)),
            (Some(60000), None),
            (Some(120000), None),
        ] {
            assert_eq!(reminder(idle, 1, 15), result);
        }
        // A longer warning starts earlier.
        assert_eq!(reminder(Some(30000), 1, 30), Some(30));
        assert_eq!(reminder(Some(29999), 1, 30), None);
        let now = Instant::now();
        let mut clock = Clock::new(now);
        clock.frame.prefs.motion = false;
        clock.set_warning(now, Some(15));
        assert!(!clock.animate(now));
        assert_eq!(clock.progress(now, 0., 0.5), 1.);
        assert!(clock.set_warning(now, None));
        assert_eq!(clock.warning, None);
    }

    #[test]
    fn keyboard_and_pointer_choose_the_same_weekday() {
        let now = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 17, 24, 18).unwrap();
        let mut clock = Clock::new(now);
        clock.frame.sample = anchor_for(&sample(wall), 6, now, wall.timestamp());
        clock.switch(true, Page::Overview, now);
        clock.hover = Some(Action::Close);
        clock.cycle_focus(false);
        assert_eq!(clock.hover, clock.hit(105, 344));
        assert!(matches!(
            clock.activate(clock.hover.unwrap(), now),
            Some(super::super::Event::Open(4))
        ));
        assert!(!clock.show);
        assert!(clock.activate(Action::Day(6), now).is_none());
    }

    #[test]
    fn direct_settings_and_account_navigation() {
        let now = Instant::now();
        let mut m = Clock::new(now);
        assert!(m.frame.prefs.enabled && m.frame.prefs.docked);
        m.pill_click(now);
        assert!(m.show);
        assert_eq!(m.page, Page::Overview);
        let settings = m.hit(319, 32).unwrap();
        m.activate(settings, now);
        assert_eq!(m.page, Page::Settings);
        assert_eq!(m.hit(242, 335), Some(Action::Alert));
        assert_eq!(m.hit(320, 335), Some(Action::Reminder));
        assert_eq!(m.hit(260, 212), Some(Action::Shows(TimerShows::ToGo)));
        assert_eq!(m.hit(340, 212), Some(Action::Shows(TimerShows::Week)));
        assert_eq!(m.hit(100, 253), Some(Action::ClickAway));
        assert_eq!(m.hit(100, 376), Some(Action::Motion));
        let mut p = m.frame.prefs;
        match m.activate(Action::Shows(TimerShows::ToGo), now) {
            Some(super::super::Event::Change(c)) => c.apply(&mut p),
            _ => panic!("expected a change"),
        }
        assert_eq!(p.shows, TimerShows::ToGo);
        let tab = m.hit(180, 440).unwrap();
        m.activate(tab, now);
        assert_eq!(m.page, Page::Attendo);
        assert_eq!(m.hit(100, 390), Some(Action::Sync));
        assert_eq!(m.hit(281, 390), Some(Action::Sync));
        m.frame.attendo.linked = true;
        assert_eq!(m.hit(281, 390), Some(Action::Disconnect));
        m.pill_click(now);
        assert!(!m.show);
        m.pill_click(now);
        assert!(m.show && m.page == Page::Overview);
    }

    #[test]
    fn skipped_attendo_days_keep_exact_click_offsets_and_attendo_goal_locks_stepper() {
        use std::sync::Arc;
        let now = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 17, 24, 18).unwrap();
        let today = wall.date_naive();
        let mut m = Clock::new(now);
        let base = anchor_for(&sample(wall), 0, now, wall.timestamp()).unwrap();
        let dates = [
            today - chrono::Duration::days(8),
            today - chrono::Duration::days(6),
            today - chrono::Duration::days(3),
            today - chrono::Duration::days(1),
            today,
            today + chrono::Duration::days(1),
            today + chrono::Duration::days(2),
        ];
        let agos = [Some(8), Some(6), Some(3), Some(1), Some(0), None, None];
        let s = base.with_attendo(
            dates,
            agos,
            [false; 7],
            Some((
                today - chrono::Duration::days(8),
                today + chrono::Duration::days(2),
            )),
        );
        assert!(s.has_skipped_days());
        assert_eq!(s.days_ago(0), Some(8));
        assert_eq!(s.days_ago(2), Some(3));
        assert_eq!(s.days_ago(5), None);
        m.frame.sample = Some(s);
        m.switch(true, Page::Settings, now);
        // Unlinked: manual goal stepper works.
        assert_eq!(m.frame.weekly_goal_secs(), m.frame.prefs.weekly_goal_secs());
        assert_eq!(
            m.hit(228, SETTINGS_TOP + SETTINGS_ROW + 20),
            Some(Action::Less)
        );
        assert_eq!(
            m.hit(332, SETTINGS_TOP + SETTINGS_ROW + 20),
            Some(Action::More)
        );
        // Linked with Attendo report: report.target overrides manual goal and locks stepper.
        m.frame.attendo.linked = true;
        m.frame.attendo.report = Some(Arc::new(
            crate::app::attendo::Report::parse_for_test(
                "2026-12-03 2026-12-13 36000 72000 -1 -1 0 4 9000 9000 9000 9000 0 0 0\n2026-12-11",
            )
            .unwrap(),
        ));
        assert_eq!(m.frame.weekly_goal_secs(), 72000);
        assert_eq!(m.hit(228, SETTINGS_TOP + SETTINGS_ROW + 20), None);
        assert_eq!(m.hit(332, SETTINGS_TOP + SETTINGS_ROW + 20), None);
    }
}
