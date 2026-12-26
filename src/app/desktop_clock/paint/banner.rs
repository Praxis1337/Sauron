//! What the banner-sized island shows: a notification peeking or opened,
//! and what the island asks, with their buttons' hits.
use super::super::{
    island::{Shape, NOTICE, PEEK_H, PEEK_MOST},
    model::{Ask, AskKind, Live},
    notify::Notice,
};
use super::{
    ago,
    canvas::{fit, wrap, Canvas, Fonts},
    card_left, faint,
    glyphs::face,
    grown::Notes,
    rgb, SHARE_TONE,
};
use crate::{
    icons::Icon,
    theme::{mix, Colors},
};
use iced::Color;
use std::time::Instant;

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
        c.rect(x, cy - 8., *w, 16., 8., faint(0.12));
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
/// (from the banner's left) and width. Two at most: Open, when there's
/// something to open (the app's action, a GTK app's, or its window), and
/// Dismiss.
fn full_buttons(c: &mut Canvas, n: &Notice, can_open: bool) -> Vec<(BannerHit, String, f32, f32)> {
    let mut labels = Vec::new();
    if can_open || n.gtk.is_some() {
        labels.push((BannerHit::Open, format!("Open {}", n.app)));
    }
    labels.push((BannerHit::Read, "Dismiss".to_owned()));
    let mut x = FULL_TEXT;
    labels
        .into_iter()
        .map(|(hit, label)| {
            let label = fit(c, &label, 12, 180.);
            let w = c.width(&label, 12) + 24.;
            let at = x;
            x += w + 6.;
            (hit, label, at, w)
        })
        .collect()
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

/// The opened banner's and the ask's words, from `(ox, oy)`: the meta on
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
    let meta = format!("{} · {}", n.app, ago(n.at, notes.list.wall));
    let meta = fit(c, &meta, 12, 140.);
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
            (_, true) => faint(0.2),
            _ => faint(0.09),
        };
        c.button(ox + bx, oy + top, bw, bh, &label, fill, k.text);
    }
}

/// What the island asks takes on a colour: red for an alert, sky blue for
/// an eye break, warm for a Share offer, amber for Attendo's sign-in
/// and hours that can't be saved.
pub(super) fn ask_tone(k: &Colors, kind: AskKind) -> Color {
    match kind {
        AskKind::Alert => mix(k.danger, Color::WHITE, 0.2),
        AskKind::Break => Color::from_rgb8(143, 199, 255),
        AskKind::Share => rgb(SHARE_TONE),
        AskKind::Attendo | AskKind::Space => mix(k.warning, Color::WHITE, 0.2),
    }
}

/// What's said on the ask's right: the time to an eye break, or how many
/// more wait. An alert that hides by itself only has its ring.
fn ask_meta(ask: &Ask, now: Instant) -> String {
    match ask.until {
        Some((until, _)) if ask.kind == AskKind::Break => Live::break_clock(until, now),
        _ => ask.meta.clone(),
    }
}

/// A button's room round its label, as it likes it, and the least it
/// gets when the line is tight; the gap between two.
const ASK_PAD: (f32, f32) = (26., 16.);
const ASK_GAP: f32 = 6.;

