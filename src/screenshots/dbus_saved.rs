use super::{program, Event, Saved, Shot};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// Requests that make GNOME take a screenshot for the caller.
pub(super) const SCREENSHOT_CALLS: [&str; 4] = [
    "type='method_call',interface='org.freedesktop.portal.Screenshot',member='Screenshot'",
    "type='method_call',interface='org.gnome.Shell.Screenshot'",
    // Screen recordings: GNOME's own (which can save anywhere, not only to
    // the Videos folder watched for new files), and the portal's.
    "type='method_call',interface='org.gnome.Shell.Screencast'",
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

/// The folders GNOME saves screenshots and recordings in: the Pictures and
/// Videos folders (from `user-dirs.dirs`) and their `Screenshots` and
/// `Screencasts` subfolders.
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
    std::thread::Builder::new()
        .name(crate::THREAD_NAME.into())
        .spawn(move || {
            let mut watched: HashMap<i32, std::path::PathBuf> = HashMap::new();
            let mut next_refresh = Instant::now();
            let mut buffer = [0u8; 4096];
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                // The subfolders appear with the first screenshot or recording.
                if Instant::now() >= next_refresh {
                    next_refresh = Instant::now() + Duration::from_secs(5);
                    for folder in capture_folders(&home) {
                        if watched.values().any(|w| *w == folder) || !folder.is_dir() {
                            continue;
                        }
                        let Ok(c) = std::ffi::CString::new(folder.as_os_str().as_encoded_bytes())
                        else {
                            continue;
                        };
                        // SAFETY: valid descriptor and NUL-terminated path.
                        let wd = unsafe {
                            libc::inotify_add_watch(
                                fd,
                                c.as_ptr(),
                                libc::IN_CREATE | libc::IN_MOVED_TO,
                            )
                        };
                        if wd >= 0 {
                            watched.insert(wd, folder);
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
                        } else if mask & libc::IN_ISDIR == 0 {
                            if let (Some(folder), Some(recording)) =
                                (watched.get(&wd), gnome_capture(name))
                            {
                                send(Event::Saved(Saved {
                                    path: folder.join(name),
                                    recording,
                                }));
                            }
                        }
                        at += 16 + len;
                    }
                }
            }
            // SAFETY: closing the descriptor this thread owns.
            unsafe { libc::close(fd) };
        })
        .map_err(|e| e.to_string())?;
    Ok(SavedWatcher { stop })
}
