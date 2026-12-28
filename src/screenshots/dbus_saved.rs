use super::{program, Event, Saved, Shot};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// Requests that make GNOME take a screenshot for the caller.
pub(super) const SCREENSHOT_CALLS: [&str; 8] = [
    "type='method_call',interface='org.freedesktop.portal.Screenshot',member='Screenshot'",
    // Only the calls that take a picture, not those that pick an area, say.
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='Screenshot'",
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='ScreenshotArea'",
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='ScreenshotWindow'",
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='InteractiveScreenshot'",
    // Screen recordings: GNOME's own (which can save anywhere, not only to
    // the Videos folder watched for new files), and the portal's. Starting
    // one, not stopping it.
    "type='method_call',interface='org.gnome.Shell.Screencast',member='Screencast'",
    "type='method_call',interface='org.gnome.Shell.Screencast',member='ScreencastArea'",
    "type='method_call',interface='org.freedesktop.portal.ScreenCast',member='Start'",
];

/// Whether a watched call asks to record the screen rather than take a
/// picture of it.
fn records(interface: Option<&str>) -> bool {
    matches!(
        interface,
        Some("org.gnome.Shell.Screencast" | "org.freedesktop.portal.ScreenCast")
    )
}

/// The desktop portal's backends, which pass portal requests on to GNOME Shell.
const PORTAL_BACKENDS: [&str; 2] = [
    "/usr/libexec/xdg-desktop-portal-gnome",
    "/usr/libexec/xdg-desktop-portal-gtk",
];

/// Whether a request should alert. The portal's backend passes each portal
/// request on to GNOME Shell's own screenshot service; that relay is the same
/// screenshot, already reported when the program asked the portal. The relay
/// is recognized by its program file (`exe`, a link in `/proc`), never by its
/// process name, which any program can set to anything.
pub fn reportable_caller(exe: Option<&Path>, interface: Option<&str>) -> bool {
    let relay = interface == Some("org.gnome.Shell.Screenshot")
        && exe.is_some_and(|exe| PORTAL_BACKENDS.iter().any(|b| exe == Path::new(b)));
    !relay
}

/// Watch the session bus for programs asking GNOME for a screenshot, until
/// the future is dropped. Reports through `send` like [`watch`].
pub async fn watch_dbus(send: impl Fn(Event)) {
    use iced::futures::StreamExt;
    let unavailable = |e: zbus::Error| {
        Event::Notice(format!(
            "Screenshots taken through GNOME's screenshot service can't be watched: {e}"
        ))
    };
    let start = async {
        let monitor = zbus::Connection::session().await?;
        let lookup = zbus::Connection::session().await?;
        let rules = SCREENSHOT_CALLS
            .iter()
            .map(|r| zbus::MatchRule::try_from(*r))
            .collect::<Result<Vec<_>, _>>()?;
        zbus::fdo::MonitoringProxy::new(&monitor)
            .await?
            .become_monitor(&rules, 0)
            .await?;
        let names = zbus::fdo::DBusProxy::new(&lookup).await?;
        Ok::<_, zbus::Error>((monitor, names))
    };
    let (monitor, names) = match start.await {
        Ok(started) => started,
        Err(e) => return send(unavailable(e)),
    };
    let mut calls = zbus::MessageStream::from(&monitor);
    while let Some(message) = calls.next().await {
        let Ok(message) = message else { continue };
        let header = message.header();
        if header.message_type() != zbus::message::Type::MethodCall {
            continue;
        }
        let Some(sender) = header.sender() else {
            continue;
        };
        let pid = names
            .get_connection_unix_process_id(zbus::names::BusName::Unique(sender.to_owned()))
            .await
            .ok();
        let (program, uid) = match pid {
            Some(pid) => program(pid),
            None => ("A program".into(), None),
        };
        let exe = pid.and_then(|pid| fs::read_link(format!("/proc/{pid}/exe")).ok());
        let interface = header.interface().map(|i| i.as_str());
        if pid == Some(std::process::id()) || !reportable_caller(exe.as_deref(), interface) {
            continue;
        }
        let shot = Shot {
            pid,
            uid,
            program,
            width: 0,
            height: 0,
        };
        send(if records(interface) {
            Event::RecordingAsked(shot)
        } else {
            Event::Shot(shot)
        });
    }
}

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
    const STAMP: usize = "2026-12-27 10-00-00".len();
    !name.starts_with('.')
        && stem.contains(char::is_alphabetic)
        && (0..stem.len())
            .filter_map(|at| stem.get(at..at + STAMP))
            .filter_map(|s| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H-%M-%S").ok())
            .any(|at| (now - at).abs() < chrono::TimeDelta::days(1))
}

