//! Composited X11 only. All windows and resources belong to this single connection.
//! No grabs or global input monitoring. The alert surfaces have empty input shapes.
use super::{
    island::{Mode, Shape},
    model::*,
    paint, Event as Output,
};
use std::{
    error::Error,
    os::fd::AsRawFd,
    time::{Duration, Instant},
};
use std::{
    io::{ErrorKind, Read},
    os::unix::net::UnixStream,
};
use tokio::sync::watch;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::{
    connection::Connection,
    protocol::{composite, randr, shape, xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Desktop {
    c: RustConnection,
    root: Window,
    screen_size: (u16, u16),
    compositor: Atom,
    active: Atom,
    state: Atom,
    fullscreen: Atom,
    area: Atom,
    visual: u32,
    map: Colormap,
    gc: Gcontext,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    top: i32,
}
impl Desktop {
    fn open() -> Result<Self> {
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
        {
            return Err("Desktop clock needs a native X11 session".into());
        }
        let (c, n) = RustConnection::connect(None)?;
        let screen = &c.setup().roots[n];
        let root = screen.root;
        let screen_size = (screen.width_in_pixels, screen.height_in_pixels);
        let atom = c
            .intern_atom(false, format!("_NET_WM_CM_S{n}").as_bytes())?
            .reply()?
            .atom;
        if c.get_selection_owner(atom)?.reply()?.owner == 0 {
            return Err("an X11 compositor is required".into());
        }
        let version = shape::query_version(&c)?.reply()?;
        if (version.major_version, version.minor_version) < (1, 1) {
            return Err("X Shape input regions unavailable".into());
        }
        if c.setup().image_byte_order != ImageOrder::LSB_FIRST {
            return Err("unsupported pixel order".into());
        }
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| d.visuals.iter())
            .find(|v| {
                v.class == VisualClass::TRUE_COLOR
                    && v.red_mask == 0xff0000
                    && v.green_mask == 0xff00
                    && v.blue_mask == 255
            })
            .ok_or("No compatible ARGB visual")?
            .visual_id;
        let map = c.generate_id()?;
        c.create_colormap(ColormapAlloc::NONE, map, root, visual)?
            .check()?;
        let gc = c.generate_id()?;
        let scratch = c.generate_id()?;
        c.create_pixmap(32, scratch, root, 1, 1)?.check()?;
        c.create_gc(gc, scratch, &CreateGCAux::new().graphics_exposures(0))?
            .check()?;
        c.free_pixmap(scratch)?;
        let monitors = randr::get_monitors(&c, root, true)?.reply()?.monitors;
        let m = monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| monitors.first())
            .ok_or("No monitor")?;
        let (x, y, w, h) = (m.x as i32, m.y as i32, m.width as i32, m.height as i32);
        if w < 420 || h < 590 {
            return Err("Desktop clock needs a display at least 420 × 590".into());
        }
        let area = c.intern_atom(false, b"_NET_WORKAREA")?.reply()?.atom;
        let reply = c
            .get_property(false, root, area, AtomEnum::CARDINAL, 0, 4)?
            .reply()?;
        let top = reply
            .value32()
            .and_then(|mut v| v.nth(1))
            .map_or(0, |t| t as i32 - y);
        let top = if (24..=56).contains(&top) { top } else { 0 };
        randr::select_input(
            &c,
            root,
            randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE,
        )?;
        c.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        let active = c.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;
        let state = c.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
        let fullscreen = c
            .intern_atom(false, b"_NET_WM_STATE_FULLSCREEN")?
            .reply()?
            .atom;
        Ok(Self {
            compositor: atom,
            active,
            state,
            fullscreen,
            area,
            c,
            root,
            screen_size,
            visual,
            map,
            gc,
            x,
            y,
            w,
            h,
            top,
        })
    }
    fn fullscreen(&self) -> bool {
        let Ok(Some(id)) = self
            .c
            .get_property(false, self.root, self.active, AtomEnum::WINDOW, 0, 1)
            .map(|cookie| cookie.reply().ok().and_then(|r| r.value32()?.next()))
        else {
            return false;
        };
        if id == 0 {
            return false;
        }
        self.c
            .get_property(false, id, self.state, AtomEnum::ATOM, 0, 128)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|r| {
                r.value32()
                    .is_some_and(|mut v| v.any(|a| a == self.fullscreen))
            })
    }
    fn idle(&self) -> Option<u32> {
        Some(
            self.c
                .screensaver_query_info(self.root)
                .ok()?
                .reply()
                .ok()?
                .ms_since_user_input,
        )
    }
    // Docked, the island sits in the middle of the top bar, over the
    // desktop's own date and time. None when there's no top bar to sit on.
    fn gap(&self) -> Option<(i32, i32)> {
        if self.top == 0 || self.w < PILL_W + 16 {
            return None;
        }
        let x = (self.w - PILL_W) / 2;
        Some((x, x))
    }
    fn travel(&self) -> (i32, i32) {
        (self.w - PILL_W - 16, self.h - self.top - 56)
    }
    fn position(&self, p: (u16, u16)) -> (i32, i32) {
        let (w, h) = self.travel();
        (
            8 + (i32::from(p.0) * w + 500) / 1000,
            self.top + 8 + (i32::from(p.1) * h + 500) / 1000,
        )
    }
    fn relative(&self, x: i32, y: i32) -> (u16, u16) {
        let (w, h) = self.travel();
        (
            (((x - 8) * 1000 + w / 2) / w).clamp(0, 1000) as u16,
            (((y - self.top - 8) * 1000 + h / 2) / h).clamp(0, 1000) as u16,
        )
    }
    fn place(&self, pos: (i32, i32), docked: bool) -> (i32, i32, i32) {
        if let Some((left, right)) = self.gap().filter(|_| docked) {
            let h = (self.top - 4).min(30);
            ((left + right) / 2, (self.top - h) / 2, h)
        } else {
            (
                pos.0.clamp(8, self.w - PILL_W - 8),
                pos.1.clamp(self.top + 8, self.h - 48),
                38,
            )
        }
    }
    fn wait(&self, wake: &UnixStream, ms: i32) {
        let mut fds = [self.c.stream().as_raw_fd(), wake.as_raw_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: both descriptors remain open for this bounded poll.
        unsafe {
            libc::poll(fds.as_mut_ptr(), 2, ms);
        }
    }
}
/// A rounded rectangle in a window: left, top, width, height, corner.
type Rounded = (i32, i32, i32, i32, i32);

