use super::super::{glass, Msg};
use super::El;
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, entry_paint, fill, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{button, canvas, column, container, image, row, text, text_input, Column, Row, Space},
    Alignment, Color, Length, Point, Rectangle, Renderer, Theme,
};
use std::{path::Path, path::PathBuf, time::Instant};

pub(super) fn ease_out(x: f32) -> f32 {
    1. - (1. - x.clamp(0., 1.)).powi(3)
}

/// Starts and ends gently (smootherstep): for things that move across,
/// like a switch's knob.
pub(super) fn ease_in_out(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * x * (x * (x * 6. - 15.) + 10.)
}

pub(super) fn since(t: Instant, span: f32) -> f32 {
    (t.elapsed().as_secs_f32() / span).min(1.)
}

pub(super) fn label<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string()).size(f32::from(size)).color(color)
}

pub(super) fn strong<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(ui_font(Weight::Semibold))
}

pub(super) fn bold<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(ui_font(Weight::Bold))
}

/// Tail-truncate a string to at most `max_chars` characters (`prefix…`).
pub(super) fn truncate_tail(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 2 {
        return s.to_owned();
    }
    let prefix: String = s.chars().take(max_chars - 1).collect();
    format!("{prefix}…")
}

/// Middle-truncate a filename (`4aab188a5418…bf8483.jpg`) so the extension stays visible.
pub(super) fn truncate_middle(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_owned();
    }
    let tail = (max_chars / 3).max(6).min(max_chars.saturating_sub(2));
    let head = max_chars.saturating_sub(tail + 1);
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

/// Symmetric 24x24 silhouette points for the Discord emblem.
const DISCORD_OUTLINE: [(f32, f32); 54] = [
    (12.0, 4.96),
    (13.36, 5.0),
    (14.47, 5.09),
    (14.72, 4.54),
    (15.0, 4.0),
    (16.11, 4.23),
    (17.2, 4.53),
    (18.25, 4.9),
    (19.27, 5.33),
    (20.35, 7.11),
    (21.22, 8.97),
    (21.87, 10.91),
    (22.29, 12.94),
    (22.46, 15.06),
    (22.37, 17.28),
    (21.03, 18.18),
    (19.71, 18.9),
    (18.41, 19.48),
    (17.12, 19.93),
    (16.56, 19.08),
    (16.05, 18.19),
    (16.89, 17.83),
    (17.69, 17.41),
    (17.36, 17.15),
    (16.07, 17.66),
    (14.74, 18.03),
    (13.38, 18.26),
    (12.0, 18.33),
    (10.62, 18.26),
    (9.26, 18.03),
    (7.93, 17.66),
    (6.64, 17.15),
    (6.31, 17.41),
    (7.11, 17.83),
    (7.95, 18.19),
    (7.44, 19.08),
    (6.88, 19.93),
    (5.59, 19.48),
    (4.29, 18.9),
    (2.97, 18.18),
    (1.63, 17.28),
    (1.54, 15.06),
    (1.71, 12.94),
    (2.13, 10.91),
    (2.78, 8.97),
    (3.65, 7.11),
    (4.73, 5.33),
    (5.75, 4.9),
    (6.8, 4.53),
    (7.89, 4.23),
    (9.0, 4.0),
    (9.28, 4.54),
    (9.53, 5.09),
    (10.64, 5.0),
];

/// Crisp vector glyphs drawn directly on canvas (smartphone, Zen rings, upload arrow, Discord).
#[derive(Clone, Copy)]
pub(super) enum MiniKind {
    Phone,
    ZenRing,
    Upload,
    Discord(Color),
    /// A magnifier: the sidebar's search.
    Search,
    /// A push pin, upright; `true` filled, for a page that is pinned.
    Pin(bool),
    /// A chevron turned from pointing right (`0.`) to pointing down
    /// (`1.`, an open section); in between while a section folds.
    Chevron(f32),
}

pub(super) struct MiniGlyph {
    kind: MiniKind,
    color: Color,
}

