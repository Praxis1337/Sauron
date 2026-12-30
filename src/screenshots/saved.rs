//! GNOME's own screenshots and screen recordings, noticed as their files
//! appear in its folders.
use super::{Event, Saved};
use crate::inotify;
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Whether a new file is one of GNOME's screenshots or screen recordings,
/// and which. GNOME names them "Screenshot from …" and "Screencast from …"
/// (and in older versions "Screenshot …").
pub fn gnome_capture(name: &str) -> Option<bool> {
    if name.starts_with('.') {
        return None;
    }
    if name.starts_with("Screencast") {
        Some(true)
    } else if name.starts_with("Screenshot") {
        Some(false)
    } else {
        None
    }
}

/// Whether a new picture is named as GNOME names a screenshot in any
/// language, such as "Снимок экрана от 2026-12-27 10-00-00.png": the words are
/// translated, the time stamp never is. The stamp must be from around `now`
/// (a day either way, whatever the time zone), so an old one that is copied
/// isn't taken for a new screenshot.
pub(super) fn stamped_capture(name: &str, now: chrono::NaiveDateTime) -> bool {
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    !name.starts_with('.')
        && stem.contains(char::is_alphabetic)
        && stamps(stem).any(|at| (now - at).abs() < chrono::TimeDelta::days(1))
}

/// Whether `name` has a time stamp in it, and none from around `now`.
fn stamped_long_ago(name: &str, now: chrono::NaiveDateTime) -> bool {
    let mut stamps = stamps(name).peekable();
    stamps.peek().is_some() && !stamps.any(|at| (now - at).abs() < chrono::TimeDelta::days(1))
}

/// The time stamps in `name`, as GNOME writes them.
fn stamps(name: &str) -> impl Iterator<Item = chrono::NaiveDateTime> + '_ {
    const STAMP: usize = "2026-12-27 10-00-00".len();
    (0..name.len())
        .filter_map(|at| name.get(at..at + STAMP))
        .filter_map(|s| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H-%M-%S").ok())
}

/// Whether the new file `name` in `folder` is a capture by GNOME, and
/// whether a recording: only a file `created` there, as GNOME makes its own
/// in place, and not with the time stamp of an old one. `known` are GNOME's
/// folders; elsewhere, and in other languages, it must have a fresh stamp.
fn new_capture(folder: &Path, name: &str, created: bool, known: &CaptureFolders) -> Option<bool> {
    let now = chrono::Local::now().naive_local();
    if !created || stamped_long_ago(name, now) {
        return None;
    }
    known
        .contains(folder)
        .then(|| gnome_capture(name))
        .flatten()
        .or_else(|| stamped_capture(name, now).then_some(false))
}

/// The folders GNOME saves screenshots and recordings in: the Pictures and
/// Videos folders (from `user-dirs.dirs`) and their `Screenshots` and
/// `Screencasts` subfolders.
pub(super) struct CaptureFolders {
    pictures: PathBuf,
    pub(super) screenshots: PathBuf,
    videos: PathBuf,
    pub(super) screencasts: PathBuf,
}

impl CaptureFolders {
    pub(super) fn of(home: &Path) -> Self {
        let dirs = fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
        let dir = |key: &str, fallback: &str| {
            dirs.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(|v| {
                    v.trim()
                        .trim_matches('"')
                        .replace("$HOME", &home.to_string_lossy())
                })
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(fallback))
        };
        let pictures = dir("XDG_PICTURES_DIR", "Pictures");
        let videos = dir("XDG_VIDEOS_DIR", "Videos");
        Self {
            screenshots: pictures.join("Screenshots"),
            pictures,
            screencasts: videos.join("Screencasts"),
            videos,
        }
    }

    fn all(&self) -> [&PathBuf; 4] {
        [
            &self.screenshots,
            &self.pictures,
            &self.screencasts,
            &self.videos,
        ]
    }

    fn contains(&self, folder: &Path) -> bool {
        self.all().into_iter().any(|known| known == folder)
    }

    /// Whether to watch the folder `path` that is in `parent`: one of these,
    /// or any in Pictures, as "Screenshots" is translated too.
    pub(super) fn may_hold(&self, parent: &Path, path: &Path) -> bool {
        let hidden = path
            .file_name()
            .is_none_or(|n| n.as_encoded_bytes().starts_with(b"."));
        self.contains(path) || (!hidden && self.pictures == parent)
    }
}

