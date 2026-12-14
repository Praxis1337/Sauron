//! Software drawing shared by the clock's small ARGB windows.
use super::island::{Alert, Island, Mode, Shape, GROWN_W};
use super::model::*;
use crate::{
    icons::{self, Icon},
    theme::{self, mix, Colors},
};
use chrono::Datelike;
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

/// The capsule at the width it has sprung to, in a `PILL_W` window. Returns
/// its shape too.
pub fn pill(
    m: &Clock,
    fonts: &mut Fonts,
    l: &Look,
    height: i32,
    island: &mut Island,
    now: Instant,
) -> (Pixmap, Shape) {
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
    g.rect(x0, 0., iw, h, r, fill);
    g.ring(x0, 0., iw, h, r, 1., line);
    let mut layer = Canvas::new(&mut *g.fonts, PILL_W, height);
    let phase = (p.motion && m.warning.is_none())
        .then(|| now.duration_since(island.content_at).as_secs_f32() * 2.4);
    compact_content(&mut layer, &k, l, x0, iw, h / 2., phase);
    let mask = rounded_mask(PILL_W, height, x0, 0., iw, h, r);
    lay(&mut g.img, &layer.img, 1., mask.as_ref());
    let shape = Shape {
        x: x0 + iw / 2. - PILL_W as f32 / 2.,
        w: iw,
        h,
        r,
    };
    (g.img, shape)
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
    backdrop: Option<&Pixmap>,
    capsule: Shape,
    now: Instant,
) -> (Pixmap, (f32, f32, f32, f32, f32)) {
    use super::island::{ALERT_H, CARD, GROWN_H};
    let (ew, eh) = (GROWN_W, GROWN_H);
    let docked = capsule.h < 38.;
    let k = island_palette(m, docked);
    let motion = m.frame.prefs.motion;
    let target = match island.mode {
        Mode::Compact => capsule,
        Mode::Alert(_) => Shape {
            x: 0.,
            w: l.alert_w,
            h: ALERT_H,
            r: ALERT_H / 2.,
        },
        // Under the capsule's middle.
        Mode::Card => Shape {
            x: capsule.x,
            w: CARD.0,
            h: CARD.1,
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
    let open = if backdrop.is_some() { 0.62 } else { 0.95 };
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

    let mut out = match backdrop {
        Some(b) => frost(b, ew, eh, mask.as_ref(), 1.),
        None => Pixmap::new(ew as u32, eh as u32).unwrap(),
    };
    let mut g = Canvas::new(fonts, ew, eh);
    g.rect(x, y, sw, sh, r, glass_color);
    g.ring(x, y, sw, sh, r, 1., edge);
    lay(&mut out, &g.img, 1., None);

    let centre = (x + sw / 2., y + sh / 2.);
    if compact > 0. {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        compact_content(&mut c, &k, l, x, sw, centre.1, None);
        lay_soft(&mut out, &c.img, compact, centre, 0., true, mask.as_ref());
    }
    if let Some((_, a)) = alert.filter(|(_, a)| *a > 0.) {
        let mut c = Canvas::new(&mut *g.fonts, ew, eh);
        alert_content(&mut c, &k, l, centre.0, centre.1);
        lay_soft(&mut out, &c.img, a, centre, 0., true, mask.as_ref());
    }
    if island.row(0, now, motion) > 0. {
        let ox = (ew as f32 / 2. + capsule.x - CARD.0 / 2.).clamp(0., ew as f32 - CARD.0);
        card_rows(
            &mut out,
            &mut g,
            m,
            &k,
            l,
            t,
            sample,
            island,
            (ox, 0.),
            now,
            mask.as_ref(),
        );
    }
    (out, (x, y, sw, sh, r))
}

/// The card's four rows, each rising into place after the one before.
#[allow(clippy::too_many_arguments)]
fn card_rows(
    out: &mut Pixmap,
    g: &mut Canvas,
    m: &Clock,
    k: &Colors,
    l: &Look,
    t: &Totals,
    sample: &Sample,
    island: &Island,
    (ox, oy): (f32, f32),
    now: Instant,
    mask: Option<&tiny_skia::Mask>,
) {
    use super::island::CARD;
    let motion = m.frame.prefs.motion;
    let (w, h) = (out.width() as i32, out.height() as i32);
    let (x, y) = (ox as i32, oy as i32);
    let inner = CARD.0 - 36.;
    let tone = if t.left == 0 { k.success } else { l.tone };
    let tone = if l.alert.is_some() { k.accent } else { tone };
    let centre = (ox + CARD.0 / 2., oy + CARD.1 / 2.);
    let mut row = |i: usize, draw: &mut dyn FnMut(&mut Canvas)| {
        let a = island.row(i, now, motion);
        if a > 0. {
            let mut c = Canvas::new(&mut *g.fonts, w, h);
            draw(&mut c);
            lay_soft(out, &c.img, a, centre, 6., false, mask);
        }
    };

    let range = match sample.period_range {
        Some((s, e)) => format!("{} – {}", s.format("%b %-d"), e.format("%b %-d")),
        None => t.week.date_range(sample.date),
    };
    row(0, &mut |c| {
        c.text(
            &format!("THIS WEEK  ·  {}", range.to_uppercase()),
            x + 18,
            y + 24,
            11,
            k.secondary,
        )
    });
    let goal = m.frame.weekly_goal_secs();
    row(1, &mut |c| {
        let big = format_hm(t.week.total_secs, true);
        let bw = c.width(&big, 34);
        c.text(&big, x + 17, y + 57, 34, k.text);
        c.text(
            &format!("of {}", format_hm(goal, false).replace("h 0m", "h")),
            x + 17 + bw as i32 + 10,
            y + 62,
            13,
            k.secondary,
        );
    });
    // The bar fills as it comes in, its stripes drifting while time counts.
    let frac = (t.week.total_secs as f32 / goal.max(1) as f32).min(1.);
    let grow = island.row(2, now, motion);
    let drift = if motion {
        island.since.elapsed().as_secs_f32() * 17.5 % 14.
    } else {
        0.
    };
    row(2, &mut |c| {
        let (bx, by) = (ox + 18., oy + 84.);
        let track = if k.dark {
            Color {
                a: 0.1,
                ..Color::WHITE
            }
        } else {
            Color {
                a: 0.08,
                ..Color::BLACK
            }
        };
        c.rect(bx, by, inner, 10., 5., track);
        let filled = (inner * frac * grow).max(if frac > 0. { 10. } else { 0. });
        if filled > 0. {
            c.rect(bx, by, filled, 10., 5., tone);
            let stripes = rounded_mask(w, h, bx, by, filled, 10., 5.);
            let light = Color {
                a: 0.18,
                ..Color::WHITE
            };
            let mut sx = bx - 14. + drift;
            while sx < bx + filled {
                c.poly_masked(
                    &[
                        (sx + 10., by),
                        (sx + 14., by),
                        (sx + 10.4, by + 10.),
                        (sx + 6.4, by + 10.),
                    ],
                    light,
                    stripes.as_ref(),
                );
                sx += 14.;
            }
        }
    });
    let need = need(m, t);
    // With a target for today, the middle tile is what today still needs;
    // without one, what the week still needs.
    let middle = match need {
        Some(n) if t.active >= n => ("TARGET", "Done".to_owned()),
        Some(n) => ("TO GO", short_hm(n - t.active)),
        None if t.left == 0 => ("WEEK", "Goal met".to_owned()),
        None => ("WEEK LEFT", short_hm(t.left)),
    };
    let tiles = [
        ("TODAY", short_hm(t.active)),
        middle,
        ("LOCKED", short_hm(sample.locked)),
    ];
    row(3, &mut |c| {
        let tw = (inner - 16.) / 3.;
        let tile = if k.dark {
            Color {
                a: 0.07,
                ..Color::WHITE
            }
        } else {
            Color {
                a: 0.05,
                ..Color::BLACK
            }
        };
        for (i, (label, value)) in tiles.iter().enumerate() {
            let tx = ox + 18. + i as f32 * (tw + 8.);
            c.rect(tx, oy + 108., tw, 56., 12., tile);
            // Kept inside its tile, whatever the label or value.
            let mut inside = Canvas::new(&mut *c.fonts, w, h);
            inside.text(label, tx as i32 + 11, y + 125, 11, k.secondary);
            inside.text(value, tx as i32 + 11, y + 146, 13, k.text);
            let clip = rounded_mask(w, h, tx, oy + 108., tw - 6., 56., 12.);
            lay(&mut c.img, &inside.img, 1., clip.as_ref());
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
        // Only days Attendo explicitly didn't count omit a bar when following
        // Attendo's period; unreported days still display local activity.
        let follow = m.frame.prefs.follow_attendo;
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
            let hidden = follow && sample.uncounted[i];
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
