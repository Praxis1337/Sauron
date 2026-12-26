//! Laying one picture over another: fading and blurring in, sliding,
//! frosted glass and its sheen.
//!
//! Each part of a card is drawn on a layer the size of the window, but
//! only a small box of it holds anything. Laying it touches only the pixels
//! that box can reach: everywhere else the layer is clear, and a clear
//! pixel laid over another leaves it exactly as it was, so the picture is
//! the same to the byte as laying the whole layer, for far less work.
use super::super::island::spring;
use super::canvas::{round_path, Canvas, Fonts};
use super::kept::{mask_part, part};
use tiny_skia::{
    FillRule, FilterQuality, IntRect, Mask, Paint, PathBuilder, Pattern, Pixmap, PixmapPaint, Rect,
    SpreadMode, Stroke, Transform,
};

/// A layer, and the box of it that holds anything (none when nothing does).
#[derive(Clone, Copy)]
pub(super) struct Drawn<'a> {
    pub(super) img: &'a Pixmap,
    pub(super) part: Option<IntRect>,
}

impl<'a> Drawn<'a> {
    /// `img`, its drawn part found by looking.
    pub(super) fn of(img: &'a Pixmap) -> Self {
        Self {
            img,
            part: part(img),
        }
    }
    /// `img`, all of it taken as drawn.
    pub(super) fn whole(img: &'a Pixmap) -> Self {
        Self {
            img,
            part: IntRect::from_xywh(0, 0, img.width(), img.height()),
        }
    }
}

/// How far, in a layer's pixels, a smoothed sample reaches round it: one
/// that near the drawn part may take some of it in.
const REACH: f32 = 2.;

