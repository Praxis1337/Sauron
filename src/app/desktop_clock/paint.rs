//! Software drawing shared by the clock's small ARGB windows.
use super::island::{
    Alert, Island, Mode, Shape, BUBBLE_GAP, GROWN_W, LIST_W, MEDIA, NOTICE, PEEK_H, PEEK_MOST,
};
use super::media::{clock_time, Player, Playing};
use super::model::*;
use super::notify::{Group, Notice};
use crate::{
    icons::{self, Icon},
    theme::{self, mix, Colors},
};
use chrono::{Datelike, NaiveDate};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use iced::Color;
use sauron::{
    config::{ThemeMode, TimerShows},
    logtime::{format_hm, DayStatus, WEEKDAY_NAMES},
};
use std::{f32::consts::TAU, time::Instant};
use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    ui: &'static str,
    serif: &'static str,
    /// Each notification's words in lines, by its key: its first lines,
    /// and all of them.
    wraps: std::collections::HashMap<u64, (Vec<String>, Vec<String>)>,
}
impl Fonts {
    pub fn new() -> Self {
        let mut system = FontSystem::new();
        system.db_mut().load_font_data(icons::FONT_BYTES.to_vec());
        let serif = match theme::serif_font().family {
            iced::font::Family::Name(name) => name,
            _ => "Liberation Serif",
        };
        Self {
            system,
            cache: SwashCache::new(),
            ui: theme::choose_fonts(),
            serif,
            wraps: std::collections::HashMap::new(),
        }
    }
}
fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(tiny_skia::Color::from_rgba(c.r, c.g, c.b, c.a).unwrap());
    p
}
struct Canvas<'a> {
    img: Pixmap,
    fonts: &'a mut Fonts,
    /// Text is set bold while this is on.
    bold: bool,
}
impl<'a> Canvas<'a> {
    fn new(fonts: &'a mut Fonts, w: i32, h: i32) -> Self {
        Self {
            img: Pixmap::new(w as u32, h as u32).unwrap(),
            fonts,
            bold: false,
        }
    }
    fn circle(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.rect(cx - r, cy - r, 2. * r, 2. * r, r, color)
    }
    /// A ring's arc round `(cx, cy)`, from the top clockwise, `fraction`
    /// of the way round.
    fn round_arc(&mut self, cx: f32, cy: f32, r: f32, fraction: f32, width: f32, color: Color) {
        if fraction <= 0. {
            return;
        }
        let n = (64. * fraction).ceil().max(2.) as usize;
        let pts: Vec<_> = (0..=n)
            .map(|i| {
                let a = i as f32 / n as f32 * TAU * fraction;
                (cx + r * a.sin(), cy - r * a.cos())
            })
            .collect();
        self.outline(&pts, width, color)
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
        if let Some(path) = round_path(x, y, w, h, r) {
            self.img.fill_path(
                &path,
                &paint(color),
                FillRule::Winding,
                Transform::identity(),
                None,
            )
        }
    }
    /// A rounded rectangle's edge, drawn just inside it.
    #[allow(clippy::too_many_arguments)]
    fn ring(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, color: Color) {
        let i = width / 2.;
        if let Some(path) = round_path(x + i, y + i, w - width, h - width, r - i) {
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            self.img
                .stroke_path(&path, &paint(color), &stroke, Transform::identity(), None)
        }
    }
    fn outline(&mut self, pts: &[(f32, f32)], size: f32, color: Color) {
        let mut path = PathBuilder::new();
        path.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            path.line_to(x, y)
        }
        let stroke = Stroke {
            width: size,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        if let Some(line) = path.finish() {
            self.img
                .stroke_path(&line, &paint(color), &stroke, Transform::identity(), None)
        }
    }
    fn poly_masked(&mut self, pts: &[(f32, f32)], color: Color, mask: Option<&tiny_skia::Mask>) {
        let mut path = PathBuilder::new();
        path.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            path.line_to(x, y)
        }
        path.close();
        if let Some(shape) = path.finish() {
            self.img.fill_path(
                &shape,
                &paint(color),
                FillRule::Winding,
                Transform::identity(),
                mask,
            )
        }
    }
    fn text(&mut self, s: &str, x: i32, y: i32, px: u8, color: Color) {
        self.label(s, x, y, px, color, false)
    }
    fn center(&mut self, s: &str, x: i32, y: i32, px: u8, color: Color) {
        self.label(s, x, y, px, color, true)
    }
    fn icon(&mut self, i: Icon, x: i32, y: i32, px: u8, color: Color) {
        self.center(&i.glyph().to_string(), x, y, px, color);
    }
    /// How wide a label is, in pixels.
    fn width(&mut self, s: &str, px: u8) -> f32 {
        let (mut buf, _) = self.shape(s, px);
        let b = buf.borrow_with(&mut self.fonts.system);
        b.layout_runs().next().map_or(0., |run| run.line_w)
    }
    fn shape(&mut self, s: &str, px: u8) -> (Buffer, f32) {
        let size = px as f32;
        let family = if s.starts_with(|ch: char| ('\u{e000}'..='\u{f8ff}').contains(&ch)) {
            "tabler-icons"
        } else if px >= 22 {
            self.fonts.serif
        } else {
            self.fonts.ui
        };
        let weight = if self.bold || matches!(px, 11 | 15 | 17) {
            Weight::BOLD
        } else {
            Weight::NORMAL
        };
        let height = (size * 1.4).ceil();
        let mut buf = Buffer::new(&mut self.fonts.system, Metrics::new(size, height));
        let mut b = buf.borrow_with(&mut self.fonts.system);
        b.set_text(
            s,
            &Attrs::new().family(Family::Name(family)).weight(weight),
            Shaping::Advanced,
            None,
        );
        b.shape_until_scroll(true);
        (buf, height)
    }
    // All text is vertically centered. The two display sizes use Sauron's serif face.
    fn label(&mut self, s: &str, x: i32, y: i32, px: u8, c: Color, center: bool) {
        let (mut buf, height) = self.shape(s, px);
        let mut b = buf.borrow_with(&mut self.fonts.system);
        let width = b.layout_runs().next().map_or(0., |run| run.line_w);
        let left = if center {
            x - (width / 2.).round() as i32
        } else {
            x
        };
        let top = y - height as i32 / 2;
        let w = self.img.width() as i32;
        let h = self.img.height() as i32;
        let data = self.img.data_mut();
        let color = cosmic_text::Color::rgb(
            (255. * c.r).round() as u8,
            (255. * c.g).round() as u8,
            (255. * c.b).round() as u8,
        );
        b.draw(&mut self.fonts.cache, color, |dx, dy, _, _, ink| {
            let (x, y) = (left + dx, top + dy);
            if x < 0 || y < 0 || x >= w || y >= h {
                return;
            }
            let offset = ((y * w + x) * 4) as usize;
            let a = ink.a() as u32;
            for (channel, value) in
                data[offset..offset + 4]
                    .iter_mut()
                    .zip([ink.r(), ink.g(), ink.b(), 255])
            {
                *channel = ((value as u32 * a + *channel as u32 * (255 - a) + 127) / 255) as u8
            }
        });
    }
}
fn palette(m: &Clock) -> Colors {
    Colors::new(if m.frame.light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    })
}
/// Today's share of what the weekly goal still needs, when it's shown.
fn need(m: &Clock, t: &Totals) -> Option<u64> {
    let p = m.frame.prefs;
    p.show_need
        .then(|| {
            t.week
                .today_need(m.frame.weekly_goal_secs(), p.need_weekdays)
        })
        .flatten()
}
/// A rounded rectangle with circular corners.
fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    let k = r * 0.4477;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

/// A rounded-rectangle mask, to keep drawing inside a shape.
fn rounded_mask(
    w: i32,
    h: i32,
    x: f32,
    y: f32,
    rw: f32,
    rh: f32,
    r: f32,
) -> Option<tiny_skia::Mask> {
    let mut mask = tiny_skia::Mask::new(w as u32, h as u32)?;
    mask.fill_path(
        &round_path(x, y, rw, rh, r)?,
        FillRule::Winding,
        true,
        Transform::identity(),
    );
    Some(mask)
}

/// Lay `layer` over `img` at this opacity, kept inside `mask`.
fn lay(img: &mut Pixmap, layer: &Pixmap, opacity: f32, mask: Option<&tiny_skia::Mask>) {
    if opacity <= 0. {
        return;
    }
    let paint = tiny_skia::PixmapPaint {
        opacity: opacity.min(1.),
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    img.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), mask);
}

/// Lay `layer` in as it arrives (`t` from 0 to 1): it fades in out of a
/// blur, grows from 94% around `(cx, cy)` and rises by `rise` pixels.
#[allow(clippy::too_many_arguments)]
fn lay_soft(
    img: &mut Pixmap,
    layer: &Pixmap,
    t: f32,
    (cx, cy): (f32, f32),
    rise: f32,
    grow: bool,
    mask: Option<&tiny_skia::Mask>,
) {
    if t <= 0. {
        return;
    }
    if t >= 1. {
        return lay(img, layer, 1., mask);
    }
    let s = super::island::spring(t);
    let scale = if grow { 0.94 + 0.06 * s } else { 1. };
    let place = Transform::from_translate(cx, cy + rise * (1. - s))
        .pre_scale(scale, scale)
        .pre_translate(-cx, -cy);
    let quality = tiny_skia::FilterQuality::Bilinear;
    // The blurred copy: a quarter-size picture drawn back at full size.
    let (w, h) = ((layer.width() / 4).max(1), (layer.height() / 4).max(1));
    if let Some(mut small) = Pixmap::new(w, h) {
        small.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &tiny_skia::PixmapPaint {
                quality,
                ..Default::default()
            },
            Transform::from_scale(0.25, 0.25),
            None,
        );
        img.draw_pixmap(
            0,
            0,
            small.as_ref(),
            &tiny_skia::PixmapPaint {
                opacity: (t * (1. - t) * 1.8).min(1.),
                quality,
                ..Default::default()
            },
            place.pre_scale(
                layer.width() as f32 / w as f32,
                layer.height() as f32 / h as f32,
            ),
            mask,
        );
    }
    img.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &tiny_skia::PixmapPaint {
            opacity: t * t,
            quality,
            ..Default::default()
        },
        place,
        mask,
    );
}

