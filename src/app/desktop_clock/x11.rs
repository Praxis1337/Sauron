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
            return Err(permanent("Desktop clock needs a native X11 session"));
        }
        let (c, n) = RustConnection::connect(None).map_err(|e| match e {
            x11rb::errors::ConnectError::DisplayParsingError(_) => {
                permanent(format!("no X11 display: {e}"))
            }
            e => e.into(),
        })?;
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
            return Err(permanent("X Shape input regions unavailable"));
        }
        if c.setup().image_byte_order != ImageOrder::LSB_FIRST {
            return Err(permanent("unsupported pixel order"));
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
            .ok_or_else(|| permanent("No compatible ARGB visual"))?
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
        let (min_w, min_h) = min_display();
        if w < min_w || h < min_h {
            return Err(permanent(format!(
                "Desktop clock needs a display at least {min_w} × {min_h}"
            )));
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
        // Never zero: `relative` divides by it.
        (
            (self.w - PILL_W - 16).max(1),
            (self.h - self.top - 56).max(1),
        )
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
        if docked {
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
            super::gsettings(&["get", "org.gnome.desktop.interface", key])
                .ok()
                .map(|o| o.trim().to_owned())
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

/// Letters and digits only, lowercase: "Google-Chrome" and "google chrome"
/// read the same.
fn plain_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The window of the app a notification came from: one of the sending
/// process's (or its parents', nearest first), else one whose class names
/// its desktop entry or the app, else one whose title names the app. The
/// most recent first.
fn app_window(d: &Desktop, n: &super::notify::Notice) -> Option<Window> {
    let atom = |name: &[u8]| -> Option<Atom> {
        Some(d.c.intern_atom(false, name).ok()?.reply().ok()?.atom)
    };
    let (list, title, utf8, pid) = (
        atom(b"_NET_CLIENT_LIST")?,
        atom(b"_NET_WM_NAME")?,
        atom(b"UTF8_STRING")?,
        atom(b"_NET_WM_PID")?,
    );
    let windows: Vec<Window> =
        d.c.get_property(false, d.root, list, AtomEnum::WINDOW, 0, 4096)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .collect();
    let newest = || windows.iter().rev().copied();
    if !n.pids.is_empty() {
        let owners: Vec<(Window, u32)> = newest()
            .filter_map(|w| {
                let r =
                    d.c.get_property(false, w, pid, AtomEnum::CARDINAL, 0, 1)
                        .ok()?
                        .reply()
                        .ok()?;
                let owner = r.value32()?.next()?;
                Some((w, owner))
            })
            .collect();
        for p in &n.pids {
            if let Some((w, _)) = owners.iter().find(|(_, o)| o == p) {
                return Some(*w);
            }
        }
    }
    let text = |w: Window, prop: Atom, kind: Atom| -> String {
        d.c.get_property(false, w, prop, kind, 0, 256)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .unwrap_or_default()
    };
    let class = |w: Window| text(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into());
    // A desktop entry is usually the class itself ("org.gnome.Nautilus").
    if let Some(entry) = n.entry.as_deref().map(plain_name).filter(|e| e.len() >= 3) {
        if let Some(w) = newest().find(|&w| class(w).split('\0').any(|c| plain_name(c) == entry)) {
            return Some(w);
        }
    }
    let want = plain_name(&n.app);
    if want.len() < 2 {
        return None;
    }
    let names = |part: &str| {
        let part = plain_name(part);
        part == want || part.len() >= 3 && (part.contains(&want) || want.contains(&part))
    };
    newest()
        .find(|&w| class(w).split('\0').any(names))
        .or_else(|| {
            newest().find(|&w| want.len() >= 3 && plain_name(&text(w, title, utf8)).contains(&want))
        })
}

/// Ask the window manager to bring `w` up, as a pager would. No timestamp:
/// GNOME then takes its own "now". With the click's, GNOME ignores the
/// raise whenever it has seen any later input (the button coming up), and
/// only marks the window as wanting attention.
fn bring_up(d: &Desktop, w: Window) -> Result<()> {
    let ask = ClientMessageEvent::new(32, w, d.active, [2u32, 0, 0, 0, 0]);
    d.c.send_event(
        false,
        d.root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        ask,
    )?;
    Ok(())
}

/// GNOME's shortcut for its notification list (`toggle-message-tray`), as
/// key symbols: its modifiers, then its key. None when it can't be read or
/// used (none set, gsettings failed, a key Sauron can't press): then the
/// island opens its own list instead of pressing keys GNOME may not mean.
fn message_tray_shortcut() -> Option<(Vec<u32>, u32)> {
    shortcut_from(
        super::gsettings(&["get", "org.gnome.shell.keybindings", "toggle-message-tray"]).ok(),
    )
}

fn shortcut_from(read: Option<String>) -> Option<(Vec<u32>, u32)> {
    parse_shortcut(&read?)
}

const SUPER_L: u32 = 0xffeb;

/// The first accelerator in a GSettings list such as `['<Super>v']`.
fn parse_shortcut(list: &str) -> Option<(Vec<u32>, u32)> {
    let first = list.split('\'').nth(1)?;
    let mut rest = first;
    let mut mods = Vec::new();
    while let Some(tail) = rest.strip_prefix('<') {
        let (name, after) = tail.split_once('>')?;
        mods.push(match name.to_ascii_lowercase().as_str() {
            "super" => SUPER_L,
            "control" | "ctrl" | "primary" => 0xffe3,
            "alt" => 0xffe9,
            "shift" => 0xffe1,
            _ => return None,
        });
        rest = after;
    }
    let mut chars = rest.chars();
    let key = match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_graphic() => u32::from(c.to_ascii_lowercase()),
        _ => return None,
    };
    Some((mods, key))
}

/// GNOME's own notification list, opened with its shortcut. There a click
/// on a notification does what GNOME does: the app opens what it's about
/// (a chat's conversation). Sauron can't do that itself: apps take that
/// click only from GNOME.
fn open_gnome_list(d: &Desktop) -> Result<()> {
    use x11rb::protocol::xtest::ConnectionExt as _;
    const KEY_PRESS: u8 = 2;
    const KEY_RELEASE: u8 = 3;
    let (mods, key) = message_tray_shortcut().ok_or("GNOME's notification shortcut is unset")?;
    let setup = d.c.setup();
    let (first, last) = (setup.min_keycode, setup.max_keycode);
    let map = d.c.get_keyboard_mapping(first, last - first + 1)?.reply()?;
    let per = usize::from(map.keysyms_per_keycode.max(1));
    let code = |sym: u32| {
        map.keysyms
            .chunks(per)
            .position(|syms| syms.contains(&sym))
            .map(|i| first + i as u8)
    };
    let codes = mods
        .iter()
        .chain([&key])
        .map(|&sym| code(sym))
        .collect::<Option<Vec<_>>>()
        .ok_or("GNOME's notification shortcut has no key")?;
    for &c in &codes {
        d.c.xtest_fake_input(KEY_PRESS, c, x11rb::CURRENT_TIME, d.root, 0, 0, 0)?;
    }
    for &c in codes.iter().rev() {
        d.c.xtest_fake_input(KEY_RELEASE, c, x11rb::CURRENT_TIME, d.root, 0, 0, 0)?;
    }
    d.c.flush()?;
    Ok(())
}

/// The smallest display the clock fits on: room for the pill to move
/// (`place` clamps it between 8 px margins) and for the card it grows into.
fn min_display() -> (i32, i32) {
    let (card_w, card_h) = (super::island::GROWN_W, super::island::GROWN_H);
    ((PILL_W + 17).max(card_w), (card_h + 120).max(590))
}

/// A rectangle on screen: x, y, width, height.
type Rect = (i32, i32, i32, i32);

/// Whether the point is on any of the rectangles, with `slack` pixels
/// around each.
fn over_any((px, py): (i32, i32), rects: &[Rect], slack: i32) -> bool {
    rects.iter().any(|&(x, y, w, h)| {
        (x - slack..x + w + slack).contains(&px) && (y - slack..y + h + slack).contains(&py)
    })
}

/// How long the pointer stays off the island before it lets go.
const LET_GO: Duration = Duration::from_millis(200);

/// Whether the pointer still holds the island (an open card, a banner).
/// Only the pointer moving off it lets go, and only once it has stayed off
/// a moment, so brushing an edge doesn't count. The island moving away
/// from a pointer that stays still, as a card reshapes or the list
/// shrinks after a dismiss, isn't the pointer leaving.
#[derive(Default)]
struct Hold {
    /// The pointer when last looked at.
    last: Option<(i32, i32)>,
    /// Whether the pointer has been on the island since it was let go.
    on: bool,
    /// Since when the pointer has moved off it.
    off_since: Option<Instant>,
}

impl Hold {
    fn holds(&mut self, pointer: (i32, i32), over: bool, now: Instant) -> bool {
        let moved = self.last.is_some_and(|last| last != pointer);
        self.last = Some(pointer);
        if over {
            self.on = true;
            self.off_since = None;
            return true;
        }
        if !self.on {
            return false;
        }
        if moved {
            self.off_since.get_or_insert(now);
        }
        let gone = self
            .off_since
            .is_some_and(|at| now.saturating_duration_since(at) >= LET_GO);
        if gone {
            *self = Self {
                last: self.last,
                ..Self::default()
            };
        }
        !gone
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// How long a group takes to slide off the list, and the beat between
/// groups when they all go.
const LEAVE: Duration = Duration::from_millis(320);
const CASCADE: Duration = Duration::from_millis(60);
/// How long a notification takes to slide off the list, one just come
/// stays lit, a group takes to fold or unfold, one swiped not far enough
/// takes to spring back, and the Do not disturb line to come or go.
const GO: Duration = Duration::from_millis(420);
const COME: Duration = Duration::from_millis(1600);
const UNFOLD: Duration = Duration::from_millis(380);
const SNAP: Duration = Duration::from_millis(260);
const DND_LINE: Duration = Duration::from_millis(300);
/// How far right a notification must be swiped to go, and how far the
/// pointer moves before a press is a swipe and not a click.
const SWIPE_AWAY: f32 = 110.;
const SWIPE_START: i16 = 6;
/// How far one turn of the wheel scrolls the list.
const WHEEL: f32 = 56.;

/// How far along something is that started `at` and takes `span`, from 0
/// to 1.
fn progress(now: Instant, at: Instant, span: Duration) -> f32 {
    (now.saturating_duration_since(at).as_secs_f32() / span.as_secs_f32()).clamp(0., 1.)
}

/// A press on a notification in the list: which, where the press began
/// (root x) and its time; how far right it's been dragged, and whether it
/// moved enough to be a swipe rather than a click.
struct Press {
    key: u64,
    x: i16,
    time: u32,
    dx: f32,
    moved: bool,
}

/// What on the list card is moving, and how far along it is.
#[derive(Default)]
struct ListMotion {
    leaving: Vec<(String, f32)>,
    going: Vec<(u64, f32)>,
    coming: Vec<(u64, f32)>,
    unfold: Vec<(String, f32)>,
    swipe: Option<(u64, f32)>,
    dnd_line: f32,
}

/// The list card's moving parts, from when each started.
#[derive(Default)]
struct ListMoves {
    /// Groups sliding off the list: which app, since when.
    leaving: Vec<(String, Instant)>,
    /// Notifications sliding off, and just come: by key, since when.
    going: Vec<(u64, Instant)>,
    coming: Vec<(u64, Instant)>,
    /// Groups folding or unfolding: which app, opening, since when.
    unfolding: Vec<(String, bool, Instant)>,
    press: Option<Press>,
    /// One springing back from a swipe too short: its key, from how far,
    /// since when.
    snap: Option<(u64, f32, Instant)>,
    /// Do not disturb as last seen, and since when.
    dnd: (bool, Option<Instant>),
}

impl ListMoves {
    fn now(&self, now: Instant) -> ListMotion {
        let swipe = match (&self.press, self.snap) {
            (Some(p), _) if p.moved => Some((p.key, p.dx)),
            (_, Some((key, dx, at))) => Some((
                key,
                dx * (1. - super::island::ease(progress(now, at, SNAP))),
            )),
            _ => None,
        };
        let line = self.dnd.1.map_or(1., |at| progress(now, at, DND_LINE));
        ListMotion {
            leaving: self
                .leaving
                .iter()
                .map(|(app, at)| (app.clone(), progress(now, *at, LEAVE)))
                .collect(),
            going: self
                .going
                .iter()
                .map(|(k, at)| (*k, progress(now, *at, GO)))
                .collect(),
            coming: self
                .coming
                .iter()
                .map(|(k, at)| (*k, progress(now, *at, COME)))
                .collect(),
            unfold: self
                .unfolding
                .iter()
                .map(|(app, opening, at)| {
                    let p = progress(now, *at, UNFOLD);
                    (app.clone(), if *opening { p } else { 1. - p })
                })
                .collect(),
            swipe,
            dnd_line: if self.dnd.0 { line } else { 1. - line },
        }
    }

    fn moving(&self) -> bool {
        !self.leaving.is_empty()
            || !self.going.is_empty()
            || !self.coming.is_empty()
            || !self.unfolding.is_empty()
            || self.snap.is_some()
            || self.dnd.1.is_some()
    }

    /// Send the one with this key off the list: sliding, or at once.
    fn go(&mut self, tray: &mut super::notify::Tray, key: u64, now: Instant, motion: bool) {
        if !motion {
            tray.remove(key, now);
        } else if !self.going.iter().any(|(k, _)| *k == key) {
            self.going.push((key, now));
        }
    }

    /// Let go of what's done moving; the notifications and groups done
    /// sliding off go from the list.
    fn settle(&mut self, tray: &mut super::notify::Tray, now: Instant) {
        self.leaving.retain(|(app, at)| {
            let gone = now.saturating_duration_since(*at) >= LEAVE;
            if gone {
                tray.dismiss_app(app);
            }
            !gone
        });
        self.going.retain(|(key, at)| {
            let gone = now.saturating_duration_since(*at) >= GO;
            if gone {
                tray.remove(*key, now);
            }
            !gone
        });
        self.coming
            .retain(|(_, at)| now.saturating_duration_since(*at) < COME);
        self.unfolding
            .retain(|(.., at)| now.saturating_duration_since(*at) < UNFOLD);
        if self
            .snap
            .is_some_and(|(.., at)| now.saturating_duration_since(at) >= SNAP)
        {
            self.snap = None;
        }
        if self
            .dnd
            .1
            .is_some_and(|at| now.saturating_duration_since(at) >= DND_LINE)
        {
            self.dnd.1 = None;
        }
    }
}

/// The list card as drawn and clicked now.
fn list_of<'a>(
    tray: &'a super::notify::Tray,
    groups: &'a [super::notify::Group],
    mv: &'a ListMotion,
    hover: Option<paint::NoteHit>,
    scroll: f32,
) -> paint::List<'a> {
    paint::List {
        items: &tray.list,
        groups,
        open: &tray.open,
        unfold: &mv.unfold,
        leaving: &mv.leaving,
        going: &mv.going,
        coming: &mv.coming,
        full: &tray.full,
        swipe: mv.swipe,
        scroll,
        dnd_line: mv.dnd_line,
        hover,
        wall: std::time::SystemTime::now(),
    }
}

/// The notification at a group's place and its own in the group.
fn note_at(
    tray: &super::notify::Tray,
    groups: &[super::notify::Group],
    (i, j): (usize, usize),
) -> Option<std::sync::Arc<super::notify::Notice>> {
    let k = *groups.get(i)?.items.get(j)?;
    tray.list.get(k).cloned()
}

/// Open what a notification is about, as a click on it in GNOME's list
/// would: a GTK app's action, run by the app, and the app's window brought
/// up. False when there's neither (GNOME's list is then the way).
fn open_notice(d: &Desktop, n: &super::notify::Notice, time: u32) -> Result<bool> {
    let ran = super::notify::activate(n, None, time);
    let window = app_window(d, n);
    if let Some(w) = window {
        bring_up(d, w)?;
    }
    Ok(ran || window.is_some())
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
    // Dropped when the clock stops: GNOME's banners come back with it.
    let mut banners = super::notify::GnomeBanners::new(&mut tray, Instant::now());
    let mut retry = Reconnect::default();
    loop {
        let started = Instant::now();
        let served = Desktop::open().and_then(|d| {
            serve(
                d,
                wake,
                updates,
                &mut fonts,
                &media,
                (&notices, &mut tray, &mut banners),
                &mut send,
            )
        });
        let now = Instant::now();
        match served {
            Ok(false) => return Ok(()),
            // Rebuild against the new monitor layout, keeping relative
            // preferences.
            Ok(true) => retry = Reconnect::default(),
            Err(e) if e.is::<Permanent>() => return Err(e),
            // The connection went (the shell restarted, a monitor changed):
            // set up again in a moment, for a while, while GNOME's banners
            // stand in for the island.
            Err(e) => {
                let Some(wait) = retry.failed(started, now) else {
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

fn serve(
    d: Desktop,
    wake: &mut UnixStream,
    updates: &mut watch::Receiver<Frame>,
    fonts: &mut paint::Fonts,
    media: &super::media::Media,
    (notices, tray, banners): (
        &super::notify::Notices,
        &mut super::notify::Tray,
        &mut super::notify::GnomeBanners,
    ),
    send: &mut impl FnMut(Output) -> bool,
) -> Result<bool> {
    let mut pill = Surface::new(&d, "Sauron desktop clock", PILL_W, 38, true)?;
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
    // Every player, for the media page's chips; the track shown, and a new
    // one sliding in (since when, from which side), the side the next one
    // comes from (the button pressed).
    let mut players = media.players();
    let mut last_track: Option<(String, String)> = None;
    let mut swap: Option<(Instant, f32)> = None;
    let mut swap_dir = 1.;
    // The marks by the clock, where they take clicks; what the pointer is
    // over on the cards (a tab, the list, the media page) and on an opened
    // banner; the banner last shown (it fades out after it's gone), the
    // one opened under the pointer, and the pointer was over it.
    let mut marks_x: Option<(i32, i32)> = None;
    let mut tab_hover: Option<Mode> = None;
    let mut note_hover: Option<paint::NoteHit> = None;
    let mut media_hover: Option<paint::MediaHit> = None;
    let mut banner_hover: Option<paint::BannerHit> = None;
    let mut last_banner: Option<std::sync::Arc<super::notify::Notice>> = None;
    let mut expanded: Option<std::sync::Arc<super::notify::Notice>> = None;
    let mut over_banner = false;
    // A notification was clicked: GNOME's own list opens once the button is
    // up (a popup opened under a held button would close on its release).
    let mut gnome_list = false;
    // The opened banner's app's window, looked up once per banner.
    let mut app_win: Option<(std::sync::Arc<super::notify::Notice>, Option<Window>)> = None;
    // The list card's moving parts; how far it's scrolled, where it's
    // gliding to, and when that was last moved.
    let mut moves = ListMoves {
        dnd: (tray.dnd, None),
        ..Default::default()
    };
    let mut scroll = 0f32;
    let mut scroll_to = 0f32;
    let mut last_pass = Instant::now();
    // Whether the cards have the Media tab (something is shown playing).
    let mut tabs_media = false;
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
    // Where the grown island is on screen now, and where it's going (the
    // same once it settles); whether the pointer holds an open card or a
    // banner.
    let mut grown_rect: Rect = (0, 0, 0, 0);
    let mut grown_goal: Rect = (0, 0, 0, 0);
    let mut card_hold = Hold::default();
    let mut banner_hold = Hold::default();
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
    let mut grown_input: Option<Vec<Rounded>> = None;
    // Where the capsule is on screen.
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
    let mut input_at: Option<Vec<Rounded>> = None;
    let mut next_wave = Instant::now();
    let mut notice = Surface::new(&d, "Sauron idle reminder", 328, 80, false)?;
    let mut edges = Vec::new();
    for i in 0..4 {
        let (w, h) = if i % 2 == 0 { (d.w, 4) } else { (4, d.h - 8) };
        edges.push(Surface::new(&d, "Sauron warning edge", w, h, false)?)
    }
    let mut m = Clock::new();
    m.can_dock = d.gap().is_some();
    let mut pos = d.position(m.frame.prefs.position);
    let mut drag: Option<Drag> = None;
    let mut dirty = true;
    let mut was_animating = false;
    let mut next_tick = Instant::now();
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
                Event::Expose(e) => {
                    for s in [&pill, &grown, &notice].into_iter().chain(&edges) {
                        if e.window == s.id && s.visible && e.count == 0 {
                            s.present(&d)?
                        }
                    }
                }
                Event::ButtonPress(e) => {
                    alert_end = None;
                    if e.event == pill.id || Some(e.event) == pill.dock_input {
                        if e.detail == 1 {
                            drag = Some(Drag {
                                start: (e.root_x as i32, e.root_y as i32),
                                from: pill.at,
                                moved: false,
                            })
                        }
                    } else if e.event == grown.id {
                        // The grown island is the island. On a card a click
                        // works its tabs and buttons; on a banner, or a
                        // notification in the list, it brings up the app it
                        // came from (the list, when its window can't be
                        // found).
                        let (ex, ey) = (f32::from(e.event_x), f32::from(e.event_y));
                        let tab = (e.detail == 1 && island.mode.is_card())
                            .then(|| {
                                paint::tab_hit(
                                    capsule_shape,
                                    island.mode,
                                    tray.list.len(),
                                    tabs_media,
                                    ex,
                                    ey,
                                )
                            })
                            .flatten();
                        let motion = m.frame.prefs.motion;
                        if let Some(t) = tab {
                            open = Some(t);
                        } else if island.mode == Mode::Notices && matches!(e.detail, 4 | 5) {
                            // The wheel scrolls the notifications.
                            scroll_to += if e.detail == 4 { -WHEEL } else { WHEEL };
                        } else if e.detail == 1 && island.mode == Mode::Notice {
                            // As a click on GNOME's own banner: it opens
                            // what it's about; where the island can't,
                            // GNOME's list can.
                            match last_banner.clone() {
                                Some(n) => {
                                    if !open_notice(&d, &n, e.time)? {
                                        gnome_list = true;
                                    }
                                    tray.read(&n, now);
                                }
                                None => open = Some(Mode::Notices),
                            }
                        } else if e.detail == 1 && island.mode == Mode::NoticeFull {
                            if let Some(n) = last_banner.clone() {
                                let window = app_win
                                    .as_ref()
                                    .filter(|(b, _)| std::sync::Arc::ptr_eq(b, &n))
                                    .and_then(|(_, w)| *w);
                                use paint::BannerHit;
                                match paint::banner_hit(
                                    fonts,
                                    capsule_shape,
                                    &n,
                                    tray.waiting(),
                                    window.is_some(),
                                    ex,
                                    ey,
                                ) {
                                    Some(BannerHit::Read) => tray.read(&n, now),
                                    Some(BannerHit::Next) => tray.skip(now),
                                    Some(BannerHit::Button(b)) => {
                                        super::notify::activate(&n, Some(b), e.time);
                                        tray.read(&n, now);
                                    }
                                    // Open, or the banner itself: what it's
                                    // about, as GNOME's would.
                                    Some(BannerHit::Open | BannerHit::Banner) => {
                                        if !open_notice(&d, &n, e.time)? {
                                            gnome_list = true;
                                        }
                                        tray.read(&n, now);
                                    }
                                    None => {}
                                }
                            }
                        } else if e.detail == 1 && island.mode == Mode::Notices {
                            let groups = tray.groups();
                            let laid = {
                                let mv = moves.now(now);
                                let list = list_of(tray, &groups, &mv, note_hover, scroll);
                                paint::list_layout(fonts, &list)
                            };
                            let any = !tray.list.is_empty();
                            use paint::NoteHit;
                            let hit = paint::notes_hit(&laid, capsule_shape, any, scroll, ex, ey);
                            let key = |ij| note_at(tray, &groups, ij).map(|n| n.key());
                            match hit {
                                Some(NoteHit::Clear) if motion => {
                                    // They all go, one after another.
                                    for (i, g) in groups.iter().enumerate() {
                                        if !moves.leaving.iter().any(|(a, _)| *a == g.app) {
                                            moves
                                                .leaving
                                                .push((g.app.clone(), now + CASCADE * i as u32));
                                        }
                                    }
                                }
                                Some(NoteHit::Clear) => tray.clear(),
                                Some(NoteHit::Dnd) => tray.toggle_dnd(),
                                Some(NoteHit::ClearApp(i)) => {
                                    if let Some(g) = groups.get(i) {
                                        if !motion {
                                            tray.dismiss_app(&g.app);
                                        } else if !moves.leaving.iter().any(|(a, _)| *a == g.app) {
                                            moves.leaving.push((g.app.clone(), now));
                                        }
                                    }
                                }
                                Some(NoteHit::More(i)) => {
                                    if let Some(g) = groups.get(i) {
                                        let opening = !tray.is_open(&g.app);
                                        tray.toggle_group(&g.app);
                                        moves.unfolding.retain(|(a, ..)| *a != g.app);
                                        if motion {
                                            moves.unfolding.push((g.app.clone(), opening, now));
                                        }
                                    }
                                }
                                Some(NoteHit::Expand(i, j)) => {
                                    if let Some(k) = key((i, j)) {
                                        tray.toggle_full(k);
                                    }
                                }
                                Some(NoteHit::Dismiss(i, j)) => {
                                    if let Some(k) = key((i, j)) {
                                        moves.go(tray, k, now, motion);
                                    }
                                }
                                // The app's own button: the app does it,
                                // and the notification goes.
                                Some(NoteHit::Button(i, j, b)) => {
                                    if let Some(n) = note_at(tray, &groups, (i, j)) {
                                        super::notify::activate(&n, Some(b), e.time);
                                        moves.go(tray, n.key(), now, motion);
                                    }
                                }
                                // A click opens it, once the button's up; a
                                // drag to the right swipes it away.
                                Some(NoteHit::Open(i, j)) => {
                                    if let Some(k) = key((i, j)) {
                                        moves.snap = None;
                                        moves.press = Some(Press {
                                            key: k,
                                            x: e.root_x,
                                            time: e.time,
                                            dx: 0.,
                                            moved: false,
                                        });
                                    }
                                }
                                Some(NoteHit::Below) => {
                                    scroll_to = scroll + (laid.view - 60.).max(WHEEL);
                                }
                                None => {}
                            }
                        } else if e.detail == 1 && island.mode == Mode::Media {
                            let hit = paint::media_hit(fonts, capsule_shape, &players, ex, ey);
                            use super::media::Command;
                            use paint::MediaHit;
                            let command = match (hit, &last_playing) {
                                (Some(MediaHit::Toggle), _) => Some(Command::Toggle),
                                (Some(MediaHit::Previous), Some(p)) if p.can_prev => {
                                    swap_dir = -1.;
                                    Some(Command::Previous)
                                }
                                (Some(MediaHit::Next), Some(p)) if p.can_next => {
                                    swap_dir = 1.;
                                    Some(Command::Next)
                                }
                                (Some(MediaHit::Seek(f)), Some(p)) if p.can_seek => {
                                    p.length.map(|l| Command::Seek(l.mul_f32(f)))
                                }
                                (Some(MediaHit::Player(i)), _) => {
                                    players.get(i).map(|p| Command::Pick(p.name.clone()))
                                }
                                (Some(MediaHit::Volume(v)), Some(p)) if p.volume.is_some() => {
                                    Some(Command::Volume(f64::from(v)))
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
                            match paint::cal_hit(capsule_shape, cal, start, ex, ey) {
                                Some(paint::CalHit::Previous) => cal = cal.turn(-1, today),
                                Some(paint::CalHit::Next) => cal = cal.turn(1, today),
                                Some(paint::CalHit::Day(day)) if day <= today => cal.pick = day,
                                _ => {}
                            }
                        } else if e.detail == 1 {
                            open = Some(Mode::Card);
                        }
                    }
                    dirty = true;
                }
                Event::MotionNotify(e) => {
                    if let Some(g) = &mut drag {
                        g.update(e.root_x, e.root_y, &m, &mut pos);
                        dirty = true;
                    }
                    // A notification follows the pointer to the right.
                    if let Some(p) = moves.press.as_mut().filter(|_| e.event == grown.id) {
                        let dx = e.root_x.saturating_sub(p.x);
                        p.moved |= dx.abs() > SWIPE_START;
                        p.dx = f32::from(dx).max(0.);
                        dirty = true;
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 && moves.press.is_some() => {
                    // Let go of a notification: a click opens it, a swipe
                    // far enough sends it off, else it springs back.
                    if let Some(p) = moves.press.take() {
                        if p.moved {
                            if p.dx > SWIPE_AWAY {
                                moves.go(tray, p.key, now, m.frame.prefs.motion);
                            } else if m.frame.prefs.motion {
                                moves.snap = Some((p.key, p.dx, now));
                            }
                        } else if let Some(n) = tray.find(p.key).cloned() {
                            if !open_notice(&d, &n, p.time)? {
                                gnome_list = true;
                            }
                            tray.read(&n, now);
                            open = None;
                        }
                    }
                    dirty = true;
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    if let Some(mut g) = drag.take() {
                        // A quick drag can finish before a separate motion event arrives.
                        g.update(e.root_x, e.root_y, &m, &mut pos);
                        if !g.moved {
                            // A click grows the island into its card (or the
                            // bubble into what's playing). Clicking it again
                            // keeps the card open: a click away folds it back.
                            // The dot by the clock opens the notifications,
                            // the bubble what's playing, the rest the calendar.
                            let x = i32::from(e.event_x);
                            let on_bubble = bubble_x.is_some_and(|(a, b)| (a..b).contains(&x));
                            let on_marks = marks_x.is_some_and(|(a, b)| (a..b).contains(&x));
                            let want = if on_marks {
                                Mode::Notices
                            } else if on_bubble {
                                Mode::Media
                            } else {
                                Mode::Card
                            };
                            open = match open {
                                // A card is open over the capsule: the click
                                // is the card's. A tab under it switches,
                                // anywhere else the card stays as it is.
                                Some(current) if grown.visible && !on_bubble => {
                                    let (gx, gy) = grown.at;
                                    let ex = (i32::from(e.root_x) - d.x - gx) as f32;
                                    let ey = (i32::from(e.root_y) - d.y - gy) as f32;
                                    let tab = paint::tab_hit(
                                        capsule_shape,
                                        island.mode,
                                        tray.list.len(),
                                        tabs_media,
                                        ex,
                                        ey,
                                    );
                                    Some(tab.unwrap_or(current))
                                }
                                _ => Some(want),
                            };
                        } else {
                            let (x, y, height) = d.place(pos, m.frame.prefs.docked && m.can_dock);
                            let (rx, ry) = d.relative(x, y);
                            let ry = if height == 38 {
                                ry
                            } else {
                                m.frame.prefs.position.1
                            };
                            send(Output::Change(Change::Position(rx, ry)));
                        }
                    }
                    dirty = true;
                }
                _ => {}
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
            alert_end = None;
            last_real = None;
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
        let motion = m.frame.prefs.motion;
        if gnome_list {
            let p = d.c.query_pointer(d.root)?.reply()?;
            let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
            if u16::from(p.mask) & u16::from(buttons) == 0 {
                gnome_list = false;
                // Without GNOME's shortcut, the island's own list.
                if open_gnome_list(&d).is_err() {
                    open = Some(Mode::Notices);
                }
                dirty = true;
            }
        }
        // While a card is open, follow the pointer.
        if open.is_some() && grown.visible {
            let p = d.c.query_pointer(d.root)?.reply()?;
            let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
            let (px, py) = (i32::from(p.root_x) - d.x, i32::from(p.root_y) - d.y);
            // On the card as drawn, where it's springing to, or the
            // capsule, with a few pixels of slack: mid-animation the drawn
            // shape can pass under a pointer that hasn't moved.
            let over = over_any((px, py), &[grown_rect, grown_goal, capsule_rect], 6);
            let (gx, gy) = grown.at;
            let (ex, ey) = ((px - gx) as f32, (py - gy) as f32);
            // The tab under the pointer lights up.
            let tab = island
                .mode
                .is_card()
                .then(|| {
                    paint::tab_hit(
                        capsule_shape,
                        island.mode,
                        tray.list.len(),
                        tabs_media,
                        ex,
                        ey,
                    )
                })
                .flatten();
            if tab != tab_hover {
                tab_hover = tab;
                dirty = true;
            }
            // So do the calendar's month arrows.
            if island.mode == Mode::Card {
                let start = m.frame.sample.map_or(0, |s| s.week.slots[0].weekday);
                let hover = match paint::cal_hit(capsule_shape, cal, start, ex, ey) {
                    Some(paint::CalHit::Previous) => -1,
                    Some(paint::CalHit::Next) => 1,
                    _ => 0,
                };
                if hover != cal.hover {
                    cal.hover = hover;
                    dirty = true;
                }
            }
            // What's under the pointer on the list lights up; the list keeps
            // within what it can scroll.
            if island.mode == Mode::Notices {
                let groups = tray.groups();
                let laid = {
                    let mv = moves.now(now);
                    let list = list_of(tray, &groups, &mv, note_hover, scroll);
                    paint::list_layout(fonts, &list)
                };
                scroll_to = scroll_to.clamp(0., laid.most_scroll());
                let any = !tray.list.is_empty();
                let hover = paint::notes_hit(&laid, capsule_shape, any, scroll, ex, ey)
                    .filter(|_| moves.press.as_ref().is_none_or(|p| !p.moved));
                if hover != note_hover {
                    note_hover = hover;
                    dirty = true;
                }
            }
            // The seek bar shows its knob, a button or chip lights up.
            if island.mode == Mode::Media {
                let hover = paint::media_hit(fonts, capsule_shape, &players, ex, ey);
                if hover != media_hover {
                    media_hover = hover;
                    dirty = true;
                }
            }
            let down = u16::from(p.mask) & u16::from(buttons) != 0 && !over;
            // The pointer leaving it, or a click anywhere else, folds it back;
            // not while it swipes a notification away.
            let held = card_hold.holds((px, py), over, now);
            let swiping = moves.press.is_some();
            if !swiping && (!held || down && !down_outside_card) {
                open = None;
                dirty = true;
            }
            down_outside_card = down;
        } else {
            down_outside_card = false;
            card_hold.reset();
        }
        // What's playing: the bubble comes out with it and tucks away after.
        let (version, playing) = media.latest();
        if version != media_version {
            media_version = version;
            dirty = true;
        }
        island.set_bubble(playing.is_some(), now);
        let now_players = media.players();
        if !std::sync::Arc::ptr_eq(&now_players, &players) {
            players = now_players;
            dirty = true;
        }
        // Nothing left to play: back to the calendar.
        if playing.is_none() && open == Some(Mode::Media) {
            open = Some(Mode::Card);
        }
        // A new track slides in from the side of the button pressed.
        if let Some(p) = &playing {
            let track = (p.player.clone(), p.title.clone());
            if last_track.as_ref() != Some(&track) {
                if last_track.is_some() && motion {
                    swap = Some((now, swap_dir));
                }
                last_track = Some(track);
                swap_dir = 1.;
            }
        }
        if swap
            .is_some_and(|(at, _)| now.saturating_duration_since(at) > Duration::from_millis(450))
        {
            swap = None;
        }
        // What's slid off the list goes from it. The list glides to where
        // it's scrolled.
        moves.settle(tray, now);
        if tray.dnd != moves.dnd.0 {
            moves.dnd = (tray.dnd, motion.then_some(now));
        }
        let pass = now
            .saturating_duration_since(last_pass)
            .as_secs_f32()
            .min(0.1);
        last_pass = now;
        let scrolling = (scroll_to - scroll).abs() > 0.5;
        if scrolling && motion {
            scroll += (scroll_to - scroll) * (1. - (-pass * 16.).exp());
        } else {
            scroll = scroll_to;
        }
        if let Some(p) = &playing {
            last_playing = Some(p.clone());
        } else if island.bubble(now, motion) <= 0. && !island.grown(now, motion) {
            last_playing = None;
        }
        // New notifications: a banner when the island can show one, else
        // only the count. The pointer over a banner keeps it.
        let quiet = data.is_none() || open.is_some();
        // GNOME's banners are hidden only while the island stands in for
        // them.
        banners.sync(notices.listening() && data.is_some(), tray, now);
        for heard in notices.take() {
            match heard {
                super::notify::Heard::New(n) => {
                    // Come while the list is open: it drops in, lit.
                    let key = n.key();
                    tray.add(*n, now, quiet);
                    if motion && open == Some(Mode::Notices) && tray.find(key).is_some() {
                        moves.coming.push((key, now));
                        moves.coming.truncate(super::notify::KEEP);
                    }
                }
                super::notify::Heard::Gone(key) => tray.remove(key, now),
            }
        }
        // The pointer coming onto a banner opens it; it stays open while the
        // banner lasts.
        let pointer = if island.mode.is_banner() && grown.visible {
            let p = d.c.query_pointer(d.root)?.reply()?;
            Some((i32::from(p.root_x) - d.x, i32::from(p.root_y) - d.y))
        } else {
            None
        };
        // As with a card: where the banner is going counts, and it springing
        // away from a still pointer doesn't let go of it.
        let held = match pointer {
            Some(p) => banner_hold.holds(p, over_any(p, &[grown_rect, grown_goal], 0), now),
            None => {
                banner_hold.reset();
                false
            }
        };
        if held && !over_banner && island.mode == Mode::Notice {
            expanded.clone_from(&last_banner);
            app_win = last_banner.clone().map(|n| (n.clone(), app_window(&d, &n)));
            dirty = true;
        }
        over_banner = held;
        let hover = match (pointer, &last_banner) {
            (Some((px, py)), Some(n)) if held && island.mode == Mode::NoticeFull => {
                let (gx, gy) = grown.at;
                let can_open = app_win
                    .as_ref()
                    .is_some_and(|(b, w)| std::sync::Arc::ptr_eq(b, n) && w.is_some());
                paint::banner_hit(
                    fonts,
                    capsule_shape,
                    n,
                    tray.waiting(),
                    can_open,
                    (px - gx) as f32,
                    (py - gy) as f32,
                )
                .filter(|h| *h != paint::BannerHit::Banner)
            }
            _ => None,
        };
        if hover != banner_hover {
            banner_hover = hover;
            dirty = true;
        }
        let banner = if quiet { None } else { tray.banner(now, held) };
        let new_banner = match (&banner, &last_banner) {
            (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(a, b),
            (a, _) => a.is_some(),
        };
        if banner.is_some() {
            last_banner.clone_from(&banner);
        }
        // The list on screen sees everything on it.
        if island.mode == Mode::Notices {
            tray.mark_seen();
        }
        // The dot by the clock while some wait unseen, once the banners are
        // done; it pops in.
        let marks = paint::Marks {
            dot: tray.unseen > 0 && banner.is_none(),
            moon: tray.dnd,
        };
        island.set_dot(marks.dot, now);
        if tray.version != tray_version {
            tray_version = tray.version;
            dirty = true;
        }
        let animate = m.animate()
            || island.moving(now, motion)
            || moves.moving()
            || scrolling
            || swap.is_some();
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
        // A banner's ring counts down.
        let ticking = grown.visible && island.mode == Mode::Notice && now >= next_flow;
        let flow = refresh_glass || card_open && motion && island.mode == Mode::Media || ticking;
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
            // The grown island is bigger: draw it only when it changes, not
            // for every ripple of the liquid.
            let grown_due = dirty
                || m.animate()
                || was_animating
                || changed
                || island.moving(now, motion)
                || flow;
            if dirty || animate || was_animating || wave || flow || changed {
                last_value = Some((value, t.week.total_secs / 60, t.percent));
                last_clock.clone_from(&clock);
                let resized = ph != pill.h;
                if resized {
                    pill.free(&d)?;
                    pill = Surface::new(&d, "Sauron desktop clock", PILL_W, ph, true)?;
                }
                let look = paint::look(&m, fonts, &t, &mut island, ph != 38, clock, marks, now);
                // The capsule's shape first; it's drawn once the island knows
                // what it's growing into.
                let (_, capsule, _) =
                    paint::pill(&m, fonts, &look, ph, &mut island, None, false, now);
                capsule_shape = capsule;
                // The island grows into an alert when one is due, and folds
                // back after.
                // Only a real drag folds it: a press that may still be a
                // click leaves an open card as it is.
                let dragging = drag.as_ref().is_some_and(|g| g.moved);
                let target = if dragging {
                    Mode::Compact
                } else if let Some(a) = look.alert {
                    Mode::Alert(a)
                } else if let Some(o) = open {
                    o
                } else if let Some(b) = &banner {
                    let opened = expanded
                        .as_ref()
                        .is_some_and(|e| std::sync::Arc::ptr_eq(e, b));
                    if opened {
                        Mode::NoticeFull
                    } else {
                        Mode::Notice
                    }
                } else {
                    Mode::Compact
                };
                let (gx, gy) = (x + PILL_W / 2 - ew / 2, y.min(d.h - eh));
                if target != island.mode {
                    if target == Mode::Card {
                        // The calendar opens on today.
                        cal = paint::Calendar::today(wall.date_naive());
                    }
                    if target == Mode::Notices {
                        // Opening the list sees them all, from the top.
                        tray.seen();
                        scroll = 0.;
                        scroll_to = 0.;
                        moves.unfolding.clear();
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
                        let skip = [pill.id, grown.id];
                        grown_frost = glass(&mut behind, &d, &skip, (gx, gy, ew, eh));
                        next_glass = now + Duration::from_secs(1);
                    }
                    island.set_mode(target, from, now);
                } else if target.is_banner() && new_banner && grown.visible {
                    // The next banner takes this one's place.
                    island.renew(grown_shape, now);
                }
                // While the island is grown, the grown window draws it: the
                // capsule underneath stays empty, so it never shows through
                // or peeks out at the edges as the shape springs. Only the
                // media card grows from the bubble beside it: the capsule
                // stays, and the bubble is what's drawn in the grown window.
                let grown_now = island.grown(now, motion);
                let shown_media = playing
                    .clone()
                    .or_else(|| last_playing.clone())
                    .filter(|_| playing.is_some() || island.bubble(now, motion) > 0. || grown_now);
                let keep_capsule = !grown_now
                    || island.mode == Mode::Media
                    || island.mode == Mode::Compact && island.was == Mode::Media;
                let bubble = shown_media.as_deref().filter(|_| !grown_now);
                let (img, _, at_marks) =
                    paint::pill(&m, fonts, &look, ph, &mut island, bubble, keep_capsule, now);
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
                // The marks by the clock take their own clicks.
                marks_x = at_marks.filter(|_| !grown_now);
                if resized || input_at.as_ref() != Some(&shapes) {
                    pill.set_input(&d, &shapes)?;
                    input_at = Some(shapes);
                }
                // Docked, the bar's whole height above and below it counts.
                let right = bubble_x.map_or(left + iw, |(_, b)| b);
                capsule_rect = if ph == 38 {
                    (x + left, y, right - left, ph)
                } else {
                    (x + left, 0, right - left, d.top.max(y + ph))
                };

                if island.grown(now, motion) {
                    if grown_due || !grown.visible {
                        if refresh_glass {
                            let skip = [pill.id, grown.id];
                            if let Some(f) = glass(&mut behind, &d, &skip, (gx, gy, ew, eh)) {
                                grown_frost = Some(f);
                            }
                        }
                        let groups = tray.groups();
                        let mv = moves.now(now);
                        let list = list_of(tray, &groups, &mv, note_hover, scroll);
                        let laid = paint::list_layout(fonts, &list);
                        tabs_media = shown_media.is_some();
                        let can_open = match (&app_win, &last_banner) {
                            (Some((b, w)), Some(n)) => std::sync::Arc::ptr_eq(b, n) && w.is_some(),
                            _ => false,
                        };
                        let (img, (rx, ry, rw, rh, rr), goal) = paint::grown(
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
                                countdown: tray.countdown(now),
                                can_open,
                                banner_hover,
                                list,
                                laid: &laid,
                            },
                            &paint::Cards {
                                tab_hover,
                                players: &players,
                                media_hover,
                                swap: swap.map(|(at, dir)| {
                                    let t = now.saturating_duration_since(at).as_secs_f32();
                                    ((t / 0.45).clamp(0., 1.), dir)
                                }),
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
                        let goal = (
                            goal.0.round() as i32,
                            goal.1.round() as i32,
                            goal.2.round() as i32,
                            goal.3.round() as i32,
                        );
                        // While it springs, it also takes clicks where it's
                        // going, so none fall through to the window behind.
                        let mut inputs = vec![input];
                        if (input.0, input.1, input.2, input.3) != goal {
                            inputs.push((goal.0, goal.1, goal.2, goal.3, input.4));
                        }
                        if grown_input.as_ref() != Some(&inputs) {
                            grown.set_input(&d, &inputs)?;
                            grown_input = Some(inputs);
                        }
                        grown_rect = (gx + input.0, gy + input.1, input.2, input.3);
                        grown_goal = (gx + goal.0, gy + goal.1, goal.2, goal.3);
                    }
                } else if grown.visible {
                    grown.hide(&d)?;
                    grown_frost = None;
                    if let Some(b) = behind.as_mut() {
                        b.stop(&d.c);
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
            if grown.visible && island.mode == Mode::Notice {
                // The banner's ring counts down.
                soonest = soonest.min(next_flow);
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
            if open.is_some() || island.mode.is_banner() || gnome_list {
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
    fn quick_drag_respects_the_dock() {
        let mut m = Clock::new();
        let mut pos = (889, 27);
        let mut g = Drag {
            start: (960, 44),
            from: pos,
            moved: false,
        };
        // Docked on the top bar: it stays, and it's a click.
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
    fn gnome_s_notification_shortcut_is_read_as_keys() {
        assert_eq!(
            parse_shortcut("['<Super>v', '<Super>m']\n"),
            Some((vec![SUPER_L], u32::from(b'v')))
        );
        assert_eq!(
            parse_shortcut("['<Primary><Alt>N']"),
            Some((vec![0xffe3, 0xffe9], u32::from(b'n')))
        );
        // Nothing set, unreadable, or a key that isn't one letter: no keys
        // are pressed, and the island opens its own list.
        assert_eq!(parse_shortcut("@as []"), None);
        assert_eq!(parse_shortcut("['<Super>F10']"), None);
        assert_eq!(parse_shortcut("['<Hyper>v']"), None);
        assert_eq!(parse_shortcut("['disabled']"), None);
        assert_eq!(shortcut_from(None), None);
        assert_eq!(shortcut_from(Some("@as []\n".into())), None);
        assert_eq!(
            shortcut_from(Some("['<Super>m']\n".into())),
            Some((vec![SUPER_L], u32::from(b'm')))
        );
    }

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

    #[test]
    fn the_smallest_display_fits_the_pill_and_its_card() {
        let (w, _) = min_display();
        // `place` clamps the pill's x to 8..=w - PILL_W - 8: never empty.
        assert!(8 <= w - PILL_W - 8);
        assert!(w >= super::super::island::GROWN_W);
    }

    #[test]
    fn where_the_island_is_going_holds_the_pointer() {
        // Mid-spring the card is drawn short, the pointer already where it
        // will be: it's on the island.
        let drawn = (100, 0, 400, 120);
        let goal = (100, 0, 400, 300);
        assert!(!over_any((300, 200), &[drawn], 6));
        assert!(over_any((300, 200), &[drawn, goal], 6));
        // A few pixels of slack around the edge, and no more.
        assert!(over_any((97, 50), &[drawn], 6));
        assert!(!over_any((93, 50), &[drawn], 6));
    }

    #[test]
    fn only_the_pointer_moving_off_lets_go() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut h = Hold::default();
        // Never on it: nothing to hold.
        assert!(!h.holds((10, 10), false, t));
        assert!(h.holds((10, 10), true, t));
        // The list shrinks away from a still pointer: still held.
        assert!(h.holds((10, 10), false, ms(16)));
        assert!(h.holds((10, 10), false, ms(2000)));
        // The pointer moves off: held a moment, then let go.
        assert!(h.holds((10, 40), false, ms(2016)));
        assert!(h.holds((10, 40), false, ms(2100)));
        assert!(!h.holds((10, 40), false, ms(2216)));
        assert!(!h.holds((10, 41), false, ms(2300)), "let go stays let go");
        // Back on it before the moment is up: still held, and the next
        // brush starts over.
        assert!(h.holds((10, 10), true, ms(3000)));
        assert!(h.holds((10, 50), false, ms(3016)));
        assert!(h.holds((10, 10), true, ms(3100)));
        assert!(h.holds((10, 50), false, ms(3116)));
        assert!(h.holds((10, 50), false, ms(3300)));
        h.reset();
        assert!(!h.holds((10, 50), false, ms(3316)));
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
}
