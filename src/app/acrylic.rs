//! Acrylic glass: the desktop behind Sauron's window, frosted, for the
//! window's background.
//!
//! GNOME doesn't blur behind ordinary windows, so the picture is built here,
//! the way the island builds its own (`desktop_clock::behind`): from the
//! contents of the windows below Sauron's, which the compositor keeps, and
//! the wallpaper. Windows above Sauron's never show in it.
//!
//! The whole monitor behind the window is frosted at once and kept: moving
//! the window only cuts a new piece out of it, so the glass keeps up with a
//! drag. The monitor is frosted again only when something behind the
//! window changes. It runs on its own thread with its own X connection.
use super::{desktop_clock::behind::Behind, Msg};
use iced::futures::{channel::mpsc, Stream};
use iced::widget::image::Handle;
use std::time::{Duration, Instant};
use x11rb::{
    connection::Connection,
    protocol::{damage, randr::ConnectionExt as _, xproto::*, Event},
    rust_connection::RustConnection,
};

/// Fastest full refresh for changes behind the window (a terminal
/// scrolling, a video): the glass is soft, so three a second reads as live.
const STILL: Duration = Duration::from_millis(350);
/// While the window is being dragged, the full refresh waits until it has
/// rested this long, so the drag never stalls behind one.
const REST: Duration = Duration::from_millis(150);
/// Look again this often anyway, for what sends no event (the wallpaper).
const ANYWAY: Duration = Duration::from_secs(3);
/// How far the blur reaches: a change this close to the window shows in it.
const REACH: i32 = 40;

type Rect = (i32, i32, i32, i32);

/// The glass for the window: its piece of the frosted desktop, and how
/// bright (`luma`, 0 black to 1 white) and how busy (`spread`, how much the
/// brightness varies) it is, for the tint over it.
#[derive(Clone, Debug)]
pub struct Glass {
    pub image: Handle,
    pub luma: f32,
    pub spread: f32,
}

/// Frosted pictures of what's behind the window with this X id, while the
/// subscription lives.
pub fn watch(window: u32) -> iced::Subscription<Msg> {
    iced::Subscription::run_with(window, |&window| frames(window))
}

fn frames(window: u32) -> impl Stream<Item = Msg> {
    let (tx, rx) = mpsc::channel(1);
    let _ = std::thread::Builder::new()
        .name("acrylic".into())
        .spawn(move || run(window, tx));
    rx
}

/// The frosted monitor, kept between moves.
struct Shot {
    monitor: Rect,
    image: image::RgbaImage,
}

