//! The display the island lives on: the X11 connection, the primary
//! monitor and its top bar, where the pill sits on it, GNOME's clock as it
//! shows it there, and the screen behind the cards, frosted.
use super::{permanent, pointer::Rect, waiting, Result};
use crate::app::desktop_clock::{
    behind::{Behind, Frosting},
    dconf::{Changed, UNHEARD_LOOK},
    gsettings,
    island::{CAL, GROWN_H},
    model::{docked_height, FLOAT_H, PILL_W},
    Ran,
};
use std::{
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::{
    connection::Connection,
    protocol::{randr, shape, xproto::*},
    rust_connection::RustConnection,
};

/// Whether a fullscreen window is on this monitor: over all of it, or, not
/// resized yet, with its middle there.
fn is_on(w: Rect, monitor: Rect) -> bool {
    fills(w, monitor) || middle_in(w, monitor)
}

/// The X11 connection and the primary monitor the island lives on: its
/// place and size on the screen, and its top bar's height (`top`, 0 when
/// there's none to dock on).
pub(super) struct Desktop {
    pub(super) c: RustConnection,
    pub(super) root: Window,
    pub(super) screen_size: (u16, u16),
    pub(super) compositor: Atom,
    pub(super) active: Atom,
    pub(super) state: Atom,
    fullscreen: Atom,
    film: Film,
    pub(super) area: Atom,
    pub(super) visual: u32,
    pub(super) map: Colormap,
    pub(super) gc: Gcontext,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) top: i32,
    /// Where the work area starts, from the monitor's top, whether or not
    /// that's a bar to dock on (for the bug report).
    pub(super) found: Option<i32>,
    /// How much larger than usual the desktop's text is: the display's
    /// scale and large text together.
    pub(super) scale: f32,
}
/// How tall a top bar the island docks on may be, with text `scale` times
/// its usual size.
pub(super) fn bar_heights(scale: f32) -> std::ops::RangeInclusive<i32> {
    24..=(56. * scale).round() as i32
}
/// Where the work area starts on the monitor at `(x, y)`, `w × h`, from its
/// top. `each` has a work area for each monitor (GNOME's own property);
/// without one for this monitor it's `whole`, the one for all of them,
/// which misses the bar when another monitor sits above.
fn work_top(each: &[u32], whole: &[u32], (x, y, w, h): (i32, i32, i32, i32)) -> Option<i32> {
    let own = each.as_chunks::<4>().0.iter().find(|r| {
        let (rx, ry) = (r[0] as i32, r[1] as i32);
        (x..x + w).contains(&rx) && (y..y + h).contains(&ry)
    });
    let top = own.map(|r| r[1]).or_else(|| whole.get(1).copied())?;
    Some(top as i32 - y)
}
/// The same as the desktop says it now. GNOME writes each monitor's before
/// the one for all, whose change is what sets the island up again.
fn work_area(c: &RustConnection, root: Window, monitor: Rect) -> Result<Option<i32>> {
    Ok(work_top(
        &cardinals(c, root, "_GTK_WORKAREAS_D0")?,
        &cardinals(c, root, "_NET_WORKAREA")?,
        monitor,
    ))
}
/// Where the primary monitor (else the first) is on the root window.
fn primary(c: &RustConnection, root: Window) -> Result<Rect> {
    let monitors = randr::get_monitors(c, root, true)?.reply()?.monitors;
    let m = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .ok_or_else(|| waiting("No monitor"))?;
    Ok((
        i32::from(m.x),
        i32::from(m.y),
        i32::from(m.width),
        i32::from(m.height),
    ))
}
/// Whether the middle of `w` is on the monitor `m`.
fn middle_in(w: Rect, m: Rect) -> bool {
    let (x, y) = (w.0 + w.2 / 2, w.1 + w.3 / 2);
    (m.0..m.0 + m.2).contains(&x) && (m.1..m.1 + m.3).contains(&y)
}
/// Whether `w` covers all of the monitor `m`.
fn fills(w: Rect, m: Rect) -> bool {
    w.0 <= m.0 && w.1 <= m.1 && w.0 + w.2 >= m.0 + m.2 && w.1 + w.3 >= m.1 + m.3
}
/// The root window's CARDINAL property `name`; empty without it.
pub(super) fn cardinals(c: &RustConnection, root: Window, name: &str) -> Result<Vec<u32>> {
    let atom = c.intern_atom(false, name.as_bytes())?.reply()?.atom;
    let reply = c
        .get_property(false, root, atom, AtomEnum::CARDINAL, 0, 64)?
        .reply()?;
    Ok(reply.value32().map(Iterator::collect).unwrap_or_default())
}
/// The text's DPI in the X resources, as written there: 96 unscaled; the
/// display's scale and large text both raise it.
pub(super) fn text_dpi(c: &RustConnection, root: Window) -> Result<Option<String>> {
    let resources = c
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            16 * 1024,
        )?
        .reply()?
        .value;
    Ok(dpi_in(&String::from_utf8_lossy(&resources)))
}
fn dpi_in(resources: &str) -> Option<String> {
    let dpi = resources.lines().find_map(|l| l.strip_prefix("Xft.dpi:"))?;
    Some(dpi.trim().to_owned())
}
/// How much larger than usual text at `dpi` is; never smaller.
fn text_scale(dpi: Option<&str>) -> f32 {
    dpi.and_then(|d| d.parse::<f32>().ok())
        .filter(|d| d.is_finite())
        .map_or(1., |d| (d / 96.).clamp(1., 4.))
}
/// The island needs an X11 session.
pub(in crate::app) use sauron::desktop::on_wayland;

