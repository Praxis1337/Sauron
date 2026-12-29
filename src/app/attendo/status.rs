//! What the Attendo controls show: the commands, the status of the last
//! request, its failure detail, and the button and message text.
use super::Report;
use std::{borrow::Cow, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    SignIn,
    Profile,
    Refresh,
    Disconnect,
}

impl Command {
    /// The mode profile.py is started in for this command.
    pub(super) fn helper_mode(self) -> &'static str {
        match self {
            Command::SignIn => "sign-in",
            Command::Profile => "review",
            Command::Refresh | Command::Disconnect => "refresh",
        }
    }

    /// Whether the helper shows its window and waits for the person.
    pub(super) fn interactive(self) -> bool {
        matches!(self, Command::SignIn | Command::Profile)
    }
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
    pub(super) fn new(status: Status) -> Self {
        Self {
            status,
            detail: None,
        }
    }
    pub(super) fn with_detail(status: Status, detail: &str) -> Self {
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
    /// The last try to read Attendo went wrong.
    pub fn trouble(&self) -> bool {
        matches!(
            self.status,
            Status::Login
                | Status::Blocked
                | Status::Format
                | Status::Offline
                | Status::Unavailable
                | Status::Storage
                | Status::Tls
                | Status::Renderer
                | Status::Timeout
        )
    }
    /// Attendo wants the person to sign in again: nothing comes in until
    /// they do.
    pub fn needs_sign_in(&self) -> bool {
        self.linked && self.status == Status::Login
    }
    /// The hours shown are guessed from an old report, as of `today`: the
    /// session ran out, or the last report is from before yesterday.
    pub fn outdated(&self, today: chrono::NaiveDate) -> bool {
        self.needs_sign_in()
            || self.linked
                && self
                    .report
                    .as_deref()
                    .is_some_and(|r| (today - r.as_of).num_days() > 1)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_from_an_old_report_are_outdated() {
        let report = Report::parse(super::super::report::SAMPLE).unwrap();
        let day = |n| report.as_of + chrono::Duration::days(n);
        let mut v = View {
            linked: true,
            status: Status::Offline,
            report: Some(Arc::new(report.clone())),
            detail: None,
        };
        assert!(!v.outdated(day(0)) && !v.outdated(day(1)));
        assert!(v.outdated(day(2)));
        v.status = Status::Login;
        assert!(v.needs_sign_in() && v.outdated(day(0)));
        v.linked = false;
        assert!(!v.needs_sign_in() && !v.outdated(day(2)));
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
}
