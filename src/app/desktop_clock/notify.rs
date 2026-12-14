//! Desktop notifications from every app, for the island. Sauron listens on
//! the session bus as a monitor: it only reads, it never answers, so GNOME
//! still receives every notification and keeps it in its own list. Only
//! GNOME's banners are switched off while the island shows them instead,
//! and back on when it stops.
use futures_util::StreamExt;
use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};
use zbus::zvariant::{OwnedValue, Value};

/// How many are kept.
pub const KEEP: usize = 50;
/// How long a banner stays; the next one waiting, after it; and how long
/// one stays once the pointer leaves it.
const HOLD: Duration = Duration::from_millis(4200);
const NEXT: Duration = Duration::from_millis(2600);
const AFTER_HOVER: Duration = Duration::from_millis(1500);

/// A notification seen again within this long is the same one, passed on.
const REPEAT: Duration = Duration::from_millis(1000);

/// Every app's call that shows a notification.
const RULE: &str = "type='method_call',interface='org.freedesktop.Notifications',member='Notify'";

/// One notification.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub app: String,
    pub title: String,
    pub body: String,
    /// The app's colour, for its tile.
    pub tone: [u8; 3],
    pub at: SystemTime,
    /// It updates one the app sent before (a download's progress, a
    /// chat's newest message) instead of adding one.
    replaces: bool,
    /// The app's desktop entry, when it names one ("org.gnome.Nautilus").
    pub entry: Option<String>,
    /// The process that sent it, then its parents: the app's window is
    /// one of theirs.
    pub pids: Vec<u32>,
}

impl Notice {
    /// The letter on the app's tile.
    pub fn letter(&self) -> String {
        self.app
            .chars()
            .find(|c| c.is_alphanumeric())
            .map_or_else(|| "•".into(), |c| c.to_uppercase().collect())
    }
}

#[cfg(test)]
impl Notice {
    pub fn example(app: &str, title: &str, body: &str) -> Self {
        Self {
            app: app.into(),
            title: title.into(),
            body: body.into(),
            tone: tone(app),
            at: SystemTime::now(),
            replaces: false,
            entry: None,
            pids: Vec::new(),
        }
    }
}

/// A Notify call's arguments: app, replaces id, icon, summary, body,
/// actions, hints, timeout.
type Args = (
    String,
    u32,
    String,
    String,
    String,
    Vec<String>,
    HashMap<String, OwnedValue>,
    i32,
);

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::Value(v) => text(v),
        _ => None,
    }
}

fn notice(args: Args, at: SystemTime) -> Option<Notice> {
    let (app, replaces, _icon, summary, body, _actions, hints, _timeout) = args;
    // Without a name, the app's desktop entry: "org.gnome.Nautilus" reads
    // "Nautilus".
    let entry = hints
        .get("desktop-entry")
        .and_then(|v| text(v))
        .map(|e| e.trim().trim_end_matches(".desktop").to_owned())
        .filter(|e| !e.is_empty());
    let app = Some(app.trim().to_owned())
        .filter(|a| !a.is_empty())
        .or_else(|| {
            let last = entry.as_deref()?.rsplit('.').next()?.to_owned();
            Some(last).filter(|l| !l.is_empty())
        })
        .unwrap_or_else(|| "Notification".into());
    let (title, body) = (plain(&summary), plain(&body));
    if title.is_empty() && body.is_empty() {
        return None;
    }
    Some(Notice {
        tone: tone(&app),
        app,
        title,
        body,
        at,
        replaces: replaces != 0,
        entry,
        pids: Vec::new(),
    })
}

/// `pid`, then its parents, nearest first: a few, never init.
fn lineage(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = pid;
    while at > 1 && out.len() < 5 {
        out.push(at);
        at = match parent(at) {
            Some(p) => p,
            None => break,
        };
    }
    out
}

/// A process's parent, from /proc. The name, in brackets, may hold spaces
/// and brackets: the fields come after its last ')'.
fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// The process behind a bus name, asked of the bus itself.
async fn sender_pid(bus: &zbus::Connection, name: &str) -> Option<u32> {
    let reply = tokio::time::timeout(
        Duration::from_millis(300),
        bus.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(name,),
        ),
    )
    .await
    .ok()?
    .ok()?;
    reply.body().deserialize::<u32>().ok()
}

