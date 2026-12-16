//! What's behind the island's cards, for their frosted glass.
//!
//! A screenshot would show the cards themselves, so the glass couldn't
//! follow what moves behind them. Instead the picture is rebuilt from each
//! window's own contents, which the compositor keeps (Composite's
//! NameWindowPixmap), bottom to top, leaving Sauron's own out. Where no
//! window covers, the wallpaper shows, and the top bar (drawn by GNOME, not a
//! window) is filled with its colour.
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use x11rb::{
    connection::Connection,
    protocol::{composite::ConnectionExt as _, damage, xproto::*},
    rust_connection::RustConnection,
};

/// The fraction of full size the picture is blurred at: a third, fine
/// enough that the glass never looks blotchy once stretched back.
const SHRINK: u32 = 3;
/// The blur, at that size (about 15 px at full size).
const SIGMA: f32 = 5.;
/// How much richer and brighter the frosted picture is made.
const SATURATE: f32 = 1.35;
const BRIGHTEN: f32 = 1.06;
/// A region narrower or shorter than this isn't frosted.
const SMALLEST: i32 = 12;
/// How many values of a window property are read.
const PROPERTY_MOST: u32 = 64;
/// The top bar's colour is read from a row this far above its bottom, this
/// wide.
const BAR_SAMPLE_UP: i32 = 3;
const BAR_SAMPLE_W: u16 = 240;
/// How often the wallpaper settings are read again.
const WALLPAPER_RECHECK: Duration = Duration::from_secs(30);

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

pub struct Behind {
    atoms: Atoms,
    wallpaper: Arc<Mutex<Wallpaper>>,
    /// The windows the glass shows, each watched for changes (Damage):
    /// the glass is read again only when one of them changes.
    watched: Vec<(Window, damage::Damage)>,
    can_watch: bool,
}

impl Behind {
    /// For the monitor at `(x, y)`, `w × h`.
    pub fn new(c: &RustConnection, monitor: (i32, i32, i32, i32)) -> Option<Self> {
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
        let wallpaper = Arc::new(Mutex::new(Wallpaper {
            size: (monitor.2.max(1) as u32, monitor.3.max(1) as u32),
            ..Default::default()
        }));
        let weak = Arc::downgrade(&wallpaper);
        std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || watch_wallpaper(weak))
            .ok()?;
        let can_watch = damage::query_version(c, 1, 1)
            .ok()
            .and_then(|v| v.reply().ok())
            .is_some();
        Some(Self {
            atoms,
            wallpaper,
            watched: Vec::new(),
            can_watch,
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
            let made = damage::create(c, id, w, damage::ReportLevel::NON_EMPTY)
                .ok()
                .is_some_and(|k| k.check().is_ok());
            if made {
                self.watched.push((w, id));
            }
        }
        // What changed so far is seen: tell us about the next change.
        for &(_, d) in &self.watched {
            let _ = damage::subtract(c, d, x11rb::NONE, x11rb::NONE).map(|k| k.check());
        }
    }

