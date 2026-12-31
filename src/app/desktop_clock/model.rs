//! What the app tells the island, and the worker's own state.
//! - Settings edits sent back from the island: `Change`, `Tool`.
//! - Log time, as a display-only projection: `Sample`, `DayLog`, `Totals`.
//!   The session watcher is the sole owner of recorded time.
//! - Sauron's tools as the island shows them: `FocusNow`, `Ask`, `Live`,
//!   `Privacy`, `Eyes`.
//! - `Frame`: all of it, the latest sent; `Clock`: the worker's view of it,
//!   with the idle warning's state.
use super::{
    bloom::Colour,
    moment::{way_tones, COOL},
};
use chrono::{DateTime, Local, NaiveDate, TimeZone};
use sauron::{
    config::{Accent, ClockPrefs, TimerShows},
    logtime::{DayStatus, Snapshot, WeekView},
};
use std::time::{Duration, Instant};

/// The timer's window: wide enough for the island's alerts. The island
/// itself is narrower and sits in its middle; the rest is see-through and
/// takes no clicks.
pub const PILL_W: i32 = 460;
/// The pill's height when it floats (not docked on the top bar).
pub const FLOAT_H: i32 = 38;
/// The island's least width when docked: enough to cover the desktop's own
/// date and time under it.
pub const ISLAND_ROOM: i32 = 184;
/// How long Settings' test of the idle reminder shows it.
pub const TEST_ALERT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Enable(bool),
    Reset,
    Position(u16, u16),
    Reminder(bool),
    Idle(u16),
    Dock,
    Seconds,
    Goal(i16),
    Warn(u16),
    FollowAttendo(bool),
    ShowNeed(bool),
    NeedWeekdays(bool),
    Shows(TimerShows),
    /// The timer's hours and the week's total trade places.
    TotalFirst(bool),
    Notifications(bool),
    Dnd(bool),
    /// One of Sauron's tools in the island, on or off.
    Tool(Tool, bool),
    /// Music pauses during calls.
    PauseInCalls(bool),
    /// Starting something pauses what was playing.
    OneAtATime(bool),
}

/// Sauron's tools that can show in the island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Focus,
    Breaks,
    Privacy,
    Alerts,
    Share,
}

impl Change {
    /// The switch it flips, as `App::flip` knows it.
    pub fn switch(self) -> Option<&'static str> {
        Some(match self {
            Self::Enable(_) => "clock.enable",
            Self::Reminder(_) => "clock.reminder",
            Self::Dock => "clock.dock",
            Self::Seconds => "clock.seconds",
            Self::FollowAttendo(_) => "clock.attendo",
            Self::ShowNeed(_) => "clock.need",
            Self::TotalFirst(_) => "clock.first",
            Self::Notifications(_) => "clock.notes",
            Self::Dnd(_) => "clock.dnd",
            Self::PauseInCalls(_) => "clock.calls",
            Self::OneAtATime(_) => "clock.one",
            Self::Tool(Tool::Focus, _) => "clock.focus",
            Self::Tool(Tool::Breaks, _) => "clock.breaks",
            Self::Tool(Tool::Privacy, _) => "clock.privacy",
            Self::Tool(Tool::Alerts, _) => "clock.alerts",
            Self::Tool(Tool::Share, _) => "clock.share",
            Self::Reset
            | Self::Position(..)
            | Self::Idle(_)
            | Self::Goal(_)
            | Self::Warn(_)
            | Self::NeedWeekdays(_)
            | Self::Shows(_) => return None,
        })
    }

    pub fn apply(self, p: &mut ClockPrefs) {
        match self {
            Self::Enable(v) => p.enabled = v,
            Self::Reset => {
                let default = ClockPrefs::default();
                p.position = default.position;
                p.docked = default.docked;
            }
            Self::Position(x, y) => p.position = (x.min(1000), y.min(1000)),
            Self::Reminder(v) => p.reminder = v,
            Self::Idle(v) => p.idle_mins = v.clamp(1, 60),
            Self::Dock => p.docked = !p.docked,
            Self::Seconds => p.seconds = !p.seconds,
            Self::Warn(v) if ClockPrefs::WARN_CHOICES.contains(&v) => p.warn_secs = v,
            Self::Warn(_) => {}
            Self::FollowAttendo(v) => p.follow_attendo = v,
            Self::ShowNeed(v) => p.show_need = v,
            Self::NeedWeekdays(v) => p.need_weekdays = v,
            Self::Shows(v) => p.shows = v,
            Self::TotalFirst(v) => p.total_first = v,
            Self::Notifications(v) => p.notifications = v,
            Self::Dnd(v) => p.dnd = v,
            Self::PauseInCalls(v) => p.pause_in_calls = v,
            Self::OneAtATime(v) => p.one_at_a_time = v,
            Self::Tool(tool, v) => {
                let t = &mut p.tools;
                *match tool {
                    Tool::Focus => &mut t.focus,
                    Tool::Breaks => &mut t.breaks,
                    Tool::Privacy => &mut t.privacy,
                    Tool::Alerts => &mut t.alerts,
                    Tool::Share => &mut t.share,
                } = v;
            }
            Self::Goal(step) => {
                p.weekly_goal_mins = p
                    .weekly_goal_mins
                    .saturating_add_signed(step)
                    .clamp(60, ClockPrefs::MAX_WEEKLY_GOAL_MINS)
            }
        }
    }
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
    /// The day that period began, and its days Attendo counted.
    pub so_far: Option<(NaiveDate, usize)>,
    /// The last 31 days, by days ago (`0` is today), for the calendar.
    pub days: [DayLog; 31],
}

