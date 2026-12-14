//! Optional Attendo profile sync. Only the web view handles authentication.
//! Apply dated hours to Log time without rewriting local session records.
mod days;
mod hours;
use super::{off_runtime, App, Msg};
use chrono::{Datelike, Local, NaiveDate, NaiveTime};
pub(super) use days::SavedDays;
pub(super) use hours::Hours;
use iced::Task;
use std::{
    borrow::Cow,
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

const CACHE_BUDGET: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub date: NaiveDate,
    pub seconds: Option<u64>,
    pub counted: Option<bool>,
    pub sponsored: Option<bool>,
    pub can_count: Option<bool>,
    pub meals: Option<String>,
}

impl Day {
    pub fn can_review(&self) -> bool {
        self.counted == Some(false) && self.can_count == Some(true)
    }

    pub fn status(&self) -> &'static str {
        match self.counted {
            Some(true) => "Counted",
            Some(false) if self.can_review() => "Can count",
            Some(false) => "Uncounted",
            None => "Unknown",
        }
    }

    pub fn sponsorship(&self) -> &'static str {
        match self.sponsored {
            Some(true) => "Sponsored",
            Some(false) => "Not sponsored",
            None => "Unreported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub total: u64,
    /// The portal's goal for a period, when it shows one.
    pub target: Option<u64>,
    pub previous: Option<u64>,
    pub today: Option<u64>,
    pub estimate: bool,
    // When this same-day reading was first observed, for live local increments.
    today_at: i64,
    pub counted: usize,
    pub daily: [Option<u64>; 7],
    /// The `as_of` day's own row in the period, once the portal publishes
    /// it: its hours are then part of `total`.
    pub today_row: TodayRow,
    pub as_of: NaiveDate,
    pub history: Vec<Day>,
    pub updated: NaiveTime,
    /// Whether this reading was saved on the computer (the snapshot and the
    /// day file). When it wasn't, the last saved ones are kept as they were.
    pub stored: bool,
}

/// What the portal said about the report's own day (`as_of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodayRow {
    /// A summary saved before this was sent.
    Unknown,
    /// No row yet: the day's hours aren't in the period's total.
    Absent,
    /// The day's row: its hours are in the total; `counted` says whether
    /// the day counts as one of the period's seven.
    Row {
        seconds: Option<u64>,
        counted: Option<bool>,
    },
}

impl Report {
    #[cfg(test)]
    pub(crate) fn parse_for_test(line: &str) -> Option<Self> {
        Self::parse(line)
    }