/// The worker: ends when the subscription is dropped (glass turned off).
fn run(window: u32, mut tx: mpsc::Sender<Msg>) {
    use std::os::fd::AsRawFd;
    let Ok((c, screen)) = x11rb::connect(None) else {
        return;
    };
    let Some(root) = c.setup().roots.get(screen).map(|s| s.root) else {
        return;
    };
    let Some(top) = toplevel(&c, root, window) else {
        return;
    };
    // Every window on the desktop moving, appearing or going (Sauron's own
    // among them), and the desktop's own changes: workspaces, stacking, the
    // work area.
    let mask = EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;
    if c.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask))
        .ok()
        .and_then(|k| k.check().ok())
        .is_none()
    {
        return;
    }
    let atom = |name: &[u8]| {
        c.intern_atom(false, name)
            .ok()
            .and_then(|k| k.reply().ok())
            .map(|r| r.atom)
    };
    let workarea = atom(b"_NET_WORKAREA");
    let watched: Vec<Atom> = [
        workarea,
        atom(b"_NET_CLIENT_LIST_STACKING"),
        atom(b"_NET_CURRENT_DESKTOP"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let fd = c.stream().as_raw_fd();
    let mut behind: Option<(Rect, Behind)> = None;
    let mut shot: Option<Shot> = None;
    let mut area = place(&c, root, window);
    let mut stale = true;
    let mut cut = true;
    let mut last_frost = Instant::now() - ANYWAY;
    let mut moved_at = Instant::now() - REST;
    let mut light = None;
    loop {
        if tx.is_closed() {
            if let Some((_, b)) = behind.as_mut() {
                b.stop(&c);
            }
            return;
        }
        // Gather what happened since the last look.
        loop {
            match c.poll_for_event() {
                Ok(Some(Event::ConfigureNotify(e))) if e.window == top => {
                    let now = place(&c, root, window);
                    if now.map(|a| (a.2, a.3)) != area.map(|a| (a.2, a.3)) {
                        // A new size: the piece changes shape, not only place.
                        stale |= shot.is_none();
                    }
                    if now != area {
                        area = now;
                        moved_at = Instant::now();
                        cut = true;
                    }
                }
                Ok(Some(Event::DamageNotify(e))) => {
                    let hit = area.is_some_and(|a| {
                        let x = i32::from(e.geometry.x) + i32::from(e.area.x);
                        let y = i32::from(e.geometry.y) + i32::from(e.area.y);
                        meets(
                            (x, y, i32::from(e.area.width), i32::from(e.area.height)),
                            grow(a, REACH),
                        )
                    });
                    if hit {
                        stale = true;
                    } else {
                        // Not behind the window: seen, so the next change
                        // to that window is told too.
                        let _ = damage::subtract(&c, e.damage, x11rb::NONE, x11rb::NONE);
                    }
                }
                Ok(Some(Event::PropertyNotify(e))) if watched.contains(&e.atom) => stale = true,
                Ok(Some(
                    Event::ConfigureNotify(_)
                    | Event::MapNotify(_)
                    | Event::UnmapNotify(_)
                    | Event::DestroyNotify(_)
                    | Event::RandrScreenChangeNotify(_),
                )) => stale = true,
                // A window behind went away mid-read: read again.
                Ok(Some(Event::Error(_))) => stale = true,
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => return,
            }
        }
        if last_frost.elapsed() >= ANYWAY {
            stale = true;
        }
        // Hidden in the background: nothing to show until it's back.
        let Some(here) = area else {
            wait(fd, ANYWAY);
            area = place(&c, root, window);
            // Back on screen: a fresh look, and its piece.
            stale |= area.is_some();
            cut |= area.is_some();
            continue;
        };
        // The window went to another monitor: that one's picture.
        if shot
            .as_ref()
            .is_some_and(|s| !inside(centre(here), s.monitor))
        {
            shot = None;
        }
        let first = shot.is_none();
        let resting = moved_at.elapsed() >= REST;
        if stale && (first || (last_frost.elapsed() >= STILL && resting)) {
            stale = false;
            last_frost = Instant::now();
            if let Some(s) = frost(&c, root, top, here, workarea, &mut behind) {
                shot = Some(s);
                cut = true;
            }
        }
        if cut {
            if let Some(s) = shot.as_ref() {
                let (image, luma, spread) = piece(&s.image, s.monitor, here);
                // Brightness eases, so the tint doesn't flicker as the window
                // crosses busy parts of the desktop.
                let (l, d) = light.map_or((luma, spread), |(l, d): (f32, f32)| {
                    (l + (luma - l) * 0.35, d + (spread - d) * 0.35)
                });
                light = Some((l, d));
                let glass = Glass {
                    image: Handle::from_rgba(image.width(), image.height(), image.into_raw()),
                    luma: l,
                    spread: d,
                };
                match tx.try_send(Msg::Acrylic(Some(glass))) {
                    Ok(()) => cut = false,
                    Err(e) if e.is_disconnected() => return,
                    // The window hasn't drawn the last one yet: soon again.
                    Err(_) => {}
                }
            }
        }
        // Sleep until X has news, or until something waiting is due.
        let due = if cut {
            Duration::from_millis(4)
        } else if stale {
            let since = last_frost.elapsed().min(STILL);
            (STILL - since).max(REST.saturating_sub(moved_at.elapsed()))
        } else {
            ANYWAY.saturating_sub(last_frost.elapsed())
        };
        wait(fd, due.max(Duration::from_millis(1)));
    }
}

/// Wait up to `most` for the X connection to have something to read.
fn wait(fd: std::os::fd::RawFd, most: Duration) {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = most.as_millis().min(i32::MAX as u128) as i32;
    // SAFETY: one valid pollfd, for the length given.
    unsafe {
        libc::poll(&mut poll, 1, ms);
    }
}

/// The monitor under the window, frosted whole, without Sauron's window and
/// what's above it.
fn frost(
    c: &RustConnection,
    root: Window,
    top: Window,
    here: Rect,
    workarea: Option<Atom>,
    behind: &mut Option<(Rect, Behind)>,
) -> Option<Shot> {
    let monitor = monitor_of(c, root, here)?;
    if behind.as_ref().is_none_or(|(m, _)| *m != monitor) {
        *behind = Behind::new(c, monitor).map(|b| (monitor, b));
    }
    let (_, b) = behind.as_mut()?;
    let bar = monitor.1 + top_bar(c, root, workarea, monitor);
    let skip = at_or_above(c, root, top)?;
    let glass = b.frost(c, root, &skip, monitor, bar, (monitor.0, monitor.1))?;
    let (w, h) = (glass.width(), glass.height());
    let image = image::RgbaImage::from_raw(w, h, glass.take())?;
    Some(Shot { monitor, image })
}

/// The window's piece of the frosted monitor, read between its pixels so
/// the glass slides smoothly rather than in steps, with how bright and how
/// busy it is. Where the window hangs off the monitor, the edge carries on.
fn piece(
    image: &image::RgbaImage,
    monitor: Rect,
    (x, y, w, h): Rect,
) -> (image::RgbaImage, f32, f32) {
    let (iw, ih) = (image.width().max(1), image.height().max(1));
    let sx = iw as f32 / monitor.2.max(1) as f32;
    let sy = ih as f32 / monitor.3.max(1) as f32;
    let (pw, ph) = (
        ((w as f32 * sx).round() as u32).max(1),
        ((h as f32 * sy).round() as u32).max(1),
    );
    let (ox, oy) = ((x - monitor.0) as f32 * sx, (y - monitor.1) as f32 * sy);
    let raw = image.as_raw();
    let at = |px: i64, py: i64| -> [f32; 4] {
        let px = px.clamp(0, i64::from(iw) - 1) as usize;
        let py = py.clamp(0, i64::from(ih) - 1) as usize;
        let i = (py * iw as usize + px) * 4;
        [
            f32::from(raw[i]),
            f32::from(raw[i + 1]),
            f32::from(raw[i + 2]),
            f32::from(raw[i + 3]),
        ]
    };
    let mut out = image::RgbaImage::new(pw, ph);
    let (mut sum, mut sum2, mut n) = (0f32, 0f32, 0f32);
    for ty in 0..ph {
        let fy = oy + ty as f32;
        let (y0, wy) = (fy.floor(), fy - fy.floor());
        for tx in 0..pw {
            let fx = ox + tx as f32;
            let (x0, wx) = (fx.floor(), fx - fx.floor());
            let (x0, y0i) = (x0 as i64, y0 as i64);
            let (a, b) = (at(x0, y0i), at(x0 + 1, y0i));
            let (c, d) = (at(x0, y0i + 1), at(x0 + 1, y0i + 1));
            let mut px = [0u8; 4];
            for k in 0..4 {
                let top = a[k] + (b[k] - a[k]) * wx;
                let bottom = c[k] + (d[k] - c[k]) * wx;
                px[k] = (top + (bottom - top) * wy).round().clamp(0., 255.) as u8;
            }
            if tx % 3 == 0 && ty % 3 == 0 {
                let l = (0.2126 * f32::from(px[0])
                    + 0.7152 * f32::from(px[1])
                    + 0.0722 * f32::from(px[2]))
                    / 255.;
                sum += l;
                sum2 += l * l;
                n += 1.;
            }
            out.put_pixel(tx, ty, image::Rgba(px));
        }
    }
    let luma = if n > 0. { sum / n } else { 0.5 };
    let spread = if n > 0. {
        (sum2 / n - luma * luma).max(0.).sqrt()
    } else {
        0.
    };
    (out, luma, spread)
}

fn grow((x, y, w, h): Rect, by: i32) -> Rect {
    (x - by, y - by, w + 2 * by, h + 2 * by)
}

fn meets(a: Rect, b: Rect) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn centre((x, y, w, h): Rect) -> (i32, i32) {
    (x + w / 2, y + h / 2)
}

fn inside((x, y): (i32, i32), (mx, my, mw, mh): Rect) -> bool {
    x >= mx && x < mx + mw && y >= my && y < my + mh
}

/// The window Sauron's sits in among the desktop's own (its frame, if the
/// window manager gave it one).
fn toplevel(c: &RustConnection, root: Window, mut w: Window) -> Option<Window> {
    loop {
        let parent = c.query_tree(w).ok()?.reply().ok()?.parent;
        if parent == root || parent == x11rb::NONE {
            return Some(w);
        }
        w = parent;
    }
}

/// Where the window's contents are on screen (root coordinates), or `None`
/// while it's hidden.
fn place(c: &RustConnection, root: Window, window: Window) -> Option<(i32, i32, i32, i32)> {
    let attrs = c.get_window_attributes(window).ok()?;
    let geometry = c.get_geometry(window).ok()?;
    let at = c.translate_coordinates(window, root, 0, 0).ok()?;
    if attrs.reply().ok()?.map_state != MapState::VIEWABLE {
        return None;
    }
    let g = geometry.reply().ok()?;
    let at = at.reply().ok()?;
    Some((
        i32::from(at.dst_x),
        i32::from(at.dst_y),
        i32::from(g.width),
        i32::from(g.height),
    ))
}

/// The monitor under the middle of the window, else the first.
fn monitor_of(
    c: &RustConnection,
    root: Window,
    (x, y, w, h): (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let monitors = c
        .randr_get_monitors(root, true)
        .ok()?
        .reply()
        .ok()?
        .monitors;
    let (cx, cy) = (x + w / 2, y + h / 2);
    let rect = |m: &x11rb::protocol::randr::MonitorInfo| {
        (
            i32::from(m.x),
            i32::from(m.y),
            i32::from(m.width),
            i32::from(m.height),
        )
    };
    monitors
        .iter()
        .map(rect)
        .find(|&(mx, my, mw, mh)| cx >= mx && cx < mx + mw && cy >= my && cy < my + mh)
        .or_else(|| monitors.first().map(rect))
}

/// How tall GNOME's top bar is on that monitor (0 if it can't be told), as
/// the island reads it.
fn top_bar(
    c: &RustConnection,
    root: Window,
    workarea: Option<Atom>,
    monitor: (i32, i32, i32, i32),
) -> i32 {
    let Some(atom) = workarea else { return 0 };
    let top = c
        .get_property(false, root, atom, AtomEnum::CARDINAL, 0, 4)
        .ok()
        .and_then(|k| k.reply().ok())
        .and_then(|r| r.value32().and_then(|mut v| v.nth(1)))
        .map_or(0, |t| t as i32 - monitor.1);
    if (24..=56).contains(&top) {
        top
    } else {
        0
    }
}

/// Sauron's window and everything stacked above it: none of it is behind.
fn at_or_above(c: &RustConnection, root: Window, top: Window) -> Option<Vec<Window>> {
    let children = c.query_tree(root).ok()?.reply().ok()?.children;
    Some(match children.iter().position(|&w| w == top) {
        Some(i) => children[i..].to_vec(),
        None => vec![top],
    })
}

/// The acrylic's fine grain: light and dark specks at a few percent, drawn
/// pixel for pixel over the tint. It also hides the blur's banding.
pub fn grain() -> Handle {
    static GRAIN: std::sync::OnceLock<Handle> = std::sync::OnceLock::new();
    GRAIN
        .get_or_init(|| {
            let (w, h) = GRAIN_SIZE;
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            let mut seed = GRAIN_SEED;
            for _ in 0..w * h {
                let (light, a) = speck(&mut seed);
                let v = if light { 255 } else { 0 };
                px.extend_from_slice(&[v, v, v, a]);
            }
            Handle::from_rgba(w, h, px)
        })
        .clone()
}

/// The grain's size: larger than most windows, so it's rarely stretched.
const GRAIN_SIZE: (u32, u32) = (1600, 1000);
const GRAIN_SEED: u32 = 0x9e37_79b9;

/// The next speck of grain (xorshift: the same grain every time): light or
/// dark, and how opaque, out of 255.
fn speck(seed: &mut u32) -> (bool, u8) {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed & 1 == 0, (4 + (*seed >> 8) % 7) as u8)
}

/// How much of the window colour covers the frosted desktop at `strength`
/// (0 subtle, 100 clear): enough that text stays readable on any wallpaper.
pub fn tint(dark: bool, strength: u8) -> f32 {
    let s = f32::from(strength.min(100)) / 100.;
    if dark {
        0.9 - 0.35 * s
    } else {
        0.88 - 0.38 * s
    }
}

/// The tint over the glass, thicker where the desktop behind fights the
/// theme (dark behind the light theme, bright behind the dark one) or is
/// busy, so text keeps its contrast on any wallpaper: acrylic's
/// luminosity layer.
pub fn adapted(dark: bool, strength: u8, luma: f32, spread: f32) -> f32 {
    let fight = if dark { luma - 0.35 } else { 0.65 - luma }.max(0.);
    (tint(dark, strength) + fight * 0.45 + spread.max(0.) * 0.6).min(0.94)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tint_thickens_where_the_desktop_fights_the_theme() {
        let base = tint(false, 50);
        // A bright, calm desktop behind the light theme: no more than the base.
        assert_eq!(adapted(false, 50, 0.9, 0.), base);
        // A dark one: thicker; a busy one: thicker still; never solid.
        let dark_behind = adapted(false, 50, 0.2, 0.);
        assert!(dark_behind > base + 0.15);
        assert!(adapted(false, 50, 0.2, 0.3) > dark_behind);
        assert!(adapted(false, 0, 0., 1.) <= 0.94);
        // The dark theme minds bright desktops instead.
        assert_eq!(adapted(true, 50, 0.1, 0.), tint(true, 50));
        assert!(adapted(true, 50, 0.9, 0.) > tint(true, 50) + 0.2);
    }

    #[test]
    fn a_piece_follows_the_window_between_pixels() {
        // A monitor 30 wide frosted at a third: 10 pixels, dark to light.
        let mut image = image::RgbaImage::new(10, 1);
        for x in 0..10 {
            image.put_pixel(x, 0, image::Rgba([x as u8 * 20, 0, 0, 255]));
        }
        let monitor = (0, 0, 30, 3);
        let (at0, ..) = piece(&image, monitor, (0, 0, 6, 3));
        assert_eq!(at0.dimensions(), (2, 1));
        assert_eq!(at0.get_pixel(0, 0)[0], 0);
        // A pixel to the right on screen is a third of a frosted pixel.
        let (at1, ..) = piece(&image, monitor, (1, 0, 6, 3));
        assert!(at1.get_pixel(0, 0)[0] > 0 && at1.get_pixel(0, 0)[0] < 20);
        // Off the monitor's edge, the edge carries on.
        let (off, ..) = piece(&image, monitor, (-30, 0, 6, 3));
        assert_eq!(off.get_pixel(0, 0)[0], 0);
    }

    #[test]
    fn a_piece_reports_brightness_and_busyness() {
        let calm = image::RgbaImage::from_pixel(10, 10, image::Rgba([255, 255, 255, 255]));
        let (_, luma, spread) = piece(&calm, (0, 0, 30, 30), (0, 0, 30, 30));
        assert!(luma > 0.99 && spread < 0.01);
        let mut busy = image::RgbaImage::new(10, 10);
        for (x, _, p) in busy.enumerate_pixels_mut() {
            let v = if x % 2 == 0 { 0 } else { 255 };
            *p = image::Rgba([v, v, v, 255]);
        }
        let (_, _, spread) = piece(&busy, (0, 0, 30, 30), (0, 0, 30, 30));
        assert!(spread > 0.3, "{spread}");
    }

    #[test]
    fn changes_near_the_window_count_and_far_ones_dont() {
        let window = (100, 100, 200, 100);
        assert!(meets((90, 90, 5, 5), grow(window, REACH)));
        assert!(!meets((0, 0, 20, 20), grow(window, REACH)));
        assert!(inside(centre(window), (0, 0, 1920, 1080)));
        assert!(!inside(centre(window), (1920, 0, 1920, 1080)));
    }

    #[test]
    fn the_tint_keeps_text_readable_at_every_strength() {
        for dark in [false, true] {
            let (subtle, clear) = (tint(dark, 0), tint(dark, 100));
            assert!(subtle > clear);
            assert!(clear >= 0.5, "too clear to read on: {clear}");
            assert!(subtle <= 0.9);
            assert_eq!(tint(dark, 250), clear);
        }
    }

    #[test]
    fn the_grain_is_faint_and_mixed() {
        let (w, h) = GRAIN_SIZE;
        let mut seed = GRAIN_SEED;
        let (mut light, mut most) = (0u32, 0u8);
        for _ in 0..w * h {
            let (l, a) = speck(&mut seed);
            light += u32::from(l);
            most = most.max(a);
        }
        assert!(most <= 10, "grain too strong: {most}");
        let share = f64::from(light) / f64::from(w * h);
        assert!((0.45..0.55).contains(&share), "{share}");
    }
}