impl Sample {
    /// No hours at all, for an island that only covers the desktop's clock.
    pub fn blank(date: NaiveDate) -> Self {
        Self {
            as_of: 0,
            received: Instant::now(),
            received_wall: 0,
            date,
            locked: 0,
            week: WeekView::default(),
            today: 0,
            slot_dates: [date; 7],
            slot_ago: [None; 7],
            uncounted: [false; 7],
            period_range: None,
            so_far: None,
            days: [DayLog::default(); 31],
        }
    }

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
            so_far: None,
            days: std::array::from_fn(|ago| {
                let day = &snap.timelines[ago];
                if ago == 0 {
                    DayLog {
                        active: day.active_secs.max(snap.today_secs),
                        locked: snap.today_locked_secs,
                        first: snap.today_first_start.or(day.first_start),
                        uncounted: false,
                    }
                } else {
                    DayLog {
                        active: day.active_secs,
                        locked: day.locked_secs,
                        first: day.first_start,
                        uncounted: false,
                    }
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
        so_far: Option<(NaiveDate, usize)>,
    ) -> Self {
        self.slot_dates = slot_dates;
        self.slot_ago = slot_ago;
        self.uncounted = uncounted;
        self.period_range = period_range;
        self.so_far = so_far;
        self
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
    #[cfg(test)]
    pub fn days_ago(&self, index: usize) -> Option<u8> {
        *self.slot_ago.get(index)?
    }
}

/// The Focus timer, for the island: where it was at its last tick. The
/// island counts on from there between ticks.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FocusNow {
    /// Milliseconds into the countdown (counted up, in Flow) at `at`. Below
    /// zero once more time was added than the countdown had used.
    pub elapsed_ms: i64,
    /// The countdown's length; none in Flow, which counts up.
    pub length_secs: Option<u64>,
    pub running: bool,
    /// The tick `elapsed_ms` is from, while running.
    pub at: Option<Instant>,
    /// "Sprint", "Pomodoro · round 2 of 4", "Pomodoro · break", "Flow".
    pub label: String,
    /// It's a Pomodoro's break.
    pub rest: bool,
    /// The task it's attached to.
    pub task: Option<String>,
}

impl FocusNow {
    /// Seconds into it now: it moves on while running.
    fn elapsed(&self, now: Instant) -> f64 {
        let mut e = self.elapsed_ms as f64 / 1000.;
        if let Some(at) = self.at.filter(|_| self.running) {
            e += now.saturating_duration_since(at).as_secs_f64().min(5.);
        }
        e
    }

    /// What its clock shows: seconds left, or counted up in Flow.
    pub fn shown(&self, now: Instant) -> u64 {
        let e = self.elapsed(now);
        match self.length_secs {
            Some(l) => (l as f64 - e).max(0.).ceil() as u64,
            None => e.max(0.) as u64,
        }
    }

    /// How far round its ring is (Flow: through the hour).
    pub fn progress(&self, now: Instant) -> f32 {
        let e = self.elapsed(now);
        match self.length_secs {
            Some(l) if l > 0 => (e / l as f64).clamp(0., 1.) as f32,
            Some(_) => 1.,
            None => ((e.max(0.) % 3600.) / 3600.) as f32,
        }
    }

    /// Its clock as text: "18:42", or "1:05:09" past an hour.
    pub fn clock(&self, now: Instant) -> String {
        let s = self.shown(now);
        if s >= 3600 {
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        } else {
            format!("{}:{:02}", s / 60, s % 60)
        }
    }
}

/// What the island asks of the Focus timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusCmd {
    /// Pause, or carry on.
    Toggle,
    /// Five more minutes on the countdown.
    More,
    Stop,
}

/// Something the island asks, with its buttons (the main one first): the
/// note before an eye break, a Monitor alert, a Share offer, Attendo's
/// sign-in, no room to save the hours. It stays until it's answered, or
/// its countdown ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// Which one; a new one comes in afresh.
    pub id: u64,
    pub kind: AskKind,
    pub title: String,
    pub body: String,
    pub buttons: Vec<String>,
    /// What's said on the right: "1 of 3" alerts.
    pub meta: String,
    /// When its countdown ends (the eye break's 30 seconds, a screenshot
    /// alert hiding by itself), and how long it is.
    pub until: Option<(Instant, Duration)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskKind {
    Alert,
    Break,
    Share,
    /// Attendo's session ran out.
    Attendo,
    /// The hours can't be saved, or soon won't be.
    Space,
}

impl AskKind {
    /// The light it comes in with, from its icon. What warns of something
    /// has none: it mustn't look like good news.
    pub fn light(self) -> Option<[Colour; 3]> {
        match self {
            Self::Break => Some(COOL),
            Self::Share => Some(way_tones(true)),
            Self::Attendo => Some([[196., 132., 44.], [190., 92., 48.], [150., 120., 50.]]),
            Self::Alert | Self::Space => None,
        }
    }
}

/// The timed thing the Now zone shows over the Focus timer, the most
/// important first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Live {
    /// A Monitor alert waits for an answer ("Remote login"): the pill turns
    /// red.
    Alert(String),
    /// An eye break is about to start, then.
    Break(Instant),
    /// A file on its way: which, whether it's being sent, and how far
    /// (percent).
    Transfer { id: u64, sent: bool, percent: u8 },
}