    fn parse(line: &str) -> Option<Self> {
        if line.len() as u64 > SUMMARY_LIMIT {
            return None;
        }
        let mut lines = line.lines();
        let mut parts = lines.next()?.split_ascii_whitespace();
        let start = parts.next()?.parse::<NaiveDate>().ok()?;
        let end = parts.next()?.parse::<NaiveDate>().ok()?;
        if end < start {
            return None;
        }
        fn number(s: &str, max: u64) -> Option<u64> {
            s.parse().ok().filter(|v| *v <= max)
        }
        fn optional(s: &str, max: u64) -> Option<Option<u64>> {
            if s == "-1" {
                Some(None)
            } else {
                Some(Some(number(s, max)?))
            }
        }
        let total = number(parts.next()?, 604800)?;
        // The profile helper sends zero when the portal omits its target:
        // then the person's own goal applies, not one made up for Attendo.
        let target = Some(number(parts.next()?, 604800)?).filter(|&t| t > 0);
        let previous = optional(parts.next()?, 604800)?;
        let today = optional(parts.next()?, 86400)?;
        let estimate = number(parts.next()?, 1)? == 1;
        let counted = number(parts.next()?, 7)? as usize;
        let mut daily = [None; 7];
        for day in &mut daily {
            *day = optional(parts.next()?, 86400)?;
        }
        fn flag(value: &str) -> Option<Option<bool>> {
            match value {
                "?" => Some(None),
                "0" => Some(Some(false)),
                "1" => Some(Some(true)),
                _ => None,
            }
        }
        let today_row = match (parts.next(), parts.next()) {
            (None, _) => TodayRow::Unknown,
            (Some("-"), Some("?")) => TodayRow::Absent,
            (Some(seconds), Some(counted)) => TodayRow::Row {
                seconds: optional(seconds, 86400)?,
                counted: flag(counted)?,
            },
            (Some(_), None) => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        let as_of: NaiveDate = lines.next()?.parse().ok()?;
        let mut history = Vec::new();
        for line in lines {
            let mut row = line.splitn(6, ' ');
            let date = row.next()?.parse::<NaiveDate>().ok()?;
            if !(1..=i64::from(as_of.day0().max(14))).contains(&(as_of - date).num_days())
                || history.iter().any(|day: &Day| day.date == date)
            {
                return None;
            }
            let seconds = optional(row.next()?, 86400)?;
            let counted = flag(row.next()?)?;
            let sponsored = flag(row.next()?)?;
            let can_count = flag(row.next()?)?;
            let meals = row.next()?;
            if meals.is_empty() || meals.len() > 100 || meals.chars().any(char::is_control) {
                return None;
            }
            history.push(Day {
                date,
                seconds,
                counted,
                sponsored,
                can_count,
                meals: (meals != "—").then(|| meals.to_owned()),
            });
        }
        Some(Self {
            as_of,
            history,
            start,
            end,
            total,
            target,
            previous,
            today,
            estimate,
            today_at: Local::now().timestamp(),
            counted,
            daily,
            today_row,
            updated: Local::now().time(),
            stored: true,
        })
    }
    pub fn day(&self, date: NaiveDate) -> Option<&Day> {
        self.history.iter().find(|day| day.date == date)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    SignIn,
    Profile,
    Refresh,
    Disconnect,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    SigningIn,
    Saved,
    Reviewing,
    Refreshing,
    Disconnecting,
    Ready,
    Login,
    Blocked,
    Format,
    Offline,
    Unavailable,
    Storage,
    Tls,
    Renderer,
    Timeout,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub status: Status,
    pub detail: Option<String>,
}
impl Failure {
    fn new(status: Status) -> Self {
        Self {
            status,
            detail: None,
        }
    }
    fn with_detail(status: Status, detail: &str) -> Self {
        Self {
            status,
            detail: sanitize_detail(detail),
        }
    }
}
impl From<Status> for Failure {
    fn from(status: Status) -> Self {
        Self::new(status)
    }
}
fn sanitize_detail(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
    {
        return None;
    }
    Some(trimmed.to_owned())
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub status: Status,
    pub report: Option<Arc<Report>>,
    pub linked: bool,
    /// Transient, sanitized diagnostic code (never saved to disk).
    pub detail: Option<String>,
}
impl View {
    pub fn busy(&self) -> bool {
        matches!(
            self.status,
            Status::SigningIn | Status::Reviewing | Status::Refreshing | Status::Disconnecting
        )
    }
    pub fn can_disconnect(&self) -> bool {
        self.linked || (!self.busy() && self.status != Status::Off)
    }
    pub fn command(&self) -> Command {
        if self.linked && self.status != Status::Login {
            Command::Refresh
        } else {
            Command::SignIn
        }
    }
    pub fn button(&self) -> &'static str {
        match self.status {
            Status::SigningIn => "Signing in…",
            Status::Reviewing => "Reviewing…",
            Status::Refreshing => "Syncing…",
            Status::Disconnecting => "Removing…",
            _ if self.command() == Command::Refresh => "Refresh",
            _ if self.linked => "Sign in again",
            _ => "Connect Attendo",
        }
    }
    pub fn message(&self) -> Cow<'static, str> {
        let detail = self.detail.as_deref();
        match self.status {
            Status::Off if self.linked => Cow::Borrowed("Waiting for your first refresh."),
            Status::Off => Cow::Borrowed("Sign in with your 42 account in the Attendo window."),
            Status::SigningIn => Cow::Borrowed("Finish signing in through the Attendo window."),
            Status::Saved => Cow::Borrowed("Showing the last saved report."),
            Status::Reviewing => Cow::Borrowed("Finish your changes in Attendo."),
            Status::Refreshing => Cow::Borrowed("Checking your Attendo profile…"),
            Status::Disconnecting => Cow::Borrowed("Removing the local Attendo session…"),
            Status::Ready if self.report.as_ref().is_some_and(|r| !r.stored) => Cow::Borrowed(
                "Synced, but couldn't save the hours on this computer. Check free disk space.",
            ),
            Status::Ready => Cow::Borrowed("Synced with 1337 Attendo"),
            Status::Login if self.report.is_some() => {
                Cow::Borrowed("Session expired · Showing saved hours. Sign in again.")
            }
            Status::Login => Cow::Borrowed("Session expired. Sign in again."),
            Status::Blocked => match detail {
                Some(host) => Cow::Owned(format!("Blocked unexpected redirect ({host}).")),
                None => Cow::Borrowed("Blocked unexpected redirect. Try again."),
            },
            Status::Format => Cow::Borrowed(match detail {
                Some("empty") => "No attendance periods found on profile.",
                Some("counted") => "Profile reported over 7 counted days.",
                Some("size") => "Profile response exceeded size limit.",
                Some("decode") => "Profile response was not valid UTF-8.",
                Some("parse") => "Could not read attendance data on profile.",
                _ => "Attendance data unavailable on this profile.",
            }),
            Status::Offline if self.report.is_some() => {
                Cow::Borrowed("Offline · Showing saved hours")
            }
            Status::Offline => Cow::Borrowed("Could not reach Attendo. Try again later."),
            Status::Unavailable => match detail {
                Some("python3") => Cow::Borrowed("Python 3 not found in PATH."),
                Some("spawn") => Cow::Borrowed("Could not start Python 3 helper."),
                Some("gi") => Cow::Borrowed("Missing Python GI bindings (python3-gi)."),
                Some("gtk") => Cow::Borrowed("Missing GTK 3 typelib for Python."),
                Some("webkit") => Cow::Borrowed("Missing WebKit2GTK (4.1 or 4.0) for Python."),
                Some("display") => Cow::Borrowed("No graphical display available for Attendo."),
                Some(code) => Cow::Owned(format!("Attendo helper failed ({code}).")),
                None => Cow::Borrowed("Needs Python 3, GTK 3 and WebKit2GTK."),
            },
            Status::Storage => Cow::Borrowed("Could not access the private sign-in folder."),
            Status::Tls => Cow::Borrowed("Attendo certificate check failed."),
            Status::Renderer => Cow::Borrowed(match detail {
                Some("crashed") => "WebKit crashed (check GPU or sandbox). Try again.",
                Some("memory") => "WebKit ran out of memory. Try again.",
                _ => "Attendo web process stopped. Try again.",
            }),
            Status::Timeout => Cow::Borrowed("Attendo timed out. Try again."),
        }
    }
}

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

