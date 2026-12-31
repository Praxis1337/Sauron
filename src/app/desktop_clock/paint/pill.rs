//! Drawing the island on the top bar: a capsule of smoked glass with the
//! hours at its start and the time at its end, and a second one beside it
//! for what's happening (the music, or something timed).
use super::super::{
    behind::Frost,
    bloom::{Melting, Shine, Words},
    eyes::{Part, Row},
    island::{Island, Mode, Shape},
    media::Playing,
    model::{Clock, ISLAND_ROOM, PILL_W},
    moment::{Sign, LEAF, WARM},
};
use super::{
    bloom::{
        arrows, behind_words, blur, edge as lit_edge, glow, going_light, hush, ink, level_light,
        light, melting, over_light, pause, wash, Lights, Melts, ARROW,
    },
    canvas::{fit, rounded_mask, Canvas, Fonts},
    capsule_palette,
    compose::{lay, lay_frost, rim, Drawn},
    eyes, faint, glass,
    glyphs::{self, bars_in, sign_tone},
    look::{
        alert_span, hour_parts, Look, NowShow, APART, BARS_W, DATE_GAP, ENDS, LIVE_ENDS, MARK_W,
        MUSIC_BARS, MUSIC_COVER, MUSIC_INSET, MUSIC_OPEN, NOTE_GAP, NOW_ICON, RING, RING_GAP,
        SIGN_ROOM, WIDEST, WORDS_GAP,
    },
    media_card::cover,
    rgb, veil, SHARE_TONE,
};
use crate::{
    icons::Icon,
    theme::{mix, Colors},
};
use iced::Color;
use std::f32::consts::TAU;
use std::time::Instant;
use tiny_skia::{IntRect, Pixmap};

