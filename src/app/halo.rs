//! What a face check looks like: the face icon starts out of focus over a
//! soft light, gets sharper while the camera looks, and comes into focus as
//! Sauron recognises the person. Then it melts into a tick and the light
//! opens out in green. A check that fails goes back out of focus.
//!
//! While enrolling, a round mirror of the camera takes the icon's place,
//! inside a soft band of light that fills in where the head has turned.
//!
//! iced can blur nothing itself, so the icon is drawn here at the blur
//! asked for (each kept while a check shows, see [`forget`]) and the light
//! is one small picture, scaled up. Like the rest of the interface both are
//! a pure function of time: the app redraws them while they move.
use super::Msg;
use crate::theme::{alpha, mix, rgb, Colors};
use iced::{
    mouse,
    widget::{
        canvas::{self, path::Arc, stroke, Frame, Geometry, Path, Stroke},
        image::Handle,
    },
    Color, Point, Radians, Rectangle, Renderer, Theme,
};
use sauron::face::session;
use std::{
    collections::HashMap,
    f32::consts::{FRAC_PI_2, TAU},
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The camera is looking for a face.
    Looking,
    /// The camera is hidden; waiting for it to be shown.
    Hidden,
    /// The face check succeeded.
    Matched,
    /// The face check failed.
    Failed,
}

/// How long the icon takes to come into focus (or to lose it) before the
/// answer replaces it.
const TURNS: f32 = 0.45;
/// How long the light takes to open out once the person is recognised.
const BURST: f32 = 1.5;
/// Nothing of an answer moves any more after this long.
pub const SETTLES: Duration = Duration::from_millis(2100);

/// The face check's sheet stays this long once the person is recognised,
/// then takes [`LEAVES`] to go. The folders are already open by then.
const STAYS: Duration = Duration::from_millis(1350);
const LEAVES: Duration = Duration::from_millis(500);

/// Side of the square the icon is drawn in: room for its widest blur.
pub const BOX: f32 = 200.;
/// The icon's size, and the size of the signs that answer.
const FACE: f32 = 112.;
const SIGN: f32 = 64.;
/// The icon's blur when it's fully out of focus.
const SOFTEST: f32 = 17.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Face,
    Tick,
    Wrong,
    CameraOff,
}

/// One icon as it shows now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub glyph: Glyph,
    pub blur: f32,
    pub opacity: f32,
}

/// Light from three soft spots, or `burst` seconds into opening out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glow {
    colours: [Color; 3],
    level: f32,
    burst: Option<f32>,
}

/// A face check at one moment.
#[derive(Clone, Copy)]
pub struct Face {
    pub kind: Kind,
    /// Seconds since `kind` last changed.
    pub since: f32,
    /// What it was before, and for how many seconds.
    pub from: Option<(Kind, f32)>,
    /// Seconds on the app's clock, for the light's slow drift.
    pub t: f32,
    /// Reduce motion: everything is where it ends up. Only the light still
    /// breathes while the camera looks, to say that it's busy.
    pub calm: bool,
    pub k: Colors,
}

fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

/// How far in focus the icon is after looking for `s` seconds.
fn focus(s: f32) -> f32 {
    0.55 * (1. - (-1.6 * s).exp())
}

/// The light's colours: Sauron's clay with the rose and sand beside it, or
/// the same around another accent.
pub(super) fn colours(kind: Kind) -> [Color; 3] {
    let three = |a, b, c| [rgb(a), rgb(b), rgb(c)];
    match kind {
        Kind::Looking => match crate::theme::accent() {
            sauron::config::Accent::Clay => three(0xec784e, 0xd64668, 0xe8a45c),
            other => {
                let accent = rgb(crate::theme::accent_colors(other).0);
                [
                    accent,
                    mix(accent, rgb(0xd64668), 0.25),
                    mix(accent, Color::WHITE, 0.3),
                ]
            }
        },
        Kind::Hidden => three(0xe2a046, 0xc8783c, 0xecbe6e),
        Kind::Matched => three(0x60c480, 0x46a896, 0xcebe68),
        Kind::Failed => three(0xce484e, 0xa03c5a, 0xbe6046),
    }
}

