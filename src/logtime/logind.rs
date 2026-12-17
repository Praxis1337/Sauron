//! Which logind session is this desktop, and is its screen locked: asked
//! over D-Bus from the Log time watcher thread, every two seconds.
//!
//! The session's object path is found once; each poll then reads its
//! properties in one call. It's looked for again only when that session is
//! gone or no longer the active one. `loginctl` stays as the fallback when
//! the system bus can't be asked. Every question has a time limit, so a bus
//! that stalls while the session ends can't hold the watcher, or the logout
//! flush that waits for its first probe, for long. A bus that is only slow
//! keeps its connection, and connecting to it carries on from one poll to
//! the next, so once connected each poll is a single question again.

use super::seat::{monotonic_usec_to_epoch, sanitize_token};
use std::{
    collections::HashMap,
    future::Future,
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};

/// How long asking logind may take in one poll, any connecting included
/// (which, when it doesn't finish in time, the next poll carries on).
const LOGIND_WAIT: Duration = Duration::from_secs(2);

/// The most one poll waits for logind, after several late ones in a row.
pub(super) const LOGIND_WAIT_MOST: Duration = Duration::from_secs(8);

/// How long GNOME's screensaver may take to answer. gnome-shell answers it,
/// and it's going away at logout.
const SCREENSAVER_WAIT: Duration = Duration::from_secs(2);

/// After GNOME's screensaver fails to answer, how long before asking again.
/// On some desktops it always fails (the service forwards to a shell
/// interface that isn't there); at an early login the shell may not be up
/// yet, so it is asked again now and then.
pub(super) const SCREENSAVER_RETRY: Duration = Duration::from_secs(5 * 60);

const LOGIND: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";

/// Why a question got no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failed {
    /// No answer in time: the bus or the service is stalled.
    Late,
    /// No bus to ask, or the service answered with an error.
    Unavailable,
}

/// A session as logind lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Listed {
    pub id: String,
    pub uid: u32,
    /// Its D-Bus object path (for `loginctl`, its id).
    pub path: String,
}

/// The properties of a session that decide whether Log time follows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Props {
    pub uid: Option<u32>,
    pub remote: bool,
    pub state: String,
    pub class: String,
    pub kind: String,
    pub active: bool,
    pub tty: String,
    pub display: String,
    pub locked_hint: bool,
    /// When it started, microseconds since boot (0 when unknown).
    pub since_boot: u64,
}

/// The session Log time follows, as logind describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogindInfo {
    pub id: String,
    pub tty: String,
    pub login_at: Option<i64>,
    pub locked_hint: bool,
}

/// Something that answers logind's questions: D-Bus, `loginctl`, or a
/// test's fake.
pub(super) trait LogindBus {
    /// All sessions, in logind's order.
    fn sessions(&mut self) -> Result<Vec<Listed>, Failed>;
    /// A session's properties; None when it's gone.
    fn session(&mut self, path: &str) -> Result<Option<Props>, Failed>;
}

/// Something that answers GNOME's `org.gnome.ScreenSaver.GetActive`.
pub(super) trait ScreenSaverBus {
    fn active(&mut self) -> Result<bool, Failed>;
}

/// A session Log time can follow: this user's, local, not closing, of the
/// user class and graphical (or of no stated type).
fn qualifies(props: &Props, uid: u32) -> bool {
    props.uid == Some(uid)
        && !props.remote
        && props.state != "closing"
        && props.class.starts_with("user")
        && (props.kind.is_empty() || matches!(props.kind.as_str(), "x11" | "wayland"))
}

fn is_active(props: &Props) -> bool {
    props.active || props.state == "active"
}

fn info(id: &str, props: &Props) -> LogindInfo {
    let tty = [&props.tty, &props.display]
        .into_iter()
        .find(|s| !s.is_empty())
        .map_or(":0", |s| s.as_str());
    LogindInfo {
        id: sanitize_token(id),
        tty: sanitize_token(tty),
        login_at: (props.since_boot > 0)
            .then(|| monotonic_usec_to_epoch(props.since_boot))
            .flatten(),
        locked_hint: props.locked_hint,
    }
}

