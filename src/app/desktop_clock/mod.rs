//! Iced owns preferences and time. The X11 worker receives only the latest small
//! display model. Dropping the link wakes poll and releases its entire connection.
//!
//! Here: the link to the worker thread and the app's side of it. The rest:
//! - `model`: what the app sends the island, and the worker's own state.
//! - `tools`: Sauron's tools in the island (alerts, eye breaks, Share,
//!   Focus, privacy).
//! - `x11`: the worker: the island's windows and their event loop.
//! - `island`: the island's shape and timing; `bloom`: the music's on the
//!   pill, its arrows and a song's change; `paint`: their drawing;
//!   `moment`: what the pill says for a moment (Focus over, a goal, a file)
//!   and a file's light on its way;
//!   `behind`: the frosted glass behind its cards.
//! - `preview`: the island drawn for Settings › Island's preview.
//! - `notify`: notifications; `media`: what's playing (`covers`: its
//!   covers); `picture`: images.
//! - `gsettings`: running `gsettings`, with a time limit; `dconf`: hearing
//!   GNOME's settings change, so they're read again only then.
mod behind;
mod bloom;
mod browser_level;
mod covers;
mod dconf;
mod gsettings;
mod island;
mod media;
mod model;
mod moment;
mod notify;
mod overview;
mod paint;
mod picture;
mod preview;
mod tools;
mod turning;
mod turns;
mod x11;
use super::{App, Msg};
pub(crate) use behind::{reach, Behind, Wallpaper};
pub(super) use behind::{wallpaper_small, Desk, DeskFrom};
pub(super) use gsettings::{gsettings, Ran};
use iced::{futures::channel::mpsc, Subscription, Task};
pub(crate) use island::{ease, spring};
pub(super) use model::AskKind;
pub use model::{Change, Tool};
use model::{Frame, Sample};
pub(super) use notify::{restore_gnome_banners, restore_gnome_banners_before_exit};
pub(crate) use paint::lay_part;
pub(super) use preview::{
    docked_height, needs_warming as preview_needs_warming, picture as island_picture,
    warm_up as warm_preview, Doing, Scene, GROWS_FOR,
};
use sauron::{cli::Tab, config::ThemeMode};
use std::{
    io::Write,
    os::unix::net::UnixStream,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;
pub(super) use x11::on_wayland;
pub(super) use x11::{screens, GnomeClock};

/// The hint on Sauron's own notifications that says which moment the island
/// tells it in.
pub(super) const MOMENT_HINT: &str = "x-sauron-moment";

#[derive(Default)]
pub(super) struct State {
    /// Bumped each time the clock stops, so a stopped worker's late events
    /// are ignored and the next one starts afresh.
    generation: u64,
    /// Sauron is quitting: the clock doesn't start again.
    shutting_down: bool,
    /// The person turned the clock on in this run: if it can't start, a
    /// notice says why. At launch only Settings does.
    turned_on: bool,
    /// The running worker, once it's ready.
    link: Option<Link>,
    /// The week's time as Log time last had it, for the island to count on.
    sample: Option<Sample>,
    /// When Settings' test of the idle reminder was asked for.
    test: Option<Instant>,
    /// Why the clock couldn't start, until it's turned off and on.
    error: Option<String>,
    /// The island is on screen, as it last said.
    shown: bool,
    /// The Monitor alert the island is asking about (others wait in
    /// `pending`), and the note before an eye break with when the break
    /// starts; each with its `Ask::id`.
    pub(in crate::app) alert: Option<(u64, crate::app::Modal)>,
    /// When the alert with this `Ask::id` hides by itself, while its
    /// countdown runs.
    alert_until: Option<(u64, Instant)>,
    pub(in crate::app) note: Option<(u64, Instant)>,
    /// Asking to sign in to Attendo again, with its `Ask::id`.
    pub(in crate::app) sign_in: Option<u64>,
    /// Saying that the hours can't be saved, with its `Ask::id`.
    pub(in crate::app) space: Option<u64>,
    /// Asks so far, for their ids.
    asks: u64,
    /// What just happened, for the pill to say, and what watches for the
    /// day's goal.
    moments: Vec<moment::Moment>,
    goals: moment::GoalWatch,
    /// The transfer the pill follows.
    transfer: Option<u64>,
    /// Who's using the camera and since when; since when the screen is
    /// shared.
    pub(in crate::app) camera: Option<(String, String)>,
    pub(in crate::app) screen_since: Option<String>,
}

#[derive(Clone)]
pub struct Link {
    frames: watch::Sender<Frame>,
    wake: Arc<UnixStream>,
    beat: Beat,
}

/// How long the island's loop may go without a pass before the app stops
/// counting on it. A pass comes at least every second; a slow `gsettings`
/// may hold one up for a few.
const ISLAND_STALL: Duration = Duration::from_secs(6);

/// The island's heartbeat: its loop marks each pass, so the app can tell an
/// island that stopped drawing (stuck, or its thread gone) from one on
/// screen, and send what it would ask to Sauron's own windows instead.
#[derive(Clone)]
pub struct Beat(Arc<(Instant, AtomicU64)>);

impl Beat {
    fn new() -> Self {
        Self(Arc::new((Instant::now(), AtomicU64::new(0))))
    }

    /// A beat that stays fresh for an hour, for tests with no island
    /// thread.
    #[cfg(test)]
    fn steady() -> Self {
        let later = Instant::now() + Duration::from_secs(3600);
        Self(Arc::new((later, AtomicU64::new(0))))
    }

    /// A pass of the island's loop.
    pub(super) fn now(&self) {
        let (start, last) = &*self.0;
        last.store(start.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    /// Whether the island's loop made a pass lately, as of `now`.
    fn fresh(&self, now: Instant) -> bool {
        let (start, last) = &*self.0;
        let at = *start + Duration::from_millis(last.load(Ordering::Relaxed));
        now.saturating_duration_since(at) < ISLAND_STALL
    }
}

#[derive(Clone)]
pub enum Event {
    Ready(Link),
    Change(Change),
    /// A button on the island's Focus card.
    Focus(model::FocusCmd),
    /// A button on what the island asked (`Ask::id`), by its place.
    Answer(u64, usize),
    /// What the island asks (`Ask::id`) is on show with the pointer off it,
    /// so its countdown may run; None once it's covered, gone or pointed at.
    Unheld(Option<u64>),
    /// Review on the list's camera or screen line: Monitor, in Sauron's
    /// window.
    Review,
    /// The island came on screen, or went (a full-screen app, the screen
    /// locked): while it's away Sauron's own windows stand in for it.
    Shown(bool),
    /// The Today card opened: Attendo's hours, if old, are brought up to
    /// date.
    TodayOpened,
    /// "Sign in to Attendo" on the Today card: its window.
    SignIn,
    /// "Count in Attendo" on the Today card: a day left out can still be
    /// counted, in Attendo's own window.
    CountDay,
    /// The gear on the Today card, or a right-click on the pill: Settings ›
    /// Island, in Sauron's window.
    Settings,
    Test,
    Failed(String),
}

/// Why the island's thread ended, if not because the app stopped it. A
/// crash on it counts as a failure too: the app hears, and its own windows
/// stand in, rather than counting on an island that's gone. (The crash is
/// written to the crash log.)
fn failure(run: impl FnOnce() -> Result<(), Box<dyn std::error::Error>>) -> Option<String> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => None,
        Ok(Err(err)) => Some(err.to_string()),
        Err(_) => Some("The island stopped on an internal error".to_owned()),
    }
}

fn spawn(generation: &u64) -> mpsc::Receiver<Msg> {
    let generation = *generation;
    let (mut tx, rx) = mpsc::channel(32);
    let mut errors = tx.clone();
    let result = std::thread::Builder::new()
        .name("desktop-clock".into())
        .spawn(move || {
            // Whether the app is still there. A full queue (the app busy for a
            // moment) only drops this event; a closed one ends the clock.
            let mut send = |event| match tx.try_send(Msg::ClockEvent(generation, event)) {
                Ok(()) => true,
                Err(e) => !e.is_disconnected(),
            };
            let mut run = || -> Result<(), Box<dyn std::error::Error>> {
                let (mut reader, writer) = UnixStream::pair()?;
                reader.set_nonblocking(true)?;
                writer.set_nonblocking(true)?;
                let (frames, mut updates) = watch::channel(Frame::first());
                let beat = Beat::new();
                if !send(Event::Ready(Link {
                    frames,
                    wake: Arc::new(writer),
                    beat: beat.clone(),
                })) {
                    return Err("the app stopped listening to the clock".into());
                }
                x11::run(&mut reader, &mut updates, &beat, &mut send)
            };
            let failed = failure(&mut run);
            drop(run);
            if let Some(why) = failed {
                let _ = send(Event::Failed(why));
            }
        });
    if let Err(e) = result {
        let _ = errors.try_send(Msg::ClockEvent(generation, Event::Failed(e.to_string())));
    }
    rx
}

/// Where the island sits, against where Settings wants it (`docked`).
fn placement(docked: bool, placed: x11::Placed) -> String {
    match placed {
        x11::Placed::TopBar => "on the top bar".into(),
        x11::Placed::Floating(_) if !docked => "floating, as set in Settings".into(),
        x11::Placed::Floating(Some(why)) => {
            format!("floating, though set to the top bar: {why}")
        }
        x11::Placed::Floating(None) => "floating, though set to the top bar".into(),
    }
}

impl App {
    pub(super) fn clock_subscription(&self) -> Subscription<Msg> {
        if !cfg!(test)
            && !self.desktop_clock.shutting_down
            && self.c.desktop_clock.enabled
            && self.desktop_clock.error.is_none()
        {
            Subscription::run_with(self.desktop_clock.generation, spawn)
        } else {
            Subscription::none()
        }
    }
    pub(super) fn clock_anchor(&mut self) {
        // The same week as Log time: it starts on Attendo's period day.
        let hours = self.log_time_hours();
        self.desktop_clock.sample = Sample::new(
            &self.logtime.snap,
            hours.week,
            Instant::now(),
            chrono::Local::now().timestamp(),
        )
        .map(|s| {
            s.with_attendo(
                hours.slot_dates,
                hours.clock_slot_ago(),
                hours.week_uncounted(),
                hours.period_range,
                hours.so_far,
            )
            .with_days(hours.days, hours.uncounted)
        });
    }
    pub(super) fn sync_clock(&self) {
        let Some(link) = &self.desktop_clock.link else {
            return;
        };
        let mut prefs = self.c.desktop_clock;
        // The island's motion follows Reduce motion; it isn't saved.
        prefs.motion = !self.calm();
        let hidden = self.toured() || self.eyes.popup_open || self.logtime.snap.currently_locked;
        let frame = Frame {
            sample: self.desktop_clock.sample.filter(|_| !hidden),
            prefs,
            light: self.appearance() == ThemeMode::Light,
            attendo: self.attendo.view.clone(),
            days: self.attendo.days.clone(),
            accent: self.c.accent,
            focus: (!hidden && prefs.tools.focus)
                .then(|| self.focus_for_island())
                .flatten(),
            ask: (!hidden).then(|| self.island_ask()).flatten(),
            live: (!hidden).then(|| self.island_live()).flatten(),
            moments: if hidden {
                Vec::new()
            } else {
                self.desktop_clock.moments.clone()
            },
            privacy: if hidden || !prefs.tools.privacy {
                model::Privacy::default()
            } else {
                self.island_privacy()
            },
            test: self.desktop_clock.test.filter(|_| !hidden),
        };
        if link.frames.send_if_modified(|last| {
            if *last == frame {
                return false;
            }
            *last = frame;
            true
        }) {
            // A full socket already has a pending wakeup. Never wait on X11.
            let _ = (&*link.wake).write(&[1]);
        }
    }

    /// Whether the island is on the top bar, and why not, for the bug report.
    pub(super) fn island_status(&self) -> String {
        let clock = &self.desktop_clock;
        if !self.c.desktop_clock.enabled {
            return "off".into();
        }
        if let Some(why) = &clock.error {
            return format!("unavailable: {why}");
        }
        let why = self
            .island_away()
            .map_or(String::new(), |why| format!(": {why}"));
        let Some(placed) = x11::last_placed() else {
            return format!("not placed yet{why}");
        };
        let place = placement(self.c.desktop_clock.docked, placed);
        if clock.shown {
            place
        } else {
            format!("{place}; not on screen now{why}")
        }
    }
    /// What keeps the island off the screen, of what the app knows: a
    /// full-screen app, only the island sees.
    fn island_away(&self) -> Option<&'static str> {
        if self.desktop_clock.link.is_none() {
            Some("still starting")
        } else if self.toured() {
            Some("a tour is open")
        } else if self.eyes.popup_open {
            Some("an eye break is on")
        } else if self.logtime.snap.currently_locked {
            Some("the session is locked")
        } else if self.desktop_clock.sample.is_none() {
            Some("no Log time session yet")
        } else {
            None
        }
    }

    pub(super) fn shutdown_clock(&mut self) {
        self.desktop_clock.shutting_down = true;
        self.stop_clock();
    }
    fn stop_clock(&mut self) {
        // GNOME's own banners come back at once: the clock's thread may not
        // get the chance before Sauron quits, and from now on it may not
        // touch them.
        notify::restore_gnome_banners();
        self.desktop_clock.link = None;
        self.desktop_clock.shown = false;
        self.desktop_clock.generation = self.desktop_clock.generation.wrapping_add(1);
        self.desktop_clock.test = None;
        self.desktop_clock.moments.clear();
    }
    pub(super) fn clock_event(&mut self, event: Event) -> Task<Msg> {
        match event {
            Event::Ready(link) => self.desktop_clock.link = Some(link),
            Event::Failed(reason) => {
                self.stop_clock();
                self.desktop_clock.error = Some(reason);
                // Once per time it's turned on, and never at launch (a
                // Wayland session would say so every time).
                if std::mem::take(&mut self.desktop_clock.turned_on) {
                    self.notice = "The island is unavailable. See Settings → Island.".into();
                }
            }
            Event::Change(change) => {
                change.apply(&mut self.c.desktop_clock);
                if let Change::Enable(on) = change {
                    self.stop_clock();
                    self.desktop_clock.error = None;
                    self.desktop_clock.turned_on = on;
                }
                // The week the timer counts may have changed.
                if let Change::FollowAttendo(_) = change {
                    self.clock_anchor();
                }
                self.save();
            }
            Event::Test => self.desktop_clock.test = Some(Instant::now()),
            Event::Focus(cmd) => return self.island_focus(cmd),
            Event::Answer(id, button) => return self.island_answer(id, button),
            Event::Unheld(id) => self.island_unheld(id, Instant::now()),
            Event::Review => return self.bring_up(Tab::Monitor),
            Event::Shown(shown) => self.desktop_clock.shown = shown,
            Event::TodayOpened => return self.attendo_card_opened(),
            Event::SignIn => return self.attendo_sign_in(),
            Event::CountDay => return self.attendo_count_day(),
            // A popup that's open stays, over the page: closing it could
            // lose a password being typed.
            Event::Settings => {
                self.palette_dismiss();
                let section = super::types::section::ISLAND;
                let section = self.update(Msg::SettingsSection(section));
                let up = self.bring_up(Tab::Settings);
                return Task::batch([section, up]);
            }
        }
        // Gone, or a tool's switch turned off: its own window again.
        self.settle_island()
    }
    /// Whether this session can have the island, and it's turned on.
    pub(super) fn island_on(&self) -> bool {
        self.c.desktop_clock.enabled && self.desktop_clock.error.is_none() && !on_wayland()
    }
    /// Each second: an island that stopped drawing (stuck, or its
    /// connection lost without a word) no longer counts as on screen, so
    /// what it was asking goes to Sauron's own windows. An alert whose
    /// countdown is over hides.
    pub(super) fn island_tick(&mut self) -> Task<Msg> {
        self.watch_goals(Instant::now(), chrono::Local::now());
        if self.desktop_clock.shown && self.desktop_clock.link.is_some() {
            let settled = self.settle_island();
            Task::batch([settled, self.hide_timed_alert(Instant::now())])
        } else {
            Task::none()
        }
    }
    pub(super) fn clock_worker_event(&mut self, generation: u64, event: Event) -> Task<Msg> {
        if self.desktop_clock.generation == generation && self.c.desktop_clock.enabled {
            self.clock_event(event)
        } else {
            Task::none()
        }
    }
    pub(super) fn clock_ready(&self) -> bool {
        self.desktop_clock.link.is_some()
            && self.desktop_clock.sample.is_some_and(|s| {
                s.project(
                    Instant::now(),
                    chrono::Local::now(),
                    self.weekly_goal_secs(),
                )
                .is_some()
            })
    }
    pub(super) fn clock_status(&self) -> String {
        if let Some(err) = &self.desktop_clock.error {
            return format!("Unavailable. {err}. Turn off and on to retry.");
        }
        if self.c.desktop_clock.enabled && !self.clock_ready() {
            return "Waiting for an unlocked Log time session.".into();
        }
        "Log time, what's playing and your notifications, in the top bar.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sauron::{
        cli::Tab,
        config::{AppPaths, Config},
        logtime::{watcher::ShutdownHandle, Snapshot},
    };
    use std::time::Duration;

    /// A fresh app, its home under `name`, its config changed by `set`
    /// before launch.
    fn test_app(name: &str, set: impl FnOnce(&mut Config)) -> (App, std::path::PathBuf) {
        let home = std::env::temp_dir().join(format!("sauron-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut config = Config {
            logtime_setup_seen: true,
            ..Default::default()
        };
        set(&mut config);
        let (app, _) = App::new((AppPaths::from_home(home.clone()), config, Tab::Home));
        (app, home)
    }

    /// Turn the island on and link a worker that's ready: what it's sent.
    fn link(app: &mut App) -> watch::Receiver<Frame> {
        let _ = app.update(Msg::Clock(Change::Enable(true)));
        let generation = app.desktop_clock.generation;
        let (frames, rx) = watch::channel(Frame::default());
        let (_reader, writer) = UnixStream::pair().unwrap();
        let _ = app.update(Msg::ClockEvent(
            generation,
            Event::Ready(Link {
                frames,
                wake: Arc::new(writer),
                beat: Beat::steady(),
            }),
        ));
        rx
    }

    #[test]
    fn the_bug_report_says_where_the_island_is_and_why() {
        use x11::Placed;
        let why = || Placed::Floating(Some("no bar".into()));
        assert_eq!(placement(true, Placed::TopBar), "on the top bar");
        assert_eq!(
            placement(true, why()),
            "floating, though set to the top bar: no bar"
        );
        // Off the bar on purpose: no reason to give.
        assert_eq!(placement(false, why()), "floating, as set in Settings");
        let (mut app, home) = test_app("island-status", |c| c.desktop_clock.enabled = false);
        assert_eq!(app.island_status(), "off");
        app.c.desktop_clock.enabled = true;
        app.desktop_clock.error = Some("no display".into());
        assert_eq!(app.island_status(), "unavailable: no display");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_bug_report_says_why_the_island_isn_t_shown() {
        let (mut app, home) = test_app("island-away", |c| c.desktop_clock.enabled = true);
        assert_eq!(app.island_away(), Some("still starting"));
        let _frames = link(&mut app);
        app.desktop_clock.sample = None;
        app.logtime.snap.currently_locked = false;
        app.eyes.popup_open = false;
        app.welcome = None;
        assert_eq!(app.island_away(), Some("no Log time session yet"));
        assert!(app.island_status().ends_with(": no Log time session yet"));
        app.logtime.snap.currently_locked = true;
        assert_eq!(app.island_away(), Some("the session is locked"));
        app.eyes.popup_open = true;
        assert_eq!(app.island_away(), Some("an eye break is on"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_clock_that_can_t_start_says_so_only_when_just_turned_on() {
        let (mut app, home) = test_app("clock-notice", |c| c.desktop_clock.enabled = true);
        app.notice.clear();
        let fail = |app: &mut App| {
            let generation = app.desktop_clock.generation;
            let _ = app.update(Msg::ClockEvent(
                generation,
                Event::Failed("Desktop clock needs a native X11 session".into()),
            ));
        };
        // At launch (on from before): only Settings says why.
        fail(&mut app);
        assert!(app.notice.is_empty(), "{}", app.notice);
        assert!(app.desktop_clock.error.is_some());
        // Turned on by hand: the notice, once.
        let _ = app.update(Msg::Clock(Change::Enable(true)));
        fail(&mut app);
        assert!(app.notice.contains("unavailable"));
        app.notice.clear();
        fail(&mut app);
        assert!(app.notice.is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }

    /// An app with the island on and on screen, and what it's sent.
    fn island_app(name: &str) -> (App, watch::Receiver<Frame>, std::path::PathBuf) {
        let (mut app, home) = test_app(name, |_| {});
        app.welcome = None;
        app.modal = None;
        let rx = link(&mut app);
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(generation, Event::Shown(true)));
        (app, rx, home)
    }

    fn answer(app: &mut App, id: u64, button: usize) {
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(generation, Event::Answer(id, button)));
    }

    #[test]
    fn monitor_alerts_ask_in_the_island_one_at_a_time_and_fall_back_to_their_window() {
        use crate::app::Modal;
        let (mut app, rx, home) = island_app("island-alerts");
        let _ = app.update(Msg::Simulate);
        let ask = rx.borrow().ask.clone().expect("the island asks");
        assert_eq!(ask.kind, model::AskKind::Alert);
        assert_eq!(ask.buttons, ["OK", "Show activity"]);
        assert!(matches!(rx.borrow().live, Some(model::Live::Alert(_))));
        assert!(app.alert.is_none(), "no alert window");
        // A second one waits its turn behind it.
        let _ = app.raise(Modal::Session("ssh from 10.0.0.9".into()));
        app.sync_clock();
        let ask = rx.borrow().ask.clone().unwrap();
        assert_eq!(ask.meta, "1 of 2");
        assert_eq!(ask.buttons.last().map(String::as_str), Some("Dismiss all"));
        // OK: the next one.
        answer(&mut app, ask.id, 0);
        let next = rx.borrow().ask.clone().unwrap();
        assert_ne!(next.id, ask.id);
        assert_eq!(next.title, "Someone signed in remotely");
        assert!(next.meta.is_empty());
        // An answer to one that's gone does nothing.
        answer(&mut app, ask.id, 0);
        assert_eq!(rx.borrow().ask.as_ref().map(|a| a.id), Some(next.id));
        answer(&mut app, next.id, 0);
        assert!(rx.borrow().ask.is_none() && rx.borrow().live.is_none());
        assert_eq!(app.unseen, 0);

        // Off screen (a full-screen app), the alert waiting goes to its own
        // window, and new ones do too.
        let _ = app.update(Msg::Simulate);
        assert!(rx.borrow().ask.is_some());
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(generation, Event::Shown(false)));
        assert!(rx.borrow().ask.is_none());
        assert!(app.alert.is_some(), "its window");
        std::fs::remove_dir_all(home).unwrap();
    }

    /// Make the island's loop look stuck: its last pass a minute ago.
    /// False where the machine has been up for less than that.
    fn stall(app: &mut App) -> bool {
        let Some(then) = Instant::now().checked_sub(Duration::from_secs(60)) else {
            return false;
        };
        app.desktop_clock.link.as_mut().unwrap().beat = Beat(Arc::new((then, AtomicU64::new(0))));
        true
    }

    #[test]
    fn a_screenshot_alert_hides_by_itself_and_the_others_wait() {
        use crate::app::Modal;
        let (mut app, rx, home) = island_app("island-timed");
        let unheld = |app: &mut App, id| {
            let generation = app.desktop_clock.generation;
            let _ = app.update(Msg::ClockEvent(generation, Event::Unheld(id)));
        };
        app.unseen = 2;
        let _ = app.raise(Modal::Screenshot("GNOME took a screenshot".into()));
        let _ = app.raise(Modal::Session("ssh from 10.0.0.9".into()));
        app.sync_clock();
        let shot = rx.borrow().ask.clone().unwrap();
        assert!(shot.until.is_none(), "not on show yet");
        unheld(&mut app, Some(shot.id));
        let (until, total) = rx.borrow().ask.as_ref().unwrap().until.unwrap();
        // The pointer on it stops the countdown.
        unheld(&mut app, None);
        assert!(rx.borrow().ask.as_ref().unwrap().until.is_none());
        let _ = app.hide_timed_alert(until + total);
        assert_eq!(app.desktop_clock.alert.as_ref().unwrap().0, shot.id);
        // Off it again: it starts over, and hides once it's up.
        unheld(&mut app, Some(shot.id));
        let (until, _) = rx.borrow().ask.as_ref().unwrap().until.unwrap();
        let _ = app.hide_timed_alert(until - Duration::from_millis(1));
        assert_eq!(app.desktop_clock.alert.as_ref().unwrap().0, shot.id);
        let _ = app.hide_timed_alert(until);
        app.sync_clock();
        // The next one takes its place. Nobody answered: still unseen.
        let login = rx.borrow().ask.clone().unwrap();
        assert_eq!(login.title, "Someone signed in remotely");
        assert_eq!(app.unseen, 2);
        // A remote login has no countdown.
        unheld(&mut app, Some(login.id));
        assert!(rx.borrow().ask.as_ref().unwrap().until.is_none());
        let _ = app.hide_timed_alert(until + total * 100);
        assert!(app.desktop_clock.alert.is_some());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn an_island_that_stops_drawing_hands_its_alert_to_a_window() {
        let (mut app, rx, home) = island_app("island-stuck");
        let _ = app.update(Msg::Simulate);
        assert!(rx.borrow().ask.is_some() && app.alert.is_none());
        if stall(&mut app) {
            // Within a second, the next tick: its own window.
            let _ = app.update(Msg::Tick);
            assert!(app.desktop_clock.alert.is_none());
            assert!(app.alert.is_some(), "its window");
            // And the next one too, never handed to the island.
            assert!(!app.island_shows(true));
            // Drawing again: the island is counted on again.
            app.desktop_clock.link.as_ref().unwrap().beat.now();
            assert!(app.island_shows(true));
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn an_island_that_stops_drawing_hands_the_eye_break_note_to_its_window() {
        let (mut app, rx, home) = island_app("island-stuck-eyes");
        app.c.eye_comfort.reminder_enabled = true;
        app.logtime.snap.currently_locked = false;
        let soon = Instant::now() - Duration::from_secs(35);
        app.eyes.timer.postpone_mins(1, soon);
        let _ = app.tick_eye_break();
        let _ = app.update(Msg::Background);
        assert!(rx.borrow().ask.is_some() && !app.eyes.popup_open);
        if stall(&mut app) {
            let _ = app.update(Msg::Tick);
            assert!(app.desktop_clock.note.is_none());
            assert!(app.eyes.popup_open, "the note's own window");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_crash_on_the_island_s_thread_is_a_failure_the_app_hears() {
        assert_eq!(failure(|| Ok(())), None, "stopped by the app");
        assert_eq!(failure(|| Err("no X11".into())).as_deref(), Some("no X11"));
        let crashed = failure(|| panic!("a bug in the island"));
        assert!(crashed.is_some_and(|why| why.contains("internal error")));
    }

    #[test]
    fn the_island_s_switch_for_alerts_leaves_them_to_their_window() {
        let (mut app, rx, home) = island_app("island-alerts-off");
        let _ = app.update(Msg::Simulate);
        assert!(rx.borrow().ask.is_some());
        let _ = app.update(Msg::Clock(Change::Tool(Tool::Alerts, false)));
        assert!(rx.borrow().ask.is_none());
        assert!(app.alert.is_some(), "it moved to its window");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_note_before_an_eye_break_asks_in_the_island() {
        let (mut app, rx, home) = island_app("island-eyes");
        app.c.eye_comfort.reminder_enabled = true;
        app.logtime.snap.currently_locked = false;
        let soon = || Instant::now() - Duration::from_secs(35);
        app.eyes.timer.postpone_mins(1, soon());
        let _ = app.tick_eye_break();
        let _ = app.update(Msg::Background);
        assert!(!app.eyes.popup_open, "no note window");
        let ask = rx.borrow().ask.clone().expect("the island asks");
        assert_eq!(ask.kind, model::AskKind::Break);
        assert_eq!(ask.buttons, ["Start now", "Snooze 10 min"]);
        assert!(matches!(rx.borrow().live, Some(model::Live::Break(_))));
        // Snooze.
        answer(&mut app, ask.id, 1);
        assert!(rx.borrow().ask.is_none());
        assert!(!app.eyes.timer.break_active);
        assert_eq!(app.eyes.timer.remaining_secs(), 600);
        // Unanswered, the break starts once its time is up.
        app.eyes.timer.postpone_mins(1, soon());
        let _ = app.tick_eye_break();
        assert!(app.desktop_clock.note.is_some());
        app.desktop_clock.note = app
            .desktop_clock
            .note
            .map(|(id, _)| (id, Instant::now() - Duration::from_secs(1)));
        let _ = app.tick_eye_break();
        assert!(app.desktop_clock.note.is_none());
        assert!(app.eyes.popup_open, "the break's window");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_island_opens_its_settings_and_leaves_a_popup_alone() {
        use crate::app::{types::section, Modal};
        let (mut app, _rx, home) = island_app("island-settings");
        let _ = app.update(Msg::Background);
        let _ = app.update(Msg::WindowHidden);
        assert!(app.hidden);
        app.modal = Some(Modal::Discord);
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(generation, Event::Settings));
        assert_eq!(
            (app.tab, app.settings_section),
            (Tab::Settings, section::ISLAND)
        );
        assert!(!app.hidden, "its window is back");
        assert!(matches!(app.modal, Some(Modal::Discord)));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_pill_says_when_focus_is_over() {
        use crate::app::focus::{Mode, TimerEvent};
        let (mut app, rx, home) = island_app("island-moment");
        app.focus.timer.mode = Mode::Sprint;
        app.focus.timer.sprint_min = 25;
        app.focus.timer.more(300.);
        assert_eq!(app.focus.timer.planned_min(), 30, "with what was put on it");
        let id = app.focus_moment(TimerEvent::SprintFinished, 30).unwrap();
        app.sync_clock();
        let said = rx.borrow().moments.clone();
        assert_eq!((said.len(), said[0].id), (1, id));
        assert_eq!(said[0].detail, "30 minutes");
        // Not with the timer's switch off: the notification says it all.
        app.c.desktop_clock.tools.focus = false;
        assert_eq!(app.focus_moment(TimerEvent::PomodoroFinished, 25), None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn share_offers_ask_in_the_island() {
        use sauron::share::ShareEvent;
        let (mut app, rx, home) = island_app("island-share");
        let _ = app.update(Msg::ShareToggleReceive(true));
        let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
            id: 4,
            peer_host: "e1r3p2".into(),
            peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
            name: "report.pdf".into(),
            is_dir: false,
            is_text: false,
            file_count: 1,
            total_bytes: 2_400_000,
            paired: false,
        }));
        let ask = rx.borrow().ask.clone().expect("the island asks");
        assert_eq!(ask.kind, model::AskKind::Share);
        assert_eq!(ask.title, "e1r3p2 wants to send you a file");
        assert!(ask.body.starts_with("report.pdf"));
        assert_eq!(ask.buttons, ["Accept", "Decline"]);
        // Its progress once it comes.
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferState {
            id: 4,
            state: sauron::share::TransferState::Active {
                done_bytes: 1_200_000,
                bytes_per_sec: 1,
            },
        }));
        assert!(rx.borrow().ask.is_none());
        let half = model::Live::Transfer {
            id: 4,
            sent: false,
            percent: 50,
        };
        assert_eq!(rx.borrow().live, Some(half));
        let last = |rx: &watch::Receiver<Frame>| rx.borrow().moments.last().cloned().unwrap();
        assert_eq!(last(&rx).title, "Receiving");
        assert_eq!(last(&rx).detail, "report.pdf from e1r3p2");
        // It's here: the pill says so.
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
            id: 4,
            saved_to: None,
            received_text: None,
        }));
        assert_eq!(rx.borrow().live, None);
        assert_eq!(last(&rx).title, "Received");
        assert_eq!(last(&rx).kind, moment::Kind::Arrived { sent: false });
        std::fs::remove_dir_all(home).unwrap();
    }

    /// Accept pressed on the island, with Sauron's window hidden on Home.
    /// Returns whether the offer was taken, the page and whether the window
    /// is still hidden.
    fn accept_on_the_island(name: &str, is_text: bool, vault_locked: bool) -> (bool, Tab, bool) {
        use sauron::share::{ShareCmd, ShareEvent};
        let (mut app, rx, home) = island_app(name);
        app.c.share_save_dir = Some(home.clone());
        app.c.share_encrypt_vault = vault_locked;
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));
        let _ = app.update(Msg::ShareToggleReceive(true));
        let _ = app.update(Msg::Background);
        let _ = app.update(Msg::WindowHidden);
        let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
            id: 4,
            peer_host: "e1r3p2".into(),
            peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
            name: "report.pdf".into(),
            is_dir: false,
            is_text,
            file_count: 1,
            total_bytes: 2_400,
            paired: false,
        }));
        assert!(app.hidden && app.tab == Tab::Home);
        let ask = rx.borrow().ask.clone().expect("the island asks");
        answer(&mut app, ask.id, 0);
        let mut taken = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            taken |= matches!(cmd, ShareCmd::Accept { id: 4, .. });
        }
        // Taken, it's no longer offered.
        assert_eq!(app.share.pending_offers(), usize::from(!taken));
        let end = (taken, app.tab, app.hidden);
        std::fs::remove_dir_all(home).unwrap();
        end
    }

    #[test]
    fn accepting_on_the_island_opens_share_only_when_the_offer_cant_be_taken() {
        let in_place = (true, Tab::Home, true);
        assert_eq!(accept_on_the_island("island-file", false, false), in_place);
        assert_eq!(accept_on_the_island("island-text", true, false), in_place);
        let locked = accept_on_the_island("island-locked", false, true);
        assert_eq!(locked, (false, Tab::Share, false));
    }

    #[test]
    fn an_expired_attendo_session_asks_once_in_the_island() {
        use crate::app::attendo::{Command, Failure, Status};
        let (mut app, rx, home) = island_app("island-attendo");
        app.c.desktop_clock.attendo_linked = true;
        app.attendo.view.linked = true;
        let expired = || {
            Msg::AttendoResult(Err(Failure {
                status: Status::Login,
                detail: None,
            }))
        };
        let _ = app.update(expired());
        let ask = rx.borrow().ask.clone().expect("the island asks");
        assert_eq!(ask.kind, model::AskKind::Attendo);
        assert_eq!(ask.buttons, ["Sign in", "Later"]);
        // Later: it's gone, and the same session never asks again; the
        // Today card still offers it.
        answer(&mut app, ask.id, 1);
        let _ = app.update(expired());
        assert!(rx.borrow().ask.is_none());
        assert!(rx.borrow().attendo.needs_sign_in());
        assert_eq!(app.attendo.view.command(), Command::SignIn);
        // Signed in from another page meanwhile: nothing left to ask.
        app.attendo.told = false;
        let _ = app.update(expired());
        assert!(rx.borrow().ask.is_some());
        app.attendo.view.status = Status::Ready;
        app.sync_clock();
        assert!(rx.borrow().ask.is_none());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn hours_that_cannot_be_saved_are_said_once_each_way() {
        use sauron::logtime::{watcher::ShutdownHandle, Saving};
        let (mut app, rx, home) = island_app("island-space");
        let went = |app: &mut App, saving| {
            let mut snap = app.logtime.snap.clone();
            snap.saving = saving;
            let handle = ShutdownHandle::noop_for_tests();
            let _ = app.update(Msg::LogTimeUpdated(Box::new(snap), handle));
        };
        went(&mut app, Saving::Low);
        let ask = rx.borrow().ask.clone().expect("the island says so");
        assert_eq!(ask.kind, model::AskKind::Space);
        assert_eq!(ask.title, "Your home folder is almost full");
        // OK: not again for the same thing, but again once hours are lost.
        answer(&mut app, ask.id, 1);
        went(&mut app, Saving::Low);
        assert!(rx.borrow().ask.is_none());
        went(&mut app, Saving::Full);
        let ask = rx.borrow().ask.clone().expect("it got worse");
        assert_eq!(ask.title, "Your hours aren't being saved");
        // Room again: it goes by itself, and may come back.
        went(&mut app, Saving::Fine);
        assert!(rx.borrow().ask.is_none());
        assert!(app.space_text().is_none());
        let _ = app.update(Msg::LogTimeNotKept);
        assert!(rx.borrow().ask.is_some());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn live_link_tracks_lock_background_day_selection_and_disable() {
        let (mut app, home) = test_app("clock-test", |_| {});
        let rx = link(&mut app);
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::SetTheme(ThemeMode::Light));
        assert!(rx.borrow().light);
        let _ = app.update(Msg::SetTheme(ThemeMode::Dark));
        assert!(!rx.borrow().light);
        let _ = app.update(Msg::SetTheme(ThemeMode::System));
        let _ = app.update(Msg::SystemThemeChanged(iced::theme::Mode::Light));
        assert!(rx.borrow().light);
        let _ = app.update(Msg::SystemThemeChanged(iced::theme::Mode::Dark));
        assert!(!rx.borrow().light);
        // Archived startup totals are never projected.
        assert!(rx.borrow().sample.is_none());
        let snapshot = |locked| {
            Msg::LogTimeUpdated(
                Box::new(Snapshot {
                    as_of: chrono::Local::now().timestamp(),
                    currently_locked: locked,
                    current_session: "live".into(),
                    today_weekday: 4,
                    today_secs: 120,
                    ..Default::default()
                }),
                ShutdownHandle::noop_for_tests(),
            )
        };
        let _ = app.update(snapshot(false));
        let _ = app.update(Msg::Background);
        assert_eq!(rx.borrow().sample.unwrap().today, 4);
        let _ = app.update(Msg::LogTimeSetWeekStart(6));
        assert_eq!(rx.borrow().sample.unwrap().today, 5);
        let _ = app.update(snapshot(true));
        assert!(rx.borrow().sample.is_none());
        let _ = app.update(snapshot(false));
        assert!(rx.borrow().sample.is_some());
        let _ = app.update(Msg::Clock(Change::Enable(false)));
        assert!(rx.has_changed().is_err());
        let _ = app.update(Msg::Clock(Change::Enable(true)));
        let _ = app.update(Msg::ClockEvent(generation, Event::Change(Change::Goal(30))));
        assert_eq!(app.c.desktop_clock.weekly_goal_mins, 1800);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn reduce_motion_reaches_the_island_and_is_saved_as_chosen() {
        let (mut app, rx, home) = island_app("island-calm");
        assert_eq!(app.c.reduce_motion, None);
        assert!(rx.borrow().prefs.motion, "GNOME isn't read in tests");
        let _ = app.update(Msg::Toggle(crate::app::types::Switch::ReduceMotion, true));
        assert_eq!(app.c.reduce_motion, Some(true));
        assert!(!rx.borrow().prefs.motion);
        let saved = Config::load(&app.p).unwrap();
        assert_eq!(saved.reduce_motion, Some(true));
        assert!(
            saved.desktop_clock.motion,
            "the island's own switch isn't saved"
        );
        // Turned back off, it stays the person's choice.
        let _ = app.update(Msg::Toggle(crate::app::types::Switch::ReduceMotion, false));
        assert_eq!(app.c.reduce_motion, Some(false));
        assert!(rx.borrow().prefs.motion);
        std::fs::remove_dir_all(home).unwrap();
    }

    /// A Monitor alert that waits for an answer, on the island.
    fn mic_alert(app: &mut App) {
        let mic = sauron::devices::Device::Microphone;
        let _ = app.raise(crate::app::Modal::Device(mic, "firefox is using it".into()));
        app.sync_clock();
    }

    #[test]
    fn the_eye_break_note_has_its_own_window_while_an_alert_has_the_island() {
        use crate::eye_popup::WarningChoice;
        let (mut app, rx, home) = island_app("island-alert-eyes");
        app.c.eye_comfort.reminder_enabled = true;
        app.logtime.snap.currently_locked = false;
        let kind = || rx.borrow().ask.as_ref().map(|a| a.kind);
        // The alert is there before the note, or comes while it's up.
        for note_first in [false, true] {
            if !note_first {
                mic_alert(&mut app);
            }
            let soon = Instant::now() - Duration::from_secs(35);
            app.eyes.timer.postpone_mins(1, soon);
            let _ = app.update(Msg::Tick);
            assert_eq!(app.eyes.popup_open, !note_first);
            if note_first {
                assert_eq!(kind(), Some(model::AskKind::Break));
                mic_alert(&mut app);
                assert_eq!(kind(), Some(model::AskKind::Alert));
                let _ = app.update(Msg::Tick);
            }
            assert!(app.eyes.popup_open, "the note's own window");
            assert!(app.desktop_clock.note.is_none(), "asked once");
            // The window closed, the island is back with the alert alone.
            let _ = app.update(Msg::EyeWarningClosed(Ok(WarningChoice::Snooze(10))));
            assert_eq!(app.eyes.timer.remaining_secs(), 600);
            assert_eq!(kind(), Some(model::AskKind::Alert));
            let id = rx.borrow().ask.as_ref().unwrap().id;
            answer(&mut app, id, 0);
            assert_eq!(kind(), None);
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_share_offer_is_notified_while_an_alert_has_the_island() {
        use sauron::share::{ShareEvent, TransferState};
        let (mut app, rx, home) = island_app("island-alert-share");
        let _ = app.update(Msg::ShareToggleReceive(true));
        app.focused = false;
        let offer = |app: &mut App, id| {
            app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
                id,
                peer_host: "e1r3p2".into(),
                peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
                name: "report.pdf".into(),
                is_dir: false,
                is_text: false,
                file_count: 1,
                total_bytes: 2_400_000,
                paired: false,
            }))
            .units()
        };
        assert_eq!(offer(&mut app, 1), 0, "the island asks");
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferState {
            id: 1,
            state: TransferState::Cancelled,
        }));
        mic_alert(&mut app);
        // Whether the island or GNOME shows the notifications.
        for (id, notes) in [(2, true), (3, false)] {
            app.c.desktop_clock.notifications = notes;
            assert_eq!(offer(&mut app, id), 1, "a notification");
        }
        // The alert answered: the island takes the offer's answer.
        let alert = rx.borrow().ask.as_ref().unwrap().id;
        answer(&mut app, alert, 0);
        assert_eq!(
            rx.borrow().ask.as_ref().unwrap().kind,
            model::AskKind::Share
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn what_the_island_never_got_to_say_is_notified_once() {
        use crate::app::attendo::{Failure, Status};
        use sauron::logtime::Saving;
        let low = |app: &mut App| {
            let mut snap = app.logtime.snap.clone();
            snap.saving = Saving::Low;
            let handle = ShutdownHandle::noop_for_tests();
            app.update(Msg::LogTimeUpdated(Box::new(snap), handle))
                .units()
        };
        let expired = |app: &mut App| {
            app.attendo.view.linked = true;
            let _ = app.update(Msg::AttendoResult(Err(Failure {
                status: Status::Login,
                detail: None,
            })));
        };
        let failed = |app: &mut App| {
            let why = Event::Failed("no X11".into());
            app.update(Msg::ClockEvent(app.desktop_clock.generation, why))
                .units()
        };
        // Its thread fails before it was up.
        let (mut app, home) = test_app("island-unsaid-start", |c| c.desktop_clock.enabled = true);
        assert_eq!(low(&mut app), 0, "kept for the island");
        assert_eq!(failed(&mut app), 1);
        assert_eq!(low(&mut app), 0, "said once");
        std::fs::remove_dir_all(home).unwrap();
        // It fails, or is turned off, with both unanswered.
        for off in [false, true] {
            let (mut app, _rx, home) = island_app(&format!("island-unsaid-{off}"));
            low(&mut app);
            expired(&mut app);
            assert!(app.desktop_clock.space.is_some() && app.desktop_clock.sign_in.is_some());
            let told = if off {
                app.update(Msg::Clock(Change::Enable(false))).units()
            } else {
                failed(&mut app)
            };
            assert_eq!(told, 2);
            assert_eq!(low(&mut app), 0, "said once");
            // Nor does the island say it again, back on.
            let rx = link(&mut app);
            assert!(rx.borrow().ask.is_none());
            std::fs::remove_dir_all(home).unwrap();
        }
    }
}
