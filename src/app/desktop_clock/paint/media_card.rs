//! The media card: what's playing with a button to close it, the seek bar,
//! then one row with the players on the left, the buttons in the middle
//! and the volume on the right; and their hits.
use super::super::{
    bloom::Shine,
    island::{Island, Mode, Shape, MEDIA},
    media::{clock_time, Player, Playing},
};
use super::{
    bloom::{card_light, melting, over_card_light, CardPlace, Melts},
    canvas::{fit, rounded_mask, Canvas, Fonts},
    card_left,
    compose::put,
    faint,
    glyphs::{bars, cross},
    grown::Cards,
    rgb,
    tabs::{draw_tabs, tabs_at, Tabs},
    veil,
};
use crate::theme::{mix, Colors};
use iced::Color;
use std::time::{Duration, Instant};
use tiny_skia::{Mask, Pixmap, Transform};

// The media card's layout, from its page's top left (the Now card's tabs
// take its first 38 pixels when they're there; without them the page
// moves up into their room).
/// The cover's size and top.
const COVER: (f32, f32) = (68., 58.);
/// The close button's middle.
const CLOSE: (f32, f32) = (MEDIA.0 - 18. - 14., COVER.1 + 14.);
/// The seek bar's ends and line.
const SEEK: (f32, f32, f32) = (60., MEDIA.0 - 62., 166.);
/// How far above and below a bar's line it can be taken: 26 pixels tall.
const GRAB: f32 = 13.;
/// The row of players, buttons and volume: its line, and the buttons'
/// spacing from the middle.
const ROW_Y: f32 = 220.;
const STEP: f32 = 47.;
/// The play button's radius, and the others'.
const BIG: f32 = 23.;
const SMALL: f32 = 14.;
/// The speaker's middle, and the volume slider's left edge and width.
const SPEAKER: f32 = 284.;
const VOLUME: (f32, f32) = (300., MEDIA.0 - 18. - 300.);
/// The players' chips end before the buttons.
const CHIPS_END: f32 = MEDIA.0 / 2. - STEP - SMALL - 8.;
/// The volume's colour, warm.
const WARM: [u8; 3] = [241, 211, 198];
const WHITE_WARM: Color = Color::from_rgb(1., 0.92, 0.88);

/// What a click on the media card lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaHit {
    Previous,
    Toggle,
    Next,
    /// A point along the track, from 0 to 1.
    Seek(f32),
    /// A player's chip or tile, by its place among them.
    Player(usize),
    /// The tile for those that don't fit: the next of them.
    More(usize),
    /// A point along the volume, from 0 to 1.
    Volume(f32),
    /// The speaker: mute, and back.
    Mute,
    Close,
    /// The player's name under the title: its app comes up.
    App,
}

/// The card's two bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    Seek,
    Volume,
}

/// What the pointer has done to the music, as the card shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaUi {
    /// Where the track is shown, when not where the player says: the
    /// point a drag holds, or a seek just sent.
    pub position: Option<Duration>,
    /// The bar held.
    pub grab: Option<Bar>,
    /// The volume shown (the player's, or the one just set); none when
    /// the player has none.
    pub volume: Option<f32>,
    /// The volume's level shows: the wheel just turned it.
    pub level: bool,
}

/// The track's cover, `size` wide, its top left at `at`; false when it has
/// none.
pub(super) fn cover(c: &mut Canvas, md: &Playing, at: (f32, f32), size: f32, r: f32) -> bool {
    let Some(art) = &md.art else {
        return false;
    };
    let (w, h) = (c.img.width() as i32, c.img.height() as i32);
    let clip = rounded_mask(w, h, at.0, at.1, size, size, r);
    let s = size / art.width() as f32;
    c.img.draw_pixmap(
        0,
        0,
        art.as_ref(),
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        Transform::from_translate(at.0, at.1).pre_scale(s, s),
        clip.as_ref(),
    );
    true
}

/// A bar's left end and length, on the card.
fn bar_span(bar: Bar) -> (f32, f32) {
    match bar {
        Bar::Seek => (SEEK.0, SEEK.1 - SEEK.0),
        Bar::Volume => VOLUME,
    }
}

/// A bar's length, in pixels.
pub fn bar_px(bar: Bar) -> f32 {
    bar_span(bar).1
}

/// Where along `bar` (0 to 1) the grown window's `x` is, wherever the
/// pointer is: a drag holds the bar even off it.
pub fn bar_at(capsule: Shape, bar: Bar, x: f32) -> f32 {
    let (a, len) = bar_span(bar);
    ((x - card_left(capsule, MEDIA.0) - a) / len).clamp(0., 1.)
}

