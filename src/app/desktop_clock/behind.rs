//! What's behind the island's cards and its pill, for their frosted glass.
//!
//! A screenshot would show the cards themselves, so the glass couldn't
//! follow what moves behind them. Instead the picture is rebuilt from each
//! window's own contents, which the compositor keeps (Composite's
//! NameWindowPixmap), bottom to top, leaving Sauron's own out. Where no
//! window covers, the wallpaper shows, and the top bar (drawn by GNOME, not a
//! window) is filled with its colour.
use super::{
    model::{FLOAT_H, PILL_W},
    wallpaper::{lay_wallpaper, Wallpaper},
};
use std::time::Instant;
use x11rb::{
    connection::Connection,
    protocol::{composite::ConnectionExt as _, damage, xproto::*},
    rust_connection::RustConnection,
};

/// The fraction of full size the picture is blurred at: a third, fine
/// enough that the glass never looks blotchy once stretched back.
pub(super) const SHRINK: u32 = 3;

/// How glass frosts what's behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frosting {
    /// The blur, at that size.
    sigma: f32,
    /// How much richer and brighter the picture is made.
    saturate: f32,
    brighten: f32,
    /// How bright white behind it may come through, of 255: brighter parts
    /// are held back more, dark ones hardly at all, so words stay readable
    /// over a white window.
    white: f32,
}

impl Frosting {
    /// The glass of Sauron's own cards and windows (a blur of about 15 px
    /// at full size).
    pub const SOFT: Self = Self {
        sigma: 5.,
        saturate: 1.35,
        brighten: 1.06,
        white: 255.,
    };
    /// The island's dark glass: a wider blur (about 27 px), more colour,
    /// and dark whatever is behind it.
    pub const DARK: Self = Self {
        sigma: 9.,
        saturate: 1.8,
        brighten: 1.,
        white: 110.,
    };

    /// How far from a card a change behind it can still move the card's
    /// glass, in full-size pixels. The picture is shrunk to a third (each
    /// small pixel reads a little past its three), blurred (image's
    /// Gaussian keeps `(sigma - 0.8) / 0.3 + 1` small pixels each side, 15
    /// at sigma 5), then stretched back (each pixel mixes two small ones):
    /// a change any farther leaves the card's pixels exactly as they were.
    pub fn reach(self) -> i32 {
        let taps = (((self.sigma - 0.8) / 0.3 + 1.) * 2. + 1.).max(3.) as i32 | 1;
        SHRINK as i32 * (taps / 2 + 3)
    }

    /// One pixel, richer, brighter and held back.
    fn tint(self, rgb: [f32; 3]) -> [u8; 3] {
        let [r, g, b] = rgb;
        let grey = 0.299 * r + 0.587 * g + 0.114 * b;
        let hold = self.brighten / (1. + grey * (1. / self.white - 1. / 255.));
        rgb.map(|v| ((grey + (v - grey) * self.saturate) * hold).clamp(0., 255.) as u8)
    }
}
/// A region narrower or shorter than this isn't frosted.
const SMALLEST: i32 = 12;
/// How many values of a window property are read.
const PROPERTY_MOST: u32 = 64;
/// The top bar's colour is read from a row this far above its bottom, this
/// wide.
const BAR_SAMPLE_UP: i32 = 3;
const BAR_SAMPLE_W: u16 = 240;
struct Atoms {
    desktop: Atom,
    current: Atom,
    state: Atom,
    hidden: Atom,
    max_h: Atom,
    max_v: Atom,
    fullscreen: Atom,
}

/// A window that may show under the region.
struct Layer {
    id: Window,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    depth: u8,
    /// Maximised or fullscreen: nothing below shows through it.
    solid: bool,
}

/// What's behind the pill, frosted, for its smoked glass.
#[derive(Clone, Debug, PartialEq)]
pub struct Frost {
    pub picture: tiny_skia::Pixmap,
    /// Where the picture lies from the pill window's corner, in full-size
    /// pixels: left, top, width, height.
    pub area: (i32, i32, i32, i32),
    /// Counts the reads: the same number is the same picture.
    pub read: u32,
}

