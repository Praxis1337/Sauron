//! The Now card's tabs (Focus and Media), where a page sits, and their
//! hits.
use super::super::{
    island::{Mode, Shape, FOCUS, MEDIA},
    media::Playing,
};
use super::{canvas::Canvas, card_left, glyphs::bars, veil};
use crate::theme::Colors;
use iced::Color;

/// The tabs as one page draws them.
pub(super) struct Tabs<'a> {
    /// What's playing: with a Focus timer too, the Now card has two tabs.
    pub(super) media: Option<&'a Playing>,
    /// A Focus timer is on.
    pub(super) focus: bool,
    pub(super) hover: Option<Mode>,
    /// The highlight: the tab it glides from, and how far it is.
    pub(super) glide: (Mode, f32),
    pub(super) t: f32,
    pub(super) motion: bool,
}

/// The tabs' height. The pill's zones are the cards' tabs; the only tabs
/// left are the Now card's, Focus and Media, while both are on.
const TAB_H: f32 = 26.;
fn tab_rects(media: bool, focus: bool) -> Vec<(Mode, f32, f32)> {
    if !(media && focus) {
        return Vec::new();
    }
    vec![(Mode::Focus, 2., 62.), (Mode::Media, 66., 74.)]
}

fn tabs_w(media: bool, focus: bool) -> f32 {
    tab_rects(media, focus)
        .last()
        .map_or(0., |(_, x, w)| x + w + 2.)
}

/// Where a page's tabs sit, from its top left.
pub(super) fn tabs_at(page: Mode) -> (f32, f32) {
    match page {
        // The Media page is wider than Focus's, both in the card's middle:
        // its tabs are as far from the card's side as Focus's.
        Mode::Media => (18. + (MEDIA.0 - FOCUS.0) / 2., 12.),
        _ => (18., 14.),
    }
}

/// The room the tabs take above a page.
const TAB_ROOM: f32 = 38.;

/// How far a page moves up, into the room its tabs would take, when it
/// has none: Focus's and the player's rows on their own.
pub fn page_shift(page: Mode, media: bool, focus: bool) -> f32 {
    match page {
        Mode::Focus | Mode::Media if !(media && focus) => TAB_ROOM,
        _ => 0.,
    }
}

/// Where a page's own top is in the grown window: the card's top, moved
/// up by its `page_shift`.
pub fn page_top(page: Mode, media: bool, focus: bool) -> f32 {
    -page_shift(page, media, focus)
}

/// A page's left edge in the grown window.
fn page_left(capsule: Shape, page: Mode) -> f32 {
    match page {
        Mode::Media => card_left(capsule, MEDIA.0),
        _ => card_left(capsule, FOCUS.0),
    }
}

/// Which tab is under `x` in the grown window and `y` down `page` (from
/// its `page_top`), as every page's hits are.
pub fn tab_hit(
    capsule: Shape,
    page: Mode,
    media: bool,
    focus: bool,
    x: f32,
    y: f32,
) -> Option<Mode> {
    let (tx, ty) = tabs_at(page);
    let lx = x - page_left(capsule, page) - tx;
    if !(ty..ty + TAB_H).contains(&y) {
        return None;
    }
    tab_rects(media, focus)
        .into_iter()
        .find(|(_, a, w)| (*a - 1. ..*a + *w + 1.).contains(&lx))
        .map(|(m, ..)| m)
}

/// The tabs, at `(x, y)`: a soft track, the highlight gliding to the page
/// shown, and each tab's name (the other's in `grey`), the bars dancing
/// beside Media.
pub(super) fn draw_tabs(
    c: &mut Canvas,
    k: &Colors,
    tabs: &Tabs,
    page: Mode,
    (x, y): (f32, f32),
    grey: Color,
) {
    let rects = tab_rects(tabs.media.is_some(), tabs.focus);
    if rects.is_empty() {
        return;
    }
    let w = tabs_w(tabs.media.is_some(), tabs.focus);
    c.rect(x, y, w, TAB_H, TAB_H / 2., veil(k, 0.07));
    let at = |m: Mode| rects.iter().find(|r| r.0 == m).map(|r| (r.1, r.2));
    let to = at(page).unwrap_or((2., 62.));
    let from = at(tabs.glide.0).unwrap_or(to);
    let f = tabs.glide.1;
    let (hx, hw) = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
    c.rect(
        x + hx,
        y + 2.,
        hw,
        TAB_H - 4.,
        (TAB_H - 4.) / 2.,
        veil(k, 0.16),
    );
    let cy = y + TAB_H / 2.;
    for (m, rx, rw) in rects {
        let ink = if m == page || tabs.hover == Some(m) {
            k.text
        } else {
            grey
        };
        let mid = x + rx + rw / 2.;
        if m == Mode::Focus {
            c.center("Focus", mid as i32, cy as i32, 12, ink);
            continue;
        }
        let lw = c.width("Media", 12);
        let left = mid - (lw + 6. + 14.) / 2.;
        c.text("Media", left as i32, cy as i32, 12, ink);
        if let Some(md) = tabs.media {
            bars(c, left + lw + 13., cy, 24., md, tabs.t, tabs.motion);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_now_card_has_tabs_and_only_with_both() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        // The pill's zones are the cards' tabs: none on a card, but the Now
        // card's Focus and Media when both are on.
        assert!(tab_rects(true, false).is_empty() && tab_rects(false, true).is_empty());
        for page in [Mode::Focus, Mode::Media] {
            let (tx, ty) = tabs_at(page);
            let left = page_left(capsule, page) + tx;
            for (m, x, w) in tab_rects(true, true) {
                assert_eq!(
                    tab_hit(capsule, page, true, true, left + x + w / 2., ty + 13.),
                    Some(m),
                    "{m:?} on {page:?}"
                );
            }
            assert_eq!(
                tab_hit(capsule, page, true, true, left + 10., ty + 40.),
                None
            );
            assert_eq!(
                tab_hit(capsule, page, true, false, left + 10., ty + 13.),
                None
            );
        }
        // Without them a page moves up into their room.
        assert!(page_shift(Mode::Focus, false, true) > 0.);
        assert_eq!(page_shift(Mode::Focus, true, true), 0.);
        assert_eq!(page_top(Mode::Card, false, false), 0.);
    }
}
