//! The display the island lives on: the X11 connection, the primary
//! monitor and its top bar, where the pill sits on it, GNOME's clock as it
//! shows it there, and the screen behind the cards, frosted.
use super::{permanent, Result};
use crate::app::desktop_clock::{
    behind::Behind,
    gsettings,
    island::{GROWN_H, GROWN_W},
    model::{FLOAT_H, PILL_W},
};
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::{
    connection::Connection,
    protocol::{randr, shape, xproto::*},
    rust_connection::RustConnection,
};

/// The X11 connection and the primary monitor the island lives on: its
/// place and size on the screen, and its top bar's height (`top`, 0 when
/// there's none to dock on).
pub(super) struct Desktop {
    pub(super) c: RustConnection,
    pub(super) root: Window,
    pub(super) screen_size: (u16, u16),
    pub(super) compositor: Atom,
    pub(super) active: Atom,
    state: Atom,
    fullscreen: Atom,
    pub(super) area: Atom,
    pub(super) visual: u32,
    pub(super) map: Colormap,
    pub(super) gc: Gcontext,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) top: i32,
}
impl Desktop {
    pub(super) fn open() -> Result<Self> {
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
    pub(super) fn fullscreen(&self) -> bool {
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
            let h = (self.top - 4).min(30);
            ((left + right) / 2, (self.top - h) / 2, h)
        } else {
            (
                pos.0.clamp(8, self.w - PILL_W - 8),
                pos.1.clamp(self.top + 8, self.h - 48),
                FLOAT_H,
            )
        }
    }
    /// The pointer, from the monitor's corner, and which buttons are down.
    pub(super) fn pointer(&self) -> Result<((i32, i32), u16)> {
        let p = self.c.query_pointer(self.root)?.reply()?;
        let at = (i32::from(p.root_x) - self.x, i32::from(p.root_y) - self.y);
        Ok((at, u16::from(p.mask)))
    }
    pub(super) fn wait(&self, wake: &UnixStream, ms: i32) {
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
/// How GNOME shows its clock on the top bar, from its settings.
pub(super) struct GnomeClock {
    date: bool,
    weekday: bool,
    seconds: bool,
    twelve: bool,
}
impl GnomeClock {
    pub(super) fn read() -> Self {
        let get = |key: &str| {
            gsettings(&["get", "org.gnome.desktop.interface", key])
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
    pub(super) fn format(&self, at: chrono::DateTime<chrono::Local>) -> String {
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
pub(super) fn glass(
    behind: &mut Option<Behind>,
    d: &Desktop,
    skip: &[Window],
    (x, y, w, h): (i32, i32, i32, i32),
) -> Option<tiny_skia::Pixmap> {
    let area = (x + d.x, y + d.y, w, h);
    behind
        .as_mut()?
        .frost(&d.c, d.root, skip, area, d.y + d.top, (d.x, d.y))
}

/// The smallest display the clock fits on: room for the pill to move
/// (`place` clamps it between 8 px margins) and for the card it grows into.
fn min_display() -> (i32, i32) {
    let (card_w, card_h) = (GROWN_W, GROWN_H);
    ((PILL_W + 17).max(card_w), (card_h + 120).max(590))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_display_fits_the_pill_and_its_card() {
        let (w, _) = min_display();
        // `place` clamps the pill's x to 8..=w - PILL_W - 8: never empty.
        assert!(8 <= w - PILL_W - 8);
        assert!(w >= GROWN_W);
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