/// The island's zones, left to right: Day (Log time and the clock), Status
/// (notifications), and Now (what's happening), a capsule of its own. Each
/// opens its own card. By the music's cover are back, pause and next while
/// they're out. With Eyes' words in the hours' place, that's the slider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Day,
    Eyes(Part),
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
    /// The time, in the Day zone; and Eyes' words before it while they're
    /// there: from, where the breaks' start, and to.
    pub time: Option<(i32, i32)>,
    pub eyes: Option<(i32, i32, i32)>,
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
            time: self.time.map(to),
            eyes: self.eyes.map(|(a, b, c)| (a + by, b + by, c + by)),
        }
    }

    /// Whether `x` is on the time.
    pub fn on_time(&self, x: i32) -> bool {
        self.time.is_some_and(|(a, b)| (a..b).contains(&x))
    }

    /// From one end of the island to the other, with the capsule beside it.
    pub fn extent(&self) -> (i32, i32) {
        let all = [Some(self.day), self.status, self.folded().now];
        let all = || all.into_iter().flatten();
        let from = all().map(|z| z.0).min().unwrap_or(0);
        (from, all().map(|z| z.1).max().unwrap_or(0))
    }

    /// The same without what comes out under the pointer: the arrows' and
    /// pause's places are the music's, those of Eyes' words the Day's.
    pub fn folded(self) -> Self {
        let now = self.now.map(|(a, b)| {
            let out = [self.back, self.pause, self.next];
            out.into_iter()
                .flatten()
                .fold((a, b), |z, o| (z.0.min(o.0), z.1.max(o.1)))
        });
        Self {
            now,
            back: None,
            next: None,
            pause: None,
            eyes: None,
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
        } else if let Some((_, split, _)) = self.eyes.filter(|e| inside((e.0, e.2))) {
            Some(Zone::Eyes(if x < split { Part::Dim } else { Part::Breaks }))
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

/// Where the two capsules are: the island from `x0`, `iw` wide, and the one
/// beside it (its left edge and width), if there's one; the middle of both
/// at `cy`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Places {
    pub(super) main: (f32, f32),
    pub(super) side: Option<(f32, f32)>,
    pub(super) cy: f32,
    /// The top and the height of what the island is drawn in.
    pub(super) tall: (f32, f32),
}

impl Places {
    /// Both together: the light goes through the two as if they were one.
    fn all(&self) -> (f32, f32, f32) {
        let (x, w) = self.main;
        let end = self.side.map_or(x + w, |(x, w)| x + w);
        (x, end - x, self.cy)
    }
}

/// The island's own words between its ends: the ring and the period's hours,
/// then the date, the time and the Status zone's one sign. Under the
/// pointer the hours are today's; with it resting on the time, they and the
/// date are Eyes' words. A `moment`, or a song just
/// come, has its words in the hours' place, and lights it all. Returns
/// where its zones are, in this canvas.
pub(super) fn main_content(
    g: &mut Canvas,
    k: &Colors,
    l: &Look,
    at: &Places,
    now: Option<NowPlaying>,
    lights: Lights,
) -> Zones {
    let (x0, iw) = at.main;
    let (cy, end) = (at.cy, x0 + iw);
    let shine = now.map(|n| n.shine).filter(|_| l.marks.media);
    let mark = l.marks.mark();
    let sign_at = end - ENDS.2 - MARK_W / 2.;
    // While the screen is dimmed its glass is lit, less under another light.
    let much = lights.moment.map_or(1., |s| 1. - 0.6 * s.level.min(1.));
    eyes::glass_light(&mut g.img, &l.eyes, at.main, at.tall, much);
    // Its light: a song's going through both capsules, a file's on its way,
    // something that just happened; and, under the pointer, the ring's.
    if let (Some(s), Some(n), None) = (shine, now, lights.moment) {
        wash(&mut g.img, k, s, at.all(), n.out.clamp(0., 1.));
    }
    if let Some(way) = lights.going {
        going_light(&mut g.img, k, way, at.main);
    }
    if let Some(s) = lights.moment {
        wash(&mut g.img, k, s, at.all(), 1.);
    }
    let ring = (x0 + ENDS.0 + RING / 2., cy);
    if l.peek.light > 0. {
        let tones = if l.good { LEAF } else { WARM };
        let much = l.peek.light;
        for (i, dx) in [0., 46.].into_iter().enumerate() {
            let c = behind_words(tones[i], k.dark);
            let strong = [0.75, 0.5][i] * much;
            glow(&mut g.img, (ring.0 + dx, cy), 40. + 34. * much, c, strong);
        }
    }
    let grey = match shine.filter(|_| lights.moment.is_none()) {
        Some(s) => over_light(k.secondary, k, s),
        None => k.secondary,
    };
    let grey = eyes::over_glass(lights.over(grey, k), k, &l.eyes);
    let hours_tone = eyes::hours_tone(l.tone, k, &l.eyes);
    // The time and the sign, from the end back.
    let mut right = end - ENDS.2;
    if l.bare {
        // On its own it's in the middle, as the desktop's is.
        g.bold = true;
        let time = l.time.as_deref().map_or(0., |t| g.width(t, 14));
        g.bold = false;
        let date = l.date.as_deref();
        let date = date.map_or(0., |d| g.width(d, 12) + DATE_GAP);
        right = x0 + (iw + date + time) / 2.;
    }
    if mark.is_some() {
        right = sign_at - MARK_W / 2. - 8.;
    }
    let time_tone = eyes::time_tone(k, &l.eyes);
    let mut time_at = right;
    // The hours melt into Eyes' words, and back. What's behind them, and the
    // time, comes first.
    let turns = l.eyes.melting();
    let slider = l.eyes.row != Row::Hours || !turns.is_whole();
    let mut words = None;
    if let Some(time) = &l.time {
        g.bold = true;
        let w = g.width(time, 14);
        time_at = right - w;
        g.bold = false;
        if slider {
            let row = eyes::words(g, (x0, time_at));
            eyes::under_pointer(g, &l.eyes, &row, cy);
            eyes::grip(g, &l.eyes, &row, at.main, cy);
            words = Some(row);
        }
        g.bold = true;
        g.text(time, time_at.round() as i32, cy as i32, 14, time_tone);
        g.bold = false;
        eyes::break_line(g, &l.eyes, (time_at, w), cy, time_tone);
    }
    let the_date = |g: &mut Canvas| {
        if let Some(date) = &l.date {
            let w = g.width(date, 12);
            let x = time_at - DATE_GAP - w;
            // It gives way to words in the hours' place.
            let come = match lights.moment.or(shine).filter(|_| !l.bare) {
                Some(s) if s.says == Words::Day => s.words.come,
                Some(s) => 1. - s.words.come,
                None => 1.,
            };
            let m = Melting {
                come,
                old: None,
                dir: 0.,
            };
            let by = Melts {
                far: 0.,
                goes: 0.,
                comes: 6.,
            };
            if come > 0. {
                let place = (x, cy - 8., w, 16.);
                melting(g, place, &m, &(), &by, 1., &mut |c, ()| {
                    c.text(date, x.round() as i32, cy as i32, 12, grey)
                });
            }
        }
    };
    // The hours: the ring stays as they turn into the others.
    let says = lights
        .moment
        .or(shine)
        .filter(|s| s.says != Words::Day || !s.words.is_whole())
        .filter(|_| !l.bare);
    let room = right - x0;
    let hours = |g: &mut Canvas| {
        let (rx, ry) = ring;
        g.round_arc(
            rx,
            ry,
            5.5,
            1.,
            3.,
            Color {
                a: 0.28,
                ..hours_tone
            },
        );
        g.round_arc(rx, ry, 5.5, l.fill.clamp(0.04, 1.), 3., hours_tone);
        let from = x0 + ENDS.0 + RING + RING_GAP;
        let by = Melts {
            far: 0.,
            goes: 5.,
            comes: 6.,
        };
        let m = Melting {
            come: l.peek.come,
            old: (l.peek.come < 1.).then_some((!l.peek.on, 1. - l.peek.come)),
            dir: 0.,
        };
        let place = (from, cy - 11., (room - ENDS.0).max(1.), 22.);
        melting(g, place, &m, &l.peek.on, &by, 1., &mut |c, on| {
            let (says, note) = if *on == l.total_first {
                (&l.timer, l.note)
            } else {
                (&l.period.0, l.period.1.as_str())
            };
            // Over its own light it comes forward.
            let tone = mix(lights.over(hours_tone, k), k.text, 0.55 * l.peek.light);
            let w = small_units(c, says, (from, cy), tone);
            if l.time.is_none() {
                // Off the bar it has no time: the line is under the hours.
                eyes::break_line(c, &l.eyes, (from, w), cy, tone);
            }
            if !note.is_empty() {
                c.text(note, (from + w + NOTE_GAP) as i32, cy as i32, 12, grey);
            }
        });
    };
    let day = |g: &mut Canvas| match says {
        // A song just came, or a moment: its name in the hours' place.
        Some(s) => {
            let by = Melts {
                far: 12.,
                goes: 6.,
                comes: 9.,
            };
            let place = (x0 + ENDS.0, cy - 11., (room - ENDS.0).max(1.), 22.);
            let mut draw = |c: &mut Canvas, w: &Words| match w {
                Words::Day => hours(c),
                Words::Song(title, by) => {
                    let from = x0 + ENDS.1;
                    let room = time_left(c, l, right) - from;
                    song_name(c, k, title, by, (from, room), cy)
                }
                Words::Sign(sign, title, by) => {
                    let tone = lights.over(sign_tone(k, *sign), k);
                    glyphs::sign(c, *sign, ring, 15., tone);
                    let from = x0 + ENDS.0 + SIGN_ROOM;
                    let room = time_left(c, l, right) - from;
                    song_name(c, k, title, by, (from, room), cy);
                }
            };
            melting(g, place, &s.words, &s.says, &by, 1., &mut draw);
        }
        None if l.bare => {}
        None => hours(g),
    };
    let by = Melts {
        far: 0.,
        goes: 6.,
        comes: 6.,
    };
    let place = (x0, cy - 11., (time_at - x0).max(1.), 22.);
    melting(
        g,
        place,
        &turns,
        &l.eyes.row,
        &by,
        1.,
        &mut |c, row| match (row, &words) {
            (Row::Open | Row::Held, Some(words)) => {
                eyes::row(c, k, &l.eyes, *row, words, (x0, time_at), cy)
            }
            _ => {
                the_date(c);
                day(c);
            }
        },
    );
    // Status: one sign, the most important: the camera's (green), the
    // screen's (yellow), the moon in Do not disturb, a bell while some
    // notifications are unseen. A new one comes out of the blur, with light
    // round it once.
    if let Some(mark) = mark {
        status_sign(g, k, l, lights, mark, (sign_at, cy));
    }
    let split = sign_at - MARK_W / 2. - 4.;
    Zones {
        day: span(x0, if mark.is_some() { split } else { end }),
        status: mark.map(|_| span(split, end)),
        time: l.time.as_ref().filter(|_| !l.bare).map(|_| {
            let to = if mark.is_some() { split } else { end };
            span(time_at - 3., to)
        }),
        eyes: words.filter(|_| l.eyes.row != Row::Hours).map(|w| {
            let (from, to) = span(x0, time_at - 3.);
            (from, (w.split as i32).min(to), to)
        }),
        ..Zones::default()
    }
}

/// Where the words before the time have to end, the time ending at `right`.
fn time_left(g: &mut Canvas, l: &Look, right: f32) -> f32 {
    let was = std::mem::replace(&mut g.bold, true);
    let w = l.time.as_deref().map_or(0., |t| g.width(t, 14) + 10.);
    g.bold = was;
    right - w
}

/// Hours with small units, "3h 51m", from `(x, cy)`; how wide they are.
fn small_units(g: &mut Canvas, says: &str, (x, cy): (f32, f32), tone: Color) -> f32 {
    let (parts, w) = hour_parts(g, says);
    let was = std::mem::replace(&mut g.bold, true);
    for (number, unit, at, unit_at) in parts {
        g.text(number, (x + at).round() as i32, cy as i32, 14, tone);
        let small = Color { a: 0.86, ..tone };
        g.text(unit, (x + unit_at).round() as i32, cy as i32 + 1, 11, small);
    }
    g.bold = was;
    w
}

fn span(a: f32, b: f32) -> (i32, i32) {
    (a.floor() as i32, b.ceil() as i32)
}

/// What's in the capsule beside the island: one thing, timed (an alert, an
/// eye break, a file, the Focus timer), or else what's playing: its cover
/// and bars, or back, pause and next in the bars' place. Returns `zones`
/// with its own; the gap before it is its too.
pub(super) fn side_content(
    g: &mut Canvas,
    k: &Colors,
    l: &Look,
    at: &Places,
    now: Option<NowPlaying>,
    lights: Lights,
    zones: Zones,
) -> Zones {
    let Some((sx, sw)) = at.side else {
        return zones;
    };
    let cy = at.cy;
    let from = at.main.0 + at.main.1;
    let all = Zones {
        now: Some(span(from, sx + sw)),
        ..zones
    };
    if let Some(s) = lights.moment {
        wash(&mut g.img, k, s, at.all(), 1.);
    }
    let x = sx + LIVE_ENDS.0;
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
    }
    let Some(n) = now.filter(|n| n.out > 0. && l.marks.media) else {
        return all;
    };
    let out = n.out.clamp(0., 1.);
    let middle = (sx + MUSIC_INSET + MUSIC_COVER / 2., cy);
    let whole = lights.moment.is_none();
    light(&mut g.img, k, n.shine, at.all(), middle.0, out, whole);
    // The volume's line takes the bars' place, and that of the buttons.
    let line = l.level.map_or(0., |(_, come)| come);
    let bars = sx + MUSIC_BARS;
    let open = n.shine.open.max(0.);
    let (pause_at, next_at) = (bars + ARROW * open, bars + 2. * ARROW * open);
    let can = (n.md.can_prev, n.md.can_next);
    arrows(g, k, n.shine, (bars, next_at), cy, can, out * (1. - line));
    let corner = (sx + MUSIC_INSET, cy - MUSIC_COVER / 2.);
    music_cover(g, k, n, corner);
    if l.marks.hushed {
        let much = (1. - n.shine.play) * out;
        hush(&mut g.img, middle, MUSIC_COVER / 2., much);
    }
    if let Some((level, _)) = l.level {
        volume_line(g, k, n.shine, (bars - BARS_W / 2., cy), level, line);
    }
    let shut = 1. - open.min(1.);
    let seen = out * (1. - line);
    if seen > 0. && shut > 0. {
        let mut b = Canvas::new(&mut *g.fonts, g.img.width() as i32, g.img.height() as i32);
        let how = (ink(n.shine.bars, 1.), n.shine.dip);
        bars_in(&mut b, (bars, cy), 22., n.md, how, n.t, n.motion);
        if shut < 1. {
            let area = IntRect::from_xywh((bars - 16.).max(0.) as i32, 0, 32, b.img.height());
            if let Some(area) = area {
                blur(&mut b.img, area, 4. * (1. - shut));
            }
        }
        lay(&mut g.img, Drawn::whole(&b.img), seen * shut, None);
    }
    pause(g, k, n.shine, (pause_at, cy), seen, n.md.can_toggle);
    if open <= 0. {
        return all;
    }
    let half = ARROW / 2.;
    Zones {
        now: Some(span(from, bars - half)),
        back: Some(span(bars - half, pause_at - half)),
        pause: Some(span(pause_at - half, next_at - half)),
        next: Some(span(next_at - half, sx + sw)),
        ..all
    }
}

