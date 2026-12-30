//! The Focus card: the ring with the clock, the task, and the buttons.
use super::super::{
    island::{Island, Mode, Shape, FOCUS},
    model::FocusNow,
};
use super::{
    canvas::{fit, Canvas, Fonts},
    card_left,
    compose::put,
    media_card::toggle_glyph,
    tabs::{draw_tabs, tabs_at, Tabs},
    veil,
};
use crate::theme::{mix, rgb, Colors};
use iced::Color;
use std::time::Instant;
use tiny_skia::{Mask, Pixmap};

/// What a click on the Focus card lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusHit {
    /// Pause, or carry on.
    Toggle,
    /// Five more minutes.
    More,
    Stop,
}

// The Focus card's layout, from its top left.
/// The ring's centre and radius, and how thick it is.
const F_RING: (f32, f32, f32) = (74., 110., 48.);
const F_THICK: f32 = 7.;
/// Where its light comes from: the ring's middle.
pub(super) const FOCUS_LIGHT: (f32, f32) = (F_RING.0, F_RING.1);
/// Where the task and buttons start.
const F_TEXT: f32 = 150.;
/// The buttons' line and height, and the room between two.
const F_BUTTONS: (f32, f32) = (142., 36.);
const F_GAP: f32 = 9.;

/// The Focus card's buttons: which, their left edge and width. Pause is
/// solid, as on the player; +5 min only on a countdown.
fn focus_buttons(c: &mut Canvas, f: &FocusNow) -> Vec<(FocusHit, f32, f32)> {
    let mut list = vec![(FocusHit::Toggle, 44.)];
    if f.length_secs.is_some() {
        c.bold = true;
        list.push((FocusHit::More, c.width(MORE, 13) + 30.));
        c.bold = false;
    }
    list.push((FocusHit::Stop, F_BUTTONS.1));
    let mut x = F_TEXT;
    list.into_iter()
        .map(|(hit, w)| {
            let b = (hit, x, w);
            x += w + F_GAP;
            b
        })
        .collect()
}

const MORE: &str = "+5 min";

/// What kind of timer it is, under the task: "Sprint · 25 min", with
/// "Paused" first while it is. Without its length where that doesn't fit.
fn kind(c: &mut Canvas, f: &FocusNow, room: f32) -> String {
    let says = if f.running {
        f.label.clone()
    } else {
        format!("Paused · {}", f.label)
    };
    if let Some(l) = f.length_secs {
        let whole = format!("{says} · {} min", l.div_ceil(60));
        if c.width(&whole, 12) <= room {
            return whole;
        }
    }
    fit(c, &says, 12, room)
}

/// What's under `(x, y)` in the grown window, on the open Focus card (but
/// its tabs).
pub fn focus_hit(
    fonts: &mut Fonts,
    capsule: Shape,
    f: &FocusNow,
    x: f32,
    y: f32,
) -> Option<FocusHit> {
    let (lx, ly) = (x - card_left(capsule, FOCUS.0), y);
    let (line, h) = F_BUTTONS;
    if (ly - line).abs() > h / 2. + 2. {
        return None;
    }
    let mut c = Canvas::new(fonts, 1, 1);
    focus_buttons(&mut c, f)
        .into_iter()
        .find(|(_, bx, bw)| (*bx - 2. ..*bx + bw + 2.).contains(&lx))
        .map(|(hit, ..)| hit)
}