/// Finds the session to follow and remembers it, so most polls are a
/// single question about that one session.
#[derive(Default)]
pub(super) struct Resolver {
    followed: Option<Listed>,
}

impl Resolver {
    /// The session to follow: the first active one that qualifies, else the
    /// first that qualifies, in logind's order. The one followed is asked
    /// first and kept while it's still the active one.
    pub(super) fn query(
        &mut self,
        bus: &mut impl LogindBus,
        uid: u32,
    ) -> Result<Option<LogindInfo>, Failed> {
        if let Some(known) = &self.followed {
            if let Some(props) = bus.session(&known.path)? {
                if qualifies(&props, uid) && is_active(&props) {
                    return Ok(Some(info(&known.id, &props)));
                }
            }
            // Gone, or no longer the active one: look again.
            self.followed = None;
        }
        let mut fallback = None;
        for listed in bus.sessions()?.into_iter().filter(|s| s.uid == uid) {
            let Some(props) = bus.session(&listed.path)? else {
                continue;
            };
            if !qualifies(&props, uid) {
                continue;
            }
            if is_active(&props) {
                let found = info(&listed.id, &props);
                self.followed = Some(listed);
                return Ok(Some(found));
            }
            if fallback.is_none() {
                fallback = Some(info(&listed.id, &props));
            }
        }
        Ok(fallback)
    }
}

/// Ask `bus` about the session; when it can't be asked at all, ask
/// `fallback` (`loginctl`) instead, which (as before) finds nothing when it
/// fails. A bus that answers too late isn't asked again through
/// `loginctl`, which would stall on it too: that stays [`Failed::Late`].
pub(super) fn ask_logind<F: LogindBus>(
    resolver: &mut Resolver,
    bus: &mut impl LogindBus,
    fallback: impl FnOnce() -> F,
    uid: u32,
) -> Result<Option<LogindInfo>, Failed> {
    match resolver.query(bus, uid) {
        Err(Failed::Unavailable) => Ok(Resolver::default()
            .query(&mut fallback(), uid)
            .ok()
            .flatten()),
        asked => asked,
    }
}

/// logind's last answer, kept for the polls it answers too late.
#[derive(Default)]
pub(super) struct LastAnswer {
    answer: Option<LogindInfo>,
    late: bool,
    /// Late polls in a row.
    late_polls: u32,
}

impl LastAnswer {
    /// This poll's session: logind's answer, or the last one when it was
    /// too late. `loginctl` used to make the watcher wait for its answer
    /// instead; "no session" would let a stale campus seat file, or a
    /// made-up session, stand in for this one.
    pub(super) fn settle(
        &mut self,
        asked: Result<Option<LogindInfo>, Failed>,
    ) -> Option<LogindInfo> {
        self.late = asked == Err(Failed::Late);
        self.late_polls = if self.late {
            self.late_polls.saturating_add(1)
        } else {
            0
        };
        if let Ok(answer) = asked {
            self.answer = answer;
        }
        self.answer.clone()
    }

    /// How long this poll may wait for logind: [`LOGIND_WAIT`], doubled
    /// after each late poll up to [`LOGIND_WAIT_MOST`]. Finding the session
    /// takes a few questions; on a bus too slow to answer them all in two
    /// seconds they still get answered in the end, as `loginctl`'s were.
    pub(super) fn wait(&self) -> Duration {
        let doubled = LOGIND_WAIT.saturating_mul(1 << self.late_polls.min(4));
        doubled.min(LOGIND_WAIT_MOST)
    }
}

/// GNOME's screensaver, asked only while it answers: after a failure it is
/// left alone for [`SCREENSAVER_RETRY`].
#[derive(Default)]
pub(super) struct ScreenSaver {
    retry_at: Option<Instant>,
}

impl ScreenSaver {
    pub(super) fn locked(&mut self, bus: &mut impl ScreenSaverBus, now: Instant) -> Option<bool> {
        if self.retry_at.is_some_and(|at| now < at) {
            return None;
        }
        match bus.active() {
            Ok(active) => {
                self.retry_at = None;
                Some(active)
            }
            Err(_) => {
                self.retry_at = Some(now + SCREENSAVER_RETRY);
                None
            }
        }
    }
}