    /// Stop watching: the glass is closed.
    pub fn stop(&mut self, c: &RustConnection) {
        self.watch(c, &[]);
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
        frosted(&out, w as u32, h as u32)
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

    /// The wallpaper under the region (monitor coordinates), if it's read.
    fn wallpaper_into(&self, out: &mut [u8], (x, y, w, h): (i32, i32, i32, i32)) {
        let Some(img) = self.wallpaper.lock().ok().and_then(|w| w.fitted.clone()) else {
            return;
        };
        for row in 0..h {
            for col in 0..w {
                let (sx, sy) = ((x + col).max(0) as u32, (y + row).max(0) as u32);
                if let Some(p) = img.get_pixel_checked(sx, sy) {
                    let at = ((row * w + col) * 4) as usize;
                    // Stored as the screen stores it: blue, green, red.
                    out[at..at + 4].copy_from_slice(&[p[2], p[1], p[0], 255]);
                }
            }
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

/// The picture (blue, green, red, opaque) shrunk, blurred and a little
/// richer and brighter, as frosted glass shows what's behind it.
fn frosted(bgra: &[u8], w: u32, h: u32) -> Option<tiny_skia::Pixmap> {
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
    let mut soft = image::imageops::blur(&small, SIGMA);
    for p in soft.pixels_mut() {
        let [r, g, b, _] = p.0.map(f32::from);
        let grey = 0.299 * r + 0.587 * g + 0.114 * b;
        for (c, v) in p.0.iter_mut().zip([r, g, b]) {
            *c = ((grey + (v - grey) * SATURATE) * BRIGHTEN).clamp(0., 255.) as u8;
        }
    }
    let mut out = tiny_skia::Pixmap::new(soft.width(), soft.height())?;
    out.data_mut().copy_from_slice(soft.as_raw());
    Some(out)
}

/// The desktop's wallpaper, fitted to the monitor as GNOME fits it. Read on
/// its own thread, and again when the settings change.
#[derive(Default)]
struct Wallpaper {
    size: (u32, u32),
    /// What it was read from: the picture, how it's fitted, the colour.
    from: Option<(String, String, String)>,
    fitted: Option<Arc<image::RgbaImage>>,
}

fn watch_wallpaper(shared: Weak<Mutex<Wallpaper>>) {
    loop {
        let Some(wall) = shared.upgrade() else { return };
        let get = |key: &str| {
            super::gsettings(&["get", "org.gnome.desktop.background", key])
                .ok()
                .map(|o| o.trim().trim_matches('\'').to_owned())
                .unwrap_or_default()
        };
        let dark = super::gsettings(&["get", "org.gnome.desktop.interface", "color-scheme"])
            .ok()
            .is_some_and(|o| o.contains("dark"));
        let mut uri = get(if dark {
            "picture-uri-dark"
        } else {
            "picture-uri"
        });
        if uri.is_empty() {
            uri = get("picture-uri");
        }
        let from = (uri, get("picture-options"), get("primary-color"));
        let size = wall.lock().map(|w| w.size).unwrap_or((1, 1));
        let stale = wall.lock().is_ok_and(|w| w.from.as_ref() != Some(&from));
        if stale {
            let fitted = fit_wallpaper(&from.0, &from.1, &from.2, size);
            if let Ok(mut w) = wall.lock() {
                w.from = Some(from);
                w.fitted = Some(Arc::new(fitted));
            }
        }
        drop(wall);
        std::thread::sleep(WALLPAPER_RECHECK);
    }
}

/// `uri` read and fitted to `size` as GNOME's `options` say, over the
/// background colour.
fn fit_wallpaper(uri: &str, options: &str, colour: &str, (w, h): (u32, u32)) -> image::RgbaImage {
    use image::imageops::{self, FilterType};
    let base = parse_colour(colour).unwrap_or([0, 0, 0]);
    let mut out = image::RgbaImage::from_pixel(w, h, image::Rgba([base[0], base[1], base[2], 255]));
    if options == "none" {
        return out;
    }
    let Some(img) = super::media::file_path(uri).and_then(|p| {
        image::ImageReader::open(p)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()
    }) else {
        return out;
    };
    let img = img.to_rgba8();
    let (iw, ih) = (img.width().max(1) as f32, img.height().max(1) as f32);
    let scale = match options {
        "stretched" => {
            return imageops::resize(&img, w, h, FilterType::Triangle);
        }
        "scaled" => (w as f32 / iw).min(h as f32 / ih),
        "centered" | "wallpaper" => 1.,
        _ => (w as f32 / iw).max(h as f32 / ih),
    };
    let (sw, sh) = ((iw * scale).round() as u32, (ih * scale).round() as u32);
    let scaled = imageops::resize(&img, sw.max(1), sh.max(1), FilterType::Triangle);
    let (ox, oy) = (
        (i64::from(w) - i64::from(sw)) / 2,
        (i64::from(h) - i64::from(sh)) / 2,
    );
    imageops::overlay(&mut out, &scaled, ox, oy);
    out
}

/// `#rrggbb` to its three parts.
fn parse_colour(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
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
        let glass = frosted(&bgra, w, h).unwrap();
        assert_eq!((glass.width(), glass.height()), (30, 10));
        let mid = glass.pixel(15, 5).unwrap();
        assert!((60..200).contains(&mid.red()), "{mid:?}");
        assert!(glass.pixel(0, 5).unwrap().red() < 40);
    }

    #[test]
    fn wallpaper_fits_as_gnome_does() {
        assert_eq!(parse_colour("#023c88"), Some([2, 60, 136]));
        assert_eq!(parse_colour("023c88"), None);
        // No picture: the background colour.
        let plain = fit_wallpaper("", "zoom", "#102030", (4, 3));
        assert_eq!(plain.get_pixel(2, 1).0, [16, 32, 48, 255]);
    }
}