impl Frost {
    /// The frost of a pill at the top middle of `desk` (the wallpaper made
    /// small) as it fills a stage `size` across, for the pictures of the
    /// island in Settings and the tours.
    pub fn on_stage(desk: &image::RgbaImage, size: (u32, u32)) -> Option<Self> {
        let (sw, sh) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let (dw, dh) = (desk.width() as f32, desk.height() as f32);
        let scale = (sw / dw.max(1.)).max(sh / dh.max(1.));
        // As much of the stage as shows through the pill's window.
        let reach = Frosting::DARK.reach();
        let w = (PILL_W + 2 * reach).min(size.0 as i32);
        let h = (FLOAT_H + reach).min(size.1 as i32);
        let left = (dw - w as f32 / scale) / 2.;
        let top = (dh - sh / scale) / 2.;
        let (pw, ph) = ((w as f32 / scale) as u32, (h as f32 / scale) as u32);
        if pw == 0 || ph == 0 {
            return None;
        }
        let (left, top) = (left.max(0.) as u32, top.max(0.) as u32);
        let part = image::imageops::crop_imm(desk, left, top, pw, ph);
        let small = image::imageops::resize(
            &*part,
            (w as u32 / SHRINK).max(2),
            (h as u32 / SHRINK).max(2),
            image::imageops::FilterType::Triangle,
        );
        Some(Self {
            picture: softened(&small, Frosting::DARK)?,
            area: ((PILL_W - w) / 2, 0, w, h),
            read: 1,
        })
    }
}

pub struct Behind {
    atoms: Atoms,
    wallpaper: Wallpaper,
    /// The monitor's size, which the wallpaper is fitted to.
    size: (u32, u32),
    /// The windows the glass shows, each watched for changes (Damage):
    /// the glass is read again only when one of them changes under the
    /// card. Each change says where (its bounding box): a change elsewhere
    /// in the window, out of the blur's reach, is let be.
    watched: Vec<(Window, damage::Damage)>,
    can_watch: bool,
    /// How its glass looks.
    pub frosting: Frosting,
}

impl Behind {
    /// For a monitor `w × h`, showing `wallpaper` where no window covers.
    pub fn new(c: &RustConnection, wallpaper: &Wallpaper, (w, h): (i32, i32)) -> Option<Self> {
        let atom = |n: &str| Some(c.intern_atom(false, n.as_bytes()).ok()?.reply().ok()?.atom);
        let atoms = Atoms {
            desktop: atom("_NET_WM_DESKTOP")?,
            current: atom("_NET_CURRENT_DESKTOP")?,
            state: atom("_NET_WM_STATE")?,
            hidden: atom("_NET_WM_STATE_HIDDEN")?,
            max_h: atom("_NET_WM_STATE_MAXIMIZED_HORZ")?,
            max_v: atom("_NET_WM_STATE_MAXIMIZED_VERT")?,
            fullscreen: atom("_NET_WM_STATE_FULLSCREEN")?,
        };
        let can_watch = damage::query_version(c, 1, 1)
            .ok()
            .and_then(|v| v.reply().ok())
            .is_some();
        Some(Self {
            atoms,
            wallpaper: wallpaper.clone(),
            size: (w.max(1) as u32, h.max(1) as u32),
            watched: Vec::new(),
            can_watch,
            frosting: Frosting::SOFT,
        })
    }

    /// Watch these windows for changes, and no others. Every request is
    /// checked: a window that went away mustn't come back as an error event.
    fn watch(&mut self, c: &RustConnection, windows: &[Window]) {
        if !self.can_watch {
            return;
        }
        self.watched.retain(|&(w, d)| {
            let keep = windows.contains(&w);
            if !keep {
                let _ = damage::destroy(c, d).map(|k| k.check());
            }
            keep
        });
        for &w in windows {
            if self.watched.iter().any(|&(v, _)| v == w) {
                continue;
            }
            let Ok(id) = c.generate_id() else { return };
            let made = damage::create(c, id, w, damage::ReportLevel::BOUNDING_BOX)
                .ok()
                .is_some_and(|k| k.check().is_ok());
            if made {
                self.watched.push((w, id));
            }
        }
        // What changed so far is seen: tell us about the next change. A
        // box that only grows can't hide one under the card: a change there
        // grows it (and is told) unless the box already reached the card,
        // and that was told before.
        for &(_, d) in &self.watched {
            let _ = damage::subtract(c, d, x11rb::NONE, x11rb::NONE).map(|k| k.check());
        }
    }