/// The ask's buttons: which (by place), label, left edge (from the
/// banner's left) and width. Every one of them, on one line: none is ever
/// dropped, as each answers differently ("Dismiss all", last, answers
/// every alert waiting). When their labels are too wide, the buttons first
/// take less room round their labels, then the widest labels are shortened
/// to fit.
fn ask_buttons(c: &mut Canvas, ask: &Ask) -> Vec<(usize, String, f32, f32)> {
    let room = NOTICE.0 - 14. - FULL_TEXT;
    let labels: Vec<String> = ask.buttons.iter().map(|l| fit(c, l, 12, 140.)).collect();
    let widths: Vec<f32> = labels.iter().map(|l| c.width(l, 12)).collect();
    let n = labels.len() as f32;
    let gaps = ASK_GAP * (n - 1.).max(0.);
    let words: f32 = widths.iter().sum();
    let (most, least) = ASK_PAD;
    let pad = ((room - gaps - words) / n.max(1.)).clamp(least, most);
    let longest = level(&widths, room - gaps - pad * n);
    let mut x = FULL_TEXT;
    labels
        .into_iter()
        .zip(widths)
        .enumerate()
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
        .collect()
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

/// Which of the ask's buttons is under `(x, y)` in the grown window.
pub fn ask_hit(fonts: &mut Fonts, capsule: Shape, ask: &Ask, x: f32, y: f32) -> Option<usize> {
    let lx = x - card_left(capsule, NOTICE.0);
    let (top, h) = FULL_BUTTONS;
    if !(top - 2. ..top + h + 2.).contains(&y) {
        return None;
    }
    let mut c = Canvas::new(fonts, 1, 1);
    ask_buttons(&mut c, ask)
        .into_iter()
        .find(|(_, _, bx, bw)| (*bx - 2. ..*bx + bw + 2.).contains(&lx))
        .map(|(i, ..)| i)
}

/// What the island asks: its icon in a round tile (its countdown's ring
/// running down round it), the title with its countdown or how many more
/// wait, two lines of text, and its buttons, the main one tinted; its top
/// left at `(ox, oy)`.
pub(super) fn ask_content(
    c: &mut Canvas,
    k: &Colors,
    ask: &Ask,
    hover: Option<usize>,
    (ox, oy): (f32, f32),
    now: Instant,
) {
    let tone = ask_tone(k, ask.kind);
    let (cx, cy, r) = (ox + 12. + 19., oy + 12. + 19., 19.);
    c.circle(cx, cy, r, Color { a: 0.22, ..tone });
    let icon = match ask.kind {
        AskKind::Alert => Icon::Shield,
        AskKind::Break => Icon::Eye,
        AskKind::Share => Icon::Download,
        AskKind::Attendo => Icon::Verified,
        AskKind::Space => Icon::AlertTriangle,
    };
    c.icon(icon, cx as i32, cy as i32, 18, tone);
    if let Some((until, total)) = ask.until {
        let left = until.saturating_duration_since(now).as_secs_f32() / total.as_secs_f32().max(1.);
        c.round_arc(cx, cy, r + 2.5, left.clamp(0., 1.), 2., tone);
    }
    banner_text(c, k, (ox, oy), &ask.title, &ask_meta(ask, now), &ask.body);
    let (top, bh) = FULL_BUTTONS;
    for (i, label, bx, bw) in ask_buttons(c, ask) {
        let hot = hover == Some(i);
        let fill = match (i, hot) {
            (0, true) => Color { a: 0.4, ..tone },
            (0, false) => Color { a: 0.26, ..tone },
            (_, true) => faint(0.2),
            _ => faint(0.09),
        };
        c.button(ox + bx, oy + top, bw, bh, &label, fill, k.text);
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
        assert_eq!(hits, [BannerHit::Open, BannerHit::Read]);
        assert_eq!(buttons[1].1, "Dismiss");
        for (hit, _, x, w) in &buttons {
            assert_eq!(
                banner_hit(&mut fonts, capsule, &n, true, left + x + w / 2., y),
                Some(*hit)
            );
        }
        // A GTK app's has its action to open, and its own buttons stay
        // off the banner: Open and Dismiss, no more.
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
        assert_eq!(hits, [BannerHit::Open, BannerHit::Read]);
        gtk.app = "A very long application name indeed".into();
        let b = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &gtk, false);
        assert!(b.iter().all(|(_, _, x, w)| x + w <= NOTICE.0 - 14.));
        // No window to open: only Dismiss.
        let only = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &n, false);
        assert_eq!(only.len(), 1);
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
            buttons: vec!["OK".into(), "Show activity".into(), "Dismiss all".into()],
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
        let left = card_left(capsule, NOTICE.0);
        let (top, h) = FULL_BUTTONS;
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
        assert_eq!(laid[2].1, "Dismiss all", "the short one is whole");
        assert!(laid[0].1.ends_with('…') && laid[1].1.ends_with('…'));
        let (_, _, x, w) = &laid[2];
        assert!(x + w <= NOTICE.0 - 14. + 0.5, "all on the line ({})", x + w);
        for pair in laid.windows(2) {
            assert!(pair[0].2 + pair[0].3 < pair[1].2, "side by side");
        }
        let left = card_left(capsule, NOTICE.0);
        let (top, h) = FULL_BUTTONS;
        for (i, _, x, w) in &laid {
            assert_eq!(
                ask_hit(&mut fonts, capsule, &ask, left + x + w / 2., top + h / 2.),
                Some(*i),
                "each takes its clicks"
            );
        }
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