/// Each player's chip: which, its label, left edge and width. They share
/// the room left of the buttons: too many to fit, the last are left out.
fn chips(c: &mut Canvas, players: &[Player]) -> Vec<(usize, String, f32, f32)> {
    const LEFT: f32 = 18.;
    const GAP: f32 = 6.;
    const PAD: f32 = 18.;
    let room = CHIPS_END - LEFT;
    let gaps = |n: usize| GAP * n.saturating_sub(1) as f32;
    let mut n = players.len();
    while n > 1 && (room - gaps(n)) / (n as f32) < 44. {
        n -= 1;
    }
    let natural: Vec<f32> = players[..n]
        .iter()
        .map(|p| c.width(&p.app, 11) + PAD)
        .collect();
    let share = (room - gaps(n)) / n.max(1) as f32;
    let fits = natural.iter().sum::<f32>() + gaps(n) <= room;
    let mut x = LEFT;
    let mut out = Vec::new();
    for (i, p) in players[..n].iter().enumerate() {
        let label = if fits {
            p.app.clone()
        } else {
            fit(c, &p.app, 11, share - PAD)
        };
        let w = c.width(&label, 11) + PAD;
        out.push((i, label, x, w));
        x += w + GAP;
    }
    out
}

/// From this many players on, names no longer fit: each is a tile.
const TILED: usize = 3;
/// How many tiles fit, a tile's size, and the room between two (less when
/// all of them are there).
const TILES: usize = 5;
const TILE: f32 = 22.;
fn tile_gap(n: usize) -> f32 {
    if n >= TILES {
        3.
    } else {
        6.
    }
}

/// The players' tiles: which players have one, and, when they don't all
/// fit, how many are left out and the next of them (the last tile shows
/// it). The one shown always has a tile.
#[derive(Debug, PartialEq)]
struct Tiles {
    players: Vec<usize>,
    more: Option<(usize, usize)>,
}

fn tiles(players: &[Player], shown: &str) -> Tiles {
    let n = players.len();
    if n <= TILES {
        return Tiles {
            players: (0..n).collect(),
            more: None,
        };
    }
    let on = players.iter().position(|p| p.name == shown).unwrap_or(0);
    let mut out: Vec<usize> = (0..TILES - 1).collect();
    if !out.contains(&on) {
        out[TILES - 2] = on;
    }
    let left: Vec<usize> = (0..n).filter(|i| !out.contains(i)).collect();
    let next = left.iter().find(|i| **i > on).or(left.first()).copied();
    Tiles {
        players: out,
        more: next.map(|i| (left.len(), i)),
    }
}

/// The left edge of tile `i` of `n`.
fn tile_x(i: usize, n: usize) -> f32 {
    18. + i as f32 * (TILE + tile_gap(n))
}

/// The mark of a player making sound: three little bars in the corner of
/// its chip or tile, whose top right is at `(x, y)`.
fn mark(c: &mut Canvas, x: f32, y: f32, ground: Color, t: f32, motion: bool) {
    let (w, h) = (14., 12.);
    let (left, top) = (x - w + 4., y - 6.);
    c.rect(left - 1., top - 1., w + 2., h + 2., 7., faint(0.16));
    c.rect(left, top, w, h, 6., ground);
    for i in 0..3 {
        let k = if motion {
            0.5 + 0.5 * (t * (7. + i as f32) + i as f32 * 1.7).sin()
        } else {
            [0.4, 0.9, 0.6][i]
        };
        let bh = 2. + 4.5 * k;
        let bx = left + 3.5 + i as f32 * 2.75;
        c.rect(bx, top + h / 2. - bh / 2., 1.5, bh, 0.75, rgb(WARM));
    }
}

/// The title's left edge, and the room it and the line under it have.
const TITLE_X: f32 = 18. + COVER.0 + 14.;
const TITLE_ROOM: f32 = MEDIA.0 - TITLE_X - 18. - 2. * SMALL - 8.;
/// The middle of the line under the title.
const BY_Y: f32 = COVER.1 + 46.;

/// The line under the title: who it's by, then the player's name, its left
/// edge and width. The name stays whole while it can (it's a button): a
/// long artist is cut first. No name when the title is already that.
fn byline(c: &mut Canvas, md: &Playing) -> (String, Option<(String, f32, f32)>) {
    // Why Sauron paused it takes the line's place while it does.
    if let Some(held) = &md.held {
        return (fit(c, held, 12, TITLE_ROOM), None);
    }
    if md.app.is_empty() || md.title.is_empty() || md.app == md.title {
        return (fit(c, &md.artist, 12, TITLE_ROOM), None);
    }
    let app = fit(c, &md.app, 12, TITLE_ROOM * 0.6);
    let w = c.width(&app, 12);
    if md.artist.is_empty() || md.artist == md.title {
        return (String::new(), Some((app, TITLE_X, w)));
    }
    const DOT: &str = "  ·  ";
    let dot = c.width(DOT, 12);
    let by = fit(c, &md.artist, 12, TITLE_ROOM - w - dot);
    let x = TITLE_X + c.width(&by, 12) + dot;
    (format!("{by}{DOT}"), Some((app, x, w)))
}

