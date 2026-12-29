//! The island grown into an alert, a banner or a card: one shape over
//! frosted glass, its content laid in.
use super::super::{
    bloom::Shine,
    island::{
        Alert, Grow, Island, Mode, Shape, ALERT_H, ASK, CAL, CARD_ROOM, FOCUS, GROWN_H, GROWN_W,
        MEDIA, NOTICE, PEEK_H, PEEK_MOST,
    },
    media::{Player, Playing},
    model::{Ask, Clock, Sample, Totals},
    notify::{BannerLight, Notice},
    spark::Lit,
    turning::CalNow,
};
use super::{
    banner::{
        ask_content, ask_height, full_content, peek_content, peek_layout, BannerHit, ASK_LIGHT,
    },
    bloom::{banner_light, forward, over_banner_light, spark, Lights},
    calendar::{cal_left, cal_rows, day_left, day_size, Here},
    canvas::{path_mask, smooth_path, Canvas, Fonts},
    capsule_palette, card_left,
    compose::{frost, lay, lay_frost, lay_slide, lay_soft, layered, rim, shadow, sheen, Drawn},
    focus_card::{focus_rows, FocusHit, FOCUS_LIGHT},
    glass, island_palette,
    list::{Laid, List, LIST_SHIFT, TOOLS},
    list_draw::notice_rows,
    look::Look,
    media_card::{media_light, media_rows, MediaHit, MediaUi},
    pill::{alert_content, beside, main_content, NowPlaying, Places, Smoked, Zones, SMOKE},
    rgb,
    tabs::{page_shift, page_top, Tabs},
};
use crate::theme::mix;
use iced::Color;
use std::f32::consts::TAU;
use std::time::Instant;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

/// What the cards need beyond the week: the tab under the pointer, and the
/// media page's players and pointer.
pub struct Cards<'a> {
    pub tab_hover: Option<Mode>,
    /// Every player that's playing or paused, for the chips.
    pub players: &'a [Player],
    /// What the pointer is over on the media page.
    pub media_hover: Option<MediaHit>,
    /// What the pointer has done to the music: a bar held, the volume
    /// just set.
    pub media: MediaUi,
    /// How the music looks: on the card, and on the pill while that still
    /// shows.
    pub shine: &'a Shine,
    /// The Focus card's button under the pointer.
    pub focus_hover: Option<FocusHit>,
    /// What the island asks (or the last thing, while it folds away), and
    /// its button under the pointer.
    pub ask: Option<&'a Ask>,
    pub ask_hover: Option<usize>,
    pub sparks: Sparks,
}

/// The light on what the island asks, on the Focus card, and by the Do not
/// disturb switch, while there's any.
#[derive(Clone, Copy, Default)]
pub struct Sparks {
    pub ask: Option<Lit>,
    pub focus: Option<Lit>,
    pub dnd: Option<Lit>,
}

/// The grown shape's rectangle in its window: x, y, width, height, radius.
pub type GrownRect = (f32, f32, f32, f32, f32);

/// The round-ended shape `s`, at least `w × h`.
fn hiding(s: Shape, w: f32, h: f32) -> Shape {
    let h = s.h.max(h);
    Shape {
        w: s.w.max(w),
        h,
        r: h / 2.,
        ..s
    }
}

