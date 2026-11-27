#![allow(unused_imports)]
use super::super::{
    glass, halo, qr, story, App, FaceCheck, Guide, Modal, Msg, PhoneFill, PhoneRun, PhoneStep,
    Setup, Switch, UnlockHow, VaultPick,
};
use super::{
    widgets::*, Detector, El, BAR, INSPECTOR, INSPECTOR_NARROW, MAX_CONTENT, SETTINGS_NAV, SIDEBAR,
    SIDEBAR_COMPACT,
};
use crate::{
    icons::{icon, Icon},
    layers::{clean_canvas, Layers},
    theme::{
        alpha, bar_paint, boxed, button_paint, entry_paint, fill, mix, pad, rail, rgb, ui_font,
        Btn, Colors,
    },
};
use beaucold::{
    cli::Tab,
    config::{SecurityPreset, ThemeMode},
    share::{crypto::format_pin, format_bytes, TransferDirection, TransferState},
    vault::{self, Mode},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, canvas, column, container, image, mouse_area, progress_bar, row, scrollable, text,
        text_input, Column, Row, Space, Stack,
    },
    Alignment, Color, Element, Length, Point, Radians, Rectangle, Renderer, Theme,
};
use std::{f32::consts::PI, path::Path, path::PathBuf, time::Instant};

/// Fixed height shared by the three compact tool cards on Home so the Share
/// box never shifts or resizes when transfers start, progress, or finish.
const HOME_TILE_HEIGHT: f32 = 160.0;

#[derive(Clone, Copy)]
enum ShareBadgeKind {
    Sending,
    Receiving,
    Listening,
    Offer,
    Nearby,
    Done { elapsed: f32 },
    Idle,
}

struct ShareBadgeCanvas {
    kind: ShareBadgeKind,
    t: f32,
    k: Colors,
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> canvas::Path {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    canvas::Path::new(|b| {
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
    })
}

fn draw_tray(frame: &mut canvas::Frame, cx: f32, y: f32, s: f32, color: Color, a: f32) {
    let stroke = canvas::Stroke::default()
        .with_color(alpha(color, a))
        .with_width((3.4 * s).max(1.5))
        .with_line_cap(canvas::stroke::LineCap::Round)
        .with_line_join(canvas::stroke::LineJoin::Round);
    let r = 4.0 * s;
    let tray = canvas::Path::new(|b| {
        b.move_to(Point::new(cx - 13.0 * s, y - 4.0 * s));
        b.line_to(Point::new(cx - 13.0 * s, y + 7.0 * s - r));
        b.arc_to(
            Point::new(cx - 13.0 * s, y + 7.0 * s),
            Point::new(cx - 13.0 * s + r, y + 7.0 * s),
            r,
        );
        b.line_to(Point::new(cx + 13.0 * s - r, y + 7.0 * s));
        b.arc_to(
            Point::new(cx + 13.0 * s, y + 7.0 * s),
            Point::new(cx + 13.0 * s, y + 7.0 * s - r),
            r,
        );
        b.line_to(Point::new(cx + 13.0 * s, y - 4.0 * s));
    });
    frame.stroke(&tray, stroke);
}

fn draw_arrow(frame: &mut canvas::Frame, cx: f32, cy: f32, dir: f32, s: f32, color: Color, a: f32) {
    let stroke = canvas::Stroke::default()
        .with_color(alpha(color, a))
        .with_width((3.4 * s).max(1.5))
        .with_line_cap(canvas::stroke::LineCap::Round)
        .with_line_join(canvas::stroke::LineJoin::Round);
    let arrow = canvas::Path::new(|b| {
        b.move_to(Point::new(cx, cy - 9.0 * dir * s));
        b.line_to(Point::new(cx, cy + 8.5 * dir * s));
        b.move_to(Point::new(cx - 7.5 * s, cy + 1.0 * dir * s));
        b.line_to(Point::new(cx, cy + 8.5 * dir * s));
        b.line_to(Point::new(cx + 7.5 * s, cy + 1.0 * dir * s));
    });
    frame.stroke(&arrow, stroke);
}

impl canvas::Program<Msg> for ShareBadgeCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{path::Arc, stroke, Frame, Path, Stroke};
        if bounds.width < 1.0 || bounds.height < 1.0 {
            return Vec::new();
        }
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let s = side / 80.0;
        let cx = bounds.width * 0.5;
        let cy = bounds.height * 0.5;
        let k = self.k;
        let t = self.t;

        let bg = match self.kind {
            ShareBadgeKind::Sending | ShareBadgeKind::Offer => {
                alpha(k.accent, if k.dark { 0.18 } else { 0.14 })
            }
            ShareBadgeKind::Receiving | ShareBadgeKind::Listening | ShareBadgeKind::Done { .. } => {
                alpha(k.success, if k.dark { 0.17 } else { 0.14 })
            }
            ShareBadgeKind::Nearby | ShareBadgeKind::Idle => {
                if k.dark {
                    rgb(0x3a3936)
                } else {
                    rgb(0xf3efe5)
                }
            }
        };
        let badge_rect = rounded_rect(0.0, 0.0, side, side, 22.0 * s);
        frame.fill(&badge_rect, bg);

