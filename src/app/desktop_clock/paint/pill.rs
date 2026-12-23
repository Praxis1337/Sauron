//! Drawing the capsule on the top bar: its glass, its zones and the
//! liquid gauge.
use super::super::{
    island::{Island, Mode, Shape},
    media::Playing,
    model::{Clock, ISLAND_ROOM, PILL_W},
};
use super::{
    canvas::{rounded_mask, Canvas, Fonts},
    compose::{lay, Drawn},
    faint, glass,
    glyphs::{bars, crescent},
    island_palette,
    look::{
        alert_span, day_span, status_w, Look, Mark, NowShow, BARS_W, GAP, GAUGE, LEVEL_LINE,
        MARK_W, NOW_ICON, PAD, SAID_GAP, TIMER_X, ZONE_GAP,
    },
    media_card::speaker,
    rgb, CAMERA_TONE, SCREEN_TONE, SHARE_TONE,
};
use crate::{
    icons::Icon,
    theme::{mix, Colors},
};
use iced::Color;
use std::f32::consts::TAU;
use std::time::Instant;
use tiny_skia::Pixmap;

/// The little liquid gauge: a rounded vial filling from the bottom, its
/// surface rocking gently while time is counting.
fn liquid(
    g: &mut Canvas,
    x: f32,
    cy: f32,
    fill: f32,
    tone: Color,
    edge: Color,
    phase: Option<f32>,
) {
    let (w, h) = GAUGE;
    let top = cy - h / 2.;
    let fill = fill.clamp(0.06, 1.);
    let level = top + h * (1. - fill);
    let mut pts = vec![(x, top + h), (x + w, top + h)];
    // A tilted surface that rocks from side to side.
    let tilt = phase.map_or(0., |p| p.sin() * 1.3);
    for i in (0..=4).rev() {
        let dx = w * i as f32 / 4.;
        let swell = phase.map_or(0., |p| (p * 1.7 + dx * 0.9).sin() * 0.45);
        pts.push((x + dx, level + tilt * (dx / w - 0.5) + swell));
    }
    let mask = rounded_mask(
        g.img.width() as i32,
        g.img.height() as i32,
        x,
        top,
        w,
        h,
        3.8,
    );
    g.poly_masked(&pts, tone, mask.as_ref());
    g.ring(x, top, w, h, 3.8, 1.4, edge);
}

/// The capsule's zones, left to right: Day (the clock and Log time), Now
/// (what's happening) and Status (notifications). Each opens its own card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Day,
    Now,
    Status,
}

impl Zone {
    /// The zone whose card `mode` is.
    pub fn of(mode: Mode) -> Option<Self> {
        match mode {
            Mode::Card => Some(Zone::Day),
            Mode::Focus | Mode::Media | Mode::Strip => Some(Zone::Now),
            _ => None,
        }
    }
}

/// Where each zone is across the pill window, from the line before it to
/// the line after (or the capsule's edge), in whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Zones {
    pub day: (i32, i32),
    pub now: Option<(i32, i32)>,
    pub status: Option<(i32, i32)>,
}

impl Zones {
    /// The zone under `x`, in the pill window.
    pub fn at(&self, x: i32) -> Option<Zone> {
        let inside = |(a, b): (i32, i32)| (a..b).contains(&x);
        if self.now.is_some_and(inside) {
            Some(Zone::Now)
        } else if self.status.is_some_and(inside) {
            Some(Zone::Status)
        } else if inside(self.day) {
            Some(Zone::Day)
        } else {
            None
        }
    }
}

/// What the Now zone draws: what's playing, how far its bars have come out
/// (0 to 1), and the time and motion they dance to.
#[derive(Clone, Copy)]
pub struct NowPlaying<'a> {
    pub md: &'a Playing,
    pub out: f32,
    pub t: f32,
    pub motion: bool,
}

/// Where the capsule's left edge is: centred on the top bar. Docked, it
/// covers the desktop's own clock, wider than it either way.
fn capsule_left(iw: f32) -> f32 {
    (PILL_W as f32 - iw) / 2.
}

