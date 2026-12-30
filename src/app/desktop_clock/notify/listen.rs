//! The thread that listens on the session bus for notifications, and
//! hands what it hears on to the island. It also reads GNOME's per-app
//! notification settings.
use super::{
    apps::{desktop_name, lineage},
    fingerprint, island_banner,
    parse::{gtk_notice, notice, Args, GtkFields},
    Heard, Notice, ID_MOST, KEEP,
};
use futures_util::StreamExt;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

/// A notification seen again within this long is the same one, passed on.
const REPEAT: Duration = Duration::from_millis(1000);

/// The notification servers' names: the freedesktop one, and GNOME's for
/// GTK apps.
const FDO: &str = "org.freedesktop.Notifications";
const GTK: &str = "org.gtk.Notifications";
/// Where each server takes its calls: one to another object, the server
/// refuses.
const FDO_PATH: &str = "/org/freedesktop/Notifications";
const GTK_PATH: &str = "/org/gtk/Notifications";

/// Every app's call that shows a notification or takes one back, and the
/// servers' answers, which hold each one's id and say it was taken; the
/// server saying one was closed (by its app, or in GNOME's list), as the
/// server tells the app and as GNOME Shell, behind it, tells everyone (the
/// server tells only an app still running); and GNOME's settings being
/// written, for its Do Not Disturb switch; and the bus saying the server's
/// name changed hands, so the new one is asked who it is. Calls only to the
/// server's own object: one sent anywhere else the server refuses.
const MATCH_RULES: [&str; 9] = [
    "type='method_call',path='/org/freedesktop/Notifications',\
     interface='org.freedesktop.Notifications',member='Notify'",
    "type='method_return',sender='org.freedesktop.Notifications'",
    "type='method_return',sender='org.gtk.Notifications'",
    "type='method_call',path='/org/gtk/Notifications',\
     interface='org.gtk.Notifications',member='AddNotification'",
    "type='method_call',path='/org/gtk/Notifications',\
     interface='org.gtk.Notifications',member='RemoveNotification'",
    "type='signal',sender='org.freedesktop.Notifications',\
     interface='org.freedesktop.Notifications',member='NotificationClosed'",
    "type='signal',sender='org.gnome.Shell',\
     interface='org.freedesktop.Notifications',member='NotificationClosed'",
    "type='signal',interface='ca.desrt.dconf.Writer',member='Notify'",
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',\
     member='NameOwnerChanged',arg0='org.freedesktop.Notifications'",
];

/// How long the bus may take to say which process sent a notification.
const PID_ASK_MOST: Duration = Duration::from_millis(300);

/// The process behind a bus name, asked of the bus itself.
async fn sender_pid(bus: &zbus::Connection, name: &str) -> Option<u32> {
    let reply = tokio::time::timeout(
        PID_ASK_MOST,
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
    (!id.is_empty() && id.len() <= ID_MOST).then_some(id)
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

/// GNOME's schema for one app's notification settings.
const APP_SCHEMA: &str = "org.gnome.desktop.notifications.application";

/// An app's notification settings in GNOME, if they can be read.
fn gnome_app_rules(id: &str) -> Option<AppRules> {
    let at = format!("{APP_SCHEMA}:/org/gnome/desktop/notifications/application/{id}/");
    let out = super::super::gsettings(&["list-recursively", &at]).ok()?;
    Some(parse_app_rules(&out))
}

/// How long an app's settings are trusted before they're read again.
const APP_RULES_FOR: Duration = Duration::from_secs(60);

/// How many apps' settings are kept at once.
const APPS_KNOWN_MOST: usize = 128;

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
        let fresh = |at: &Instant| now.saturating_duration_since(*at) < APP_RULES_FOR;
        if let Some((rules, _)) = self.known.get(&id).filter(|(_, at)| fresh(at)) {
            return *rules;
        }
        if self.known.len() >= APPS_KNOWN_MOST {
            self.known.retain(|_, (_, at)| fresh(at));
        }
        let rules = (self.read)(&id).unwrap_or_default();
        if self.known.len() < APPS_KNOWN_MOST {
            self.known.insert(id, (rules, now));
        }
        rules
    }
}

/// How many calls wait for the server's answer, how long one may wait,
/// and how many of the server's ids are remembered.
const ASKED_MOST: usize = 32;
const ANSWER_MOST: Duration = Duration::from_secs(10);
const IDS_MOST: u64 = 256;

/// What a call asks a notification server.
#[derive(Debug)]
enum Call {
    /// Show this one; the server's id of the one it replaces (0 for none).
    Notify(Box<Notice>, u32),
    /// A GTK app shows this one, under its own id for it.
    Add(Box<Notice>, GtkId),
    /// A GTK app takes back its one with this id.
    Remove(GtkId),
}

impl Call {
    /// The server that has to take it, and its object the call must go to.
    fn server(&self) -> (&'static str, &'static str) {
        match self {
            Self::Notify(..) => (FDO, FDO_PATH),
            Self::Add(..) | Self::Remove(_) => (GTK, GTK_PATH),
        }
    }

    fn notice_mut(&mut self) -> Option<&mut Notice> {
        match self {
            Self::Notify(n, _) | Self::Add(n, _) => Some(n),
            Self::Remove(_) => None,
        }
    }
}

/// Calls seen on their way to a server, until it answers: only one it took
/// counts. Anyone can send a Notify call to any name, even its own, and
/// the bus shows it to Sauron all the same; one the server never answered
/// (sent elsewhere, or refused) is dropped.
#[derive(Default)]
struct Waiting(VecDeque<(String, u32, Instant, Call)>);

impl Waiting {
    /// `caller`'s call `serial` waits, from `now`. The oldest goes first
    /// when too many wait.
    fn wait(&mut self, caller: &str, serial: u32, call: Call, now: Instant) {
        if self.0.len() >= ASKED_MOST {
            self.0.pop_front();
        }
        self.0.push_back((caller.to_owned(), serial, now, call));
    }

    /// A server answered the call `serial` from `caller`: the call, if
    /// it waited.
    fn answered(&mut self, caller: &str, serial: u32) -> Option<Call> {
        let i = self
            .0
            .iter()
            .position(|(c, s, ..)| c == caller && *s == serial)?;
        self.0.remove(i).map(|(.., call)| call)
    }

    /// Calls never answered are dropped after a while.
    fn expire(&mut self, now: Instant) {
        self.0
            .retain(|(_, _, at, _)| now.saturating_duration_since(*at) < ANSWER_MOST);
    }
}

/// Whether a call went to the server: to its name, or to the connection
/// that owns it (`owner`, when it has one).
fn addressed_to(dest: Option<&str>, server: &str, owner: Option<&str>) -> bool {
    owner.is_some() && dest.is_some_and(|d| d == server || Some(d) == owner)
}

/// Whether the server's owner must be asked to tell where a call went: a
/// call to the server's name that waits for its answer needs none (the
/// answer says it got there).
fn needs_owner(dest: &str, server: &str, wants_answer: bool) -> bool {
    !(wants_answer && dest == server)
}

/// Whether a call can count: it went to the server (`server`, at its object
/// `object`), as far as its header and the server's `owner` tell. One sent
/// elsewhere (to the bus, to the sender itself, to another object) the
/// server never takes; nor is GNOME's own passing it on (to
/// "org.gnome.Shell") a second one. A call that wants an answer counts only
/// once the server gives it; one that wants none counts now.
fn counts(
    dest: &str,
    path: Option<&str>,
    (server, object): (&str, &str),
    wants_answer: bool,
    owner: Option<&str>,
) -> bool {
    path == Some(object)
        && (!needs_owner(dest, server, wants_answer) || addressed_to(Some(dest), server, owner))
}

