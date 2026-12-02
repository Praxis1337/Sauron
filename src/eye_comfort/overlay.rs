//! Click-through X11 32-bit ARGB screen overlay for Eyes Comfort.
//!
//! Creates a single `override_redirect` window spanning the entire virtual X11
//! desktop with an empty `SK::INPUT` shape (via both XShape and XFixes) so all
//! pointer and keyboard events pass straight through to windows underneath.
//! Because the window lives on Sauron's own X11 connection, closing or
//! crashing Sauron automatically destroys the overlay immediately.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::shape;
use x11rb::protocol::xfixes;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ColormapAlloc, ConfigureWindowAux, ConnectionExt,
    CreateWindowAux, EventMask, PropMode, StackMode, VisualClass, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

enum OverlayCmd {
    /// Show/update the overlay with premultiplied ARGB pixel, or hide on `None`.
    Apply(Option<u32>),
    /// Destroy the overlay and stop the worker thread.
    Shutdown,
}

/// Handle owned by `App` to control the background X11 dimming overlay.
pub struct OverlayHandle {
    tx: Option<Sender<OverlayCmd>>,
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
        if cfg!(test) {
            return Self {
                tx: None,
                last_argb: None,
            };
        }
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("eye-overlay".into())
            .spawn(move || overlay_worker(rx));
        Self {
            tx: spawned.ok().map(|_| tx),
            last_argb: None,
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
        if let Some(tx) = &self.tx {
            let _ = tx.send(OverlayCmd::Apply(argb));
        }
    }

    /// Explicitly tear down the overlay (also called automatically on `Drop`).
    pub fn shutdown(&mut self) {
        self.last_argb = None;
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(OverlayCmd::Shutdown);
        }
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct X11Overlay {
    conn: RustConnection,
    screen_num: usize,
    win: u32,
    cmap: u32,
    mapped: bool,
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
            screen_num,
            win,
            cmap,
            mapped: false,
            width,
            height,
        })
    }

    fn apply(&mut self, argb: u32) {
        let aux = ChangeWindowAttributesAux::new().background_pixel(argb);
        let _ = self.conn.change_window_attributes(self.win, &aux);
        if !self.mapped {
            let _ = self.conn.map_window(self.win);
            self.mapped = true;
        }
        let _ = self.conn.configure_window(
            self.win,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
        let _ = self.conn.clear_area(false, self.win, 0, 0, 0, 0);
        let _ = self.conn.flush();
    }

    fn sync_screen_geometry(&mut self) {
        if !self.mapped {
            return;
        }
        let root = self.conn.setup().roots[self.screen_num].root;
        if let Some(geom) = self
            .conn
            .get_geometry(root)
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
        // Raise it again on every check: a full-screen window, a menu or the
        // unlock screen can end up above it, and nothing else brings it back.
        let _ = self.conn.configure_window(
            self.win,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
        let _ = self.conn.flush();
    }

    fn hide(&mut self) {
        if self.mapped {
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

fn overlay_worker(rx: Receiver<OverlayCmd>) {
    let mut overlay: Option<X11Overlay> = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(2)) {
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
            Ok(OverlayCmd::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(ov) = overlay.take() {
                    ov.destroy();
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(ov) = overlay.as_mut() {
                    ov.sync_screen_geometry();
                }
            }
        }
    }
}