        match self.kind {
            ShareBadgeKind::Sending => {
                let p1 = (t * 0.95).fract();
                let p2 = (p1 + 0.5).fract();
                for p in [p1, p2] {
                    let y = (50.0 - p * 30.0) * s;
                    let a = (p * PI).sin();
                    draw_arrow(&mut frame, cx, y, -1.0, s, k.accent, a);
                }
                for (i, dx) in [(-19.0_f32), 19.0].iter().enumerate() {
                    let sp = (t * 1.1 + (i as f32 + 1.0) * 0.37).fract();
                    let py = (58.0 - sp * 40.0) * s;
                    let dot = Path::circle(Point::new(cx + dx * s, py), (2.2 * s).max(1.0));
                    frame.fill(&dot, alpha(k.accent, (sp * PI).sin() * 0.68));
                }
                draw_tray(&mut frame, cx, 52.0 * s, s, k.accent, 0.92);
            }
            ShareBadgeKind::Receiving => {
                let p1 = (t * 0.95).fract();
                let p2 = (p1 + 0.5).fract();
                for p in [p1, p2] {
                    let y = (18.0 + p * 30.0) * s;
                    let a = (p * PI).sin();
                    draw_arrow(&mut frame, cx, y, 1.0, s, k.success, a);
                }
                for (i, dx) in [(-19.0_f32), 19.0].iter().enumerate() {
                    let sp = (t * 1.1 + (i as f32 + 1.0) * 0.37).fract();
                    let py = (18.0 + sp * 40.0) * s;
                    let dot = Path::circle(Point::new(cx + dx * s, py), (2.2 * s).max(1.0));
                    frame.fill(&dot, alpha(k.success, (sp * PI).sin() * 0.68));
                }
                draw_tray(&mut frame, cx, 52.0 * s, s, k.success, 0.95);
            }
            ShareBadgeKind::Listening => {
                for i in 0..2 {
                    let p = (t * 0.52 + i as f32 * 0.5).fract();
                    let r = (10.0 + p * 22.0) * s;
                    let a = (1.0 - p).powi(2) * 0.55;
                    let ring = Path::circle(Point::new(cx, cy), r);
                    frame.stroke(
                        &ring,
                        Stroke::default()
                            .with_color(alpha(k.success, a))
                            .with_width((2.4 * s).max(1.1)),
                    );
                }
                let bob = (t * 2.4).sin() * 1.6;
                draw_arrow(&mut frame, cx, (35.0 + bob) * s, 1.0, s, k.success, 1.0);
                draw_tray(&mut frame, cx, 50.0 * s, s, k.success, 0.95);
            }
            ShareBadgeKind::Offer => {
                let wave = (t * 3.2).sin().abs();
                let drop_y = 30.0 + (1.0 - (1.0 - wave).powi(2)) * 8.0;
                draw_arrow(&mut frame, cx, drop_y * s, 1.0, s, k.accent, 1.0);
                draw_tray(&mut frame, cx, 52.0 * s, s, k.accent, 1.0);
            }
            ShareBadgeKind::Nearby => {
                for i in 0..2 {
                    let p = (t * 0.65 + i as f32 * 0.5).fract();
                    let arc = Path::new(|b| {
                        b.arc(Arc {
                            center: Point::new(cx + 12.0 * s, cy - 12.0 * s),
                            radius: (6.0 + p * 14.0) * s,
                            start_angle: Radians(PI * 0.55),
                            end_angle: Radians(PI * 1.1),
                        });
                    });
                    frame.stroke(
                        &arc,
                        Stroke::default()
                            .with_color(alpha(k.accent, (p * PI).sin() * 0.55))
                            .with_width((2.4 * s).max(1.1))
                            .with_line_cap(stroke::LineCap::Round),
                    );
                }
                draw_arrow(&mut frame, cx, 35.0 * s, 1.0, s, k.text, 0.9);
                draw_tray(&mut frame, cx, 50.0 * s, s, k.text, 0.9);
            }
            ShareBadgeKind::Done { elapsed } => {
                let ring_p = (elapsed / 0.75).clamp(0.0, 1.0);
                if ring_p < 1.0 {
                    let ring = Path::circle(Point::new(cx, cy), (11.0 + ring_p * 21.0) * s);
                    frame.stroke(
                        &ring,
                        Stroke::default()
                            .with_color(alpha(k.success, (1.0 - ring_p) * 0.75))
                            .with_width((3.0 * s).max(1.2)),
                    );
                }
                let check_p = (elapsed / 0.34).clamp(0.0, 1.0);
                if check_p > 0.0 {
                    let s1 = (check_p / 0.42).clamp(0.0, 1.0);
                    let s2 = ((check_p - 0.42) / 0.58).clamp(0.0, 1.0);
                    let check = Path::new(|b| {
                        b.move_to(Point::new(27.0 * s, 41.0 * s));
                        b.line_to(Point::new((27.0 + 9.0 * s1) * s, (41.0 + 9.0 * s1) * s));
                        if s2 > 0.0 {
                            b.line_to(Point::new((36.0 + 18.0 * s2) * s, (50.0 - 19.0 * s2) * s));
                        }
                    });
                    frame.stroke(
                        &check,
                        Stroke::default()
                            .with_color(k.success)
                            .with_width((4.4 * s).max(2.0))
                            .with_line_cap(stroke::LineCap::Round)
                            .with_line_join(stroke::LineJoin::Round),
                    );
                }
            }
            ShareBadgeKind::Idle => {
                draw_arrow(&mut frame, cx, 35.0 * s, 1.0, s, k.text, 0.85);
                draw_tray(&mut frame, cx, 50.0 * s, s, k.text, 0.85);
            }
        }

        vec![frame.into_geometry()]
    }
}

#[derive(Clone, Copy)]
enum RailMode {
    Progress {
        frac: f32,
        color: Color,
        inbound: bool,
    },
    Indeterminate {
        color: Color,
    },
    Done {
        color: Color,
    },
}

struct ShareProgressRail {
    mode: RailMode,
    t: f32,
    track: Color,
}

impl canvas::Program<Msg> for ShareProgressRail {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        if bounds.width < 1.0 || bounds.height < 1.0 {
            return Vec::new();
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let r = h * 0.5;

        frame.fill(&rounded_rect(0.0, 0.0, w, h, r), self.track);