/// The Focus card's rows: the tabs; the ring with the clock; the task and
/// what kind of timer it is; the buttons. Each rises in after the one
/// before.
#[allow(clippy::too_many_arguments)]
pub(super) fn focus_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    f: &FocusNow,
    hover: Option<FocusHit>,
    tabs: &Tabs,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&Mask>,
) {
    let motion = tabs.motion;
    let centre = (ox + FOCUS.0 / 2., oy + FOCUS.1 / 2.);
    let row = |i: usize| island.row(Mode::Focus, i, now, motion);
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        let (tx, ty) = tabs_at(Mode::Focus);
        draw_tabs(c, k, tabs, Mode::Focus, (ox + tx, oy + ty), k.secondary);
    });
    put(out, g, (row(1), 0.), centre, mask, &mut |c| {
        let (rx, ry, r) = F_RING;
        let (cx, cy) = (ox + rx, oy + ry);
        // Warm, or cool on a break; dim while it's paused.
        let (from, to) = if f.rest {
            (0x8fd6d0, 0x5a93d8)
        } else {
            (0xffb27a, 0xe0674a)
        };
        let dim = |c: Color, a: f32| Color {
            a: if f.running { 1. } else { a },
            ..c
        };
        let tones = (dim(rgb(from), 0.45), dim(rgb(to), 0.45));
        c.round_arc(cx, cy, r, 1., F_THICK, veil(k, 0.12));
        c.fading_arc((cx, cy), r, f.progress(now), F_THICK, tones);
        let clock = f.clock(now);
        let px = if clock.len() > 5 { 18 } else { 24 };
        let ink = if f.running {
            k.text
        } else {
            mix(k.secondary, k.text, 0.3)
        };
        c.bold = true;
        c.center(&clock, cx as i32, cy as i32, px, ink);
        c.bold = false;
    });
    put(out, g, (row(2), 0.), centre, mask, &mut |c| {
        let room = FOCUS.0 - F_TEXT - 20.;
        let (title, ink) = match &f.task {
            Some(t) => (t.as_str(), k.text),
            None => ("No task attached", k.secondary),
        };
        let left = (ox + F_TEXT) as i32;
        c.bold = true;
        let title = fit(c, title, 16, room);
        c.text(&title, left, (oy + 76.) as i32, 16, ink);
        c.bold = false;
        let soft = mix(k.secondary, k.text, 0.5);
        let kind = kind(c, f, room);
        c.text(&kind, left, (oy + 98.) as i32, 12, soft);
    });
    put(out, g, (row(3), 0.), centre, mask, &mut |c| {
        let (line, h) = F_BUTTONS;
        for (hit, x, w) in focus_buttons(c, f) {
            let lit = hover == Some(hit);
            let (cx, cy) = (ox + x + w / 2., oy + line);
            let fill = match (hit, lit) {
                (FocusHit::Toggle, false) => k.text,
                (FocusHit::Toggle, true) => Color { a: 0.85, ..k.text },
                (_, true) => veil(k, 0.2),
                _ => veil(k, 0.11),
            };
            c.rect(ox + x, cy - h / 2., w, h, h / 2., fill);
            match hit {
                FocusHit::Toggle => {
                    let ink = if k.dark { rgb(0x1f1b19) } else { Color::WHITE };
                    toggle_glyph(c, cx, cy, 0.95, f.running, ink);
                }
                FocusHit::More => {
                    c.bold = true;
                    c.center(MORE, cx as i32, cy as i32, 13, k.text);
                    c.bold = false;
                }
                FocusHit::Stop => c.rect(cx - 5.5, cy - 5.5, 11., 11., 2.5, k.text),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_buttons_take_clicks_and_its_line_says_when_it_s_paused() {
        let mut f = FocusNow {
            length_secs: Some(25 * 60),
            running: true,
            label: "Sprint".into(),
            ..Default::default()
        };
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        assert_eq!(kind(&mut c, &f, 226.), "Sprint · 25 min");
        f.running = false;
        assert_eq!(kind(&mut c, &f, 226.), "Paused · Sprint · 25 min");
        f.label = "Pomodoro · round 2 of 4".into();
        let whole = "Paused · Pomodoro · round 2 of 4";
        assert_eq!(kind(&mut c, &f, 226.), whole, "no room for its length");
        let capsule = Shape::default();
        let left = card_left(capsule, FOCUS.0);
        let mut hits = |f: &FocusNow| -> Vec<_> {
            let laid = focus_buttons(&mut Canvas::new(&mut fonts, 1, 1), f);
            assert!(laid.last().is_some_and(|(_, x, w)| x + w < FOCUS.0 - 18.));
            for (hit, x, w) in &laid {
                let at = left + x + w / 2.;
                let y = F_BUTTONS.0;
                assert_eq!(focus_hit(&mut fonts, capsule, f, at, y), Some(*hit));
                assert_eq!(focus_hit(&mut fonts, capsule, f, at, y - 24.), None);
            }
            laid.iter().map(|b| b.0).collect()
        };
        use FocusHit::{More, Stop, Toggle};
        assert_eq!(hits(&f), [Toggle, More, Stop]);
        // Flow counts up: there's nothing to add to.
        (f.length_secs, f.label) = (None, "Flow".into());
        assert_eq!(hits(&f), [Toggle, Stop]);
        let mut c = Canvas::new(&mut fonts, 1, 1);
        assert_eq!(kind(&mut c, &f, 226.), "Paused · Flow");
    }
}