/// What's under `(x, y)` in the grown window, on the open media card (but
/// its tabs). Every part takes more than it shows: the bars 26 pixels
/// tall, the buttons a little round them.
pub fn media_hit(
    fonts: &mut Fonts,
    capsule: Shape,
    md: &Playing,
    players: &[Player],
    x: f32,
    y: f32,
) -> Option<MediaHit> {
    let (lx, ly) = (x - card_left(capsule, MEDIA.0), y);
    let near = |(cx, cy): (f32, f32), r: f32| (lx - cx).abs() < r && (ly - cy).abs() < r;
    if near(CLOSE, SMALL + 2.) {
        return Some(MediaHit::Close);
    }
    if (ly - BY_Y).abs() < 10. {
        let (_, app) = byline(&mut Canvas::new(fonts, 1, 1), md);
        return app
            .filter(|(_, ax, aw)| (ax - 4. ..ax + aw + 4.).contains(&lx))
            .map(|_| MediaHit::App);
    }
    let mid = MEDIA.0 / 2.;
    if near((mid, ROW_Y), BIG + 2.) {
        return Some(MediaHit::Toggle);
    }
    if near((mid - STEP, ROW_Y), SMALL + 2.) {
        return Some(MediaHit::Previous);
    }
    if near((mid + STEP, ROW_Y), SMALL + 2.) {
        return Some(MediaHit::Next);
    }
    let along = |bar: Bar| {
        let (a, len) = bar_span(bar);
        let line = if bar == Bar::Seek { SEEK.2 } else { ROW_Y };
        ((ly - line).abs() < GRAB && (a - 6. ..=a + len + 6.).contains(&lx))
            .then(|| ((lx - a) / len).clamp(0., 1.))
    };
    if let Some(f) = along(Bar::Seek) {
        return Some(MediaHit::Seek(f));
    }
    if (lx - SPEAKER).abs() < 11. && (ly - ROW_Y).abs() < SMALL {
        return Some(MediaHit::Mute);
    }
    if let Some(f) = along(Bar::Volume) {
        return Some(MediaHit::Volume(f));
    }
    if (ly - ROW_Y).abs() < 13. {
        let mut c = Canvas::new(fonts, 1, 1);
        if players.len() >= TILED {
            let t = tiles(players, &md.player);
            let n = t.players.len() + usize::from(t.more.is_some());
            let gap = tile_gap(n) / 2.;
            let at = (0..n).find(|&i| {
                let x = tile_x(i, n);
                (x - gap..x + TILE + gap).contains(&lx)
            })?;
            return Some(match (t.players.get(at), t.more) {
                (Some(&i), _) => MediaHit::Player(i),
                (None, more) => MediaHit::More(more?.1),
            });
        }
        for (i, _, cx, cw) in chips(&mut c, players) {
            if (cx..cx + cw).contains(&lx) {
                return Some(MediaHit::Player(i));
            }
        }
    }
    None
}

/// A small dark label over a bar, its bottom just above the bar's grab
/// area, kept on the card.
fn tip(c: &mut Canvas, x: f32, line: f32, (left, right): (f32, f32), text: &str) {
    let w = c.width(text, 11) + 14.;
    let x = x.clamp(left + w / 2., right - w / 2.);
    let bottom = line - GRAB + 2.;
    c.rect(
        x - w / 2.,
        bottom - 18.,
        w,
        18.,
        7.,
        Color {
            a: 0.75,
            ..Color::BLACK
        },
    );
    c.center(text, x as i32, (bottom - 9.) as i32, 11, Color::WHITE);
}

/// The knob on a bar, with its shadow.
fn knob(c: &mut Canvas, x: f32, y: f32, r: f32) {
    c.circle(
        x,
        y + 1.5,
        r + 1.,
        Color {
            a: 0.3,
            ..Color::BLACK
        },
    );
    c.circle(x, y, r, Color::WHITE);
}

/// A bar's line from `x`, `len` long, filled `frac` of the way: thicker
/// while it's under the pointer or held.
#[allow(clippy::too_many_arguments)]
fn line(
    c: &mut Canvas,
    x: f32,
    y: f32,
    len: f32,
    frac: f32,
    thick: bool,
    back: Color,
    fill: Color,
) {
    let h = if thick { 7. } else { 5. };
    c.rect(x, y - h / 2., len, h, h / 2., back);
    if frac > 0. {
        c.rect(x, y - h / 2., (len * frac).max(h), h, h / 2., fill);
    }
}

/// Previous: a bar and a triangle pointing left, `s` times its size.
pub(super) fn previous_glyph(c: &mut Canvas, x: f32, y: f32, s: f32, ink: Color) {
    c.rect(x - 7. * s, y - 6. * s, 2.6 * s, 12. * s, 1.2 * s, ink);
    c.poly_masked(
        &[
            (x + 7. * s, y - 6.5 * s),
            (x + 7. * s, y + 6.5 * s),
            (x - 4. * s, y),
        ],
        ink,
        None,
    );
}