/// Whether the new file `name` in `folder` is a capture by GNOME, and
/// whether a recording. `known` are the [`capture_folders`]; elsewhere, and
/// in other languages, only a file `created` there with a fresh time stamp.
fn new_capture(
    folder: &Path,
    name: &str,
    created: bool,
    known: &[std::path::PathBuf],
) -> Option<bool> {
    known
        .iter()
        .any(|k| k == folder)
        .then(|| gnome_capture(name))
        .flatten()
        .or_else(|| {
            (created && stamped_capture(name, chrono::Local::now().naive_local())).then_some(false)
        })
}

/// The folders GNOME saves screenshots and recordings in: the Pictures and
/// Videos folders (from `user-dirs.dirs`) and their `Screenshots` and
/// `Screencasts` subfolders.
///
/// Pictures comes second, at [`PICTURES`].
pub(super) fn capture_folders(home: &Path) -> Vec<std::path::PathBuf> {
    let dirs = fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    let dir = |key: &str, fallback: &str| {
        dirs.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| {
                v.trim()
                    .trim_matches('"')
                    .replace("$HOME", &home.to_string_lossy())
            })
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(fallback))
    };
    let pictures = dir("XDG_PICTURES_DIR", "Pictures");
    let videos = dir("XDG_VIDEOS_DIR", "Videos");
    vec![
        pictures.join("Screenshots"),
        pictures,
        videos.join("Screencasts"),
        videos,
    ]
}

/// Where Pictures is among the [`capture_folders`].
const PICTURES: usize = 1;

fn unix_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Whether to watch the folder `path` that is in `parent`: one of the
/// `known` ones, or any in Pictures, as "Screenshots" is translated too.
fn may_hold_captures(parent: &Path, path: &Path, known: &[std::path::PathBuf]) -> bool {
    let hidden = path
        .file_name()
        .is_none_or(|n| n.as_encoded_bytes().starts_with(b"."));
    known.iter().any(|k| k == path) || (!hidden && known.get(PICTURES).is_some_and(|p| p == parent))
}

/// Watch `folder` for new files. True when it wasn't watched yet.
fn watch_folder(fd: i32, folder: &Path, watched: &mut HashMap<i32, std::path::PathBuf>) -> bool {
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
            let mut watched: HashMap<i32, std::path::PathBuf> = HashMap::new();
            let mut known = Vec::new();
            // Folders that just appeared, to watch at once: GNOME makes its
            // own with the first screenshot, and saves in it straight away.
            let mut appeared: Vec<std::path::PathBuf> = Vec::new();
            // Files found in those, which their new watch may report too.
            let mut listed = HashSet::new();
            let mut next_refresh = Instant::now();
            let mut buffer = [0u8; 4096];
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                let since = looked;
                if Instant::now() >= next_refresh {
                    next_refresh = Instant::now() + Duration::from_secs(5);
                    looked = unix_secs();
                    known = capture_folders(&home);
                    // Those watched already too: unlocking an encrypted
                    // folder puts another one in its place.
                    appeared.extend(known.iter().chain(watched.values()).cloned());
                }
                while let Some(folder) = appeared.pop() {
                    if !watch_folder(fd, &folder, &mut watched) {
                        continue;
                    }
                    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                        let path = entry.path();
                        let name = entry.file_name();
                        if entry.file_type().is_ok_and(|t| !t.is_file()) {
                            if may_hold_captures(&folder, &path, &known) {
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
                    let mut at = 0;
                    while at + 16 <= n as usize {
                        let word = |i: usize| {
                            u32::from_ne_bytes(
                                buffer[at + i..at + i + 4].try_into().expect("4 bytes"),
                            )
                        };
                        let (wd, mask, len) = (word(0) as i32, word(4), word(12) as usize);
                        let name = &buffer[at + 16..(at + 16 + len).min(n as usize)];
                        let name = String::from_utf8_lossy(name);
                        let name = name.trim_end_matches('\0');
                        if mask & libc::IN_IGNORED != 0 {
                            watched.remove(&wd);
                        } else if let Some(folder) = watched.get(&wd) {
                            let path = folder.join(name);
                            let created = mask & libc::IN_CREATE != 0;
                            if mask & libc::IN_ISDIR != 0 {
                                if may_hold_captures(folder, &path, &known) {
                                    appeared.push(path);
                                }
                            } else if let Some(recording) =
                                new_capture(folder, name, created, &known)
                            {
                                if !listed.contains(&path) {
                                    send(Event::Saved(Saved { path, recording }));
                                }
                            }
                        }
                        at += 16 + len;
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
