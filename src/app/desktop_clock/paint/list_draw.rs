//! Drawing the notification list on the Today card.
use super::super::{
    island::{ease, Island, Mode, LIST_W},
    notify::Notice,
};
use super::{
    ago,
    canvas::{fit, Canvas},
    compose::{lay_slide, layered, put},
    glyphs::{bell, chevron, crescent, cross, face, tile},
    list::{
        below_chip, Laid, LaidGroup, LaidNote, List, NoteHit, BUTTON_H, DND_ROOM, G_HEAD, ICON,
        LINE_H, MORE_H, N_PAD, PRIV_ROOM, ROW_W, SIDE, TEXT_X, TITLE_H, TOOLS, VIEW_TOP,
    },
    rgb, veil, CAMERA_TONE, SCREEN_TONE,
};
use crate::theme::{mix, Colors};
use iced::Color;
use std::time::Instant;
use tiny_skia::{Mask, Pixmap};

/// The part of the window the list shows: inside the card's shape, and
/// fading out at an edge with more beyond it.
#[allow(clippy::too_many_arguments)]
fn list_mask(
    w: i32,
    h: i32,
    card: Option<&Mask>,
    top: f32,
    view: f32,
    fade_top: bool,
    fade_bottom: bool,
) -> Option<Mask> {
    let mut m = Mask::new(w as u32, h as u32)?;
    let (w, h) = (w as usize, h as usize);
    let data = m.data_mut();
    for y in 0..h {
        let fy = y as f32 + 0.5;
        let mut a = if (top..top + view).contains(&fy) {
            1.
        } else {
            0.
        };
        if fade_top {
            a *= ((fy - top) / 26.).clamp(0., 1.);
        }
        if fade_bottom {
            a *= ((top + view - fy) / 34.).clamp(0., 1.);
        }
        let v = (a * 255.).round() as u8;
        data[y * w..(y + 1) * w].fill(v);
    }
    if let Some(card) = card {
        for (d, c) in data.iter_mut().zip(card.data()) {
            *d = ((*d as u16 * *c as u16 + 127) / 255) as u8;
        }
    }
    Some(m)
}

/// One notification, its top left at `(x, y)`: its icon, title, when, its
/// lines and buttons; under the pointer its × (in place of when) and, with
/// more to read, its chevron.
#[allow(clippy::too_many_arguments)]
fn draw_note(
    c: &mut Canvas,
    k: &Colors,
    l: &List,
    n: &Notice,
    ln: &LaidNote,
    i: usize,
    (x, y): (f32, f32),
) {
    let hover = l.hover.and_then(|h| h.note()) == Some((i, ln.j));
    let h = ln.h.max(1.);
    c.rect(
        x,
        y,
        ROW_W,
        h,
        14.,
        veil(k, if hover { 0.085 } else { 0.05 }),
    );
    if ln.glow > 0. {
        c.ring(
            x,
            y,
            ROW_W,
            h,
            14.,
            1.5,
            Color {
                a: 0.9 * ln.glow,
                ..k.accent
            },
        );
    }
    // Folding to nothing: only its card, no words spilling out of it.
    if ln.h < ln.rest_h * 0.6 {
        return;
    }
    face(c, n, x + N_PAD, y + N_PAD, ICON);
    let tx = x + TEXT_X;
    let ty = y + N_PAD + TITLE_H / 2.;
    // With no app headers on the list, each says its app.
    let when = fit(c, &format!("{} · {}", n.app, ago(n.at, l.wall)), 12, 130.);
    let ww = c.width(&when, 12);
    if hover {
        let lit = l.hover == Some(NoteHit::Dismiss(i, ln.j));
        let (cx, cy) = (x + ROW_W - 19., y + 19.);
        c.circle(cx, cy, 11., veil(k, if lit { 0.22 } else { 0.1 }));
        cross(c, cx, cy, 3., if lit { k.text } else { k.secondary });
    } else {
        c.text(
            &when,
            (x + ROW_W - 12. - ww) as i32,
            ty as i32,
            12,
            k.secondary,
        );
    }
    let title = if n.title.is_empty() { &n.app } else { &n.title };
    c.bold = true;
    let title = fit(c, title, 13, ROW_W - TEXT_X - 12. - ww.max(22.) - 8.);
    c.text(&title, tx as i32, ty as i32, 13, k.text);
    c.bold = false;
    let ink = mix(k.secondary, k.text, 0.5);
    for (r, line) in ln.lines.iter().enumerate() {
        let ly = y + N_PAD + TITLE_H + LINE_H * r as f32;
        if ly + LINE_H > y + h + 1. {
            break;
        }
        c.text(line, tx as i32, (ly + LINE_H / 2.) as i32, 12, ink);
    }
    if ln.buttons_y + BUTTON_H <= h + 1. {
        for (b, (label, bx, bw)) in ln.buttons.iter().enumerate() {
            let lit = l.hover == Some(NoteHit::Button(i, ln.j, b));
            let fill = match (b, lit) {
                (0, true) => Color {
                    a: 0.42,
                    ..k.accent
                },
                (0, false) => Color {
                    a: 0.28,
                    ..k.accent
                },
                (_, true) => veil(k, 0.2),
                _ => veil(k, 0.09),
            };
            let by = y + ln.buttons_y;
            c.button(x + bx, by, *bw, BUTTON_H, label, fill, k.text);
        }
    }
    if hover && ln.more_text {
        let lit = l.hover == Some(NoteHit::Expand(i, ln.j));
        let (cx, cy) = (x + ROW_W - 19., y + h - 19.);
        c.circle(cx, cy, 11., veil(k, if lit { 0.22 } else { 0.1 }));
        let full = l.full.contains(&ln.key);
        chevron(c, cx, cy, full, if lit { k.text } else { k.secondary });
    }
}

