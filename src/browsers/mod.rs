//! Web browsers whose profile can be encrypted: where each keeps its
//! profile and caches, what it's called in the app menu, and whether it is
//! running right now.
mod launchers;
#[cfg(test)]
mod tests;

#[cfg(test)]
use launchers::split_exec;
use launchers::{has_line, read_entry, OURS};
pub use launchers::{launcher_through, sync_launchers, unwrap_entry, wrap_entry};

use crate::config::AppPaths;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Browser {
    /// Short name, also used on the command line (`sauron --browser chrome`).
    pub id: &'static str,
    pub name: &'static str,
    /// The profile folder, relative to the home folder (see
    /// [`Browser::profile_dir`] for the one really used).
    profile: &'static str,
    /// Cache folders outside the profile, relative to the home folder.
    pub caches: &'static [&'static str],
    /// Cache folders inside the profile (any depth): rebuilt by the browser,
    /// so they're left out when encrypting and cleared when locking.
    pub profile_caches: &'static [&'static str],
    /// The browser's app menu entries (`.desktop` files).
    pub launchers: &'static [&'static str],
}

const CHROMIUM_CACHES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "GrShaderCache",
    "ShaderCache",
    "GraphiteDawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "component_crx_cache",
    // Disposable mmap'd UMA telemetry & crash dumps: rebuilt by Chromium,
    // and a torn mmap write in gocryptfs causes EIO / SIGBUS crashes.
    "BrowserMetrics",
    "DeferredBrowserMetrics",
    "Crashpad",
    // Not "Service Worker/CacheStorage": web apps keep offline data there.
    "Service Worker/ScriptCache",
];

/// Chromium's busiest caches, at the top of its profile folder and inside
/// each of its profiles. While the encrypted profile is open they live
/// outside it (see [`Browser::link_caches`]): written through gocryptfs they
/// make the browser several times slower. Crash reports (Crashpad) are not
/// among them: they can hold what was on a page, so they stay encrypted.
const CHROMIUM_TOP_CACHES: &[&str] = &[
    "GrShaderCache",
    "ShaderCache",
    "GraphiteDawnCache",
    "component_crx_cache",
    "BrowserMetrics",
    "DeferredBrowserMetrics",
];
/// Moved outside by earlier versions, now kept inside: a link to outside
/// left from then is taken away.
const CHROMIUM_MOVED_BEFORE: &[&str] = &["Crashpad"];
const CHROMIUM_PROFILE_CACHES: &[&str] = &[
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
];

/// Chromium's lock: a link to `<computer>-<pid>`, with the socket and
/// cookie beside it. Left behind by a browser that didn't close cleanly, it
/// keeps the profile from opening on any other computer.
const SINGLETON: [&str; 3] = ["SingletonLock", "SingletonSocket", "SingletonCookie"];

// Not "OfflineCache": it can hold web apps' offline data.
const FIREFOX_CACHES: &[&str] = &["cache2", "startupCache", "shader-cache"];