/// The Status zone's sign, its middle at `(x, cy)`.
fn status_sign(g: &mut Canvas, k: &Colors, l: &Look, lights: Lights, mark: Sign, at: (f32, f32)) {
    let tone = sign_tone(k, mark);
    let colour = [tone.r, tone.g, tone.b].map(|v| v * 255.);
    let s = l.sign;
    if k.dark {
        glow(&mut g.img, at, 12., colour, 0.2 * s.come);
    }
    glow(&mut g.img, at, 8. + 30. * s.breath, colour, 0.6 * s.breath);
    let m = Melting {
        come: s.come,
        old: s.was.map(|(sign, left)| ((sign, 1.), left)),
        dir: 0.,
    };
    let by = Melts {
        far: 0.,
        goes: 4.,
        comes: 7.,
    };
    let r = MARK_W;
    let place = (at.0 - r, at.1 - r, 2. * r, 2. * r);
    let big = 2.2 - 1.2 * s.come;
    melting(
        g,
        place,
        &m,
        &(mark, big),
        &by,
        1.,
        &mut |c, (sign, big)| {
            let tone = lights.over(sign_tone(k, *sign), k);
            glyphs::sign(c, *sign, at, MARK_W * big, tone);
        },
    );
}

/// How long and how thick the volume's line is, in the bars' place.
const LEVEL: (f32, f32) = (34., 5.);