/// A small blurred picture of the screen, stretched over `w × h` and kept
/// inside a shape: the frosted glass behind the island and the panel.
fn frost(
    backdrop: &Pixmap,
    w: i32,
    h: i32,
    mask: Option<&tiny_skia::Mask>,
    opacity: f32,
) -> Pixmap {
    let mut out = Pixmap::new(w as u32, h as u32).unwrap();
    let paint = tiny_skia::PixmapPaint {
        opacity,
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    out.draw_pixmap(
        0,
        0,
        backdrop.as_ref(),
        &paint,
        Transform::from_scale(
            w as f32 / backdrop.width() as f32,
            h as f32 / backdrop.height() as f32,
        ),
        mask,
    );
    out
}

/// Light on glass: a soft white fading down the top of the shape, and its
/// top edge brighter than the rest, both at `amount` (0 to 1).
#[allow(clippy::too_many_arguments)]
fn sheen(img: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, amount: f32) {
    use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};
    if amount <= 0. {
        return;
    }
    let white =
        |a: f32| tiny_skia::Color::from_rgba(1., 1., 1., (a * amount).clamp(0., 1.)).unwrap();
    let fade = |a: f32, depth: f32| {
        LinearGradient::new(
            Point::from_xy(0., y),
            Point::from_xy(0., y + depth),
            vec![
                GradientStop::new(0., white(a)),
                GradientStop::new(1., white(0.)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
    };
    let paint = |shader| Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    if let (Some(path), Some(shader)) = (round_path(x, y, w, h, r), fade(0.075, h * 0.45)) {
        img.fill_path(
            &path,
            &paint(shader),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let i = 0.5;
    if let (Some(path), Some(shader)) = (
        round_path(x + i, y + i, w - 1., h - 1., r - i),
        fade(0.2, r.max(12.) + 10.),
    ) {
        let stroke = Stroke {
            width: 1.,
            ..Default::default()
        };
        img.stroke_path(&path, &paint(shader), &stroke, Transform::identity(), None);
    }
}

/// The island's colours. On the top bar, which is dark whatever the theme,
/// it's always dark, like the bar.
fn island_palette(m: &Clock, docked: bool) -> Colors {
    if docked {
        Colors::new(ThemeMode::Dark)
    } else {
        palette(m)
    }
}

/// The island's glass and its hairline edge.
fn glass(k: &Colors) -> (Color, Color) {
    if k.dark {
        (
            Color::from_rgb8(31, 27, 25),
            Color {
                a: 0.13,
                ..Color::WHITE
            },
        )
    } else {
        (
            Color::from_rgb8(249, 246, 242),
            Color {
                a: 0.1,
                ..Color::BLACK
            },
        )
    }
}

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
    let (w, h) = (9.5, 15.);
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
    let mut path = PathBuilder::new();
    path.move_to(pts[0].0, pts[0].1);
    for &(px, py) in &pts[1..] {
        path.line_to(px, py)
    }
    path.close();
    if let Some(shape) = path.finish() {
        g.img.fill_path(
            &shape,
            &paint(tone),
            FillRule::Winding,
            Transform::identity(),
            mask.as_ref(),
        )
    }
    g.ring(x, top, w, h, 3.8, 1.4, edge);
}

/// Everything the island says, worked out once a frame.
pub struct Look {
    pub tone: Color,
    pub alert: Option<Alert>,
    /// The desktop's own date and time, drawn where it shows it (docked).
    clock: Option<String>,
    clock_w: f32,
    timer: String,
    note: &'static str,
    fill: f32,
    alert_text: (Icon, String, String),
    /// The unread dot and the moon by the clock, and the dot's size and
    /// ripple as it pops in.
    marks: Marks,
    dot: (f32, Option<f32>),
    /// How wide the capsule and the alert want to be.
    pub compact_w: f32,
    pub alert_w: f32,
}

/// What sits by the clock: a dot while notifications wait unseen, a moon
/// while Do not disturb is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub dot: bool,
    pub moon: bool,
}

/// How much room the marks take, with the gap after them.
fn marks_w(m: Marks) -> f32 {
    let w = match (m.dot, m.moon) {
        (true, true) => 7. + 6. + 10.,
        (true, false) => 7.,
        (false, true) => 10.,
        (false, false) => return 0.,
    };
    w + 9.
}

/// The marks from `x`, centred on `cy`: the dot (with its soft halo, and
/// the ripple as it pops in), then the moon.
fn draw_marks(g: &mut Canvas, k: &Colors, l: &Look, x: f32, cy: f32) {
    let mut x = x;
    if l.marks.dot {
        let (s, ripple) = l.dot;
        let c = x + 3.5;
        if let Some(p) = ripple {
            g.circle(
                c,
                cy,
                3.5 + 12. * p,
                Color {
                    a: 0.5 * (1. - p),
                    ..k.accent
                },
            );
        }
        if s > 0. {
            g.circle(
                c,
                cy,
                6.5 * s,
                Color {
                    a: 0.18,
                    ..k.accent
                },
            );
            g.circle(c, cy, 3.5 * s, k.accent);
        }
        x += 13.;
    }
    if l.marks.moon {
        crescent(g, x + 5., cy, 5., k.secondary);
    }
}

/// The room around the capsule's content and between the clock and timer.
const PAD: f32 = 14.;
const GAP: f32 = 12.;

#[allow(clippy::too_many_arguments)]
pub fn look(
    m: &Clock,
    fonts: &mut Fonts,
    t: &Totals,
    island: &mut Island,
    docked: bool,
    clock: Option<String>,
    marks: Marks,
    now: Instant,
) -> Look {
    let mut g = Canvas::new(fonts, 1, 1);
    let k = island_palette(m, docked);
    let p = m.frame.prefs;
    let need = need(m, t);
    let to_go = need
        .filter(|_| p.shows == TimerShows::ToGo)
        .map(|n| n.saturating_sub(t.active));
    let today_done = need.is_some_and(|n| t.active >= n);
    island.notice(t.left, today_done, now);
    let alert = island.alert(m.warning.is_some(), now);
    let tone = match alert {
        Some(Alert::Idle) => k.danger,
        Some(_) => k.success,
        None if t.left == 0 || to_go == Some(0) => k.success,
        None => k.accent,
    };
    let tone = if k.dark {
        mix(tone, Color::WHITE, 0.12)
    } else {
        tone
    };
    let shown = match (to_go, p.shows) {
        (Some(left), _) => left,
        (None, TimerShows::Week) => t.week.total_secs,
        _ => t.active,
    };
    let mut timer = format!("{:02}:{:02}", shown / 3600, shown / 60 % 60);
    if p.seconds {
        timer.push_str(&format!(":{:02}", shown % 60))
    }
    let note = match (to_go, p.shows) {
        (Some(0), _) => "done",
        (Some(_), _) => "to go",
        (None, TimerShows::Week) => "week",
        _ => "",
    };
    let warn = u64::from(p.warn_secs.max(1));
    let fill = match (m.warning.is_some(), to_go, need) {
        (true, ..) => m.remaining as f32 / warn as f32,
        (false, Some(_), Some(n)) if n > 0 => t.active as f32 / n as f32,
        _ => t.percent as f32 / 100.,
    };
    let alert_text = match alert.unwrap_or(Alert::Goal) {
        Alert::Idle => (
            Icon::AlertCircle,
            "Still there?".to_owned(),
            format!("Idle in 0:{:02}", m.remaining),
        ),
        Alert::Goal => (
            Icon::Check,
            "Weekly goal reached".to_owned(),
            format_hm(t.week.total_secs, true),
        ),
        Alert::Today => (
            Icon::Check,
            "Today's target done".to_owned(),
            format_hm(t.active, true),
        ),
    };
    let mut timer_w = 9.5 + 8. + g.width(&timer, 14);
    if !note.is_empty() {
        timer_w += 6. + g.width(note, 12);
    }
    let clock_w = clock.as_ref().map_or(0., |c| g.width(c, 14));
    let compact_w = marks_w(marks)
        + if clock.is_some() {
            PAD + clock_w + GAP + 1. + GAP + timer_w + PAD
        } else {
            timer_w + 2. * PAD + 2.
        };
    let alert_w = 16. + 8. + g.width(&alert_text.1, 13) + 9. + g.width(&alert_text.2, 12) + 36.;
    Look {
        tone,
        alert,
        clock,
        clock_w,
        timer,
        note,
        fill,
        alert_text,
        marks,
        dot: island.dot(now, p.motion),
        compact_w,
        alert_w: alert_w.clamp(220., GROWN_W as f32 - 8.),
    }
}

/// Where the capsule's left edge is: centred on the top bar. Docked, it
/// covers the desktop's own clock, wider than it either way.
fn capsule_left(iw: f32) -> f32 {
    (PILL_W as f32 - iw) / 2.
}

/// The capsule's own content between `x0` and `x0 + iw`: the marks, the
/// clock, a thin line, the gauge and the timer; or, without the clock,
/// marks, gauge and timer centred. Returns where the marks are, if any.
#[allow(clippy::too_many_arguments)]
fn compact_content(
    g: &mut Canvas,
    k: &Colors,
    l: &Look,
    x0: f32,
    iw: f32,
    cy: f32,
    phase: Option<f32>,
) -> Option<(f32, f32)> {
    let tw = g.width(&l.timer, 14);
    let nw = if l.note.is_empty() {
        0.
    } else {
        6. + g.width(l.note, 12)
    };
    let mw = marks_w(l.marks);
    let (left, marks_at) = match &l.clock {
        Some(clock) => {
            let mx = x0 + PAD;
            g.text(clock, (mx + mw) as i32, cy as i32, 14, k.text);
            let line = mx + mw + l.clock_w + GAP;
            hairline(g, k, line, cy);
            (line + 1. + GAP, mx)
        }
        None => {
            let start = x0 + iw / 2. - (mw + 9.5 + 8. + tw + nw) / 2.;
            (start + mw, start)
        }
    };
    draw_marks(g, k, l, marks_at, cy);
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
    g.text(&l.timer, (left + 17.5) as i32, cy as i32, 14, k.text);
    if !l.note.is_empty() {
        g.text(
            l.note,
            (left + 17.5 + tw + 6.) as i32,
            cy as i32,
            12,
            k.secondary,
        );
    }
    (mw > 0.).then_some((marks_at, marks_at + mw))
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
fn alert_content(g: &mut Canvas, k: &Colors, l: &Look, cx: f32, cy: f32) {
    let (icon, title, sub) = &l.alert_text;
    let tw = g.width(title, 13);
    let sw = g.width(sub, 12);
    let left = cx - (16. + 8. + tw + 9. + sw) / 2.;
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

/// The capsule at the width it has sprung to, in a `PILL_W` window. Returns
/// its shape too, and, with marks by the clock, where they take clicks:
/// from the capsule's left edge to just past them.
#[allow(clippy::too_many_arguments)]
pub fn pill(
    m: &Clock,
    fonts: &mut Fonts,
    l: &Look,
    height: i32,
    island: &mut Island,
    media: Option<&Playing>,
    show_capsule: bool,
    now: Instant,
) -> (Pixmap, Shape, Option<(i32, i32)>) {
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
    let shape = Shape {
        x: x0 + iw / 2. - PILL_W as f32 / 2.,
        w: iw,
        h,
        r,
    };
    if !show_capsule {
        return (g.img, shape, None);
    }
    // The bubble, drawn first: it springs out from under the capsule.
    let out = island.bubble(now, p.motion);
    if let Some(md) = media.filter(|_| out > 0.) {
        let place = bubble_shape(shape);
        let end = (PILL_W as f32 / 2. + place.x).min(PILL_W as f32 - h / 2. - 1.);
        let start = x0 + iw - h / 2. - 2.;
        let cx = start + (end - start) * out;
        let d = h * (0.55 + 0.45 * out.min(1.));
        g.rect(cx - d / 2., (h - d) / 2., d, d, d / 2., fill);
        g.ring(cx - d / 2., (h - d) / 2., d, d, d / 2., 1., line);
        let mut b = Canvas::new(&mut *g.fonts, PILL_W, height);
        let t = now
            .saturating_duration_since(island.content_at)
            .as_secs_f32();
        bars(&mut b, cx, h / 2., d, md, t, p.motion);
        lay(&mut g.img, &b.img, out.clamp(0., 1.), None);
    }
    g.rect(x0, 0., iw, h, r, fill);
    g.ring(x0, 0., iw, h, r, 1., line);
    let mut layer = Canvas::new(&mut *g.fonts, PILL_W, height);
    let phase = (p.motion && m.warning.is_none())
        .then(|| now.duration_since(island.content_at).as_secs_f32() * 2.4);
    let marks = compact_content(&mut layer, &k, l, x0, iw, h / 2., phase);
    let mask = rounded_mask(PILL_W, height, x0, 0., iw, h, r);
    lay(&mut g.img, &layer.img, 1., mask.as_ref());
    let marks = marks.map(|(_, end)| (x0.floor() as i32, (end + 4.).ceil() as i32));
    (g.img, shape, marks)
}

/// Where the media bubble sits beside the capsule, in the same terms.
pub fn bubble_shape(capsule: Shape) -> Shape {
    let d = capsule.h;
    Shape {
        x: capsule.x + capsule.w / 2. + BUBBLE_GAP + d / 2.,
        w: d,
        h: d,
        r: d / 2.,
    }
}

/// Four little bars, centred on `(cx, cy)` in a circle `size` across, in
/// the cover's colour: they dance while playing and rest when paused.
fn bars(g: &mut Canvas, cx: f32, cy: f32, size: f32, md: &Playing, t: f32, motion: bool) {
    let [r, gr, b] = md.tone;
    let tone = Color {
        a: if md.playing { 1. } else { 0.6 },
        ..Color::from_rgb8(r, gr, b)
    };
    let (bw, gap) = (size * 0.1, size * 0.075);
    let (low, high) = (size * 0.12, size * 0.46);
    let left = cx - (4. * bw + 3. * gap) / 2.;
    const RESTING: [f32; 4] = [0.35, 0.6, 0.45, 0.3];
    const SPEED: [f32; 4] = [7.3, 9.1, 6.4, 8.2];
    const START: [f32; 4] = [0., 1.7, 3.1, 4.6];
    for i in 0..4 {
        let k = if md.playing && motion {
            0.5 + 0.5 * (t * SPEED[i] + START[i]).sin()
        } else {
            RESTING[i]
        };
        let bh = low + (high - low) * k;
        let x = left + i as f32 * (bw + gap);
        g.rect(x, cy - bh / 2., bw, bh, bw / 2., tone);
    }
}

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
}

/// The tabs as one page draws them.
struct Tabs<'a> {
    /// How many notifications (their tab's count).
    count: usize,
    /// What's playing: the Media tab, with its bars, is there only then.
    media: Option<&'a Playing>,
    hover: Option<Mode>,
    /// The highlight: the tab it glides from, and how far it is.
    glide: (Mode, f32),
    t: f32,
    motion: bool,
}

/// The island grown into an alert, a banner or, on a click, into one of
/// its cards: one shape that springs from the capsule and back, over
/// frosted glass, its content fading in out of a blur. The cards are pages
/// behind tabs; switching slides them sideways. Returns the picture, the
/// shape's rectangle now, and the rectangle it's going to (the same once it
/// settles), so the pointer can be held by where the island is going.
/// The grown shape's rectangle in its window: x, y, width, height, radius.
pub type GrownRect = (f32, f32, f32, f32, f32);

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
    wall: chrono::NaiveDateTime,
    backdrop: Option<&Pixmap>,
    capsule: Shape,
    now: Instant,
) -> (Pixmap, GrownRect, (f32, f32, f32, f32)) {
    use super::island::{ALERT_H, CAL, GROWN_H};
    let (ew, eh) = (GROWN_W, GROWN_H);
    let docked = capsule.h < 38.;
    let k = island_palette(m, docked);
    let motion = m.frame.prefs.motion;
    // Between the bubble and its card, the bubble stands in for the capsule.
    let from_bubble = island.mode == Mode::Media || island.was == Mode::Media;
    let peek = notes
        .banner
        .map(|n| peek_layout(&mut Canvas::new(fonts, 1, 1), n, notes.waiting));
    let card = |w: f32, h: f32| Shape {
        x: capsule.x,
        w,
        h,
        r: 24.,
    };
    let target = match island.mode {
        Mode::Compact if from_bubble => bubble_shape(capsule),
        Mode::Compact => capsule,
        Mode::Media => card(MEDIA.0, MEDIA.1),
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
        Mode::Notices => card(LIST_W, notes.laid.h),
        // Under the capsule's middle.
        Mode::Card => card(CAL.0, CAL.1),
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
    let banner = banner_layer(Mode::Notice).max(banner_layer(Mode::NoticeFull));
    let note_tone = notes.banner.map_or(k.accent, |n| rgb(n.tone));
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
        match media.filter(|_| from_bubble) {
            Some(md) => bars(&mut c, centre.0, centre.1, sw.min(sh), md, beat, motion),
            None => {
                compact_content(&mut c, &k, l, x, sw, centre.1, None);
            }
        }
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
                (Mode::Notice, Some(p)) => {
                    peek_content(&mut c, &k, n, notes, p, card_left(capsule, p.w))
                }
                _ => full_content(&mut c, &k, n, notes, card_left(capsule, NOTICE.0)),
            }
            // Banners come in from above, and leave up.
            lay_soft(&mut out, &c.img, a, centre, -10., false, mask.as_ref());
        }
    }
    // The cards, each a page. While the tabs switch, the old page slides
    // away and the new one in, each drawn whole on its own first.
    for page in [Mode::Card, Mode::Notices, Mode::Media] {
        if island.row(page, 0, now, motion) <= 0. {
            continue;
        }
        let (a, dx) = island.slide(page, now, motion);
        if a <= 0. {
            continue;
        }
        let tabs = Tabs {
            count: notes.list.items.len(),
            media,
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
                        wall,
                        tabs: &tabs,
                        at: (cal_left(capsule), 0.),
                        now,
                    };
                    cal_rows(dest, &mut g, &here, clip);
                }
                Mode::Notices => notice_rows(
                    dest,
                    &mut g,
                    &k,
                    &notes.list,
                    notes.laid,
                    &tabs,
                    island,
                    (card_left(capsule, LIST_W), 0.),
                    now,
                    clip,
                ),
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
                            (media_left(capsule), 0.),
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

/// Lay `layer` in as it slides sideways by `dx`, at opacity `a` (from 0 to
/// 1): blurred while it's on its way, sharp once it's there.
fn lay_slide(img: &mut Pixmap, layer: &Pixmap, a: f32, dx: f32, mask: Option<&tiny_skia::Mask>) {
    if a <= 0. {
        return;
    }
    let place = Transform::from_translate(dx, 0.);
    let quality = tiny_skia::FilterQuality::Bilinear;
    if a < 1. {
        let (w, h) = ((layer.width() / 4).max(1), (layer.height() / 4).max(1));
        if let Some(mut small) = Pixmap::new(w, h) {
            small.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &tiny_skia::PixmapPaint {
                    quality,
                    ..Default::default()
                },
                Transform::from_scale(0.25, 0.25),
                None,
            );
            img.draw_pixmap(
                0,
                0,
                small.as_ref(),
                &tiny_skia::PixmapPaint {
                    opacity: (a * (1. - a) * 1.8).min(1.),
                    quality,
                    ..Default::default()
                },
                place.pre_scale(
                    layer.width() as f32 / w as f32,
                    layer.height() as f32 / h as f32,
                ),
                mask,
            );
        }
    }
    img.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &tiny_skia::PixmapPaint {
            opacity: (a * a).min(1.),
            quality,
            ..Default::default()
        },
        place,
        mask,
    );
}

