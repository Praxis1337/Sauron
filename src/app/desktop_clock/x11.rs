//! Composited X11 only. All windows and resources belong to this single connection.
//! No grabs or global input monitoring. The alert surfaces have empty input shapes.
use super::{model::*, paint, Event as Output};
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
    // Keep away from the centered date and the right-hand status area. Use
    // floating placement when the desktop doesn't reserve a wide enough bar.
    fn gap(&self) -> Option<(i32, i32)> {
        let left = self.w / 2 + 130;
        let right = self.w - 240 - PILL_W;
        if self.top == 0 {
            return None;
        }
        if right >= left {
            return Some((left, right));
        }
        // On a narrow panel try the space between Activities and the date.
        let right = self.w / 2 - 130 - PILL_W;
        (right >= 220).then_some((220, right))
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
            (pos.0.clamp(left, right), (self.top - h) / 2, h)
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
struct Surface {
    id: Window,
    dock_input: Option<Window>,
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
        let id = c.generate_id()?;
        c.create_window(
            0,
            id,
            overlay,
            x,
            y,
            self.w as u16,
            self.h as u16,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1).event_mask(
                EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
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
            0,
            self.id,
        )?
        .check()?;
        c.map_window(id)?.check()?;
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
                c.configure_window(input, &at)?;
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
        self.moved |= dx.abs().max(dy.abs()) >= 5;
        if self.moved && !m.frame.prefs.pinned {
            pos.0 = self.from.0 + dx;
            if !m.frame.prefs.docked || !m.can_dock {
                pos.1 = self.from.1 + dy;
            }
        }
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
    loop {
        let d = Desktop::open()?;
        if !serve(d, wake, updates, &mut fonts, &mut send)? {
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
    send: &mut impl FnMut(Output) -> bool,
) -> Result<bool> {
    let mut pill = Surface::new(&d, "Sauron desktop clock", PILL_W, 38, true)?;
    let mut panel = Surface::new(&d, "Sauron Log time", PANEL.0, PANEL.1, true)?;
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
                    for s in [&pill, &panel, &notice].into_iter().chain(&edges) {
                        if e.window == s.id && s.visible && e.count == 0 {
                            s.present(&d)?
                        }
                    }
                }
                Event::ButtonPress(e) => {
                    alert_end = None;
                    if e.event == pill.id || Some(e.event) == pill.dock_input {
                        if e.detail == 3 {
                            m.switch(true, Page::Settings, now)
                        }
                        if e.detail == 1 {
                            drag = Some(Drag {
                                start: (e.root_x as i32, e.root_y as i32),
                                from: pill.at,
                                moved: false,
                            })
                        }
                    } else if e.event == panel.id && e.detail == 1 {
                        pressed = m.hit(e.event_x as i32, e.event_y as i32)
                    }
                    dirty = true;
                }
                Event::MotionNotify(e) => {
                    if let Some(g) = &mut drag {
                        g.update(e.root_x, e.root_y, &m, &mut pos);
                        dirty = true;
                    } else if e.event == panel.id {
                        let action = m.hit(e.event_x as i32, e.event_y as i32);
                        if m.hover != action {
                            m.hover = action;
                            dirty = true
                        }
                    }
                }
                Event::LeaveNotify(e) if e.event == panel.id => {
                    m.hover = None;
                    dirty = true
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    if let Some(mut g) = drag.take() {
                        // A quick drag can finish before a separate motion event arrives.
                        g.update(e.root_x, e.root_y, &m, &mut pos);
                        if !g.moved {
                            m.pill_click(now)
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
                    } else if e.event == panel.id {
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
                .project(now, wall, prefs.weekly_goal_secs())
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
            let down = u16::from(p.mask) & u16::from(buttons) != 0 && !over(&panel) && !over(&pill);
            if down && !down_outside {
                m.switch(false, m.page, now);
                dirty = true;
            }
            down_outside = down;
        } else {
            down_outside = false;
        }
        let animate = m.animate(now);
        if let Some((sample, t)) = data {
            let value = if prefs.seconds {
                t.active
            } else {
                t.active / 60
            };
            if dirty
                || animate
                || was_animating
                || last_value != Some((value, t.week.total_secs / 60, t.percent))
            {
                last_value = Some((value, t.week.total_secs / 60, t.percent));
                let (x, y, ph) = d.place(pos, prefs.docked && m.can_dock);
                let resized = ph != pill.h;
                if resized {
                    pill.free(&d)?;
                    pill = Surface::new(&d, "Sauron desktop clock", PILL_W, ph, true)?;
                }
                pill.show(&d, x, y, paint::pill(&m, fonts, &t, ph))?;
                if resized && ph != 38 && pill.attach_dock_input(&d).is_err() {
                    // Preserve the preference, but never leave an unclickable timer.
                    m.can_dock = false;
                    dirty = true;
                    continue;
                }
                if m.show {
                    let (px, py) = panel_at(d.w, d.h, x, y, ph);
                    let offset = if m.page == m.from {
                        ((1. - m.progress(now, 0., 0.22)) * 8.) as i32
                    } else {
                        0
                    };
                    let opening = !panel.visible;
                    panel.show(
                        &d,
                        px,
                        py + if py < y { offset } else { -offset },
                        reveal.render(&m, now, paint::panel(&m, fonts, now, &sample, &t), py < y),
                    )?;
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
            let wait = next_tick
                .min(next_idle)
                .saturating_duration_since(Instant::now())
                .as_millis() as i32
                + 1;
            // Look at the pointer often enough to see a quick click.
            if m.show && panel.visible && m.frame.prefs.click_away {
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
        m.frame.prefs.pinned = true;
        g.update(840, 123, &m, &mut pos);
        assert!(g.moved);
        assert_eq!(pos, (889, 27));
        m.frame.prefs.pinned = false;
        m.frame.prefs.docked = true;
        g.update(840, 123, &m, &mut pos);
        assert_eq!(pos, (769, 27));
        m.frame.prefs.docked = false;
        g.update(840, 123, &m, &mut pos);
        assert_eq!(pos, (769, 106));
    }
    #[test]
    fn placement_flips_and_clamps() {
        assert_eq!(panel_at(1280, 800, 0, 36, 38), (10, 84));
        assert_eq!(panel_at(1280, 800, 1088, 740, 38), (880, 256));
        assert_eq!(panel_at(1280, 720, 700, 330, 38), (302, 210));
    }
}
