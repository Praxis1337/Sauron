//! The Halo face-check ring: a light that sweeps around the face icon while
//! the camera looks, a dashed amber ring while the camera is hidden, a green
//! ring with a tick on success and a red ring that shakes on failure.
//!
//! While enrolling, [`ScanRing`] takes its place: a round mirror of the
//! infrared camera inside a ring of ticks that turn green as the person
//! rolls their head around.
//!
//! Like the rest of the interface it is a pure function of time: the app
//! redraws it every frame while it moves.
use super::Msg;
use crate::{
    icons::{self, Icon},
    theme::{alpha, mix, Colors},
};
use iced::{
    alignment, mouse,
    widget::canvas::{self, path::Arc, stroke, Frame, Geometry, Path, Stroke, Text},
    Color, Pixels, Point, Radians, Rectangle, Renderer, Theme, Vector,
};
use sauron::face::session;
use std::{
    f32::consts::{PI, TAU},
    time::Instant,
};

/// Width and height of the ring, in pixels.
pub const SIZE: f32 = 156.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The camera is looking for a face.
    Looking,
    /// The camera is hidden; waiting for it to be shown.
    Hidden,
    /// The face check succeeded.
    Matched,
    /// The face check failed.
    Failed,
}

pub struct Halo {
    pub kind: Kind,
    /// Seconds on the app's clock, for continuous motion.
    pub t: f32,
    /// Seconds since `kind` last changed, for one-off motion.
    pub since: f32,
    pub k: Colors,
}

fn arc(center: Point, radius: f32, from: f32, to: f32) -> Path {
    Path::new(|b| {
        b.arc(Arc {
            center,
            radius,
            start_angle: Radians(from),
            end_angle: Radians(to),
        })
    })
}

fn line(color: Color, width: f32, cap: stroke::LineCap) -> Stroke<'static> {
    Stroke::default()
        .with_color(color)
        .with_width(width)
        .with_line_cap(cap)
        .with_line_join(stroke::LineJoin::Round)
}

fn glyph(frame: &mut Frame, icon: Icon, at: Point, size: f32, color: Color) {
    frame.fill_text(Text {
        content: icon.glyph().to_string(),
        position: at,
        color,
        size: Pixels(size),
        line_height: iced::widget::text::LineHeight::Relative(1.0),
        font: icons::FONT,
        align_x: iced::widget::text::Alignment::Center,
        max_width: f32::INFINITY,
        align_y: alignment::Vertical::Center,
        shaping: iced::widget::text::Shaping::Basic,
    });
}

/// A camera with a slash through it, drawn on a 24-unit grid (the icon
/// font has no camera-off glyph).
fn camera_off(frame: &mut Frame, at: Point, size: f32, color: Color) {
    let s = size / 24.;
    let p = |x: f32, y: f32| Point::new(at.x + (x - 12.) * s, at.y + (y - 12.) * s);
    let shapes = [
        Path::new(|b| {
            b.move_to(p(3., 3.));
            b.line_to(p(21., 21.));
        }),
        Path::new(|b| {
            b.move_to(p(10.5, 6.));
            b.line_to(p(14., 6.));
            b.line_to(p(16., 8.));
            b.line_to(p(16., 11.5));
            b.line_to(p(21., 8.5));
            b.line_to(p(21., 17.5));
        }),
        Path::new(|b| {
            b.move_to(p(16., 16.));
            b.line_to(p(14., 18.));
            b.line_to(p(5., 18.));
            b.line_to(p(3., 16.));
            b.line_to(p(3., 8.));
            b.line_to(p(5., 6.));
            b.line_to(p(6., 6.));
        }),
    ];
    for shape in &shapes {
        frame.stroke(shape, line(color, 1.7 * s, stroke::LineCap::Round));
    }
}