/// The server's ids for notifications, learned from its answers and
/// matched to the island's keys: an update names the one it replaces by
/// that id, and the server names the one it closed by it.
#[derive(Default)]
struct ServerIds(HashMap<u32, u64>);

impl ServerIds {
    /// The server gave `id` to the notification with `key`.
    fn gave(&mut self, id: u32, key: u64) {
        if id == 0 {
            return;
        }
        self.0.insert(id, key);
        if self.0.len() as u64 > IDS_MOST {
            self.0.retain(|_, k| *k + IDS_MOST > key);
        }
    }

    /// The key of the notification the server knows as `id`.
    fn key(&self, id: u32) -> Option<u64> {
        self.0.get(&id).copied().filter(|_| id != 0)
    }

    /// The server closed `id`: the key it stood for, forgotten.
    fn closed(&mut self, id: u32) -> Option<u64> {
        self.0.remove(&id)
    }
}

/// Why the server closed a notification, as it says (freedesktop's
/// numbers). Only two mean it's gone for the person too: dismissed in
/// GNOME's list (or its app quit), and closed by its app. One that ran out
/// (1) is still the island's to keep: GNOME closes those itself, a
/// banner's time up or its own list full.
fn closed_for_good(reason: u32) -> bool {
    matches!(reason, 2 | 3)
}

/// Whether a write to GNOME's settings (dconf's `prefix` and the `paths`
/// under it) touched GNOME's banners setting, its Do Not Disturb switch.
fn touches_banners(prefix: &str, paths: &[String]) -> bool {
    const KEY: &str = "/org/gnome/desktop/notifications/show-banners";
    paths.iter().any(|p| {
        let path = format!("{prefix}{p}");
        path == KEY || path.ends_with('/') && KEY.starts_with(&path)
    })
}

/// What the listening thread keeps to tell what a notification the server
/// took means for the island.
struct Heed {
    /// The last one, and when: one seen again within `REPEAT` is the same,
    /// passed on.
    last: Option<(u64, Instant)>,
    ids: ServerIds,
    gtk_ids: GtkIds,
    apps: AppSettings,
}

impl Heed {
    fn new(apps: AppSettings) -> Self {
        Self {
            last: None,
            ids: ServerIds::default(),
            gtk_ids: GtkIds::default(),
            apps,
        }
    }

    /// A call the server took (`id`: the one its answer gave): what the
    /// island hears of it, if anything.
    fn taken(&mut self, call: Call, id: Option<u32>, now: Instant) -> Option<Heard> {
        let (mut n, replaces) = match call {
            Call::Remove(gtk_id) => {
                self.last = None;
                return self.gtk_ids.removed(&gtk_id).map(Heard::Gone);
            }
            Call::Notify(n, replaces) => (n, Err(replaces)),
            Call::Add(n, gtk_id) => (n, Ok(gtk_id)),
        };
        // Some desktops pass each notification on from one service to
        // another, so the same is seen twice: the second, moments later,
        // is dropped.
        let print = fingerprint(&n);
        if self
            .last
            .is_some_and(|(p, at)| p == print && now.saturating_duration_since(at) < REPEAT)
        {
            return None;
        }
        self.last = Some((print, now));
        // An app muted in GNOME's settings stays muted; one without banners
        // there only goes on the list, and so does a critical one.
        // Without a desktop entry, GNOME goes by the app's name.
        let entry = n.entry.as_deref().unwrap_or(&n.app);
        let rules = self.apps.rules(Some(entry), now);
        if !rules.enable {
            return None;
        }
        n.banner = island_banner(n.urgency, rules.banners);
        // An update to one the island knows replaces it; an unknown id is a
        // new one. A GTK app's names its own: the same id again is an
        // update.
        match replaces {
            Ok(gtk_id) => n.replaces = self.gtk_ids.added(gtk_id, n.key),
            Err(old) => {
                n.replaces = self.ids.key(old);
                if let Some(id) = id {
                    self.ids.gave(id, n.key);
                }
            }
        }
        Some(Heard::New(n))
    }

    /// The server closed its notification `id` for `reason`.
    fn closed(&mut self, id: u32, reason: u32) -> Option<Heard> {
        if !closed_for_good(reason) {
            return None;
        }
        self.last = None;
        self.ids.closed(id).map(Heard::Gone)
    }
}

/// Notifications heard on the bus, while the island shows them. Listening
/// starts and stops with Settings' "Show notifications in the island":
/// while it's off, nothing on the bus is read at all. GNOME's banners are
/// the clock's to hide and bring back (`GnomeBanners`), only while the
/// island can stand in for them.
pub struct Notices {
    running: Option<Listener>,
    /// Starts the listening thread (a stand-in in tests).
    start: fn() -> Listener,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            running: None,
            start: Listener::start,
        }
    }
}

#[cfg(test)]
impl Notices {
    /// One that hears what's put in the queue, with GNOME's server there.
    pub fn pretend() -> (Self, Arc<Mutex<VecDeque<Heard>>>) {
        let incoming = Incoming::default();
        let running = Listener {
            incoming: incoming.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            stands_in: Arc::new(AtomicBool::new(true)),
            thread: None,
        };
        let me = Self {
            running: Some(running),
            start: Listener::start,
        };
        (me, incoming)
    }
}

impl Notices {
    /// Listen while `on`, else not: the thread starts when it's turned on,
    /// and is told to stop when it's turned off. It isn't waited for: it
    /// ends on its own soon after, and the island never stalls on it.
    pub fn listen(&mut self, on: bool) {
        if on && self.running.is_none() {
            self.running = Some((self.start)());
        } else if !on {
            if let Some(mut l) = self.running.take() {
                l.stop.store(true, Ordering::Relaxed);
                l.thread = None;
            }
        }
    }

    /// Whether the island can stand in for the desktop's banners:
    /// notifications reach it, and the notification server is GNOME
    /// Shell's, the one whose banners Sauron can hide. Elsewhere (KDE,
    /// Xfce) the island only keeps its list: the desktop's own popups
    /// can't be hidden, and each would show twice.
    pub fn stands_in(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|l| l.stands_in.load(Ordering::Relaxed))
    }

    /// What was heard since the last look, oldest first.
    pub fn take(&self) -> Vec<Heard> {
        self.running.as_ref().map_or_else(Vec::new, |l| {
            let mut q = l.incoming.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *q).into()
        })
    }
}

/// What the listening thread heard, waiting for the island's next look.
type Incoming = Arc<Mutex<VecDeque<Heard>>>;

/// The link to the listening thread. Dropping it ends the thread: the clock
/// waits a moment for it when it stops, never longer.
struct Listener {
    incoming: Incoming,
    stop: Arc<AtomicBool>,
    /// The bus lets Sauron listen, and the server is GNOME Shell's: only
    /// then can the island stand in for GNOME's banners.
    stands_in: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// The bus listened on: the session's, or (in tests) one at an address.
#[derive(Clone, Debug)]
enum Bus {
    Session,
    #[cfg(test)]
    At(String),
}

impl Bus {
    async fn connect(&self) -> zbus::Result<zbus::Connection> {
        match self {
            Self::Session => zbus::Connection::session().await,
            #[cfg(test)]
            Self::At(address) => {
                zbus::connection::Builder::address(address.as_str())?
                    .build()
                    .await
            }
        }
    }
}

impl Listener {
    fn start() -> Self {
        Self::start_on(Bus::Session)
    }

