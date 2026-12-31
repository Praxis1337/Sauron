//! Optional Attendo profile sync. Only the web view handles authentication.
//! Apply dated hours to Log time without rewriting local session records.
//!
//! - `report`: the summary profile.py prints, and its parser.
//! - `status`: the commands, statuses and the text the controls show.
//! - `helper`: running profile.py and its private folder.
//! - `days`, `hours`: saved days and the totals the pages show.
mod days;
mod helper;
mod hours;
mod report;
mod status;
use super::{off_runtime, App, Msg};
#[cfg(test)]
pub(super) use days::Saved;
pub(super) use days::SavedDays;
use helper::{fetch, first_sign_in, first_sign_in_left, load_summary, WEBKIT_DIR};
pub(super) use hours::{counted_on_as_of, Hours};
use iced::Task;
pub use report::Day;
pub use report::{Report, TodayRow, NO_MEAL};
pub use status::{Command, Failure, Status, View};

/// A report for tests of what's drawn from one.
#[cfg(test)]
pub fn sample_report() -> Report {
    Report::parse(report::SAMPLE).expect("the sample is whole")
}
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// How often the hours are refreshed while Log time or Home shows them,
/// and how old they may be when the island's Today card opens.
const REFRESH_EVERY: Duration = Duration::from_secs(600);
/// How often they're refreshed while only the island may show them: each
/// refresh starts Python and a hidden web view, and opening the Today card
/// brings them up to date anyway.
const REFRESH_ISLAND: Duration = Duration::from_secs(1800);

#[derive(Default)]
pub struct State {
    pub view: View,
    last_attempt: Option<Instant>,
    /// What the running (or last) request was, so its result is read in
    /// context: a cancelled sign-in isn't a cancelled review.
    pending: Option<Command>,
    /// Completed days Attendo reported, kept locally across disconnects.
    pub days: Arc<SavedDays>,
    /// The Disconnect running was asked to erase `days` too.
    pub erase_days: bool,
    /// The person has been told that this session ran out: once, until a
    /// report comes in again.
    pub told: bool,
    /// Sauron's window is on screen: shown, and not closed to the
    /// background since. Started at login, it starts hidden.
    pub window_shown: bool,
}

pub type Reply = Result<Option<Arc<Report>>, Failure>;

impl State {
    pub fn new(root: &Path, linked: bool) -> Self {
        let report = if linked {
            load_summary(&root.join(WEBKIT_DIR)).map(Arc::new)
        } else {
            None
        };
        let status = if report.is_some() {
            Status::Saved
        } else {
            Status::Off
        };
        // A first sign-in that never finished (Sauron quit or crashed
        // during it) leaves a 42 session no Disconnect button can reach.
        // Only that: settings that failed to load also say "not linked",
        // and must not sign you out.
        if !linked && first_sign_in_left(root) {
            let _ = fetch(root, Command::Disconnect, None);
        }
        let mut saved = days::load(root).unwrap_or_default();
        // Summaries saved before the day file existed still hold dated hours.
        if report
            .as_deref()
            .is_some_and(|r| days::merge(&mut saved, r))
        {
            let _ = days::store(root, report.as_deref().expect("checked"));
        }
        Self {
            view: View {
                report,
                linked,
                status,
                detail: None,
            },
            last_attempt: None,
            pending: None,
            days: Arc::new(saved),
            erase_days: false,
            told: false,
            window_shown: !sauron::cli::started_at_login(),
        }
    }
}