/// One row of a card drawn on its own and laid in: rising in at `a`, or,
/// with a `shift`, sliding in sideways.
fn put(
    out: &mut Pixmap,
    g: &mut Canvas,
    (a, shift): (f32, f32),
    centre: (f32, f32),
    mask: Option<&tiny_skia::Mask>,
    draw: &mut dyn FnMut(&mut Canvas),
) {
    if a <= 0. {
        return;
    }
    let (w, h) = (out.width() as i32, out.height() as i32);
    let mut c = Canvas::new(&mut *g.fonts, w, h);
    draw(&mut c);
    if shift != 0. {
        lay_slide(out, &c.img, a, shift, mask);
    } else {
        lay_soft(out, &c.img, a, centre, 6., false, mask);
    }
}

fn faint(a: f32) -> Color {
    Color { a, ..Color::WHITE }
}

/// The tabs' height, and each one's width: the Notifications tab is wider
/// with its count, the Media tab is there only while something plays.
const TAB_H: f32 = 26.;
fn tab_rects(count: usize, media: bool) -> Vec<(Mode, f32, f32)> {
    let mut list = vec![
        (Mode::Card, 70.),
        (Mode::Notices, if count > 0 { 118. } else { 94. }),
    ];
    if media {
        list.push((Mode::Media, 74.));
    }
    let mut x = 2.;
    list.into_iter()
        .map(|(m, w)| {
            let r = (m, x, w);
            x += w + 2.;
            r
        })
        .collect()
}

fn tabs_w(count: usize, media: bool) -> f32 {
    tab_rects(count, media)
        .last()
        .map_or(0., |(_, x, w)| x + w + 2.)
}

/// Where a page's tabs sit, from its top left: at the calendar's top
/// right, at the start of the others' first line.
fn tabs_at(page: Mode, count: usize, media: bool) -> (f32, f32) {
    match page {
        Mode::Card => (super::island::CAL.0 - 18. - tabs_w(count, media), 14.),
        Mode::Media => (18., 12.),
        _ => (18., 14.),
    }
}

/// A page's left edge in the grown window.
fn page_left(capsule: Shape, page: Mode) -> f32 {
    match page {
        Mode::Card => cal_left(capsule),
        Mode::Media => media_left(capsule),
        _ => card_left(capsule, LIST_W),
    }
}

/// Which tab is under `(x, y)` in the grown window, on `page`.
pub fn tab_hit(
    capsule: Shape,
    page: Mode,
    count: usize,
    media: bool,
    x: f32,
    y: f32,
) -> Option<Mode> {
    let (tx, ty) = tabs_at(page, count, media);
    let lx = x - page_left(capsule, page) - tx;
    if !(ty..ty + TAB_H).contains(&y) {
        return None;
    }
    tab_rects(count, media)
        .into_iter()
        .find(|(_, a, w)| (*a - 1. ..*a + *w + 1.).contains(&lx))
        .map(|(m, ..)| m)
}

/// The tabs, at `(x, y)`: a soft track, the highlight gliding to the page
/// shown, and each tab's name; the count of notifications in the accent,
/// the bars dancing beside Media.
fn draw_tabs(c: &mut Canvas, k: &Colors, tabs: &Tabs, page: Mode, (x, y): (f32, f32)) {
    let rects = tab_rects(tabs.count, tabs.media.is_some());
    let w = tabs_w(tabs.count, tabs.media.is_some());
    c.rect(x, y, w, TAB_H, TAB_H / 2., faint(0.07));
    let at = |m: Mode| rects.iter().find(|r| r.0 == m).map(|r| (r.1, r.2));
    let to = at(page).unwrap_or((2., 70.));
    let from = at(tabs.glide.0).unwrap_or(to);
    let f = tabs.glide.1;
    let (hx, hw) = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
    c.rect(
        x + hx,
        y + 2.,
        hw,
        TAB_H - 4.,
        (TAB_H - 4.) / 2.,
        faint(0.16),
    );
    let cy = y + TAB_H / 2.;
    for (m, rx, rw) in rects {
        let ink = if m == page || tabs.hover == Some(m) {
            k.text
        } else {
            k.secondary
        };
        let mid = x + rx + rw / 2.;
        match m {
            Mode::Card => c.center("Calendar", mid as i32, cy as i32, 12, ink),
            Mode::Notices if tabs.count > 0 => {
                let n = tabs.count.min(99).to_string();
                let lw = c.width("Notifications", 12);
                c.bold = true;
                let nw = c.width(&n, 10) + 10.;
                let left = mid - (lw + 6. + nw) / 2.;
                let chip = left + lw + 6.;
                c.rect(chip, cy - 7., nw, 14., 7., k.accent);
                c.center(
                    &n,
                    (chip + nw / 2.) as i32,
                    cy as i32,
                    10,
                    Color::from_rgb8(27, 19, 16),
                );
                c.bold = false;
                c.text("Notifications", left as i32, cy as i32, 12, ink);
            }
            Mode::Notices => c.center("Notifications", mid as i32, cy as i32, 12, ink),
            _ => {
                let lw = c.width("Media", 12);
                let left = mid - (lw + 6. + 14.) / 2.;
                c.text("Media", left as i32, cy as i32, 12, ink);
                if let Some(md) = tabs.media {
                    bars(c, left + lw + 13., cy, 24., md, tabs.t, tabs.motion);
                }
            }
        }
    }
}

/// What the notification banner and list show.
pub struct Notes<'a> {
    /// The banner on show (or folding away).
    pub banner: Option<&'a Notice>,
    /// How many wait behind it.
    pub waiting: usize,
    /// How much of its time the banner has left, from 1 to 0.
    pub countdown: Option<f32>,
    /// Its app has a window to bring up.
    pub can_open: bool,
    /// The opened banner's button under the pointer.
    pub banner_hover: Option<BannerHit>,
    /// The list card, and how it's laid out.
    pub list: List<'a>,
    pub laid: &'a Laid,
}

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb8(r, g, b)
}

/// A card `w` wide in the grown window: under the capsule's middle, kept
/// inside the window.
fn card_left(capsule: Shape, w: f32) -> f32 {
    (GROWN_W as f32 / 2. + capsule.x - w / 2.).clamp(0., GROWN_W as f32 - w)
}

/// A banner peeking, laid out: how wide it is, its title and text as cut
/// to fit, and the chip of how many more wait.
struct Peek {
    w: f32,
    title: String,
    tw: f32,
    body: String,
    bw: f32,
    more: Option<(String, f32)>,
}

/// One line: the app's tile, the title, as much of the text as fits, how
/// many more wait, and the ring counting down.
fn peek_layout(c: &mut Canvas, n: &Notice, waiting: usize) -> Peek {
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
    let fixed = 6. + 24. + 9. + tw + 9. + 16. + 8. + more.as_ref().map_or(0., |(_, w)| w + 9.);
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

fn peek_content(c: &mut Canvas, k: &Colors, n: &Notice, notes: &Notes, p: &Peek, ox: f32) {
    let cy = PEEK_H / 2.;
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
    // The ring empties as the banner's time runs out.
    let rx = ox + p.w - 16.;
    c.round_arc(rx, cy, 6.4, 1., 1.8, faint(0.14));
    if let Some(f) = notes.countdown {
        c.round_arc(rx, cy, 6.4, f, 1.8, faint(0.6));
    }
}

/// The opened banner's layout: where its text starts, and its buttons'
/// line (top, height).
const FULL_TEXT: f32 = 61.;
const FULL_BUTTONS: (f32, f32) = (72., 24.);

/// What a click on the opened banner lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BannerHit {
    /// What it's about: the app's action, or its window.
    Open,
    /// One of the app's own buttons.
    Button(usize),
    /// Off the list, unopened.
    Read,
    /// The next banner waiting.
    Next,
    /// The banner itself: as Open.
    Banner,
}

/// The opened banner's buttons: what each does, its label, left edge
/// (from the banner's left) and width. Open is there when there's
/// something to open: the app's action (a GTK app's), or its window; then
/// the app's first button, Dismiss, and Next.
fn full_buttons(
    c: &mut Canvas,
    n: &Notice,
    waiting: usize,
    can_open: bool,
) -> Vec<(BannerHit, String, f32, f32)> {
    let mut labels = Vec::new();
    if can_open || n.gtk.is_some() {
        labels.push((BannerHit::Open, format!("Open {}", n.app)));
    }
    if let Some(b) = n.buttons().next() {
        labels.push((BannerHit::Button(0), b.to_owned()));
    }
    labels.push((BannerHit::Read, "Dismiss".to_owned()));
    if waiting > 0 {
        labels.push((BannerHit::Next, format!("Next ({waiting})")));
    }
    let place = |c: &mut Canvas, labels: &[(BannerHit, String)]| {
        let mut x = FULL_TEXT;
        labels
            .iter()
            .map(|(hit, label)| {
                let label = fit(c, label, 12, 140.);
                let w = c.width(&label, 12) + 24.;
                let at = x;
                x += w + 6.;
                (*hit, label, at, w)
            })
            .collect::<Vec<_>>()
    };
    let fits = |b: &[(BannerHit, String, f32, f32)]| {
        b.last().is_none_or(|(_, _, x, w)| x + w <= NOTICE.0 - 14.)
    };
    let all = place(c, &labels);
    if fits(&all) {
        return all;
    }
    // Too many for one line: the app's own button goes first.
    labels.retain(|(hit, _)| !matches!(hit, BannerHit::Button(_)));
    place(c, &labels)
}

/// What's under `(x, y)` in the grown window, on the opened banner.
#[allow(clippy::too_many_arguments)]
pub fn banner_hit(
    fonts: &mut Fonts,
    capsule: Shape,
    n: &Notice,
    waiting: usize,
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
        for (hit, _, bx, bw) in full_buttons(&mut c, n, waiting, can_open) {
            if (bx..bx + bw).contains(&lx) {
                return Some(hit);
            }
        }
    }
    Some(BannerHit::Banner)
}

