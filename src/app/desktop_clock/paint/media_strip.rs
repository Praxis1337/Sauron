//! The strip the pill's Now zone grows into when the pointer rests on it
//! while music plays: the cover, the title and who's playing it, the
//! three buttons, and a thin line of how far the track is; and its hits.
//! A click on the title or the cover opens the card.
use super::super::{
    island::{Shape, STRIP},
    media::Playing,
};
use super::{
    canvas::{fit, rounded_mask, Canvas},
    card_left, faint,
    glyphs::bars,
    media_card::{next_glyph, previous_glyph, speaker, toggle_glyph, MediaUi},
    rgb,
};
use crate::theme::{mix, Colors};
use iced::Color;
use std::time::Instant;
use tiny_skia::Transform;

/// What a click on the strip lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripHit {
    /// The cover or the title: the card.
    Open,
    Previous,
    Toggle,
    Next,
}

/// The room round the strip's content, and its cover's size.
const PAD: f32 = 12.;
const COVER: f32 = 28.;
/// The buttons' middles from the strip's left, and their radius.
const BUTTONS: [f32; 3] = [
    STRIP.0 - PAD - 14. - 2. * 38.,
    STRIP.0 - PAD - 14. - 38.,
    STRIP.0 - PAD - 14.,
];
const BUTTON_R: f32 = 14.;
/// The track's line, up from the strip's bottom.
const LINE_UP: f32 = 5.;

/// What's under `(x, y)` in the grown window (`y` down from the strip's
/// top) on the strip: a button, or anything else on it opens the card.
pub fn strip_hit(capsule: Shape, x: f32, y: f32) -> Option<StripHit> {
    let lx = x - card_left(capsule, STRIP.0);
    if !(0. ..STRIP.0).contains(&lx) || !(0. ..STRIP.1).contains(&y) {
        return None;
    }
    let hits = [StripHit::Previous, StripHit::Toggle, StripHit::Next];
    for (bx, hit) in BUTTONS.into_iter().zip(hits) {
        if (lx - bx).abs() < BUTTON_R + 4. {
            return Some(hit);
        }
    }
    Some(StripHit::Open)
}