pub const BROWSERS: &[Browser] = &[
    Browser {
        id: "firefox",
        name: "Firefox",
        profile: ".config/mozilla",
        caches: &[".cache/mozilla"],
        profile_caches: FIREFOX_CACHES,
        launchers: &["firefox.desktop"],
    },
    Browser {
        id: "zen",
        name: "Zen Browser",
        profile: ".zen",
        caches: &[".cache/zen"],
        profile_caches: FIREFOX_CACHES,
        launchers: &[
            "zen-browser.desktop",
            "zen.desktop",
            "app.zen_browser.zen.desktop",
        ],
    },
    Browser {
        id: "librewolf",
        name: "LibreWolf",
        profile: ".librewolf",
        caches: &[".cache/librewolf"],
        profile_caches: FIREFOX_CACHES,
        launchers: &["librewolf.desktop", "io.gitlab.librewolf-community.desktop"],
    },
    Browser {
        id: "floorp",
        name: "Floorp",
        profile: ".floorp",
        caches: &[".cache/floorp"],
        profile_caches: FIREFOX_CACHES,
        launchers: &["floorp.desktop", "one.ablaze.floorp.desktop"],
    },
    Browser {
        id: "waterfox",
        name: "Waterfox",
        profile: ".waterfox",
        caches: &[".cache/waterfox"],
        profile_caches: FIREFOX_CACHES,
        launchers: &["waterfox.desktop"],
    },
    Browser {
        id: "chrome",
        name: "Google Chrome",
        profile: ".config/google-chrome",
        caches: &[".cache/google-chrome"],
        profile_caches: CHROMIUM_CACHES,
        launchers: &["google-chrome.desktop", "com.google.Chrome.desktop"],
    },
    Browser {
        id: "chromium",
        name: "Chromium",
        profile: ".config/chromium",
        caches: &[".cache/chromium"],
        profile_caches: CHROMIUM_CACHES,
        launchers: &["chromium.desktop", "chromium-browser.desktop"],
    },
    Browser {
        id: "brave",
        name: "Brave",
        profile: ".config/BraveSoftware/Brave-Browser",
        caches: &[".cache/BraveSoftware"],
        profile_caches: CHROMIUM_CACHES,
        launchers: &["brave-browser.desktop", "com.brave.Browser.desktop"],
    },
    Browser {
        id: "edge",
        name: "Microsoft Edge",
        profile: ".config/microsoft-edge",
        caches: &[".cache/microsoft-edge"],
        profile_caches: CHROMIUM_CACHES,
        launchers: &["microsoft-edge.desktop"],
    },
    Browser {
        id: "opera",
        name: "Opera",
        profile: ".config/opera",
        caches: &[".cache/opera"],
        profile_caches: CHROMIUM_CACHES,
        launchers: &["opera.desktop"],
    },
    Browser {
        id: "vivaldi",
        name: "Vivaldi",
        profile: ".config/vivaldi",
        caches: &[".cache/vivaldi"],
        profile_caches: CHROMIUM_CACHES,
        launchers: &["vivaldi-stable.desktop"],
    },
];

/// The person's own app menu entries.
pub(super) fn user_apps(home: &Path) -> PathBuf {
    home.join(".local/share/applications")
}

/// Where app menu entries are installed for everyone.
pub(super) const SYSTEM_APPS: &[&str] = &[
    "/usr/share/applications",
    "/var/lib/snapd/desktop/applications",
];

impl Browser {
    /// Where an account that had Firefox before it moved to
    /// `~/.config/mozilla` may still have its profile.
    fn old_profile(&self, home: &Path) -> Option<PathBuf> {
        (self.id == "firefox").then(|| home.join(".mozilla"))
    }