impl canvas::Program<Msg> for MiniGlyph {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{stroke::LineCap, Frame, Path, Stroke};
        let mut frame = Frame::new(renderer, bounds.size());
        let s = bounds.width.min(bounds.height);
        let cx = bounds.width * 0.5;
        let cy = bounds.height * 0.5;
        let stroke = |w: f32| {
            Stroke::default()
                .with_color(self.color)
                .with_width(w)
                .with_line_cap(LineCap::Round)
        };
        match self.kind {
            MiniKind::Phone => {
                let w = s * 0.44;
                let h = s * 0.80;
                let x = cx - w * 0.5;
                let y = cy - h * 0.5;
                let r = (s * 0.11).min(w * 0.4);
                let body = Path::new(|b| {
                    b.move_to(Point::new(x + r, y));
                    b.line_to(Point::new(x + w - r, y));
                    b.arc_to(Point::new(x + w, y), Point::new(x + w, y + r), r);
                    b.line_to(Point::new(x + w, y + h - r));
                    b.arc_to(Point::new(x + w, y + h), Point::new(x + w - r, y + h), r);
                    b.line_to(Point::new(x + r, y + h));
                    b.arc_to(Point::new(x, y + h), Point::new(x, y + h - r), r);
                    b.line_to(Point::new(x, y + r));
                    b.arc_to(Point::new(x, y), Point::new(x + r, y), r);
                    b.close();
                });
                frame.stroke(&body, stroke((s * 0.10).max(1.5)));
                let bar_y = y + h - s * 0.15;
                let bar = Path::line(
                    Point::new(cx - w * 0.16, bar_y),
                    Point::new(cx + w * 0.16, bar_y),
                );
                frame.stroke(&bar, stroke((s * 0.09).max(1.4)));
            }
            MiniKind::ZenRing => {
                let sw = (s * 0.085).max(1.6);
                let outer = Path::circle(Point::new(cx, cy), s * 0.37);
                let inner = Path::circle(Point::new(cx, cy), s * 0.13);
                frame.stroke(&outer, stroke(sw));
                frame.stroke(&inner, stroke(sw));
            }
            MiniKind::Upload => {
                let sw = (s * 0.095).max(1.6);
                let top_y = cy - s * 0.30;
                let stem_bot = cy + s * 0.16;
                let arrow = Path::new(|b| {
                    b.move_to(Point::new(cx, stem_bot));
                    b.line_to(Point::new(cx, top_y));
                    b.move_to(Point::new(cx - s * 0.22, top_y + s * 0.22));
                    b.line_to(Point::new(cx, top_y));
                    b.line_to(Point::new(cx + s * 0.22, top_y + s * 0.22));
                });
                let base = Path::line(
                    Point::new(cx - s * 0.26, cy + s * 0.32),
                    Point::new(cx + s * 0.26, cy + s * 0.32),
                );
                frame.stroke(&arrow, stroke(sw));
                frame.stroke(&base, stroke(sw));
            }
            MiniKind::Search => {
                let sw = (s * 0.1).max(1.5);
                let r = s * 0.27;
                let c = Point::new(cx - s * 0.07, cy - s * 0.07);
                frame.stroke(&Path::circle(c, r), stroke(sw));
                let d = r * std::f32::consts::FRAC_1_SQRT_2;
                let handle = Path::line(
                    Point::new(c.x + d + sw * 0.3, c.y + d + sw * 0.3),
                    Point::new(cx + s * 0.34, cy + s * 0.34),
                );
                frame.stroke(&handle, stroke(sw));
            }
            MiniKind::Pin(filled) => {
                let sw = (s * 0.09).max(1.4);
                // The head: a rounded cap over a wider collar.
                let w = s * 0.34;
                let top = cy - s * 0.36;
                let collar = cy + s * 0.06;
                let head = Path::new(|b| {
                    b.move_to(Point::new(cx - w * 0.5, top + w * 0.25));
                    b.arc_to(Point::new(cx - w * 0.5, top), Point::new(cx, top), w * 0.25);
                    b.line_to(Point::new(cx + w * 0.25, top));
                    b.arc_to(
                        Point::new(cx + w * 0.5, top),
                        Point::new(cx + w * 0.5, top + w * 0.25),
                        w * 0.25,
                    );
                    b.line_to(Point::new(cx + w * 0.5, collar - s * 0.14));
                    b.line_to(Point::new(cx + s * 0.27, collar));
                    b.line_to(Point::new(cx - s * 0.27, collar));
                    b.line_to(Point::new(cx - w * 0.5, collar - s * 0.14));
                    b.close();
                });
                if filled {
                    frame.fill(&head, self.color);
                }
                frame.stroke(&head, stroke(sw));
                let needle = Path::line(Point::new(cx, collar), Point::new(cx, cy + s * 0.4));
                frame.stroke(&needle, stroke(sw));
            }
            MiniKind::Chevron(turn) => {
                let sw = (s * 0.12).max(1.4);
                let a = s * 0.18;
                let (sin, cos) = (turn.clamp(0., 1.) * std::f32::consts::FRAC_PI_2).sin_cos();
                // Pointing right, turned clockwise about the centre.
                let at =
                    |x: f32, y: f32| Point::new(cx + x * cos - y * sin, cy + x * sin + y * cos);
                let chevron = Path::new(|b| {
                    b.move_to(at(-a * 0.8, -a * 1.6));
                    b.line_to(at(a * 0.8, 0.));
                    b.line_to(at(-a * 0.8, a * 1.6));
                });
                frame.stroke(&chevron, stroke(sw).with_line_join(canvas::LineJoin::Round));
            }
            MiniKind::Discord(eye_bg) => {
                let scale = s / 24.0;
                let ox = cx - 12.0 * scale;
                let oy = cy - 12.0 * scale;
                let body = Path::new(|b| {
                    for (i, &(x, y)) in DISCORD_OUTLINE.iter().enumerate() {
                        let pt = Point::new(ox + x * scale, oy + y * scale);
                        if i == 0 {
                            b.move_to(pt);
                        } else {
                            b.line_to(pt);
                        }
                    }
                    b.close();
                });
                frame.fill(&body, self.color);
                for ex in [8.52_f32, 15.48] {
                    let eye = Path::circle(
                        Point::new(ox + ex * scale, oy + 12.79 * scale),
                        1.95 * scale,
                    );
                    frame.fill(&eye, eye_bg);
                }
            }
        }
        vec![frame.into_geometry()]
    }
}

