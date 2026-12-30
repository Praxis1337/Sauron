//! Notice programs taking pictures of the screen on X11.
//!
//! X11 has no way to refuse a screenshot: any program on the display may ask
//! the X server for the screen's contents. What Sauron can do is notice
//! every such request as it happens. The X server's RECORD extension shows
//! the requests other programs send; a screenshot is a `GetImage` (or the
//! faster MIT-SHM `ShmGetImage`) of the whole screen, the root window, or of
//! another program's window. Copying another program's window into a picture
//! of one's own (`CopyArea`, `CopyPlane`, RENDER's `CreatePicture`) or naming
//! its contents with Composite (`NameWindowPixmap`, how window capture works)
//! counts too. Every X client gets its own range of resource IDs, so an ID
//! tells who created the window: programs reading back their own windows are
//! not counted, nor is the desktop's compositor, which draws every window,
//! nor Sauron's own cards, which read what's behind their glass.
//! The X-Resource extension then names the program that sent the request.
//!
//! Screenshot tools, VNC servers and screen sharing all work this way, so one
//! alert covers them all: a screenshot alerts once; continuous capture alerts
//! at its first frame and again only after it has been quiet for a while.
//!
//! GNOME can also take the picture itself, inside GNOME Shell, when a program
//! asks over D-Bus: through the desktop portal (any program, no dialog for
//! programs that aren't sandboxed) or GNOME Shell's own screenshot service.
//! Those never reach the X server, so [`watch_dbus`] listens on the session
//! bus for such requests and names the program that sent them. GNOME's own
//! PrintScreen key and screen recorder ask nobody: [`watch_saved`] notices
//! their files as they appear in its folders.

mod dbus;
mod own;
mod saved;
#[cfg(test)]
mod tests;
mod x11;

pub use dbus::{reportable_caller, watch_dbus};
#[cfg(test)]
use dbus::{watch_bus, SCREENSHOT_CALLS};
use own::is_own_card;
pub use own::{hand_over, own_card, take_over, OwnCard, HANDOVER};
pub use saved::{gnome_capture, watch_saved, SavedWatcher};
#[cfg(test)]
use saved::{stamped_capture, CaptureFolders};
#[cfg(test)]
use x11::is_trusted_compositor_exe;
pub use x11::{foreign, image_reads, watch, Majors, Read, Watcher};
#[cfg(test)]
use x11::{COPY_AREA, COPY_PLANE, CREATE_PICTURE, GET_IMAGE, NAME_WINDOW_PIXMAP, SHM_GET_IMAGE};

use std::{
    collections::HashMap,
    os::unix::fs::MetadataExt,
    time::{Duration, Instant},
};

/// One program reading the whole screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    /// None for a program connected over the network.
    pub pid: Option<u32>,
    pub uid: Option<u32>,
    pub program: String,
    pub width: u16,
    pub height: u16,
}

impl Shot {
    pub fn detail(&self) -> String {
        // The size isn't shown: many tools read the screen in strips, so the
        // first request says little about how much was captured.
        let who = match (self.pid, self.uid) {
            (Some(pid), Some(uid)) => format!("pid {pid}, uid {uid}"),
            (Some(pid), None) => format!("pid {pid}"),
            _ => "connected over the network".into(),
        };
        format!("{} took a picture of your screen ({who})", self.program)
    }

    /// For a request to record the screen.
    pub fn recording_detail(&self) -> String {
        let who = match (self.pid, self.uid) {
            (Some(pid), Some(uid)) => format!("pid {pid}, uid {uid}"),
            (Some(pid), None) => format!("pid {pid}"),
            _ => "connected over the network".into(),
        };
        format!("{} asked to record your screen ({who})", self.program)
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    /// The watcher is running.
    Watching,
    Shot(Shot),
    /// The watcher can't run here (no X display, or no RECORD extension).
    Unavailable(String),
    /// Part of the watching can't run; worth a line in the activity feed.
    Notice(String),
    /// GNOME saved a screenshot or started saving a screen recording.
    Saved(Saved),
    /// A program asked GNOME (or the desktop portal) to record the screen.
    RecordingAsked(Shot),
}

/// A screenshot or screen recording GNOME Shell made itself (the PrintScreen
/// key, or a program pressing it), which never reaches the X server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub path: std::path::PathBuf,
    /// A screen recording rather than a screenshot.
    pub recording: bool,
}

impl Saved {
    pub fn detail(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (what, how) = if self.recording {
            (
                "GNOME is recording your screen",
                "GNOME's screen recorder (Ctrl+Shift+Alt+R)",
            )
        } else {
            ("GNOME took a screenshot", "the PrintScreen key")
        };
        format!("{what}, saved as {name}. That is {how}, or a program pressing it for you.")
    }
}

pub const QUIET: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Throttle {
    last: HashMap<u32, Instant>,
}

impl Throttle {
    /// Record a read by `client`; true when it starts a new capture.
    pub fn fresh(&mut self, client: u32, now: Instant) -> bool {
        let new = self
            .last
            .get(&client)
            .is_none_or(|t| now.duration_since(*t) >= QUIET);
        self.last.insert(client, now);
        self.last.retain(|_, t| now.duration_since(*t) < QUIET * 6);
        new
    }

    /// A client disconnected. The X server hands its id to the next program
    /// that connects, which must count as a new capture.
    pub fn forget(&mut self, client: u32) {
        self.last.remove(&client);
    }
}

pub(super) fn program(pid: u32) -> (String, Option<u32>) {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|c| c.trim_end().to_owned())
        .unwrap_or_else(|_| "A hidden program".into());
    let uid = std::fs::metadata(format!("/proc/{pid}"))
        .ok()
        .map(|m| m.uid());
    (name, uid)
}