/// The banner opened under the pointer: the app's tile, the title with the
/// app's name and how long ago, two lines of text, and its buttons.
fn full_content(c: &mut Canvas, k: &Colors, n: &Notice, notes: &Notes, ox: f32) {
    let (w, _) = NOTICE;
    face(c, n, ox + 12., 12., 38.);
    let tx = ox + FULL_TEXT;
    let meta = format!("{} · {}", n.app, ago(n.at, notes.list.wall));
    let meta = fit(c, &meta, 12, 140.);
    let mw = c.width(&meta, 12);
    c.text(&meta, (ox + w - 14. - mw) as i32, 23, 12, k.secondary);
    let title = if n.title.is_empty() { &n.app } else { &n.title };
    c.bold = true;
    let title = fit(c, title, 14, w - FULL_TEXT - 14. - mw - 8.);
    c.text(&title, tx as i32, 23, 14, k.text);
    c.bold = false;
    let ink = mix(k.secondary, k.text, 0.5);
    for (i, line) in wrap(c, &n.body, 13, w - FULL_TEXT - 14., 2)
        .iter()
        .enumerate()
    {
        c.text(line, tx as i32, (43. + 17. * i as f32) as i32, 13, ink);
    }
    let (top, bh) = FULL_BUTTONS;
    for (hit, label, bx, bw) in full_buttons(c, n, notes.waiting, notes.can_open) {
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
        c.rect(ox + bx, top, bw, bh, bh / 2., fill);
        c.center(
            &label,
            (ox + bx + bw / 2.) as i32,
            (top + bh / 2.) as i32,
            12,
            k.text,
        );
    }
}

/// `s` broken into at most `lines` lines `most` wide, the last one cut
/// with "…" if there's more.
fn wrap(c: &mut Canvas, s: &str, px: u8, most: f32, lines: usize) -> Vec<String> {
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() && out.len() < lines {
        if out.len() + 1 == lines {
            out.push(fit(c, &words[i..].join(" "), px, most));
            break;
        }
        let mut line = words[i].to_owned();
        i += 1;
        while i < words.len() {
            let next = format!("{line} {}", words[i]);
            if c.width(&next, px) > most {
                break;
            }
            line = next;
            i += 1;
        }
        out.push(fit(c, &line, px, most));
    }
    out
}

/// What the list card shows, and how its parts move.
pub struct List<'a> {
    /// Newest first.
    pub items: &'a [std::sync::Arc<Notice>],
    /// The list by app.
    pub groups: &'a [Group],
    /// The apps whose groups are unfolded, showing all of theirs.
    pub open: &'a [String],
    /// Groups folding or unfolding: the app, and how far open (0 to 1).
    pub unfold: &'a [(String, f32)],
    /// Groups sliding away, by app, and how far they are (0 to 1).
    pub leaving: &'a [(String, f32)],
    /// Notifications sliding away, by key, and how far they are (0 to 1).
    pub going: &'a [(u64, f32)],
    /// Notifications just come, by key, and how long ago (0 to 1).
    pub coming: &'a [(u64, f32)],
    /// The notifications opened to their whole text, by key.
    pub full: &'a [u64],
    /// The one being swiped away, by key, and how far right it is.
    pub swipe: Option<(u64, f32)>,
    /// How far down the list is scrolled, in pixels.
    pub scroll: f32,
    /// How far the Do not disturb line is out, and its switch on (0 to 1).
    pub dnd_line: f32,
    /// What the pointer is over on the list.
    pub hover: Option<NoteHit>,
    pub wall: std::time::SystemTime,
}

/// The list card's layout, from the card's top left: the toolbar's line
/// (top, height) under the tabs; the room the Do not disturb line takes;
/// the groups' left edge and width; a group's header and the room between
/// groups; a notification's padding, icon and where its words start, its
/// title's and each line's height, the room between notifications; a
/// button's height; the "Show more" line; the hint at the bottom.
const TOOLS: (f32, f32) = (50., 26.);
const DND_ROOM: f32 = 38.;
const VIEW_TOP: f32 = TOOLS.0 + TOOLS.1 + 6.;
const SIDE: f32 = 10.;
const ROW_W: f32 = LIST_W - 2. * SIDE;
const G_HEAD: f32 = 30.;
const G_GAP: f32 = 6.;
const N_PAD: f32 = 10.;
const ICON: f32 = 34.;
const TEXT_X: f32 = N_PAD + ICON + 11.;
const TITLE_H: f32 = 18.;
const LINE_H: f32 = 17.;
const N_GAP: f32 = 4.;
const BUTTON_H: f32 = 24.;
const MORE_H: f32 = 30.;
const FOOT_H: f32 = 28.;
/// How many of an app's show before "Show more", and how tall the list is
/// when there's nothing in it.
pub const SHOW: usize = 3;
const EMPTY_H: f32 = 118.;
/// How wide a notification's words may be (clear of its × and chevron),
/// and how many lines its whole text may take.
const TEXT_W: f32 = ROW_W - TEXT_X - 34.;
const FULL_LINES: usize = 40;

/// One notification laid out: where it is in the list (`idx`) and in its
/// group (`j`); its top and height in the list, as moving now, and the
/// height it has at rest; its lines; whether it has more than they show;
/// its buttons (label, left edge, width) and their top; how it moves.
pub struct LaidNote {
    pub idx: usize,
    pub j: usize,
    pub key: u64,
    pub y: f32,
    pub h: f32,
    rest_h: f32,
    lines: Vec<String>,
    pub more_text: bool,
    buttons: Vec<(String, f32, f32)>,
    buttons_y: f32,
    /// Shown at this much, slid right by `dx`, risen by `rise` as it comes
    /// in, and lit by `glow` while new.
    alpha: f32,
    dx: f32,
    rise: f32,
    glow: f32,
}

/// One app's group laid out: which, its top and height in the list, how
/// it slides away, its notifications, and its "Show more" line (top, how
/// many more, unfolded).
pub struct LaidGroup {
    pub i: usize,
    pub y: f32,
    pub h: f32,
    alpha: f32,
    dx: f32,
    pub notes: Vec<LaidNote>,
    pub more: Option<(f32, usize, bool)>,
}

/// The list card laid out: the list's top on the card, how tall the part
/// shown is and how tall all of it is, the card's height, the groups, how
/// many notifications wait below the part shown and the width of the chip
/// that says so; the toolbar's parts (the title shown, Do not disturb's
/// and Clear all's left edge and width) and each group's Clear (width).
pub struct Laid {
    pub top: f32,
    pub view: f32,
    pub content: f32,
    pub h: f32,
    pub groups: Vec<LaidGroup>,
    pub below: usize,
    below_w: f32,
    title: bool,
    dnd: (f32, f32),
    clear: (f32, f32),
    clear_app: f32,
}

impl Laid {
    /// How far the list can scroll.
    pub fn most_scroll(&self) -> f32 {
        (self.content - self.view).max(0.)
    }
}

/// What a click on the list card lands on: by group (its place in the
/// groups) and notification (its place in the group).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteHit {
    Dnd,
    Clear,
    /// A group's Clear: all of the app's go.
    ClearApp(usize),
    /// A group's "Show more" line.
    More(usize),
    /// A notification: it opens what it's about.
    Open(usize, usize),
    /// Its ×.
    Dismiss(usize, usize),
    /// Its chevron: its whole text, or back to its first lines.
    Expand(usize, usize),
    /// One of its buttons.
    Button(usize, usize, usize),
    /// The chip saying how many more wait below: it scrolls to them.
    Below,
}

impl NoteHit {
    /// The group it's in, if any.
    fn group(self) -> Option<usize> {
        match self {
            NoteHit::ClearApp(i)
            | NoteHit::More(i)
            | NoteHit::Open(i, _)
            | NoteHit::Dismiss(i, _)
            | NoteHit::Expand(i, _)
            | NoteHit::Button(i, ..) => Some(i),
            _ => None,
        }
    }

    /// The notification it's on, if any.
    fn note(self) -> Option<(usize, usize)> {
        match self {
            NoteHit::Open(i, j)
            | NoteHit::Dismiss(i, j)
            | NoteHit::Expand(i, j)
            | NoteHit::Button(i, j, _) => Some((i, j)),
            _ => None,
        }
    }
}

/// A notification's words in lines `TEXT_W` wide: its first two, and all
/// of them. Wrapping measures every word, so each one's are kept.
fn body_lines(c: &mut Canvas, n: &Notice) -> (Vec<String>, Vec<String>) {
    if let Some(l) = c.fonts.wraps.get(&n.key()) {
        return l.clone();
    }
    let all = wrap(c, &n.body, 12, TEXT_W, FULL_LINES);
    let short = if all.len() > 2 {
        wrap(c, &n.body, 12, TEXT_W, 2)
    } else {
        all.clone()
    };
    if c.fonts.wraps.len() >= 256 {
        c.fonts.wraps.clear();
    }
    c.fonts.wraps.insert(n.key(), (short.clone(), all.clone()));
    (short, all)
}

/// A notification's height at rest: its padding, title, lines and buttons,
/// and never less than its icon needs.
fn note_h(lines: usize, buttons: bool) -> f32 {
    let h =
        N_PAD + TITLE_H + LINE_H * lines as f32 + if buttons { 8. + BUTTON_H } else { 0. } + N_PAD
            - 1.;
    h.max(2. * N_PAD + ICON)
}

/// How far open an app's group is: moving, or at rest.
fn openness(l: &List, app: &str) -> f32 {
    l.unfold
        .iter()
        .find(|(a, _)| a == app)
        .map(|(_, f)| super::island::ease(*f))
        .unwrap_or(if l.open.iter().any(|a| a == app) {
            1.
        } else {
            0.
        })
}

/// Lay the list card out: the toolbar, then each app's group, its newest
/// few (all of them unfolded), each moving as it comes, goes or is swiped.
pub fn list_layout(fonts: &mut Fonts, l: &List) -> Laid {
    use super::island::{ease, spring, GROWN_H};
    let mut c = Canvas::new(fonts, 1, 1);
    let any = !l.items.is_empty();
    let clear_w = c.width("Clear all", 12) + 22.;
    let clear_x = LIST_W - 14. - clear_w;
    let dnd_w = 10. + 12. + 7. + c.width("Do not disturb", 12) + 8. + 24. + 8.;
    let dnd_x = clear_x - 6. - dnd_w;
    let title = 18. + c.width("Notifications", 15) + 8. <= dnd_x;
    let clear_app = c.width("Clear", 12) + 18.;
    let top = VIEW_TOP + DND_ROOM * ease(l.dnd_line);
    let mut groups = Vec::new();
    let mut y = 0.;
    for (i, g) in l.groups.iter().enumerate() {
        let leave = l
            .leaving
            .iter()
            .find(|(a, _)| *a == g.app)
            .map_or(0., |(_, p)| ease(*p));
        let open = openness(l, &g.app);
        let gy = y;
        let mut ny = gy + G_HEAD;
        let mut notes = Vec::new();
        for (j, &idx) in g.items.iter().enumerate() {
            let Some(n) = l.items.get(idx) else {
                continue;
            };
            let shown = if j < SHOW { 1. } else { open };
            if shown <= 0. {
                continue;
            }
            let (short, all) = body_lines(&mut c, n);
            let full = l.full.contains(&n.key());
            let more_text = all.len() > short.len();
            let lines = if full { all } else { short };
            let mut buttons = Vec::new();
            let mut bx = TEXT_X;
            for label in n.buttons() {
                let label = fit(&mut c, label, 12, 140.);
                let w = c.width(&label, 12) + 22.;
                if bx + w > ROW_W - 12. {
                    break;
                }
                buttons.push((label, bx, w));
                bx += w + 6.;
            }
            let rest_h = note_h(lines.len(), !buttons.is_empty());
            let buttons_y = N_PAD + TITLE_H + LINE_H * lines.len() as f32 + 8.;
            // Going: it slides out to the right, then its room closes.
            let (mut alpha, mut dx, mut room) = (shown, 0., shown);
            if let Some((_, p)) = l.going.iter().find(|(k, _)| *k == n.key()) {
                let out = ease((p / 0.45).min(1.));
                alpha *= 1. - out;
                dx = ROW_W * 1.05 * out;
                room *= 1. - ease(((p - 0.45) / 0.55).clamp(0., 1.));
            }
            if let Some((_, s)) = l.swipe.filter(|(k, _)| *k == n.key()) {
                dx = s.max(0.);
                alpha *= 1. - (s / 260.).clamp(0., 0.7);
            }
            // Coming: it drops in from just above, lit a while.
            let (mut rise, mut glow) = (0., 0.);
            if let Some((_, q)) = l.coming.iter().find(|(k, _)| *k == n.key()) {
                let t = (q / 0.22).clamp(0., 1.);
                rise = -10. * (1. - spring(t));
                alpha *= ease(t);
                room *= ease(t);
                glow = 1. - q;
            }
            let h = rest_h * room;
            notes.push(LaidNote {
                idx,
                j,
                key: n.key(),
                y: ny,
                h,
                rest_h,
                lines,
                more_text,
                buttons,
                buttons_y,
                alpha,
                dx,
                rise,
                glow,
            });
            ny += h + N_GAP * room;
        }
        let more = (g.items.len() > SHOW).then(|| {
            let m = (ny, g.items.len() - SHOW, open > 0.5);
            ny += MORE_H;
            m
        });
        let h = ny - gy + 2.;
        groups.push(LaidGroup {
            i,
            y: gy,
            h,
            alpha: 1. - leave,
            dx: ROW_W * 1.1 * leave,
            notes,
            more,
        });
        // One leaving gives up its room as it goes.
        y = gy + (h + G_GAP) * (1. - leave);
    }
    let content = y + 4.;
    let most = GROWN_H as f32 - 8. - top - FOOT_H;
    let view = if any { content.min(most) } else { EMPTY_H };
    let h = top + view + if any { FOOT_H } else { 0. };
    let bottom = l.scroll + view - 6.;
    let below = groups
        .iter()
        .flat_map(|g| &g.notes)
        .filter(|n| n.y + n.h * 0.5 > bottom && n.alpha > 0.)
        .count();
    let below_w = c.width(&format!("↓ {below} more"), 12) + 22.;
    Laid {
        top,
        view,
        content,
        h,
        groups,
        below,
        below_w,
        title,
        dnd: (dnd_x, dnd_w),
        clear: (clear_x, clear_w),
        clear_app,
    }
}

