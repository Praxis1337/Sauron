//! The card's glass and its place on the screen, on a thread and an X11
//! connection of its own: the picture behind the card is read again
//! whenever a window under it changes, so the blur is live. It uses what
//! the island's glass does ([`Behind`]). While the card moves, its words are
//! drawn here too, coming in and going out of a blur as the island's do.
use super::{
    motion::{Kind, Shape},
    At, Event as Heard, Pace, Room, MARGIN,
};
use crate::app::{lay_part, reach, Behind, Wallpaper};
use iced::{futures::channel::mpsc::UnboundedSender, widget::image::Handle};
use std::{
    io::{Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, IntRect, LinearGradient, Mask, Paint,
    PathBuilder, Pattern, Pixmap, PixmapMut, Point, SpreadMode, Stroke, Transform,
};
use x11rb::{
    connection::Connection,
    protocol::{randr, shape, xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// A change behind the card is followed at most this often: 10 times a
/// second.
const FOLLOW: Duration = Duration::from_millis(100);
/// Looked at anyway this often, for what sends no change (the wallpaper).
const LOOK: Duration = Duration::from_secs(2);
/// How long the card waits for the wallpaper before it shows without it.
const WALLPAPER_WAIT: Duration = Duration::from_millis(700);
/// The same while the card is dragged.
const DRAG_FOLLOW: Duration = Duration::from_millis(33);
const FRAME: Duration = Duration::from_millis(16);
/// How often a fullscreen window is looked for while the card waits.
const FULLSCREEN_LOOK: Duration = Duration::from_secs(2);
/// The shadow around the card: its darkest, and how far it drops.
const SHADOW: f32 = 0.30;
const SHADOW_DROP: f32 = 6.;

/// The card's picture: shadow, frosted glass, tint and edge, and while it
/// moves its words. As large as the window.
#[derive(Clone, Debug)]
pub struct Baked {
    pub handle: Handle,
    /// Its words are in it: it's moving.
    pub whole: bool,
    /// Which of the card's turns it shows.
    pub turn: u32,
}

/// A part of the card, from its top edge, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub y: f32,
    pub h: f32,
}

/// What the card shows, as a picture to move: everything on the glass, in
/// place, in a picture the window's size.
pub struct Layer {
    pub room: Room,
    pub height: f32,
    pub bands: Vec<Band>,
    /// None when it couldn't be drawn: then it changes without moving.
    pub img: Option<Pixmap>,
}

impl Layer {
    pub fn picture(&self) -> Option<Handle> {
        self.img.clone().map(handle)
    }

    /// Where the card's top edge is in the picture, in pixels.
    fn top(&self, scale: f32) -> i32 {
        ((MARGIN + self.room.top_of(self.height)) * scale).round() as i32
    }

    /// Where `band` is in the picture.
    fn part(&self, band: &Band, scale: f32) -> Option<IntRect> {
        let img = self.img.as_ref()?;
        let edge = (MARGIN * scale).floor() as i32;
        let top = self.top(scale) + (band.y * scale).floor() as i32;
        let h = (band.h * scale).ceil() as u32;
        IntRect::from_xywh(edge, top, img.width() - 2 * edge as u32, h)
    }

    /// Whether `band` looks the same as `other`'s `theirs`, in the same
    /// place on the card: then it stays while the rest changes.
    fn same(&self, band: &Band, other: &Layer, theirs: &Band, scale: f32) -> bool {
        if band != theirs {
            return false;
        }
        let rows = |l: &Layer| {
            let (part, img) = (l.part(band, scale)?, l.img.as_ref()?);
            let row = img.width() as usize * 4;
            let rows = part.top() as usize * row..part.bottom() as usize * row;
            img.data().get(rows).map(<[u8]>::to_vec)
        };
        rows(self).is_some_and(|a| rows(other).is_some_and(|b| a == b))
    }
}

/// What the card asks of its glass.
struct Asked {
    turn: u32,
    /// What it showed, and what it shows now: nothing once it leaves.
    from: Option<Arc<Layer>>,
    to: Option<Arc<Layer>>,
}

/// The card's end of its glass.
pub struct Glass {
    asked: Arc<Mutex<Asked>>,
    /// The last picture was taken: the next frame can be drawn.
    taken: Arc<AtomicBool>,
    /// The card was pressed outside its buttons: it follows the pointer.
    held: Arc<AtomicBool>,
    wake: UnixStream,
}

impl Glass {
    /// Start it for the window `id`, whose pixels are `look.scale` a point.
    pub fn start<M: From<Heard> + Send + 'static>(
        id: u32,
        first: Layer,
        look: Look,
        out: UnboundedSender<M>,
    ) -> Option<Self> {
        let (wake, woken) = UnixStream::pair().ok()?;
        wake.set_nonblocking(true).ok()?;
        woken.set_nonblocking(true).ok()?;
        let asked = Arc::new(Mutex::new(Asked {
            turn: 0,
            from: None,
            to: Some(Arc::new(first)),
        }));
        let taken = Arc::new(AtomicBool::new(true));
        let held = Arc::new(AtomicBool::new(false));
        let (theirs, free, drag) = (Arc::clone(&asked), Arc::clone(&taken), Arc::clone(&held));
        std::thread::Builder::new()
            .name("glass".into())
            .spawn(move || {
                let fall_back = out.clone();
                if serve(id, &theirs, (&free, &drag), woken, look, out).is_none() {
                    // No X11 to ask: a plain card, wherever the window is.
                    plain(&theirs, look, &fall_back);
                }
            })
            .ok()?;
        Some(Self {
            asked,
            taken,
            held,
            wake,
        })
    }

    /// Go from one thing shown to another, or away: [`Heard::Gone`] comes
    /// once it has.
    pub fn go(&self, turn: u32, from: Layer, to: Option<Layer>) {
        *self.asked.lock().unwrap_or_else(|e| e.into_inner()) = Asked {
            turn,
            from: Some(Arc::new(from)),
            to: to.map(Arc::new),
        };
        let _ = (&self.wake).write(&[1]);
    }

    /// The last picture is on the window.
    pub fn taken(&self) {
        self.taken.store(true, Ordering::Relaxed);
    }

    /// Move the card with the pointer until its button is let go.
    pub fn drag(&self) {
        self.held.store(true, Ordering::Relaxed);
        let _ = (&self.wake).write(&[1]);
    }
}

#[derive(Clone, Copy)]
pub struct Look {
    pub room: Room,
    pub dark: bool,
    pub calm: bool,
    pub scale: f32,
}

/// Going from one thing shown to another.
struct Going {
    room: Room,
    kind: Kind,
    turn: u32,
    since: Instant,
    shape: Shape,
    opacity: f32,
    from: Option<Arc<Layer>>,
    /// How much of each part of `from` was in when this began.
    had: Vec<f32>,
    to: Option<Arc<Layer>>,
    /// For each part of `to`, the part of `from` it is, if it stays.
    stays: Vec<Option<usize>>,
    still: bool,
}

impl Going {
    /// What `asked` begins, from where `was` is now.
    fn new(asked: &Asked, was: Option<&Going>, look: Look, now: Instant) -> Self {
        let (from, to) = (asked.from.clone(), asked.to.clone());
        let kind = match (&to, was) {
            (None, _) => Kind::Fold,
            (_, None) => Kind::Open,
            _ => Kind::Change,
        };
        let stays = |b: &Band| {
            let (from, to) = (from.as_ref()?, to.as_ref()?);
            let same = |theirs: &Band| to.same(b, from, theirs, look.scale);
            from.bands.iter().position(same)
        };
        let drawn = |l: &Option<Arc<Layer>>| l.as_ref().is_none_or(|l| l.img.is_some());
        Self {
            room: look.room,
            kind,
            turn: asked.turn,
            since: now,
            shape: was.map_or_else(|| Shape::pill(look.room), |w| w.shape(now)),
            opacity: was.map_or(0., |w| w.opacity(now)),
            had: was.map_or_else(Vec::new, |w| w.parts(now)),
            stays: to.iter().flat_map(|l| &l.bands).map(stays).collect(),
            still: look.calm || !drawn(&from) || !drawn(&to),
            from,
            to,
        }
    }

    fn t(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.since).as_secs_f32()
    }

    fn over(&self, now: Instant) -> bool {
        self.still || self.kind.over(self.t(now))
    }

    fn end(&self) -> Shape {
        self.to.as_ref().map_or_else(
            || Shape::pill(self.room),
            |l| Shape::card(self.room, l.height),
        )
    }

    fn shape(&self, now: Instant) -> Shape {
        if self.over(now) {
            return self.end();
        }
        self.kind.shape(self.shape, self.end(), self.t(now))
    }

    fn opacity(&self, now: Instant) -> f32 {
        if self.over(now) {
            return if self.to.is_some() { 1. } else { 0. };
        }
        self.kind.opacity(self.opacity, self.t(now))
    }

    fn had(&self, i: usize) -> f32 {
        self.had.get(i).copied().unwrap_or(1.)
    }

    /// How much of each part of what's shown now is in.
    fn parts(&self, now: Instant) -> Vec<f32> {
        if self.over(now) {
            return vec![1.; self.stays.len()];
        }
        let t = self.t(now);
        let mut arriving = 0;
        let part = |stays: &Option<usize>| match *stays {
            Some(i) => self.had(i) + (1. - self.had(i)) * self.kind.coming(0, t),
            None => {
                arriving += 1;
                self.kind.coming(arriving - 1, t)
            }
        };
        self.stays.iter().map(part).collect()
    }

    /// Draw the words on `out`, as they are now: what goes, then what comes.
    fn words(&self, out: &mut Pixmap, now: Instant, look: Look) -> Option<()> {
        let (t, s) = (self.t(now), look.scale);
        let place = px_shape(self.shape(now), out.width(), s);
        let mut inside = Mask::new(out.width(), out.height())?;
        let edge = rounded(place, self.shape(now).r * s)?;
        inside.fill_path(&edge, FillRule::Winding, true, Transform::identity());
        let rise = 6. * s;
        if let Some(from) = &self.from {
            let down = place.1 - from.top(s) as f32;
            for (i, band) in from.bands.iter().enumerate() {
                let left = self.had(i) * self.kind.going(t);
                if self.stays.contains(&Some(i)) || left <= 0. {
                    continue;
                }
                if let (Some(part), Some(img)) = (from.part(band, s), &from.img) {
                    lay_part(out, img, part, left, rise, down, Some(&inside));
                }
            }
        }
        let to = self.to.as_ref()?;
        let down = place.1 - to.top(s) as f32;
        for (band, amount) in to.bands.iter().zip(self.parts(now)) {
            if let (Some(part), Some(img)) = (to.part(band, s), &to.img) {
                lay_part(out, img, part, amount, rise, down, Some(&inside));
            }
        }
        Some(())
    }

    /// The card's whole picture now.
    fn picture(
        &self,
        base: &mut Base,
        frost: Option<&Pixmap>,
        now: Instant,
        look: Look,
    ) -> Option<Baked> {
        let mut out = base.bake(look.room, self.shape(now), look.scale, frost, look.dark)?;
        let whole = !self.over(now);
        if whole {
            let _ = self.words(&mut out, now, look);
        }
        Some(Baked {
            handle: handle(out),
            whole,
            turn: self.turn,
        })
    }
}

