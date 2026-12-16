//! The island grown into an alert, a banner or a card: one shape over
//! frosted glass, its content laid in.
use super::super::{
    island::{
        Alert, Island, Mode, Shape, ALERT_H, FOCUS, GROWN_H, GROWN_W, MEDIA, NOTICE, PEEK_H,
        PEEK_MOST,
    },
    media::{Player, Playing},
    model::{Ask, Clock, Sample, Totals},
    notify::Notice,
};
use super::{
    banner::{ask_content, ask_tone, full_content, peek_content, peek_layout, BannerHit},
    calendar::{cal_left, cal_rows, day_left, day_size, Calendar, Here},
    canvas::{rounded_mask, Canvas, Fonts},
    card_left,
    compose::{frost, lay, lay_slide, lay_soft, sheen},
    focus_card::{focus_rows, FocusHit},
    glass, island_palette,
    list::{Laid, List, LIST_SHIFT},
    list_draw::notice_rows,
    look::Look,
    media_card::{media_rows, MediaHit},
    pill::{alert_content, compact_content, NowPlaying},
    rgb,
    tabs::{page_shift, page_top, Tabs},
};
use crate::theme::mix;
use iced::Color;
use std::f32::consts::TAU;
use std::time::Instant;
use tiny_skia::Pixmap;

/// What the cards need beyond the week: the tab under the pointer, and the
/// media page's players and pointer.
pub struct Cards<'a> {
    pub tab_hover: Option<Mode>,
    /// Every player that's playing or paused, for the chips.
    pub players: &'a [Player],
    /// What the pointer is over on the media page.
    pub media_hover: Option<MediaHit>,
    /// A new track coming in: how far (0 to 1), and from which side (±1).
    pub swap: Option<(f32, f32)>,
    /// The Focus card's button under the pointer.
    pub focus_hover: Option<FocusHit>,
    /// What the island asks (or the last thing, while it folds away), and
    /// its button under the pointer.
    pub ask: Option<&'a Ask>,
    pub ask_hover: Option<usize>,
}

/// The grown shape's rectangle in its window: x, y, width, height, radius.
pub type GrownRect = (f32, f32, f32, f32, f32);

