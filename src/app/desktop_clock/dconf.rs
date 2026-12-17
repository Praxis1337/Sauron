//! Hearing GNOME's settings change, so the island reads one again when it
//! changed (and seldom otherwise) instead of asking `gsettings` over and
//! over. GNOME keeps
//! its settings in dconf, whose service says on the session bus which keys
//! each write changed; a thread listens for that.
use futures_util::{
    future::{select, Either},
    StreamExt,
};
use std::{
    future::Future,
    pin::pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::Notify;

/// The signal dconf's service sends after each write: the path written
/// under, the keys changed below it, and the writer's tag.
const NOTIFY_RULE: &str = "type='signal',interface='ca.desrt.dconf.Writer',member='Notify'";

/// How long connecting to the session bus and asking it for dconf's
/// signal may take. A bus that takes the connection but never answers
/// (frozen in swap) must not keep the thread: the island reads the
/// settings now and then instead.
const SETUP_LIMIT: Duration = Duration::from_secs(5);

/// How often a setting is read anyway while the watch listens, in case a
/// change went unheard (a signal dropped, a read of it that failed).
pub(super) const UNHEARD_LOOK: Duration = Duration::from_secs(60);

/// Whether a group of settings changed since the last look.
#[derive(Clone)]
pub(super) struct Changed {
    flag: Arc<AtomicBool>,
    /// The watch is listening: only then does no change mean none.
    live: Arc<AtomicBool>,
}

impl Changed {
    /// Whether the settings changed since the last look (or the watch just
    /// began). None while nothing listens: then the setting must be read
    /// now and then instead.
    pub(super) fn take(&self) -> Option<bool> {
        self.live
            .load(Ordering::Relaxed)
            .then(|| self.flag.swap(false, Ordering::Relaxed))
    }

    /// A watch that always listens, its changes made by hand.
    #[cfg(test)]
    pub(super) fn listening() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            live: Arc::new(AtomicBool::new(true)),
        }
    }

    /// One that never listens.
    pub(super) fn deaf() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            live: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Say they changed.
    pub(super) fn touch(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }
}

/// A thread hearing changes to settings under some paths. Dropping it tells
/// the thread to stop, without waiting for it; it ends at once, whatever
/// it's waiting on.
pub(super) struct Watch {
    /// Told when the watch is dropped.
    stop: Arc<Notify>,
    changed: Vec<Changed>,
}

impl Watch {
    /// Watch the keys whose dconf path starts with each of `prefixes`
    /// ("/org/gnome/desktop/interface/clock-"): one [`Changed`] each, in
    /// order. Never started in tests: they must not listen to the desktop.
    pub(super) fn start(prefixes: &'static [&'static str]) -> Self {
        if cfg!(test) {
            return Self::unstarted(prefixes).0;
        }
        Self::spawn(Bus::Session, SETUP_LIMIT, prefixes).0
    }

    /// One whose thread isn't started, and the flag it sets while it
    /// listens.
    fn unstarted(prefixes: &[&str]) -> (Self, Arc<AtomicBool>) {
        let live = Arc::new(AtomicBool::new(false));
        let changed = prefixes
            .iter()
            .map(|_| Changed {
                flag: Arc::new(AtomicBool::new(false)),
                live: live.clone(),
            })
            .collect();
        let stop = Arc::new(Notify::new());
        (Self { stop, changed }, live)
    }

    /// Listen on `bus`, giving up when it can't be set up within `limit`.
    fn spawn(
        bus: Bus,
        limit: Duration,
        prefixes: &'static [&'static str],
    ) -> (Self, Option<std::thread::JoinHandle<()>>) {
        let (watch, live) = Self::unstarted(prefixes);
        let (told, heard) = (watch.stop.clone(), watch.changed.clone());
        let thread = std::thread::Builder::new()
            .name("settings-watch".into())
            .spawn(move || {
                // However it ends, even by a crash, no one counts on it.
                let _done = Deaf(&live);
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(until_told(
                    &told,
                    listen(&bus, limit, prefixes, &heard, &live),
                ));
                // zbus may leave work behind on a bus that never answered
                // (a connect still waiting): never wait for it.
                rt.shutdown_background();
            })
            .ok();
        (watch, thread)
    }

    /// The changes to the `i`th group of [`Watch::start`]'s.
    pub(super) fn changed(&self, i: usize) -> Changed {
        self.changed.get(i).cloned().unwrap_or_else(Changed::deaf)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Kept for the thread if it isn't waiting on it yet.
        self.stop.notify_one();
    }
}

/// Says the watch stopped listening when dropped, also when its thread
/// unwinds from a crash.
struct Deaf<'a>(&'a AtomicBool);