    fn start_on(bus: Bus) -> Self {
        let incoming = Incoming::default();
        let stop = Arc::new(AtomicBool::new(false));
        let stands_in = Arc::new(AtomicBool::new(false));
        let (thread_incoming, thread_stop, thread_stands_in) =
            (incoming.clone(), stop.clone(), stands_in.clone());
        let thread = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                // However the thread ends, even by a crash, the island no
                // longer stands in: GNOME's banners come back.
                let _done = NotListening(&thread_stands_in);
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    rt.block_on(listen(bus, thread_incoming, thread_stop, &thread_stands_in));
                }
            })
            .ok();
        Self {
            incoming,
            stop,
            stands_in,
            thread,
        }
    }
}

/// Says the island no longer stands in when dropped, which also happens when
/// the listening thread unwinds from a crash.
struct NotListening<'a>(&'a AtomicBool);

impl Drop for NotListening<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// How long the clock waits for the listening thread to end when it stops.
/// It ends within [`STOP_CHECK`] and an answer it's waiting for; on a
/// session bus that has stalled it may not, and is left to end on its own:
/// nothing after the clock stops needs it gone.
const STOP_WAIT: Duration = Duration::from_secs(1);

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let Some(t) = self.thread.take() else {
            return;
        };
        let end = Instant::now() + STOP_WAIT;
        while !t.is_finished() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        if t.is_finished() {
            let _ = t.join();
        }
    }
}

/// How many GTK notifications' ids are remembered, to match an update or
/// a withdrawal to the island's key.
const GTK_IDS_MOST: usize = 256;

/// A GTK notification's id: the app's id, and the app's own id for it.
type GtkId = (String, String);

/// GTK notifications' ids, matched to the island's keys: a GTK app names
/// the one it updates or takes back by its id.
#[derive(Default)]
struct GtkIds(HashMap<GtkId, u64>);

impl GtkIds {
    /// The app took back `id`: the island's key for it, if known.
    fn removed(&mut self, id: &GtkId) -> Option<u64> {
        self.0.remove(id)
    }

    /// `id` now stands for the notification with `key`: the key it stood
    /// for before, if any, which this one updates.
    fn added(&mut self, id: GtkId, key: u64) -> Option<u64> {
        let replaced = self.0.get(&id).copied();
        if self.0.len() >= GTK_IDS_MOST {
            let oldest = key.saturating_sub(GTK_IDS_MOST as u64);
            self.0.retain(|_, k| *k > oldest);
        }
        self.0.insert(id, key);
        replaced
    }
}

/// How many GTK apps' names are kept before they're all read again.
const NAMES_KNOWN_MOST: usize = 128;

/// Each GTK app's name, read from its desktop entry once.
#[derive(Default)]
struct AppNames(HashMap<String, Option<String>>);

impl AppNames {
    fn of(&mut self, app_id: &str) -> Option<String> {
        if let Some(n) = self.0.get(app_id) {
            return n.clone();
        }
        if self.0.len() >= NAMES_KNOWN_MOST {
            self.0.clear();
        }
        let n = desktop_name(app_id);
        self.0.insert(app_id.to_owned(), n.clone());
        n
    }
}

/// How many notifications taken back may wait for the island. Each names
/// one whose id the listener still remembers (a few hundred at most), so
/// far fewer ever wait: this only bounds the queue.
const GONE_WAIT_MOST: usize = 1024;

/// Keep what was heard for the island until it looks. In a burst between
/// two looks, the newest `KEEP` notifications wait (the island keeps no
/// more), the oldest making room. One taken back is never dropped: if it
/// still waits, it never shows, and what it replaced goes instead. GNOME's
/// banners setting written waits once however often it was.
fn hand_on(incoming: &Mutex<VecDeque<Heard>>, h: Heard) {
    let mut q = incoming.lock().unwrap_or_else(|e| e.into_inner());
    match h {
        Heard::New(_) => {
            make_room(&mut q, KEEP, |h| matches!(h, Heard::New(_)));
            q.push_back(h);
        }
        Heard::Gone(key) => {
            let mut gone = Some(key);
            while let Some(key) = gone {
                let waiting = q
                    .iter()
                    .position(|h| matches!(h, Heard::New(n) if n.key == key));
                match waiting.and_then(|i| q.remove(i)) {
                    Some(Heard::New(n)) => gone = n.replaces,
                    _ => {
                        make_room(&mut q, GONE_WAIT_MOST, |h| matches!(h, Heard::Gone(_)));
                        q.push_back(Heard::Gone(key));
                        gone = None;
                    }
                }
            }
        }
        Heard::BannersSetting => {
            if !q.iter().any(|h| matches!(h, Heard::BannersSetting)) {
                q.push_back(h);
            }
        }
    }
}

/// Room for one more of a kind (`is`) that may wait at most `most` at a
/// time: the oldest of it goes.
fn make_room(q: &mut VecDeque<Heard>, most: usize, is: impl Fn(&Heard) -> bool) {
    if q.iter().filter(|h| is(h)).count() >= most {
        if let Some(i) = q.iter().position(is) {
            q.remove(i);
        }
    }
}

/// A call to a notification server, read. None for any other call, or
/// one that can't be read.
fn read_call(
    msg: &zbus::Message,
    gtk: bool,
    member: Option<&str>,
    names: &mut AppNames,
) -> Option<Call> {
    match member {
        Some("AddNotification") if gtk => {
            let Ok((app, id, GtkFields(fields))) =
                msg.body().deserialize::<(String, String, GtkFields)>()
            else {
                return None;
            };
            let n = gtk_notice(&app, &fields, SystemTime::now(), &mut |a| names.of(a))?;
            Some(Call::Add(Box::new(n), (app, id)))
        }
        Some("RemoveNotification") if gtk => {
            let (app, id) = msg.body().deserialize::<(String, String)>().ok()?;
            Some(Call::Remove((app, id)))
        }
        Some("Notify") if !gtk => {
            let Ok(args) = msg.body().deserialize::<Args>() else {
                return None;
            };
            let (n, replaces) = notice(args, SystemTime::now())?;
            Some(Call::Notify(Box::new(n), replaces))
        }
        _ => None,
    }
}

/// How long the bus, or a notification server, may take to answer Sauron.
const ASK_MOST: Duration = Duration::from_millis(500);

/// The connection that owns a bus name, asked of the bus itself.
async fn name_owner(bus: &zbus::Connection, name: &str) -> Option<String> {
    let reply = tokio::time::timeout(
        ASK_MOST,
        bus.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(name,),
        ),
    )
    .await
    .ok()?
    .ok()?;
    reply.body().deserialize::<String>().ok()
}

/// The notification server's name for itself, asked of the connection
/// that owns the server's name (`owner`); None when it doesn't answer in
/// time. Never asked of the name itself: the bus would start a server to
/// answer (dunst, xfce4-notifyd) where none runs, and that one could take
/// the name before GNOME Shell does.
async fn server_name(bus: &zbus::Connection, owner: &str) -> Option<String> {
    let server = zbus::Proxy::new(bus, owner, FDO_PATH, FDO).await.ok()?;
    let asked = server.call_with_flags::<_, _, (String, String, String, String)>(
        "GetServerInformation",
        zbus::proxy::MethodFlags::NoAutoStart.into(),
        &(),
    );
    let (name, ..) = tokio::time::timeout(ASK_MOST, asked).await.ok()?.ok()??;
    Some(name)
}