/// The same notification: one service passing it on to another.
fn same(a: &Notice, b: &Notice) -> bool {
    (&a.app, &a.title, &a.body) == (&b.app, &b.title, &b.body)
}

/// Notification text is light markup: keep the words, drop the tags,
/// decode the entities, and put it on one line.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut tag: Option<String> = None;
    for ch in s.chars() {
        match (&mut tag, ch) {
            (None, '<') => tag = Some(String::new()),
            (Some(t), '>') => {
                let name = t.trim_start_matches('/').trim().to_ascii_lowercase();
                if name.starts_with("br") || name == "p" {
                    out.push(' ');
                }
                tag = None;
            }
            (Some(t), c) => t.push(c),
            (None, c) => out.push(c),
        }
    }
    let out = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Each app keeps one colour of these.
fn tone(app: &str) -> [u8; 3] {
    const TONES: [[u8; 3]; 8] = [
        [124, 108, 240],
        [79, 134, 232],
        [224, 128, 79],
        [67, 169, 127],
        [196, 154, 60],
        [214, 96, 140],
        [72, 168, 200],
        [168, 124, 220],
    ];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.to_lowercase().hash(&mut h);
    TONES[(h.finish() % TONES.len() as u64) as usize]
}

/// The link to the listening thread. Dropping it ends the thread. GNOME's
/// banners are the clock's to hide and bring back (`GnomeBanners`).
pub struct Notices {
    incoming: Arc<Mutex<Vec<Notice>>>,
    stop: Arc<AtomicBool>,
    /// The bus lets Sauron listen: only then can the island stand in for
    /// GNOME's banners.
    listening: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Notices {
    pub fn start() -> Self {
        let incoming = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let listening = Arc::new(AtomicBool::new(false));
        let (mine, done, heard) = (incoming.clone(), stop.clone(), listening.clone());
        let thread = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    rt.block_on(listen(mine, done, &heard));
                    heard.store(false, Ordering::Relaxed);
                }
            })
            .ok();
        Self {
            incoming,
            stop,
            listening,
            thread,
        }
    }

    /// Whether notifications reach the island.
    pub fn listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }

    /// The notifications that came since the last look.
    pub fn take(&self) -> Vec<Notice> {
        std::mem::take(&mut *self.incoming.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn listen(incoming: Arc<Mutex<Vec<Notice>>>, stop: Arc<AtomicBool>, heard: &AtomicBool) {
    let Ok(bus) = zbus::Connection::session().await else {
        return;
    };
    // A monitor can't ask the bus anything: a second connection asks who
    // sent each one.
    let ask = zbus::Connection::session().await.ok();
    let mut stream = zbus::MessageStream::from(&bus);
    let became = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus.Monitoring"),
            "BecomeMonitor",
            &(&[RULE] as &[&str], 0u32),
        )
        .await;
    if became.is_err() {
        // The bus won't let us listen: GNOME keeps showing them.
        return;
    }
    heard.store(true, Ordering::Relaxed);
    // Some desktops pass each notification on from one service to another,
    // so the same call is seen twice: the second, moments later, is dropped.
    let mut last: Option<(Notice, Instant)> = None;
    while !stop.load(Ordering::Relaxed) {
        let msg = match tokio::time::timeout(Duration::from_millis(400), stream.next()).await {
            Err(_) => continue,
            Ok(None) => break,
            Ok(Some(Err(_))) => continue,
            Ok(Some(Ok(msg))) => msg,
        };
        if msg.header().member().map(|m| m.as_str()) != Some("Notify") {
            continue;
        }
        let Ok(args) = msg.body().deserialize::<Args>() else {
            continue;
        };
        if let Some(mut n) = notice(args, SystemTime::now()) {
            let now = Instant::now();
            if last
                .as_ref()
                .is_some_and(|(l, at)| same(l, &n) && now - *at < REPEAT)
            {
                continue;
            }
            // Asked at once: a sender like notify-send is gone moments later.
            if let (Some(ask), Some(from)) = (&ask, msg.header().sender()) {
                if let Some(pid) = sender_pid(ask, from.as_str()).await {
                    n.pids = lineage(pid);
                }
            }
            last = Some((n.clone(), now));
            let mut q = incoming.lock().unwrap_or_else(|e| e.into_inner());
            if q.len() < KEEP {
                q.push(n);
            }
        }
    }
}

/// A file that says it was Sauron, not Do Not Disturb, that switched
/// GNOME's banners off, so they come back even after a crash or a logout.
fn banners_marker() -> Option<std::path::PathBuf> {
    sauron::config::AppPaths::from_env()
        .ok()
        .map(|p| p.data_dir.join("gnome-banners-off"))
}

fn banners() -> Option<bool> {
    let o = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.notifications", "show-banners"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    match String::from_utf8_lossy(&o.stdout).trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn set_banners(on: bool) -> bool {
    std::process::Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.notifications",
            "show-banners",
            if on { "true" } else { "false" },
        ])
        .status()
        .is_ok_and(|s| s.success())
}