/// The capsule's own content between `x0` and `x0 + iw`, centred: the Day
/// zone (the clock, a thin line, the gauge and the timer; or without the
/// clock, the gauge and timer), then a line and the Now zone's bars while
/// something plays, then a line and the Status zone's bell or moon with the
/// count. `hover` lights the zone under the pointer. Returns where the zones
/// are, in this canvas.
#[allow(clippy::too_many_arguments)]
pub(super) fn compact_content(
    g: &mut Canvas,
    k: &Colors,
    l: &Look,
    x0: f32,
    iw: f32,
    cy: f32,
    phase: Option<f32>,
    now: Option<NowPlaying>,
    hover: Option<Zone>,
) -> Zones {
    let (tw, day_w) = day_span(g, l.clock.as_ref().map(|_| l.clock_w), &l.timer, l.note);
    let n_w = l.now_w;
    let has_now = n_w > 0.;
    let mark = l.marks.mark();
    let has_status = mark.is_some();
    let s_w = status_w(l.marks);
    let content = day_w + n_w + s_w;
    let start = x0 + ((iw - content) / 2.).max(PAD - 4.);
    let end = x0 + iw;
    // Where each zone is: from the middle of the line before it to the
    // middle of the line after, the outer ones to the capsule's edges.
    let day_end = start + day_w + ZONE_GAP;
    let now_end = day_end + n_w;
    let span = |a: f32, b: f32| (a.floor() as i32, b.ceil() as i32);
    let zones = Zones {
        day: span(x0, if has_status || has_now { day_end } else { end }),
        now: has_now.then(|| span(day_end, if has_status { now_end } else { end })),
        status: has_status.then(|| span(now_end, end)),
    };
    // The zone under the pointer, or whose card is open, lit softly so it
    // reads as a button.
    if let Some(z) = hover {
        let (a, b) = match z {
            Zone::Day => (start - 8., day_end - ZONE_GAP + 8.),
            Zone::Now => (day_end + 1. + ZONE_GAP - 7., now_end - ZONE_GAP + 7.),
            Zone::Status => (
                now_end + 1. + ZONE_GAP - 7.,
                now_end + 1. + ZONE_GAP + MARK_W + 7.,
            ),
        };
        if match z {
            Zone::Day => true,
            Zone::Now => has_now,
            Zone::Status => has_status,
        } {
            let lit = if k.dark {
                Color {
                    a: 0.12,
                    ..Color::WHITE
                }
            } else {
                Color {
                    a: 0.08,
                    ..Color::BLACK
                }
            };
            g.rect(a, cy - 11., b - a, 22., 11., lit);
        }
    }
    let left = match &l.clock {
        Some(clock) => {
            g.text(clock, start as i32, cy as i32, 14, k.text);
            let line = start + l.clock_w + GAP;
            hairline(g, k, line, cy);
            line + 1. + GAP
        }
        None => start,
    };
    let edge = if k.dark {
        Color {
            a: 0.5,
            ..Color::WHITE
        }
    } else {
        Color {
            a: 0.4,
            ..Color::BLACK
        }
    };
    liquid(g, left, cy, l.fill, l.tone, edge, phase);
    g.text(&l.timer, (left + TIMER_X) as i32, cy as i32, 14, k.text);
    if !l.note.is_empty() {
        g.text(
            l.note,
            (left + TIMER_X + tw + 6.) as i32,
            cy as i32,
            12,
            k.secondary,
        );
    }
    // Now: one thing, timed (an alert, an eye break, a file, the Focus
    // timer) or else what's playing, as its bars.
    if has_now {
        hairline(g, k, day_end, cy);
        let mut x = day_end + 1. + ZONE_GAP;
        if let Some(live) = &l.live {
            let r = NOW_ICON / 2. - 1.;
            let mid = x + NOW_ICON / 2.;
            let tone = match live {
                NowShow::Focus(f) => {
                    let (tone, ring) = if f.running {
                        (Color::from_rgb8(241, 211, 198), k.accent)
                    } else {
                        (k.secondary, k.secondary)
                    };
                    g.round_arc(mid, cy, r, 1., 2., faint(0.18));
                    g.round_arc(mid, cy, r, f.progress, 2., ring);
                    tone
                }
                NowShow::Alert(_) => {
                    let tone = mix(k.danger, Color::WHITE, 0.45);
                    g.icon(Icon::Shield, mid as i32, cy as i32, 14, tone);
                    tone
                }
                NowShow::Break(_, left) => {
                    let tone = Color::from_rgb8(169, 212, 255);
                    g.round_arc(mid, cy, r + 1., 1., 1.5, faint(0.14));
                    g.round_arc(mid, cy, r + 1., *left, 1.5, tone);
                    g.icon(Icon::Eye, mid as i32, cy as i32, 9, tone);
                    tone
                }
                NowShow::Transfer(_, done) => {
                    let tone = rgb(SHARE_TONE);
                    g.round_arc(mid, cy, r + 1., 1., 1.5, faint(0.14));
                    g.round_arc(mid, cy, r + 1., *done, 1.5, tone);
                    g.icon(Icon::Download, mid as i32, cy as i32, 9, tone);
                    tone
                }
            };
            let text = live.text();
            g.text(text, (x + NOW_ICON + 5.) as i32, cy as i32, 13, tone);
            x += NOW_ICON + 5. + g.width(text, 13) + 8.;
        }
        if let Some(level) = l.marks.level.filter(|_| l.marks.media) {
            // The volume, a moment after the wheel turned it here.
            let (tone, track) = if k.dark {
                (Color::from_rgb8(241, 211, 198), faint(0.16))
            } else {
                (
                    k.accent,
                    Color {
                        a: 0.12,
                        ..Color::BLACK
                    },
                )
            };
            let v = f32::from(level.min(100)) / 100.;
            speaker(g, x + 7., cy, v, tone);
            let lx = x + 18.;
            g.rect(lx, cy - 2., LEVEL_LINE, 4., 2., track);
            if v > 0. {
                g.rect(lx, cy - 2., (LEVEL_LINE * v).max(4.), 4., 2., tone);
            }
            let pc = format!("{level}%");
            g.text(&pc, (lx + LEVEL_LINE + 6.) as i32, cy as i32, 11, tone);
        } else if let Some(n) = now.filter(|n| n.out > 0. && l.marks.media) {
            let mut b = Canvas::new(&mut *g.fonts, g.img.width() as i32, g.img.height() as i32);
            let cx = x + BARS_W / 2.;
            bars(&mut b, cx, cy, 22., n.md, n.t, n.motion);
            lay(&mut g.img, Drawn::whole(&b.img), n.out.clamp(0., 1.), None);
            if let Some(said) = &l.said {
                let tone = if k.dark {
                    Color::from_rgb8(241, 211, 198)
                } else {
                    k.accent
                };
                g.text(said, (x + BARS_W + SAID_GAP) as i32, cy as i32, 12, tone);
            }
        }
    }
    // Status: one mark, the most important: the camera's dot (green), the
    // screen's (orange), the moon in Do not disturb, the accent while some
    // notifications are unseen (popping in), a faint one once all are seen.
    let Some(mark) = mark else {
        return zones;
    };
    hairline(g, k, now_end, cy);
    let mx = now_end + 1. + ZONE_GAP + MARK_W / 2.;
    match mark {
        Mark::Camera | Mark::Screen => {
            let tone = rgb(if mark == Mark::Camera {
                CAMERA_TONE
            } else {
                SCREEN_TONE
            });
            g.circle(mx, cy, 6.5, Color { a: 0.25, ..tone });
            g.circle(mx, cy, 4., tone);
        }
        Mark::Moon => crescent(g, mx, cy, 5., k.secondary),
        Mark::Unseen => {
            let (s, ripple) = l.dot;
            if let Some(p) = ripple {
                g.circle(
                    mx,
                    cy,
                    4. + 9. * p,
                    Color {
                        a: 0.45 * (1. - p),
                        ..k.accent
                    },
                );
            }
            g.circle(mx, cy, 4. * (0.85 + 0.15 * s), k.accent);
        }
        Mark::Seen => g.circle(
            mx,
            cy,
            3.5,
            Color {
                a: 0.7,
                ..k.secondary
            },
        ),
    }
    zones
}

