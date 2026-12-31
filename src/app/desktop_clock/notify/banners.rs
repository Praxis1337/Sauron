//! GNOME's own banners, switched off while the island shows notifications
//! in their place and back on when it stops, with a marker file so they
//! come back even after a crash.
use super::super::{
    dconf::{Changed, UNHEARD_LOOK},
    Ran,
};
use super::tray::Tray;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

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
        match super::super::gsettings(&["list-keys", SCHEMA]) {
            Ran::Done(keys) => Some(keys.lines().any(|k| k.trim() == "show-banners")),
            Ran::Missing | Ran::Refused => Some(false),
            Ran::Stalled => None,
        }
    }

    fn get(&mut self) -> Option<bool> {
        match super::super::gsettings(&["get", SCHEMA, "show-banners"])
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
            super::super::gsettings(&["set", SCHEMA, "show-banners", value]),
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
/// until it's told to stop. Stopping the clock takes it back at once,
/// without waiting even while a thread is busy with `gsettings`, so the
/// app's window never waits; and a thread still winding down can't switch
/// the banners off again after they were brought back.
struct Owner {
    /// Who holds it: the holder's epoch times two, plus one while a clock
    /// thread holds it. Every start and every stop makes a new epoch.
    holder: AtomicU64,
    /// Held while the setting is changed (by a clock thread, or to bring
    /// the banners back): one change at a time. A clock thread looks
    /// whether it still holds the setting only once it has this, so the
    /// banners are brought back after any change it was making.
    work: Mutex<Work>,
}

/// What's kept under [`Owner::work`].
struct Work {
    /// A thread is trying to bring the banners back.
    retrying: bool,
}

impl Owner {
    const fn new() -> Self {
        Self {
            holder: AtomicU64::new(0),
            work: Mutex::new(Work { retrying: false }),
        }
    }

    /// A clock thread takes the setting: its epoch.
    fn claim(&self) -> u64 {
        self.next_epoch(true)
    }

    /// The setting is taken back: no clock thread holds it now.
    fn release(&self) {
        self.next_epoch(false);
    }

    /// Start a new epoch, held by a clock thread or not, and say which.
    fn next_epoch(&self, held: bool) -> u64 {
        let mut h = self.holder.load(Ordering::SeqCst);
        loop {
            let epoch = (h / 2).wrapping_add(1);
            let new = epoch.wrapping_mul(2) + u64::from(held);
            match self
                .holder
                .compare_exchange_weak(h, new, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return epoch,
                Err(now) => h = now,
            }
        }
    }

    /// Whether the clock thread that started at `epoch` still holds it.
    fn holds(&self, epoch: u64) -> bool {
        self.holder.load(Ordering::SeqCst) == epoch.wrapping_mul(2) + 1
    }

    /// Whether a clock thread holds it.
    fn held(&self) -> bool {
        self.holder.load(Ordering::SeqCst) % 2 == 1
    }

    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|e| e.into_inner())
    }
}

static OWNER: Owner = Owner::new();

/// How many times a failed restore is tried again, waiting longer each
/// time: about nine minutes in all. After that the marker stays for the
/// next start.
const RESTORE_TRIES: u32 = 12;

/// Try to bring the banners back until it works, a clock thread takes the
/// setting again, or the tries run out.
fn retry_restore(owner: &Owner, s: &mut dyn Setting, mut sleep: impl FnMut(Duration)) {
    let mut backoff = Backoff::default();
    for _ in 0..RESTORE_TRIES {
        sleep(backoff.next());
        let mut w = owner.work();
        if owner.held() || restore(s) {
            w.retrying = false;
            return;
        }
    }
    owner.work().retrying = false;
}

/// Keep trying in the background, if no one is already.
fn retry_in_background(w: &mut Work) {
    if w.retrying || cfg!(test) {
        return;
    }
    w.retrying = true;
    let spawned = std::thread::Builder::new()
        .name("gnome-banners".into())
        .spawn(|| retry_restore(&OWNER, &mut Gsettings::new(), std::thread::sleep));
    if spawned.is_err() {
        w.retrying = false;
    }
}

/// Put GNOME's banners back, if Sauron switched them off: when the clock
/// stops, and at start, for a session that ended without stopping it. The
/// clock's thread may not touch the setting after this. It runs on the
/// app's window, so it never waits: the setting is taken back at once, and
/// `gsettings` runs on a thread of its own, after any change a clock thread
/// was making.
pub fn restore_gnome_banners() {
    if cfg!(test) {
        return;
    }
    hand_back(&OWNER, || Box::new(Gsettings::new()));
}