pub(super) fn mini_glyph<'a>(kind: MiniKind, size: f32, color: Color) -> El<'a> {
    crate::layers::clean_canvas(canvas(MiniGlyph { kind, color }).width(size).height(size))
}

/// The one page heading: the page's name in serif 40, then one subtitle
/// line in 14, 2 px under it. Every page starts with it.
pub(super) fn page_intro<'a>(k: Colors, title: &'static str, sub: impl ToString) -> El<'a> {
    page_intro_sized(k, title, sub, 40.)
}

/// [`page_intro`] at another title size, only for a window too short for
/// 40 (Log time shrinks it to fit).
pub(super) fn page_intro_sized<'a>(
    k: Colors,
    title: &'static str,
    sub: impl ToString,
    size: f32,
) -> El<'a> {
    let sub = sub.to_string();
    let mut col = column![text(title)
        .size(size)
        .color(k.text)
        .font(crate::theme::serif_font())]
    .spacing(0);
    if !sub.is_empty() {
        col = col.push(container(label(sub, 14, k.secondary)).padding(pad(2., 4., 0., 1.)));
    }
    col.into()
}

pub(super) fn mono<'a>(s: impl ToString, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string())
        .size(12)
        .color(color)
        .font(iced::Font::with_name("DejaVu Sans Mono"))
}

pub(super) fn fill_w() -> Space {
    Space::new().width(Length::Fill)
}

pub(super) fn hline(k: Colors) -> El<'static> {
    container(Space::new().width(Length::Fill).height(1))
        .style(fill(k.separator, 0.))
        .into()
}

pub(super) fn btn<'a>(
    k: Colors,
    kind: Btn,
    glyph: Option<Icon>,
    s: &str,
    msg: Option<Msg>,
) -> iced::widget::Button<'a, Msg> {
    let fg = match kind {
        Btn::Primary | Btn::Destructive => Color::WHITE,
        _ => k.text,
    };
    let mut content = Row::new().spacing(5).align_y(Alignment::Center);
    if let Some(g) = glyph {
        content = content.push(icon(g, 13).color(fg));
    }
    if !s.is_empty() {
        content = content.push(text(s.to_owned()).size(13));
    }
    button(content)
        .on_press_maybe(msg)
        .padding([6, 16])
        .style(button_paint(k, kind))
}