/// Put GNOME's banners back, if Sauron switched them off: when the clock
/// stops, and at start, for a session that ended without stopping it.
pub fn restore_gnome_banners() {
    if cfg!(test) {
        return;
    }
    let Some(marker) = banners_marker() else {
        return;
    };
    if marker.exists() {
        if banners() == Some(false) {
            set_banners(true);
        }
        let _ = std::fs::remove_file(&marker);
    }
}

/// What GNOME's `show-banners` should be. It's off while the island shows
/// the banners itself, and while Do Not Disturb is on: GNOME's Do Not
/// Disturb is that same setting.
pub fn gnome_banners_wanted(island_shows: bool, dnd: bool) -> bool {
    !(island_shows || dnd)
}

/// How often to look whether someone else changed GNOME's setting (its Do
/// Not Disturb switch).
const LOOK_AGAIN: Duration = Duration::from_secs(3);

/// GNOME's banners, kept in step with the island. They're hidden only while
/// the island shows notifications in their place, and come back when it
/// can't (no session, the screen locked, a window fullscreen) and when the
/// clock stops. GNOME's Do Not Disturb and the island's are one switch:
/// turning either on or off turns both.
pub struct GnomeBanners {
    /// What the setting was when last read or set.
    seen: Option<bool>,
    /// Whether the marker says Sauron switched them off.
    marked: bool,
    next_look: Instant,
}

impl GnomeBanners {
    /// Starts from GNOME's setting: banners already off are Do Not Disturb.
    pub fn new(tray: &mut Tray, now: Instant) -> Self {
        let seen = if cfg!(test) { None } else { banners() };
        if seen == Some(false) {
            tray.set_dnd(true);
        }
        Self {
            seen,
            marked: false,
            next_look: now + LOOK_AGAIN,
        }
    }

    pub fn sync(&mut self, island_shows: bool, tray: &mut Tray, now: Instant) {
        if cfg!(test) {
            return;
        }
        if now >= self.next_look {
            self.next_look = now + LOOK_AGAIN;
            let actual = banners();
            if actual.is_some() && actual != self.seen {
                // The person flipped GNOME's Do Not Disturb.
                tray.set_dnd(actual == Some(false));
                self.seen = actual;
            }
        }
        let want = gnome_banners_wanted(island_shows, tray.dnd);
        // Off for the island alone: Sauron's to bring back. Off for Do Not
        // Disturb: the person's, and it stays when Sauron stops.
        let mark = !want && !tray.dnd;
        if mark != self.marked {
            if let Some(marker) = banners_marker() {
                let _ = if mark {
                    std::fs::write(&marker, b"")
                } else {
                    std::fs::remove_file(&marker)
                };
            }
            self.marked = mark;
        }
        if self.seen != Some(want) && set_banners(want) {
            self.seen = Some(want);
        }
    }
}

impl Drop for GnomeBanners {
    fn drop(&mut self) {
        if self.marked {
            restore_gnome_banners();
        }
    }
}

/// What the island keeps: the notifications (newest first), how many
/// haven't been seen, the banner on show and those waiting their turn.
#[derive(Default)]
pub struct Tray {
    pub list: Vec<Arc<Notice>>,
    pub unseen: usize,
    /// Do not disturb: no banners, only the dot.
    pub dnd: bool,
    /// The first group the list card shows.
    pub scroll: usize,
    /// The app whose group is opened on the list, showing all of its.
    pub open: Option<String>,
    queue: VecDeque<Arc<Notice>>,
    /// The banner, when it runs out, and how long it was given.
    banner: Option<(Arc<Notice>, Instant, Duration)>,
    /// Changes whenever any of it does.
    pub version: u64,
}

