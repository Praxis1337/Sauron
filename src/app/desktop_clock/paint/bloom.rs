//! Drawing Bloom: the light in the cover's colours, things melting into one
//! another through a blur, and the arrows on either side of the music.
use super::super::{
    bloom::{Button, Colour, Melting, Shine, Side},
    moment::{way_tones, Going},
    notify::BannerLight,
    spark::Lit,
};
use super::{
    canvas::{Canvas, Fonts},
    compose::{blend, lay, Drawn},
    media_card::toggle_glyph,
};
use crate::theme::Colors;
use iced::Color;
use tiny_skia::{
    FilterQuality, GradientStop, IntRect, Mask, Paint, Pixmap, PixmapPaint, Point, RadialGradient,
    Rect, SpreadMode, Transform,
};

/// How far apart back, pause and next are.
pub(super) const ARROW: f32 = 24.;
/// How bright what's under words may be on the dark island, and how dark on
/// the light one (relative luminance): they read at 4.5:1 at least.
const DARK_MOST: f32 = 0.115;
const LIGHT_LEAST: f32 = 0.52;

/// How bright a colour looks, from 0 to 1 (WCAG's relative luminance).
fn luminance(c: Colour) -> f32 {
    let [r, g, b] = c.map(|v| {
        let v = v / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// `c` as light behind words: deep on the dark island, pale on the light
/// one, as much as it takes for them to read.
pub(super) fn behind_words(c: Colour, dark: bool) -> Colour {
    if dark {
        let mut c = c.map(|v| v * 0.7);
        while luminance(c) > DARK_MOST {
            c = c.map(|v| v * 0.95);
        }
        c
    } else {
        let mut c = c.map(|v| v + (255. - v) * 0.4);
        while luminance(c) < LIGHT_LEAST {
            c = c.map(|v| v + (255. - v) * 0.08);
        }
        c
    }
}

/// `c` with some of `with` in it.
fn toward(c: Colour, with: Colour, much: f32) -> Colour {
    std::array::from_fn(|i| c[i] + (with[i] - c[i]) * much)
}

pub(super) fn ink(c: Colour, a: f32) -> Color {
    let [r, g, b] = c.map(|v| v / 255.);
    Color { r, g, b, a }
}

/// Light of colour `c` round `(x, y)`, gone `r` away.
pub(super) fn glow(img: &mut Pixmap, (x, y): (f32, f32), r: f32, c: Colour, a: f32) {
    if a < 0.004 || r <= 0. {
        return;
    }
    let (w, h) = (img.width() as f32, img.height() as f32);
    let area = Rect::from_ltrb(
        (x - r).floor().max(0.),
        (y - r).floor().max(0.),
        (x + r).ceil().min(w),
        (y + r).ceil().min(h),
    );
    let [red, green, blue] = c.map(|v| v.round() as u8);
    let stop = |at, much: f32| {
        let a = (a * much).min(1.) * 255.;
        let c = tiny_skia::Color::from_rgba8(red, green, blue, a.round() as u8);
        GradientStop::new(at, c)
    };
    let middle = Point::from_xy(x, y);
    let shader = RadialGradient::new(
        middle,
        middle,
        r,
        vec![stop(0., 1.), stop(0.5, 0.45), stop(1., 0.)],
        SpreadMode::Pad,
        Transform::identity(),
    );
    if let (Some(area), Some(shader)) = (area, shader) {
        let paint = Paint {
            shader,
            anti_alias: false,
            ..Paint::default()
        };
        img.fill_rect(area, &paint, Transform::identity(), None);
    }
}

/// The light on the pill from `x0`, `iw` wide, its middle at `cy`: a little
/// round the music (its cover's middle at `music`), as far out as `out`,
/// and, with `all`, all over as a song changes.
pub(super) fn light(
    img: &mut Pixmap,
    k: &Colors,
    s: &Shine,
    (x0, iw, cy): (f32, f32, f32),
    music: f32,
    out: f32,
    all: bool,
) {
    let deep = s.tones.map(|c| behind_words(c, k.dark));
    glow(img, (music, cy), 44., deep[0], s.rest * 1.35 * out);
    glow(img, (music + 38., cy), 40., deep[1], s.rest * out);
    if all {
        wash(img, k, s, (x0, iw, cy), out);
    }
    let cream = [255., 236., 220.];
    let hot = toward(s.tones[0], cream, 0.45);
    glow(img, (music, cy), 24., hot, 0.75 * s.flash * out);
}

/// What lights the whole pill besides a song's change: something that just
/// happened, and a file on its way.
#[derive(Clone, Copy, Default)]
pub struct Lights<'a> {
    pub moment: Option<&'a Shine>,
    pub going: Option<Going>,
}

impl Lights<'_> {
    /// A grey or a tint that reads over them.
    pub(super) fn over(&self, tone: Color, k: &Colors) -> Color {
        let tone = self.moment.map_or(tone, |s| over_light(tone, k, s));
        match self.going {
            Some(g) => crate::theme::mix(tone, k.text, g.a.clamp(0., 1.)),
            None => tone,
        }
    }
}

/// How far the edge of a file's light fades.
const FADE: f32 = 34.;

/// The light of a file on its way: over as much of the pill as is done,
/// from the left as it's sent and from the right as it comes.
pub(super) fn going_light(img: &mut Pixmap, k: &Colors, g: Going, (x0, iw): (f32, f32)) {
    let [a, b, c] = way_tones(g.sent).map(|c| behind_words(c, k.dark));
    // Its edge starts outside, so there's none of it at 0 and all at 1.
    let lit = (iw + FADE) * g.share.clamp(0., 1.);
    let (from, to) = if g.sent {
        (x0, x0 + lit)
    } else {
        (x0 + iw, x0 + iw - lit)
    };
    if lit < 1. {
        return;
    }
    let stop = |at, c: Colour, much: f32| {
        let [r, gr, b] = c.map(|v| v.round() as u8);
        let a = (much * 0.85 * g.a.clamp(0., 1.) * 255.).round() as u8;
        GradientStop::new(at, tiny_skia::Color::from_rgba8(r, gr, b, a))
    };
    let edge = (1. - FADE / lit).max(0.);
    let shader = tiny_skia::LinearGradient::new(
        Point::from_xy(from, 0.),
        Point::from_xy(to, 0.),
        vec![
            stop(0., a, 1.),
            stop(edge * 0.5, b, 1.),
            stop(edge, c, 1.),
            stop(1., c, 0.),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    );
    // A little past the pill's end, which may fall between two pixels.
    let (l, r) = (from.min(to) - 1., from.max(to) + 1.);
    let area = Rect::from_ltrb(l, 0., r, img.height() as f32);
    if let (Some(shader), Some(area)) = (shader, area) {
        let paint = Paint {
            shader,
            anti_alias: false,
            ..Paint::default()
        };
        img.fill_rect(area, &paint, Transform::identity(), None);
    }
}

/// The light all over the pill, `out` of it there.
pub(super) fn wash(
    img: &mut Pixmap,
    k: &Colors,
    s: &Shine,
    (x0, iw, cy): (f32, f32, f32),
    out: f32,
) {
    let half = iw / 2.;
    for (i, tone) in s.tones.into_iter().enumerate() {
        let at = (x0 + half + half * s.spots[i], cy + 5. * s.sway[i]);
        let tone = behind_words(tone, k.dark);
        glow(img, at, half * s.reach, tone, 0.9 * s.level * out);
    }
}

/// The card's light: where each colour rests (in half widths of the card
/// from its middle, and in heights from its top) and how strong it is; how
/// far they reach and wander.
const CARD: [(f32, f32, f32); 3] = [(-0.62, 0.24, 0.95), (0.7, 0.12, 0.85), (0.1, 0.5, 0.7)];
const CARD_REACH: f32 = 160.;
/// How many times smaller it's drawn than it shows.
const SMALLER: f32 = 4.;
const CARD_WANDER: (f32, f32) = (24., 14.);

/// How strong the card's light is at rest: half as much once paused.
fn card_rest(s: &Shine) -> f32 {
    0.62 * (0.5 + 0.5 * s.play)
}

/// Where the light on the player's card falls: the card `(x, y, w, h)` as
/// it will be once open, its shape now `(x, y, w, h, r)`, the middle of its
/// cover, and how high its buttons are.
pub(super) struct CardPlace {
    pub(super) card: (f32, f32, f32, f32),
    pub(super) shape: (f32, f32, f32, f32, f32),
    pub(super) cover: (f32, f32),
    pub(super) buttons: f32,
}

/// The light on the player's card, `a` of it there: the cover's colours
/// wandering over the glass, melting into it towards the bottom; and as a
/// song changes, more of it spreading from the button pressed.
pub(super) fn card_light(
    img: &mut Pixmap,
    fonts: &mut Fonts,
    k: &Colors,
    s: &Shine,
    at: &CardPlace,
    a: f32,
    mask: Option<&Mask>,
) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (cx, cy, cw, ch) = at.card;
    // All it touches: the card, and its shape as it springs past that.
    let (sx, sy, sw, sh, r) = at.shape;
    let area = IntRect::from_ltrb(
        (cx.min(sx).floor() as i32).clamp(0, w),
        (cy.min(sy).floor() as i32).clamp(0, h),
        ((cx + cw).max(sx + sw).ceil() as i32).clamp(0, w),
        ((cy + ch).max(sy + sh).ceil() as i32).clamp(0, h),
    );
    let Some(area) = area.filter(|_| a > 0.) else {
        return;
    };
    // Soft as it is, it's drawn at a quarter of its size and stretched: the
    // same to the eye, for far less work.
    let (left, top) = (area.left() as f32, area.top() as f32);
    let small = |v: u32| v.div_ceil(SMALLER as u32) + 1;
    let Some(mut img4) = Pixmap::new(small(area.width()), small(area.height())) else {
        return;
    };
    let mut shine = |(x, y): (f32, f32), r: f32, c: Colour, a: f32| {
        let at = ((x - left) / SMALLER, (y - top) / SMALLER);
        glow(&mut img4, at, r / SMALLER, c, a);
    };
    let deep = s.tones.map(|c| behind_words(c, k.dark));
    let (half, rest) = (cw / 2., card_rest(s));
    let swell = 1. + 0.08 * s.breath;
    for (i, (x, y, strong)) in CARD.into_iter().enumerate() {
        let (dx, dy) = s.wander[i];
        let home = (
            cx + half + half * x + CARD_WANDER.0 * dx,
            cy + ch * y + CARD_WANDER.1 * dy,
        );
        shine(home, CARD_REACH * swell, deep[i], rest * strong);
        // A change's light goes from its button to where that one rests.
        let far = s.spread.clamp(0., 1.);
        let from = at.buttons + (home.1 - at.buttons) * far;
        let spot = (cx + half + half * s.spots[i], from);
        let reach = CARD_REACH * (0.45 + 0.6 * far);
        shine(spot, reach, deep[i], 0.75 * s.level);
    }
    let hot = toward(s.tones[0], [255., 236., 220.], 0.45);
    shine(at.cover, 66., hot, 0.7 * s.flash);
    // Whole down to under the name, then less and less.
    let stride = img4.width() as usize * 4;
    for (y, row) in img4.data_mut().chunks_exact_mut(stride).enumerate() {
        let down = (top + (y as f32 + 0.5) * SMALLER - cy) / ch;
        let much = 1. - 0.8 * ((down - 0.45) / 0.55).clamp(0., 1.);
        if much < 1. {
            for v in row {
                *v = (f32::from(*v) * much).round() as u8;
            }
        }
    }
    let paint = PixmapPaint {
        opacity: a.min(1.),
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    let place = Transform::from_translate(left, top).pre_scale(SMALLER, SMALLER);
    blend(img, Drawn::whole(&img4), &paint, place, mask);
    if s.level > 0.004 {
        let mut c = Canvas::layer(fonts, w, h);
        c.ring(sx, sy, sw, sh, r, 1., edge(Color { a: 0., ..k.text }, k, s));
        let layer = c.img;
        let drawn = Drawn {
            img: &layer,
            part: Some(area),
        };
        lay(img, drawn, a, mask);
        let all = IntRect::from_xywh(0, 0, w as u32, h as u32);
        fonts.kept.give_back(layer, all);
    }
}

/// The light of a banner coming in, from its icon at `(x, y)` out over
/// `reach`, on the island's shape; `a` of it there.
pub(super) fn banner_light(
    img: &mut Pixmap,
    k: &Colors,
    l: &BannerLight,
    at: ((f32, f32), f32),
    shape: (f32, f32, f32, f32),
    a: f32,
    mask: Option<&Mask>,
) {
    let lit = Lit {
        tones: l.tones.map(|c| c.map(f32::from)),
        level: l.level,
        spread: 0.5 + 0.5 * l.level,
    };
    spark(img, k, &lit, at, shape, a, mask);
}

/// Light on a card, from `(x, y)` out over `reach`, on the island's shape;
/// `a` of it there.
pub(super) fn spark(
    img: &mut Pixmap,
    k: &Colors,
    l: &Lit,
    ((x, y), reach): ((f32, f32), f32),
    (sx, sy, sw, sh): (f32, f32, f32, f32),
    a: f32,
    mask: Option<&Mask>,
) {
    let much = l.level * a.clamp(0., 1.);
    // Only over the shape it's on, and from its corner: it's the same
    // wherever that is in the window.
    let (left, top) = (sx.floor(), sy.floor());
    let small = |v: f32| (v / SMALLER).ceil() as u32 + 2;
    let Some(mut img4) = Pixmap::new(small(sw), small(sh)).filter(|_| much > 0.004) else {
        return;
    };
    let deep = l.tones.map(|c| behind_words(c, k.dark));
    for (i, (dx, r, strong)) in [(0., 1., 0.8), (0.55, 0.8, 0.5), (1., 0.7, 0.3)]
        .into_iter()
        .enumerate()
    {
        let at = (
            (x - left + dx * reach * l.spread) / SMALLER,
            (y - top) / SMALLER,
        );
        glow(
            &mut img4,
            at,
            r * reach * l.spread / SMALLER,
            deep[i],
            strong * much,
        );
    }
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    let place = Transform::from_translate(left, top).pre_scale(SMALLER, SMALLER);
    blend(img, Drawn::whole(&img4), &paint, place, mask);
}

/// The colours for words over a banner's light: the greys come forward.
pub(super) fn over_banner_light(k: &Colors, l: Option<BannerLight>) -> Colors {
    forward(k, l.map_or(0., |l| l.level))
}

/// The same over light this strong.
pub(super) fn forward(k: &Colors, level: f32) -> Colors {
    Colors {
        secondary: crate::theme::mix(k.secondary, k.text, (level * 2.5).min(1.)),
        ..*k
    }
}

/// The light of the volume's line, `(x, cy)` its left end and `w` its
/// width: wider and stronger the louder it is (`v`, 0 to 1), `a` of it
/// there.
pub(super) fn level_light(
    img: &mut Pixmap,
    k: &Colors,
    s: &Shine,
    (x, cy, w): (f32, f32, f32),
    v: f32,
    a: f32,
) {
    let deep = behind_words(s.tones[0], k.dark);
    glow(
        img,
        (x + w * v, cy),
        26. + 44. * v,
        deep,
        (0.3 + 0.6 * v) * a,
    );
}

/// Take the colour, and some of the light, out of the circle at `(x, y)`,
/// `r` round: `much` of it.
pub(super) fn hush(img: &mut Pixmap, (x, y): (f32, f32), r: f32, much: f32) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let (l, t) = (
        ((x - r).floor() as i32).max(0),
        ((y - r).floor() as i32).max(0),
    );
    let (right, below) = (
        ((x + r).ceil() as i32).min(w),
        ((y + r).ceil() as i32).min(h),
    );
    let data = img.data_mut();
    for py in t..below {
        for px in l..right {
            let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
            let m = much * (r + 0.5 - dx.hypot(dy)).clamp(0., 1.);
            let i = ((py * w + px) * 4) as usize;
            let p = &mut data[i..i + 4];
            let grey =
                0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
            // Never more than there's of it (premultiplied): it only gets
            // darker.
            for v in &mut p[..3] {
                let c = f32::from(*v);
                *v = ((c + (grey - c) * 0.85 * m) * (1. - 0.35 * m)) as u8;
            }
        }
    }
}

/// A grey that reads on the player's card, over its light.
pub(super) fn over_card_light(grey: Color, k: &Colors, s: &Shine) -> Color {
    let much = (card_rest(s) * 1.3 + s.level * 2.5).min(1.);
    crate::theme::mix(grey, k.text, much)
}

/// The pill's edge while the light is on: some of its colour in it.
pub(super) fn edge(line: Color, k: &Colors, s: &Shine) -> Color {
    let lit = if k.dark {
        toward(s.tones[0], [255., 240., 228.], 0.42)
    } else {
        s.tones[0]
    };
    let mut c = crate::theme::mix(line, ink(lit, 1.), s.level);
    c.a = line.a + 0.25 * s.level;
    c
}

/// A grey that reads on the pill at rest, as it's drawn over the light: as
/// strong as the words by it, the more light there is.
pub(super) fn over_light(grey: Color, k: &Colors, s: &Shine) -> Color {
    let much = (s.level * 2.5).max(s.rest * 1.2).min(1.);
    crate::theme::mix(grey, k.text, much)
}

/// A line of pixels softened into `out`: each the average of those within
/// `reach` of it (a fraction of one counts as much), clear past the ends.
fn soften(line: &[[u32; 4]], out: &mut [[u32; 4]], reach: f32) {
    let r = reach as usize;
    let part = (reach.fract() * 256.) as u32;
    let all = (2 * r as u32 + 1) * 256 + 2 * part;
    let at = |i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| line.get(i))
            .copied()
            .unwrap_or_default()
    };
    let (r, mut sum) = (r as isize, [0u32; 4]);
    for i in -r..=r {
        let p = at(i);
        (0..4).for_each(|c| sum[c] += p[c]);
    }
    for (i, o) in out.iter_mut().enumerate() {
        let i = i as isize;
        let (before, after) = (at(i - r - 1), at(i + r + 1));
        let gone = at(i - r);
        for c in 0..4 {
            o[c] = (sum[c] * 256 + (before[c] + after[c]) * part + all / 2) / all;
            sum[c] = sum[c] + after[c] - gone[c];
        }
    }
}

