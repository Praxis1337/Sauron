//! What the banner-sized island shows: a notification peeking or opened,
//! and what the island asks, with their buttons' hits.
use super::super::{
    island::{Shape, ASK, ASK_LINE, NOTICE, PEEK_H, PEEK_MOST},
    model::{Ask, AskKind},
    notify::Notice,
};
use super::{
    ago,
    canvas::{app_ago, between, fit, round_path, wrap, Canvas, Fonts},
    card_left,
    glyphs::face,
    grown::Notes,
    veil,
};
use crate::{
    icons::Icon,
    theme::{self, mix, Colors},
};
use iced::Color;
use std::time::Instant;
use tiny_skia::{FillRule, Transform};

/// A banner peeking, laid out: how wide it is, its title and text as cut
/// to fit, and the chip of how many more wait.
pub(super) struct Peek {
    pub(super) w: f32,
    title: String,
    tw: f32,
    body: String,
    bw: f32,
    more: Option<(String, f32)>,
}

/// One line: who (the sender's face or the app's tile, the title), as much
/// of the text as fits, and how many more wait.
pub(super) fn peek_layout(c: &mut Canvas, n: &Notice, waiting: usize) -> Peek {
    let title = if n.title.is_empty() { &n.app } else { &n.title };
    c.bold = true;
    let title = fit(c, title, 13, 190.);
    let tw = c.width(&title, 13);
    c.bold = false;
    let more = (waiting > 0).then(|| {
        let s = format!("+{waiting}");
        let w = c.width(&s, 11) + 14.;
        (s, w)
    });
    let fixed = 6. + 24. + 9. + tw + 9. + 6. + more.as_ref().map_or(0., |(_, w)| w + 9.);
    let room = (PEEK_MOST - fixed - 9.).min(200.);
    let body = if n.body.is_empty() || room < 30. {
        String::new()
    } else {
        fit(c, &n.body, 13, room)
    };
    let bw = if body.is_empty() {
        0.
    } else {
        c.width(&body, 13) + 9.
    };
    Peek {
        w: (fixed + bw).clamp(150., PEEK_MOST),
        title,
        tw,
        body,
        bw,
        more,
    }
}

/// The banner peeking, its top left at `(ox, oy)`.
pub(super) fn peek_content(c: &mut Canvas, k: &Colors, n: &Notice, p: &Peek, (ox, oy): (f32, f32)) {
    let cy = oy + PEEK_H / 2.;
    face(c, n, ox + 6., cy - 12., 24.);
    let mut x = ox + 39.;
    c.bold = true;
    c.text(&p.title, x as i32, cy as i32, 13, k.text);
    c.bold = false;
    x += p.tw + 9.;
    if !p.body.is_empty() {
        let ink = mix(k.secondary, k.text, 0.4);
        c.text(&p.body, x as i32, cy as i32, 13, ink);
        x += p.bw;
    }
    if let Some((s, w)) = &p.more {
        c.rect(x, cy - 8., *w, 16., 8., veil(k, 0.12));
        c.center(s, (x + w / 2.) as i32, cy as i32, 11, k.text);
    }
}

// The opened banner's layout.
/// Where its text starts, from its left.
const FULL_TEXT: f32 = 61.;
/// Its buttons' line: top, height.
const FULL_BUTTONS: (f32, f32) = (72., 24.);

/// What a click on the opened banner lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BannerHit {
    /// What it's about: the app's action, or its window.
    Open,
    /// Off the list, unopened.
    Read,
    /// The banner itself: as Open.
    Banner,
}

/// The opened banner's buttons: what each does, its label, left edge
/// (from the banner's left) and width. Two at most: Dismiss, always in the
/// same place, then Open, when there's something to open (the app's action,
/// a GTK app's, or its window).
fn full_buttons(c: &mut Canvas, n: &Notice, can_open: bool) -> Vec<(BannerHit, String, f32, f32)> {
    let mut labels = vec![(BannerHit::Read, "Dismiss".to_owned())];
    if can_open || n.gtk.is_some() {
        labels.push((BannerHit::Open, format!("Open {}", n.app)));
    }
    // Measured bold, as they're drawn.
    c.bold = true;
    let mut x = FULL_TEXT;
    let all = labels
        .into_iter()
        .map(|(hit, label)| {
            let label = fit(c, &label, 12, 180.);
            let w = c.width(&label, 12) + 24.;
            let at = x;
            x += w + 6.;
            (hit, label, at, w)
        })
        .collect();
    c.bold = false;
    all
}