        match self.mode {
            RailMode::Progress {
                frac,
                color,
                inbound,
            } => {
                let fill_w = (w * frac.clamp(0.0, 1.0)).clamp(h, w);
                frame.fill(&rounded_rect(0.0, 0.0, fill_w, h, r), color);
                if fill_w > 12.0 {
                    let phase = (self.t * 0.78).fract();
                    let pos = if inbound { 1.0 - phase } else { phase };
                    let outer_w = (fill_w * 0.42).clamp(16.0, 64.0);
                    let center = -outer_w * 0.35 + pos * (fill_w + outer_w * 0.7);
                    for (span, glow_a) in [(outer_w, 0.18_f32), (outer_w * 0.48, 0.34)] {
                        let x0 = (center - span * 0.5).max(0.0);
                        let x1 = (center + span * 0.5).min(fill_w);
                        if x1 - x0 > 1.0 {
                            frame.fill(
                                &rounded_rect(x0, 0.0, x1 - x0, h, r),
                                alpha(Color::WHITE, glow_a),
                            );
                        }
                    }
                }
            }
            RailMode::Indeterminate { color } => {
                let pill_w = (w * 0.32).clamp(24.0, w);
                let pos = 0.5 - 0.5 * (self.t * 2.4).cos();
                let x = pos * (w - pill_w);
                frame.fill(&rounded_rect(x, 0.0, pill_w, h, r), color);
            }
            RailMode::Done { color } => {
                frame.fill(&rounded_rect(0.0, 0.0, w, h, r), color);
            }
        }

        vec![frame.into_geometry()]
    }
}

struct ShareTopBeam {
    color: Color,
    inbound: bool,
    t: f32,
}

impl canvas::Program<Msg> for ShareTopBeam {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        if bounds.width < 2.0 || bounds.height < 0.5 {
            return Vec::new();
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let phase = (self.t * 0.56).fract();
        let pos = if self.inbound { 1.0 - phase } else { phase };
        let fade = (phase * PI).sin();
        let center = pos * w;
        for (frac, a) in [(0.44_f32, 0.24_f32), (0.24, 0.52), (0.10, 0.88)] {
            let span = (w * frac).max(8.0);
            let x0 = (center - span * 0.5).max(0.0);
            let x1 = (center + span * 0.5).min(w);
            if x1 - x0 > 0.5 {
                frame.fill(
                    &rounded_rect(x0, 0.0, x1 - x0, h, h * 0.5),
                    alpha(self.color, a * fade),
                );
            }
        }
        vec![frame.into_geometry()]
    }
}

#[derive(Clone, Copy)]
enum TileTone {
    Normal,
    Accent,
    Success,
    OfferGlow,
}