/// The chip saying how many wait below, on the card: left, top, width,
/// height.
fn below_chip(laid: &Laid) -> (f32, f32, f32, f32) {
    let (w, h) = (laid.below_w, 24.);
    ((LIST_W - w) / 2., laid.top + laid.view - 10. - h, w, h)
}

/// What's under `(x, y)` in the grown window, on the open list card (but
/// its tabs).
pub fn notes_hit(
    laid: &Laid,
    capsule: Shape,
    any: bool,
    scroll: f32,
    x: f32,
    y: f32,
) -> Option<NoteHit> {
    let lx = x - card_left(capsule, LIST_W);
    if !(0. ..LIST_W).contains(&lx) {
        return None;
    }
    let inside = |(a, w): (f32, f32), v: f32| (a..a + w).contains(&v);
    if inside(TOOLS, y) {
        if inside(laid.dnd, lx) {
            return Some(NoteHit::Dnd);
        }
        if any && inside(laid.clear, lx) {
            return Some(NoteHit::Clear);
        }
        return None;
    }
    if !(laid.top..laid.top + laid.view).contains(&y) {
        return None;
    }
    if laid.below > 0 {
        let (bx, by, bw, bh) = below_chip(laid);
        if inside((bx, bw), lx) && inside((by, bh), y) {
            return Some(NoteHit::Below);
        }
    }
    let (rx, cy) = (lx - SIDE, y - laid.top + scroll);
    if !(0. ..ROW_W).contains(&rx) {
        return None;
    }
    let g = laid
        .groups
        .iter()
        .find(|g| g.dx == 0. && (g.y..g.y + g.h).contains(&cy))?;
    if cy < g.y + G_HEAD {
        let clear = ROW_W - 8. - laid.clear_app;
        return (rx >= clear).then_some(NoteHit::ClearApp(g.i));
    }
    if let Some(n) = g.notes.iter().find(|n| (n.y..n.y + n.h).contains(&cy)) {
        let (nx, ny) = (rx, cy - n.y);
        let near = |px: f32, py: f32| (nx - px).abs() < 12. && (ny - py).abs() < 12.;
        if near(ROW_W - 19., 19.) {
            return Some(NoteHit::Dismiss(g.i, n.j));
        }
        if n.more_text && near(ROW_W - 19., n.h - 19.) {
            return Some(NoteHit::Expand(g.i, n.j));
        }
        if inside((n.buttons_y, BUTTON_H), ny) {
            if let Some(b) = n
                .buttons
                .iter()
                .position(|(_, bx, bw)| inside((*bx, *bw), nx))
            {
                return Some(NoteHit::Button(g.i, n.j, b));
            }
        }
        return Some(NoteHit::Open(g.i, n.j));
    }
    match g.more {
        Some((my, ..)) if (my..my + MORE_H).contains(&cy) => Some(NoteHit::More(g.i)),
        _ => None,
    }
}

/// How long ago, shortly: "now", "5m", "2h", "3d".
fn ago(at: std::time::SystemTime, now: std::time::SystemTime) -> String {
    let s = now.duration_since(at).unwrap_or_default().as_secs();
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// An app's tile: a rounded square in its colour with its letter.
fn tile(c: &mut Canvas, n: &Notice, x: f32, y: f32, size: f32) {
    c.rect(x, y, size, size, size * 0.28, rgb(n.tone));
    let px = match size {
        s if s >= 30. => 17,
        s if s >= 22. => 13,
        s if s >= 16. => 10,
        s if s >= 13. => 9,
        _ => 8,
    };
    c.bold = true;
    c.center(
        &n.letter(),
        (x + size / 2.) as i32,
        (y + size / 2.) as i32,
        px,
        Color::WHITE,
    );
    c.bold = false;
}

/// A notification's picture (the sender's face in a chat) as a circle,
/// with its app's tile small in the corner; without one, the app's tile.
fn face(c: &mut Canvas, n: &Notice, x: f32, y: f32, size: f32) {
    let Some(picture) = n.picture.as_deref() else {
        return tile(c, n, x, y, size);
    };
    let Some(src) = tiny_skia::PixmapRef::from_bytes(&picture.rgba, picture.side, picture.side)
    else {
        return tile(c, n, x, y, size);
    };
    let side = size.ceil() as u32 + 2;
    let Some(mut layer) = Pixmap::new(side, side) else {
        return;
    };
    // The picture, filling a circle.
    let scale = size / picture.side as f32;
    let fill = Paint {
        shader: tiny_skia::Pattern::new(
            src,
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bicubic,
            1.,
            Transform::from_scale(scale, scale),
        ),
        anti_alias: true,
        ..Default::default()
    };
    if let Some(p) = round_path(0., 0., size, size, size / 2.) {
        layer.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
    }
    // Room cut out of it for the app's tile.
    let badge = (size * 0.4).round();
    let (bx, by) = (size - badge + 2., size - badge + 2.);
    let gap = 1.5;
    let mut clear = Paint {
        anti_alias: true,
        ..Default::default()
    };
    clear.blend_mode = tiny_skia::BlendMode::Clear;
    if let Some(p) = round_path(
        bx - gap,
        by - gap,
        badge + 2. * gap,
        badge + 2. * gap,
        (badge + 2. * gap) * 0.3,
    ) {
        layer.fill_path(&p, &clear, FillRule::Winding, Transform::identity(), None);
    }
    c.img.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::from_translate(x, y),
        None,
    );
    tile(c, n, x + bx, y + by, badge);
}

/// A crescent moon, `r` round, for Do not disturb.
fn crescent(g: &mut Canvas, cx: f32, cy: f32, r: f32, color: Color) {
    let side = (r * 2. + 4.).ceil() as u32;
    let Some(mut moon) = Pixmap::new(side, side) else {
        return;
    };
    let o = side as f32 / 2.;
    if let Some(p) = round_path(o - r, o - r, 2. * r, 2. * r, r) {
        moon.fill_path(
            &p,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let cut = r * 0.82;
    let (bx, by) = (o + r * 0.5, o - r * 0.38);
    let mut clear = Paint {
        anti_alias: true,
        ..Default::default()
    };
    clear.blend_mode = tiny_skia::BlendMode::Clear;
    if let Some(p) = round_path(bx - cut, by - cut, 2. * cut, 2. * cut, cut) {
        moon.fill_path(&p, &clear, FillRule::Winding, Transform::identity(), None);
    }
    g.img.draw_pixmap(
        0,
        0,
        moon.as_ref(),
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        Transform::from_translate(cx - o, cy - o),
        None,
    );
}

/// A small ×, `r` from its middle to a tip's end.
fn cross(c: &mut Canvas, x: f32, y: f32, r: f32, color: Color) {
    c.outline(&[(x - r, y - r), (x + r, y + r)], 1.5, color);
    c.outline(&[(x + r, y - r), (x - r, y + r)], 1.5, color);
}

/// A small chevron pointing down, or up.
fn chevron(c: &mut Canvas, x: f32, y: f32, up: bool, color: Color) {
    let d = if up { -2.2 } else { 2.2 };
    c.outline(&[(x - 4., y - d), (x, y + d), (x + 4., y - d)], 1.6, color);
}

/// The part of the window the list shows: inside the card's shape, and
/// fading out at an edge with more beyond it.
#[allow(clippy::too_many_arguments)]
fn list_mask(
    w: i32,
    h: i32,
    card: Option<&tiny_skia::Mask>,
    top: f32,
    view: f32,
    fade_top: bool,
    fade_bottom: bool,
) -> Option<tiny_skia::Mask> {
    let mut m = tiny_skia::Mask::new(w as u32, h as u32)?;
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
    c.rect(x, y, ROW_W, h, 14., faint(if hover { 0.085 } else { 0.05 }));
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
    let when = ago(n.at, l.wall);
    let ww = c.width(&when, 12);
    if hover {
        let lit = l.hover == Some(NoteHit::Dismiss(i, ln.j));
        let (cx, cy) = (x + ROW_W - 19., y + 19.);
        c.circle(cx, cy, 11., faint(if lit { 0.22 } else { 0.1 }));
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
                (_, true) => faint(0.2),
                _ => faint(0.09),
            };
            let by = y + ln.buttons_y;
            c.rect(x + bx, by, *bw, BUTTON_H, BUTTON_H / 2., fill);
            c.center(
                label,
                (x + bx + bw / 2.) as i32,
                (by + BUTTON_H / 2.) as i32,
                12,
                k.text,
            );
        }
    }
    if hover && ln.more_text {
        let lit = l.hover == Some(NoteHit::Expand(i, ln.j));
        let (cx, cy) = (x + ROW_W - 19., y + h - 19.);
        c.circle(cx, cy, 11., faint(if lit { 0.22 } else { 0.1 }));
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
            faint(if lit { 0.2 } else { 0.08 }),
        );
        c.center(
            "Clear",
            (cx + w / 2.) as i32,
            hy as i32,
            12,
            if lit { k.text } else { k.secondary },
        );
    }
    for ln in lg.notes.iter().filter(|n| !moving(n)) {
        if let Some(n) = l.items.get(ln.idx) {
            draw_note(c, k, l, n, ln, lg.i, (x, y + ln.y - lg.y));
        }
    }
    if let Some((my, more, open)) = lg.more {
        let my = y + my - lg.y;
        let lit = l.hover == Some(NoteHit::More(lg.i));
        if lit {
            c.rect(x, my + 1., ROW_W, MORE_H - 4., 13., faint(0.05));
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

/// The list card's rows: the tabs, the toolbar (Do not disturb and Clear
/// all, written out), the Do not disturb line, then each app's group rising
/// in after the one before, inside the part shown, which scrolls and fades
/// at an edge with more beyond it; the chip saying how many wait below, and
/// the hint at the bottom. A group leaving, and a notification going or
/// swiped, slide out to the right; a new one drops in, lit.
#[allow(clippy::too_many_arguments)]
fn notice_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    l: &List,
    laid: &Laid,
    tabs: &Tabs,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&tiny_skia::Mask>,
) {
    use super::island::ease;
    let motion = tabs.motion;
    let centre = (ox + LIST_W / 2., oy + laid.h / 2.);
    let row = |i: usize| island.row(Mode::Notices, i, now, motion);
    let any = !l.items.is_empty();
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        let (tx, ty) = tabs_at(Mode::Notices, tabs.count, tabs.media.is_some());
        draw_tabs(c, k, tabs, Mode::Notices, (ox + tx, oy + ty));
    });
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
            faint(if hot { 0.16 } else { 0.08 }),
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
        let off = faint(0.18);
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
        c.rect(
            ox + cx,
            oy + top,
            cw,
            th,
            th / 2.,
            faint(if hot { 0.16 } else { 0.08 }),
        );
        let ink = if any { k.text } else { k.secondary };
        c.center("Clear all", (ox + cx + cw / 2.) as i32, cy as i32, 12, ink);
    });
    if l.dnd_line > 0. {
        let a = row(1).min(ease(l.dnd_line));
        put(out, g, (a, 0.), centre, mask, &mut |c| {
            let y = oy + VIEW_TOP;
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
            c.circle(cx, cy, 20., Color::from_rgba8(79, 166, 106, 0.18));
            c.outline(
                &[
                    (cx - 8., cy + 0.5),
                    (cx - 2., cy + 6.5),
                    (cx + 9., cy - 6.5),
                ],
                3.,
                Color::from_rgb8(111, 191, 127),
            );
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
            let mut c = Canvas::new(&mut *g.fonts, ew, eh);
            let ny = y + ln.y - lg.y + ln.rise;
            draw_note(&mut c, k, l, n, ln, lg.i, (x, ny));
            lay_slide(
                out,
                &c.img,
                (a * ln.alpha * lg.alpha).min(1.),
                ln.dx + lg.dx,
                clip,
            );
        }
    }
    let foot_a = row(2 + r);
    put(out, g, (foot_a, 0.), centre, mask, &mut |c| {
        if laid.below > 0 {
            let (bx, by, bw, bh) = below_chip(laid);
            let lit = l.hover == Some(NoteHit::Below);
            let fill = if lit {
                Color::from_rgba8(74, 72, 68, 0.97)
            } else {
                Color::from_rgba8(58, 56, 52, 0.95)
            };
            c.rect(ox + bx, oy + by, bw, bh, bh / 2., fill);
            c.center(
                &format!("↓ {} more", laid.below),
                (ox + bx + bw / 2.) as i32,
                (oy + by + bh / 2.) as i32,
                12,
                k.text,
            );
        }
        c.text(
            "Click to open · Swipe right to dismiss",
            (ox + 18.) as i32,
            (oy + laid.top + laid.view + FOOT_H / 2.) as i32,
            12,
            k.secondary,
        );
    });
}

/// Where the media card's left edge is in the grown window: under the
/// capsule's middle, like the island growing in place.
fn media_left(capsule: Shape) -> f32 {
    (GROWN_W as f32 / 2. + capsule.x - MEDIA.0 / 2.).clamp(0., GROWN_W as f32 - MEDIA.0)
}

/// The media card's layout, from its top left: the cover's size and top;
/// the seek bar's ends and line; the buttons' line and spacing; the
/// players' line, and the volume slider's left edge and width.
const COVER: (f32, f32) = (64., 50.);
const SEEK: (f32, f32, f32) = (58., MEDIA.0 - 18. - 44., 136.);
const BUTTONS: (f32, f32) = (174., 62.);
const CHIPS_Y: f32 = 230.;
const VOLUME: (f32, f32) = (MEDIA.0 - 18. - 70., 70.);

