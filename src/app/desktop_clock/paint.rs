//! Software drawing shared by the clock's small ARGB windows.
use super::island::{Alert, Island, Mode, Shape, BUBBLE_GAP, GROWN_W, LIST_W, MEDIA, NOTICE};
use super::media::{clock_time, Playing};
use super::model::*;
use super::notify::{Notice, ROWS};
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
}
impl<'a> Canvas<'a> {
    fn new(fonts: &'a mut Fonts, w: i32, h: i32) -> Self {
        Self {
            img: Pixmap::new(w as u32, h as u32).unwrap(),
            fonts,
        }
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
    fn arc(&mut self, fraction: f32, color: Color) {
        if fraction <= 0. {
            return;
        }
        let pts: Vec<_> = (0..=96)
            .map(|i| {
                let a = i as f32 / 96. * TAU * fraction;
                (310. + 39. * a.sin(), 124. - 39. * a.cos())
            })
            .collect();
        self.outline(&pts, 6.5, color)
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
        let weight = if matches!(px, 11 | 15 | 17) {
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

/// The panel over the frosted screen behind it.
pub fn over_frost(backdrop: &Pixmap, panel: Pixmap, opacity: f32) -> Pixmap {
    let (w, h) = (panel.width() as i32, panel.height() as i32);
    let mask = rounded_mask(w, h, 1., 1., w as f32 - 2., h as f32 - 2., 21.);
    let mut out = frost(backdrop, w, h, mask.as_ref(), opacity);
    lay(&mut out, &panel, 1., None);
    out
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
    /// How wide the capsule and the alert want to be.
    pub compact_w: f32,
    pub alert_w: f32,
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
    let compact_w = if clock.is_some() {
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
        compact_w,
        alert_w: alert_w.clamp(220., GROWN_W as f32 - 8.),
    }
}

/// Where the capsule's left edge is: centred on the top bar. Docked, it
/// covers the desktop's own clock, wider than it either way.
fn capsule_left(iw: f32) -> f32 {
    (PILL_W as f32 - iw) / 2.
}

/// The capsule's own content between `x0` and `x0 + iw`: the clock, a thin
/// line, the gauge and the timer; or, without the clock, gauge and timer
/// centred.
#[allow(clippy::too_many_arguments)]
fn compact_content(
    g: &mut Canvas,
    k: &Colors,
    l: &Look,
    x0: f32,
    iw: f32,
    cy: f32,
    phase: Option<f32>,
) {
    let tw = g.width(&l.timer, 14);
    let nw = if l.note.is_empty() {
        0.
    } else {
        6. + g.width(l.note, 12)
    };
    let left = match &l.clock {
        Some(clock) => {
            g.text(clock, (x0 + PAD) as i32, cy as i32, 14, k.text);
            let line = x0 + PAD + l.clock_w + GAP;
            hairline(g, k, line, cy);
            line + 1. + GAP
        }
        None => x0 + iw / 2. - (9.5 + 8. + tw + nw) / 2.,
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

/// What the notifications' bubble shows: how many, and whether any are new.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Badge {
    pub count: usize,
    pub unseen: bool,
}

/// The capsule at the width it has sprung to, in a `PILL_W` window. Returns
/// its shape too, and where the notifications' bubble settles, if it's out.
#[allow(clippy::too_many_arguments)]
pub fn pill(
    m: &Clock,
    fonts: &mut Fonts,
    l: &Look,
    height: i32,
    island: &mut Island,
    media: Option<&Playing>,
    badge: Option<Badge>,
    show_capsule: bool,
    now: Instant,
) -> (Pixmap, Shape, Option<Shape>) {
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
    // The bubbles, drawn first: they spring out from under the capsule.
    // The notifications' one goes after the media one, and under it.
    let out = island.bubble(now, p.motion);
    let media_out = if media.is_some() { out } else { 0. };
    let badge_out = island.badge(now, p.motion);
    let mut badge_place = None;
    if let Some(b) = badge.filter(|_| badge_out > 0.) {
        let count = b.count.to_string();
        let tw = g.width(&count, 12);
        let dot = if b.unseen { 11. } else { 0. };
        let w = (tw + dot + 16.).max(h);
        let place = badge_shape(shape, media_out, w);
        let end = (PILL_W as f32 / 2. + place.x).min(PILL_W as f32 - w / 2. - 1.);
        let start = x0 + iw - w / 2. - 2.;
        let cx = start + (end - start) * badge_out;
        let s = 0.55 + 0.45 * badge_out.min(1.);
        let (bw, bh) = (w * s, h * s);
        g.rect(cx - bw / 2., (h - bh) / 2., bw, bh, bh / 2., fill);
        g.ring(cx - bw / 2., (h - bh) / 2., bw, bh, bh / 2., 1., line);
        let mut c = Canvas::new(&mut *g.fonts, PILL_W, height);
        let left = cx - (dot + tw) / 2.;
        if b.unseen {
            c.rect(left, h / 2. - 3., 6., 6., 3., k.accent);
        }
        let ink = if b.unseen { k.text } else { k.secondary };
        c.text(&count, (left + dot) as i32, (h / 2.) as i32, 12, ink);
        lay(&mut g.img, &c.img, badge_out.clamp(0., 1.), None);
        badge_place = Some(Shape {
            x: end - PILL_W as f32 / 2.,
            ..place
        });
    }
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
    compact_content(&mut layer, &k, l, x0, iw, h / 2., phase);
    let mask = rounded_mask(PILL_W, height, x0, 0., iw, h, r);
    lay(&mut g.img, &layer.img, 1., mask.as_ref());
    (g.img, shape, badge_place)
}

/// Where the notifications' bubble sits, `w` wide: beside the capsule, or
/// after the media bubble as far as that one is out.
pub fn badge_shape(capsule: Shape, media_out: f32, w: f32) -> Shape {
    let d = capsule.h;
    let left = capsule.x + capsule.w / 2. + BUBBLE_GAP + media_out.clamp(0., 1.) * (d + BUBBLE_GAP);
    Shape {
        x: left + w / 2.,
        w,
        h: d,
        r: d / 2.,
    }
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

/// The island grown into an alert or, on a click, into the week's card:
/// one shape that springs from the capsule and back, over frosted glass,
/// its content fading in out of a blur. Returns the picture and the shape's
/// rectangle.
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
    cal: Calendar,
    wall: chrono::NaiveDateTime,
    backdrop: Option<&Pixmap>,
    capsule: Shape,
    now: Instant,
) -> (Pixmap, (f32, f32, f32, f32, f32)) {
    use super::island::{ALERT_H, CAL, GROWN_H};
    let (ew, eh) = (GROWN_W, GROWN_H);
    let docked = capsule.h < 38.;
    let k = island_palette(m, docked);
    let motion = m.frame.prefs.motion;
    // Between the bubble and its card, the bubble stands in for the capsule.
    let from_bubble = island.mode == Mode::Media || island.was == Mode::Media;
    let target = match island.mode {
        Mode::Compact if from_bubble => bubble_shape(capsule),
        Mode::Compact => capsule,
        Mode::Media => Shape {
            x: capsule.x,
            w: MEDIA.0,
            h: MEDIA.1,
            r: 28.,
        },
        Mode::Alert(_) => Shape {
            x: 0.,
            w: l.alert_w,
            h: ALERT_H,
            r: ALERT_H / 2.,
        },
        Mode::Notice => Shape {
            x: capsule.x,
            w: NOTICE.0,
            h: NOTICE.1,
            r: 22.,
        },
        Mode::Notices => Shape {
            x: capsule.x,
            w: LIST_W,
            h: list_h(notes.list.len()),
            r: 24.,
        },
        // Under the capsule's middle.
        Mode::Card => Shape {
            x: capsule.x,
            w: CAL.0,
            h: CAL.1,
            r: 24.,
        },
    };
    let s = island.shape(target, now, motion);
    let (sw, sh) = (s.w.clamp(8., ew as f32 - 2.), s.h.clamp(8., eh as f32));
    let x = (ew as f32 / 2. + s.x - sw / 2.).clamp(1., ew as f32 - 1. - sw);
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
    let banner = if [island.mode, island.was].contains(&Mode::Notice) {
        island.layer(Mode::Notice, now, motion)
    } else {
        0.
    };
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
    if compact > 0. {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        match media.filter(|_| from_bubble) {
            Some(md) => {
                let t = now
                    .saturating_duration_since(island.content_at)
                    .as_secs_f32();
                bars(&mut c, centre.0, centre.1, sw.min(sh), md, t, motion);
            }
            None => compact_content(&mut c, &k, l, x, sw, centre.1, None),
        }
        lay_soft(&mut out, &c.img, compact, centre, 0., true, mask.as_ref());
    }
    if let Some((_, a)) = alert.filter(|(_, a)| *a > 0.) {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        alert_content(&mut c, &k, l, centre.0, centre.1);
        lay_soft(&mut out, &c.img, a, centre, 0., true, mask.as_ref());
    }
    if let Some(n) = notes.banner.filter(|_| banner > 0.) {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        let left = card_left(capsule, NOTICE.0);
        banner_content(&mut c, &k, n, notes, left);
        lay_soft(&mut out, &c.img, banner, centre, 0., true, mask.as_ref());
    }
    if island.row(Mode::Notices, 0, now, motion) > 0. {
        let left = card_left(capsule, LIST_W);
        let size = (LIST_W, list_h(notes.list.len()));
        notice_rows(
            &mut out,
            &mut g,
            &k,
            notes,
            island,
            (left, 0.),
            size,
            now,
            motion,
            mask.as_ref(),
        );
    }
    if let Some(md) = media.filter(|_| island.row(Mode::Media, 0, now, motion) > 0.) {
        let ox = media_left(capsule);
        media_rows(
            &mut out,
            &mut g,
            &k,
            md,
            island,
            (ox, 0.),
            now,
            motion,
            mask.as_ref(),
        );
    }
    if island.row(Mode::Card, 0, now, motion) > 0. {
        let here = Here {
            m,
            k: &k,
            l,
            t,
            sample,
            island,
            cal,
            wall,
            at: (cal_left(capsule), 0.),
            now,
        };
        cal_rows(&mut out, &mut g, &here, mask.as_ref());
    }
    (out, (x, y, sw, sh, r))
}

/// What the notification banner and list show.
pub struct Notes<'a> {
    /// The banner on show (or folding away).
    pub banner: Option<&'a Notice>,
    /// How many wait behind it.
    pub waiting: usize,
    /// Newest first.
    pub list: &'a [std::sync::Arc<Notice>],
    /// The first row shown.
    pub scroll: usize,
    pub dnd: bool,
    /// What the pointer is over on the list.
    pub hover: Option<NoteHit>,
    pub wall: std::time::SystemTime,
}

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb8(r, g, b)
}

/// A card `w` wide in the grown window: under the capsule's middle, kept
/// inside the window.
fn card_left(capsule: Shape, w: f32) -> f32 {
    (GROWN_W as f32 / 2. + capsule.x - w / 2.).clamp(0., GROWN_W as f32 - w)
}

/// How tall the list card is for `n` notifications: up to `ROWS` rows,
/// and a line saying how many more there are.
pub fn list_h(n: usize) -> f32 {
    match n {
        0 => LIST_TOP + 56.,
        n if n > ROWS => LIST_TOP + ROWS as f32 * ROW_H + 26.,
        n => LIST_TOP + n as f32 * ROW_H + 8.,
    }
}

/// The list card's layout: where the rows start and how tall each is, and
/// its two buttons (left edge from the card's right, width) on one line.
const LIST_TOP: f32 = 50.;
const ROW_H: f32 = 52.;
const BUTTONS_Y: (f32, f32) = (17., 24.);
const CLEAR: (f32, f32) = (14. + 74., 74.);
const DND: (f32, f32) = (14. + 74. + 6. + 116., 116.);

/// What a click on the list card lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteHit {
    Dnd,
    Clear,
    /// A notification, by its place in the list.
    Row(usize),
    /// Its ×.
    Dismiss(usize),
}

/// What's under `(x, y)` in the grown window, on the open list card.
pub fn notes_hit(capsule: Shape, len: usize, scroll: usize, x: f32, y: f32) -> Option<NoteHit> {
    let lx = x - card_left(capsule, LIST_W);
    if !(0. ..LIST_W).contains(&lx) {
        return None;
    }
    let (top, bh) = BUTTONS_Y;
    if (top..top + bh).contains(&y) {
        let on = |(from_right, w): (f32, f32)| {
            let a = LIST_W - from_right;
            (a..a + w).contains(&lx)
        };
        if on(CLEAR) {
            return Some(NoteHit::Clear);
        }
        if on(DND) {
            return Some(NoteHit::Dnd);
        }
        return None;
    }
    if y < LIST_TOP {
        return None;
    }
    let row = ((y - LIST_TOP) / ROW_H) as usize;
    let i = scroll + row;
    if row >= ROWS || i >= len {
        return None;
    }
    let cy = LIST_TOP + row as f32 * ROW_H + ROW_H / 2.;
    if (lx - (LIST_W - 32.)).abs() < 13. && (y - cy).abs() < 13. {
        return Some(NoteHit::Dismiss(i));
    }
    Some(NoteHit::Row(i))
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
    c.rect(x, y, size, size, size * 0.3, rgb(n.tone));
    c.center(
        &n.letter(),
        (x + size / 2.) as i32,
        (y + size / 2.) as i32,
        15,
        Color::WHITE,
    );
}

/// A banner's content, its card's left edge at `ox`: the app's tile, the
/// title with the app's name, the text, and how many more wait.
fn banner_content(c: &mut Canvas, k: &Colors, n: &Notice, notes: &Notes, ox: f32) {
    let (w, h) = NOTICE;
    tile(c, n, ox + 12., (h - 34.) / 2., 34.);
    let text_x = ox + 58.;
    let meta = format!("{} · {}", n.app, ago(n.at, notes.wall));
    let meta = fit(c, &meta, 12, 140.);
    let mw = c.width(&meta, 12);
    c.text(&meta, (ox + w - 16. - mw) as i32, 20, 12, k.secondary);
    let title = if n.title.is_empty() { &n.app } else { &n.title };
    let title = fit(c, title, 15, w - 58. - 16. - mw - 10.);
    c.text(&title, text_x as i32, 20, 15, k.text);
    let mut room = w - 58. - 16.;
    if notes.waiting > 0 {
        let more = format!("+{}", notes.waiting);
        let cw = c.width(&more, 11) + 12.;
        let cx = ox + w - 16. - cw;
        c.rect(
            cx,
            39. - 8.,
            cw,
            16.,
            8.,
            Color {
                a: 0.1,
                ..Color::WHITE
            },
        );
        c.center(&more, (cx + cw / 2.) as i32, 39, 11, k.text);
        room -= cw + 8.;
    }
    if !n.body.is_empty() {
        let body = fit(c, &n.body, 12, room);
        c.text(&body, text_x as i32, 39, 12, k.secondary);
    }
}

/// The list card's rows: its title with the buttons, the notifications
/// (each with its × under the pointer), and how many more; each rising in
/// after the one before.
#[allow(clippy::too_many_arguments)]
fn notice_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    notes: &Notes,
    island: &Island,
    (ox, oy): (f32, f32),
    (cw, ch): (f32, f32),
    now: Instant,
    motion: bool,
    mask: Option<&tiny_skia::Mask>,
) {
    let (w, h) = (out.width() as i32, out.height() as i32);
    let centre = (ox + cw / 2., oy + ch / 2.);
    let faint = |a: f32| Color { a, ..Color::WHITE };
    let mut row = |i: usize, draw: &mut dyn FnMut(&mut Canvas)| {
        let a = island.row(Mode::Notices, i, now, motion);
        if a > 0. {
            let mut c = Canvas::new(&mut *g.fonts, w, h);
            draw(&mut c);
            lay_soft(out, &c.img, a, centre, 6., false, mask);
        }
    };
    row(0, &mut |c| {
        let y = oy + BUTTONS_Y.0 + BUTTONS_Y.1 / 2.;
        c.text("Notifications", (ox + 18.) as i32, y as i32, 15, k.text);
        if !notes.list.is_empty() {
            let tw = c.width("Notifications", 15);
            c.text(
                &notes.list.len().to_string(),
                (ox + 18. + tw + 7.) as i32,
                y as i32,
                12,
                k.secondary,
            );
        }
        let button = |c: &mut Canvas, (from_right, bw): (f32, f32), lit: bool, hover: bool| {
            let bx = ox + cw - from_right;
            let fill = match (lit, hover) {
                (true, _) => mix(k.accent, Color::BLACK, 0.55),
                (false, true) => faint(0.16),
                (false, false) => faint(0.08),
            };
            c.rect(
                bx,
                oy + BUTTONS_Y.0,
                bw,
                BUTTONS_Y.1,
                BUTTONS_Y.1 / 2.,
                fill,
            );
            bx
        };
        let bx = button(c, CLEAR, false, notes.hover == Some(NoteHit::Clear));
        c.center(
            "Clear all",
            (bx + CLEAR.1 / 2.) as i32,
            y as i32,
            12,
            k.text,
        );
        let bx = button(c, DND, notes.dnd, notes.hover == Some(NoteHit::Dnd));
        // A dot that lights up while it's on.
        let dot = if notes.dnd { k.accent } else { faint(0.3) };
        c.rect(bx + 12., y - 3., 6., 6., 3., dot);
        let ink = if notes.dnd { k.text } else { k.secondary };
        c.text("Do not disturb", (bx + 24.) as i32, y as i32, 12, ink);
    });
    if notes.list.is_empty() {
        row(1, &mut |c| {
            c.center(
                "No notifications",
                (ox + cw / 2.) as i32,
                (oy + LIST_TOP + 22.) as i32,
                13,
                k.secondary,
            );
        });
        return;
    }
    let shown = notes.list.iter().enumerate().skip(notes.scroll).take(ROWS);
    for (r, (i, n)) in shown.enumerate() {
        row(1 + r, &mut |c| {
            let top = oy + LIST_TOP + r as f32 * ROW_H;
            let hover =
                matches!(notes.hover, Some(NoteHit::Row(j) | NoteHit::Dismiss(j)) if j == i);
            if hover {
                c.rect(ox + 8., top + 1., cw - 16., ROW_H - 2., 12., faint(0.06));
            }
            tile(c, n, ox + 20., top + (ROW_H - 30.) / 2., 30.);
            let text_x = ox + 62.;
            let right = if hover {
                // Its × instead of the time.
                let (x, y) = (ox + cw - 32., top + ROW_H / 2.);
                let lit = notes.hover == Some(NoteHit::Dismiss(i));
                c.rect(
                    x - 11.,
                    y - 11.,
                    22.,
                    22.,
                    11.,
                    faint(if lit { 0.22 } else { 0.12 }),
                );
                c.outline(&[(x - 3.5, y - 3.5), (x + 3.5, y + 3.5)], 1.5, k.text);
                c.outline(&[(x + 3.5, y - 3.5), (x - 3.5, y + 3.5)], 1.5, k.text);
                cw - 48.
            } else {
                let when = ago(n.at, notes.wall);
                let ww = c.width(&when, 11);
                c.text(
                    &when,
                    (ox + cw - 22. - ww) as i32,
                    (top + 18.) as i32,
                    11,
                    k.secondary,
                );
                cw - 22. - ww - 8.
            };
            let title = if n.title.is_empty() { &n.app } else { &n.title };
            let title = fit(c, title, 14, ox + right - text_x);
            c.text(&title, text_x as i32, (top + 18.) as i32, 14, k.text);
            let body = if n.body.is_empty() { &n.app } else { &n.body };
            let body_end = if hover { cw - 48. } else { cw - 22. };
            let body = fit(c, body, 12, ox + body_end - text_x);
            c.text(&body, text_x as i32, (top + 36.) as i32, 12, k.secondary);
        });
    }
    let more = notes.list.len().saturating_sub(notes.scroll + ROWS);
    if notes.list.len() > ROWS {
        row(1 + ROWS, &mut |c| {
            let line = if more > 0 {
                format!("{more} more · scroll for them")
            } else {
                "Scroll up for newer ones".into()
            };
            c.center(
                &line,
                (ox + cw / 2.) as i32,
                (oy + LIST_TOP + ROWS as f32 * ROW_H + 11.) as i32,
                11,
                k.secondary,
            );
        });
    }
}

/// Where the media card's left edge is in the grown window: under the
/// capsule's middle, like the island growing in place.
fn media_left(capsule: Shape) -> f32 {
    (GROWN_W as f32 / 2. + capsule.x - MEDIA.0 / 2.).clamp(0., GROWN_W as f32 - MEDIA.0)
}

/// The media card's layout, from its top left: the cover, the seek bar's
/// ends and line, and the buttons' line and spacing.
const COVER: f32 = 52.;
const SEEK: (f32, f32, f32) = (18. + 38., MEDIA.0 - 18. - 44., 92.);
const BUTTONS: (f32, f32) = (126., 64.);

/// What a click on the media card lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaHit {
    Previous,
    Toggle,
    Next,
    /// A point along the track, from 0 to 1.
    Seek(f32),
}

