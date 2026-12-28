//! The people behind Sauron, at the foot of Settings › General. Each row
//! comes out of a blur over soft light in the colours of its picture, one
//! after the other, then keeps a faint glow that wakes under the pointer.
//! Snow falls in the sponsor's title. A few seconds after they come into
//! view the rows come to rest, and move again only under the pointer: each
//! frame draws the whole page, so they mustn't ask for them all the time.
//!
//! iced can blur nothing itself, so the pictures are drawn here at the blur
//! asked for and the light is one small picture, scaled up (as for the face
//! check, see `halo`). All of it is a pure function of time: the app
//! redraws the rows while they show, and never with Reduce motion.
use super::{
    halo::{self, Spot},
    App,
};
use crate::theme::rgb;
use iced::{
    mouse,
    widget::{
        canvas::{self, Frame, Geometry, Path},
        image::Handle,
    },
    Color, Point, Rectangle, Renderer, Theme,
};
use sauron::cli::Tab;
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::Instant,
};

/// How a person's title is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Title {
    Blue,
    Gold,
    /// White on winter blue, with snow falling in it.
    Snow,
}

pub struct Person {
    pub name: &'static str,
    pub title: &'static str,
    pub look: Title,
    /// Their GitHub name and address, as one line.
    pub handle: &'static str,
    pub url: &'static str,
    picture: &'static [u8],
    /// The colours of their light, taken from their picture.
    light: [u32; 4],
    /// How strong it is: pale colours are held back.
    level: f32,
}

pub const PEOPLE: [Person; 3] = [
    Person {
        name: "Mouad",
        title: "The Big Brother",
        look: Title::Blue,
        handle: "@mouad-suuu · github.com/mouad-suuu",
        url: "https://github.com/mouad-suuu",
        picture: include_bytes!("../../assets/mouad.jpg"),
        light: [0x527ce8, 0x8060d6, 0x3aa4c4, 0xee9668],
        level: 1.,
    },
    Person {
        name: "Solarian",
        title: "Minister of Foreign Affairs",
        look: Title::Gold,
        handle: "@SolarianDuck · github.com/SolarianStar",
        url: "https://github.com/SolarianStar",
        picture: include_bytes!("../../assets/solarian.jpg"),
        light: [0x4068fa, 0xe8b054, 0x6048dc, 0xf0be60],
        level: 1.,
    },
    Person {
        name: "Mohamed Boutrig",
        title: "Sponsor",
        look: Title::Snow,
        handle: "@moboutrig · github.com/moboutrig",
        url: "https://github.com/moboutrig",
        picture: include_bytes!("../../assets/mohamed.jpg"),
        light: [0x96ccf4, 0x5c96ce, 0xcee8fa, 0x78bedc],
        level: 0.6,
    },
];

/// A row's picture, the room round it for its blur, and the row's own
/// padding: the view lays the rows out with these.
pub const FACE: f32 = 38.;
pub const MARGIN: f32 = 9.;
pub const BOX: f32 = FACE + 2. * MARGIN;
pub const PAD_X: f32 = 12.;
pub const PAD_Y: f32 = 9.;
/// A row's height when nothing in it wraps.
pub const ROW: f32 = FACE + 2. * PAD_Y;
/// How far along its row the middle of the picture is: where the light
/// comes from.
const FACE_X: f32 = PAD_X + FACE / 2.;
/// The corners of the card the rows are on.
const CORNER: f32 = 12.;

/// Each row starts this long after the one above.
const STEP: f32 = 0.12;
/// How many times faster than it was drawn the arrival plays.
const PACE: f32 = 2.2;
/// Nothing of a row's arrival moves any more after this long: 3 seconds as
/// drawn.
const ARRIVES: f32 = 3. / PACE;
/// A row's light drifts and its snow falls for this long after it comes
/// into view, slowing down over the last [`SLOWS`]; then it rests.
const LIVELY: f32 = 4.;
const SLOWS: f32 = 1.5;
/// The picture's blur when it's fully out of focus.
const SOFTEST: f32 = 6.;

fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

/// How far a row's light and snow have moved by themselves, `s` seconds
/// after it came into view: they come to rest without a jolt.
fn drifted(s: f32) -> f32 {
    let slowing = (s - (LIVELY - SLOWS)).clamp(0., SLOWS);
    s.min(LIVELY - SLOWS) + slowing - slowing * slowing / (2. * SLOWS)
}

/// The pointer coming over a row, or leaving it: the light follows
/// softly, from wherever it was.
#[derive(Clone, Copy, Debug)]
struct Hot {
    over: bool,
    at: Instant,
    /// How lit it was at `at`, and for how long in all (as seconds fully
    /// lit) up to then.
    from: f32,
    ran: f32,
}

impl Hot {
    /// How fast it follows.
    const QUICK: f32 = 4.;

    fn turned(before: Option<Self>, over: bool, now: Instant) -> Self {
        Self {
            over,
            at: now,
            from: before.map_or(0., |h| h.level(now)),
            ran: before.map_or(0., |h| h.ran(now)),
        }
    }

    fn parts(&self, now: Instant) -> (f32, f32, f32) {
        let to = if self.over { 1. } else { 0. };
        let dt = now.saturating_duration_since(self.at).as_secs_f32();
        (to, dt, (-Self::QUICK * dt).exp())
    }

    /// 0 to 1.
    fn level(&self, now: Instant) -> f32 {
        let (to, _, left) = self.parts(now);
        to + (self.from - to) * left
    }

    /// The pointer is on the row, or its light hasn't quite sunk back.
    fn awake(&self, now: Instant) -> bool {
        self.over || self.level(now) > 0.004
    }

    /// Its level added up over time: how far the pointer has moved the
    /// light and the snow on.
    fn ran(&self, now: Instant) -> f32 {
        let (to, dt, left) = self.parts(now);
        self.ran + to * dt + (self.from - to) * (1. - left) / Self::QUICK
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Row {
    /// When it came into view.
    seen: Option<Instant>,
    hot: Option<Hot>,
}

/// What the rows tell the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A row scrolled into view, or out of it.
    Shown(usize),
    Hidden(usize),
    /// The pointer is over a row, or not any more.
    Over(usize, bool),
}

/// Whether the rows still have their arrival to play. It plays once, the
/// first time they're seen: after that they're simply there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arrival {
    /// Never played yet.
    #[default]
    Due,
    /// Playing on the visit to the page that began then: rows still to
    /// be scrolled to on that visit arrive too.
    On(Instant),
    /// Played on an earlier visit, or before Sauron last started.
    Played,
}