/// How often the listener looks who owns the server's name: it learns a
/// server that came late, or was too busy to answer, and one that took
/// the name over. The bus saying the name changed hands is heard at once.
const SERVER_CHECK: Duration = Duration::from_secs(2);

/// The notification server, as the listener knows it: the connection that
/// owns its name, and its name for itself (None until it answers).
#[derive(Default)]
struct Server {
    owner: Option<String>,
    name: Option<String>,
}

impl Server {
    /// Look again who serves notifications. The bus is asked who owns the
    /// name (which never starts a server), and only a new owner, or one
    /// that hasn't answered yet, is asked its name. While no one owns it
    /// (GNOME Shell restarting), what was known stays.
    async fn look(&mut self, ask: &zbus::Connection) {
        let Some(owner) = name_owner(ask, FDO).await else {
            return;
        };
        if self.owner.as_deref() == Some(owner.as_str()) && self.name.is_some() {
            return;
        }
        self.name = server_name(ask, &owner).await;
        self.owner = Some(owner);
    }
}

/// Whether a signal is the bus saying the server's name changed hands.
fn server_changed(msg: &zbus::Message) -> bool {
    let header = msg.header();
    header.sender().is_some_and(|s| s == "org.freedesktop.DBus")
        && header.member().is_some_and(|m| m == "NameOwnerChanged")
        && msg
            .body()
            .deserialize::<(&str, &str, &str)>()
            .is_ok_and(|(name, ..)| name == FDO)
}

/// Whether the island stands in for the server's banners: only GNOME
/// Shell's can be hidden. Under any other (KDE, Xfce), or none known, the
/// desktop's own popups show and the island only keeps the list.
fn stands_in_for(server: Option<&str>) -> bool {
    server.is_some_and(is_gnome_shell)
}

/// GNOME Shell's name for itself as a notification server: "gnome-shell"
/// (older ones say "GNOME Shell").
fn is_gnome_shell(name: &str) -> bool {
    let plain: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    plain == "gnomeshell"
}

/// How often the listening thread looks whether it's told to stop.
const STOP_CHECK: Duration = Duration::from_millis(400);

/// How long connecting to the bus and being let listen may take: long, as
/// a busy login may be slow, and the thread isn't started again. A session
/// bus that has stalled never answers: the thread then ends. Told to stop
/// meanwhile, it ends at once.
const CONNECT_MOST: Duration = Duration::from_secs(30);

/// `f`'s result, unless it takes longer than `most` or the thread is told
/// to stop first.
async fn unless_stopped<F: std::future::Future>(
    stop: &AtomicBool,
    most: Duration,
    f: F,
) -> Option<F::Output> {
    let mut f = std::pin::pin!(f);
    let end = Instant::now() + most;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if stop.load(Ordering::Relaxed) || left.is_zero() {
            return None;
        }
        if let Ok(out) = tokio::time::timeout(left.min(STOP_CHECK), &mut f).await {
            return Some(out);
        }
    }
}

/// The listening connection, a second one to ask the bus things (a
/// monitor can't ask anything), and what the first hears.
type Monitor = (
    zbus::Connection,
    Option<zbus::Connection>,
    zbus::MessageStream,
);

/// Connect to the bus as a monitor of notifications. None when the bus
/// won't let Sauron listen (GNOME keeps showing them).
async fn monitor(at: &Bus) -> Option<Monitor> {
    let bus = at.connect().await.ok()?;
    let ask = at.connect().await.ok();
    let stream = zbus::MessageStream::from(&bus);
    bus.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus.Monitoring"),
        "BecomeMonitor",
        &(&MATCH_RULES[..], 0u32),
    )
    .await
    .ok()?;
    Some((bus, ask, stream))
}

async fn listen(at: Bus, incoming: Incoming, stop: Arc<AtomicBool>, stands_in: &AtomicBool) {
    let Some(Some((_bus, ask, mut stream))) =
        unless_stopped(&stop, CONNECT_MOST, monitor(&at)).await
    else {
        return;
    };
    // Which server it is: asked now, again every little while, and at once
    // when its name changes hands.
    let mut server = Server::default();
    let mut look_at = Instant::now();
    let mut waiting = Waiting::default();
    let mut heed = Heed::new(AppSettings::new(gnome_app_rules));
    let mut names = AppNames::default();
    while !stop.load(Ordering::Relaxed) {
        if let Some(ask) = ask.as_ref().filter(|_| Instant::now() >= look_at) {
            server.look(ask).await;
            stands_in.store(stands_in_for(server.name.as_deref()), Ordering::Relaxed);
            look_at = Instant::now() + SERVER_CHECK;
        }
        waiting.expire(Instant::now());
        let msg = match tokio::time::timeout(STOP_CHECK, stream.next()).await {
            Err(_) => continue,
            Ok(None) => break,
            Ok(Some(Err(_))) => continue,
            Ok(Some(Ok(msg))) => msg,
        };
        let heard = match msg.header().message_type() {
            zbus::message::Type::MethodReturn => answer(&msg, &mut waiting, &mut heed),
            zbus::message::Type::Signal if server_changed(&msg) => {
                look_at = Instant::now();
                None
            }
            zbus::message::Type::Signal => signal(&msg, &mut heed),
            zbus::message::Type::MethodCall => {
                call(&msg, ask.as_ref(), &mut waiting, &mut heed, &mut names).await
            }
            _ => None,
        };
        if let Some(h) = heard {
            hand_on(&incoming, h);
        }
    }
}

/// A server's answer to a call: the call it took, if one waited for it.
fn answer(msg: &zbus::Message, waiting: &mut Waiting, heed: &mut Heed) -> Option<Heard> {
    let header = msg.header();
    let (to, serial) = (header.destination()?, header.reply_serial()?);
    let call = waiting.answered(to.as_str(), serial.get())?;
    // A Notify call's answer is the notification's id.
    let id = msg.body().deserialize::<u32>().ok();
    heed.taken(call, id, Instant::now())
}

/// A signal: the server closed a notification, or GNOME's settings were
/// written.
fn signal(msg: &zbus::Message, heed: &mut Heed) -> Option<Heard> {
    let header = msg.header();
    match header.member()?.as_str() {
        "NotificationClosed" => {
            let (id, reason) = msg.body().deserialize::<(u32, u32)>().ok()?;
            heed.closed(id, reason)
        }
        "Notify" => {
            let (prefix, paths, _tag) = msg
                .body()
                .deserialize::<(String, Vec<String>, String)>()
                .ok()?;
            touches_banners(&prefix, &paths).then_some(Heard::BannersSetting)
        }
        _ => None,
    }
}