impl Live {
    /// "0:24" until the break.
    pub fn break_clock(until: Instant, now: Instant) -> String {
        let s = until.saturating_duration_since(now).as_secs_f32().ceil() as u64;
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Eyes, as the pill shows it: the screen's dimming and the breaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Eyes {
    /// Whether the screen is dimmed, and how much (percent; kept while it's
    /// off).
    pub dim: bool,
    pub level: u8,
    /// The dimming's colour, as light; none without a tint.
    pub tint: Option<(u8, u8, u8)>,
    /// The next break, while breaks are on.
    pub next: Option<NextBreak>,
}

/// How far the next eye break is: whole minutes left, and how much of the
/// wait is over (percent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NextBreak {
    pub mins: u8,
    pub done: u8,
}

impl Eyes {
    /// The light in its glass. Without a tint it's a cool white.
    pub fn colour(&self) -> Colour {
        let (r, g, b) = self.tint.unwrap_or((214, 226, 255));
        [r, g, b].map(f32::from)
    }
}

/// What the pill asks of Eyes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EyesCmd {
    /// Dim the screen this much, or stop, with the level for next time.
    Dim { on: bool, level: u8 },
    /// Breaks on or off.
    Breaks(bool),
    /// Nothing: the pill said that it can be slid, whole.
    Known,
}

/// The camera or the screen in use: by whom, and since when ("18:41").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Privacy {
    pub camera: Option<(String, String)>,
    pub screen: Option<(String, String)>,
}

impl Privacy {
    pub fn any(&self) -> bool {
        self.camera.is_some() || self.screen.is_some()
    }
}

