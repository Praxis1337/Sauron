//! Small drawn signs: the music bars, an app's tile and a sender's face,
//! the pill's signs, the empty list's bell, the moon, the × and the chevron.
use super::super::{media::Playing, moment::Sign, notify::Notice, picture::Picture};
use super::{
    canvas::{eraser, paint, round_path, Canvas},
    rgb,
};
use crate::theme::Colors;
use iced::Color;
use std::f32::consts::PI;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// Four little bars, centred on `(cx, cy)` in a circle `size` across, in
/// the cover's colour: they dance while playing and rest when paused.
pub(super) fn bars(
    g: &mut Canvas,
    cx: f32,
    cy: f32,
    size: f32,
    md: &Playing,
    t: f32,
    motion: bool,
) {
    let [r, gr, b] = md.tone;
    let tone = Color::from_rgb8(r, gr, b);
    bars_in(g, (cx, cy), size, md, (tone, 1.), t, motion);
}

/// The same in `tone`, only as `tall` as that of what they'd be.
pub(super) fn bars_in(
    g: &mut Canvas,
    (cx, cy): (f32, f32),
    size: f32,
    md: &Playing,
    (tone, tall): (Color, f32),
    t: f32,
    motion: bool,
) {
    let tone = Color {
        a: if md.playing { 1. } else { 0.6 },
        ..tone
    };
    let (bw, gap) = (size * 0.1, size * 0.075);
    let (low, high) = (size * 0.12, size * 0.46);
    let left = cx - (4. * bw + 3. * gap) / 2.;
    const RESTING: [f32; 4] = [0.35, 0.6, 0.45, 0.3];
    const SPEED: [f32; 4] = [7.3, 9.1, 6.4, 8.2];
    const START: [f32; 4] = [0., 1.7, 3.1, 4.6];
    for i in 0..4 {
        let k = if md.playing && motion {
            0.5 + 0.5 * (t * SPEED[i] + START[i]).sin()
        } else {
            RESTING[i]
        };
        let bh = low + (high - low) * k * tall;
        let x = left + i as f32 * (bw + gap);
        g.rect(x, cy - bh / 2., bw, bh, bw / 2., tone);
    }
}

/// An app's tile: a rounded square in its colour with its letter.
pub(super) fn tile(c: &mut Canvas, n: &Notice, x: f32, y: f32, size: f32) {
    c.rect(x, y, size, size, size * 0.28, rgb(n.tone));
    let px = match size {
        s if s >= 30. => 17,
        s if s >= 22. => 13,
        s if s >= 16. => 10,
        s if s >= 13. => 9,
        _ => 8,
    };
    c.bold = true;
    c.center(
        &n.letter(),
        (x + size / 2.) as i32,
        (y + size / 2.) as i32,
        px,
        Color::WHITE,
    );
    c.bold = false;
}

/// A notification's picture (the sender's face in a chat) as a circle,
/// with its app's tile small in the corner; without one, the app's tile.
pub(super) fn face(c: &mut Canvas, n: &Notice, x: f32, y: f32, size: f32) {
    let Some(picture) = n.picture.as_ref() else {
        return tile(c, n, x, y, size);
    };
    // Cut round once, then the same cut-out each frame.
    let cut = c
        .fonts
        .kept
        .face(n, picture, size, || cut_round(picture, size));
    let Some(layer) = cut else {
        return tile(c, n, x, y, size);
    };
    c.img.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::from_translate(x, y),
        None,
    );
    let (bx, by, badge) = badge_at(size);
    tile(c, n, x + bx, y + by, badge);
}

/// Where the app's tile sits on a face `size` across: its top left and its
/// size.
fn badge_at(size: f32) -> (f32, f32, f32) {
    let badge = (size * 0.4).round();
    (size - badge + 2., size - badge + 2., badge)
}