    /// The profile folder this browser uses.
    pub fn profile_dir(&self, home: &Path) -> PathBuf {
        // The vault is only read when there may be a choice to make.
        let encrypted = match self.old_profile(home) {
            Some(old) if fs::symlink_metadata(&old).is_ok() => {
                let vault = AppPaths::from_home(home.to_owned());
                crate::vault::registered_folders(&vault).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        self.profile_dir_in(home, &encrypted)
    }

    /// [`Browser::profile_dir`] with the encrypted folders already read: the
    /// one Sauron encrypted, else the old one when a profile is there
    /// (Firefox then keeps using it), else the usual one.
    pub fn profile_dir_in(&self, home: &Path, encrypted: &[PathBuf]) -> PathBuf {
        let usual = home.join(self.profile);
        let Some(old) = self.old_profile(home) else {
            return usual;
        };
        let protected = |place: &Path| encrypted.iter().any(|f| f.starts_with(place));
        // Other programs may make an empty ~/.mozilla: only the list of
        // profiles says it's used. Not allowed to look: it's locked.
        let has_profile = || match fs::metadata(old.join("firefox/profiles.ini")) {
            Ok(m) => m.is_file(),
            Err(e) => e.kind() == std::io::ErrorKind::PermissionDenied,
        };
        if protected(&old) || (!protected(&usual) && has_profile()) {
            old
        } else {
            usual
        }
    }

    /// Its app menu entry as installed for everyone, if it's installed.
    pub fn system_launcher(&self) -> Option<PathBuf> {
        self.launchers.iter().find_map(|name| {
            SYSTEM_APPS
                .iter()
                .map(|dir| Path::new(dir).join(name))
                .find(|path| path.is_file())
        })
    }

    /// Its app menu entry: the person's own (a browser installed in the
    /// home folder, like Zen), else the one installed for everyone.
    pub fn launcher(&self, home: &Path) -> Option<PathBuf> {
        let own = self
            .launchers
            .iter()
            .map(|name| user_apps(home).join(name))
            .find(|path| read_entry(path).is_some_and(|text| !has_line(&text, OURS)));
        own.or_else(|| self.system_launcher())
    }

    /// The browser's own icon, from the system's or the person's icon theme.
    pub fn icon_file(&self, home: &Path) -> Option<PathBuf> {
        let entry = read_entry(&self.launcher(home)?)?;
        let name = entry
            .lines()
            .find_map(|l| l.strip_prefix("Icon="))?
            .trim()
            .to_owned();
        if name.starts_with('/') {
            return Path::new(&name).is_file().then(|| PathBuf::from(name));
        }
        let themes = [
            home.join(".local/share/icons/hicolor"),
            PathBuf::from("/usr/share/icons/hicolor"),
        ];
        let file = format!("{name}.png");
        let sizes = ["256x256", "128x128", "96x96", "64x64", "48x48"];
        let mut candidates: Vec<PathBuf> = themes
            .iter()
            .flat_map(|theme| {
                sizes
                    .iter()
                    .map(|size| theme.join(size).join("apps").join(&file))
            })
            .collect();
        candidates.push(Path::new("/usr/share/pixmaps").join(&file));
        candidates.into_iter().find(|path| path.is_file())
    }

    pub fn installed(&self, home: &Path) -> bool {
        self.launcher(home).is_some()
    }

    /// rsync patterns leaving the profile's caches out of a copy, folders
    /// and the links to them alike, and Chromium's lock.
    pub fn excludes(&self) -> Vec<String> {
        let caches = self.profile_caches.iter().map(|cache| {
            if cache.contains('/') {
                format!("**/{cache}")
            } else {
                cache.to_string()
            }
        });
        let lock = self
            .chromium()
            .then_some(SINGLETON.iter().map(|name| format!("/{name}")))
            .into_iter()
            .flatten();
        caches.chain(lock).collect()
    }

    /// Chromium, or a browser built on it.
    pub fn chromium(&self) -> bool {
        self.profile_caches == CHROMIUM_CACHES
    }

    /// Its cache folders outside the profile, where they really are: below
    /// the person's real cache folder (see [`cache_root`]).
    fn outside_cache_dirs(&self, home: &Path) -> Vec<(PathBuf, PathBuf)> {
        let Some(root) = cache_root(home) else {
            return Vec::new();
        };
        self.caches
            .iter()
            .filter_map(|cache| cache.strip_prefix(".cache/"))
            .map(|rest| (root.clone(), root.join(rest)))
            .collect()
    }

    /// Where Chromium's caches go while its encrypted profile is open: in
    /// its own cache folder, which is wiped when the profile locks. With
    /// the real cache folder it's below.
    fn outside_caches(&self, home: &Path) -> Option<(PathBuf, PathBuf)> {
        if !self.chromium() {
            return None;
        }
        let (root, first) = self.outside_cache_dirs(home).into_iter().next()?;
        Some((root, first.join("sauron")))
    }

    /// Whether a link in the profile points at the caches moved outside,
    /// by this version or an earlier one (through the `~/.cache` link).
    fn points_outside(&self, home: &Path, to: &Path) -> bool {
        let Some(first) = self.caches.first().filter(|_| self.chromium()) else {
            return false;
        };
        to.starts_with(home.join(first).join("sauron"))
            || self
                .outside_caches(home)
                .is_some_and(|(_, outside)| to.starts_with(outside))
    }

    /// Each cache inside the profile, with where it goes below the folder
    /// of caches moved outside.
    fn cache_places(&self, home: &Path) -> Vec<(PathBuf, PathBuf)> {
        if !self.chromium() {
            return Vec::new();
        }
        let profile = self.profile_dir(home);
        let mut places: Vec<(PathBuf, PathBuf)> = CHROMIUM_TOP_CACHES
            .iter()
            .map(|name| (profile.join(name), PathBuf::from(name)))
            .collect();
        // Profiles: Default, Profile 1, … (a folder with its Preferences).
        for entry in fs::read_dir(&profile).into_iter().flatten().flatten() {
            let dir = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_dir()) || !dir.join("Preferences").is_file() {
                continue;
            }
            for name in CHROMIUM_PROFILE_CACHES {
                places.push((dir.join(name), Path::new(&entry.file_name()).join(name)));
            }
        }
        places
    }

    /// Point the busiest caches of an open encrypted Chromium profile at a
    /// private folder outside it, made fresh (see [`fresh_private_dir`]);
    /// one that can't be stays inside. A cache already inside is thrown
    /// away (the browser rebuilds it); anything else of that name is left
    /// alone.
    pub fn link_caches(&self, home: &Path) {
        // Links left from before go first, so a cache that can't be moved
        // now (no cache folder on this computer) isn't left pointing at
        // nothing: the browser then keeps it inside.
        self.unlink_caches(home);
        if self.chromium() && fs::symlink_metadata(home.join(".cache")).is_err() {
            let _ = fs::DirBuilder::new()
                .mode(0o700)
                .create(home.join(".cache"));
        }
        let Some((root, outside)) = self.outside_caches(home) else {
            return;
        };
        for (inside, rest) in self.cache_places(home) {
            let target = outside.join(rest);
            if !fresh_private_dir(&root, &outside, &target) {
                continue;
            }
            match fs::symlink_metadata(&inside) {
                Ok(m) if m.file_type().is_symlink() => {
                    if fs::read_link(&inside).is_ok_and(|to| to == target) {
                        continue;
                    }
                    let _ = fs::remove_file(&inside);
                }
                Ok(m) if m.is_dir() => {
                    let _ = fs::remove_dir_all(&inside);
                }
                Ok(_) => continue,
                Err(_) => (),
            }
            let _ = std::os::unix::fs::symlink(&target, &inside);
        }
    }

    /// Take away the links [`Browser::link_caches`] made, before the profile
    /// locks, so none is left pointing at nothing.
    fn unlink_caches(&self, home: &Path) {
        self.unlink_moved_before(home);
        for (inside, _) in self.cache_places(home) {
            self.unlink_if_ours(home, &inside);
        }
    }

    /// Take away links to outside that earlier versions made for caches
    /// now kept inside.
    fn unlink_moved_before(&self, home: &Path) {
        if self.chromium() {
            for name in CHROMIUM_MOVED_BEFORE {
                self.unlink_if_ours(home, &self.profile_dir(home).join(name));
            }
        }
    }

    fn unlink_if_ours(&self, home: &Path, inside: &Path) {
        let ours = fs::symlink_metadata(inside).is_ok_and(|m| m.file_type().is_symlink())
            && fs::read_link(inside)
                .is_ok_and(|to| self.points_outside(home, &to) || self.points_at_gone(&to));
        if ours {
            let _ = fs::remove_file(inside);
        }
    }

    /// Whether a link points into a folder of moved caches that isn't
    /// there: made on a computer whose `~/.cache` was elsewhere (a disk of
    /// its own), and followed here with the home folder. Kept, it would
    /// stop the browser from making that cache at all.
    fn points_at_gone(&self, to: &Path) -> bool {
        let Some(name) = self
            .caches
            .first()
            .filter(|_| self.chromium())
            .and_then(|cache| Path::new(cache).file_name())
        else {
            return false;
        };
        let parts: Vec<_> = to.components().map(|part| part.as_os_str()).collect();
        parts
            .windows(2)
            .any(|pair| pair[0] == name && pair[1] == "sauron")
            && fs::symlink_metadata(to).is_err()
    }

    /// Who holds its Chromium lock, if there is one.
    fn lock_holder(&self, home: &Path) -> Option<Holder> {
        self.lock_and_holder(home).map(|(_, holder)| holder)
    }

    /// Its Chromium lock (where the link points) and who holds it.
    fn lock_and_holder(&self, home: &Path) -> Option<(PathBuf, Holder)> {
        if !self.chromium() {
            return None;
        }
        let here = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        self.lock_and_holder_on(home, here.trim())
    }

    /// [`Browser::lock_and_holder`] on the computer named `here`.
    fn lock_and_holder_on(&self, home: &Path, here: &str) -> Option<(PathBuf, Holder)> {
        let target = fs::read_link(self.profile_dir(home).join(SINGLETON[0])).ok()?;
        let alive = |pid: u32| Path::new("/proc").join(pid.to_string()).exists();
        let holder = lock_holder(&target.to_string_lossy(), here, alive);
        Some((target, holder))
    }

    /// Remove Chromium's lock when it was left on this computer by a
    /// process that's gone, and no program here has the profile open; or when
    /// it was left on another cluster computer, where the person is no
    /// longer logged in. A lock naming any other computer is never removed
    /// here: the browser may still be open there (see
    /// [`Browser::locked_elsewhere`]). Returns whether it was removed.
    pub fn clear_stale_lock(&self, home: &Path) -> bool {
        self.clear_if_stale(home, self.lock_and_holder(home))
    }

    /// [`Browser::clear_stale_lock`] for the lock and holder just read.
    fn clear_if_stale(&self, home: &Path, lock: Option<(PathBuf, Holder)>) -> bool {
        let profile = self.profile_dir(home);
        let stale = match lock {
            // Whatever has the profile open here, it isn't the lock's
            // browser: one running here put this computer's name in it.
            Some((stale, Holder::LeftOnCluster)) => stale,
            Some((stale, Holder::Here { alive: false }))
                if users_of(Path::new("/proc"), &profile).is_empty() =>
            {
                stale
            }
            _ => return false,
        };
        remove_stale_lock(&profile, &stale)
    }

    /// The other computer named by its Chromium lock (its home folder
    /// followed the person here): the browser may still be open there, so
    /// Sauron asks before opening it here. Never one of the 1337 clusters'
    /// from another: that lock is stale, and [`Browser::clear_stale_lock`]
    /// removes it.
    pub fn locked_elsewhere(&self, home: &Path) -> Option<String> {
        match self.lock_holder(home)? {
            Holder::Elsewhere(host) => Some(host),
            _ => None,
        }
    }

    /// Remove a lock naming another computer, once the person said to open
    /// the browser anyway. Returns whether it was removed.
    pub fn remove_lock_elsewhere(&self, home: &Path) -> bool {
        if self.locked_elsewhere(home).is_none() {
            return false;
        }
        remove_lock(&self.profile_dir(home));
        true
    }

    /// Delete its caches: outside the profile, and inside `profile` (when
    /// it's open). Returns the bytes freed. Never follows a symbolic link
    /// out of a cache folder: `~/.cache` itself may be one (to a bigger
    /// disk), followed once to the person's own folder (see
    /// [`cache_root`]), and nothing below it.
    pub fn clear_caches(&self, home: &Path) -> u64 {
        self.unlink_caches(home);
        self.remove_lock_if_closed(home);
        let mut targets = self.outside_cache_dirs(home);
        let mut inside = Vec::new();
        collect_named(&self.profile_dir(home), self.profile_caches, &mut inside, 0);
        targets.extend(inside.into_iter().map(|dir| (home.to_owned(), dir)));
        remove_cache_dirs(targets)
    }

    /// What [`Browser::clear_caches`] does when the session ends, but only
    /// outside the encrypted profile: the caches inside are encrypted, and
    /// deleting them through gocryptfs could take longer than the session
    /// has left. They go at the next lock. Returns the bytes freed.
    pub fn clear_caches_at_logout(&self, home: &Path) -> u64 {
        self.unlink_caches(home);
        self.remove_lock_if_closed(home);
        remove_cache_dirs(self.outside_cache_dirs(home))
    }

    /// Closed: a lock of this computer's left now would only stop the next
    /// one. One naming another computer stays (it may be open there).
    fn remove_lock_if_closed(&self, home: &Path) {
        let profile = self.profile_dir(home);
        if self.chromium()
            && !matches!(self.lock_holder(home), Some(Holder::Elsewhere(_)))
            && users_of(Path::new("/proc"), &profile).is_empty()
        {
            remove_lock(&profile);
        }
    }
}

/// Delete cache folders, each `(top, folder)`, returning the bytes freed.
/// Only a real folder below `top` goes: every folder on the way must be a
/// real one too (not a link to elsewhere).
fn remove_cache_dirs(targets: Vec<(PathBuf, PathBuf)>) -> u64 {
    let mut freed = 0;
    for (top, target) in targets {
        let mut on_the_way = target.ancestors().skip(1).take_while(|a| *a != top);
        if !target.starts_with(&top)
            || on_the_way.any(|a| fs::symlink_metadata(a).map_or(true, |m| !m.is_dir()))
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&target) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        freed += size(&target);
        let _ = fs::remove_dir_all(&target);
    }
    freed
}

