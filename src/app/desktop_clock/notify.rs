//! Desktop notifications from every app, for the island. Sauron listens on
//! the session bus as a monitor: it only reads, it never answers, so GNOME
//! still receives every notification and keeps it in its own list. Only
//! GNOME's banners are switched off while the island shows them instead,
//! and back on when it stops.
use super::Ran;
use futures_util::StreamExt;
use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};
use zbus::zvariant::{OwnedValue, Value};

/// How many are kept.
pub const KEEP: usize = 50;
/// How many banners wait their turn at most (the oldest go first), and how
/// long one may wait before it's no longer worth showing.
const WAIT_MOST: usize = 5;
const STALE: Duration = Duration::from_secs(120);
/// How long a banner stays; the next one waiting, after it; and how long
/// one stays once the pointer leaves it.
const HOLD: Duration = Duration::from_millis(4200);
const NEXT: Duration = Duration::from_millis(2600);
const AFTER_HOVER: Duration = Duration::from_millis(1500);

/// A notification seen again within this long is the same one, passed on.
const REPEAT: Duration = Duration::from_millis(1000);

/// How long a title, a body and an app's name may be. Longer text is cut
/// before anything reads it: a huge one would stall the island.
const TITLE_MOST: usize = 200;
const BODY_MOST: usize = 1000;
const NAME_MOST: usize = 100;

/// Every app's call that shows a notification, and the server's answers,
/// which hold each one's id.
const RULES: [&str; 2] = [
    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
    "type='method_return',sender='org.freedesktop.Notifications'",
];

/// The island's own number for each notification.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

fn next_key() -> u64 {
    NEXT_KEY.fetch_add(1, Ordering::Relaxed)
}

/// One notification.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub app: String,
    pub title: String,
    pub body: String,
    /// The app's colour, for its tile.
    pub tone: [u8; 3],
    pub at: SystemTime,
    /// The island's own number for it.
    key: u64,
    /// The one it updates (a download's progress, a chat's newest
    /// message), by its key, instead of adding one.
    replaces: Option<u64>,
    /// Shown as a banner, but not kept on the list.
    transient: bool,
    /// Its app may show banners (GNOME's setting for it): else it only
    /// goes on the list.
    banner: bool,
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
            key: next_key(),
            replaces: None,
            transient: false,
            banner: true,
            entry: None,
            pids: Vec::new(),
        }
    }
}

/// `s`, at most `most` characters long, cut on a character boundary.
pub(super) fn cut(s: &str, most: usize) -> &str {
    match s.char_indices().nth(most) {
        Some((i, _)) => &s[..i],
        None => s,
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

/// A hint that's on: apps send it as a boolean or a number.
fn flag(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::U8(n) => *n != 0,
        Value::I32(n) => *n != 0,
        Value::U32(n) => *n != 0,
        Value::Value(v) => flag(v),
        _ => false,
    }
}

/// A Notify call as a notification, and the server's id of the one it
/// replaces (0 for none).
fn notice(args: Args, at: SystemTime) -> Option<(Notice, u32)> {
    let (app, replaces, _icon, summary, body, _actions, hints, _timeout) = args;
    // Without a name, the app's desktop entry: "org.gnome.Nautilus" reads
    // "Nautilus".
    let entry = hints
        .get("desktop-entry")
        .and_then(|v| text(v))
        .map(|e| {
            cut(&e, NAME_MOST * 2)
                .trim()
                .trim_end_matches(".desktop")
                .to_owned()
        })
        .filter(|e| !e.is_empty());
    let app = Some(cut(&app, NAME_MOST).trim().to_owned())
        .filter(|a| !a.is_empty())
        .or_else(|| {
            let last = entry.as_deref()?.rsplit('.').next()?;
            Some(cut(last, NAME_MOST).to_owned()).filter(|l| !l.is_empty())
        })
        .unwrap_or_else(|| "Notification".into());
    // Cut before reading: the markup is dropped from a bounded piece, then
    // the words are cut to their length.
    let title = cut(&plain(cut(&summary, TITLE_MOST * 8)), TITLE_MOST).to_owned();
    let body = cut(&plain(cut(&body, BODY_MOST * 8)), BODY_MOST).to_owned();
    if title.is_empty() && body.is_empty() {
        return None;
    }
    let n = Notice {
        tone: tone(&app),
        app,
        title,
        body,
        at,
        key: next_key(),
        replaces: None,
        transient: hints.get("transient").is_some_and(|v| flag(v)),
        banner: true,
        entry,
        pids: Vec::new(),
    };
    Some((n, replaces))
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

/// What tells one notification from another, without keeping its words:
/// one service passing it on to another sends the same.
fn fingerprint(n: &Notice) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&n.app, &n.title, &n.body).hash(&mut h);
    h.finish()
}

/// The markup notifications may use. Anything else that looks like a tag
/// ("2 < 3", "<3") is text.
const TAGS: [&str; 8] = ["a", "b", "br", "i", "img", "p", "span", "u"];

/// The markup tag `s` starts with: its length, and whether it breaks the
/// line. Only a whole, known tag, opening or closing, with or without
/// attributes.
fn tag_at(s: &str) -> Option<(usize, bool)> {
    let rest = s.strip_prefix('<')?;
    let (closing, rest) = match rest.strip_prefix('/') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let name_len = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let name = rest[..name_len].to_ascii_lowercase();
    if !TAGS.contains(&name.as_str()) {
        return None;
    }
    let after = &rest[name_len..];
    if !after.starts_with(['>', '/', ' ', '\t', '\n']) {
        return None;
    }
    let mut quote = None;
    for (i, c) in after.char_indices().take(512) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => {
                let len = 1 + usize::from(closing) + name_len + i + 1;
                return Some((len, name == "br" || name == "p"));
            }
            // Another starts first: this one wasn't a tag.
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

/// Notification text is light markup: keep the words, drop the tags,
/// decode the entities, and put it on one line.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(off) = s[i..].find('<') {
        let at = i + off;
        out.push_str(&s[i..at]);
        match tag_at(&s[at..]) {
            Some((len, breaks)) => {
                if breaks {
                    out.push(' ');
                }
                i = at + len;
            }
            None => {
                out.push('<');
                i = at + 1;
            }
        }
    }
    out.push_str(&s[i..]);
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