/// What a click on the media card lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaHit {
    Previous,
    Toggle,
    Next,
    /// A point along the track, from 0 to 1.
    Seek(f32),
    /// A player's chip, by its place among them.
    Player(usize),
    /// A point along the volume, from 0 to 1.
    Volume(f32),
}

/// Each player's chip: which, its label, left edge and width. They stop
/// short of the volume.
fn chips(c: &mut Canvas, players: &[Player]) -> Vec<(usize, String, f32, f32)> {
    let most = VOLUME.0 - 28.;
    let mut x = 18.;
    let mut out = Vec::new();
    for (i, p) in players.iter().enumerate() {
        let room = (most - x - 30.).min(150.);
        if room < 24. {
            break;
        }
        let name = if p.playing {
            p.app.clone()
        } else {
            format!("{} · paused", p.app)
        };
        let label = fit(c, &name, 12, room);
        let w = 4. + 16. + 6. + c.width(&label, 12) + 10.;
        out.push((i, label, x, w));
        x += w + 6.;
    }
    out
}

/// What's under `(x, y)` in the grown window, on the open media card (but
/// its tabs).
pub fn media_hit(
    fonts: &mut Fonts,
    capsule: Shape,
    players: &[Player],
    x: f32,
    y: f32,
) -> Option<MediaHit> {
    let (lx, ly) = (x - media_left(capsule), y);
    let mid = MEDIA.0 / 2.;
    let (line, step) = BUTTONS;
    if (ly - line).abs() < 22. {
        if (lx - (mid - step)).abs() < 18. {
            return Some(MediaHit::Previous);
        }
        if (lx - mid).abs() < 23. {
            return Some(MediaHit::Toggle);
        }
        if (lx - (mid + step)).abs() < 18. {
            return Some(MediaHit::Next);
        }
    }
    let (a, b, line) = SEEK;
    if (ly - line).abs() < 10. && (a - 4. ..=b + 4.).contains(&lx) {
        return Some(MediaHit::Seek(((lx - a) / (b - a)).clamp(0., 1.)));
    }
    if (ly - CHIPS_Y).abs() < 13. {
        let (vx, vw) = VOLUME;
        if (vx - 6. ..=vx + vw + 6.).contains(&lx) {
            return Some(MediaHit::Volume(((lx - vx) / vw).clamp(0., 1.)));
        }
        let mut c = Canvas::new(fonts, 1, 1);
        for (i, _, cx, cw) in chips(&mut c, players) {
            if (cx..cx + cw).contains(&lx) {
                return Some(MediaHit::Player(i));
            }
        }
    }
    None
}

/// `s` cut to fit `most` pixels, with "…" when it was too long.
fn fit(g: &mut Canvas, s: &str, px: u8, most: f32) -> String {
    if g.width(s, px) <= most {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect();
        if g.width(&format!("{}…", t.trim_end()), px) <= most {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    let t: String = chars[..lo].iter().collect();
    format!("{}…", t.trim_end())
}

/// The media card's rows: the tabs; the cover with the title and who's
/// playing it (a new track slides in from the side); the seek bar; the
/// buttons; and the players with the volume. Each rises in after the one
/// before.
#[allow(clippy::too_many_arguments)]
fn media_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    md: &Playing,
    cards: &Cards,
    tabs: &Tabs,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&tiny_skia::Mask>,
) {
    let (motion, t) = (tabs.motion, tabs.t);
    let centre = (ox + MEDIA.0 / 2., oy + MEDIA.1 / 2.);
    let tone = rgb(md.tone);
    let row = |i: usize| island.row(Mode::Media, i, now, motion);
    put(out, g, (row(0), 0.), centre, mask, &mut |c| {
        let (tx, ty) = tabs_at(Mode::Media, tabs.count, true);
        draw_tabs(c, k, tabs, Mode::Media, (ox + tx, oy + ty));
    });
    let how = match cards.swap {
        Some((p, dir)) if p < 1. => {
            let e = super::island::ease(p);
            (row(1) * e, dir * 26. * (1. - e))
        }
        _ => (row(1), 0.),
    };
    put(out, g, how, centre, mask, &mut |c| {
        let (size, top) = COVER;
        let (cx, cy) = (ox + 18., oy + top);
        c.rect(
            cx,
            cy + 4.,
            size,
            size,
            14.,
            Color {
                a: 0.25,
                ..Color::BLACK
            },
        );
        match &md.art {
            Some(art) => {
                let (w, h) = (c.img.width() as i32, c.img.height() as i32);
                let clip = rounded_mask(w, h, cx, cy, size, size, 14.);
                let s = size / art.width() as f32;
                c.img.draw_pixmap(
                    0,
                    0,
                    art.as_ref(),
                    &tiny_skia::PixmapPaint {
                        quality: tiny_skia::FilterQuality::Bilinear,
                        ..Default::default()
                    },
                    Transform::from_translate(cx, cy).pre_scale(s, s),
                    clip.as_ref(),
                );
            }
            None => {
                c.rect(cx, cy, size, size, 14., mix(k.chip, tone, 0.3));
                bars(c, cx + size / 2., cy + size / 2., size * 0.8, md, t, motion);
            }
        }
        let text_x = ox + 18. + size + 14.;
        let room = MEDIA.0 - (text_x - ox) - 18. - 34.;
        let title = if md.title.is_empty() {
            md.app.as_str()
        } else {
            md.title.as_str()
        };
        c.bold = true;
        let title = fit(c, title, 15, room);
        c.text(&title, text_x as i32, (oy + top + 22.) as i32, 15, k.text);
        c.bold = false;
        let by: Vec<&str> = [md.artist.as_str(), md.app.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty() && *s != title)
            .collect();
        let by = fit(c, &by.join(" · "), 12, room);
        c.text(&by, text_x as i32, (oy + top + 43.) as i32, 12, k.secondary);
        bars(c, ox + MEDIA.0 - 32., oy + top + 32., 30., md, t, motion);
    });
    let at = md.position(now);
    put(out, g, (row(2), 0.), centre, mask, &mut |c| {
        let (a, b, line) = SEEK;
        let y = oy + line;
        c.text(
            &clock_time(at),
            (ox + 18.) as i32,
            y as i32,
            11,
            k.secondary,
        );
        let Some(length) = md.length else {
            return;
        };
        let left = format!("-{}", clock_time(length.saturating_sub(at)));
        let lw = c.width(&left, 11);
        c.text(
            &left,
            (ox + MEDIA.0 - 18. - lw) as i32,
            y as i32,
            11,
            k.secondary,
        );
        let len = b - a;
        c.rect(ox + a, y - 2.5, len, 5., 2.5, faint(0.12));
        let frac = (at.as_secs_f32() / length.as_secs_f32().max(0.001)).clamp(0., 1.);
        if frac > 0. {
            c.rect(ox + a, y - 2.5, (len * frac).max(5.), 5., 2.5, k.text);
        }
        // Under the pointer, a knob at where it is.
        if md.can_seek && matches!(cards.media_hover, Some(MediaHit::Seek(_))) {
            c.circle(ox + a + len * frac, y, 6., Color::WHITE);
        }
    });
    put(out, g, (row(3), 0.), centre, mask, &mut |c| {
        let (line, step) = BUTTONS;
        let (mid, y) = (ox + MEDIA.0 / 2., oy + line);
        let dim = Color { a: 0.35, ..k.text };
        let prev = if md.can_prev { k.text } else { dim };
        let next = if md.can_next { k.text } else { dim };
        let lit = |h: MediaHit| cards.media_hover == Some(h);
        if lit(MediaHit::Previous) && md.can_prev {
            c.circle(mid - step, y, 17., faint(0.12));
        }
        if lit(MediaHit::Next) && md.can_next {
            c.circle(mid + step, y, 17., faint(0.12));
        }
        c.circle(
            mid,
            y,
            22.,
            faint(if lit(MediaHit::Toggle) { 0.22 } else { 0.14 }),
        );
        // Previous: a bar and a triangle pointing left.
        let x = mid - step;
        c.rect(x - 7., y - 6., 2.6, 12., 1.2, prev);
        c.poly_masked(
            &[(x + 7., y - 6.5), (x + 7., y + 6.5), (x - 4., y)],
            prev,
            None,
        );
        // Next: the same, pointing right.
        let x = mid + step;
        c.rect(x + 4.4, y - 6., 2.6, 12., 1.2, next);
        c.poly_masked(
            &[(x - 7., y - 6.5), (x - 7., y + 6.5), (x + 4., y)],
            next,
            None,
        );
        // Play or pause, larger.
        if md.playing {
            c.rect(mid - 6., y - 7.5, 4.4, 15., 1.4, k.text);
            c.rect(mid + 1.6, y - 7.5, 4.4, 15., 1.4, k.text);
        } else {
            c.poly_masked(
                &[(mid - 4.5, y - 8.), (mid - 4.5, y + 8.), (mid + 8.5, y)],
                k.text,
                None,
            );
        }
    });
    put(out, g, (row(4), 0.), centre, mask, &mut |c| {
        let y = oy + CHIPS_Y;
        c.rect(ox + 18., y - 24., MEDIA.0 - 36., 1., 0., faint(0.07));
        for (i, label, x, w) in chips(c, cards.players) {
            let p = &cards.players[i];
            let on = p.name == md.player;
            let hot = cards.media_hover == Some(MediaHit::Player(i));
            let fill = faint(match (on, hot) {
                (true, _) => 0.16,
                (false, true) => 0.12,
                _ => 0.07,
            });
            c.rect(ox + x, y - 12., w, 24., 12., fill);
            let square = if on { md.tone } else { p.tone };
            c.rect(ox + x + 4., y - 8., 16., 16., 5., rgb(square));
            let ink = if on {
                k.text
            } else {
                mix(k.secondary, k.text, 0.4)
            };
            c.text(&label, (ox + x + 26.) as i32, y as i32, 12, ink);
        }
        // The volume: a little speaker and its slider.
        let (vx, vw) = VOLUME;
        let sx = ox + vx - 13.;
        let ink = k.secondary;
        c.rect(sx - 4., y - 2.5, 3., 5., 0.8, ink);
        c.poly_masked(
            &[
                (sx - 1.5, y - 2.5),
                (sx + 3., y - 6.),
                (sx + 3., y + 6.),
                (sx - 1.5, y + 2.5),
            ],
            ink,
            None,
        );
        c.rect(ox + vx, y - 2., vw, 4., 2., faint(0.12));
        if let Some(v) = md.volume.filter(|v| *v > 0.) {
            let shown = mix(k.secondary, k.text, 0.5);
            c.rect(ox + vx, y - 2., (vw * v as f32).max(4.), 4., 2., shown);
            if matches!(cards.media_hover, Some(MediaHit::Volume(_))) {
                c.circle(ox + vx + vw * v as f32, y, 5., Color::WHITE);
            }
        }
    });
}

/// What the calendar card shows: the month on screen and the day picked,
/// and which month arrow the pointer is over (`-1`, `1`, or `0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    /// The first of the month shown.
    pub month: NaiveDate,
    pub pick: NaiveDate,
    pub hover: i8,
}

impl Calendar {
    /// This month, with today picked.
    pub fn today(date: NaiveDate) -> Self {
        Self {
            month: date.with_day(1).unwrap_or(date),
            pick: date,
            hover: 0,
        }
    }
    /// The month `by` months from the one shown, kept between a year back
    /// and the month of `today`.
    pub fn turn(self, by: i32, today: NaiveDate) -> Self {
        let latest = Self::today(today).month;
        let earliest = latest
            .checked_sub_months(chrono::Months::new(12))
            .unwrap_or(latest);
        let month = if by < 0 {
            self.month.checked_sub_months(chrono::Months::new(1))
        } else {
            self.month.checked_add_months(chrono::Months::new(1))
        }
        .unwrap_or(self.month)
        .clamp(earliest, latest);
        Self { month, ..self }
    }
    fn can_turn(self, by: i32, today: NaiveDate) -> bool {
        self.turn(by, today).month != self.month
    }
}

/// The calendar card's layout, from its top left: the month's title line,
/// the arrows' centres, the weekday letters, the grid's top and one cell
/// with the room after it, and where the day's column starts.
const TITLE_Y: f32 = 26.;
const ARROWS: (f32, f32) = (218., 246.);
const LETTERS_Y: f32 = 50.;
const GRID: (f32, f32, f32, f32, f32) = (18., 60., 32., 30., 4.);
const GRID_ROW_GAP: f32 = 2.;
const RIGHT: f32 = 292.;

/// What a click on the calendar card lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalHit {
    Previous,
    Next,
    Day(NaiveDate),
}

fn cal_left(capsule: Shape) -> f32 {
    use super::island::CAL;
    (GROWN_W as f32 / 2. + capsule.x - CAL.0 / 2.).clamp(0., GROWN_W as f32 - CAL.0)
}

/// Which column a weekday (`0` = Monday) takes, the week starting on `start`.
fn column(weekday: u32, start: u8) -> u32 {
    (weekday + 7 - u32::from(start)) % 7
}

/// Where day `date` of the month shown sits: its cell's top left.
fn cell(cal: Calendar, start: u8, date: NaiveDate) -> (f32, f32) {
    let (gx, gy, cw, ch, gap) = GRID;
    let lead = column(cal.month.weekday().num_days_from_monday(), start);
    let i = lead + date.day0();
    (
        gx + (i % 7) as f32 * (cw + gap),
        gy + (i / 7) as f32 * (ch + GRID_ROW_GAP),
    )
}