/// What's under `(x, y)` in the grown window, on the open media card.
pub fn media_hit(capsule: Shape, x: f32, y: f32) -> Option<MediaHit> {
    let (lx, ly) = (x - media_left(capsule), y);
    let mid = MEDIA.0 / 2.;
    if (ly - BUTTONS.0).abs() < 20. {
        if (lx - (mid - BUTTONS.1)).abs() < 20. {
            return Some(MediaHit::Previous);
        }
        if (lx - mid).abs() < 22. {
            return Some(MediaHit::Toggle);
        }
        if (lx - (mid + BUTTONS.1)).abs() < 20. {
            return Some(MediaHit::Next);
        }
    }
    let (a, b, line) = SEEK;
    if (ly - line).abs() < 10. && (a - 4. ..=b + 4.).contains(&lx) {
        return Some(MediaHit::Seek(((lx - a) / (b - a)).clamp(0., 1.)));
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

/// The media card's rows: the cover with the title and who's playing it,
/// the seek bar, and the buttons; each rising in after the one before.
#[allow(clippy::too_many_arguments)]
fn media_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    k: &Colors,
    md: &Playing,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    motion: bool,
    mask: Option<&tiny_skia::Mask>,
) {
    let (w, h) = (out.width() as i32, out.height() as i32);
    let centre = (ox + MEDIA.0 / 2., oy + MEDIA.1 / 2.);
    let [tr, tg, tb] = md.tone;
    let tone = Color::from_rgb8(tr, tg, tb);
    let t = now
        .saturating_duration_since(island.content_at)
        .as_secs_f32();
    let mut row = |i: usize, draw: &mut dyn FnMut(&mut Canvas)| {
        let a = island.row(Mode::Media, i, now, motion);
        if a > 0. {
            let mut c = Canvas::new(&mut *g.fonts, w, h);
            draw(&mut c);
            lay_soft(out, &c.img, a, centre, 6., false, mask);
        }
    };
    row(0, &mut |c| {
        let (cx, cy) = (ox + 18., oy + 16.);
        match &md.art {
            Some(art) => {
                let clip = rounded_mask(w, h, cx, cy, COVER, COVER, 12.);
                let s = COVER / art.width() as f32;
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
                c.rect(cx, cy, COVER, COVER, 12., mix(k.chip, tone, 0.3));
                bars(
                    c,
                    cx + COVER / 2.,
                    cy + COVER / 2.,
                    COVER * 0.8,
                    md,
                    t,
                    motion,
                );
            }
        }
        let text_x = ox + 18. + COVER + 14.;
        let room = MEDIA.0 - (text_x - ox) - 18. - 34.;
        let title = if md.title.is_empty() {
            md.app.as_str()
        } else {
            md.title.as_str()
        };
        let title = fit(c, title, 14, room);
        c.text(&title, text_x as i32, (oy + 33.) as i32, 14, k.text);
        let by: Vec<&str> = [md.artist.as_str(), md.app.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty() && *s != title)
            .collect();
        let by = fit(c, &by.join(" · "), 12, room);
        c.text(&by, text_x as i32, (oy + 53.) as i32, 12, k.secondary);
        bars(c, ox + MEDIA.0 - 32., oy + 42., 30., md, t, motion);
    });
    let at = md.position(now);
    row(1, &mut |c| {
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
        let track = Color {
            a: 0.14,
            ..Color::WHITE
        };
        let len = b - a;
        c.rect(ox + a, y - 2., len, 4., 2., track);
        let frac = (at.as_secs_f32() / length.as_secs_f32().max(0.001)).clamp(0., 1.);
        if frac > 0. {
            c.rect(ox + a, y - 2., (len * frac).max(4.), 4., 2., k.text);
        }
    });
    row(2, &mut |c| {
        let (line, step) = BUTTONS;
        let (mid, y) = (ox + MEDIA.0 / 2., oy + line);
        let dim = Color { a: 0.35, ..k.text };
        let prev = if md.can_prev { k.text } else { dim };
        let next = if md.can_next { k.text } else { dim };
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
            c.rect(mid - 6.5, y - 8.5, 4.6, 17., 1.6, k.text);
            c.rect(mid + 1.9, y - 8.5, 4.6, 17., 1.6, k.text);
        } else {
            c.poly_masked(
                &[(mid - 5.5, y - 9.), (mid - 5.5, y + 9.), (mid + 9., y)],
                k.text,
                None,
            );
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
const ARROWS: (f32, f32) = (226., 254.);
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

    // The month's name and its arrow buttons; the day's big line.
    row(0, &mut |c| {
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
        c.text(&big, rx as i32, (oy + 40.) as i32, 34, k.text);
        let mut line = pick.format("%A, %B %-d").to_string();
        if picked.is_some_and(|d| d.uncounted) {
            line.push_str("  ·  not counted");
        }
        c.text(&line, rx as i32, (oy + 72.) as i32, 13, k.secondary);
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
        let y = oy + 102.;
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
            let y = oy + 128.;
            for (i, (label, value)) in tiles.iter().enumerate() {
                let tx = rx + i as f32 * (tw + 7.);
                c.rect(tx, y, tw, 50., 11., faint(0.07));
                c.text(label, tx as i32 + 10, (y + 16.) as i32, 11, k.secondary);
                c.text(value, tx as i32 + 10, (y + 35.) as i32, 13, k.text);
            }
        }
    });

    // This week: its total against the goal, and a bar for each day.
    row(3, &mut |c| {
        let goal = m.frame.weekly_goal_secs();
        let y = oy + 200.;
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
        let base = oy + 244.;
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

/// The full panel. `glass`: it sits over a frosted picture of the screen,
/// so its background lets some of that through.
pub fn panel(
    m: &Clock,
    fonts: &mut Fonts,
    now: Instant,
    sample: &Sample,
    t: &Totals,
    glass: bool,
) -> Pixmap {
    let mut g = Canvas::new(fonts, PANEL.0, PANEL.1);
    let k = palette(m);
    g.rect(
        0.,
        0.,
        390.,
        476.,
        22.,
        Color {
            a: 0.62,
            ..k.control_edge
        },
    );
    g.rect(
        1.,
        1.,
        388.,
        474.,
        21.,
        Color {
            a: if glass { 0.8 } else { 0.975 },
            ..k.window
        },
    );
    g.icon(Icon::Shield, 31, 32, 21, k.accent);
    g.text("Log time", 51, 32, 15, k.text);
    g.rect(132., 21., 70., 22., 11., k.chip);
    g.center(
        "Open ↗",
        167,
        32,
        12,
        if m.hover == Some(Action::Open) {
            k.accent
        } else {
            k.secondary
        },
    );
    let hot = |a| {
        if m.hover == Some(a) {
            k.text
        } else {
            k.secondary
        }
    };
    for (x, action, on) in [
        (285, Action::Pin, m.frame.prefs.pinned),
        (319, Action::Tab(Page::Settings), m.page == Page::Settings),
        (356, Action::Close, false),
    ] {
        if on || m.hover == Some(action) {
            g.rect(
                (x - 15) as f32,
                17.,
                30.,
                30.,
                8.,
                if on { k.tint(k.accent) } else { k.chip },
            )
        }
    }
    g.outline(
        &[
            (278., 39.),
            (283., 34.),
            (280., 31.),
            (285., 30.),
            (289., 26.),
            (289., 24.),
            (294., 29.),
            (292., 29.),
            (288., 33.),
            (287., 38.),
            (283., 34.),
        ],
        1.55,
        if m.frame.prefs.pinned {
            k.accent
        } else {
            hot(Action::Pin)
        },
    );
    g.icon(
        Icon::Settings,
        319,
        32,
        19,
        if m.page == Page::Settings {
            k.accent
        } else {
            hot(Action::Tab(Page::Settings))
        },
    );
    g.icon(Icon::X, 356, 32, 18, hot(Action::Close));
    if m.page == Page::Settings {
        g.text("Clock settings", 22, 83, 28, k.text);
        g.rect(
            277.,
            68.,
            94.,
            30.,
            9.,
            if m.hover == Some(Action::Disable) {
                k.tint(k.danger)
            } else {
                k.chip
            },
        );
        g.center("Turn off", 324, 83, 13, k.danger);
        g.rect(18., 110., 354., 290., 15., k.card);
        let prefs = m.frame.prefs;
        let items = [
            (
                if m.can_dock {
                    "Top bar"
                } else {
                    "Top bar unavailable · floating"
                },
                prefs.docked && m.can_dock,
            ),
            ("Weekly goal", false),
            ("Timer shows", false),
            ("Close on click away", prefs.click_away),
            ("Show seconds", prefs.seconds),
            ("Idle reminder", prefs.reminder),
            ("Animations", prefs.motion),
        ];
        for (i, (label, on)) in items.into_iter().enumerate() {
            let y = SETTINGS_TOP + 20 + i as i32 * SETTINGS_ROW;
            if i > 0 {
                g.rect(
                    33.,
                    (y - SETTINGS_ROW / 2) as f32,
                    324.,
                    1.,
                    0.,
                    k.control_edge,
                )
            }
            let toggle = [
                Action::Dock,
                Action::Less,
                Action::Shows(prefs.shows),
                Action::ClickAway,
                Action::Seconds,
                Action::Reminder,
                Action::Motion,
            ][i];
            let fg = if m.hover == Some(toggle) {
                k.accent
            } else if i == 0 && !m.can_dock {
                k.tertiary
            } else {
                k.text
            };
            g.text(label, 36, y, 14, fg);
            match i {
                1 => {
                    if let Some(target) = m.frame.attendo_goal_secs() {
                        g.center(
                            &format!("{} · Attendo", format_hm(target, true)),
                            280,
                            y,
                            12,
                            k.secondary,
                        );
                    } else {
                        for (x, ic, act) in [
                            (228, Icon::Minus, Action::Less),
                            (332, Icon::Plus, Action::More),
                        ] {
                            g.rect(
                                (x - 14) as f32,
                                (y - 14) as f32,
                                28.,
                                28.,
                                8.,
                                k.control_edge,
                            );
                            g.icon(ic, x, y, 16, hot(act));
                        }
                        g.center(
                            &format_hm(prefs.weekly_goal_secs(), true),
                            280,
                            y,
                            13,
                            k.text,
                        );
                    }
                }
                2 => {
                    g.rect(196., (y - 13) as f32, 156., 26., 8., k.chip);
                    for (j, v) in TimerShows::ALL.into_iter().enumerate() {
                        let x = 198 + j as i32 * 51;
                        let selected = prefs.shows == v;
                        if selected {
                            g.rect(x as f32, (y - 11) as f32, 50., 22., 6., k.tint(k.accent));
                        }
                        let fg = if selected || m.hover == Some(Action::Shows(v)) {
                            k.accent
                        } else {
                            k.secondary
                        };
                        g.center(v.label(), x + 25, y, 12, fg);
                    }
                }
                _ => {
                    if i == 5 {
                        g.rect(
                            201.,
                            (y - 13) as f32,
                            90.,
                            26.,
                            8.,
                            if m.hover == Some(Action::Alert) {
                                k.tint(k.accent)
                            } else {
                                k.chip
                            },
                        );
                        g.center("Test alert", 246, y, 12, k.accent);
                    }
                    g.rect(
                        310.,
                        (y - 11) as f32,
                        39.,
                        22.,
                        11.,
                        if on { k.accent } else { k.control_edge },
                    );
                    g.rect(
                        if on { 330. } else { 313. },
                        (y - 8) as f32,
                        16.,
                        16.,
                        8.,
                        Color::WHITE,
                    );
                }
            }
        }
        g.center("Follows Sauron’s appearance", 195, 412, 11, k.secondary);
    } else if m.page == Page::Attendo {
        attendo(&mut g, m, k, now);
    } else {
        let tone = if t.left == 0 { k.success } else { k.accent };
        let hero = mix(k.card, tone, 0.08);
        g.rect(18., 63., 354., 174., 16., mix(k.card, tone, 0.38));
        g.rect(19., 64., 352., 172., 15., hero);
        let range = match sample.period_range {
            Some((s, e)) => format!(
                "{}  ·  {} – {}",
                if (e - s).num_days() >= 7 {
                    "This period"
                } else {
                    "This week"
                },
                s.format("%b %-d"),
                e.format("%b %-d")
            ),
            None => format!("This week  ·  {}", t.week.date_range(sample.date)),
        };
        g.text(&range.to_uppercase(), 38, 89, 11, mix(tone, k.text, 0.3));
        g.text(&format_hm(t.week.total_secs, true), 37, 127, 41, k.text);
        let detail = t.week.goal_detail(m.frame.weekly_goal_secs());
        g.text(&detail, 38, 164, 13, k.secondary);
        g.arc(1., mix(hero, k.text, 0.11));
        g.arc(t.percent as f32 / 100. * m.progress(now, 0., 0.78), tone);
        g.center(&format!("{}%", t.percent), 310, 124, 17, k.text);
        g.rect(38., 185., 314., 1., 0., mix(hero, k.text, 0.13));
        g.icon(Icon::Clock, 46, 210, 16, tone);
        // Today against its share of what the week still needs.
        let today = match need(m, t) {
            Some(need) if t.active < need => format!(
                "Today {} of {}",
                format_hm(t.active, true),
                format_hm(need, true)
            ),
            Some(_) => format!("Today {}  ·  done", format_hm(t.active, true)),
            None => format!("Today  ·  {}", format_hm(t.active, true)),
        };
        g.text(&today, 62, 210, 13, k.text);
        g.icon(Icon::Lock, 262, 210, 16, tone);
        let locked = if sample.locked < 3600 {
            format!("{}m", sample.locked / 60)
        } else {
            format_hm(sample.locked, false)
        };
        g.text(&format!("{locked} locked"), 277, 210, 13, k.secondary);
        g.rect(18., 249., 354., 165., 16., k.card);
        let day = match m.hover {
            Some(Action::Day(i)) => Some(i),
            _ => None,
        };
        // Days Attendo explicitly didn't count have no bar and add nothing;
        // unreported days still display local activity.
        let show_dates = sample.has_skipped_days();
        let (title, amount) = if let Some(i) = day {
            let slot = t.week.slots[i];
            let date = sample.slot_dates[i];
            let title = date.format("%a  ·  %b %-d").to_string().to_uppercase();
            let amount = if sample.uncounted[i] {
                "Not counted".into()
            } else {
                match slot.status {
                    DayStatus::Untracked => "Untracked".into(),
                    DayStatus::Upcoming => "Upcoming".into(),
                    _ => format_hm(slot.active_secs, true),
                }
            };
            (title, amount)
        } else {
            (
                "DAILY ACTIVITY".into(),
                sample.date.format("%a, %b %-d").to_string(),
            )
        };
        g.text(&title, 38, 276, 11, k.secondary);
        g.center(
            &amount,
            305,
            276,
            if day.is_some() { 19 } else { 13 },
            k.text,
        );
        let max = t
            .week
            .slots
            .iter()
            .map(|v| v.active_secs)
            .max()
            .unwrap_or(0)
            .max(3600);
        for (i, slot) in t.week.slots.iter().enumerate() {
            let x = 60 + i as i32 * 45;
            let h = (68. * slot.active_secs as f32 / max as f32
                * m.progress(now, 0.07 + i as f32 * 0.032, 0.46))
            .max(3.);
            let accent = day.unwrap_or(sample.today) == i;
            let hidden = sample.uncounted[i];
            let color = if accent {
                tone
            } else if slot.status == DayStatus::Untracked {
                mix(k.card, k.warning, 0.56)
            } else if slot.status == DayStatus::Upcoming {
                k.track
            } else {
                mix(k.card, k.secondary, 0.57)
            };
            if !hidden {
                g.rect((x - 14) as f32, 374. - h, 28., h, 5., color);
            }
            let day_name = WEEKDAY_NAMES[slot.weekday as usize];
            let label = if show_dates {
                format!("{day_name} {}", sample.slot_dates[i].day())
            } else {
                day_name.to_owned()
            };
            g.center(
                &label,
                x,
                392,
                if show_dates { 10 } else { 12 },
                if accent { tone } else { k.secondary },
            );
        }
    }
    g.rect(18., 424., 354., 40., 13., k.card);
    let slide = m.progress(now, 0., 0.25);
    let left = m.from as i32 as f32 + (m.page as i32 - m.from as i32) as f32 * slide;
    g.rect(
        21. + 118. * left,
        427.,
        112.,
        34.,
        10.,
        mix(k.card, k.accent, if k.dark { 0.22 } else { 0.15 }),
    );
    for (i, (page, label)) in [
        (Page::Overview, "Overview"),
        (Page::Attendo, "Attendo"),
        (Page::Settings, "Settings"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = 77 + 118 * i as i32;
        let on = m.page == page;
        g.center(
            label,
            x,
            444,
            13,
            if on { k.accent } else { hot(Action::Tab(page)) },
        );
        if page == Page::Attendo && m.frame.attendo.linked {
            g.rect(
                (x + 33) as f32,
                441.,
                6.,
                6.,
                3.,
                if m.frame.attendo.status == crate::app::attendo::Status::Ready {
                    k.success
                } else {
                    k.warning
                },
            );
        }
    }
    g.img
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

fn attendo(g: &mut Canvas<'_>, m: &Clock, k: Colors, now: Instant) {
    use crate::app::attendo::Status;
    let account = &m.frame.attendo;
    if let Some(r) = account.report.as_ref().filter(|_| m.showing_history()) {
        return history(g, m, k, now, r);
    }
    g.text("1337 Attendo", 22, 82, 27, k.text);
    if let Some(r) = &account.report {
        let tone = if r.total >= r.target {
            k.success
        } else {
            k.accent
        };
        let current = m.frame.sample.is_some_and(|s| s.date == r.as_of);
        let stamp = if !current {
            format!("As of {}", r.as_of.format("%b %-d"))
        } else {
            let label = if account.status == Status::Ready {
                "Updated"
            } else {
                "Saved"
            };
            format!("{label} {}", r.updated.format("%H:%M"))
        };
        g.text(&stamp, 268, 82, 12, k.secondary);
        g.rect(18., 108., 354., 132., 15., mix(k.card, tone, 0.08));
        g.text(
            &format!("{} – {}", r.start.format("%b %-d"), r.end.format("%b %-d")).to_uppercase(),
            36,
            131,
            11,
            tone,
        );
        g.text(&format_hm(r.total, true), 36, 162, 33, k.text);
        g.text(
            &format!("of {}", format_hm(r.target, false)),
            257,
            163,
            13,
            k.secondary,
        );
        let f = (r.total as f32 / r.target as f32).min(1.) * m.progress(now, 0., 0.62);
        g.rect(36., 190., 318., 7., 3.5, k.track);
        if f > 0.001 {
            g.rect(36., 190., 318. * f, 7., 3.5, tone);
        }
        g.text(&r.pace(), 36, 217, 13, k.text);
        g.rect(18., 249., 354., 67., 14., k.card);
        g.text(
            &format!("{} / 7 COUNTED DAYS", r.counted),
            36,
            269,
            11,
            k.secondary,
        );
        if let Some(active) = r.today.filter(|_| current) {
            g.text(
                &format!(
                    "{} {}",
                    if r.estimate { "Est." } else { "Today" },
                    format_hm(active, true)
                ),
                246,
                269,
                12,
                k.secondary,
            );
        }
        for i in 0..7 {
            let x = 36. + 46. * i as f32;
            g.rect(x, 286., 40., 25., 7., k.track);
            if i < r.counted {
                let width = 40. * m.progress(now, 0.04 * i as f32, 0.38);
                if width > 0.1 {
                    g.rect(x, 286., width, 25., 7., k.tint(tone));
                }
            }
            let label = if i < r.counted {
                r.daily[i].map_or_else(
                    || "—".to_owned(),
                    |v| format!("{}:{:02}", v / 3600, v / 60 % 60),
                )
            } else {
                format!("{}", i + 1)
            };
            g.center(
                &label,
                x as i32 + 20,
                298,
                11,
                if i < r.counted { tone } else { k.tertiary },
            );
        }
        let yesterday = r.as_of.pred_opt().and_then(|date| r.day(date));
        let detail = if account.status != Status::Ready {
            account.message().into_owned()
        } else if !current {
            format!("Saved on {} · Refresh for today", r.as_of.format("%b %-d"))
        } else if let Some(day) = yesterday {
            let sponsor = match day.sponsored {
                Some(true) => " · Sponsored",
                Some(false) => " · Not sponsored",
                None => "",
            };
            format!("Yesterday · {}{sponsor}", day.status())
        } else {
            "Yesterday · No report yet".into()
        };
        let hover = m.hover == Some(Action::History);
        g.rect(
            18.,
            320.,
            354.,
            37.,
            11.,
            if hover { k.tint(k.accent) } else { k.card },
        );
        g.text(&detail, 29, 338, 12, k.text);
        g.center("History ›", 332, 338, 11, k.accent);
    } else {
        g.rect(18., 108., 354., 243., 16., k.card);
        g.rect(165., 126., 60., 60., 30., k.tint(k.accent));
        g.icon(Icon::World, 195, 156, 31, k.accent);
        g.center(
            if account.linked {
                "Your attendance"
            } else {
                "Link your account"
            },
            195,
            214,
            24,
            k.text,
        );
        g.center(&account.message(), 195, 249, 12, k.secondary);
        g.rect(46., 274., 298., 1., 0., k.control_edge);
        g.center("Hours, counted days and meals", 195, 299, 13, k.text);
        g.center(
            "Refreshes every 10 minutes while unlocked",
            195,
            322,
            12,
            k.secondary,
        );
    }
    let width = if account.can_disconnect() { 222. } else { 350. };
    let tone = if account.busy() {
        k.control_edge
    } else if m.hover == Some(Action::Sync) {
        mix(k.accent, k.text, 0.1)
    } else {
        k.accent
    };
    g.rect(20., 366., width, 42., 12., tone);
    g.center(
        account.button(),
        20 + width as i32 / 2,
        387,
        15,
        if account.busy() { k.text } else { Color::WHITE },
    );
    if account.can_disconnect() {
        let (x, w, label) = (250., 120., "Disconnect");
        g.rect(
            x,
            366.,
            w,
            42.,
            12.,
            if m.hover == Some(Action::Disconnect) {
                k.tint(k.danger)
            } else {
                k.card
            },
        );
        g.center(label, (x + w / 2.) as i32, 387, 13, k.danger);
    }
}

fn history(
    g: &mut Canvas<'_>,
    m: &Clock,
    k: Colors,
    now: Instant,
    r: &crate::app::attendo::Report,
) {
    let back = if m.hover == Some(Action::History) {
        k.text
    } else {
        k.accent
    };
    g.text("‹ Attendo", 23, 82, 15, back);
    g.rect(112., 64., 260., 36., 12., k.card);
    for (i, label) in ["Last 7 days", "Last week"].iter().enumerate() {
        let on = m.previous_week == (i == 1);
        let x = 115 + i as i32 * 130;
        let action = if i == 0 {
            Action::Recent
        } else {
            Action::Previous
        };
        if on || m.hover == Some(action) {
            g.rect(x as f32, 67., 124., 30., 10., k.tint(k.accent));
        }
        g.center(
            label,
            x + 62,
            82,
            13,
            if on { k.accent } else { k.secondary },
        );
    }
    g.rect(18., 107., 354., 195., 15., k.card);
    let today = m.frame.sample.map_or(r.as_of, |sample| sample.date);
    for i in 0..7 {
        let date = m.history_date(today, i);
        let day = r.day(date);
        let y = 123 + i as i32 * 27;
        let on = i == m.selected;
        if on || m.hover == Some(Action::Record(i)) {
            g.rect(
                22.,
                (y - 13) as f32,
                346.,
                26.,
                9.,
                if on { k.tint(k.accent) } else { k.chip },
            );
        }
        let color = match day.and_then(|d| d.counted) {
            Some(true) => k.success,
            Some(false) => k.warning,
            None => k.tertiary,
        };
        let f = m.progress(now, i as f32 * 0.024, 0.24);
        g.rect(32., y as f32 - 3., 6. * f, 6., 3., color);
        let label = if !m.previous_week && i == 0 {
            "Yesterday".to_owned()
        } else {
            date.format("%a, %b %-d").to_string()
        };
        g.text(&label, 46, y, 12, if on { k.accent } else { k.text });
        let hours = day
            .and_then(|d| d.seconds)
            .map_or_else(|| "—".into(), |v| format_hm(v, true));
        g.center(&hours, 172, y, 12, k.secondary);
        g.text(day.map_or("No report", |d| d.status()), 222, y, 12, color);
        g.icon(Icon::ChevronRight, 349, y, 14, k.secondary);
    }
    let date = m.history_date(today, m.selected);
    let day = r.day(date);
    g.rect(18., 309., 354., 104., 14., k.card);
    let title = format!(
        "{} · {}",
        date.format("%b %-d"),
        day.map_or("No report", |d| d.sponsorship())
    );
    g.text(&title, 30, 328, 13, k.text);
    let action = if m.frame.attendo.status == crate::app::attendo::Status::Ready
        && today == r.as_of
        && day.is_some_and(|d| d.can_review())
    {
        "Count in Attendo ↗"
    } else {
        "View profile ↗"
    };
    g.rect(
        226.,
        315.,
        138.,
        27.,
        9.,
        if m.hover == Some(Action::Profile) {
            k.tint(k.accent)
        } else {
            k.chip
        },
    );
    g.center(action, 295, 328, 12, k.accent);
    let meals = day
        .and_then(|d| d.meals.as_deref())
        .unwrap_or("Not reported");
    let text = format!("Meals · {meals}");
    let mut chars = text.chars();
    let first: String = chars.by_ref().take(40).collect();
    let mut second: String = chars.by_ref().take(40).collect();
    if chars.next().is_some() {
        second.push('…');
    }
    g.text(&first, 30, 355, 12, k.text);
    if !second.is_empty() {
        g.text(&second, 30, 373, 12, k.text);
    }
    let last = r.previous.map_or_else(String::new, |v| {
        format!("Last period · {}     ", format_hm(v, true))
    });
    g.text(
        &format!("{last}Today’s meals pending"),
        30,
        395,
        11,
        k.secondary,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notification_list_s_rows_and_buttons_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let left = card_left(capsule, LIST_W);
        let row = |i: usize| LIST_TOP + i as f32 * ROW_H + ROW_H / 2.;
        let hit = |len, scroll, x: f32, y| notes_hit(capsule, len, scroll, left + x, y);
        assert_eq!(hit(6, 0, 100., row(0)), Some(NoteHit::Row(0)));
        assert_eq!(hit(6, 2, 100., row(1)), Some(NoteHit::Row(3)), "scrolled");
        assert_eq!(hit(6, 0, LIST_W - 32., row(2)), Some(NoteHit::Dismiss(2)));
        assert_eq!(hit(2, 0, 100., row(3)), None, "no fourth one");
        let y = BUTTONS_Y.0 + 5.;
        assert_eq!(hit(1, 0, LIST_W - CLEAR.0 + 5., y), Some(NoteHit::Clear));
        assert_eq!(hit(1, 0, LIST_W - DND.0 + 5., y), Some(NoteHit::Dnd));
        assert_eq!(hit(1, 0, 20., y), None, "the title isn't a button");
        assert!(list_h(40) <= super::super::island::GROWN_H as f32 - 4.);
        // The notifications' bubble sits after the media one, as far as
        // that one is out.
        let near = badge_shape(capsule, 0., 30.);
        let far = badge_shape(capsule, 1., 30.);
        assert_eq!(far.x - near.x, capsule.h + BUBBLE_GAP);
        assert_eq!(near.x - near.w / 2., capsule.w / 2. + BUBBLE_GAP);
        assert_eq!(
            ago(
                std::time::SystemTime::UNIX_EPOCH,
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(7300)
            ),
            "2h"
        );
    }

    #[test]
    fn the_media_card_s_buttons_and_seek_bar_take_clicks() {
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 28.,
            r: 14.,
        };
        let left = media_left(capsule);
        let mid = left + MEDIA.0 / 2.;
        let (line, step) = BUTTONS;
        assert_eq!(media_hit(capsule, mid, line), Some(MediaHit::Toggle));
        assert_eq!(
            media_hit(capsule, mid - step, line + 5.),
            Some(MediaHit::Previous)
        );
        assert_eq!(
            media_hit(capsule, mid + step, line - 5.),
            Some(MediaHit::Next)
        );
        let (a, b, y) = SEEK;
        assert_eq!(
            media_hit(capsule, left + (a + b) / 2., y),
            Some(MediaHit::Seek(0.5))
        );
        assert_eq!(
            media_hit(capsule, left + a - 30., y),
            None,
            "the time isn't the bar"
        );
        assert_eq!(
            media_hit(capsule, mid, 30.),
            None,
            "the title takes no click"
        );
        // The bubble sits just right of the capsule, as tall as it.
        let b = bubble_shape(capsule);
        assert_eq!((b.w, b.h), (28., 28.));
        assert_eq!(b.x - b.w / 2., capsule.w / 2. + BUBBLE_GAP);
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
