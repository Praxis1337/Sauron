//! The text and shape canvas every window is drawn on: the fonts, the
//! paths, and fitting and wrapping words.
use super::kept::Kept;
use crate::{
    icons::{self, Icon},
    theme,
};
use cosmic_text::{
    Attrs, Buffer, Family, FeatureTag, FontFeatures, FontSystem, Metrics, Shaping, SwashCache,
    Weight,
};
use iced::Color;
use std::f32::consts::TAU;
use tiny_skia::{FillRule, LineCap, Mask, Paint, PathBuilder, Pixmap, Stroke, Transform};
use unicode_segmentation::UnicodeSegmentation;

pub struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    ui: &'static str,
    /// The weight each of those two calls bold.
    ui_bold: Weight,
    /// Each notification's words in lines, by its key: its first lines,
    /// and all of them.
    pub(super) wraps: std::collections::HashMap<u64, (Vec<String>, Vec<String>)>,
    /// What the drawing keeps between frames.
    pub(super) kept: Kept,
    /// Words already shaped, by their text, size and weight: the same words
    /// shape the same every frame.
    shaped: std::collections::HashMap<(String, u8, bool), (Buffer, f32)>,
}

/// How many shaped words are kept at most: the cards' labels many times
/// over. Past it they're all let go, and shaped again as they come.
const SHAPED: usize = 512;
impl Fonts {
    pub fn new() -> Self {
        let mut system = FontSystem::new();
        system.db_mut().load_font_data(icons::FONT_BYTES.to_vec());
        let ui = theme::choose_fonts();
        Self {
            ui_bold: bold_of(&system, ui),
            system,
            cache: SwashCache::new(),
            ui,
            wraps: std::collections::HashMap::new(),
            kept: Kept::default(),
            shaped: std::collections::HashMap::new(),
        }
    }
}
/// The weight to ask `family` for bold with. Only a weight it has will do:
/// for any other the words come out in another font, and SF Pro's bold
/// says it's 600, not 700.
fn bold_of(system: &FontSystem, family: &str) -> Weight {
    let faces = system.db().faces().filter(|f| {
        f.style == cosmic_text::Style::Normal && f.families.iter().any(|(name, _)| name == family)
    });
    nearest_bold(faces.map(|f| f.weight.0))
}

/// The weight nearest bold among those heavy enough to pass for it.
fn nearest_bold(weights: impl Iterator<Item = u16>) -> Weight {
    weights
        .filter(|w| *w >= Weight::SEMIBOLD.0)
        .min_by_key(|w| w.abs_diff(Weight::BOLD.0))
        .map_or(Weight::BOLD, Weight)
}

