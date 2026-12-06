//! 60fps canvas renderers for the animated Home Share tile (icon badge,
//! progress shimmer rail, and top transfer light beam). Every program is
//! wrapped in `crate::layers::clean_canvas` at the call site.

use crate::{
    app::Msg,
    theme::{alpha, rgb, Colors},
};
use iced::{mouse, widget::canvas, Color, Point, Radians, Rectangle, Renderer, Theme};
use std::f32::consts::PI;

#[derive(Clone, Copy)]
pub(super) enum ShareBadgeKind {
    Sending,
    Receiving,
    Listening,
    Offer,
    Nearby,
    Done { elapsed: f32 },
    Idle,
}

pub(super) struct ShareBadgeCanvas {
    pub kind: ShareBadgeKind,
    pub t: f32,
    pub k: Colors,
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
                // Still: Home doesn't redraw just for others being nearby.
                for i in 0..2 {
                    let p = 0.3 + i as f32 * 0.4;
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
pub(super) enum RailMode {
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

pub(super) struct ShareProgressRail {
    pub mode: RailMode,
    pub t: f32,
    pub track: Color,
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
                // `max`/`min`, not `clamp`: a frame narrower than it is tall must not panic.
                let fill_w = (w * frac.clamp(0.0, 1.0)).max(h).min(w);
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
                let pill_w = (w * 0.32).max(24.0).min(w);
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

pub(super) struct ShareTopBeam {
    pub color: Color,
    pub inbound: bool,
    pub t: f32,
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