/// Since when each row has shown, and which one the pointer is on.
#[derive(Debug, Default)]
pub struct Credits {
    rows: [Row; PEOPLE.len()],
    arrival: Arrival,
    /// Since when the rows are held still (their window is behind others,
    /// or something is over them): their clock stops there.
    rest: Option<Instant>,
    /// Each row's light as last painted, for a row that hasn't changed.
    lights: RefCell<[Option<(Lit, Handle)>; PEOPLE.len()]>,
}

/// What a row's light was painted from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lit {
    moment: Moment,
    size: (f32, f32),
    round: Round,
    dark: bool,
}

impl Credits {
    /// The rows of someone who has seen them arrive before.
    pub fn played() -> Self {
        Self {
            arrival: Arrival::Played,
            ..Self::default()
        }
    }

    /// The arrival doesn't play on the visit that began at `since`: it
    /// has played before.
    fn there(&self, since: Instant) -> bool {
        match self.arrival {
            Arrival::Due => false,
            Arrival::On(visit) => visit != since,
            Arrival::Played => true,
        }
    }

    /// The arrival has played to its end on this visit, for every row:
    /// it's time to remember that it has. One row at the foot of the
    /// page isn't enough, as the others may never have been looked at.
    pub fn just_played(&self, since: Instant, now: Instant) -> bool {
        self.arrival == Arrival::On(since)
            && self.seen(since).count() == self.rows.len()
            && !self.arriving(since, now)
    }

    /// An arrival that began on an earlier visit and wasn't remembered
    /// didn't play to its end: it's due again.
    pub fn still_due(&mut self, since: Instant) {
        if matches!(self.arrival, Arrival::On(visit) if visit != since) {
            self.arrival = Arrival::Due;
        }
    }

    /// The rows' own time: it stops while they're held still.
    fn clock(&self, now: Instant) -> Instant {
        self.rest.unwrap_or(now)
    }

    /// Hold the rows still, or let them move again from where they were.
    pub fn pace(&mut self, may_move: bool, now: Instant) {
        match (may_move, self.rest) {
            (false, None) => self.rest = Some(now),
            (true, Some(at)) => {
                let held = now.saturating_duration_since(at);
                for row in &mut self.rows {
                    if let Some(seen) = &mut row.seen {
                        *seen += held;
                    }
                    if let Some(hot) = &mut row.hot {
                        hot.at += held;
                    }
                }
                self.rest = None;
            }
            _ => {}
        }
    }

    /// What a row says. What it said before `since` (when its page
    /// opened) was on an earlier visit, and is dropped first.
    pub fn hear(&mut self, event: Event, since: Instant, now: Instant) {
        // Held since before this visit: nothing of this visit has been
        // seen yet, so its clock starts with it.
        if let Some(rest) = self.rest.as_mut().filter(|rest| **rest < since) {
            *rest = since;
        }
        let now = self.clock(now);
        let (Event::Shown(i) | Event::Hidden(i) | Event::Over(i, _)) = event;
        let Some(row) = self.rows.get_mut(i) else {
            return;
        };
        if row.seen.is_some_and(|at| at < since) {
            row.seen = None;
        }
        if row.hot.is_some_and(|h| h.at < since) {
            row.hot = None;
        }
        match event {
            // Said again by a page built again: it doesn't arrive twice.
            Event::Shown(_) => {
                row.seen.get_or_insert(now);
                if self.arrival == Arrival::Due {
                    self.arrival = Arrival::On(since);
                }
            }
            Event::Hidden(_) => *row = Row::default(),
            Event::Over(_, over) => {
                if row.hot.map_or(over, |h| h.over != over) {
                    row.hot = Some(Hot::turned(row.hot, over, now));
                }
            }
        }
        if self.rows.iter().all(|r| r.seen.is_none()) {
            self.lights.take();
            forget();
        }
    }

    /// Row `i` as it shows now. What it heard before `since` (when its
    /// page opened) was on an earlier visit, and doesn't count.
    pub fn moment(&self, i: usize, since: Instant, now: Instant, calm: bool) -> Moment {
        if calm {
            return Moment::STILL;
        }
        let now = self.clock(now);
        let there = self.there(since);
        let Some(row) = self.rows.get(i) else {
            return Moment::UNSEEN;
        };
        let Some(seen) = row.seen.filter(|at| *at >= since) else {
            // Before it says it's in view, it's as it will be then.
            return if there {
                Moment {
                    drift: 2. * i as f32,
                    ..Moment::STILL
                }
            } else {
                Moment::UNSEEN
            };
        };
        let hot = row.hot.filter(|h| h.at >= since);
        let s = now.saturating_duration_since(seen).as_secs_f32();
        let moved = drifted(s) + hot.map_or(0., |h| h.ran(now));
        Moment {
            t: Some(if there { 60. } else { s - STEP * i as f32 }),
            drift: moved + 2. * i as f32,
            hot: hot.map_or(0., |h| h.level(now)),
            snow: moved,
        }
    }

    fn seen(&self, since: Instant) -> impl Iterator<Item = (usize, Instant)> + '_ {
        self.rows
            .iter()
            .enumerate()
            .filter_map(move |(i, r)| Some((i, r.seen.filter(|at| *at >= since)?)))
    }

    /// A row in view is still arriving.
    pub fn arriving(&self, since: Instant, now: Instant) -> bool {
        if self.there(since) {
            return false;
        }
        let now = self.clock(now);
        self.seen(since).any(|(i, at)| {
            now.saturating_duration_since(at).as_secs_f32() < ARRIVES + STEP * i as f32
        })
    }

    /// A row is in view.
    #[cfg(test)]
    pub fn showing(&self, since: Instant) -> bool {
        self.seen(since).next().is_some()
    }

    /// A row in view hasn't come to rest yet, or the pointer is on it.
    pub fn lively(&self, since: Instant, now: Instant) -> bool {
        let now = self.clock(now);
        self.seen(since).any(|(i, at)| {
            now.saturating_duration_since(at).as_secs_f32() < LIVELY
                || self.rows[i]
                    .hot
                    .is_some_and(|h| h.at >= since && h.awake(now))
        })
    }

    /// Row `i`'s light, as a picture to lay under it: the one from before
    /// while nothing of it has changed.
    pub fn light(
        &self,
        i: usize,
        moment: Moment,
        size: (f32, f32),
        round: Round,
        dark: bool,
    ) -> Option<Handle> {
        // The snow isn't in the light.
        let moment = Moment { snow: 0., ..moment };
        let lit = Lit {
            moment,
            size,
            round,
            dark,
        };
        let mut lights = self.lights.borrow_mut();
        let kept = lights.get_mut(i)?;
        if let Some((_, light)) = kept.as_ref().filter(|(was, _)| *was == lit) {
            return Some(light.clone());
        }
        let (w, h, rgba) = moment.painted(&PEOPLE[i], size, ROW / 2., round, dark)?;
        let light = Handle::from_rgba(w, h, rgba);
        *kept = Some((lit, light.clone()));
        Some(light)
    }
}