/// What the watcher asks each poll: the session logind says is this
/// desktop, and whether GNOME's screensaver is on.
pub trait Asks {
    fn logind(&mut self, uid: u32) -> Option<LogindInfo>;
    fn screensaver_locked(&mut self) -> Option<bool>;
    /// Whether logind's last answer came too late (and an older one, if
    /// any, stood in for it).
    fn logind_late(&self) -> bool {
        false
    }
}

/// The real [`Asks`]: D-Bus, kept connected between polls, and `loginctl`.
#[derive(Default)]
pub struct Prober {
    dbus: Dbus,
    resolver: Resolver,
    last: LastAnswer,
    screensaver: ScreenSaver,
}

impl Asks for Prober {
    fn logind(&mut self, uid: u32) -> Option<LogindInfo> {
        self.dbus.deadline = Some(Instant::now() + self.last.wait());
        let asked = ask_logind(
            &mut self.resolver,
            &mut self.dbus,
            || Loginctl {
                deadline: Instant::now() + LOGIND_WAIT,
            },
            uid,
        );
        self.last.settle(asked)
    }

    fn logind_late(&self) -> bool {
        self.last.late
    }

    fn screensaver_locked(&mut self) -> Option<bool> {
        self.screensaver.locked(&mut self.dbus, Instant::now())
    }
}

/// D-Bus from a thread with no async runtime: a small one of its own, and
/// the connections it opens kept for the next poll.
#[derive(Default)]
struct Dbus {
    runtime: Option<tokio::runtime::Runtime>,
    system: Link<zbus::Connection>,
    session: Link<zbus::Connection>,
    /// When this poll's logind questions must be answered.
    deadline: Option<Instant>,
}

/// Which bus a question goes to.
#[derive(Clone, Copy)]
enum Which {
    System,
    Session,
}

/// The watcher's runtime: one thread, the watcher's own. zbus opens a bus's
/// socket on one of tokio's helper threads; that thread is let go a second
/// later rather than tokio's usual ten.
pub(super) fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_keep_alive(Duration::from_secs(1))
        .build()
}

impl Dbus {
    /// Ask one question within `wait`, connecting first if needed.
    fn call<B>(
        &mut self,
        which: Which,
        wait: Duration,
        (to, path, iface, method): (&str, &str, &str, &str),
        body: &B,
    ) -> Result<zbus::Message, CallError>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        if self.runtime.is_none() {
            let built = runtime().map_err(|_| CallError::Failed(Failed::Unavailable))?;
            self.runtime = Some(built);
        }
        let Self {
            runtime,
            system,
            session,
            ..
        } = self;
        let link = match which {
            Which::System => system,
            Which::Session => session,
        };
        let runtime = runtime.as_ref().expect("made above");
        link.ask(
            runtime,
            wait,
            move || connect(which),
            |bus| async move {
                bus.call_method(Some(to), path, Some(iface), method, body)
                    .await
                    .map_err(CallError::from)
            },
        )
    }

    fn logind_wait(&self) -> Duration {
        self.deadline
            .map_or(LOGIND_WAIT, |d| d.saturating_duration_since(Instant::now()))
    }
}

async fn connect(which: Which) -> Result<zbus::Connection, Failed> {
    let connected = match which {
        Which::System => zbus::Connection::system().await,
        Which::Session => zbus::Connection::session().await,
    };
    connected.map_err(|_| Failed::Unavailable)
}

impl Drop for Dbus {
    fn drop(&mut self) {
        // The connections' tasks belong to the runtime: end them inside it.
        if let Some(runtime) = &self.runtime {
            let _inside = runtime.enter();
            self.system = Link::Closed;
            self.session = Link::Closed;
        }
    }
}

/// One bus connection, kept from one poll to the next. Connecting carries
/// over too: when the bus is slow (a machine deep in swap), connecting and
/// the first questions can take longer than one poll may wait, and starting
/// again at every poll would never get there.
#[derive(Default)]
pub(super) enum Link<C> {
    #[default]
    Closed,
    /// Being made: the runtime works on it whenever a poll asks something.
    Connecting(tokio::task::JoinHandle<Result<C, Failed>>),
    Open(C),
}

