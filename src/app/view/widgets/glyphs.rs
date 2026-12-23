//! Small drawings: the canvas glyphs (phone, Zen ring, Discord, pin...),
//! the turning spinner, and the bundled maintainer avatars.

use super::super::El;
use crate::app::Msg;
use iced::{
    mouse,
    widget::{canvas, image},
    Color, Length, Point, Rectangle, Renderer, Theme,
};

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
pub(in crate::app::view) enum MiniKind {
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

pub(in crate::app::view) struct MiniGlyph {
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

pub(in crate::app::view) fn mini_glyph<'a>(kind: MiniKind, size: f32, color: Color) -> El<'a> {
    crate::layers::clean_canvas(canvas(MiniGlyph { kind, color }).width(size).height(size))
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
pub(in crate::app::view) fn solarian_avatar() -> Option<image::Handle> {
    static CACHE: std::sync::OnceLock<Option<image::Handle>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| circular_avatar(include_bytes!("../../../../assets/solarian.jpg")))
        .clone()
}

/// Bundled maintainer GitHub avatar (Mouad), decoded once.
pub(in crate::app::view) fn mouad_avatar() -> Option<image::Handle> {
    static CACHE: std::sync::OnceLock<Option<image::Handle>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| circular_avatar(include_bytes!("../../../../assets/mouad.jpg")))
        .clone()
}

/// A "New" mark's highlight, timed from when its section opens: each
/// round it waits a beat (the section is still sliding in), crosses the
/// chip, then rests.
const GLINT_EVERY: f32 = 3.2;
const GLINT_WAITS: f32 = 0.45;
const GLINT_CROSSES: f32 = 0.96;
/// How many rounds it does. It ends at the end of a round, so at rest:
/// never part way across.
const GLINT_ROUNDS: f32 = 2.;
// A crossing ends before its round does: the rest it ends on is real.
const _: () = assert!(GLINT_WAITS + GLINT_CROSSES < GLINT_EVERY);
/// How long the highlight keeps coming round after its section opens.
pub(in crate::app::view) const GLINT_FOR: std::time::Duration =
    std::time::Duration::from_millis((GLINT_EVERY * GLINT_ROUNDS * 1000.) as u64);
/// How far the band of light reaches each side of its middle, as a share
/// of the chip's width.
const GLINT_BAND: f32 = 0.3;
/// How far the band leans from upright, in radians.
const GLINT_LEAN: f32 = 0.17;

/// The room round the word "New": a little more above than below, as the
/// line keeps room under the letters for descenders the word doesn't have.
/// These put the capitals' middle on the chip's, measured on screen at
/// 4x (13 device pixels above and below them).
const CHIP_PAD: iced::Padding = iced::Padding {
    top: 3.75,
    right: 7.,
    bottom: 2.25,
    left: 7.,
};

/// The "New" mark beside what this version added: the word in the accent
/// colour on a soft pill of it, real text so it's sharp at any scale. `t`
/// (seconds since its section opened) sweeps a band of light across it,
/// over the word too; `None` leaves it still.
pub(in crate::app::view) fn new_chip<'a>(k: crate::theme::Colors, t: Option<f32>) -> El<'a> {
    use iced::{font::Weight, widget::container};
    let accent = k.accent;
    let tone = move |a: f32| Color {
        a: accent.a * a,
        ..accent
    };
    let chip = container(
        iced::widget::text("New")
            .size(10.5)
            .line_height(1.)
            .color(accent)
            .font(crate::theme::ui_font(Weight::Semibold)),
    )
    .padding(CHIP_PAD)
    .style(move |_: &Theme| container::Style {
        background: Some(tone(0.12).into()),
        border: iced::Border {
            color: tone(0.3),
            width: 1.,
            radius: 999.0.into(),
        },
        ..Default::default()
    });
    let Some(at) = t.and_then(glint_at) else {
        return chip.into();
    };
    // The band is a layer of its own over the chip: nothing of the chip
    // changes as it comes and goes.
    let band = glint_band(glint_light(k), at);
    let over = container(iced::widget::Space::new())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_: &Theme| container::Style {
            background: Some(band.into()),
            border: iced::border::rounded(999.),
            ..Default::default()
        });
    iced::widget::Stack::new().push(chip).push(over).into()
}

