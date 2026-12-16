//! The media card: what's playing, the seek bar, the buttons, the players
//! and the volume, and their hits.
use super::super::{
    island::{ease, Island, Mode, Shape, MEDIA},
    media::{clock_time, Player, Playing},
};
use super::{
    canvas::{fit, rounded_mask, Canvas, Fonts},
    card_left,
    compose::put,
    faint,
    glyphs::bars,
    grown::Cards,
    rgb,
    tabs::{draw_tabs, tabs_at, Tabs},
};
use crate::theme::{mix, Colors};
use iced::Color;
use std::time::Instant;
use tiny_skia::{Mask, Pixmap, Transform};

// The media card's layout, from its top left.
/// The cover's size and top.
const COVER: (f32, f32) = (64., 50.);
/// The seek bar's ends and line.
const SEEK: (f32, f32, f32) = (58., MEDIA.0 - 18. - 44., 136.);
/// The buttons' line and spacing.
const BUTTONS: (f32, f32) = (174., 62.);
/// The players' line.
const CHIPS_Y: f32 = 230.;
/// The volume slider's left edge and width.
const VOLUME: (f32, f32) = (MEDIA.0 - 18. - 70., 70.);

/// What a click on the media card lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaHit {
    Previous,
    Toggle,
    Next,
    /// A point along the track, from 0 to 1.
    Seek(f32),
    /// A player's chip, by its place among them.
    Player(usize),
    /// A point along the volume, from 0 to 1.
    Volume(f32),
}

/// Each player's chip: which, its label, left edge and width. They stop
/// short of the volume.
fn chips(c: &mut Canvas, players: &[Player]) -> Vec<(usize, String, f32, f32)> {
    let most = VOLUME.0 - 28.;
    let mut x = 18.;
    let mut out = Vec::new();
    for (i, p) in players.iter().enumerate() {
        let room = (most - x - 30.).min(150.);
        if room < 24. {
            break;
        }
        let name = if p.playing {
            p.app.clone()
        } else {
            format!("{} · paused", p.app)
        };
        let label = fit(c, &name, 12, room);
        let w = 4. + 16. + 6. + c.width(&label, 12) + 10.;
        out.push((i, label, x, w));
        x += w + 6.;
    }
    out
}

/// What's under `(x, y)` in the grown window, on the open media card (but
/// its tabs).
pub fn media_hit(
    fonts: &mut Fonts,
    capsule: Shape,
    players: &[Player],
    x: f32,
    y: f32,
) -> Option<MediaHit> {
    let (lx, ly) = (x - card_left(capsule, MEDIA.0), y);
    let mid = MEDIA.0 / 2.;
    let (line, step) = BUTTONS;
    if (ly - line).abs() < 22. {
        if (lx - (mid - step)).abs() < 18. {
            return Some(MediaHit::Previous);
        }
        if (lx - mid).abs() < 23. {
            return Some(MediaHit::Toggle);
        }
        if (lx - (mid + step)).abs() < 18. {
            return Some(MediaHit::Next);
        }
    }
    let (a, b, line) = SEEK;
    if (ly - line).abs() < 10. && (a - 4. ..=b + 4.).contains(&lx) {
        return Some(MediaHit::Seek(((lx - a) / (b - a)).clamp(0., 1.)));
    }
    if (ly - CHIPS_Y).abs() < 13. {
        let (vx, vw) = VOLUME;
        if (vx - 6. ..=vx + vw + 6.).contains(&lx) {
            return Some(MediaHit::Volume(((lx - vx) / vw).clamp(0., 1.)));
        }
        let mut c = Canvas::new(fonts, 1, 1);
        for (i, _, cx, cw) in chips(&mut c, players) {
            if (cx..cx + cw).contains(&lx) {
                return Some(MediaHit::Player(i));
            }
        }
    }
    None
}

