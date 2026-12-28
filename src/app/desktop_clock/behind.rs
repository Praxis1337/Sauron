//! What's behind the island's cards, for their frosted glass.
//!
//! A screenshot would show the cards themselves, so the glass couldn't
//! follow what moves behind them. Instead the picture is rebuilt from each
//! window's own contents, which the compositor keeps (Composite's
//! NameWindowPixmap), bottom to top, leaving Sauron's own out. Where no
//! window covers, the wallpaper shows, and the top bar (drawn by GNOME, not a
//! window) is filled with its colour.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{composite::ConnectionExt as _, damage, xproto::*},
    rust_connection::RustConnection,
};

/// The fraction of full size the picture is blurred at: a third, fine
/// enough that the glass never looks blotchy once stretched back.
const SHRINK: u32 = 3;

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
/// How often the wallpaper settings are read again while the glass is in
/// use.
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

/// Lay the wallpaper under the region `(x, y)`, `w × h` (monitor
/// coordinates), each pixel blended from the two by two small ones around
/// it. Past the monitor's right and bottom edges nothing is laid.
fn lay_wallpaper(f: &Fitted, out: &mut [u8], (x, y, w, h): (i32, i32, i32, i32)) {
    let (mw, mh) = (f.size.0 as i32, f.size.1 as i32);
    let [r, g, b] = f.colour;
    let colour = [b, g, r, 255];
    let along = |m: i32, o: i64, size: u32, start: f32, len: f32, small: u32| {
        f.picture
            .as_ref()
            .and_then(|_| sample_at(i64::from(m), (o, size), (start, len), small))
    };
    let (pw, ph) = f.picture.as_ref().map_or((1, 1), |p| p.dimensions());
    let (ox, oy, sw, sh) = f.placed;
    let (left, top, kw, kh) = f.kept_at;
    let cols: Vec<_> = (0..w)
        .map(|c| (x + c).max(0))
        .map(|m| (m < mw).then(|| along(m, ox, sw, left, kw, pw)))
        .collect();
    let stride = pw as usize * 4;
    for row in 0..h {
        let m = (y + row).max(0);
        if m >= mh {
            break;
        }
        let at_row = (row * w * 4) as usize;
        let line = &mut out[at_row..at_row + w as usize * 4];
        let rows = along(m, oy, sh, top, kh, ph).zip(f.picture.as_ref());
        for (px, col) in line.as_chunks_mut::<4>().0.iter_mut().zip(&cols) {
            match (col, rows) {
                (None, _) => {}
                (Some(Some((x0, x1, tx))), Some(((y0, y1, ty), pic))) => {
                    let raw = pic.as_raw();
                    let (r0, r1) = (&raw[y0 * stride..], &raw[y1 * stride..]);
                    let mix = |line: &[u8], c: usize| {
                        u32::from(line[x0 * 4 + c]) * (256 - tx) + u32::from(line[x1 * 4 + c]) * tx
                    };
                    for (c, o) in [2, 1, 0].into_iter().zip(px.iter_mut()) {
                        let v = mix(r0, c) * (256 - ty) + mix(r1, c) * ty;
                        *o = ((v + (1 << 15)) >> 16) as u8;
                    }
                    px[3] = 255;
                }
                // Outside the picture: the background colour.
                (Some(_), _) => *px = colour,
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
    let mut soft = image::imageops::blur(&small, how.sigma);
    for p in soft.pixels_mut() {
        let [r, g, b, a] = p.0;
        let [r, g, b] = how.tint([r, g, b].map(f32::from));
        p.0 = [r, g, b, a];
    }
    let mut out = tiny_skia::Pixmap::new(soft.width(), soft.height())?;
    out.data_mut().copy_from_slice(soft.as_raw());
    Some(out)
}

/// How much memory decoding the wallpaper may take: an 8K photo takes about
/// 100 MiB. A larger one isn't read, and the glass shows the background
/// colour in its place.
const WALLPAPER_DECODE_MOST: u64 = 128 << 20;

/// The desktop's wallpaper, fitted to the monitor as GNOME fits it, kept at
/// a third of the monitor's size: the glass shrinks what's behind it to a
/// third and blurs it anyway. Read on a thread of its own the first time
/// the pointer comes onto the island (or the glass shows it), not before:
/// started there, it's usually in by the time a card opens. Looked at
/// again at most every [`WALLPAPER_RECHECK`] while the glass is in use:
/// read again only when GNOME's settings for it, its file, or the
/// monitor's size, changed. One is kept for the island's whole run, across
/// rebuilds of its windows.
#[derive(Clone, Default)]
pub struct Wallpaper(Arc<Mutex<Kept>>);

#[derive(Default)]
struct Kept {
    /// What it was read from.
    from: Option<DeskFrom>,
    fitted: Option<Arc<Fitted>>,
    /// When the settings were last looked at, and whether a look is under
    /// way.
    looked: Option<Instant>,
    looking: bool,
    /// Counts the pictures read, so the island can tell a new one came.
    version: u64,
}

/// What the wallpaper is read from: GNOME's picture, how it's fitted, the
/// colour around it, and the monitor's size.
#[derive(Clone, Debug, Default, PartialEq)]
struct Source {
    uri: String,
    options: String,
    colour: String,
    size: (u32, u32),
}

impl Source {
    /// The picture's file, when one shows.
    fn path(&self) -> Option<std::path::PathBuf> {
        (self.options != "none")
            .then(|| wallpaper_path(&self.uri))
            .flatten()
    }
}

impl Kept {
    /// Whether one is in for a monitor `size` across.
    fn sized(&self, size: (u32, u32)) -> bool {
        self.from.as_ref().is_some_and(|f| f.source.size == size)
    }
}

/// Reads GNOME's wallpaper settings for a monitor this size: None when they
/// didn't answer.
type ReadSettings = fn((u32, u32)) -> Option<Source>;

impl Wallpaper {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts the pictures read so far: when it moves on, the glass is read
    /// again to show the new one.
    pub fn version(&self) -> u64 {
        self.kept().version
    }

    /// The wallpaper for a monitor `size` across, as last read: None until
    /// one is in for that size. Asks for a look at the settings when the
    /// last one is older than [`WALLPAPER_RECHECK`], or was for another
    /// size.
    fn get(&self, size: (u32, u32), now: Instant) -> Option<Arc<Fitted>> {
        self.get_with(size, now, settings)
    }

    /// Start reading it for a monitor `size` across when none is in (or
    /// being read) for that size; one already in isn't looked at again.
    pub fn ready(&self, size: (u32, u32), now: Instant) {
        self.ready_with(size, now, settings);
    }

    /// [`Wallpaper::ready`], reading the settings with `read`.
    fn ready_with(&self, size: (u32, u32), now: Instant, read: ReadSettings) {
        let sized = self.kept().sized(size);
        if !sized {
            let _ = self.get_with(size, now, read);
        }
    }

    /// [`Wallpaper::get`], reading the settings with `read`.
    fn get_with(&self, size: (u32, u32), now: Instant, read: ReadSettings) -> Option<Arc<Fitted>> {
        let mut k = self.kept();
        let sized = k.sized(size);
        let due = k
            .looked
            .is_none_or(|at| now.saturating_duration_since(at) >= WALLPAPER_RECHECK);
        if (due || !sized) && !k.looking {
            k.looking = true;
            k.looked = Some(now);
            let wall = self.clone();
            let started = std::thread::Builder::new()
                .name("wallpaper".into())
                .spawn(move || wall.look(size, read))
                .is_ok();
            k.looking = started;
        }
        k.fitted.clone().filter(|_| sized)
    }

    /// Read the settings, and the wallpaper again if they, or its file,
    /// changed.
    fn look(&self, size: (u32, u32), read: ReadSettings) {
        // Settings that crash their reading count as none (black), until
        // the next look half a minute on.
        let source = std::panic::catch_unwind(|| read(size)).unwrap_or_else(|_| {
            Some(Source {
                size,
                ..Source::default()
            })
        });
        // Settings that didn't answer: the last picture stays.
        let Some(source) = source else {
            self.kept().looking = false;
            return;
        };
        let from = DeskFrom::of(source);
        let stale = self.kept().from.as_ref() != Some(&from);
        // A picture that crashes its reading shows the colour alone, kept
        // as if read: tried again only once the settings change, not at
        // each read of the glass (each would start a thread to crash).
        let fitted = stale.then(|| {
            std::panic::catch_unwind(|| {
                let s = &from.source;
                fit_wallpaper(&s.uri, &s.options, &s.colour, s.size)
            })
            .unwrap_or_else(|_| Fitted::plain(&from.source.colour, size))
        });
        let mut k = self.kept();
        k.looking = false;
        if let Some(fitted) = fitted {
            k.from = Some(from);
            k.fitted = Some(Arc::new(fitted));
            k.version = k.version.wrapping_add(1);
        }
    }
}

/// GNOME's wallpaper settings, for a monitor `size` across.
fn settings(size: (u32, u32)) -> Option<Source> {
    settings_with(size, super::gsettings)
}

/// [`settings`], running gsettings with `run`. None when one of them
/// stalled: the rest is no settings to keep.
fn settings_with(size: (u32, u32), run: impl Fn(&[&str]) -> super::Ran) -> Option<Source> {
    let answered = std::cell::Cell::new(true);
    let ask = |schema: &str, key: &str| {
        let ran = run(&["get", schema, key]);
        if ran == super::Ran::Stalled {
            answered.set(false);
        }
        ran.ok()
    };
    let get = |key: &str| {
        ask("org.gnome.desktop.background", key)
            .map(|o| o.trim().trim_matches('\'').to_owned())
            .unwrap_or_default()
    };
    let dark =
        ask("org.gnome.desktop.interface", "color-scheme").is_some_and(|o| o.contains("dark"));
    let mut uri = get(if dark {
        "picture-uri-dark"
    } else {
        "picture-uri"
    });
    if uri.is_empty() {
        uri = get("picture-uri");
    }
    let source = Source {
        uri,
        options: get("picture-options"),
        colour: get("primary-color"),
        size,
    };
    answered.get().then_some(source)
}

/// The file a wallpaper setting names: GNOME writes a `file://` address,
/// some of its versions a plain path.
fn wallpaper_path(uri: &str) -> Option<std::path::PathBuf> {
    if uri.starts_with('/') {
        return Some(uri.into());
    }
    super::media::file_path(uri)
}

/// The wallpaper fitted to a monitor as GNOME fits it, kept small: the
/// part of the picture that shows (and a little around it, for the filter)
/// at a third of its size on the monitor, and where it lies. Each glass
/// read samples it at the full-size pixels' own places, so the glass looks
/// as it did when the whole monitor's picture was kept.
pub struct Fitted {
    /// The monitor's size.
    size: (u32, u32),
    /// The background colour, where the picture doesn't cover.
    colour: [u8; 3],
    /// None when only the colour shows.
    picture: Option<image::RgbaImage>,
    /// Where the whole picture lies on the monitor, in full-size pixels:
    /// left, top, width, height.
    placed: (i64, i64, u32, u32),
    /// Where the part kept lies, in full-size pixels (fractions of one).
    kept_at: (f32, f32, f32, f32),
}

impl Fitted {
    /// The background colour alone, with no picture.
    fn plain(colour: &str, size: (u32, u32)) -> Self {
        Self {
            size,
            colour: parse_colour(colour).unwrap_or([0, 0, 0]),
            picture: None,
            placed: (0, 0, 0, 0),
            kept_at: (0., 0., 1., 1.),
        }
    }
}

/// How many small pixels the filter reads on each side (Lanczos3's 3):
/// the part kept reaches that far past what shows, so its edges are made
/// small as they always were.
const FILTER_REACH: f64 = 3.;

/// `uri` read and fitted to a monitor `size` across as GNOME's `options`
/// say, over the background colour; only the part that shows is kept, at
/// a third of its size.
fn fit_wallpaper(uri: &str, options: &str, colour: &str, size: (u32, u32)) -> Fitted {
    let (w, h) = size;
    let plain = Fitted::plain(colour, size);
    if options == "none" {
        return plain;
    }
    let Some(img) = wallpaper_path(uri).and_then(|p| decode_wallpaper(&p)) else {
        return plain;
    };
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    // Sized and placed as GNOME places it (and as the glass always had it).
    let (pw, ph) = (iw as f32, ih as f32);
    let scale = match options {
        "stretched" => None,
        "scaled" => Some((w as f32 / pw).min(h as f32 / ph)),
        "centered" | "wallpaper" => Some(1.),
        _ => Some((w as f32 / pw).max(h as f32 / ph)),
    };
    let (sw, sh) = scale.map_or((w, h), |s| {
        ((pw * s).round() as u32, (ph * s).round() as u32)
    });
    let (sw, sh) = (sw.max(1), sh.max(1));
    let (ox, oy) = (
        (i64::from(w) - i64::from(sw)) / 2,
        (i64::from(h) - i64::from(sh)) / 2,
    );
    let (x0, x1, left, kw) = shown_span(ox, sw, iw, w);
    let (y0, y1, top, kh) = shown_span(oy, sh, ih, h);
    let small = (
        (f64::from(kw) / f64::from(SHRINK)).round().max(1.) as u32,
        (f64::from(kh) / f64::from(SHRINK)).round().max(1.) as u32,
    );
    Fitted {
        picture: Some(shrink_to(
            img,
            (x0, y0, x1 - x0, y1 - y0),
            small,
            plain.colour,
        )),
        placed: (ox, oy, sw, sh),
        kept_at: (left, top, kw, kh),
        ..plain
    }
}

/// Along one side: the picture `size` full-size pixels long placed at `o`
/// on a monitor `monitor` long, from `src` pixels of the file. The file's
/// pixels kept (from, to), and where they lie on the monitor (start,
/// length): those that show, and the filter's reach around them.
fn shown_span(o: i64, size: u32, src: u32, monitor: u32) -> (u32, u32, f32, f32) {
    let per = f64::from(size) / f64::from(src);
    let shows = (
        o.max(0) as f64,
        (o + i64::from(size)).min(i64::from(monitor)) as f64,
    );
    let margin = (FILTER_REACH * f64::from(SHRINK) / per).ceil();
    let (mut from, mut to) = (
        ((shows.0 - o as f64) / per - margin).floor().max(0.) as u32,
        ((shows.1 - o as f64) / per + margin)
            .ceil()
            .min(f64::from(src)) as u32,
    );
    if from >= to {
        (from, to) = (0, src);
    }
    let start = o as f64 + f64::from(from) * per;
    (from, to, start as f32, (f64::from(to - from) * per) as f32)
}

/// What the wallpaper was read from, to tell when it changed: GNOME's
/// settings for it, and the picture's file as it was (when changed, its
/// size).
#[derive(Clone, Debug, PartialEq)]
pub struct DeskFrom {
    source: Source,
    file: Option<(std::time::SystemTime, u64)>,
}

impl DeskFrom {
    fn of(source: Source) -> Self {
        let file = source
            .path()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        Self { source, file }
    }
}

/// What a look at the wallpaper for Settings' preview gave.
#[derive(Clone, Debug)]
pub enum Desk {
    /// Nothing changed since the read it was compared with: no picture
    /// was decoded.
    Same,
    /// Read anew: what from, and the picture cut and made small. None
    /// when there's no picture to show (a plain colour, another desktop).
    Read(DeskFrom, Option<image::RgbaImage>),
    /// GNOME's settings didn't answer, or the picture couldn't be read:
    /// worth another try later.
    Failed,
}

/// GNOME's wallpaper, cut and made small to fill `size`: the desk under the
/// island in Settings' preview. The settings are read each time (cheap);
/// the picture only when they, or its file, differ from `had`. Runs
/// `gsettings` and decodes a picture: not for the window's thread.
pub fn wallpaper_small(size: (u32, u32), had: Option<&DeskFrom>) -> Desk {
    desk_with(size, had, super::gsettings, decode_wallpaper)
}

/// [`wallpaper_small`], running gsettings with `run` and decoding the
/// picture with `decode`.
fn desk_with(
    size: (u32, u32),
    had: Option<&DeskFrom>,
    run: impl Fn(&[&str]) -> super::Ran,
    decode: impl FnOnce(&std::path::Path) -> Option<image::DynamicImage>,
) -> Desk {
    let Some(source) = settings_with(size, run) else {
        return Desk::Failed;
    };
    let path = source.path();
    let under = parse_colour(&source.colour).unwrap_or([0, 0, 0]);
    let from = DeskFrom::of(source);
    if had == Some(&from) {
        return Desk::Same;
    }
    let Some(path) = path else {
        return Desk::Read(from, None);
    };
    let Some(img) = decode(&path) else {
        return Desk::Failed;
    };
    let band = centred_band((img.width(), img.height()), size);
    // Only the band is made small: no full-size copy of the picture.
    Desk::Read(from, Some(shrink_to(img, band, size, under)))
}

/// The widest part of a picture `full` across with the shape of `size`,
/// in its middle: what filling `size` keeps of it. Left, top, width,
/// height.
fn centred_band(full: (u32, u32), size: (u32, u32)) -> (u32, u32, u32, u32) {
    let (fw, fh) = (u64::from(full.0.max(1)), u64::from(full.1.max(1)));
    let (sw, sh) = (u64::from(size.0.max(1)), u64::from(size.1.max(1)));
    let (w, h) = if fw * sh > fh * sw {
        (fh * sw / sh, fh)
    } else {
        (fw, fw * sh / sw)
    };
    let (w, h) = (w.clamp(1, fw), h.clamp(1, fh));
    let at = |whole: u64, part: u64| ((whole - part) / 2) as u32;
    (at(fw, w), at(fh, h), w as u32, h as u32)
}

/// The picture at `path`, decoded within [`WALLPAPER_DECODE_MOST`].
fn decode_wallpaper(path: &std::path::Path) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(WALLPAPER_DECODE_MOST);
    reader.limits(limits);
    reader.decode().ok()
}

/// The part `(x, y, w, h)` of `img` resized to `size`, taking the picture:
/// a photo is resized as it was decoded (red, green, blue), so no
/// full-size copy with alpha is made, and the full-size picture is let go
/// as soon as it's resized. Lanczos keeps it closest to how the glass
/// looked when the full-size picture was kept. A picture with see-through
/// parts is laid over the background colour `under` first, as GNOME shows
/// it (else they'd be black).
fn shrink_to(
    img: image::DynamicImage,
    (x, y, w, h): (u32, u32, u32, u32),
    (sw, sh): (u32, u32),
    under: [u8; 3],
) -> image::RgbaImage {
    use image::imageops::{crop_imm, resize, FilterType::Lanczos3};
    match img {
        image::DynamicImage::ImageRgb8(rgb) => {
            let part = crop_imm(&rgb, x, y, w, h);
            image::DynamicImage::ImageRgb8(resize(&*part, sw, sh, Lanczos3)).into_rgba8()
        }
        other => {
            let see_through = other.color().has_alpha();
            let mut rgba = other.into_rgba8();
            if see_through {
                over_colour(&mut rgba, under);
            }
            resize(&*crop_imm(&rgba, x, y, w, h), sw, sh, Lanczos3)
        }
    }
}

/// Lay `img` over the colour `under`, in place: every pixel comes out
/// opaque.
fn over_colour(img: &mut image::RgbaImage, under: [u8; 3]) {
    for p in img.pixels_mut() {
        let a = u32::from(p.0[3]);
        for (c, u) in p.0.iter_mut().zip(under) {
            *c = ((u32::from(*c) * a + u32::from(u) * (255 - a) + 127) / 255) as u8;
        }
        p.0[3] = 255;
    }
}

/// Where one full-size pixel, `m` along a side, falls on the kept part:
/// the two small pixels around it and how far it is toward the second (of
/// 256). None where the picture doesn't cover (the colour shows).
fn sample_at(
    m: i64,
    (o, size): (i64, u32),
    (start, len): (f32, f32),
    small: u32,
) -> Option<(usize, usize, u32)> {
    if m < o || m >= o + i64::from(size) {
        return None;
    }
    let last = small.saturating_sub(1);
    let f = ((m as f32 + 0.5 - start) * small as f32 / len - 0.5).clamp(0., last as f32);
    let a = f.floor() as u32;
    let toward = ((f - a as f32) * 256.).round() as u32;
    Some((a as usize, (a + 1).min(last) as usize, toward))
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
    fn the_preview_s_wallpaper_is_read_again_only_when_it_changed() {
        use crate::app::desktop_clock::Ran;
        let dir = std::env::temp_dir().join(format!("sauron-desk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wall.png");
        std::fs::write(&file, b"a picture").unwrap();
        let uri = format!("'file://{}'\n", file.display());
        let answers = |uri: &str, options: &str| {
            let (uri, options) = (uri.to_owned(), options.to_owned());
            move |args: &[&str]| match args[2] {
                "picture-uri" | "picture-uri-dark" => Ran::Done(uri.clone()),
                "picture-options" => Ran::Done(options.clone()),
                "primary-color" => Ran::Done("'#102030'\n".into()),
                _ => Ran::Done("'default'\n".into()),
            }
        };
        let decoded = std::cell::Cell::new(0);
        let decode = |_: &std::path::Path| {
            decoded.set(decoded.get() + 1);
            Some(image::DynamicImage::ImageRgb8(image::RgbImage::new(64, 36)))
        };
        let size = (16, 4);
        // The first read decodes it, cut to the preview's shape.
        let Desk::Read(from, Some(small)) = desk_with(size, None, answers(&uri, "'zoom'"), decode)
        else {
            panic!("not read");
        };
        assert_eq!((small.dimensions(), decoded.get()), (size, 1));
        // Looked at again with nothing changed: the settings alone.
        let again = desk_with(size, Some(&from), answers(&uri, "'zoom'"), decode);
        assert!(matches!(again, Desk::Same), "{again:?}");
        assert_eq!(decoded.get(), 1, "decoded again for nothing");
        // Another picture under the same name is read.
        std::fs::write(&file, b"another picture, longer").unwrap();
        let changed = desk_with(size, Some(&from), answers(&uri, "'zoom'"), decode);
        assert!(matches!(changed, Desk::Read(_, Some(_))), "{changed:?}");
        assert_eq!(decoded.get(), 2);
        // No picture set: read, with nothing to show, and nothing decoded.
        let plain = desk_with(size, Some(&from), answers(&uri, "'none'"), decode);
        assert!(matches!(plain, Desk::Read(_, None)), "{plain:?}");
        assert_eq!(decoded.get(), 2);
        // Settings that stall, or a picture that can't be read, are worth
        // another try: never taken for "no wallpaper".
        let stalled = desk_with(size, Some(&from), |_: &[&str]| Ran::Stalled, decode);
        assert!(matches!(stalled, Desk::Failed), "{stalled:?}");
        let unreadable = desk_with(size, None, answers(&uri, "'zoom'"), |_| None);
        assert!(matches!(unreadable, Desk::Failed), "{unreadable:?}");
        // Not GNOME (no such settings): nothing to show, and that's final.
        let elsewhere = desk_with(size, None, |_: &[&str]| Ran::Refused, decode);
        assert!(matches!(elsewhere, Desk::Read(_, None)), "{elsewhere:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_preview_keeps_only_the_middle_band_of_the_wallpaper() {
        // A 16:9 picture for a 5:1 preview: its full width, a band in the
        // middle, before anything is made small.
        assert_eq!(centred_band((3840, 2160), (1600, 320)), (0, 696, 3840, 768));
        // Narrower than the preview's shape: its full height, centred.
        assert_eq!(centred_band((1000, 100), (1600, 320)), (250, 0, 500, 100));
        assert_eq!(centred_band((1, 1), (1600, 320)), (0, 0, 1, 1));
        // The band made small is the preview's size.
        let photo = image::DynamicImage::ImageRgb8(image::RgbImage::new(384, 216));
        let band = centred_band((384, 216), (160, 32));
        assert_eq!(
            shrink_to(photo, band, (160, 32), [0; 3]).dimensions(),
            (160, 32)
        );
    }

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

    /// The whole monitor as the wallpaper shows it: red, green, blue.
    fn shown(f: &Fitted) -> impl Fn(u32, u32) -> [u8; 3] {
        let (w, h) = f.size;
        let mut out = vec![0; (w * h * 4) as usize];
        lay_wallpaper(f, &mut out, (0, 0, w as i32, h as i32));
        move |x, y| {
            let at = ((y * w + x) * 4) as usize;
            [out[at + 2], out[at + 1], out[at]]
        }
    }

    #[test]
    fn wallpaper_fits_as_gnome_does() {
        assert_eq!(parse_colour("#023c88"), Some([2, 60, 136]));
        assert_eq!(parse_colour("023c88"), None);
        // No picture: the background colour.
        let plain = fit_wallpaper("", "zoom", "#102030", (12, 8));
        assert!(plain.picture.is_none());
        assert_eq!(shown(&plain)(7, 5), [16, 32, 48]);
        // A picture three times as wide as tall, red then blue, on a square
        // monitor, over green.
        let dir = std::env::temp_dir().join(format!("sauron-wallpaper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wall.png");
        image::RgbImage::from_fn(60, 20, |x, _| {
            if x < 30 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        })
        .save(&file)
        .unwrap();
        let uri = format!("file://{}", file.display());
        let (red, blue, green) = ([255, 0, 0], [0, 0, 255], [0, 255, 0]);
        let fit = |options| fit_wallpaper(&uri, options, "#00ff00", (30, 30));
        // Zoomed, it fills the monitor: its middle third shows. Only that
        // (and the filter's reach) is kept, at a third of its size.
        let zoom = fit("zoom");
        let at = shown(&zoom);
        assert_eq!((at(2, 15), at(27, 15), at(5, 0)), (red, blue, red));
        assert_eq!(zoom.picture.as_ref().unwrap().dimensions(), (16, 10));
        // Scaled, it fits whole: the colour above and below it.
        let at = shown(&fit("scaled"));
        assert_eq!(
            (at(0, 0), at(2, 15), at(27, 15), at(0, 25)),
            (green, red, blue, green)
        );
        // Stretched, it fills it all; with none, only the colour shows.
        let at = shown(&fit("stretched"));
        assert_eq!((at(2, 2), at(27, 27)), (red, blue));
        assert_eq!(shown(&fit("none"))(2, 2), green);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_see_through_wallpaper_shows_the_colour_through_it() {
        // Left half clear, right half half see-through red, over blue.
        let dir = std::env::temp_dir().join(format!("sauron-clear-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("clear.png");
        image::RgbaImage::from_fn(60, 60, |x, _| {
            image::Rgba(if x < 30 { [0; 4] } else { [255, 0, 0, 128] })
        })
        .save(&file)
        .unwrap();
        let uri = format!("file://{}", file.display());
        let fitted = fit_wallpaper(&uri, "zoom", "#0000ff", (60, 60));
        std::fs::remove_dir_all(dir).unwrap();
        let at = shown(&fitted);
        assert_eq!(at(5, 30), [0, 0, 255], "the colour, not black");
        assert_eq!(at(55, 30), [128, 0, 127], "half red, half blue");
    }

    #[test]
    fn the_small_wallpaper_is_read_at_each_full_size_pixel() {
        // Two small pixels standing for six full-size columns, three rows.
        let fitted = |placed, kept_at| Fitted {
            size: (6, 3),
            colour: [0, 0, 99],
            picture: Some(image::RgbaImage::from_fn(2, 1, |x, _| {
                image::Rgba([if x == 0 { 10 } else { 250 }, 0, 0, 255])
            })),
            placed,
            kept_at,
        };
        let f = fitted((0, 0, 6, 3), (0., 0., 6., 3.));
        let at = shown(&f);
        let reds: Vec<u8> = (0..6).map(|x| at(x, 1)[0]).collect();
        // Each small pixel's middle is its own; between, they blend.
        assert_eq!((reds[0], reds[1], reds[4], reds[5]), (10, 10, 250, 250));
        assert!(
            reds[1] < reds[2] && reds[2] < reds[3] && reds[3] < reds[4],
            "{reds:?}"
        );
        // Where the picture doesn't cover, the colour; past the monitor's
        // edge, nothing is laid.
        let half = fitted((0, 0, 3, 3), (0., 0., 3., 3.));
        assert_eq!(shown(&half)(4, 1), [0, 0, 99]);
        let mut out = vec![7; 3 * 4];
        lay_wallpaper(&f, &mut out, (5, 0, 3, 1));
        assert_eq!(&out[..4], &[0, 0, 250, 255]);
        assert_eq!(&out[4..], &[7; 8]);
    }

    #[test]
    fn only_what_shows_of_the_picture_is_kept() {
        // A picture placed from -30 to 60 on a monitor 30 long, from 60 of
        // the file's pixels (1.5 a pixel): the file's 20 to 40 show, and
        // 6 more each side for the filter, at their place.
        assert_eq!(shown_span(-30, 90, 60, 30), (14, 46, -9., 48.));
        // All of it shows: all of it is kept.
        assert_eq!(shown_span(10, 10, 20, 30), (0, 20, 10., 10.));
    }

    /// Settings with no picture: the colour alone, read at once.
    fn plain(size: (u32, u32)) -> Option<Source> {
        Some(Source {
            options: "zoom".into(),
            colour: "#102030".into(),
            size,
            ..Default::default()
        })
    }

    /// Wait (a few seconds at most) for the wallpaper's look to end.
    fn settled(wall: &Wallpaper) {
        let until = Instant::now() + Duration::from_secs(5);
        while wall.kept().looking {
            assert!(Instant::now() < until, "the look never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_wallpaper_is_read_when_first_wanted_and_kept() {
        let wall = Wallpaper::default();
        assert_eq!(wall.version(), 0, "nothing read before it's wanted");
        let t = Instant::now();
        // The first time it's wanted: read on its own thread.
        assert!(wall.get_with((30, 30), t, plain).is_none());
        settled(&wall);
        assert_eq!(wall.version(), 1);
        let fitted = wall.get_with((30, 30), t, plain).unwrap();
        assert_eq!(fitted.size, (30, 30));
        // Wanted again soon: not looked at again.
        assert!(!wall.kept().looking);
        // A copy (the island's windows rebuilt) shares it.
        assert!(wall.clone().get_with((30, 30), t, plain).is_some());
        // Another monitor size: none until it's read for that size.
        assert!(wall.get_with((60, 30), t, plain).is_none());
        settled(&wall);
        assert_eq!(wall.version(), 2);
        assert_eq!(wall.get_with((60, 30), t, plain).unwrap().size, (60, 30));
        // Half a minute on, the settings are looked at again: unchanged,
        // it isn't read again.
        let later = t + WALLPAPER_RECHECK;
        assert!(wall.get_with((60, 30), later, plain).is_some());
        settled(&wall);
        assert_eq!(wall.version(), 2);
        assert_eq!(wall.kept().looked, Some(later));
    }

    #[test]
    fn the_pointer_on_the_island_starts_the_read_once() {
        let wall = Wallpaper::default();
        let t = Instant::now();
        // Nothing in: the read starts, ahead of the glass wanting it.
        wall.ready_with((30, 30), t, plain);
        assert_eq!(wall.kept().looked, Some(t));
        settled(&wall);
        assert_eq!(wall.version(), 1);
        // In for this size: not looked at again, even once a look is due
        // (only the glass in use looks again).
        let later = t + WALLPAPER_RECHECK;
        wall.ready_with((30, 30), later, plain);
        assert_eq!(wall.kept().looked, Some(t));
        // Another monitor size: read for it.
        wall.ready_with((60, 30), later, plain);
        settled(&wall);
        assert_eq!(wall.version(), 2);
        assert!(wall.get_with((60, 30), later, plain).is_some());
    }

    /// Settings whose reading crashes.
    fn crashes(_: (u32, u32)) -> Option<Source> {
        panic!("the settings can't be read")
    }

    #[test]
    fn a_crashed_read_is_kept_and_not_tried_at_each_glass() {
        let wall = Wallpaper::default();
        let t = Instant::now();
        assert!(wall.get_with((30, 30), t, crashes).is_none());
        settled(&wall);
        // Kept as read (no picture), so the next reads of the glass don't
        // start one thread after another to crash again.
        let fitted = wall.get_with((30, 30), t, crashes).unwrap();
        assert!(fitted.picture.is_none());
        assert!(!wall.kept().looking);
        assert_eq!(wall.version(), 1);
    }

    /// GNOME's settings naming the picture `file`.
    fn picture_at(size: (u32, u32), file: &str) -> Option<Source> {
        plain(size).map(|s| Source {
            uri: std::env::temp_dir()
                .join(format!("sauron-{file}-{}.png", std::process::id()))
                .display()
                .to_string(),
            ..s
        })
    }

    /// Save a picture of one colour where [`picture_at`] says.
    fn save_picture(file: &str, side: u32, colour: [u8; 3]) -> std::path::PathBuf {
        let path = picture_at((1, 1), file).unwrap().path().unwrap();
        let picture = image::RgbImage::from_pixel(side, side, image::Rgb(colour));
        picture.save(&path).unwrap();
        path
    }

    #[test]
    fn another_picture_saved_over_the_wallpaper_s_file_is_read() {
        let (size, t) = ((30, 30), Instant::now());
        let read = |size| picture_at(size, "wall-again");
        let wall = Wallpaper::default();
        let look = |at| {
            wall.get_with(size, at, read);
            settled(&wall);
            shown(&wall.get_with(size, at, read).unwrap())(15, 15)
        };
        save_picture("wall-again", 60, [255, 0, 0]);
        assert_eq!(look(t), [255, 0, 0]);
        let file = save_picture("wall-again", 90, [0, 0, 255]);
        assert_eq!(look(t + WALLPAPER_RECHECK), [0, 0, 255]);
        // The same file: not read again.
        assert_eq!(look(t + 2 * WALLPAPER_RECHECK), [0, 0, 255]);
        assert_eq!(wall.version(), 2);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn settings_that_do_not_answer_keep_the_last_wallpaper() {
        use crate::app::desktop_clock::Ran;
        let stalls = |size| settings_with(size, |_: &[&str]| Ran::Stalled);
        let (size, t) = ((30, 30), Instant::now());
        let wall = Wallpaper::default();
        wall.get_with(size, t, plain);
        settled(&wall);
        let later = t + WALLPAPER_RECHECK;
        wall.get_with(size, later, stalls);
        settled(&wall);
        let kept = wall.get_with(size, later, stalls).unwrap();
        assert_eq!(shown(&kept)(15, 15), [16, 32, 48]);
        assert_eq!(wall.version(), 1);
        // None in yet: nothing is made up, and the next look reads it.
        let wall = Wallpaper::default();
        wall.get_with(size, t, stalls);
        settled(&wall);
        assert!(wall.get_with(size, t, plain).is_none());
        settled(&wall);
        assert!(wall.get_with(size, t, plain).is_some());
    }

    /// Some versions of GNOME's portal write a plain path, no `file://`.
    #[test]
    fn a_wallpaper_set_as_a_plain_path_shows() {
        let file = save_picture("wall-100%25", 60, [255, 0, 0]);
        let fitted = fit_wallpaper(file.to_str().unwrap(), "zoom", "#102030", (30, 30));
        std::fs::remove_file(file).unwrap();
        assert_eq!(shown(&fitted)(15, 15), [255, 0, 0]);
    }
}