fn level(kind: Kind) -> f32 {
    match kind {
        Kind::Looking => 0.6,
        Kind::Hidden => 0.35,
        Kind::Matched => 0.4,
        Kind::Failed => 0.3,
    }
}

impl Face {
    /// A sign of its own, with nothing before it.
    pub fn still(kind: Kind, k: Colors) -> Self {
        Self {
            kind,
            since: 60.,
            from: None,
            t: 0.,
            calm: true,
            k,
        }
    }

    /// Seconds until the answer takes the icon's place.
    fn turns(&self) -> f32 {
        match (self.kind, self.from) {
            (Kind::Matched | Kind::Failed, Some((Kind::Looking, _))) if !self.calm => TURNS,
            _ => 0.,
        }
    }

    /// The state whose words show, and how far in they have come: an
    /// answer isn't said before its sign shows.
    pub fn says(&self) -> (Kind, f32) {
        if self.calm {
            return (self.kind, 1.);
        }
        let s = self.since - self.turns();
        match self.from {
            Some((before, _)) if s < 0. => (before, 1.),
            _ => (self.kind, ease(s / 0.35)),
        }
    }

    pub fn glyphs(&self) -> Vec<Shown> {
        let sign = |kind| match kind {
            Kind::Looking => Glyph::Face,
            Kind::Hidden => Glyph::CameraOff,
            Kind::Matched => Glyph::Tick,
            Kind::Failed => Glyph::Wrong,
        };
        let face = |f: f32, opacity: f32| Shown {
            glyph: Glyph::Face,
            blur: (1. - f) * SOFTEST,
            opacity: (0.5 + 0.5 * f) * opacity,
        };
        if self.calm {
            return vec![match self.kind {
                Kind::Looking => face(1., 1.),
                kind => Shown {
                    glyph: sign(kind),
                    blur: 0.,
                    opacity: 1.,
                },
            }];
        }
        let turns = self.turns();
        let s = self.since - turns;
        let mut shown = Vec::with_capacity(2);
        // What was there comes into focus, or loses it, then melts away.
        if let Some((before, lasted)) = self.from {
            let gone = ease(s / 0.3);
            if before == Kind::Looking {
                let was = focus(lasted);
                let ends = if self.kind == Kind::Matched { 1. } else { 0.05 };
                let f = if turns > 0. {
                    was + (ends - was) * ease(self.since / turns)
                } else {
                    was * (1. - gone)
                };
                let mut out = face(f, 1. - gone);
                out.blur += 12. * gone;
                shown.push(out);
            } else {
                shown.push(Shown {
                    glyph: sign(before),
                    blur: 14. * gone,
                    opacity: 1. - gone,
                });
            }
        }
        if self.kind == Kind::Looking {
            // It keeps searching for the sharpest picture, a little.
            let hunts = 0.06 * (self.since * 1.9).sin() * ease(self.since - 1.);
            shown.push(face(focus(self.since) + hunts, ease(self.since / 0.4)));
        } else {
            let come = ease((s - 0.08) / 0.5);
            shown.push(Shown {
                glyph: sign(self.kind),
                blur: 14. * (1. - come),
                opacity: come,
            });
        }
        shown.retain(|g| g.opacity > 0.01);
        shown
    }

    fn glow(&self) -> Glow {
        let s = if self.calm {
            60.
        } else {
            self.since - self.turns()
        };
        let (mut c, mut l) = (colours(self.kind), level(self.kind));
        let before = self.from.map(|(k, _)| (colours(k), level(k)));
        let come = 1. - (-5. * s.max(0.)).exp();
        match before {
            Some((c0, l0)) => {
                for (c, c0) in c.iter_mut().zip(c0) {
                    *c = mix(c0, *c, come);
                }
                l = l0 + (l - l0) * come;
            }
            None => l *= come,
        }
        if self.kind == Kind::Looking || s < 0. {
            l *= 1. + 0.06 * (self.t * 1.7).sin();
        }
        Glow {
            colours: c,
            level: l,
            burst: (self.kind == Kind::Matched && !self.calm && (0. ..BURST).contains(&s))
                .then_some(s / BURST),
        }
    }

