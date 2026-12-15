//! Iced owns preferences and time. The X11 worker receives only the latest small
//! display model. Dropping the link wakes poll and releases its entire connection.
mod behind;
mod island;
mod media;
mod model;
mod notify;
mod paint;
mod picture;
mod x11;
use super::{App, Msg};
use iced::{futures::channel::mpsc, Subscription, Task};
pub use model::Change;
use model::{Frame, Sample};
pub(super) use notify::restore_gnome_banners;
use sauron::config::ThemeMode;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// How long a `gsettings` call may take before it's stopped: a stalled
/// settings service must not hold up drawing or shutdown.
const GSETTINGS_LIMIT: Duration = Duration::from_secs(2);

/// What running a program gave.
#[derive(Debug, PartialEq)]
pub(super) enum Ran {
    /// It succeeded and printed this.
    Done(String),
    /// It isn't installed.
    Missing,
    /// It ran and failed. For gsettings: no such schema or key.
    Refused,
    /// It couldn't start, or took too long and was stopped.
    Stalled,
}

impl Ran {
    pub(super) fn ok(self) -> Option<String> {
        match self {
            Ran::Done(out) => Some(out),
            _ => None,
        }
    }
}

/// `gsettings` with `args`, for at most two seconds.
pub(super) fn gsettings(args: &[&str]) -> Ran {
    let mut cmd = sauron::tools::command("gsettings");
    cmd.args(args);
    run_within(cmd, GSETTINGS_LIMIT)
}

/// Run `cmd` for at most `limit`, then stop it. Only for short output: it's
/// read once the program ends.
fn run_within(mut cmd: Command, limit: Duration) -> Ran {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ran::Missing,
        Err(_) => return Ran::Stalled,
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut out);
                }
                return if status.success() {
                    Ran::Done(out)
                } else {
                    Ran::Refused
                };
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(3)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran::Stalled;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    generation: u64,
    shutting_down: bool,
    /// The person turned the clock on in this run: if it can't start, a
    /// notice says why. At launch only Settings does.
    turned_on: bool,
    link: Option<Link>,
    sample: Option<Sample>,
    test: Option<Instant>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct Link {
    frames: watch::Sender<Frame>,
    wake: Arc<UnixStream>,
}

#[derive(Clone)]
pub enum Event {
    Ready(Link),
    Change(Change),
    Test,
    Failed(String),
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
                let (frames, mut updates) = watch::channel(Frame::default());
                if !send(Event::Ready(Link {
                    frames,
                    wake: Arc::new(writer),
                })) {
                    return Err("the app stopped listening to the clock".into());
                }
                x11::run(&mut reader, &mut updates, &mut send)
            };
            if let Err(err) = run() {
                let _ = send(Event::Failed(err.to_string()));
            }
        });
    if let Err(e) = result {
        let _ = errors.try_send(Msg::ClockEvent(generation, Event::Failed(e.to_string())));
    }
    rx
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
            )
            .with_days(hours.days, hours.uncounted)
        });
    }
    pub(super) fn sync_clock(&self) {
        let Some(link) = &self.desktop_clock.link else {
            return;
        };
        let prefs = self.c.desktop_clock;
        let hidden =
            self.welcome.is_some() || self.eyes.popup_open || self.logtime.snap.currently_locked;
        let frame = Frame {
            sample: if hidden {
                None
            } else {
                self.desktop_clock.sample
            },
            prefs,
            light: self.appearance() == ThemeMode::Light,
            attendo: self.attendo.view.clone(),
            accent: self.c.accent,
            test: if hidden {
                None
            } else {
                self.desktop_clock.test
            },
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
        self.desktop_clock.generation = self.desktop_clock.generation.wrapping_add(1);
        self.desktop_clock.test = None;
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
                    self.notice = "Desktop clock unavailable. See Settings → Log time.".into();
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
        }
        Task::none()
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
        "Keep Log time visible while Sauron runs in the background on X11.".into()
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

    #[test]
    fn programs_run_for_a_limited_time() {
        let sh = |script: &str| {
            let mut c = sauron::tools::command("sh");
            c.args(["-c", script]);
            c
        };
        let limit = Duration::from_secs(2);
        assert_eq!(run_within(sh("echo on"), limit), Ran::Done("on\n".into()));
        assert_eq!(run_within(sh("exit 1"), limit), Ran::Refused);
        let start = Instant::now();
        assert_eq!(
            run_within(sh("sleep 10"), Duration::from_millis(100)),
            Ran::Stalled
        );
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "stopped, not waited"
        );
        let missing = sauron::tools::command("sauron-no-such-program");
        assert_eq!(run_within(missing, limit), Ran::Missing);
    }

    #[test]
    fn a_clock_that_can_t_start_says_so_only_when_just_turned_on() {
        let home = std::env::temp_dir().join(format!("sauron-clock-notice-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut config = Config {
            logtime_setup_seen: true,
            ..Default::default()
        };
        config.desktop_clock.enabled = true;
        let (mut app, _) = App::new((AppPaths::from_home(home.clone()), config, Tab::Home));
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

    #[test]
    fn live_link_tracks_lock_background_day_selection_and_disable() {
        let home = std::env::temp_dir().join(format!("sauron-clock-test-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let config = Config {
            logtime_setup_seen: true,
            ..Default::default()
        };
        let (mut app, _) = App::new((AppPaths::from_home(home.clone()), config, Tab::Home));
        let _ = app.update(Msg::Clock(Change::Enable(true)));
        let generation = app.desktop_clock.generation;
        let (frames, rx) = watch::channel(Frame::default());
        let (_reader, writer) = UnixStream::pair().unwrap();
        let _ = app.update(Msg::ClockEvent(
            generation,
            Event::Ready(Link {
                frames,
                wake: Arc::new(writer),
            }),
        ));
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
}
