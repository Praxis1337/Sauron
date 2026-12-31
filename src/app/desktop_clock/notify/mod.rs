//! Desktop notifications from every app, for the island. Sauron listens on
//! the session bus as a monitor: it only reads, it never answers, so GNOME
//! still receives every notification and keeps it in its own list. Only
//! GNOME's banners are switched off while the island shows them instead,
//! and back on when it stops; where they can't be (another desktop), the
//! island only keeps the list.
//!
//! A monitor sees every call, wherever it goes: only those the server took
//! count (it answered them, or they went to its name and object), and the
//! server closing one (its app, or the person in GNOME's list) takes it off
//! the island too.
//!
//! Apps send them two ways: the freedesktop `Notify` call, and GTK apps
//! (and sandboxed ones, through the portal) GNOME's own
//! `org.gtk.Notifications`. The island hears both. A GTK app's notification
//! names what a click on it runs, so the island can run it as GNOME does;
//! the others' only their notification server can run.
//!
//! This file holds a notification itself (`Notice`) and what tells one from
//! another. `parse` reads the calls, `listen` is the thread on the bus,
//! `apps` finds and runs the app one came from, `tray` is what the island
//! keeps, and `banners` switches GNOME's own banners off and on. `wire`
//! reads what comes over the bus without letting its size run away, and
//! `files` reads a file a notification names without ever waiting on it.
mod apps;
mod banners;
pub(super) mod files;
mod listen;
mod parse;
mod tray;
pub(super) mod wire;

pub(super) use apps::lineage;
pub use apps::{entry_for, gtk_action, run_gtk, start_entry};
pub use banners::{restore_gnome_banners, restore_gnome_banners_before_exit, GnomeBanners};
pub use listen::Notices;
pub use tray::{BannerLight, Group, Tray};

use std::{
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Instant, SystemTime},
};
use zbus::zvariant::OwnedValue;

/// How many are kept.
pub const KEEP: usize = 50;

/// How long a title, a body and an app's name may be. Longer text is cut
/// before anything reads it: a huge one would stall the island.
const TITLE_MOST: usize = 200;
const BODY_MOST: usize = 1000;
const NAME_MOST: usize = 100;
/// How long an app's id (its desktop entry) may be.
const ID_MOST: usize = NAME_MOST * 2;
/// How long a bus name, or an action's name, may be: D-Bus's own limit.
const BUS_NAME_MOST: usize = 255;

/// The island's own number for each notification.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

fn next_key() -> u64 {
    NEXT_KEY.fetch_add(1, Ordering::Relaxed)
}

/// What a click runs in a GTK app: one of its actions ("open-chat", from
/// "app.open-chat") with its target, or, without one, the app brought up.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub name: Option<String>,
    pub target: Option<Arc<OwnedValue>>,
}

/// What a GTK app's notification says beyond its words: the app, what a
/// click on it runs, and its buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct Gtk {
    /// The app's id, its desktop entry and its name on the bus.
    pub app_id: String,
    pub default: Action,
    /// Each button's label, and what it runs.
    pub buttons: Vec<(String, Action)>,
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
    /// How pressing it is: a critical one GNOME shows itself.
    urgency: Urgency,
    /// Sauron's own, of something the island tells in this moment.
    pub moment: Option<u64>,
    /// The app's desktop entry, when it names one ("org.gnome.Nautilus").
    pub entry: Option<String>,
    /// The process that sent it, then its parents: the app's window is
    /// one of theirs.
    pub pids: Vec<u32>,
    /// A GTK app's: what a click and its buttons run.
    pub gtk: Option<Gtk>,
    /// Its picture (the sender's face in a chat), drawn in place of the
    /// app's tile.
    pub picture: Option<Arc<super::picture::Picture>>,
}

/// How pressing a notification says it is, as GNOME reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Urgency {
    /// GNOME only puts it on its list; the island shows it as any other
    /// (Claude says so when a task is done).
    Low,
    #[default]
    Normal,
    /// GNOME shows its banner even with banners off (Do Not Disturb, or
    /// while the island hides them).
    Critical,
}