/// Without X11's help: the card without anything behind it, and still.
fn plain<M: From<Heard>>(asked: &Mutex<Asked>, look: Look, out: &UnboundedSender<M>) {
    let look = Look { calm: true, ..look };
    let mut shown = None;
    let mut base = Base::default();
    loop {
        let now = Instant::now();
        let going = {
            let a = asked.lock().unwrap_or_else(|e| e.into_inner());
            Going::new(&a, None, look, now)
        };
        if going.to.is_none() {
            let _ = out.unbounded_send(Heard::Gone.into());
            return;
        }
        if shown != Some(going.turn) {
            shown = Some(going.turn);
            if let Some(baked) = going.picture(&mut base, None, now, look) {
                if out.unbounded_send(Heard::Glass(baked).into()).is_err() {
                    return;
                }
            }
        }
        std::thread::sleep(FOLLOW);
    }
}

/// Follow what's behind the card until it leaves. `None` when the X server
/// can't be asked.
fn serve<M: From<Heard>>(
    id: Window,
    asked: &Mutex<Asked>,
    (taken, held): (&AtomicBool, &AtomicBool),
    woken: UnixStream,
    look: Look,
    out: UnboundedSender<M>,
) -> Option<()> {
    let (c, n) = RustConnection::connect(None).ok()?;
    let root = c.setup().roots.get(n)?.root;
    let atom = |name: &[u8]| Some(c.intern_atom(false, name).ok()?.reply().ok()?.atom);
    let opacity = atom(b"_NET_WM_WINDOW_OPACITY")?;
    let monitor = monitor_of(&c, root, id)?;
    // Windows moving, opening and closing, and the workspace changing.
    c.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new()
            .event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE),
    )
    .ok()?
    .check()
    .ok()?;
    let set_opacity = |v: f32| {
        let v = (f64::from(v.clamp(0., 1.)) * f64::from(u32::MAX)) as u32;
        let _ = c.change_property32(PropMode::REPLACE, id, opacity, AtomEnum::CARDINAL, &[v]);
        let _ = c.flush();
    };
    if !look.calm {
        set_opacity(0.);
    }
    // Reading other windows needs X11 all the way: under Wayland, most of
    // what's on screen isn't X11's to give.
    let live = std::env::var_os("WAYLAND_DISPLAY").is_none();
    let wallpaper = Wallpaper::default();
    let mut behind = live
        .then(|| Behind::new(&c, &wallpaper, (monitor.2, monitor.3)))
        .flatten();
    let mut room = place(&c, id, monitor, look)?;
    if let Some(b) = &behind {
        b.ready();
        let until = Instant::now() + WALLPAPER_WAIT;
        while wallpaper.version() == 0 && Instant::now() < until {
            std::thread::sleep(FRAME);
        }
    }

    let mut base = Base::default();
    let mut seen_wallpaper = wallpaper.version();
    let mut frost: Option<Pixmap> = None;
    let mut pace = Pace::new(FOLLOW, LOOK);
    let mut going: Option<Going> = None;
    // The last picture sent was a still one of this turn.
    let mut settled = false;
    let mut area = room;
    // While it's dragged: where the pointer and the room were.
    let mut drag: Option<((i32, i32), Rect)> = None;
    loop {
        let now = Instant::now();
        {
            let a = asked.lock().unwrap_or_else(|e| e.into_inner());
            if going.as_ref().is_none_or(|g| g.turn != a.turn) {
                let next = Going::new(&a, going.as_ref(), look, now);
                drop(a);
                let end = px_shape(next.end(), full_width(room, look.scale), look.scale);
                area = on_screen(room, end, look.scale);
                clicks(&c, id, next.to.is_some().then_some(end));
                going = Some(next);
                settled = false;
                pace.changed();
            }
        }
        let g = going.as_ref()?;
        if held.swap(false, Ordering::Relaxed) {
            let at = c.query_pointer(root).ok()?.reply().ok()?;
            drag = Some(((at.root_x.into(), at.root_y.into()), room));
            pace.follow = DRAG_FOLLOW;
        }
        if let Some((from, was)) = drag {
            let at = c.query_pointer(root).ok()?.reply().ok()?;
            let by = (i32::from(at.root_x) - from.0, i32::from(at.root_y) - from.1);
            let end = px_shape(g.end(), full_width(room, look.scale), look.scale);
            let to = dragged(was, on_screen(was, end, look.scale), by, monitor);
            if to != room {
                room = to;
                area = on_screen(room, end, look.scale);
                let edge = margin(look.scale) as i32;
                let to = ConfigureWindowAux::new().x(room.0 - edge).y(room.1 - edge);
                c.configure_window(id, &to).ok()?;
                pace.changed();
            }
            if !at.mask.contains(KeyButMask::BUTTON1) {
                drag = None;
                pace.follow = FOLLOW;
            }
        }
        if wallpaper.version() != seen_wallpaper {
            seen_wallpaper = wallpaper.version();
            pace.changed();
        }
        let mut fresh = false;
        if pace.due(now) {
            let read = behind.as_mut().and_then(|b| {
                let skip = own_and_above(&c, root, id)?;
                let origin = (monitor.0, monitor.1);
                b.frost(&c, root, &skip, room, monitor.1, origin)
            });
            pace.read(now);
            let same = match (&read, &frost) {
                (Some(a), Some(b)) => a.data() == b.data(),
                (a, b) => a.is_none() && b.is_none(),
            };
            fresh = !same;
            frost = read;
        }
        let over = g.over(now);
        if !settled {
            set_opacity(g.opacity(now));
        }
        if over && g.to.is_none() {
            let _ = out.unbounded_send(Heard::Gone.into());
            return Some(());
        }
        // One frame at a time: a slow computer shows fewer, never late ones.
        let draw = if over {
            !settled || fresh
        } else {
            taken.load(Ordering::Relaxed)
        };
        if draw {
            let baked = g.picture(&mut base, frost.as_ref(), now, look)?;
            settled = !baked.whole;
            taken.store(false, Ordering::Relaxed);
            if out.unbounded_send(Heard::Glass(baked).into()).is_err() {
                return Some(());
            }
        }
        let wait = if over && drag.is_none() {
            pace.next().saturating_duration_since(Instant::now())
        } else {
            FRAME.saturating_sub(now.elapsed())
        };
        wait_for(&c, &woken, wait);
        while (&woken).read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
        while let Some(event) = c.poll_for_event().ok()? {
            let changed = match event {
                Event::DamageNotify(e) => near(
                    (
                        i32::from(e.geometry.x) + i32::from(e.area.x),
                        i32::from(e.geometry.y) + i32::from(e.area.y),
                        i32::from(e.area.width),
                        i32::from(e.area.height),
                    ),
                    area,
                ),
                Event::ConfigureNotify(e) => e.window != id,
                Event::MapNotify(e) => e.window != id,
                Event::UnmapNotify(e) => e.window != id,
                Event::DestroyNotify(e) => e.window != id,
                Event::CirculateNotify(_) | Event::PropertyNotify(_) => true,
                _ => false,
            };
            if changed {
                pace.changed();
            }
        }
    }
}