const SUMMARY_LIMIT: u64 = 4096;
const SUMMARY: &str = "summary-v1";

impl State {
    pub fn new(root: &Path, linked: bool) -> Self {
        let report = if linked {
            load_summary(&root.join("attendo-webkit")).map(Arc::new)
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

// Includes daily hours for the month and at most 14 days of meal details.
// Replace a single private snapshot only after Report::parse has accepted it.
fn save_summary(folder: &Path, text: &str) -> std::io::Result<()> {
    let temp = folder.join("summary-v1.tmp");
    let _ = fs::remove_file(&temp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|_| fs::rename(&temp, folder.join(SUMMARY)));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn load_summary(folder: &Path) -> Option<Report> {
    let dir = folder.symlink_metadata().ok()?;
    if !dir.is_dir()
        || dir.mode() & 0o077 != 0
        || dir.uid() != folder.parent()?.metadata().ok()?.uid()
    {
        return None;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(folder.join(SUMMARY))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.uid() != dir.uid()
        || meta.mode() & 0o077 != 0
        || meta.len() > SUMMARY_LIMIT
    {
        return None;
    }
    let mut text = String::new();
    file.take(SUMMARY_LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    let updated = chrono::DateTime::<Local>::from(meta.modified().ok()?);
    // Older summaries only recorded the time of the last write.
    let (today_at, body) = if let Some(data) = text.strip_prefix("reading ") {
        let (at, body) = data.split_once('\n')?;
        (at.parse::<i64>().ok()?, body)
    } else {
        (updated.timestamp(), text.as_str())
    };
    let mut report = Report::parse(body)?;
    report.updated = updated.time();
    report.today_at = today_at;
    Some(report)
}

fn accept_summary(folder: &Path, text: &str, previous: Option<&Report>) -> Reply {
    let mut report =
        Report::parse(text).ok_or_else(|| Failure::with_detail(Status::Format, "parse"))?;
    // Repeated readings must preserve the point where local tracking took
    // over, even across restarts. A new sign-in starts a fresh baseline.
    if let Some(old) = previous.filter(|r| {
        r.as_of == report.as_of && r.today == report.today && r.estimate == report.estimate
    }) {
        report.today_at = old.today_at;
    }
    let saved = format!("reading {}\n{text}", report.today_at);
    // A full home directory doesn't stop the live result from showing; the
    // last saved snapshot stays as it was, and the status says so.
    report.stored = saved.len() as u64 <= SUMMARY_LIMIT && save_summary(folder, &saved).is_ok();
    Ok(Some(Arc::new(report)))
}

fn fetch(root: &Path, command: Command, previous: Option<&Report>) -> Reply {
    let folder = root.join("attendo-webkit");
    // Isolate the web view from every installed browser, including other WebKit apps.
    if command != Command::Disconnect {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&folder)
            .map_err(|_| Failure::new(Status::Storage))?;
    }
    match fs::symlink_metadata(&folder) {
        Ok(meta)
            if meta.is_dir()
                && meta.uid()
                    == fs::metadata(root)
                        .map_err(|_| Failure::new(Status::Storage))?
                        .uid()
                && meta.permissions().mode() & 0o077 == 0 => {}
        Err(e) if command == Command::Disconnect && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None)
        }
        _ => return Err(Failure::new(Status::Storage)),
    }
    if command == Command::Disconnect {
        fs::remove_dir_all(folder).map_err(|_| Failure::new(Status::Storage))?;
        return Ok(None);
    }
    let mode = match command {
        Command::SignIn => "sign-in",
        Command::Profile => "review",
        _ => "refresh",
    };
    let mut result = run_helper(&folder, mode, previous);
    if let Ok(Some(report)) = &mut result {
        if days::store(root, report).is_err() {
            if let Some(report) = Arc::get_mut(report) {
                report.stored = false;
            }
        }
    }
    // An expired session keeps the saved report: the hours stay on screen
    // until you sign in again. Only Disconnect removes them.
    trim_cache(&folder);
    result
}

// Only touch WebKit's disposable cache after the helper exits. The sign-in
// database and other persistent site data live outside this subdirectory.
fn trim_cache(folder: &Path) {
    let cache = folder.join("cache");
    if sauron::browsers::size(&cache) > CACHE_BUDGET {
        // Cleanup is best effort. Retry on the next sync if files are busy.
        let _ = fs::remove_dir_all(cache);
    }
}

fn parse_helper_output(folder: &Path, text: &str, previous: Option<&Report>) -> Reply {
    if let Some(missing) = text.strip_prefix("missing:") {
        return Err(Failure::with_detail(Status::Unavailable, missing));
    }
    if let Some(host) = text.strip_prefix("blocked:") {
        return Err(Failure::with_detail(Status::Blocked, host));
    }
    if let Some(reason) = text.strip_prefix("renderer:") {
        return Err(Failure::with_detail(Status::Renderer, reason));
    }
    if let Some(reason) = text.strip_prefix("format:") {
        return Err(Failure::with_detail(Status::Format, reason));
    }
    match text {
        "offline" => Err(Failure::new(Status::Offline)),
        "cancel" => Err(Failure::new(Status::Off)),
        "login" => Err(Failure::new(Status::Login)),
        "tls" => Err(Failure::new(Status::Tls)),
        "renderer" => Err(Failure::new(Status::Renderer)),
        "timeout" => Err(Failure::new(Status::Timeout)),
        "display" => Err(Failure::with_detail(Status::Unavailable, "display")),
        "format" => Err(Failure::new(Status::Format)),
        _ => accept_summary(folder, text, previous),
    }
}

fn run_helper(folder: &Path, mode: &str, previous: Option<&Report>) -> Reply {
    use std::os::unix::process::CommandExt;
    let mut child = sauron::tools::command("python3")
        .args(["-I", "-c", include_str!("profile.py")])
        .arg(folder)
        .arg(mode)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        // Its own process group, so a timeout ends WebKit's helper processes
        // with it, not just Python.
        .process_group(0)
        .spawn()
        .map_err(|err| {
            let detail = if err.kind() == std::io::ErrorKind::NotFound {
                "python3"
            } else {
                "spawn"
            };
            Failure::with_detail(Status::Unavailable, detail)
        })?;
    let group = child.id() as libc::pid_t;
    let stop = |child: &mut std::process::Child| {
        // SAFETY: a negative pid signals the helper's own process group.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    // Read its output as it comes, up to the summary's size: a full pipe
    // would otherwise stall it until the timeout.
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| Failure::new(Status::Unavailable))?;
    let (sent, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = (&mut stdout).take(SUMMARY_LIMIT + 1).read_to_end(&mut out);
        let _ = sent.send(out);
        // Drain (and drop) anything past the limit so the helper can finish.
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    });
    // A process the helper started that left its group can hold the pipe
    // open: its output is never waited on for long.
    let reader = move || {
        output
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| Failure::new(Status::Timeout))
    };
    // A broken web process must not permanently disable the account controls.
    let timeout = Duration::from_secs(if matches!(mode, "sign-in" | "review") {
        610
    } else {
        35
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() >= timeout => {
                stop(&mut child);
                return Err(Failure::new(Status::Timeout));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(150)),
            Err(_) => {
                stop(&mut child);
                return Err(Failure::new(Status::Unavailable));
            }
        }
    };
    // Python is done; anything it started goes with it.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
    let stdout = reader()?;
    if !status.success() {
        let detail = status
            .code()
            .map(|c| format!("exit-{c}"))
            .unwrap_or_else(|| "signal".to_owned());
        return Err(Failure::with_detail(Status::Unavailable, &detail));
    }
    if stdout.len() as u64 > SUMMARY_LIMIT {
        return Err(Failure::with_detail(Status::Format, "size"));
    }
    let text = std::str::from_utf8(&stdout)
        .map_err(|_| Failure::with_detail(Status::Format, "decode"))?
        .trim();
    parse_helper_output(folder, text, previous)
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
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(600))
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
    use super::*;