/// An on/off switch whose knob slides and whose colour blends to the
/// accent. `t` is how far the last flip has played (0 just flipped, 1 done).
pub(super) fn switch<'a>(
    k: Colors,
    on: bool,
    size: u16,
    t: f32,
    f: impl Fn(bool) -> Msg + 'a,
) -> El<'a> {
    let h = f32::from(size) + 4.;
    let w = h * 1.75;
    let knob = h - 4.;
    // 0 is off, 1 is on.
    let pos = if on { t } else { 1. - t };
    let off_track = if k.dark { rgb(0x464440) } else { k.track };
    let track = crate::theme::mix(off_track, k.accent, pos);
    let edge = crate::theme::mix(
        alpha(k.text, if k.dark { 0.24 } else { 0.20 }),
        k.accent,
        pos,
    );
    let knob_color = crate::theme::mix(
        if k.dark { rgb(0xd4d0ca) } else { Color::WHITE },
        Color::WHITE,
        pos,
    );
    let knob_view =
        container(Space::new().width(knob).height(knob)).style(move |_: &Theme| container::Style {
            background: Some(knob_color.into()),
            border: iced::Border {
                radius: 999.into(),
                ..Default::default()
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0., 0., 0., 0.30),
                offset: iced::Vector::new(0., 1.),
                blur_radius: 3.,
            },
            ..Default::default()
        });
    let inner = row![Space::new().width((w - h) * pos), knob_view];
    button(
        container(inner)
            .width(w)
            .height(h)
            .padding(2)
            .style(crate::theme::boxed(track, edge, 1., h / 2.)),
    )
    .padding(0)
    .on_press(f(!on))
    .style(|_: &Theme, _| button::Style::default())
    .into()
}

pub(super) fn field<'a>(
    k: Colors,
    placeholder: &str,
    value: &str,
) -> text_input::TextInput<'a, Msg> {
    text_input(placeholder, value)
        .size(13)
        .padding([5, 8])
        .style(entry_paint(k))
}

/// A segmented control whose highlighted pill slides to the chosen option.
/// `from` is where the pill was before the last change and how far the
/// slide has played (0 just changed, 1 done).
pub(super) fn segmented<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: Option<f32>,
) -> El<'a> {
    segment_control(k, options, from, width, true)
}

// On the software renderer the shadow can cover the label when a chart
// animates beneath the control. Keep the sliding selection, without the shadow.
pub(super) fn chart_segments<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: f32,
) -> El<'a> {
    segment_control(k, options, from, Some(width), false)
}

fn segment_control<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: Option<f32>,
    shadow: bool,
) -> El<'a> {
    // Equal widths, so the pill's place is just a multiple of one. Given a
    // width, the options share it.
    let names: Vec<&str> = options.iter().map(|o| o.0).collect();
    let n = options.len().max(1) as f32;
    let seg = match width {
        Some(w) => ((w - 6.) / n).max(40.),
        None => (segmented_width(&names) - 6.) / n,
    };
    let chosen = options.iter().position(|o| o.2);
    let mut labels = Row::new();
    for (name, msg, on) in options {
        labels = labels.push(
            button(
                text(name)
                    .size(12)
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            )
            .width(seg)
            .padding([5, 0])
            .on_press(msg)
            .style(|_: &Theme, _| button::Style::default()),
        );
    }
    // The labels set the size; the pill slides underneath them when one is
    // chosen. (A stack takes its size from its first layer, and the pill has
    // none of its own.)
    let mut stack = iced::widget::Stack::new().push(labels);
    if let Some(chosen) = chosen {
        let chosen = chosen as f32;
        let at = match from {
            Some((before, t)) => {
                let e = ease_in_out(t);
                before as f32 + (chosen - before as f32) * e
            }
            None => chosen,
        };
        let pill_bg = k.segment_pill;
        let pill =
            container(Space::new().width(seg).height(Length::Fill)).style(move |_: &Theme| {
                container::Style {
                    background: Some(pill_bg.into()),
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    shadow: if shadow {
                        iced::Shadow {
                            color: Color::from_rgba(0., 0., 0., if k.dark { 0.3 } else { 0.08 }),
                            offset: iced::Vector::new(0., 1.),
                            blur_radius: 3.,
                        }
                    } else {
                        iced::Shadow::default()
                    },
                    ..Default::default()
                }
            });
        let under = row![Space::new().width(at * seg), pill].height(Length::Fill);
        stack = stack.push_under(under);
    }
    container(stack)
        .padding(3)
        .style(fill(alpha(k.track, 0.7), 10.))
        .into()
}

