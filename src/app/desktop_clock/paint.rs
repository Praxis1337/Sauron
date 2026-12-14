//! Software drawing shared by the clock's small ARGB windows.
use super::model::*;
use crate::{
    icons::{self, Icon},
    theme::{self, mix, Colors},
};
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
        let r = r.min(w / 2.).min(h / 2.);
        let mut path = PathBuilder::new();
        path.move_to(x + r, y);
        path.line_to(x + w - r, y);
        path.quad_to(x + w, y, x + w, y + r);
        path.line_to(x + w, y + h - r);
        path.quad_to(x + w, y + h, x + w - r, y + h);
        path.line_to(x + r, y + h);
        path.quad_to(x, y + h, x, y + h - r);
        path.line_to(x, y + r);
        path.quad_to(x, y, x + r, y);
        path.close();
        self.img.fill_path(
            &path.finish().unwrap(),
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        )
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
    // All text is vertically centered. The two display sizes use Sauron's serif face.
    fn label(&mut self, s: &str, x: i32, y: i32, px: u8, c: Color, center: bool) {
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
        .then(|| t.week.today_need(p.weekly_goal_secs(), p.need_weekdays))
        .flatten()
}
pub fn pill(m: &Clock, fonts: &mut Fonts, t: &Totals, height: i32) -> Pixmap {
    let mut g = Canvas::new(fonts, PILL_W, height);

    let y = height / 2;
    let k = palette(m);
    // What the timer counts: today so far, what today still needs, or the
    // week. "To go" without a target for today shows today instead.
    let to_go = need(m, t)
        .filter(|_| m.frame.prefs.shows == TimerShows::ToGo)
        .map(|n| n.saturating_sub(t.active));
    let (color, ic) = if m.warning.is_some() {
        (k.danger, Icon::AlertCircle)
    } else if t.left == 0 || to_go == Some(0) {
        (k.success, Icon::Check)
    } else if to_go.is_some() {
        (k.accent, Icon::Target)
    } else {
        (k.accent, Icon::Activity)
    };
    let tone = if k.dark {
        mix(color, Color::WHITE, 0.24)
    } else {
        mix(color, k.text, 0.15)
    };
    let base = k.window;
    let r = y as f32;
    g.rect(
        0.,
        0.,
        PILL_W as f32,
        height as f32,
        r,
        mix(base, tone, 0.56),
    );
    g.rect(
        1.,
        1.,
        (PILL_W - 2) as f32,
        (height - 2) as f32,
        r - 1.,
        mix(base, tone, 0.115),
    );
    g.icon(ic, 19, y, 17, tone);
    let a = match (to_go, m.frame.prefs.shows) {
        (Some(left), _) => left,
        (None, TimerShows::Week) => t.week.total_secs,
        _ => t.active,
    };
    let mut timer = format!("{:02}:{:02}", a / 3600, a / 60 % 60);
    if m.frame.prefs.seconds {
        timer.push_str(&format!(":{:02}", a % 60))
    }
    let end = if m.warning.is_some() {
        "Idle".into()
    } else if t.left == 0 {
        "Done".into()
    } else {
        format!("{}%", t.percent)
    };
    g.center(&timer, 73, y, 14, k.text);
    g.icon(Icon::ChevronRight, 120, y, 14, tone);
    g.center(&end, 154, y, 14, tone);
    g.img
}
pub fn panel(m: &Clock, fonts: &mut Fonts, now: Instant, sample: &Sample, t: &Totals) -> Pixmap {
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
            a: 0.975,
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
        let range = format!("This week  ·  {}", t.week.date_range(sample.date));
        g.text(&range.to_uppercase(), 38, 89, 11, mix(tone, k.text, 0.3));
        g.text(&format_hm(t.week.total_secs, true), 37, 127, 41, k.text);
        let detail = t.week.goal_detail(m.frame.prefs.weekly_goal_secs());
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
        // With Attendo, the bars are its counted days: one it didn't count
        // has no bar at all.
        let attendo = m.frame.attendo.report.is_some();
        let (title, amount) = if let Some(i) = day {
            let slot = t.week.slots[i];
            let date = sample.date + chrono::Duration::days(i as i64 - sample.today as i64);
            let title = date.format("%a  ·  %b %-d").to_string().to_uppercase();
            let amount = match slot.status {
                DayStatus::Untracked if attendo => "Not counted".into(),
                DayStatus::Untracked => "Untracked".into(),
                DayStatus::Upcoming => "Upcoming".into(),
                _ => format_hm(slot.active_secs, true),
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
            let hidden = attendo && slot.status == DayStatus::Untracked;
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
            g.center(
                WEEKDAY_NAMES[slot.weekday as usize],
                x,
                392,
                12,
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
            account.message().to_owned()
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
        g.center(account.message(), 195, 249, 12, k.secondary);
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