/// The band's colour at its middle. On a dark page it's light, a glint;
/// on a light page light wouldn't show on the pale chip, so it's a deeper
/// wash of the accent.
fn glint_light(k: crate::theme::Colors) -> Color {
    if k.dark {
        Color {
            a: 0.34,
            ..crate::theme::mix(k.accent, Color::WHITE, 0.55)
        }
    } else {
        Color { a: 0.3, ..k.accent }
    }
}

/// Where the band's middle is across the chip, `t` seconds after its
/// section opened: from wholly off its left edge to wholly off its right
/// while it crosses, None while it waits or rests.
fn glint_at(t: f32) -> Option<f32> {
    let across = (t.rem_euclid(GLINT_EVERY) - GLINT_WAITS) / GLINT_CROSSES;
    (0. ..=1.)
        .contains(&across)
        .then(|| (1. + 2. * GLINT_BAND) * super::ease_in_out(across) - GLINT_BAND)
}

/// A band of `light` with its middle at `at` across the chip, fading to
/// nothing [`GLINT_BAND`] to each side.
fn glint_band(light: Color, at: f32) -> iced::Gradient {
    // How much of the light is left this far across.
    let lit = |x: f32| Color {
        a: light.a * (1. - (x - at).abs() / GLINT_BAND).max(0.),
        ..light
    };
    // The chip's two edges, and the band's own three where they're on it.
    let mut stops = vec![0., 1.];
    stops.extend(
        [at - GLINT_BAND, at, at + GLINT_BAND]
            .into_iter()
            .filter(|x| *x > 0. && *x < 1.),
    );
    stops.sort_by(f32::total_cmp);
    let lean = iced::Radians(std::f32::consts::FRAC_PI_2 + GLINT_LEAN);
    stops
        .into_iter()
        .fold(iced::gradient::Linear::new(lean), |band, x| {
            band.add_stop(x, lit(x))
        })
        .into()
}

/// A small turning arc, for "working on it" next to a label.
pub(in crate::app::view) fn spinner<'a>(color: Color, size: f32, t: f32) -> El<'a> {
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

#[cfg(test)]
mod glint_tests {
    use super::*;

    #[test]
    fn the_glint_starts_as_its_section_opens_and_is_never_cut_part_way() {
        // It waits a beat, then comes in from wholly off the left edge
        // and leaves wholly off the right one.
        assert_eq!(glint_at(0.), None);
        assert_eq!(glint_at(GLINT_WAITS), Some(-GLINT_BAND));
        let out = glint_at(GLINT_WAITS + GLINT_CROSSES - 1e-4).unwrap();
        assert!((out - (1. + GLINT_BAND)).abs() < 1e-3, "{out}");
        assert_eq!(glint_at(GLINT_WAITS + GLINT_CROSSES + 0.01), None);
        // It comes round again, and it's over, at rest, when it stops.
        assert!(glint_at(GLINT_EVERY + GLINT_WAITS + 0.2).is_some());
        let ends = GLINT_FOR.as_secs_f32();
        assert_eq!(ends % GLINT_EVERY, 0., "it stops at the end of a round");
        for back in [0.001, 0.1, 1.] {
            assert_eq!(glint_at(ends - back), None, "cut {back}s before its end");
        }
    }

    #[test]
    fn the_band_fades_to_nothing_at_both_ends() {
        let light = Color::from_rgba(1., 1., 1., 0.5);
        let iced::Gradient::Linear(band) = glint_band(light, 0.5);
        let stops: Vec<_> = band.stops.into_iter().flatten().collect();
        let places: Vec<f32> = stops.iter().map(|s| s.offset).collect();
        assert_eq!(places, [0., 0.5 - GLINT_BAND, 0.5, 0.5 + GLINT_BAND, 1.]);
        let alphas: Vec<f32> = stops.iter().map(|s| s.color.a).collect();
        assert_eq!(alphas, [0., 0., 0.5, 0., 0.]);
        // Coming in, the chip's left edge is part way up the band's side.
        let iced::Gradient::Linear(band) = glint_band(light, -GLINT_BAND / 2.);
        let first = band.stops[0].unwrap();
        assert_eq!((first.offset, first.color.a), (0., 0.25));
        // Wholly off the chip, nothing of it shows.
        let iced::Gradient::Linear(band) = glint_band(light, -GLINT_BAND);
        assert!(band.stops.into_iter().flatten().all(|s| s.color.a == 0.));
    }
}