/// The one capitals caption (11, semibold): group headings, widget
/// headings, column names. Secondary colour, or a status colour.
pub(in crate::app::view) fn caps<'a>(s: &str, color: Color) -> iced::widget::Text<'a> {
    strong(s.to_uppercase(), 11, color)
}

/// Section caption above a grouped list (uppercase, Apple inspector style).
pub(super) fn caption<'a>(k: Colors, s: &str) -> El<'a> {
    container(caps(s, k.secondary))
        .padding(pad(0., 2., 0., 2.))
        .into()
}

/// A key on a key cap: Ctrl P, F2, a page's number. One look everywhere
/// (sidebar, palette, menus, Settings › Keyboard).
pub(in crate::app::view) fn keycap<'a>(k: Colors, keys: impl ToString) -> El<'a> {
    container(
        text(keys.to_string())
            .size(10)
            .color(k.secondary)
            .font(crate::theme::ui_font(iced::font::Weight::Semibold)),
    )
    .padding([1, 5])
    .style(boxed(k.chip, k.control_edge, 1., 4.))
    .into()
}

/// A small count in a chip-coloured pill, beside a caption or a name.
pub(in crate::app::view) fn count_pill<'a>(k: Colors, n: impl ToString) -> El<'a> {
    container(
        text(n.to_string())
            .size(10)
            .color(k.secondary)
            .font(crate::theme::ui_font(iced::font::Weight::Semibold)),
    )
    .padding([1, 6])
    .style(crate::theme::fill(k.chip, 999.))
    .into()
}

/// A selectable card row, outlined in the accent colour while selected.
pub(super) fn glass_card_button<'a>(
    k: Colors,
    selected: bool,
    pad_xy: [u16; 2],
    content: impl Into<El<'a>>,
    msg: Option<Msg>,
) -> El<'a> {
    button(content)
        .width(Length::Fill)
        .padding(pad_xy)
        .on_press_maybe(msg)
        .style(button_paint(k, Btn::Card(selected)))
        .into()
}

/// The setting behind the switch named `id` (a `Switch`'s name).
pub(super) fn switch_value(c: &sauron::config::Config, id: &str) -> Option<bool> {
    Some(match id {
        "Monitoring" => c.monitoring,
        "Sessions" => c.watch_sessions,
        "Vnc" => c.watch_vnc,
        "Ssh" => c.watch_ssh,
        "GitHubSsh" => c.allow_github_ssh,
        "CrcTelemetry" => c.allow_crc_telemetry,
        "Bocal" => c.allow_bocal,
        "Tools" => c.watch_tools,
        "Processes" => c.watch_processes,
        "Alerts" => c.auto_alert_modal,
        "Screenshots" => c.screenshot_alerts,
        "Devices" => c.device_alerts,
        _ => return None,
    })
}

/// Shorten a path inside `home` to `~/...`.
pub(super) fn tilde_path(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) if !rel.as_os_str().is_empty() => format!("~/{}", rel.display()),
        _ => path.display().to_string(),
    }
}

/// Clean short name for Vault browser cards (`Zen Browser` -> `Zen`).
pub(super) fn browser_title(b: &sauron::browsers::Browser) -> &'static str {
    match b.id {
        "zen" => "Zen",
        _ => b.name,
    }
}

/// Pastel icon badge background & glyph colour for a browser.
pub(super) fn browser_palette(id: &str, dark: bool) -> (Color, Color) {
    match id {
        "firefox" | "brave" | "opera" | "vivaldi" => {
            if dark {
                (Color::from_rgba8(251, 146, 60, 0.22), rgb(0xfdba74))
            } else {
                (rgb(0xffe2cc), rgb(0xc2410c))
            }
        }
        "librewolf" | "floorp" => {
            if dark {
                (Color::from_rgba8(167, 139, 250, 0.22), rgb(0xc4b5fd))
            } else {
                (rgb(0xe9defc), rgb(0x6d28d9))
            }
        }
        _ => {
            if dark {
                (Color::from_rgba8(96, 165, 250, 0.22), rgb(0x93c5fd))
            } else {
                (rgb(0xdde8ff), rgb(0x1d4ed8))
            }
        }
    }
}

pub(super) fn folder_palette(k: Colors) -> (Color, Color) {
    if k.dark {
        (Color::from_rgba(1., 1., 1., 0.10), k.secondary)
    } else {
        (rgb(0xefe6dc), rgb(0x5c5249))
    }
}

