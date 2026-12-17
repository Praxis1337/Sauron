//! Which session Log time follows and whether it's locked, decided from
//! fake answers by logind, `loginctl`, GNOME and the campus seat file.

use super::{
    logind::{
        ask_logind, parse_list_sessions, parse_show_session, props_from_dbus, runtime, Asks,
        CallError, Failed, LastAnswer, Link, Listed, LogindBus, LogindInfo, Props, Resolver,
        ScreenSaver, ScreenSaverBus, LOGIND_WAIT_MOST, SCREENSAVER_RETRY,
    },
    seat::{probe_with, Seat42State},
    Source,
};
use std::{
    collections::HashMap,
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;
use zbus::zvariant::{ObjectPath, OwnedValue, Structure, Value};

const UID: u32 = 1000;

/// logind as a test describes it, counting the questions it's asked.
#[derive(Default)]
struct FakeLogind {
    listed: Vec<Listed>,
    props: HashMap<String, Props>,
    /// Every question fails this way.
    fail: Option<Failed>,
    lists: usize,
    shows: usize,
}

impl FakeLogind {
    fn with(mut self, id: &str, props: Props) -> Self {
        let path = format!("/org/freedesktop/login1/session/{id}");
        self.listed.push(Listed {
            id: id.into(),
            uid: props.uid.unwrap_or(UID),
            path: path.clone(),
        });
        self.props.insert(path, props);
        self
    }

    fn path(id: &str) -> String {
        format!("/org/freedesktop/login1/session/{id}")
    }
}

impl LogindBus for FakeLogind {
    fn sessions(&mut self) -> Result<Vec<Listed>, Failed> {
        self.lists += 1;
        match self.fail {
            Some(f) => Err(f),
            None => Ok(self.listed.clone()),
        }
    }

    fn session(&mut self, path: &str) -> Result<Option<Props>, Failed> {
        self.shows += 1;
        match self.fail {
            Some(f) => Err(f),
            None => Ok(self.props.get(path).cloned()),
        }
    }
}

/// A local graphical session of this user.
fn graphical(active: bool) -> Props {
    Props {
        uid: Some(UID),
        state: if active { "active" } else { "online" }.into(),
        class: "user".into(),
        kind: "x11".into(),
        active,
        display: ":0".into(),
        ..Props::default()
    }
}

fn found(bus: &mut FakeLogind) -> Option<String> {
    Resolver::default().query(bus, UID).unwrap().map(|i| i.id)
}

#[test]
fn the_first_active_session_of_this_user_is_followed() {
    let mut bus = FakeLogind::default()
        .with("c1", graphical(false))
        .with("c2", graphical(true))
        .with("c3", graphical(true));
    assert_eq!(found(&mut bus).as_deref(), Some("c2"));
}

#[test]
fn with_none_active_the_first_that_qualifies_is_followed() {
    let mut bus = FakeLogind::default()
        .with("c1", graphical(false))
        .with("c2", graphical(false));
    assert_eq!(found(&mut bus).as_deref(), Some("c1"));
}

#[test]
fn sessions_that_do_not_qualify_are_skipped() {
    let other_user = Props {
        uid: Some(UID + 1),
        ..graphical(true)
    };
    let remote = Props {
        remote: true,
        ..graphical(true)
    };
    let closing = Props {
        state: "closing".into(),
        active: false,
        ..graphical(true)
    };
    let greeter = Props {
        class: "greeter".into(),
        ..graphical(true)
    };
    let text = Props {
        kind: "tty".into(),
        ..graphical(true)
    };
    let mut listed_as_ours = FakeLogind::default().with("c0", other_user.clone());
    listed_as_ours.listed[0].uid = UID;
    for skipped in [remote, closing, greeter, text] {
        let mut bus = FakeLogind::default().with("c1", skipped);
        assert_eq!(found(&mut bus), None);
    }
    assert_eq!(found(&mut listed_as_ours), None, "logind's own uid decides");
    // A session of no stated type and the `user-early` class still count.
    let untyped = Props {
        kind: String::new(),
        class: "user-early".into(),
        ..graphical(true)
    };
    let mut bus = FakeLogind::default().with("c1", untyped);
    assert_eq!(found(&mut bus).as_deref(), Some("c1"));
    // Another user's sessions aren't even asked about.
    let mut bus = FakeLogind::default()
        .with("c9", other_user)
        .with("c1", graphical(true));
    assert_eq!(found(&mut bus).as_deref(), Some("c1"));
    assert_eq!(bus.shows, 1);
}

#[test]
fn the_session_found_is_asked_alone_on_the_next_polls() {
    let mut bus = FakeLogind::default()
        .with("c1", graphical(false))
        .with("c2", graphical(true));
    let mut resolver = Resolver::default();
    assert_eq!(resolver.query(&mut bus, UID).unwrap().unwrap().id, "c2");
    let (lists, shows) = (bus.lists, bus.shows);
    for _ in 0..5 {
        assert_eq!(resolver.query(&mut bus, UID).unwrap().unwrap().id, "c2");
    }
    assert_eq!(bus.lists, lists, "no listing while it's still there");
    assert_eq!(bus.shows, shows + 5, "one question a poll");
}

#[test]
fn a_followed_session_that_goes_or_is_no_longer_active_is_looked_for_again() {
    let mut bus = FakeLogind::default()
        .with("c1", graphical(true))
        .with("c2", graphical(false));
    let mut resolver = Resolver::default();
    assert_eq!(resolver.query(&mut bus, UID).unwrap().unwrap().id, "c1");

    // A switch: c2 becomes the active one.
    bus.props.insert(FakeLogind::path("c1"), graphical(false));
    bus.props.insert(FakeLogind::path("c2"), graphical(true));
    assert_eq!(resolver.query(&mut bus, UID).unwrap().unwrap().id, "c2");

    // c2 is gone: the first one that qualifies stands in.
    bus.props.remove(&FakeLogind::path("c2"));
    bus.listed.retain(|l| l.id != "c2");
    let lists = bus.lists;
    assert_eq!(resolver.query(&mut bus, UID).unwrap().unwrap().id, "c1");
    assert_eq!(bus.lists, lists + 1);
}

#[test]
fn the_followed_sessions_lock_and_start_are_read_each_poll() {
    let mut bus = FakeLogind::default().with("c1", graphical(true));
    let mut resolver = Resolver::default();
    let first = resolver.query(&mut bus, UID).unwrap().unwrap();
    assert!(!first.locked_hint);
    assert_eq!(first.tty, ":0");
    let locked = Props {
        locked_hint: true,
        tty: "tty2".into(),
        ..graphical(true)
    };
    bus.props.insert(FakeLogind::path("c1"), locked);
    let next = resolver.query(&mut bus, UID).unwrap().unwrap();
    assert!(next.locked_hint);
    assert_eq!(next.tty, "tty2", "the TTY before the display");
    assert_eq!(next.login_at, None, "no start time known");
}

/// `loginctl`, faked: a borrowed fake, so the test can count its runs.
impl LogindBus for &mut FakeLogind {
    fn sessions(&mut self) -> Result<Vec<Listed>, Failed> {
        (**self).sessions()
    }
    fn session(&mut self, path: &str) -> Result<Option<Props>, Failed> {
        (**self).session(path)
    }
}

#[test]
fn loginctl_is_asked_only_when_the_bus_cannot_be() {
    let mut loginctl = FakeLogind::default().with("c4", graphical(true));

    let mut working = FakeLogind::default().with("c1", graphical(true));
    let asked = ask_logind(
        &mut Resolver::default(),
        &mut working,
        || &mut loginctl,
        UID,
    );
    assert_eq!(asked.unwrap().unwrap().id, "c1");
    assert_eq!(loginctl.lists, 0);

    let mut no_bus = FakeLogind {
        fail: Some(Failed::Unavailable),
        ..FakeLogind::default()
    };
    let asked = ask_logind(&mut Resolver::default(), &mut no_bus, || &mut loginctl, UID);
    assert_eq!(asked.unwrap().unwrap().id, "c4");
    assert_eq!(loginctl.lists, 1);

    // A stalled bus would stall `loginctl` too: it isn't run.
    let mut stalled = FakeLogind {
        fail: Some(Failed::Late),
        ..FakeLogind::default()
    };
    let asked = ask_logind(
        &mut Resolver::default(),
        &mut stalled,
        || &mut loginctl,
        UID,
    );
    assert_eq!(asked, Err(Failed::Late));
    assert_eq!(loginctl.lists, 1);
}

fn info(id: &str) -> LogindInfo {
    LogindInfo {
        id: id.into(),
        tty: ":0".into(),
        login_at: Some(1_000),
        locked_hint: false,
    }
}

#[test]
fn an_answer_too_late_keeps_the_last_one() {
    let mut last = LastAnswer::default();
    assert_eq!(last.settle(Err(Failed::Late)), None, "nothing known yet");
    assert_eq!(last.settle(Ok(Some(info("c5")))), Some(info("c5")));
    assert_eq!(last.settle(Err(Failed::Late)), Some(info("c5")));
    // logind saying there's no session is an answer.
    assert_eq!(last.settle(Ok(None)), None);
    assert_eq!(last.settle(Err(Failed::Late)), None);
}

#[test]
fn polls_after_late_ones_wait_longer_up_to_a_limit() {
    let mut last = LastAnswer::default();
    let two = Duration::from_secs(2);
    assert_eq!(last.wait(), two);
    let mut waits = Vec::new();
    for _ in 0..5 {
        last.settle(Err(Failed::Late));
        waits.push(last.wait().as_secs());
    }
    assert_eq!(waits, [4, 8, 8, 8, 8]);
    assert_eq!(LOGIND_WAIT_MOST, Duration::from_secs(8));
    // An answer, even "no session", brings it back to two seconds.
    last.settle(Ok(None));
    assert_eq!(last.wait(), two);
    // So does logind being out of reach: that's not slowness.
    last.settle(Err(Failed::Late));
    last.settle(Err(Failed::Unavailable));
    assert_eq!(last.wait(), two);
}

/// GNOME's screensaver, faked: its answer and how often it's asked.
struct FakeScreenSaver {
    answer: Result<bool, Failed>,
    asked: usize,
}

impl ScreenSaverBus for FakeScreenSaver {
    fn active(&mut self) -> Result<bool, Failed> {
        self.asked += 1;
        self.answer
    }
}

#[test]
fn a_screensaver_that_fails_is_left_alone_for_a_while() {
    let mut bus = FakeScreenSaver {
        answer: Err(Failed::Unavailable),
        asked: 0,
    };
    let mut saver = ScreenSaver::default();
    let t0 = Instant::now();
    assert_eq!(saver.locked(&mut bus, t0), None);
    // Every two seconds for almost five minutes: not asked once.
    let mut t = t0;
    while t + Duration::from_secs(2) < t0 + SCREENSAVER_RETRY {
        t += Duration::from_secs(2);
        assert_eq!(saver.locked(&mut bus, t), None);
    }
    assert_eq!(bus.asked, 1);

    // Then asked again; once it answers, it's asked every poll.
    bus.answer = Ok(true);
    let later = t0 + SCREENSAVER_RETRY;
    assert_eq!(saver.locked(&mut bus, later), Some(true));
    bus.answer = Ok(false);
    let next = later + Duration::from_secs(2);
    assert_eq!(saver.locked(&mut bus, next), Some(false));
    assert_eq!(bus.asked, 3);
}

/// The watcher's questions, answered by the test.
#[derive(Default)]
struct FakeAsks {
    logind: Option<LogindInfo>,
    screensaver: Option<bool>,
    screensaver_asked: usize,
}

impl Asks for FakeAsks {
    fn logind(&mut self, _uid: u32) -> Option<LogindInfo> {
        self.logind.clone()
    }
    fn screensaver_locked(&mut self) -> Option<bool> {
        self.screensaver_asked += 1;
        self.screensaver
    }
}

fn seat(session: &str, uid: u32, locked: bool) -> Seat42State {
    Seat42State {
        session: session.into(),
        username: "user".into(),
        uid,
        display: ":0".into(),
        locked,
        intervals: vec![(1_000, Some(1_100)), (1_200, None)],
    }
}

const NO_WTMP: &str = "/nonexistent/sauron-test/wtmp";

#[test]
fn the_campus_seat_file_comes_first_when_it_is_this_session() {
    let mut asks = FakeAsks {
        logind: Some(info("c5")),
        ..FakeAsks::default()
    };
    let probe = probe_with(
        &mut asks,
        || Some(seat("c5", UID, true)),
        Path::new(NO_WTMP),
        UID,
        "user",
        9,
    );
    assert_eq!(probe.source, Source::Campus42Lock);
    assert_eq!(probe.session, "c5");
    assert!(probe.locked);
    assert_eq!(probe.intervals.len(), 2);
    assert_eq!((probe.login_at, probe.login_known), (1_000, true));
    assert_eq!(asks.screensaver_asked, 0);
}

#[test]
fn a_seat_file_from_an_older_session_gives_way_to_logind() {
    let mut asks = FakeAsks {
        logind: Some(info("c5")),
        screensaver: Some(true),
        ..FakeAsks::default()
    };
    for stale in [seat("c3", UID, false), seat("c5", UID + 1, false)] {
        let probe = probe_with(
            &mut asks,
            || Some(stale),
            Path::new(NO_WTMP),
            UID,
            "user",
            9,
        );
        assert_eq!(probe.source, Source::LogindDbus);
        assert_eq!(probe.session, "c5");
        assert!(probe.locked, "GNOME's screensaver says locked");
        assert!(probe.intervals.is_empty());
    }
    assert_eq!(asks.screensaver_asked, 2);
}

#[test]
fn loginds_lock_hint_is_trusted_before_gnomes_screensaver() {
    let mut asks = FakeAsks {
        logind: Some(LogindInfo {
            locked_hint: true,
            ..info("c5")
        }),
        screensaver: Some(false),
        ..FakeAsks::default()
    };
    let probe = probe_with(&mut asks, || None, Path::new(NO_WTMP), UID, "user", 9);
    assert!(probe.locked);
    assert_eq!(
        asks.screensaver_asked, 0,
        "not asked when the hint says locked"
    );

    // A screensaver that can't answer counts as unlocked.
    asks.logind = Some(info("c5"));
    asks.screensaver = None;
    let probe = probe_with(&mut asks, || None, Path::new(NO_WTMP), UID, "user", 9);
    assert!(!probe.locked);
    assert_eq!(asks.screensaver_asked, 1);
}

#[test]
fn without_logind_any_seat_file_of_this_user_counts_else_the_screensaver() {
    let mut asks = FakeAsks {
        screensaver: Some(true),
        ..FakeAsks::default()
    };
    let probe = probe_with(
        &mut asks,
        || Some(seat("c3", UID, false)),
        Path::new(NO_WTMP),
        UID,
        "user",
        9,
    );
    assert_eq!(
        (probe.source, probe.session.as_str()),
        (Source::Campus42Lock, "c3")
    );
    assert_eq!(probe.tty, ":0", "the seat file's display");

    let probe = probe_with(&mut asks, || None, Path::new(NO_WTMP), UID, "user", 9);
    assert_eq!(probe.source, Source::Heartbeat);
    assert_eq!(probe.session, format!("pid{}", std::process::id()));
    assert!(probe.locked);
    assert_eq!((probe.login_at, probe.login_known), (9, false));
}

#[test]
fn without_loginds_start_time_wtmp_gives_the_login() {
    let dir = std::env::temp_dir().join(format!("sauron-logind-wtmp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wtmp = dir.join("wtmp");
    let mut login = [0u8; 384];
    login[..2].copy_from_slice(&7i16.to_le_bytes());
    login[44..48].copy_from_slice(b"user");
    login[76..78].copy_from_slice(b":0");
    login[340..344].copy_from_slice(&5_000i32.to_le_bytes());
    std::fs::write(&wtmp, login).unwrap();

    let mut asks = FakeAsks {
        logind: Some(LogindInfo {
            login_at: None,
            ..info("c5")
        }),
        ..FakeAsks::default()
    };
    let probe = probe_with(&mut asks, || None, &wtmp, UID, "user", 9);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((probe.login_at, probe.login_known), (5_000, true));
}

#[test]
fn loginctl_output_is_read_as_before() {
    let listed = parse_list_sessions(
        "    c5 1000 user seat0 \n  c7 1001 other seat0 tty2\n broken\n 12 x y\n",
    );
    let ids: Vec<_> = listed.iter().map(|l| (l.id.as_str(), l.uid)).collect();
    assert_eq!(ids, [("c5", 1000), ("c7", 1001)]);
    assert_eq!(listed[0].path, "c5", "loginctl is given the id");

    let props = parse_show_session(
        "Id=c5\nUser=1000\nRemote=no\nClass=user\nType=x11\nState=active\nActive=yes\n\
         TTY=\nDisplay=:0\nLockedHint=yes\nTimestampMonotonic=123456\n",
    );
    assert_eq!(
        props,
        Props {
            uid: Some(1000),
            remote: false,
            state: "active".into(),
            class: "user".into(),
            kind: "x11".into(),
            active: true,
            tty: String::new(),
            display: ":0".into(),
            locked_hint: true,
            since_boot: 123_456,
        }
    );
}

fn owned(v: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(v).unwrap()
}

#[test]
fn loginds_properties_are_read_like_loginctls() {
    let user = ObjectPath::try_from("/org/freedesktop/login1/user/_1000").unwrap();
    let values: HashMap<String, OwnedValue> = [
        ("Id", owned(Value::from("c5"))),
        ("User", owned(Value::from(Structure::from((1000u32, user))))),
        ("Remote", owned(Value::from(false))),
        ("Class", owned(Value::from("user"))),
        ("Type", owned(Value::from("x11"))),
        ("State", owned(Value::from("active"))),
        ("Active", owned(Value::from(true))),
        ("TTY", owned(Value::from(""))),
        ("Display", owned(Value::from(":0"))),
        ("LockedHint", owned(Value::from(true))),
        ("TimestampMonotonic", owned(Value::from(123_456u64))),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let from_loginctl = parse_show_session(
        "User=1000\nRemote=no\nClass=user\nType=x11\nState=active\nActive=yes\n\
         TTY=\nDisplay=:0\nLockedHint=yes\nTimestampMonotonic=123456\n",
    );
    assert_eq!(props_from_dbus(&values), from_loginctl);
    // Missing or odd values read as "no" and "unknown".
    assert_eq!(props_from_dbus(&HashMap::new()), Props::default());
}

/// A connection being made, as a test describes it.
type Making = Pin<Box<dyn Future<Output = Result<usize, Failed>> + Send>>;

/// Connecting that takes `takes`, then gives the connection's number (1
/// for the first one made) or fails. `made` counts the connections begun.
fn connector(made: &Arc<AtomicUsize>, takes: Duration, works: bool) -> impl FnOnce() -> Making {
    let made = Arc::clone(made);
    move || {
        let number = made.fetch_add(1, SeqCst) + 1;
        Box::pin(async move {
            tokio::time::sleep(takes).await;
            if works {
                Ok(number)
            } else {
                Err(Failed::Unavailable)
            }
        })
    }
}

/// A question every connection answers at once: which connection it is.
async fn which(bus: usize) -> Result<usize, CallError> {
    Ok(bus)
}

const POLL_WAIT: Duration = Duration::from_millis(40);

/// Which connection answers, connecting at once if there's none.
fn ask_which(link: &mut Link<usize>, runtime: &Runtime, made: &Arc<AtomicUsize>) -> Option<usize> {
    let quick = connector(made, Duration::ZERO, true);
    link.ask(runtime, POLL_WAIT, quick, which).ok()
}

#[test]
fn connecting_slower_than_a_poll_carries_on_at_the_next() {
    // A bus deep in swap: connecting takes three polls' time. Starting
    // again at each poll, it would never be connected.
    let runtime = runtime().unwrap();
    let made = Arc::new(AtomicUsize::new(0));
    let mut link = Link::default();
    let mut answers = Vec::new();
    while answers.len() < 20 && !matches!(answers.last(), Some(Ok(_))) {
        let slow = connector(&made, POLL_WAIT * 3, true);
        answers.push(link.ask(&runtime, POLL_WAIT, slow, which));
    }
    assert!(matches!(answers[0], Err(CallError::Failed(Failed::Late))));
    assert!(matches!(answers.last(), Some(Ok(1))), "{answers:?}");
    assert_eq!(made.load(SeqCst), 1, "connecting began once");
}

#[test]
fn a_late_answer_keeps_the_connection() {
    let runtime = runtime().unwrap();
    let made = Arc::new(AtomicUsize::new(0));
    let mut link = Link::default();
    let quick = || connector(&made, Duration::ZERO, true);
    assert_eq!(ask_which(&mut link, &runtime, &made), Some(1));

    let stalled = |_| std::future::pending::<Result<usize, CallError>>();
    let late = link.ask(&runtime, POLL_WAIT, quick(), stalled);
    assert!(matches!(late, Err(CallError::Failed(Failed::Late))));
    // The next poll asks over the same connection.
    assert_eq!(ask_which(&mut link, &runtime, &made), Some(1));
    assert_eq!(made.load(SeqCst), 1);
}

#[test]
fn only_a_broken_connection_is_made_again() {
    let runtime = runtime().unwrap();
    let made = Arc::new(AtomicUsize::new(0));
    let mut link = Link::default();
    let quick = || connector(&made, Duration::ZERO, true);

    // The service answering with an error leaves the connection as it is.
    let refused = |_| async { Err::<usize, _>(CallError::Reply("org.example.Refused".into())) };
    let asked = link.ask(&runtime, POLL_WAIT, quick(), refused);
    assert!(matches!(asked, Err(CallError::Reply(_))));
    assert_eq!(ask_which(&mut link, &runtime, &made), Some(1));

    // A broken one is let go and made again at the next question.
    let broken = |_| async { Err::<usize, _>(CallError::Failed(Failed::Unavailable)) };
    let asked = link.ask(&runtime, POLL_WAIT, quick(), broken);
    assert!(matches!(asked, Err(CallError::Failed(Failed::Unavailable))));
    assert_eq!(ask_which(&mut link, &runtime, &made), Some(2));

    // So is one that couldn't be made.
    let mut link = Link::default();
    let failing = connector(&made, Duration::ZERO, false);
    let asked = link.ask(&runtime, POLL_WAIT, failing, which);
    assert!(matches!(asked, Err(CallError::Failed(Failed::Unavailable))));
    assert_eq!(ask_which(&mut link, &runtime, &made), Some(4));
}