/// What's under `(x, y)` in the grown window, on the opened banner.
pub fn banner_hit(
    fonts: &mut Fonts,
    capsule: Shape,
    n: &Notice,
    can_open: bool,
    x: f32,
    y: f32,
) -> Option<BannerHit> {
    let lx = x - card_left(capsule, NOTICE.0);
    if !(0. ..NOTICE.0).contains(&lx) || !(0. ..NOTICE.1).contains(&y) {
        return None;
    }
    let (top, h) = FULL_BUTTONS;
    if (top..top + h).contains(&y) {
        let mut c = Canvas::new(fonts, 1, 1);
        for (hit, _, bx, bw) in full_buttons(&mut c, n, can_open) {
            if (bx..bx + bw).contains(&lx) {
                return Some(hit);
            }
        }
    }
    Some(BannerHit::Banner)
}

/// The opened banner's words, from `(ox, oy)`: the meta on
/// the right (none when empty), the bold title, and two lines of the body.
fn banner_text(
    c: &mut Canvas,
    k: &Colors,
    (ox, oy): (f32, f32),
    title: &str,
    meta: &str,
    body: &str,
) {
    let (w, _) = NOTICE;
    let tx = ox + FULL_TEXT;
    let mw = if meta.is_empty() {
        0.
    } else {
        c.width(meta, 12)
    };
    if mw > 0. {
        c.text(
            meta,
            (ox + w - 14. - mw) as i32,
            (oy + 23.) as i32,
            12,
            k.secondary,
        );
    }
    c.bold = true;
    let title = fit(c, title, 14, w - FULL_TEXT - 14. - mw - 8.);
    c.text(&title, tx as i32, (oy + 23.) as i32, 14, k.text);
    c.bold = false;
    let ink = mix(k.secondary, k.text, 0.5);
    for (i, line) in wrap(c, body, 13, w - FULL_TEXT - 14., 2).iter().enumerate() {
        c.text(line, tx as i32, (oy + 43. + 17. * i as f32) as i32, 13, ink);
    }
}

/// The banner opened under the pointer: the app's tile, the title with the
/// app's name and how long ago, two lines of text, and its buttons; its
/// top left at `(ox, oy)`.
pub(super) fn full_content(
    c: &mut Canvas,
    k: &Colors,
    n: &Notice,
    notes: &Notes,
    (ox, oy): (f32, f32),
) {
    face(c, n, ox + 12., oy + 12., 38.);
    let meta = app_ago(c, &n.app, &ago(n.at, notes.list.wall), 140.);
    let title = if n.title.is_empty() { &n.app } else { &n.title };
    banner_text(c, k, (ox, oy), title, &meta, &n.body);
    let (top, bh) = FULL_BUTTONS;
    for (hit, label, bx, bw) in full_buttons(c, n, notes.can_open) {
        let hot = notes.banner_hover == Some(hit);
        let fill = match (hit, hot) {
            (BannerHit::Open, true) => Color {
                a: 0.36,
                ..k.accent
            },
            (BannerHit::Open, false) => Color {
                a: 0.22,
                ..k.accent
            },
            (_, true) => veil(k, 0.2),
            _ => veil(k, 0.11),
        };
        c.button(ox + bx, oy + top, bw, bh, &label, fill, k.text);
    }
}

/// What a kind of ask looks like: its icon, its tile's colours (top and
/// bottom), and its main button's colour and ink. Blue for an eye break,
/// warm for a Share offer, red for an alert, amber for Attendo's sign-in and
/// hours that can't be saved.
struct AskLook {
    icon: Icon,
    tile: (u32, u32),
    main: u32,
    ink: u32,
}

