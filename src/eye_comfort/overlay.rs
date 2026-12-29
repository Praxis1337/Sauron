//! Click-through X11 32-bit ARGB screen overlay for Eyes Comfort.
//!
//! Creates a single `override_redirect` window spanning the entire virtual X11
//! desktop with an empty `SK::INPUT` shape (via both XShape and XFixes) so all
//! pointer and keyboard events pass straight through to windows underneath.
//! Because the window lives on Sauron's own X11 connection, closing or
//! crashing Sauron automatically destroys the overlay immediately.
//!
//! Whatever opens after it (the island's cards, a notification, a menu)
//! opens above it. The X server says when that happens, and the overlay goes
//! back on top at once, so nothing new stays bright.

use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::shape;
use x11rb::protocol::xfixes;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ColormapAlloc, ConfigureWindowAux, ConnectionExt,
    CreateWindowAux, EventMask, PropMode, StackMode, VisualClass, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// The screen's size and what's on top are looked at this often anyway.
const CHECK: Duration = Duration::from_secs(2);
/// Raised at once this many times within [`RAISES_WITHIN`], then only at the
/// next check: another program that keeps itself on top must not start an
/// endless race with the overlay.
const RAISES: u32 = 30;
const RAISES_WITHIN: Duration = Duration::from_secs(1);

enum OverlayCmd {
    /// Show/update the overlay with premultiplied ARGB pixel, or hide on `None`.
    Apply(Option<u32>),
    /// Destroy the overlay and stop the worker thread.
    Shutdown,
}

/// Handle owned by `App` to control the background X11 dimming overlay.
pub struct OverlayHandle {
    tx: Option<Sender<OverlayCmd>>,
    /// Wakes the thread, which sleeps on the X server too, for a command.
    wake: Option<UnixStream>,
    last_argb: Option<u32>,
}

impl Default for OverlayHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayHandle {
    /// Start the lightweight X11 overlay controller thread.
    /// In unit tests, stays a no-op so headless test runs never touch X11.
    pub fn new() -> Self {
        let started = if cfg!(test) { None } else { Self::start().ok() };
        let (tx, wake) = started.unzip();
        Self {
            tx,
            wake,
            last_argb: None,
        }
    }

    fn start() -> std::io::Result<(Sender<OverlayCmd>, UnixStream)> {
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("eye-overlay".into())
            .spawn(move || overlay_worker(rx, woken))?;
        Ok((tx, wake))
    }

    fn send(&self, cmd: OverlayCmd) {
        if let (Some(tx), Some(mut wake)) = (&self.tx, self.wake.as_ref()) {
            let _ = tx.send(cmd);
            // Full: it's being woken already.
            let _ = wake.write(&[1]);
        }
    }

    /// Whether the overlay's controller thread is running.
    pub fn running(&self) -> bool {
        self.tx.is_some()
    }

    /// Whether the screen coat is asked to show.
    pub fn showing(&self) -> bool {
        self.last_argb.is_some()
    }

    /// Update the overlay color/opacity (`None` hides it). Deduplicates
    /// identical updates so dragging/ticks don't spam X11.
    pub fn apply(&mut self, argb: Option<u32>) {
        if self.last_argb == argb {
            return;
        }
        self.last_argb = argb;
        self.send(OverlayCmd::Apply(argb));
    }

    /// Explicitly tear down the overlay (also called automatically on `Drop`).
    pub fn shutdown(&mut self) {
        self.last_argb = None;
        self.send(OverlayCmd::Shutdown);
        self.tx = None;
        self.wake = None;
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// How often the overlay may go back on top at once.
struct Raises {
    since: Instant,
    done: u32,
}

impl Raises {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            done: 0,
        }
    }

    /// Whether it may be raised at once now; counts it if so.
    fn allow(&mut self, now: Instant) -> bool {
        if now.duration_since(self.since) >= RAISES_WITHIN {
            *self = Self::new(now);
        }
        let allowed = self.done < RAISES;
        self.done += u32::from(allowed);
        allowed
    }
}

/// Whether what the X server said can leave a window above `overlay`: one
/// that's shown or moved, but never the overlay itself.
fn may_cover(event: &Event, overlay: u32) -> bool {
    match event {
        Event::MapNotify(e) => e.window != overlay,
        Event::ConfigureNotify(e) => e.window != overlay,
        _ => false,
    }
}

struct X11Overlay {
    conn: RustConnection,
    root: u32,
    win: u32,
    cmap: u32,
    mapped: bool,
    raises: Raises,
    width: u16,
    height: u16,
}