/// The island grown into an alert, a banner or, on a click, into one of
/// its cards: one shape that springs from the capsule and back, over
/// frosted glass, its content fading in out of a blur. The cards are pages
/// behind tabs; switching slides them sideways. Returns the picture, the
/// shape's rectangle now, and the rectangle it's going to (the same once it
/// settles), so the pointer can be held by where the island is going.
/// `smoked` is the pill's own glass, which the cards' melts into.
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
    cal: &CalNow,
    backdrop: Option<&Pixmap>,
    capsule: Shape,
    grow: Grow,
    smoked: Smoked,
    now: Instant,
) -> (Pixmap, GrownRect, (f32, f32, f32, f32), Option<Zones>) {
    let (ew, eh) = (GROWN_W, GROWN_H);
    let docked = l.docked;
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
        w: now_card_w(page, w, playing, focusing),
        h: now_card_h(page, h, grow.up, playing, focusing),
        r: 26.,
    };
    // The small shapes hide the desktop's clock, and the sign beside it, as
    // the pill did.
    let over_clock = |s: Shape| {
        if docked {
            hiding(s, l.least, capsule.h)
        } else {
            s
        }
    };
    let ask_h = cards
        .ask
        .map_or(ASK.1, |a| ask_height(&mut Canvas::new(fonts, 1, 1), a));
    let target_of = |mode: Mode| match mode {
        Mode::Compact => Shape {
            x: capsule.x + l.aside(),
            ..capsule
        },
        Mode::Media => card(Mode::Media, MEDIA.0, MEDIA.1),
        // Under the capsule's middle.
        Mode::Alert(_) => over_clock(Shape {
            x: capsule.x,
            w: l.alert_w,
            h: ALERT_H,
            r: ALERT_H / 2.,
        }),
        Mode::Notice => over_clock(Shape {
            x: capsule.x,
            w: peek.as_ref().map_or(PEEK_MOST / 2., |p| p.w),
            h: PEEK_H,
            r: PEEK_H / 2.,
        }),
        Mode::NoticeFull => Shape {
            x: capsule.x,
            w: NOTICE.0,
            h: NOTICE.1,
            r: 26.,
        },
        Mode::Focus => card(Mode::Focus, FOCUS.0, FOCUS.1),
        // Under the capsule's middle: the notifications and the calendar.
        Mode::Card => {
            // Where a taller card would start higher (it sits on the pill,
            // or on the bottom of a small display) it's as tall for every
            // month, so the arrows stay under the pointer that turns them.
            let cal_h = if grow.up || grow.edge + CAL.1 > GROWN_H as f32 {
                CAL.1
            } else {
                cal.height
            };
            let (w, h) = day_size(with_list, notes.laid, cal_h);
            card(Mode::Card, w, h)
        }
        Mode::Ask => Shape {
            x: capsule.x,
            w: ASK.0,
            h: ask_h,
            r: 26.,
        },
    };
    let target = target_of(island.mode);
    let s = island.shape(target, now, motion);
    let place = |s: Shape| {
        let (w, h) = (s.w.clamp(8., ew as f32 - 2.), s.h.clamp(8., CARD_ROOM));
        (
            (ew as f32 / 2. + s.x - w / 2.).clamp(1., ew as f32 - 1. - w),
            w,
            h,
        )
    };
    // A shape's top: on the capsule's top, as it grows down from it; or,
    // grown up, where its bottom is on the capsule's bottom.
    let top = |h: f32| grow.top(h);
    let (x, sw, sh) = place(s);
    let settled = {
        let (x, w, h) = place(target);
        (x, top(h), w, h)
    };
    let y = top(sh);
    // Where `mode`'s content starts: the top its shape has once there, so
    // it stays still as the shape springs round it.
    let content_top = |mode: Mode| {
        let h = place(target_of(mode)).2;
        // A peeking banner's line is in the middle of a taller shape.
        let lower = match mode {
            Mode::Notice => (h - PEEK_H) / 2.,
            _ => 0.,
        };
        top(h) + lower
    };
    let r = s.r.min(sh / 2.);
    let outline = smooth_path(x, y, sw, sh, r);
    let mask = outline.as_ref().and_then(|p| path_mask(ew, eh, p));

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
    let (base, mut line) = glass(&k);
    // Dark glass over the screen: as it opens, its edge is lit from above
    // instead of all round, and it casts a shadow.
    let lifted = if k.dark && backdrop.is_some() {
        1. - compact
    } else {
        0.
    };
    // Over the overview it would come out as a solid block.
    let cast = if m.in_overview { 0. } else { lifted };
    let tint = alert.map_or(0., |(_, a)| a * 0.16);
    // As the pill where it starts and ends (its smoked glass, or black),
    // the card's glass on the way.
    let pill = match smoked {
        Some(_) => SMOKE,
        None => Color {
            a: closed,
            ..Color::BLACK
        },
    };
    let glass_color = Color {
        a: open + (pill.a - open) * compact,
        ..mix(mix(base, l.tone, tint), pill, compact)
    };
    // The pill's edge is lit from above as the cards'.
    let smoked = smoked.filter(|_| compact > 0.);
    let rimmed = lifted + if smoked.is_some() { compact } else { 0. };
    line.a *= 1. - rimmed;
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
    // What the island asks is on the cards' clear glass, untinted.
    let asking = banner_layer(Mode::Ask);
    let banner = banner_layer(Mode::Notice).max(banner_layer(Mode::NoticeFull));
    let note_tone = notes.banner.map_or(k.accent, |n| rgb(n.tones()[0]));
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

    let mut g = Canvas::new(fonts, 1, 1);
    // The glass: the screen behind frosted and stretched over the shape,
    // tinted, edged and lit. Kept, as it stays the same while the shape
    // and its colours do and the screen behind doesn't change.
    let c4 = |c: Color| [c.r, c.g, c.b, c.a].map(f32::to_bits);
    let look = [
        [ew as u32, eh as u32, x.to_bits(), y.to_bits()],
        [sw.to_bits(), sh.to_bits(), r.to_bits(), compact.to_bits()],
        match smoked {
            Some((f, (x, y))) => [cast.to_bits(), f.read, x.to_bits(), y.to_bits()],
            None => [cast.to_bits(), 0, 0, 0],
        },
        c4(glass_color),
        c4(edge),
    ]
    .concat()
    .try_into()
    .unwrap();
    let mut out = match g.fonts.kept.glass(backdrop, &look) {
        Some(out) => out,
        None => {
            let mut out = match backdrop {
                Some(b) => frost(b, ew, eh, mask.as_ref(), 1.),
                None => Pixmap::new(ew as u32, eh as u32).unwrap(),
            };
            if let Some((frost, at)) = smoked {
                lay_frost(&mut out, frost, at, compact, mask.as_ref());
            }
            layered(
                &mut out,
                g.fonts,
                |c| {
                    if let Some(p) = &outline {
                        c.fill(p, glass_color);
                    }
                    if let Some(p) = smooth_path(x + 0.5, y + 0.5, sw - 1., sh - 1., r - 0.5) {
                        c.stroke(&p, 1., edge);
                    }
                    if rimmed > 0. {
                        rim(&mut c.img, (x, y, sw, sh, r), rimmed);
                    }
                    if !k.dark && backdrop.is_some() {
                        // Light glass: a bright top edge and a soft sheen
                        // fading down it.
                        sheen(&mut c.img, x, y, sw, sh, r, 1. - compact);
                    }
                },
                |out, layer| lay(out, layer, 1., None),
            );
            shadow(&mut out, (x, y, sw, sh, r), cast);
            g.fonts.kept.keep_glass(backdrop, look, &out);
            out
        }
    };

    let centre = (x + sw / 2., y + sh / 2.);
    let beat = now
        .saturating_duration_since(island.content_at)
        .as_secs_f32();
    let mut zones = None;
    if compact > 0. {
        let playing = media.map(|md| NowPlaying {
            md,
            shine: cards.shine,
            out: 1.,
            t: beat,
            motion,
        });
        let kd = capsule_palette();
        let places = Places {
            main: (x, sw),
            side: None,
            cy: centre.1,
            tall: (y, sh),
        };
        layered(
            &mut out,
            g.fonts,
            |c| {
                let lights = Lights::default();
                zones = Some(main_content(c, &kd, l, &places, playing, lights));
            },
            |out, layer| lay_soft(out, layer, compact, centre, 0., true, mask.as_ref()),
        );
        // The capsule beside it: the card pushes it aside as it comes, and
        // it's back as the card folds.
        if l.now_w > 0. {
            let h = capsule.h;
            let mut side = Canvas::new(&mut *g.fonts, ew, h.ceil() as i32);
            let all = zones.unwrap_or_default();
            let y = top(h).round();
            let glass = smoked.map(|(f, (gx, gy))| (f, (gx, gy - y)));
            zones = Some(beside(&mut side, l, playing, ((x, sw), h), all, glass));
            let paint = PixmapPaint {
                opacity: compact * compact,
                ..Default::default()
            };
            let none = Transform::identity();
            out.draw_pixmap(0, y as i32, side.img.as_ref(), &paint, none, None);
        }
    }
    if let Some((_, a)) = alert.filter(|(_, a)| *a > 0.) {
        layered(
            &mut out,
            g.fonts,
            |c| alert_content(c, &k, l, centre.0, centre.1),
            |out, layer| lay_soft(out, layer, a, centre, 0., true, mask.as_ref()),
        );
    }
    if let Some(n) = notes.banner {
        for mode in [Mode::Notice, Mode::NoticeFull] {
            let a = banner_layer(mode);
            if a <= 0. {
                continue;
            }
            // Its light, under its words: from its icon.
            if let Some(l) = notes.light {
                let (w, icon, reach) = match (mode, &peek) {
                    (Mode::Notice, Some(p)) => (p.w, (18., PEEK_H / 2.), 90.),
                    _ => (NOTICE.0, (31., 31.), 130.),
                };
                let at = (card_left(capsule, w) + icon.0, content_top(mode) + icon.1);
                banner_light(
                    &mut out,
                    &k,
                    &l,
                    (at, reach),
                    (x, y, sw, sh),
                    a,
                    mask.as_ref(),
                );
            }
            let k = over_banner_light(&k, notes.light);
            layered(
                &mut out,
                g.fonts,
                |c| match (mode, &peek) {
                    (Mode::Notice, Some(p)) => {
                        let at = (card_left(capsule, p.w), content_top(mode));
                        peek_content(c, &k, n, p, at)
                    }
                    _ => {
                        let at = (card_left(capsule, NOTICE.0), content_top(mode));
                        full_content(c, &k, n, notes, at)
                    }
                },
                // Banners come in from above, and leave up.
                |out, layer| lay_soft(out, layer, a, centre, -10., false, mask.as_ref()),
            );
        }
    }
    if let Some(ask) = cards.ask.filter(|_| asking > 0.) {
        let at = (card_left(capsule, ASK.0), content_top(Mode::Ask));
        let light = cards.sparks.ask;
        if let Some(l) = &light {
            let from = ((at.0 + ASK_LIGHT.0, at.1 + ASK_LIGHT.1), 150.);
            spark(&mut out, &k, l, from, (x, y, sw, sh), asking, mask.as_ref());
        }
        let k = forward(&k, light.map_or(0., |l| l.level));
        layered(
            &mut out,
            g.fonts,
            |c| ask_content(c, &k, ask, cards.ask_hover, at, now),
            |out, layer| lay_soft(out, layer, asking, centre, -10., false, mask.as_ref()),
        );
    }
    // The light on the player's card, under its page: it stays where it is
    // while the tabs switch, and comes and goes with it.
    let lit = island.row(Mode::Media, 0, now, motion) * island.slide(Mode::Media, now, motion).0;
    if media.is_some() && lit > 0. {
        let (x0, w, h) = place(target_of(Mode::Media));
        let page_y = content_top(Mode::Media);
        media_light(
            &mut out,
            g.fonts,
            &k,
            cards.shine,
            (
                card_left(capsule, MEDIA.0),
                page_y + page_top(Mode::Media, playing, focusing),
            ),
            (x0, page_y, w, h),
            (x, y, sw, sh, r),
            lit.min(1.),
            mask.as_ref(),
        );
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
        let mut apart = (a < 1. || dx != 0.).then(|| g.fonts.kept.layer(ew as u32, eh as u32));
        let page_y = content_top(page);
        {
            let (dest, clip) = match apart.as_mut() {
                Some(p) => (p, None),
                None => (&mut out, mask.as_ref()),
            };
            match page {
                Mode::Card => {
                    if let Some(l) = cards.sparks.dnd.filter(|_| with_list) {
                        let (dx, dw) = notes.laid.dnd;
                        let left = day_left(capsule, true) + dx + dw - 20.;
                        let at = (left, page_y - LIST_SHIFT + TOOLS.0 + TOOLS.1 / 2.);
                        spark(dest, &k, &l, (at, 150.), (x, y, sw, sh), 1., clip);
                    }
                    let here = Here {
                        m,
                        k: &k,
                        t,
                        sample,
                        island,
                        look: cal,
                        list: with_list,
                        card_h: place(target_of(Mode::Card)).2,
                        at: (cal_left(capsule, with_list), page_y),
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
                            (day_left(capsule, true), page_y - LIST_SHIFT),
                            now,
                            clip,
                        );
                    }
                }
                Mode::Focus => {
                    if let Some(f) = &m.frame.focus {
                        let light = cards.sparks.focus;
                        if let Some(l) = &light {
                            let top = page_y + page_top(Mode::Focus, playing, focusing);
                            let left = card_left(capsule, FOCUS.0);
                            let from = ((left + FOCUS_LIGHT.0, top + FOCUS_LIGHT.1), 140.);
                            spark(dest, &k, l, from, (x, y, sw, sh), 1., clip);
                        }
                        let k = forward(&k, light.map_or(0., |l| l.level));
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
                                page_y + page_top(Mode::Focus, playing, focusing),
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
                                page_y + page_top(Mode::Media, playing, focusing),
                            ),
                            now,
                            clip,
                        );
                    }
                }
            }
        }
        if let Some(p) = apart {
            let page = Drawn::of(&p);
            lay_slide(&mut out, page, a, dx, mask.as_ref());
            let part = page.part;
            g.fonts.kept.give_back(p, part);
        }
    }
    (out, (x, y, sw, sh, r), settled, zones)
}