/// The names `Desktop::film` looks windows up by.
pub(super) struct Film {
    stack: Atom,
    desktop: Atom,
    on_desktop: Atom,
    hidden: Atom,
    maximised: [Atom; 2],
}
impl Film {
    fn ask(c: &RustConnection) -> Result<Self> {
        let atom = |name: &str| -> Result<Atom> {
            Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        Ok(Self {
            stack: atom("_NET_CLIENT_LIST_STACKING")?,
            desktop: atom("_NET_CURRENT_DESKTOP")?,
            on_desktop: atom("_NET_WM_DESKTOP")?,
            hidden: atom("_NET_WM_STATE_HIDDEN")?,
            maximised: [
                atom("_NET_WM_STATE_MAXIMIZED_VERT")?,
                atom("_NET_WM_STATE_MAXIMIZED_HORZ")?,
            ],
        })
    }
}
impl Desktop {
    pub(super) fn open() -> Result<Self> {
        if on_wayland() {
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
        // Listened for before they're read, so no change falls between.
        randr::select_input(
            &c,
            root,
            randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE,
        )?;
        c.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        let (x, y, w, h) = primary(&c, root)?;
        let (min_w, min_h) = min_display();
        if w < min_w || h < min_h {
            return Err(waiting(format!(
                "Desktop clock needs a display at least {min_w} × {min_h}"
            )));
        }
        let area = c.intern_atom(false, b"_NET_WORKAREA")?.reply()?.atom;
        let found = work_area(&c, root, (x, y, w, h))?;
        let scale = text_scale(text_dpi(&c, root)?.as_deref());
        let top = found
            .filter(|top| bar_heights(scale).contains(top))
            .unwrap_or(0);
        let active = c.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;
        let state = c.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
        let fullscreen = c
            .intern_atom(false, b"_NET_WM_STATE_FULLSCREEN")?
            .reply()?
            .atom;
        let film = Film::ask(&c)?;
        Ok(Self {
            compositor: atom,
            film,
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
            found,
            scale,
        })
    }
    /// Whether a fullscreen window fills the island's monitor: the active
    /// one, or a film left playing there.
    /// `heard` is the one whose leaving fullscreen is listened for (its
    /// `_NET_WM_STATE`), so the island is back over the bar at once.
    pub(super) fn fullscreen(&self, heard: &mut Option<Window>) -> bool {
        let on_top = |id: &Window| self.is_fullscreen(*id) && self.on_monitor(*id);
        let found = self.active_window().filter(on_top);
        let found = found.or_else(|| self.film());
        if found != *heard {
            // A window's other changes would wake the island for nothing:
            // only a fullscreen one is listened to. Either may be gone.
            for (id, mask) in [
                (*heard, EventMask::NO_EVENT),
                (found, EventMask::PROPERTY_CHANGE),
            ] {
                let Some(id) = id else { continue };
                let aux = ChangeWindowAttributesAux::new().event_mask(mask);
                if let Ok(asked) = self.c.change_window_attributes(id, &aux) {
                    let _ = asked.check();
                }
            }
            *heard = found;
        }
        // Asked again: it may have left before it was listened to.
        found.is_some_and(|id| self.is_fullscreen(id) && self.on_monitor(id))
    }
    /// A full-screen window filling the island's monitor though another has
    /// the focus: GNOME keeps its bar hidden for it, unless a maximised
    /// window of that monitor is over it.
    fn film(&self) -> Option<Window> {
        let numbers = |id: Window, prop: Atom| -> Vec<u32> {
            let asked = self.c.get_property(false, id, prop, AtomEnum::ANY, 0, 1024);
            let reply = asked.ok().and_then(|asked| asked.reply().ok());
            let value = reply.and_then(|r| r.value32().map(Iterator::collect));
            value.unwrap_or_default()
        };
        let now = numbers(self.root, self.film.desktop).first().copied();
        for id in numbers(self.root, self.film.stack).into_iter().rev() {
            let state = numbers(id, self.state);
            let filling = state.contains(&self.fullscreen);
            let maximised = self.film.maximised.iter().all(|a| state.contains(a));
            if state.contains(&self.film.hidden) || !(filling || maximised) {
                continue;
            }
            // On every workspace, or on the one shown.
            let on = numbers(id, self.film.on_desktop).first().copied();
            if on.is_some_and(|d| d != u32::MAX && Some(d) != now) || !self.on_monitor(id) {
                continue;
            }
            return filling.then_some(id);
        }
        None
    }
    fn active_window(&self) -> Option<Window> {
        let id = self
            .c
            .get_property(false, self.root, self.active, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()?;
        (id != 0).then_some(id)
    }
    fn is_fullscreen(&self, id: Window) -> bool {
        self.c
            .get_property(false, id, self.state, AtomEnum::ATOM, 0, 128)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|r| {
                r.value32()
                    .is_some_and(|mut v| v.any(|a| a == self.fullscreen))
            })
    }
    /// Whether a window is on the island's monitor: one that fills another
    /// leaves the bar where it is. When it can't be told, it is.
    fn on_monitor(&self, id: Window) -> bool {
        let place = || -> Option<Rect> {
            let size = self.c.get_geometry(id).ok()?.reply().ok()?;
            let at = self.c.translate_coordinates(id, self.root, 0, 0).ok()?;
            let at = at.reply().ok()?;
            Some((
                at.dst_x.into(),
                at.dst_y.into(),
                size.width.into(),
                size.height.into(),
            ))
        };
        place().is_none_or(|w| is_on(w, (self.x, self.y, self.w, self.h)))
    }
    /// Whether the monitor or its bar changed since the island was set up.
    /// GNOME says its work areas again whenever a workspace comes or goes,
    /// with the bar where it was.
    pub(super) fn moved(&self) -> bool {
        let found = || -> Result<_> {
            let at = primary(&self.c, self.root)?;
            Ok((at, work_area(&self.c, self.root, at)?))
        };
        let was = ((self.x, self.y, self.w, self.h), self.found);
        !found().is_ok_and(|now| now == was)
    }
    pub(super) fn idle(&self) -> Option<u32> {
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
    pub(super) fn gap(&self) -> Option<(i32, i32)> {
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
    pub(super) fn position(&self, p: (u16, u16)) -> (i32, i32) {
        let (w, h) = self.travel();
        (
            8 + (i32::from(p.0) * w + 500) / 1000,
            self.top + 8 + (i32::from(p.1) * h + 500) / 1000,
        )
    }
    pub(super) fn relative(&self, x: i32, y: i32) -> (u16, u16) {
        let (w, h) = self.travel();
        (
            (((x - 8) * 1000 + w / 2) / w).clamp(0, 1000) as u16,
            (((y - self.top - 8) * 1000 + h / 2) / h).clamp(0, 1000) as u16,
        )
    }
    pub(super) fn place(&self, pos: (i32, i32), docked: bool) -> (i32, i32, i32) {
        if let Some((left, right)) = self.gap().filter(|_| docked) {
            let h = docked_height(self.top, self.scale);
            ((left + right) / 2, (self.top - h) / 2, h)
        } else {
            (
                pos.0.clamp(8, self.w - PILL_W - 8),
                pos.1.clamp(self.top + 8, self.h - 48),
                FLOAT_H,
            )
        }
    }
    /// The window over the middle of the top bar, if it's an ordinary one:
    /// not GNOME's overlay, where the bar is.
    pub(super) fn over_bar(&self) -> Option<Window> {
        let c = &self.c;
        let (x, y) = (self.x + self.w / 2, self.y + self.top / 2);
        let hit = c
            .translate_coordinates(self.root, self.root, x as i16, y as i16)
            .ok()?
            .reply()
            .ok()?
            .child;
        let windows = c.query_tree(self.root).ok()?.reply().ok()?.children;
        windows.contains(&hit).then_some(hit)
    }
    /// The same, and whether it's over the whole monitor: a lock screen, or
    /// anything else that fills it.
    pub(super) fn covered(&self) -> Option<bool> {
        let id = self.over_bar()?;
        let size = self.c.get_geometry(id).ok().and_then(|a| a.reply().ok());
        Some(size.is_some_and(|s| {
            let at = (s.x.into(), s.y.into(), s.width.into(), s.height.into());
            fills(at, (self.x, self.y, self.w, self.h))
        }))
    }
    /// Whether the desktop's text changed size since the island was set up.
    pub(super) fn rescaled(&self) -> bool {
        text_dpi(&self.c, self.root).is_ok_and(|dpi| text_scale(dpi.as_deref()) != self.scale)
    }
    /// The pointer, from the monitor's corner, and which buttons are down.
    pub(super) fn pointer(&self) -> Result<((i32, i32), u16)> {
        let p = self.c.query_pointer(self.root)?.reply()?;
        let at = (i32::from(p.root_x) - self.x, i32::from(p.root_y) - self.y);
        Ok((at, u16::from(p.mask)))
    }
    /// Wait for X, the app (`wake`) or GNOME's overview, `ms` at most.
    pub(super) fn wait(&self, wake: &UnixStream, overview: RawFd, ms: i32) {
        let fds = [self.c.stream().as_raw_fd(), wake.as_raw_fd(), overview];
        let mut fds = fds.map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: the descriptors remain open for this bounded poll.
        unsafe {
            libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms);
        }
    }
}
/// How GNOME shows its clock on the top bar, from its settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GnomeClock {
    date: bool,
    weekday: bool,
    seconds: bool,
    twelve: bool,
}
impl Default for GnomeClock {
    /// GNOME's own defaults, for a desktop without its settings.
    fn default() -> Self {
        Self {
            date: true,
            weekday: false,
            seconds: false,
            twelve: false,
        }
    }
}
impl GnomeClock {
    /// GNOME's clock settings; `None` when gsettings didn't answer, so a
    /// stalled read is never taken for them. A setting that isn't there
    /// (not GNOME) is GNOME's default.
    pub fn read() -> Option<Self> {
        Self::read_with(|key| gsettings(&["get", "org.gnome.desktop.interface", key]))
    }
    /// The same, with `get` running gsettings for one key. It stops at the
    /// first that fails: each may take seconds.
    fn read_with(get: impl Fn(&str) -> Ran) -> Option<Self> {
        let get = |key: &str| match get(key) {
            Ran::Done(v) => Some(Some(v.trim().to_owned())),
            Ran::Missing | Ran::Refused => Some(None),
            Ran::Stalled => None,
        };
        let on = |key: &str, default: bool| Some(get(key)?.map_or(default, |v| v == "true"));
        Some(Self {
            date: on("clock-show-date", true)?,
            weekday: on("clock-show-weekday", false)?,
            seconds: on("clock-show-seconds", false)?,
            twelve: get("clock-format")?.is_some_and(|v| v.contains("12h")),
        })
    }
    /// The clock's text, as GNOME writes it: "Mon Dec 14  02:05".
    pub fn format(&self, at: chrono::DateTime<chrono::Local>) -> String {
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

/// GNOME's clock settings as last read, and when to read them again: when
/// dconf says a clock key changed, and every minute anyway (in case a
/// change went unheard, or nothing listens to dconf). A read that fails
/// keeps the last good settings and is tried again a few seconds later,
/// then less and less often.
pub(super) struct ClockLook {
    clock: GnomeClock,
    changes: Changed,
    /// When to read them again without a change heard.
    next: Instant,
    /// After a failed read: how long before the next try.
    retry: Option<Duration>,
}
impl ClockLook {
    /// The first wait after a failed read; it doubles up to a minute.
    const RETRY: Duration = Duration::from_secs(5);

    /// Read them now (GNOME's defaults until that works); `changes` says
    /// when they changed.
    pub(super) fn new(changes: Changed, now: Instant) -> Self {
        let mut look = Self {
            clock: GnomeClock::default(),
            changes,
            next: now,
            retry: None,
        };
        look.update_with(now, GnomeClock::read);
        look
    }

    /// Read them again if it's time; called on every pass.
    pub(super) fn update(&mut self, now: Instant) {
        self.update_with(now, GnomeClock::read);
    }

    fn update_with(&mut self, now: Instant, read: impl FnOnce() -> Option<GnomeClock>) {
        // While reads fail, a change heard waits for the retry, which reads
        // them all anyway: a stalled gsettings isn't asked on every change.
        let heard = self.changes.take() == Some(true) && self.retry.is_none();
        if !heard && now < self.next {
            return;
        }
        match read() {
            Some(clock) => {
                self.clock = clock;
                self.next = now + UNHEARD_LOOK;
                self.retry = None;
            }
            None => {
                let wait = self.retry.unwrap_or(Self::RETRY);
                self.next = now + wait;
                self.retry = Some((wait * 2).min(UNHEARD_LOOK));
            }
        }
    }

    /// The clock's text, as GNOME writes it.
    pub(super) fn format(&self, at: chrono::DateTime<chrono::Local>) -> String {
        self.clock.format(at)
    }
}

/// The screen at `(x, y)`, `w × h` without the windows in `skip`, frosted.
pub(super) fn glass(
    behind: &mut Option<Behind>,
    d: &Desktop,
    skip: &[Window],
    (x, y, w, h): (i32, i32, i32, i32),
    how: Frosting,
) -> Option<tiny_skia::Pixmap> {
    let area = (x + d.x, y + d.y, w, h);
    let behind = behind.as_mut()?;
    behind.frosting = how;
    behind.frost(&d.c, d.root, skip, area, d.y + d.top, (d.x, d.y))
}

/// The smallest display the clock fits on: room for the pill to move
/// (`place` clamps it between 8 px margins) and for the card it grows into.
fn min_display() -> (i32, i32) {
    // The grown window hangs past the sides of the narrowest: only the
    // shadow round its card does.
    let card_w = CAL.0 as i32 + 36;
    ((PILL_W + 17).max(card_w), (GROWN_H + 110).max(590))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_display_fits_the_pill_and_its_card() {
        let (w, _) = min_display();
        // `place` clamps the pill's x to 8..=w - PILL_W - 8: never empty.
        assert!(8 <= w - PILL_W - 8);
        assert!(w as f32 >= CAL.0 + 2.);
    }

    #[test]
    fn the_bar_is_the_main_monitor_s_own() {
        // Below another monitor: the area for all of them is the one above.
        let main = (0, 1080, 1920, 1080);
        let each = [0, 1107, 1920, 1053, 0, 0, 1920, 1080];
        let whole = [0, 0, 1920, 1080];
        assert_eq!(work_top(&each, &whole, main), Some(27));
        // Side by side, bottoms level.
        let each = [1920, 0, 2560, 1440, 0, 387, 1920, 1053];
        let whole = [0, 387, 4480, 1053];
        assert_eq!(work_top(&each, &whole, (0, 360, 1920, 1080)), Some(27));
        // Another desktop gives only the one for all.
        assert_eq!(work_top(&[], &whole, (0, 360, 1920, 1080)), Some(27));
        assert_eq!(work_top(&[], &[], main), None);
    }

    #[test]
    #[ignore = "needs GNOME on X11, with its top bar"]
    fn this_desktop_s_bar_is_found() {
        let d = Desktop::open().unwrap();
        println!(
            "bar {} (found {:?}), scale {}, over it {:?}",
            d.top,
            d.found,
            d.scale,
            d.over_bar()
        );
        assert!(d.gap().is_some());
        assert!(!d.rescaled());
    }

    #[test]
    fn only_a_window_on_the_island_s_monitor_counts() {
        let one = (0, 0, 1920, 1080);
        let two = (1920, 0, 2560, 1440);
        assert!(middle_in(one, one) && !middle_in(two, one));
        // A window dragged half way is where its middle is.
        assert!(middle_in((900, 27, 1000, 800), one));
        assert!(!middle_in((1500, 27, 1000, 800), one));
        // A lock screen fills it, over both or a little past it.
        assert!(fills(one, one) && fills((-1, -1, 4482, 1442), one));
        assert!(!fills((0, 27, 1920, 1053), one), "a maximized window");
        // Fullscreen over both monitors, its middle is on neither's own.
        let both = (0, 0, 3840, 1080);
        assert!(is_on(both, one) && is_on(both, (1920, 0, 1920, 1080)));
        assert!(!is_on(two, one));
    }

    #[test]
    fn a_scaled_display_s_taller_bar_is_docked_on() {
        assert_eq!(text_scale(None), 1.);
        assert_eq!(text_scale(Some("72")), 1.);
        assert_eq!(text_scale(Some("240")), 2.5);
        assert_eq!(dpi_in("Xcursor.size:\t24\nXft.dpi:\t120\n").unwrap(), "120");
        assert_eq!(dpi_in("Xcursor.size:\t24\n"), None);
        // 200% with large text: 68 px. Unscaled, that's no top bar.
        assert!(bar_heights(2.5).contains(&68));
        assert!(!bar_heights(1.).contains(&68));
        // The usual pill where it hides the clock; taller where it must be.
        for (bar, pill) in [(24, 20), (27, 23), (32, 28), (34, 30), (48, 30)] {
            assert_eq!(docked_height(bar, 1.), pill);
        }
        assert_eq!(docked_height(41, 1.5), 30);
        assert_eq!(docked_height(54, 2.), 34);
        assert_eq!(docked_height(68, 2.5), 42);
        assert_eq!(docked_height(81, 3.), 50);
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
    fn a_stalled_read_is_never_taken_for_gnome_s_clock() {
        let read = |keys: &[(&str, Ran)]| {
            GnomeClock::read_with(|key| {
                keys.iter()
                    .find(|(k, _)| *k == key)
                    .map_or(Ran::Refused, |(_, r)| r.clone())
            })
        };
        let twelve = read(&[
            ("clock-show-date", Ran::Done("false\n".into())),
            ("clock-show-seconds", Ran::Done("true\n".into())),
            ("clock-format", Ran::Done("'12h'\n".into())),
        ])
        .expect("read");
        assert!(!twelve.date && !twelve.weekday && twelve.seconds && twelve.twelve);
        // Not GNOME: no such settings, so GNOME's defaults.
        let none = read(&[]).expect("settled");
        assert!(none.date && !none.weekday && !none.seconds && !none.twelve);
        // gsettings stopped at its limit: not known.
        assert!(read(&[("clock-format", Ran::Stalled)]).is_none());
    }

    #[test]
    fn a_failed_read_of_the_clock_keeps_the_last_and_tries_again() {
        let now = Instant::now();
        let secs = |s| now + Duration::from_secs(s);
        let changes = Changed::listening();
        let mut look = ClockLook {
            clock: GnomeClock::default(),
            changes: changes.clone(),
            next: now,
            retry: None,
        };
        let twelve = || {
            Some(GnomeClock {
                twelve: true,
                ..GnomeClock::default()
            })
        };
        look.update_with(now, twelve);
        assert!(look.clock.twelve);
        // A clock key changes, and the read right after it fails: the last
        // settings stay.
        changes.touch();
        look.update_with(secs(1), || None);
        assert!(look.clock.twelve, "kept");
        // Tried again a few seconds later, not on every pass, nor on every
        // change while it fails.
        let mut reads = 0;
        changes.touch();
        for s in 2..6 {
            look.update_with(secs(s), || {
                reads += 1;
                None
            });
        }
        assert_eq!(reads, 0);
        look.update_with(secs(6), || Some(GnomeClock::default()));
        assert!(!look.clock.twelve, "read again once gsettings answers");
        // Then once a minute, in case a change went unheard.
        let mut reads = 0;
        for s in 7..=66 {
            look.update_with(secs(s), || {
                reads += 1;
                Some(GnomeClock::default())
            });
        }
        assert_eq!(reads, 1);
        // Failing on: less and less often, up to once a minute.
        let mut tries = Vec::new();
        for s in 67..400 {
            look.update_with(secs(s), || {
                tries.push(s);
                None
            });
        }
        let waits: Vec<_> = tries.windows(2).map(|w| w[1] - w[0]).collect();
        assert_eq!(waits[..5], [5, 10, 20, 40, 60]);
    }
}