struct Surface {
    id: Window,
    dock_input: Option<Window>,
    /// The top bar input window reaches from the screen's top to the bar's
    /// bottom: how far above the surface it starts, and how tall it is.
    dock_span: (i32, i32),
    back: Pixmap,
    w: i32,
    h: i32,
    visible: bool,
    at: (i32, i32),
}
impl Surface {
    fn new(d: &Desktop, name: &str, w: i32, h: i32, interactive: bool) -> Result<Self> {
        let c = &d.c;
        let id = c.generate_id()?;
        let events = if interactive {
            EventMask::BUTTON_PRESS
                | EventMask::BUTTON_RELEASE
                | EventMask::KEY_PRESS
                | EventMask::FOCUS_CHANGE
                | EventMask::POINTER_MOTION
                | EventMask::LEAVE_WINDOW
                | EventMask::EXPOSURE
        } else {
            EventMask::EXPOSURE
        };
        let aux = CreateWindowAux::new()
            .colormap(d.map)
            .override_redirect(1)
            .background_pixel(0)
            .border_pixel(0)
            .event_mask(events);
        c.create_window(
            32,
            id,
            d.root,
            0,
            0,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            d.visual,
            &aux,
        )?
        .check()?;
        c.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            name.as_bytes(),
        )?;
        let back = c.generate_id()?;
        c.create_pixmap(32, back, id, w as u16, h as u16)?.check()?;
        let region = if interactive {
            let radius = if w == PILL_W { h / 2 } else { 20 };
            (0..h)
                .map(|i| {
                    let dy = (radius - 1 - i.min(h - i - 1)).max(0);
                    let inset = radius - ((radius * radius - dy * dy) as f32).sqrt() as i32;
                    Rectangle {
                        x: inset as i16,
                        y: i as i16,
                        width: (w - 2 * inset) as u16,
                        height: 1,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        shape::rectangles(
            c,
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            id,
            0,
            0,
            &region,
        )?
        .check()?;
        Ok(Self {
            id,
            dock_input: None,
            dock_span: (0, h),
            back,
            w,
            h,
            visible: false,
            at: (-1, -1),
        })
    }
    // GNOME draws override-redirect windows over its bar, but the XComposite
    // overlay still owns the clicks. A root-window raise cannot get above it.
    // Only add a hit area when the server actually routes this pill to the
    // overlay. Never change the shell's input shape or select events on it.
    fn attach_dock_input(&mut self, d: &Desktop) -> Result<()> {
        let c = &d.c;
        let x = (self.at.0 + d.x) as i16;
        let y = (self.at.1 + d.y) as i16;
        let hit = c
            .translate_coordinates(d.root, d.root, x + self.w as i16 / 2, y + self.h as i16 / 2)?
            .reply()?
            .child;
        if hit == self.id {
            return Ok(());
        }
        // The composite overlay is the one root child omitted by QueryTree.
        // Avoid creating an overlay on desktops where none is in use.
        if hit == 0 || c.query_tree(d.root)?.reply()?.children.contains(&hit) {
            return Err("Top bar is covered by another window".into());
        }
        composite::query_version(c, 0, 4)?.reply()?;
        let overlay = composite::get_overlay_window(c, d.root)?
            .reply()?
            .overlay_win;
        composite::release_overlay_window(c, d.root)?.check()?;
        if hit != overlay {
            return Err("Top bar does not accept clock input".into());
        }
        // The whole height of the bar, so its very top and bottom edge
        // above and below the capsule are Sauron's too.
        self.dock_span = (self.at.1.max(0), d.top.max(self.at.1 + self.h));
        let id = c.generate_id()?;
        c.create_window(
            0,
            id,
            overlay,
            x,
            y - self.dock_span.0 as i16,
            self.w as u16,
            self.dock_span.1 as u16,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1).event_mask(
                EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            ),
        )?
        .check()?;
        self.dock_input = Some(id);
        shape::combine(
            c,
            shape::SO::SET,
            shape::SK::INPUT,
            shape::SK::INPUT,
            id,
            0,
            self.dock_span.0 as i16,
            self.id,
        )?
        .check()?;
        c.map_window(id)?.check()?;
        Ok(())
    }

    /// Take clicks only on these rounded rectangles, and on the top bar's
    /// hit area too when docked.
    fn set_input(&self, d: &Desktop, shapes: &[Rounded]) -> Result<()> {
        let region: Vec<_> = shapes
            .iter()
            .flat_map(|&(x0, y0, w, h, radius)| {
                let radius = radius.min(h / 2).min(w / 2).max(0);
                (0..h.max(1)).map(move |i| {
                    let dy = (radius - 1 - i.min(h - i - 1)).max(0);
                    let inset = radius - ((radius * radius - dy * dy) as f32).sqrt() as i32;
                    Rectangle {
                        x: (x0 + inset) as i16,
                        y: (y0 + i) as i16,
                        width: (w - 2 * inset).max(1) as u16,
                        height: 1,
                    }
                })
            })
            .collect();
        shape::rectangles(
            &d.c,
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            self.id,
            0,
            0,
            &region,
        )?;
        // On the top bar: the capsule's columns, the bar's whole height.
        if let Some(input) = self.dock_input {
            shape::rectangles(
                &d.c,
                shape::SO::SET,
                shape::SK::INPUT,
                ClipOrdering::UNSORTED,
                input,
                0,
                0,
                &shapes
                    .iter()
                    .map(|&(x0, _, w, _, _)| Rectangle {
                        x: x0 as i16,
                        y: 0,
                        width: w.max(1) as u16,
                        height: self.dock_span.1 as u16,
                    })
                    .collect::<Vec<_>>(),
            )?;
        }
        Ok(())
    }

    fn hide(&mut self, d: &Desktop) -> Result<()> {
        if self.visible {
            if let Some(input) = self.dock_input {
                d.c.unmap_window(input)?;
            }
            d.c.unmap_window(self.id)?;
            self.visible = false
        }
        Ok(())
    }
    fn free(self, d: &Desktop) -> Result<()> {
        if let Some(input) = self.dock_input {
            d.c.destroy_window(input)?;
        }
        d.c.destroy_window(self.id)?;
        d.c.free_pixmap(self.back)?;
        Ok(())
    }
    fn show(&mut self, d: &Desktop, x: i32, y: i32, mut img: tiny_skia::Pixmap) -> Result<()> {
        let c = &d.c;
        debug_assert_eq!((self.w, self.h), (img.width() as i32, img.height() as i32));
        // X11 little-endian ARGB expects BGRA bytes. Upload in strips, then present once.
        for p in img.data_mut().as_chunks_mut::<4>().0 {
            p.swap(0, 2)
        }
        let stride = self.w as usize * 4;
        let rows = (60000 / stride).max(1);
        for (i, bytes) in img.data().chunks(rows * stride).enumerate() {
            c.put_image(
                ImageFormat::Z_PIXMAP,
                self.back,
                d.gc,
                self.w as u16,
                (bytes.len() / stride) as u16,
                0,
                (i * rows) as i16,
                0,
                32,
                bytes,
            )?;
        }
        if self.at != (x, y) {
            let at = ConfigureWindowAux::new().x(x + d.x).y(y + d.y);
            c.configure_window(self.id, &at)?;
            if let Some(input) = self.dock_input {
                let span = ConfigureWindowAux::new()
                    .x(x + d.x)
                    .y(y - self.dock_span.0 + d.y);
                c.configure_window(input, &span)?;
            }
            self.at = (x, y)
        }
        if !self.visible {
            c.map_window(self.id)?;
            c.configure_window(
                self.id,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            )?;
            if let Some(input) = self.dock_input {
                c.map_window(input)?;
            }
            self.visible = true
        }
        self.present(d)
    }
    fn present(&self, d: &Desktop) -> Result<()> {
        d.c.copy_area(
            self.back,
            self.id,
            d.gc,
            0,
            0,
            0,
            0,
            self.w as u16,
            self.h as u16,
        )?;
        Ok(())
    }
}
struct Drag {
    start: (i32, i32),
    from: (i32, i32),
    moved: bool,
}
impl Drag {
    fn update(&mut self, x: i16, y: i16, m: &Clock, pos: &mut (i32, i32)) {
        let dx = i32::from(x) - self.start.0;
        let dy = i32::from(y) - self.start.1;
        // Docked, the island has its place on the top bar: a click there is
        // just a click.
        let docked = m.frame.prefs.docked && m.can_dock;
        if m.frame.prefs.pinned || docked {
            return;
        }
        self.moved |= dx.abs().max(dy.abs()) >= 5;
        if self.moved {
            pos.0 = self.from.0 + dx;
            if !m.frame.prefs.docked || !m.can_dock {
                pos.1 = self.from.1 + dy;
            }
        }
    }
}
/// How GNOME shows its clock on the top bar, from its settings.
struct GnomeClock {
    date: bool,
    weekday: bool,
    seconds: bool,
    twelve: bool,
}
impl GnomeClock {
    fn read() -> Self {
        let get = |key: &str| {
            std::process::Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", key])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        };
        let on = |key: &str, default: bool| get(key).map_or(default, |v| v == "true");
        Self {
            date: on("clock-show-date", true),
            weekday: on("clock-show-weekday", false),
            seconds: on("clock-show-seconds", false),
            twelve: get("clock-format").is_some_and(|v| v.contains("12h")),
        }
    }
    /// The clock's text, as GNOME writes it: "Mon Dec 14  02:05".
    fn format(&self, at: chrono::DateTime<chrono::Local>) -> String {
        let mut time = String::from(if self.twelve { "%-I:%M" } else { "%H:%M" });
        if self.seconds {
            time.push_str(":%S")
        }
        if self.twelve {
            time.push_str(" %p")
        }
        let mut f = String::new();
        if self.weekday {
            f.push_str("%a ")
        }
        if self.date {
            f.push_str("%b %-d\u{2002}")
        }
        f.push_str(&time);
        at.format(&f).to_string()
    }
}

fn panel_at(w: i32, h: i32, x: i32, y: i32, ph: i32) -> (i32, i32) {
    let left = (x + PILL_W / 2 - PANEL.0 / 2).clamp(10, w - PANEL.0 - 10);
    let below = y + ph + 10;
    let top = if below + PANEL.1 < h - 8 {
        below
    } else if y > PANEL.1 + 16 {
        y - PANEL.1 - 8
    } else {
        // A pill around mid-screen can fit beside the panel on a short monitor.
        if x > PANEL.0 + 18 {
            return (x - PANEL.0 - 8, (y - 120).clamp(6, h - PANEL.1 - 6));
        }
        if x + PILL_W + PANEL.0 + 18 < w {
            return (x + PILL_W + 8, (y - 120).clamp(6, h - PANEL.1 - 6));
        }
        below.min(h - PANEL.1 - 8)
    };
    (left, top)
}
/// The screen at `(x, y)`, `w × h` without the windows in `skip`, frosted.
fn glass(
    behind: &mut Option<super::behind::Behind>,
    d: &Desktop,
    skip: &[Window],
    (x, y, w, h): (i32, i32, i32, i32),
) -> Option<tiny_skia::Pixmap> {
    let area = (x + d.x, y + d.y, w, h);
    behind
        .as_mut()?
        .frost(&d.c, d.root, skip, area, d.y + d.top, (d.x, d.y))
}

fn edge(d: &Desktop, s: &mut Surface, index: usize, time: f32, motion: bool) -> Result<()> {
    let mut pix = tiny_skia::Pixmap::new(s.w as u32, s.h as u32).unwrap();
    let alpha = if motion {
        185. + 60. * (time * 2.6).cos()
    } else {
        212.
    };
    let mut p = tiny_skia::Paint::default();
    p.set_color_rgba8(255, 133, 108, alpha as u8);
    let (x, y) = match index {
        0 => (0, 0),
        1 => (d.w - 4, 4),
        2 => (0, d.h - 4),
        _ => (0, 4),
    };
    let f = if motion {
        (time / 0.7 * 4. - index as f32).clamp(0., 1.)
    } else {
        1.
    };
    let (w, h) = (s.w as f32, s.h as f32);
    let (a, b) = if index.is_multiple_of(2) {
        (w * f, h)
    } else {
        (w, h * f)
    };
    if let Some(r) = tiny_skia::Rect::from_xywh(
        if index == 2 { w - a } else { 0. },
        if index == 3 { h - b } else { 0. },
        a,
        b,
    ) {
        pix.fill_rect(r, &p, tiny_skia::Transform::identity(), None)
    }
    s.show(d, x, y, pix)
}

pub fn run(
    wake: &mut UnixStream,
    updates: &mut watch::Receiver<Frame>,
    mut send: impl FnMut(Output) -> bool,
) -> Result<()> {
    let mut fonts = paint::Fonts::new();
    // What's playing, for the bubble beside the island.
    let media = super::media::Media::start();
    // Every app's notifications: their banner, and the bubble that keeps
    // them. Kept across rebuilds of the windows.
    let notices = super::notify::Notices::start();
    let mut tray = super::notify::Tray::default();
    loop {
        let d = Desktop::open()?;
        if !serve(
            d,
            wake,
            updates,
            &mut fonts,
            &media,
            (&notices, &mut tray),
            &mut send,
        )? {
            return Ok(());
        }
        // Rebuild against the new monitor layout, keeping relative preferences.
        updates.mark_changed();
    }
}

fn serve(
    d: Desktop,
    wake: &mut UnixStream,
    updates: &mut watch::Receiver<Frame>,
    fonts: &mut paint::Fonts,
    media: &super::media::Media,
    (notices, tray): (&super::notify::Notices, &mut super::notify::Tray),
    send: &mut impl FnMut(Output) -> bool,
) -> Result<bool> {
    let mut pill = Surface::new(&d, "Sauron desktop clock", PILL_W, 38, true)?;
    let mut panel = Surface::new(&d, "Sauron Log time", PANEL.0, PANEL.1, true)?;
    // The island grown into an alert: drawn over the capsule, as the same
    // shape.
    let (ew, eh) = (super::island::GROWN_W, super::island::GROWN_H);
    // Grown into a card by a click (the week's, or what's playing); where
    // it is on screen, to see a click away.
    let mut open: Option<Mode> = None;
    // What's playing, the last thing that played (for the bubble tucking
    // away), and where the bubble takes clicks in the pill window.
    let mut media_version = 0;
    let mut last_playing: Option<std::sync::Arc<super::media::Playing>> = None;
    let mut bubble_x: Option<(i32, i32)> = None;
    // The notifications' bubble, where it takes clicks; what the pointer is
    // over on their list; the banner last shown (it fades out after it's
    // gone), and the bubble's last count (it tucks away showing it).
    let mut badge_x: Option<(i32, i32)> = None;
    let mut note_hover: Option<paint::NoteHit> = None;
    let mut last_banner: Option<std::sync::Arc<super::notify::Notice>> = None;
    let mut last_badge = paint::Badge {
        count: 0,
        unseen: false,
    };
    let mut tray_version = tray.version;
    // The calendar card: the month shown and the day picked.
    let mut cal = paint::Calendar::today(chrono::Local::now().date_naive());
    let mut capsule_shape = Shape {
        x: 0.,
        w: 0.,
        h: 0.,
        r: 0.,
    };
    let mut next_flow = Instant::now();
    let mut grown_rect = (0, 0, 0, 0);
    let mut down_outside_card = false;
    let mut grown = Surface::new(&d, "Sauron Log time island", ew, eh, true)?;
    let mut island = super::island::Island::new(Instant::now());
    let mut grown_frost: Option<tiny_skia::Pixmap> = None;
    // What's behind the cards, rebuilt from the windows so their glass
    // follows it while they're open.
    let mut behind = super::behind::Behind::new(&d.c, (d.x, d.y, d.w, d.h));
    // Something behind an open card changed; when its glass was last read
    // regardless (a window may have moved over it).
    let mut glass_dirty = false;
    let mut next_glass = Instant::now();
    let mut grown_input: Option<(i32, i32, i32, i32, i32)> = None;
    // Where the capsule is on screen: the panel grows out of it.
    let mut capsule_rect = (0, 0, 0, 0);
    // The desktop's clock, as GNOME shows it, looked up now and then.
    let mut gnome_clock = GnomeClock::read();
    let mut next_clock_look = Instant::now() + Duration::from_secs(60);
    let mut last_clock: Option<String> = None;
    let mut grown_shape = Shape {
        x: 0.,
        w: 0.,
        h: 0.,
        r: 0.,
    };
    let mut panel_frost: Option<tiny_skia::Pixmap> = None;
    let mut input_at: Option<Vec<Rounded>> = None;
    let mut next_wave = Instant::now();
    let mut notice = Surface::new(&d, "Sauron idle reminder", 328, 80, false)?;
    let mut edges = Vec::new();
    for i in 0..4 {
        let (w, h) = if i % 2 == 0 { (d.w, 4) } else { (4, d.h - 8) };
        edges.push(Surface::new(&d, "Sauron warning edge", w, h, false)?)
    }
    // KWin and compatible compositors implement this hint. The local blur
    // transition also works on GNOME without any shell extension.
    let blur =
        d.c.intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")?
            .reply()?
            .atom;
    d.c.change_property32(
        PropMode::REPLACE,
        panel.id,
        blur,
        AtomEnum::CARDINAL,
        &[5, 5, (PANEL.0 - 10) as u32, (PANEL.1 - 10) as u32],
    )?;
    let mut reveal = super::motion::Reveal::default();
    let mut m = Clock::new(Instant::now());
    m.can_dock = d.gap().is_some();
    let mut pos = d.position(m.frame.prefs.position);
    let mut drag: Option<Drag> = None;
    let mut pressed = None;
    let mut dirty = true;
    let mut was_animating = false;
    let mut next_tick = Instant::now();
    // Whether a button was already down outside the clock at the last look,
    // so one held click closes the panel once.
    let mut down_outside = false;
    let mut last_focus = None;
    let mut fullscreen = false;
    let mut last_value = None;
    let mut next_idle = Instant::now();
    let mut last_test = None;
    let mut alert_end = None;
    let mut last_real = None;
    let mut pending = None;
    loop {
        match wake.read(&mut [0; 256]) {
            Ok(0) => return Ok(false),
            Err(err)
                if err.kind() != ErrorKind::WouldBlock && err.kind() != ErrorKind::Interrupted =>
            {
                return Err(err.into())
            }
            _ => {}
        }
        if updates.has_changed().unwrap_or(false) {
            let frame = updates.borrow_and_update().clone();
            if frame.sample.is_none() {
                pressed = None;
                drag = None;
            }
            if frame.prefs.position != m.frame.prefs.position
                || frame.prefs.docked != m.frame.prefs.docked
            {
                pos = d.position(frame.prefs.position);
                drag = None;
            }
            if frame.test != last_test {
                last_test = frame.test;
                alert_end = frame.test.map(|at| at + TEST_ALERT);
            }
            m.frame = frame;
            next_idle = Instant::now();
            next_tick = Instant::now();
            dirty = true;
        }
        if updates.has_changed().is_err() {
            return Ok(false);
        }
        let panel_id = panel.id;
        let is_panel = |w: Window| w == panel_id;
        while let Some(event) = match pending.take() {
            Some(event) => Some(event),
            None => d.c.poll_for_event()?,
        } {
            let now = Instant::now();
            if m.frame.sample.is_none()
                && matches!(
                    event,
                    Event::ButtonPress(_)
                        | Event::ButtonRelease(_)
                        | Event::MotionNotify(_)
                        | Event::KeyPress(_)
                )
            {
                continue;
            }
            let mut activate = None;
            match event {
                // A window that went away under us (the shell rebuilt its
                // overlay, a monitor changed): set the clock up again
                // instead of giving up on it.
                Event::Error(e)
                    if matches!(
                        e.error_kind,
                        x11rb::protocol::ErrorKind::Window
                            | x11rb::protocol::ErrorKind::Match
                            | x11rb::protocol::ErrorKind::Drawable
                    ) =>
                {
                    return Ok(true)
                }
                Event::Error(e) => return Err(format!("X11: {e:?}").into()),
                Event::RandrScreenChangeNotify(e) if (e.width, e.height) != d.screen_size => {
                    return Ok(true)
                }
                Event::RandrNotify(_) => return Ok(true),
                Event::DamageNotify(_) => glass_dirty = true,
                Event::PropertyNotify(e) if e.atom == d.area => return Ok(true),
                Event::PropertyNotify(e) if e.atom == d.active => next_tick = now,
                Event::FocusOut(e) if e.event == panel.id && e.mode == NotifyMode::NORMAL => {
                    last_focus = None;
                    m.switch(false, m.page, now);
                    dirty = true
                }
                Event::KeyPress(e) if e.event == panel.id && m.show => {
                    let sym =
                        d.c.get_keyboard_mapping(e.detail, 1)?
                            .reply()?
                            .keysyms
                            .first()
                            .copied();
                    match sym {
                        Some(0xff1b) => activate = Some(Action::Close),
                        Some(0xff09) => m.cycle_focus(e.state.contains(KeyButMask::SHIFT)),
                        Some(0xff0d | 0xff8d | 0x20) => activate = m.hover,
                        _ => {}
                    }
                    dirty = true
                }
                Event::Expose(e) => {
                    for s in [&pill, &panel, &grown, &notice].into_iter().chain(&edges) {
                        if e.window == s.id && s.visible && e.count == 0 {
                            s.present(&d)?
                        }
                    }
                }
                Event::ButtonPress(e) => {
                    alert_end = None;
                    if e.event == pill.id || Some(e.event) == pill.dock_input {
                        // Right-click: the full panel.
                        if e.detail == 3 {
                            open = None;
                            m.switch(true, Page::Overview, now)
                        }
                        if e.detail == 1 {
                            drag = Some(Drag {
                                start: (e.root_x as i32, e.root_y as i32),
                                from: pill.at,
                                moved: false,
                            })
                        }
                    } else if e.event == grown.id {
                        // The grown island is the island. On the media card a
                        // click works its buttons; on the week's card it opens
                        // the full panel; on an alert it opens the card.
                        if island.mode == Mode::Notices && matches!(e.detail, 4 | 5) {
                            // The wheel scrolls the notifications.
                            tray.scroll_by(if e.detail == 4 { -1 } else { 1 });
                        } else if e.detail == 1 && island.mode == Mode::Notice {
                            // A banner opens the list.
                            open = Some(Mode::Notices);
                        } else if e.detail == 1 && island.mode == Mode::Notices {
                            match paint::notes_hit(
                                capsule_shape,
                                tray.list.len(),
                                tray.scroll,
                                f32::from(e.event_x),
                                f32::from(e.event_y),
                            ) {
                                Some(paint::NoteHit::Clear) => tray.clear(),
                                Some(paint::NoteHit::Dnd) => tray.toggle_dnd(),
                                Some(paint::NoteHit::Dismiss(i)) => tray.dismiss(i),
                                _ => {}
                            }
                        } else if e.detail == 1 && island.mode == Mode::Media {
                            let hit = paint::media_hit(
                                capsule_shape,
                                f32::from(e.event_x),
                                f32::from(e.event_y),
                            );
                            use super::media::Command;
                            use paint::MediaHit;
                            let command = match (hit, &last_playing) {
                                (Some(MediaHit::Toggle), _) => Some(Command::Toggle),
                                (Some(MediaHit::Previous), Some(p)) if p.can_prev => {
                                    Some(Command::Previous)
                                }
                                (Some(MediaHit::Next), Some(p)) if p.can_next => {
                                    Some(Command::Next)
                                }
                                (Some(MediaHit::Seek(f)), Some(p)) if p.can_seek => {
                                    p.length.map(|l| Command::Seek(l.mul_f32(f)))
                                }
                                _ => None,
                            };
                            if let Some(c) = command {
                                media.send(c)
                            }
                        } else if e.detail == 1 && island.mode == Mode::Card {
                            // The calendar: its arrows turn the month, a day
                            // up to today is picked.
                            let today = chrono::Local::now().date_naive();
                            let start = m.frame.sample.map_or(0, |s| s.week.slots[0].weekday);
                            match paint::cal_hit(
                                capsule_shape,
                                cal,
                                start,
                                f32::from(e.event_x),
                                f32::from(e.event_y),
                            ) {
                                Some(paint::CalHit::Previous) => cal = cal.turn(-1, today),
                                Some(paint::CalHit::Next) => cal = cal.turn(1, today),
                                Some(paint::CalHit::Day(day)) if day <= today => cal.pick = day,
                                _ => {}
                            }
                        } else if e.detail == 3 {
                            open = None;
                            m.switch(true, Page::Overview, now)
                        } else if e.detail == 1 && !m.show {
                            open = Some(Mode::Card);
                        }
                    } else if is_panel(e.event) && e.detail == 1 {
                        pressed = m.hit(e.event_x as i32, e.event_y as i32)
                    }
                    dirty = true;
                }
                Event::MotionNotify(e) => {
                    if let Some(g) = &mut drag {
                        g.update(e.root_x, e.root_y, &m, &mut pos);
                        dirty = true;
                    } else if is_panel(e.event) {
                        let action = m.hit(e.event_x as i32, e.event_y as i32);
                        if m.hover != action {
                            m.hover = action;
                            dirty = true
                        }
                    }
                }
                Event::LeaveNotify(e) if is_panel(e.event) => {
                    m.hover = None;
                    dirty = true
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    if let Some(mut g) = drag.take() {
                        // A quick drag can finish before a separate motion event arrives.
                        g.update(e.root_x, e.root_y, &m, &mut pos);
                        if !g.moved {
                            // A click grows the island into its card (or the
                            // bubble into what's playing). Clicking it again
                            // keeps the card open: a click away folds it back.
                            // With the panel open, it closes it.
                            if m.show {
                                m.pill_click(now)
                            } else {
                                let x = i32::from(e.event_x);
                                let on_bubble = bubble_x.is_some_and(|(a, b)| (a..b).contains(&x));
                                let on_badge = badge_x.is_some_and(|(a, b)| (a..b).contains(&x));
                                let want = if on_badge {
                                    Mode::Notices
                                } else if on_bubble {
                                    Mode::Media
                                } else {
                                    Mode::Card
                                };
                                open = Some(want);
                            }
                        } else if !m.frame.prefs.pinned {
                            let (x, y, height) = d.place(pos, m.frame.prefs.docked && m.can_dock);
                            let (rx, ry) = d.relative(x, y);
                            let ry = if height == 38 {
                                ry
                            } else {
                                m.frame.prefs.position.1
                            };
                            send(Output::Change(Change::Position(rx, ry)));
                        }
                    } else if is_panel(e.event) {
                        let action = m.hit(e.event_x as i32, e.event_y as i32);
                        if action == pressed.take() {
                            activate = action;
                        }
                    }
                    dirty = true;
                }
                _ => {}
            }
            if let Some(output) = activate.and_then(|a| m.activate(a, now)) {
                if !send(output) {
                    return Ok(false);
                }
            }
        }
        let now = Instant::now();
        let prefs = m.frame.prefs;
        let wall = chrono::Local::now();
        if now >= next_tick {
            if d.c.get_selection_owner(d.compositor)?.reply()?.owner == 0 {
                return Err("X11 compositor stopped".into());
            }
            fullscreen = d.fullscreen();
            next_tick = now
                + Duration::from_millis(
                    1001u64
                        .saturating_sub(u64::from(wall.timestamp_subsec_millis()))
                        .max(1),
                );
        }
        let data = m.frame.sample.filter(|_| !fullscreen).and_then(|sample| {
            sample
                .project(now, wall, m.frame.weekly_goal_secs())
                .map(|totals| (sample, totals))
        });
        if data.is_none() {
            drag = None;
            pressed = None;
            alert_end = None;
            last_real = None;
            m.switch(false, m.page, now);
            dirty |= m.set_warning(now, None);
            last_value = None;
        }
        if now >= next_idle {
            last_real = if data.is_some() && prefs.reminder {
                reminder(d.idle(), prefs.idle_mins, prefs.warn_secs)
            } else {
                None
            };
            next_idle = now + Duration::from_millis(if last_real.is_some() { 100 } else { 1000 });
        }
        let test = alert_end
            .filter(|end| *end > now)
            .map(|end| (end - now).as_secs() + 1);
        m.testing = test.is_some();
        dirty |= m.set_warning(now, test.or(last_real));
        if !m.show && panel.visible {
            if let Some(old) = last_focus.take() {
                if d.c.get_input_focus()?.reply()?.focus == panel.id {
                    let _ =
                        d.c.set_input_focus(InputFocus::POINTER_ROOT, old, x11rb::CURRENT_TIME)?
                            .check();
                }
            }
            reveal = super::motion::Reveal::default();
            panel_frost = None;
            panel.hide(&d)?;
        }
        // A click anywhere else closes the panel. The desktop and some
        // windows take no focus when clicked, so losing focus isn't enough:
        // look at the pointer while the panel is open.
        if m.show && panel.visible && m.frame.prefs.click_away {
            let p = d.c.query_pointer(d.root)?.reply()?;
            let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
            let (x, y) = (i32::from(p.root_x) - d.x, i32::from(p.root_y) - d.y);
            let over = |s: &Surface| {
                (s.at.0..s.at.0 + s.w).contains(&x) && (s.at.1..s.at.1 + s.h).contains(&y)
            };
            let (cx, cy, cw, ch) = capsule_rect;
            let on_capsule = (cx..cx + cw).contains(&x) && (cy..cy + ch).contains(&y);
            let down = u16::from(p.mask) & u16::from(buttons) != 0 && !over(&panel) && !on_capsule;
            if down && !down_outside {
                m.switch(false, m.page, now);
                dirty = true;
            }
            down_outside = down;
        } else {
            down_outside = false;
        }
        let motion = m.frame.prefs.motion;
        // While a card is open, follow the pointer.
        if open.is_some() && grown.visible {
            let p = d.c.query_pointer(d.root)?.reply()?;
            let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
            let (px, py) = (i32::from(p.root_x) - d.x, i32::from(p.root_y) - d.y);
            // A few pixels of slack, so brushing an edge doesn't close it.
            let inside = |(x, y, w, h): (i32, i32, i32, i32)| {
                (x - 6..x + w + 6).contains(&px) && (y - 6..y + h + 6).contains(&py)
            };
            let over = inside(grown_rect) || inside(capsule_rect);
            // The calendar's month arrows light up under the pointer.
            if island.mode == Mode::Card {
                let start = m.frame.sample.map_or(0, |s| s.week.slots[0].weekday);
                let (gx, gy) = grown.at;
                let hover = match paint::cal_hit(
                    capsule_shape,
                    cal,
                    start,
                    (px - gx) as f32,
                    (py - gy) as f32,
                ) {
                    Some(paint::CalHit::Previous) => -1,
                    Some(paint::CalHit::Next) => 1,
                    _ => 0,
                };
                if hover != cal.hover {
                    cal.hover = hover;
                    dirty = true;
                }
            }
            // The row (and its ×) or button under the pointer on the list.
            if island.mode == Mode::Notices {
                let (gx, gy) = grown.at;
                let hover = paint::notes_hit(
                    capsule_shape,
                    tray.list.len(),
                    tray.scroll,
                    (px - gx) as f32,
                    (py - gy) as f32,
                );
                if hover != note_hover {
                    note_hover = hover;
                    dirty = true;
                }
            }
            let down = u16::from(p.mask) & u16::from(buttons) != 0 && !over;
            // The pointer leaving it, or a click anywhere else, folds it back.
            if !over || down && !down_outside_card {
                open = None;
                dirty = true;
            }
            down_outside_card = down;
        } else {
            down_outside_card = false;
        }
        // What's playing: the bubble comes out with it and tucks away after.
        let (version, playing) = media.latest();
        if version != media_version {
            media_version = version;
            dirty = true;
        }
        island.set_bubble(playing.is_some(), now);
        if playing.is_none() && open == Some(Mode::Media) {
            open = None;
        }
        if let Some(p) = &playing {
            last_playing = Some(p.clone());
        } else if island.bubble(now, motion) <= 0. && !island.grown(now, motion) {
            last_playing = None;
        }
        // New notifications: a banner when the island can show one, else
        // only the count. The pointer over a banner keeps it.
        let quiet = data.is_none() || m.show || open.is_some();
        for n in notices.take() {
            tray.add(n, now, quiet);
        }
        let held = island.mode == Mode::Notice && grown.visible && {
            let p = d.c.query_pointer(d.root)?.reply()?;
            let (px, py) = (i32::from(p.root_x) - d.x, i32::from(p.root_y) - d.y);
            let (x, y, w, h) = grown_rect;
            (x..x + w).contains(&px) && (y..y + h).contains(&py)
        };
        let banner = if quiet { None } else { tray.banner(now, held) };
        let new_banner = match (&banner, &last_banner) {
            (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(a, b),
            (a, _) => a.is_some(),
        };
        if banner.is_some() {
            last_banner.clone_from(&banner);
        }
        island.set_badge(!tray.list.is_empty(), now);
        if tray.version != tray_version {
            tray_version = tray.version;
            dirty = true;
        }
        let animate = m.animate(now) || island.moving(now, motion);
        // The liquid's surface moves gently while time counts, and the
        // bubble's bars dance while something plays.
        let wave = motion && data.is_some() && m.warning.is_none() && now >= next_wave;
        if wave {
            let dancing = playing.as_ref().is_some_and(|p| p.playing);
            next_wave = now + Duration::from_millis(if dancing { 50 } else { 125 });
        }
        // An open card's glass follows what changes behind it, at most 20
        // times a second and not while it springs (reading it takes a few
        // milliseconds); the media card's bars dance.
        let card_open = grown.visible && island.mode.is_card() && now >= next_flow;
        let refresh_glass =
            card_open && !island.moving(now, motion) && (glass_dirty || now >= next_glass);
        let flow = refresh_glass || card_open && motion && island.mode == Mode::Media;
        if flow {
            next_flow = now + Duration::from_millis(50);
        }
        if refresh_glass {
            glass_dirty = false;
            next_glass = now + Duration::from_secs(1);
        }
        if now >= next_clock_look {
            gnome_clock = GnomeClock::read();
            next_clock_look = now + Duration::from_secs(60);
        }
        if let Some((sample, t)) = data {
            let value = if prefs.seconds {
                t.active
            } else {
                t.active / 60
            };
            let (x, y, ph) = d.place(pos, prefs.docked && m.can_dock);
            // Docked, the island sits over the desktop's own clock: it
            // shows it, as GNOME would.
            let clock = (ph != 38).then(|| gnome_clock.format(wall));
            let changed = last_value != Some((value, t.week.total_secs / 60, t.percent))
                || clock != last_clock;
            // The panel and grown island are bigger: draw them only when
            // they change, not for every ripple of the liquid.
            let panel_due = dirty || m.animate(now) || was_animating || changed;
            let grown_due = panel_due || island.moving(now, motion) || flow;
            if dirty || animate || was_animating || wave || flow || changed {
                last_value = Some((value, t.week.total_secs / 60, t.percent));
                last_clock.clone_from(&clock);
                let resized = ph != pill.h;
                if resized {
                    pill.free(&d)?;
                    pill = Surface::new(&d, "Sauron desktop clock", PILL_W, ph, true)?;
                }
                let look = paint::look(&m, fonts, &t, &mut island, ph != 38, clock, now);
                // The capsule's shape first; it's drawn once the island knows
                // what it's growing into.
                let (_, capsule, _) =
                    paint::pill(&m, fonts, &look, ph, &mut island, None, None, false, now);
                capsule_shape = capsule;
                // The island grows into an alert when one is due, and folds
                // back after; the panel opening takes its place.
                if m.show {
                    open = None;
                }
                let target = if m.show || drag.is_some() {
                    Mode::Compact
                } else if let Some(a) = look.alert {
                    Mode::Alert(a)
                } else if let Some(o) = open {
                    o
                } else if banner.is_some() {
                    Mode::Notice
                } else {
                    Mode::Compact
                };
                let (gx, gy) = (x + PILL_W / 2 - ew / 2, y.min(d.h - eh));
                if m.show && grown.visible {
                    // The panel takes over at once.
                    island.set_mode(Mode::Compact, capsule, now);
                    island.settle();
                    grown.hide(&d)?;
                    grown_frost = None;
                    if let Some(b) = behind.as_mut() {
                        b.stop(&d.c);
                    }
                } else if target != island.mode {
                    if target == Mode::Card {
                        // The calendar opens on today.
                        cal = paint::Calendar::today(wall.date_naive());
                    }
                    if target == Mode::Notices {
                        // Opening the list sees them all.
                        tray.seen();
                    }
                    let from = if grown.visible {
                        grown_shape
                    } else if target == Mode::Media {
                        paint::bubble_shape(capsule)
                    } else {
                        capsule
                    };
                    if !grown.visible {
                        // The screen behind it, frosted.
                        let skip = [pill.id, grown.id, panel.id];
                        grown_frost = glass(&mut behind, &d, &skip, (gx, gy, ew, eh));
                        next_glass = now + Duration::from_secs(1);
                    }
                    island.set_mode(target, from, now);
                } else if target == Mode::Notice && new_banner && grown.visible {
                    // The next banner takes this one's place.
                    island.renew(grown_shape, now);
                }
                // While the island is grown, the grown window draws it: the
                // capsule underneath stays empty, so it never shows through
                // or peeks out at the edges as the shape springs. Only the
                // media card grows from the bubble beside it: the capsule
                // stays, and the bubble is what's drawn in the grown window.
                let grown_now = island.grown(now, motion) && !m.show;
                let shown_media = playing
                    .clone()
                    .or_else(|| last_playing.clone())
                    .filter(|_| playing.is_some() || island.bubble(now, motion) > 0. || grown_now);
                let keep_capsule = !grown_now
                    || island.mode == Mode::Media
                    || island.mode == Mode::Compact && island.was == Mode::Media;
                let bubble = shown_media.as_deref().filter(|_| !grown_now);
                if !tray.list.is_empty() {
                    last_badge = paint::Badge {
                        count: if tray.unseen > 0 {
                            tray.unseen
                        } else {
                            tray.list.len()
                        },
                        unseen: tray.unseen > 0,
                    };
                }
                let badge = (!grown_now).then_some(last_badge);
                let (img, _, badge_place) = paint::pill(
                    &m,
                    fonts,
                    &look,
                    ph,
                    &mut island,
                    bubble,
                    badge,
                    keep_capsule,
                    now,
                );
                pill.show(&d, x, y, img)?;
                if resized && ph != 38 && pill.attach_dock_input(&d).is_err() {
                    // Preserve the preference, but never leave an unclickable timer.
                    m.can_dock = false;
                    dirty = true;
                    continue;
                }
                // Clicks land only on the capsule, as wide as it is now. Over
                // the desktop's clock too: the island is Sauron's.
                let iw = capsule.w.round() as i32;
                let left = (PILL_W as f32 / 2. + capsule.x - capsule.w / 2.).round() as i32;
                let mut shapes = vec![(left, 0, iw, ph, ph / 2)];
                // And on the bubble, once it's out.
                bubble_x = None;
                if bubble.is_some() && island.bubble(now, motion) > 0.5 {
                    let b = paint::bubble_shape(capsule);
                    let bw = b.w.round() as i32;
                    let bl =
                        ((PILL_W as f32 / 2. + b.x - b.w / 2.).round() as i32).min(PILL_W - bw - 1);
                    shapes.push((bl, 0, bw, ph, ph / 2));
                    bubble_x = Some((bl - 3, bl + bw + 3));
                }
                // And on the notifications' bubble.
                badge_x = None;
                if let Some(b) = badge_place.filter(|_| island.badge(now, motion) > 0.5) {
                    let bw = b.w.round() as i32;
                    let bl =
                        ((PILL_W as f32 / 2. + b.x - b.w / 2.).round() as i32).min(PILL_W - bw - 1);
                    shapes.push((bl, 0, bw, ph, ph / 2));
                    badge_x = Some((bl - 3, bl + bw + 3));
                }
                if resized || input_at.as_ref() != Some(&shapes) {
                    pill.set_input(&d, &shapes)?;
                    input_at = Some(shapes);
                }
                // Docked, the bar's whole height above and below it counts.
                let right = [bubble_x, badge_x]
                    .into_iter()
                    .flatten()
                    .map(|(_, b)| b)
                    .max()
                    .unwrap_or(left + iw);
                capsule_rect = if ph == 38 {
                    (x + left, y, right - left, ph)
                } else {
                    (x + left, 0, right - left, d.top.max(y + ph))
                };

                if island.grown(now, motion) && !m.show {
                    if grown_due || !grown.visible {
                        if refresh_glass {
                            let skip = [pill.id, grown.id, panel.id];
                            if let Some(f) = glass(&mut behind, &d, &skip, (gx, gy, ew, eh)) {
                                grown_frost = Some(f);
                            }
                        }
                        let (img, (rx, ry, rw, rh, rr)) = paint::grown(
                            &m,
                            fonts,
                            &look,
                            &t,
                            &sample,
                            &island,
                            shown_media.as_deref(),
                            &paint::Notes {
                                banner: banner.as_deref().or(last_banner.as_deref()),
                                waiting: tray.waiting(),
                                list: &tray.list,
                                scroll: tray.scroll,
                                dnd: tray.dnd,
                                hover: note_hover,
                                wall: std::time::SystemTime::now(),
                            },
                            cal,
                            wall.naive_local(),
                            grown_frost.as_ref(),
                            capsule,
                            now,
                        );
                        grown.show(&d, gx, gy, img)?;
                        grown_shape = Shape {
                            x: rx + rw / 2. - ew as f32 / 2.,
                            w: rw,
                            h: rh,
                            r: rr,
                        };
                        let input = (
                            rx.round() as i32,
                            ry.round() as i32,
                            rw.round() as i32,
                            rh.round() as i32,
                            rr.round() as i32,
                        );
                        if grown_input != Some(input) {
                            grown.set_input(&d, &[input])?;
                            grown_input = Some(input);
                        }
                        grown_rect = (gx + input.0, gy + input.1, input.2, input.3);
                    }
                } else if grown.visible {
                    grown.hide(&d)?;
                    grown_frost = None;
                    if let Some(b) = behind.as_mut() {
                        b.stop(&d.c);
                    }
                }
                if m.show && panel_due {
                    // Under the capsule, centred on it.
                    let (cx, _, cw, _) = capsule_rect;
                    let (px, py) = panel_at(d.w, d.h, cx + cw / 2 - PILL_W / 2, y, ph);
                    let offset = if m.page == m.from {
                        ((1. - m.progress(now, 0., 0.22)) * 8.) as i32
                    } else {
                        0
                    };
                    let opening = !panel.visible;
                    if opening {
                        // The screen behind it, frosted.
                        // Only once: the panel's glass doesn't follow.
                        let skip = [pill.id, grown.id, panel.id];
                        panel_frost = glass(&mut behind, &d, &skip, (px, py, PANEL.0, PANEL.1));
                        if let Some(b) = behind.as_mut() {
                            b.stop(&d.c);
                        }
                    }
                    let sharp = paint::panel(&m, fonts, now, &sample, &t, panel_frost.is_some());
                    let shown = reveal.render(&m, now, sharp, py < y);
                    let shown = match &panel_frost {
                        Some(frost) => paint::over_frost(frost, shown, m.progress(now, 0., 0.26)),
                        None => shown,
                    };
                    panel.show(&d, px, py + if py < y { offset } else { -offset }, shown)?;
                    if opening {
                        last_focus = Some(d.c.get_input_focus()?.reply()?.focus);
                        // The panel may stop being viewable mid-way (a monitor
                        // or the window manager changed): not worth failing for.
                        let _ =
                            d.c.set_input_focus(
                                InputFocus::POINTER_ROOT,
                                panel.id,
                                x11rb::CURRENT_TIME,
                            )?
                            .check();
                    }
                }
            }
        } else {
            pill.hide(&d)?;
            grown.hide(&d)?;
            grown_frost = None;
            if let Some(b) = behind.as_mut() {
                b.stop(&d.c);
            }
            island.set_mode(Mode::Compact, grown_shape, now);
            island.settle();
        }
        if dirty || animate || was_animating {
            if let Some(start) = m.warning {
                let elapsed = now.duration_since(start);
                for (i, s) in edges.iter_mut().enumerate() {
                    edge(&d, s, i, elapsed.as_secs_f32(), m.frame.prefs.motion)?
                }
                let shift = if m.frame.prefs.motion {
                    (14. * (1. - elapsed.as_secs_f32() / 0.26).max(0.)) as i32
                } else {
                    0
                };
                notice.show(
                    &d,
                    (d.w - 328) / 2,
                    d.h - 155 + shift,
                    paint::notice(fonts, m.remaining, m.testing, &m),
                )?;
            } else {
                for s in &mut edges {
                    s.hide(&d)?
                }
                notice.hide(&d)?;
            }
            dirty = false;
            was_animating = animate;
        }
        d.c.flush()?;
        let wait = if animate {
            16i32
                .saturating_sub(now.elapsed().as_millis() as i32)
                .max(1)
        } else {
            let mut soonest = next_tick.min(next_idle);
            // A banner runs out.
            if let Some(until) = tray.until() {
                soonest = soonest.min(until);
            }
            if motion && m.frame.sample.is_some() && m.warning.is_none() {
                soonest = soonest.min(next_wave);
            }
            if grown.visible && island.mode.is_card() {
                // Changed glass comes at most every 50 ms; otherwise it's
                // read once a second. The media card's bars dance.
                soonest = soonest.min(if glass_dirty { next_flow } else { next_glass });
                if motion && island.mode == Mode::Media {
                    soonest = soonest.min(next_flow);
                }
            }
            let wait = soonest
                .saturating_duration_since(Instant::now())
                .as_millis() as i32
                + 1;
            // Look at the pointer often enough to see a quick click.
            if m.show && panel.visible && m.frame.prefs.click_away
                || open.is_some()
                || island.mode == Mode::Notice
            {
                wait.min(25)
            } else {
                wait
            }
        };
        // Uploading a frame can move input from the socket into x11rb's queue.
        // Check the queue first so a click never has to wait for the next tick.
        pending = d.c.poll_for_event()?;
        if pending.is_none() {
            d.wait(wake, wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_drag_respects_pin_and_dock() {
        let mut m = Clock::new(Instant::now());
        let mut pos = (889, 27);
        let mut g = Drag {
            start: (960, 44),
            from: pos,
            moved: false,
        };
        // Pinned, or docked on the top bar: it stays, and it's a click.
        m.frame.prefs.pinned = true;
        g.update(840, 123, &m, &mut pos);
        assert!(!g.moved);
        assert_eq!(pos, (889, 27));
        m.frame.prefs.pinned = false;
        m.frame.prefs.docked = true;
        g.update(840, 123, &m, &mut pos);
        assert!(!g.moved);
        assert_eq!(pos, (889, 27));
        m.frame.prefs.docked = false;
        g.update(840, 123, &m, &mut pos);
        assert!(g.moved);
        assert_eq!(pos, (769, 106));
    }
    #[test]
    fn the_clock_reads_like_gnome_s() {
        use chrono::TimeZone;
        let at = chrono::Local
            .with_ymd_and_hms(2026, 12, 14, 14, 5, 9)
            .unwrap();
        let mut c = GnomeClock {
            date: true,
            weekday: false,
            seconds: false,
            twelve: false,
        };
        assert_eq!(c.format(at), "Dec 14\u{2002}14:05");
        c.seconds = true;
        c.weekday = true;
        assert_eq!(c.format(at), "Mon Dec 14\u{2002}14:05:09");
        c = GnomeClock {
            date: false,
            weekday: false,
            seconds: false,
            twelve: true,
        };
        assert_eq!(c.format(at), "2:05 PM");
    }
    #[test]
    fn placement_flips_and_clamps() {
        assert_eq!(panel_at(1280, 800, 0, 36, 38), (35, 84));
        assert_eq!(panel_at(1280, 800, -100, 36, 38), (10, 84));
        assert_eq!(panel_at(1280, 800, 1088, 740, 38), (880, 256));
        assert_eq!(panel_at(1280, 720, 700, 330, 38), (302, 210));
    }
}