/// What GNOME's settings allow an app: notifications at all, and banners.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AppRules {
    enable: bool,
    banners: bool,
}

impl Default for AppRules {
    fn default() -> Self {
        Self {
            enable: true,
            banners: true,
        }
    }
}

/// GNOME's name for an app's settings: its desktop entry without
/// ".desktop", lowercase, every other sign a dash ("org.gnome.Nautilus"
/// is "org-gnome-nautilus").
fn app_settings_id(entry: &str) -> Option<String> {
    let entry = entry.strip_suffix(".desktop").unwrap_or(entry);
    let id: String = entry
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    (!id.is_empty() && id.len() <= NAME_MOST * 2).then_some(id)
}

/// An app's settings, as `gsettings list-recursively` prints them.
fn parse_app_rules(out: &str) -> AppRules {
    let mut rules = AppRules::default();
    for line in out.lines() {
        let mut words = line.split_whitespace().skip(1);
        match (words.next(), words.next()) {
            (Some("enable"), Some(v)) => rules.enable = v != "false",
            (Some("show-banners"), Some(v)) => rules.banners = v != "false",
            _ => {}
        }
    }
    rules
}

/// An app's notification settings in GNOME, if they can be read.
fn gnome_app_rules(id: &str) -> Option<AppRules> {
    let at = format!(
        "org.gnome.desktop.notifications.application:/org/gnome/desktop/notifications/application/{id}/"
    );
    let out = super::gsettings(&["list-recursively", &at]).ok()?;
    Some(parse_app_rules(&out))
}

/// How long an app's settings are trusted before they're read again.
const RULES_FOR: Duration = Duration::from_secs(60);

/// Reads an app's settings by their name.
type ReadRules = Box<dyn FnMut(&str) -> Option<AppRules>>;

/// Each app's settings, read at most once a minute.
struct AppSettings {
    read: ReadRules,
    known: HashMap<String, (AppRules, Instant)>,
}

impl AppSettings {
    fn new(read: impl FnMut(&str) -> Option<AppRules> + 'static) -> Self {
        Self {
            read: Box::new(read),
            known: HashMap::new(),
        }
    }

    /// What GNOME allows the app with this desktop entry. Without one, or
    /// when they can't be read, everything.
    fn rules(&mut self, entry: Option<&str>, now: Instant) -> AppRules {
        let Some(id) = entry.and_then(app_settings_id) else {
            return AppRules::default();
        };
        let fresh = |at: &Instant| now.saturating_duration_since(*at) < RULES_FOR;
        if let Some((rules, _)) = self.known.get(&id).filter(|(_, at)| fresh(at)) {
            return *rules;
        }
        if self.known.len() >= 128 {
            self.known.retain(|_, (_, at)| fresh(at));
        }
        let rules = (self.read)(&id).unwrap_or_default();
        if self.known.len() < 128 {
            self.known.insert(id, (rules, now));
        }
        rules
    }
}

/// How many Notify calls wait for their answer, and how many of the
/// server's ids are remembered.
const ASKED_MOST: usize = 32;
const IDS_MOST: u64 = 256;

/// The server's ids for notifications, learned from its answers and
/// matched to the island's keys: an update names the one it replaces by
/// that id.
#[derive(Default)]
struct Ids {
    /// Notify calls waiting for their answer: who called, the call's
    /// serial, and the notification's key.
    asked: VecDeque<(String, u32, u64)>,
    /// The server's id, and the key of the newest notification with it.
    given: HashMap<u32, u64>,
}

impl Ids {
    fn asked(&mut self, caller: &str, serial: u32, key: u64) {
        if self.asked.len() >= ASKED_MOST {
            self.asked.pop_front();
        }
        self.asked.push_back((caller.to_owned(), serial, key));
    }

    /// The server answered the call `serial` from `caller` with `id`.
    fn answered(&mut self, caller: &str, serial: u32, id: u32) {
        let Some(i) = self
            .asked
            .iter()
            .position(|(c, s, _)| c == caller && *s == serial)
        else {
            return;
        };
        let Some((.., key)) = self.asked.remove(i) else {
            return;
        };
        self.given.insert(id, key);
        if self.given.len() as u64 > IDS_MOST {
            self.given.retain(|_, k| *k + IDS_MOST > key);
        }
    }