impl Drop for Deaf<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Do `work`, unless told to stop first.
async fn until_told<T>(stop: &Notify, work: impl Future<Output = T>) -> Option<T> {
    match select(pin!(stop.notified()), pin!(work)).await {
        Either::Left(_) => None,
        Either::Right((done, _)) => Some(done),
    }
}

/// Which bus to listen on: the session's, or in tests one at an address.
enum Bus {
    Session,
    #[cfg(test)]
    At(String),
}

/// Connect to the bus and ask it for dconf's signal. The connection is
/// kept with the stream.
async fn subscribe(bus: &Bus) -> Option<(zbus::Connection, zbus::MessageStream)> {
    let conn = match bus {
        Bus::Session => zbus::Connection::session().await.ok()?,
        #[cfg(test)]
        Bus::At(address) => zbus::connection::Builder::address(address.as_str())
            .ok()?
            .build()
            .await
            .ok()?,
    };
    let rule = zbus::MatchRule::try_from(NOTIFY_RULE).ok()?;
    let stream = zbus::MessageStream::for_match_rule(rule, &conn, Some(64))
        .await
        .ok()?;
    Some((conn, stream))
}

async fn listen(
    bus: &Bus,
    limit: Duration,
    prefixes: &[&str],
    changed: &[Changed],
    live: &AtomicBool,
) {
    let Ok(Some((_conn, mut stream))) = tokio::time::timeout(limit, subscribe(bus)).await else {
        return;
    };
    live.store(true, Ordering::Relaxed);
    // Anything may have changed before it listened.
    changed.iter().for_each(Changed::touch);
    while let Some(msg) = stream.next().await {
        let Ok(msg) = msg else {
            continue;
        };
        let Ok((at, keys, _tag)) = msg.body().deserialize::<(String, Vec<String>, String)>() else {
            continue;
        };
        for (prefix, c) in prefixes.iter().zip(changed) {
            if touches(&at, &keys, prefix) {
                c.touch();
            }
        }
    }
}

/// How many keys of one write are looked at: a reset of everything is one
/// path, not a list.
const KEYS_MOST: usize = 256;

