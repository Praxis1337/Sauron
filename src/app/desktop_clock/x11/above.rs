//! The island over GNOME's overview. GNOME hides every window as it opens,
//! so the island is shown again in the composite overlay, the layer GNOME
//! itself draws its picture in: what's there is above it all. It's dimmed
//! there (`Island::set_away`), but not while the idle reminder counts down.
//!
//! Nothing blends with what's behind there, so each frame is laid on the
//! overview's own colour and cut to its shape. It's only to be seen: GNOME
//! takes every click while the overview is open, which is what the dimming
//! says.
use super::{desktop::Desktop, surface::Surface, Result};
use std::time::{Duration, Instant};
use x11rb::{
    connection::Connection,
    protocol::{composite, shape, xproto::*},
};

/// The overview's colour until it's read from the screen (blue, green, red).
const DARK: [u8; 3] = [0x22; 3];
/// How long GNOME takes to fade the overview in, at most.
const SETTLED: Duration = Duration::from_millis(500);
/// How much of the island is left once it's dimmed.
const DIMMED: f32 = 0.45;
/// GNOME can paint over what's drawn here (a page flip under way): it's
/// laid down again at least this often.
const AGAIN: Duration = Duration::from_millis(250);
/// How far beside the island it's read.
const BESIDE: i32 = 6;

/// One of the island's windows, shown again above the overview.
struct Pane {
    id: Window,
    back: Pixmap,
    size: (i32, i32),
    at: (i32, i32),
    /// The frame it shows ([`Surface::frame`]), the colour under it, and
    /// how much of the frame is left of 255.
    shown: Option<(u64, [u8; 3], u8)>,
}

pub(super) struct Above {
    overlay: Window,
    gc: Gcontext,
    under: [u8; 3],
    /// Until when the overview's colour is read; None once that's done.
    look: Option<Instant>,
    /// The pill, and the grown island over it.
    panes: [Option<Pane>; 2],
}

impl Above {
    pub(super) fn new(d: &Desktop, now: Instant) -> Result<Self> {
        let c = &d.c;
        if c.setup().roots.iter().all(|s| s.root_depth != 24) {
            return Err("unsupported screen depth".into());
        }
        composite::query_version(c, 0, 4)?.reply()?;
        // GNOME Shell keeps the overlay; asking only tells which it is.
        let overlay = composite::get_overlay_window(c, d.root)?
            .reply()?
            .overlay_win;
        composite::release_overlay_window(c, d.root)?.check()?;
        let gc = c.generate_id()?;
        c.create_gc(gc, d.root, &CreateGCAux::new().graphics_exposures(0))?
            .check()?;
        Ok(Self {
            overlay,
            gc,
            under: DARK,
            look: Some(now + SETTLED),
            panes: [None, None],
        })
    }

    /// The overview opens or closes: its colour changes again.
    pub(super) fn look_again(&mut self, now: Instant) {
        self.look = Some(now + SETTLED);
    }

    /// Bring what's above the overview up to date with the island's
    /// windows, `dimmed` from 0 to 1.
    pub(super) fn show(
        &mut self,
        d: &Desktop,
        all: [&Surface; 2],
        dimmed: f32,
        now: Instant,
    ) -> Result<()> {
        let left = ((1. - dimmed * (1. - DIMMED)) * 255.).round() as u8;
        // GNOME's bar changes colour as the overview fades in: it's read
        // again for each frame until that's done.
        if let Some(until) = self.look {
            if let Some(colour) = beside(d, all[0]) {
                self.under = colour;
            }
            if now >= until {
                self.look = None;
            }
        }
        for (i, s) in all.into_iter().enumerate() {
            let fits = |p: &Pane| s.visible && p.size == (s.w, s.h);
            if let Some(old) = self.panes[i].take_if(|p| !fits(p)) {
                old.free(d)?;
            }
            let Some((frame, bgra)) = s.frame().filter(|_| s.visible) else {
                continue;
            };
            let fresh = self.panes[i].is_none();
            if fresh {
                self.panes[i] = Some(Pane::new(d, self.overlay, s)?);
            }
            let Some(pane) = &mut self.panes[i] else {
                continue;
            };
            if pane.at != s.at {
                let to = ConfigureWindowAux::new().x(s.at.0 + d.x).y(s.at.1 + d.y);
                d.c.configure_window(pane.id, &to)?;
                pane.at = s.at;
            }
            let wanted = Some((frame, self.under, left));
            if pane.shown != wanted {
                pane.draw(d, self.gc, bgra, self.under, left)?;
                pane.shown = wanted;
            } else {
                pane.paint(d, self.gc)?;
            }
            if fresh {
                d.c.map_window(pane.id)?;
                let top = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
                d.c.configure_window(pane.id, &top)?;
            }
        }
        Ok(())
    }

    pub(super) fn close(self, d: &Desktop) -> Result<()> {
        for pane in self.panes.into_iter().flatten() {
            pane.free(d)?;
        }
        d.c.free_gc(self.gc)?;
        Ok(())
    }

    /// When it must be brought up to date again on its own.
    pub(super) fn next(&self, now: Instant) -> Instant {
        now + AGAIN
    }
}

impl Pane {
    fn new(d: &Desktop, overlay: Window, s: &Surface) -> Result<Self> {
        let c = &d.c;
        let (w, h) = (s.w as u16, s.h as u16);
        let back = c.generate_id()?;
        c.create_pixmap(24, back, d.root, w, h)?.check()?;
        let id = c.generate_id()?;
        // Its background is its picture: the server paints it by itself.
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixmap(back);
        c.create_window(
            0,
            id,
            overlay,
            (s.at.0 + d.x) as i16,
            (s.at.1 + d.y) as i16,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &aux,
        )?
        .check()?;
        shape::rectangles(
            c,
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            id,
            0,
            0,
            &[],
        )?;
        Ok(Self {
            id,
            back,
            size: (s.w, s.h),
            at: s.at,
            shown: None,
        })
    }

