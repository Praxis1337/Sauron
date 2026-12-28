//! Drawing the capsule on the top bar: its glass, its zones and the
//! liquid gauge.
use super::super::{
    bloom::{Shine, Words},
    island::{Island, Mode, Shape},
    media::Playing,
    model::{Clock, ISLAND_ROOM, PILL_W},
};
use super::{
    bloom::{
        arrows, blur, edge as lit_edge, going_light, ink, light, melting, over_light, pause, wash,
        Lights, Melts, ARROW,
    },
    canvas::{fit, rounded_mask, Canvas, Fonts},
    compose::{lay, Drawn},
    faint, glass,
    glyphs::{bars_in, crescent},
    island_palette,
    look::{
        alert_span, day_span, status_w, Look, Mark, NowShow, BARS_W, GAP, GAUGE, MARK_W,
        MUSIC_COVER, MUSIC_GAP, MUSIC_INSET, MUSIC_NEAR, MUSIC_OFF, NOW_ICON, PAD, SAID_GAP,
        TIMER_X, WIDEST, WORDS_GAP, ZONE_GAP,
    },
    media_card::cover,
    rgb, CAMERA_TONE, SCREEN_TONE, SHARE_TONE,
};
use crate::{
    icons::Icon,
    theme::{mix, Colors},
};
use iced::Color;
use std::f32::consts::TAU;
use std::time::Instant;
use tiny_skia::{IntRect, Pixmap};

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
/// The music has an arrow on either side while they're out, and pause in its
/// bars' place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Day,
    Back,
    Now,
    Pause,
    Next,
    Status,
}

impl Zone {
    /// The zone whose card `mode` is.
    pub fn of(mode: Mode) -> Option<Self> {
        match mode {
            Mode::Card => Some(Zone::Day),
            Mode::Focus | Mode::Media => Some(Zone::Now),
            _ => None,
        }
    }

    /// The Now zone, or a button of its music.
    pub fn is_music(self) -> bool {
        matches!(self, Zone::Back | Zone::Now | Zone::Pause | Zone::Next)
    }
}

/// Where each zone is across the pill window, from the line before it to
/// the line after (or the capsule's edge), in whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Zones {
    pub day: (i32, i32),
    pub now: Option<(i32, i32)>,
    pub status: Option<(i32, i32)>,
    /// The arrows, on either side of the Now zone, while they're out.
    pub back: Option<(i32, i32)>,
    pub next: Option<(i32, i32)>,
    /// Pause, the Now zone's right part, out with them.
    pub pause: Option<(i32, i32)>,
}

impl Zones {
    /// The same zones, `by` pixels to the right.
    pub fn moved(self, by: i32) -> Self {
        let to = |(a, b): (i32, i32)| (a + by, b + by);
        Self {
            day: to(self.day),
            now: self.now.map(to),
            status: self.status.map(to),
            back: self.back.map(to),
            next: self.next.map(to),
            pause: self.pause.map(to),
        }
    }

    /// The same without the arrows and pause: their places are the music's.
    pub fn folded(self) -> Self {
        let now = self.now.map(|(a, b)| {
            let from = self.back.map_or(a, |s| s.0);
            (from, self.next.map_or(b, |s| s.1))
        });
        Self {
            now,
            back: None,
            next: None,
            pause: None,
            ..self
        }
    }