/// Who holds Chromium's lock (`<computer>-<pid>`).
#[derive(Debug, PartialEq, Eq)]
enum Holder {
    /// A process of this computer, still running or not.
    Here { alive: bool },
    /// Another computer, by its name: whether the browser is still open
    /// there can't be told from here.
    Elsewhere(String),
    /// Another computer of the same 1337 cluster. Nobody can be logged in on
    /// two of them at once, so the browser there is gone: it was killed at
    /// logout before it could remove its lock.
    LeftOnCluster,
    /// Unreadable, or this computer's name unknown: never guessed at.
    Unknown,
}

/// Whether a computer, by its full name, is one of the 1337 clusters'
/// (`c2r9p4.1337.ma`). A short name alone never is.
fn on_cluster(host: &str) -> bool {
    host.to_ascii_lowercase()
        .strip_suffix(".1337.ma")
        .is_some_and(|name| !name.is_empty())
}

/// Who holds Chromium's lock, `target` being what its link points at and
/// `here` this computer's name.
fn lock_holder(target: &str, here: &str, alive: impl Fn(u32) -> bool) -> Holder {
    let Some((host, pid)) = target.rsplit_once('-') else {
        return Holder::Unknown;
    };
    if here.is_empty() || host.is_empty() {
        return Holder::Unknown;
    }
    let short = |name: &str| {
        name.split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    if short(host) != short(here) {
        if on_cluster(host) && on_cluster(here) {
            return Holder::LeftOnCluster;
        }
        return Holder::Elsewhere(host.to_owned());
    }
    match pid.parse() {
        Ok(pid) => Holder::Here { alive: alive(pid) },
        Err(_) => Holder::Unknown,
    }
}

/// This account's user id.
fn own_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// The person's cache folder (`~/.cache`) where it really is: a link to
/// elsewhere (a bigger disk, say) is followed once, here, and the folder it
/// leads to must be this account's own. `None` when there's none such.
fn cache_root(home: &Path) -> Option<PathBuf> {
    let real = fs::canonicalize(home.join(".cache")).ok()?;
    let meta = fs::symlink_metadata(&real).ok()?;
    (meta.is_dir() && meta.uid() == own_uid()).then_some(real)
}

/// Make `target` an empty folder only this account can open, for caches
/// moved out of the encrypted profile. Every folder from `root` (the real
/// cache folder) down to it must be a real folder (not a link) of this
/// account's, made when missing; from `outside` (Sauron's folder of moved
/// caches) down, each is set to 0700, and above it none may be writable by
/// others. What `target` already holds is deleted. Returns false (nothing
/// should be put there) when any of that can't be done.
fn fresh_private_dir(root: &Path, outside: &Path, target: &Path) -> bool {
    let Ok(rest) = target.strip_prefix(root) else {
        return false;
    };
    let mut dir = root.to_path_buf();
    for part in rest.components() {
        dir.push(part);
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return false,
        }
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            return false;
        };
        if !meta.is_dir() || meta.uid() != own_uid() {
            return false;
        }
        let mode = meta.mode() & 0o7777;
        let wanted = if dir.starts_with(outside) {
            0o700
        } else {
            mode & !0o022
        };
        if mode != wanted && fs::set_permissions(&dir, fs::Permissions::from_mode(wanted)).is_err()
        {
            return false;
        }
    }
    let Ok(entries) = fs::read_dir(target) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let path = entry.path();
        // Never follows a link: a folder's own contents, a link itself.
        let gone = match entry.file_type() {
            Ok(t) if t.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(e) => Err(e),
        };
        if gone.is_err() {
            return false;
        }
    }
    true
}