impl App {
    pub(super) fn attendo_tick(&mut self) -> Task<Msg> {
        if !cfg!(test) && self.attendo_due(Instant::now()) {
            return self.attendo_command(Command::Refresh);
        }
        Task::none()
    }
    /// The island's Today card opened: hours older than [`REFRESH_EVERY`]
    /// are brought up to date.
    pub(in crate::app) fn attendo_card_opened(&mut self) -> Task<Msg> {
        if !cfg!(test) && self.attendo_due_on_card(Instant::now()) {
            return self.attendo_command(Command::Refresh);
        }
        Task::none()
    }
    /// How often the hours are refreshed in the background now. Each sync
    /// starts Python and a hidden web view: often only while Log time or
    /// Home shows them on screen, seldom while only the island may, never
    /// while nothing does.
    fn attendo_every(&self) -> Option<Duration> {
        let page = matches!(self.tab, sauron::cli::Tab::LogTime | sauron::cli::Tab::Home);
        if self.attendo.window_shown && page {
            Some(REFRESH_EVERY)
        } else if self.c.desktop_clock.enabled {
            Some(REFRESH_ISLAND)
        } else {
            None
        }
    }
    /// Whether a refresh may start at all: linked, unlocked, past the
    /// welcome, and not waiting for a sign-in.
    fn attendo_can_refresh(&self) -> bool {
        self.c.desktop_clock.attendo_linked
            && !self.logtime.snap.currently_locked
            && !self.toured()
            && self.attendo.view.status != Status::Login
    }
    /// Whether the last try was at least `every` before `now`.
    fn attendo_older_than(&self, every: Duration, now: Instant) -> bool {
        self.attendo
            .last_attempt
            .is_none_or(|at| now.saturating_duration_since(at) >= every)
    }
    /// Whether the background refresh is due at `now`.
    fn attendo_due(&self, now: Instant) -> bool {
        self.attendo_can_refresh()
            && self
                .attendo_every()
                .is_some_and(|every| self.attendo_older_than(every, now))
    }
    /// Whether the Today card opening at `now` refreshes the hours.
    fn attendo_due_on_card(&self, now: Instant) -> bool {
        self.attendo_can_refresh() && self.attendo_older_than(REFRESH_EVERY, now)
    }
    pub(super) fn attendo_command(&mut self, command: Command) -> Task<Msg> {
        if self.attendo.view.busy()
            || self.toured()
            || self.logtime.snap.currently_locked
            || (matches!(command, Command::Refresh | Command::Profile)
                && !self.c.desktop_clock.attendo_linked)
        {
            return Task::none();
        }
        self.attendo.last_attempt = Some(Instant::now());
        self.attendo.view.detail = None;
        self.attendo.view.status = match command {
            Command::SignIn => Status::SigningIn,
            Command::Profile => Status::Reviewing,
            Command::Refresh => Status::Refreshing,
            Command::Disconnect => Status::Disconnecting,
        };
        let root = self.p.data_dir.clone();
        // A sign-in again (after the session ran out) keeps today's baseline.
        let previous = match command {
            Command::Refresh | Command::Profile => self.attendo.view.report.clone(),
            Command::SignIn if self.attendo.view.linked => self.attendo.view.report.clone(),
            _ => None,
        };
        self.attendo.pending = Some(command);
        let first = command == Command::SignIn && !self.attendo.view.linked;
        Task::perform(
            async move {
                off_runtime("Attendo", move || {
                    if first {
                        first_sign_in(&root)
                    } else {
                        fetch(&root, command, previous.as_deref())
                    }
                })
                .await
                .unwrap_or_else(|_| Err(Failure::new(Status::Unavailable)))
            },
            Msg::AttendoResult,
        )
    }
    /// The Disconnect question's answer. It stays open until that's done,
    /// or says why it didn't work. While a sync runs a Disconnect can't
    /// start: its button waits (see `ask_attendo`).
    pub(super) fn attendo_disconnect(&mut self, erase: bool) -> Task<Msg> {
        if self.attendo.view.busy() {
            return Task::none();
        }
        self.error.clear();
        let task = self.attendo_command(Command::Disconnect);
        let started = self.attendo.pending == Some(Command::Disconnect);
        // Only a Disconnect that started erases, once it's done: a stale
        // choice must never erase on a later one.
        self.attendo.erase_days = erase && started;
        if !started {
            self.error = DISCONNECT_FAILED.into();
        }
        task
    }
    /// The session ran out: say so once, with a way to sign in.
    pub(super) fn attendo_tell(&mut self) -> Task<Msg> {
        if self.attendo.told || !self.attendo.view.needs_sign_in() {
            return Task::none();
        }
        self.attendo.told = true;
        self.island_sign_in()
    }
    pub(super) fn attendo_result(&mut self, result: Reply) {
        let pending = self.attendo.pending.take();
        if let Ok(Some(report)) = &result {
            days::merge(Arc::make_mut(&mut self.attendo.days), report);
        }
        let v = &mut self.attendo.view;
        match result {
            Ok(Some(report)) => {
                v.linked = true;
                v.report = Some(report);
                v.status = Status::Ready;
                v.detail = None;
                self.attendo.told = false;
            }
            Ok(None) => *v = View::default(),
            // Closing "Sign in again" leaves the session expired: no refresh
            // is started for it, and the saved hours stay.
            Err(Failure {
                status: Status::Off,
                ..
            }) if pending == Some(Command::SignIn) && v.linked => {
                v.status = Status::Login;
                v.detail = None;
            }
            Err(Failure {
                status: Status::Off,
                ..
            }) if v.report.is_some() => {
                v.status = Status::Saved;
                v.detail = None;
            }
            Err(Failure {
                status: Status::Off,
                ..
            }) if v.linked => {
                v.status = Status::Login;
                v.detail = None;
            }
            Err(error) => {
                v.status = error.status;
                v.detail = error.detail;
            }
        }
        // A first sign-in that didn't finish leaves no 42 cookies behind:
        // there's no Disconnect button to remove them yet.
        if pending == Some(Command::SignIn)
            && !v.linked
            && fetch(&self.p.data_dir, Command::Disconnect, None).is_err()
        {
            v.status = Status::Storage;
            v.detail = None;
        }
        // Disconnect, asked to erase the imported hours too.
        if pending == Some(Command::Disconnect) && !v.linked && self.attendo.erase_days {
            self.attendo.erase_days = false;
            match days::erase(&self.p.data_dir) {
                Ok(()) => self.attendo.days = Arc::default(),
                Err(_) => v.status = Status::Storage,
            }
        }
        if self.c.desktop_clock.attendo_linked != v.linked {
            self.c.desktop_clock.attendo_linked = v.linked;
            self.save();
        }
        if pending == Some(Command::Disconnect)
            && matches!(self.modal, Some(super::Modal::AttendoDisconnect))
        {
            if self.attendo.view.linked {
                self.error = DISCONNECT_FAILED.into();
            } else {
                self.next();
            }
        }
        self.clock_anchor();
    }
}

