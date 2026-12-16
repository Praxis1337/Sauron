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
pub(super) use days::SavedDays;
use helper::{fetch, load_summary, WEBKIT_DIR};
pub(super) use hours::Hours;
use iced::Task;
pub use report::{Report, TodayRow};
pub use status::{Command, Failure, Status, View};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// How often the hours are refreshed in the background.
const REFRESH_EVERY: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct State {
    pub view: View,
    last_attempt: Option<Instant>,
    /// What the running (or last) request was, so its result is read in
    /// context: a cancelled sign-in isn't a cancelled review.
    pending: Option<Command>,
    /// Completed days Attendo reported, kept locally across disconnects.
    pub days: SavedDays,
    /// The Disconnect running was asked to erase `days` too.
    pub erase_days: bool,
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
        if !linked {
            // A first sign-in that never finished (Sauron quit or crashed
            // during it) leaves a 42 session no Disconnect button can reach.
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
            days: saved,
            erase_days: false,
        }
    }
}

impl App {
    pub(super) fn attendo_tick(&mut self) -> Task<Msg> {
        if !cfg!(test)
            && self.c.desktop_clock.attendo_linked
            && !self.logtime.snap.currently_locked
            && self.welcome.is_none()
            && self.attendo.view.status != Status::Login
            // Each sync starts Python and a hidden web view: only when the
            // hours show somewhere (Log time, Home, or the desktop clock).
            && (self.c.desktop_clock.enabled
                || matches!(self.tab, sauron::cli::Tab::LogTime | sauron::cli::Tab::Home))
            && self
                .attendo
                .last_attempt
                .is_none_or(|at| at.elapsed() >= REFRESH_EVERY)
        {
            return self.attendo_command(Command::Refresh);
        }
        Task::none()
    }
    pub(super) fn attendo_command(&mut self, command: Command) -> Task<Msg> {
        if self.attendo.view.busy()
            || self.welcome.is_some()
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
        Task::perform(
            async move {
                off_runtime("Attendo", move || {
                    fetch(&root, command, previous.as_deref())
                })
                .await
                .unwrap_or_else(|_| Err(Failure::new(Status::Unavailable)))
            },
            Msg::AttendoResult,
        )
    }
    pub(super) fn attendo_result(&mut self, result: Reply) {
        let pending = self.attendo.pending.take();
        if let Ok(Some(report)) = &result {
            days::merge(&mut self.attendo.days, report);
        }
        let v = &mut self.attendo.view;
        match result {
            Ok(Some(report)) => {
                v.linked = true;
                v.report = Some(report);
                v.status = Status::Ready;
                v.detail = None;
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
                Ok(()) => self.attendo.days.clear(),
                Err(_) => v.status = Status::Storage,
            }
        }
        if self.c.desktop_clock.attendo_linked != v.linked {
            self.c.desktop_clock.attendo_linked = v.linked;
            self.save();
        }
        self.clock_anchor();
    }
}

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
        // Not linked at start: a sign-in that never finished, whose session
        // goes.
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
        assert_eq!(app.log_hours().week.total_secs, 78300);
        assert_eq!(app.weekly_goal_secs(), 72000);
        let refreshed = accept_summary(&folder, &data, app.attendo.view.report.as_deref());
        app.attendo_result(refreshed);
        app.attendo_result(Err(Failure::new(Status::Offline)));
        assert_eq!(app.log_hours().week.total_secs, 78300);
        let saved = State::new(&app.p.data_dir, true);
        assert_eq!(saved.view.report.unwrap().today_at, now - 100);
        app.attendo_result(fetch(&app.p.data_dir, Command::Disconnect, None));
        assert!(!app.c.desktop_clock.attendo_linked);
        assert_eq!(app.log_hours().week.total_secs, 0);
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
}
