//! Eyes on the pill: the light in its glass, the line under the time, and
//! the words and handle there while the pill is a slider. What of it shows
//! is worked out in `super::super::eyes`.
use super::super::{
    bloom::Colour,
    eyes::{Lit, Row},
};
use super::{
    bloom::{behind_words, glow, ink},
    canvas::Canvas,
    look::ENDS,
};
use crate::theme::{mix, Colors};
use iced::Color;
use tiny_skia::{GradientStop, LinearGradient, Paint, Pixmap, Point, Rect, SpreadMode, Transform};

/// The least of the pill the fill covers while it's dimming at all, so its
/// edge still shows.
const LEAST: f32 = 48.;
/// The room between two words, and at the ends of the pill.
const APART: f32 = 14.;
/// The handle: how wide and tall it is, and how near the pill's ends it
/// gets.
const GRIP: (f32, f32, f32) = (2.6, 13., 8.);
/// The line under the time: how far under its middle, and how thick.
const LINE: (f32, f32) = (7.8, 1.4);

/// Colour `c` across `from..to`, as strong as each stop says, over `area`
/// (left, top, right, bottom); the first and the last go on past the ends.
fn across(
    img: &mut Pixmap,
    c: Colour,
    area: (f32, f32, f32, f32),
    (from, to): (f32, f32),
    stops: &[(f32, f32)],
) {
    if to - from < 1. || stops.iter().all(|s| s.1 < 0.004) {
        return;
    }
    let [r, g, b] = c.map(|v| v.round() as u8);
    let stops = stops.iter().map(|&(at, a)| {
        let a = (a.clamp(0., 1.) * 255.).round() as u8;
        GradientStop::new(at, tiny_skia::Color::from_rgba8(r, g, b, a))
    });
    let shader = LinearGradient::new(
        Point::from_xy(from, 0.),
        Point::from_xy(to, 0.),
        stops.collect(),
        SpreadMode::Pad,
        Transform::identity(),
    );
    // Whole pixels, and one more each way: what's outside the shape is cut
    // off later.
    let (w, h) = (img.width() as f32, img.height() as f32);
    let area = Rect::from_ltrb(
        (area.0.floor() - 1.).max(0.),
        (area.1.floor() - 1.).max(0.),
        (area.2.ceil() + 1.).min(w),
        (area.3.ceil() + 1.).min(h),
    );
    if let (Some(shader), Some(area)) = (shader, area) {
        let paint = Paint {
            shader,
            anti_alias: false,
            ..Paint::default()
        };
        img.fill_rect(area, &paint, Transform::identity(), None);
    }
}

/// How far across a pill `iw` wide it's slid, for its light and its handle
/// alike.
fn slid_to(e: &Lit, iw: f32) -> f32 {
    let near = GRIP.2;
    (iw * e.share).max(near + (LEAST - near) * e.off)
}

/// The light in the glass, `iw` wide from `x0` and as tall as `top` and
/// `tall` say: all over it, and up to where it's slid while it's a slider.
/// `much` of it is left by a brighter light.
pub(super) fn glass_light(
    img: &mut Pixmap,
    e: &Lit,
    (x0, iw): (f32, f32),
    (top, tall): (f32, f32),
    much: f32,
) {
    let c = behind_words(e.tone, true);
    let area = (x0, top, x0 + iw, top + tall);
    let a = e.glow * much;
    across(img, c, area, (x0, x0 + iw), &[(0., 0.75 * a), (1., a)]);
    let a = e.fill * much;
    let edge = x0 + slid_to(e, iw);
    let (from, to) = (edge - 64., edge + 22.);
    let bright = (edge - 8. - from) / (to - from);
    let stops = [(0., 0.45 * a), (bright, 0.72 * a), (1., 0.)];
    across(img, c, area, (from, to), &stops);
}

/// A grey over that light: brought forward, as much as there is of it.
pub(super) fn over_glass(grey: Color, k: &Colors, e: &Lit) -> Color {
    mix(grey, k.text, 0.6 * (e.glow * 5.).min(1.))
}

/// The hours' tone there: a little, so it's still their colour.
pub(super) fn hours_tone(tone: Color, k: &Colors, e: &Lit) -> Color {
    mix(tone, k.text, 0.4 * (e.glow * 5.).min(1.))
}

/// The time's own tone: a little of the light's, while it dims.
pub(super) fn time_tone(k: &Colors, e: &Lit) -> Color {
    mix(k.text, ink(e.tone, k.text.a), 0.18 * e.dim)
}

/// The line under what's `w` wide at `x`: how much of the wait for the next
/// break is over.
pub(super) fn break_line(g: &mut Canvas, e: &Lit, (x, w): (f32, f32), cy: f32, tone: Color) {
    if e.line <= 0. {
        return;
    }
    let (under, thick) = LINE;
    // In a low pill it stays off the edge.
    let bottom = g.img.height() as f32;
    let y = (cy + under).min(bottom - thick - 2.2);
    let faint = Color {
        a: 0.17 * e.line,
        ..Color::WHITE
    };
    g.rect(x, y, w, thick, thick / 2., faint);
    let tone = Color {
        a: 0.85 * e.line,
        ..tone
    };
    let done = w * e.done.clamp(0.08, 1.);
    g.rect(x, y, done, thick, thick / 2., tone);
}

/// Where the words go between the pill's start and the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Words {
    /// The middle of what says the dimming, and that of the breaks (none
    /// without the room for both).
    pub(super) dim: f32,
    pub(super) breaks: Option<f32>,
    /// What it says while nothing is dimmed, and before the level.
    off: &'static str,
    dims: &'static str,
    /// Where a click is the breaks' instead of the dimming's.
    pub(super) split: f32,
    /// The room between the two, clear of any words.
    gap: (f32, f32),
    half: (f32, f32),
}