/// An app's group, its top left at `(x, y)`: its header (the app's tile and
/// name, how many, and under the pointer its Clear), the notifications
/// that aren't moving on their own, and its "Show more" line.
#[allow(clippy::too_many_arguments)]
fn draw_group(
    c: &mut Canvas,
    k: &Colors,
    l: &List,
    laid: &Laid,
    lg: &LaidGroup,
    (x, y): (f32, f32),
    moving: &dyn Fn(&LaidNote) -> bool,
) {
    let grp = &l.groups[lg.i];
    let Some(first) = grp.items.first().and_then(|&i| l.items.get(i)) else {
        return;
    };
    let hy = y + G_HEAD / 2.;
    if lg.head > 0. {
        group_head(c, k, l, laid, lg, first, (x, hy));
    }
    for ln in lg.notes.iter().filter(|n| !moving(n)) {
        if let Some(n) = l.items.get(ln.idx) {
            draw_note(c, k, l, n, ln, lg.i, (x, y + ln.y - lg.y));
        }
    }
    show_more(c, k, l, lg, first, (x, y));
}

/// An app's group's header: its tile and name, how many, and under the
/// pointer its Clear.
#[allow(clippy::too_many_arguments)]
fn group_head(
    c: &mut Canvas,
    k: &Colors,
    l: &List,
    laid: &Laid,
    lg: &LaidGroup,
    first: &Notice,
    (x, hy): (f32, f32),
) {
    let grp = &l.groups[lg.i];
    tile(c, first, x + 8., hy - 8., 16.);
    c.bold = true;
    let name = fit(c, &grp.app, 12, ROW_W - 120.);
    c.text(&name, (x + 32.) as i32, hy as i32, 12, k.text);
    let nw = c.width(&name, 12);
    c.bold = false;
    if grp.items.len() > 1 {
        let count = grp.items.len().to_string();
        c.text(
            &count,
            (x + 32. + nw + 8.) as i32,
            hy as i32,
            12,
            k.secondary,
        );
    }
    if l.hover.and_then(|h| h.group()) == Some(lg.i) {
        let lit = l.hover == Some(NoteHit::ClearApp(lg.i));
        let w = laid.clear_app;
        let cx = x + ROW_W - 8. - w;
        c.rect(
            cx,
            hy - 11.,
            w,
            22.,
            11.,
            veil(k, if lit { 0.2 } else { 0.08 }),
        );
        c.center(
            "Clear",
            (cx + w / 2.) as i32,
            hy as i32,
            12,
            if lit { k.text } else { k.secondary },
        );
    }
}