/// The media card's rows: the tabs; the cover with the title and who's
/// playing it (a new track slides in from the side); the seek bar; the
/// buttons; and the players with the volume. Each rises in after the one
/// before.
#[allow(clippy::too_many_arguments)]
pub(super) fn media_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    md: &Playing,
    cards: &Cards,
    tabs: &Tabs,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&Mask>,
) {
    let (motion, t) = (tabs.motion, tabs.t);
    let centre = (ox + MEDIA.0 / 2., oy + MEDIA.1 / 2.);
    let tone = rgb(md.tone);
    let row = |i: usize| island.row(Mode::Media, i, now, motion);
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        let (tx, ty) = tabs_at(Mode::Media);
        draw_tabs(c, k, tabs, Mode::Media, (ox + tx, oy + ty));
    });
    let how = match cards.swap {
        Some((p, dir)) if p < 1. => {
            let e = ease(p);
            (row(1) * e, dir * 26. * (1. - e))
        }
        _ => (row(1), 0.),
    };
    put(out, g, how, centre, mask, &mut |c| {
        let (size, top) = COVER;
        let (cx, cy) = (ox + 18., oy + top);
        c.rect(
            cx,
            cy + 4.,
            size,
            size,
            14.,
            Color {
                a: 0.25,
                ..Color::BLACK
            },
        );
        match &md.art {
            Some(art) => {
                let (w, h) = (c.img.width() as i32, c.img.height() as i32);
                let clip = rounded_mask(w, h, cx, cy, size, size, 14.);
                let s = size / art.width() as f32;
                c.img.draw_pixmap(
                    0,
                    0,
                    art.as_ref(),
                    &tiny_skia::PixmapPaint {
                        quality: tiny_skia::FilterQuality::Bilinear,
                        ..Default::default()
                    },
                    Transform::from_translate(cx, cy).pre_scale(s, s),
                    clip.as_ref(),
                );
            }
            None => {
                c.rect(cx, cy, size, size, 14., mix(k.chip, tone, 0.3));
                bars(c, cx + size / 2., cy + size / 2., size * 0.8, md, t, motion);
            }
        }
        let text_x = ox + 18. + size + 14.;
        let room = MEDIA.0 - (text_x - ox) - 18. - 34.;
        let title = if md.title.is_empty() {
            md.app.as_str()
        } else {
            md.title.as_str()
        };
        c.bold = true;
        let title = fit(c, title, 15, room);
        c.text(&title, text_x as i32, (oy + top + 22.) as i32, 15, k.text);
        c.bold = false;
        let by: Vec<&str> = [md.artist.as_str(), md.app.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty() && *s != title)
            .collect();
        let by = fit(c, &by.join(" · "), 12, room);
        c.text(&by, text_x as i32, (oy + top + 43.) as i32, 12, k.secondary);
        bars(c, ox + MEDIA.0 - 32., oy + top + 32., 30., md, t, motion);
    });
    let at = md.position(now);
    put(out, g, (row(2), 0.), centre, mask, &mut |c| {
        let (a, b, line) = SEEK;
        let y = oy + line;
        c.text(
            &clock_time(at),
            (ox + 18.) as i32,
            y as i32,
            11,
            k.secondary,
        );
        let Some(length) = md.length else {
            return;
        };
        let left = format!("-{}", clock_time(length.saturating_sub(at)));
        let lw = c.width(&left, 11);
        c.text(
            &left,
            (ox + MEDIA.0 - 18. - lw) as i32,
            y as i32,
            11,
            k.secondary,
        );
        let len = b - a;
        c.rect(ox + a, y - 2.5, len, 5., 2.5, faint(0.12));
        let frac = (at.as_secs_f32() / length.as_secs_f32().max(0.001)).clamp(0., 1.);
        if frac > 0. {
            c.rect(ox + a, y - 2.5, (len * frac).max(5.), 5., 2.5, k.text);
        }
        // Under the pointer, a knob at where it is.
        if md.can_seek && matches!(cards.media_hover, Some(MediaHit::Seek(_))) {
            c.circle(ox + a + len * frac, y, 6., Color::WHITE);
        }
    });
    put(out, g, (row(3), 0.), centre, mask, &mut |c| {
        let (line, step) = BUTTONS;
        let (mid, y) = (ox + MEDIA.0 / 2., oy + line);
        let dim = Color { a: 0.35, ..k.text };
        let prev = if md.can_prev { k.text } else { dim };
        let next = if md.can_next { k.text } else { dim };
        let lit = |h: MediaHit| cards.media_hover == Some(h);
        if lit(MediaHit::Previous) && md.can_prev {
            c.circle(mid - step, y, 17., faint(0.12));
        }
        if lit(MediaHit::Next) && md.can_next {
            c.circle(mid + step, y, 17., faint(0.12));
        }
        c.circle(
            mid,
            y,
            22.,
            faint(if lit(MediaHit::Toggle) { 0.22 } else { 0.14 }),
        );
        // Previous: a bar and a triangle pointing left.
        let x = mid - step;
        c.rect(x - 7., y - 6., 2.6, 12., 1.2, prev);
        c.poly_masked(
            &[(x + 7., y - 6.5), (x + 7., y + 6.5), (x - 4., y)],
            prev,
            None,
        );
        // Next: the same, pointing right.
        let x = mid + step;
        c.rect(x + 4.4, y - 6., 2.6, 12., 1.2, next);
        c.poly_masked(
            &[(x - 7., y - 6.5), (x - 7., y + 6.5), (x + 4., y)],
            next,
            None,
        );
        // Play or pause, larger.
        if md.playing {
            c.rect(mid - 6., y - 7.5, 4.4, 15., 1.4, k.text);
            c.rect(mid + 1.6, y - 7.5, 4.4, 15., 1.4, k.text);
        } else {
            c.poly_masked(
                &[(mid - 4.5, y - 8.), (mid - 4.5, y + 8.), (mid + 8.5, y)],
                k.text,
                None,
            );
        }
    });
    put(out, g, (row(4), 0.), centre, mask, &mut |c| {
        let y = oy + CHIPS_Y;
        c.rect(ox + 18., y - 24., MEDIA.0 - 36., 1., 0., faint(0.07));
        for (i, label, x, w) in chips(c, cards.players) {
            let p = &cards.players[i];
            let on = p.name == md.player;
            let hot = cards.media_hover == Some(MediaHit::Player(i));
            let fill = faint(match (on, hot) {
                (true, _) => 0.16,
                (false, true) => 0.12,
                _ => 0.07,
            });
            c.rect(ox + x, y - 12., w, 24., 12., fill);
            let square = if on { md.tone } else { p.tone };
            c.rect(ox + x + 4., y - 8., 16., 16., 5., rgb(square));
            let ink = if on {
                k.text
            } else {
                mix(k.secondary, k.text, 0.4)
            };
            c.text(&label, (ox + x + 26.) as i32, y as i32, 12, ink);
        }
        // The volume: a little speaker and its slider.
        let (vx, vw) = VOLUME;
        let sx = ox + vx - 13.;
        let ink = k.secondary;
        c.rect(sx - 4., y - 2.5, 3., 5., 0.8, ink);
        c.poly_masked(
            &[
                (sx - 1.5, y - 2.5),
                (sx + 3., y - 6.),
                (sx + 3., y + 6.),
                (sx - 1.5, y + 2.5),
            ],
            ink,
            None,
        );
        c.rect(ox + vx, y - 2., vw, 4., 2., faint(0.12));
        if let Some(v) = md.volume.filter(|v| *v > 0.) {
            let shown = mix(k.secondary, k.text, 0.5);
            c.rect(ox + vx, y - 2., (vw * v as f32).max(4.), 4., 2., shown);
            if matches!(cards.media_hover, Some(MediaHit::Volume(_))) {
                c.circle(ox + vx + vw * v as f32, y, 5., Color::WHITE);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_media_card_s_buttons_seek_bar_and_players_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let mut fonts = Fonts::new();
        let players = [
            Player {
                name: "a".into(),
                app: "Spotify".into(),
                playing: true,
                tone: [1, 2, 3],
            },
            Player {
                name: "b".into(),
                app: "Firefox".into(),
                playing: false,
                tone: [1, 2, 3],
            },
        ];
        let mut hit = |x, y| media_hit(&mut fonts, capsule, &players, x, y);
        let left = card_left(capsule, MEDIA.0);
        let mid = left + MEDIA.0 / 2.;
        let (line, step) = BUTTONS;
        assert_eq!(hit(mid, line), Some(MediaHit::Toggle));
        assert_eq!(hit(mid - step, line + 5.), Some(MediaHit::Previous));
        assert_eq!(hit(mid + step, line - 5.), Some(MediaHit::Next));
        let (a, b, y) = SEEK;
        assert_eq!(hit(left + (a + b) / 2., y), Some(MediaHit::Seek(0.5)));
        assert_eq!(hit(left + a - 30., y), None, "the time isn't the bar");
        assert_eq!(hit(mid, 70.), None, "the title takes no click");
        let (vx, vw) = VOLUME;
        assert_eq!(
            hit(left + vx + vw / 2., CHIPS_Y),
            Some(MediaHit::Volume(0.5))
        );
        let laid = chips(&mut Canvas::new(&mut Fonts::new(), 1, 1), &players);
        assert_eq!(laid.len(), 2);
        assert!(laid[1].1.ends_with("paused"));
        let (_, _, x, w) = &laid[1];
        let mut fonts = Fonts::new();
        assert_eq!(
            media_hit(&mut fonts, capsule, &players, left + x + w / 2., CHIPS_Y),
            Some(MediaHit::Player(1))
        );
        assert!(x + w < vx, "the chips stop short of the volume");
    }
}