const OFF: &str = "Slide to dim";
const OFF_SHORT: &str = "Dim off";
const DIMS: &str = "Dim ";
const NO_BREAKS: &str = "Breaks off";

/// Laid out from `x0` to `to`, where the time starts. They stay in place
/// whatever they say. By a short clock the dimming's are shorter, down to
/// the level alone.
pub(super) fn words(g: &mut Canvas, (x0, to): (f32, f32)) -> Words {
    let breaks = g.width(NO_BREAKS, 12).max(g.width("Break 40m", 12));
    let (end, start) = (to - 10., x0 + ENDS.1);
    let from = end - breaks;
    let mut dim = 0.;
    for (off, dims) in [(OFF, DIMS), (OFF_SHORT, DIMS), (OFF_SHORT, "")] {
        dim = g.width(off, 12).max(dim_w(g, dims, 100));
        if start + dim + APART <= from {
            let mid = ((x0 + 4. + from - APART) / 2.).max(start + dim / 2.);
            let gap = (mid + dim / 2., from);
            return Words {
                dim: mid,
                breaks: Some(end - breaks / 2.),
                off,
                dims,
                split: (gap.0 + gap.1) / 2.,
                gap,
                half: (dim / 2., breaks / 2.),
            };
        }
    }
    Words {
        dim: (x0 + 4. + to) / 2.,
        breaks: None,
        off: OFF_SHORT,
        dims: "",
        split: to,
        gap: (to, to),
        half: (dim / 2., 0.),
    }
}

fn dim_w(g: &mut Canvas, dims: &str, level: u8) -> f32 {
    let w = g.width(dims, 12);
    let was = std::mem::replace(&mut g.bold, true);
    let w = w + g.width(&format!("{level}%"), 12);
    g.bold = was;
    w
}

/// The light behind the word under the pointer: it can be clicked.
pub(super) fn under_pointer(g: &mut Canvas, e: &Lit, at: &Words, cy: f32) {
    let spots = [(Some(at.dim), at.half.0), (at.breaks, at.half.1)];
    for ((x, half), hot) in spots.into_iter().zip(e.hot) {
        if let Some(x) = x {
            for off in [-0.45, 0., 0.45] {
                let at = (x + half * off, cy);
                glow(&mut g.img, at, half * 0.8, [255.; 3], 0.12 * hot);
            }
        }
    }
}

/// What the row says: the words, or the level alone while it's slid.
pub(super) fn row(
    g: &mut Canvas,
    k: &Colors,
    e: &Lit,
    row: Row,
    at: &Words,
    place: (f32, f32),
    cy: f32,
) {
    let (x0, to) = place;
    let level = format!("{}%", if e.says.dim { e.says.level } else { 0 });
    let y = cy as i32;
    if row == Row::Held {
        g.bold = true;
        g.center(&level, ((x0 + to) / 2.) as i32, y, 14, k.text);
        g.bold = false;
        return;
    }
    let quiet = Color {
        a: 0.8 + 0.1 * e.fill,
        ..k.text
    };
    if e.says.dim {
        let x = at.dim - dim_w(g, at.dims, e.says.level) / 2.;
        g.text(at.dims, x.round() as i32, y, 12, k.text);
        let x = x + g.width(at.dims, 12);
        g.bold = true;
        g.text(&level, x.round() as i32, y, 12, k.text);
        g.bold = false;
    } else {
        g.center(at.off, at.dim as i32, y, 12, quiet);
    }
    if let Some(x) = at.breaks {
        match e.says.next {
            Some(n) => g.center(&format!("Break {}m", n.mins), x as i32, y, 12, k.text),
            None => g.center(NO_BREAKS, x as i32, y, 12, quiet),
        }
    }
}

/// The handle, where the pill is slid to: faint behind words.
pub(super) fn grip(g: &mut Canvas, e: &Lit, at: &Words, (x0, iw): (f32, f32), cy: f32) {
    if e.grip <= 0. {
        return;
    }
    let (w, h, near) = GRIP;
    let x = x0 + slid_to(e, iw).min(iw - near);
    // Clear of the words on both sides, or between them and an end.
    let (a, b) = at.gap;
    let clear = ((x - a - 3.).min(b - 3. - x) / 4.).clamp(0., 1.);
    let a = (0.28 + 0.62 * clear) * e.grip;
    glow(&mut g.img, (x, cy), 8., [255.; 3], 0.3 * a);
    let white = Color { a, ..Color::WHITE };
    g.rect(x - w / 2., cy - h / 2., w, h, w / 2., white);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::desktop_clock::model::Eyes;

    /// The light ends where the handle is, slid or not, down to nothing.
    #[test]
    fn the_light_goes_with_the_handle() {
        let of = |dim, level, held: bool| {
            let mut e = Lit::still(Eyes {
                dim,
                level,
                ..Eyes::default()
            });
            if held {
                e.off = 0.;
            }
            slid_to(&e, 270.)
        };
        assert_eq!(of(true, 60, false), 162.);
        assert_eq!(of(true, 60, true), 162.);
        // Low, it keeps where it shows; in the hand it's the pointer's.
        assert_eq!(of(true, 5, false), LEAST);
        assert_eq!(of(true, 5, true), 13.5);
        assert_eq!(of(true, 1, true), GRIP.2);
        assert_eq!(of(false, 40, false), GRIP.2);
        assert_eq!(of(true, 100, true), 270.);
    }
}