/// A group's "Show more" line: a little stack of tiles and the words.
fn show_more(
    c: &mut Canvas,
    k: &Colors,
    l: &List,
    lg: &LaidGroup,
    first: &Notice,
    (x, y): (f32, f32),
) {
    if let Some((my, more, open)) = lg.more {
        let my = y + my - lg.y;
        let lit = l.hover == Some(NoteHit::More(lg.i));
        if lit {
            c.rect(x, my + 1., ROW_W, MORE_H - 4., 13., veil(k, 0.05));
        }
        let cy = my + MORE_H / 2. - 1.;
        // A little stack of the app's tiles, for what's tucked away.
        for s in (0..more.min(3)).rev() {
            let sx = x + 10. + 9. * s as f32;
            c.rect(
                sx - 1.,
                cy - 8.,
                16.,
                16.,
                5.5,
                Color::from_rgba8(30, 28, 26, 1.),
            );
            c.rect(sx, cy - 7., 14., 14., 4.5, rgb(first.tone));
        }
        let label = if open {
            "Show less".to_owned()
        } else {
            format!("Show {more} more")
        };
        let lx = x + 10. + 9. * more.min(3) as f32 + 14.;
        let ink = if lit { k.text } else { k.secondary };
        c.text(&label, lx as i32, cy as i32, 12, ink);
        chevron(c, x + ROW_W - 16., cy, open, ink);
    }
}

/// The list card's rows: the toolbar (Do not disturb and Clear
/// all, written out), the Do not disturb line, then each app's group rising
/// in after the one before, inside the part shown, which scrolls and fades
/// at an edge with more beyond it; the chip saying how many wait below, and
/// the hint at the bottom. A group leaving, and a notification going or
/// swiped, slide out to the right; a new one drops in, lit.
#[allow(clippy::too_many_arguments)]
pub(super) fn notice_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    l: &List,
    laid: &Laid,
    motion: bool,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&Mask>,
) {
    let centre = (ox + LIST_W / 2., oy + laid.h / 2.);
    let row = |i: usize| island.row(Mode::Card, i, now, motion);
    let any = !l.items.is_empty();
    if let Some((bx, bw)) = laid.privacy {
        put(out, g, (row(0), 0.), centre, mask, &mut |c| {
            privacy_line(c, k, l, (bx, bw), (ox, oy + VIEW_TOP));
        });
    }
    put(out, g, (row(1), 0.), centre, mask, &mut |c| {
        let (top, th) = TOOLS;
        let cy = oy + top + th / 2.;
        if laid.title {
            c.text("Notifications", (ox + 18.) as i32, cy as i32, 15, k.text);
        }
        // Do not disturb: a moon, the words, and a switch.
        let (dx, dw) = laid.dnd;
        let hot = l.hover == Some(NoteHit::Dnd);
        c.rect(
            ox + dx,
            oy + top,
            dw,
            th,
            th / 2.,
            veil(k, if hot { 0.16 } else { 0.08 }),
        );
        crescent(c, ox + dx + 16., cy, 5., k.text);
        c.text(
            "Do not disturb",
            (ox + dx + 29.) as i32,
            cy as i32,
            12,
            k.text,
        );
        let on = ease(l.dnd_line);
        let sx = ox + dx + dw - 8. - 24.;
        let off = veil(k, 0.18);
        let track = Color {
            r: off.r + (k.accent.r - off.r) * on,
            g: off.g + (k.accent.g - off.g) * on,
            b: off.b + (k.accent.b - off.b) * on,
            a: off.a + (1. - off.a) * on,
        };
        c.rect(sx, cy - 7., 24., 14., 7., track);
        c.circle(sx + 7. + 10. * on, cy, 5., Color::WHITE);
        // Clear all: faint when there's nothing to clear.
        let (cx, cw) = laid.clear;
        let hot = any && l.hover == Some(NoteHit::Clear);
        let fill = veil(k, if hot { 0.16 } else { 0.08 });
        let ink = if any { k.text } else { k.secondary };
        c.button(ox + cx, oy + top, cw, th, "Clear all", fill, ink);
    });
    if l.dnd_line > 0. {
        let a = row(1).min(ease(l.dnd_line));
        put(out, g, (a, 0.), centre, mask, &mut |c| {
            let y = oy + laid.top - DND_ROOM * ease(l.dnd_line);
            let tint = Color {
                a: 0.15,
                ..k.accent
            };
            c.rect(ox + 14., y, LIST_W - 28., DND_ROOM - 8., 10., tint);
            let cy = y + (DND_ROOM - 8.) / 2.;
            let ink = mix(k.accent, k.text, 0.55);
            crescent(c, ox + 28., cy, 4.5, ink);
            let say = "No banners. New ones still arrive here.";
            let say = fit(c, say, 12, LIST_W - 28. - 40.);
            c.text(&say, (ox + 40.) as i32, cy as i32, 12, ink);
        });
    }
    if !any {
        put(out, g, (row(2), 0.), centre, mask, &mut |c| {
            let (cx, cy) = (ox + LIST_W / 2., oy + laid.top + 32.);
            c.circle(cx, cy, 20., veil(k, 0.07));
            bell(c, cx, cy - 1., k.secondary);
            c.bold = true;
            c.center(
                "You're all caught up",
                cx as i32,
                (cy + 40.) as i32,
                13,
                k.text,
            );
            c.bold = false;
            c.center(
                "New notifications will show up here.",
                cx as i32,
                (cy + 59.) as i32,
                12,
                k.secondary,
            );
        });
        return;
    }
    let (ew, eh) = (out.width() as i32, out.height() as i32);
    let fade_top = l.scroll > 0.5;
    let fade_bottom = l.scroll < laid.most_scroll() - 0.5;
    let clip = list_mask(
        ew,
        eh,
        mask,
        oy + laid.top,
        laid.view,
        fade_top,
        fade_bottom,
    );
    let clip = clip.as_ref().or(mask);
    let moving = |n: &LaidNote| n.alpha < 0.999 || n.dx != 0. || n.rise != 0. || n.glow > 0.;
    let (view_a, view_b) = (l.scroll - 8., l.scroll + laid.view + 8.);
    let mut r = 0;
    for lg in &laid.groups {
        if lg.y + lg.h < view_a || lg.y > view_b || lg.alpha <= 0. {
            continue;
        }
        let a = row(2 + r);
        r += 1;
        let (x, y) = (ox + SIDE, oy + laid.top + lg.y - l.scroll);
        let how = if lg.dx > 0. {
            (a * lg.alpha, lg.dx)
        } else {
            (a, 0.)
        };
        put(out, g, how, centre, clip, &mut |c| {
            draw_group(c, k, l, laid, lg, (x, y), &moving)
        });
        // The ones moving on their own, each laid in at its own opacity.
        for ln in lg.notes.iter().filter(|n| moving(n) && n.alpha > 0.) {
            let Some(n) = l.items.get(ln.idx) else {
                continue;
            };
            let ny = y + ln.y - lg.y + ln.rise;
            layered(
                out,
                g.fonts,
                |c| draw_note(c, k, l, n, ln, lg.i, (x, ny)),
                |out, layer| {
                    let a = (a * ln.alpha * lg.alpha).min(1.);
                    lay_slide(out, layer, a, ln.dx + lg.dx, clip)
                },
            );
        }
    }
    // The chip saying how many more wait below, when some do.
    if laid.below > 0 {
        put(out, g, (row(2 + r), 0.), centre, mask, &mut |c| {
            let (bx, by, bw, bh) = below_chip(laid);
            let lit = l.hover == Some(NoteHit::Below);
            let fill = if lit {
                Color::from_rgba8(74, 72, 68, 0.97)
            } else {
                Color::from_rgba8(58, 56, 52, 0.95)
            };
            let label = format!("↓ {} more", laid.below);
            // Dark in both themes, and so is its text light.
            c.button(ox + bx, oy + by, bw, bh, &label, fill, k.tooltip_text);
        });
    }
}

