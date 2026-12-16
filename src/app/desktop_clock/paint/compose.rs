//! Laying one picture over another: fading and blurring in, sliding,
//! frosted glass and its sheen.
use super::super::island::spring;
use super::canvas::{round_path, Canvas};
use tiny_skia::{FillRule, Mask, Paint, Pixmap, Stroke, Transform};

/// Lay `layer` over `img` at this opacity, kept inside `mask`.
pub(super) fn lay(img: &mut Pixmap, layer: &Pixmap, opacity: f32, mask: Option<&Mask>) {
    if opacity <= 0. {
        return;
    }
    let paint = tiny_skia::PixmapPaint {
        opacity: opacity.min(1.),
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    img.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), mask);
}

/// Lay `layer` in as it arrives (`t` from 0 to 1): it fades in out of a
/// blur, grows from 94% around `(cx, cy)` and rises by `rise` pixels.
#[allow(clippy::too_many_arguments)]
pub(super) fn lay_soft(
    img: &mut Pixmap,
    layer: &Pixmap,
    t: f32,
    (cx, cy): (f32, f32),
    rise: f32,
    grow: bool,
    mask: Option<&Mask>,
) {
    if t <= 0. {
        return;
    }
    if t >= 1. {
        return lay(img, layer, 1., mask);
    }
    let s = spring(t);
    let scale = if grow { 0.94 + 0.06 * s } else { 1. };
    let place = Transform::from_translate(cx, cy + rise * (1. - s))
        .pre_scale(scale, scale)
        .pre_translate(-cx, -cy);
    let quality = tiny_skia::FilterQuality::Bilinear;
    blur_under(img, layer, place, t, mask);
    img.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &tiny_skia::PixmapPaint {
            opacity: t * t,
            quality,
            ..Default::default()
        },
        place,
        mask,
    );
}

/// The blurred copy under a layer on its way in, at `a` (from 0 to 1): a
/// quarter-size picture of it drawn back at full size under `place`,
/// strongest halfway.
fn blur_under(img: &mut Pixmap, layer: &Pixmap, place: Transform, a: f32, mask: Option<&Mask>) {
    let quality = tiny_skia::FilterQuality::Bilinear;
    let (w, h) = ((layer.width() / 4).max(1), (layer.height() / 4).max(1));
    if let Some(mut small) = Pixmap::new(w, h) {
        small.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &tiny_skia::PixmapPaint {
                quality,
                ..Default::default()
            },
            Transform::from_scale(0.25, 0.25),
            None,
        );
        img.draw_pixmap(
            0,
            0,
            small.as_ref(),
            &tiny_skia::PixmapPaint {
                opacity: (a * (1. - a) * 1.8).min(1.),
                quality,
                ..Default::default()
            },
            place.pre_scale(
                layer.width() as f32 / w as f32,
                layer.height() as f32 / h as f32,
            ),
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
    let paint = tiny_skia::PixmapPaint {
        opacity,
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    out.draw_pixmap(
        0,
        0,
        backdrop.as_ref(),
        &paint,
        Transform::from_scale(
            w as f32 / backdrop.width() as f32,
            h as f32 / backdrop.height() as f32,
        ),
        mask,
    );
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
pub(super) fn lay_slide(img: &mut Pixmap, layer: &Pixmap, a: f32, dx: f32, mask: Option<&Mask>) {
    if a <= 0. {
        return;
    }
    let place = Transform::from_translate(dx, 0.);
    let quality = tiny_skia::FilterQuality::Bilinear;
    if a < 1. {
        blur_under(img, layer, place, a, mask);
    }
    img.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &tiny_skia::PixmapPaint {
            opacity: (a * a).min(1.),
            quality,
            ..Default::default()
        },
        place,
        mask,
    );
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
    let (w, h) = (out.width() as i32, out.height() as i32);
    let mut c = Canvas::new(&mut *g.fonts, w, h);
    draw(&mut c);
    if shift != 0. {
        lay_slide(out, &c.img, a, shift, mask);
    } else {
        lay_soft(out, &c.img, a, centre, 6., false, mask);
    }
}
