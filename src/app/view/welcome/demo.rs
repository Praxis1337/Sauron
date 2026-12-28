//! The intro's canvas pictures: each tool's little moving demo, and the
//! glyphs on the "what's coming" idea cards.

use super::super::widgets::ease_out;
use super::{rgba, INTRO_ACCENT, INTRO_INK, INTRO_KICK, INTRO_PEACH, INTRO_SUB, INTRO_TEXT};
use crate::{app::Msg, icons::Icon, theme::ui_font};
use iced::{
    alignment, font::Weight, mouse, widget::canvas, Color, Point, Rectangle, Renderer, Theme,
};
use sauron::logtime::WEEKDAY_NAMES;

/// The tool a little moving picture is about.
#[derive(Clone, Copy)]
pub(super) enum Demo {
    /// The week filling in.
    LogTime,
    /// A file crossing to a teammate's post.
    Share,
    /// The sensors pulsing.
    Monitor,
    /// A folder's padlock clicking shut.
    Vault,
}

/// The little moving picture beside each tool. Each plays once, then holds
/// (Monitor keeps pulsing).
pub(super) struct ToolDemo {
    pub(super) tool: Demo,
    pub(super) lt: f32,
    pub(super) alpha: f32,
}

impl canvas::Program<Msg> for ToolDemo {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{Frame, Path, Stroke};
        let mut f = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let a = self.alpha;
        let lt = self.lt;
        let tone = |c: (u8, u8, u8), o: f32| rgba(c, o * a);
        let white = |o: f32| Color::from_rgba(1., 1., 1., o * a);
        let peach = |o: f32| tone(INTRO_PEACH, o);
        let accent = |o: f32| tone(INTRO_ACCENT, o);
        let label = |f: &mut Frame, s: &str, at: Point, size: f32, c: Color| {
            f.fill_text(canvas::Text {
                content: s.into(),
                position: at,
                color: c,
                size: size.into(),
                font: ui_font(Weight::Medium),
                align_x: iced::widget::text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        };
        let glyph = |f: &mut Frame, g: Icon, at: Point, size: f32, c: Color| {
            f.fill_text(canvas::Text {
                content: g.glyph().to_string(),
                position: at,
                color: c,
                size: size.into(),
                font: crate::icons::FONT,
                align_x: iced::widget::text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        };
        let card = Path::rounded_rectangle(
            Point::new(0.5, 0.5),
            iced::Size::new(w - 1., h - 1.),
            18.0.into(),
        );
        f.fill(&card, white(0.06));
        f.stroke(
            &card,
            Stroke::default().with_color(white(0.12)).with_width(1.),
        );
        let scale = w / 380.;
        match self.tool {
            // The week's bars grow and today's counter ticks up.
            Demo::LogTime => {
                let grow = ease_out((lt - 0.2) / 1.0);
                let mins = (104. * grow).round() as u32;
                f.fill_text(canvas::Text {
                    content: format!("{}h {:02}m", mins / 60, mins % 60),
                    position: Point::new(30. * scale, 44. * scale),
                    color: rgba(INTRO_TEXT, a),
                    size: (34. * scale).into(),
                    font: crate::theme::serif_font(),
                    align_y: alignment::Vertical::Center,
                    ..canvas::Text::default()
                });
                label(
                    &mut f,
                    "today",
                    Point::new(w - 50. * scale, 48. * scale),
                    12. * scale,
                    tone(INTRO_KICK, 1.),
                );
                let (top, base) = (84. * scale, h - 50. * scale);
                let left = 30. * scale;
                let slot = (w - 2. * left) / 7.;
                const H: [f32; 7] = [0.45, 0.7, 0.35, 0.9, 0.6, 0.8, 0.5];
                for (i, hh) in H.iter().enumerate() {
                    let p = ease_out((lt - 0.15 - i as f32 * 0.06) / 0.7);
                    let bh = (base - top) * hh * p;
                    let x = left + slot * i as f32 + slot * 0.15;
                    if bh > 0.5 {
                        f.fill(
                            &Path::rounded_rectangle(
                                Point::new(x, base - bh),
                                iced::Size::new(slot * 0.7, bh),
                                (5. * scale).min(bh / 2.).into(),
                            ),
                            if i == 6 { accent(1.) } else { peach(0.45) },
                        );
                    }
                    label(
                        &mut f,
                        WEEKDAY_NAMES[i],
                        Point::new(x + slot * 0.35, base + 20. * scale),
                        11. * scale,
                        tone(INTRO_KICK, 1.),
                    );
                }
                f.fill(
                    &Path::rectangle(
                        Point::new(left, base + 1.),
                        iced::Size::new(w - 2. * left, 1.),
                    ),
                    white(0.14),
                );
            }
            // A file slides from your post to a teammate's.
            Demo::Share => {
                let cy = h * 0.45;
                let bx = 92. * scale;
                let post = |f: &mut Frame, cx: f32, name: &str, lit: bool| {
                    let r = Path::rounded_rectangle(
                        Point::new(cx - bx / 2., cy - bx / 2.),
                        iced::Size::new(bx, bx),
                        (16. * scale).into(),
                    );
                    f.fill(&r, if lit { accent(0.22) } else { white(0.08) });
                    f.stroke(&r, Stroke::default().with_color(white(0.16)).with_width(1.));
                    glyph(
                        f,
                        Icon::Desktop,
                        Point::new(cx, cy - 10. * scale),
                        30. * scale,
                        peach(1.),
                    );
                    label(
                        f,
                        name,
                        Point::new(cx, cy + 26. * scale),
                        11. * scale,
                        tone(INTRO_SUB, 1.),
                    );
                };
                let (x0, x1) = (40. * scale + bx / 2., w - 40. * scale - bx / 2.);
                let arrived = lt > 1.45;
                post(&mut f, x0, "Your post", false);
                post(&mut f, x1, "Teammate", arrived);
                let mut x = x0 + bx / 2. + 8.;
                while x < x1 - bx / 2. - 8. {
                    f.fill(
                        &Path::rectangle(Point::new(x, cy - 1.), iced::Size::new(6., 2.)),
                        peach(0.35),
                    );
                    x += 12.;
                }
                if lt > 0.2 && !arrived {
                    let p = ease_out((lt - 0.35) / 1.1);
                    let fx = x0 + bx / 2. + 20. * scale + (x1 - x0 - bx - 40. * scale) * p;
                    let s = 36. * scale;
                    f.fill(
                        &Path::rounded_rectangle(
                            Point::new(fx - s / 2., cy - s / 2.),
                            iced::Size::new(s, s),
                            (9. * scale).into(),
                        ),
                        accent(1.),
                    );
                    glyph(
                        &mut f,
                        Icon::FileText,
                        Point::new(fx, cy),
                        18. * scale,
                        tone(INTRO_INK, 1.),
                    );
                }
                label(
                    &mut f,
                    if arrived {
                        "Received · project.zip"
                    } else {
                        "Sending project.zip…"
                    },
                    Point::new(w / 2., h - 40. * scale),
                    13. * scale,
                    tone(INTRO_KICK, 1.),
                );
            }
            // Screen, mic and camera light up and keep pulsing.
            Demo::Monitor => {
                let cy = h * 0.46;
                const SENSORS: [(Icon, &str); 3] = [
                    (Icon::ScreenShare, "Screen"),
                    (Icon::Headset, "Mic"),
                    (Icon::Eye, "Camera"),
                ];
                for (i, (g, name)) in SENSORS.iter().enumerate() {
                    let cx = w * (0.22 + 0.28 * i as f32);
                    let since = lt - 0.3 - i as f32 * 0.35;
                    let on = since > 0.;
                    let r = 30. * scale;
                    if on {
                        let ph = since.rem_euclid(1.4) / 1.4;
                        f.stroke(
                            &Path::circle(Point::new(cx, cy), r * (1.15 + 0.5 * ph)),
                            Stroke::default()
                                .with_color(accent(0.9 * (1. - ph)))
                                .with_width(2.),
                        );
                    }
                    f.fill(
                        &Path::circle(Point::new(cx, cy), r),
                        if on { accent(0.28) } else { white(0.08) },
                    );
                    glyph(
                        &mut f,
                        *g,
                        Point::new(cx, cy),
                        26. * scale,
                        tone(INTRO_TEXT, 1.),
                    );
                    label(
                        &mut f,
                        name,
                        Point::new(cx, cy + r + 24. * scale),
                        12. * scale,
                        tone(INTRO_SUB, 1.),
                    );
                }
            }
            // The folder's padlock drops shut.
            Demo::Vault => {
                let lock = ease_out((lt - 0.5) / 0.5);
                let (cx, cy) = (w / 2., h * 0.44);
                glyph(
                    &mut f,
                    Icon::Folder,
                    Point::new(cx, cy),
                    150. * scale,
                    peach(0.9),
                );
                let (lw, lh) = (40. * scale, 30. * scale);
                let ly = cy + 6. * scale;
                let shackle_y = ly - 10. * scale * (1. - lock);
                let sr = 12. * scale;
                f.stroke(
                    &Path::new(|b| {
                        b.move_to(Point::new(cx - sr, shackle_y + 4.));
                        b.line_to(Point::new(cx - sr, shackle_y - 4. * scale));
                        b.arc(canvas::path::Arc {
                            center: Point::new(cx, shackle_y - 4. * scale),
                            radius: sr,
                            start_angle: iced::Radians(std::f32::consts::PI),
                            end_angle: iced::Radians(2. * std::f32::consts::PI),
                        });
                        b.line_to(Point::new(cx + sr, shackle_y + 4.));
                    }),
                    Stroke::default()
                        .with_color(accent(1.))
                        .with_width(4. * scale),
                );
                f.fill(
                    &Path::rounded_rectangle(
                        Point::new(cx - lw / 2., ly),
                        iced::Size::new(lw, lh),
                        (6. * scale).into(),
                    ),
                    accent(1.),
                );
                let done = lock > 0.95;
                label(
                    &mut f,
                    if done { "Locked" } else { "Locking…" },
                    Point::new(cx, h - 40. * scale),
                    14. * scale,
                    if done {
                        accent(1.)
                    } else {
                        tone(INTRO_SUB, 1.)
                    },
                );
            }
        }
        vec![f.into_geometry()]
    }
}

/// An idea on the "what's coming" step.
#[derive(Clone, Copy)]
pub(super) enum Idea {
    /// Team projects: a kanban board.
    Projects,
    /// The prayer and time planner: a clock.
    Planner,
}

/// The small picture on an idea's card.
pub(super) struct IdeaGlyph {
    pub(super) idea: Idea,
    pub(super) color: Color,
}

impl canvas::Program<Msg> for IdeaGlyph {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{Frame, Path, Stroke};
        let mut f = Frame::new(renderer, bounds.size());
        let s = bounds.width / 22.;
        let pen = Stroke::default()
            .with_color(self.color)
            .with_width(1.8 * s)
            .with_line_cap(canvas::LineCap::Round)
            .with_line_join(canvas::LineJoin::Round);
        let at = |x: f32, y: f32| Point::new(x * s, y * s);
        match self.idea {
            // Three columns of cards.
            Idea::Projects => {
                for (x, h) in [(3., 16.), (9.5, 11.), (16., 7.)] {
                    f.stroke(
                        &Path::rounded_rectangle(
                            at(x, 3.),
                            iced::Size::new(3.5 * s, h * s),
                            (1.2 * s).into(),
                        ),
                        pen,
                    );
                }
            }
            // A clock: the day, planned.
            Idea::Planner => {
                f.stroke(&Path::circle(at(11., 11.), 8. * s), pen);
                f.stroke(
                    &Path::new(|b| {
                        b.move_to(at(11., 6.5));
                        b.line_to(at(11., 11.));
                        b.line_to(at(14.5, 13.));
                    }),
                    pen,
                );
            }
        }
        vec![f.into_geometry()]
    }
}