fn ask_look(kind: AskKind) -> AskLook {
    let (icon, tile, main, ink) = match kind {
        AskKind::Alert => (Icon::Shield, (0xe2604f, 0xbf3b2c), 0xbf3b2c, 0xffffff),
        AskKind::Break => (Icon::Eye, (0x5b9be0, 0x2f6fb4), 0x2f6fb4, 0xffffff),
        AskKind::Share => (Icon::Download, (0xe08760, 0xb9512f), 0xb9512f, 0xffffff),
        AskKind::Attendo => (Icon::Verified, (0xe0a04a, 0xa8701f), 0xffb35c, 0x2b1a06),
        AskKind::Space => (
            Icon::AlertTriangle,
            (0xe0a04a, 0xa8701f),
            0xffb35c,
            0x2b1a06,
        ),
    };
    AskLook {
        icon,
        tile,
        main,
        ink,
    }
}

/// What's said on the ask's right: the time to an eye break, or how many
/// more wait. An alert that hides by itself only has its button filling.
fn ask_meta(ask: &Ask, now: Instant) -> String {
    match ask.until {
        Some((until, _)) if ask.kind == AskKind::Break => {
            let left = until.saturating_duration_since(now).as_secs_f32();
            format!("in {} s", left.ceil())
        }
        _ => ask.meta.clone(),
    }
}

/// Its tile, from its top left; where its text starts, and the room on its
/// right.
const ASK_TILE: (f32, f32) = (16., 42.);
const ASK_TEXT: f32 = 72.;
const ASK_SIDE: f32 = 18.;
/// The middle of its tile, where its light comes from.
pub(super) const ASK_LIGHT: (f32, f32) = (37., 37.);
/// Its buttons: how tall, and how far above its bottom.
const ASK_BUTTONS: (f32, f32) = (28., 14.);

fn ask_body(c: &mut Canvas, ask: &Ask) -> Vec<String> {
    wrap(c, &ask.body, 13, ASK.0 - ASK_TEXT - ASK_SIDE, 2)
}

/// How tall the ask is: a second line of text has room of its own.
pub(super) fn ask_height(c: &mut Canvas, ask: &Ask) -> f32 {
    ASK.1 + ASK_LINE * (ask_body(c, ask).len().max(1) - 1) as f32
}

/// A button's room round its label, as it likes it, and the least it
/// gets when the line is tight; the gap between two.
const ASK_PAD: (f32, f32) = (26., 16.);
const ASK_GAP: f32 = 8.;

/// The ask's buttons, from the left: which (by place), label, left edge
/// (from the banner's left) and width. The first is the main one: it stands
/// last, as in every popup. Every one of them, on one line: none is ever
/// dropped, as each answers differently ("Dismiss all", last, answers
/// every alert waiting). When their labels are too wide, the buttons first
/// take less room round their labels, then the widest labels are shortened
/// to fit.
fn ask_buttons(c: &mut Canvas, ask: &Ask) -> Vec<(usize, String, f32, f32)> {
    let room = ASK.0 - ASK_SIDE - ASK_TEXT;
    // Measured bold, as they're drawn.
    c.bold = true;
    let labels: Vec<String> = ask.buttons.iter().map(|l| fit(c, l, 12, 140.)).collect();
    let widths: Vec<f32> = labels.iter().map(|l| c.width(l, 12)).collect();
    let n = labels.len() as f32;
    let gaps = ASK_GAP * (n - 1.).max(0.);
    let words: f32 = widths.iter().sum();
    let (most, least) = ASK_PAD;
    let pad = ((room - gaps - words) / n.max(1.)).clamp(least, most);
    let longest = level(&widths, room - gaps - pad * n);
    let mut x = ASK_TEXT;
    let all: Vec<_> = labels.into_iter().zip(widths).enumerate().collect();
    let laid = all
        .into_iter()
        .rev()
        .map(|(i, (label, w))| {
            let (label, w) = if w > longest {
                let short = fit(c, &label, 12, longest);
                let w = c.width(&short, 12);
                (short, w)
            } else {
                (label, w)
            };
            let at = x;
            x += w + pad + ASK_GAP;
            (i, label, at, w + pad)
        })
        .collect();
    c.bold = false;
    laid
}