    /// Start reading the wallpaper if none is in for this monitor yet:
    /// the pointer is on the island, and a card it opens wants the glass a
    /// moment later. The read takes about a fifth of a second; started on
    /// the way to a click, it is usually in before the card opens.
    pub fn ready(&self) {
        self.wallpaper.ready(self.size, Instant::now());
    }

    /// Stop watching: the glass is closed.
    pub fn stop(&mut self, c: &RustConnection) {
        self.watch(c, &[]);
    }

    /// The wallpaper alone in `area` (monitor coordinates, all of it on the
    /// monitor), frosted: for the pill docked in GNOME's top bar, where the
    /// bar and its clock must not show through. None until it's read, which
    /// this starts.
    pub fn frost_wallpaper(
        &self,
        (x, y, w, h): (i32, i32, i32, i32),
        how: Frosting,
    ) -> Option<tiny_skia::Pixmap> {
        if w < SMALLEST || h < SMALLEST {
            return None;
        }
        let fitted = self.wallpaper.get(self.size, Instant::now())?;
        let mut out = vec![0u8; (w * h * 4) as usize];
        lay_wallpaper(&fitted, &mut out, (x, y, w, h));
        frosted(&out, w as u32, h as u32, how)
    }

    /// The screen at `(x, y)`, `w × h` (root coordinates) as it would look
    /// without the windows in `skip`, frosted. Rows above `bar` are GNOME's
    /// top bar; `monitor` is where the monitor starts, for the wallpaper.
    #[allow(clippy::too_many_arguments)]
    pub fn frost(
        &mut self,
        c: &RustConnection,
        root: Window,
        skip: &[Window],
        (x, y, w, h): (i32, i32, i32, i32),
        bar: i32,
        monitor: (i32, i32),
    ) -> Option<tiny_skia::Pixmap> {
        if w < SMALLEST || h < SMALLEST {
            return None;
        }
        let layers = self.layers(c, root, skip, (x, y, w, h))?;
        // Only from the topmost window that hides everything below it.
        let covers = |l: &Layer| l.x <= x && l.y <= y && l.x + l.w >= x + w && l.y + l.h >= y + h;
        let from = layers
            .iter()
            .rposition(|l| covers(l) && (l.depth == 24 || l.solid))
            .unwrap_or(0);
        let shown: Vec<Window> = layers[from..].iter().map(|l| l.id).collect();
        self.watch(c, &shown);
        let mut out = vec![0u8; (w * h * 4) as usize];
        if layers
            .get(from)
            .is_none_or(|l| !covers(l) || l.depth == 32 && !l.solid)
        {
            self.wallpaper_into(&mut out, (x - monitor.0, y - monitor.1, w, h));
        }
        for l in &layers[from..] {
            draw_layer(c, l, (x, y, w, h), &mut out)?;
        }
        // GNOME's top bar isn't a window: its colour, from a row of it
        // away from the island (the island covers its middle).
        let bar_rows = (bar - y).clamp(0, h);
        if bar_rows > 0 {
            let colour = bar_colour(c, root, monitor, bar).unwrap_or([0, 0, 0]);
            fill_bar(&mut out, bar_rows, w, colour);
        }
        frosted(&out, w as u32, h as u32, self.frosting)
    }