/// Whether the island shows a banner for a notification: for an app GNOME
/// lets show banners, but never a critical one, whose banner GNOME shows
/// itself even while the island hides GNOME's: it would show twice.
fn island_banner(urgency: Urgency, app_banners: bool) -> bool {
    urgency != Urgency::Critical && app_banners
}

/// What the listener heard: a notification, the one with this key taken
/// back (by its app, or closed in GNOME's list), or GNOME's banners setting
/// changed by someone.
#[derive(Debug)]
pub enum Heard {
    New(Box<Notice>),
    Gone(u64),
    BannersSetting,
}

/// Whether new notifications only count on the island, with no banner of
/// its own: while it's off screen, under an open card, and whenever the
/// desktop's own banners show (not GNOME, or GNOME's not hidden yet), so
/// one never shows twice.
pub fn island_quiet(on_screen: bool, card_open: bool, gnome_hidden: bool) -> bool {
    !on_screen || card_open || !gnome_hidden
}

/// One pass of the island over GNOME's banners: they're kept in step with
/// it (hidden while `island_shows`), and the answer is whether the
/// notifications it takes in now are quiet ([`island_quiet`]). Those were
/// heard since the last pass, and GNOME showed its own banner for each
/// unless its banners were hidden already then. So in the pass that hides
/// them (the island took over, or the notification server was learned
/// late), they're only counted: none shows twice.
pub fn banners_pass(
    banners: &mut GnomeBanners,
    island_shows: bool,
    tray: &mut Tray,
    now: Instant,
    (on_screen, card_open): (bool, bool),
) -> bool {
    let hidden_before = banners.hidden();
    banners.sync(island_shows, tray, now);
    island_quiet(on_screen, card_open, hidden_before && banners.hidden())
}

/// Takes in what the listener heard: a new one goes on the tray (its key
/// comes back, for the list's drop-in), one taken back leaves it, and
/// GNOME's banners setting written by someone is read again (its Do Not
/// Disturb switch).
pub fn take_in(
    heard: Heard,
    tray: &mut Tray,
    banners: &mut GnomeBanners,
    now: Instant,
    quiet: bool,
) -> Option<u64> {
    match heard {
        Heard::New(n) => {
            let key = n.key();
            tray.add(*n, now, quiet);
            Some(key)
        }
        Heard::Gone(key) => {
            tray.remove(key, now);
            None
        }
        Heard::BannersSetting => {
            banners.changed();
            None
        }
    }
}

#[cfg(test)]
impl Notice {
    /// This one, updating the one with key `old`.
    pub fn updating(mut self, old: u64) -> Self {
        self.replaces = Some(old);
        self
    }
}

impl Notice {
    /// Whether this is `old` as its app updated it.
    pub fn updates(&self, old: &Notice) -> bool {
        self.replaces == Some(old.key)
    }

    /// The colours of its light, its own first: its picture's, else its
    /// tile's and two beside that.
    pub fn tones(&self) -> [[u8; 3]; 3] {
        let picture = self.picture.as_ref().and_then(|p| p.tones);
        picture.unwrap_or_else(|| super::covers::beside(self.tone))
    }

    /// The island's own number for it.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// Its buttons' labels: only a GTK app's can be run.
    #[cfg(test)]
    pub fn buttons(&self) -> impl Iterator<Item = &str> {
        self.gtk
            .iter()
            .flat_map(|g| g.buttons.iter().map(|(label, _)| label.as_str()))
    }

    /// The letter on the app's tile.
    pub fn letter(&self) -> String {
        self.app
            .chars()
            .find(|c| c.is_alphanumeric())
            .map_or_else(|| "•".into(), |c| c.to_uppercase().collect())
    }
}

impl Notice {
    /// A made-up notification from `app`, for Settings' preview of the
    /// island and for tests.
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
            moment: None,
            urgency: Urgency::Normal,
            entry: None,
            pids: Vec::new(),
            gtk: None,
            picture: None,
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

/// What tells one notification from another, without keeping its words:
/// one service passing it on to another sends the same.
fn fingerprint(n: &Notice) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&n.app, &n.title, &n.body).hash(&mut h);
    h.finish()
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