    /// How far the light wanders from its place: only while the camera
    /// looks, and it comes back to rest from wherever it was.
    fn wander(&self) -> f32 {
        match (self.kind, self.from) {
            _ if self.calm => 0.,
            (Kind::Looking, _) => ease(self.since / 1.5),
            (_, Some((Kind::Looking, lasted))) => {
                ease(lasted / 1.5) * (1. - ease(self.since / 0.8))
            }
            _ => 0.,
        }
    }

    /// The light, as a picture to lay behind `place`.
    pub fn light(&self, place: Place, band: Option<&Band>) -> Handle {
        let g = self.glow();
        let (cx, cy, z) = (place.width / 2., place.cy, place.spread);
        let t = self.t;
        let away = self.wander();
        let (side, up) = (away * z, |c: f32| z * (1. + away * (c - 1.)));
        let mut spots = vec![
            Spot::new(cx, cy, 150. * z, g.colours[1], g.level * 0.5),
            Spot::new(
                cx - 24. * side * (t * 0.9).sin(),
                cy + 18. * up((t * 0.7).cos()),
                105. * z,
                g.colours[0],
                g.level * 0.7,
            ),
            Spot::new(
                cx + 26. * side * (t * 0.8).sin(),
                cy - 14. * up((t * 1.1).cos()),
                80. * z,
                g.colours[2],
                g.level * 0.55,
            ),
        ];
        if let Some(p) = g.burst {
            let q = 1. - (1. - p).powi(3);
            for (i, c) in colours(Kind::Matched).into_iter().enumerate() {
                let a = i as f32 * 2.09 + 0.6;
                spots.push(Spot::new(
                    cx + q * 95. * z * a.cos(),
                    cy + q * 60. * z * a.sin(),
                    (60. + 150. * q) * z,
                    c,
                    0.75 * (1. - p).powf(1.4),
                ));
            }
        }
        paint(place, &spots, band, self.k.dark)
    }
}

/// Where a light goes on a sheet: the picture's size, how far down its
/// middle is, and its reach (1 fills a face check's own sheet).
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub width: f32,
    pub height: f32,
    pub cy: f32,
    pub spread: f32,
}

/// One soft round light.
pub struct Spot {
    x: f32,
    y: f32,
    r: f32,
    colour: Color,
    level: f32,
}

impl Spot {
    pub fn new(x: f32, y: f32, r: f32, colour: Color, level: f32) -> Self {
        Self {
            x,
            y,
            r,
            colour,
            level,
        }
    }
}

/// A soft band of light round a circle.
pub struct Band {
    /// Its strength in each direction, clockwise from the right.
    pub lit: Vec<f32>,
    pub radius: f32,
    pub colour: Color,
}

impl Band {
    /// A band that has filled this far, from the top.
    pub fn filled(share: f32, radius: f32, colour: Color) -> Self {
        const N: usize = 72;
        let lit = (0..N)
            .map(|i| {
                let along = (i as f32 / N as f32 + 0.25).fract();
                ((share - along) * N as f32).clamp(0., 1.)
            })
            .collect();
        Self {
            lit,
            radius,
            colour,
        }
    }

    /// Its strength at `angle`, smoothed so no two directions show apart.
    fn at(&self, angle: f32) -> f32 {
        let n = self.lit.len();
        if n == 0 {
            return 0.;
        }
        let x = (angle / TAU).rem_euclid(1.) * n as f32;
        let (mut sum, mut all) = (0., 0.);
        for d in -3i32..=4 {
            let i = x.floor() as i32 + d;
            let w = (-(i as f32 - x).powi(2) / 4.).exp();
            sum += w * self.lit[i.rem_euclid(n as i32) as usize];
            all += w;
        }
        sum / all
    }
}

/// How bright a soft spot is at `u` of its radius.
fn falloff(u: f32) -> f32 {
    if u >= 1. {
        0.
    } else {
        (1. - u * u).powi(3)
    }
}

