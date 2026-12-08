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

    /// rsync patterns leaving the profile's caches out of a copy.
    pub fn excludes(&self) -> Vec<String> {
        self.profile_caches
            .iter()
            .map(|cache| {
                if cache.contains('/') {
                    format!("**/{cache}/")
                } else {
                    format!("{cache}/")
                }
            })
            .collect()
    }

    /// Delete its caches: outside the profile, and inside `profile` (when
    /// it's open). Returns the bytes freed. Never follows a symbolic link
    /// out of a cache folder.
    pub fn clear_caches(&self, home: &Path) -> u64 {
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
