//! Notice the camera and microphone turning on, whatever turns them on.
//!
//! A webcam's light is usually wired to the camera, but some cameras let
//! their firmware control it, and microphones have no light at all. So
//! Sauron watches the devices themselves:
//!
//! - Camera: while a USB camera streams video, its streaming interface
//!   switches away from alternate setting 0 (no bandwidth) to one that
//!   carries video, and back when it stops. Sysfs shows this to every
//!   account, so it covers programs run as root, and merely checking the
//!   camera doesn't change it. The kernel reports every open of a camera
//!   device (inotify, again whoever opens it), and while one is open the
//!   setting is checked every [`FAST`], far quicker than a camera can start
//!   sending video, so even a single frame is caught. Cameras that stream
//!   without changing the setting count as on once a visible program has held
//!   them open for [`HELD`]. The program is found by its open `/dev/video*`
//!   file, when this account can see it.
//! - Microphone: the audio server (PulseAudio, or PipeWire's PulseAudio
//!   service) announces each new recording the moment it starts, and names
//!   the app. A program recording from the sound card directly opens its
//!   capture device, which the kernel reports at once; it is named by the
//!   capture stream's owner in `/proc/asound`.
//!
//! A program that stops before it can be named is still reported.

mod audio;
mod calls;
mod loudness;
mod opens;
#[cfg(test)]
mod tests;

pub use audio::{
    capture_owner, capture_owners, monitor_sources, recordings, stream_event, Recording,
};
use audio::{microphone_recordings, recording_user, Announcements};
use audio::{process_of, sound_server};
pub use calls::{calls, watch_calls, CallWatch};
pub use loudness::{playbacks, playing_now, set_level, Playback};
use opens::{direct_recorders, hidden_recorders, is_camera_node, is_capture_node, Opens};

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

/// How often to look while a camera is open or on (the kernel merges
/// back-to-back camera opens, so streaming is read this often).
pub const FAST: Duration = Duration::from_millis(20);
/// How often to look while only the microphone side is busy (a capture
/// device open, or a recording on): its checks run at most every
/// [`RECHECK`], so waking more often would only spin.
const MIC_WAIT: Duration = Duration::from_millis(250);
/// How often to look otherwise, in case a notification was missed.
const SLOW: Duration = Duration::from_secs(1);
/// While the audio server announces new recordings (`pactl subscribe`), it
/// is also asked directly this often, in case an announcement was missed.
const SERVER_CHECK: Duration = Duration::from_secs(10);
/// While a camera or capture device is open, or a recording is on, the
/// costlier checks (every program's open files, the audio server) run at
/// most this often; the device's own state is still read every [`FAST`].
const RECHECK: Duration = Duration::from_millis(250);
/// While a recording is on, how often the audio server is asked who records
/// (two `pactl` runs) and every program's open files are looked through.
/// Its announcements still bring new recordings at once.
const MIC_RECHECK: Duration = Duration::from_secs(1);
/// How long to wait before starting `pactl subscribe` again after it ended.
const RESUBSCRIBE: Duration = Duration::from_secs(10);
/// A camera counted open this long with no holder found and nothing
/// streaming was a missed close: the count starts again from zero.
const CAMERA_STALE: Duration = Duration::from_secs(5);
/// After any camera open, whether a camera streams is checked every [`FAST`]
/// for this long, whatever the count of open cameras says: the kernel merges
/// back-to-back open notices, so with another program checking the cameras
/// several times a second the count can reach zero while one still records.
const WATCH_AFTER_OPEN: Duration = Duration::from_secs(1);
/// A camera opened and closed again within this time (a program checking
/// what cameras there are, which desktops do several times a second) isn't
/// looked into further; one held open longer, or streaming, is.
const LINGER: Duration = Duration::from_millis(300);
/// How long a visible program must hold a camera open to count, for cameras
/// that never change their alternate setting. Checking a camera holds it
/// for a few milliseconds.
pub const HELD: Duration = Duration::from_secs(2);
/// How long a device must stay off before it counts as off.
const OFF_GRACE: Duration = Duration::from_millis(500);
/// How long a program must have stopped recording, while another goes on,
/// before its next recording counts as a new one.
const RECORDER_GONE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    Camera,
    Microphone,
}