/// The light is painted this much smaller than it shows.
const SMALLER: f32 = 3.;

/// Its lights added together, on nothing.
pub(super) fn paint(place: Place, spots: &[Spot], band: Option<&Band>, dark: bool) -> Handle {
    let (w, h, rgba) = pixels(place, spots, band, dark, SMALLER);
    Handle::from_rgba(w, h, rgba)
}

/// The same with a pixel for each point, for a window drawn without a
/// graphics card: a smaller picture scaled up there lands a little off.
pub(super) fn paint_whole(place: Place, spots: &[Spot], dark: bool) -> Handle {
    let (w, h, rgba) = pixels(place, spots, None, dark, 1.);
    Handle::from_rgba(w, h, rgba)
}

/// The same light, as pixels, each `step` points wide: the picture's width
/// and height, then its colours.
fn pixels(
    place: Place,
    spots: &[Spot],
    band: Option<&Band>,
    dark: bool,
    step: f32,
) -> (u32, u32, Vec<u8>) {
    let w = (place.width / step).ceil().max(1.) as u32;
    let h = (place.height / step).ceil().max(1.) as u32;
    let (sx, sy) = (place.width / w as f32, place.height / h as f32);
    // On a light sheet the same colours stain more than they glow.
    let much = if dark { 1. } else { 0.7 };
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for py in 0..h {
        for px in 0..w {
            let (x, y) = ((px as f32 + 0.5) * sx, (py as f32 + 0.5) * sy);
            let (mut c, mut a) = ([0f32; 3], 0f32);
            let mut add = |colour: Color, v: f32| {
                c[0] += colour.r * v;
                c[1] += colour.g * v;
                c[2] += colour.b * v;
                a += v;
            };
            for s in spots {
                let d = ((x - s.x).powi(2) + (y - s.y).powi(2)).sqrt();
                let v = falloff(d / s.r) * s.level;
                if v > 0. {
                    add(s.colour, v);
                }
            }
            if let Some(b) = band {
                let (dx, dy) = (x - place.width / 2., y - place.cy);
                let off = ((dx * dx + dy * dy).sqrt() - b.radius).abs();
                if off < 34. {
                    let v = b.at(dy.atan2(dx));
                    add(b.colour, v * 0.6 * falloff(off / 34.));
                    add(
                        mix(b.colour, Color::WHITE, 0.35),
                        v * 0.3 * falloff(off / 18.),
                    );
                }
            }
            let whole = a.max(1e-4);
            for v in c {
                rgba.push(((v / whole).min(1.) * 255. + 0.5) as u8);
            }
            // Lights that meet never quite cover what's behind them, so the
            // icon stays readable in the middle.
            let a = 0.8 * (1. - (-a * much).exp());
            rgba.push((a * 255. + 0.5) as u8);
        }
    }
    (w, h, rgba)
}