/// The strip's content, its top left at `(ox, oy)`; `t` the time its
/// bars dance to.
#[allow(clippy::too_many_arguments)]
pub(super) fn strip_content(
    c: &mut Canvas,
    k: &Colors,
    md: &Playing,
    ui: &MediaUi,
    (ox, oy): (f32, f32),
    t: f32,
    motion: bool,
    now: Instant,
) {
    let cy = oy + STRIP.1 / 2. - 1.;
    // The cover.
    let (cx, top) = (ox + PAD, cy - COVER / 2.);
    match &md.art {
        Some(art) => {
            let (w, h) = (c.img.width() as i32, c.img.height() as i32);
            let clip = rounded_mask(w, h, cx, top, COVER, COVER, 8.);
            let s = COVER / art.width() as f32;
            c.img.draw_pixmap(
                0,
                0,
                art.as_ref(),
                &tiny_skia::PixmapPaint {
                    quality: tiny_skia::FilterQuality::Bilinear,
                    ..Default::default()
                },
                Transform::from_translate(cx, top).pre_scale(s, s),
                clip.as_ref(),
            );
        }
        None => {
            c.rect(cx, top, COVER, COVER, 8., mix(k.chip, rgb(md.tone), 0.3));
            bars(c, cx + COVER / 2., cy, COVER * 0.8, md, t, motion);
        }
    }
    // The title, and who's playing it (or, while the wheel turns it, the
    // volume).
    let text_x = cx + COVER + 10.;
    let room = BUTTONS[0] - BUTTON_R - 10. - (text_x - ox);
    let title = if md.title.is_empty() {
        md.app.as_str()
    } else {
        md.title.as_str()
    };
    let lit = ui.strip_hover == Some(StripHit::Open);
    c.bold = true;
    let title = fit(c, title, 12, room);
    c.text(&title, text_x as i32, (cy - 7.) as i32, 12, k.text);
    c.bold = false;
    match ui.volume.filter(|_| ui.level) {
        Some(v) => {
            let y = cy + 8.;
            speaker(c, text_x + 6., y, v, k.secondary);
            let (bx, bw) = (text_x + 18., 54.);
            c.rect(bx, y - 2., bw, 4., 2., faint(0.16));
            if v > 0. {
                c.rect(bx, y - 2., (bw * v).max(4.), 4., 2., rgb([241, 211, 198]));
            }
            let pc = format!("{}%", (v * 100.).round() as u32);
            c.text(&pc, (bx + bw + 6.) as i32, y as i32, 11, k.secondary);
        }
        None => {
            let by: Vec<&str> = [md.artist.as_str(), md.app.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty() && *s != title)
                .collect();
            // Or why Sauron paused it, while it does.
            let by = md.held.clone().unwrap_or_else(|| by.join(" · "));
            let by = fit(c, &by, 11, room);
            let ink = if lit { k.text } else { k.secondary };
            c.text(&by, text_x as i32, (cy + 8.) as i32, 11, ink);
        }
    }
    // The buttons.
    let dim = Color { a: 0.35, ..k.text };
    let [p, m, n] = BUTTONS.map(|b| ox + b);
    for (x, hit) in [
        (p, StripHit::Previous),
        (m, StripHit::Toggle),
        (n, StripHit::Next),
    ] {
        let can = match hit {
            StripHit::Previous => md.can_prev,
            StripHit::Next => md.can_next,
            _ => true,
        };
        if can && ui.strip_hover == Some(hit) {
            c.circle(x, cy, BUTTON_R, faint(0.16));
        }
    }
    previous_glyph(c, p, cy, 0.8, if md.can_prev { k.text } else { dim });
    toggle_glyph(c, m, cy, 0.85, md.playing, k.text);
    next_glyph(c, n, cy, 0.8, if md.can_next { k.text } else { dim });
    // How far the track is: a thin line along the bottom.
    if let Some(length) = md.length {
        let at = ui.position.unwrap_or_else(|| md.position(now));
        let frac = (at.as_secs_f32() / length.as_secs_f32().max(0.001)).clamp(0., 1.);
        let (lx, lw, ly) = (ox + PAD, STRIP.0 - 2. * PAD, oy + STRIP.1 - LINE_UP);
        c.rect(lx, ly - 1., lw, 2., 1., faint(0.12));
        if frac > 0. {
            c.rect(
                lx,
                ly - 1.,
                (lw * frac).max(2.),
                2.,
                1.,
                rgb([241, 211, 198]),
            );
        }
    }
}

/// How far along the strip's line the track is, in pixels: drawn again
/// when it moves one.
pub fn strip_progress(md: &Playing, ui: &MediaUi, now: Instant) -> Option<i32> {
    let length = md.length?;
    let at = ui.position.unwrap_or_else(|| md.position(now));
    let frac = (at.as_secs_f32() / length.as_secs_f32().max(0.001)).clamp(0., 1.);
    Some((frac * (STRIP.0 - 2. * PAD)).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_s_buttons_take_clicks_and_the_rest_opens_the_card() {
        let capsule = Shape {
            x: 30.,
            w: 200.,
            h: 38.,
            r: 19.,
        };
        let left = card_left(capsule, STRIP.0);
        let hit = |x: f32, y: f32| strip_hit(capsule, left + x, y);
        assert_eq!(hit(BUTTONS[0], 22.), Some(StripHit::Previous));
        assert_eq!(hit(BUTTONS[1] + 10., 5.), Some(StripHit::Toggle));
        assert_eq!(hit(BUTTONS[2] - 10., 40.), Some(StripHit::Next));
        assert_eq!(hit(PAD + 5., 22.), Some(StripHit::Open), "the cover");
        assert_eq!(hit(120., 15.), Some(StripHit::Open), "the title");
        assert_eq!(hit(-2., 22.), None);
        assert_eq!(hit(200., STRIP.1 + 1.), None);
        // The buttons don't overlap each other.
        const { assert!(BUTTONS[1] - BUTTONS[0] >= 2. * (BUTTON_R + 4.)) };
    }

    #[test]
    fn the_strip_s_line_moves_on_with_the_track() {
        let now = Instant::now();
        let md = Playing::example(now);
        let ui = MediaUi::default();
        let a = strip_progress(&md, &ui, now).unwrap();
        let b = strip_progress(&md, &ui, now + std::time::Duration::from_secs(3)).unwrap();
        assert!(b > a, "{a} {b}");
        let mut none = Playing::example(now);
        none.length = None;
        assert_eq!(strip_progress(&none, &ui, now), None);
    }
}