/// Whether a change at `damage` can show through the glass over `area`:
/// the blur carries it a little way.
fn near(damage: Rect, area: Rect) -> bool {
    let r = reach();
    damage.0 < area.0 + area.2 + r
        && area.0 - r < damage.0 + damage.2
        && damage.1 < area.1 + area.3 + r
        && area.1 - r < damage.1 + damage.3
}

type Rect = (i32, i32, i32, i32);

/// Sleep until the X server or the card has something, or `most` passed.
fn wait_for(c: &RustConnection, woken: &UnixStream, most: Duration) {
    let mut fds = [c.stream().as_raw_fd(), woken.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let ms = most.as_millis().clamp(1, 10_000) as i32;
    // SAFETY: both descriptors remain open for this bounded poll.
    unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
}

/// The monitor the middle of window `id` is on.
fn monitor_of(c: &RustConnection, root: Window, id: Window) -> Option<Rect> {
    let g = c.get_geometry(id).ok()?.reply().ok()?;
    let at = c
        .translate_coordinates(id, root, (g.width / 2) as i16, (g.height / 2) as i16)
        .ok()?
        .reply()
        .ok()?;
    let (x, y) = (i32::from(at.dst_x), i32::from(at.dst_y));
    let all: Vec<_> = randr::get_monitors(c, root, true)
        .ok()?
        .reply()
        .ok()?
        .monitors
        .iter()
        .map(|m| {
            let rect = (
                i32::from(m.x),
                i32::from(m.y),
                i32::from(m.width),
                i32::from(m.height),
            );
            (m.primary, rect)
        })
        .collect();
    let holds = |r: &Rect| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
    all.iter()
        .find(|(_, r)| holds(r))
        .or_else(|| all.iter().find(|(primary, _)| *primary))
        .or_else(|| all.first())
        .map(|(_, r)| *r)
}

fn margin(scale: f32) -> u32 {
    (MARGIN * scale).round() as u32
}

/// The window's width in pixels, from the room for its cards.
fn full_width(room: Rect, scale: f32) -> u32 {
    room.2 as u32 + 2 * margin(scale)
}

/// Where a card at `at` in its window is on the screen.
fn on_screen(room: Rect, at: (f32, f32, f32, f32), scale: f32) -> Rect {
    let edge = margin(scale) as i32;
    (
        room.0 - edge + at.0 as i32,
        room.1 - edge + at.1 as i32,
        at.2 as i32,
        at.3 as i32,
    )
}

/// `room` moved by `by`, with the `card` in it kept on its monitor.
fn dragged(room: Rect, card: Rect, by: (i32, i32), monitor: Rect) -> Rect {
    let within = |at: i32, size: i32, from: i32, all: i32| at.min(from + all - size).max(from);
    let x = within(card.0 + by.0, card.2, monitor.0, monitor.2);
    let y = within(card.1 + by.1, card.3, monitor.1, monitor.3);
    (room.0 + x - card.0, room.1 + y - card.1, room.2, room.3)
}

/// Put the window where its card goes on the monitor. Gives where the
/// tallest card would be, in pixels.
fn place(c: &RustConnection, id: Window, monitor: Rect, look: Look) -> Option<Rect> {
    let scale = look.scale;
    let px = |v: f32| (v * scale).round() as i32;
    let size = look.room.size();
    let (w, h) = (px(size.width), px(size.height));
    let x = monitor.0 + (monitor.2 - w) / 2;
    let y = match look.room.at {
        At::Middle => monitor.1 + (monitor.3 - h) / 2,
        At::Top(down) => monitor.1 + px(down - MARGIN),
    };
    let configure = ConfigureWindowAux::new()
        .x(x)
        .y(y)
        .width(w as u32)
        .height(h as u32);
    c.configure_window(id, &configure).ok()?.check().ok()?;
    let edge = margin(scale) as i32;
    Some((x + edge, y + edge, w - 2 * edge, h - 2 * edge))
}

/// Only the card itself takes clicks: beside it, they go to what's under
/// the window. None: nowhere.
fn clicks(c: &RustConnection, id: Window, card: Option<(f32, f32, f32, f32)>) {
    let card = card.map(|(x, y, w, h)| Rectangle {
        x: x as i16,
        y: y as i16,
        width: w as u16,
        height: h as u16,
    });
    let _ = shape::rectangles(
        c,
        shape::SO::SET,
        shape::SK::INPUT,
        ClipOrdering::UNSORTED,
        id,
        0,
        0,
        card.as_slice(),
    )
    .map(|k| k.check());
}

/// The card's window and every one above it: none of them is behind it.
fn own_and_above(c: &RustConnection, root: Window, id: Window) -> Option<Vec<Window>> {
    let tree = c.query_tree(root).ok()?.reply().ok()?.children;
    let at = tree.iter().position(|&w| w == id);
    Some(at.map_or_else(|| vec![id], |at| tree[at..].to_vec()))
}

/// Wait while the window in front is fullscreen (a film, a talk, a game):
/// the card shows after it. Stops waiting when `gone` says so; false then.
pub fn wait_for_fullscreen(gone: impl Fn() -> bool) -> bool {
    let Some(screen) = Front::open() else {
        return !gone();
    };
    while !gone() {
        if !screen.fullscreen() {
            return true;
        }
        std::thread::sleep(FULLSCREEN_LOOK);
    }
    false
}

struct Front {
    c: RustConnection,
    root: Window,
    active: Atom,
    state: Atom,
    fullscreen: Atom,
}

impl Front {
    fn open() -> Option<Self> {
        let (c, n) = RustConnection::connect(None).ok()?;
        let root = c.setup().roots.get(n)?.root;
        let atom = |name: &[u8]| Some(c.intern_atom(false, name).ok()?.reply().ok()?.atom);
        let (active, state, fullscreen) = (
            atom(b"_NET_ACTIVE_WINDOW")?,
            atom(b"_NET_WM_STATE")?,
            atom(b"_NET_WM_STATE_FULLSCREEN")?,
        );
        Some(Self {
            c,
            root,
            active,
            state,
            fullscreen,
        })
    }

    fn values(&self, window: Window, name: Atom) -> Vec<u32> {
        self.c
            .get_property(false, window, name, AtomEnum::ANY, 0, 64)
            .ok()
            .and_then(|k| k.reply().ok())
            .and_then(|r| Some(r.value32()?.collect()))
            .unwrap_or_default()
    }

    fn fullscreen(&self) -> bool {
        match self.values(self.root, self.active).first() {
            Some(&id) if id != 0 => self.values(id, self.state).contains(&self.fullscreen),
            _ => false,
        }
    }
}

/// Where `shape` is in the window's picture, `w` pixels wide. Its top and
/// bottom are on whole pixels, so words that follow them stay sharp.
fn px_shape(shape: Shape, w: u32, scale: f32) -> (f32, f32, f32, f32) {
    let top = ((MARGIN + shape.y) * scale).round();
    let bottom = ((MARGIN + shape.y + shape.h) * scale).round();
    let wide = shape.w * scale;
    ((w as f32 - wide) / 2., top, wide, bottom - top)
}

/// The card's shadow, kept while its shape stays.
#[derive(Default)]
struct Base(Option<(Shape, Pixmap)>);

impl Base {
    /// The card's glass in this shape at `scale` pixels a point: the shadow,
    /// then `frost` under the tint and the edge. Without a frost, the card
    /// is solid.
    fn bake(
        &mut self,
        room: Room,
        shape: Shape,
        scale: f32,
        frost: Option<&Pixmap>,
        dark: bool,
    ) -> Option<Pixmap> {
        let size = room.size();
        let (w, h) = (
            (size.width * scale).round() as u32,
            (size.height * scale).round() as u32,
        );
        let card = px_shape(shape, w, scale);
        let mut out = match &self.0 {
            Some((had, p)) if *had == shape => p.clone(),
            _ => {
                let p = shadow((w, h), card, shape.r * scale, scale)?;
                self.0 = Some((shape, p.clone()));
                p
            }
        };
        let tint = if dark { room.tint.0 } else { room.tint.1 };
        glass(
            &mut out.as_mut(),
            card,
            shape.r * scale,
            scale,
            frost,
            (dark, tint),
        )?;
        Some(out)
    }
}

pub fn handle(p: Pixmap) -> Handle {
    let (w, h) = (p.width(), p.height());
    Handle::from_rgba(w, h, straight(p))
}

/// tiny-skia keeps colours multiplied by their alpha; pictures don't.
fn straight(mut p: Pixmap) -> Vec<u8> {
    for px in p.data_mut().as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for v in &mut px[..3] {
                *v = ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    p.take()
}

/// A soft shadow under the card, fading to nothing at its margin's edge.
fn shadow(
    (w, h): (u32, u32),
    card: (f32, f32, f32, f32),
    radius: f32,
    scale: f32,
) -> Option<Pixmap> {
    let mut p = Pixmap::new(w, h)?;
    let far = (MARGIN - SHADOW_DROP) * scale;
    let (cx, cy) = (
        card.0 + card.2 / 2.,
        card.1 + card.3 / 2. + SHADOW_DROP * scale,
    );
    let (hw, hh) = (card.2 / 2. - radius, card.3 / 2. - radius);
    let rows = p.data_mut().chunks_exact_mut(w as usize * 4);
    for (y, row) in rows.enumerate() {
        let dy = ((y as f32 + 0.5 - cy).abs() - hh).max(0.);
        if dy - radius > far {
            continue;
        }
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dx = ((x as f32 + 0.5 - cx).abs() - hw).max(0.);
            let away = (dx.hypot(dy) - radius).max(0.) / far;
            let a = SHADOW * (1. - away).max(0.).powi(2);
            px[3] = (a * 255.).round() as u8;
        }
    }
    Some(p)
}

pub fn rounded((x, y, w, h): (f32, f32, f32, f32), r: f32) -> Option<tiny_skia::Path> {
    // A circle's quarter as one curve.
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    let k = r * 0.552_285;
    let (right, bottom) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    p.line_to(right, bottom - r);
    p.cubic_to(
        right,
        bottom - r + k,
        right - r + k,
        bottom,
        right - r,
        bottom,
    );
    p.line_to(x + r, bottom);
    p.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish()
}

/// Lay the glass over `card`: what's behind it, the tint that keeps the
/// words readable over anything, light along the top, and a fine edge.
fn glass(
    out: &mut PixmapMut,
    card: (f32, f32, f32, f32),
    radius: f32,
    scale: f32,
    frost: Option<&Pixmap>,
    (dark, tint): (bool, u8),
) -> Option<()> {
    let shape = rounded(card, radius)?;
    let still = Transform::identity();
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let (r, g, b) = if dark { (31, 27, 25) } else { (249, 246, 242) };
    paint.set_color_rgba8(r, g, b, 255);
    out.fill_path(&shape, &paint, FillRule::Winding, still, None);
    if let Some(frost) = frost {
        // The frost is of all the room a card can take.
        let edge = margin(scale) as f32;
        let grow = Transform::from_row(
            (out.width() as f32 - 2. * edge) / frost.width() as f32,
            0.,
            0.,
            (out.height() as f32 - 2. * edge) / frost.height() as f32,
            edge,
            edge,
        );
        paint.shader = Pattern::new(
            frost.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            1.,
            grow,
        );
        out.fill_path(&shape, &paint, FillRule::Winding, still, None);
        paint.set_color_rgba8(r, g, b, tint);
        out.fill_path(&shape, &paint, FillRule::Winding, still, None);
    }
    let (sheen, line) = if dark { (0.07, 0.14) } else { (0.45, 0.6) };
    let white = |a: f32| Color::from_rgba(1., 1., 1., a);
    paint.shader = LinearGradient::new(
        Point::from_xy(0., card.1),
        Point::from_xy(0., card.1 + 70. * scale),
        vec![
            GradientStop::new(0., white(sheen)?),
            GradientStop::new(1., white(0.)?),
        ],
        SpreadMode::Pad,
        still,
    )?;
    out.fill_path(&shape, &paint, FillRule::Winding, still, None);
    paint.set_color(white(line)?);
    let inset = scale / 2.;
    let edge = rounded(
        (
            card.0 + inset,
            card.1 + inset,
            card.2 - 2. * inset,
            card.3 - 2. * inset,
        ),
        radius - inset,
    )?;
    let stroke = Stroke {
        width: scale,
        ..Stroke::default()
    };
    out.stroke_path(&edge, &paint, &stroke, still, None);
    Some(())
}

/// The card's picture over `frost`, for tests that draw it.
#[cfg(test)]
pub fn baked(room: Room, height: f32, frost: Option<&Pixmap>, dark: bool) -> Baked {
    let shape = Shape::card(room, height);
    Baked {
        handle: handle(Base::default().bake(room, shape, 1., frost, dark).unwrap()),
        whole: false,
        turn: 0,
    }
}

/// The last moving picture of a card opened on `to`, for tests.
#[cfg(test)]
pub fn arrived(to: Layer, dark: bool) -> Pixmap {
    frames(None, to, dark, &[10.]).remove(0)
}

/// Which parts of `from` stay as the card goes to `to`, for tests.
#[cfg(test)]
pub fn stays(from: &Layer, to: &Layer) -> Vec<Option<usize>> {
    let same = |b: &Band| from.bands.iter().position(|t| to.same(b, from, t, 1.));
    to.bands.iter().map(same).collect()
}

/// The card's pictures these many seconds into a motion, for tests.
#[cfg(test)]
pub fn frames(from: Option<Layer>, to: Layer, dark: bool, at: &[f32]) -> Vec<Pixmap> {
    let start = Instant::now();
    let look = Look {
        room: to.room,
        dark,
        calm: false,
        scale: 1.,
    };
    let from = from.map(Arc::new);
    let ask = |turn, from, to| Asked { turn, from, to };
    let open = |l: &Arc<Layer>| Going::new(&ask(0, None, Some(Arc::clone(l))), None, look, start);
    let was = from.as_ref().map(open);
    let begin = start + Duration::from_secs(5);
    let going = Going::new(&ask(1, from, Some(Arc::new(to))), was.as_ref(), look, begin);
    let mut base = Base::default();
    let picture = |&t: &f32| {
        let now = begin + Duration::from_secs_f32(t);
        let mut out = base
            .bake(look.room, going.shape(now), 1., None, dark)
            .unwrap();
        going.words(&mut out, now, look).unwrap();
        out
    };
    at.iter().map(picture).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        width: 460.,
        tallest: 400.,
        radius: 24.,
        side: 22.,
        at: At::Middle,
        tint: (184, 204),
    };

    fn pixels(b: &Baked) -> (u32, Vec<u8>) {
        match &b.handle {
            Handle::Rgba { width, pixels, .. } => (*width, pixels.to_vec()),
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_glass_shows_whats_behind_and_is_solid_without_it() {
        let mut red = Pixmap::new(40, 40).unwrap();
        red.fill(Color::from_rgba8(255, 0, 0, 255));
        let at = |b: &Baked, x: f32, y: f32| {
            let (w, p) = pixels(b);
            let i = (y as u32 * w + x as u32) as usize * 4;
            [p[i], p[i + 1], p[i + 2], p[i + 3]]
        };
        let mid = (MARGIN + ROOM.width / 2., MARGIN + ROOM.top_of(200.) + 150.);
        for dark in [true, false] {
            let over = at(&baked(ROOM, 200., Some(&red), dark), mid.0, mid.1);
            let alone = at(&baked(ROOM, 200., None, dark), mid.0, mid.1);
            // Solid to look at either way, but tinted by what's behind.
            assert_eq!((over[3], alone[3]), (255, 255));
            assert!(over[0] > over[1] + 30, "{over:?}");
            assert!(alone[0].abs_diff(alone[1]) < 8, "{alone:?}");
        }
        // Nothing at the window's corner, a shadow just under the card.
        let b = baked(ROOM, 200., None, false);
        assert_eq!(at(&b, 0., 0.)[3], 0);
        let under = at(&b, mid.0, MARGIN + ROOM.top_of(200.) + 203.);
        assert!(under[3] > 20 && under[3] < 120, "{under:?}");
    }

    #[test]
    fn only_a_change_near_the_card_is_followed() {
        let card = (500, 300, 460, 400);
        assert!(near((600, 400, 10, 10), card));
        assert!(near((480, 400, 10, 10), card));
        assert!(!near((0, 0, 100, 100), card));
        assert!(!near((500, 300 + 400 + reach(), 10, 10), card));
    }

    #[test]
    fn a_dragged_card_stays_on_its_monitor() {
        let (room, card) = ((100, 100, 400, 500), (100, 200, 400, 300));
        let monitor = (0, 0, 1000, 800);
        let to = |by| dragged(room, card, by, monitor);
        assert_eq!(to((50, -20)), (150, 80, 400, 500));
        assert_eq!(to((-900, -900)), (0, -100, 400, 500));
        assert_eq!(to((900, 900)), (600, 400, 400, 500));
    }
}