impl X11Overlay {
    fn create(initial_argb: u32) -> Option<Self> {
        let (conn, screen_num) = RustConnection::connect(None).ok()?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels.max(1);
        let height = screen.height_in_pixels.max(1);

        // Locate a 32-bit TrueColor ARGB visual supported by the compositor.
        let visual_id = screen
            .allowed_depths
            .iter()
            .find(|d| d.depth == 32)
            .and_then(|d| {
                d.visuals
                    .iter()
                    .find(|v| v.class == VisualClass::TRUE_COLOR)
                    .map(|v| v.visual_id)
            })?;

        let cmap = conn.generate_id().ok()?;
        conn.create_colormap(ColormapAlloc::NONE, cmap, root, visual_id)
            .ok()?;

        let win = conn.generate_id().ok()?;
        let aux = CreateWindowAux::new()
            .background_pixel(initial_argb)
            .border_pixel(0)
            .override_redirect(1)
            .colormap(cmap)
            .event_mask(EventMask::NO_EVENT);

        conn.create_window(
            32,
            win,
            root,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            visual_id,
            &aux,
        )
        .ok()?;

        // Set EWMH hints so compositors treat this as a non-intrusive overlay
        // that never appears in Alt+Tab, dock, or pagers.
        let set_atoms = |prop_name: &[u8], values: &[&[u8]]| {
            let Some(prop) = conn
                .intern_atom(false, prop_name)
                .ok()
                .and_then(|c| c.reply().ok())
            else {
                return;
            };
            let mut atoms = Vec::with_capacity(values.len());
            for v in values {
                if let Some(a) = conn.intern_atom(false, v).ok().and_then(|c| c.reply().ok()) {
                    atoms.push(a.atom);
                }
            }
            if !atoms.is_empty() {
                let _ = conn.change_property32(
                    PropMode::REPLACE,
                    win,
                    prop.atom,
                    AtomEnum::ATOM,
                    &atoms,
                );
            }
        };
        set_atoms(b"_NET_WM_WINDOW_TYPE", &[b"_NET_WM_WINDOW_TYPE_DOCK"]);
        set_atoms(
            b"_NET_WM_STATE",
            &[
                b"_NET_WM_STATE_ABOVE",
                b"_NET_WM_STATE_STICKY",
                b"_NET_WM_STATE_SKIP_TASKBAR",
                b"_NET_WM_STATE_SKIP_PAGER",
            ],
        );
        let _ = conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"Sauron Eyes Comfort",
        );

        // Make the overlay 100% click-through via empty INPUT shape region.
        let _ = shape::rectangles(
            &conn,
            shape::SO::SET,
            shape::SK::INPUT,
            x11rb::protocol::xproto::ClipOrdering::UNSORTED,
            win,
            0,
            0,
            &[],
        );
        if xfixes::query_version(&conn, 5, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some()
        {
            if let Ok(region) = conn.generate_id() {
                if xfixes::create_region(&conn, region, &[]).is_ok() {
                    let _ =
                        xfixes::set_window_shape_region(&conn, win, shape::SK::INPUT, 0, 0, region);
                    let _ = xfixes::destroy_region(&conn, region);
                }
            }
        }

        let _ = conn.flush();
        Some(Self {
            conn,
            root,
            win,
            cmap,
            mapped: false,
            raises: Raises::new(Instant::now()),
            width,
            height,
        })
    }

    fn apply(&mut self, argb: u32) {
        let aux = ChangeWindowAttributesAux::new().background_pixel(argb);
        let _ = self.conn.change_window_attributes(self.win, &aux);
        if !self.mapped {
            self.listen(true);
            let _ = self.conn.map_window(self.win);
            self.mapped = true;
        }
        self.raise();
        let _ = self.conn.clear_area(false, self.win, 0, 0, 0, 0);
        let _ = self.conn.flush();
    }

    /// Hear of the windows shown and moved on the screen, only while the
    /// overlay shows: hidden, it sleeps.
    fn listen(&self, on: bool) {
        let mask = if on {
            EventMask::SUBSTRUCTURE_NOTIFY
        } else {
            EventMask::NO_EVENT
        };
        let aux = ChangeWindowAttributesAux::new().event_mask(mask);
        let _ = self.conn.change_window_attributes(self.root, &aux);
    }