/// Which of a row's corners are the card's own, and so round.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Round {
    pub top: bool,
    pub bottom: bool,
}

/// One row at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// Seconds since it began to arrive (it waits its turn before 0);
    /// `None` while it hasn't been seen.
    t: Option<f32>,
    /// Seconds on its own clock, for the light's slow drift.
    drift: f32,
    /// How far the pointer has woken it.
    hot: f32,
    /// Seconds the snow has fallen for.
    pub snow: f32,
}

impl Moment {
    /// Nothing of it shows yet.
    const UNSEEN: Self = Self {
        t: None,
        drift: 0.,
        hot: 0.,
        snow: 0.,
    };
    /// Reduce motion: everything where it ends up, and still.
    const STILL: Self = Self {
        t: Some(60.),
        ..Self::UNSEEN
    };

    /// How far into its arrival it is, in seconds as drawn.
    fn since(&self) -> f32 {
        self.t.map_or(-1., |t| t * PACE)
    }

    /// The picture's blur, and how much of it shows.
    pub fn blur(&self) -> f32 {
        (1. - ease((self.since() - 0.25) / 1.1)) * SOFTEST
    }

    pub fn picture(&self) -> f32 {
        ease(self.since() / 0.7)
    }

    /// How far the words have come in.
    pub fn words(&self) -> f32 {
        ease((self.since() - 0.7) / 0.7)
    }

    /// How strong the light round the picture is: it comes up, sinks to
    /// what stays, and the pointer wakes it.
    fn near(&self) -> f32 {
        let t = self.since();
        if t <= 0. {
            return 0.;
        }
        // The pointer's part arrives with the rest, never ahead of it.
        ease(t / 0.55) * (1. - 0.66 * ease((t - 1.3) / 1.7) + 0.4 * self.hot)
    }

    /// How far the quieter words come forward (0 to 1, to the colour of
    /// the others), so they stay readable on the light.
    pub fn lift(&self) -> f32 {
        if self.since() <= 0. {
            0.
        } else {
            (0.2 + 0.65 * self.near()).min(1.)
        }
    }

    /// The lights of `who`'s row, its picture's middle `y` down it: round
    /// the picture first, then running out along the row, then sinking to
    /// what stays.
    fn spots(&self, who: &Person, y: f32) -> Vec<Spot> {
        let t = self.since();
        if t <= 0. {
            return Vec::new();
        }
        let c = self.drift;
        let [a, b, d, e] = who.light.map(rgb);
        let sink = ease((t - 1.3) / 1.7);
        let open = ease((t - 0.75) / 1.5);
        let near = self.near() * who.level;
        let far = open * (1. - 0.83 * sink + 0.5 * self.hot) * who.level;
        let x = FACE_X;
        let breath = 1. + 0.06 * (c * 1.3).sin();
        let mut spots = vec![
            Spot::new(
                x + 4.5 * (c * 0.8).sin(),
                y + 2.5 * (c * 0.7).cos(),
                56. + 11. * open,
                a,
                0.62 * near * breath,
            ),
            Spot::new(
                x + 12. * (c * 0.6).cos(),
                y - 5. * (c * 0.9).sin(),
                46. + 12. * open,
                b,
                0.5 * near,
            ),
            Spot::new(x - 7., y + 10. * (c * 0.5 + 1.).sin(), 41., d, 0.38 * near),
            Spot::new(x + 17. + 5. * (c * 0.7).sin(), y + 14., 35., e, 0.42 * near),
        ];
        for (k, (reach, colour, level)) in [(120., a, 0.5), (220., b, 0.4), (320., d, 0.27)]
            .into_iter()
            .enumerate()
        {
            let k = k as f32;
            spots.push(Spot::new(
                x + reach * open * (1. + 0.03 * (c * 0.7 + k).sin()),
                y + (k - 1.) * 8.,
                92. + 42. * open,
                colour,
                level * far,
            ));
        }
        spots
    }

    /// The row's light as pixels, for a row this big with its picture's
    /// middle `cy` down it: nothing while none shows. It stays inside the
    /// card's round corners.
    fn painted(
        &self,
        who: &Person,
        (width, height): (f32, f32),
        cy: f32,
        round: Round,
        dark: bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let spots = self.spots(who, cy);
        if spots.is_empty() || width < 1. || height < 1. {
            return None;
        }
        let place = halo::Place {
            width,
            height,
            cy,
            spread: 1.,
        };
        let (w, h, mut rgba) = halo::pixels(place, &spots, None, dark);
        let (sx, sy) = (width / w as f32, height / h as f32);
        // The picture is scaled up softly, so the corner is cut a little
        // inside the card's.
        let r = CORNER - 1.;
        for py in 0..h {
            let y = (py as f32 + 0.5) * sy;
            let dy = if round.top && y < CORNER {
                CORNER - y
            } else if round.bottom && y > height - CORNER {
                y - (height - CORNER)
            } else {
                continue;
            };
            for px in 0..w {
                let x = (px as f32 + 0.5) * sx;
                let dx = (CORNER - x).max(x - (width - CORNER));
                if dx <= 0. {
                    continue;
                }
                let inside = ((r - (dx * dx + dy * dy).sqrt()) / sx + 0.5).clamp(0., 1.);
                let a = &mut rgba[((py * w + px) * 4 + 3) as usize];
                *a = (f32::from(*a) * inside) as u8;
            }
        }
        Some((w, h, rgba))
    }
}

/// Blurs closer together than this look the same.
const BLUR_STEP: f32 = 0.5;
/// The sharp pictures are drawn at twice their size, for sharp screens.
const SHARP: f32 = 2.;

