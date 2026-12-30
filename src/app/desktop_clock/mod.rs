//! Iced owns preferences and time. The X11 worker receives only the latest small
//! display model. Dropping the link wakes poll and releases its entire connection.
//!
//! Here: the link to the worker thread and the app's side of it. The rest:
//! - `model`: what the app sends the island, and the worker's own state.
//! - `tools`: Sauron's tools in the island (alerts, eye breaks, Share,
//!   Focus, privacy).
//! - `x11`: the worker: the island's windows and their event loop
//!   (`sauron::overview` says whether GNOME's overview is open).
//! - `island`: the island's shape and timing; `bloom`: the music's on the
//!   pill, its arrows and a song's change; `eyes`: the screen's dimming on
//!   the pill, and the pill as its slider; `paint`: their drawing;
//!   `moment`: what the pill says for a moment (Focus over, a goal, a file)
//!   and a file's light on its way;
//!   `behind`: the frosted glass behind its cards; `wallpaper`: GNOME's
//!   wallpaper, for that glass and for Settings' preview.
//! - `preview`: the island drawn for Settings › Island's preview.
//! - `turning`: how the Today card's calendar moves from one look to the next.
//! - `notify`: notifications; `media`: what's playing (`covers`: its
//!   covers; `turns`: which player pauses for another; `browser_level`: a
//!   browser's volume); `picture`: images.
//! - `gsettings`: running `gsettings`, with a time limit; `dconf`: hearing
//!   GNOME's settings change, so they're read again only then.
mod behind;
mod bloom;
mod browser_level;
mod covers;
mod dconf;
mod eyes;
mod gsettings;
mod island;
mod media;
mod model;
mod moment;
mod notify;
mod paint;
mod picture;
mod preview;
mod spark;
mod tools;
mod turning;
mod turns;
mod wallpaper;
mod x11;
use super::{App, Msg};
pub(crate) use behind::{reach, Behind, Frost};
pub(super) use gsettings::{gsettings, Ran};
use iced::{futures::channel::mpsc, Subscription, Task};
pub(crate) use island::{ease, spring};
pub(super) use model::{docked_height, AskKind};
pub use model::{Change, Eyes, EyesCmd, NextBreak, Tool};
use model::{Frame, Sample};
pub(super) use notify::{restore_gnome_banners, restore_gnome_banners_before_exit};
pub(crate) use paint::lay_part;
pub(super) use preview::{
    needs_warming as preview_needs_warming, picture as island_picture, warm_up as warm_preview,
    Doing, Scene, GROWS_FOR,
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
pub(crate) use wallpaper::Wallpaper;
pub(super) use wallpaper::{wallpaper_small, Desk, DeskFrom};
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
    /// Why it waits for the display to be able to have it (no monitor).
    waiting: Option<String>,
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
    /// The pill was slid, or a word of Eyes on it clicked.
    Eyes(EyesCmd),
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
    /// The display can't have it for now, and why: it's back once it can.
    Waiting(String),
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
        if !cfg!(test) && !self.desktop_clock.shutting_down && self.island_usable() {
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
        // The island's motion follows GNOME's animations; it isn't saved.
        prefs.motion = !self.calm();
        let hidden = self.island_hidden().is_some();
        let locked = self.logtime.snap.currently_locked;
        let frame = Frame {
            sample: self.desktop_clock.sample.filter(|_| !locked),
            stay: match (locked, hidden) {
                (true, _) => model::Stay::Locked,
                (_, true) => model::Stay::Quiet,
                _ => model::Stay::Whole,
            },
            prefs,
            light: self.appearance() == ThemeMode::Light,
            attendo: self.attendo.view.clone(),
            days: self.attendo.days.clone(),
            accent: self.c.accent,
            // These only show: an eye break or a tour leaves them there.
            focus: (!locked && prefs.tools.focus)
                .then(|| self.focus_for_island())
                .flatten(),
            ask: (!hidden).then(|| self.island_ask()).flatten(),
            live: (!hidden).then(|| self.island_live()).flatten(),
            moments: if hidden {
                Vec::new()
            } else {
                self.desktop_clock.moments.clone()
            },
            privacy: if locked || !prefs.tools.privacy {
                model::Privacy::default()
            } else {
                self.island_privacy()
            },
            eyes: self.island_eyes(),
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
        if let Some(why) = &clock.waiting {
            return format!("waiting for the display: {why}");
        }
        let why = self
            .island_away()
            .map_or(String::new(), |why| format!(": {why}"));
        let Some(placed) = x11::last_placed() else {
            return format!("not placed yet{why}");
        };
        let place = placement(self.c.desktop_clock.docked, placed.clone());
        if clock.shown {
            place
        } else {
            // Over the bar's clock it stays, only quiet, for what the app
            // knows of. Only the island sees a full-screen app.
            let stays = matches!(placed, x11::Placed::TopBar)
                && clock.link.is_some()
                && !self.logtime.snap.currently_locked;
            if why.is_empty() {
                format!("{place}; not on screen now (a full-screen app?)")
            } else if stays {
                format!("{place}; nothing opens now{why}")
            } else {
                format!("{place}; not on screen now{why}")
            }
        }
    }
    /// Why the app keeps the island from asking anything, in the bug
    /// report's words. Off the top bar, or locked, it's hidden too.
    fn island_hidden(&self) -> Option<&'static str> {
        if self.toured() {
            Some("a tour is open")
        } else if self.eyes.popup_open {
            Some("an eye break is on")
        } else if self.logtime.snap.currently_locked {
            Some("the session is locked")
        } else {
            None
        }
    }
    /// What keeps the island off the screen, of what the app knows: a
    /// full-screen app, only the island sees.
    fn island_away(&self) -> Option<&'static str> {
        if self.desktop_clock.link.is_none() {
            return Some("still starting");
        }
        let no_session = self.desktop_clock.sample.is_none();
        self.island_hidden()
            .or(no_session.then_some("no Log time session yet"))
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
        self.desktop_clock.waiting = None;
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
            Event::Eyes(cmd) => return self.eyes_from_island(cmd),
            Event::Answer(id, button) => return self.island_answer(id, button),
            Event::Unheld(id) => self.island_unheld(id, Instant::now()),
            Event::Review => return self.bring_up(Tab::Monitor),
            Event::Shown(shown) => {
                self.desktop_clock.shown = shown;
                // Said again at once, after this, if it still waits.
                self.desktop_clock.waiting = None;
            }
            Event::Waiting(why) => self.desktop_clock.waiting = Some(why),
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
    /// Whether the island is turned on and hasn't failed. What it would
    /// say goes out as a notification otherwise.
    pub(super) fn island_usable(&self) -> bool {
        self.c.desktop_clock.enabled && self.desktop_clock.error.is_none()
    }
    /// Whether this session can have the island, and it's turned on.
    pub(super) fn island_on(&self) -> bool {
        self.island_usable() && !on_wayland()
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
        if let Some(why) = &self.desktop_clock.waiting {
            return format!("Waiting for the display. {why}. It comes back by itself.");
        }
        if self.c.desktop_clock.enabled && !self.clock_ready() {
            return "Waiting for an unlocked Log time session.".into();
        }
        "Log time, what's playing and your notifications, in the top bar.".into()
    }
}

#[cfg(test)]
mod on_a_pretend_display;
#[cfg(test)]
mod tests;
