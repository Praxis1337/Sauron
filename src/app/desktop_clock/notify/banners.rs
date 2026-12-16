//! GNOME's own banners, switched off while the island shows notifications
//! in their place and back on when it stops, with a marker file so they
//! come back even after a crash.
use super::super::Ran;
use super::tray::Tray;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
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