/// A solid fill paint in `c`.
pub(super) fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(tiny_skia::Color::from_rgba(c.r, c.g, c.b, c.a).unwrap());
    p
}
/// A paint going from one colour at `a` to another at `b`.
pub(super) fn between(a: (f32, f32), b: (f32, f32), from: Color, to: Color) -> Paint<'static> {
    let of = |c: Color| tiny_skia::Color::from_rgba(c.r, c.g, c.b, c.a).unwrap();
    let shader = tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(a.0, a.1),
        tiny_skia::Point::from_xy(b.0, b.1),
        vec![
            tiny_skia::GradientStop::new(0., of(from)),
            tiny_skia::GradientStop::new(1., of(to)),
        ],
        tiny_skia::SpreadMode::Pad,
        Transform::identity(),
    );
    Paint {
        shader: shader.unwrap_or_else(|| tiny_skia::Shader::SolidColor(of(to))),
        anti_alias: true,
        ..Paint::default()
    }
}
pub(super) struct Canvas<'a> {
    pub(super) img: Pixmap,
    pub(super) fonts: &'a mut Fonts,
    /// Text is set bold while this is on.
    pub(super) bold: bool,
}
impl<'a> Canvas<'a> {
    pub(super) fn new(fonts: &'a mut Fonts, w: i32, h: i32) -> Self {
        Self {
            img: Pixmap::new(w as u32, h as u32).unwrap(),
            fonts,
            bold: false,
        }
    }
    /// A canvas on a clear layer kept from before, when there is one: for
    /// a part drawn on its own and laid in, then given back with
    /// `Kept::give_back`.
    pub(super) fn layer(fonts: &'a mut Fonts, w: i32, h: i32) -> Self {
        Self {
            img: fonts.kept.layer(w as u32, h as u32),
            fonts,
            bold: false,
        }
    }
    pub(super) fn circle(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.rect(cx - r, cy - r, 2. * r, 2. * r, r, color)
    }
    /// A ring's arc round `(cx, cy)`, from the top clockwise, `fraction`
    /// of the way round.
    pub(super) fn round_arc(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        fraction: f32,
        width: f32,
        color: Color,
    ) {
        if fraction <= 0. {
            return;
        }
        self.outline(&arc(cx, cy, r, fraction), width, color)
    }
    /// The same, from one colour at its top left to another at its bottom
    /// right.
    pub(super) fn fading_arc(
        &mut self,
        (cx, cy): (f32, f32),
        r: f32,
        fraction: f32,
        width: f32,
        (from, to): (Color, Color),
    ) {
        if fraction <= 0. {
            return;
        }
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        let far = r * 0.8;
        let ink = between((cx - far, cy - far), (cx + far, cy + far), from, to);
        if let Some(line) = polyline(&arc(cx, cy, r, fraction), false) {
            self.img
                .stroke_path(&line, &ink, &stroke, Transform::identity(), None)
        }
    }
    pub(super) fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
        if let Some(path) = round_path(x, y, w, h, r) {
            self.img.fill_path(
                &path,
                &paint(color),
                FillRule::Winding,
                Transform::identity(),
                None,
            )
        }
    }
    /// The same, `left` up to `at` of its width (0 to 1) and `right` after.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn split(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        (left, right): (Color, Color),
        at: f32,
    ) {
        if let Some(path) = round_path(x, y, w, h, r) {
            // A pixel wide, where one gives way to the other.
            let edge = x + (w + 1.) * at.clamp(0., 1.);
            self.img.fill_path(
                &path,
                &between((edge - 1., y), (edge, y), left, right),
                FillRule::Winding,
                Transform::identity(),
                None,
            )
        }
    }
    /// The same, from one colour on the left to another on the right.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fade(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        (from, to): (Color, Color),
    ) {
        if let Some(path) = round_path(x, y, w, h, r) {
            self.img.fill_path(
                &path,
                &between((x, y), (x + w, y), from, to),
                FillRule::Winding,
                Transform::identity(),
                None,
            )
        }
    }
    pub(super) fn fill(&mut self, path: &tiny_skia::Path, color: Color) {
        self.img.fill_path(
            path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        )
    }
    pub(super) fn stroke(&mut self, path: &tiny_skia::Path, width: f32, color: Color) {
        let stroke = Stroke {
            width,
            ..Default::default()
        };
        self.img
            .stroke_path(path, &paint(color), &stroke, Transform::identity(), None)
    }
    /// A rounded rectangle's edge, drawn just inside it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ring(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        color: Color,
    ) {
        let i = width / 2.;
        if let Some(path) = round_path(x + i, y + i, w - width, h - width, r - i) {
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            self.img
                .stroke_path(&path, &paint(color), &stroke, Transform::identity(), None)
        }
    }
    pub(super) fn outline(&mut self, pts: &[(f32, f32)], size: f32, color: Color) {
        let stroke = Stroke {
            width: size,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        if let Some(line) = polyline(pts, false) {
            self.img
                .stroke_path(&line, &paint(color), &stroke, Transform::identity(), None)
        }
    }
    pub(super) fn poly_masked(&mut self, pts: &[(f32, f32)], color: Color, mask: Option<&Mask>) {
        if let Some(shape) = polyline(pts, true) {
            self.img.fill_path(
                &shape,
                &paint(color),
                FillRule::Winding,
                Transform::identity(),
                mask,
            )
        }
    }
    /// A pill-shaped button from its top left, its label bold and centred on
    /// it: whoever lays it out measures the label bold too.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn button(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        fill: Color,
        ink: Color,
    ) {
        self.rect(x, y, w, h, h / 2., fill);
        let was = std::mem::replace(&mut self.bold, true);
        self.center(label, (x + w / 2.) as i32, (y + h / 2.) as i32, 12, ink);
        self.bold = was;
    }
    pub(super) fn text(&mut self, s: &str, x: i32, y: i32, px: u8, color: Color) {
        self.label(s, x, y, px, color, false)
    }
    pub(super) fn center(&mut self, s: &str, x: i32, y: i32, px: u8, color: Color) {
        self.label(s, x, y, px, color, true)
    }
    pub(super) fn icon(&mut self, i: Icon, x: i32, y: i32, px: u8, color: Color) {
        self.center(&i.glyph().to_string(), x, y, px, color);
    }
    /// How wide a label is, in pixels.
    pub(super) fn width(&mut self, s: &str, px: u8) -> f32 {
        let key = self.shaped(s, px);
        let (buf, _) = &self.fonts.shaped[&key];
        buf.layout_runs().next().map_or(0., |run| run.line_w)
    }
    /// `s` at `px` shaped and kept, if it wasn't already: its key.
    fn shaped(&mut self, s: &str, px: u8) -> (String, u8, bool) {
        let key = (s.to_owned(), px, self.bold);
        if !self.fonts.shaped.contains_key(&key) {
            let made = self.shape(s, px);
            if self.fonts.shaped.len() >= SHAPED {
                self.fonts.shaped.clear();
            }
            self.fonts.shaped.insert(key.clone(), made);
        }
        key
    }
    fn shape(&mut self, s: &str, px: u8) -> (Buffer, f32) {
        let size = px as f32;
        let (family, bold) = if s.starts_with(|ch: char| ('\u{e000}'..='\u{f8ff}').contains(&ch)) {
            ("tabler-icons", Weight::BOLD)
        } else {
            (self.fonts.ui, self.fonts.ui_bold)
        };
        let weight = if self.bold || matches!(px, 11 | 15 | 17) {
            bold
        } else {
            Weight::NORMAL
        };
        let height = (size * 1.4).ceil();
        let mut buf = Buffer::new(&mut self.fonts.system, Metrics::new(size, height));
        let mut b = buf.borrow_with(&mut self.fonts.system);
        let mut attrs = Attrs::new().family(Family::Name(family)).weight(weight);
        if counts(s) {
            let mut features = FontFeatures::new();
            features.enable(FeatureTag::new(b"tnum"));
            attrs = attrs.font_features(features);
        }
        b.set_text(s, &attrs, Shaping::Advanced, None);
        b.shape_until_scroll(true);
        (buf, height)
    }
    /// All text is vertically centered.
    pub(super) fn label(&mut self, s: &str, x: i32, y: i32, px: u8, c: Color, center: bool) {
        let key = self.shaped(s, px);
        let Fonts {
            system,
            cache,
            shaped,
            ..
        } = &mut *self.fonts;
        let (buf, height) = &shaped[&key];
        let width = buf.layout_runs().next().map_or(0., |run| run.line_w);
        let left = if center {
            x - (width / 2.).round() as i32
        } else {
            x
        };
        let top = y - *height as i32 / 2;
        let w = self.img.width() as i32;
        let h = self.img.height() as i32;
        let data = self.img.data_mut();
        let color = cosmic_text::Color::rgb(
            (255. * c.r).round() as u8,
            (255. * c.g).round() as u8,
            (255. * c.b).round() as u8,
        );
        buf.draw(system, cache, color, |dx, dy, _, _, ink| {
            let (x, y) = (left + dx, top + dy);
            if x < 0 || y < 0 || x >= w || y >= h {
                return;
            }
            let offset = ((y * w + x) * 4) as usize;
            let a = ink.a() as u32;
            for (channel, value) in
                data[offset..offset + 4]
                    .iter_mut()
                    .zip([ink.r(), ink.g(), ink.b(), 255])
            {
                *channel = ((value as u32 * a + *channel as u32 * (255 - a) + 127) / 255) as u8
            }
        });
    }
}
/// Whether `s` is a time or an amount that counts on the screen ("4:12:09",
/// "3h 27m", "of 30h", "62%"): its digits are then all as wide as each
/// other, so nothing round it moves as it counts.
fn counts(s: &str) -> bool {
    if s.len() > 32 {
        return false;
    }
    let digit = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
    let chars: Vec<char> = s.chars().collect();
    let clock = chars
        .windows(3)
        .any(|w| w[1] == ':' && digit(w.first()) && digit(w.last()));
    let amount = || {
        let rest = s.strip_prefix("of ").unwrap_or(s);
        let known = |c: char| c.is_ascii_digit() || " :.~+-/%hms".contains(c);
        rest.chars().all(known)
            && chars
                .windows(2)
                .any(|w| digit(w.first()) && matches!(w[1], 'h' | 'm' | 's' | '%'))
    };
    clock || amount()
}