impl<C: Clone + Send + 'static> Link<C> {
    /// Ask `question` of the connection within `wait`, first connecting with
    /// `connect` when there's none. Only a connection that broke or couldn't
    /// be made is dropped (the bus may have restarted), to be made again
    /// next time. One that's only slow is kept: its late answer is let go
    /// when it comes, as each answer names the question it's for.
    pub(super) fn ask<T, Made, Answer>(
        &mut self,
        runtime: &tokio::runtime::Runtime,
        wait: Duration,
        connect: impl FnOnce() -> Made,
        question: impl FnOnce(C) -> Answer,
    ) -> Result<T, CallError>
    where
        Made: Future<Output = Result<C, Failed>> + Send + 'static,
        Answer: Future<Output = Result<T, CallError>>,
    {
        if matches!(self, Self::Closed) {
            *self = Self::Connecting(runtime.spawn(connect()));
        }
        let asked = runtime.block_on(within(wait, async {
            let bus = self.open().await?;
            question(bus).await
        }));
        if let Err(CallError::Failed(Failed::Unavailable)) = asked {
            // Inside the runtime: dropping a connection stops its tasks.
            let _inside = runtime.enter();
            *self = Self::Closed;
        }
        asked
    }

    /// The connection, once it's made.
    async fn open(&mut self) -> Result<C, CallError> {
        if let Self::Connecting(making) = self {
            *self = match making.await {
                Ok(Ok(bus)) => Self::Open(bus),
                _ => Self::Closed,
            };
        }
        match self {
            Self::Open(bus) => Ok(bus.clone()),
            _ => Err(CallError::Failed(Failed::Unavailable)),
        }
    }
}

/// `future`, or [`Failed::Late`] once `wait` is up.
async fn within<T>(
    wait: Duration,
    future: impl Future<Output = Result<T, CallError>>,
) -> Result<T, CallError> {
    tokio::time::timeout(wait, future)
        .await
        .unwrap_or(Err(CallError::Failed(Failed::Late)))
}

/// How a D-Bus question went wrong.
#[derive(Debug)]
pub(super) enum CallError {
    /// The service answered with this error.
    Reply(String),
    /// No answer: no bus, a broken connection, or too late.
    Failed(Failed),
}

impl From<zbus::Error> for CallError {
    fn from(e: zbus::Error) -> Self {
        match e {
            zbus::Error::MethodError(name, ..) => Self::Reply(name.to_string()),
            _ => Self::Failed(Failed::Unavailable),
        }
    }
}

impl CallError {
    fn failed(self) -> Failed {
        match self {
            Self::Reply(_) => Failed::Unavailable,
            Self::Failed(f) => f,
        }
    }
}

impl LogindBus for Dbus {
    fn sessions(&mut self) -> Result<Vec<Listed>, Failed> {
        let path = "/org/freedesktop/login1";
        let manager = (
            LOGIND,
            path,
            "org.freedesktop.login1.Manager",
            "ListSessions",
        );
        let reply = self
            .call(Which::System, self.logind_wait(), manager, &())
            .map_err(CallError::failed)?;
        let listed: Vec<(String, u32, String, String, OwnedObjectPath)> = reply
            .body()
            .deserialize()
            .map_err(|_| Failed::Unavailable)?;
        Ok(listed
            .into_iter()
            .map(|(id, uid, _, _, path)| Listed {
                id,
                uid,
                path: path.to_string(),
            })
            .collect())
    }

    fn session(&mut self, path: &str) -> Result<Option<Props>, Failed> {
        let get_all = (LOGIND, path, "org.freedesktop.DBus.Properties", "GetAll");
        let reply = match self.call(Which::System, self.logind_wait(), get_all, &(SESSION,)) {
            Ok(reply) => reply,
            Err(CallError::Reply(name)) if is_gone(&name) => return Ok(None),
            Err(e) => return Err(e.failed()),
        };
        let values: HashMap<String, OwnedValue> = reply
            .body()
            .deserialize()
            .map_err(|_| Failed::Unavailable)?;
        Ok(Some(props_from_dbus(&values)))
    }
}

