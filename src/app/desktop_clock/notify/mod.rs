//! Desktop notifications from every app, for the island. Sauron listens on
//! the session bus as a monitor: it only reads, it never answers, so GNOME
//! still receives every notification and keeps it in its own list. Only
//! GNOME's banners are switched off while the island shows them instead,
//! and back on when it stops.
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
//! keeps, and `banners` switches GNOME's own banners off and on.
mod apps;
mod banners;
mod listen;
mod parse;
mod tray;

pub use apps::{activate, launch};
pub use banners::{restore_gnome_banners, GnomeBanners};
pub use listen::Notices;
pub use tray::{Group, Tray};

use std::{
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::SystemTime,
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

/// What the listener heard: a notification, or the one with this key taken
/// back by its app.
#[derive(Debug)]
pub enum Heard {
    New(Box<Notice>),
    Gone(u64),
}

impl Notice {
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