    /// The windows showing under the region, bottom to top.
    fn layers(
        &self,
        c: &RustConnection,
        root: Window,
        skip: &[Window],
        (x, y, w, h): (i32, i32, i32, i32),
    ) -> Option<Vec<Layer>> {
        let tree = c.query_tree(root).ok()?.reply().ok()?;
        let wanted: Vec<Window> = tree
            .children
            .into_iter()
            .filter(|w| !skip.contains(w))
            .collect();
        // Ask about every window at once, then read the answers.
        let asks: Vec<_> = wanted
            .iter()
            .map(|&id| (c.get_window_attributes(id).ok(), c.get_geometry(id).ok()))
            .collect();
        let desktop = property(c, root, self.atoms.current).and_then(|v| v.first().copied());
        let mut layers = Vec::new();
        for (&id, (attrs, geometry)) in wanted.iter().zip(asks) {
            let (Some(attrs), Some(g)) = (
                attrs.and_then(|a| a.reply().ok()),
                geometry.and_then(|g| g.reply().ok()),
            ) else {
                continue;
            };
            if attrs.map_state != MapState::VIEWABLE || attrs.class != WindowClass::INPUT_OUTPUT {
                continue;
            }
            let border = 2 * i32::from(g.border_width);
            let (lx, ly) = (i32::from(g.x), i32::from(g.y));
            let (lw, lh) = (i32::from(g.width) + border, i32::from(g.height) + border);
            if lx >= x + w || ly >= y + h || lx + lw <= x || ly + lh <= y {
                continue;
            }
            let Some(solid) = self.showing(c, id, desktop) else {
                continue;
            };
            layers.push(Layer {
                id,
                x: lx,
                y: ly,
                w: lw,
                h: lh,
                depth: g.depth,
                solid,
            });
        }
        Some(layers)
    }

    /// Whether a window shows on this workspace, `desktop` (GNOME keeps
    /// windows on the others, and minimised ones, mapped), and if so whether
    /// it's maximised or fullscreen. The window may be a frame around its
    /// client.
    fn showing(&self, c: &RustConnection, id: Window, desktop: Option<u32>) -> Option<bool> {
        let mut ids = vec![id];
        if let Some(tree) = c.query_tree(id).ok().and_then(|t| t.reply().ok()) {
            ids.extend(tree.children);
        }
        let a = &self.atoms;
        for client in ids {
            let Some(desk) = property(c, client, a.desktop) else {
                continue;
            };
            let state = property(c, client, a.state).unwrap_or_default();
            let shown = desk
                .first()
                .is_none_or(|&d| d == u32::MAX || Some(d) == desktop)
                && !state.contains(&a.hidden);
            let solid = state.contains(&a.fullscreen)
                || state.contains(&a.max_h) && state.contains(&a.max_v);
            return shown.then_some(solid);
        }
        // Menus, tooltips and the like: no workspace, always shown.
        Some(false)
    }

    /// The wallpaper under the region (monitor coordinates), once it's
    /// read: the first time it's wanted starts its reading.
    fn wallpaper_into(&self, out: &mut [u8], area: (i32, i32, i32, i32)) {
        if let Some(fitted) = self.wallpaper.get(self.size, Instant::now()) {
            lay_wallpaper(&fitted, out, area);
        }
    }
}

/// Lay what window `l` shows of the region `(x, y)`, `w × h` over `out`. A
/// window that can't be read is left out; None when the X server can't be
/// asked at all, and the whole picture is given up.
fn draw_layer(
    c: &RustConnection,
    l: &Layer,
    (x, y, w, h): (i32, i32, i32, i32),
    out: &mut [u8],
) -> Option<()> {
    let (left, top) = (x.max(l.x), y.max(l.y));
    let (right, bottom) = ((x + w).min(l.x + l.w), (y + h).min(l.y + l.h));
    let pix = c.generate_id().ok()?;
    if c.composite_name_window_pixmap(l.id, pix)
        .ok()?
        .check()
        .is_err()
    {
        return Some(());
    }
    let img = c
        .get_image(
            ImageFormat::Z_PIXMAP,
            pix,
            (left - l.x) as i16,
            (top - l.y) as i16,
            (right - left) as u16,
            (bottom - top) as u16,
            !0,
        )
        .ok()
        .and_then(|i| i.reply().ok());
    let _ = c.free_pixmap(pix);
    let Some(img) = img else { return Some(()) };
    let rw = (right - left) as usize;
    for row in 0..(bottom - top) as usize {
        let Some(src) = img.data.get(row * rw * 4..(row + 1) * rw * 4) else {
            break;
        };
        let at = (((top - y) as usize + row) * w as usize + (left - x) as usize) * 4;
        over(&mut out[at..at + rw * 4], src, l.depth == 32);
    }
    Some(())
}

/// Paint the top `rows` rows of the picture, `w` wide, the bar's colour.
fn fill_bar(out: &mut [u8], rows: i32, w: i32, colour: [u8; 3]) {
    for px in out[..(rows * w * 4) as usize].as_chunks_mut::<4>().0 {
        px[..3].copy_from_slice(&colour);
    }
}