    fn raise(&self) {
        let _ = self.conn.configure_window(
            self.win,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
    }

    /// Go back on top of whatever just opened. False once the X server is
    /// gone.
    fn keep_on_top(&mut self) -> bool {
        // Asking what's on top can bring more events in with the answer:
        // none may be left unread, as the socket would not say so again.
        loop {
            let mut covered = false;
            loop {
                match self.conn.poll_for_event() {
                    Ok(Some(event)) => covered |= may_cover(&event, self.win),
                    Ok(None) => break,
                    Err(_) => return false,
                }
            }
            if !covered || !self.mapped {
                return true;
            }
            if !self.on_top() && self.raises.allow(Instant::now()) {
                self.raise();
                let _ = self.conn.flush();
            }
        }
    }

    /// Whether nothing is above it. The X server lists the windows from the
    /// bottom to the top.
    fn on_top(&self) -> bool {
        self.conn
            .query_tree(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|tree| tree.children.last() == Some(&self.win))
    }

    fn sync_screen_geometry(&mut self) {
        if !self.mapped {
            return;
        }
        if let Some(geom) = self
            .conn
            .get_geometry(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            let w = geom.width.max(1);
            let h = geom.height.max(1);
            if w != self.width || h != self.height {
                self.width = w;
                self.height = h;
                let _ = self.conn.configure_window(
                    self.win,
                    &ConfigureWindowAux::new()
                        .x(0)
                        .y(0)
                        .width(u32::from(w))
                        .height(u32::from(h))
                        .stack_mode(StackMode::ABOVE),
                );
                let _ = self.conn.clear_area(false, self.win, 0, 0, 0, 0);
                let _ = self.conn.flush();
                return;
            }
        }
        // Raised again on every check too, in case it was above too often
        // for `keep_on_top` to go on.
        self.raise();
        let _ = self.conn.flush();
    }

    fn hide(&mut self) {
        if self.mapped {
            self.listen(false);
            let _ = self.conn.unmap_window(self.win);
            let _ = self.conn.flush();
            self.mapped = false;
        }
    }

    fn destroy(self) {
        let _ = self.conn.destroy_window(self.win);
        let _ = self.conn.free_colormap(self.cmap);
        let _ = self.conn.flush();
    }
}

fn overlay_worker(rx: Receiver<OverlayCmd>, mut woken: UnixStream) {
    let mut overlay: Option<X11Overlay> = None;
    let mut next_check = Instant::now() + CHECK;
    loop {
        loop {
            match rx.try_recv() {
                Ok(OverlayCmd::Apply(Some(argb))) => {
                    if overlay.is_none() {
                        overlay = X11Overlay::create(argb);
                    }
                    if let Some(ov) = overlay.as_mut() {
                        ov.apply(argb);
                    }
                }
                Ok(OverlayCmd::Apply(None)) => {
                    if let Some(ov) = overlay.as_mut() {
                        ov.hide();
                    }
                }
                Ok(OverlayCmd::Shutdown) | Err(TryRecvError::Disconnected) => {
                    if let Some(ov) = overlay.take() {
                        ov.destroy();
                    }
                    return;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        let now = Instant::now();
        if now >= next_check {
            next_check = now + CHECK;
            if let Some(ov) = overlay.as_mut() {
                ov.sync_screen_geometry();
            }
        }
        // Last before it sleeps: every answer above can bring events in.
        if overlay.as_mut().is_some_and(|ov| !ov.keep_on_top()) {
            overlay = None;
        }
        let x11 = overlay.as_ref().map(|ov| ov.conn.stream().as_raw_fd());
        sleep(&woken, x11, next_check);
        // A command's bytes, all at once; at its end, `rx` says it's over.
        while matches!(woken.read(&mut [0; 64]), Ok(n) if n > 0) {}
    }
}

/// Wait for a command or the X server, `until` at the latest.
fn sleep(woken: &UnixStream, x11: Option<RawFd>, until: Instant) {
    let on = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // A descriptor below zero is left out.
    let mut fds = [on(woken.as_raw_fd()), on(x11.unwrap_or(-1))];
    let ms = until
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(CHECK.as_millis()) as i32
        + 1;
    // SAFETY: both descriptors stay open for this poll, and `fds` is a
    // valid array of that length.
    let said = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
    // Unless a signal cut it short, a poll that fails would fail at once
    // every time.
    if said < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
        std::thread::sleep(CHECK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::{ConfigureNotifyEvent, DestroyNotifyEvent, MapNotifyEvent};

    #[test]
    fn only_other_windows_shown_or_moved_can_cover_it() {
        let shown = |window| {
            Event::MapNotify(MapNotifyEvent {
                window,
                ..Default::default()
            })
        };
        let moved = |window| {
            Event::ConfigureNotify(ConfigureNotifyEvent {
                window,
                ..Default::default()
            })
        };
        let gone = Event::DestroyNotify(DestroyNotifyEvent::default());
        assert!(may_cover(&shown(7), 5));
        assert!(may_cover(&moved(7), 5));
        // Its own raise must not make it raise itself again.
        assert!(!may_cover(&shown(5), 5));
        assert!(!may_cover(&moved(5), 5));
        assert!(!may_cover(&gone, 5));
    }

    #[test]
    fn it_never_races_a_window_that_keeps_itself_on_top() {
        let start = Instant::now();
        let mut raises = Raises::new(start);
        for _ in 0..RAISES {
            assert!(raises.allow(start));
        }
        assert!(!raises.allow(start));
        assert!(!raises.allow(start + RAISES_WITHIN / 2));
        // Then it's at once again.
        assert!(raises.allow(start + RAISES_WITHIN));
    }

    /// A closed handle ends the sleep at once, so the thread can end too.
    #[test]
    fn a_command_or_a_closed_handle_ends_the_sleep() {
        let (mut wake, woken) = UnixStream::pair().unwrap();
        let far = || Instant::now() + CHECK;
        let quick = |woken: &UnixStream| {
            let start = Instant::now();
            sleep(woken, None, far());
            start.elapsed() < CHECK / 2
        };
        wake.write_all(&[1]).unwrap();
        assert!(quick(&woken));
        (&woken).read_exact(&mut [0]).unwrap();
        drop(wake);
        assert!(quick(&woken));
    }
}