/// Each person's picture cut round, at [`SHARP`]. The colours go on under
/// what's cut away, so the rim stays clean when the picture is scaled.
fn round_face(i: usize) -> Option<&'static image::RgbaImage> {
    static FACES: [OnceLock<Option<image::RgbaImage>>; PEOPLE.len()] =
        [const { OnceLock::new() }; PEOPLE.len()];
    FACES
        .get(i)?
        .get_or_init(|| {
            let side = (FACE * SHARP) as u32;
            let mut img = image::load_from_memory(PEOPLE[i].picture)
                .ok()?
                .resize_to_fill(side, side, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let middle = side as f32 / 2.;
            for (x, y, p) in img.enumerate_pixels_mut() {
                let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
                let cover = (middle - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                p[3] = (f32::from(p[3]) * cover).round() as u8;
            }
            Some(img)
        })
        .as_ref()
}

/// The pictures out of focus drawn so far: a person and a blur.
static SOFT: Mutex<Option<HashMap<(usize, u8), Handle>>> = Mutex::new(None);

/// No row shows any more: the pictures out of focus go.
pub fn forget() {
    *SOFT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Person `i`'s picture at this blur, in a square of [`BOX`].
pub fn portrait(i: usize, blur: f32) -> Option<Handle> {
    static IN_FOCUS: [OnceLock<Option<Handle>>; PEOPLE.len()] =
        [const { OnceLock::new() }; PEOPLE.len()];
    let step = (blur.max(0.) / BLUR_STEP).round().min(250.) as u8;
    if step == 0 {
        // In focus: this person's pictures out of focus have had their use.
        if let Some(kept) = SOFT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            kept.retain(|(who, _), _| *who != i);
        }
        return IN_FOCUS
            .get(i)?
            .get_or_init(|| Some(draw(round_face(i)?, 0.)))
            .clone();
    }
    let face = round_face(i)?;
    let mut kept = SOFT.lock().unwrap_or_else(|e| e.into_inner());
    Some(
        kept.get_or_insert_default()
            .entry((i, step))
            .or_insert_with(|| draw(face, f32::from(step) * BLUR_STEP))
            .clone(),
    )
}

/// The pixels of [`draw`]: the square's side, then its colours.
fn drawn(face: &image::RgbaImage, blur: f32) -> (u32, Vec<u8>) {
    use image::imageops;
    // The softer it is, the fewer pixels it needs.
    let scale = if blur < 1.5 {
        SHARP
    } else if blur < 5. {
        1.
    } else {
        0.5
    };
    let side = (BOX * scale).round() as u32;
    // Out of focus it's a little larger, and settles as it sharpens. The
    // room each side of it is whole pixels, so its middle never moves.
    let grown = 1. + 0.12 * blur / SOFTEST;
    let room = ((side as f32 - FACE * scale * grown) / 2.).round().max(0.) as u32;
    let edge = room.min((side - 1) / 2);
    let across = side - 2 * edge;
    let mut img = image::RgbaImage::new(side, side);
    if blur <= 0. && across == face.width() {
        imageops::replace(&mut img, face, i64::from(edge), i64::from(edge));
        return (side, img.into_raw());
    }
    // Blurred with its colours times alpha, so nothing dark bleeds in
    // from what's cut away.
    let mut small = imageops::resize(face, across, across, imageops::FilterType::Triangle);
    for p in small.pixels_mut() {
        let a = u32::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
    imageops::replace(&mut img, &small, i64::from(edge), i64::from(edge));
    img = imageops::blur(&img, blur * scale);
    // What reaches the square's edge fades out before it, so the square
    // never shows.
    let fade = MARGIN * 0.7 * scale;
    for (x, y, p) in img.enumerate_pixels_mut() {
        let to_edge = x.min(y).min(side - 1 - x).min(side - 1 - y) as f32;
        let keep = ease(to_edge / fade);
        for c in &mut p.0 {
            *c = (f32::from(*c) * keep) as u8;
        }
    }
    // Back to plain colours beside their alpha.
    for p in img.pixels_mut() {
        let a = u32::from(p[3]);
        for c in &mut p.0[..3] {
            if let Some(plain) = (u32::from(*c) * 255).checked_div(a) {
                *c = plain.min(255) as u8;
            }
        }
    }
    (side, img.into_raw())
}

fn draw(face: &image::RgbaImage, blur: f32) -> Handle {
    let (side, rgba) = drawn(face, blur);
    Handle::from_rgba(side, side, rgba)
}

/// How many flakes fall in the sponsor's title.
const FLAKES: u32 = 18;

/// One snowflake: where it is, its size and how white it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flake {
    x: f32,
    y: f32,
    r: f32,
    white: f32,
}

/// A number from 0 to 1 that's always the same for the same two.
fn unit(i: u32, n: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ n.wrapping_mul(0x85eb_ca6b).rotate_left(13);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297a_2d39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// The flakes after `t` seconds, in a title this big. The near ones are
/// larger, whiter and faster; each starts again from the top, somewhere
/// else, once it's through.
fn flakes(t: f32, width: f32, height: f32) -> impl Iterator<Item = Flake> {
    let lane = height + 4.;
    (0..FLAKES).map(move |i| {
        let near = (i % 3) as usize;
        let fallen = unit(i, 0) * lane + [3.2, 5., 7.5][near] * t.max(0.);
        let lap = (fallen / lane).floor();
        Flake {
            x: unit(i, lap as u32 + 1) * width + 2.2 * (t * 1.1 + i as f32 * 1.7).sin(),
            y: fallen - lap * lane - 2.,
            r: [0.6, 0.9, 1.4][near],
            white: [0.6, 0.85, 0.95][near],
        }
    })
}

/// How far inside a pill (a box with round ends) a point is; under 0 it's
/// outside.
fn in_pill(x: f32, y: f32, width: f32, height: f32) -> f32 {
    let r = height / 2.;
    let dx = ((x - width / 2.).abs() - (width / 2. - r).max(0.)).max(0.);
    r - (dx * dx + (y - r).powi(2)).sqrt()
}

/// Snow falling in a title, and a little of it lying at the bottom.
pub struct Snow {
    /// Seconds it has fallen for.
    pub t: f32,
    /// How much of it shows, 0 to 1.
    pub shows: f32,
}

impl<M> canvas::Program<M> for Snow {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        if self.shows <= 0.01 || w < 2. || h < 2. {
            return vec![frame.into_geometry()];
        }
        let white = |a: f32| Color {
            a: (a * self.shows).clamp(0., 1.),
            ..Color::WHITE
        };
        for f in flakes(self.t, w, h) {
            // Nothing of it shows past the title's round ends.
            let inside = (in_pill(f.x, f.y, w, h) / (f.r * 1.7)).clamp(0., 1.);
            if inside <= 0. {
                continue;
            }
            let at = Point::new(f.x, f.y);
            frame.fill(&Path::circle(at, f.r * 1.7), white(0.3 * f.white * inside));
            frame.fill(&Path::circle(at, f.r * 0.85), white(f.white * inside));
        }
        // What has settled: a low drift along the bottom, inside the ends.
        let r = h / 2.;
        let floor = |x: f32| {
            let dx = ((x - w / 2.).abs() - (w / 2. - r).max(0.)).max(0.);
            r + (r * r - dx * dx).max(0.).sqrt()
        };
        let top =
            |x: f32| (h - 2.1 - 0.8 * (x * 0.16).sin() - 0.5 * (x * 0.41 + 1.).sin()).min(floor(x));
        let steps = (w / 2.).ceil() as u32;
        let across = |i: u32| w * i as f32 / steps as f32;
        let drift = Path::new(|b| {
            b.move_to(Point::new(0., floor(0.)));
            for i in 0..=steps {
                b.line_to(Point::new(across(i), top(across(i))));
            }
            for i in (0..=steps).rev() {
                b.line_to(Point::new(across(i), floor(across(i))));
            }
            b.close();
        });
        frame.fill(&drift, white(0.85));
        vec![frame.into_geometry()]
    }
}

impl App {
    /// When the page the rows are on opened.
    pub(super) fn credits_since(&self) -> Instant {
        self.tab_changed.max(self.section_changed)
    }

    /// The rows may move: their page is the one on screen, and Reduce
    /// motion is off.
    fn credits_open(&self) -> bool {
        self.tab == Tab::Settings
            && self.settings_section == super::types::section::GENERAL
            && !self.hidden
            && !self.calm()
    }

    /// A row in view is still arriving. It gets its frames with the window
    /// behind others too, so it's never left half way; under a sheet or
    /// the tour it waits, so it isn't played where nobody sees it.
    pub(super) fn credits_arriving(&self, now: Instant) -> bool {
        self.credits_open()
            && self.modal.is_none()
            && self.welcome.is_none()
            && self.credits.arriving(self.credits_since(), now)
    }

    /// A row in view in the window in front, with nothing over it, hasn't
    /// come to rest: its light drifts and the snow falls.
    pub(super) fn credits_moving(&self, now: Instant) -> bool {
        self.credits_open()
            && self.focused
            && self.modal.is_none()
            && self.welcome.is_none()
            && !self.palette_showing()
            && self.credits.lively(self.credits_since(), now)
    }

    /// After every message: the rows' clock stops while they may not
    /// move, so they stay as they were instead of jumping on.
    pub(super) fn pace_credits(&mut self) {
        self.pace_credits_at(Instant::now());
    }

    pub(super) fn pace_credits_at(&mut self, now: Instant) {
        let may_move = self.credits_arriving(now) || self.credits_moving(now);
        self.credits.pace(may_move, now);
        if self.c.credits_seen {
            return;
        }
        // Left before it had played to its end: it plays again.
        self.credits.still_due(self.credits_since());
        // The arrival has played once: from the next visit on, the rows
        // are simply there. Saved quietly; a write that fails shows.
        if self.credits.just_played(self.credits_since(), now) {
            self.c.credits_seen = true;
            if let Err(e) = self.c.save_atomic(&self.p) {
                self.notice = e.to_string();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{mix, Colors};
    use sauron::config::ThemeMode;
    use std::time::Duration;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    fn seen_at(t: Instant) -> Credits {
        let mut all = Credits::default();
        for i in 0..PEOPLE.len() {
            all.hear(Event::Shown(i), t, t);
        }
        all
    }

    #[test]
    fn the_list_names_three_people_and_the_sponsor_last() {
        assert_eq!(PEOPLE.len(), 3);
        for who in &PEOPLE {
            assert!(who.url.starts_with("https://github.com/"));
            assert!(image::load_from_memory(who.picture).is_ok(), "{}", who.name);
        }
        let last = &PEOPLE[2];
        assert_eq!((last.name, last.title), ("Mohamed Boutrig", "Sponsor"));
        assert_eq!(last.look, Title::Snow);
        assert_eq!(last.url, "https://github.com/moboutrig");
    }

    #[test]
    fn a_row_comes_out_of_the_blur_then_rests() {
        let t = Instant::now();
        let all = seen_at(t);
        let first = all.moment(0, t, t, false);
        assert_eq!((first.picture(), first.words()), (0., 0.));
        assert!(first.spots(&PEOPLE[0], ROW / 2.).is_empty());
        let (mut blur, mut shows) = (SOFTEST, 0.);
        for i in 1..=60 {
            let m = all.moment(0, t, t + secs(i as f32 * 0.05), false);
            assert!(m.blur() <= blur && m.picture() >= shows, "{i}: {m:?}");
            (blur, shows) = (m.blur(), m.picture());
        }
        let end = all.moment(0, t, t + secs(ARRIVES), false);
        assert_eq!((end.blur(), end.picture(), end.words()), (0., 1., 1.));
        // The picture is there before the words are.
        let mid = all.moment(0, t, t + secs(0.7 / PACE), false);
        assert!(mid.picture() > 0.99 && mid.words() < 0.01 && mid.blur() > 1.);
    }

    #[test]
    fn rows_arrive_one_after_the_other() {
        let t = Instant::now();
        let all = seen_at(t);
        let at = t + secs(0.3);
        let shows: Vec<f32> = (0..3)
            .map(|i| all.moment(i, t, at, false).picture())
            .collect();
        assert!(shows[0] > shows[1] && shows[1] > shows[2], "{shows:?}");
        assert!(all.arriving(t, t + secs(ARRIVES + STEP)));
        assert!(!all.arriving(t, t + secs(ARRIVES + 2. * STEP + 0.01)));
        assert!(all.showing(t), "they stay in view after arriving");
        // One that left the view is gone, and comes again from the start.
        let mut all = all;
        all.hear(Event::Hidden(1), t, at);
        assert_eq!(all.moment(1, t, at, false), Moment::UNSEEN);
        all.hear(Event::Shown(1), t, at);
        assert_eq!(all.moment(1, t, at, false).picture(), 0.);
        // A row that isn't there changes nothing.
        all.hear(Event::Shown(9), t, at);
        assert_eq!(all.moment(9, t, at, false), Moment::UNSEEN);
    }

    #[test]
    fn what_was_seen_on_an_earlier_visit_does_not_count() {
        let t = Instant::now();
        let mut all = seen_at(t);
        all.hear(Event::Over(2, true), t, t);
        let later = t + secs(10.);
        // The page was left and opened again, 5 seconds on.
        let since = t + secs(5.);
        assert!(!all.showing(since) && !all.arriving(since, later));
        // They arrived on that visit: on this one they're there, without
        // the light of the pointer that was on one then.
        let m = all.moment(2, since, later, false);
        assert!(m.picture() == 1. && m.hot == 0. && m.snow == 0.);
        // Seen again: the pointer that was over it then isn't any more.
        all.hear(Event::Shown(2), since, since);
        let m = all.moment(2, since, later, false);
        assert!(m.picture() == 1. && m.hot == 0.);
    }

    #[test]
    fn the_pointer_wakes_the_light_without_a_jump() {
        let t = Instant::now();
        let mut all = seen_at(t);
        let at = |all: &Credits, s: f32| all.moment(2, t, t + secs(s), false);
        all.hear(Event::Over(2, true), t, t + secs(4.));
        assert_eq!(at(&all, 4.).hot, 0.);
        assert!(at(&all, 4.2).hot > 0.5 && at(&all, 6.).hot > 0.99);
        // Said twice: nothing starts over.
        all.hear(Event::Over(2, true), t, t + secs(5.));
        assert!(at(&all, 5.).hot > 0.95);
        // It leaves from where it was, and the snow never falls back.
        all.hear(Event::Over(2, false), t, t + secs(4.1));
        let (was, now) = (at(&all, 4.1).hot, at(&all, 4.11).hot);
        assert!(was > 0.2 && (was - now).abs() < 0.05, "{was} {now}");
        assert!(at(&all, 7.).hot < 0.01);
        let mut snow = 0.;
        for i in 0..80 {
            let m = at(&all, i as f32 * 0.1);
            assert!(m.snow >= snow, "{i}");
            snow = m.snow;
        }
        // Woken, it's brighter than at rest.
        let lit =
            |m: Moment| -> f32 { m.spots(&PEOPLE[2], ROW / 2.).iter().map(Spot::level).sum() };
        all.hear(Event::Over(2, true), t, t + secs(8.));
        assert!(lit(at(&all, 9.5)) > lit(at(&all, 8.)) * 1.5);
    }

    #[test]
    fn a_page_built_again_does_not_start_the_rows_over() {
        let t = Instant::now();
        let mut all = seen_at(t);
        all.hear(Event::Over(0, true), t, t + secs(5.));
        // Its widgets were built again (a sheet closed): the rows in view
        // say so again, and where the pointer is.
        all.hear(Event::Shown(0), t, t + secs(6.));
        all.hear(Event::Over(0, true), t, t + secs(6.));
        let m = all.moment(0, t, t + secs(6.), false);
        assert!(m.picture() == 1. && m.words() == 1. && m.hot > 0.9);
        // One that's out of view now says that, and is forgotten.
        all.hear(Event::Hidden(1), t, t + secs(6.));
        all.hear(Event::Hidden(2), t, t + secs(6.));
        all.hear(Event::Hidden(0), t, t + secs(6.));
        assert!(!all.showing(t));
        // A pointer left on a row when its page was left doesn't count
        // on the next visit, and doesn't swallow the pointer coming back.
        let mut all = seen_at(t);
        all.hear(Event::Over(2, true), t, t);
        let since = t + secs(20.);
        all.hear(Event::Shown(2), since, since);
        assert_eq!(all.moment(2, since, since + secs(5.), false).hot, 0.);
        all.hear(Event::Over(2, true), since, since + secs(5.));
        let m = all.moment(2, since, since + secs(5.1), false);
        assert!(
            m.hot > 0.2 && m.hot < 0.5,
            "it comes up from nothing: {m:?}"
        );
    }

    #[test]
    fn held_still_the_rows_stay_as_they_were_and_go_on_from_there() {
        let t = Instant::now();
        let mut all = seen_at(t);
        // Held 0.3 s in, for 30 s: nothing of them moves meanwhile.
        all.pace(false, t + secs(0.3));
        let held = all.moment(1, t, t + secs(0.3), false);
        assert!(held.picture() > 0. && held.picture() < 1.);
        assert_eq!(all.moment(1, t, t + secs(17.), false), held);
        assert!(all.arriving(t, t + secs(17.)), "still part way");
        all.pace(false, t + secs(9.));
        assert_eq!(all.moment(1, t, t + secs(31.), false), held);
        // Let go: they carry on from there, without a jump.
        all.pace(true, t + secs(31.));
        assert_eq!(all.moment(1, t, t + secs(31.), false), held);
        assert!(all.moment(1, t, t + secs(31.5), false).picture() > held.picture());
        assert!(all.showing(t), "their page is the same one");
        // Held since before the page was opened: a row seen there counts,
        // and arrives at once when let go.
        let mut all = Credits::default();
        all.pace(false, t + secs(5.));
        let since = t + secs(60.);
        all.hear(Event::Shown(1), since, since + secs(0.1));
        assert!(all.showing(since) && all.arriving(since, since + secs(0.1)));
        all.pace(true, since + secs(0.2));
        let m = all.moment(1, since, since + secs(0.2 + STEP + 0.2), false);
        assert!(m.picture() > 0.3 && m.picture() < 1., "{m:?}");
        // A row seen while held starts from the beginning once let go.
        let mut all = Credits::default();
        all.pace(false, t);
        all.hear(Event::Shown(0), t, t + secs(8.));
        all.hear(Event::Over(0, true), t, t + secs(8.));
        assert!(all.arriving(t, t + secs(8.)));
        all.pace(true, t + secs(8.));
        let m = all.moment(0, t, t + secs(8.), false);
        assert_eq!((m.picture(), m.hot), (0., 0.));
        assert!(all.moment(0, t, t + secs(8.4), false).picture() > 0.);
    }

    #[test]
    fn the_pointer_does_not_light_a_row_ahead_of_its_turn() {
        let t = Instant::now();
        let mut all = seen_at(t);
        // The pointer is on the last row as it comes into view.
        all.hear(Event::Over(2, true), t, t);
        let lit = |s: f32| -> f32 {
            let m = all.moment(2, t, t + secs(s), false);
            m.spots(&PEOPLE[2], ROW / 2.).iter().map(Spot::level).sum()
        };
        assert_eq!(lit(2. * STEP - 0.01), 0.);
        let first = lit(2. * STEP + 0.02);
        assert!(first > 0. && first < 0.05, "no pop: {first}");
        assert!(lit(2. * STEP + 0.5) > first * 5.);
    }

    #[test]
    fn the_arrival_plays_once_then_the_rows_are_simply_there() {
        let t = Instant::now();
        // The first visit: it plays, also for a row scrolled to later.
        let mut all = Credits::default();
        all.hear(Event::Shown(0), t, t);
        assert!(all.arriving(t, t + secs(0.5)) && !all.just_played(t, t + secs(0.5)));
        // One row has arrived: the others haven't been seen, so it isn't
        // remembered yet.
        assert!(!all.arriving(t, t + secs(9.)) && !all.just_played(t, t + secs(9.)));
        all.hear(Event::Shown(1), t, t + secs(20.));
        all.hear(Event::Shown(2), t, t + secs(20.));
        let late = all.moment(2, t, t + secs(20.1), false);
        assert!(late.picture() < 1. && all.arriving(t, t + secs(20.1)));
        assert!(!all.just_played(t, t + secs(21.)));
        assert!(all.just_played(t, t + secs(20.1 + ARRIVES + 2. * STEP)));
        // Left before the end and not remembered: due again, from the
        // start, on the next visit. Not on the visit it's playing on.
        let mut early = Credits::default();
        early.hear(Event::Shown(0), t, t);
        early.still_due(t);
        assert_eq!(early.arrival, Arrival::On(t));
        let back = t + secs(50.);
        early.still_due(back);
        assert_eq!(early.arrival, Arrival::Due);
        assert_eq!(early.moment(0, back, back, false), Moment::UNSEEN);
        early.hear(Event::Shown(0), back, back);
        assert!(early.arriving(back, back + secs(0.5)));
        // The next visit to the page: nothing arrives, it's all there,
        // with its glow, the pointer's light and the snow.
        let next = t + secs(100.);
        let before = all.moment(1, next, next, false);
        assert_eq!(
            (before.picture(), before.words(), before.blur()),
            (1., 1., 0.)
        );
        all.hear(Event::Shown(1), next, next + secs(0.1));
        all.hear(Event::Over(1, true), next, next + secs(0.1));
        assert!(!all.arriving(next, next + secs(0.2)) && all.showing(next));
        assert!(!all.just_played(next, next + secs(9.)));
        let (a, b) = (
            all.moment(1, next, next + secs(0.1), false),
            all.moment(1, next, next + secs(2.1), false),
        );
        for m in [a, b] {
            assert_eq!((m.picture(), m.words(), m.blur()), (1., 1., 0.));
        }
        assert!(b.snow > a.snow + 1.9 && b.hot > 0.9 && b.drift > a.drift);
        // Nothing changes as it says it's in view: no flicker.
        let lights =
            |m: Moment| m.painted(&PEOPLE[1], (640., ROW), ROW / 2., Round::default(), true);
        assert!(lights(before).is_some());
        assert_eq!(
            lights(before),
            lights(all.moment(1, next, next + secs(0.1), false))
        );
        // After a restart, for someone who has seen it: the same.
        let mut all = Credits::played();
        assert_eq!(all.moment(0, t, t, false).picture(), 1.);
        all.hear(Event::Shown(0), t, t);
        assert!(!all.arriving(t, t) && !all.just_played(t, t + secs(9.)));
        assert_eq!(all.moment(0, t, t + secs(0.3), false).words(), 1.);
    }

    #[test]
    fn the_rows_come_to_rest_and_wake_under_the_pointer() {
        let t = Instant::now();
        let mut all = seen_at(t);
        let end = t + secs(LIVELY + 0.01);
        assert!(all.lively(t, t) && all.lively(t, t + secs(LIVELY - 0.1)));
        assert!(!all.lively(t, end) && !all.arriving(t, end));
        // It slows down to a stop: no jolt, and it never goes back.
        let snow = |all: &Credits, s: f32| all.moment(2, t, t + secs(s), false).snow;
        let mut step = 0.11;
        for i in 0..50 {
            let next = snow(&all, (i + 1) as f32 * 0.1) - snow(&all, i as f32 * 0.1);
            assert!((-1e-4..=step + 1e-3).contains(&next), "{i}: {next}");
            step = next.max(0.);
        }
        assert_eq!(snow(&all, LIVELY), snow(&all, 60.));
        // Held at rest for a minute, then the pointer comes: it moves on
        // from where it was, while the pointer is there and as it sinks.
        all.pace(false, end);
        let still = snow(&all, 60.);
        all.hear(Event::Over(2, true), t, t + secs(60.));
        assert!(all.lively(t, t + secs(60.)));
        all.pace(true, t + secs(60.));
        assert!((snow(&all, 60.) - still).abs() < 1e-3);
        assert!(snow(&all, 62.) > still + 1.5 && all.lively(t, t + secs(62.)));
        all.hear(Event::Over(2, false), t, t + secs(62.));
        assert!(all.lively(t, t + secs(62.5)) && !all.lively(t, t + secs(64.)));
    }

    #[test]
    fn a_row_at_rest_keeps_the_picture_of_its_light() {
        let t = Instant::now();
        let mut all = seen_at(t);
        let light = |all: &Credits, s: f32, dark: bool| {
            let m = all.moment(1, t, t + secs(s), false);
            all.light(1, m, (640., ROW), Round::default(), dark)
                .unwrap()
        };
        assert_ne!(light(&all, 1., true), light(&all, 1.1, true));
        all.pace(false, t + secs(LIVELY));
        let rests = light(&all, 5., true);
        assert_eq!(rests, light(&all, 50., true), "not painted again");
        assert_ne!(rests, light(&all, 50., false), "another theme is");
        assert!(all
            .light(9, Moment::STILL, (640., ROW), Round::default(), true)
            .is_none());
    }

    #[test]
    fn reduce_motion_shows_everything_still() {
        let t = Instant::now();
        let mut all = Credits::default();
        // Not even seen yet: it's all there.
        let m = all.moment(1, t, t, true);
        assert_eq!((m.blur(), m.picture(), m.words(), m.snow), (0., 1., 1., 0.));
        all.hear(Event::Shown(1), t, t);
        all.hear(Event::Over(1, true), t, t);
        let round = Round::default();
        let a = all.moment(1, t, t + secs(1.), true).painted(
            &PEOPLE[1],
            (600., ROW),
            ROW / 2.,
            round,
            true,
        );
        let b = all.moment(1, t, t + secs(7.3), true).painted(
            &PEOPLE[1],
            (600., ROW),
            ROW / 2.,
            round,
            true,
        );
        assert!(a.is_some() && a == b, "the light doesn't move");
    }

    #[test]
    fn the_light_stays_inside_the_cards_round_corners() {
        let m = Moment {
            t: Some(1.2),
            ..Moment::STILL
        };
        let alpha = |round: Round, px: u32, py: u32| {
            let (w, _, rgba) = m
                .painted(&PEOPLE[0], (640., ROW), ROW / 2., round, true)
                .unwrap();
            rgba[((py * w + px) * 4 + 3) as usize]
        };
        let plain = Round::default();
        let top = Round {
            top: true,
            bottom: false,
        };
        let bottom = Round {
            top: false,
            bottom: true,
        };
        let last = (ROW / 3.).ceil() as u32 - 1;
        assert!(alpha(plain, 0, 0) > 10 && alpha(plain, 0, last) > 10);
        assert_eq!(alpha(top, 0, 0), 0);
        assert_eq!(alpha(bottom, 0, last), 0);
        // Only the corner goes: the rest of the edge is as it was.
        assert_eq!(alpha(top, 0, last), alpha(plain, 0, last));
        assert_eq!(alpha(top, 0, 6), alpha(plain, 0, 6));
        assert_eq!(alpha(top, 8, 0), alpha(plain, 8, 0));
        // Nothing to paint before it arrives.
        assert!(Moment::UNSEEN
            .painted(&PEOPLE[0], (640., ROW), ROW / 2., top, true)
            .is_none());
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let l = |c: Color| {
            let [r, g, b, _] = c.into_linear();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (l(a), l(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn words_stay_readable_on_the_light() {
        // Where the words start: past the picture and the gap after it.
        let words_from = PAD_X + FACE + 12.;
        // From when the words begin to show, to at rest; with the pointer
        // on the row and without; wherever the light has drifted to.
        let times = (3..=16).map(|i| i as f32 * 0.1).chain([60.]);
        for (t, hot, drift) in times.flat_map(|t| {
            [0., 1.]
                .into_iter()
                .flat_map(move |hot| [0., 1.3, 2.9, 4.4].map(|drift| (t, hot, drift)))
        }) {
            let m = Moment {
                t: Some(t),
                drift,
                hot,
                snow: 0.,
            };
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let k = Colors::new(mode);
                let inks = [k.text, mix(k.secondary, k.text, m.lift())];
                for who in &PEOPLE {
                    let (w, h, rgba) = m
                        .painted(who, (640., ROW), ROW / 2., Round::default(), k.dark)
                        .unwrap();
                    for py in 0..h {
                        for px in (words_from / 3.) as u32..w {
                            let p = &rgba[((py * w + px) * 4) as usize..][..4];
                            let light = Color::from_rgb8(p[0], p[1], p[2]);
                            let under = mix(k.card_inset, light, f32::from(p[3]) / 255.);
                            for ink in inks {
                                let c = contrast(ink, under);
                                assert!(c >= 4.5, "{mode:?} {} {m:?}: {c}", who.name);
                            }
                        }
                    }
                }
            }
        }
        // Nothing is lifted where there's no light.
        assert_eq!(Moment::UNSEEN.lift(), 0.);
    }

    #[test]
    fn pictures_are_round_and_fade_before_their_square_ends() {
        for (i, who) in PEOPLE.iter().enumerate() {
            let face = round_face(i).unwrap();
            assert_eq!(face.width(), (FACE * SHARP) as u32);
            assert_eq!(face.get_pixel(0, 0)[3], 0, "cut round");
            let (side, sharp) = drawn(face, 0.);
            assert_eq!(side, (BOX * SHARP) as u32);
            let alpha =
                |px: &[u8], side: u32, x: u32, y: u32| px[((y * side + x) * 4 + 3) as usize];
            assert_eq!(alpha(&sharp, side, side / 2, side / 2), 255);
            assert_eq!(alpha(&sharp, side, 2, side / 2), 0, "the margin is empty");
            for blur in [0.5, 3., SOFTEST] {
                let (side, soft) = drawn(face, blur);
                assert!(alpha(&soft, side, side / 2, side / 2) > 200, "{blur}");
                for at in 0..side {
                    for (x, y) in [(at, 0), (at, side - 1), (0, at), (side - 1, at)] {
                        assert_eq!(alpha(&soft, side, x, y), 0, "{blur} {x} {y}");
                    }
                }
            }
            // The colours go on under what's cut away: no dark rim.
            let whole = image::load_from_memory(who.picture)
                .unwrap()
                .resize_to_fill(
                    face.width(),
                    face.width(),
                    image::imageops::FilterType::Lanczos3,
                )
                .to_rgba8();
            assert_eq!(face.get_pixel(0, 0).0[..3], whole.get_pixel(0, 0).0[..3]);
            // Its middle is in the square's middle at every blur.
            for step in 0..=(SOFTEST / BLUR_STEP) as u32 {
                let (side, px) = drawn(face, step as f32 * BLUR_STEP);
                let across = |y: u32| {
                    let lit: Vec<u32> = (0..side).filter(|x| alpha(&px, side, *x, y) > 8).collect();
                    (lit[0], side - 1 - lit[lit.len() - 1])
                };
                let (left, right) = across(side / 2);
                assert!(left.abs_diff(right) <= 1, "{step}: {left} {right}");
            }
            // Out of focus pictures are kept only until it's in focus.
            assert!(portrait(i, 4.2).is_some());
            let kept = |i: usize| {
                let all = SOFT.lock().unwrap_or_else(|e| e.into_inner());
                all.as_ref().is_some_and(|m| m.keys().any(|k| k.0 == i))
            };
            assert!(kept(i));
            assert!(portrait(i, 0.).is_some());
            assert!(!kept(i));
        }
        assert!(portrait(PEOPLE.len(), 0.).is_none());
        forget();
    }

    #[test]
    fn snow_keeps_falling_inside_its_title() {
        let (w, h) = (67., 17.);
        let at = |t: f32| flakes(t, w, h).collect::<Vec<_>>();
        assert_eq!(at(3.), at(3.), "the same at the same moment");
        assert_ne!(at(3.), at(3.1));
        for t in [0., 0.4, 7., 250., 9000.] {
            let all = at(t);
            assert_eq!(all.len(), FLAKES as usize);
            for f in &all {
                assert!((-2. ..=h + 2.).contains(&f.y), "{t}: {f:?}");
                assert!((-3. ..=w + 3.).contains(&f.x), "{t}: {f:?}");
            }
            // They're spread over the title, not all in one place.
            let left = all.iter().filter(|f| f.x < w / 2.).count();
            assert!((4..=14).contains(&left), "{t}: {left}");
        }
        // A flake falls, then starts again from the top.
        let (mut fell, mut again) = (0, 0);
        for i in 0..400 {
            let (a, b) = (at(i as f32 * 0.1)[2], at((i + 1) as f32 * 0.1)[2]);
            if b.y > a.y {
                fell += 1;
            } else {
                assert!(b.y < a.y - h, "it only goes up to start again: {a:?} {b:?}");
                again += 1;
            }
        }
        assert!(fell > 300 && again > 5, "{fell} {again}");
        // The title's round ends: its corners are outside, its middle in.
        assert!(in_pill(0.5, 0.5, w, h) < 0. && in_pill(w - 0.5, h - 0.5, w, h) < 0.);
        assert!(in_pill(w / 2., h / 2., w, h) > 8. && in_pill(1., h / 2., w, h) > 0.);
    }
}
