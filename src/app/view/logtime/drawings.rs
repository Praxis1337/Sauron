//! Log time's canvas drawings: the weekly goal ring, the session timeline
//! bar with its hover tooltips, and the striped legend swatch.

use crate::{
    app::Msg,
    theme::{alpha, mix, ui_font, Colors},
};
use chrono::{Local, TimeZone, Timelike};
use iced::{
    alignment, font, mouse,
    widget::{
        canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke},
        text,
    },
    Color, Event, Point, Rectangle, Renderer, Size, Theme,
};
use sauron::logtime::{format_hm, SegmentKind, TimelineSegment};

/// The weekly goal as a ring that fills clockwise from the top.
pub(super) struct GoalRing {
    pub(super) k: Colors,
    pub(super) fraction: f32,
}

impl canvas::Program<Msg> for GoalRing {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        use canvas::{path::Arc, stroke::LineCap};
        use std::f32::consts::{FRAC_PI_2, TAU};
        let mut frame = Frame::new(renderer, bounds.size());
        let size = bounds.width.min(bounds.height);
        if size < 1. {
            return vec![];
        }
        let center = frame.center();
        let radius = size * 0.415;
        let pen = Stroke::default()
            .with_width(size * 0.077)
            .with_line_cap(LineCap::Round);
        frame.stroke(
            &CanvasPath::circle(center, radius),
            pen.with_color(self.k.control_edge),
        );
        if self.fraction > 0. {
            let path = CanvasPath::new(|b| {
                b.arc(Arc {
                    center,
                    radius,
                    start_angle: iced::Radians(-FRAC_PI_2),
                    end_angle: iced::Radians(TAU * self.fraction - FRAC_PI_2),
                })
            });
            frame.stroke(&path, pen.with_color(self.k.accent));
        }
        vec![frame.into_geometry()]
    }
}

pub(super) const TIMELINE_BAR_Y: f32 = 28.;
pub(super) const TIMELINE_BAR_H: f32 = 18.;
pub(super) const TIMELINE_CANVAS_H: f32 = TIMELINE_BAR_Y + TIMELINE_BAR_H;

/// The session timeline bar between `win_start` and `win_end`.
pub(super) struct TimelineProgram {
    pub(super) k: Colors,
    pub(super) win_start: i64,
    pub(super) win_end: i64,
    /// The current time, marked with a thin line when it falls in the window.
    pub(super) now: i64,
    pub(super) segments: Vec<TimelineSegment>,
}

impl TimelineProgram {
    fn segment_x_range(&self, seg: &TimelineSegment, w: f32) -> Option<(f32, f32)> {
        let span = (self.win_end - self.win_start) as f32;
        if span <= 0. || w <= 2. {
            return None;
        }
        let s = seg.start.clamp(self.win_start, self.win_end);
        let e = seg.end.clamp(self.win_start, self.win_end);
        if e <= s {
            return None;
        }
        let x0 = ((s - self.win_start) as f32 / span) * w;
        let x1 = (((e - self.win_start) as f32 / span) * w)
            .max(x0 + 2.0)
            .min(w);
        Some((x0, x1))
    }

    fn hit_segment(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let pos = cursor.position_in(bounds)?;
        if pos.y < TIMELINE_BAR_Y - 4. || pos.y > TIMELINE_BAR_Y + TIMELINE_BAR_H + 4. {
            return None;
        }
        let w = bounds.width;
        let mut nearest: Option<(usize, f32)> = None;
        for (idx, seg) in self.segments.iter().enumerate() {
            let Some((x0, x1)) = self.segment_x_range(seg, w) else {
                continue;
            };
            if pos.x >= x0 && pos.x <= x1 {
                return Some(idx);
            }
            let dist = if pos.x < x0 { x0 - pos.x } else { pos.x - x1 };
            if dist <= 4.0 && nearest.is_none_or(|(_, best)| dist < best) {
                nearest = Some((idx, dist));
            }
        }
        nearest.map(|(idx, _)| idx)
    }
}