/// Delete Chromium's lock files, only ever links, never what they point at.
fn remove_lock(profile: &Path) {
    for name in SINGLETON {
        let path = profile.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Delete Chromium's lock left by a gone browser, `stale` being where its
/// link pointed when it was found to be. A browser starting meanwhile takes
/// the lock over (its own name and process in the link) before it makes
/// its socket and cookie: so the link is read again right before each
/// removal, the lock itself last, and nothing more goes once it changed.
/// Returns whether it was all removed.
fn remove_stale_lock(profile: &Path, stale: &Path) -> bool {
    let lock = profile.join(SINGLETON[0]);
    let still_stale = || fs::read_link(&lock).is_ok_and(|to| to == stale);
    for name in [SINGLETON[1], SINGLETON[2], SINGLETON[0]] {
        if !still_stale() {
            return false;
        }
        let path = profile.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = fs::remove_file(path);
        }
    }
    true
}

/// Folders under `dir` whose path relative to `dir` ends with one of
/// `names`, a few levels deep (profiles sit one or two levels down).
fn collect_named(dir: &Path, names: &[&str], out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 4 {
        return;
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let hit = names.iter().any(|name| path.ends_with(name));
        if hit {
            out.push(path);
        } else {
            collect_named(&path, names, out, depth + 1);
        }
    }
}

/// Bytes in a folder, not following links.
pub fn size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![dir.to_owned()];
    while let Some(path) = pending.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            for entry in fs::read_dir(&path).into_iter().flatten().flatten() {
                pending.push(entry.path());
            }
        } else {
            total += meta.len();
        }
    }
    total
}