/// How much of the island the app lets show. On the top bar it covers the
/// desktop's clock, so it stays there whenever it can.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stay {
    /// All of it.
    #[default]
    Whole,
    /// The hours and the time, and nothing that asks or opens: during an
    /// eye break or a tour.
    Quiet,
    /// Nothing: the session is locked.
    Locked,
    /// The app hasn't said yet.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Frame {
    pub sample: Option<Sample>,
    /// What of the island may show while the app keeps something back.
    pub stay: Stay,
    /// The Focus timer while one is on (running or paused part way).
    pub focus: Option<FocusNow>,
    /// What the island asks, if anything.
    pub ask: Option<Ask>,
    /// The timed thing above the Focus timer, if any.
    pub live: Option<Live>,
    /// What just happened, for the pill to say a moment.
    pub moments: Vec<super::moment::Moment>,
    pub privacy: Privacy,
    pub eyes: Eyes,
    pub attendo: crate::app::attendo::View,
    /// Every completed day Attendo reported, further back than its report.
    pub days: std::sync::Arc<crate::app::attendo::SavedDays>,
    pub prefs: ClockPrefs,
    /// Sauron's theme is light.
    pub light: bool,
    pub accent: Accent,
    /// When Settings' test of the idle reminder was asked for.
    pub test: Option<Instant>,
}
impl Frame {
    /// What the island has before the app's first frame: notifications
    /// off, so the bus isn't listened to until the app says they show.
    pub fn first() -> Self {
        let mut frame = Self::default();
        frame.prefs.notifications = false;
        frame.stay = Stay::Unknown;
        frame
    }

    pub fn attendo_goal_secs(&self) -> Option<u64> {
        self.attendo
            .report
            .as_deref()
            .filter(|_| self.attendo.linked)
            .and_then(|r| r.target)
    }

    pub fn weekly_goal_secs(&self) -> u64 {
        self.attendo_goal_secs()
            .unwrap_or_else(|| self.prefs.weekly_goal_secs())
    }

    /// Today's target is worked out from an old Attendo report, so it may
    /// be off.
    pub fn target_guessed(&self, today: NaiveDate) -> bool {
        self.prefs.follow_attendo && self.attendo.outdated(today)
    }
}
/// A `Sample` counted on to now: today's and the week's time, what's left
/// of the goal and how much of it is done.
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub active: u64,
    pub left: u64,
    pub week: WeekView,
    pub percent: u64,
}
/// How tall the docked pill is on a bar `top` tall, on a display whose text
/// is `scale` times the usual size: 30 at most, or what hides the desktop's
/// clock under it when its text is larger.
pub fn docked_height(top: i32, scale: f32) -> i32 {
    let hides = (16. * scale).ceil() as i32 + 2;
    (top - 4).min(hides.max(30))
}