/// The camera's or the screen's line on the list, its top left at
/// `(x, y)`: who, since when, and Review.
fn privacy_line(c: &mut Canvas, k: &Colors, l: &List, (bx, bw): (f32, f32), (x, y): (f32, f32)) {
    let p = l.privacy;
    let tone = rgb(if p.camera.is_some() {
        CAMERA_TONE
    } else {
        SCREEN_TONE
    });
    let h = PRIV_ROOM - 8.;
    c.rect(x + 14., y, LIST_W - 28., h, 10., Color { a: 0.13, ..tone });
    let cy = y + h / 2.;
    c.circle(x + 30., cy, 6., Color { a: 0.3, ..tone });
    c.circle(x + 30., cy, 3.5, tone);
    let mut said = Vec::new();
    if let Some((who, since)) = &p.camera {
        said.push(format!("Camera in use by {who} · since {since}"));
    }
    if let Some((who, since)) = &p.screen {
        said.push(format!("Screen shared by {who} · since {since}"));
    }
    let line = fit(c, &said.join("  ·  "), 12, bx - 44. - 8.);
    c.text(&line, (x + 44.) as i32, cy as i32, 12, k.text);
    let hot = l.hover == Some(NoteHit::Review);
    c.rect(
        x + bx,
        cy - 11.,
        bw,
        22.,
        11.,
        veil(k, if hot { 0.2 } else { 0.1 }),
    );
    c.center("Review", (x + bx + bw / 2.) as i32, cy as i32, 12, k.text);
}
