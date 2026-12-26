//! The Focus card: the ring with the clock, the task, and the buttons.
use super::super::{
    island::{Island, Mode, Shape, FOCUS},
    model::FocusNow,
};
use super::{
    canvas::{fit, Canvas, Fonts},
    card_left,
    compose::put,
    faint,
    tabs::{draw_tabs, tabs_at, Tabs},
};
use crate::theme::Colors;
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
/// The ring's centre and radius.
const F_RING: (f32, f32, f32) = (70., 110., 44.);
/// Where the task and buttons start.
const F_TEXT: f32 = 140.;
/// The buttons' line and height.
const F_BUTTONS: (f32, f32) = (146., 28.);

/// The Focus card's buttons: which, their label, left edge and width.
/// +5 min only on a countdown.
fn focus_buttons(c: &mut Canvas, f: &FocusNow) -> Vec<(FocusHit, &'static str, f32, f32)> {
    let mut list = vec![(FocusHit::Toggle, if f.running { "Pause" } else { "Resume" })];
    if f.length_secs.is_some() {
        list.push((FocusHit::More, "+5 min"));
    }
    list.push((FocusHit::Stop, "Stop"));
    let mut x = F_TEXT;
    list.into_iter()
        .map(|(hit, label)| {
            let w = c.width(label, 12) + 26.;
            let b = (hit, label, x, w);
            x += w + 6.;
            b
        })
        .collect()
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
        .find(|(_, _, bx, bw)| (*bx - 2. ..*bx + bw + 2.).contains(&lx))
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
        let tone = if f.running { k.accent } else { k.secondary };
        c.round_arc(cx, cy, r, 1., 6., faint(0.1));
        c.round_arc(cx, cy, r, f.progress(now), 6., tone);
        c.center(&f.clock(now), cx as i32, (cy - 5.) as i32, 26, k.text);
        let under = match (f.running, f.length_secs) {
            (false, _) => "paused",
            (true, Some(_)) => "left",
            (true, None) => "so far",
        };
        c.center(under, cx as i32, (cy + 18.) as i32, 11, k.secondary);
    });
    put(out, g, (row(2), 0.), centre, mask, &mut |c| {
        let room = FOCUS.0 - F_TEXT - 18.;
        let (title, ink) = match &f.task {
            Some(t) => (t.as_str(), k.text),
            None => ("No task attached", k.secondary),
        };
        c.bold = true;
        let title = fit(c, title, 14, room);
        c.text(&title, (ox + F_TEXT) as i32, (oy + 88.) as i32, 14, ink);
        c.bold = false;
        let label = fit(c, &f.label, 12, room);
        c.text(
            &label,
            (ox + F_TEXT) as i32,
            (oy + 110.) as i32,
            12,
            k.secondary,
        );
    });
    put(out, g, (row(3), 0.), centre, mask, &mut |c| {
        let (line, h) = F_BUTTONS;
        for (hit, label, x, w) in focus_buttons(c, f) {
            let lit = hover == Some(hit);
            c.rect(
                ox + x,
                oy + line - h / 2.,
                w,
                h,
                h / 2.,
                faint(if lit { 0.18 } else { 0.09 }),
            );
            c.center(
                label,
                (ox + x + w / 2.) as i32,
                (oy + line) as i32,
                12,
                k.text,
            );
        }
    });
}