/// The same, waiting for it: how they come back when Sauron itself stops,
/// however it stops (`register_shutdown_hooks`), once its window is gone.
pub fn restore_gnome_banners_before_exit() {
    if cfg!(test) {
        return;
    }
    take_back(&OWNER, &mut Gsettings::new());
}

/// Take the setting from any clock thread at once, and bring the banners
/// back on a thread of its own (here only if there can be no thread). The
/// setting is made by `make`, on whichever runs it.
fn hand_back<F>(owner: &'static Owner, make: F) -> Option<std::thread::JoinHandle<()>>
where
    F: Fn() -> Box<dyn Setting + Send> + Clone + Send + 'static,
{
    owner.release();
    let there = make.clone();
    let spawned = std::thread::Builder::new()
        .name("gnome-banners".into())
        .spawn(move || bring_back(owner, &mut *there()));
    match spawned {
        Ok(thread) => Some(thread),
        Err(_) => {
            bring_back(owner, &mut *make());
            None
        }
    }
}

/// Take the setting from any clock thread, so none can hide the banners
/// again, and bring them back; a failure is tried again in the background.
fn take_back(owner: &'static Owner, s: &mut dyn Setting) {
    owner.release();
    bring_back(owner, s);
}

/// Bring the banners back once no change is under way, unless a clock
/// thread took the setting again meanwhile.
fn bring_back(owner: &'static Owner, s: &mut dyn Setting) {
    let mut w = owner.work();
    if owner.held() {
        return;
    }
    if !restore(s) && std::ptr::eq(owner, &OWNER) {
        retry_in_background(&mut w);
    }
}

/// What GNOME's `show-banners` should be. It's off while the island shows
/// the banners itself, and while the island's Do Not Disturb is on: GNOME's
/// Do Not Disturb is that same setting.
pub fn gnome_banners_wanted(island_shows: bool, dnd: bool) -> bool {
    !(island_shows || dnd)
}

/// How often to look whether someone else changed GNOME's setting (its Do
/// Not Disturb switch), while the island isn't hiding its banners and
/// nothing listens to dconf.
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
/// clock stops. GNOME's Do Not Disturb switch writes the same setting, so
/// while the island hides them GNOME's switch shows on: switching it off
/// there turns the island's moon off, and the banners stay the island's
/// (GNOME's switch shows on again). Otherwise turning GNOME's on or off
/// turns the moon too.
pub struct GnomeBanners {
    setting: Box<dyn Setting>,
    owner: &'static Owner,
    /// The owner's epoch when this one started.
    mine: u64,
    handling: Handling,
    /// What the setting was when last read or set.
    seen: Option<bool>,
    /// A write of Sauron's that gsettings didn't confirm: gsettings may
    /// have been stopped after dconf took it. Read back, that value is
    /// never GNOME's own switch.
    unsure: Option<bool>,
    /// Whether the marker says Sauron switched them off.
    marked: bool,
    /// When the setting was last read.
    looked: Instant,
    /// Read the setting on the next pass, even while the island hides the
    /// banners: someone wrote it (heard by the notification listener), or
    /// a read after a change failed and must be tried again.
    look_now: bool,
    /// Whether GNOME's setting changed, heard from dconf: then it's read
    /// when it did, and every [`UNHEARD_LOOK`] in case a change went
    /// unheard. Without it, it's read every [`LOOK_AGAIN`].
    changes: Changed,
    /// After gsettings fails, how long before it's asked again.
    backoff: Backoff,
}

#[cfg(test)]
struct Pretend(bool, bool);

#[cfg(test)]
impl Setting for Pretend {
    fn exists(&mut self) -> Option<bool> {
        Some(true)
    }
    fn get(&mut self) -> Option<bool> {
        Some(self.0)
    }
    fn set(&mut self, on: bool) -> bool {
        self.0 = on;
        true
    }
    fn marked(&mut self) -> bool {
        self.1
    }
    fn mark(&mut self) -> bool {
        self.1 = true;
        true
    }
    fn unmark(&mut self) -> bool {
        self.1 = false;
        true
    }
}

#[cfg(test)]
impl GnomeBanners {
    /// GNOME's setting, made up.
    pub fn pretend(tray: &mut Tray, now: Instant) -> Self {
        let owner = Box::leak(Box::new(Owner::new()));
        Self::with(Box::new(Pretend(true, false)), owner, tray, now)
    }
}

impl GnomeBanners {
    /// Starts from GNOME's setting: banners already off without the marker
    /// are GNOME's Do Not Disturb, and the island starts in it.
    /// `changes` says when it changed (`dconf::Watch`).
    pub fn new(tray: &mut Tray, now: Instant, changes: Changed) -> Self {
        let mut b = Self::with(Box::new(Gsettings::new()), &OWNER, tray, now);
        b.changes = changes;
        b
    }

    fn with(
        setting: Box<dyn Setting>,
        owner: &'static Owner,
        tray: &mut Tray,
        now: Instant,
    ) -> Self {
        let mine = owner.claim();
        let mut b = Self {
            setting,
            owner,
            mine,
            handling: Handling::Unknown,
            seen: None,
            unsure: None,
            marked: false,
            looked: now,
            look_now: false,
            changes: Changed::deaf(),
            backoff: Backoff::default(),
        };
        b.begin(tray, now);
        b
    }

    /// Whether GNOME's setting is there, and where it stands. Read only
    /// once no change is under way: a restore left running by the app (a
    /// stop, or the start after a crash) finishes first, so the island
    /// never starts from a half-restored setting and then thinks the
    /// banners are already off.
    fn begin(&mut self, tray: &mut Tray, now: Instant) {
        let _work = self.owner.work();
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
        self.looked = now;
    }

    /// Someone wrote GNOME's setting (heard on the bus): it's read again on
    /// the next pass. While the island hides the banners that's the only
    /// way GNOME's Do Not Disturb switch is seen.
    pub fn changed(&mut self) {
        self.look_now = true;
    }

    /// Whether GNOME's banners are off now, so the island's own can't show
    /// twice. Never where the setting isn't GNOME's to read (not GNOME, or
    /// gsettings not answering).
    pub fn hidden(&self) -> bool {
        self.handling == Handling::Yes && self.seen == Some(false)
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
        // GNOME's own switch: read when dconf or the bus says it changed,
        // and now and then in case a change went unheard. Every few seconds
        // while the island isn't hiding the banners and nothing listens to
        // dconf; else once a minute. While the island hides them, the
        // setting switched on (GNOME's switch turned off) turns the moon
        // off, and the island hides them again.
        let heard = self.changes.take();
        let every = if heard.is_none() && !island_shows {
            LOOK_AGAIN
        } else {
            UNHEARD_LOOK
        };
        if heard == Some(true) || self.look_now || now >= self.looked + every {
            if !self.owner.holds(self.mine) {
                // Told to stop: the setting is the app's to read now.
                self.handling = Handling::Stopped;
                return;
            }
            self.looked = now;
            let Some(actual) = self.setting.get() else {
                // The change it may have been is still to be read: again
                // once gsettings had a rest.
                self.look_now = true;
                self.backoff.failed(now);
                return;
            };
            self.look_now = false;
            let flipped = match self.seen {
                Some(seen) => seen != actual,
                None => !actual && !self.marked,
            };
            if flipped && self.unsure != Some(actual) {
                tray.set_dnd(!actual);
            }
            self.seen = Some(actual);
            self.unsure = None;
        }
        let want = gnome_banners_wanted(island_shows, tray.dnd);
        // Off for the island alone: Sauron's to bring back, so marked. Off
        // for Do Not Disturb: the person's, and it stays when Sauron stops.
        let mark = !want && !tray.dnd;
        if self.seen == Some(want) && self.marked == mark {
            return;
        }
        let _work = self.owner.work();
        if !self.owner.holds(self.mine) {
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
                // Where it stands isn't known: gsettings may have been
                // stopped after dconf took the write, or before. `seen`
                // stays what was last known, so a write that never landed
                // is tried again, and one that did is never taken for
                // GNOME's own switch when it's read.
                self.unsure = Some(want);
                return false;
            }
            self.seen = Some(want);
            self.unsure = None;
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
        let mut w = self.owner.work();
        if self.handling != Handling::Yes || !self.owner.holds(self.mine) {
            return;
        }
        self.owner.release();
        if !restore(self.setting.as_mut()) && std::ptr::eq(self.owner, &OWNER) {
            retry_in_background(&mut w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::dconf::UNHEARD_LOOK;
    use super::super::{banners_pass, island_quiet, take_in, Heard, Notice};
    use super::*;
    use std::sync::{mpsc, Arc};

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

    /// GNOME's setting and the marker, as tests make them behave.
    #[derive(Debug)]
    struct World {
        exists: Option<bool>,
        /// The setting; `None`: it can't be read.
        value: Option<bool>,
        set_works: bool,
        /// A set that "works" but doesn't stick.
        set_sticks: bool,
        /// A set that sticks but is reported failed: gsettings stopped at
        /// its time limit after dconf took the write.
        set_late: bool,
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
                set_late: false,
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
            !w.set_late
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

    fn owner() -> &'static Owner {
        Box::leak(Box::new(Owner::new()))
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
        owner.claim();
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
        owner.release();
        assert!(restore(&mut fake.clone()));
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
    fn stopping_sauron_brings_back_what_the_island_hid() {
        // The island hides GNOME's banners, then Sauron is told to stop
        // (a logout, `pkill`) while its clock thread still runs.
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert_eq!(fake.state(), (Some(false), true));
        take_back(owner, &mut fake.clone());
        assert_eq!(fake.state(), (Some(true), false), "back on, unmarked");
        // The clock's next pass can't hide them again before the exit.
        b.sync(true, &mut tray, now + Duration::from_secs(1));
        assert_eq!(fake.state(), (Some(true), false));
        // gsettings stalled: the marker stays, for the next start.
        let fake = Fake::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        fake.w().set_works = false;
        take_back(owner, &mut fake.clone());
        assert_eq!(fake.state(), (Some(false), true));
        // That start: the marker says Sauron hid them, so they come back.
        fake.w().set_works = true;
        take_back(owner, &mut fake.clone());
        assert_eq!(fake.state(), (Some(true), false));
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

    /// A setting shared across threads, whose first change of the
    /// setting waits until it's let through, like a stalled `gsettings`.
    #[derive(Clone, Default)]
    struct Slow {
        /// The setting and the marker.
        state: Arc<Mutex<(Option<bool>, bool)>>,
        /// Told when the first change begins.
        entered: Arc<Mutex<Option<mpsc::Sender<()>>>>,
        /// What it waits on.
        gate: Arc<Mutex<Option<mpsc::Receiver<()>>>>,
    }

    impl Slow {
        fn state(&self) -> std::sync::MutexGuard<'_, (Option<bool>, bool)> {
            self.state.lock().unwrap()
        }
    }

    impl Setting for Slow {
        fn exists(&mut self) -> Option<bool> {
            Some(true)
        }
        fn get(&mut self) -> Option<bool> {
            self.state().0
        }
        fn set(&mut self, on: bool) -> bool {
            if let Some(tx) = self.entered.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let gate = self.gate.lock().unwrap().take();
            if let Some(gate) = gate {
                let _ = gate.recv_timeout(Duration::from_secs(5));
            }
            self.state().0 = Some(on);
            true
        }
        fn marked(&mut self) -> bool {
            self.state().1
        }
        fn mark(&mut self) -> bool {
            self.state().1 = true;
            true
        }
        fn unmark(&mut self) -> bool {
            self.state().1 = false;
            true
        }
    }

    #[test]
    fn stopping_the_island_never_waits_on_gsettings() {
        let owner = owner();
        let slow = Slow::default();
        slow.state().0 = Some(true);
        let (entered, mid_change) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        *slow.entered.lock().unwrap() = Some(entered);
        *slow.gate.lock().unwrap() = Some(gate);
        // The island hides GNOME's banners; gsettings stalls in the middle.
        let island = {
            let slow = slow.clone();
            std::thread::spawn(move || {
                let (mut tray, now) = (Tray::default(), Instant::now());
                let mut b = GnomeBanners::with(Box::new(slow), owner, &mut tray, now);
                b.sync(true, &mut tray, now);
                // Still winding down after it was stopped: never hides
                // them again.
                b.sync(true, &mut tray, now + Duration::from_secs(1));
            })
        };
        mid_change
            .recv_timeout(Duration::from_secs(5))
            .expect("the island changes the setting");
        // The island is turned off meanwhile: the window goes on at once.
        let start = Instant::now();
        let restoring = hand_back(owner, {
            let slow = slow.clone();
            move || Box::new(slow.clone()) as Box<dyn Setting + Send>
        });
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "waited {:?}",
            start.elapsed()
        );
        // gsettings answers: the banners come back after the island's
        // change, and stay.
        open.send(()).unwrap();
        restoring.expect("on a thread").join().unwrap();
        island.join().unwrap();
        assert_eq!(*slow.state(), (Some(true), false));
    }

    #[test]
    fn a_new_island_waits_for_a_restore_under_way() {
        let owner = owner();
        // Left hidden by a Sauron that was killed: the marker is still there.
        let slow = Slow::default();
        *slow.state() = (Some(false), true);
        let (entered, mid_change) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        *slow.entered.lock().unwrap() = Some(entered);
        *slow.gate.lock().unwrap() = Some(gate);
        // The next start brings them back; gsettings stalls in the middle.
        let restoring = hand_back(owner, {
            let slow = slow.clone();
            move || Box::new(slow.clone()) as Box<dyn Setting + Send>
        });
        mid_change
            .recv_timeout(Duration::from_secs(5))
            .expect("the restore changes the setting");
        // The island starts meanwhile and shows the notifications itself.
        let (restored, later) = mpsc::channel();
        let island = {
            let slow = slow.clone();
            std::thread::spawn(move || {
                let (mut tray, now) = (Tray::default(), Instant::now());
                let mut b = GnomeBanners::with(Box::new(slow.clone()), owner, &mut tray, now);
                b.sync(true, &mut tray, now);
                // It keeps running after the restore is done.
                later.recv_timeout(Duration::from_secs(5)).unwrap();
                for s in 1..5 {
                    b.sync(true, &mut tray, now + Duration::from_secs(s));
                }
                // As it stands while the island runs; it stops after.
                let running = *slow.state();
                drop(b);
                running
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        open.send(()).unwrap();
        restoring.expect("on a thread").join().unwrap();
        restored.send(()).unwrap();
        // GNOME's banners end up hidden behind the island, not doubled.
        assert_eq!(island.join().unwrap(), (Some(false), true));
        // And they come back when that island stops.
        assert_eq!(*slow.state(), (Some(true), false));
    }

    #[test]
    fn gnome_s_switch_is_read_again_when_dconf_says_it_changed() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        let changes = Changed::listening();
        b.changes = changes.clone();
        // Not hiding them (the screen locked) all night: read only once a
        // minute, in case a change went unheard.
        let calls = fake.w().calls;
        let night = 30_000;
        for s in (0..night).step_by(3) {
            b.sync(false, &mut tray, now + Duration::from_secs(s));
        }
        let minutes = ((night - 1) / UNHEARD_LOOK.as_secs()) as usize;
        assert_eq!(fake.w().calls, calls + minutes, "no gsettings in between");
        let calls = fake.w().calls;
        // Turned on in GNOME: read once, and the moon follows.
        fake.w().value = Some(false);
        changes.touch();
        let later = now + Duration::from_secs(40_000);
        b.sync(false, &mut tray, later);
        assert!(tray.dnd);
        assert_eq!(fake.w().calls, calls + 1);
        b.sync(false, &mut tray, later);
        assert_eq!(fake.w().calls, calls + 1, "once per change");
    }

    #[test]
    fn gnome_s_switch_turned_off_while_the_island_hides_is_the_moon_off() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert!(b.hidden());
        // The island's moon on: GNOME's banners stay off, unmarked.
        tray.set_dnd(true);
        b.sync(true, &mut tray, now);
        assert_eq!(fake.state(), (Some(false), false));
        // GNOME's switch turned off (it showed on): the setting is written,
        // and the bus says so.
        fake.w().value = Some(true);
        b.changed();
        let t = now + Duration::from_millis(16);
        b.sync(true, &mut tray, t);
        assert!(!tray.dnd, "the moon is off too");
        assert_eq!(
            fake.state(),
            (Some(false), true),
            "hidden for the island again"
        );
        assert!(b.hidden(), "never both banners");
        // With the moon off already, it's the same: GNOME's never stay on.
        fake.w().value = Some(true);
        b.changed();
        b.sync(true, &mut tray, t + Duration::from_millis(16));
        assert_eq!(fake.state(), (Some(false), true));
        assert!(!tray.dnd);
    }

    #[test]
    fn one_heard_before_gnome_s_banners_were_hidden_shows_only_in_gnome_s() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        let on_screen = (true, false);
        // The notification server isn't known yet: GNOME's banners show, and
        // GNOME shows the one heard now.
        assert!(banners_pass(&mut b, false, &mut tray, now, on_screen));
        // It's learned late: this pass hides GNOME's banners, and takes in
        // what was heard before, which GNOME showed already.
        let later = now + Duration::from_millis(16);
        let quiet = banners_pass(&mut b, true, &mut tray, later, on_screen);
        assert!(b.hidden());
        let heard = Notice::example("First", "First after server", "");
        let key = take_in(Heard::New(Box::new(heard)), &mut tray, &mut b, later, quiet);
        assert!(tray.find(key.unwrap()).is_some(), "on the list");
        assert!(
            tray.banner(later, false).is_none(),
            "GNOME showed its banner: never twice"
        );
        // From the next pass on, the island's banners show.
        let next = later + Duration::from_millis(16);
        assert!(!banners_pass(&mut b, true, &mut tray, next, on_screen));
        // GNOME's back (the screen locked): quiet again at once.
        assert!(banners_pass(&mut b, false, &mut tray, next, on_screen));
    }

    #[test]
    fn the_island_s_banners_show_only_while_the_desktop_s_are_hidden() {
        let (owner, now) = (owner(), Instant::now());
        let mut tray = Tray::default();
        // Not GNOME (KDE, Xfce): its popups can't be hidden.
        let fake = Fake::default();
        fake.w().exists = Some(false);
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert!(!b.hidden());
        assert!(island_quiet(true, false, b.hidden()), "never both");
        // gsettings not answering: not known to be hidden.
        let fake = Fake::default();
        fake.w().exists = None;
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert!(!b.hidden());
        // Hiding them fails: GNOME's still show.
        let fake = Fake::default();
        fake.w().set_works = false;
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        assert!(!b.hidden());
        assert!(island_quiet(true, false, b.hidden()));
        fake.w().set_works = true;
        b.sync(true, &mut tray, now + Duration::from_secs(3));
        assert!(b.hidden());
        assert!(!island_quiet(true, false, b.hidden()), "the island's turn");
        assert!(island_quiet(false, false, true) && island_quiet(true, true, true));
        // Back to GNOME (the screen locked): not hidden.
        b.sync(false, &mut tray, now + Duration::from_secs(4));
        assert!(!b.hidden());
    }

    #[test]
    fn what_the_listener_hears_reaches_the_tray_and_gnome_s_switch() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.sync(true, &mut tray, now);
        // A new one goes on the list; its key comes back.
        let n = Notice::example("Chat", "Hi", "");
        let key = n.key();
        let heard = Heard::New(Box::new(n));
        assert_eq!(take_in(heard, &mut tray, &mut b, now, false), Some(key));
        assert_eq!((tray.list.len(), tray.unseen), (1, 1));
        // Taken back by its app: gone, and no longer unseen.
        assert_eq!(
            take_in(Heard::Gone(key), &mut tray, &mut b, now, false),
            None
        );
        assert_eq!((tray.list.len(), tray.unseen), (0, 0));
        // GNOME's Do Not Disturb switched off in GNOME while the island
        // hides its banners: the bus says the setting was written, and the
        // island hides them again instead of both showing.
        fake.w().value = Some(true);
        let t = now + Duration::from_millis(16);
        take_in(Heard::BannersSetting, &mut tray, &mut b, t, false);
        b.sync(true, &mut tray, t);
        assert_eq!(fake.state(), (Some(false), true));
        assert!(b.hidden());
    }

    #[test]
    fn a_change_heard_while_gsettings_fails_is_read_once_it_answers() {
        let (owner, now) = (owner(), Instant::now());
        let secs = |s| now + Duration::from_secs(s);
        // Not hiding (the screen locked): GNOME's Do Not Disturb is turned
        // on, and the read right after it fails.
        let fake = Fake::default();
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        let changes = Changed::listening();
        b.changes = changes.clone();
        b.sync(false, &mut tray, now);
        fake.w().value = None;
        changes.touch();
        b.sync(false, &mut tray, secs(1));
        fake.w().value = Some(false);
        for s in 2..12 {
            b.sync(false, &mut tray, secs(s));
        }
        assert!(tray.dnd, "GNOME's Do Not Disturb reaches the island");
        // Hiding them: GNOME's switch turned off, the read fails.
        let fake = Fake::default();
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.changes = Changed::listening();
        b.sync(true, &mut tray, now);
        assert_eq!(fake.state(), (Some(false), true));
        fake.w().value = None;
        b.changed();
        b.sync(true, &mut tray, secs(1));
        fake.w().value = Some(true);
        for s in 2..12 {
            b.sync(true, &mut tray, secs(s));
        }
        assert_eq!(fake.state(), (Some(false), true), "never both banners");
        assert!(b.hidden());
    }

    #[test]
    fn sauron_s_own_late_write_is_not_gnome_s_do_not_disturb() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        let changes = Changed::listening();
        b.changes = changes.clone();
        // The island hides them; dconf takes the write, but gsettings is
        // stopped at its limit, so it isn't known to have worked.
        fake.w().set_late = true;
        b.sync(true, &mut tray, now);
        assert_eq!(fake.state(), (Some(false), true));
        fake.w().set_late = false;
        // dconf says the setting changed: it's the island's own write.
        changes.touch();
        b.sync(true, &mut tray, now + Duration::from_secs(3));
        assert!(!tray.dnd, "the island's moon stays off");
        assert_eq!(fake.state(), (Some(false), true), "still Sauron's");
        assert!(b.hidden());
    }

    #[test]
    fn turning_dnd_off_while_gsettings_fails_once_keeps_it_off() {
        let secs = |now: Instant, s| now + Duration::from_secs(s);
        for changes in [Changed::deaf(), Changed::listening()] {
            let (owner, now) = (owner(), Instant::now());
            // The island isn't hiding them (the screen locked) and GNOME's
            // Do Not Disturb is on: the island starts in it.
            let fake = Fake::default();
            fake.w().value = Some(false);
            let mut tray = Tray::default();
            let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
            b.changes = changes.clone();
            assert!(tray.dnd);
            // Turned off in Sauron; gsettings fails that once, and dconf
            // never took the write.
            tray.set_dnd(false);
            fake.w().set_works = false;
            b.sync(false, &mut tray, now);
            fake.w().set_works = true;
            changes.touch();
            for s in 1..=UNHEARD_LOOK.as_secs() + 1 {
                b.sync(false, &mut tray, secs(now, s));
            }
            assert!(!tray.dnd, "the person's choice stays");
            assert_eq!(fake.state(), (Some(true), false), "banners back on");
        }
    }

    #[test]
    fn a_write_unconfirmed_twice_is_still_sauron_s_own() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        let changes = Changed::listening();
        b.changes = changes.clone();
        // The island hides them, and gsettings is stopped at its limit
        // after dconf took the write, two passes in a row.
        fake.w().set_late = true;
        b.sync(true, &mut tray, now);
        changes.touch();
        b.sync(true, &mut tray, now + Duration::from_secs(3));
        fake.w().set_late = false;
        changes.touch();
        b.sync(true, &mut tray, now + Duration::from_secs(10));
        assert!(!tray.dnd, "the island's moon stays off");
        assert_eq!(fake.state(), (Some(false), true), "still Sauron's");
        assert!(b.hidden());
    }

    #[test]
    fn gnome_s_switch_is_read_now_and_then_in_case_a_change_went_unheard() {
        let (fake, owner, now) = (Fake::default(), owner(), Instant::now());
        let secs = |s| now + Duration::from_secs(s);
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.changes = Changed::listening();
        b.sync(false, &mut tray, now);
        // Turned on in GNOME, but dconf's signal never came.
        fake.w().value = Some(false);
        for s in 1..=UNHEARD_LOOK.as_secs() {
            b.sync(false, &mut tray, secs(s));
        }
        assert!(tray.dnd, "seen within a minute");
        // The same while the island hides them: switched off in GNOME.
        let fake = Fake::default();
        let mut tray = Tray::default();
        let mut b = GnomeBanners::with(Box::new(fake.clone()), owner, &mut tray, now);
        b.changes = Changed::listening();
        b.sync(true, &mut tray, now);
        tray.set_dnd(true);
        b.sync(true, &mut tray, now);
        assert_eq!(fake.state(), (Some(false), false));
        fake.w().value = Some(true);
        for s in 1..=UNHEARD_LOOK.as_secs() {
            b.sync(true, &mut tray, secs(s));
        }
        assert!(!tray.dnd, "the moon is off too");
        assert_eq!(fake.state(), (Some(false), true));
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