/// Next: the same, pointing right.
pub(super) fn next_glyph(c: &mut Canvas, x: f32, y: f32, s: f32, ink: Color) {
    c.rect(x + 4.4 * s, y - 6. * s, 2.6 * s, 12. * s, 1.2 * s, ink);
    c.poly_masked(
        &[
            (x - 7. * s, y - 6.5 * s),
            (x - 7. * s, y + 6.5 * s),
            (x + 4. * s, y),
        ],
        ink,
        None,
    );
}

/// Pause while playing, else play.
pub(super) fn toggle_glyph(c: &mut Canvas, x: f32, y: f32, s: f32, playing: bool, ink: Color) {
    if playing {
        c.rect(x - 6. * s, y - 7.5 * s, 4.4 * s, 15. * s, 1.4 * s, ink);
        c.rect(x + 1.6 * s, y - 7.5 * s, 4.4 * s, 15. * s, 1.4 * s, ink);
    } else {
        c.poly_masked(
            &[
                (x - 4.5 * s, y - 8. * s),
                (x - 4.5 * s, y + 8. * s),
                (x + 8.5 * s, y),
            ],
            ink,
            None,
        );
    }
}

/// A speaker, its waves showing how loud: a × at 0, one wave below half,
/// two above.
pub(super) fn speaker(c: &mut Canvas, x: f32, y: f32, volume: f32, ink: Color) {
    let x = x - 3.;
    c.rect(x - 5., y - 2.6, 3.4, 5.2, 0.8, ink);
    c.poly_masked(
        &[
            (x - 2.2, y - 2.6),
            (x + 2.6, y - 6.2),
            (x + 2.6, y + 6.2),
            (x - 2.2, y + 2.6),
        ],
        ink,
        None,
    );
    if volume <= 0. {
        cross(c, x + 7.5, y, 2.6, ink);
        return;
    }
    let wave = |c: &mut Canvas, r: f32| {
        let pts: Vec<(f32, f32)> = (0..=8)
            .map(|i| {
                let a = -0.9 + 1.8 * i as f32 / 8.;
                (x + 2. + r * a.cos(), y + r * a.sin())
            })
            .collect();
        c.outline(&pts, 1.5, ink);
    };
    wave(c, 4.5);
    if volume >= 0.5 {
        wave(c, 8.);
    }
}

/// A song's title, then who it's by and its player's name, on the card
/// whose page starts at `(ox, oy)`. That name lights up, underlined, when
/// it's `hot`: it opens its app.
fn song_name(
    c: &mut Canvas,
    k: &Colors,
    md: &Playing,
    (ox, oy): (f32, f32),
    grey: Color,
    hot: bool,
) {
    let text_x = ox + TITLE_X;
    let title = if md.title.is_empty() {
        md.app.as_str()
    } else {
        md.title.as_str()
    };
    c.bold = true;
    let title = fit(c, title, 15, TITLE_ROOM);
    let y = oy + COVER.1 + 24.;
    c.text(&title, text_x as i32, y as i32, 15, k.text);
    c.bold = false;
    let (by, app) = byline(c, md);
    let by_y = (oy + BY_Y) as i32;
    let ink = match (&md.held, k.dark) {
        (None, _) => grey,
        (_, true) => rgb(WARM),
        // Deeper than the accent alone, which the light would wash out.
        _ => mix(k.accent, k.text, 0.5),
    };
    c.text(&by, text_x as i32, by_y, 12, ink);
    if let Some((app, x, w)) = app {
        let ink = if hot { k.text } else { grey };
        c.text(&app, (ox + x) as i32, by_y, 12, ink);
        if hot {
            c.rect(ox + x, oy + BY_Y + 8., w, 1., 0.5, ink);
        }
    }
}

/// The light behind the card whose page starts at `(ox, oy)`: `card` is the
/// whole card once open, `shape` how it is now, `a` how much it's there.
#[allow(clippy::too_many_arguments)]
pub(super) fn media_light(
    out: &mut Pixmap,
    fonts: &mut Fonts,
    k: &Colors,
    shine: &Shine,
    (ox, oy): (f32, f32),
    card: (f32, f32, f32, f32),
    shape: (f32, f32, f32, f32, f32),
    a: f32,
    mask: Option<&Mask>,
) {
    let half = COVER.0 / 2.;
    let at = CardPlace {
        card,
        shape,
        cover: (ox + 18. + half, oy + COVER.1 + half),
        buttons: oy + ROW_Y,
    };
    card_light(out, fonts, k, shine, &at, a, mask);
}

/// How far from the card's middle its back and next buttons are, in half
/// widths of it.
pub const BUTTONS: f32 = STEP / (MEDIA.0 / 2.);

