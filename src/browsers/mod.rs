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

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Browser {
    /// Short name, also used on the command line (`sauron --browser chrome`).
    pub id: &'static str,
    pub name: &'static str,
    /// The profile folder, relative to the home folder.
    pub profile: &'static str,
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
/// make the browser several times slower.
const CHROMIUM_TOP_CACHES: &[&str] = &[
    "GrShaderCache",
    "ShaderCache",
    "GraphiteDawnCache",
    "component_crx_cache",
    "BrowserMetrics",
    "DeferredBrowserMetrics",
    "Crashpad",
];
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
    pub fn profile_dir(&self, home: &Path) -> PathBuf {
        home.join(self.profile)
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

    /// Where Chromium's caches go while its encrypted profile is open: in
    /// its own cache folder, which is wiped when the profile locks.
    fn outside_caches(&self, home: &Path) -> Option<PathBuf> {
        let first = self.caches.first().filter(|_| self.chromium())?;
        Some(home.join(first).join("sauron"))
    }

    /// Each cache inside the profile, with where it goes outside it.
    fn cache_places(&self, home: &Path) -> Vec<(PathBuf, PathBuf)> {
        let Some(outside) = self.outside_caches(home) else {
            return Vec::new();
        };
        let profile = self.profile_dir(home);
        let mut places: Vec<(PathBuf, PathBuf)> = CHROMIUM_TOP_CACHES
            .iter()
            .map(|name| (profile.join(name), outside.join(name)))
            .collect();
        // Profiles: Default, Profile 1, … (a folder with its Preferences).
        for entry in fs::read_dir(&profile).into_iter().flatten().flatten() {
            let dir = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_dir()) || !dir.join("Preferences").is_file() {
                continue;
            }
            for name in CHROMIUM_PROFILE_CACHES {
                places.push((dir.join(name), outside.join(entry.file_name()).join(name)));
            }
        }
        places
    }

    /// Point the busiest caches of an open encrypted Chromium profile at a
    /// private folder outside it, made fresh. A cache already inside is
    /// thrown away (the browser rebuilds it); anything else of that name is
    /// left alone.
    pub fn link_caches(&self, home: &Path) {
        for (inside, target) in self.cache_places(home) {
            let made = fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&target);
            if made.is_err() {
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
        let Some(outside) = self.outside_caches(home) else {
            return;
        };
        for (inside, _) in self.cache_places(home) {
            let ours = fs::symlink_metadata(&inside).is_ok_and(|m| m.file_type().is_symlink())
                && fs::read_link(&inside).is_ok_and(|to| to.starts_with(&outside));
            if ours {
                let _ = fs::remove_file(&inside);
            }
        }
    }

    /// Remove Chromium's lock when it can't belong to a running browser:
    /// it names another computer (the home folder followed you here) or a
    /// process that's gone, and no program here has the profile open.
    /// Returns whether it was removed.
    pub fn clear_stale_lock(&self, home: &Path) -> bool {
        if !self.chromium() {
            return false;
        }
        let profile = self.profile_dir(home);
        let Ok(target) = fs::read_link(profile.join(SINGLETON[0])) else {
            return false;
        };
        let here = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let alive = |pid: u32| Path::new("/proc").join(pid.to_string()).exists();
        if !stale_lock(&target.to_string_lossy(), here.trim(), alive)
            || !users_of(Path::new("/proc"), &profile).is_empty()
        {
            return false;
        }
        remove_lock(&profile);
        true
    }

    /// Delete its caches: outside the profile, and inside `profile` (when
    /// it's open). Returns the bytes freed. Never follows a symbolic link
    /// out of a cache folder.
    pub fn clear_caches(&self, home: &Path) -> u64 {
        self.unlink_caches(home);
        // Closed: a lock left now would only stop the next computer.
        if self.chromium() && users_of(Path::new("/proc"), &self.profile_dir(home)).is_empty() {
            remove_lock(&self.profile_dir(home));
        }
        let mut freed = 0;
        let mut targets: Vec<PathBuf> = self.caches.iter().map(|c| home.join(c)).collect();
        let profile = self.profile_dir(home);
        collect_named(&profile, self.profile_caches, &mut targets, 0);
        for target in targets {
            // Every folder on the way a real one (not a link to elsewhere).
            let mut on_the_way = target.ancestors().skip(1).take_while(|a| *a != home);
            if on_the_way.any(|a| fs::symlink_metadata(a).map_or(true, |m| !m.is_dir())) {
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
}

/// Whether Chromium's lock (`<computer>-<pid>`) is left over: from another
/// computer, or from a process of this one that is gone.
fn stale_lock(target: &str, here: &str, alive: impl Fn(u32) -> bool) -> bool {
    let Some((host, pid)) = target.rsplit_once('-') else {
        return false;
    };
    if here.is_empty() {
        return false;
    }
    let short = |name: &str| {
        name.split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    if short(host) != short(here) {
        return !host.is_empty();
    }
    pid.parse().is_ok_and(|pid| !alive(pid))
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
    BROWSERS
        .iter()
        .find(|b| folder.starts_with(b.profile_dir(home)))
}

/// This account's processes with a file open inside `folder`: the browser
/// using that profile, if it's running.
pub fn users_of(proc: &Path, folder: &Path) -> Vec<u32> {
    let own = unsafe { libc::getuid() };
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
        let ours = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(entry.path()).is_ok_and(|m| m.uid() == own)
        };
        if !ours {
            continue;
        }
        let uses = fs::read_dir(entry.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .chain(fs::read_link(entry.path().join("cwd")).ok())
            .any(|target| target.starts_with(folder));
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
