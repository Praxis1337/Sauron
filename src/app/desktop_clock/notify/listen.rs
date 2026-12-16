//! The thread that listens on the session bus for notifications, and
//! hands what it hears on to the island. It also reads GNOME's per-app
//! notification settings.
use super::{
    apps::{desktop_name, lineage},
    fingerprint,
    parse::{gtk_notice, notice, Args},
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
use zbus::zvariant::OwnedValue;

/// A notification seen again within this long is the same one, passed on.
const REPEAT: Duration = Duration::from_millis(1000);

/// Every app's call that shows a notification, and the server's answers,
/// which hold each one's id; GTK apps' calls that show one, and take one
/// back.
const MATCH_RULES: [&str; 4] = [
    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
    "type='method_return',sender='org.freedesktop.Notifications'",
    "type='method_call',interface='org.gtk.Notifications',member='AddNotification'",
    "type='method_call',interface='org.gtk.Notifications',member='RemoveNotification'",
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

/// How many Notify calls wait for their answer, and how many of the
/// server's ids are remembered.
const ASKED_MOST: usize = 32;
const IDS_MOST: u64 = 256;

/// The server's ids for notifications, learned from its answers and
/// matched to the island's keys: an update names the one it replaces by
/// that id.
#[derive(Default)]
struct ServerIds {
    /// Notify calls waiting for their answer: who called, the call's
    /// serial, and the notification's key.
    asked: VecDeque<(String, u32, u64)>,
    /// The server's id, and the key of the newest notification with it.
    given: HashMap<u32, u64>,
}

impl ServerIds {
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
    incoming: Arc<Mutex<Vec<Heard>>>,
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
        let (thread_incoming, thread_stop, thread_listening) =
            (incoming.clone(), stop.clone(), listening.clone());
        let thread = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    rt.block_on(listen(thread_incoming, thread_stop, &thread_listening));
                    thread_listening.store(false, Ordering::Relaxed);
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

    /// What was heard since the last look.
    pub fn take(&self) -> Vec<Heard> {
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

/// Keep what was heard for the island, at most `KEEP` at a time.
fn hand_on(incoming: &Mutex<Vec<Heard>>, h: Heard) {
    let mut q = incoming.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() < KEEP {
        q.push(h);
    }
}

/// A call that shows a notification, read: the notification, the server's
/// id of the one it replaces (0 for none), and a GTK app's id for it. None
/// for any other call, or one that can't be read.
fn read_call(
    msg: &zbus::Message,
    gtk: bool,
    member: Option<&str>,
    names: &mut AppNames,
) -> Option<(Notice, u32, Option<GtkId>)> {
    match member {
        Some("AddNotification") if gtk => {
            let Ok((app, id, fields)) = msg
                .body()
                .deserialize::<(String, String, HashMap<String, OwnedValue>)>()
            else {
                return None;
            };
            let n = gtk_notice(&app, &fields, SystemTime::now(), &mut |a| names.of(a))?;
            Some((n, 0, Some((app, id))))
        }
        Some("Notify") if !gtk => {
            let Ok(args) = msg.body().deserialize::<Args>() else {
                return None;
            };
            let (n, replaces) = notice(args, SystemTime::now())?;
            Some((n, replaces, None))
        }
        _ => None,
    }
}

/// How often the listening thread looks whether it's told to stop.
const STOP_CHECK: Duration = Duration::from_millis(400);

async fn listen(incoming: Arc<Mutex<Vec<Heard>>>, stop: Arc<AtomicBool>, listening: &AtomicBool) {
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
            &(&MATCH_RULES[..], 0u32),
        )
        .await;
    if became.is_err() {
        // The bus won't let us listen: GNOME keeps showing them.
        return;
    }
    listening.store(true, Ordering::Relaxed);
    // Some desktops pass each notification on from one service to another,
    // so the same call is seen twice: the second, moments later, is dropped.
    let mut last: Option<(u64, Instant)> = None;
    let mut ids = ServerIds::default();
    let mut gtk_ids = GtkIds::default();
    let mut names = AppNames::default();
    let mut apps = AppSettings::new(gnome_app_rules);
    while !stop.load(Ordering::Relaxed) {
        let msg = match tokio::time::timeout(STOP_CHECK, stream.next()).await {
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
        let gtk = header.interface().map(|i| i.as_str()) == Some("org.gtk.Notifications");
        let member = header.member().map(|m| m.as_str().to_owned());
        // A GTK app takes one back (read elsewhere, or no longer true).
        if gtk && member.as_deref() == Some("RemoveNotification") {
            if let Ok((app, id)) = msg.body().deserialize::<(String, String)>() {
                if let Some(key) = gtk_ids.removed(&(app, id)) {
                    hand_on(&incoming, Heard::Gone(key));
                }
            }
            continue;
        }
        let Some((mut n, replaces, gtk_id)) = read_call(&msg, gtk, member.as_deref(), &mut names)
        else {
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
        // new one. A GTK app's names its own: the same id again is an
        // update.
        match gtk_id {
            Some(id) => n.replaces = gtk_ids.added(id, n.key),
            None => {
                n.replaces = ids.key(replaces);
                if let Some(from) = header.sender() {
                    ids.asked(
                        from.as_str(),
                        msg.primary_header().serial_num().get(),
                        n.key,
                    );
                }
            }
        }
        // Asked at once: a sender like notify-send is gone moments later.
        if let (Some(ask), Some(from)) = (&ask, header.sender()) {
            if let Some(pid) = sender_pid(ask, from.as_str()).await {
                n.pids = lineage(pid);
            }
        }
        hand_on(&incoming, Heard::New(Box::new(n)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_s_ids_lead_to_the_island_s_keys() {
        let mut ids = ServerIds::default();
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
}