/// The media card's rows: the tabs; the cover with the title and who's
/// playing it (a new song's melt in as the last one's go), and the close
/// button;
/// the seek bar; and the players, the buttons and the volume. Each rises in
/// after the one before.
#[allow(clippy::too_many_arguments)]
pub(super) fn media_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    md: &Playing,
    cards: &Cards,
    tabs: &Tabs,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&Mask>,
) {
    let (motion, t) = (tabs.motion, tabs.t);
    let ui = &cards.media;
    let centre = (ox + MEDIA.0 / 2., oy + MEDIA.1 / 2.);
    let row = |i: usize| island.row(Mode::Media, i, now, motion);
    let hover = cards.media_hover;
    let dim = Color { a: 0.35, ..k.text };
    let shine = cards.shine;
    let grey = over_card_light(k.secondary, k, shine);
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        let (tx, ty) = tabs_at(Mode::Media);
        draw_tabs(c, k, tabs, Mode::Media, (ox + tx, oy + ty), grey);
    });
    put(out, g, (row(1), 0.), centre, mask, &mut |c| {
        let (size, top) = COVER;
        let (cx, cy) = (ox + 18., oy + top);
        // A new song's cover and name come out of the blur as the old ones
        // melt away.
        let by = Melts {
            far: 18.,
            goes: 9.,
            comes: 13.5,
        };
        let place = (cx, cy, size, size + 4.);
        melting(
            c,
            place,
            &shine.cover.by_ref(),
            &md,
            &by,
            1.,
            &mut |c, md| {
                let shade = Color {
                    a: 0.25,
                    ..Color::BLACK
                };
                c.rect(cx, cy + 4., size, size, 14., shade);
                if !cover(c, md, (cx, cy), size, 14.) {
                    let tone = rgb(md.tone);
                    c.rect(cx, cy, size, size, 14., mix(k.chip, tone, 0.3));
                    bars(c, cx + size / 2., cy + size / 2., size * 0.8, md, t, motion);
                }
            },
        );
        let by = Melts {
            far: 12.,
            goes: 6.,
            comes: 9.,
        };
        let place = (ox + TITLE_X, oy + top + 12., TITLE_ROOM, 46.);
        melting(
            c,
            place,
            &shine.name.by_ref(),
            &md,
            &by,
            1.,
            &mut |c, song| {
                // The one going takes no pointer.
                let hot = hover == Some(MediaHit::App) && std::ptr::eq(*song, md);
                song_name(c, k, song, (ox, oy), grey, hot);
            },
        );
        let (x, y) = (ox + CLOSE.0, oy + CLOSE.1);
        let lit = hover == Some(MediaHit::Close);
        if lit {
            c.circle(x, y, SMALL, veil(k, 0.16));
        }
        cross(c, x, y, 4.5, if lit { k.text } else { grey });
    });
    let at = ui.position.unwrap_or_else(|| md.position(now));
    put(out, g, (row(2), 0.), centre, mask, &mut |c| {
        let (a, b, line_y) = SEEK;
        let y = oy + line_y;
        let held = ui.grab == Some(Bar::Seek);
        let label = if held { k.text } else { grey };
        c.text(&clock_time(at), (ox + 18.) as i32, y as i32, 11, label);
        let len = b - a;
        let Some(length) = md.length else {
            // Nothing to measure: the bar, empty and faint.
            c.rect(ox + a, y - 2.5, len, 5., 2.5, veil(k, 0.06));
            return;
        };
        let left = format!("-{}", clock_time(length.saturating_sub(at)));
        let lw = c.width(&left, 11);
        c.text(&left, (ox + MEDIA.0 - 18. - lw) as i32, y as i32, 11, label);
        let frac = (at.as_secs_f32() / length.as_secs_f32().max(0.001)).clamp(0., 1.);
        let can = md.can_seek;
        let under = match hover {
            Some(MediaHit::Seek(f)) if can && !held => Some(f),
            _ => None,
        };
        let back = veil(k, if can { 0.12 } else { 0.07 });
        let fill = if can { k.text } else { dim };
        line(c, ox + a, y, len, frac, under.is_some() || held, back, fill);
        let span = (ox + 4., ox + MEDIA.0 - 4.);
        if let Some(f) = under {
            // Where a click would go, and its time.
            let gx = ox + a + len * f;
            c.rect(gx - 1., y - 5.5, 2., 11., 1., veil(k, 0.45));
            knob(c, ox + a + len * frac, y, 7.);
            tip(c, gx, y, span, &clock_time(length.mul_f32(f)));
        }
        if held {
            let kx = ox + a + len * frac;
            knob(c, kx, y, 8.4);
            tip(c, kx, y, span, &clock_time(at));
        }
    });
    put(out, g, (row(3), 0.), centre, mask, &mut |c| {
        let (mid, y) = (ox + MEDIA.0 / 2., oy + ROW_Y);
        let lit = |h: MediaHit| hover == Some(h);
        // The players, on the left: the one shown lit, a mark on each that
        // makes a sound. A few have their names; more are tiles.
        let ground = mix(k.chip, WHITE_WARM, 0.08);
        let tiled = cards.players.len() >= TILED;
        if tiled {
            let shown = tiles(cards.players, &md.player);
            let n = shown.players.len() + usize::from(shown.more.is_some());
            let top = y - TILE / 2.;
            for (at, &i) in shown.players.iter().enumerate() {
                let p = &cards.players[i];
                let (x, on) = (ox + tile_x(at, n), p.name == md.player);
                let hot = lit(MediaHit::Player(i));
                if on {
                    c.ring(x - 2.5, top - 2.5, TILE + 5., TILE + 5., 9., 1.5, k.text);
                }
                let tone = Color {
                    a: if on || hot { 1. } else { 0.6 },
                    ..rgb(p.tone)
                };
                c.rect(x, top, TILE, TILE, 7., tone);
                let letter = p.app.chars().find(|c| c.is_alphanumeric());
                let letter = letter.map_or("?".into(), |l| l.to_uppercase().to_string());
                c.bold = true;
                c.center(&letter, (x + TILE / 2.) as i32, y as i32, 11, Color::WHITE);
                c.bold = false;
                if p.playing {
                    mark(c, x + TILE, top, ground, t, motion);
                }
            }
            if let Some((left, next)) = shown.more {
                let x = ox + tile_x(n - 1, n);
                let hot = lit(MediaHit::More(next));
                c.rect(x, top, TILE, TILE, 7., veil(k, if hot { 0.2 } else { 0.1 }));
                let ink = if hot { k.text } else { grey };
                let more = format!("+{left}");
                c.center(&more, (x + TILE / 2.) as i32, y as i32, 10, ink);
            }
            // The name of the one under the pointer.
            let named = match hover {
                Some(MediaHit::Player(i)) => {
                    shown.players.iter().position(|p| *p == i).zip(Some(i))
                }
                Some(MediaHit::More(i)) => Some((n - 1, i)),
                _ => None,
            };
            if let Some((at, p)) = named.and_then(|(at, i)| Some((at, cards.players.get(i)?))) {
                let name = fit(c, &p.app, 11, 150.);
                let span = (ox + 8., ox + MEDIA.0 - 8.);
                tip(c, ox + tile_x(at, n) + TILE / 2., y - 5., span, &name);
            }
        }
        let named: &[Player] = if tiled { &[] } else { cards.players };
        for (i, label, x, w) in chips(c, named) {
            let on = cards.players[i].name == md.player;
            let hot = lit(MediaHit::Player(i));
            let much = match (on, hot) {
                (true, true) => 0.24,
                (true, false) => 0.16,
                (false, true) => 0.12,
                _ => 0.07,
            };
            c.rect(ox + x, y - 11., w, 22., 11., veil(k, much));
            let ink = if on || hot { k.text } else { k.secondary };
            c.center(&label, (ox + x + w / 2.) as i32, y as i32, 11, ink);
            if cards.players[i].playing {
                mark(c, ox + x + w, y - 11., ground, t, motion);
            }
        }
        // The buttons, in the middle.
        let prev = if md.can_prev { k.text } else { dim };
        let next = if md.can_next { k.text } else { dim };
        let toggle = if md.can_toggle { k.text } else { dim };
        if lit(MediaHit::Previous) && md.can_prev {
            c.circle(mid - STEP, y, SMALL, veil(k, 0.16));
        }
        if lit(MediaHit::Next) && md.can_next {
            c.circle(mid + STEP, y, SMALL, veil(k, 0.16));
        }
        let hot = lit(MediaHit::Toggle) && md.can_toggle;
        c.circle(mid, y, BIG, veil(k, if hot { 0.22 } else { 0.12 }));
        previous_glyph(c, mid - STEP, y, 1., prev);
        next_glyph(c, mid + STEP, y, 1., next);
        toggle_glyph(c, mid, y, 1.1, md.playing, toggle);
        // The volume, on the right: the speaker (mute) and the slider.
        let sx = ox + SPEAKER;
        let (vx, vw) = (ox + VOLUME.0, VOLUME.1);
        let Some(v) = ui.volume else {
            // A player that keeps its volume to itself: greyed.
            speaker(c, sx, y, 0.6, dim);
            c.rect(vx, y - 2.5, vw, 5., 2.5, veil(k, 0.06));
            return;
        };
        if lit(MediaHit::Mute) {
            c.circle(sx, y, 12., veil(k, 0.16));
        }
        let ink = if lit(MediaHit::Mute) {
            k.text
        } else {
            k.secondary
        };
        speaker(c, sx, y, v, ink);
        let held = ui.grab == Some(Bar::Volume);
        let under = match hover {
            Some(MediaHit::Volume(f)) if !held => Some(f),
            _ => None,
        };
        let warm = rgb(WARM);
        let thick = under.is_some() || held;
        line(c, vx, y, vw, v, thick, veil(k, 0.12), warm);
        let span = (ox + 4., ox + MEDIA.0 - 4.);
        let percent = |f: f32| format!("{}%", (f * 100.).round() as u32);
        if under.is_some() || held || ui.level {
            knob(c, vx + vw * v, y, if held { 8.4 } else { 7. });
        }
        match under {
            Some(f) if !ui.level => tip(c, vx + vw * f, y, span, &percent(f)),
            _ if held || ui.level => tip(c, vx + vw * v, y, span, &percent(v)),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn players() -> [Player; 2] {
        [
            Player {
                name: "a".into(),
                app: "Spotify".into(),
                playing: true,
                tone: [1, 2, 3],
            },
            Player {
                name: "b".into(),
                app: "Firefox".into(),
                playing: false,
                tone: [1, 2, 3],
            },
        ]
    }

    #[test]
    fn the_media_card_s_buttons_bars_and_players_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let mut fonts = Fonts::new();
        let players = players();
        let md = Playing::example(Instant::now());
        let mut hit = |x, y| media_hit(&mut fonts, capsule, &md, &players, x, y);
        let left = card_left(capsule, MEDIA.0);
        let mid = left + MEDIA.0 / 2.;
        assert_eq!(hit(mid, ROW_Y), Some(MediaHit::Toggle));
        assert_eq!(hit(mid - STEP, ROW_Y + 5.), Some(MediaHit::Previous));
        assert_eq!(hit(mid + STEP, ROW_Y - 5.), Some(MediaHit::Next));
        assert_eq!(hit(left + CLOSE.0, CLOSE.1), Some(MediaHit::Close));
        // The seek bar, 26 pixels tall: its middle, its edges, its ends.
        let (a, b, y) = SEEK;
        assert_eq!(hit(left + (a + b) / 2., y), Some(MediaHit::Seek(0.5)));
        assert_eq!(hit(left + a, y - 12.), Some(MediaHit::Seek(0.)));
        assert_eq!(hit(left + b + 4., y + 12.), Some(MediaHit::Seek(1.)));
        assert_eq!(hit(left + (a + b) / 2., y - 14.), None);
        assert_eq!(hit(left + a - 30., y), None, "the time isn't the bar");
        assert_eq!(hit(mid, 92.), None, "the title takes no click");
        // The volume, and its speaker.
        let (vx, vw) = VOLUME;
        assert_eq!(
            hit(left + vx + vw / 2., ROW_Y + 12.),
            Some(MediaHit::Volume(0.5))
        );
        assert_eq!(hit(left + vx + vw + 5., ROW_Y), Some(MediaHit::Volume(1.)));
        assert_eq!(hit(left + SPEAKER, ROW_Y), Some(MediaHit::Mute));
        // Nothing on the row overlaps: the next button, then the speaker.
        assert_eq!(
            hit(left + MEDIA.0 / 2. + STEP + SMALL + 1., ROW_Y),
            Some(MediaHit::Next)
        );
        assert!(MEDIA.0 / 2. + STEP + SMALL + 2. <= SPEAKER - 11.);
        assert!(SPEAKER + 11. <= vx - 4.);
        assert!(vw >= 100., "a slider worth dragging ({vw})");
        let laid = chips(&mut Canvas::new(&mut Fonts::new(), 1, 1), &players);
        assert_eq!(laid.len(), 2);
        let (_, _, x, w) = &laid[1];
        let mut fonts = Fonts::new();
        assert_eq!(
            media_hit(&mut fonts, capsule, &md, &players, left + x + w / 2., ROW_Y),
            Some(MediaHit::Player(1))
        );
        assert!(x + w <= CHIPS_END, "chips stop short of the buttons");
        // Four players: a tile each, all on the card.
        let four: Vec<Player> = (0..7)
            .map(|i| Player {
                name: format!("p{i}"),
                ..players[0].clone()
            })
            .collect();
        let mut fonts = Fonts::new();
        let mut hit = |n: usize, at: usize, of: usize| {
            let x = left + tile_x(at, of) + TILE / 2.;
            media_hit(&mut fonts, capsule, &md, &four[..n], x, ROW_Y)
        };
        for i in 0..4 {
            assert_eq!(hit(4, i, 4), Some(MediaHit::Player(i)));
        }
        assert_eq!(hit(5, 4, 5), Some(MediaHit::Player(4)));
        assert_eq!(hit(7, 4, 5), Some(MediaHit::More(4)));
        assert!(tile_x(4, 5) + TILE <= CHIPS_END);
        // The last tile steps through all those left out, and round again;
        // the one shown always has a tile.
        assert_eq!(
            tiles(&four, "p5"),
            Tiles {
                players: vec![0, 1, 2, 5],
                more: Some((3, 6))
            }
        );
        let mut on = 0;
        let mut met = Vec::new();
        for _ in 0..8 {
            on = tiles(&four, &format!("p{on}")).more.unwrap().1;
            met.push(on);
        }
        assert_eq!(met, [4, 5, 6, 3, 4, 5, 6, 3]);
        // Many players: as many as fit, each still readable.
        let many: Vec<Player> = (0..6)
            .map(|i| Player {
                name: format!("p{i}"),
                app: "Some long player name".into(),
                ..players[0].clone()
            })
            .collect();
        let laid = chips(&mut Canvas::new(&mut Fonts::new(), 1, 1), &many);
        assert!(!laid.is_empty() && laid.len() < 6);
        let (_, _, x, w) = laid.last().unwrap();
        assert!(x + w <= CHIPS_END + 0.5);
    }

    #[test]
    fn the_player_s_name_under_the_title_is_a_button() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let mut fonts = Fonts::new();
        let left = card_left(capsule, MEDIA.0);
        let mut md = Playing::example(Instant::now());
        let name = |fonts: &mut Fonts, md: &Playing| byline(&mut Canvas::new(fonts, 1, 1), md);
        let (by, app) = name(&mut fonts, &md);
        let (app, x, w) = app.unwrap();
        assert!(by.starts_with("Lumen Drive") && app == "Spotify");
        let mut hit =
            |md: &Playing, x: f32| media_hit(&mut fonts, capsule, md, &players(), left + x, BY_Y);
        assert_eq!(hit(&md, x + w / 2.), Some(MediaHit::App));
        assert_eq!(hit(&md, TITLE_X + 10.), None, "the artist isn't one");
        assert_eq!(hit(&md, x + w + 20.), None);
        // A long artist is cut, never the name: it stays on the card, clear
        // of the close button.
        md.artist = "A very long artist's name ".repeat(6);
        let (by, long) = name(&mut Fonts::new(), &md);
        let (app, x, w) = long.unwrap();
        assert!(by.contains('…') && app == "Spotify");
        assert!(x + w <= TITLE_X + TITLE_ROOM + 1., "{x} {w}");
        // No artist: the name alone, at the title's edge.
        md.artist.clear();
        let (by, alone) = name(&mut Fonts::new(), &md);
        assert!(by.is_empty() && alone.unwrap().1 == TITLE_X);
        // Paused by Sauron: it says why there, and that takes no click.
        md.held = Some("Paused for your call".into());
        assert_eq!(
            name(&mut Fonts::new(), &md),
            ("Paused for your call".into(), None)
        );
        md.held = None;
        // No title: the name is up there already.
        md.title.clear();
        assert!(name(&mut Fonts::new(), &md).1.is_none());
    }

    #[test]
    fn a_held_bar_follows_the_pointer_anywhere() {
        let capsule = Shape {
            x: 40.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let left = card_left(capsule, MEDIA.0);
        let (a, b, _) = SEEK;
        assert_eq!(bar_at(capsule, Bar::Seek, left + (a + b) / 2.), 0.5);
        assert_eq!(bar_at(capsule, Bar::Seek, -500.), 0., "off the card");
        assert_eq!(bar_at(capsule, Bar::Seek, 5000.), 1.);
        let (vx, vw) = VOLUME;
        assert_eq!(bar_at(capsule, Bar::Volume, left + vx + vw / 4.), 0.25);
        assert_eq!(bar_px(Bar::Seek), b - a);
    }

    #[test]
    fn the_card_draws_held_hovered_and_greyed() {
        // Drawn every way without a fault: held, hovered, a player without
        // volume or seeking, nothing playing yet.
        use super::super::tabs::Tabs;
        let now = Instant::now();
        let mut fonts = Fonts::new();
        let k = Colors::new(sauron::config::ThemeMode::Dark);
        let mut island = Island::new(now);
        island.set_mode(Mode::Media, Shape::default(), now);
        let players = players();
        let mut md = Playing::example(now);
        for (ui, hover) in [
            (
                MediaUi {
                    grab: Some(Bar::Seek),
                    position: Some(Duration::from_secs(10)),
                    volume: Some(0.),
                    ..MediaUi::default()
                },
                None,
            ),
            (
                MediaUi {
                    grab: Some(Bar::Volume),
                    volume: Some(1.),
                    level: true,
                    ..MediaUi::default()
                },
                Some(MediaHit::Seek(0.3)),
            ),
            (MediaUi::default(), Some(MediaHit::Volume(0.3))),
        ] {
            let cards = Cards {
                tab_hover: None,
                players: &players,
                media_hover: hover,
                media: ui,
                shine: &Shine::still(&md),
                focus_hover: None,
                ask: None,
                ask_hover: None,
                sparks: Default::default(),
            };
            let tabs = Tabs {
                media: Some(&md),
                focus: false,
                hover: None,
                glide: (Mode::Media, 1.),
                t: 0.,
                motion: false,
            };
            let mut out = Pixmap::new(680, 440).unwrap();
            let mut g = Canvas::new(&mut fonts, 1, 1);
            media_rows(
                &mut out,
                &mut g,
                &k,
                &md,
                &cards,
                &tabs,
                &island,
                (100., 0.),
                now,
                None,
            );
            assert!(out.data().iter().any(|b| *b != 0));
            md.length = None;
            md.can_seek = false;
            md.volume = None;
        }
    }
}