/// The widest any of `widths` may be for them all to add up to no more
/// than `room`: the widest are cut down to the same width, the rest stay.
/// Infinite when they already fit.
fn level(widths: &[f32], room: f32) -> f32 {
    let mut sorted = widths.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut left = room;
    for (i, w) in sorted.iter().enumerate() {
        let rest = (sorted.len() - i) as f32;
        if w * rest > left {
            return (left / rest).max(0.);
        }
        left -= w;
    }
    f32::INFINITY
}

/// The middle of the ask's button `i`, from the grown window's left (the
/// capsule in its middle) and from the island's top.
#[cfg(test)]
pub fn ask_button_at(fonts: &mut Fonts, ask: &Ask, i: usize) -> (f32, f32) {
    let mut c = Canvas::new(fonts, 1, 1);
    let (h, up) = ASK_BUTTONS;
    let top = ask_height(&mut c, ask) - up - h;
    let laid = ask_buttons(&mut c, ask);
    let (_, _, x, w) = laid.iter().find(|b| b.0 == i).unwrap();
    let left = card_left(Shape::default(), ASK.0);
    (left + x + w / 2., top + h / 2.)
}

/// Which of the ask's buttons is under `(x, y)` in the grown window.
pub fn ask_hit(fonts: &mut Fonts, capsule: Shape, ask: &Ask, x: f32, y: f32) -> Option<usize> {
    let lx = x - card_left(capsule, ASK.0);
    let mut c = Canvas::new(fonts, 1, 1);
    let (h, up) = ASK_BUTTONS;
    let top = ask_height(&mut c, ask) - up - h;
    if !(top - 2. ..top + h + 2.).contains(&y) {
        return None;
    }
    ask_buttons(&mut c, ask)
        .into_iter()
        .find(|(_, _, bx, bw)| (*bx - 2. ..*bx + bw + 2.).contains(&lx))
        .map(|(i, ..)| i)
}