/// Draw `layer` over `img` through `place`, as `img.draw_pixmap(0, 0, ..)`
/// does, but only over the pixels whose sample can reach the layer's drawn
/// part: the rest would sample clear and stay as they are. When the drawn
/// part comes so near the layer's edge that which of the edge's pixels the
/// whole draw covers can't be told, it's the whole draw.
pub(super) fn blend(
    img: &mut Pixmap,
    layer: Drawn,
    paint: &PixmapPaint,
    place: Transform,
    mask: Option<&Mask>,
) {
    // All clear: nothing changes.
    let Some(p) = layer.part else {
        return;
    };
    if place.has_skew() {
        return img.draw_pixmap(0, 0, layer.img.as_ref(), paint, place, mask);
    }
    // A box `(l, t, r, b)` once placed.
    let placed = |l: f32, t: f32, r: f32, b: f32| {
        let (x0, y0) = (l * place.sx + place.tx, t * place.sy + place.ty);
        let (x1, y1) = (r * place.sx + place.tx, b * place.sy + place.ty);
        (x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
    };
    let (l, t, r, b) = placed(
        p.left() as f32 - REACH,
        p.top() as f32 - REACH,
        p.right() as f32 + REACH,
        p.bottom() as f32 + REACH,
    );
    // Whole pixels, and one more each way against rounding.
    let (mut l, mut t, mut r, mut b) =
        (l.floor() - 1., t.floor() - 1., r.ceil() + 1., b.ceil() + 1.);
    let (lw, lh) = (layer.img.width() as f32, layer.img.height() as f32);
    if place.is_identity() {
        // Laid as it is, the whole draw covers the layer exactly.
        (l, t, r, b) = (l.max(0.), t.max(0.), r.min(lw), b.min(lh));
    } else {
        // Moved or scaled, its placed edges fall between pixels: a pixel
        // inside them is surely covered by the whole draw. Nearer, find out
        // which are.
        let (wl, wt, wr, wb) = placed(0., 0., lw, lh);
        let inside = l >= wl.ceil() + 1. && t >= wt.ceil() + 1.;
        if !(inside && r <= wr.floor() - 1. && b <= wb.floor() - 1.) {
            let Some(c) = covered(img, layer.img, place) else {
                return img.draw_pixmap(0, 0, layer.img.as_ref(), paint, place, mask);
            };
            (l, t) = (l.max(c.left() as f32), t.max(c.top() as f32));
            (r, b) = (r.min(c.right() as f32), b.min(c.bottom() as f32));
        }
    }
    let (w, h) = (img.width() as f32, img.height() as f32);
    let Some(area) = Rect::from_ltrb(l.max(0.), t.max(0.), r.min(w), b.min(h)) else {
        // All of it lands outside the picture.
        return;
    };
    let paint = Paint {
        shader: Pattern::new(
            layer.img.as_ref(),
            SpreadMode::Pad,
            paint.quality,
            paint.opacity,
            place,
        ),
        blend_mode: paint.blend_mode,
        anti_alias: false,
        force_hq_pipeline: false,
    };
    img.fill_rect(area, &paint, Transform::identity(), mask);
}

/// The pixels of `img` that drawing all of `layer` through `place` covers,
/// found by filling the layer's box, placed, into a mask the picture's
/// size the way the draw fills it. None when they aren't a plain box.
fn covered(img: &Pixmap, layer: &Pixmap, place: Transform) -> Option<IntRect> {
    let mut m = Mask::new(img.width(), img.height())?;
    let rect = IntRect::from_xywh(0, 0, layer.width(), layer.height())?.to_rect();
    m.fill_path(
        &PathBuilder::from_rect(rect),
        FillRule::Winding,
        false,
        place,
    );
    let c = mask_part(&m)?;
    let w = m.width() as usize;
    let (x0, x1) = (c.left() as usize, c.right() as usize);
    let filled = m.data()[c.top() as usize * w..c.bottom() as usize * w]
        .chunks_exact(w)
        .all(|row| row[x0..x1].iter().all(|&v| v == 255));
    filled.then_some(c)
}

/// Lay `layer` over `img` at this opacity, kept inside `mask`.
pub(super) fn lay(img: &mut Pixmap, layer: Drawn, opacity: f32, mask: Option<&Mask>) {
    if opacity <= 0. {
        return;
    }
    let paint = PixmapPaint {
        opacity: opacity.min(1.),
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    blend(img, layer, &paint, Transform::identity(), mask);
}

/// Lay `layer` in as it arrives (`t` from 0 to 1): it fades in out of a
/// blur, grows from 94% around `(cx, cy)` and rises by `rise` pixels.
#[allow(clippy::too_many_arguments)]
pub(super) fn lay_soft(
    img: &mut Pixmap,
    layer: Drawn,
    t: f32,
    (cx, cy): (f32, f32),
    rise: f32,
    grow: bool,
    mask: Option<&Mask>,
) {
    if t >= 1. {
        return lay(img, layer, 1., mask);
    }
    soft(img, layer, t, (cx, cy), rise, 0., grow, mask);
}

/// The `part` of `layer` come in as [`lay_soft`] does, moved down by
/// `down` pixels: for the update card, whose parts follow its top edge.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lay_part(
    img: &mut Pixmap,
    layer: &Pixmap,
    part: IntRect,
    t: f32,
    rise: f32,
    down: f32,
    mask: Option<&Mask>,
) {
    let layer = Drawn {
        img: layer,
        part: Some(part),
    };
    if t >= 1. {
        let place = Transform::from_translate(0., down);
        return blend(img, layer, &PixmapPaint::default(), place, mask);
    }
    soft(img, layer, t, (0., 0.), rise, down, false, mask);
}

#[allow(clippy::too_many_arguments)]
fn soft(
    img: &mut Pixmap,
    layer: Drawn,
    t: f32,
    (cx, cy): (f32, f32),
    rise: f32,
    down: f32,
    grow: bool,
    mask: Option<&Mask>,
) {
    if t <= 0. {
        return;
    }
    let s = spring(t);
    let scale = if grow { 0.94 + 0.06 * s } else { 1. };
    let place = Transform::from_translate(cx, cy + down + rise * (1. - s))
        .pre_scale(scale, scale)
        .pre_translate(-cx, -cy);
    let quality = FilterQuality::Bilinear;
    blur_under(img, layer, place, t, mask);
    let paint = PixmapPaint {
        opacity: t * t,
        quality,
        ..Default::default()
    };
    blend(img, layer, &paint, place, mask);
}

/// The blurred copy under a layer on its way in, at `a` (from 0 to 1): a
/// quarter-size picture of it drawn back at full size under `place`,
/// strongest halfway.
fn blur_under(img: &mut Pixmap, layer: Drawn, place: Transform, a: f32, mask: Option<&Mask>) {
    let quality = FilterQuality::Bilinear;
    let (lw, lh) = (layer.img.width(), layer.img.height());
    let (w, h) = ((lw / 4).max(1), (lh / 4).max(1));
    if let Some(mut small) = Pixmap::new(w, h) {
        let shrink = PixmapPaint {
            quality,
            ..Default::default()
        };
        blend(
            &mut small,
            layer,
            &shrink,
            Transform::from_scale(0.25, 0.25),
            None,
        );
        let paint = PixmapPaint {
            opacity: (a * (1. - a) * 1.8).min(1.),
            quality,
            ..Default::default()
        };
        blend(
            img,
            Drawn::of(&small),
            &paint,
            place.pre_scale(lw as f32 / w as f32, lh as f32 / h as f32),
            mask,
        );
    }
}

/// A small blurred picture of the screen, stretched over `w × h` and kept
/// inside a shape: the frosted glass behind the island and the panel.
pub(super) fn frost(
    backdrop: &Pixmap,
    w: i32,
    h: i32,
    mask: Option<&Mask>,
    opacity: f32,
) -> Pixmap {
    let mut out = Pixmap::new(w as u32, h as u32).unwrap();
    let paint = PixmapPaint {
        opacity,
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    let place = Transform::from_scale(
        w as f32 / backdrop.width() as f32,
        h as f32 / backdrop.height() as f32,
    );
    match mask.map(mask_part) {
        // Nothing gets through the mask outside its part: only that is
        // stretched over.
        Some(Some(p)) => {
            let paint = Paint {
                shader: Pattern::new(
                    backdrop.as_ref(),
                    SpreadMode::Pad,
                    paint.quality,
                    paint.opacity,
                    place,
                ),
                anti_alias: false,
                ..Default::default()
            };
            out.fill_rect(p.to_rect(), &paint, Transform::identity(), mask);
        }
        Some(None) => {}
        None => out.draw_pixmap(0, 0, backdrop.as_ref(), &paint, place, None),
    }
    out
}

/// Light on glass: a soft white fading down the top of the shape, and its
/// top edge brighter than the rest, both at `amount` (0 to 1).
#[allow(clippy::too_many_arguments)]
pub(super) fn sheen(img: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, amount: f32) {
    use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};
    if amount <= 0. {
        return;
    }
    let white =
        |a: f32| tiny_skia::Color::from_rgba(1., 1., 1., (a * amount).clamp(0., 1.)).unwrap();
    let fade = |a: f32, depth: f32| {
        LinearGradient::new(
            Point::from_xy(0., y),
            Point::from_xy(0., y + depth),
            vec![
                GradientStop::new(0., white(a)),
                GradientStop::new(1., white(0.)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
    };
    let paint = |shader| Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    if let (Some(path), Some(shader)) = (round_path(x, y, w, h, r), fade(0.075, h * 0.45)) {
        img.fill_path(
            &path,
            &paint(shader),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let i = 0.5;
    if let (Some(path), Some(shader)) = (
        round_path(x + i, y + i, w - 1., h - 1., r - i),
        fade(0.2, r.max(12.) + 10.),
    ) {
        let stroke = Stroke {
            width: 1.,
            ..Default::default()
        };
        img.stroke_path(&path, &paint(shader), &stroke, Transform::identity(), None);
    }
}

/// Lay `layer` in as it slides sideways by `dx`, at opacity `a` (from 0 to
/// 1): blurred while it's on its way, sharp once it's there.
pub(super) fn lay_slide(img: &mut Pixmap, layer: Drawn, a: f32, dx: f32, mask: Option<&Mask>) {
    if a <= 0. {
        return;
    }
    let place = Transform::from_translate(dx, 0.);
    let quality = FilterQuality::Bilinear;
    if a < 1. {
        blur_under(img, layer, place, a, mask);
    }
    let paint = PixmapPaint {
        opacity: (a * a).min(1.),
        quality,
        ..Default::default()
    };
    blend(img, layer, &paint, place, mask);
}

/// Something drawn on a layer of its own (one kept from before) by `draw`,
/// laid over `out` by `how`; the layer is cleared and kept for the next.
pub(super) fn layered(
    out: &mut Pixmap,
    fonts: &mut Fonts,
    draw: impl FnOnce(&mut Canvas),
    how: impl FnOnce(&mut Pixmap, Drawn),
) {
    let (w, h) = (out.width() as i32, out.height() as i32);
    let mut c = Canvas::layer(fonts, w, h);
    draw(&mut c);
    let layer = Drawn::of(&c.img);
    how(out, layer);
    let part = layer.part;
    let Canvas { img, fonts, .. } = c;
    fonts.kept.give_back(img, part);
}

/// One row of a card drawn on its own and laid in: rising in at `a`, or,
/// with a `shift`, sliding in sideways.
pub(super) fn put(
    out: &mut Pixmap,
    g: &mut Canvas,
    (a, shift): (f32, f32),
    centre: (f32, f32),
    mask: Option<&Mask>,
    draw: &mut dyn FnMut(&mut Canvas),
) {
    if a <= 0. {
        return;
    }
    layered(out, g.fonts, draw, |out, layer| {
        if shift != 0. {
            lay_slide(out, layer, a, shift, mask);
        } else {
            lay_soft(out, layer, a, centre, 6., false, mask);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::desktop_clock::paint::canvas::{paint, rounded_mask};
    use iced::Color;

    /// A layer `w × h` with a few soft shapes: in the middle, and (with
    /// `edges`) running off its sides.
    fn layer(w: u32, h: u32, edges: bool) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        let mut shape = |x: f32, y: f32, sw: f32, sh: f32, c: Color| {
            if let Some(path) = round_path(x, y, sw, sh, sh.min(sw) / 3.) {
                let mut fill = paint(c);
                fill.anti_alias = true;
                p.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
            }
        };
        let (w, h) = (w as f32, h as f32);
        shape(
            w * 0.3,
            h * 0.35,
            w * 0.2,
            h * 0.17,
            Color::from_rgba(0.9, 0.4, 0.1, 0.8),
        );
        shape(
            w * 0.41,
            h * 0.5,
            w * 0.31,
            h * 0.21,
            Color::from_rgba(0.2, 0.6, 0.9, 0.55),
        );
        if edges {
            shape(
                -7.3,
                h * 0.6,
                w * 0.25,
                h * 0.6,
                Color::from_rgba(1., 1., 1., 0.3),
            );
            shape(
                w * 0.7,
                -3.1,
                w * 0.4,
                h * 0.2,
                Color::from_rgba(0.3, 0.9, 0.3, 1.),
            );
        }
        p
    }

    #[test]
    fn laying_only_the_drawn_part_gives_the_same_picture() {
        let (w, h) = (200u32, 120u32);
        let mut under = Pixmap::new(w, h).unwrap();
        under.fill(tiny_skia::Color::from_rgba8(40, 30, 50, 200));
        let card = rounded_mask(w as i32, h as i32, 6.5, 0., 180., 110.3, 24.);
        let places = [
            Transform::identity(),
            Transform::from_translate(0., 3.7),
            Transform::from_translate(-23.4, 0.),
            Transform::from_translate(41., -2.),
            Transform::from_translate(100., 60.)
                .pre_scale(0.953, 0.953)
                .pre_translate(-100., -60.),
        ];
        for edges in [false, true] {
            let full = layer(w, h, edges);
            for place in places {
                for mask in [None, card.as_ref()] {
                    for quality in [FilterQuality::Bilinear, FilterQuality::Nearest] {
                        let paint = PixmapPaint {
                            opacity: 0.77,
                            quality,
                            ..Default::default()
                        };
                        let mut whole = under.clone();
                        whole.draw_pixmap(0, 0, full.as_ref(), &paint, place, mask);
                        let mut part = under.clone();
                        blend(&mut part, Drawn::of(&full), &paint, place, mask);
                        assert!(
                            whole.data() == part.data(),
                            "{place:?} edges {edges} mask {}",
                            mask.is_some()
                        );
                    }
                }
                // Blurred in: shrunk to a quarter and drawn back, both ways.
                for a in [0.2, 0.5, 0.93] {
                    let mut whole = under.clone();
                    let mut small = Pixmap::new(w / 4, h / 4).unwrap();
                    let q = PixmapPaint {
                        quality: FilterQuality::Bilinear,
                        ..Default::default()
                    };
                    small.draw_pixmap(
                        0,
                        0,
                        full.as_ref(),
                        &q,
                        Transform::from_scale(0.25, 0.25),
                        None,
                    );
                    let paint = PixmapPaint {
                        opacity: (a * (1. - a) * 1.8f32).min(1.),
                        ..q
                    };
                    whole.draw_pixmap(
                        0,
                        0,
                        small.as_ref(),
                        &paint,
                        place.pre_scale(4., 4.),
                        card.as_ref(),
                    );
                    let mut part = under.clone();
                    blur_under(&mut part, Drawn::of(&full), place, a, card.as_ref());
                    assert!(
                        whole.data() == part.data(),
                        "blur {place:?} edges {edges} at {a}"
                    );
                }
            }
        }
        // Nothing drawn: nothing changes.
        let mut same = under.clone();
        lay(&mut same, Drawn::of(&Pixmap::new(w, h).unwrap()), 1., None);
        assert!(same.data() == under.data());
    }

    #[test]
    fn the_frost_is_stretched_only_where_the_shape_lets_it_through() {
        let mut backdrop = Pixmap::new(23, 15).unwrap();
        for (i, px) in backdrop
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            px.copy_from_slice(&[(i * 7) as u8, (i * 3) as u8, 90, 255]);
        }
        let (w, h) = (68, 44);
        let card = rounded_mask(w, h, 9.25, 0., 40.5, 30.7, 12.);
        let mut whole = Pixmap::new(w as u32, h as u32).unwrap();
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        let place = Transform::from_scale(w as f32 / 23., h as f32 / 15.);
        whole.draw_pixmap(0, 0, backdrop.as_ref(), &paint, place, card.as_ref());
        assert!(frost(&backdrop, w, h, card.as_ref(), 1.).data() == whole.data());
    }
}