#[derive(Clone, Copy)]
pub(super) enum BadgeState {
    Locked,
    Unlocked,
    Neutral,
}

pub(super) fn vault_badge<'a>(k: Colors, state: BadgeState, label_str: &str) -> El<'a> {
    let (fg, bg) = match state {
        BadgeState::Locked => {
            if k.dark {
                (rgb(0xffd479), Color::from_rgba8(255, 185, 70, 0.22))
            } else {
                (rgb(0x8a4b00), Color::from_rgba8(255, 200, 120, 0.48))
            }
        }
        BadgeState::Unlocked => {
            if k.dark {
                (rgb(0x6ee7b7), Color::from_rgba8(74, 222, 128, 0.22))
            } else {
                (rgb(0x0f5b33), Color::from_rgba8(120, 220, 160, 0.48))
            }
        }
        BadgeState::Neutral => (k.secondary, alpha(k.secondary, 0.14)),
    };
    container(strong(label_str, 11, fg))
        .padding([3, 9])
        .style(fill(bg, 999.))
        .into()
}

/// A rounded grouped list, with hairlines between rows.
pub(super) fn group<'a>(k: Colors, rows: Vec<El<'a>>) -> El<'a> {
    let mut col = Column::new();
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        col = col.push(r);
        if i + 1 < n {
            col = col.push(container(hline(k)).padding(pad(0., 0., 0., 12.)));
        }
    }
    container(col)
        .width(Length::Fill)
        .style(glass::card(k, 12., None))
        .into()
}

pub(super) fn setting<'a>(
    k: Colors,
    name: &str,
    detail: Option<String>,
    control: El<'a>,
) -> El<'a> {
    let mut left = Column::new().spacing(2).push(label(name, 13, k.text));
    if let Some(d) = detail {
        left = left.push(label(d, 11, k.secondary));
    }
    row![left.width(Length::Fill), control]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([8, 12])
        .into()
}

/// A setting with a wide control: beside its text when there's room,
/// below it (full width) when there isn't.
pub(super) fn setting_wide<'a>(
    k: Colors,
    name: &str,
    detail: Option<String>,
    control: El<'a>,
    stacked: bool,
) -> El<'a> {
    if !stacked {
        return setting(k, name, detail, control);
    }
    let mut col = Column::new().spacing(2).push(label(name, 13, k.text));
    if let Some(d) = detail {
        col = col.push(label(d, 11, k.secondary));
    }
    col.push(container(control).padding(pad(8., 0., 0., 0.)))
        .padding([10, 12])
        .width(Length::Fill)
        .into()
}

/// Lay `items` out `per_row` to a row, rows filled with equal widths.
pub(super) fn grid_of<'a>(items: Vec<El<'a>>, per_row: usize) -> El<'a> {
    let per_row = per_row.max(1);
    let mut grid = Column::new().spacing(12);
    let mut line = Row::new().spacing(12);
    let mut in_line = 0;
    for item in items {
        line = line.push(container(item).width(Length::FillPortion(1)));
        in_line += 1;
        if in_line == per_row {
            grid = grid.push(line);
            line = Row::new().spacing(12);
            in_line = 0;
        }
    }
    if in_line > 0 {
        for _ in in_line..per_row {
            line = line.push(Space::new().width(Length::FillPortion(1)));
        }
        grid = grid.push(line);
    }
    grid.into()
}

/// The width a segmented control with these options takes.
pub(super) fn segmented_width(names: &[&str]) -> f32 {
    let longest = names.iter().map(|n| n.chars().count()).max().unwrap_or(4);
    (longest as f32 * 7. + 30.) * names.len() as f32 + 6.
}

pub(super) fn dot(c: Color, size: f32) -> El<'static> {
    container(Space::new().width(size).height(size))
        .style(fill(c, size / 2.))
        .into()
}