/// A picture filling a circle `size` across, with room cut out of it for
/// its app's tile. None when the picture can't be read.
fn cut_round(picture: &Picture, size: f32) -> Option<Pixmap> {
    let src = tiny_skia::PixmapRef::from_bytes(&picture.rgba, picture.side, picture.side)?;
    let side = size.ceil() as u32 + 2;
    let mut layer = Pixmap::new(side, side)?;
    // The picture, filling a circle.
    let scale = size / picture.side as f32;
    let fill = Paint {
        shader: tiny_skia::Pattern::new(
            src,
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bicubic,
            1.,
            Transform::from_scale(scale, scale),
        ),
        anti_alias: true,
        ..Default::default()
    };
    if let Some(p) = round_path(0., 0., size, size, size / 2.) {
        layer.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
    }
    // Room cut out of it for the app's tile.
    let (bx, by, badge) = badge_at(size);
    let gap = 1.5;
    if let Some(p) = round_path(
        bx - gap,
        by - gap,
        badge + 2. * gap,
        badge + 2. * gap,
        (badge + 2. * gap) * 0.3,
    ) {
        layer.fill_path(
            &p,
            &eraser(),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    Some(layer)
}

/// A bell's outline round `(cx, cy)`, about 20 px tall: the empty
/// list's quiet sign, as GNOME's "No Notifications".
pub(super) fn bell(g: &mut Canvas, cx: f32, cy: f32, color: Color) {
    let (r, top, lip) = (6.5, cy - 3., cy + 6.);
    let mut pts = vec![(cx - 9.5, lip), (cx - r, lip - 3.), (cx - r, top)];
    pts.extend((1..16).map(|i| {
        let a = PI * (1. - i as f32 / 16.);
        (cx + r * a.cos(), top - r * a.sin())
    }));
    pts.extend([
        (cx + r, top),
        (cx + r, lip - 3.),
        (cx + 9.5, lip),
        (cx - 9.5, lip),
    ]);
    g.outline(&pts, 1.8, color);
    let clapper: Vec<_> = (0..=8)
        .map(|i| {
            let a = PI * i as f32 / 8.;
            (cx + 2.4 * a.cos(), lip + 1. + 2.4 * a.sin())
        })
        .collect();
    g.outline(&clapper, 1.8, color);
}

/// A sign's colour: bright on dark glass, deep on light. The bell's is the
/// accent's.
pub(super) fn sign_tone(k: &Colors, sign: Sign) -> Color {
    let (dark, light) = match sign {
        Sign::Bell if crate::theme::accent() == Default::default() => (0xff7f68, 0xc2452e),
        Sign::Bell => return k.accent,
        Sign::Camera => (0x4fdc8c, 0x14804a),
        Sign::Screen => (0xffc03d, 0x946000),
        Sign::Moon => (0xa9adff, 0x5054c4),
        Sign::Phone => return k.text,
    };
    crate::theme::rgb(if k.dark { dark } else { light })
}

/// A sign `size` across, its middle at `(cx, cy)`. Each is drawn on a
/// square of 24, filled so it reads this small; the phone is a line.
pub(super) fn sign(g: &mut Canvas, sign: Sign, (cx, cy): (f32, f32), size: f32, color: Color) {
    if sign == Sign::Moon {
        return crescent(g, cx, cy, size * 0.36, color);
    }
    let place =
        Transform::from_translate(cx - size / 2., cy - size / 2.).pre_scale(size / 24., size / 24.);
    let stroke = Stroke {
        width: 1.9,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let color = paint(color);
    let mut draw = |path: Option<Path>, filled: bool| {
        let Some(p) = path else { return };
        if filled {
            g.img.fill_path(&p, &color, FillRule::Winding, place, None);
        }
        g.img.stroke_path(&p, &color, &stroke, place, None);
    };
    let mut p = PathBuilder::new();
    match sign {
        Sign::Bell => {
            p.move_to(4.5, 18.);
            p.line_to(6., 16.5);
            p.line_to(6., 11.);
            p.cubic_to(6., 7.69, 8.69, 5., 12., 5.);
            p.cubic_to(15.31, 5., 18., 7.69, 18., 11.);
            p.line_to(18., 16.5);
            p.line_to(19.5, 18.);
            p.close();
            draw(p.finish(), true);
            let mut clapper = PathBuilder::new();
            clapper.move_to(10., 20.9);
            clapper.line_to(14., 20.9);
            draw(clapper.finish(), false);
        }
        Sign::Camera => {
            draw(round_path(2.5, 6.5, 13., 11., 2.8), true);
            p.move_to(17.3, 11.);
            p.line_to(21., 8.4);
            p.line_to(21., 15.6);
            p.line_to(17.3, 13.);
            p.close();
            draw(p.finish(), true);
        }
        Sign::Screen => {
            draw(round_path(3., 4.5, 18., 12.5, 2.2), true);
            p.move_to(9., 20.5);
            p.line_to(15., 20.5);
            draw(p.finish(), false);
        }
        Sign::Phone => {
            p.move_to(6.5, 3.5);
            p.line_to(9.5, 3.5);
            p.line_to(11., 8.);
            p.line_to(9., 9.5);
            p.quad_to(10.75, 13.25, 14.5, 15.);
            p.line_to(16., 13.);
            p.line_to(20.5, 14.5);
            p.line_to(20.5, 17.5);
            p.quad_to(20.4, 19.6, 18.3, 19.5);
            p.quad_to(6.4, 17.6, 4.5, 5.7);
            p.quad_to(4.4, 3.6, 6.5, 3.5);
            p.close();
            draw(p.finish(), false);
        }
        Sign::Moon => {}
    }
}

/// A crescent moon, `r` round, for Do not disturb.
pub(super) fn crescent(g: &mut Canvas, cx: f32, cy: f32, r: f32, color: Color) {
    let side = (r * 2. + 4.).ceil() as u32;
    let Some(mut moon) = Pixmap::new(side, side) else {
        return;
    };
    let o = side as f32 / 2.;
    if let Some(p) = round_path(o - r, o - r, 2. * r, 2. * r, r) {
        moon.fill_path(
            &p,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let cut = r * 0.82;
    let (bx, by) = (o + r * 0.5, o - r * 0.38);
    if let Some(p) = round_path(bx - cut, by - cut, 2. * cut, 2. * cut, cut) {
        moon.fill_path(
            &p,
            &eraser(),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    g.img.draw_pixmap(
        0,
        0,
        moon.as_ref(),
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        Transform::from_translate(cx - o, cy - o),
        None,
    );
}

/// A small ×, `r` from its middle to a tip's end.
pub(super) fn cross(c: &mut Canvas, x: f32, y: f32, r: f32, color: Color) {
    c.outline(&[(x - r, y - r), (x + r, y + r)], 1.5, color);
    c.outline(&[(x + r, y - r), (x - r, y + r)], 1.5, color);
}

/// A small chevron pointing down, or up.
pub(super) fn chevron(c: &mut Canvas, x: f32, y: f32, up: bool, color: Color) {
    let d = if up { -2.2 } else { 2.2 };
    c.outline(&[(x - 4., y - d), (x, y + d), (x + 4., y - d)], 1.6, color);
}

#[cfg(test)]
mod tests {
    use super::super::canvas::Fonts;
    use super::*;
    use crate::app::desktop_clock::picture;

    #[test]
    fn a_notification_s_picture_stands_in_for_its_app_s_tile() {
        let mut fonts = Fonts::new();
        let blue = image::RgbaImage::from_pixel(8, 8, image::Rgba([20, 90, 230, 255]));
        let mut data = std::io::Cursor::new(Vec::new());
        blue.write_to(&mut data, image::ImageFormat::Png).unwrap();
        let mut n = Notice::example("Discord", "Mouad", "hi");
        n.picture = picture::from_bytes(&data.into_inner());
        let mut c = Canvas::new(&mut fonts, 40, 40);
        face(&mut c, &n, 0., 0., 34.);
        let at = |c: &Canvas, x: u32, y: u32| {
            let p = c.img.pixel(x, y).unwrap();
            [p.red(), p.green(), p.blue(), p.alpha()]
        };
        // The picture in the middle, round (its corner is empty), and the
        // app's tile in the bottom right.
        assert_eq!(at(&c, 12, 12), [20, 90, 230, 255]);
        assert_eq!(at(&c, 1, 1)[3], 0);
        let t = n.tone;
        assert_eq!(at(&c, 34, 27), [t[0], t[1], t[2], 255]);
        // Without a picture, the app's tile.
        n.picture = None;
        let mut c = Canvas::new(&mut fonts, 40, 40);
        face(&mut c, &n, 0., 0., 34.);
        assert_eq!(at(&c, 4, 12), [t[0], t[1], t[2], 255]);
    }
}