/// A call to a notification server: if it went there, it waits for the
/// server's answer, or, when its sender wants none, counts now.
async fn call(
    msg: &zbus::Message,
    ask: Option<&zbus::Connection>,
    waiting: &mut Waiting,
    heed: &mut Heed,
    names: &mut AppNames,
) -> Option<Heard> {
    let header = msg.header();
    let gtk = header.interface().map(|i| i.as_str()) == Some(GTK);
    let member = header.member().map(|m| m.as_str().to_owned());
    // A call that crashes its reading is dropped, not the listening:
    // otherwise every notification after it would be lost, GNOME's
    // banners still off.
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        read_call(msg, gtk, member.as_deref(), names)
    }));
    let mut call = read.ok().flatten()?;
    let from = header.sender()?.as_str().to_owned();
    // Only a call to the server counts. The connection owning it is asked
    // only when the name alone can't tell.
    let server = call.server();
    let dest = header.destination()?.as_str().to_owned();
    let path = header.path().map(|p| p.as_str().to_owned());
    let wants_answer = !msg
        .primary_header()
        .flags()
        .contains(zbus::message::Flags::NoReplyExpected);
    let owner = match ask {
        Some(ask) if needs_owner(&dest, server.0, wants_answer) => name_owner(ask, server.0).await,
        _ => None,
    };
    if !counts(
        &dest,
        path.as_deref(),
        server,
        wants_answer,
        owner.as_deref(),
    ) {
        return None;
    }
    // Asked at once: a sender like notify-send is gone moments later.
    if let (Some(ask), Some(n)) = (ask, call.notice_mut()) {
        if let Some(pid) = sender_pid(ask, &from).await {
            n.pids = lineage(pid);
        }
    }
    // It counts once the server answers it, if it doesn't refuse it. GTK
    // apps send theirs wanting no answer: those count now.
    if wants_answer {
        let serial = msg.primary_header().serial_num().get();
        waiting.wait(&from, serial, call, Instant::now());
        return None;
    }
    heed.taken(call, None, Instant::now())
}

#[cfg(test)]
mod tests {
    use super::super::Urgency;
    use super::*;
    use zbus::zvariant::{StructureBuilder, Value};

    /// A stand-in for the listening thread: it says it listens, hears
    /// nothing, and ends when told.
    fn quiet_listener() -> Listener {
        let stop = Arc::new(AtomicBool::new(false));
        let stands_in = Arc::new(AtomicBool::new(true));
        let (told, said) = (stop.clone(), stands_in.clone());
        let thread = std::thread::spawn(move || {
            while !told.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            said.store(false, Ordering::Relaxed);
        });
        Listener {
            incoming: Arc::default(),
            stop,
            stands_in,
            thread: Some(thread),
        }
    }

    #[test]
    fn the_bus_is_listened_to_only_while_the_island_shows_notifications() {
        let mut n = Notices {
            running: None,
            start: quiet_listener,
        };
        // Off from the start: nothing listens, and GNOME keeps its banners.
        n.listen(false);
        assert!(n.running.is_none() && !n.stands_in());
        // Turned on: one thread, however often it's said.
        n.listen(true);
        assert!(n.stands_in());
        let first = n.running.as_ref().unwrap().stop.clone();
        n.listen(true);
        assert!(Arc::ptr_eq(&first, &n.running.as_ref().unwrap().stop));
        // Turned off: told to stop at once, and not waited for.
        n.listen(false);
        assert!(!n.stands_in() && first.load(Ordering::Relaxed));
        assert!(n.take().is_empty());
        // On again: a new one.
        n.listen(true);
        assert!(n.stands_in());
        assert!(!Arc::ptr_eq(&first, &n.running.as_ref().unwrap().stop));
    }