/// The icon's lines, on a 24-unit grid.
fn outline(glyph: Glyph) -> Option<tiny_skia::Path> {
    let mut b = tiny_skia::PathBuilder::new();
    let mut lines = |list: &[&[(f32, f32)]]| {
        for points in list {
            b.move_to(points[0].0, points[0].1);
            for p in &points[1..] {
                b.line_to(p.0, p.1);
            }
        }
    };
    match glyph {
        Glyph::Face => {
            lines(&[&[(9., 9.8), (9., 10.2)], &[(15., 9.8), (15., 10.2)]]);
            // Its corners, turned round the middle.
            for (x, y) in [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)] {
                let p = |px: f32, py: f32| (12. + (px - 12.) * x, 12. + (py - 12.) * y);
                let (from, up, c1, c2, over, to) = (
                    p(4., 8.),
                    p(4., 6.5),
                    p(4., 5.12),
                    p(5.12, 4.),
                    p(6.5, 4.),
                    p(8., 4.),
                );
                b.move_to(from.0, from.1);
                b.line_to(up.0, up.1);
                b.cubic_to(c1.0, c1.1, c2.0, c2.1, over.0, over.1);
                b.line_to(to.0, to.1);
            }
            b.move_to(9., 14.6);
            b.cubic_to(9.8, 15.5, 10.8, 16., 12., 16.);
            b.cubic_to(13.2, 16., 14.2, 15.5, 15., 14.6);
        }
        Glyph::Tick => lines(&[&[(5.5, 12.5), (9.8, 16.8), (18.5, 8.)]]),
        Glyph::Wrong => {
            lines(&[&[(12., 7.5), (12., 13.)], &[(12., 16.4), (12., 16.6)]]);
            b.push_circle(12., 12., 8.5);
        }
        Glyph::CameraOff => lines(&[
            &[(3.5, 3.5), (20.5, 20.5)],
            &[
                (10.5, 6.),
                (14., 6.),
                (16., 8.),
                (16., 11.5),
                (21., 8.5),
                (21., 17.5),
            ],
            &[
                (15.5, 17.5),
                (14., 18.),
                (5., 18.),
                (3., 16.),
                (3., 8.),
                (5., 6.),
            ],
        ]),
    }
    b.finish()
}

/// Blurs closer together than this look the same.
const BLUR_STEP: f32 = 0.35;

type Drawn = (Glyph, u8, [u8; 3]);

/// The icons drawn so far.
static ICONS: Mutex<Option<HashMap<Drawn, Handle>>> = Mutex::new(None);

/// No face check shows any more: its pictures go.
pub fn forget() {
    *ICONS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub(super) fn ink(glyph: Glyph, dark: bool) -> [u8; 3] {
    match (glyph, dark) {
        (Glyph::Face, true) => [0xff, 0xf1, 0xe8],
        (Glyph::Face, false) => [0x5a, 0x33, 0x24],
        (Glyph::Tick, true) => [0xc9, 0xf2, 0xd4],
        (Glyph::Tick, false) => [0x1f, 0x62, 0x37],
        (Glyph::Wrong, true) => [0xff, 0xd0, 0xc8],
        (Glyph::Wrong, false) => [0x96, 0x22, 0x18],
        (Glyph::CameraOff, true) => [0xff, 0xe0, 0xb0],
        (Glyph::CameraOff, false) => [0x7a, 0x47, 0x00],
    }
}

/// The icon at this blur, in a square of [`BOX`].
pub fn icon(glyph: Glyph, blur: f32, dark: bool) -> Handle {
    let step = (blur.max(0.) / BLUR_STEP).round().min(250.) as u8;
    let ink = ink(glyph, dark);
    let mut kept = ICONS.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_default()
        .entry((glyph, step, ink))
        .or_insert_with(|| draw(glyph, f32::from(step) * BLUR_STEP, ink))
        .clone()
}

fn draw(glyph: Glyph, blur: f32, ink: [u8; 3]) -> Handle {
    let face = glyph == Glyph::Face;
    let pen = Pen {
        side: BOX,
        size: if face { FACE } else { SIGN },
        width: if face { 1.35 } else { 1.7 },
        dashes: None,
    };
    stroked(outline(glyph), pen, blur, ink)
}

/// How an icon on a 24-unit grid is drawn: the square it's in, its own
/// size in the middle of that, and its lines.
pub(super) struct Pen {
    pub side: f32,
    pub size: f32,
    pub width: f32,
    pub dashes: Option<[f32; 2]>,
}

/// An icon's lines in this colour, at this blur.
pub(super) fn stroked(path: Option<tiny_skia::Path>, pen: Pen, blur: f32, ink: [u8; 3]) -> Handle {
    // The softer it is, the fewer pixels it needs.
    let scale = if blur < 1.5 {
        2.
    } else if blur < 5. {
        1.
    } else {
        0.5
    };
    let side = (pen.side * scale) as u32;
    let mut shape = vec![0u8; (side * side) as usize];
    if let (Some(mut img), Some(path)) = (tiny_skia::Pixmap::new(side, side), path) {
        let paint = tiny_skia::Paint {
            anti_alias: true,
            ..Default::default()
        };
        let line = tiny_skia::Stroke {
            width: pen.width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            dash: pen
                .dashes
                .and_then(|d| tiny_skia::StrokeDash::new(d.to_vec(), 0.)),
            ..Default::default()
        };
        let z = pen.size * scale / 24.;
        let edge = (pen.side - pen.size) / 2. * scale;
        let place = tiny_skia::Transform::from_row(z, 0., 0., z, edge, edge);
        img.stroke_path(&path, &paint, &line, place, None);
        for (to, p) in shape.iter_mut().zip(img.pixels()) {
            *to = p.alpha();
        }
    }
    if blur > 0. {
        if let Some(sharp) = image::GrayImage::from_raw(side, side, shape.clone()) {
            shape = image::imageops::blur(&sharp, blur * scale).into_raw();
        }
    }
    let [r, g, b] = ink;
    let rgba: Vec<u8> = shape.into_iter().flat_map(|a| [r, g, b, a]).collect();
    Handle::from_rgba(side, side, rgba)
}

/// The sheet of a face unlock that worked, on its way out. The folders are
/// open and the app has moved on: this is only what's still seen of it.
#[derive(Clone, Debug)]
pub struct Leaving {
    /// When the person was recognised.
    pub at: Instant,
    pub from: Option<(Kind, f32)>,
    /// The one item it opened, if not every folder.
    pub item: Option<String>,
    /// When it starts to go.
    goes: Instant,
}

impl Leaving {
    pub fn new(at: Instant, from: Option<(Kind, f32)>, item: Option<String>, now: Instant) -> Self {
        Self {
            at,
            from,
            item,
            goes: now.max(at + STAYS),
        }
    }

    pub fn going(&self, now: Instant) -> bool {
        now >= self.goes
    }

    pub fn over(&self, now: Instant) -> bool {
        now >= self.goes + LEAVES
    }

    /// How much of it is left.
    pub fn left(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.goes).as_secs_f32();
        1. - ease(gone / LEAVES.as_secs_f32())
    }
}