fn share_card_paint(
    k: Colors,
    tone: TileTone,
    t: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
    move |_, status| {
        let base_bg = if k.dark { rgb(0x30302e) } else { Color::WHITE };
        let (edge, shadow) = match tone {
            TileTone::Normal => (
                if k.dark { rgb(0x3a3936) } else { rgb(0xe8e3d7) },
                iced::Shadow::default(),
            ),
            TileTone::Accent => (
                alpha(k.accent, if k.dark { 0.42 } else { 0.34 }),
                iced::Shadow {
                    color: alpha(k.accent, if k.dark { 0.16 } else { 0.12 }),
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
            ),
            TileTone::Success => (
                alpha(k.success, if k.dark { 0.42 } else { 0.34 }),
                iced::Shadow {
                    color: alpha(k.success, if k.dark { 0.15 } else { 0.12 }),
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
            ),
            TileTone::OfferGlow => {
                let pulse = 0.5 + 0.5 * (t * 2.8).sin();
                (
                    alpha(k.accent, if k.dark { 0.34 } else { 0.28 } + pulse * 0.28),
                    iced::Shadow {
                        color: alpha(k.accent, (if k.dark { 0.14 } else { 0.10 }) + pulse * 0.10),
                        offset: iced::Vector::new(0.0, 6.0),
                        blur_radius: 16.0 + pulse * 10.0,
                    },
                )
            }
        };
        let shade = if k.dark { Color::WHITE } else { Color::BLACK };
        let bg = match status {
            button::Status::Hovered | button::Status::Pressed => {
                mix(base_bg, shade, if k.dark { 0.06 } else { 0.03 })
            }
            _ => base_bg,
        };
        button::Style {
            background: Some(bg.into()),
            text_color: k.text,
            border: iced::Border {
                color: edge,
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow,
            ..Default::default()
        }
    }
}

fn short_home_text(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 4 {
        return s.to_owned();
    }
    let keep = max_chars - 1;
    let prefix: String = s.chars().take(keep).collect();
    format!("{prefix}…")
}

fn short_home_path(home: &Path, dir: &Path, max_chars: usize) -> String {
    let pretty = if let Ok(rel) = dir.strip_prefix(home) {
        if rel.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rel.display())
        }
    } else {
        dir.display().to_string()
    };
    short_home_text(&pretty, max_chars)
}

fn compact_eta(remaining_bytes: u64, bytes_per_sec: u64) -> Option<String> {
    if bytes_per_sec == 0 || remaining_bytes == 0 {
        return None;
    }
    let secs = (remaining_bytes / bytes_per_sec).max(1);
    if secs < 60 {
        Some(format!("{secs} s left"))
    } else {
        Some(format!("{} min left", secs.div_ceil(60)))
    }
}

fn single_line<'a>(s: impl ToString, size: u16, color: Color) -> El<'a> {
    container(label(s, size, color).wrapping(iced::widget::text::Wrapping::None))
        .width(Length::Fill)
        .clip(true)
        .into()
}

impl App {
    // ------------------------------------------------------------------- Home

    /// An area's state for its button and popup: words, dot colour,
    /// whether it needs a look, and whether its checks are on.
    pub(super) fn area_state(&self, k: Colors, area: usize) -> (String, Color, bool, bool) {
        let c = &self.c;
        let on = c.monitoring
            && match area {
                0 => c.watch_vnc || c.watch_rdp || c.watch_ssh || c.watch_tools || c.watch_sessions,
                1 => c.watch_processes,
                _ => c.device_alerts || c.screenshot_alerts,
            };
        let n = self.review[area];
        if n > 0 {
            return (format!("{n} to review"), k.accent, true, on);
        }
        if !c.monitoring {
            return ("Paused".into(), k.tertiary, false, on);
        }
        if !on {
            return ("Off".into(), k.tertiary, false, on);
        }
        if area == 2 && (self.camera_in_use || self.microphone_in_use) {
            let what = match (self.camera_in_use, self.microphone_in_use) {
                (true, true) => "Camera and mic in use",
                (true, false) => "Camera in use",
                _ => "Microphone in use",
            };
            return (what.into(), k.warning, false, on);
        }
        let calm = match area {
            0 => "No one is connected",
            1 => "Nothing unusual",
            _ => "Not in use",
        };
        (calm.into(), k.success, false, on)
    }

    /// Monitor: how each area is, as four big buttons that open their status
    /// popup, and the everyday actions. The details stay in the log.
    pub(super) fn monitor(&self, k: Colors) -> El<'_> {
        let to_review: u32 = self.review.iter().sum();
        let (heading, sub) = if !self.active() {
            (
                "Checks are paused.".to_string(),
                "Resume them to hear about anything unusual.",
            )
        } else if self.unseen > 0 {
            let n = to_review.max(1);
            (
                if n == 1 {
                    "One thing to review.".to_string()
                } else {
                    format!("{n} things to review.")
                },
                "Open an area to see how it is.",
            )
        } else {
            (
                "Your post is quiet.".to_string(),
                "Nothing unusual right now.",
            )
        };
        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let open = self.open_dirs.len();
        let files = if open > 0 {
            (format!("{open} open"), k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Nothing protected yet".to_string(), k.tertiary)
        };
        let card = |glyph: Icon,
                    name: &'static str,
                    state: String,
                    color: Color,
                    alert: bool,
                    msg: Msg|
         -> El<'_> {
            let glyph_box = container(icon(glyph, 18).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    12.,
                ));
            button(
                row![
                    glyph_box,
                    column![
                        strong(name, 14, k.text),
                        row![dot(color, 7.), label(state, 12, k.secondary)]
                            .spacing(7)
                            .align_y(Alignment::Center),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                    icon(Icon::ChevronRight, 14).color(k.tertiary),
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(18)
            .on_press(msg)
            .style(button_paint(k, Btn::Tile(alert)))
            .into()
        };
        let area = |i: usize, glyph: Icon, name: &'static str| -> El<'_> {
            let (state, color, alert, _) = self.area_state(k, i);
            card(glyph, name, state, color, alert, Msg::Status(Some(i)))
        };
        let cards = vec![
            area(0, Icon::Desktop, "Remote access"),
            area(1, Icon::AlertTriangle, "Suspicious actions"),
            area(2, Icon::Eye, "Camera & screen"),
            card(
                Icon::Lock,
                "Your files",
                files.0,
                files.1,
                false,
                Msg::Tab(Tab::Vault),
            ),
        ];
        // Two columns, or one when the window is narrow.
        let per_row = if self.content_width() < 600. { 1 } else { 2 };
        let grid = grid_of(cards, per_row);
        let mut actions = Row::new().spacing(10);
        if self.unseen > 0 {
            actions = actions.push(btn(
                k,
                Btn::Primary,
                Some(Icon::Check),
                "Mark as seen",
                Some(Msg::Ack),
            ));
        }
        actions = actions
            .push(btn(
                k,
                if self.unseen > 0 {
                    Btn::Push
                } else {
                    Btn::Primary
                },
                Some(Icon::Lock),
                "Lock everything",
                (open > 0 && !self.busy).then_some(Msg::LockAll),
            ))
            .push(if self.c.monitoring {
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Pause),
                    "Pause checks",
                    Some(Msg::Toggle(Switch::Monitoring, false)),
                )
            } else {
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Play),
                    "Resume checks",
                    Some(Msg::Toggle(Switch::Monitoring, true)),
                )
            });
        let checked = match self.last_check.map(|t| t.elapsed().as_secs()) {
            Some(s) if s < 5 => "Last checked just now".to_string(),
            Some(s) => format!("Last checked {s}s ago"),
            None => String::new(),
        };
        column![
            text(heading)
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(6., 0., 0., 1.)),
            container(grid).padding(pad(30., 0., 0., 0.)),
            container(actions).padding(pad(20., 0., 0., 0.)),
            Space::new().height(Length::Fill),
            label(checked, 12, k.tertiary),
        ]
        .max_width(760)
        .height(Length::Fill)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// Home: a greeting, log time (planned), and the tools of this post.
    pub(super) fn home(&self, k: Colors) -> El<'_> {
        use chrono::Timelike;
        let greeting = match chrono::Local::now().hour() {
            5..=11 => "Good morning.",
            12..=17 => "Good afternoon.",
            _ => "Good evening.",
        };
        let sub = if self.unseen > 0 {
            "Something on your session needs a look."
        } else {
            "Here's your post today."
        };
        // Log time: planned, so its card shows the layout without numbers.
        let figure = |value: &'static str, name: &'static str, size: f32| -> El<'_> {
            column![
                text(value)
                    .size(size)
                    .color(k.tertiary)
                    .font(crate::theme::serif_font()),
                label(name, 12, k.tertiary),
            ]
            .spacing(4)
            .into()
        };
        let mut bars = Row::new().spacing(7).align_y(Alignment::End);
        let mut days = Row::new().spacing(7);
        for d in ["M", "T", "W", "T", "F", "S", "S"] {
            bars = bars.push(container(Space::new().width(16).height(6)).style(fill(k.track, 4.)));
            days = days.push(
                container(label(d, 10, k.tertiary))
                    .width(16)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        let log_card = button(
            row![
                figure("–h –m", "Logged today", 40.),
                container(Space::new().width(1).height(44)).style(fill(k.separator, 0.)),
                figure("–h –m", "This week", 26.),
                fill_w(),
                column![
                    container(strong("Soon", 10, k.accent))
                        .padding([2, 7])
                        .style(fill(alpha(k.accent, 0.14), 999.)),
                    if self.content_width() < 600. {
                        Element::from(Space::new())
                    } else {
                        container(column![bars, days].spacing(6))
                            .padding(pad(8., 0., 0., 0.))
                            .into()
                    },
                ]
                .align_x(Alignment::End),
            ]
            .spacing(24)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([20, 24])
        .on_press(Msg::Tab(Tab::LogTime))
        .style(button_paint(k, Btn::Tile(false)));

        let t = self.t();
        let managed_count = self
            .c
            .encrypt_dirs
            .iter()
            .filter(|d| vault::managed(&self.p, d))
            .count();
        let managed = managed_count > 0;
        let open = self.open_dirs.len();
        let vault_state = if open > 0 {
            (format!("{open} open"), k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Not set up".to_string(), k.tertiary)
        };
        let vault_tag = if self.helper_ready {
            "gocryptfs"
        } else {
            "Set up"
        };
        let vault_sub = if let Some(first_open) = self.open_dirs.iter().next() {
            let p = short_home_path(&self.p.home_dir, first_open, 22);
            if open > 1 {
                format!("{p} +{}", open - 1)
            } else {
                p
            }
        } else if managed {
            format!(
                "{managed_count} protected folder{}",
                if managed_count == 1 { "" } else { "s" }
            )
        } else {
            "Encrypt browsers & folders".to_string()
        };

        let review: u32 = self.review.iter().sum();
        let session_state = if review > 0 || self.unseen > 0 {
            (format!("{} to review", review.max(1)), k.accent, true)
        } else if !self.active() {
            ("Paused".to_string(), k.tertiary, false)
        } else {
            ("All good".to_string(), k.success, false)
        };
        let session_tag = if !self.active() {
            "Paused".to_string()
        } else {
            match self.last_check.map(|at| at.elapsed().as_secs()) {
                Some(s) if s < 5 => "Just now".to_string(),
                Some(s) => format!("{s}s ago"),
                None => "Live".to_string(),
            }
        };
        let session_sub = if review > 0 || self.unseen > 0 {
            "Click to inspect alerts"
        } else if !self.active() {
            "Monitoring paused"
        } else {
            "SSH, VNC, camera & screen"
        };

        let static_tool = |glyph: Icon,
                           name: &'static str,
                           top_tag: String,
                           state: String,
                           sub_line: String,
                           color: Color,
                           alert: bool,
                           msg: Msg|
         -> El<'_> {
            let badge = container(icon(glyph, 17).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    11.,
                ));
            let top =
                row![badge, fill_w(), label(top_tag, 11, k.tertiary)].align_y(Alignment::Center);
            let status_row = row![dot(color, 7.), single_line(state, 12, k.secondary)]
                .spacing(6)
                .align_y(Alignment::Center);
            let body = column![
                top,
                Space::new().height(Length::Fill),
                column![
                    strong(name, 14, k.text),
                    status_row,
                    single_line(sub_line, 11, k.tertiary),
                ]
                .spacing(3),
                Space::new().height(7),
                Space::new().height(4),
            ]
            .height(Length::Fill);
            button(body)
                .width(Length::Fill)
                .height(HOME_TILE_HEIGHT)
                .padding(16)
                .on_press(msg)
                .style(button_paint(k, Btn::Tile(alert)))
                .into()
        };

        let share_card = self.home_share_card(k, t);

        let tools = vec![
            static_tool(
                Icon::Lock,
                "Vault",
                vault_tag.to_string(),
                vault_state.0,
                vault_sub,
                vault_state.1,
                false,
                Msg::Tab(Tab::Vault),
            ),
            share_card,
            static_tool(
                Icon::Shield,
                "Session",
                session_tag,
                session_state.0,
                session_sub.to_string(),
                session_state.1,
                session_state.2,
                Msg::Status(None),
            ),
        ];
        let per_row = if self.content_width() < 520. {
            1
        } else if self.content_width() < 680. {
            2
        } else {
            3
        };
        let tools = grid_of(tools, per_row);
        column![
            text(greeting)
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(6., 0., 0., 1.)),
            container(log_card).padding(pad(28., 0., 0., 0.)),
            container(tools).padding(pad(14., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// Stationary, animated Home card for Cluster Share (fixed 160px height
    /// with live upload/download progress, radar listening state, incoming
    /// offers, and completion checkmark inside the icon badge).
    fn home_share_card(&self, k: Colors, t: f32) -> El<'_> {
        let vault_on = self.share_uses_vault();
        let vault_locked = self.share_vault_locked();
        let peer_count = self.share.peers.len();
        let recv_peers = self.share.peers.iter().filter(|p| p.receiving).count();
        let pending_n = self.share.pending_offers();

        let pill = |text_val: String, fg: Color, bg: Color, edge: Color, is_mono: bool| -> El<'_> {
            let content: El<'_> = if is_mono {
                mono(text_val, fg).size(11).into()
            } else {
                strong(text_val, 11, fg).into()
            };
            container(content)
                .padding([2, 8])
                .style(boxed(bg, edge, 1.0, 999.0))
                .into()
        };

        let host_bg = if k.dark { rgb(0x3a3936) } else { rgb(0xf3efe5) };
        let pulse_alpha = 0.70 + 0.30 * (t * 3.4).sin().abs();

        let badge_kind: ShareBadgeKind;
        let card_tone: TileTone;
        let beam: Option<(Color, bool)>;
        let rail_mode: Option<RailMode>;
        let top_chip: Option<El<'_>>;
        let dot_color: Color;
        let primary_line: String;
        let secondary_line: String;
        let secondary_color: Color;
        let mut clickable_pin = false;

        if let Some(tr) = self.share.active_transfer() {
            let is_recv = tr.direction == TransferDirection::Receive;
            let active_color = if is_recv { k.success } else { k.accent };
            let soft_bg = alpha(active_color, if k.dark { 0.16 } else { 0.13 });
            let soft_edge = alpha(active_color, if k.dark { 0.38 } else { 0.32 });
            badge_kind = if is_recv {
                ShareBadgeKind::Receiving
            } else {
                ShareBadgeKind::Sending
            };
            card_tone = if is_recv {
                TileTone::Success
            } else {
                TileTone::Accent
            };
            beam = Some((active_color, is_recv));
            dot_color = alpha(active_color, pulse_alpha);
            secondary_color = k.tertiary;

            let name = short_home_text(&tr.name, 16);
            match tr.state {
                TransferState::Active {
                    done_bytes,
                    bytes_per_sec,
                } => {
                    let has_total = tr.total_bytes > 0;
                    let frac = if has_total {
                        (done_bytes as f32 / tr.total_bytes as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let pct = (frac * 100.0).round() as u32;
                    let arrow = if is_recv { "↓" } else { "↑" };
                    let chip_text = if has_total {
                        format!("{arrow} {pct}%")
                    } else if is_recv {
                        "↓ Live".to_string()
                    } else {
                        "↑ Live".to_string()
                    };
                    top_chip = Some(pill(chip_text, active_color, soft_bg, soft_edge, true));
                    primary_line = if is_recv {
                        format!("Receiving {name}")
                    } else {
                        format!("Sending {name}")
                    };
                    let mut parts = vec![format!(
                        "{} {}",
                        if is_recv { "from" } else { "to" },
                        tr.peer_host
                    )];
                    if bytes_per_sec > 0 {
                        parts.push(format!("{}/s", format_bytes(bytes_per_sec)));
                        if let Some(eta) =
                            compact_eta(tr.total_bytes.saturating_sub(done_bytes), bytes_per_sec)
                        {
                            parts.push(eta);
                        }
                    } else if has_total {
                        parts.push(format_bytes(done_bytes));
                    }
                    secondary_line = parts.join(" · ");
                    rail_mode = Some(if has_total {
                        RailMode::Progress {
                            frac,
                            color: active_color,
                            inbound: is_recv,
                        }
                    } else {
                        RailMode::Indeterminate {
                            color: active_color,
                        }
                    });
                }
                TransferState::WaitingAccept => {
                    top_chip = Some(pill(
                        "Waiting".to_string(),
                        active_color,
                        soft_bg,
                        soft_edge,
                        false,
                    ));
                    primary_line = format!("Waiting · {name}");
                    secondary_line = format!("for {} to accept", tr.peer_host);
                    rail_mode = Some(RailMode::Indeterminate {
                        color: active_color,
                    });
                }
                _ => {
                    top_chip = Some(pill(
                        if is_recv { "Starting" } else { "Pairing" }.to_string(),
                        active_color,
                        soft_bg,
                        soft_edge,
                        false,
                    ));
                    primary_line = if is_recv {
                        format!("Receiving {name}")
                    } else {
                        format!("Connecting · {name}")
                    };
                    secondary_line =
                        format!("{} {}", if is_recv { "from" } else { "to" }, tr.peer_host);
                    rail_mode = Some(RailMode::Indeterminate {
                        color: active_color,
                    });
                }
            }
        } else if let Some(offer) = self.share.pending_offer() {
            badge_kind = ShareBadgeKind::Offer;
            card_tone = TileTone::OfferGlow;
            beam = None;
            rail_mode = None;
            dot_color = alpha(k.accent, pulse_alpha);
            top_chip = Some(pill(
                if pending_n == 1 {
                    "1 offer".to_string()
                } else {
                    format!("{pending_n} offers")
                },
                Color::WHITE,
                k.accent,
                k.accent,
                false,
            ));
            let name = short_home_text(&offer.name, 14);
            primary_line = if !offer.is_text && offer.total_bytes > 0 {
                format!("{name} ({})", format_bytes(offer.total_bytes))
            } else {
                name
            };
            secondary_line = format!("from {} · open to accept", offer.peer_host);
            secondary_color = k.tertiary;
        } else if let Some(done) = self.share.recent_done() {
            let is_recv = done.direction == TransferDirection::Receive;
            badge_kind = ShareBadgeKind::Done {
                elapsed: done.at.elapsed().as_secs_f32(),
            };
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = Some(RailMode::Done { color: k.success });
            dot_color = k.success;
            top_chip = Some(pill(
                if is_recv { "Saved" } else { "Sent" }.to_string(),
                k.success,
                alpha(k.success, if k.dark { 0.15 } else { 0.13 }),
                alpha(k.success, if k.dark { 0.36 } else { 0.30 }),
                false,
            ));
            primary_line = short_home_text(&done.name, 20);
            secondary_line = if is_recv {
                if done.is_text {
                    format!("snippet from {}", done.peer_host)
                } else if done.saved_in_vault {
                    format!("saved to Vault · {}", format_bytes(done.total_bytes))
                } else {
                    format!("saved · {}", format_bytes(done.total_bytes))
                }
            } else if done.is_text {
                format!("sent snippet to {}", done.peer_host)
            } else {
                format!(
                    "sent · {} to {}",
                    format_bytes(done.total_bytes),
                    done.peer_host
                )
            };
            secondary_color = k.tertiary;
        } else if self.share.receiving {
            badge_kind = ShareBadgeKind::Listening;
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = alpha(k.success, pulse_alpha);
            top_chip = None;
            clickable_pin = !self.share.pin.is_empty();
            primary_line = if peer_count > 0 {
                format!("Listening · {peer_count} nearby")
            } else {
                "Listening for files".to_string()
            };
            if vault_on && vault_locked {
                secondary_line = "Vault locked · click to unlock".to_string();
                secondary_color = k.warning;
            } else if recv_peers > 0 {
                secondary_line = format!("{recv_peers} receiving · click code to copy");
                secondary_color = k.tertiary;
            } else {
                secondary_line = "Click code to copy".to_string();
                secondary_color = k.tertiary;
            }
        } else if peer_count > 0 {
            badge_kind = ShareBadgeKind::Nearby;
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.success;
            top_chip = Some(pill(
                short_home_text(&self.share.local_host, 12),
                k.secondary,
                host_bg,
                k.separator,
                true,
            ));
            primary_line = format!(
                "{peer_count} post{} nearby",
                if peer_count == 1 { "" } else { "s" }
            );
            secondary_line = if recv_peers > 0 {
                format!("{recv_peers} receiving · receive off")
            } else {
                "Receive off · click to open".to_string()
            };
            secondary_color = k.tertiary;
        } else {
            badge_kind = ShareBadgeKind::Idle;
            card_tone = TileTone::Normal;
            beam = None;
            rail_mode = None;
            dot_color = k.tertiary;
            top_chip = Some(pill(
                short_home_text(&self.share.local_host, 12),
                k.tertiary,
                host_bg,
                k.separator,
                true,
            ));
            primary_line = "Ready · receive off".to_string();
            secondary_line = "Encrypted cluster LAN".to_string();
            secondary_color = k.tertiary;
        }

        let badge = clean_canvas(
            canvas(ShareBadgeCanvas {
                kind: badge_kind,
                t,
                k,
            })
            .width(40)
            .height(40),
        );

        let mut top_row = row![badge, fill_w()].align_y(Alignment::Center);
        if let Some(chip) = top_chip {
            top_row = top_row.push(chip);
        }

        let mut title_row = row![strong("Share", 14, k.text), fill_w()].align_y(Alignment::Center);
        if vault_on {
            let (tag_label, tag_color) = if vault_locked {
                ("Locked", k.warning)
            } else {
                ("Vault", k.success)
            };
            title_row = title_row.push(
                row![
                    icon(Icon::Lock, 10).color(tag_color),
                    label(tag_label, 10, tag_color),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            );
        }

        let status_row = row![
            dot(dot_color, 7.),
            single_line(primary_line, 12, k.secondary)
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let rail_slot: El<'_> = match rail_mode {
            Some(mode) => clean_canvas(
                canvas(ShareProgressRail {
                    mode,
                    t,
                    track: k.track,
                })
                .width(Length::Fill)
                .height(4),
            ),
            None => Space::new().height(4).into(),
        };

        let body = column![
            top_row,
            Space::new().height(Length::Fill),
            column![
                title_row,
                status_row,
                single_line(secondary_line, 11, secondary_color),
            ]
            .spacing(3),
            Space::new().height(7),
            rail_slot,
        ]
        .height(Length::Fill);

        let card_btn = button(body)
            .width(Length::Fill)
            .height(HOME_TILE_HEIGHT)
            .padding(16)
            .on_press(Msg::Tab(Tab::Share))
            .style(share_card_paint(k, card_tone, t));

        if beam.is_none() && !clickable_pin {
            return card_btn.into();
        }

        let mut layers = Stack::new().push(card_btn);

        if let Some((beam_color, inbound)) = beam {
            let beam_overlay = container(clean_canvas(
                canvas(ShareTopBeam {
                    color: beam_color,
                    inbound,
                    t,
                })
                .width(Length::Fill)
                .height(2),
            ))
            .width(Length::Fill)
            .padding(pad(0., 14., 0., 14.));
            layers = layers.push(beam_overlay);
        }

        if clickable_pin {
            let copied = self
                .share
                .pin_copied_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
            let pin_color = if copied { k.success } else { k.accent };
            let pin_inner: El<'_> = if copied {
                row![
                    icon(Icon::Check, 10).color(k.success),
                    strong("Copied", 11, k.success),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .into()
            } else {
                mono(format_pin(&self.share.pin), k.accent).size(11).into()
            };
            let pin_btn = button(container(pin_inner).padding([3, 9]).style(boxed(
                alpha(pin_color, if k.dark { 0.16 } else { 0.13 }),
                alpha(pin_color, if k.dark { 0.40 } else { 0.34 }),
                1.0,
                999.0,
            )))
            .padding(0)
            .on_press(Msg::ShareCopyPin)
            .style(button_paint(k, Btn::Plain));

            let pin_overlay = container(
                container(pin_btn)
                    .height(40)
                    .align_y(alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .padding(pad(16., 16., 0., 0.))
            .align_x(alignment::Horizontal::Right);
            layers = layers.push(pin_overlay);
        }

        layers.width(Length::Fill).height(HOME_TILE_HEIGHT).into()
    }

    /// Log time: planned. The page shows what it will hold, without numbers.
    pub(super) fn log_time(&self, k: Colors) -> El<'_> {
        let soon = row![
            container(icon(Icon::Activity, 20).color(k.accent))
                .width(44)
                .height(44)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(alpha(k.accent, 0.14), 12.)),
            column![
                strong("Coming in a future version", 15, k.text),
                label(
                    "BeauCold will count the time your session is in use on this post, without the time it's locked.",
                    12,
                    k.secondary
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let stat = |name: &'static str| -> El<'_> {
            glass::panel(
                k,
                16.,
                None,
                container(
                    column![
                        text("–h –m")
                            .size(30)
                            .color(k.tertiary)
                            .font(crate::theme::serif_font()),
                        label(name, 12, k.tertiary),
                    ]
                    .spacing(6),
                )
                .padding([16, 18])
                .width(Length::Fill),
            )
        };
        let mut week = Row::new().spacing(14).align_y(Alignment::End);
        for d in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
            week = week.push(
                column![
                    container(Space::new().width(Length::Fill).height(6)).style(fill(k.track, 5.)),
                    label(d, 11, k.tertiary),
                ]
                .spacing(6)
                .align_x(Alignment::Center)
                .width(Length::Fill),
            );
        }
        let week_card = glass::panel(
            k,
            16.,
            None,
            container(column![
                caption(k, "This week"),
                container(week).padding(pad(40., 0., 0., 0.))
            ])
            .padding([16, 18])
            .width(Length::Fill),
        );
        column![
            text("Log time.")
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(
                "Time your session was in use. Locked time doesn't count.",
                14,
                k.secondary
            ))
            .padding(pad(6., 0., 0., 1.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(soon).padding([20, 22])
            ))
            .padding(pad(26., 0., 0., 0.)),
            container(row![stat("Today"), stat("This week"), stat("This month")].spacing(12))
                .padding(pad(12., 0., 0., 0.)),
            container(week_card).padding(pad(12., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// The status popup: one area in detail, or the three areas to pick from.
    pub(super) fn status_sheet(&self, k: Colors, area: Option<usize>) -> El<'_> {
        const AREAS: [(Icon, &str, &str); 3] = [
            (
                Icon::Desktop,
                "Remote access",
                "Someone reaching your session from another computer",
            ),
            (
                Icon::AlertTriangle,
                "Suspicious actions",
                "Programs doing things you didn't ask for",
            ),
            (
                Icon::Eye,
                "Camera & screen",
                "Your camera, microphone or screen being used",
            ),
        ];
        let close = button(icon(Icon::X, 14).color(k.tertiary))
            .padding(8)
            .on_press(Msg::Close)
            .style(button_paint(k, Btn::Plain));
        let glyph_box = |glyph: Icon, alert: bool| -> El<'_> {
            container(icon(glyph, 18).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    12.,
                ))
                .into()
        };
        let Some(area) = area else {
            // All three areas, each opening its own popup.
            let mut rows = Column::new().spacing(8);
            for (i, (glyph, name, _)) in AREAS.into_iter().enumerate() {
                let (state, color, alert, _) = self.area_state(k, i);
                rows = rows.push(
                    button(
                        row![
                            glyph_box(glyph, alert),
                            column![
                                strong(name, 14, k.text),
                                row![dot(color, 7.), label(state, 12, k.secondary)]
                                    .spacing(7)
                                    .align_y(Alignment::Center),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            icon(Icon::ChevronRight, 14).color(k.tertiary),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .on_press(Msg::Status(Some(i)))
                    .style(button_paint(k, Btn::Tile(alert))),
                );
            }
            let mut note = Column::new();
            if self.limited_coverage() {
                note = note.push(
                    container(label(
                        "Some checks can't run on this post, so a few things may go unnoticed.",
                        12,
                        k.warning,
                    ))
                    .padding(pad(12., 0., 0., 0.)),
                );
            }
            return column![
                row![
                    column![
                        strong("Your session", 15, k.text),
                        label("What BeauCold keeps an eye on for you.", 12, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    close,
                ]
                .align_y(Alignment::Center),
                container(rows).padding(pad(16., 0., 0., 0.)),
                note,
            ]
            .into();
        };
        let area = area.min(2);
        let (glyph, name, about) = AREAS[area];
        let (state, color, alert, on) = self.area_state(k, area);
        let stats = self.areas[area];
        let today = stats.today();
        let last = stats.last().map(|t| {
            if t.date_naive() == chrono::Local::now().date_naive() {
                t.format("%H:%M").to_string()
            } else {
                t.format("%-d %b").to_string()
            }
        });
        let context = if alert {
            format!("Last at {}.", last.clone().unwrap_or_default())
        } else if !self.c.monitoring {
            "Checks are paused. Turn them back on in Settings.".to_string()
        } else if !on {
            "This check is turned off.".to_string()
        } else {
            "Checked just now. You'll get an alert the moment that changes.".to_string()
        };
        let fact = |name: &'static str, value: String| -> El<'_> {
            container(column![label(name, 11, k.tertiary), strong(value, 14, k.text)].spacing(3))
                .width(Length::Fill)
                .padding([10, 12])
                .style(glass::card(k, 12., None))
                .into()
        };
        let facts = row![
            fact(
                "Today",
                match today {
                    0 => "Nothing".to_string(),
                    1 => "1 time".to_string(),
                    n => format!("{n} times"),
                }
            ),
            fact("Last time", last.unwrap_or_else(|| "Never".into())),
            fact(
                "Checks",
                if !self.c.monitoring {
                    "Paused"
                } else if on {
                    "On"
                } else {
                    "Off"
                }
                .to_string()
            ),
        ]
        .spacing(8);
        let settings_link = button(
            row![
                label("Settings", 13, k.accent),
                icon(Icon::ChevronRight, 12).color(k.accent)
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([8, 4])
        .on_press(Msg::StatusSettings)
        .style(button_paint(k, Btn::Plain));
        let lock = btn(
            k,
            Btn::Push,
            Some(Icon::Lock),
            "Lock everything",
            (!self.open_dirs.is_empty() && !self.busy).then_some(Msg::LockAll),
        );
        let buttons = if alert {
            row![
                btn(k, Btn::Primary, None, "Mark as seen", Some(Msg::Ack)),
                lock,
                fill_w(),
                settings_link
            ]
        } else {
            row![
                btn(k, Btn::Push, None, "Close", Some(Msg::Close)),
                fill_w(),
                settings_link
            ]
        }
        .spacing(8)
        .align_y(Alignment::Center);
        column![
            row![
                glyph_box(glyph, alert),
                column![strong(name, 15, k.text), label(about, 12, k.secondary)]
                    .spacing(2)
                    .width(Length::Fill),
                close,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            container(
                row![
                    dot(color, 10.),
                    text(state)
                        .size(28)
                        .color(k.text)
                        .font(crate::theme::serif_font())
                ]
                .spacing(10)
                .align_y(Alignment::Center)
            )
            .padding(pad(18., 0., 0., 0.)),
            container(label(context, 13, k.secondary)).padding(pad(4., 0., 0., 0.)),
            container(facts).padding(pad(18., 0., 0., 0.)),
            container(buttons).padding(pad(20., 0., 0., 0.)),
        ]
        .into()
    }
}