/// Blur what's in `area` of `img`, about as CSS's `blur(radius)` does:
/// averaged three times over, both ways.
pub(super) fn blur(img: &mut Pixmap, area: IntRect, radius: f32) {
    let reach = radius * 0.95;
    if reach < 0.1 {
        return;
    }
    let stride = img.width() as usize;
    let (x0, y0) = (area.left() as usize, area.top() as usize);
    let (w, h) = (area.width() as usize, area.height() as usize);
    // Kept at 8 bits more than the picture between passes, or the light
    // ones would round away.
    let mut px: Vec<[u32; 4]> = Vec::with_capacity(w * h);
    let data = img.data_mut();
    for y in y0..y0 + h {
        let row = &data[(y * stride + x0) * 4..][..w * 4];
        px.extend(
            row.as_chunks::<4>()
                .0
                .iter()
                .map(|p| p.map(|v| u32::from(v) << 8)),
        );
    }
    let mut line = vec![[0u32; 4]; w.max(h)];
    let mut soft = line.clone();
    for _ in 0..3 {
        for row in px.chunks_exact_mut(w) {
            line[..w].copy_from_slice(row);
            soften(&line[..w], row, reach);
        }
        for x in 0..w {
            for y in 0..h {
                line[y] = px[y * w + x];
            }
            soften(&line[..h], &mut soft[..h], reach);
            for y in 0..h {
                px[y * w + x] = soft[y];
            }
        }
    }
    for (y, row) in px.chunks_exact(w).enumerate() {
        let out = &mut data[((y0 + y) * stride + x0) * 4..][..w * 4];
        for (o, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(row) {
            let a = ((p[3] + 128) >> 8).min(255);
            // Never more colour than there's of it (premultiplied).
            *o = p.map(|v| ((v + 128) >> 8).min(a) as u8);
        }
    }
}

/// How far things move as they melt, and how blurred they get, going and
/// coming.
pub(super) struct Melts {
    pub(super) far: f32,
    pub(super) goes: f32,
    pub(super) comes: f32,
}

/// Draw `new` within `(x, y, w, h)`, as far as it has come out of the blur,
/// and what's left of the old one melting away under it.
pub(super) fn melting<T>(
    g: &mut Canvas,
    (x, y, w, h): (f32, f32, f32, f32),
    m: &Melting<T>,
    new: &T,
    by: &Melts,
    out: f32,
    draw: &mut dyn FnMut(&mut Canvas, &T),
) {
    if m.is_whole() && out >= 1. {
        return draw(g, new);
    }
    // Room round it for the blur.
    let room = by.goes.max(by.comes) * 2.;
    let (gw, gh) = (g.img.width() as i32, g.img.height() as i32);
    let l = ((x - room).floor() as i32).clamp(0, gw);
    let t = ((y - room).floor() as i32).clamp(0, gh);
    let r = ((x + w + room).ceil() as i32).clamp(0, gw);
    let b = ((y + h + room).ceil() as i32).clamp(0, gh);
    let Some(area) = IntRect::from_ltrb(l, t, r, b) else {
        return;
    };
    let mut lay = |g: &mut Canvas, what: &T, soft: f32, dx: f32, a: f32| {
        if a <= 0. {
            return;
        }
        let mut c = Canvas::layer(&mut *g.fonts, gw, gh);
        draw(&mut c, what);
        blur(&mut c.img, area, soft);
        let layer = c.img;
        let drawn = Drawn {
            img: &layer,
            part: Some(area),
        };
        let paint = PixmapPaint {
            opacity: (a * out).min(1.),
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        blend(
            &mut g.img,
            drawn,
            &paint,
            Transform::from_translate(dx, 0.),
            None,
        );
        // Whatever was drawn past the area goes too.
        g.fonts
            .kept
            .give_back(layer, IntRect::from_xywh(0, 0, gw as u32, gh as u32));
    };
    if let Some((old, left)) = &m.old {
        let gone = 1. - left;
        lay(g, old, by.goes * gone, -m.dir * by.far * gone, *left);
    }
    let away = 1. - m.come;
    lay(
        g,
        new,
        by.comes * away,
        m.dir * by.far * away,
        m.come * m.come,
    );
}

/// The arrows, back's middle at `back` and next's at `next`, as far out of
/// the blur as they've come. The one under the pointer glows; one the
/// player can't follow is faint.
pub(super) fn arrows(
    g: &mut Canvas,
    k: &Colors,
    s: &Shine,
    (back, next): (f32, f32),
    cy: f32,
    (can_back, can_next): (bool, bool),
    out: f32,
) {
    let come = s.open.min(1.);
    if come <= 0. {
        return;
    }
    for (side, x, can) in [(Side::Back, back, can_back), (Side::Next, next, can_next)] {
        if can && s.lit == Some(Button::Song(side)) {
            let lit = toward(s.tones[0], [255., 240., 228.], 0.42);
            glow(&mut g.img, (x, cy), 17., lit, 0.5 * come * out);
        }
        let d = side.dir();
        let strong = if can { 0.92 } else { 0.35 } * out;
        let m = Melting {
            come,
            old: None,
            dir: 0.,
        };
        let by = Melts {
            far: 0.,
            goes: 0.,
            comes: 5.,
        };
        let room = (x - 7., cy - 7., 14., 14.);
        melting(g, room, &m, &(), &by, strong, &mut |c, ()| {
            let tip = x + d * 3.;
            let tail = x - d * 5.5;
            c.poly_masked(
                &[(tail, cy - 5.5), (tail, cy + 5.5), (tip, cy)],
                k.text,
                None,
            );
            c.rect(x + d * 4.4 - 1.1, cy - 5.5, 2.2, 11., 0.6, k.text);
        });
    }
}

/// Pause in the bars' place, its middle at `(x, cy)`, as far out of the blur
/// as the arrows; melting into play while the music's paused. It glows
/// under the pointer, and lights up when pressed; faint if the player
/// can't be paused.
pub(super) fn pause(
    g: &mut Canvas,
    k: &Colors,
    s: &Shine,
    (x, cy): (f32, f32),
    out: f32,
    can: bool,
) {
    let come = s.open.min(1.);
    if come <= 0. {
        return;
    }
    let lit = toward(s.tones[0], [255., 240., 228.], 0.42);
    if let Some((strong, open)) = s.pressed {
        glow(
            &mut g.img,
            (x, cy),
            14. + 44. * open,
            lit,
            0.5 * strong * come * out,
        );
    }
    if can && s.lit == Some(Button::Pause) {
        glow(&mut g.img, (x, cy), 17., lit, 0.5 * come * out);
    }
    let by = Melts {
        far: 0.,
        goes: 5.,
        comes: 5.,
    };
    let room = (x - 7., cy - 7., 14., 14.);
    let mut draw = |c: &mut Canvas, on: &bool| {
        toggle_glyph(c, x, cy, 0.72, *on, k.text);
    };
    // Out of the blur with the arrows; then one glyph into the other.
    let coming = Melting {
        come,
        old: None,
        dir: 0.,
    };
    let strong = if can { 0.92 } else { 0.35 };
    let m = if come < 1. { &coming } else { &s.toggled };
    melting(g, room, m, &s.on, &by, strong * out, &mut draw);
}

#[cfg(test)]
mod tests {
    use super::super::{glass, rgb, veil, SHARE_TONE};
    use super::*;
    use crate::app::desktop_clock::{bloom::Bloom, media::Playing};
    use sauron::config::ThemeMode;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    fn over(top: Color, under: Color) -> Colour {
        let one = |a: f32, b: f32| (a * top.a + b * (1. - top.a)) * 255.;
        [
            one(top.r, under.r),
            one(top.g, under.g),
            one(top.b, under.b),
        ]
    }

    fn contrast(a: Colour, b: Colour) -> f32 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    /// Every colour a cover can have, light, dark, pale and rich, from the
    /// moment an arrow is pressed until the light is gone: the words over
    /// it always read.
    #[test]
    fn words_read_over_any_cover_s_light() {
        let t0 = Instant::now();
        let covers = [
            [[250, 250, 250]; 3],
            [[245, 235, 200], [250, 230, 60], [255, 255, 180]],
            [[230, 200, 40], [60, 230, 90], [80, 220, 230]],
            [[226, 104, 92], [146, 62, 140], [70, 62, 158]],
            [[10, 10, 12]; 3],
            [[40, 60, 250], [250, 40, 60], [40, 250, 60]],
        ];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let k = Colors::new(mode);
            let (base, _) = glass(&k);
            for tones in covers {
                let song = |title: &str, cover| {
                    let mut p = Playing::example(t0);
                    (p.title, p.cover, p.tones) = (title.into(), cover, tones);
                    Arc::new(p)
                };
                let mut b = Bloom::new(t0);
                b.play(Some(&song("a", 1)), t0);
                b.go(Side::Next, 0.4, t0 + Duration::from_secs(1));
                for i in 0..120u64 {
                    let now = t0 + Duration::from_millis(950 + i * 40);
                    if i == 8 {
                        b.play(Some(&song("b", 2)), now);
                    }
                    b.tick(now);
                    let s = b.shine(now);
                    let (w, h) = (300, 28);
                    let mut img = Pixmap::new(w, h).unwrap();
                    // The cover's middle is 24 px past the words at least.
                    light(&mut img, &k, &s, (0., w as f32, 14.), 200., 1., true);
                    let inks = [k.text, over_light(k.secondary, &k, &s)];
                    for x in 0..176 {
                        let p = img.pixel(x, h / 2).unwrap().demultiply();
                        let p = Color::from_rgba8(
                            p.red(),
                            p.green(),
                            p.blue(),
                            f32::from(p.alpha()) / 255.,
                        );
                        let under = over(p, base);
                        for (i, ink) in inks.into_iter().enumerate() {
                            let c = contrast(over(ink, base), under);
                            assert!(c >= 4.5, "{mode:?} {tones:?} ink {i} at {x}: {c}");
                        }
                    }
                }
            }
        }
    }

    /// The same over what else lights the pill: every moment from its start
    /// to its end, and a file on its way, however far.
    #[test]
    fn words_read_over_moments_and_files() {
        use crate::app::desktop_clock::moment::{Kind, Moment, Moments};
        let t0 = Instant::now();
        let (w, h) = (300u32, 28u32);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let k = Colors::new(mode);
            let (base, _) = glass(&k);
            let check = |img: &Pixmap, lights: Lights, what: &str| {
                let timer = Color::from_rgb8(241, 211, 198);
                // The timer's own tint is for the dark pill.
                let mut inks = vec![k.text, lights.over(k.secondary, &k)];
                if k.dark {
                    inks.push(lights.over(timer, &k));
                    inks.push(lights.over(rgb(SHARE_TONE), &k));
                }
                for x in 0..w {
                    let p = img.pixel(x, h / 2).unwrap().demultiply();
                    let a = f32::from(p.alpha()) / 255.;
                    let under = over(Color::from_rgba8(p.red(), p.green(), p.blue(), a), base);
                    for (i, ink) in inks.iter().enumerate() {
                        let c = contrast(over(*ink, base), under);
                        assert!(c >= 4.5, "{mode:?} {what} ink {i} at {x}: {c}");
                    }
                }
            };
            for kind in [
                Kind::Arrived { sent: true },
                Kind::Arrived { sent: false },
                Kind::Focus,
                Kind::Rest,
                Kind::Goal,
                Kind::Here,
                Kind::Slides,
            ] {
                let mut all = Moments::new(t0);
                all.bring(&[Moment::new(kind, "Focus done", String::new(), t0)]);
                for i in 0..66u64 {
                    let now = t0 + Duration::from_millis(i * 40);
                    all.tick(true, now);
                    let Some(s) = all.shine(now) else { break };
                    let mut img = Pixmap::new(w, h).unwrap();
                    wash(&mut img, &k, &s, (0., w as f32, 14.), 1.);
                    let lights = Lights {
                        moment: Some(&s),
                        going: None,
                    };
                    check(&img, lights, &format!("{kind:?} {i}"));
                }
            }
            for sent in [true, false] {
                for n in 0..=20 {
                    let share = n as f32 / 20.;
                    let going = Going { sent, share, a: 1. };
                    let mut img = Pixmap::new(w, h).unwrap();
                    going_light(&mut img, &k, going, (0., w as f32));
                    let lights = Lights {
                        moment: None,
                        going: Some(going),
                    };
                    check(&img, lights, &format!("file {sent} {share}"));
                    let lit = |x| img.pixel(x, 14).unwrap().alpha() > 60;
                    let (first, last) = if sent { (2, w - 3) } else { (w - 3, 2) };
                    assert_eq!(lit(first), n > 0, "it starts at its side: {share}");
                    // Its soft edge comes to the far end a little before.
                    if n < 18 || n == 20 {
                        assert_eq!(lit(last), n == 20, "whole only once done: {share}");
                    }
                }
            }
        }
    }

    /// The same over a banner's light, on the glass as its app tints it.
    #[test]
    fn words_read_over_a_banner_s_light() {
        let tones = [
            [[250, 250, 250]; 3],
            [[250, 230, 60], [80, 220, 230], [255, 255, 180]],
            [[88, 101, 242], [120, 90, 230], [60, 140, 240]],
            [[10, 10, 12]; 3],
        ];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let k = Colors::new(mode);
            for tones in tones {
                let [r, g, b] = tones[0];
                let tint = Color::from_rgb8(r, g, b);
                let (base, _) = glass(&k);
                let base = Color {
                    a: base.a,
                    ..crate::theme::mix(base, tint, 0.12)
                };
                for level in [0.05, 0.15, 0.3, 0.5, 0.75, 1.] {
                    let l = BannerLight { tones, level };
                    let mut img = Pixmap::new(300, 100).unwrap();
                    banner_light(
                        &mut img,
                        &k,
                        &l,
                        ((18., 17.), 90.),
                        (0., 0., 300., 100.),
                        1.,
                        None,
                    );
                    let words = over_banner_light(&k, Some(l));
                    for x in (39..290).step_by(6) {
                        let p = img.pixel(x, 17).unwrap().demultiply();
                        let p = Color {
                            a: f32::from(p.alpha()) / 255.,
                            ..Color::from_rgb8(p.red(), p.green(), p.blue())
                        };
                        let under = over(p, base);
                        for ink_of in [words.text, words.secondary] {
                            let c = contrast(over(ink_of, ink(under, 1.)), under);
                            assert!(c >= 4.5, "{mode:?} {tones:?} {level} at {x}: {c}");
                        }
                    }
                }
            }
        }
    }

    /// The same on the player's card, where its name and times are.
    #[test]
    fn words_read_over_the_card_s_light() {
        let t0 = Instant::now();
        let at = |n| t0 + Duration::from_millis(n);
        // The brightest there are, a usual one, and a dark one.
        let covers = [
            [[250, 250, 250]; 3],
            [[245, 235, 200], [250, 230, 60], [255, 255, 180]],
            [[226, 104, 92], [146, 62, 140], [70, 62, 158]],
            [[10, 10, 12]; 3],
        ];
        let mut fonts = Fonts::new();
        let place = CardPlace {
            card: (0., 0., 420., 262.),
            shape: (0., 0., 420., 262., 24.),
            cover: (52., 92.),
            buttons: 220.,
        };
        for (mode, tones) in [ThemeMode::Dark, ThemeMode::Light]
            .into_iter()
            .flat_map(|m| covers.map(|c| (m, c)))
        {
            let k = Colors::new(mode);
            let (base, _) = glass(&k);
            let song = |title: &str, cover| {
                let mut p = Playing::example(t0);
                (p.title, p.cover, p.tones) = (title.into(), cover, tones);
                Arc::new(p)
            };
            let mut b = Bloom::new(t0);
            b.play(Some(&song("a", 1)), t0);
            // At rest, then as the light starts, flashes, is whole and sinks.
            for ms in [900, 1150, 1700, 2400, 3700] {
                match ms {
                    1150 => b.go(Side::Next, 0.2, at(1000)),
                    1700 => b.play(Some(&song("b", 2)), at(1300)),
                    _ => {}
                }
                let s = b.shine(at(ms));
                let mut img = Pixmap::new(420, 262).unwrap();
                card_light(&mut img, &mut fonts, &k, &s, &place, 1., None);
                let inks = [k.text, over_card_light(k.secondary, &k, &s)];
                // The name's lines, then the times by the seek bar.
                let name = (106..370).step_by(12).flat_map(|x| [(x, 82), (x, 102)]);
                // Then the tab not picked, on the tabs' own track.
                let times = [20, 40, 380, 398].map(|x| (x, 166));
                let tab = [46, 60, 76].map(|x| (x, 25));
                for (x, y) in name.chain(times).chain(tab) {
                    let p = img.pixel(x, y).unwrap().demultiply();
                    let p = Color {
                        a: f32::from(p.alpha()) / 255.,
                        ..Color::from_rgb8(p.red(), p.green(), p.blue())
                    };
                    let mut under = over(p, base);
                    if y == 25 {
                        under = over(veil(&k, 0.07), ink(under, 1.));
                    }
                    for (i, ink_of) in inks.into_iter().enumerate() {
                        let c = contrast(over(ink_of, ink(under, 1.)), under);
                        assert!(c >= 4.5, "{mode:?} {tones:?} ink {i} at {x},{y}, {ms}: {c}");
                    }
                }
            }
        }
    }

    /// Over Eyes' light in the pill's glass, each tint however strong, with
    /// a dark wallpaper behind or a white one: at rest and as the slider.
    #[test]
    fn words_read_over_eyes_light() {
        use super::super::{eyes, pill::SMOKE};
        use crate::app::desktop_clock::{
            eyes::{Lit, Row},
            model::Eyes,
        };
        use sauron::eye_comfort::EyeTint;
        let k = Colors::new(ThemeMode::Dark);
        let (w, h) = (270u32, 23u32);
        let (size, tall) = ((0., w as f32), (0., h as f32));
        let orange = crate::theme::mix(rgb([0xd9, 0x77, 0x57]), Color::WHITE, 0.12);
        for frost in [30u8, 110] {
            let base = ink(over(SMOKE, Color::from_rgb8(frost, frost, frost)), 1.);
            let unlit = contrast(over(orange, base), over(base, base));
            for tint in EyeTint::ALL {
                for level in [1, 40, 100] {
                    let rest = Lit::still(Eyes {
                        dim: true,
                        level,
                        tint: (tint != EyeTint::Neutral).then(|| tint.rgb()),
                        next: None,
                    });
                    let open = Lit {
                        row: Row::Open,
                        glow: 0.12,
                        fill: 1.,
                        ..rest
                    };
                    for (e, open) in [(rest, false), (open, true)] {
                        let mut img = Pixmap::new(w, h).unwrap();
                        eyes::glass_light(&mut img, &e, size, tall, 1.);
                        let mut lit = false;
                        for x in 1..w - 1 {
                            let p = img.pixel(x, h / 2).unwrap().demultiply();
                            let a = f32::from(p.alpha()) / 255.;
                            let p = Color::from_rgba8(p.red(), p.green(), p.blue(), a);
                            let under = over(p, base);
                            lit |= a > 0.2;
                            let reads = |tone: Color| contrast(over(tone, ink(under, 1.)), under);
                            let what = format!("{tint:?} {level} on {frost} at {x}");
                            assert!(reads(eyes::time_tone(&k, &e)) >= 4.5, "{what}");
                            if open {
                                assert!(reads(Color { a: 0.9, ..k.text }) >= 4.5, "{what}");
                                continue;
                            }
                            let grey = reads(eyes::over_glass(k.secondary, &k, &e));
                            assert!(grey >= 4.5, "{what}: {grey}");
                            let hours = reads(eyes::hours_tone(orange, &k, &e));
                            assert!(hours >= unlit.min(4.5), "{what}: {hours}, {unlit}");
                        }
                        assert!(lit, "{tint:?} {level}: it shows");
                    }
                }
            }
        }
    }

    #[test]
    fn a_blur_spreads_and_keeps_what_it_has() {
        let all = |p: &Pixmap| p.data().iter().map(|v| u64::from(*v)).sum::<u64>() as f32;
        let area = IntRect::from_xywh(0, 0, 60, 40).unwrap();
        let mut was = Pixmap::new(60, 40).unwrap();
        was.fill_rect(
            Rect::from_xywh(26., 16., 8., 8.).unwrap(),
            &super::super::canvas::paint(Color::WHITE),
            Transform::identity(),
            None,
        );
        let mut last = 255;
        for radius in [0.05f32, 0.5, 1.2, 3., 5.] {
            let mut p = was.clone();
            blur(&mut p, area, radius);
            assert!((all(&p) / all(&was) - 1.).abs() < 0.06, "{radius}");
            let middle = i32::from(p.pixel(30, 20).unwrap().alpha());
            // A small blur doesn't reach the middle; a wide one softens it.
            assert!(middle <= last, "softer and softer: {radius}");
            assert!(middle < 255 || radius < 3., "{radius}: {middle}");
            last = middle;
            // The same on every side.
            let at = |x, y| p.pixel(x, y).unwrap().alpha();
            assert_eq!(at(24, 20), at(35, 20));
            assert_eq!(at(30, 14), at(30, 25));
        }
        // Only in its area.
        let mut p = was.clone();
        blur(&mut p, IntRect::from_xywh(40, 0, 20, 40).unwrap(), 5.);
        assert_eq!(p.data(), was.data());
    }
}