/// The volume, `level` percent, as a line in the cover's colours from
/// `(x, cy)`, glowing more the louder it is; as far out of the blur as it
/// has `come`.
fn volume_line(g: &mut Canvas, k: &Colors, s: &Shine, (x, cy): (f32, f32), level: u8, come: f32) {
    let v = f32::from(level.min(100)) / 100.;
    let (w, h) = LEVEL;
    level_light(&mut g.img, k, s, (x, cy, w), v, come);
    let m = Melting {
        come,
        old: None,
        dir: 0.,
    };
    let by = Melts {
        far: 0.,
        goes: 0.,
        comes: 5.,
    };
    let (from, to) = if k.dark {
        let bright = |c, much| mix(ink(c, 1.), Color::WHITE, much);
        (bright(s.tones[1], 0.35), bright(s.bars, 0.3))
    } else {
        (k.accent, k.accent)
    };
    melting(g, (x, cy - h / 2., w, h), &m, &(), &by, 1., &mut |c, ()| {
        c.rect(x, cy - h / 2., w, h, h / 2., veil(k, 0.2));
        if v > 0. {
            c.fade(x, cy - h / 2., (w * v).max(h), h, h / 2., (from, to));
        }
    });
}

/// The song just come, in the hours' room (`from`, this wide): its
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

