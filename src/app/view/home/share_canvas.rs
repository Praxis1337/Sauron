//! 60fps canvas renderers for the animated Home Share tile (progress
//! shimmer rail and top transfer light beam). Every program is wrapped in
//! `crate::layers::clean_canvas` at the call site.

use crate::{app::Msg, theme::alpha};
use iced::{mouse, widget::canvas, Color, Point, Rectangle, Renderer, Theme};
use std::f32::consts::PI;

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