/// A CARDINAL or ATOM list property.
fn property(c: &RustConnection, id: Window, name: Atom) -> Option<Vec<u32>> {
    let reply = c
        .get_property(false, id, name, AtomEnum::ANY, 0, PROPERTY_MOST)
        .ok()?
        .reply()
        .ok()?;
    let v: Vec<u32> = reply.value32()?.collect();
    (reply.format == 32).then_some(v)
}

/// Lay one row of a window over the picture (both blue, green, red, alpha;
/// the window's premultiplied when it has alpha).
fn over(dst: &mut [u8], src: &[u8], alpha: bool) {
    for (o, s) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0)
    {
        if alpha {
            let k = 255 - u32::from(s[3]);
            for i in 0..3 {
                o[i] = (u32::from(s[i]) + u32::from(o[i]) * k / 255).min(255) as u8;
            }
        } else {
            o[..3].copy_from_slice(&s[..3]);
        }
        o[3] = 255;
    }
}

/// The top bar's colour: the most common in a row near its bottom, left
/// of centre, clear of its text and of the warning edge along the top
/// (blue, green, red).
fn bar_colour(c: &RustConnection, root: Window, monitor: (i32, i32), bar: i32) -> Option<[u8; 3]> {
    if bar <= monitor.1 {
        return None;
    }
    let img = c
        .get_image(
            ImageFormat::Z_PIXMAP,
            root,
            monitor.0 as i16,
            (bar - BAR_SAMPLE_UP).max(monitor.1) as i16,
            BAR_SAMPLE_W,
            1,
            !0,
        )
        .ok()?
        .reply()
        .ok()?;
    let mut seen: Vec<([u8; 3], u32)> = Vec::new();
    for px in img.data.as_chunks::<4>().0 {
        let p = [px[0], px[1], px[2]];
        match seen.iter_mut().find(|(c, _)| *c == p) {
            Some((_, n)) => *n += 1,
            None => seen.push((p, 1)),
        }
    }
    seen.into_iter().max_by_key(|(_, n)| *n).map(|(p, _)| p)
}

/// [`Frosting::reach`] of Sauron's own cards.
pub fn reach() -> i32 {
    Frosting::SOFT.reach()
}

/// The picture (blue, green, red, opaque) shrunk, blurred and tinted, as
/// frosted glass shows what's behind it.
fn frosted(bgra: &[u8], w: u32, h: u32, how: Frosting) -> Option<tiny_skia::Pixmap> {
    let rgba: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    let full = image::RgbaImage::from_raw(w, h, rgba)?;
    let small = image::imageops::resize(
        &full,
        (w / SHRINK).max(2),
        (h / SHRINK).max(2),
        image::imageops::FilterType::Triangle,
    );
    softened(&small, how)
}