/// Decode a bundled JPEG/PNG avatar and mask it to an anti-aliased 2x HiDPI circle.
fn circular_avatar(bytes: &'static [u8]) -> Option<image::Handle> {
    const SIZE: u32 = 76;
    let img = ::image::load_from_memory(bytes).ok()?;
    let mut rgba = img
        .resize_to_fill(SIZE, SIZE, ::image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let center = SIZE as f32 * 0.5;
    let radius = center - 0.5;
    for y in 0..SIZE {
        let dy = y as f32 + 0.5 - center;
        for x in 0..SIZE {
            let dx = x as f32 + 0.5 - center;
            let cov = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
            let p = rgba.get_pixel_mut(x, y);
            p[3] = (f32::from(p[3]) * cov).round() as u8;
        }
    }
    Some(image::Handle::from_rgba(SIZE, SIZE, rgba.into_raw()))
}

/// Bundled maintainer GitHub avatar (Solarian), decoded once.
pub(super) fn solarian_avatar() -> Option<image::Handle> {
    static CACHE: std::sync::OnceLock<Option<image::Handle>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| circular_avatar(include_bytes!("../../../assets/solarian.jpg")))
        .clone()
}

/// Bundled maintainer GitHub avatar (Mouad), decoded once.
pub(super) fn mouad_avatar() -> Option<image::Handle> {
    static CACHE: std::sync::OnceLock<Option<image::Handle>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| circular_avatar(include_bytes!("../../../assets/mouad.jpg")))
        .clone()
}

/// One browser row in the Vault split view: `(browser, folders, whole, protected, size)`.
pub(super) type VaultBrowserSpec = (
    &'static sauron::browsers::Browser,
    Vec<PathBuf>,
    bool,
    bool,
    Option<u64>,
);

/// A small turning arc, for "working on it" next to a label.
pub(super) fn spinner<'a>(color: Color, size: f32, t: f32) -> El<'a> {
    crate::layers::clean_canvas(
        canvas::Canvas::new(Spinner { color, t })
            .width(Length::Fixed(size))
            .height(Length::Fixed(size)),
    )
}

struct Spinner {
    color: Color,
    t: f32,
}

impl canvas::Program<Msg> for Spinner {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use std::f32::consts::TAU;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let r = bounds.width.min(bounds.height) / 2. - 1.5;
        let center = Point::new(bounds.width / 2., bounds.height / 2.);
        let start = (self.t * 1.1).fract() * TAU;
        let arc = canvas::Path::new(|b| {
            b.arc(canvas::path::Arc {
                center,
                radius: r,
                start_angle: iced::Radians(start),
                end_angle: iced::Radians(start + TAU * 0.72),
            });
        });
        frame.stroke(
            &arc,
            canvas::Stroke::default()
                .with_color(self.color)
                .with_width(1.8)
                .with_line_cap(canvas::LineCap::Round),
        );
        vec![frame.into_geometry()]
    }
}

/// What a message is about, which sets its colour and icon.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::view) enum Tone {
    Info,
    Success,
    Warning,
    Danger,
}

/// The one message bar every page uses: a soft tint of its tone behind
/// the words, a 1px edge of the same tone, 12 px corners. An optional bold
/// title, an action (Undo, Try again) and a close button.
pub(in crate::app::view) fn message_bar<'a>(
    k: Colors,
    tone: Tone,
    title: Option<&str>,
    text_line: impl ToString,
    action: Option<(&str, Msg)>,
    dismiss: Option<Msg>,
) -> El<'a> {
    let (color, glyph) = match tone {
        Tone::Info => (k.accent, Icon::InfoCircle),
        Tone::Success => (k.success, Icon::Check),
        Tone::Warning => (k.warning, Icon::AlertTriangle),
        Tone::Danger => (k.danger, Icon::AlertCircle),
    };
    let words: El<'a> = match title {
        Some(t) => column![
            strong(t.to_string(), 13, k.text),
            label(text_line.to_string(), 12, k.secondary)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
        ]
        .spacing(1)
        .width(Length::Fill)
        .into(),
        None => label(text_line.to_string(), 12, k.text)
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .into(),
    };
    let mut line = row![icon(glyph, 14).color(color), words]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some((name, msg)) = action {
        line = line.push(
            button(strong(name.to_string(), 13, color))
                .padding([2, 4])
                .on_press(msg)
                .style(button_paint(k, Btn::Plain)),
        );
    }
    if let Some(msg) = dismiss {
        line = line.push(
            button(icon(Icon::X, 12).color(k.tertiary))
                .padding([4, 6])
                .on_press(msg)
                .style(button_paint(k, Btn::Plain)),
        );
    }
    container(line)
        .width(Length::Fill)
        .padding([9, 14])
        .style(boxed(alpha(color, 0.10), alpha(color, 0.28), 1., 12.))
        .into()
}
