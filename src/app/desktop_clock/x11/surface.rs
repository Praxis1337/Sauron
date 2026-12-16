//! The island's windows: ARGB surfaces drawn off screen and shown, their
//! input shapes, and their hit areas on GNOME's top bar when docked. Also
//! the warning edges' drawing.
use super::{desktop::Desktop, Result};
use crate::app::desktop_clock::model::PILL_W;
use x11rb::{
    connection::Connection,
    protocol::{composite, shape, xproto::*},
    wrapper::ConnectionExt as _,
};

/// A rounded rectangle in a window: left, top, width, height, corner.
pub(super) type Rounded = (i32, i32, i32, i32, i32);

/// One of the island's windows: the pill, the grown island, the idle
/// reminder's card or a warning edge. It's drawn into `back`, then shown.
pub(super) struct Surface {
    pub(super) id: Window,
    pub(super) dock_input: Option<Window>,
    /// The top bar input window reaches from the screen's top to the bar's
    /// bottom: how far above the surface it starts, and how tall it is.
    dock_span: (i32, i32),
    back: Pixmap,
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) visible: bool,
    pub(super) at: (i32, i32),
}
impl Surface {
    pub(super) fn new(d: &Desktop, name: &str, w: i32, h: i32, interactive: bool) -> Result<Self> {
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
            rounded_rows((0, 0, w, h, radius)).collect()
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
    pub(super) fn attach_dock_input(&mut self, d: &Desktop) -> Result<()> {
        let c = &d.c;
        let x = (self.at.0 + d.x) as i16;
        let y = (self.at.1 + d.y) as i16;
        // Looked at in its middle, on the bar: the grown island reaches far
        // below it.
        let probe = self.h.min((d.top - self.at.1).max(1)) / 2;
        let hit = c
            .translate_coordinates(d.root, d.root, x + self.w as i16 / 2, y + probe as i16)?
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
        // above and below the capsule are Sauron's too. Only the bar's: the
        // grown island takes its clicks below it itself.
        let bottom = if self.h > d.top {
            d.top
        } else {
            d.top.max(self.at.1 + self.h)
        };
        self.dock_span = (self.at.1.max(0), bottom);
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

    /// Keep the island taking the top bar's clicks. GNOME takes them over
    /// the pill only once its shell is up, and not while a fullscreen
    /// window hides the bar: until then there's no hit area to add, so it's
    /// looked for again. GNOME Shell restarting takes its overlay, and the
    /// hit area in it, away: then it's added again.
    pub(super) fn keep_dock_input(&mut self, d: &Desktop) -> Result<()> {
        if let Some(input) = self.dock_input {
            if d.c.get_window_attributes(input)?.reply().is_ok() {
                return Ok(());
            }
            self.dock_input = None;
        }
        // Not possible yet (the bar covered): looked for again later.
        let _ = self.attach_dock_input(d);
        Ok(())
    }

    /// Take clicks only on these rounded rectangles, and on the top bar's
    /// hit area too when docked.
    pub(super) fn set_input(&self, d: &Desktop, shapes: &[Rounded]) -> Result<()> {
        let region: Vec<_> = shapes.iter().flat_map(|&r| rounded_rows(r)).collect();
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

    /// Whether `w` is this surface's window, or its hit area on the top bar.
    pub(super) fn owns(&self, w: Window) -> bool {
        w == self.id || Some(w) == self.dock_input
    }

    /// A point on the monitor, from this surface's corner.
    pub(super) fn local(&self, (px, py): (i32, i32)) -> (f32, f32) {
        ((px - self.at.0) as f32, (py - self.at.1) as f32)
    }

    pub(super) fn hide(&mut self, d: &Desktop) -> Result<()> {
        if self.visible {
            if let Some(input) = self.dock_input {
                d.c.unmap_window(input)?;
            }
            d.c.unmap_window(self.id)?;
            self.visible = false
        }
        Ok(())
    }
    pub(super) fn free(self, d: &Desktop) -> Result<()> {
        if let Some(input) = self.dock_input {
            d.c.destroy_window(input)?;
        }
        d.c.destroy_window(self.id)?;
        d.c.free_pixmap(self.back)?;
        Ok(())
    }
    pub(super) fn show(
        &mut self,
        d: &Desktop,
        x: i32,
        y: i32,
        mut img: tiny_skia::Pixmap,
    ) -> Result<()> {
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
                // Over the other's: the grown island, shown, takes the
                // clicks on the bar that the capsule under it would.
                c.configure_window(
                    input,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )?;
            }
            self.visible = true
        }
        self.present(d)
    }
    pub(super) fn present(&self, d: &Desktop) -> Result<()> {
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

/// A rounded rectangle as rows one pixel high, for an input shape. The
/// corner is kept within half its width and height.
fn rounded_rows((x0, y0, w, h, radius): Rounded) -> impl Iterator<Item = Rectangle> {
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
}

/// How thick the warning edges are.
pub(super) const EDGE: i32 = 4;

/// Draw warning edge `index` (0 top, 1 right, 2 bottom, 3 left) and show
/// it. With motion it pulses, and the four draw in one after another.
pub(super) fn draw_edge(
    d: &Desktop,
    s: &mut Surface,
    index: usize,
    time: f32,
    motion: bool,
) -> Result<()> {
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
        1 => (d.w - EDGE, EDGE),
        2 => (0, d.h - EDGE),
        _ => (0, EDGE),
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