impl canvas::Program<Msg> for Halo {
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
        let k = self.k;
        let (t, since) = (self.t, self.since);
        // A failed check shakes for half a second.
        let shake = if self.kind == Kind::Failed && since < 0.6 {
            (since * 40.).sin() * 6. * (1. - since / 0.6)
        } else {
            0.
        };
        let c = frame.center() + Vector::new(shake, 0.);
        let r = SIZE / 2. - 10.;
        let butt = stroke::LineCap::Butt;
        match self.kind {
            Kind::Looking => {
                frame.stroke(&Path::circle(c, r), line(k.separator, 4., butt));
                // A light sweeping round: short arcs brightening toward its head.
                let head = t * TAU / 1.6;
                let span = PI * 4. / 3.;
                let steps = 32;
                for i in 0..steps {
                    let p = (i + 1) as f32 / steps as f32;
                    let from = head - span + span * i as f32 / steps as f32;
                    let to = from + span / steps as f32 + 0.02;
                    frame.stroke(&arc(c, r, from, to), line(alpha(k.accent, p * p), 5., butt));
                }
                frame.fill(
                    &Path::circle(c + Vector::new(r * head.cos(), r * head.sin()), 2.5),
                    k.accent,
                );
            }
            Kind::Hidden => {
                // A pulse growing out of the ring, and a slowly turning dashed ring.
                let p = (t / 2.).fract();
                frame.stroke(
                    &Path::circle(c, r + 3. + 7. * p),
                    line(alpha(k.warning, 0.7 * (1. - p)), 2., butt),
                );
                let turn = t * TAU / 8.;
                let dashes = 24;
                for i in 0..dashes {
                    let from = turn + TAU * i as f32 / dashes as f32;
                    let to = from + TAU / dashes as f32 * 0.55;
                    frame.stroke(&arc(c, r, from, to), line(k.warning, 3., butt));
                }
            }
            Kind::Matched => {
                frame.stroke(&Path::circle(c, r), line(alpha(k.success, 0.25), 12., butt));
                frame.stroke(&Path::circle(c, r), line(k.success, 4., butt));
            }
            Kind::Failed => {
                frame.stroke(&Path::circle(c, r), line(k.danger, 4., butt));
            }
        }
        frame.fill(&Path::circle(c, r - 14.), k.window);
        match self.kind {
            Kind::Looking => {
                let breathe = 1. + 0.035 * (t * TAU / 2.4).sin();
                glyph(&mut frame, Icon::FaceId, c, 60. * breathe, k.accent);
            }
            Kind::Hidden => camera_off(&mut frame, c, 56., k.warning),
            Kind::Matched => {
                // Pops in with a small overshoot.
                let p = (since / 0.35).min(1.);
                let pop = 1. + 0.25 * (p * PI).sin() * (1. - p);
                glyph(
                    &mut frame,
                    Icon::Check,
                    c,
                    60. * p.max(0.3) * pop,
                    k.success,
                );
            }
            Kind::Failed => glyph(&mut frame, Icon::X, c, 56., k.danger),
        }
        vec![frame.into_geometry()]
    }
}

/// Width and height of the enrollment ring, in pixels.
pub const SCAN_SIZE: f32 = 236.;
/// Diameter of the round camera mirror inside it.
pub const MIRROR: f32 = 164.;
/// How long a tick takes to grow once lit.
const GROW: f32 = 0.3;

/// The running enrollment as the app last saw it.
#[derive(Default)]
pub struct Scan {
    pub seq: u64,
    /// The round mirror's newest picture.
    pub image: Option<iced::widget::image::Handle>,
    pub progress: session::Progress,
    /// When each tick lit, so it can grow.
    pub lit_at: Vec<Option<Instant>>,
}

impl Scan {
    pub fn update(&mut self, view: session::View, now: Instant) {
        self.seq = view.seq;
        if let Some(preview) = view.preview {
            self.image = Some(iced::widget::image::Handle::from_rgba(
                preview.size,
                preview.size,
                preview.rgba.clone(),
            ));
        }
        self.lit_at.resize(view.progress.lit.len(), None);
        for (at, &lit) in self.lit_at.iter_mut().zip(&view.progress.lit) {
            if lit && at.is_none() {
                *at = Some(now);
            } else if !lit {
                *at = None;
            }
        }
        self.progress = view.progress;
    }

    /// The ring to draw now.
    pub fn ring(&self, now: Instant, k: Colors) -> ScanRing {
        ScanRing {
            grow: self
                .lit_at
                .iter()
                .map(|at| {
                    at.map_or(0., |at| {
                        (now.duration_since(at).as_secs_f32() / GROW).min(1.)
                    })
                })
                .collect(),
            straight: self.progress.straight,
            k,
        }
    }
}

/// The tick ring around the camera mirror (drawn over it, its middle clear).
pub struct ScanRing {
    /// Each tick's growth, 0 (unlit) to 1 (fully grown).
    grow: Vec<f32>,
    /// How much of looking straight ahead is done, 0 to 1.
    straight: f32,
    k: Colors,
}

impl canvas::Program<Msg> for ScanRing {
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
        let k = self.k;
        let c = frame.center();
        let mirror = MIRROR / 2.;
        frame.stroke(
            &Path::circle(c, mirror + 1.),
            line(alpha(k.secondary, 0.35), 1.5, stroke::LineCap::Butt),
        );
        // Looking straight ahead: an arc fills round the mirror.
        if self.straight < 1. && self.straight > 0. {
            let from = -PI / 2.;
            frame.stroke(
                &arc(c, mirror + 5., from, from + TAU * self.straight),
                line(k.success, 3., stroke::LineCap::Round),
            );
        }
        // Then the ticks, clockwise from the right like the head's direction:
        // grey and short until lit, then green and long.
        let inner = mirror + 12.;
        let resting = alpha(k.secondary, 0.45);
        let count = self.grow.len().max(1);
        for (i, &g) in self.grow.iter().enumerate() {
            let a = i as f32 / count as f32 * TAU;
            let g = 1. - (1. - g).powi(3);
            let length = 8. + 10. * g;
            let (cos, sin) = (a.cos(), a.sin());
            let tick = Path::new(|b| {
                b.move_to(c + Vector::new(inner * cos, inner * sin));
                b.line_to(c + Vector::new((inner + length) * cos, (inner + length) * sin));
            });
            frame.stroke(
                &tick,
                line(mix(resting, k.success, g), 2.5, stroke::LineCap::Round),
            );
        }
        vec![frame.into_geometry()]
    }
}
