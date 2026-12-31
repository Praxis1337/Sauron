//! The island on X11. Composited X11 only. All windows and resources
//! belong to this single connection. No grabs or global input monitoring.
//! The alert surfaces (the idle reminder's card and the four warning edges)
//! have empty input shapes.
//!
//! - `desktop`: the connection and the monitor, GNOME's clock, the glass.
//! - `surface`: the windows, their input shapes, the warning edges.
//! - `above`: the island shown over GNOME's overview (the Super key).
//! - `pace`: how often an open card's glass is read, and what shows
//!   through it.
//! - `pill_glass`: what the pill's own glass shows, and when it's read.
//! - `pointer`: dragging the pill, the pointer holding the island.
//! - `list`: the notification list card's motion.
//! - `media_ctl`: the pointer on the music: the bars held and dragged, the
//!   wheel, mute.
//! - `apps`: bringing up the app a notification came from.
//! - `dock`: whether the island is on the top bar, why not, and when the bar
//!   is tried again.
//! - `lock`: the island back as soon as the lock screen goes.
//! - `trace`: where the island sits and on what, for the bug report.
//! - `serve`: the event loop. Each pass: X events, then the tick and idle
//!   checks, the pointer over an open card, media, asks and notifications,
//!   drawing, and the wait for the next.
mod above;
mod apps;
mod desktop;
mod dock;
#[cfg(test)]
pub(super) mod fake;
mod list;
mod lock;
mod media_ctl;
mod pace;
mod pill_glass;
mod pointer;
mod serve;
mod surface;
mod trace;
use super::dconf::Watch;
use super::{
    media::Media,
    model::Frame,
    moment::{Moments, Way},
    notify::{GnomeBanners, Notices, Tray},
    paint,
    wallpaper::Wallpaper,
    Beat, Event as Output,
};
pub(in crate::app) use desktop::on_wayland;
use desktop::Desktop;
pub(in crate::app) use desktop::GnomeClock;
use sauron::overview::Overview;
use serve::serve;
use std::{
    error::Error,
    io::{ErrorKind, Read},
    os::{fd::AsRawFd, unix::net::UnixStream},
    time::{Duration, Instant},
};
use tokio::sync::watch;
pub(in crate::app) use trace::{last_placed, screens, Placed};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// GNOME's settings the island follows (dconf paths): whether it shows its
/// banners (its Do Not Disturb), and how it shows its clock.
/// Then its wallpaper, for the glass: the pictures, and which of the two
/// (light or dark) shows.
const WATCHED: [&str; 4] = [
    "/org/gnome/desktop/notifications/show-banners",
    "/org/gnome/desktop/interface/clock-",
    "/org/gnome/desktop/background/",
    "/org/gnome/desktop/interface/color-scheme",
];
const BANNERS: usize = 0;
const CLOCK: usize = 1;
const WALLPAPER: [usize; 2] = [2, 3];

/// A reason the clock can't run here at all (Wayland, no display, one too
/// small): trying again won't help. Anything else (the shell restarting, a
/// monitor changing) is tried again a while.
#[derive(Debug)]
struct Permanent(String);

impl std::fmt::Display for Permanent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for Permanent {}

fn permanent(why: impl Into<String>) -> Box<dyn Error> {
    Box::new(Permanent(why.into()))
}

/// The display can't have the island now (no monitor, or too small a
/// resolution), but may again: tried for as long as it takes.
#[derive(Debug)]
struct Waiting(String);

impl std::fmt::Display for Waiting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for Waiting {}

fn waiting(why: impl Into<String>) -> Box<dyn Error> {
    Box::new(Waiting(why.into()))
}