    /// The zone under `x`, in the pill window.
    pub fn at(&self, x: i32) -> Option<Zone> {
        let inside = |(a, b): (i32, i32)| (a..b).contains(&x);
        if self.back.is_some_and(inside) {
            Some(Zone::Back)
        } else if self.next.is_some_and(inside) {
            Some(Zone::Next)
        } else if self.pause.is_some_and(inside) {
            Some(Zone::Pause)
        } else if self.now.is_some_and(inside) {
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

/// What the Now zone draws: what's playing and how it looks now, how far
/// it has come out (0 to 1), and the time and motion its bars dance to.
#[derive(Clone, Copy)]
pub struct NowPlaying<'a> {
    pub md: &'a Playing,
    pub shine: &'a Shine,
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
/// clock, the gauge and timer), then the Now zone (a line and what's timed, or
/// the music, between its arrows), then a line and the Status zone's one
/// mark. A `moment` lights it all and has the Day zone's place for its
/// words. `hover` lights the zone under the pointer. Returns where the zones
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
    lights: Lights,
    hover: Option<Zone>,
) -> Zones {
    let moment = lights.moment;
    let (tw, day_w) = day_span(g, l.clock.as_ref().map(|_| l.clock_w), &l.timer, l.note);
    let day_w = day_w.max(l.words_w);
    let has_now = l.now_w > 0.;
    let music = has_now && l.live.is_none();
    let now = now.filter(|_| music);
    let shine = now.map(|n| n.shine);
    // Each arrow's room, as far as they're out: the same on both sides, so
    // the music never moves.
    let arrow = shine.map_or(0., |s| s.open * ARROW);
    let n_w = l.now_w + 2. * arrow;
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
    // A click just before the music is its too.
    let button = (day_end + MUSIC_OFF + arrow, now_end - ZONE_GAP - arrow);
    let day_to = if music {
        day_end + MUSIC_OFF - MUSIC_NEAR
    } else {
        day_end
    };
    let now_to = if has_status { now_end } else { end };
    let split = arrow > 0.;
    let (now_a, now_b) = if split { button } else { (day_to, now_to) };
    let span = |a: f32, b: f32| (a.floor() as i32, b.ceil() as i32);
    let zones = Zones {
        day: span(x0, if has_status || has_now { day_to } else { end }),
        now: has_now.then(|| span(now_a, now_b)),
        status: has_status.then(|| span(now_end, end)),
        back: split.then(|| span(day_to, now_a)),
        next: split.then(|| span(now_b, now_to)),
        // Wider than its glyph, up to the next arrow.
        pause: split.then(|| {
            let bars = button.0 + MUSIC_INSET + MUSIC_COVER + MUSIC_GAP;
            span(bars - PAUSE_NEAR, now_b)
        }),
    };
    if let Some(n) = now {
        let middle = button.0 + MUSIC_INSET + MUSIC_COVER / 2.;
        let out = n.out.clamp(0., 1.);
        let all = moment.is_none();
        light(&mut g.img, k, n.shine, (x0, iw, cy), middle, out, all);
    }
    if let Some(way) = lights.going {
        going_light(&mut g.img, k, way, (x0, iw));
    }
    if let Some(s) = moment {
        wash(&mut g.img, k, s, (x0, iw, cy), 1.);
    }
    // The zone under the pointer, or whose card is open, lit softly so it
    // reads as a button.
    if let Some(z) = hover {
        let (a, b) = match z {
            Zone::Day => (start - 8., day_end - ZONE_GAP + 8.),
            Zone::Back | Zone::Now | Zone::Pause | Zone::Next => {
                (day_end + 1. + ZONE_GAP - 7., now_end - ZONE_GAP + 7.)
            }
            Zone::Status => (
                now_end + 1. + ZONE_GAP - 7.,
                now_end + 1. + ZONE_GAP + MARK_W + 7.,
            ),
        };
        if match z {
            Zone::Day => true,
            Zone::Back | Zone::Now | Zone::Pause | Zone::Next => has_now && !music,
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
    let grey = match shine.filter(|_| moment.is_none()) {
        Some(s) => over_light(k.secondary, k, s),
        None => k.secondary,
    };
    let grey = lights.over(grey, k);
    let day = |g: &mut Canvas| {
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
            let x = left + TIMER_X + tw + 6.;
            g.text(l.note, x as i32, cy as i32, 12, grey);
        }
    };
    match moment
        .or(shine)
        .filter(|s| s.says != Words::Day || !s.words.is_whole())
    {
        // A song just came, or a moment: its name in the day's place.
        Some(s) => {
            let by = Melts {
                far: 12.,
                goes: 6.,
                comes: 9.,
            };
            let place = (start, cy - 11., day_w, 22.);
            let mut draw = |c: &mut Canvas, w: &Words| match w {
                Words::Day => day(c),
                Words::Song(title, by) => song_name(c, k, title, by, (start, day_w), cy),
            };
            melting(g, place, &s.words, &s.says, &by, 1., &mut draw);
        }
        None => day(g),
    }
    // Now: one thing, timed (an alert, an eye break, a file, the Focus
    // timer) or else what's playing, as its bars.
    if has_now {
        let mut x = day_end + 1. + ZONE_GAP;
        if music {
            x = button.0 + MUSIC_INSET + MUSIC_COVER + MUSIC_GAP;
            if let Some(n) = now.filter(|n| n.out > 0.) {
                let middles = (button.0 - arrow / 2. + 1., button.1 + arrow / 2. - 1.);
                let can = (n.md.can_prev, n.md.can_next);
                arrows(g, k, n.shine, middles, cy, can);
                let at = (button.0 + MUSIC_INSET, cy - MUSIC_COVER / 2.);
                music_cover(g, k, n, at);
            }
        } else {
            hairline(g, k, day_end, cy);
        }
        if let Some(live) = &l.live {
            let r = NOW_ICON / 2. - 1.;
            let mid = x + NOW_ICON / 2.;
            let tone = match live {
                NowShow::Focus(f) => {
                    let (tone, ring) = if f.running && f.rest {
                        (
                            Color::from_rgb8(200, 224, 246),
                            Color::from_rgb8(120, 176, 236),
                        )
                    } else if f.running {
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
                NowShow::Transfer { done, sent, .. } => {
                    let tone = lights.over(rgb(SHARE_TONE), k);
                    g.round_arc(mid, cy, r + 1., 1., 1.5, faint(0.14));
                    g.round_arc(mid, cy, r + 1., *done, 1.5, tone);
                    // Up as it's sent, down as it comes.
                    let up = if *sent { -1. } else { 1. };
                    g.rect(mid - 0.75, cy - 3.2, 1.5, 6.4, 0.7, tone);
                    g.poly_masked(
                        &[
                            (mid - 3., cy + 0.6 * up),
                            (mid + 3., cy + 0.6 * up),
                            (mid, cy + 4. * up),
                        ],
                        tone,
                        None,
                    );
                    tone
                }
            };
            let text = live.text();
            let tone = lights.over(tone, k);
            g.text(text, (x + NOW_ICON + 5.) as i32, cy as i32, 13, tone);
            x += NOW_ICON + 5. + g.width(text, 13) + 8.;
        }
        if let Some(level) = l.marks.level.filter(|_| l.marks.media) {
            // The volume, a moment after the wheel turned it here: a line
            // in the bars' place, so nothing moves under the pointer.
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
            let (lx, w) = (x - MUSIC_GAP + 7., LEVEL_W);
            g.rect(lx, cy - 2., w, 4., 2., track);
            if v > 0. {
                g.rect(lx, cy - 2., (w * v).max(4.), 4., 2., tone);
            }
        } else if let Some(n) = now.filter(|n| n.out > 0. && l.marks.media) {
            let cx = x + BARS_W / 2.;
            let out = n.out.clamp(0., 1.);
            // With the arrows out, the bars melt into pause.
            let open = n.shine.open.min(1.);
            if open < 1. {
                let mut b = Canvas::new(&mut *g.fonts, g.img.width() as i32, g.img.height() as i32);
                let how = (ink(n.shine.bars, 1.), n.shine.dip);
                bars_in(&mut b, (cx, cy), 22., n.md, how, n.t, n.motion);
                if open > 0. {
                    let room = IntRect::from_xywh((cx - 16.).max(0.) as i32, 0, 32, b.img.height());
                    if let Some(room) = room {
                        blur(&mut b.img, room, 4. * open);
                    }
                }
                lay(&mut g.img, Drawn::whole(&b.img), out * (1. - open), None);
            }
            pause(g, k, n.shine, (cx, cy), out, n.md.can_toggle);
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
        Mark::Moon => crescent(g, mx, cy, 5., lights.over(k.secondary, k)),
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

/// How far left of the bars pause takes a click.
const PAUSE_NEAR: f32 = 9.;

/// How long the volume's line is, in the bars' place.
const LEVEL_W: f32 = 30.;

/// The song just come, in the Day zone's room (`from`, this wide): its
/// title, then its artist if there's room left.
fn song_name(
    g: &mut Canvas,
    k: &Colors,
    title: &str,
    artist: &str,
    (from, room): (f32, f32),
    cy: f32,
) {
    const LEAST: f32 = 36.;
    g.bold = true;
    let title = fit(g, title, 14, room);
    let w = g.width(&title, 14);
    g.text(&title, from as i32, cy as i32, 14, k.text);
    g.bold = false;
    let left = room - w - WORDS_GAP;
    if !artist.is_empty() && (left >= LEAST || left >= g.width(artist, 12)) {
        let artist = fit(g, artist, 12, left);
        g.text(
            &artist,
            (from + w + WORDS_GAP) as i32,
            cy as i32,
            12,
            k.text,
        );
    }
}

/// The song's cover, or the player's letter, its top left at `at`: the last
/// one melts into it. It comes out with the music and goes after it.
fn music_cover(g: &mut Canvas, k: &Colors, n: NowPlaying, at: (f32, f32)) {
    let draw = |c: &mut Canvas, md: &Playing| {
        if cover(c, md, at, MUSIC_COVER, MUSIC_COVER / 2.) {
            return;
        }
        let r = MUSIC_COVER / 2.;
        let (mx, cy) = (at.0 + r, at.1 + r);
        c.circle(mx, cy, r, mix(k.chip, rgb(md.tone), 0.75));
        let letter = md.app.chars().find(|c| c.is_alphanumeric());
        let letter = letter.map_or("?".into(), |l| l.to_uppercase().to_string());
        c.center(&letter, mx as i32, cy as i32, 10, Color::WHITE);
    };
    let by = Melts {
        far: 9.,
        goes: 5.,
        comes: 7.5,
    };
    let place = (at.0, at.1, MUSIC_COVER, MUSIC_COVER);
    let out = n.out.clamp(0., 1.);
    melting(
        g,
        place,
        &n.shine.cover.by_ref(),
        &n.md,
        &by,
        out,
        &mut |c, md| draw(c, md),
    );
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

/// The docked island's least width: enough to hide the desktop's clock,
/// whose text is `scale` times its usual size, as far as the pill's window
/// goes.
pub(super) fn docked_least(scale: f32) -> f32 {
    ((ISLAND_ROOM as f32 - 8.) * scale).min(WIDEST)
}

/// The capsule: its picture, its shape, and where its zones are in the
/// pill window (none while it isn't drawn). `shine` is how the music on it
/// looks, its arrows too: they widen it; `lights`, what else lights it.
#[allow(clippy::too_many_arguments)]
pub fn pill(
    m: &Clock,
    fonts: &mut Fonts,
    l: &Look,
    height: i32,
    island: &mut Island,
    media: Option<&Playing>,
    shine: &Shine,
    lights: Lights,
    show_capsule: bool,
    hover: Option<Zone>,
    now: Instant,
) -> (Pixmap, Shape, Option<Zones>) {
    let mut g = Canvas::new(fonts, PILL_W, height);
    let docked = l.docked;
    let k = island_palette(m, docked);
    let p = m.frame.prefs;
    let least = if docked {
        docked_least(m.bar_scale)
    } else {
        84.
    };
    island.aim(l.compact_w.clamp(least, WIDEST), now, p.motion);
    // With the clock it never gets narrower than the clock and its room.
    let floor = if l.clock.is_some() {
        l.clock_w + 2. * PAD
    } else {
        40.
    };
    let iw = island.width(now, p.motion).clamp(floor, WIDEST);
    // The arrows come on top, by a spring of their own: whatever else
    // changes the width meanwhile, they and the edges move as one.
    let iw = (iw + 2. * ARROW * shine.open).min(WIDEST);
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
    let mut layer = Canvas::new(&mut *g.fonts, PILL_W, height);
    let phase = (p.motion && m.warning.is_none())
        .then(|| now.duration_since(island.content_at).as_secs_f32() * 2.4);
    // The bars come out as something starts playing, and tuck away after.
    let playing = media.map(|md| NowPlaying {
        md,
        shine,
        out: island.bubble(now, p.motion),
        t: now
            .saturating_duration_since(island.content_at)
            .as_secs_f32(),
        motion: p.motion,
    });
    let zones = compact_content(
        &mut layer,
        &k,
        l,
        x0,
        iw,
        h / 2.,
        phase,
        playing,
        lights,
        hover,
    );
    let mask = rounded_mask(PILL_W, height, x0, 0., iw, h, r);
    lay(&mut g.img, Drawn::whole(&layer.img), 1., mask.as_ref());
    let line = match lights.moment.or(l.marks.media.then_some(shine)) {
        Some(s) => lit_edge(line, &k, s),
        None => line,
    };
    g.ring(x0, 0., iw, h, r, 1., line);
    (g.img, shape, Some(zones))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::desktop_clock::{
        bloom::{Bloom, Side},
        paint::{look, Marks, Totals},
    };
    use std::{sync::Arc, time::Duration};

    /// The pill at 15:30 with a song on it, as `bloom` has it `at`.
    fn shot(
        fonts: &mut Fonts,
        (island, marks): (&mut Island, Marks),
        docked: bool,
        md: &Playing,
        shine: &Shine,
        at: Instant,
    ) -> (Pixmap, Shape, Zones) {
        let mut m = Clock::new();
        m.frame.prefs.notifications = true;
        let t = Totals {
            active: 3 * 3600 + 42 * 60 + 17,
            left: 3600,
            week: Default::default(),
            percent: 50,
        };
        let clock = docked.then(|| "Dec 16  15:30".to_owned());
        let l = look(&m, fonts, &t, island, docked, clock, marks, None, at);
        assert!(l.arrows_fit());
        let h = if docked { 28 } else { 38 };
        let (img, shape, zones) = pill(
            &m,
            fonts,
            &l,
            h,
            island,
            Some(md),
            shine,
            Lights::default(),
            true,
            None,
            at,
        );
        (img, shape, zones.unwrap())
    }

    /// The music stays right under the pointer as the arrows come and go:
    /// only the pill's edges move, the same on both sides.
    #[test]
    fn the_music_stays_put_as_its_arrows_come_and_go() {
        let t0 = Instant::now();
        let mut fonts = Fonts::new();
        let md = Arc::new(Playing::example(t0));
        for (docked, count) in [(true, 0), (true, 3), (false, 0), (false, 3)] {
            let marks = Marks {
                media: true,
                bell: true,
                count,
                ..Marks::default()
            };
            let mut island = Island::new(t0);
            island.set_bubble(true, t0);
            let mut b = Bloom::new(t0);
            b.play(Some(&md), t0);
            b.allow(true, t0);
            let start = t0 + Duration::from_secs(3);
            let mut at_rest = None;
            let mut widest = 0f32;
            for i in 0..90u64 {
                let at = start + Duration::from_millis(i * 16);
                match i {
                    0 => b.pointer(Some(Zone::Now), 100, at),
                    45 => b.left(at),
                    _ => {}
                }
                b.tick(at);
                let shine = b.shine(at);
                let with = (&mut island, marks);
                let (_, shape, z) = shot(&mut fonts, with, docked, &md, &shine, at);
                let music = z.folded().now.unwrap();
                let middle = (music.0 + music.1) as f32 / 2.;
                let (rest, w) = *at_rest.get_or_insert((middle, shape.w));
                assert!((middle - rest).abs() <= 1., "{docked} {count} {i}");
                assert!(shape.x.abs() <= 1., "{docked} {count} {i}: {}", shape.x);
                assert_eq!(z.back.is_some(), z.next.is_some());
                assert_eq!(z.back.is_some(), z.pause.is_some());
                if let (Some(back), Some(now), Some(next)) = (z.back, z.now, z.next) {
                    // Pause is the music's right part; its cover stays.
                    let pause = z.pause.unwrap();
                    assert!(pause.1 == now.1 && pause.1 - pause.0 >= 34, "{pause:?}");
                    assert!(pause.0 - now.0 >= 20, "{pause:?} {now:?}");
                    assert_eq!(z.at(pause.0), Some(Zone::Pause));
                    assert_eq!(z.at(pause.0 - 1), Some(Zone::Now));
                    // No gap between them (a pixel they share is the arrow's).
                    let shared = (back.1 - now.0, now.1 - next.0);
                    assert!((0..=1).contains(&shared.0), "{shared:?}");
                    assert!((0..=1).contains(&shared.1), "{shared:?}");
                }
                widest = widest.max(shape.w - w);
            }
            assert!((56. ..64.).contains(&widest), "they came out: {widest}");
        }
    }

    /// Scrolling for the volume changes nothing's place either.
    #[test]
    fn the_volume_s_line_keeps_the_pill_as_wide() {
        let t0 = Instant::now();
        let at = t0 + Duration::from_secs(3);
        let mut fonts = Fonts::new();
        let md = Playing::example(t0);
        let mut of = |level| {
            let marks = Marks {
                media: true,
                level,
                ..Marks::default()
            };
            let mut island = Island::new(t0);
            island.set_bubble(true, t0);
            let shine = Shine::still(&md);
            shot(&mut fonts, (&mut island, marks), true, &md, &shine, at)
        };
        let (bars, quiet, loud) = (of(None), of(Some(0)), of(Some(100)));
        assert_eq!((bars.1.w, bars.2), (quiet.1.w, quiet.2));
        assert_eq!((bars.1.w, bars.2), (loud.1.w, loud.2));
        assert_ne!(quiet.0.data(), loud.0.data());
        assert_ne!(quiet.0.data(), bars.0.data());
    }

    /// Without motion a new song is there whole at once.
    #[test]
    fn a_new_song_s_name_takes_the_day_s_place() {
        let t0 = Instant::now();
        let at = t0 + Duration::from_secs(3);
        let mut fonts = Fonts::new();
        let song = |title: &str, cover| {
            let mut p = Playing::example(t0);
            (p.title, p.cover) = (title.into(), cover);
            Arc::new(p)
        };
        let marks = Marks {
            media: true,
            ..Marks::default()
        };
        let mut b = Bloom::new(t0);
        b.set_motion(false);
        b.play(Some(&song("a", 1)), t0);
        let day = b.shine(at);
        b.go(Side::Next, 0.4, at);
        for title in ["b", "A very long name that is far too long for the pill"] {
            let md = song(title, 2);
            b.play(Some(&md), at);
            let named = b.shine(at);
            let mut of = |shine: &Shine| {
                let mut island = Island::new(t0);
                island.set_bubble(true, t0);
                shot(&mut fonts, (&mut island, marks), true, &md, shine, at)
            };
            let (a, b) = (of(&day), of(&named));
            assert_eq!((a.1.w, a.2), (b.1.w, b.2), "nothing moves");
            assert_ne!(a.0.data(), b.0.data());
            // The name ends before the music, however long.
            let music = a.2.now.unwrap().0 + 8;
            let w = a.0.width() as i32;
            for y in 4..24 {
                for x in music - 6..music {
                    let i = (y * w + x) as usize;
                    assert_eq!(a.0.pixels()[i], b.0.pixels()[i], "{title}: {x},{y}");
                }
            }
        }
    }

    #[test]
    fn the_docked_island_widens_with_the_desktop_s_text() {
        assert_eq!(docked_least(1.), 176.);
        assert_eq!(docked_least(2.), 352.);
        assert_eq!(docked_least(4.), WIDEST);
        // As drawn: with nothing but the time on it, it's no narrower.
        let mut fonts = Fonts::new();
        let now = Instant::now();
        let t = Totals {
            active: 3 * 3600,
            left: 3600,
            week: Default::default(),
            percent: 50,
        };
        let mut m = Clock::new();
        m.bar_scale = 2.;
        let mut width = |docked: bool| {
            let mut island = Island::new(now);
            let clock = docked.then(|| "15:30".to_owned());
            let marks = Marks::default();
            let l = look(
                &m,
                &mut fonts,
                &t,
                &mut island,
                docked,
                clock,
                marks,
                None,
                now,
            );
            let lights = Lights::default();
            let shine = Bloom::new(now).shine(now);
            let mut at = now;
            let mut w = 0.;
            // Until its width settles.
            for _ in 0..200 {
                at += Duration::from_millis(16);
                // As tall as a floating one: only the look tells them apart.
                let (_, shape, _) = pill(
                    &m,
                    &mut fonts,
                    &l,
                    38,
                    &mut island,
                    None,
                    &shine,
                    lights,
                    false,
                    None,
                    at,
                );
                w = shape.w;
            }
            w
        };
        assert!((width(true) - 352.).abs() < 1.);
        assert!(width(false) < 352.);
    }

    /// A moment's words are whole on the pill, docked or not, with a timer
    /// or music by them; and it's as wide as it was once they're gone.
    #[test]
    fn a_moment_s_words_have_room() {
        let now = Instant::now();
        let mut fonts = Fonts::new();
        let t = Totals {
            active: 3 * 3600 + 42 * 60 + 17,
            left: 3600,
            week: Default::default(),
            percent: 50,
        };
        let says = [
            ("Focus done", "25 minutes"),
            ("Focus done", "5 min break"),
            ("Back to focus", "round 2 of 4"),
            ("Today's target done", "4h 18m"),
            ("Weekly goal reached", "30h 0m"),
        ];
        for docked in [true, false] {
            for media in [true, false] {
                let mut m = Clock::new();
                m.frame.prefs.seconds = true;
                if !media {
                    m.frame.focus = Some(crate::app::desktop_clock::model::FocusNow {
                        length_secs: Some(300),
                        ..Default::default()
                    });
                }
                let marks = Marks {
                    media,
                    bell: true,
                    count: 3,
                    ..Marks::default()
                };
                let mut look_of = |words| {
                    let clock = docked.then(|| "Wed Dec 16  15:30:42".to_owned());
                    let mut island = Island::new(now);
                    look(
                        &m,
                        &mut fonts,
                        &t,
                        &mut island,
                        docked,
                        clock,
                        marks,
                        words,
                        now,
                    )
                };
                let before = look_of(None);
                for (title, detail) in says {
                    let l = look_of(Some((title, detail)));
                    assert!(l.compact_w <= WIDEST && l.compact_w >= before.compact_w);
                    let mut fonts = Fonts::new();
                    let mut g = Canvas::new(&mut fonts, 1, 1);
                    let small = g.width(detail, 12);
                    g.bold = true;
                    let whole = g.width(title, 14) + WORDS_GAP + small;
                    assert!(l.words_w >= whole, "{title} {detail}: cut, docked {docked}");
                }
            }
        }
    }
}