/// How much of a corner's curve eases into its sides, where there's room.
const EASED: f32 = 0.6;

/// A rounded rectangle whose corners ease into its sides instead of
/// starting all at once. As its sides run out of room for that (a pill),
/// they turn into plain round ones.
pub(super) fn smooth_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let room = (w / 2.).min(h / 2.);
    let r = r.min(room).max(0.);
    if r <= 0. {
        return round_path(x, y, w, h, r);
    }
    let ease = (room / r - 1.).clamp(0., EASED);
    // Each corner: a curve off the side, an arc of `arc`, and the first
    // curve the other way round. All of it takes `p` of each side.
    let p = (1. + ease) * r;
    let turn = std::f32::consts::FRAC_PI_4 * ease;
    let arc = std::f32::consts::FRAC_PI_2 * (1. - ease);
    let chord = (arc / 2.).sin() * r * std::f32::consts::SQRT_2;
    let c = r * (turn / 2.).tan() * turn.cos();
    let d = c * turn.tan();
    let b = (p - chord - c - d) / 3.;
    let a = 2. * b;
    let k = 4. / 3. * (arc / 4.).tan() * r;
    let (kc, ks) = (k * turn.cos(), k * turn.sin());
    let mut path = PathBuilder::new();
    path.move_to(x + p, y);
    let corners = [
        ((x + w - p, y), (1., 0.), (0., 1.)),
        ((x + w, y + h - p), (0., 1.), (-1., 0.)),
        ((x + p, y + h), (-1., 0.), (0., -1.)),
        ((x, y + p), (0., -1.), (1., 0.)),
    ];
    for ((fx, fy), u, v) in corners {
        // `s` on along the side, `t` in from it.
        let at = |s: f32, t: f32| (fx + u.0 * s + v.0 * t, fy + u.1 * s + v.1 * t);
        path.line_to(fx, fy);
        let mut curve = |c1: (f32, f32), c2: (f32, f32), to: (f32, f32)| {
            path.cubic_to(c1.0, c1.1, c2.0, c2.1, to.0, to.1)
        };
        let on = a + b + c;
        let (s, t) = (on + chord, d + chord);
        curve(at(a, 0.), at(a + b, 0.), at(on, d));
        curve(at(on + kc, d + ks), at(s - ks, t - kc), at(s, t));
        curve(at(p, t + c), at(p, t + c + b), at(p, p));
    }
    path.close();
    path.finish()
}