/// What's under `(x, y)` in the grown window, on the open calendar card.
pub fn cal_hit(capsule: Shape, cal: Calendar, start: u8, x: f32, y: f32) -> Option<CalHit> {
    let (lx, ly) = (x - cal_left(capsule), y);
    if (ly - TITLE_Y).abs() < 13. {
        if (lx - ARROWS.0).abs() < 13. {
            return Some(CalHit::Previous);
        }
        if (lx - ARROWS.1).abs() < 13. {
            return Some(CalHit::Next);
        }
    }
    let (_, _, cw, ch, _) = GRID;
    let mut date = cal.month;
    while date.month() == cal.month.month() {
        let (cx, cy) = cell(cal, start, date);
        if (cx..cx + cw).contains(&lx) && (cy..cy + ch).contains(&ly) {
            return Some(CalHit::Day(date));
        }
        date = date.succ_opt()?;
    }
    None
}

/// One day as the calendar shows it, if there's anything to show: today
/// live, the last month from Log time (Attendo's hours where it has them),
/// older days from Attendo's own history.
fn day_log(m: &Clock, sample: &Sample, t: &Totals, date: NaiveDate) -> Option<DayLog> {
    let ago = (sample.date - date).num_days();
    match ago {
        0 => Some(DayLog {
            active: t.active,
            ..sample.days[0]
        }),
        1..=30 => Some(sample.days[ago as usize]),
        31.. => {
            let report = m
                .frame
                .attendo
                .report
                .as_deref()
                .filter(|_| m.frame.attendo.linked)?;
            let day = report.history.iter().find(|d| d.date == date)?;
            Some(DayLog {
                active: day.seconds?,
                uncounted: day.counted == Some(false),
                ..Default::default()
            })
        }
        _ => None,
    }
}

/// A day's share of the weekly goal: spread over the weekdays, or the
/// whole week, as today's need is.
fn daily_goal(m: &Clock) -> u64 {
    let days = if m.frame.prefs.need_weekdays { 5 } else { 7 };
    (m.frame.weekly_goal_secs() / days).max(60)
}

/// "09:12", the local time of a timestamp.
fn hh_mm(at: i64) -> Option<String> {
    use chrono::TimeZone;
    Some(
        chrono::Local
            .timestamp_opt(at, 0)
            .single()?
            .format("%H:%M")
            .to_string(),
    )
}

/// Everything the calendar card is drawn from.
struct Here<'a> {
    m: &'a Clock,
    k: &'a Colors,
    l: &'a Look,
    t: &'a Totals,
    sample: &'a Sample,
    island: &'a Island,
    cal: Calendar,
    wall: chrono::NaiveDateTime,
    tabs: &'a Tabs<'a>,
    at: (f32, f32),
    now: Instant,
}

/// The calendar card's rows, each rising in after the one before: on the
/// left the month, each day with a thin bar of the time logged; on the
/// right the day picked (today, live) and this week.
fn cal_rows(out: &mut Pixmap, g: &mut Canvas, h: &Here, mask: Option<&tiny_skia::Mask>) {
    use super::island::CAL;
    let (m, k, t, sample) = (h.m, h.k, h.t, h.sample);
    let motion = m.frame.prefs.motion;
    let (w, hh) = (out.width() as i32, out.height() as i32);
    let (ox, oy) = h.at;
    let centre = (ox + CAL.0 / 2., oy + CAL.1 / 2.);
    let today = sample.date;
    let start = t.week.slots[0].weekday;
    let warm = h.l.tone;
    let good = mix(k.success, Color::WHITE, 0.12);
    let faint = |a: f32| Color { a, ..Color::WHITE };
    let mut row = |i: usize, draw: &mut dyn FnMut(&mut Canvas)| {
        let a = h.island.row(Mode::Card, i, h.now, motion);
        if a > 0. {
            let mut c = Canvas::new(&mut *g.fonts, w, hh);
            draw(&mut c);
            lay_soft(out, &c.img, a, centre, 6., false, mask);
        }
    };
    let daily = daily_goal(m);
    let pick = h.cal.pick;
    let picked = day_log(m, sample, t, pick).filter(|_| pick <= today);
    let target = if pick == today {
        need(m, t).unwrap_or(daily)
    } else {
        daily
    };
    let rx = ox + RIGHT;
    let rw = CAL.0 - RIGHT - 18.;

    // The month's name and its arrow buttons, the tabs; the day's big line.
    row(0, &mut |c| {
        let tabs = h.tabs;
        let (tx, ty) = tabs_at(Mode::Card, tabs.count, tabs.media.is_some());
        draw_tabs(c, k, tabs, Mode::Card, (ox + tx, oy + ty));
        c.text(
            &h.cal.month.format("%B %Y").to_string(),
            (ox + GRID.0) as i32,
            (oy + TITLE_Y) as i32,
            14,
            k.text,
        );
        for (by, x) in [(-1, ARROWS.0), (1, ARROWS.1)] {
            let on = h.cal.can_turn(by, today);
            let hot = on && h.cal.hover == by as i8;
            let (cx, cy, d) = (ox + x, oy + TITLE_Y, by as f32 * 2.6);
            // A round button: lit under the pointer, empty when it can't go.
            if on {
                let fill = faint(if hot { 0.2 } else { 0.08 });
                c.rect(cx - 12., cy - 12., 24., 24., 12., fill);
            }
            let col = match (on, hot) {
                (true, true) => k.text,
                (true, false) => k.secondary,
                _ => faint(0.18),
            };
            c.outline(
                &[(cx - d, cy - 5.), (cx + d, cy), (cx - d, cy + 5.)],
                1.7,
                col,
            );
        }
        let big = match (pick == today, picked) {
            (true, _) => h.wall.format("%H:%M").to_string(),
            (false, Some(d)) if d.active > 0 => format_hm(d.active, true),
            _ => "—".to_owned(),
        };
        c.text(&big, rx as i32, (oy + 64.) as i32, 34, k.text);
        let mut line = pick.format("%A, %B %-d").to_string();
        if picked.is_some_and(|d| d.uncounted) {
            line.push_str("  ·  not counted");
        }
        c.text(&line, rx as i32, (oy + 94.) as i32, 13, k.secondary);
    });

    // The weekday letters; the day's time against its share of the goal.
    row(1, &mut |c| {
        let (gx, _, cw, _, gap) = GRID;
        for col in 0..7u32 {
            let weekday = (u32::from(start) + col) % 7;
            let letter = &WEEKDAY_NAMES[weekday as usize][..1];
            let x = ox + gx + col as f32 * (cw + gap) + cw / 2.;
            c.center(letter, x as i32, (oy + LETTERS_Y) as i32, 11, k.secondary);
        }
        let label = match (pick == today, picked) {
            (true, _) => "Today",
            (false, Some(_)) => "Logged",
            _ if pick > today => "Not yet",
            _ => "No time logged",
        };
        let y = oy + 120.;
        c.text(label, rx as i32, y as i32, 13, k.text);
        if let Some(d) = picked {
            let of = format!("of {}", format_hm(target, false).replace("h 0m", "h"));
            let ow = c.width(&of, 12);
            let value = format_hm(d.active, true);
            let vw = c.width(&value, 13);
            c.text(&of, (rx + rw - ow) as i32, y as i32, 12, k.secondary);
            c.text(
                &value,
                (rx + rw - ow - 6. - vw) as i32,
                y as i32,
                13,
                k.text,
            );
            let by = y + 12.;
            c.rect(rx, by, rw, 7., 3.5, faint(0.12));
            let frac = (d.active as f32 / target.max(1) as f32).min(1.);
            if frac > 0. {
                let tone = if d.active >= target { good } else { warm };
                c.rect(rx, by, (rw * frac).max(7.), 7., 3.5, tone);
            }
        }
    });

    // The days; three tiles about the day picked.
    row(2, &mut |c| {
        let (_, _, cw, ch, _) = GRID;
        let mut date = h.cal.month;
        while date.month() == h.cal.month.month() {
            let (cx, cy) = cell(h.cal, start, date);
            let (x, y) = (ox + cx, oy + cy);
            if date == pick {
                c.rect(x, y, cw, ch, 9., faint(0.12));
            }
            if date == today {
                c.ring(x, y, cw, ch, 9., 1.2, warm);
            }
            let future = date > today;
            let number = if future { k.secondary } else { k.text };
            c.center(
                &date.day().to_string(),
                (x + cw / 2.) as i32,
                (y + 12.) as i32,
                12,
                number,
            );
            if let Some(d) = day_log(m, sample, t, date).filter(|d| !future && d.active > 0) {
                let (bx, by) = (x + cw / 2. - 8., y + 21.);
                c.rect(bx, by, 16., 3., 1.5, faint(0.12));
                let frac = (d.active as f32 / daily as f32).min(1.);
                let tone = if d.uncounted {
                    faint(0.4)
                } else if d.active >= daily {
                    good
                } else {
                    warm
                };
                c.rect(bx, by, (16. * frac).max(3.), 3., 1.5, tone);
            }
            let Some(next) = date.succ_opt() else { break };
            date = next;
        }
        if let Some(d) = picked {
            let short = |s: u64| if s == 0 { "0m".to_owned() } else { short_hm(s) };
            let first = d.first.and_then(hh_mm).unwrap_or_else(|| "—".to_owned());
            let locked = if pick + chrono::Days::new(30) >= today {
                short(d.locked)
            } else {
                "—".to_owned()
            };
            let gap = match (pick == today, d.active >= target) {
                (true, true) => ("Target", "Done".to_owned()),
                (true, false) => ("To go", short(target - d.active)),
                (false, true) => ("Over", short(d.active - target)),
                (false, false) => ("Short", short(target - d.active)),
            };
            let tiles = [gap, ("Locked", locked), ("First in", first)];
            let tw = (rw - 14.) / 3.;
            let y = oy + 148.;
            for (i, (label, value)) in tiles.iter().enumerate() {
                let tx = rx + i as f32 * (tw + 7.);
                c.rect(tx, y, tw, 48., 11., faint(0.07));
                c.text(label, tx as i32 + 10, (y + 15.) as i32, 11, k.secondary);
                c.text(value, tx as i32 + 10, (y + 33.) as i32, 13, k.text);
            }
        }
    });

    // This week: its total against the goal, and a bar for each day.
    row(3, &mut |c| {
        let goal = m.frame.weekly_goal_secs();
        let y = oy + 216.;
        c.text("This week", rx as i32, y as i32, 12, k.secondary);
        let of = format!(
            "of {}  ·  {}%",
            format_hm(goal, false).replace("h 0m", "h"),
            t.percent
        );
        let ow = c.width(&of, 12);
        let total = format_hm(t.week.total_secs, true);
        let tw = c.width(&total, 13);
        c.text(&of, (rx + rw - ow) as i32, y as i32, 12, k.secondary);
        c.text(
            &total,
            (rx + rw - ow - 6. - tw) as i32,
            y as i32,
            13,
            k.text,
        );
        let col = rw / 7.;
        let base = oy + 258.;
        for (i, slot) in t.week.slots.iter().enumerate() {
            let cx = rx + col * (i as f32 + 0.5);
            let frac = (slot.active_secs as f32 / daily as f32).min(1.);
            let bh = (24. * frac).max(3.);
            let tone = match slot.status {
                DayStatus::Today => warm,
                DayStatus::Upcoming => faint(0.08),
                _ if slot.active_secs >= daily => good,
                _ => faint(0.28),
            };
            c.rect(cx - 9., base - bh, 18., bh, 4., tone);
            let letter = &WEEKDAY_NAMES[usize::from(slot.weekday) % 7][..1];
            c.center(letter, cx as i32, (base + 13.) as i32, 11, k.secondary);
        }
    });
}

/// "35m" under an hour, "3h 05m" from there.
fn short_hm(secs: u64) -> String {
    if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format_hm(secs, true)
    }
}