/// A timestamp as local `HH:MM`.
pub(in crate::app::view) fn format_clock(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0).single() {
        Some(dt) => format!("{:02}:{:02}", dt.hour(), dt.minute()),
        None => "--:--".to_string(),
    }
}

fn format_segment_tooltip(seg: &TimelineSegment) -> String {
    let kind = match seg.kind {
        SegmentKind::InUse => "In use",
        SegmentKind::Locked => "Locked",
    };
    let start = format_clock(seg.start);
    let end = format_clock(seg.end);
    let secs = (seg.end - seg.start).max(0) as u64;
    let dur = if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format_hm(secs, false)
    };
    format!("{kind} · {start} – {end} ({dur})")
}

impl canvas::Program<Msg> for TimelineProgram {
    type State = Option<usize>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Msg>> {
        if matches!(
            event,
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
        ) {
            let next = self.hit_segment(bounds, cursor);
            if *state != next {
                *state = next;
                return Some(canvas::Action::request_redraw());
            }
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.is_some() || self.hit_segment(bounds, cursor).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let y0 = TIMELINE_BAR_Y;
        let h = TIMELINE_BAR_H;
        if w <= 2. || bounds.height < TIMELINE_CANVAS_H - 1. || self.win_end <= self.win_start {
            return vec![frame.into_geometry()];
        }

        let hovered = self.hit_segment(bounds, cursor).or(*state);

        let r = (h * 0.5).min(9.);
        let track = CanvasPath::rounded_rectangle(Point::new(0., y0), Size::new(w, h), r.into());
        frame.fill(&track, self.k.track);

        let locked_bg = self.k.card_edge;
        let stripe_col = if self.k.dark {
            alpha(Color::WHITE, 0.14)
        } else {
            self.k.control_edge
        };

        let mut hovered_span: Option<(f32, f32, TimelineSegment)> = None;

        for (idx, seg) in self.segments.iter().enumerate() {
            let Some((x0, x1)) = self.segment_x_range(seg, w) else {
                continue;
            };
            let sw = x1 - x0;
            let is_hov = hovered == Some(idx);
            if is_hov {
                hovered_span = Some((x0, x1, *seg));
            }

            match seg.kind {
                SegmentKind::InUse => {
                    let col = if is_hov {
                        mix(
                            self.k.accent,
                            Color::WHITE,
                            if self.k.dark { 0.18 } else { 0.14 },
                        )
                    } else {
                        self.k.accent
                    };
                    let rect = CanvasPath::rectangle(Point::new(x0, y0), Size::new(sw, h));
                    frame.fill(&rect, col);
                }
                SegmentKind::Locked => {
                    let bg = if is_hov {
                        self.k.control_edge
                    } else {
                        locked_bg
                    };
                    let sc = if is_hov {
                        if self.k.dark {
                            alpha(Color::WHITE, 0.28)
                        } else {
                            alpha(self.k.tertiary, 0.55)
                        }
                    } else {
                        stripe_col
                    };
                    let rect = CanvasPath::rectangle(Point::new(x0, y0), Size::new(sw, h));
                    frame.fill(&rect, bg);
                    draw_clipped_stripes(&mut frame, x0, x1, y0, h, sc);
                }
            }
        }

        let card_bg = if self.k.dark {
            Color::from_rgb8(48, 48, 46)
        } else {
            Color::WHITE
        };
        mask_pill_corners(&mut frame, w, y0, h, r, card_bg);

        if self.now > self.win_start && self.now < self.win_end {
            let span = (self.win_end - self.win_start) as f32;
            let x = (((self.now - self.win_start) as f32 / span) * w)
                .min(w - 1.)
                .max(1.);
            frame.fill(
                &CanvasPath::rectangle(Point::new(x - 1., y0 - 3.), Size::new(2., h + 6.)),
                self.k.text,
            );
        }

        if let Some((x0, x1, seg)) = hovered_span {
            let label_str = format_segment_tooltip(&seg);
            let pill_h = 22.0f32;
            let pill_w = ((label_str.chars().count() as f32) * 6.3 + 22.0)
                .clamp(120.0, (w - 4.0).max(120.0));
            // Not `clamp`: on a bar under 12 px wide it would panic.
            let cx = ((x0 + x1) * 0.5).min(w - 6.0).max(6.0);
            let px = (cx - pill_w * 0.5).clamp(2.0, (w - pill_w - 2.0).max(2.0));
            let py = 1.0f32;

            let pill_bg = self.k.tooltip;
            let pill_edge = self.k.tooltip_edge;
            let pill_fg = self.k.tooltip_text;

            let pill = CanvasPath::rounded_rectangle(
                Point::new(px, py),
                Size::new(pill_w, pill_h),
                6.0.into(),
            );
            frame.fill(&pill, pill_bg);
            frame.stroke(
                &pill,
                Stroke::default().with_color(pill_edge).with_width(1.0),
            );

            let caret_x = cx.clamp(px + 8.0, px + pill_w - 8.0);
            let caret = CanvasPath::new(|b| {
                b.move_to(Point::new(caret_x - 4.0, py + pill_h - 0.5));
                b.line_to(Point::new(caret_x + 4.0, py + pill_h - 0.5));
                b.line_to(Point::new(caret_x, py + pill_h + 4.0));
                b.close();
            });
            frame.fill(&caret, pill_bg);

            frame.fill_text(canvas::Text {
                content: label_str,
                position: Point::new(px + pill_w * 0.5, py + pill_h * 0.5 + 0.5),
                color: pill_fg,
                size: 11.0.into(),
                font: ui_font(font::Weight::Medium),
                align_x: text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}

fn draw_clipped_stripes(frame: &mut Frame, x0: f32, x1: f32, y0: f32, h: f32, color: Color) {
    let step = 8.0f32;
    let stroke = Stroke::default().with_color(color).with_width(2.2);
    let mut c = (x0 - h).floor();
    while c < x1 + h {
        let ya = (x0 - c).max(0.0);
        let yb = (x1 - c).min(h);
        if yb > ya {
            let p0 = Point::new(c + ya, y0 + ya);
            let p1 = Point::new(c + yb, y0 + yb);
            frame.stroke(&CanvasPath::line(p0, p1), stroke);
        }
        c += step;
    }
}

fn mask_pill_corners(frame: &mut Frame, w: f32, y0: f32, h: f32, r: f32, bg: Color) {
    let steps = 10usize;
    for (cx, cy, sx, sy) in [
        (r, y0 + r, -1.0f32, -1.0f32),
        (r, y0 + h - r, -1.0, 1.0),
        (w - r, y0 + r, 1.0, -1.0),
        (w - r, y0 + h - r, 1.0, 1.0),
    ] {
        let corner_x = cx + sx * r;
        let corner_y = cy + sy * r;
        let path = CanvasPath::new(|b| {
            b.move_to(Point::new(corner_x, corner_y));
            b.line_to(Point::new(cx + sx * r, cy));
            for i in 1..=steps {
                let theta = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let px = cx + sx * r * theta.cos();
                let py = cy + sy * r * theta.sin();
                b.line_to(Point::new(px, py));
            }
            b.close();
        });
        frame.fill(&path, bg);
    }
}

/// The striped square that stands for "locked" in the legend.
pub(super) struct StripedSwatch {
    pub(super) k: Colors,
}

impl canvas::Program<Msg> for StripedSwatch {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let bg = self.k.card_edge;
        let stripe = if self.k.dark {
            alpha(Color::WHITE, 0.18)
        } else {
            self.k.control_edge
        };
        frame.fill(
            &CanvasPath::rounded_rectangle(Point::ORIGIN, Size::new(w, h), 6.0.into()),
            bg,
        );
        draw_clipped_stripes(&mut frame, 0.0, w, 0.0, h, stripe);
        let card_bg = if self.k.dark {
            Color::from_rgb8(48, 48, 46)
        } else {
            Color::WHITE
        };
        mask_pill_corners(&mut frame, w, 0.0, h, 6.0, card_bg);
        vec![frame.into_geometry()]
    }
}
