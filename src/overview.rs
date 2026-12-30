//! Hearing GNOME's overview open and close, however that's done: the Super
//! key, Activities, the dock's button, a hot corner or a gesture. The app
//! list is a page of it, so it counts as open there too. GNOME hides every
//! window meanwhile: the island is then drawn above it instead
//! (`desktop_clock/x11/above.rs`), and Eyes Comfort dims the screen another
//! way (`eye_comfort/gamma.rs`). A thread listens to GNOME Shell on the
//! session bus and wakes whoever started it at once.
use futures_util::{
    future::{select, Either},
    stream::select_all,
    StreamExt,
};
use std::{
    collections::HashMap,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    pin::pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::Notify;
use zbus::zvariant::Value;

const SHELL: &str = "org.gnome.Shell";
const SHELL_PATH: &str = "/org/gnome/Shell";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const ACTIVE: &str = "OverviewActive";
/// The overview opening and closing, the screen locking, and GNOME Shell
/// going away or coming back.
const RULES: [&str; 3] = [
    "type='signal',sender='org.gnome.Shell',path='/org/gnome/Shell',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged'",
    "type='signal',path='/org/gnome/ScreenSaver',interface='org.gnome.ScreenSaver',member='ActiveChanged'",
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.gnome.Shell'",
];
/// How long setting it up may take: a bus that never answers must not keep
/// the thread.
const SETUP_LIMIT: Duration = Duration::from_secs(5);
/// How long until it's tried again.
const AGAIN: Duration = Duration::from_secs(10);

/// What was heard last.
#[derive(Default)]
struct State {
    open: AtomicBool,
    locked: AtomicBool,
}

/// Something GNOME said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Open(bool),
    Locked(bool),
    /// GNOME Shell went away, or came back: its overview is closed.
    Restarted,
}

impl State {
    fn hear(&self, said: Said) {
        match said {
            Said::Open(open) => self.open.store(open, Ordering::Relaxed),
            Said::Locked(locked) => self.locked.store(locked, Ordering::Relaxed),
            Said::Restarted => {
                self.open.store(false, Ordering::Relaxed);
                self.locked.store(false, Ordering::Relaxed);
            }
        }
    }
    /// Never over a locked screen, whatever the overview says.
    fn open(&self) -> bool {
        self.open.load(Ordering::Relaxed) && !self.locked.load(Ordering::Relaxed)
    }
}

/// The thread listening; dropping it tells it to stop.
pub struct Overview {
    state: Arc<State>,
    woken: UnixStream,
    /// The end the thread writes to, kept here too: were it closed when the
    /// thread ends (no bus, or it went), `woken` would be readable for good
    /// and the island would never sleep again.
    _wake: Arc<UnixStream>,
    stop: Arc<Notify>,
}

impl Overview {
    /// Never listens in tests: they must not follow the desktop.
    pub fn start() -> std::io::Result<Self> {
        let (woken, wake) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        wake.set_nonblocking(true)?;
        let (state, stop) = (Arc::new(State::default()), Arc::new(Notify::new()));
        let wake = Arc::new(wake);
        if !cfg!(test) {
            let (state, stop, wake) = (state.clone(), stop.clone(), wake.clone());
            std::thread::Builder::new()
                .name("overview-watch".into())
                .spawn(move || {
                    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    else {
                        return;
                    };
                    rt.block_on(async {
                        let work = pin!(async {
                            loop {
                                listen(&state, &wake).await;
                                // The bus went, or never answered: nothing
                                // would say it closed. Heard again soon.
                                state.hear(Said::Restarted);
                                let _ = (&*wake).write(&[1]);
                                tokio::time::sleep(AGAIN).await;
                            }
                        });
                        let _: Either<_, ((), _)> = select(pin!(stop.notified()), work).await;
                    });
                    rt.shutdown_background();
                })?;
        }
        Ok(Self {
            state,
            woken,
            _wake: wake,
            stop,
        })
    }

    /// Whether the overview is open now, on an unlocked screen.
    pub fn open(&self) -> bool {
        while matches!((&self.woken).read(&mut [0; 64]), Ok(n) if n > 0) {}
        self.state.open()
    }

    /// Whether the screen is locked: nothing may show over it.
    pub fn locked(&self) -> bool {
        self.state.locked.load(Ordering::Relaxed)
    }

    /// Readable once something changed since [`Overview::open`].
    pub fn fd(&self) -> RawFd {
        self.woken.as_raw_fd()
    }
}

impl Drop for Overview {
    fn drop(&mut self) {
        self.stop.notify_one();
    }
}