/// A picture already made small, blurred and tinted.
fn softened(small: &image::RgbaImage, how: Frosting) -> Option<tiny_skia::Pixmap> {
    let mut soft = image::imageops::blur(small, how.sigma);
    for p in soft.pixels_mut() {
        let [r, g, b, a] = p.0;
        let [r, g, b] = how.tint([r, g, b].map(f32::from));
        p.0 = [r, g, b, a];
    }
    let mut out = tiny_skia::Pixmap::new(soft.width(), soft.height())?;
    out.data_mut().copy_from_slice(soft.as_raw());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_lay_over_each_other() {
        let mut row = [10, 20, 30, 255, 10, 20, 30, 255];
        // Opaque, then half see-through white (premultiplied).
        over(&mut row[..4], &[1, 2, 3, 0], false);
        over(&mut row[4..], &[128, 128, 128, 128], true);
        assert_eq!(&row[..4], &[1, 2, 3, 255]);
        assert_eq!(&row[4..], &[132, 137, 142, 255]);
    }

    #[test]
    fn the_glass_is_a_third_of_the_size_and_soft() {
        // Half black, half white: blurred, the middle is grey.
        let (w, h) = (90, 30);
        let bgra: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if i % w < w / 2 {
                    [0, 0, 0, 255]
                } else {
                    [255; 4]
                }
            })
            .collect();
        let glass = frosted(&bgra, w, h, Frosting::SOFT).unwrap();
        assert_eq!((glass.width(), glass.height()), (30, 10));
        let mid = glass.pixel(15, 5).unwrap();
        assert!((60..200).contains(&mid.red()), "{mid:?}");
        assert!(glass.pixel(0, 5).unwrap().red() < 40);
    }

    /// White behind the island stays dark enough for its words; what's
    /// dark already hardly changes, and Sauron's own cards stay as bright.
    #[test]
    fn the_island_s_glass_holds_back_white() {
        let grey = |how: Frosting, v: f32| how.tint([v; 3])[0];
        assert!((108..=112).contains(&grey(Frosting::DARK, 255.)));
        assert!((24..=30).contains(&grey(Frosting::DARK, 30.)));
        let steps: Vec<u8> = (0..=255).map(|v| grey(Frosting::DARK, v as f32)).collect();
        assert!(steps.is_sorted(), "brighter never comes out darker");
        assert!((105..=106).contains(&grey(Frosting::SOFT, 100.)));
        assert_eq!(grey(Frosting::SOFT, 255.), 255);
    }

    /// The pill's glass in Settings' preview: from the top middle of the
    /// desk as it shows there, under the pill's window.
    #[test]
    fn the_stage_s_frost_is_what_shows_under_the_pill() {
        // Red on the left, blue on the right; green where the wide stage
        // crops the picture's top away.
        let desk = image::RgbaImage::from_fn(1600, 900, |x, y| {
            image::Rgba(match (x < 800, y < 200) {
                (_, true) => [0, 255, 0, 255],
                (true, _) => [255, 0, 0, 255],
                (false, _) => [0, 0, 255, 255],
            })
        });
        let wide = Frost::on_stage(&desk, (640, 180)).unwrap();
        assert_eq!(wide.area, ((PILL_W - 640) / 2, 0, 640, 131));
        let (w, h) = (wide.picture.width(), wide.picture.height());
        let (left, right) = (
            wide.picture.pixel(2, h / 2).unwrap(),
            wide.picture.pixel(w - 3, h / 2).unwrap(),
        );
        assert!(left.red() > 60 && left.green() < 20 && left.blue() < 20);
        assert!(right.blue() > 60 && right.green() < 20 && right.red() < 20);
        // A tall one shows its top.
        let tall = Frost::on_stage(&desk, (430, 490)).unwrap();
        let top = tall.picture.pixel(tall.picture.width() / 2, 1).unwrap();
        assert!(top.green() > 60 && top.red() < 20, "{top:?}");
        // The narrower stage still lies over the pill's middle.
        assert_eq!(tall.area.0 * 2 + tall.area.2, PILL_W);
        assert!(Frost::on_stage(&image::RgbaImage::new(1, 1), (640, 180)).is_none());
    }

    #[test]
    fn a_change_beyond_the_reach_leaves_the_glass_as_it_was() {
        assert_eq!(reach(), 54);
        for how in [Frosting::SOFT, Frosting::DARK] {
            change_beyond_the_reach(how);
        }
    }

    fn change_beyond_the_reach(how: Frosting) {
        // Two pictures alike up to a column, different from there on.
        let (w, h, from) = (360u32, 90u32, 270);
        let noise = |i: u32, seed: u32| (i.wrapping_mul(2_654_435_761) ^ seed) as u8;
        let picture = |seed| -> Vec<u8> {
            (0..w * h)
                .flat_map(|i| {
                    let v = if i % w >= from { noise(i, seed) } else { 90 };
                    [v, v / 2, 255 - v, 255]
                })
                .collect()
        };
        let (a, b) = (
            frosted(&picture(0), w, h, how).unwrap(),
            frosted(&picture(0x5a5a_5a5a), w, h, how).unwrap(),
        );
        // Stretched back, a pixel short of the reach reads small columns
        // up to this one: they're the same in both.
        let safe = (from as i32 - how.reach()) / SHRINK as i32 + 1;
        let column = |p: &tiny_skia::Pixmap, x: i32| -> Vec<_> {
            (0..p.height()).map(|y| p.pixel(x as u32, y)).collect()
        };
        for x in 0..=safe {
            assert!(column(&a, x) == column(&b, x), "column {x}");
        }
        // And the change does reach past the columns it was in.
        assert!((safe + 1..from as i32 / 3).any(|x| column(&a, x) != column(&b, x)));
    }
}