    fn draw(&self, d: &Desktop, gc: Gcontext, bgra: &[u8], under: [u8; 3], left: u8) -> Result<()> {
        let c = &d.c;
        let stride = self.size.0 as usize * 4;
        let flat = laid_on(bgra, under, left);
        // In strips well under the X server's limit for one request.
        let rows = (60000 / stride).max(1);
        for (i, strip) in flat.chunks(rows * stride).enumerate() {
            c.put_image(
                ImageFormat::Z_PIXMAP,
                self.back,
                gc,
                self.size.0 as u16,
                (strip.len() / stride) as u16,
                0,
                (i * rows) as i16,
                0,
                24,
                strip,
            )?;
        }
        shape::rectangles(
            c,
            shape::SO::SET,
            shape::SK::BOUNDING,
            ClipOrdering::UNSORTED,
            self.id,
            0,
            0,
            &outline(bgra, self.size.0 as usize),
        )?;
        self.paint(d, gc)
    }

    /// Lay its picture down on the screen.
    fn paint(&self, d: &Desktop, gc: Gcontext) -> Result<()> {
        let (w, h) = (self.size.0 as u16, self.size.1 as u16);
        d.c.copy_area(self.back, self.id, gc, 0, 0, 0, 0, w, h)?;
        Ok(())
    }

    fn free(self, d: &Desktop) -> Result<()> {
        d.c.destroy_window(self.id)?;
        d.c.free_pixmap(self.back)?;
        Ok(())
    }
}

/// The screen's colour just beside the pill.
fn beside(d: &Desktop, pill: &Surface) -> Option<[u8; 3]> {
    let x = (pill.at.0 - BESIDE).max(0) + d.x;
    let y = pill.at.1 + pill.h / 2 + d.y;
    let image =
        d.c.get_image(
            ImageFormat::Z_PIXMAP,
            d.root,
            x as i16,
            y as i16,
            1,
            1,
            u32::MAX,
        )
        .ok()?
        .reply()
        .ok()?;
    image.data.first_chunk::<3>().copied()
}

/// A frame (blue, green, red, alpha, its colours already times alpha) laid
/// on a plain colour, with `left` of 255 of it left.
fn laid_on(bgra: &[u8], under: [u8; 3], left: u8) -> Vec<u8> {
    let of = |c: u8, part: u16| (u16::from(c) * part + 127) / 255;
    let left = u16::from(left);
    let mut out = bgra.to_vec();
    for p in out.as_chunks_mut::<4>().0 {
        let rest = 255 - of(p[3], left);
        for (c, u) in p.iter_mut().zip(under) {
            *c = (of(*c, left) + of(u, rest)).min(255) as u8;
        }
        p[3] = 255;
    }
    out
}

/// Fainter than this isn't part of the shape.
const FAINT: u8 = 12;

/// The shape of a frame `w` pixels wide: each row from its first pixel that
/// shows to its last, rows alike as one rectangle.
fn outline(bgra: &[u8], w: usize) -> Vec<Rectangle> {
    let mut out: Vec<Rectangle> = Vec::new();
    for (y, row) in bgra.chunks_exact(w * 4).enumerate() {
        let row = row.as_chunks::<4>().0;
        let Some(first) = row.iter().position(|p| p[3] > FAINT) else {
            continue;
        };
        let last = row.iter().rposition(|p| p[3] > FAINT).unwrap_or(first);
        let (x, width) = (first as i16, (last + 1 - first) as u16);
        match out.last_mut() {
            Some(r) if (r.x, r.width) == (x, width) && r.y as usize + r.height as usize == y => {
                r.height += 1
            }
            _ => out.push(Rectangle {
                x,
                y: y as i16,
                width,
                height: 1,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_laid_on_the_overview_s_colour() {
        // Solid, clear, and half see-through white.
        let frame = [10, 20, 30, 255, 0, 0, 0, 0, 128, 128, 128, 128];
        let flat = laid_on(&frame, [0x22, 0x44, 0x66], 255);
        assert_eq!(flat[..8], [10, 20, 30, 255, 0x22, 0x44, 0x66, 255]);
        assert_eq!(flat[8..], [128 + 17, 128 + 34, 128 + 51, 255]);
        // Dimmed, it's closer to that colour, and still hides what's behind.
        let dim = laid_on(&[200, 200, 200, 255], [0x20; 3], 127);
        assert_eq!(dim, [116, 116, 116, 255]);
        assert_eq!(laid_on(&[0; 4], [0x20; 3], 127), [0x20, 0x20, 0x20, 255]);
    }

    #[test]
    fn only_the_island_s_own_shape_shows() {
        let (w, h) = (6, 5);
        let mut frame = vec![0u8; w * h * 4];
        let mut set = |x: usize, y: usize, a: u8| frame[(y * w + x) * 4 + 3] = a;
        for (y, xs) in [(1, 2..4), (2, 1..5), (3, 1..5)] {
            xs.for_each(|x| set(x, y, 255));
        }
        set(0, 2, FAINT);
        let shape: Vec<_> = outline(&frame, w)
            .iter()
            .map(|r| (r.x, r.y, r.width, r.height))
            .collect();
        assert_eq!(shape, [(2, 1, 2, 1), (1, 2, 4, 2)]);
        // Empty (the pill under the grown island): nothing shows.
        assert!(outline(&vec![0; w * h * 4], w).is_empty());
    }
}