async fn listen(state: &State, mut wake: &UnixStream) {
    let setup = async {
        let bus = zbus::Connection::session().await.ok()?;
        let mut heard = Vec::new();
        for rule in RULES {
            let rule = zbus::MatchRule::try_from(rule).ok()?;
            let stream = zbus::MessageStream::for_match_rule(rule, &bus, Some(16)).await;
            heard.push(stream.ok()?);
        }
        // Open already? Asked once it listens, so no change is missed.
        let now = bus
            .call_method(
                Some(SHELL),
                SHELL_PATH,
                Some(PROPERTIES),
                "Get",
                &(SHELL, ACTIVE),
            )
            .await;
        if let Ok(reply) = now {
            if let Ok(Value::Bool(open)) = reply.body().deserialize::<Value>() {
                state.hear(Said::Open(open));
            }
        }
        Some((bus, select_all(heard)))
    };
    let Ok(Some((_bus, mut heard))) = tokio::time::timeout(SETUP_LIMIT, setup).await else {
        return;
    };
    let _ = wake.write(&[1]);
    while let Some(msg) = heard.next().await {
        if let Some(said) = msg.ok().as_ref().and_then(said) {
            state.hear(said);
            // Full: it's being woken already.
            let _ = wake.write(&[1]);
        }
    }
}

/// What a signal says, if it's about any of it.
fn said(msg: &zbus::Message) -> Option<Said> {
    let head = msg.header();
    let body = msg.body();
    match head.member()?.as_str() {
        "PropertiesChanged" => {
            let (of, changed, _gone): (&str, HashMap<&str, Value>, Vec<&str>) =
                body.deserialize().ok()?;
            match changed.get(ACTIVE) {
                Some(Value::Bool(open)) if of == SHELL => Some(Said::Open(*open)),
                _ => None,
            }
        }
        "ActiveChanged" => Some(Said::Locked(body.deserialize().ok()?)),
        "NameOwnerChanged" => Some(Said::Restarted),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal<B: serde::Serialize + zbus::zvariant::DynamicType>(
        path: &str,
        (interface, member): (&str, &str),
        body: &B,
    ) -> Option<Said> {
        let msg = zbus::Message::signal(path, interface, member)
            .unwrap()
            .build(body)
            .unwrap();
        said(&msg)
    }

    #[test]
    fn the_overview_is_heard_opening_and_closing() {
        let changed = |of: &str, name: &str, on: bool| {
            let values = HashMap::from([(name, Value::Bool(on))]);
            signal(
                SHELL_PATH,
                (PROPERTIES, "PropertiesChanged"),
                &(of, values, Vec::<&str>::new()),
            )
        };
        assert_eq!(changed(SHELL, ACTIVE, true), Some(Said::Open(true)));
        assert_eq!(changed(SHELL, ACTIVE, false), Some(Said::Open(false)));
        assert_eq!(changed(SHELL, "Other", true), None);
        assert_eq!(changed("org.other", ACTIVE, true), None);
        let lock = ("org.gnome.ScreenSaver", "ActiveChanged");
        assert_eq!(
            signal("/org/gnome/ScreenSaver", lock, &true),
            Some(Said::Locked(true))
        );
        for rule in RULES {
            assert!(zbus::MatchRule::try_from(rule).is_ok(), "{rule}");
        }
    }

    /// The island waits on it: were it readable for good once nothing
    /// listens (no bus, or it went), the island would never sleep again.
    #[test]
    fn with_no_one_listening_it_stays_quiet() {
        let readable = |o: &Overview| {
            let mut fd = libc::pollfd {
                fd: o.fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: the descriptor stays open for this poll.
            unsafe { libc::poll(&mut fd, 1, 0) > 0 }
        };
        // In tests it never listens, as when there's no bus.
        let overview = Overview::start().unwrap();
        assert!(!overview.open());
        assert!(!readable(&overview), "nothing changed");
        // Woken, it's heard once.
        (&*overview._wake).write_all(&[1]).unwrap();
        assert!(readable(&overview));
        assert!(!overview.open());
        assert!(!readable(&overview), "heard already");
    }

    #[test]
    fn it_never_counts_as_open_on_a_locked_screen_or_after_a_restart() {
        let state = State::default();
        assert!(!state.open());
        state.hear(Said::Open(true));
        assert!(state.open());
        state.hear(Said::Locked(true));
        assert!(!state.open());
        state.hear(Said::Locked(false));
        assert!(state.open());
        state.hear(Said::Restarted);
        assert!(!state.open());
    }
}