fn unix_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Watch `folder` for new files. True when it wasn't watched yet.
fn watch_folder(fd: i32, folder: &Path, watched: &mut HashMap<i32, PathBuf>) -> bool {
    let Ok(c) = std::ffi::CString::new(folder.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let mask = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_ONLYDIR;
    // SAFETY: valid descriptor and NUL-terminated path.
    let wd = unsafe { libc::inotify_add_watch(fd, c.as_ptr(), mask) };
    // The same folder always gets the same number.
    if wd < 0 || watched.contains_key(&wd) {
        return false;
    }
    watched.insert(wd, folder.to_owned());
    true
}

/// Stops [`watch_saved`] when dropped.
pub struct SavedWatcher {
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for SavedWatcher {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Report GNOME's own screenshots and screen recordings the moment their
/// files appear, until the returned watcher is dropped.
pub fn watch_saved(
    home: &Path,
    send: impl Fn(Event) + Send + 'static,
) -> Result<SavedWatcher, String> {
    // SAFETY: plain system call; the descriptor is closed when the thread ends.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let home = home.to_path_buf();
    // When the folders were last looked for: a file in a new one is news if
    // it was made since.
    let mut looked = unix_secs();
    std::thread::Builder::new()
        .name("sauron-saved".into())
        .spawn(move || {
            let mut watched: HashMap<i32, PathBuf> = HashMap::new();
            let mut known = CaptureFolders::of(&home);
            // Folders that just appeared, to watch at once: GNOME makes its
            // own with the first screenshot, and saves in it straight away.
            let mut appeared: Vec<PathBuf> = Vec::new();
            // Files found in those, which their new watch may report too.
            let mut listed = HashSet::new();
            let mut next_refresh = Instant::now();
            let mut buffer = [0u8; 4096];
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                let since = looked;
                if Instant::now() >= next_refresh {
                    next_refresh = Instant::now() + Duration::from_secs(5);
                    looked = unix_secs();
                    known = CaptureFolders::of(&home);
                    // Those watched already too: unlocking an encrypted
                    // folder puts another one in its place.
                    appeared.extend(known.all().into_iter().chain(watched.values()).cloned());
                }
                while let Some(folder) = appeared.pop() {
                    if !watch_folder(fd, &folder, &mut watched) {
                        continue;
                    }
                    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                        let path = entry.path();
                        let name = entry.file_name();
                        if entry.file_type().is_ok_and(|t| !t.is_file()) {
                            if known.may_hold(&folder, &path) {
                                appeared.push(path);
                            }
                        } else if let Some(recording) =
                            new_capture(&folder, &name.to_string_lossy(), true, &known)
                        {
                            // Not what was there before the folder was.
                            if entry.metadata().is_ok_and(|m| m.ctime() >= since) {
                                listed.insert(path.clone());
                                send(Event::Saved(Saved { path, recording }));
                            }
                        }
                    }
                }
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one valid pollfd.
                unsafe { libc::poll(&mut pfd, 1, 500) };
                loop {
                    // SAFETY: reads into a buffer of the given length.
                    let n = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                    if n <= 0 {
                        break;
                    }
                    for event in inotify::events(&buffer[..n as usize]) {
                        let name = String::from_utf8_lossy(event.name);
                        if event.mask & libc::IN_IGNORED != 0 {
                            watched.remove(&event.wd);
                        } else if let Some(folder) = watched.get(&event.wd) {
                            let path = folder.join(&*name);
                            let created = event.mask & libc::IN_CREATE != 0;
                            if event.mask & libc::IN_ISDIR != 0 {
                                if known.may_hold(folder, &path) {
                                    appeared.push(path);
                                }
                            } else if let Some(recording) =
                                new_capture(folder, &name, created, &known)
                            {
                                if !listed.contains(&path) {
                                    send(Event::Saved(Saved { path, recording }));
                                }
                            }
                        }
                    }
                }
                // Whatever a new watch had to say of them has been read.
                listed.clear();
            }
            // SAFETY: closing the descriptor this thread owns.
            unsafe { libc::close(fd) };
        })
        .map_err(|e| e.to_string())?;
    Ok(SavedWatcher { stop })
}