pub fn notice(fonts: &mut Fonts, remaining: u64, testing: bool, m: &Clock) -> Pixmap {
    let k = palette(m);
    let mut g = Canvas::new(fonts, 328, 80);
    g.rect(0., 0., 328., 80., 21., mix(k.window, k.danger, 0.5));
    g.rect(1., 1., 326., 78., 20., mix(k.window, k.danger, 0.08));
    g.rect(16., 18., 44., 44., 22., k.tint(k.danger));
    g.icon(Icon::AlertCircle, 38, 40, 22, k.danger);
    g.text(&format!("Idle reminder · {remaining}s"), 76, 28, 17, k.text);
    g.text(
        if testing {
            "Test only. No lock scheduled."
        } else {
            "Move the pointer to dismiss."
        },
        76,
        53,
        13,
        k.secondary,
    );
    g.img
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list card as the island would draw it, from a tray.
    fn list<'a>(
        t: &'a super::super::notify::Tray,
        groups: &'a [Group],
        scroll: f32,
        going: &'a [(u64, f32)],
        leaving: &'a [(String, f32)],
    ) -> List<'a> {
        List {
            items: &t.list,
            groups,
            open: &t.open,
            unfold: &[],
            leaving,
            going,
            coming: &[],
            full: &t.full,
            swipe: None,
            scroll,
            dnd_line: 0.,
            hover: None,
            wall: std::time::SystemTime::now(),
        }
    }

    #[test]
    fn a_notification_s_picture_stands_in_for_its_app_s_tile() {
        let mut fonts = Fonts::new();
        let blue = image::RgbaImage::from_pixel(8, 8, image::Rgba([20, 90, 230, 255]));
        let mut data = std::io::Cursor::new(Vec::new());
        blue.write_to(&mut data, image::ImageFormat::Png).unwrap();
        let mut n = Notice::example("Discord", "Mouad", "hi");
        n.picture = super::super::picture::from_bytes(&data.into_inner());
        let mut c = Canvas::new(&mut fonts, 40, 40);
        face(&mut c, &n, 0., 0., 34.);
        let at = |c: &Canvas, x: u32, y: u32| {
            let p = c.img.pixel(x, y).unwrap();
            [p.red(), p.green(), p.blue(), p.alpha()]
        };
        // The picture in the middle, round (its corner is empty), and the
        // app's tile in the bottom right.
        assert_eq!(at(&c, 12, 12), [20, 90, 230, 255]);
        assert_eq!(at(&c, 1, 1)[3], 0);
        let t = n.tone;
        assert_eq!(at(&c, 34, 27), [t[0], t[1], t[2], 255]);
        // Without a picture, the app's tile.
        n.picture = None;
        let mut c = Canvas::new(&mut fonts, 40, 40);
        face(&mut c, &n, 0., 0., 34.);
        assert_eq!(at(&c, 4, 12), [t[0], t[1], t[2], 255]);
    }

    #[test]
    fn the_notification_list_lays_out_and_takes_clicks() {
        use super::super::notify::{Action, Gtk, Tray};
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let left = card_left(capsule, LIST_W);
        let mut fonts = Fonts::new();
        let now = Instant::now();
        let mut t = Tray::default();
        let mut mail = Notice::example("Software", "Updates ready", "3 to install");
        mail.gtk = Some(Gtk {
            app_id: "org.gnome.Software".into(),
            default: Action {
                name: None,
                target: None,
            },
            buttons: vec![(
                "Install".into(),
                Action {
                    name: Some("install".into()),
                    target: None,
                },
            )],
        });
        t.add(mail, now, true);
        t.add(
            Notice::example("Chat", "Saad", &"a long message ".repeat(20)),
            now,
            true,
        );
        for i in 0..4 {
            t.add(
                Notice::example("Chat", &format!("Ana {i}"), "hi"),
                now,
                true,
            );
        }
        let groups = t.groups();
        assert_eq!(groups[0].app, "Chat");
        let laid = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &[]));
        let chat = &laid.groups[0];
        assert_eq!(chat.notes.len(), SHOW, "the newest few");
        assert_eq!(chat.more.map(|(_, n, open)| (n, open)), Some((2, false)));
        let hit = |laid: &Laid, scroll: f32, x: f32, y: f32| {
            notes_hit(laid, capsule, true, scroll, left + x, y)
        };
        // Where a part of the list is, on the card.
        let at = |laid: &Laid, y: f32| laid.top + y;
        let first = &chat.notes[0];
        assert_eq!(
            hit(&laid, 0., SIDE + 120., at(&laid, first.y + 20.)),
            Some(NoteHit::Open(0, 0))
        );
        assert_eq!(
            hit(&laid, 0., SIDE + ROW_W - 19., at(&laid, first.y + 19.)),
            Some(NoteHit::Dismiss(0, 0))
        );
        assert_eq!(
            hit(&laid, 0., SIDE + ROW_W - 20., at(&laid, chat.y + 10.)),
            Some(NoteHit::ClearApp(0))
        );
        assert_eq!(hit(&laid, 0., SIDE + 40., at(&laid, chat.y + 10.)), None);
        let (more_y, ..) = chat.more.unwrap();
        assert_eq!(
            hit(&laid, 0., SIDE + 100., at(&laid, more_y + 10.)),
            Some(NoteHit::More(0))
        );
        // The toolbar: Do not disturb, and Clear all only with something to
        // clear.
        let y = TOOLS.0 + 10.;
        assert_eq!(hit(&laid, 0., laid.dnd.0 + 5., y), Some(NoteHit::Dnd));
        assert_eq!(hit(&laid, 0., laid.clear.0 + 5., y), Some(NoteHit::Clear));
        assert_eq!(
            notes_hit(&laid, capsule, false, 0., left + laid.clear.0 + 5., y),
            None
        );
        assert!(laid.dnd.0 + laid.dnd.1 < laid.clear.0, "side by side");
        // The long one has more to read: its chevron opens all of it.
        let long = groups[0]
            .items
            .iter()
            .position(|&k| t.list[k].title == "Saad")
            .unwrap();
        assert!(long >= SHOW, "tucked away for now");
        t.toggle_group("Chat");
        let laid = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &[]));
        assert_eq!(laid.groups[0].notes.len(), 5, "unfolded, all of them");
        let saad = &laid.groups[0].notes[long];
        assert!(saad.more_text && saad.lines.len() == 2);
        assert_eq!(
            hit(
                &laid,
                0.,
                SIDE + ROW_W - 19.,
                at(&laid, saad.y + saad.h - 19.)
            ),
            Some(NoteHit::Expand(0, long))
        );
        let short_h = saad.h;
        t.toggle_full(saad.key);
        let laid = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &[]));
        let saad = &laid.groups[0].notes[long];
        assert!(saad.lines.len() > 2 && saad.h > short_h + LINE_H);
        // Taller than the card can be: it scrolls, and says how many wait.
        assert!(laid.content > laid.view);
        assert!(laid.h <= super::super::island::GROWN_H as f32 - 8.);
        assert!(laid.below > 0);
        let (bx, by, bw, _) = below_chip(&laid);
        assert_eq!(hit(&laid, 0., bx + bw / 2., by + 5.), Some(NoteHit::Below));
        // Scrolled to the end: the app's button on the last one.
        let end = laid.most_scroll();
        let laid = list_layout(&mut fonts, &list(&t, &groups, end, &[], &[]));
        assert_eq!(laid.below, 0);
        let sw = &laid.groups[1];
        let n = &sw.notes[0];
        let (_, bx, bw) = &n.buttons[0];
        let y = at(&laid, n.y + n.buttons_y + 5.) - end;
        assert_eq!(
            hit(&laid, end, SIDE + bx + bw / 2., y),
            Some(NoteHit::Button(1, 0, 0))
        );
        // One gone gives up its room; so does a group gone.
        let key = laid.groups[0].notes[0].key;
        let gone = [(key, 1.)];
        let less = list_layout(&mut fonts, &list(&t, &groups, 0., &gone, &[]));
        assert_eq!(less.groups[0].notes[0].h, 0.);
        assert!(less.content < laid.content);
        let leaving = [("Chat".to_owned(), 1.)];
        let less = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &leaving));
        assert!(less.content < laid.content / 2.);
        // Nothing to show: the card says so.
        let empty = Tray::default();
        let laid = list_layout(&mut fonts, &list(&empty, &[], 0., &[], &[]));
        assert_eq!(laid.h, VIEW_TOP + EMPTY_H);
        assert_eq!(
            ago(
                std::time::SystemTime::UNIX_EPOCH,
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(7300)
            ),
            "2h"
        );
    }

    #[test]
    fn every_page_s_tabs_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        for page in [Mode::Card, Mode::Notices, Mode::Media] {
            let (tx, ty) = tabs_at(page, 3, true);
            let left = page_left(capsule, page) + tx;
            for (m, x, w) in tab_rects(3, true) {
                assert_eq!(
                    tab_hit(capsule, page, 3, true, left + x + w / 2., ty + 13.),
                    Some(m),
                    "{m:?} on {page:?}"
                );
            }
            assert_eq!(tab_hit(capsule, page, 3, true, left + 10., ty + 40.), None);
        }
        // Without anything playing there's no Media tab.
        assert_eq!(tab_rects(0, false).len(), 2);
        // The calendar's tabs end at its right, clear of the month arrows.
        let (tx, _) = tabs_at(Mode::Card, 9, true);
        assert_eq!(tx + tabs_w(9, true), super::super::island::CAL.0 - 18.);
        assert!(tx > ARROWS.1 + 12., "{tx}");
    }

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
        let buttons = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &n, 2, true);
        let hits: Vec<_> = buttons.iter().map(|b| b.0).collect();
        assert_eq!(hits, [BannerHit::Open, BannerHit::Read, BannerHit::Next]);
        assert_eq!(buttons[1].1, "Dismiss");
        for (hit, _, x, w) in &buttons {
            assert_eq!(
                banner_hit(&mut fonts, capsule, &n, 2, true, left + x + w / 2., y),
                Some(*hit)
            );
        }
        // A GTK app's: Open runs its action, and its own button comes
        // next; with too many for the line, that button gives way.
        let mut gtk = n.clone();
        gtk.gtk = Some(super::super::notify::Gtk {
            app_id: "org.example.Chat".into(),
            default: super::super::notify::Action {
                name: None,
                target: None,
            },
            buttons: vec![(
                "Reply".into(),
                super::super::notify::Action {
                    name: Some("reply".into()),
                    target: None,
                },
            )],
        });
        let b = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &gtk, 0, false);
        let hits: Vec<_> = b.iter().map(|b| b.0).collect();
        assert_eq!(
            hits,
            [BannerHit::Open, BannerHit::Button(0), BannerHit::Read]
        );
        gtk.app = "A very long application name indeed".into();
        let b = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &gtk, 9, false);
        assert!(b.iter().all(|(_, _, x, w)| x + w <= NOTICE.0 - 14.));
        // No window to open and none waiting: only Dismiss.
        let only = full_buttons(&mut Canvas::new(&mut fonts, 1, 1), &n, 0, false);
        assert_eq!(only.len(), 1);
        assert_eq!(
            banner_hit(&mut fonts, capsule, &n, 0, false, left + 200., 30.),
            Some(BannerHit::Banner)
        );
        assert_eq!(
            banner_hit(&mut fonts, capsule, &n, 0, false, left - 4., 30.),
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
    fn the_media_card_s_buttons_seek_bar_and_players_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let mut fonts = Fonts::new();
        let players = [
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
        ];
        let mut hit = |x, y| media_hit(&mut fonts, capsule, &players, x, y);
        let left = media_left(capsule);
        let mid = left + MEDIA.0 / 2.;
        let (line, step) = BUTTONS;
        assert_eq!(hit(mid, line), Some(MediaHit::Toggle));
        assert_eq!(hit(mid - step, line + 5.), Some(MediaHit::Previous));
        assert_eq!(hit(mid + step, line - 5.), Some(MediaHit::Next));
        let (a, b, y) = SEEK;
        assert_eq!(hit(left + (a + b) / 2., y), Some(MediaHit::Seek(0.5)));
        assert_eq!(hit(left + a - 30., y), None, "the time isn't the bar");
        assert_eq!(hit(mid, 70.), None, "the title takes no click");
        let (vx, vw) = VOLUME;
        assert_eq!(
            hit(left + vx + vw / 2., CHIPS_Y),
            Some(MediaHit::Volume(0.5))
        );
        let laid = chips(&mut Canvas::new(&mut Fonts::new(), 1, 1), &players);
        assert_eq!(laid.len(), 2);
        assert!(laid[1].1.ends_with("paused"));
        let (_, _, x, w) = &laid[1];
        let mut fonts = Fonts::new();
        assert_eq!(
            media_hit(&mut fonts, capsule, &players, left + x + w / 2., CHIPS_Y),
            Some(MediaHit::Player(1))
        );
        assert!(x + w < vx, "the chips stop short of the volume");
        // The bubble sits just right of the capsule, as tall as it.
        let b = bubble_shape(capsule);
        assert_eq!((b.w, b.h), (28., 28.));
        assert_eq!(b.x - b.w / 2., capsule.w / 2. + BUBBLE_GAP);
        assert_eq!(marks_w(Marks::default()), 0.);
        assert!(
            marks_w(Marks {
                dot: true,
                moon: true
            }) > marks_w(Marks {
                dot: true,
                moon: false
            })
        );
    }

    #[test]
    fn the_calendar_turns_months_and_picks_days() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let today = d(2026, 12, 14);
        let cal = Calendar::today(today);
        assert_eq!((cal.month, cal.pick), (d(2026, 12, 1), today));
        assert_eq!(cal.turn(1, today), cal, "never past this month");
        assert_eq!(cal.turn(-1, today).month, d(2026, 11, 1));
        let mut far = cal;
        for _ in 0..20 {
            far = far.turn(-1, today);
        }
        assert_eq!(far.month, d(2025, 12, 1), "a year back at most");
        assert!(!far.can_turn(-1, today) && far.can_turn(1, today));

        // December 2026 starts on a Tuesday: with Monday first it's in the
        // second column.
        assert_eq!(
            cell(cal, 0, d(2026, 12, 1)),
            (GRID.0 + GRID.2 + GRID.4, GRID.1)
        );
        // With Sunday first, the third.
        assert_eq!(
            cell(cal, 6, d(2026, 12, 1)).0,
            GRID.0 + 2. * (GRID.2 + GRID.4)
        );
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let left = cal_left(capsule);
        let (x, y) = cell(cal, 0, d(2026, 12, 14));
        assert_eq!(
            cal_hit(capsule, cal, 0, left + x + 10., y + 10.),
            Some(CalHit::Day(d(2026, 12, 14)))
        );
        assert_eq!(
            cal_hit(capsule, cal, 0, left + ARROWS.0, TITLE_Y),
            Some(CalHit::Previous)
        );
        assert_eq!(
            cal_hit(capsule, cal, 0, left + ARROWS.1 + 2., TITLE_Y - 3.),
            Some(CalHit::Next)
        );
        assert_eq!(cal_hit(capsule, cal, 0, left + RIGHT + 40., 100.), None);
    }
}