impl Device {
    pub fn name(self) -> &'static str {
        match self {
            Device::Camera => "camera",
            Device::Microphone => "microphone",
        }
    }
}

/// A program using a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub pid: u32,
    pub uid: Option<u32>,
    pub program: String,
}

pub(super) fn program(pid: u32) -> User {
    let program = fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|c| c.trim_end().to_owned())
        .unwrap_or_else(|_| "A hidden program".into());
    let uid = fs::metadata(format!("/proc/{pid}")).ok().map(|m| m.uid());
    User { pid, uid, program }
}

/// The USB devices behind every video device.
fn camera_devices(sys: &Path) -> Vec<std::path::PathBuf> {
    let mut devices: Vec<_> = fs::read_dir(sys.join("class/video4linux"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|v| fs::canonicalize(v.path().join("device/..")).ok())
        .collect();
    devices.sort();
    devices.dedup();
    devices
}

/// Whether any camera's USB device is awake from power saving.
pub fn camera_awake(sys: &Path) -> bool {
    camera_devices(sys).iter().any(|usb| {
        fs::read_to_string(usb.join("power/runtime_status")).is_ok_and(|s| s.trim() == "active")
    })
}

/// Whether any camera is streaming video: one of its USB interfaces has left
/// alternate setting 0.
pub fn camera_streaming(sys: &Path) -> bool {
    camera_devices(sys).iter().any(|usb| {
        let Some(device) = usb.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return false;
        };
        let prefix = format!("{device}:");
        fs::read_dir(usb)
            .into_iter()
            .flatten()
            .flatten()
            // Interfaces are named "<device>:<config>.<interface>".
            .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
            .any(|e| {
                fs::read_to_string(e.path().join("bAlternateSetting"))
                    .is_ok_and(|v| v.trim().parse::<u32>().is_ok_and(|alt| alt != 0))
            })
    })
}

/// Processes this account can see with a video device open.
pub fn camera_users(proc: &Path) -> Vec<User> {
    let mut users = Vec::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let holds = fs::read_dir(entry.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .any(|target| {
                target
                    .to_str()
                    .and_then(|t| t.strip_prefix("/dev/video"))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            });
        if holds {
            users.push(program(pid));
        }
    }
    users
}

/// The owner of an open capture stream, from its `/proc/asound` status.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A device turned on. `users` is empty when the program can't be seen
    /// from this account, or stopped before it could be named; `stopped`
    /// says it was over by the time it was noticed.
    On {
        device: Device,
        users: Vec<User>,
        stopped: bool,
    },
    Off(Device),
}