    /// The key of the notification the server knows as `id`.
    fn key(&self, id: u32) -> Option<u64> {
        self.given.get(&id).copied().filter(|_| id != 0)
    }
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
            &(&RULES[..], 0u32),
        )
        .await;
    if became.is_err() {
        // The bus won't let us listen: GNOME keeps showing them.
        return;
    }
    heard.store(true, Ordering::Relaxed);
    // Some desktops pass each notification on from one service to another,
    // so the same call is seen twice: the second, moments later, is dropped.
    let mut last: Option<(u64, Instant)> = None;
    let mut ids = Ids::default();
    let mut apps = AppSettings::new(gnome_app_rules);
    while !stop.load(Ordering::Relaxed) {
        let msg = match tokio::time::timeout(Duration::from_millis(400), stream.next()).await {
            Err(_) => continue,
            Ok(None) => break,
            Ok(Some(Err(_))) => continue,
            Ok(Some(Ok(msg))) => msg,
        };
        let header = msg.header();
        // The server's answer to a Notify call: the notification's id.
        if header.message_type() == zbus::message::Type::MethodReturn {
            if let (Some(to), Some(serial)) = (header.destination(), header.reply_serial()) {
                if let Ok(id) = msg.body().deserialize::<u32>() {
                    ids.answered(to.as_str(), serial.get(), id);
                }
            }
            continue;
        }
        if header.member().map(|m| m.as_str()) != Some("Notify") {
            continue;
        }
        let Ok(args) = msg.body().deserialize::<Args>() else {
            continue;
        };
        let Some((mut n, replaces)) = notice(args, SystemTime::now()) else {
            continue;
        };
        let now = Instant::now();
        let print = fingerprint(&n);
        if last.is_some_and(|(p, at)| p == print && now - at < REPEAT) {
            continue;
        }
        last = Some((print, now));
        // An app muted in GNOME's settings stays muted; one without banners
        // there only goes on the list.
        let rules = apps.rules(n.entry.as_deref(), now);
        if !rules.enable {
            continue;
        }
        n.banner = rules.banners;
        // An update to one the island knows replaces it; an unknown id is a
        // new one.
        n.replaces = ids.key(replaces);
        if let Some(from) = header.sender() {
            ids.asked(
                from.as_str(),
                msg.primary_header().serial_num().get(),
                n.key,
            );
        }
        // Asked at once: a sender like notify-send is gone moments later.
        if let (Some(ask), Some(from)) = (&ask, header.sender()) {
            if let Some(pid) = sender_pid(ask, from.as_str()).await {
                n.pids = lineage(pid);
            }
        }
        let mut q = incoming.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() < KEEP {
            q.push(n);
        }
    }
}

/// A file that says it was Sauron, not Do Not Disturb, that switched
/// GNOME's banners off, so they come back even after a crash or a logout.
fn banners_marker() -> Option<PathBuf> {
    sauron::config::AppPaths::from_env()
        .ok()
        .map(|p| p.data_dir.join("gnome-banners-off"))
}