    /// A Notify call with these hints, as the bus hands it over.
    fn notify_call(hints: Vec<(&str, Value<'static>)>) -> zbus::Message {
        notify_call_saying("hi", hints)
    }

    fn notify_call_saying(body: &str, hints: Vec<(&str, Value<'static>)>) -> zbus::Message {
        let hints: HashMap<&str, Value> = hints.into_iter().collect();
        let body = (
            "Chat",
            0u32,
            "",
            "Mouad",
            body,
            vec!["default", "Open"],
            hints,
            -1i32,
        );
        zbus::Message::method_call("/org/freedesktop/Notifications", "Notify")
            .unwrap()
            .interface("org.freedesktop.Notifications")
            .unwrap()
            .build(&body)
            .unwrap()
    }

    fn image_data(w: i32, h: i32, stride: i32, data: Vec<u8>) -> Value<'static> {
        Value::Structure(
            StructureBuilder::new()
                .add_field(w)
                .add_field(h)
                .add_field(stride)
                .add_field(false)
                .add_field(8i32)
                .add_field(3i32)
                .add_field(data)
                .build()
                .unwrap(),
        )
    }

    fn read(msg: &zbus::Message, gtk: bool, member: &str) -> Option<Notice> {
        match read_call(msg, gtk, Some(member), &mut AppNames::default())? {
            Call::Notify(n, _) | Call::Add(n, _) => Some(*n),
            Call::Remove(_) => None,
        }
    }

    #[test]
    fn a_bad_or_huge_notification_is_dropped_not_the_listening() {
        // A negative row stride once panicked this thread: now the picture
        // is none and the notification still shows.
        let n = read(
            &notify_call(vec![("image-data", image_data(1, 2, -1, vec![0; 8]))]),
            false,
            "Notify",
        )
        .unwrap();
        assert_eq!((n.title.as_str(), n.picture.is_none()), ("Mouad", true));
        // A good one, beside a large byte list under another name (stepped
        // over, never made into values).
        let n = read(
            &notify_call(vec![
                ("image-data", image_data(2, 2, 6, vec![50; 12])),
                ("x-junk", Value::from(vec![0u8; 64 << 10])),
            ]),
            false,
            "Notify",
        )
        .unwrap();
        assert_eq!(n.picture.map(|p| p.side), Some(2));
    }

    #[test]
    fn a_picture_larger_than_any_read_is_left_out_not_the_notification() {
        use zbus::zvariant::SerializeValue;
        // Built as bytes: a `Value` would make one for each byte.
        type Pixels = (i32, i32, i32, bool, i32, i32, Vec<u8>);
        let call = |pictures: &[(&'static str, &Pixels)]| {
            let hints: HashMap<&str, SerializeValue<Pixels>> = pictures
                .iter()
                .map(|(k, p)| (*k, SerializeValue(*p)))
                .collect();
            let body = (
                "Shot",
                0u32,
                "",
                "Mouad",
                "hi",
                Vec::<&str>::new(),
                hints,
                -1i32,
            );
            zbus::Message::method_call("/org/freedesktop/Notifications", "Notify")
                .unwrap()
                .interface("org.freedesktop.Notifications")
                .unwrap()
                .build(&body)
                .unwrap()
        };
        // A screenshot sent whole as pixels: 2304x2304 RGBA, over 20 MB.
        let side = 2304;
        let huge: Pixels = (
            side,
            side,
            side * 4,
            true,
            8,
            4,
            vec![9; (side * side * 4) as usize],
        );
        let small: Pixels = (2, 2, 8, true, 8, 4, vec![50; 16]);
        let msg = call(&[("image-data", &huge)]);
        assert!(msg.body().len() > 20 << 20);
        let n = read(&msg, false, "Notify").expect("the notification shows");
        assert_eq!((n.title.as_str(), n.picture.is_none()), ("Mouad", true));
        // Another picture it sends stands in.
        let n = read(
            &call(&[("image-data", &huge), ("icon_data", &small)]),
            false,
            "Notify",
        )
        .unwrap();
        assert_eq!(n.picture.map(|p| p.side), Some(2));
        // A chat app's 1200x800 picture is read, and made small.
        let (w, h) = (1200, 800);
        let photo: Pixels = (w, h, w * 3, false, 8, 3, vec![70; (w * h * 3) as usize]);
        let n = read(&call(&[("image-data", &photo)]), false, "Notify").unwrap();
        assert_eq!(n.picture.map(|p| p.side), Some(80));
    }

    #[test]
    fn a_gtk_app_id_that_is_a_path_is_refused() {
        let call = |app: &str| {
            let fields: HashMap<&str, Value> = [("title", Value::from("Hi"))].into();
            zbus::Message::method_call("/org/gtk/Notifications", "AddNotification")
                .unwrap()
                .interface("org.gtk.Notifications")
                .unwrap()
                .build(&(app, "id-1", fields))
                .unwrap()
        };
        assert!(read(&call("org.example.Chat"), true, "AddNotification").is_some());
        assert_eq!(read(&call("../../../tmp/x"), true, "AddNotification"), None);
    }

    #[test]
    fn a_crash_while_listening_brings_gnome_s_banners_back() {
        let listening = Arc::new(AtomicBool::new(true));
        let flag = listening.clone();
        let crashed = std::thread::spawn(move || {
            let _done = NotListening(&flag);
            panic!("a bad notification");
        })
        .join();
        assert!(crashed.is_err());
        assert!(!listening.load(Ordering::Relaxed));
    }

    /// What the island hears, as GNOME's settings allow every app.
    fn heed() -> Heed {
        Heed::new(AppSettings::new(|_| None))
    }

    fn notify(title: &str, replaces: u32) -> Call {
        Call::Notify(Box::new(Notice::example("Chat", title, "")), replaces)
    }

    fn new_one(h: Option<Heard>) -> Notice {
        match h {
            Some(Heard::New(n)) => *n,
            other => panic!("not a new one: {other:?}"),
        }
    }

    #[test]
    fn only_a_call_the_server_answered_shows() {
        let (mut waiting, mut heed, now) = (Waiting::default(), heed(), Instant::now());
        // Sent to the bus itself, or to the sender's own name: the bus
        // shows it to Sauron, but no server answers it. It's never heard.
        waiting.wait(":1.9", 4, notify("Fake bank", 0), now);
        // The real one, answered by the server with its id.
        waiting.wait(":1.5", 3, notify("Ana", 0), now);
        assert!(waiting.answered(":1.6", 3).is_none(), "another caller's");
        let call = waiting.answered(":1.5", 3).expect("it waited");
        let ana = new_one(heed.taken(call, Some(40), now));
        assert_eq!(ana.title, "Ana");
        assert!(waiting.answered(":1.5", 3).is_none(), "answered once");
        // The one never answered goes after a while.
        waiting.expire(now + ANSWER_MOST);
        assert!(waiting.0.is_empty());
        // Too many waiting: the oldest go first.
        for serial in 0..(ASKED_MOST as u32 + 5) {
            waiting.wait(":1.7", serial, notify("x", 0), now);
        }
        assert_eq!(waiting.0.len(), ASKED_MOST);
        assert!(waiting.answered(":1.7", 0).is_none());
        assert!(waiting.answered(":1.7", ASKED_MOST as u32 + 4).is_some());
    }

    #[test]
    fn a_call_counts_only_if_it_went_to_the_server() {
        let gnome = Some(":1.20");
        assert!(addressed_to(Some(GTK), GTK, gnome));
        assert!(addressed_to(Some(":1.20"), GTK, gnome), "its owner");
        assert!(!addressed_to(Some("org.freedesktop.DBus"), GTK, gnome));
        assert!(!addressed_to(Some(":1.9"), GTK, gnome), "the sender's own");
        assert!(!addressed_to(None, GTK, gnome));
        assert!(!addressed_to(Some(GTK), GTK, None), "no server runs");
        // GNOME 42 passes each Notify call on to GNOME Shell: not another.
        assert!(!addressed_to(Some("org.gnome.Shell"), FDO, Some(":1.30")));
    }

    #[test]
    fn a_call_counts_only_at_the_server_s_own_name_and_object() {
        let (fdo, gtk) = ((FDO, FDO_PATH), (GTK, GTK_PATH));
        let (server, at) = (Some(":1.20"), Some(FDO_PATH));
        // Wanting an answer, to the server's name: it counts once answered,
        // whoever owns the name.
        assert!(!needs_owner(FDO, FDO, true));
        assert!(counts(FDO, at, fdo, true, None));
        // Wanting none (as GTK apps send theirs): the owner tells.
        assert!(needs_owner(FDO, FDO, false) && needs_owner(":1.20", FDO, true));
        assert!(counts(FDO, at, fdo, false, server));
        assert!(counts(":1.20", at, fdo, false, server), "its owner");
        assert!(counts(":1.20", at, fdo, true, server));
        assert!(!counts(FDO, at, fdo, false, None), "no server runs");
        // Sent elsewhere: to the bus, or to the sender itself.
        assert!(!counts("org.freedesktop.DBus", at, fdo, false, server));
        assert!(!counts(":1.9", at, fdo, true, server));
        // To the right name, at another object: the server refuses it, and
        // one wanting no answer says nothing of it.
        assert!(!counts(FDO, Some("/nope"), fdo, false, server));
        assert!(!counts(FDO, Some("/nope"), fdo, true, server));
        assert!(!counts(FDO, None, fdo, false, server));
        assert!(!counts(GTK, Some("/nope"), gtk, false, server));
        assert!(!counts(GTK, at, gtk, false, server), "the other server's");
        assert!(counts(GTK, Some(GTK_PATH), gtk, false, server));
        // And the bus shows Sauron only calls to the servers' objects.
        for rule in MATCH_RULES.iter().filter(|r| r.contains("method_call")) {
            assert!(
                rule.contains(&format!("path='{FDO_PATH}'"))
                    || rule.contains(&format!("path='{GTK_PATH}'"))
            );
        }
    }

    #[test]
    fn the_server_s_ids_lead_to_the_island_s_keys() {
        let (mut heed, now) = (heed(), Instant::now());
        let first = new_one(heed.taken(notify("10%", 0), Some(40), now));
        // An update names the one it replaces by the server's id.
        let later = now + REPEAT;
        let update = new_one(heed.taken(notify("60%", 40), Some(40), later));
        assert_eq!(update.replaces, Some(first.key));
        // The newest key answers to the id; id 0 and unknown ids lead
        // nowhere.
        assert_eq!(heed.ids.key(40), Some(update.key));
        assert_eq!((heed.ids.key(0), heed.ids.key(41)), (None, None));
        let unknown = new_one(heed.taken(notify("Done", 41), Some(42), later + REPEAT));
        assert_eq!(unknown.replaces, None);
        // Old ones are forgotten.
        let mut ids = ServerIds::default();
        for k in 0..1000u32 {
            ids.gave(1000 + k, 100 + u64::from(k));
        }
        assert!(ids.0.len() as u64 <= IDS_MOST + 1);
        assert_eq!(ids.key(1000), None);
    }

    #[test]
    fn one_closed_by_its_app_or_in_gnome_s_list_goes_from_the_island() {
        let (mut heed, now) = (heed(), Instant::now());
        let n = new_one(heed.taken(notify("Ana", 0), Some(40), now));
        let m = new_one(heed.taken(notify("Saad", 0), Some(41), now + REPEAT));
        // Ran out (GNOME's own list full, a banner's time up): kept.
        assert!(heed.closed(40, 1).is_none());
        // Dismissed in GNOME's list, or closed by its app: gone.
        assert!(matches!(heed.closed(40, 2), Some(Heard::Gone(k)) if k == n.key));
        assert!(matches!(heed.closed(41, 3), Some(Heard::Gone(k)) if k == m.key));
        assert!(heed.closed(40, 2).is_none(), "once");
        assert!(heed.closed(99, 3).is_none(), "one the island never had");
        // A GTK app takes its own back.
        let gtk = Notice::example("Files", "Copied", "");
        let id = ("org.gnome.Nautilus".to_owned(), "copy".to_owned());
        let added = new_one(heed.taken(Call::Add(Box::new(gtk), id.clone()), None, now));
        assert!(
            matches!(heed.taken(Call::Remove(id), None, now), Some(Heard::Gone(k)) if k == added.key)
        );
    }

    #[test]
    fn every_one_but_a_critical_one_gets_a_banner_of_the_island_s() {
        let (mut heed, mut now) = (heed(), Instant::now());
        let mut with = |urgency| {
            let mut n = Notice::example("Power", "Battery", "");
            n.urgency = urgency;
            now += REPEAT;
            new_one(heed.taken(Call::Notify(Box::new(n), 0), Some(1), now)).banner
        };
        assert!(with(Urgency::Normal));
        assert!(with(Urgency::Low), "a task Claude finished");
        assert!(!with(Urgency::Critical), "GNOME shows those itself");
        // Read off the bus as GNOME reads it.
        let n = read(
            &notify_call(vec![("urgency", Value::U8(2))]),
            false,
            "Notify",
        )
        .unwrap();
        assert_eq!(n.urgency, Urgency::Critical);
        let n = read(
            &notify_call(vec![("urgency", Value::U8(0))]),
            false,
            "Notify",
        )
        .unwrap();
        assert_eq!(n.urgency, Urgency::Low);
    }

    #[test]
    fn gnome_s_do_not_disturb_switch_is_heard_and_the_server_known() {
        let key = |prefix: &str, paths: &[&str]| {
            let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
            touches_banners(prefix, &paths)
        };
        assert!(key("/org/gnome/desktop/notifications/show-banners", &[""]));
        assert!(key(
            "/org/gnome/desktop/notifications/",
            &["application-children", "show-banners"]
        ));
        assert!(key("/org/gnome/desktop/", &[""]), "a whole folder reset");
        assert!(!key(
            "/org/gnome/desktop/notifications/",
            &["show-in-lock-screen"]
        ));
        assert!(!key("/org/gnome/desktop/interface/", &["gtk-theme"]));
        // The island stands in only for GNOME Shell's banners: KDE's and
        // Xfce's popups can't be hidden, so it never shows its own there.
        assert!(stands_in_for(Some("gnome-shell")) && stands_in_for(Some("GNOME Shell")));
        assert!(!stands_in_for(Some("Plasma")) && !stands_in_for(Some("Xfce Notify Daemon")));
        assert!(!stands_in_for(Some("gnome-flashback")));
        assert!(!stands_in_for(None), "none runs yet");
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
        apps.rules(Some("muted"), now + APP_RULES_FOR);
        assert_eq!(asked.get(), 3, "and again after a while");
    }

    #[test]
    fn in_a_burst_the_newest_wait_and_nothing_taken_back_is_lost() {
        let q = Mutex::new(VecDeque::new());
        let new = |title: String| {
            let n = Notice::example("Spam", &title, "");
            (n.key, Heard::New(Box::new(n)))
        };
        // One the island already has, taken back in the burst, and GNOME's
        // Do Not Disturb switch written.
        let shown = Notice::example("Chat", "Ana", "");
        let mut keys = Vec::new();
        for i in 0..300 {
            let (key, h) = new(format!("Spam {i}"));
            keys.push(key);
            hand_on(&q, h);
            if i == 100 {
                hand_on(&q, Heard::Gone(shown.key));
                hand_on(&q, Heard::BannersSetting);
                hand_on(&q, Heard::BannersSetting);
            }
        }
        let heard: Vec<Heard> = q.lock().unwrap().drain(..).collect();
        let news: Vec<u64> = heard
            .iter()
            .filter_map(|h| match h {
                Heard::New(n) => Some(n.key),
                _ => None,
            })
            .collect();
        assert_eq!(news, keys[300 - KEEP..], "the newest wait, in order");
        let gone = heard
            .iter()
            .filter(|h| matches!(h, Heard::Gone(k) if *k == shown.key))
            .count();
        let setting = heard
            .iter()
            .filter(|h| matches!(h, Heard::BannersSetting))
            .count();
        assert_eq!((gone, setting), (1, 1));

        // One taken back while it still waits never shows; what it updated
        // goes instead.
        let (first, h) = new("10%".into());
        hand_on(&q, h);
        let mut update = Notice::example("Spam", "60%", "");
        update.replaces = Some(first);
        let second = update.key;
        hand_on(&q, Heard::New(Box::new(update)));
        hand_on(&q, Heard::Gone(second));
        assert!(q.lock().unwrap().is_empty(), "neither ever shows");
        let mut update = Notice::example("Spam", "90%", "");
        update.replaces = Some(shown.key);
        let third = update.key;
        hand_on(&q, Heard::New(Box::new(update)));
        hand_on(&q, Heard::Gone(third));
        let left: Vec<Heard> = q.lock().unwrap().drain(..).collect();
        assert!(matches!(left[..], [Heard::Gone(k)] if k == shown.key));

        // However many are taken back, the queue stays bounded.
        for k in 0..(GONE_WAIT_MOST as u64 * 2) {
            hand_on(&q, Heard::Gone(u64::MAX - k));
        }
        assert_eq!(q.lock().unwrap().len(), GONE_WAIT_MOST);
    }

    /// A folder of a test's own, removed when it ends.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(what: &str) -> Self {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("sauron-{what}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `until` holds within `most`, looked at every few milliseconds.
    fn soon(most: Duration, until: impl Fn() -> bool) -> bool {
        let end = Instant::now() + most;
        while Instant::now() < end {
            if until() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        until()
    }

    #[test]
    fn a_stalled_bus_never_holds_the_island_when_it_stops() {
        // A bus that takes the connection and never says a word: the
        // listener is stuck connecting.
        let dir = TempDir::new("stalled-bus");
        let path = dir.0.join("bus");
        let socket = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let held = Arc::new(Mutex::new(Vec::new()));
        let keep = held.clone();
        std::thread::spawn(move || {
            for c in socket.incoming().flatten() {
                keep.lock().unwrap().push(c);
            }
        });
        let listener = Listener::start_on(Bus::At(format!("unix:path={}", path.display())));
        let connected = || !held.lock().unwrap().is_empty();
        assert!(soon(Duration::from_secs(5), connected));
        // The island stops: it goes on at once, the bus still silent.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(listener);
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(3)).is_ok(),
            "the island waited on the stalled bus"
        );
        held.lock().unwrap().clear();
    }

    /// A bus of a test's own (a `dbus-daemon`), which starts the services
    /// in its folder when asked for them; stopped when dropped.
    struct PrivateBus {
        daemon: std::process::Child,
        address: String,
        dir: TempDir,
    }

    impl PrivateBus {
        /// None where dbus-daemon isn't installed.
        fn start() -> Option<Self> {
            let dir = TempDir::new("private-bus");
            let services = dir.0.join("services");
            std::fs::create_dir_all(&services).unwrap();
            let socket = dir.0.join("bus");
            let config = dir.0.join("bus.conf");
            std::fs::write(
                &config,
                format!(
                    "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                     \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                     <busconfig><type>session</type>\
                     <listen>unix:path={}</listen><auth>EXTERNAL</auth>\
                     <servicedir>{}</servicedir>\
                     <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                     <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                    socket.display(),
                    services.display()
                ),
            )
            .unwrap();
            let daemon = std::process::Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .arg("--nofork")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let bus = Self {
                daemon,
                address: format!("unix:path={}", socket.display()),
                dir,
            };
            assert!(soon(Duration::from_secs(5), || socket.exists()));
            Some(bus)
        }

        /// A service the bus starts when someone asks for `name`: it only
        /// leaves a mark that it was started.
        fn activatable(&self, name: &str) -> std::path::PathBuf {
            let mark = self.dir.0.join(format!("{name}.started"));
            std::fs::write(
                self.dir.0.join("services").join(format!("{name}.service")),
                format!(
                    "[D-BUS Service]\nName={name}\nExec=/usr/bin/touch {}\n",
                    mark.display()
                ),
            )
            .unwrap();
            mark
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    /// A notification server on `bus` that calls itself `name`, answering
    /// on a thread of its own until dropped.
    struct FakeServer {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl FakeServer {
        fn start(bus: &PrivateBus, name: &'static str) -> Self {
            let address = bus.address.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let told = stop.clone();
            let (ready, owned) = std::sync::mpsc::channel();
            let thread = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let conn = zbus::connection::Builder::address(address.as_str())
                        .unwrap()
                        .build()
                        .await
                        .unwrap();
                    let mut stream = zbus::MessageStream::from(&conn);
                    conn.request_name(FDO).await.unwrap();
                    ready.send(()).unwrap();
                    while !told.load(Ordering::Relaxed) {
                        let Ok(Some(Ok(msg))) =
                            tokio::time::timeout(Duration::from_millis(50), stream.next()).await
                        else {
                            continue;
                        };
                        let header = msg.header();
                        if header.message_type() == zbus::message::Type::MethodCall
                            && header.member().map(|m| m.as_str()) == Some("GetServerInformation")
                        {
                            let _ = conn.reply(&header, &(name, "GNOME", "42", "1.2")).await;
                        }
                    }
                });
            });
            owned.recv_timeout(Duration::from_secs(5)).unwrap();
            Self {
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for FakeServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    #[test]
    fn asking_who_serves_notifications_never_starts_a_server() {
        let Some(bus) = PrivateBus::start() else {
            eprintln!("no dbus-daemon here: skipped");
            return;
        };
        // Another notification daemon could be started by the bus on
        // demand (dunst, xfce4-notifyd): asking it would start it, and it
        // could take the name before GNOME Shell does.
        let started = bus.activatable(FDO);
        let listener = Listener::start_on(Bus::At(bus.address.clone()));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(
            !started.exists(),
            "the listener started a notification daemon"
        );
        assert!(!listener.stands_in.load(Ordering::Relaxed));
    }

    #[test]
    fn the_server_is_learned_when_it_comes_and_again_when_it_changes() {
        let Some(bus) = PrivateBus::start() else {
            eprintln!("no dbus-daemon here: skipped");
            return;
        };
        let listener = Listener::start_on(Bus::At(bus.address.clone()));
        let stands_in = listener.stands_in.clone();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!stands_in.load(Ordering::Relaxed), "none runs yet");
        // GNOME Shell comes later, with no notification sent yet: the
        // island stands in.
        let shell = FakeServer::start(&bus, "gnome-shell");
        assert!(soon(Duration::from_secs(4), || stands_in.load(Ordering::Relaxed)));
        // It goes, and another daemon takes the name: the island no longer
        // stands in, its popups can't be hidden.
        drop(shell);
        let other = FakeServer::start(&bus, "dunst");
        assert!(soon(Duration::from_secs(4), || !stands_in
            .load(Ordering::Relaxed)));
        drop(other);
        drop(listener);
    }

    #[test]
    fn an_update_to_one_whose_banner_is_over_comes_back_as_new() {
        use super::super::Tray;
        for read in [false, true] {
            let (mut heed, now) = (heed(), Instant::now());
            let mut tray = Tray::default();
            tray.add(
                new_one(heed.taken(notify("one", 0), Some(40), now)),
                now,
                false,
            );
            tray.add(
                new_one(heed.taken(notify("other", 0), Some(41), now)),
                now,
                true,
            );
            assert_eq!(tray.banner(now, false).unwrap().title, "one");
            let later = now + Duration::from_secs(5);
            assert!(tray.banner(later, false).is_none());
            if read {
                tray.seen();
            }
            let two = new_one(heed.taken(notify("two", 40), Some(40), later));
            tray.add(two, later, false);
            assert_eq!(tray.banner(later, false).unwrap().title, "two");
            let titles: Vec<_> = tray.list.iter().map(|n| n.title.as_str()).collect();
            assert_eq!(titles, ["two", "other"], "newest first");
            assert_eq!(tray.unseen, if read { 1 } else { 2 });
        }
    }

    #[test]
    fn a_gtk_app_using_its_id_again_after_it_was_read_shows_again() {
        use super::super::Tray;
        let (mut heed, now) = (heed(), Instant::now());
        let mut tray = Tray::default();
        let id = ("org.gnome.Chat".to_owned(), "room".to_owned());
        let add = |title: &str| Call::Add(Box::new(Notice::example("Chat", title, "")), id.clone());
        tray.add(new_one(heed.taken(add("one"), None, now)), now, false);
        assert!(tray.banner(now, false).is_some());
        tray.seen();
        let later = now + Duration::from_secs(60);
        tray.add(new_one(heed.taken(add("two"), None, later)), later, false);
        assert_eq!(tray.banner(later, false).unwrap().title, "two");
        assert_eq!((tray.list.len(), tray.unseen), (1, 1));
    }

    #[test]
    fn an_app_muted_in_gnome_stays_muted_without_a_hint() {
        let mut heed = Heed::new(AppSettings::new(|id| {
            (id == "discord").then_some(AppRules {
                enable: false,
                banners: false,
            })
        }));
        let now = Instant::now();
        let mut named = Notice::example("discord", "Ana", "with the hint");
        named.entry = Some("discord".into());
        let named = Call::Notify(Box::new(named), 0);
        assert!(heed.taken(named, Some(1), now).is_none(), "with the hint");
        let plain = Call::Notify(Box::new(Notice::example("discord", "Ana", "hi")), 0);
        let heard = heed.taken(plain, Some(2), now);
        assert!(heard.is_none(), "without it: {heard:?}");
    }

    #[test]
    fn one_taken_back_and_sent_again_shows() {
        let now = Instant::now();
        let soon = now + Duration::from_millis(200);
        let mut said = Vec::new();
        let mut heed1 = heed();
        let first = new_one(heed1.taken(notify("Ana", 0), Some(40), now));
        let gone = heed1.closed(40, 3);
        assert!(matches!(gone, Some(Heard::Gone(k)) if k == first.key()));
        said.push(heed1.taken(notify("Ana", 0), Some(41), soon).is_some());
        // A GTK app: withdraw, then send.
        let mut heed2 = heed();
        let id = || ("org.gnome.Chat".to_owned(), "chat".to_owned());
        let add = || Call::Add(Box::new(Notice::example("Chat", "Ana", "")), id());
        assert!(heed2.taken(add(), None, now).is_some());
        assert!(heed2.taken(Call::Remove(id()), None, now).is_some());
        said.push(heed2.taken(add(), None, soon).is_some());
        assert_eq!(said, [true, true]);
    }
}