/// One app's notifications on the list: its name and where they are in
/// `Tray::list`, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub app: String,
    pub items: Vec<usize>,
}

impl Tray {
    /// A new notification. `quiet`: the island can't show a banner now
    /// (a card or the panel is open), so it only counts.
    pub fn add(&mut self, n: Notice, now: Instant, quiet: bool) {
        self.version += 1;
        let n = Arc::new(n);
        if n.replaces {
            if let Some(i) = self.list.iter().position(|o| o.app == n.app) {
                if let Some((b, ..)) = &mut self.banner {
                    if b.app == n.app {
                        *b = n.clone();
                    }
                }
                for q in self.queue.iter_mut().filter(|q| q.app == n.app) {
                    *q = n.clone();
                }
                self.list[i] = n;
                return;
            }
        }
        self.list.insert(0, n.clone());
        self.list.truncate(KEEP);
        self.unseen = (self.unseen + 1).min(self.list.len());
        if self.dnd || quiet {
            return;
        }
        if self.banner.is_some() {
            self.queue.push_back(n)
        } else {
            self.banner = Some((n, now + HOLD, HOLD))
        }
    }

    /// The banner to show now; the next one waiting takes its place when it
    /// runs out. Under the pointer (`held`) it stays.
    pub fn banner(&mut self, now: Instant, held: bool) -> Option<Arc<Notice>> {
        if let Some((_, until, span)) = &mut self.banner {
            if held && *until < now + AFTER_HOVER {
                *until = now + AFTER_HOVER;
                *span = AFTER_HOVER;
            }
            if now >= *until {
                self.banner = self.queue.pop_front().map(|n| (n, now + NEXT, NEXT));
                self.version += 1;
            }
        }
        self.banner.as_ref().map(|(n, ..)| n.clone())
    }

    /// How many banners wait behind the one on show.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// When the banner on show runs out.
    pub fn until(&self) -> Option<Instant> {
        self.banner.as_ref().map(|(_, u, _)| *u)
    }

    /// How much of its time the banner on show has left, from 1 to 0.
    pub fn countdown(&self, now: Instant) -> Option<f32> {
        self.banner.as_ref().map(|(_, until, span)| {
            let left = until.saturating_duration_since(now).as_secs_f32();
            (left / span.as_secs_f32().max(0.001)).clamp(0., 1.)
        })
    }

    /// On to the next banner waiting, if any; else the banner folds.
    pub fn skip(&mut self, now: Instant) {
        if self.banner.is_some() {
            self.banner = self.queue.pop_front().map(|n| (n, now + NEXT, NEXT));
            self.version += 1;
        }
    }

    /// This one's read: off the list, and on to the next banner.
    pub fn read(&mut self, n: &Arc<Notice>, now: Instant) {
        if let Some(i) = self.list.iter().position(|o| Arc::ptr_eq(o, n)) {
            self.list.remove(i);
            if i < self.unseen {
                self.unseen -= 1;
            }
        }
        self.queue.retain(|q| !Arc::ptr_eq(q, n));
        if self
            .banner
            .as_ref()
            .is_some_and(|(b, ..)| Arc::ptr_eq(b, n))
        {
            self.skip(now);
        }
        self.version += 1;
    }

    /// The list was opened: everything is seen, and no banner is due.
    pub fn seen(&mut self) {
        self.unseen = 0;
        self.queue.clear();
        self.banner = None;
        self.scroll = 0;
        self.open = None;
        self.version += 1;
    }

    /// Everything on the list is seen (it's on screen).
    pub fn mark_seen(&mut self) {
        if self.unseen > 0 {
            self.unseen = 0;
            self.version += 1;
        }
    }

    /// The list by app: the app with the newest first, each with its own.
    pub fn groups(&self) -> Vec<Group> {
        let mut out: Vec<Group> = Vec::new();
        for (i, n) in self.list.iter().enumerate() {
            match out.iter_mut().find(|g| g.app == n.app) {
                Some(g) => g.items.push(i),
                None => out.push(Group {
                    app: n.app.clone(),
                    items: vec![i],
                }),
            }
        }
        out
    }