/// Side of the enrollment's square, and the round camera mirror inside it.
pub const SCAN_SIZE: f32 = 236.;
pub const MIRROR: f32 = 164.;
/// The middle of the band of light round the mirror.
pub const BAND: f32 = 99.;
/// How long a direction takes to light up once seen.
const GROW: f32 = 0.6;

/// The running enrollment as the app last saw it.
#[derive(Default)]
pub struct Scan {
    pub seq: u64,
    /// The round mirror's newest picture.
    pub image: Option<Handle>,
    pub progress: session::Progress,
    /// When each direction was seen, so it can light up softly.
    pub lit_at: Vec<Option<Instant>>,
}

impl Scan {
    pub fn update(&mut self, view: session::View, now: Instant) {
        self.seq = view.seq;
        if let Some(preview) = view.preview {
            self.image = Some(Handle::from_rgba(
                preview.size,
                preview.size,
                preview.rgba.clone(),
            ));
        }
        self.lit_at.resize(view.progress.lit.len(), None);
        for (at, &lit) in self.lit_at.iter_mut().zip(&view.progress.lit) {
            if lit && at.is_none() {
                *at = Some(now);
            } else if !lit {
                *at = None;
            }
        }
        self.progress = view.progress;
    }

    /// The band of light now; at once as bright as it gets when `calm`.
    pub fn band(&self, now: Instant, calm: bool) -> Band {
        let lit = self
            .lit_at
            .iter()
            .map(|at| match at {
                None => 0.,
                Some(_) if calm => 1.,
                Some(at) => ease(now.saturating_duration_since(*at).as_secs_f32() / GROW),
            })
            .collect();
        Band {
            lit,
            radius: BAND,
            colour: colours(Kind::Looking)[0],
        }
    }
}

/// The whole band, in green: the enrollment is done.
pub fn whole_band() -> Band {
    Band {
        lit: vec![1.; 8],
        radius: BAND,
        colour: colours(Kind::Matched)[0],
    }
}