/// Under the Disconnect question.
const DISCONNECT_FAILED: &str = "Couldn't disconnect. Try again.";

#[cfg(test)]
mod tests {
    use super::helper::{accept_summary, save_summary, SUMMARY};
    use super::report::{SAMPLE, SUMMARY_LIMIT};
    use super::*;
    use chrono::Local;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    };

    #[test]
    fn private_summary_survives_restart_is_replaced_and_clears_on_disconnect() {
        let root = std::env::temp_dir().join(format!("sauron-report-{}", std::process::id()));
        let folder = root.join(WEBKIT_DIR);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        assert!(State::new(&root, true).view.report.is_none());
        save_summary(&folder, SAMPLE).unwrap();
        let path = folder.join(SUMMARY);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        // Not linked at start, and marked as a first sign-in: one that
        // never finished, whose session goes.
        super::helper::mark_first_sign_in(&folder).unwrap();
        assert!(State::new(&root, false).view.report.is_none());
        assert!(!folder.exists());
        fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
        save_summary(&folder, SAMPLE).unwrap();
        let view = State::new(&root, true).view;
        assert_eq!(view.status, Status::Saved);
        assert_eq!(view.command(), Command::Refresh);
        assert_eq!(view.report.unwrap().total, 71100);
        save_summary(&folder, &SAMPLE.replace("71100", "74000")).unwrap();
        assert_eq!(load_summary(&folder).unwrap().total, 74000);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_summary(&folder).is_none());
        save_summary(&folder, SAMPLE).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(SUMMARY_LIMIT + 1)
            .unwrap();
        assert!(load_summary(&folder).is_none());
        fs::write(&path, "bad report").unwrap();
        assert!(load_summary(&folder).is_none());
        assert_eq!(fetch(&root, Command::Disconnect, None), Ok(None));
        assert!(!folder.exists());
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn sign_in_refresh_restart_and_disconnect_update_log_time() {
        use chrono::TimeZone;
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-import-{}", std::process::id()));
        let paths = AppPaths::from_home(home.clone());
        let folder = paths.data_dir.join(WEBKIT_DIR);
        let (mut app, _) = App::new((
            paths,
            Config {
                week_start: 0,
                logtime_setup_seen: true,
                ..Default::default()
            },
            Tab::LogTime,
        ));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        let now = Local
            .with_ymd_and_hms(2026, 12, 13, 12, 0, 0)
            .unwrap()
            .timestamp();
        app.logtime.snap.as_of = now;
        app.logtime.snap.today_weekday = 6;
        let original = app.logtime.snap.clone();
        let data = format!(
            "{}\n2026-12-12 10800 1 0 0 Lunch",
            SAMPLE
                .replace("108000", "72000")
                .replace("13320 1", "7200 0")
        );
        let mut reading = Report::parse(&data).unwrap();
        reading.today_at = now - 100;
        app.attendo_result(Ok(Some(Arc::new(reading))));
        assert!(app.c.desktop_clock.attendo_linked);
        // Active period total (71100) + confirmed today (7200), and Attendo's
        // target (72000) automatically overrides the manual 108000 weekly goal.
        assert_eq!(app.log_time_hours().week.total_secs, 78300);
        assert_eq!(app.weekly_goal_secs(), 72000);
        let refreshed = accept_summary(&folder, &data, app.attendo.view.report.as_deref());
        app.attendo_result(refreshed);
        app.attendo_result(Err(Failure::new(Status::Offline)));
        assert_eq!(app.log_time_hours().week.total_secs, 78300);
        let saved = State::new(&app.p.data_dir, true);
        assert_eq!(saved.view.report.unwrap().today_at, now - 100);
        app.attendo_result(fetch(&app.p.data_dir, Command::Disconnect, None));
        assert!(!app.c.desktop_clock.attendo_linked);
        // Disconnected, keeping the hours: yesterday's 3 counted hours stay
        // in the week (today's reading went with the report).
        assert_eq!(app.log_time_hours().week.total_secs, 10800);
        assert_eq!(
            app.weekly_goal_secs(),
            app.c.desktop_clock.weekly_goal_secs()
        );
        assert_eq!(app.logtime.snap, original);
        drop(app);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn an_expired_session_keeps_the_saved_hours() {
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-expired-{}", std::process::id()));
        let paths = AppPaths::from_home(home.clone());
        let folder = paths.data_dir.join(WEBKIT_DIR);
        let (mut app, _) = App::new((
            paths,
            Config {
                logtime_setup_seen: true,
                ..Default::default()
            },
            Tab::LogTime,
        ));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        let signed_in = accept_summary(&folder, SAMPLE, None);
        app.attendo_result(signed_in);
        assert!(app.c.desktop_clock.attendo_linked);
        // The session runs out: the report stays, on screen and on disk.
        app.attendo_result(Err(Failure::new(Status::Login)));
        assert!(app.attendo.view.report.is_some());
        assert!(app.attendo.view.message().contains("Showing saved hours"));
        assert_eq!(app.attendo.view.command(), Command::SignIn);
        assert!(State::new(&app.p.data_dir, true).view.report.is_some());
        drop(app);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn hours_refresh_often_only_while_a_page_shows_them() {
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-pace-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let (mut app, _) = App::new((
            AppPaths::from_home(home.clone()),
            Config {
                logtime_setup_seen: true,
                ..Default::default()
            },
            Tab::LogTime,
        ));
        app.c.desktop_clock.attendo_linked = true;
        app.c.desktop_clock.enabled = true;
        app.attendo.view.status = Status::Ready;
        app.attendo.window_shown = true;
        let at = Instant::now();
        app.attendo.last_attempt = Some(at);
        let after = |mins: u64| at + Duration::from_secs(mins * 60);
        // Log time on screen: every 10 minutes.
        assert!(!app.attendo_due(after(9)));
        assert!(app.attendo_due(after(10)));
        // Closed to the background, or another page: every 30 minutes,
        // for the island.
        app.attendo.window_shown = false;
        assert!(!app.attendo_due(after(29)));
        assert!(app.attendo_due(after(30)));
        app.attendo.window_shown = true;
        app.tab = Tab::Settings;
        assert!(!app.attendo_due(after(29)));
        app.tab = Tab::Home;
        assert!(app.attendo_due(after(10)));
        // No island and no page: never in the background.
        app.tab = Tab::Settings;
        app.c.desktop_clock.enabled = false;
        assert!(!app.attendo_due(after(600)));
        // The Today card opening: when the hours are 10 minutes old.
        assert!(!app.attendo_due_on_card(after(9)));
        assert!(app.attendo_due_on_card(after(10)));
        // Never while signed out, or locked.
        app.attendo.view.status = Status::Login;
        assert!(!app.attendo_due_on_card(after(60)));
        app.attendo.view.status = Status::Ready;
        app.logtime.snap.currently_locked = true;
        assert!(!app.attendo_due_on_card(after(60)));
        drop(app);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn settings_that_fail_to_load_never_sign_you_out() {
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-unread-{}", std::process::id()));
        let paths = AppPaths::from_home(home.clone());
        let folder = paths.data_dir.join(WEBKIT_DIR);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        fs::write(folder.join("session.db"), b"cookies").unwrap();
        save_summary(&folder, SAMPLE).unwrap();
        // An unreadable settings.ini: Sauron starts with the defaults, which
        // say Attendo isn't linked. The sign-in stays for the next start.
        let (app, _) = App::new((paths.clone(), Config::default(), Tab::Home));
        assert!(!app.attendo.view.linked);
        drop(app);
        assert_eq!(fs::read(folder.join("session.db")).unwrap(), b"cookies");
        assert!(State::new(&paths.data_dir, true).view.report.is_some());
        // A first sign-in Sauron stopped during: its session goes.
        super::helper::mark_first_sign_in(&folder).unwrap();
        assert!(State::new(&paths.data_dir, true).view.report.is_some());
        assert!(folder.exists(), "linked: kept");
        let _ = State::new(&paths.data_dir, false);
        assert!(!folder.exists());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_disconnect_sheet_waits_for_a_sync_to_finish() {
        use crate::app::Modal;
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-disc-sync-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let (mut app, _) = App::new((
            AppPaths::from_home(home.clone()),
            Config {
                logtime_setup_seen: true,
                ..Default::default()
            },
            Tab::LogTime,
        ));
        app.welcome = None;
        app.c.desktop_clock.attendo_linked = true;
        app.attendo.view.linked = true;
        app.attendo.view.status = Status::Ready;
        app.modal = Some(Modal::AttendoDisconnect);
        // A background refresh starts while the sheet is open.
        let _ = app.attendo_command(Command::Refresh);
        assert_eq!(app.attendo.view.status, Status::Refreshing);
        let _ = app.view();
        // Answered meanwhile: nothing starts, nothing is remembered, and
        // the sheet stays to be answered.
        app.ask.erase_days = true;
        let _ = app.update(Msg::Confirm);
        assert!(matches!(app.modal, Some(Modal::AttendoDisconnect)));
        assert!(!app.attendo.erase_days);
        assert_eq!(app.attendo.view.status, Status::Refreshing);
        // The sync ends: the same choice now disconnects and erases.
        app.attendo_result(Err(Failure::new(Status::Offline)));
        let _ = app.update(Msg::Confirm);
        assert_eq!(app.attendo.view.status, Status::Disconnecting);
        assert!(app.attendo.erase_days);
        // It stays until that's done, and says when it didn't work.
        assert!(matches!(app.modal, Some(Modal::AttendoDisconnect)));
        app.attendo_result(Err(Failure::new(Status::Offline)));
        assert!(matches!(app.modal, Some(Modal::AttendoDisconnect)));
        assert_eq!(app.error, DISCONNECT_FAILED);
        let _ = app.update(Msg::Confirm);
        assert!(app.error.is_empty());
        app.attendo_result(Ok(None));
        assert!(app.modal.is_none() && !app.attendo.view.linked);
        drop(app);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn cancelled_sign_ins_keep_state_and_leave_no_cookies() {
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-cancel-{}", std::process::id()));
        let paths = AppPaths::from_home(home.clone());
        let folder = paths.data_dir.join(WEBKIT_DIR);
        let (mut app, _) = App::new((
            paths,
            Config {
                logtime_setup_seen: true,
                ..Default::default()
            },
            Tab::LogTime,
        ));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        // A first sign-in closed early: the sign-in folder (cookies) goes.
        fs::write(folder.join("session.db"), b"cookies").unwrap();
        app.attendo.pending = Some(Command::SignIn);
        app.attendo_result(Err(Failure::new(Status::Off)));
        assert!(!folder.exists());
        // Linked, session expired, "Sign in again" closed: still expired,
        // hours kept, and no refresh is due at once.
        fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
        app.attendo_result(accept_summary(&folder, SAMPLE, None));
        app.attendo_result(Err(Failure::new(Status::Login)));
        app.attendo.last_attempt = Some(Instant::now());
        app.attendo.pending = Some(Command::SignIn);
        app.attendo_result(Err(Failure::new(Status::Off)));
        assert_eq!(app.attendo.view.status, Status::Login);
        assert!(app.attendo.view.report.is_some());
        assert!(app.attendo.last_attempt.is_some());
        drop(app);
        fs::remove_dir_all(home).unwrap();
    }

    /// An app on Log time, Attendo not linked yet, and its private folder.
    fn linked_app(name: &str) -> (App, std::path::PathBuf, std::path::PathBuf) {
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-{name}-{}", std::process::id()));
        let paths = AppPaths::from_home(home.clone());
        let folder = paths.data_dir.join(WEBKIT_DIR);
        let config = Config {
            week_start: 0,
            logtime_setup_seen: true,
            ..Default::default()
        };
        let (mut app, _) = App::new((paths, config, Tab::LogTime));
        app.welcome = None;
        app.modal = None;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        (app, home, folder)
    }

    /// The clock: `secs` tracked here today, on `date` at `hour`:`min`.
    fn at_the_time(app: &mut App, date: &str, (hour, min): (u32, u32), secs: u64) {
        use chrono::{Datelike, TimeZone};
        let date: chrono::NaiveDate = date.parse().unwrap();
        let at = date.and_hms_opt(hour, min, 30).unwrap();
        let now = Local.from_local_datetime(&at).earliest().unwrap();
        let snap = &mut app.logtime.snap;
        snap.as_of = now.timestamp();
        snap.today_weekday = date.weekday().num_days_from_monday() as u8;
        snap.today_secs = secs;
        snap.trailing_7_days[0] = (secs, true);
        snap.timelines[0].active_secs = secs;
        snap.timelines[0].gross_secs = secs;
    }

    #[test]
    fn a_period_past_168_hours_is_read() {
        // profile.py's summary of 20 days of 8 h 30 m, 5 of them counted.
        let (mut app, home, folder) = linked_app("long");
        at_the_time(&mut app, "2026-12-13", (12, 0), 3600);
        let text = "2026-11-20 2026-12-15 612000 108000 144000 3600 0 5 30600 30600 30600 30600 30600 0 0 - ?\n2026-12-13";
        let reply = accept_summary(&folder, text, None);
        let read = reply.is_ok();
        // What profile.py sends today for that same page.
        let sent = "2026-11-20 2026-12-12 0 108000 144000 3600 0 0 0 0 0 0 0 0 0 - ?\n2026-12-13";
        let made_up = accept_summary(&folder, sent, None);
        let _ = app.update(Msg::AttendoResult(made_up));
        if read {
            let _ = app.update(Msg::AttendoResult(reply));
            assert_eq!(app.log_time_hours().week.total_secs, 612_000 + 3600);
        }
        drop(app);
        fs::remove_dir_all(home).unwrap();
        assert!(read);
    }

    #[test]
    fn what_a_reading_across_midnight_does_to_the_new_day() {
        let (mut app, home, folder) = linked_app("midnight");
        // Read a moment after midnight: 5 s in the new day, 21 h before it.
        at_the_time(&mut app, "2026-12-31", (0, 0), 5);
        let rows = "2026-12-31\n2026-12-30 28800 1 ? ? —\n2026-12-29 25200 1 ? ? —\n2026-12-28 21600 1 ? ? —";
        let head = |today: &str| {
            format!("2026-12-28 2027-01-04 75600 108000 -1 {today} 0 3 21600 25200 28800 0 0 0 0 - ?\n{rows}")
        };
        let mut said = Vec::new();
        // As profile.py says it now, and with the day not known.
        for today in ["28800", "-1"] {
            let reply = accept_summary(&folder, &head(today), None);
            let _ = app.update(Msg::AttendoResult(reply));
            let hours = app.log_time_hours();
            said.push((today, hours.days[0], hours.week.total_secs));
        }
        drop(app);
        fs::remove_dir_all(home).unwrap();
        assert_eq!(said[1], ("-1", 5, 75_605));
    }

    #[test]
    fn yesterday_counted_by_the_last_report_is_not_no_report() {
        use crate::app::view::ask::Part;
        let (mut app, home, folder) = linked_app("yesterday");
        // Read on the 13th, whose own row Attendo had out already.
        at_the_time(&mut app, "2026-12-13", (22, 0), 3 * 3600);
        let text = "2026-12-11 2026-12-17 36000 108000 115200 10800 0 3 14400 10800 10800 0 0 0 0 10800 1\n2026-12-13\n2026-12-12 10800 1 ? ? —\n2026-12-11 14400 1 ? ? —";
        let reply = accept_summary(&folder, text, None);
        let _ = app.update(Msg::AttendoResult(reply));
        // Midnight passes; no newer reading.
        at_the_time(&mut app, "2026-12-14", (0, 5), 300);
        let open = |index| Msg::LogTimeHistory {
            previous: false,
            index,
        };
        let _ = app.update(open(None));
        let q = app.question().unwrap();
        let rows: Vec<_> = q
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Days(rows) => Some(rows),
                _ => None,
            })
            .flatten()
            .map(|r| (r.name.clone(), r.time.clone(), r.status))
            .collect();
        let _ = app.update(open(Some(0)));
        let day = app.question().unwrap();
        drop(app);
        fs::remove_dir_all(home).unwrap();
        assert_eq!(q.title, "3 of 7 days counted");
        assert_eq!((rows[0].1.as_str(), rows[0].2), ("3h 00m", "Counted"));
        assert_eq!(day.detail, "Attendo counted 3h 00m.");
    }

    #[test]
    fn meals_show_for_past_days_today_and_a_day_off() {
        use crate::app::view::ask::Part;
        use crate::app::Modal;
        let (mut app, home, folder) = linked_app("meals");
        at_the_time(&mut app, "2026-12-13", (15, 0), 3 * 3600);
        let read = |app: &mut App, today: &str| {
            let text = format!("2026-12-11 2026-12-17 10800 108000 115200 -1 0 1 10800 0 0 0 0 0 0 - ?\n2026-12-13{today}\n2026-12-12 10800 1 ? ? Breakfast · Lunch\n2026-12-11 -1 ? ? ? Dinner");
            let _ = app.update(Msg::AttendoResult(accept_summary(&folder, &text, None)));
        };
        // A past day's page: its words and its meals.
        let past = |app: &mut App, index| {
            let _ = app.update(Msg::LogTimeHistory {
                previous: false,
                index: Some(index),
            });
            let q = app.question().unwrap();
            let meals = q.parts.iter().find_map(|p| match p {
                Part::Lines(lines) => lines.iter().find(|l| l.title == "Meals"),
                _ => None,
            });
            (q.detail.to_string(), meals.map(|l| l.detail.to_string()))
        };
        // A day's popup in Log time.
        let popup = |app: &mut App, ago| {
            app.logtime.selected_days_ago = Some(ago);
            app.open(Modal::LogTimeDay);
            let facts = app.question().unwrap().facts;
            facts
                .into_iter()
                .find(|(name, _)| name == "Meals")
                .map(|(_, says)| says.to_string())
        };
        read(&mut app, " meals Lunch");
        let yesterday = past(&mut app, 0);
        let day_off = past(&mut app, 1);
        let lunch = popup(&mut app, 0);
        let popups = [popup(&mut app, 1), popup(&mut app, 2)];
        read(&mut app, " meals No meal");
        let none_yet = popup(&mut app, 0);
        read(&mut app, "");
        let not_said = popup(&mut app, 0);
        // Midnight passes: a meal had shows, one missing isn't called missed.
        read(&mut app, " meals Lunch");
        at_the_time(&mut app, "2026-12-14", (0, 5), 300);
        let kept = past(&mut app, 0).1;
        read(&mut app, " meals No meal");
        let unsure = past(&mut app, 0).1;
        drop(app);
        fs::remove_dir_all(home).unwrap();
        assert_eq!(yesterday.0, "Attendo counted 3h 00m.");
        assert_eq!(yesterday.1.as_deref(), Some("Breakfast · Lunch"));
        assert_eq!(day_off.0, "Attendo has no hours for this day.");
        assert_eq!(day_off.1.as_deref(), Some("Dinner"));
        assert_eq!(lunch.as_deref(), Some("Lunch"));
        assert_eq!(
            popups.each_ref().map(|m| m.as_deref()),
            [Some("Breakfast · Lunch"), Some("Dinner")]
        );
        assert_eq!(none_yet.as_deref(), Some("None yet"));
        assert_eq!(not_said, None);
        assert_eq!(kept.as_deref(), Some("Lunch"));
        assert_eq!(unsure, None);
    }
}