/// Stops [`watch`] when dropped.
pub struct Watcher {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// One device's on/off state inside the watcher.
#[derive(Default)]
struct State {
    on: bool,
    /// When it last looked in use (for the off grace).
    last_used: Option<Instant>,
    /// Who was reported since it turned on, and when each last used it.
    told: Vec<(User, Instant)>,
}

/// The same program: by process ID, or by name for those that gave none.
fn same_user(a: &User, b: &User) -> bool {
    a.pid == b.pid && (a.pid != 0 || a.program == b.program)
}

impl State {
    /// Those of `users` not reported yet, who count as reported from now on.
    fn newcomers(&mut self, users: &[User], now: Instant) -> Vec<User> {
        self.told
            .retain(|(_, seen)| now.duration_since(*seen) < RECORDER_GONE);
        let mut new = Vec::new();
        for user in users {
            match self.told.iter_mut().find(|(told, _)| same_user(told, user)) {
                Some((_, seen)) => *seen = now,
                None => {
                    self.told.push((user.clone(), now));
                    new.push(user.clone());
                }
            }
        }
        new
    }
}

/// Watch the camera and microphone until the returned [`Watcher`] is
/// dropped. `send` gets each change, from a background thread.
pub fn watch(send: impl Fn(Event) + Send + 'static) -> Result<Watcher, String> {
    let mut opens = Opens::new()?;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = std::sync::Arc::clone(&stop);
    std::thread::Builder::new()
        .name("sauron-devices".into())
        .spawn(move || {
            let (sys, proc) = (Path::new("/sys"), Path::new("/proc"));
            let mut announcements = Announcements::start();
            let mut camera = State::default();
            let mut microphone = State::default();
            let mut camera_open = 0i32;
            let mut capture_open = 0i32;
            let mut camera_seen: Vec<User> = Vec::new();
            let mut held_since: Option<Instant> = None;
            let mut next_refresh = Instant::now();
            let mut next_slow = Instant::now();
            // The last answers of the costlier checks, and when to ask again.
            let mut camera_holders: Vec<User> = Vec::new();
            let mut camera_opened_at: Option<Instant> = None;
            let mut camera_watch_until: Option<Instant> = None;
            let mut next_camera_check = Instant::now();
            let mut server_users: Vec<User> = Vec::new();
            let mut next_server_check = Instant::now();
            let mut direct_users: Vec<User> = Vec::new();
            let mut next_direct_check = Instant::now();
            let mut next_subscribe = Instant::now() + RESUBSCRIBE;
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                let now = Instant::now();
                if now >= next_refresh {
                    opens.refresh();
                    next_refresh = now + Duration::from_secs(2);
                }
                // Wait for an open, a recording announcement, or the next look.
                let watching_camera = camera_watch_until.is_some_and(|t| Instant::now() < t);
                let fast = camera_open > 0 || camera.on || watching_camera;
                let mic_busy = capture_open > 0 || microphone.on;
                let mut fds = vec![libc::pollfd {
                    fd: opens.fd,
                    events: libc::POLLIN,
                    revents: 0,
                }];
                if let Some(fd) = announcements.as_ref().and_then(Announcements::fd) {
                    fds.push(libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    });
                }
                let wait = if fast {
                    FAST
                } else if mic_busy {
                    MIC_WAIT
                } else {
                    SLOW.min(Duration::from_millis(250))
                };
                // SAFETY: valid pollfd array of the given length.
                unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, wait.as_millis() as i32) };
                let now = Instant::now();
                let slow = now >= next_slow;
                if slow {
                    next_slow = now + SLOW;
                }

                // Opens and closes of camera and capture devices.
                for (path, change) in opens.read() {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    let name = name.unwrap_or_default();
                    if is_camera_node(&name) {
                        camera_open = (camera_open + change).max(0);
                        if change > 0 {
                            camera_watch_until = Some(now + WATCH_AFTER_OPEN);
                        }
                        if camera_open == 0 {
                            camera_opened_at = None;
                        } else if camera_opened_at.is_none() {
                            camera_opened_at = Some(now);
                        }
                    } else if is_capture_node(&name) {
                        capture_open = (capture_open + change).max(0);
                        if change > 0 {
                            let users = microphone.newcomers(&direct_recorders(proc), now);
                            if !users.is_empty() {
                                microphone.on = true;
                                microphone.last_used = Some(now);
                                send(Event::On {
                                    device: Device::Microphone,
                                    users,
                                    stopped: false,
                                });
                            }
                        }
                    }
                }

                // Camera: streaming, or held open by a visible program.
                let watching_camera = camera_watch_until.is_some_and(|t| now < t);
                if camera_open > 0 || camera.on || slow || watching_camera {
                    let streaming = camera_streaming(sys);
                    // Who has it: looked for once it streams (the program is
                    // surely still running) or has stayed open a moment, not
                    // on every brief open.
                    let lingering =
                        camera_opened_at.is_some_and(|t| now.duration_since(t) >= LINGER);
                    if streaming || lingering {
                        if now >= next_camera_check {
                            camera_holders = camera_users(proc);
                            next_camera_check = now + RECHECK;
                        }
                    } else {
                        camera_holders.clear();
                    }
                    let holders = camera_holders.clone();
                    for user in &holders {
                        if !camera_seen.iter().any(|u| u.pid == user.pid) {
                            camera_seen.push(user.clone());
                        }
                    }
                    held_since = if holders.is_empty() {
                        None
                    } else {
                        held_since.or(Some(now))
                    };
                    let held = held_since.is_some_and(|t| now.duration_since(t) >= HELD);
                    if streaming || held {
                        camera.last_used = Some(now);
                        if !camera.on {
                            camera.on = true;
                            let users = if holders.is_empty() {
                                camera_seen.clone()
                            } else {
                                holders
                            };
                            send(Event::On {
                                device: Device::Camera,
                                users,
                                stopped: false,
                            });
                        }
                    } else if camera.on
                        && camera
                            .last_used
                            .is_none_or(|t| now.duration_since(t) >= OFF_GRACE)
                    {
                        camera.on = false;
                        send(Event::Off(Device::Camera));
                    }
                    if camera_open == 0 && !streaming {
                        camera_seen.clear();
                    }
                    // A close the kernel never reported (merged notices, a
                    // full queue, a camera unplugged while open) would keep
                    // this loop fast for good: forget a count nothing backs.
                    let stale =
                        camera_opened_at.is_some_and(|t| now.duration_since(t) >= CAMERA_STALE);
                    if stale && !streaming && !camera.on && camera_holders.is_empty() {
                        camera_open = 0;
                        camera_opened_at = None;
                        camera_seen.clear();
                    }
                }
                // The same for capture devices: the kernel lists every open
                // capture stream, so a count with none behind it is reset.
                if slow && capture_open > 0 && capture_owners(Path::new("/proc/asound")).is_empty()
                {
                    capture_open = 0;
                }