/// Write the marker afresh: whatever was there (a file, a link) goes
/// first, and the new one is never followed through a link and is the
/// owner's alone.
fn write_marker(path: &Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => return false,
        Ok(_) => {
            if std::fs::remove_file(path).is_err() {
                return false;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .is_ok()
}

/// GNOME's `show-banners` setting and the marker beside it. A trait, so
/// tests can make them fail.
trait Setting {
    /// Whether the setting is there at all (a GNOME desktop); `None` when
    /// that couldn't be told.
    fn exists(&mut self) -> Option<bool>;
    fn get(&mut self) -> Option<bool>;
    fn set(&mut self, on: bool) -> bool;
    fn marked(&mut self) -> bool;
    /// Write the marker; false when it couldn't be.
    fn mark(&mut self) -> bool;
    fn unmark(&mut self) -> bool;
}

const SCHEMA: &str = "org.gnome.desktop.notifications";

/// The real ones: gsettings, and the file in Sauron's data folder.
struct Gsettings {
    marker: Option<PathBuf>,
}

impl Gsettings {
    fn new() -> Self {
        Self {
            marker: banners_marker(),
        }
    }
}

impl Setting for Gsettings {
    fn exists(&mut self) -> Option<bool> {
        if cfg!(test) {
            return Some(false);
        }
        match super::gsettings(&["list-keys", SCHEMA]) {
            Ran::Done(keys) => Some(keys.lines().any(|k| k.trim() == "show-banners")),
            Ran::Missing | Ran::Refused => Some(false),
            Ran::Stalled => None,
        }
    }

    fn get(&mut self) -> Option<bool> {
        match super::gsettings(&["get", SCHEMA, "show-banners"])
            .ok()?
            .trim()
        {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    fn set(&mut self, on: bool) -> bool {
        let value = if on { "true" } else { "false" };
        matches!(
            super::gsettings(&["set", SCHEMA, "show-banners", value]),
            Ran::Done(_)
        )
    }

    fn marked(&mut self) -> bool {
        self.marker
            .as_deref()
            .is_some_and(|m| m.symlink_metadata().is_ok())
    }

    fn mark(&mut self) -> bool {
        self.marker.as_deref().is_some_and(write_marker)
    }

    fn unmark(&mut self) -> bool {
        self.marker
            .as_deref()
            .is_none_or(|m| match std::fs::remove_file(m) {
                Ok(()) => true,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            })
    }
}

/// Bring GNOME's banners back if the marker says Sauron hid them. The
/// marker goes only once they're surely on again. True when nothing is
/// left to do.
fn restore(s: &mut dyn Setting) -> bool {
    if !s.marked() {
        return true;
    }
    let on = match s.get() {
        Some(true) => true,
        Some(false) => s.set(true) && s.get() == Some(true),
        None => false,
    };
    on && s.unmark()
}

/// Who may change GNOME's setting: the clock's thread that started last,
/// until it's told to stop. Stopping the clock takes it back at once, so a
/// thread still winding down can't switch the banners off again after
/// they were brought back.
#[derive(Default)]
struct Owner {
    /// Changes whenever a clock thread starts or is told to stop.
    epoch: u64,
    /// A clock thread holds it.
    live: bool,
    /// A thread is trying to bring the banners back.
    retrying: bool,
}

static OWNER: Mutex<Owner> = Mutex::new(Owner {
    epoch: 0,
    live: false,
    retrying: false,
});

fn lock(owner: &Mutex<Owner>) -> MutexGuard<'_, Owner> {
    owner.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many times a failed restore is tried again, waiting longer each
/// time: about nine minutes in all. After that the marker stays for the
/// next start.
const RESTORE_TRIES: u32 = 12;

/// Try to bring the banners back until it works, a clock thread takes the
/// setting again, or the tries run out.
fn retry_restore(owner: &Mutex<Owner>, s: &mut dyn Setting, mut sleep: impl FnMut(Duration)) {
    let mut backoff = Backoff::default();
    for _ in 0..RESTORE_TRIES {
        sleep(backoff.next());
        let mut o = lock(owner);
        if o.live || restore(s) {
            o.retrying = false;
            return;
        }
    }
    lock(owner).retrying = false;
}

/// Keep trying in the background, if no one is already.
fn retry_in_background(o: &mut Owner) {
    if o.retrying || cfg!(test) {
        return;
    }
    o.retrying = true;
    let spawned = std::thread::Builder::new()
        .name("gnome-banners".into())
        .spawn(|| retry_restore(&OWNER, &mut Gsettings::new(), std::thread::sleep));
    if spawned.is_err() {
        o.retrying = false;
    }
}

/// Put GNOME's banners back, if Sauron switched them off: when the clock
/// stops, and at start, for a session that ended without stopping it. The
/// clock's thread may not touch the setting after this.
pub fn restore_gnome_banners() {
    if cfg!(test) {
        return;
    }
    let mut o = lock(&OWNER);
    o.epoch += 1;
    o.live = false;
    if !restore(&mut Gsettings::new()) {
        retry_in_background(&mut o);
    }
}

/// What GNOME's `show-banners` should be. It's off while the island shows
/// the banners itself, and while the island's Do Not Disturb is on: GNOME's
/// Do Not Disturb is that same setting.
pub fn gnome_banners_wanted(island_shows: bool, dnd: bool) -> bool {
    !(island_shows || dnd)
}

/// How often to look whether someone else changed GNOME's setting (its Do
/// Not Disturb switch), while the island isn't hiding its banners.
const LOOK_AGAIN: Duration = Duration::from_secs(3);

/// Waits after a failure: 3 s, doubling up to a minute.
#[derive(Clone, Copy, Debug)]
struct Backoff {
    wait: Duration,
    until: Option<Instant>,
}

impl Backoff {
    const FIRST: Duration = Duration::from_secs(3);
    const MOST: Duration = Duration::from_secs(60);

    fn ready(&self, now: Instant) -> bool {
        self.until.is_none_or(|u| now >= u)
    }

    /// The next wait, each twice the last.
    fn next(&mut self) -> Duration {
        let wait = self.wait;
        self.wait = (wait * 2).min(Self::MOST);
        wait
    }

    fn failed(&mut self, now: Instant) {
        self.until = Some(now + self.next());
    }

    fn cleared(&mut self) {
        *self = Self::default();
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            wait: Self::FIRST,
            until: None,
        }
    }
}

/// Whether Sauron looks after GNOME's banners.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handling {
    /// Not known yet: gsettings didn't answer.
    Unknown,
    Yes,
    /// Not a GNOME desktop (no such setting, or no gsettings): never
    /// touched.
    Never,
    /// The clock was told to stop: bringing them back is the app's.
    Stopped,
}

/// GNOME's banners, kept in step with the island. They're hidden only while
/// the island shows notifications in their place, and come back when it
/// can't (no session, the screen locked, a window fullscreen) and when the
/// clock stops. While the island hides them, its moon is the only Do Not
/// Disturb switch: GNOME's writes the same setting, so Sauron can't see
/// it then. Otherwise turning GNOME's on or off turns the moon too.
pub struct GnomeBanners {
    setting: Box<dyn Setting>,
    owner: &'static Mutex<Owner>,
    /// The owner's epoch when this one started.
    mine: u64,
    handling: Handling,
    /// What the setting was when last read or set.
    seen: Option<bool>,
    /// Whether the marker says Sauron switched them off.
    marked: bool,
    next_look: Instant,
    /// After gsettings fails, how long before it's asked again.
    backoff: Backoff,
}

impl GnomeBanners {
    /// Starts from GNOME's setting: banners already off without the marker
    /// are GNOME's Do Not Disturb, and the island starts in it.
    pub fn new(tray: &mut Tray, now: Instant) -> Self {
        Self::with(Box::new(Gsettings::new()), &OWNER, tray, now)
    }

    fn with(
        setting: Box<dyn Setting>,
        owner: &'static Mutex<Owner>,
        tray: &mut Tray,
        now: Instant,
    ) -> Self {
        let mine = {
            let mut o = lock(owner);
            o.epoch += 1;
            o.live = true;
            o.epoch
        };
        let mut b = Self {
            setting,
            owner,
            mine,
            handling: Handling::Unknown,
            seen: None,
            marked: false,
            next_look: now,
            backoff: Backoff::default(),
        };
        b.begin(tray, now);
        b
    }

    /// Whether GNOME's setting is there, and where it stands.
    fn begin(&mut self, tray: &mut Tray, now: Instant) {
        match self.setting.exists() {
            Some(true) => {}
            Some(false) => {
                self.handling = Handling::Never;
                return;
            }
            None => {
                self.backoff.failed(now);
                return;
            }
        }
        self.handling = Handling::Yes;
        self.marked = self.setting.marked();
        self.seen = self.setting.get();
        if self.seen == Some(false) && !self.marked {
            tray.set_dnd(true);
        }
        if self.seen.is_none() {
            self.backoff.failed(now);
        }
        self.next_look = now + LOOK_AGAIN;
    }

    /// Keep GNOME's setting in step with the island; called on every pass
    /// of the clock's loop.
    pub fn sync(&mut self, island_shows: bool, tray: &mut Tray, now: Instant) {
        if !self.backoff.ready(now) {
            return;
        }
        match self.handling {
            Handling::Unknown => {
                self.begin(tray, now);
                if self.handling != Handling::Yes || !self.backoff.ready(now) {
                    return;
                }
            }
            Handling::Yes => {}
            Handling::Never | Handling::Stopped => return,
        }
        // GNOME's own switch, seen only while the island isn't hiding its
        // banners (then the setting is the island's).
        if !island_shows && now >= self.next_look {
            self.next_look = now + LOOK_AGAIN;
            let Some(actual) = self.setting.get() else {
                self.backoff.failed(now);
                return;
            };
            let flipped = match self.seen {
                Some(seen) => seen != actual,
                None => !actual && !self.marked,
            };
            if flipped {
                tray.set_dnd(!actual);
            }
            self.seen = Some(actual);
        }
        let want = gnome_banners_wanted(island_shows, tray.dnd);
        // Off for the island alone: Sauron's to bring back, so marked. Off
        // for Do Not Disturb: the person's, and it stays when Sauron stops.
        let mark = !want && !tray.dnd;
        if self.seen == Some(want) && self.marked == mark {
            return;
        }
        let owner = lock(self.owner);
        if owner.epoch != self.mine || !owner.live {
            // Told to stop: the app brings them back, never this thread.
            self.handling = Handling::Stopped;
            return;
        }
        if self.apply(want, mark) {
            self.backoff.cleared();
        } else {
            self.backoff.failed(now);
        }
    }

    /// Make GNOME's setting `want`, with the marker or without. The marker
    /// is written before the banners go off (without it they stay on), and
    /// removed only once they're surely back.
    fn apply(&mut self, want: bool, mark: bool) -> bool {
        if mark && !self.marked {
            if !self.setting.mark() {
                return false;
            }
            self.marked = true;
        }
        if self.seen != Some(want) {
            if !self.setting.set(want) || want && self.setting.get() != Some(true) {
                return false;
            }
            self.seen = Some(want);
        }
        if !mark && self.marked {
            if !self.setting.unmark() {
                return false;
            }
            self.marked = false;
        }
        true
    }
}

impl Drop for GnomeBanners {
    /// The clock stopped on its own: the banners come back now, unless the
    /// app already took the setting back.
    fn drop(&mut self) {
        let mut o = lock(self.owner);
        if self.handling != Handling::Yes || o.epoch != self.mine {
            return;
        }
        o.epoch += 1;
        o.live = false;
        if !restore(self.setting.as_mut()) && std::ptr::eq(self.owner, &OWNER) {
            retry_in_background(&mut o);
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
    /// Banners waiting their turn, and since when.
    queue: VecDeque<(Arc<Notice>, Instant)>,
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
    /// (a card or the panel is open), so it only counts. In Do Not Disturb
    /// its words aren't kept: only its app and time, for the dot and the
    /// count.
    pub fn add(&mut self, mut n: Notice, now: Instant, quiet: bool) {
        self.version += 1;
        if self.dnd {
            n.title.clear();
            n.body.clear();
        }
        let n = Arc::new(n);
        if n.replaces.is_some_and(|old| self.replace(old, &n)) {
            return;
        }
        if !n.transient {
            self.list.insert(0, n.clone());
            self.list.truncate(KEEP);
            self.unseen = (self.unseen + 1).min(self.list.len());
        }
        if self.dnd || quiet || !n.banner {
            return;
        }
        if self.banner.is_some() {
            if self.queue.len() >= WAIT_MOST {
                self.queue.pop_front();
            }
            self.queue.push_back((n, now))
        } else {
            self.banner = Some((n, now + HOLD, HOLD))
        }
    }

    /// An update takes the place of the one with key `old`, wherever it is:
    /// false when the island doesn't have it.
    fn replace(&mut self, old: u64, n: &Arc<Notice>) -> bool {
        let mut found = false;
        if let Some(o) = self.list.iter_mut().find(|o| o.key == old) {
            *o = n.clone();
            found = true;
        }
        if let Some((b, ..)) = self.banner.as_mut().filter(|(b, ..)| b.key == old) {
            *b = n.clone();
            found = true;
        }
        for (q, _) in self.queue.iter_mut().filter(|(q, _)| q.key == old) {
            *q = n.clone();
            found = true;
        }
        found
    }

    /// The next banner waiting that isn't too old to show.
    fn next_banner(&mut self, now: Instant) -> Option<(Arc<Notice>, Instant, Duration)> {
        while let Some((n, since)) = self.queue.pop_front() {
            if now.saturating_duration_since(since) < STALE {
                return Some((n, now + NEXT, NEXT));
            }
        }
        None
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
                self.banner = self.next_banner(now);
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
            self.banner = self.next_banner(now);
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
        self.queue.retain(|(q, _)| !Arc::ptr_eq(q, n));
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
        .unwrap()
        .0;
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
        let (n, replaces) = notice(a, SystemTime::now()).unwrap();
        assert_eq!(n.app, "Nautilus");
        assert_eq!(n.entry.as_deref(), Some("org.gnome.Nautilus"));
        assert_eq!((replaces, n.transient), (0, false));
        assert_eq!(tone("Chat"), tone("chat"), "an app keeps its colour");
        let a = Notice::example("Mail", "Hi", "there");
        let print = fingerprint(&a);
        assert_eq!(print, fingerprint(&Notice::example("Mail", "Hi", "there")));
        assert_ne!(print, fingerprint(&Notice::example("Mail", "Hi", "again")));
        // A transient one, and the id of the one it updates.
        let mut a = args("Chat", 7, "Typing", "");
        a.6.insert(
            "transient".into(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        let (n, replaces) = notice(a, SystemTime::now()).unwrap();
        assert_eq!((replaces, n.transient), (7, true));
    }

    #[test]
    fn markup_is_only_real_tags() {
        assert_eq!(plain("2 < 3 and 5 > 4"), "2 < 3 and 5 > 4");
        assert_eq!(plain("I <3 you"), "I <3 you");
        assert_eq!(plain("a<b"), "a<b");
        assert_eq!(plain("<bold>x</bold>"), "<bold>x</bold>");
        assert_eq!(plain("<b>bold</b> <I>it</I> <u>u</u>"), "bold it u");
        assert_eq!(
            plain(r#"<a href="https://x.org/?a=1&amp;b>2">link</a> done"#),
            "link done"
        );
        assert_eq!(
            plain("one<br>two<br/>three<p>four</p>"),
            "one two three four"
        );
        assert_eq!(plain(r#"<img src="a.png" alt="pic"/>see"#), "see");
        assert_eq!(plain(r#"<span weight="bold">hi</span>"#), "hi");
        // An unfinished tag is text, and so is everything after it.
        assert_eq!(plain("x <b y"), "x <b y");
        assert_eq!(plain("<b <i>z</i>"), "<b z");
        assert_eq!(plain("&lt;b&gt; stays"), "<b> stays");
    }

    #[test]
    fn long_text_is_cut_before_it_is_read() {
        assert_eq!(cut("héllo", 2), "hé");
        assert_eq!(cut("hé", 5), "hé");
        assert_eq!(cut("", 3), "");
        let long = "é".repeat(5000);
        let (n, _) = notice(args("Chat", 0, &long, &long), SystemTime::now()).unwrap();
        assert_eq!(n.title.chars().count(), TITLE_MOST);
        assert_eq!(n.body.chars().count(), BODY_MOST);
        let n = notice(args(&"a".repeat(500), 0, "x", ""), SystemTime::now())
            .unwrap()
            .0;
        assert_eq!(n.app.len(), NAME_MOST);
        // Markup past the cut can't swallow the rest.
        let tagged = format!("<b>{}</b>", "w ".repeat(3000));
        let n = notice(args("Chat", 0, "t", &tagged), SystemTime::now())
            .unwrap()
            .0;
        assert!(n.body.starts_with("w w") && n.body.chars().count() <= BODY_MOST);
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
    fn an_update_replaces_only_its_own() {
        let now = Instant::now();
        let mut t = Tray::default();
        let download = Notice::example("Zen", "10%", "");
        let key = download.key;
        t.add(download, now, false);
        t.add(Notice::example("Zen", "Tab crashed", ""), now, false);
        let mut n = Notice::example("Zen", "60%", "");
        n.replaces = Some(key);
        t.add(n, now, false);
        let titles: Vec<_> = t.list.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["Tab crashed", "60%"], "the other one stays");
        assert_eq!(t.unseen, 2);
        assert_eq!(t.banner(now, false).unwrap().title, "60%");
        assert_eq!(t.waiting(), 1);
        // One the island never had (or no longer has) is a new one.
        let mut n = Notice::example("Zen", "Done", "");
        n.replaces = Some(9_999_999);
        t.add(n, now, true);
        assert_eq!(t.list.len(), 3);
    }

    #[test]
    fn the_server_s_ids_lead_to_the_island_s_keys() {
        let mut ids = Ids::default();
        ids.asked(":1.5", 3, 10);
        ids.asked(":1.6", 3, 11);
        // The answer to the other caller's call, then to this one's.
        ids.answered(":1.6", 3, 41);
        ids.answered(":1.5", 3, 40);
        assert_eq!((ids.key(40), ids.key(41)), (Some(10), Some(11)));
        // An answer to a call never seen, and id 0, lead nowhere.
        ids.answered(":1.7", 9, 42);
        assert_eq!((ids.key(42), ids.key(0)), (None, None));
        // An update keeps the server's id: the newest key answers to it.
        ids.asked(":1.5", 4, 12);
        ids.answered(":1.5", 4, 40);
        assert_eq!(ids.key(40), Some(12));
        // Old ones are forgotten.
        for k in 0..1000u32 {
            ids.asked(":1.8", k, 100 + u64::from(k));
            ids.answered(":1.8", k, 1000 + k);
        }
        assert!(ids.given.len() as u64 <= IDS_MOST + 1);
        assert_eq!(ids.key(40), None);
        assert!(ids.asked.len() <= ASKED_MOST);
    }

    #[test]
    fn waiting_banners_are_capped_and_go_stale() {
        let now = Instant::now();
        let mut t = Tray::default();
        for i in 0..9 {
            t.add(Notice::example("Mail", &i.to_string(), ""), now, false);
        }
        assert_eq!(t.waiting(), WAIT_MOST, "the oldest waiting are dropped");
        assert_eq!(t.list.len(), 9, "all on the list");
        t.skip(now);
        assert_eq!(t.banner(now, false).unwrap().title, "4");
        // Long after, the rest are too old to show.
        t.skip(now + STALE + Duration::from_secs(1));
        assert_eq!(t.banner(now + STALE, false), None);
        assert_eq!(t.waiting(), 0);
    }

    #[test]
    fn transient_muted_and_do_not_disturb_ones() {
        let now = Instant::now();
        let mut t = Tray::default();
        let mut n = Notice::example("Files", "Copying", "");
        n.transient = true;
        t.add(n, now, false);
        assert_eq!(t.banner(now, false).unwrap().title, "Copying");
        assert!(t.list.is_empty() && t.unseen == 0, "not kept");
        let mut n = Notice::example("Chat", "Quiet", "");
        n.banner = false;
        t.add(n, now, false);
        assert_eq!((t.list.len(), t.waiting()), (1, 0), "list only");
        t.set_dnd(true);
        t.add(Notice::example("Chat", "Secret", "words"), now, false);
        assert_eq!(
            (t.list[0].app.as_str(), t.list[0].title.as_str()),
            ("Chat", "")
        );
        assert!(t.list[0].body.is_empty());
        assert_eq!(t.unseen, 2, "still counted");
    }

    #[test]
    fn gnome_s_per_app_settings_are_read_and_kept_a_while() {
        assert_eq!(
            app_settings_id("org.gnome.Nautilus").as_deref(),
            Some("org-gnome-nautilus")
        );
        assert_eq!(
            app_settings_id("com-maxrave-simpmusic-MainKt.desktop").as_deref(),
            Some("com-maxrave-simpmusic-mainkt")
        );
        assert_eq!(
            app_settings_id("zen.webapp-1b4b").as_deref(),
            Some("zen-webapp-1b4b")
        );
        assert_eq!(app_settings_id(""), None);
        let out = "org.gnome.desktop.notifications.application application-id 'discord.desktop'\n\
                   org.gnome.desktop.notifications.application enable true\n\
                   org.gnome.desktop.notifications.application show-banners false\n";
        assert_eq!(
            parse_app_rules(out),
            AppRules {
                enable: true,
                banners: false
            }
        );
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = asked.clone();
        let mut apps = AppSettings::new(move |id| {
            count.set(count.get() + 1);
            Some(AppRules {
                enable: id != "muted",
                banners: true,
            })
        });
        let now = Instant::now();
        assert!(!apps.rules(Some("muted"), now).enable);
        assert!(!apps.rules(Some("Muted.desktop"), now).enable);
        assert!(apps.rules(Some("org.gnome.Nautilus"), now).enable);
        assert!(apps.rules(None, now).enable, "no entry: allowed, not asked");
        assert_eq!(asked.get(), 2, "each app asked once");
        apps.rules(Some("muted"), now + RULES_FOR);
        assert_eq!(asked.get(), 3, "and again after a while");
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

    /// GNOME's setting and the marker, as tests make them behave.
    #[derive(Debug)]
    struct World {
        exists: Option<bool>,
        /// The setting; `None`: it can't be read.
        value: Option<bool>,
        set_works: bool,
        /// A set that "works" but doesn't stick.
        set_sticks: bool,
        mark_works: bool,
        marker: bool,
        calls: usize,
        /// The marker was there each time the banners went off.
        marked_when_off: Vec<bool>,
    }

    impl Default for World {
        fn default() -> Self {
            Self {
                exists: Some(true),
                value: Some(true),
                set_works: true,
                set_sticks: true,
                mark_works: true,
                marker: false,
                calls: 0,
                marked_when_off: Vec::new(),
            }
        }
    }

    #[derive(Clone, Default)]
    struct Fake(std::rc::Rc<std::cell::RefCell<World>>);

    impl Fake {
        fn w(&self) -> std::cell::RefMut<'_, World> {
            self.0.borrow_mut()
        }
        /// The setting, and whether the marker is there.
        fn state(&self) -> (Option<bool>, bool) {
            let w = self.w();
            (w.value, w.marker)
        }
    }

    impl Setting for Fake {
        fn exists(&mut self) -> Option<bool> {
            self.w().calls += 1;
            self.w().exists
        }
        fn get(&mut self) -> Option<bool> {
            self.w().calls += 1;
            self.w().value
        }
        fn set(&mut self, on: bool) -> bool {
            let mut w = self.w();
            w.calls += 1;
            if !w.set_works {
                return false;
            }
            if !on {
                let marked = w.marker;
                w.marked_when_off.push(marked);
            }
            if w.set_sticks {
                w.value = Some(on);
            }
            true
        }
        fn marked(&mut self) -> bool {
            self.w().marker
        }
        fn mark(&mut self) -> bool {
            let mut w = self.w();
            w.marker |= w.mark_works;
            w.mark_works
        }
        fn unmark(&mut self) -> bool {
            self.w().marker = false;
            true
        }
    }

    fn owner() -> &'static Mutex<Owner> {
        Box::leak(Box::new(Mutex::new(Owner::default())))
    }

    #[test]
    fn the_marker_comes_before_the_banners_go_off() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert_eq!(fake.w().value, Some(false));
        assert_eq!(fake.w().marked_when_off, [true]);
        // The island stops standing in: back on, and only then unmarked.
        b.sync(false, &mut tray, now);
        assert_eq!(fake.state(), (Some(true), false));
        // No marker, no hiding: GNOME's banners stay on.
        let fake = Fake::default();
        fake.w().mark_works = false;
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert_eq!(fake.w().value, Some(true));
        assert!(fake.w().marked_when_off.is_empty());
    }

    #[test]
    fn the_marker_stays_until_the_banners_are_surely_back() {
        let fake = Fake::default();
        {
            let mut w = fake.w();
            w.marker = true;
            w.value = Some(false);
            w.set_works = false;
        }
        assert!(!restore(&mut fake.clone()));
        assert!(fake.w().marker, "the set failed");
        fake.w().set_works = true;
        fake.w().set_sticks = false;
        assert!(!restore(&mut fake.clone()));
        assert!(fake.w().marker, "it didn't stick");
        fake.w().value = None;
        assert!(!restore(&mut fake.clone()));
        assert!(fake.w().marker, "it can't be read");
        fake.w().value = Some(false);
        fake.w().set_sticks = true;
        assert!(restore(&mut fake.clone()));
        assert_eq!(fake.state(), (Some(true), false));
        // Without the marker the setting is the person's: left alone.
        fake.w().value = Some(false);
        assert!(restore(&mut fake.clone()));
        assert_eq!(fake.w().value, Some(false));
    }

    #[test]
    fn a_failed_restore_is_tried_again_later() {
        let fake = Fake::default();
        {
            let mut w = fake.w();
            w.marker = true;
            w.value = Some(false);
            w.set_works = false;
        }
        let owner = owner();
        let mut waits = Vec::new();
        let f = fake.clone();
        retry_restore(owner, &mut fake.clone(), |d| {
            waits.push(d.as_secs());
            if waits.len() == 3 {
                f.w().set_works = true;
            }
        });
        assert_eq!(waits, [3, 6, 12]);
        assert_eq!(fake.state(), (Some(true), false));
        // Never working: it gives up after a while, the marker kept.
        fake.w().marker = true;
        fake.w().value = Some(false);
        fake.w().set_works = false;
        let mut slept = 0;
        retry_restore(owner, &mut fake.clone(), |d| slept += d.as_secs());
        assert!(fake.w().marker && (300..=900).contains(&slept), "{slept}");
        // A clock thread took the setting again: it stops at once.
        lock(owner).live = true;
        let before = fake.w().calls;
        retry_restore(owner, &mut fake.clone(), |_| {});
        assert_eq!(fake.w().calls, before);
    }

    #[test]
    fn once_told_to_stop_the_clock_never_hides_them_again() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        // The app stops the clock: it takes the setting back and restores.
        {
            let mut o = lock(owner);
            o.epoch += 1;
            o.live = false;
            assert!(restore(&mut fake.clone()));
        }
        assert_eq!(fake.w().value, Some(true));
        // The thread, still winding down, wants them off again: no.
        tray.set_dnd(true);
        b.sync(true, &mut tray, now);
        tray.set_dnd(false);
        b.sync(true, &mut tray, now);
        assert_eq!(fake.state(), (Some(true), false));
        assert_eq!(fake.w().marked_when_off.len(), 1);
        // Nor does it restore anything when it goes.
        fake.w().value = Some(false);
        drop(b);
        assert_eq!(fake.w().value, Some(false));
    }

    #[test]
    fn a_failing_setting_is_asked_again_only_after_a_wait() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        fake.w().set_works = false;
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        let ms = |n| now + Duration::from_millis(n);
        b.sync(true, &mut tray, now);
        let calls = fake.w().calls;
        // Every frame for the next three seconds: no new gsettings.
        for i in 0..180 {
            b.sync(true, &mut tray, ms(i * 16));
        }
        assert_eq!(fake.w().calls, calls);
        b.sync(true, &mut tray, ms(3000));
        assert_eq!(fake.w().calls, calls + 1, "then once");
        b.sync(true, &mut tray, ms(8000));
        assert_eq!(fake.w().calls, calls + 1, "then after 6 s");
        b.sync(true, &mut tray, ms(9000));
        assert_eq!(fake.w().calls, calls + 2);
        let mut w = Backoff::default();
        let waits: Vec<_> = (0..7).map(|_| w.next().as_secs()).collect();
        assert_eq!(waits, [3, 6, 12, 24, 48, 60, 60]);
        // It works again: back to every pass.
        fake.w().set_works = true;
        b.sync(true, &mut tray, ms(60_000));
        assert_eq!(fake.w().value, Some(false));
        assert!(b.backoff.ready(ms(60_000)));
    }

    #[test]
    fn without_gnome_the_setting_is_never_touched() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        fake.w().exists = Some(false);
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        for i in 0..10 {
            b.sync(i % 2 == 0, &mut tray, now + Duration::from_secs(i * 10));
        }
        assert_eq!(fake.w().calls, 1, "asked once whether it's there");
        assert!(!fake.w().marker);
    }

    #[test]
    fn gnome_s_do_not_disturb_counts_only_while_the_island_isn_t_hiding() {
        let (owner, now) = (owner(), Instant::now());
        // Off without the marker at start: GNOME's Do Not Disturb.
        let fake = Fake::default();
        fake.w().value = Some(false);
        let mut tray = Tray::default();
        let _b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        assert!(tray.dnd);
        // Off with the marker: Sauron's, left from before.
        let fake = Fake::default();
        fake.w().value = Some(false);
        fake.w().marker = true;
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        assert!(!tray.dnd);
        b.sync(true, &mut tray, now);
        // While it hides them, the setting isn't read for GNOME's switch.
        let calls = fake.w().calls;
        for s in 1..20 {
            b.sync(true, &mut tray, now + Duration::from_secs(s));
        }
        assert_eq!(fake.w().calls, calls);
        assert!(!tray.dnd);
        // Not hiding (the screen locked): GNOME's switch is the moon.
        let t = now + Duration::from_secs(30);
        b.sync(false, &mut tray, t);
        assert_eq!(fake.w().value, Some(true));
        fake.w().value = Some(false);
        b.sync(false, &mut tray, t + LOOK_AGAIN);
        assert!(tray.dnd, "turned on in GNOME");
        fake.w().value = Some(true);
        b.sync(false, &mut tray, t + LOOK_AGAIN * 2);
        assert!(!tray.dnd, "and off");
    }

    #[test]
    fn the_marker_is_written_afresh_and_never_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("sauron-marker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (marker, target) = (dir.join("gnome-banners-off"), dir.join("target"));
        assert!(write_marker(&marker));
        let mode = std::fs::metadata(&marker).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(write_marker(&marker), "a stale one is replaced");
        std::fs::remove_file(&marker).unwrap();
        std::fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, &marker).unwrap();
        assert!(write_marker(&marker));
        assert!(!std::fs::symlink_metadata(&marker).unwrap().is_symlink());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        let mut g = Gsettings {
            marker: Some(marker.clone()),
        };
        assert!(g.marked() && g.unmark() && !g.marked() && g.unmark());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