/// Run the island until the app stops it (`wake` closed, or `updates`
/// dropped): then Ok. A lost connection (the shell restarting, a monitor
/// changing) sets it up again, at once after a rebuild, else after a short
/// wait, for up to a minute of failing. A permanent reason, or failing
/// that long, ends it with the error.
///
/// `beat` is marked on every pass, so the app can tell when the island
/// stops drawing.
pub fn run(
    wake: &mut UnixStream,
    updates: &mut watch::Receiver<Frame>,
    beat: &Beat,
    mut send: impl FnMut(Output) -> bool,
) -> Result<()> {
    let mut fonts = paint::Fonts::new();
    // What's playing, for its bars in the island.
    let media = Media::start();
    // The wallpaper for the glass: read the first time it shows, and kept
    // across rebuilds of the windows.
    let wallpaper = Wallpaper::default();
    // Every app's notifications: their banner, and the Status zone's list
    // that keeps them. Kept across rebuilds of the windows. Listened for
    // only while Settings shows them in the island.
    let mut notices = Notices::default();
    let mut tray = Tray::default();
    // What Sauron says on the pill a moment, and what it said.
    let mut moments = (Moments::new(Instant::now()), Way::default());
    // GNOME's settings the island follows, read again when they change.
    let settings = Watch::start(&WATCHED);
    // Dropped when the clock stops: GNOME's banners come back with it.
    let mut banners = GnomeBanners::new(&mut tray, Instant::now(), settings.changed(BANNERS));
    // GNOME's overview, over which the island is drawn another way.
    let overview = Overview::start()?;
    let mut retry = Reconnect::default();
    loop {
        let started = Instant::now();
        let served = Desktop::open().and_then(|d| {
            serve(
                d,
                wake,
                (updates, &mut moments),
                &mut fonts,
                (
                    &media,
                    &wallpaper,
                    beat,
                    &settings.changed(CLOCK),
                    &WALLPAPER.map(|i| settings.changed(i)),
                    &overview,
                ),
                (&mut notices, &mut tray, &mut banners),
                &mut send,
            )
        });
        let now = Instant::now();
        match served {
            Ok(Served::Stopped) => return Ok(()),
            // Rebuild against the new monitor layout, keeping relative
            // preferences.
            Ok(Served::Rebuild) => retry = Reconnect::default(),
            Err(e) if e.is::<Permanent>() => return Err(e),
            // The connection went (the shell restarted, a monitor changed):
            // set up again in a moment, for a while, while GNOME's banners
            // stand in for the island.
            Err(e) => {
                // Off screen until it's back: the app's own windows stand
                // in for it meanwhile, rather than waiting on it.
                send(Output::Shown(false));
                let wait = if e.is::<Waiting>() {
                    send(Output::Waiting(e.to_string()));
                    retry = Reconnect::default();
                    RECONNECT_MOST
                } else if let Some(wait) = retry.failed(started, now) {
                    wait
                } else {
                    return Err(e);
                };
                let until = now + wait;
                loop {
                    let now = Instant::now();
                    if now >= until {
                        break;
                    }
                    banners.sync(false, &mut tray, now);
                    if stopped(wake, updates, until.min(now + Duration::from_millis(250))) {
                        return Ok(());
                    }
                }
            }
        }
        updates.mark_changed();
    }
}

/// How a run of [`serve`] ended well.
enum Served {
    /// The app stopped the clock.
    Stopped,
    /// The windows must be set up again: the monitors changed, or a window
    /// went away under the island.
    Rebuild,
}

/// How long the clock keeps trying to set up again after its connection
/// fails, and how long it waits between tries.
const RECONNECT_FOR: Duration = Duration::from_secs(60);
const RECONNECT_FIRST: Duration = Duration::from_secs(1);
const RECONNECT_MOST: Duration = Duration::from_secs(2);

/// Tries to set the clock up again after a failure.
#[derive(Default)]
struct Reconnect {
    /// Since when it has been failing, with no good run between.
    since: Option<Instant>,
    wait: Duration,
}

impl Reconnect {
    /// A run that `started` failed at `now`: how long to wait before the
    /// next try, or None once it has been failing too long. A run that
    /// lasted starts the count over.
    fn failed(&mut self, started: Instant, now: Instant) -> Option<Duration> {
        if now.saturating_duration_since(started) >= RECONNECT_FOR {
            *self = Self::default();
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) >= RECONNECT_FOR {
            return None;
        }
        self.wait = if self.wait.is_zero() {
            RECONNECT_FIRST
        } else {
            (self.wait * 2).min(RECONNECT_MOST)
        };
        Some(self.wait)
    }
}

/// Wait until `until`, or until the app stops the clock: true then.
fn stopped(wake: &mut UnixStream, updates: &watch::Receiver<Frame>, until: Instant) -> bool {
    let ms = until.saturating_duration_since(Instant::now()).as_millis() as i32;
    let mut fd = libc::pollfd {
        fd: wake.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: the descriptor stays open for this bounded poll.
    unsafe {
        libc::poll(&mut fd, 1, ms.max(0));
    }
    let closed = match wake.read(&mut [0; 256]) {
        Ok(0) => true,
        Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
        Ok(_) => false,
    };
    closed || updates.has_changed().is_err()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lost_connections_are_tried_again_for_a_while() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut r = Reconnect::default();
        // Failing at once, again and again: 1 s, then every 2 s, for a
        // minute.
        assert_eq!(r.failed(t, s(0)), Some(Duration::from_secs(1)));
        assert_eq!(r.failed(s(1), s(1)), Some(Duration::from_secs(2)));
        assert_eq!(r.failed(s(3), s(3)), Some(Duration::from_secs(2)));
        assert_eq!(r.failed(s(59), s(59)), Some(Duration::from_secs(2)));
        assert_eq!(r.failed(s(61), s(61)), None, "then it gives up");
        // A run that lasted starts over.
        let mut r = Reconnect::default();
        assert!(r.failed(t, s(0)).is_some());
        assert_eq!(r.failed(s(1), s(500)), Some(Duration::from_secs(1)));
        // Wayland, no display, too small: never tried again.
        let e: Box<dyn Error> = permanent("Desktop clock needs a native X11 session");
        assert!(e.is::<Permanent>());
        let e: Box<dyn Error> = "X11 compositor stopped".into();
        assert!(!e.is::<Permanent>());
    }
}