/// The clay (or accent) the light is made of.
pub fn warm() -> Color {
    colours(Kind::Looking)[0]
}

/// A thin circle, with the part of it from the top that's done drawn over.
pub struct Circle {
    pub radius: f32,
    /// 0 to 1.
    pub done: f32,
    pub k: Colors,
}

impl canvas::Program<Msg> for Circle {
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
        let c: Point = frame.center();
        let line = |color: Color, width: f32| {
            Stroke::default()
                .with_color(color)
                .with_width(width)
                .with_line_cap(stroke::LineCap::Round)
        };
        let ink = if self.k.dark {
            rgb(0xffe2d0)
        } else {
            Color {
                a: 1.,
                ..self.k.accent
            }
        };
        frame.stroke(
            &Path::circle(c, self.radius),
            line(alpha(ink, 0.28 * self.k.text.a), 1.4),
        );
        if self.done > 0.002 {
            let round = Path::new(|b| {
                b.arc(Arc {
                    center: c,
                    radius: self.radius,
                    start_angle: Radians(-FRAC_PI_2),
                    end_angle: Radians(-FRAC_PI_2 + TAU * self.done.min(1.)),
                });
            });
            frame.stroke(&round, line(alpha(ink, 0.9 * self.k.text.a), 2.4));
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sauron::config::ThemeMode;

    fn face(kind: Kind, since: f32, from: Option<(Kind, f32)>) -> Face {
        Face {
            kind,
            since,
            from,
            t: 20. + since,
            calm: false,
            k: Colors::new(ThemeMode::Dark),
        }
    }

    fn pixels(h: &Handle) -> (u32, &[u8]) {
        match h {
            Handle::Rgba { width, pixels, .. } => (*width, pixels),
            _ => panic!("an RGBA picture"),
        }
    }

    #[test]
    fn it_gets_sharper_while_looking_and_sharp_once_recognised() {
        let blur = |f: Face| {
            f.glyphs()
                .iter()
                .find(|g| g.glyph == Glyph::Face)
                .unwrap()
                .blur
        };
        let start = blur(face(Kind::Looking, 0.1, None));
        let later = blur(face(Kind::Looking, 3., None));
        assert!(start > 14. && later < 10. && later > 5., "{start} {later}");
        let was = Some((Kind::Looking, 3.));
        // No jump as the answer comes, then sharp, and only then the tick.
        assert!((blur(face(Kind::Matched, 0., was)) - later).abs() < 1.2);
        let sharp = face(Kind::Matched, TURNS, was);
        assert!(blur(sharp) < 0.01, "{:?}", sharp.glyphs());
        assert_eq!(sharp.glyphs().len(), 1);
        assert_eq!(face(Kind::Matched, 0.2, was).says().0, Kind::Looking);
        let done = face(Kind::Matched, 1.5, was);
        let tick = Shown {
            glyph: Glyph::Tick,
            blur: 0.,
            opacity: 1.,
        };
        assert_eq!(done.glyphs(), [tick]);
        assert_eq!(done.says(), (Kind::Matched, 1.));
        // Not recognised: out of focus again, then the sign.
        let lost = blur(face(Kind::Failed, TURNS, was));
        assert!(lost > 15., "{lost}");
        assert_eq!(face(Kind::Failed, 2., was).glyphs()[0].glyph, Glyph::Wrong);
    }

    #[test]
    fn reduce_motion_shows_each_state_as_it_ends() {
        for kind in [Kind::Looking, Kind::Hidden, Kind::Matched, Kind::Failed] {
            let calm = |since, t| Face {
                calm: true,
                t,
                ..face(kind, since, Some((Kind::Looking, 1.)))
            };
            assert_eq!(calm(0., 0.).glyphs(), calm(9., 5.).glyphs());
            assert_eq!(calm(0., 0.).glyphs()[0].blur, 0.);
            assert_eq!(calm(0., 0.).says(), (kind, 1.));
            assert!(calm(0., 0.).glow().burst.is_none());
            // Only the light says the camera is busy.
            let breathes = calm(0., 0.).glow() != calm(0., 1.).glow();
            assert_eq!(breathes, kind == Kind::Looking);
            assert_eq!(calm(5., 5.).wander(), 0.);
        }
    }

    #[test]
    fn an_answer_stops_moving() {
        for kind in [Kind::Matched, Kind::Failed] {
            let at = |s| face(kind, s, Some((Kind::Looking, 3.)));
            let end = SETTLES.as_secs_f32();
            assert_eq!(at(end).glyphs(), at(end + 5.).glyphs());
            assert_eq!(at(end).wander(), 0.);
            // And it starts from where the light was while looking.
            let before = face(Kind::Looking, 3., None).wander();
            assert_eq!(at(0.).wander(), before);
            assert_eq!(face(Kind::Looking, 0., Some((kind, 9.))).wander(), 0.);
            let (a, b) = (at(end).glow(), at(end + 5.).glow());
            assert!((a.level - b.level).abs() < 0.004 && a.burst.is_none());
        }
    }

    #[test]
    fn the_light_is_in_the_middle_and_gone_at_the_edges() {
        let place = Place {
            width: 440.,
            height: 340.,
            cy: 122.,
            spread: 1.,
        };
        let light = face(Kind::Looking, 3., None).light(place, None);
        let (w, px) = pixels(&light);
        let at =
            |x: f32, y: f32| px[((y / SMALLER) as u32 * w + (x / SMALLER) as u32) as usize * 4 + 3];
        assert!((90..204).contains(&at(220., 122.)));
        for (x, y) in [(1., 1.), (438., 1.), (1., 122.), (438., 122.), (220., 338.)] {
            assert_eq!(at(x, y), 0, "{x} {y}");
        }
    }

    #[test]
    fn a_blurred_icon_is_softer_and_kept_until_forgotten() {
        let peak = |h: &Handle| *pixels(h).1.iter().skip(3).step_by(4).max().unwrap();
        for glyph in [Glyph::Face, Glyph::Tick, Glyph::Wrong, Glyph::CameraOff] {
            for dark in [true, false] {
                let (sharp, soft) = (icon(glyph, 0., dark), icon(glyph, 14., dark));
                assert_eq!(peak(&sharp), 255, "{glyph:?}");
                assert!((4..120).contains(&peak(&soft)), "{glyph:?} {}", peak(&soft));
                // Nothing of it is cut off at the square's edge.
                let (w, px) = pixels(&soft);
                assert!((0..w as usize).all(|x| px[x * 4 + 3] <= 2), "{glyph:?}");
            }
        }
    }

    #[test]
    fn the_band_is_continuous_and_lit_only_where_seen() {
        let mut lit = vec![0.; 72];
        lit[..18].fill(1.);
        let band = Band {
            lit,
            radius: BAND,
            colour: warm(),
        };
        assert!(band.at(0.8) > 0.99);
        assert!(band.at(4.) < 0.01);
        let step = |i: usize| band.at(i as f32 / 720. * TAU);
        for i in 0..720 {
            assert!((step(i) - step(i + 1)).abs() < 0.05, "{i}");
        }
        // Filling starts at the top and goes round.
        let quarter = Band::filled(0.25, 66., warm());
        assert!(quarter.at(-0.8) > 0.9 && quarter.at(2.) < 0.05);
        assert!(Band::filled(1., 66., warm()).at(-FRAC_PI_2 - 0.1) > 0.95);
        assert!(Band::filled(0., 66., warm()).lit.iter().all(|&v| v == 0.));
    }

    #[test]
    fn the_sheet_stays_a_moment_then_leaves() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        // Recognised just now: long enough to see it.
        let l = Leaving::new(t, None, None, t);
        assert!(!l.going(t + ms(1300)) && l.left(t + ms(1300)) == 1.);
        assert!(l.going(t + STAYS) && l.over(t + STAYS + LEAVES));
        assert!(l.left(t + STAYS + LEAVES) < 0.001);
        // Opening took longer than that: it goes at once.
        assert!(Leaving::new(t, None, None, t + ms(4000)).going(t + ms(4000)));
    }
}