/// The pill's glass where it's drawn: its frost, and where the pill
/// window's corner is there.
pub(super) type Smoked<'a> = Option<(&'a Frost, (f32, f32))>;

/// One capsule over `x`, `w` wide, of smoked glass (black without its
/// frost): `lay`ed on it, what `draw` draws inside its edge.
fn capsule(
    g: &mut Canvas,
    (x, w, h): (f32, f32, f32),
    glass: Smoked,
    (fill, line): (Color, Color),
    draw: impl FnOnce(&mut Canvas),
) {
    // As it comes out of the island it's a drop, then a capsule.
    let tall = h.min(w);
    let y = (h - tall) / 2.;
    let (iw, ih) = (g.img.width() as i32, g.img.height() as i32);
    let mask = rounded_mask(iw, ih, x, y, w, tall, tall / 2.);
    if let Some((frost, at)) = glass {
        lay_frost(&mut g.img, frost, at, 1., mask.as_ref());
    }
    g.rect(x, y, w, tall, tall / 2., fill);
    let mut layer = Canvas::new(&mut *g.fonts, iw, ih);
    draw(&mut layer);
    lay(&mut g.img, Drawn::whole(&layer.img), 1., mask.as_ref());
    if glass.is_some() {
        rim(&mut g.img, (x, y, w, tall, tall / 2.), 1.);
    }
    g.ring(x, y, w, tall, tall / 2., 1., line);
}

/// The smoke in the pill's glass, over its frost: dark enough that the
/// words read over a white window.
pub(super) const SMOKE: Color = Color {
    a: 0.56,
    ..Color::from_rgb8(20, 17, 16)
};

/// A capsule's fill and its hairline edge: the smoke, its edge lit by its
/// rim alone; without a frost, black, `a` of it.
fn dark(k: &Colors, smoked: bool, a: f32) -> (Color, Color) {
    let line = glass(k).1;
    if smoked {
        (SMOKE, Color { a: 0., ..line })
    } else {
        (Color { a, ..Color::BLACK }, line)
    }
}

/// The same glass between the island (from x, that wide) and the capsule
/// beside it (from `sx`, `sw` wide), as tall as that one is as it comes out:
/// nothing of the desktop's own clock shows there. `after` the island is
/// drawn, only round it.
fn between(
    g: &mut Canvas,
    ((x, w), (sx, sw)): ((f32, f32), (f32, f32)),
    h: f32,
    glass: Smoked,
    after: bool,
) {
    let (iw, ih) = (g.img.width() as i32, g.img.height() as i32);
    let tall = h.min(sw);
    let (from, y) = (x + w - h / 2., (h - tall) / 2.);
    let wide = sx + tall / 2. - from;
    let mut mask = rounded_mask(iw, ih, from, y, wide, tall, 0.);
    let island = after.then(|| rounded_mask(iw, ih, x, 0., w, h, h / 2.));
    if let (Some(mask), Some(Some(island))) = (&mut mask, island) {
        for (m, i) in mask.data_mut().iter_mut().zip(island.data()) {
            *m = (*m).min(255 - i);
        }
    }
    let mut layer = Canvas::new(&mut *g.fonts, iw, ih);
    if let Some((frost, at)) = glass {
        lay_frost(&mut layer.img, frost, at, 1., mask.as_ref());
    }
    let fill = dark(&capsule_palette(), glass.is_some(), 1.).0;
    layer.rect(from, y, wide, tall, 0., fill);
    lay(&mut g.img, Drawn::whole(&layer.img), 1., mask.as_ref());
}

/// The capsule beside the island, `h` tall, as it's drawn while a card
/// folds back into the island: `right` is the island's right edge. Returns
/// `zones` with its own.
pub(super) fn beside(
    g: &mut Canvas,
    l: &Look,
    now: Option<NowPlaying>,
    (main, h): ((f32, f32), f32),
    zones: Zones,
    glass: Smoked,
) -> Zones {
    let k = capsule_palette();
    let side = (l.now_w > 0.).then_some((main.0 + main.1 + APART, l.now_w));
    let at = Places {
        main,
        side,
        cy: h / 2.,
        tall: (0., h),
    };
    let Some((x, w)) = side else {
        return zones;
    };
    let mut all = zones;
    let middle = g.img.width() as f32 / 2.;
    if l.shows_between(main.0 + main.1 - middle) {
        between(g, (main, (x, w)), h, glass, true);
    }
    capsule(g, (x, w, h), glass, dark(&k, glass.is_some(), 1.), |c| {
        all = side_content(c, &k, l, &at, now, Lights::default(), zones);
    });
    all
}