/// A rounded rectangle with circular corners.
pub(super) fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    // 0.4477 = 1 - 0.5523, the cubic Bézier circle constant measured from
    // the corner.
    let k = r * 0.4477;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

/// An arc round `(cx, cy)`, from the top clockwise, `fraction` of the way.
fn arc(cx: f32, cy: f32, r: f32, fraction: f32) -> Vec<(f32, f32)> {
    let n = (64. * fraction).ceil().max(2.) as usize;
    (0..=n)
        .map(|i| {
            let a = i as f32 / n as f32 * TAU * fraction;
            (cx + r * a.sin(), cy - r * a.cos())
        })
        .collect()
}

/// Straight lines through `pts`, closed back to the first with `close`.
fn polyline(pts: &[(f32, f32)], close: bool) -> Option<tiny_skia::Path> {
    let mut path = PathBuilder::new();
    path.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        path.line_to(x, y)
    }
    if close {
        path.close();
    }
    path.finish()
}

/// A paint that clears what it covers, to cut shapes out of a layer.
pub(super) fn eraser() -> Paint<'static> {
    Paint {
        anti_alias: true,
        blend_mode: tiny_skia::BlendMode::Clear,
        ..Default::default()
    }
}

/// A rounded-rectangle mask, to keep drawing inside a shape.
pub(super) fn rounded_mask(
    w: i32,
    h: i32,
    x: f32,
    y: f32,
    rw: f32,
    rh: f32,
    r: f32,
) -> Option<Mask> {
    path_mask(w, h, &round_path(x, y, rw, rh, r)?)
}