/// A card's height, `h` with its page moved up into the room tabs would
/// take when it has none. Grown up from a low pill, the Now card's two
/// pages (Focus and Media, both on) are one height, the taller's: the card
/// sits on the pill, so a shorter page would move the tabs down from
/// under the pointer that just switched them (grown down they stay put
/// anyway, at the card's top).
fn now_card_h(page: Mode, h: f32, up: bool, playing: bool, focusing: bool) -> f32 {
    let tabbed = playing && focusing && matches!(page, Mode::Focus | Mode::Media);
    if up && tabbed {
        FOCUS.1.max(MEDIA.1)
    } else {
        h - page_shift(page, playing, focusing)
    }
}

/// A card's width: the Now card's two pages (Focus and Media, both on)
/// are one width, the wider's, so switching them leaves the card, and its
/// tabs, where they are (each page's content stays in its middle).
fn now_card_w(page: Mode, w: f32, playing: bool, focusing: bool) -> f32 {
    if playing && focusing && matches!(page, Mode::Focus | Mode::Media) {
        FOCUS.0.max(MEDIA.0)
    } else {
        w
    }
}

/// What the notification banner and list show.
pub struct Notes<'a> {
    /// The banner on show (or folding away).
    pub banner: Option<&'a Notice>,
    /// The light it comes with.
    pub light: Option<BannerLight>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_shape_hides_what_the_docked_pill_did() {
        let peek = Shape {
            x: 3.,
            w: 150.,
            h: PEEK_H,
            r: PEEK_H / 2.,
        };
        // At 300% the pill is 50 tall: so is a banner in its place.
        let s = hiding(peek, 456., 50.);
        assert_eq!((s.x, s.w, s.h, s.r), (3., 456., 50., 25.));
        // Never smaller than its own content needs.
        let s = hiding(peek, 100., 30.);
        assert_eq!((s.w, s.h, s.r), (150., PEEK_H, PEEK_H / 2.));
    }
}