/// What the island asks: its icon in a solid tile, the title with its
/// countdown or how many more wait, up to two lines of text, and its
/// buttons, the main one solid; its top left at `(ox, oy)`. With a
/// countdown the main button fills up as it runs out: then it's as if
/// pressed.
pub(super) fn ask_content(
    c: &mut Canvas,
    k: &Colors,
    ask: &Ask,
    hover: Option<usize>,
    (ox, oy): (f32, f32),
    now: Instant,
) {
    let look = ask_look(ask.kind);
    let (side, size) = ASK_TILE;
    let (tx, ty) = (ox + side, oy + side);
    let tile = (theme::rgb(look.tile.0), theme::rgb(look.tile.1));
    if let Some(p) = round_path(tx, ty, size, size, 12.) {
        let fill = between((tx, ty), (tx, ty + size), tile.0, tile.1);
        c.img
            .fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
    }
    let mid = (tx + size / 2., ty + size / 2.);
    c.icon(look.icon, mid.0 as i32, mid.1 as i32, 22, Color::WHITE);
    // The words.
    let meta = ask_meta(ask, now);
    let mw = if meta.is_empty() {
        0.
    } else {
        c.width(&meta, 12)
    };
    let soft = mix(k.secondary, k.text, 0.6);
    let left = (ox + ASK_TEXT) as i32;
    if mw > 0. {
        let mx = (ox + ASK.0 - ASK_SIDE - mw) as i32;
        c.text(&meta, mx, (oy + 25.) as i32, 12, soft);
    }
    c.bold = true;
    let room = ASK.0 - ASK_TEXT - ASK_SIDE - if mw > 0. { mw + 8. } else { 0. };
    let title = fit(c, &ask.title, 14, room);
    c.text(&title, left, (oy + 25.) as i32, 14, k.text);
    c.bold = false;
    let body = ask_body(c, ask);
    for (i, line) in body.iter().enumerate() {
        let y = oy + 45. + ASK_LINE * i as f32;
        c.text(line, left, y as i32, 13, soft);
    }
    // The buttons.
    let (bh, up) = ASK_BUTTONS;
    let top = oy + ask_height(c, ask) - up - bh;
    let main = theme::rgb(look.main);
    for (i, label, bx, bw) in ask_buttons(c, ask) {
        let hot = hover == Some(i);
        let x = ox + bx;
        let ink = if i > 0 {
            let fill = veil(k, if hot { 0.2 } else { 0.11 });
            c.rect(x, top, bw, bh, bh / 2., fill);
            k.text
        } else {
            let lit = if hot {
                // Deeper, as every solid button.
                mix(main, Color::BLACK, if k.dark { 0.21 } else { 0.14 })
            } else {
                main
            };
            c.rect(x, top, bw, bh, bh / 2., lit);
            if let Some((until, total)) = ask.until {
                let left = until.saturating_duration_since(now).as_secs_f32();
                let left = (left / total.as_secs_f32().max(1.)).clamp(0., 1.);
                // What's still to fill is darker.
                let dark = mix(lit, Color::BLACK, 0.3);
                c.split(x, top, bw, bh, bh / 2., (lit, dark), 1. - left);
            }
            theme::rgb(look.ink)
        };
        c.bold = true;
        c.center(
            &label,
            (x + bw / 2.) as i32,
            (top + bh / 2.) as i32,
            12,
            ink,
        );
        c.bold = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::desktop_clock::notify;

    #[test]
    fn the_opened_banner_s_buttons_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let mut fonts = Fonts::new();
        let n = Notice::example("Chat", "Saad", "are you coming?");
        let left = card_left(capsule, NOTICE.0);
        let y = FULL_BUTTONS.0 + 10.;
        let buttons = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &n, true);
        let hits: Vec<_> = buttons.iter().map(|b| b.0).collect();
        assert_eq!(hits, [BannerHit::Read, BannerHit::Open], "Open is last");
        assert_eq!(buttons[0].1, "Dismiss");
        for (hit, _, x, w) in &buttons {
            assert_eq!(
                banner_hit(&mut fonts, capsule, &n, true, left + x + w / 2., y),
                Some(*hit)
            );
        }
        // A GTK app's has its action to open, and its own buttons stay
        // off the banner: Dismiss and Open, no more.
        let mut gtk = n.clone();
        gtk.gtk = Some(notify::Gtk {
            app_id: "org.example.Chat".into(),
            default: notify::Action {
                name: None,
                target: None,
            },
            buttons: vec![(
                "Reply".into(),
                notify::Action {
                    name: Some("reply".into()),
                    target: None,
                },
            )],
        });
        let b = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &gtk, false);
        let hits: Vec<_> = b.iter().map(|b| b.0).collect();
        assert_eq!(hits, [BannerHit::Read, BannerHit::Open]);
        gtk.app = "A very long application name indeed".into();
        let b = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &gtk, false);
        assert!(b.iter().all(|(_, _, x, w)| x + w <= NOTICE.0 - 14.));
        // No window to open: only Dismiss, where it always is.
        let only = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &n, false);
        assert_eq!(only, buttons[..1]);
        assert_eq!(
            banner_hit(&mut fonts, capsule, &n, false, left + 200., 30.),
            Some(BannerHit::Banner)
        );
        assert_eq!(
            banner_hit(&mut fonts, capsule, &n, false, left - 4., 30.),
            None
        );
        // A peek fits its content, up to its widest.
        let peek = peek_layout(&mut Canvas::new(&mut fonts, 1, 1), &n, 1);
        assert!(peek.w > 150. && peek.w < PEEK_MOST, "{}", peek.w);
        let long = Notice::example("Chat", "Saad", &"word ".repeat(80));
        let peek = peek_layout(&mut Canvas::new(&mut fonts, 1, 1), &long, 0);
        assert!(peek.w <= PEEK_MOST && peek.body.ends_with('…'));
        let lines = wrap(&mut Canvas::new(&mut fonts, 1, 1), &long.body, 13, 200., 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
    }

    #[test]
    fn asks_answer_by_their_buttons() {
        let ask = Ask {
            id: 7,
            kind: AskKind::Alert,
            title: "Someone signed in remotely".into(),
            body: "ssh from 10.11.2.4".into(),
            buttons: vec!["OK".into(), "See activity".into(), "Dismiss all".into()],
            meta: "1 of 2".into(),
            until: None,
        };
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let mut fonts = Fonts::new();
        let laid = ask_buttons(&mut Canvas::new(&mut fonts, 1, 1), &ask);
        assert_eq!(laid.len(), 3, "all three fit");
        let left = card_left(capsule, ASK.0);
        let (h, up) = ASK_BUTTONS;
        let top = ask_height(&mut Canvas::new(&mut fonts, 1, 1), &ask) - up - h;
        for (i, _, x, w) in &laid {
            assert_eq!(
                ask_hit(&mut fonts, capsule, &ask, left + x + w / 2., top + h / 2.),
                Some(*i)
            );
        }
        assert_eq!(
            ask_hit(&mut fonts, capsule, &ask, left + 120., 30.),
            None,
            "the text takes no click"
        );
    }

    #[test]
    fn an_ask_keeps_every_button_when_its_labels_are_too_wide() {
        // Far too wide for one line in any font: before, the last ones
        // were dropped, and with them "Dismiss all".
        let ask = Ask {
            id: 3,
            kind: AskKind::Alert,
            title: "The camera is on".into(),
            body: "Something is using the camera.".into(),
            buttons: vec![
                "Leave it running for the rest of the day".into(),
                "Show me everything it did".into(),
                "Dismiss all".into(),
            ],
            meta: "1 of 3".into(),
            until: None,
        };
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let mut fonts = Fonts::new();
        let laid = ask_buttons(&mut Canvas::new(&mut fonts, 1, 1), &ask);
        assert_eq!(laid.len(), 3, "every button stays");
        assert_eq!(laid[0].1, "Dismiss all", "the short one is whole");
        assert!(laid[1].1.ends_with('…') && laid[2].1.ends_with('…'));
        assert_eq!(laid[2].0, 0, "the main one stands last");
        let (_, _, x, w) = &laid[2];
        assert!(
            x + w <= ASK.0 - ASK_SIDE + 0.5,
            "all on the line ({})",
            x + w
        );
        for pair in laid.windows(2) {
            assert!(pair[0].2 + pair[0].3 < pair[1].2, "side by side");
        }
        let left = card_left(capsule, ASK.0);
        let (h, up) = ASK_BUTTONS;
        let top = ask_height(&mut Canvas::new(&mut fonts, 1, 1), &ask) - up - h;
        for (i, _, x, w) in &laid {
            assert_eq!(
                ask_hit(&mut fonts, capsule, &ask, left + x + w / 2., top + h / 2.),
                Some(*i),
                "each takes its clicks"
            );
        }
    }

    #[test]
    fn a_second_line_of_text_has_room_and_the_buttons_move_with_it() {
        let mut ask = Ask {
            id: 1,
            kind: AskKind::Space,
            title: "Low on space".into(),
            body: "One line.".into(),
            buttons: vec!["Open the folder".into()],
            meta: String::new(),
            until: None,
        };
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(&mut fonts, 1, 1);
        assert_eq!(ask_height(&mut c, &ask), ASK.1);
        ask.body = "word ".repeat(40);
        assert_eq!(ask_height(&mut c, &ask), ASK.1 + ASK_LINE);
        ask.body.clear();
        assert_eq!(ask_height(&mut c, &ask), ASK.1, "never less");
        ask.body = "word ".repeat(40);
        let capsule = Shape::default();
        let x = card_left(capsule, ASK.0) + ASK_TEXT + 10.;
        let last = ASK.1 + ASK_LINE - ASK_BUTTONS.1 - 4.;
        assert_eq!(ask_hit(&mut fonts, capsule, &ask, x, last), Some(0));
        ask.body.clear();
        assert_eq!(ask_hit(&mut fonts, capsule, &ask, x, last), None);
    }

    #[test]
    fn the_widest_labels_are_cut_down_to_one_width() {
        assert_eq!(level(&[50., 60.], 200.), f32::INFINITY, "they fit");
        // 300 to share: 40 stays, the other two get 130 each.
        assert_eq!(level(&[200., 40., 150.], 300.), 130.);
        assert_eq!(level(&[], 10.), f32::INFINITY);
        assert_eq!(level(&[80.], -5.), 0.);
    }
}