/// A mask `w × h` that lets through what's inside `path`.
pub(super) fn path_mask(w: i32, h: i32, path: &tiny_skia::Path) -> Option<Mask> {
    let mut mask = Mask::new(w as u32, h as u32)?;
    mask.fill_path(path, FillRule::Winding, true, Transform::identity());
    Some(mask)
}

/// `s` broken into at most `lines` lines `most` wide, the last one cut
/// with "…" if there's more.
pub(super) fn wrap(c: &mut Canvas, s: &str, px: u8, most: f32, lines: usize) -> Vec<String> {
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() && out.len() < lines {
        if out.len() + 1 == lines {
            out.push(fit(c, &words[i..].join(" "), px, most));
            break;
        }
        let mut line = words[i].to_owned();
        i += 1;
        // A word wider than the line (a link, text with no spaces) goes on
        // over the next ones.
        while c.width(&line, px) > most && out.len() + 1 < lines {
            let (head, rest) = split_at_width(c, &line, px, most);
            out.push(head);
            line = rest;
        }
        while i < words.len() {
            let next = format!("{line} {}", words[i]);
            if c.width(&next, px) > most {
                break;
            }
            line = next;
            i += 1;
        }
        if out.len() + 1 == lines {
            // A long word came this far: with all that's left, cut.
            for word in &words[i..] {
                line = format!("{line} {word}");
            }
            i = words.len();
        }
        out.push(fit(c, &line, px, most));
    }
    // Each line is laid out on its own: those of a message read from right
    // to left all are, whatever word they start with.
    if right_to_left(s) {
        for line in out.iter_mut().skip(1).filter(|l| !right_to_left(l)) {
            line.insert(0, '\u{200f}');
        }
    }
    out
}

/// An app's name and how long ago, at most `most` wide: a name too long is
/// cut, never the time.
pub(super) fn app_ago(g: &mut Canvas, app: &str, ago: &str, most: f32) -> String {
    let when = format!(" · {ago}");
    let left = most - g.width(&when, 12);
    format!("{}{when}", fit(g, app, 12, left))
}