/// Whether a write under `at` of `keys` touches a key starting with
/// `prefix`. Each key is a path below `at`; none (or one empty) means `at`
/// itself, a key, or a folder ending in "/" whose keys all changed.
fn touches(at: &str, keys: &[String], prefix: &str) -> bool {
    let under =
        |path: &str| path.starts_with(prefix) || path.ends_with('/') && prefix.starts_with(path);
    if keys.is_empty() {
        return under(at);
    }
    keys.iter()
        .take(KEYS_MOST)
        .any(|k| under(&format!("{at}{k}")))
        || keys.len() > KEYS_MOST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_touches_the_keys_below_it() {
        let clock = "/org/gnome/desktop/interface/clock-";
        let keys = |k: &[&str]| k.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // One key, said whole.
        assert!(touches(
            "/org/gnome/desktop/interface/clock-format",
            &keys(&[""]),
            clock
        ));
        assert!(touches(
            "/org/gnome/desktop/interface/clock-format",
            &[],
            clock
        ));
        assert!(!touches(
            "/org/gnome/desktop/interface/gtk-theme",
            &[],
            clock
        ));
        // Several below a folder.
        let at = "/org/gnome/desktop/interface/";
        assert!(touches(
            at,
            &keys(&["gtk-theme", "clock-show-seconds"]),
            clock
        ));
        assert!(!touches(at, &keys(&["gtk-theme", "cursor-size"]), clock));
        // A whole folder above it reset.
        assert!(touches("/org/gnome/", &keys(&[""]), clock));
        assert!(touches("/", &[], clock));
        assert!(!touches("/org/gnome/desktop/notifications/", &[], clock));
        let banners = "/org/gnome/desktop/notifications/show-banners";
        assert!(touches(
            "/org/gnome/desktop/notifications/",
            &keys(&["show-banners"]),
            banners
        ));
        assert!(!touches(
            "/org/gnome/desktop/notifications/application/",
            &keys(&["org-gnome-nautilus/enable"]),
            banners
        ));
    }

    #[test]
    fn without_a_watch_the_setting_is_read_now_and_then() {
        assert_eq!(Changed::deaf().take(), None);
        let c = Changed::listening();
        assert_eq!(c.take(), Some(false));
        c.touch();
        assert_eq!(c.take(), Some(true));
        assert_eq!(c.take(), Some(false), "once per change");
        // Never started in tests: nothing listens.
        let w = Watch::start(&["/org/gnome/"]);
        assert_eq!(w.changed(0).take(), None);
        assert_eq!(w.changed(5).take(), None);
    }

    /// A bus that takes connections and never answers, like a session
    /// bus frozen in swap. Kept until dropped; its folder goes with it.
    struct Mute {
        dir: std::path::PathBuf,
        took: Arc<std::sync::atomic::AtomicUsize>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Mute {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sauron-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let listener = std::os::unix::net::UnixListener::bind(dir.join("bus")).unwrap();
            listener.set_nonblocking(true).unwrap();
            let took = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let (count, told) = (took.clone(), stop.clone());
            let thread = std::thread::spawn(move || {
                // Every connection is held open, and never read or answered.
                let mut held = Vec::new();
                while !told.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((c, _)) => {
                            held.push(c);
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            });
            Self {
                dir,
                took,
                stop,
                thread: Some(thread),
            }
        }

        fn bus(&self) -> Bus {
            Bus::At(format!("unix:path={}", self.dir.join("bus").display()))
        }

        /// Wait until `n` connections came in.
        fn wait_for(&self, n: usize) {
            let start = std::time::Instant::now();
            while self.took.load(Ordering::SeqCst) < n {
                assert!(start.elapsed() < Duration::from_secs(5), "never connected");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Drop for Mute {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Wait at most `limit` for `thread` to end.
    fn ends_within(thread: &std::thread::JoinHandle<()>, limit: Duration) -> bool {
        let start = std::time::Instant::now();
        while !thread.is_finished() {
            if start.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    #[test]
    fn a_watch_on_a_bus_that_never_answers_ends_when_dropped() {
        let mute = Mute::new("mute-bus");
        let mut threads = Vec::new();
        for i in 0..10 {
            let (w, thread) = Watch::spawn(mute.bus(), SETUP_LIMIT, &["/org/gnome/"]);
            mute.wait_for(i + 1);
            assert_eq!(w.changed(0).take(), None, "not listening");
            drop(w);
            threads.push(thread.expect("a thread"));
        }
        for t in &threads {
            assert!(ends_within(t, Duration::from_secs(1)), "left behind");
        }
    }

    #[test]
    fn a_bus_that_never_answers_is_given_up_on() {
        let mute = Mute::new("mute-bus-limit");
        let (w, thread) = Watch::spawn(mute.bus(), Duration::from_millis(200), &["/org/gnome/"]);
        let thread = thread.expect("a thread");
        // Not dropped: it ends on its own once the limit is up.
        assert!(ends_within(&thread, Duration::from_secs(2)), "left behind");
        assert_eq!(w.changed(0).take(), None, "never listened");
    }

    /// Wait at most five seconds for `c` to say it changed.
    fn hears(c: &Changed) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if c.take() == Some(true) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn a_watch_hears_dconf_s_writes_and_ends_when_dropped() {
        let dir = std::env::temp_dir().join(format!("sauron-dconf-bus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let address = format!("unix:path={}", dir.join("bus").display());
        // A bus of its own, never the desktop's.
        let daemon = sauron::tools::command("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile"])
            .arg(format!("--address={address}"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        let Ok(mut daemon) = daemon else {
            // No dbus-daemon here: nothing to listen to.
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let start = std::time::Instant::now();
        while !dir.join("bus").exists() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let watched = &[
            "/org/gnome/desktop/notifications/show-banners",
            "/org/gnome/desktop/interface/clock-",
        ];
        let (w, thread) = Watch::spawn(Bus::At(address.clone()), SETUP_LIMIT, watched);
        let (banners, clock) = (w.changed(0), w.changed(1));
        // Listening: everything counts as changed once.
        let listening = hears(&banners) && hears(&clock);
        // dconf says a clock key was written.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let sent = rt.block_on(async {
            let conn = zbus::connection::Builder::address(address.as_str())?
                .build()
                .await?;
            conn.emit_signal(
                None::<zbus::names::BusName<'_>>,
                "/ca/desrt/dconf/Writer/user",
                "ca.desrt.dconf.Writer",
                "Notify",
                &("/org/gnome/desktop/interface/", vec!["clock-format"], "tag"),
            )
            .await
        });
        let heard = hears(&clock);
        let banners_untouched = banners.take() == Some(false);
        drop(w);
        let thread = thread.expect("a thread");
        let ended = ends_within(&thread, Duration::from_secs(1));
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(listening, "the watch listens");
        sent.expect("the signal is sent");
        assert!(heard, "the clock's change is heard");
        assert!(banners_untouched, "and only the clock's");
        assert!(ended, "the thread ends when dropped");
        assert_eq!(clock.take(), None, "no longer listening");
    }
}