    /// Open an app's group on the list, or close it if it's open; one at a time.
    pub fn toggle_group(&mut self, app: &str) {
        self.open = match &self.open {
            Some(a) if a == app => None,
            _ => Some(app.to_owned()),
        };
        self.version += 1;
    }

    /// Every notification from `app`, gone.
    pub fn dismiss_app(&mut self, app: &str) {
        let before = self.list.len();
        let mut i = 0;
        let limit = self.unseen;
        let mut unseen = limit;
        self.list.retain(|n| {
            let keep = n.app != app;
            if !keep && i < limit {
                unseen -= 1;
            }
            i += 1;
            keep
        });
        self.unseen = unseen;
        if self.open.as_deref() == Some(app) {
            self.open = None;
        }
        if self.list.len() != before {
            self.scroll = self.scroll.min(self.groups().len().saturating_sub(1));
            self.version += 1;
        }
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.seen();
    }

    pub fn toggle_dnd(&mut self) {
        self.set_dnd(!self.dnd);
    }

    pub fn set_dnd(&mut self, on: bool) {
        if on == self.dnd {
            return;
        }
        self.dnd = on;
        if self.dnd {
            self.queue.clear();
            self.banner = None;
        }
        self.version += 1;
    }

    /// Scroll the list card by `by` groups.
    pub fn scroll_by(&mut self, by: i32) {
        let most = self.groups().len().saturating_sub(1);
        let to = (self.scroll as i64 + i64::from(by)).clamp(0, most as i64) as usize;
        if to != self.scroll {
            self.scroll = to;
            self.version += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnome_s_banners_are_hidden_only_while_the_island_shows_them() {
        assert!(!gnome_banners_wanted(true, false), "the island stands in");
        assert!(
            gnome_banners_wanted(false, false),
            "locked, fullscreen: GNOME's"
        );
        // Do Not Disturb is GNOME's same setting: off either way.
        assert!(!gnome_banners_wanted(false, true));
        assert!(!gnome_banners_wanted(true, true));
    }

    #[test]
    fn do_not_disturb_drops_the_banners_waiting() {
        let mut t = Tray::default();
        let now = Instant::now();
        t.add(Notice::example("Discord", "Ana", "hi"), now, false);
        let v = t.version;
        t.set_dnd(true);
        assert!(t.dnd && t.banner(now, false).is_none());
        assert!(t.version > v);
        let v = t.version;
        t.set_dnd(true);
        assert_eq!(t.version, v, "no change, nothing to redraw");
        t.toggle_dnd();
        assert!(!t.dnd);
    }

    fn args(app: &str, replaces: u32, summary: &str, body: &str) -> Args {
        (
            app.into(),
            replaces,
            String::new(),
            summary.into(),
            body.into(),
            Vec::new(),
            HashMap::new(),
            -1,
        )
    }

    #[test]
    fn a_notify_call_reads_as_plain_text() {
        let n = notice(
            args(
                "Chat",
                0,
                "Yassine &amp; Mouad",
                "<b>pushed</b> the fix<br/>check &lt;it&gt;",
            ),
            SystemTime::now(),
        )
        .unwrap();
        assert_eq!(n.app, "Chat");
        assert_eq!(n.title, "Yassine & Mouad");
        assert_eq!(n.body, "pushed the fix check <it>");
        assert_eq!(n.letter(), "C");
        assert!(notice(args("Chat", 0, " ", ""), SystemTime::now()).is_none());
        // No app name: its desktop entry's last part.
        let mut a = args("", 0, "Done", "");
        a.6.insert(
            "desktop-entry".into(),
            OwnedValue::try_from(Value::from("org.gnome.Nautilus")).unwrap(),
        );
        let n = notice(a, SystemTime::now()).unwrap();
        assert_eq!(n.app, "Nautilus");
        assert_eq!(n.entry.as_deref(), Some("org.gnome.Nautilus"));
        assert_eq!(tone("Chat"), tone("chat"), "an app keeps its colour");
        let a = Notice::example("Mail", "Hi", "there");
        assert!(same(&a, &Notice::example("Mail", "Hi", "there")));
        assert!(!same(&a, &Notice::example("Mail", "Hi", "again")));
    }

    #[test]
    fn a_process_s_lineage_goes_up_to_its_parents() {
        let me = std::process::id();
        let up = lineage(me);
        assert_eq!(up.first(), Some(&me));
        assert_eq!(up.get(1).copied(), parent(me));
        assert!(!up.contains(&1) && up.len() <= 5);
        assert!(lineage(1).is_empty());
    }

    #[test]
    fn banners_queue_up_and_fold_back() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        assert_eq!(t.banner(now, false).unwrap().title, "One");
        assert_eq!(t.waiting(), 1);
        assert_eq!(t.unseen, 2);
        // The pointer over it keeps it.
        let late = now + HOLD + Duration::from_millis(10);
        assert_eq!(
            t.banner(now + HOLD - Duration::from_millis(10), true)
                .unwrap()
                .title,
            "One"
        );
        assert_eq!(t.banner(late, false).unwrap().title, "One");
        let later = late + AFTER_HOVER;
        assert_eq!(t.banner(later, false).unwrap().title, "Two");
        assert_eq!(t.banner(later + NEXT, false), None);
        assert_eq!(t.list.len(), 2, "they stay in the list");
    }

    #[test]
    fn opening_the_list_sees_them_and_quiet_ones_only_count() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, true);
        assert_eq!(t.banner(now, false), None, "a card was open");
        assert_eq!(t.unseen, 1);
        t.toggle_dnd();
        t.add(Notice::example("Mail", "Two", ""), now, false);
        assert_eq!(t.banner(now, false), None, "do not disturb");
        assert_eq!(t.unseen, 2);
        t.seen();
        assert_eq!(t.unseen, 0);
        t.dismiss_app("Mail");
        assert!(t.list.is_empty());
        t.add(Notice::example("Mail", "Three", ""), now, true);
        t.clear();
        assert!(t.list.is_empty());
    }

    #[test]
    fn an_update_replaces_the_app_s_last_one() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Zen", "10%", ""), now, false);
        let mut n = Notice::example("Zen", "60%", "");
        n.replaces = true;
        t.add(n, now, false);
        assert_eq!(t.list.len(), 1);
        assert_eq!(t.unseen, 1);
        assert_eq!(t.banner(now, false).unwrap().title, "60%");
    }

    #[test]
    fn the_list_groups_by_app_and_scrolls_by_group() {
        let now = Instant::now();
        let mut t = Tray::default();
        for (app, title) in [("Mail", "1"), ("Chat", "2"), ("Mail", "3"), ("Files", "4")] {
            t.add(Notice::example(app, title, ""), now, true);
        }
        let g = t.groups();
        let apps: Vec<_> = g.iter().map(|g| g.app.as_str()).collect();
        assert_eq!(apps, ["Files", "Mail", "Chat"], "newest app first");
        assert_eq!(g[1].items, [1, 3]);
        t.scroll_by(9);
        assert_eq!(t.scroll, 2);
        t.scroll_by(-9);
        assert_eq!(t.scroll, 0);
        t.toggle_group("Mail");
        assert_eq!(t.open.as_deref(), Some("Mail"));
        t.toggle_group("Chat");
        assert_eq!(t.open.as_deref(), Some("Chat"), "one open at a time");
        assert_eq!(t.unseen, 4);
        t.dismiss_app("Mail");
        assert_eq!(t.list.len(), 2);
        assert_eq!(t.unseen, 2, "its unseen ones go with it");
        assert_eq!(t.list.len().min(KEEP), 2);
    }

    #[test]
    fn a_banner_counts_down_and_can_be_read_or_skipped() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        t.add(Notice::example("Chat", "Three", ""), now, false);
        assert_eq!(t.countdown(now), Some(1.));
        let half = t.countdown(now + HOLD / 2).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        // Next: the one after it, the first stays unread on the list.
        t.skip(now);
        assert_eq!(t.banner(now, false).unwrap().title, "Two");
        assert_eq!((t.list.len(), t.unseen), (3, 3));
        // Read: off the list, and on to the next.
        let two = t.banner(now, false).unwrap();
        t.read(&two, now);
        assert_eq!((t.list.len(), t.unseen), (2, 2));
        assert_eq!(t.banner(now, false).unwrap().title, "Three");
        t.skip(now);
        assert_eq!(t.banner(now, false), None);
        assert_eq!(t.countdown(now), None);
    }
}