/// The browser whose profile is `folder`, or holds it (someone encrypted
/// just a part of it by hand), if any.
pub fn for_profile(home: &Path, folder: &Path) -> Option<&'static Browser> {
    BROWSERS.iter().find(|b| {
        folder.starts_with(home.join(b.profile))
            || b.old_profile(home)
                .is_some_and(|old| folder.starts_with(old))
    })
}

/// This account's processes with a file open inside `folder`: the browser
/// using that profile, if it's running.
pub fn users_of(proc: &Path, folder: &Path) -> Vec<u32> {
    let own = own_uid();
    // The system names open files by where they really are: behind a link,
    // that isn't the folder's own path.
    let real = folder.canonicalize();
    let real = real.as_deref().unwrap_or(folder);
    let mut pids = Vec::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let ours = fs::metadata(entry.path()).is_ok_and(|m| m.uid() == own);
        if !ours {
            continue;
        }
        let uses = fs::read_dir(entry.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .chain(fs::read_link(entry.path().join("cwd")).ok())
            .any(|target| target.starts_with(folder) || target.starts_with(real));
        if uses {
            pids.push(pid);
        }
    }
    pids
}

/// Ask processes to close (SIGTERM), as closing their windows would.
pub fn close(pids: &[u32]) {
    for pid in pids {
        // SAFETY: plain signal to a process of this account.
        unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
    }
}