/// The island: its picture, the shape of its own capsule, and where the
/// zones are in the pill window (none while it isn't drawn). `shine` is how
/// the music looks, its buttons too: they widen its capsule; `lights`, what
/// else lights it; `frost`, what's behind it (black without).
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
    frost: Option<&Frost>,
    now: Instant,
) -> (Pixmap, Shape, Option<Zones>) {
    let mut g = Canvas::new(fonts, PILL_W, height);
    let k = capsule_palette();
    let p = m.frame.prefs;
    island.aim(l.compact_w, now, p.motion);
    island.aim_side(l.now_w, now, p.motion);
    let iw = island.width(now, p.motion).clamp(40., WIDEST);
    let sw = island.side_width(now, p.motion);
    // It moves aside for a capsule beside it, to the left.
    let beside = (sw / MUSIC_BARS).min(1.);
    let right = iw / 2. + ((iw.min(l.rest_w) - iw) / 2.) * beside;
    let right = PILL_W as f32 / 2. + right;
    let x0 = (right - iw).max(1.);
    let iw = right - x0;
    let h = height as f32;
    let shape = Shape {
        x: x0 + iw / 2. - PILL_W as f32 / 2.,
        w: iw,
        h,
        r: h / 2.,
    };
    if !show_capsule {
        return (g.img, shape, None);
    }
    // The buttons come on top, by a spring of their own.
    let sw = sw + (MUSIC_OPEN - l.now_w).max(0.) * shine.open.max(0.) * beside;
    let sx = right + APART * beside;
    let side = (sw > 2.).then(|| (sx, sw.min(PILL_W as f32 - 1. - sx)));
    let at = Places {
        main: (x0, iw),
        side,
        cy: h / 2.,
        tall: (0., h),
    };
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
    // Docked it hides the desktop's clock under it, so no see-through: its
    // frost is a whole picture.
    let glass = frost.map(|f| (f, (0., 0.)));
    let (fill, line) = dark(&k, glass.is_some(), if l.docked { 1. } else { 0.92 });
    let lit = match lights.moment.or(l.marks.media.then_some(shine)) {
        Some(s) => lit_edge(line, &k, s),
        None => line,
    };
    if let Some(side) = side.filter(|_| l.shows_between(right - PILL_W as f32 / 2.)) {
        between(&mut g, ((x0, iw), side), h, glass, false);
    }
    let mut zones = Zones::default();
    capsule(&mut g, (x0, iw, h), glass, (fill, lit), |c| {
        zones = main_content(c, &k, l, &at, playing, lights);
    });
    if let Some((x, w)) = side {
        // Red while a Monitor alert waits for an answer, throbbing gently;
        // something timed lights up under the pointer.
        let hot = hover.is_some_and(Zone::is_music);
        let (fill, lit) = match &l.live {
            Some(NowShow::Alert(_)) => {
                let t = now.duration_since(island.content_at).as_secs_f32();
                let throb = if p.motion {
                    0.5 + 0.5 * (t * TAU / 1.4).sin()
                } else {
                    0.5
                };
                let red = Color {
                    a: fill.a,
                    ..mix(fill, k.danger, 0.34 + 0.14 * throb)
                };
                let edge = Color {
                    a: 0.5 + 0.35 * throb,
                    ..k.danger
                };
                (red, edge)
            }
            Some(_) if hot => (
                mix(
                    fill,
                    Color {
                        a: fill.a,
                        ..Color::WHITE
                    },
                    0.12,
                ),
                lit,
            ),
            _ => (fill, lit),
        };
        capsule(&mut g, (x, w, h), glass, (fill, lit), |c| {
            zones = side_content(c, &k, l, &at, playing, lights, zones);
        });
    }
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
            None,
            at,
        );
        (img, shape, zones.unwrap())
    }

    /// Back, pause and next come out to the right of the cover: the island
    /// and the cover stay where they are.
    #[test]
    fn the_music_stays_put_as_its_buttons_come_and_go() {
        let t0 = Instant::now();
        let mut fonts = Fonts::new();
        let md = Arc::new(Playing::example(t0));
        for (docked, dot) in [(true, false), (true, true), (false, false), (false, true)] {
            let marks = Marks {
                media: true,
                bell: true,
                dot,
                ..Marks::default()
            };
            let mut island = Island::new(t0);
            island.set_bubble(true, t0);
            let mut b = Bloom::new(t0);
            b.play(Some(&md), t0);
            b.allow(true, t0);
            let start = t0 + Duration::from_secs(3);
            let mut at_rest = None;
            let mut island_at = None;
            let mut widest = 0;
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
                let (from, w) = *at_rest.get_or_insert((music.0, music.1 - music.0));
                assert_eq!(music.0, from, "{docked} {dot} {i}");
                let (x, _) = *island_at.get_or_insert((shape.x, shape.w));
                assert!((shape.x - x).abs() <= 0.5, "{docked} {dot} {i}");
                assert_eq!(z.back.is_some(), z.next.is_some());
                assert_eq!(z.back.is_some(), z.pause.is_some());
                if let (Some(back), Some(pause), Some(next)) = (z.back, z.pause, z.next) {
                    // The cover first, still the music's; then all three,
                    // with no gap (a pixel they share is the first's).
                    let now = z.now.unwrap();
                    assert!(now.1 - now.0 >= 24, "{now:?}");
                    for (a, b) in [(now, back), (back, pause), (pause, next)] {
                        assert!((0..=1).contains(&(a.1 - b.0)), "{a:?} {b:?}");
                    }
                    assert_eq!(z.at(next.1 - 2), Some(Zone::Next));
                    assert_eq!(z.at(now.0 + 3), Some(Zone::Now));
                }
                assert_eq!(z.extent().1, music.1);
                widest = widest.max(music.1 - music.0 - w);
            }
            assert!((42..52).contains(&widest), "they came out: {widest}");
        }
    }

    /// Scrolling for the volume widens the music's capsule alone, on its
    /// right.
    #[test]
    fn the_volume_s_line_moves_nothing_else() {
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
            island.set_level(level, t0);
            let shine = Shine::still(&md);
            shot(&mut fonts, (&mut island, marks), true, &md, &shine, at)
        };
        let (bars, quiet, loud) = (of(None), of(Some(0)), of(Some(100)));
        assert_eq!(quiet.2, loud.2);
        assert_eq!((bars.1.w, bars.2.day), (loud.1.w, loud.2.day));
        let (a, b) = (bars.2.now.unwrap(), loud.2.now.unwrap());
        assert!(a.0 == b.0 && b.1 > a.1, "{a:?} {b:?}");
        assert_ne!(quiet.0.data(), loud.0.data());
    }

    /// Under the pointer it says the other hours, and nothing moves. The
    /// music has room: the island goes aside for it.
    #[test]
    fn nothing_moves_under_the_pointer() {
        let t0 = Instant::now();
        let at = t0 + Duration::from_secs(3);
        let mut fonts = Fonts::new();
        let md = Playing::example(t0);
        let shine = Shine::still(&md);
        for media in [false, true] {
            let mut of = |peek| {
                let mut island = Island::new(t0);
                island.set_bubble(true, t0);
                island.ask_peek(peek, t0);
                island.tick_peek(t0 + Duration::from_millis(200));
                let marks = Marks {
                    media,
                    ..Marks::default()
                };
                shot(&mut fonts, (&mut island, marks), true, &md, &shine, at)
            };
            let (rest, under) = (of(false), of(true));
            assert_eq!((rest.1.w, rest.2), (under.1.w, under.2));
            assert_ne!(rest.0.data(), under.0.data(), "other hours");
            assert_eq!(rest.1.x.abs() < 0.5, !media, "{}", rest.1.x);
        }
    }

    /// Whatever the desktop's clock says, its sign never shows between the
    /// island and the music beside it.
    #[test]
    fn nothing_shows_between_the_two_capsules() {
        let t0 = Instant::now();
        let at = t0 + Duration::from_secs(3);
        let mut fonts = Fonts::new();
        let md = Playing::example(t0);
        let mut joined = 0;
        for (clock, scale) in [
            ("Dec 29\u{2002}20:55:22", 1.),
            ("Mon Dec 29\u{2002}10:55:22 PM", 1.),
            ("Mon Dec 29\u{2002}20:55:22", 1.25),
            ("Mon Dec 29\u{2002}8:55:22 PM", 1.25),
        ] {
            let mut m = Clock::new();
            m.bar_scale = scale;
            let mut island = Island::new(t0);
            island.set_bubble(true, t0);
            let marks = Marks {
                media: true,
                bell: true,
                ..Marks::default()
            };
            let t = Totals::default();
            let own = Some(clock.to_owned());
            let l = look(&m, &mut fonts, &t, &mut island, true, own, marks, None, at);
            let (img, shape, _) = pill(
                &m,
                &mut fonts,
                &l,
                23,
                &mut island,
                Some(&md),
                &Shine::still(&md),
                Lights::default(),
                true,
                None,
                None,
                at,
            );
            let right = shape.x + shape.w / 2.;
            // The gap's own column, from the top to the bottom.
            let x = (PILL_W as f32 / 2. + right + APART / 2.) as u32;
            let whole = (0..23).all(|y| img.pixel(x, y).unwrap().alpha() == 255);
            assert_eq!(whole, l.shows_between(right), "{clock} at {scale}");
            joined += u8::from(whole);
        }
        assert_eq!(joined, 3, "the usual clock's is apart");
        // As the music's capsule comes out it's a drop first: the glass
        // between them is no taller, and ends inside it.
        for sw in 2..40 {
            let sw = sw as f32;
            let mut g = Canvas::new(&mut fonts, PILL_W, 23);
            between(&mut g, ((60., 240.), (305., sw)), 23., None, false);
            let tall = sw.min(23.);
            for y in 0..23 {
                let inside = (y as f32 + 0.5 - 11.5).abs() < tall / 2. + 1.;
                for x in 0..PILL_W as u32 {
                    if g.img.pixel(x, y).unwrap().alpha() > 0 {
                        assert!(
                            inside && (x as f32) < 305. + tall / 2. + 1.,
                            "{sw}: {x},{y}"
                        );
                    }
                }
            }
        }
    }

    /// With the pointer resting on the time, the hours turn into Eyes'
    /// words: the pill, the time and what's beside it stay where they are.
    #[test]
    fn nothing_moves_as_the_pill_turns_into_a_slider() {
        use crate::app::desktop_clock::{
            eyes::Lit,
            model::{Eyes, NextBreak},
        };
        let t0 = Instant::now();
        let at = t0 + Duration::from_secs(3);
        let mut fonts = Fonts::new();
        let md = Playing::example(t0);
        let shine = Shine::still(&md);
        let says = Eyes {
            dim: true,
            level: 100,
            tint: Some((255, 179, 71)),
            next: Some(NextBreak { mins: 40, done: 10 }),
        };
        for clock in [
            "Dec 29\u{2002}20:55:22",
            "Mon Dec 29\u{2002}8:55:22 PM",
            "Dec 29\u{2002}20:55",
            "20:55",
        ] {
            for (media, moon) in [(false, false), (false, true), (true, true)] {
                let mut of = |eyes| {
                    let mut m = Clock::new();
                    m.eyes = eyes;
                    let mut island = Island::new(t0);
                    island.set_bubble(media, t0);
                    let marks = Marks {
                        media,
                        moon,
                        bell: true,
                        ..Marks::default()
                    };
                    let t = Totals {
                        active: 3 * 3600 + 42 * 60 + 17,
                        left: 3600,
                        week: Default::default(),
                        percent: 50,
                    };
                    let own = Some(clock.to_owned());
                    let l = look(&m, &mut fonts, &t, &mut island, true, own, marks, None, at);
                    let (img, shape, zones) = pill(
                        &m,
                        &mut fonts,
                        &l,
                        23,
                        &mut island,
                        media.then_some(&md),
                        &shine,
                        Lights::default(),
                        true,
                        None,
                        None,
                        at,
                    );
                    (img, shape, zones.unwrap())
                };
                let none = of(Lit::default());
                let rest = of(Lit::still(says));
                let open = of(Lit {
                    row: Row::Open,
                    fill: 1.,
                    grip: 1.,
                    ..Lit::still(says)
                });
                for other in [&rest, &open] {
                    assert_eq!((none.1.x, none.1.w), (other.1.x, other.1.w));
                    let same = |z: &Zones| (z.day, z.now, z.status, z.time);
                    assert_eq!(same(&none.2), same(&other.2));
                    assert_ne!(none.0.data(), other.0.data());
                }
                // At rest it's all the Day's; then the words are Eyes', up
                // to the time, which still opens the calendar.
                assert!(rest.2.eyes.is_none());
                let (from, split, to) = open.2.eyes.unwrap();
                let time = open.2.time.unwrap();
                assert!(from < split && split <= to && (to - time.0).abs() <= 1);
                assert_eq!(open.2.at(from + 4), Some(Zone::Eyes(Part::Dim)));
                assert_eq!(open.2.at(time.0 + 9), Some(Zone::Day));
                // Beside the time alone, a wide font has room only for the
                // dimming's words: the breaks' aren't there to click.
                if clock != "20:55" {
                    assert!(split < to, "both fit by {clock}");
                }
                let last = if split < to { Part::Breaks } else { Part::Dim };
                assert_eq!(open.2.at(to - 9), Some(Zone::Eyes(last)));
                assert_eq!(open.2.folded(), rest.2.folded());
            }
        }
    }

    /// Swapped in Settings, today's hours and the total trade places: each
    /// is drawn just as the other way round, and as wide.
    #[test]
    fn the_total_and_today_s_hours_swap() {
        let t0 = Instant::now();
        let at = t0 + Duration::from_secs(3);
        let mut fonts = Fonts::new();
        let t = Totals {
            active: 3 * 3600 + 42 * 60,
            left: 3600,
            week: Default::default(),
            percent: 50,
        };
        let shine = Bloom::new(t0).shine(at);
        let mut of = |total_first, peek| {
            let mut m = Clock::new();
            m.frame.prefs.total_first = total_first;
            let mut island = Island::new(t0);
            island.ask_peek(peek, t0);
            island.tick_peek(t0 + Duration::from_millis(200));
            let clock = Some("Dec 16  15:30".to_owned());
            let marks = Marks::default();
            let l = look(
                &m,
                &mut fonts,
                &t,
                &mut island,
                true,
                clock,
                marks,
                None,
                at,
            );
            let lights = Lights::default();
            let (img, shape, _) = pill(
                &m,
                &mut fonts,
                &l,
                28,
                &mut island,
                None,
                &shine,
                lights,
                true,
                None,
                None,
                at,
            );
            (img, shape.w)
        };
        let (today, total) = (of(false, false), of(false, true));
        let (first, under) = (of(true, false), of(true, true));
        assert!(total.0.data() != today.0.data());
        assert!(first.0.data() == total.0.data() && first.1 == total.1);
        assert!(under.0.data() == today.0.data() && under.1 == today.1);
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
            ("Point at the time", "to dim"),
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