                // Microphone: announcements, or a direct recorder.
                let events = announcements.as_mut().map(|a| a.read()).unwrap_or_default();
                if announcements.as_ref().is_some_and(|a| a.ended) {
                    announcements = None;
                }
                // The audio server is asked when it announces something, often
                // while a recording is on, and otherwise only as a safety net
                // (every second if its announcements stopped).
                let ask_server = !events.is_empty() || now >= next_server_check;
                if ask_server {
                    next_server_check = now
                        + if microphone.on {
                            MIC_RECHECK
                        } else if announcements.is_none() {
                            Duration::from_secs(5)
                        } else {
                            SERVER_CHECK
                        };
                }
                if ask_server || microphone.on || capture_open > 0 || slow {
                    let recording = if ask_server {
                        microphone_recordings()
                    } else {
                        None
                    };
                    if ask_server {
                        server_users.clear();
                    }
                    if let Some((streams, monitors)) = &recording {
                        for r in streams.iter().filter(|r| !monitors.contains(&r.source)) {
                            server_users.push(recording_user(r));
                        }
                        // A new stream already gone: it stopped before it
                        // could be named.
                        let gone = events
                            .iter()
                            .any(|(new, i)| *new && !streams.iter().any(|r| r.index == *i));
                        if gone && server_users.is_empty() && !microphone.on {
                            send(Event::On {
                                device: Device::Microphone,
                                users: Vec::new(),
                                stopped: true,
                            });
                            send(Event::Off(Device::Microphone));
                        }
                    }
                    let mut users = server_users.clone();
                    // Programs recording straight from the sound card: every
                    // program's open files while a capture device is open,
                    // otherwise the kernel's cheap record of stream owners.
                    if capture_open > 0 {
                        if now >= next_direct_check {
                            // Only the sound server holding the device (as it
                            // does for every recording through it): the
                            // audio server's answer already names who records.
                            let owners = capture_owners(Path::new("/proc/asound"));
                            direct_users =
                                if owners.iter().all(|&o| sound_server(proc, process_of(o))) {
                                    Vec::new()
                                } else {
                                    direct_recorders(proc)
                                };
                            next_direct_check = now + MIC_RECHECK;
                        }
                        users.extend(direct_users.iter().cloned());
                    } else {
                        direct_users.clear();
                        if slow || microphone.on {
                            users.extend(hidden_recorders());
                        }
                    }
                    users.sort_by(|a, b| (a.pid, &a.program).cmp(&(b.pid, &b.program)));
                    users.dedup_by(|a, b| same_user(a, b));
                    if !users.is_empty() {
                        microphone.last_used = Some(now);
                        // The first one, then each that joins it.
                        let users = microphone.newcomers(&users, now);
                        if !users.is_empty() {
                            microphone.on = true;
                            send(Event::On {
                                device: Device::Microphone,
                                users,
                                stopped: false,
                            });
                        }
                    } else if microphone.on
                        && microphone
                            .last_used
                            .is_none_or(|t| now.duration_since(t) >= OFF_GRACE)
                    {
                        microphone.on = false;
                        microphone.told.clear();
                        send(Event::Off(Device::Microphone));
                    }
                }
                // The audio server restarted: listen again, though not every
                // second if it keeps failing.
                if announcements.is_none() && now >= next_subscribe {
                    announcements = Announcements::start();
                    next_subscribe = now + RESUBSCRIBE;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Watcher { stop })
}