    #[test]
    fn today_s_own_row_is_read_and_older_summaries_still_load() {
        let head = "2026-12-09 2026-12-13 0 0 -1 -1 1 0 -1 -1 -1 -1 -1 -1 -1";
        let row = |extra: &str| Report::parse(&format!("{head}{extra}\n2026-12-14"));
        assert_eq!(row("").unwrap().today_row, TodayRow::Unknown);
        assert_eq!(row(" - ?").unwrap().today_row, TodayRow::Absent);
        assert_eq!(
            row(" 10800 1").unwrap().today_row,
            TodayRow::Row {
                seconds: Some(10800),
                counted: Some(true)
            }
        );
        assert_eq!(
            row(" -1 0").unwrap().today_row,
            TodayRow::Row {
                seconds: None,
                counted: Some(false)
            }
        );
        for bad in [" 10800", " - 1", " 99999 1", " 3600 x", " 3600 1 extra"] {
            assert!(row(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn cache_cleanup_preserves_session_and_never_follows_links() {
        let folder = std::env::temp_dir().join(format!("sauron-attendo-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let session = folder.join("session.db");
        fs::write(&session, b"session").unwrap();
        let cache = folder.join("cache");
        fs::create_dir_all(cache.join("nested")).unwrap();
        let file = fs::File::create(cache.join("nested/asset")).unwrap();
        file.set_len(CACHE_BUDGET).unwrap();
        trim_cache(&folder);
        assert!(cache.exists());
        file.set_len(CACHE_BUDGET + 1).unwrap();
        drop(file);
        std::os::unix::fs::symlink(&session, cache.join("link")).unwrap();
        trim_cache(&folder);
        assert!(!cache.exists());
        assert_eq!(fs::read(&session).unwrap(), b"session");
        trim_cache(&folder);
        fs::remove_dir_all(folder).unwrap();
    }

    const SAMPLE: &str =
        "2026-12-09 2026-12-15 71100 108000 115200 13320 1 4 19800 21600 13500 16200 0 0 0\n2026-12-13";
    #[test]
    fn private_summary_survives_restart_is_replaced_and_clears_on_disconnect() {
        let root = std::env::temp_dir().join(format!("sauron-report-{}", std::process::id()));
        let folder = root.join("attendo-webkit");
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
    fn reported_hours_stay_separate_from_today_and_local_time() {
        let r = Report::parse(SAMPLE).unwrap();
        assert_eq!(r.total, 71100);
        assert_eq!(r.today, Some(13320));
        assert!(r.estimate);
        assert_eq!(r.previous, Some(115200));
        assert_eq!(r.target, Some(108000));
        // No target on the portal: none from Attendo, so the person's own
        // goal applies.
        let missing = Report::parse(&SAMPLE.replace("108000", "0")).unwrap();
        assert_eq!(missing.target, None);
    }
    #[test]
    fn rejects_inconsistent_or_malformed_responses() {
        for bad in [
            SAMPLE.replace("2026-12-15", "2026-12-01"),
            SAMPLE.replace(" 4 ", " 8 "),
            SAMPLE.replace("71100", "nan"),
            SAMPLE.replace("19800", "86401"),
            format!("{SAMPLE} extra"),
            "login".into(),
        ] {
            assert!(Report::parse(&bad).is_none());
        }
    }
    #[test]
    fn day_status_requires_an_explicit_offer_and_a_completed_day() {
        let line = "2026-12-12 0 0 1 1 Lunch · Dinner";
        let data = format!("{SAMPLE}\n{line}");
        let r = Report::parse(&data).unwrap();
        let day = r.day(r.as_of.pred_opt().unwrap()).unwrap();
        assert_eq!(day.sponsorship(), "Sponsored");
        assert_eq!(day.meals.as_deref(), Some("Lunch · Dinner"));
        assert!(day.can_review());
        assert_eq!(day.seconds, Some(0));
        assert_eq!(r.counted, 4);
        for flags in ["1 1 1", "0 ? ?", "0 1 0"] {
            let r = Report::parse(&data.replace("0 1 1 Lunch", &format!("{flags} Lunch"))).unwrap();
            assert!(!r.history[0].can_review());
        }
        for bad in [
            format!("{data}\n{line}"),
            data.replace("12-12", "12-13"),
            data.replace("12-12", "11-28"),
            data.replace("12-12", "11-12"),
            data.replace("1 Lunch", "3 Lunch"),
        ] {
            assert!(Report::parse(&bad).is_none());
        }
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
        let folder = paths.data_dir.join("attendo-webkit");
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
    fn diagnostic_tokens_map_safely_and_reject_untrusted_text() {
        let dir = std::env::temp_dir().join(format!("sauron-diag-{}", std::process::id()));
        for (token, expected_status, expected_msg) in [
            (
                "missing:gi",
                Status::Unavailable,
                "Missing Python GI bindings (python3-gi).",
            ),
            (
                "missing:gtk",
                Status::Unavailable,
                "Missing GTK 3 typelib for Python.",
            ),
            (
                "missing:webkit",
                Status::Unavailable,
                "Missing WebKit2GTK (4.1 or 4.0) for Python.",
            ),
            (
                "display",
                Status::Unavailable,
                "No graphical display available for Attendo.",
            ),
            (
                "renderer:crashed",
                Status::Renderer,
                "WebKit crashed (check GPU or sandbox). Try again.",
            ),
            (
                "renderer:memory",
                Status::Renderer,
                "WebKit ran out of memory. Try again.",
            ),
            (
                "blocked:captive.portal",
                Status::Blocked,
                "Blocked unexpected redirect (captive.portal).",
            ),
            (
                "format:empty",
                Status::Format,
                "No attendance periods found on profile.",
            ),
            (
                "format:counted",
                Status::Format,
                "Profile reported over 7 counted days.",
            ),
            (
                "format:size",
                Status::Format,
                "Profile response exceeded size limit.",
            ),
            (
                "format:decode",
                Status::Format,
                "Profile response was not valid UTF-8.",
            ),
        ] {
            let err = parse_helper_output(&dir, token, None).unwrap_err();
            assert_eq!(err.status, expected_status);
            let v = View {
                status: err.status,
                detail: err.detail,
                ..Default::default()
            };
            assert_eq!(v.message(), expected_msg);
        }
        // Hostile or overly long detail tokens are dropped instead of echoed.
        for bad in [
            "blocked:https://evil.example/path?cookie=secret",
            "blocked:host with spaces",
            "blocked:evil\nline",
            &format!("blocked:{}", "a".repeat(65)),
        ] {
            let err = parse_helper_output(&dir, bad, None).unwrap_err();
            assert_eq!(err.status, Status::Blocked);
            assert!(err.detail.is_none());
            let v = View {
                status: err.status,
                detail: err.detail,
                ..Default::default()
            };
            assert_eq!(v.message(), "Blocked unexpected redirect. Try again.");
        }
    }

    #[test]
    fn expired_session_requests_new_sign_in() {
        let mut v = View::default();
        assert_eq!(v.command(), Command::SignIn);
        v.linked = true;
        v.status = Status::Ready;
        assert_eq!(v.command(), Command::Refresh);
        v.status = Status::Login;
        assert_eq!(v.command(), Command::SignIn);
        assert_eq!(v.message(), "Session expired. Sign in again.");
        v.status = Status::Refreshing;
        assert!(v.busy());
    }

    #[test]
    fn an_expired_session_keeps_the_saved_hours() {
        use sauron::{
            cli::Tab,
            config::{AppPaths, Config},
        };
        let home = std::env::temp_dir().join(format!("sauron-expired-{}", std::process::id()));
        let paths = AppPaths::from_home(home.clone());
        let folder = paths.data_dir.join("attendo-webkit");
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
        let folder = paths.data_dir.join("attendo-webkit");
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