/// A thin upright line between the island's parts.
fn hairline(g: &mut Canvas, k: &Colors, x: f32, cy: f32) {
    let hair = if k.dark {
        Color {
            a: 0.18,
            ..Color::WHITE
        }
    } else {
        Color {
            a: 0.15,
            ..Color::BLACK
        }
    };
    g.rect(x, cy - 6.5, 1., 13., 0., hair);
}

/// An alert's content: icon, what happened and a detail, centred on `cx`.
pub(super) fn alert_content(g: &mut Canvas, k: &Colors, l: &Look, cx: f32, cy: f32) {
    let (icon, title, sub) = &l.alert_text;
    let (tw, _, w) = alert_span(g, title, sub);
    let left = cx - w / 2.;
    g.icon(*icon, (left + 8.) as i32, cy as i32, 16, l.tone);
    g.text(title, (left + 24.) as i32, cy as i32, 13, k.text);
    g.text(
        sub,
        (left + 24. + tw + 9.) as i32,
        cy as i32,
        12,
        k.secondary,
    );
}

/// The capsule: its picture, its shape, and where its zones are in the
/// pill window (none while it isn't drawn).
#[allow(clippy::too_many_arguments)]
pub fn pill(
    m: &Clock,
    fonts: &mut Fonts,
    l: &Look,
    height: i32,
    island: &mut Island,
    media: Option<&Playing>,
    show_capsule: bool,
    hover: Option<Zone>,
    now: Instant,
) -> (Pixmap, Shape, Option<Zones>) {
    let mut g = Canvas::new(fonts, PILL_W, height);
    let docked = height != 38;
    let k = island_palette(m, docked);
    let p = m.frame.prefs;
    let least = if docked { ISLAND_ROOM as f32 - 8. } else { 84. };
    let most = PILL_W as f32 - 4.;
    island.aim(l.compact_w.clamp(least, most), now, p.motion);
    // With the clock it never gets narrower than the clock and its room.
    let floor = if l.clock.is_some() {
        l.clock_w + 2. * PAD
    } else {
        40.
    };
    let iw = island.width(now, p.motion).clamp(floor, most);
    let x0 = capsule_left(iw).max(1.);
    let iw = iw.min(PILL_W as f32 - 1. - x0);
    let h = height as f32;
    let r = h / 2.;
    let (base, line) = glass(&k);
    // Docked it hides the desktop's clock under it, so no see-through.
    let fill = Color {
        a: if docked { 1. } else { 0.92 },
        ..base
    };
    // Red while a Monitor alert waits for an answer, throbbing gently.
    let (fill, line) = if matches!(l.live, Some(NowShow::Alert(_))) {
        let throb = if p.motion {
            0.5 + 0.5 * (now.duration_since(island.content_at).as_secs_f32() * TAU / 1.4).sin()
        } else {
            0.5
        };
        (
            Color {
                a: fill.a,
                ..mix(fill, k.danger, 0.22 + 0.12 * throb)
            },
            Color {
                a: 0.5 + 0.35 * throb,
                ..k.danger
            },
        )
    } else {
        (fill, line)
    };
    let shape = Shape {
        x: x0 + iw / 2. - PILL_W as f32 / 2.,
        w: iw,
        h,
        r,
    };
    if !show_capsule {
        return (g.img, shape, None);
    }
    g.rect(x0, 0., iw, h, r, fill);
    g.ring(x0, 0., iw, h, r, 1., line);
    let mut layer = Canvas::new(&mut *g.fonts, PILL_W, height);
    let phase = (p.motion && m.warning.is_none())
        .then(|| now.duration_since(island.content_at).as_secs_f32() * 2.4);
    // The bars come out as something starts playing, and tuck away after.
    let playing = media.map(|md| NowPlaying {
        md,
        out: island.bubble(now, p.motion),
        t: now
            .saturating_duration_since(island.content_at)
            .as_secs_f32(),
        motion: p.motion,
    });
    let zones = compact_content(&mut layer, &k, l, x0, iw, h / 2., phase, playing, hover);
    let mask = rounded_mask(PILL_W, height, x0, 0., iw, h, r);
    lay(&mut g.img, Drawn::whole(&layer.img), 1., mask.as_ref());
    (g.img, shape, Some(zones))
}