impl ScreenSaverBus for Dbus {
    fn active(&mut self) -> Result<bool, Failed> {
        let path = "/org/gnome/ScreenSaver";
        let get_active = (
            "org.gnome.ScreenSaver",
            path,
            "org.gnome.ScreenSaver",
            "GetActive",
        );
        let reply = self
            .call(Which::Session, SCREENSAVER_WAIT, get_active, &())
            .map_err(CallError::failed)?;
        reply.body().deserialize().map_err(|_| Failed::Unavailable)
    }
}

/// The error logind's bus gives for a session that's gone.
fn is_gone(error: &str) -> bool {
    matches!(
        error,
        "org.freedesktop.DBus.Error.UnknownObject" | "org.freedesktop.login1.NoSuchSession"
    )
}

/// A session's properties from `Properties.GetAll`.
pub(super) fn props_from_dbus(values: &HashMap<String, OwnedValue>) -> Props {
    let text = |key: &str| {
        values
            .get(key)
            .and_then(|v| <&str>::try_from(v).ok())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let flag = |key: &str| values.get(key).and_then(|v| bool::try_from(v).ok()) == Some(true);
    // `User` is `(uo)`: the uid and the user's object path.
    let uid = values
        .get("User")
        .and_then(|v| <&Structure>::try_from(v).ok())
        .and_then(|s| match s.fields().first() {
            Some(Value::U32(uid)) => Some(*uid),
            _ => None,
        });
    Props {
        uid,
        remote: flag("Remote"),
        state: text("State"),
        class: text("Class"),
        kind: text("Type"),
        active: flag("Active"),
        tty: text("TTY"),
        display: text("Display"),
        locked_hint: flag("LockedHint"),
        since_boot: values
            .get("TimestampMonotonic")
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(0),
    }
}

/// `loginctl`, for when the system bus can't be asked directly. Each run
/// is stopped if it outlasts the poll's time.
struct Loginctl {
    deadline: Instant,
}

impl LogindBus for Loginctl {
    /// As before, a `loginctl` that fails lists nothing.
    fn sessions(&mut self) -> Result<Vec<Listed>, Failed> {
        let text = self
            .run(&["list-sessions", "--no-legend"])
            .unwrap_or_default();
        Ok(parse_list_sessions(&text))
    }

    /// As before, a session `loginctl` can't show is skipped.
    fn session(&mut self, id: &str) -> Result<Option<Props>, Failed> {
        let mut args = vec!["show-session"];
        for key in SHOWN {
            args.extend(["-p", key]);
        }
        args.extend(["--", id]);
        Ok(self.run(&args).map(|text| parse_show_session(&text)))
    }
}

/// The properties `loginctl show-session` is asked for.
const SHOWN: [&str; 11] = [
    "Id",
    "User",
    "Remote",
    "Class",
    "Type",
    "State",
    "Active",
    "TTY",
    "Display",
    "LockedHint",
    "TimestampMonotonic",
];

impl Loginctl {
    fn run(&self, args: &[&str]) -> Option<String> {
        let mut cmd = crate::tools::command("loginctl");
        cmd.args(args);
        output_until(cmd, self.deadline)
    }
}

/// Run `cmd` until `deadline` at most, then stop it: its output when it
/// succeeded. Only for short output, read once the program ends.
pub(super) fn output_until(mut cmd: Command, deadline: Instant) -> Option<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `loginctl list-sessions --no-legend`: the id, then the uid, on each line.
pub(super) fn parse_list_sessions(text: &str) -> Vec<Listed> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next()?;
            let uid = parts.next()?.parse().ok()?;
            Some(Listed {
                id: id.to_string(),
                uid,
                path: id.to_string(),
            })
        })
        .collect()
}

/// `loginctl show-session -p …`: `Key=value` lines.
pub(super) fn parse_show_session(text: &str) -> Props {
    let get = |k: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(name, _)| *name == k)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    Props {
        uid: get("User").parse().ok(),
        remote: get("Remote") == "yes",
        state: get("State").into(),
        class: get("Class").into(),
        kind: get("Type").into(),
        active: get("Active") == "yes",
        tty: get("TTY").into(),
        display: get("Display").into(),
        locked_hint: get("LockedHint") == "yes",
        since_boot: get("TimestampMonotonic").parse().unwrap_or(0),
    }
}