/// The worker's view: the latest `Frame`, and the idle warning's state.
pub struct Clock {
    pub frame: Frame,
    pub warning: Option<Instant>,
    pub remaining: u64,
    pub testing: bool,
    pub can_dock: bool,
    /// How much larger than usual the desktop's text is, its clock's under
    /// the docked island included.
    pub bar_scale: f32,
    /// GNOME's overview is open, where nothing blends with what's behind.
    pub in_overview: bool,
    /// There are no hours to show yet: only the date and the time.
    pub bare: bool,
    /// Eyes on the pill, as it looks now.
    pub eyes: super::eyes::Lit,
}
impl Clock {
    pub fn new() -> Self {
        Self {
            frame: Frame::default(),
            warning: None,
            remaining: 0,
            testing: false,
            can_dock: true,
            bar_scale: 1.,
            in_overview: false,
            bare: false,
            eyes: super::eyes::Lit::default(),
        }
    }
    /// The island sits on the top bar: it's set to, and there is one.
    pub fn docked(&self) -> bool {
        self.frame.prefs.docked && self.can_dock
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
    /// The idle warning's pulse runs.
    pub fn animate(&self) -> bool {
        self.frame.prefs.motion && self.warning.is_some()
    }
}

/// The seconds left in the last `warn_secs` before a user-chosen idle
/// reminder ([`ClockPrefs::warns_for`]), independent of lock policy.
pub fn reminder(idle: Option<u32>, minutes: u16, warn_secs: u16) -> Option<u64> {
    let left = (u32::from(minutes) * 60_000).checked_sub(idle?)?;
    let warn_secs = ClockPrefs::warns_for(minutes, warn_secs);
    (1..=u32::from(warn_secs) * 1000)
        .contains(&left)
        .then(|| u64::from(left.div_ceil(1000)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    fn sample_for(snap: &Snapshot, start: u8, received: Instant, wall: i64) -> Option<Sample> {
        Sample::new(snap, snap.week_for(start), received, wall)
    }

    fn snapshot_at(wall: DateTime<Local>) -> Snapshot {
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
    fn projects_once_and_replaces_the_sample() {
        let start = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 17, 24, 18).unwrap();
        let mut snap = snapshot_at(wall);
        let anchor = sample_for(&snap, 0, start, wall.timestamp()).unwrap();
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
        let fresh = sample_for(&snap, 6, start, later.timestamp()).unwrap();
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
        let mut snap = snapshot_at(wall);
        snap.today_secs = 108000 - 78480 - 1;
        let goal = ClockPrefs::default().weekly_goal_secs();
        let anchor = sample_for(&snap, 0, now, wall.timestamp()).unwrap();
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
        let friday = sample_for(&snap, 4, now, wall.timestamp()).unwrap();
        let t = friday.project(now, wall, goal).unwrap();
        assert_eq!(t.week.total_secs, snap.today_secs);
        assert_eq!(t.left, goal - snap.today_secs);
    }

    #[test]
    fn waits_for_fresh_data_after_lock_sleep_clock_jump_or_midnight() {
        let now = Instant::now();
        let wall = Local.with_ymd_and_hms(2026, 12, 11, 23, 59, 50).unwrap();
        let mut snap = snapshot_at(wall);
        let anchor = sample_for(&snap, 0, now, wall.timestamp()).unwrap();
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
        let stale = sample_for(&snapshot_at(earlier), 0, now, earlier.timestamp()).unwrap();
        assert!(stale
            .project(
                now + Duration::from_secs(76),
                earlier + chrono::Duration::seconds(76),
                108000
            )
            .is_none());
        snap.currently_locked = true;
        assert!(sample_for(&snap, 0, now, wall.timestamp()).is_none());
        assert!(sample_for(&Snapshot::default(), 0, now, wall.timestamp()).is_none());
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
        let mut clock = Clock::new();
        clock.frame.prefs.motion = false;
        clock.set_warning(now, Some(15));
        assert!(!clock.animate());
        assert!(clock.set_warning(now, None));
        assert_eq!(clock.warning, None);
    }

    #[test]
    fn the_island_counts_the_focus_timer_on_between_ticks() {
        let at = Instant::now();
        let sprint = FocusNow {
            elapsed_ms: 60_000,
            length_secs: Some(25 * 60),
            running: true,
            rest: false,
            at: Some(at),
            label: "Sprint".into(),
            task: None,
        };
        assert_eq!(sprint.clock(at), "24:00");
        assert_eq!(sprint.clock(at + Duration::from_millis(1500)), "23:59");
        assert_eq!(
            sprint.clock(at + Duration::from_secs(60)),
            "23:55",
            "no tick for a while: it stops 5s on"
        );
        let paused = FocusNow {
            running: false,
            ..sprint.clone()
        };
        assert_eq!(paused.clock(at + Duration::from_secs(30)), "24:00");
        let more = FocusNow {
            elapsed_ms: -240_000,
            ..sprint.clone()
        };
        assert_eq!(more.clock(at), "29:00");
        assert_eq!(more.progress(at), 0.);
        let flow = FocusNow {
            elapsed_ms: 3_909_000,
            length_secs: None,
            ..sprint
        };
        assert_eq!(flow.clock(at), "1:05:09");
    }

    #[test]
    fn the_idle_warning_never_shows_while_someone_types() {
        for mins in 1..=60 {
            for warn in ClockPrefs::WARN_CHOICES {
                for idle in (0..=2_000).step_by(100) {
                    assert_eq!(
                        reminder(Some(idle), mins, warn),
                        None,
                        "{mins} min, {warn} s"
                    );
                }
            }
        }
        // One minute with 60 s: the last half of it.
        assert_eq!(reminder(Some(29_999), 1, 60), None);
        assert_eq!(reminder(Some(30_000), 1, 60), Some(30));
        // Any longer has its 60 s.
        assert_eq!(reminder(Some(60_000), 2, 60), Some(60));
        assert_eq!(ClockPrefs::warns_for(5, 15), 15);
    }
}