/// `s` split at the last letter that fits in `most` pixels; at least one.
/// An accent or a joined emoji stays whole.
fn split_at_width(g: &mut Canvas, s: &str, px: u8, most: f32) -> (String, String) {
    let chars: Vec<&str> = s.graphemes(true).collect();
    let (mut lo, mut hi) = (1, chars.len().max(1));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t = chars[..mid].concat();
        if g.width(&t, px) <= most {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    (chars[..lo].concat(), chars[lo..].concat())
}

/// Whether `s` is read from right to left: its first letter with a
/// direction is Hebrew, Arabic or alike.
fn right_to_left(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(
        |c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'),
    )
}

/// `s` cut to fit `most` pixels, with "…" when it was too long.
pub(super) fn fit(g: &mut Canvas, s: &str, px: u8, most: f32) -> String {
    if g.width(s, px) <= most {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect();
        if g.width(&format!("{}…", t.trim_end()), px) <= most {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    let t: String = chars[..lo].iter().collect();
    format!("{}…", t.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bold_is_the_nearest_the_font_has() {
        let of = |w: &[u16]| nearest_bold(w.iter().copied());
        assert_eq!(of(&[400, 500, 600, 600]), Weight(600), "SF Pro");
        assert_eq!(of(&[400, 600, 700, 900]), Weight(700));
        assert_eq!(of(&[400, 800]), Weight(800));
        assert_eq!(of(&[400, 500]), Weight::BOLD, "it has none");
        assert_eq!(of(&[]), Weight::BOLD);
    }

    /// Bold words come out in the app's font, like the others.
    #[test]
    fn bold_words_keep_the_app_s_font() {
        let mut fonts = Fonts::new();
        let ui = fonts.ui;
        let has_bold = fonts.system.db().faces().any(|f| {
            f.weight.0 >= 600
                && f.style == cosmic_text::Style::Normal
                && f.families.iter().any(|(name, _)| name == ui)
        });
        if !has_bold {
            return;
        }
        let mut c = Canvas::new(&mut fonts, 10, 10);
        for (px, bold) in [(14, true), (15, false), (11, false)] {
            c.bold = bold;
            let key = c.shaped("Underdog", px);
            let fonts = &*c.fonts;
            for run in fonts.shaped[&key].0.layout_runs() {
                for glyph in run.glyphs {
                    let face = fonts.system.db().face(glyph.font_id).unwrap();
                    assert!(face.families.iter().any(|(name, _)| name == ui), "{px}");
                }
            }
        }
    }

    #[test]
    fn what_counts_keeps_its_width() {
        for s in [
            "04:12:09",
            "3h 27m",
            "of 30h",
            "62%",
            "of ~4h 17m",
            "5m",
            "Sun 27 Dec 14:05",
        ] {
            assert!(counts(s), "{s}");
        }
        for s in [
            "27",
            "December",
            "Room 2",
            "of",
            "",
            "1337",
            "Thu 24 Dec",
            "a:b",
        ] {
            assert!(!counts(s), "{s}");
        }
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        for bold in [false, true] {
            c.bold = bold;
            let wide = c.width("08:48:00", 14);
            assert!((c.width("01:11:11", 14) - wide).abs() < 0.01, "{bold}");
        }
    }

    /// The eased corners stay in the box, reach each side, and are plain
    /// round ones on a pill.
    #[test]
    fn corners_ease_into_the_sides_and_a_pill_stays_round() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.02;
        for (w, h, r) in [
            (644., 395., 26.),
            (300., 28., 14.),
            (120., 60., 24.),
            (50., 50., 25.),
        ] {
            let b = smooth_path(10., 20., w, h, r).unwrap().bounds();
            assert!(near(b.left(), 10.) && near(b.top(), 20.), "{w}x{h}");
            assert!(near(b.width(), w) && near(b.height(), h), "{w}x{h}");
        }
        let fill = |p: &tiny_skia::Path| path_mask(320, 40, p).unwrap();
        let pill = fill(&smooth_path(5., 5., 300., 28., 14.).unwrap());
        let round = fill(&round_path(5., 5., 300., 28., 14.).unwrap());
        let off = pill.data().iter().zip(round.data());
        assert!(off.into_iter().all(|(a, b)| a.abs_diff(*b) <= 2));
    }

    #[test]
    fn a_long_word_is_carried_on() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        let link = "https://discord.com/channels/123456789012345678/987654321098765432";
        let chinese = "\u{4f60}\u{597d}\u{4eca}\u{5929}\u{4e0b}\u{5348}".repeat(8);
        let mut whole = Vec::new();
        for s in [link, chinese.as_str()] {
            let lines = wrap(&mut c, s, 12, 251., 40);
            assert!(lines.iter().all(|l| c.width(l, 12) <= 251.));
            whole.push(lines.concat() == s);
        }
        assert_eq!(whole, [true, true]);
    }

    #[test]
    fn a_wrapped_arabic_message_reads_one_way() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        let body =
            "\u{645}\u{631}\u{62d}\u{628}\u{627} Sauron \u{627}\u{644}\u{64a}\u{648}\u{645} "
                .repeat(15);
        let lines = wrap(&mut c, &body, 12, 251., 40);
        let rtl: Vec<bool> = lines
            .iter()
            .map(|line| {
                let key = c.shaped(line, 12);
                let run = c.fonts.shaped[&key].0.layout_runs().next().map(|r| r.rtl);
                run.unwrap()
            })
            .collect();
        assert!(rtl.iter().all(|r| *r), "{rtl:?}");
    }

    #[test]
    fn nothing_after_a_long_word_goes_missing() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        let long = "x".repeat(60);
        let lines = wrap(
            &mut c,
            &format!("{long} then this is what matters"),
            12,
            251.,
            2,
        );
        assert_eq!(lines.len(), 2);
        let all = lines.join(" ");
        assert!(
            all.contains("then this") || all.ends_with('\u{2026}'),
            "{all}"
        );
        // A family, joined, is one letter.
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let lines = wrap(&mut c, &family.repeat(30), 12, 251., 40);
        assert!(
            lines.iter().all(|l| l.starts_with('\u{1f468}')),
            "{lines:?}"
        );
    }

    #[test]
    fn a_long_name_is_cut_never_the_time() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        for app in [
            "Zen",
            "Visual Studio Code Insiders",
            "NVIDIA X Server Settings",
        ] {
            let said = app_ago(&mut c, app, "59m", 130.);
            assert!(
                said.ends_with(" · 59m") && c.width(&said, 12) <= 130.,
                "{said}"
            );
        }
    }
}