/// The island grown into an alert, a banner or, on a click, into one of
/// its cards: one shape that springs from the capsule and back, over
/// frosted glass, its content fading in out of a blur. The cards are pages
/// behind tabs; switching slides them sideways. Returns the picture, the
/// shape's rectangle now, and the rectangle it's going to (the same once it
/// settles), so the pointer can be held by where the island is going.
#[allow(clippy::too_many_arguments)]
pub fn grown(
    m: &Clock,
    fonts: &mut Fonts,
    l: &Look,
    t: &Totals,
    sample: &Sample,
    island: &Island,
    media: Option<&Playing>,
    notes: &Notes,
    cards: &Cards,
    cal: Calendar,
    backdrop: Option<&Pixmap>,
    capsule: Shape,
    now: Instant,
) -> (Pixmap, GrownRect, (f32, f32, f32, f32)) {
    let (ew, eh) = (GROWN_W, GROWN_H);
    let docked = capsule.h < 38.;
    let k = island_palette(m, docked);
    let motion = m.frame.prefs.motion;
    let peek = notes
        .banner
        .map(|n| peek_layout(&mut Canvas::new(fonts, 1, 1), n, notes.waiting));
    // A card grows out of the capsule, its page moved up into the room
    // tabs would take when it has none.
    let (playing, focusing) = (media.is_some(), m.frame.focus.is_some());
    let with_list = m.frame.prefs.notifications;
    let card = |page: Mode, w: f32, h: f32| Shape {
        x: capsule.x,
        w,
        h: h - page_shift(page, playing, focusing),
        r: 24.,
    };
    let target = match island.mode {
        Mode::Compact => capsule,
        Mode::Media => card(Mode::Media, MEDIA.0, MEDIA.1),
        Mode::Alert(_) => Shape {
            x: 0.,
            w: l.alert_w,
            h: ALERT_H,
            r: ALERT_H / 2.,
        },
        Mode::Notice => Shape {
            x: capsule.x,
            w: peek.as_ref().map_or(PEEK_MOST / 2., |p| p.w),
            h: PEEK_H,
            r: PEEK_H / 2.,
        },
        Mode::NoticeFull => Shape {
            x: capsule.x,
            w: NOTICE.0,
            h: NOTICE.1,
            r: 26.,
        },
        Mode::Focus => card(Mode::Focus, FOCUS.0, FOCUS.1),
        // Under the capsule's middle: the notifications and the calendar.
        Mode::Card => {
            let (w, h) = day_size(with_list, notes.laid, cal, t.week.slots[0].weekday);
            card(Mode::Card, w, h)
        }
        Mode::Ask => Shape {
            x: capsule.x,
            w: NOTICE.0,
            h: NOTICE.1,
            r: 26.,
        },
    };
    let s = island.shape(target, now, motion);
    let place = |s: Shape| {
        let (w, h) = (s.w.clamp(8., ew as f32 - 2.), s.h.clamp(8., eh as f32));
        (
            (ew as f32 / 2. + s.x - w / 2.).clamp(1., ew as f32 - 1. - w),
            w,
            h,
        )
    };
    let (x, sw, sh) = place(s);
    let settled = {
        let (x, w, h) = place(target);
        (x, 0., w, h)
    };
    let y = 0.;
    let r = s.r.min(sh / 2.);
    let mask = rounded_mask(ew, eh, x, y, sw, sh, r);

    // How much of each look is showing: the capsule's and an alert's.
    let compact = island.layer(Mode::Compact, now, motion);
    let alert = [island.mode, island.was]
        .into_iter()
        .find_map(|mode| match mode {
            Mode::Alert(a) => Some((a, island.layer(mode, now, motion))),
            _ => None,
        });
    let open = if backdrop.is_some() { 0.58 } else { 0.95 };
    let closed = if docked { 1. } else { 0.92 };
    let (base, line) = glass(&k);
    let tint = alert.map_or(0., |(_, a)| a * 0.16);
    let glass_color = Color {
        a: open + (closed - open) * compact,
        ..mix(base, l.tone, tint)
    };
    let pulse = match alert {
        Some((Alert::Idle, a)) if motion => {
            a * (0.5 + 0.5 * (island.since.elapsed().as_secs_f32() * TAU).cos())
        }
        _ => 0.,
    };
    let edge = mix(line, Color { a: 0.95, ..l.tone }, pulse);
    // A banner takes on its app's colour a little, around the edge most.
    let banner_layer = |mode: Mode| {
        if [island.mode, island.was].contains(&mode) {
            island.layer(mode, now, motion)
        } else {
            0.
        }
    };
    let asking = banner_layer(Mode::Ask);
    let banner = banner_layer(Mode::Notice)
        .max(banner_layer(Mode::NoticeFull))
        .max(asking);
    let note_tone = match cards.ask.filter(|_| asking > 0.) {
        Some(a) => ask_tone(&k, a.kind),
        None => notes.banner.map_or(k.accent, |n| rgb(n.tone)),
    };
    let glass_color = Color {
        a: glass_color.a,
        ..mix(glass_color, note_tone, banner * 0.12)
    };
    let edge = mix(
        edge,
        Color {
            a: 0.8,
            ..note_tone
        },
        banner * 0.6,
    );

    let mut out = match backdrop {
        Some(b) => frost(b, ew, eh, mask.as_ref(), 1.),
        None => Pixmap::new(ew as u32, eh as u32).unwrap(),
    };
    let mut g = Canvas::new(fonts, ew, eh);
    g.rect(x, y, sw, sh, r, glass_color);
    g.ring(x, y, sw, sh, r, 1., edge);
    if backdrop.is_some() {
        // Lit like glass as a card: a bright top edge and a soft sheen
        // fading down it.
        sheen(&mut g.img, x, y, sw, sh, r, 1. - compact);
    }
    lay(&mut out, &g.img, 1., None);

    let centre = (x + sw / 2., y + sh / 2.);
    let beat = now
        .saturating_duration_since(island.content_at)
        .as_secs_f32();
    if compact > 0. {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        let playing = media.map(|md| NowPlaying {
            md,
            out: 1.,
            t: beat,
            motion,
        });
        compact_content(&mut c, &k, l, x, sw, centre.1, None, playing, None);
        lay_soft(&mut out, &c.img, compact, centre, 0., true, mask.as_ref());
    }
    if let Some((_, a)) = alert.filter(|(_, a)| *a > 0.) {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        alert_content(&mut c, &k, l, centre.0, centre.1);
        lay_soft(&mut out, &c.img, a, centre, 0., true, mask.as_ref());
    }
    if let Some(n) = notes.banner {
        for mode in [Mode::Notice, Mode::NoticeFull] {
            let a = banner_layer(mode);
            if a <= 0. {
                continue;
            }
            let mut c = Canvas::new(&mut *g.fonts, ew, eh);
            match (mode, &peek) {
                (Mode::Notice, Some(p)) => peek_content(&mut c, &k, n, p, card_left(capsule, p.w)),
                _ => full_content(&mut c, &k, n, notes, card_left(capsule, NOTICE.0)),
            }
            // Banners come in from above, and leave up.
            lay_soft(&mut out, &c.img, a, centre, -10., false, mask.as_ref());
        }
    }
    if let Some(ask) = cards.ask.filter(|_| asking > 0.) {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        ask_content(
            &mut c,
            &k,
            ask,
            cards.ask_hover,
            card_left(capsule, NOTICE.0),
            now,
        );
        lay_soft(&mut out, &c.img, asking, centre, -10., false, mask.as_ref());
    }
    // The cards, each a page. While the tabs switch, the old page slides
    // away and the new one in, each drawn whole on its own first.
    for page in [Mode::Card, Mode::Focus, Mode::Media] {
        if island.row(page, 0, now, motion) <= 0. {
            continue;
        }
        let (a, dx) = island.slide(page, now, motion);
        if a <= 0. {
            continue;
        }
        let tabs = Tabs {
            media,
            focus: m.frame.focus.is_some(),
            hover: cards.tab_hover,
            glide: if page == island.mode {
                island.glide(now, motion)
            } else {
                (page, 1.)
            },
            t: beat,
            motion,
        };
        let mut apart = (a < 1. || dx != 0.).then(|| Pixmap::new(ew as u32, eh as u32).unwrap());
        {
            let (dest, clip) = match apart.as_mut() {
                Some(p) => (p, None),
                None => (&mut out, mask.as_ref()),
            };
            match page {
                Mode::Card => {
                    let here = Here {
                        m,
                        k: &k,
                        l,
                        t,
                        sample,
                        island,
                        cal,
                        list: with_list,
                        at: (cal_left(capsule, with_list), 0.),
                        now,
                    };
                    cal_rows(dest, &mut g, &here, clip);
                    if with_list {
                        notice_rows(
                            dest,
                            &mut g,
                            &k,
                            &notes.list,
                            notes.laid,
                            motion,
                            island,
                            (day_left(capsule, true), -LIST_SHIFT),
                            now,
                            clip,
                        );
                    }
                }
                Mode::Focus => {
                    if let Some(f) = &m.frame.focus {
                        focus_rows(
                            dest,
                            &mut g,
                            &k,
                            f,
                            cards.focus_hover,
                            &tabs,
                            island,
                            (
                                card_left(capsule, FOCUS.0),
                                page_top(Mode::Focus, playing, focusing),
                            ),
                            now,
                            clip,
                        );
                    }
                }
                _ => {
                    if let Some(md) = media {
                        media_rows(
                            dest,
                            &mut g,
                            &k,
                            md,
                            cards,
                            &tabs,
                            island,
                            (
                                card_left(capsule, MEDIA.0),
                                page_top(Mode::Media, playing, focusing),
                            ),
                            now,
                            clip,
                        );
                    }
                }
            }
        }
        if let Some(p) = apart {
            lay_slide(&mut out, &p, a, dx, mask.as_ref());
        }
    }
    (out, (x, y, sw, sh, r), settled)
}

/// What the notification banner and list show.
pub struct Notes<'a> {
    /// The banner on show (or folding away).
    pub banner: Option<&'a Notice>,
    /// How many wait behind it.
    pub waiting: usize,
    /// Its app has a window to bring up.
    pub can_open: bool,
    /// The opened banner's button under the pointer.
    pub banner_hover: Option<BannerHit>,
    /// The list card, and how it's laid out.
    pub list: List<'a>,
    pub laid: &'a Laid,
}
