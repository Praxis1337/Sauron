//! Draws the Eyes page's dial, and lets the person turn it. How it looks and
//! its soft light come from `crate::app::dial`.

use super::El;
use crate::{
    app::{
        dial::{
            between, light, mix, strength, Glow, Look, SHEET, SPILL, START, SWEEP, THICK, THIN,
        },
        Msg,
    },
    theme::{alpha, serif_font, ui_font, Colors},
};
use iced::{
    advanced::{
        graphics::geometry::Renderer as _,
        image::{self, Renderer as _},
        layout::{self, Limits, Node},
        renderer,
        text::{self, Renderer as _},
        widget::{tree, Operation, Tree},
        Clipboard, Layout, Renderer as _, Shell, Widget,
    },
    alignment,
    font::Weight,
    keyboard::{self, key::Named},
    mouse, touch,
    widget::canvas::{path::Arc, stroke::LineCap, Frame, Path, Stroke},
    window, Border, Color, Event, Font, Length, Pixels, Point, Radians, Rectangle, Renderer,
    Shadow, Size, Theme, Vector,
};

/// The knob, and how near its middle it can be taken, in points.
const KNOB: f32 = 12.;
const REACH: f32 = 22.;
/// The ring can be pressed this far from its line, in units.
const NEAR: f32 = 17.;
/// On a break by more than this, the ring can't be turned.
const RESTS: f32 = 0.02;
/// An arrow key turns it by this much.
const KEY: i16 = 5;
/// The lit ring is drawn in this many pieces, each a little fainter.
const PIECES: u8 = 48;

/// The dial, as the page shows it.
pub(in crate::app::view) struct Dial<'a> {
    pub k: Colors,
    pub look: Look,
    /// How big it is, in points.
    pub side: f32,
    /// The dimming, 0 while it's off.
    pub level: u8,
    /// The ring is in the person's hand.
    pub held: bool,
    /// What the middle says, in one or two big lines and a small one. While
    /// the ring is pointed at, it says how much is dimmed.
    pub says: (Vec<String>, &'a str),
}

/// Where the ring is this far along it, `radius` from the middle, in units.
fn along(radius: f32, at: f32) -> Point {
    let angle = (START + SWEEP * at).to_radians();
    Point::new(
        SHEET / 2. + radius * angle.cos(),
        SHEET / 2. + radius * angle.sin(),
    )
}

/// How far along the ring a place on the sheet is: over 1 in the gap.
fn turned(p: Point) -> f32 {
    let angle = (p.y - SHEET / 2.).atan2(p.x - SHEET / 2.).to_degrees();
    (angle - START).rem_euclid(360.) / SWEEP
}

/// The ring in the person's hand.
struct Hand {
    /// The finger that has it, unless it's the pointer.
    finger: Option<touch::Finger>,
    /// How far the knob is from where it was taken.
    slip: f32,
    at: f32,
    level: u8,
    moved: bool,
}

impl Hand {
    /// The dimming with the pointer at `turned`, when it's another one.
    fn turn(&mut self, turned: f32) -> Option<u8> {
        let to = if turned > 1. {
            // In the gap it stays at the end it came from.
            if self.at > 0.5 {
                1.
            } else {
                0.
            }
        } else {
            (turned + self.slip).clamp(0., 1.)
        };
        // Over the gap, or across the middle: it never jumps to the other end.
        if (to - self.at).abs() > 0.5 {
            return None;
        }
        self.at = to;
        let level = (to * 100.).round() as u8;
        (level != self.level).then(|| {
            (self.level, self.moved) = (level, true);
            level
        })
    }
}

/// What the dial remembers from one frame to the next.
#[derive(Default)]
struct State {
    hand: Option<Hand>,
    /// The pointer is on the ring: the middle says how much is dimmed.
    over: bool,
    /// The pointer's button, or a finger, is down, wherever it is.
    pressed: bool,
    /// Turned by a key, which moves the knob from under the pointer: it goes
    /// on taking keys until the pointer moves.
    keyed: bool,
    /// The pointer is only where a finger was: nothing points at the ring.
    touched: bool,
}

/// What of the dial is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    Knob,
    Ring,
}

impl<'a> Dial<'a> {
    pub(in crate::app::view) fn view(self) -> El<'a> {
        El::new(self)
    }

    /// Points in a unit.
    fn scale(&self) -> f32 {
        self.side / SHEET
    }

    /// Where the pointer is on the sheet, wherever that is.
    fn pointer(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Point> {
        let p = cursor.land().position()?;
        let s = self.scale();
        Some(Point::new((p.x - bounds.x) / s, (p.y - bounds.y) / s))
    }

    fn under(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<On> {
        if self.look.rest > RESTS || !cursor.is_over(bounds) {
            return None;
        }
        let p = self.pointer(bounds, cursor)?;
        if p.distance(along(THICK, self.look.level)) * self.scale() <= REACH {
            return Some(On::Knob);
        }
        let away = p.distance(Point::new(SHEET / 2., SHEET / 2.)) - THICK;
        (away.abs() <= NEAR && turned(p) <= 1.).then_some(On::Ring)
    }

    /// Dimmed so much that what's faint has to be stronger.
    fn deep(&self) -> bool {
        self.look.on > 0.5 && self.look.level > 0.6
    }

    /// The soft light, under everything.
    fn glows(&self, pen: &mut Renderer, bounds: Rectangle, seen: Rectangle) {
        let (look, s) = (self.look, self.scale());
        let pick = |light, dark| if self.k.dark { dark } else { light };
        let whole = Rectangle::new(
            Point::new(bounds.x - SPILL * s, bounds.y - SPILL * s),
            Size::new(self.side + 2. * SPILL * s, self.side + 2. * SPILL * s),
        );
        let mut lay = |glow, colour, place, strength: f32| {
            let strength = strength * self.k.text.a;
            if strength < 0.004 {
                return;
            }
            let handle = light(glow, colour);
            // Asked for first, it's there in this very frame.
            let _ = pen.load_image(&handle);
            pen.draw_image(
                image::Image::new(handle).opacity(strength.min(1.)),
                place,
                seen,
            );
        };
        let there = 1. - look.rest;
        let knob = along(THICK, look.level);
        let wide = self.side.clamp(300., 384.) * 0.42;
        let place = Rectangle::new(
            Point::new(
                bounds.x + knob.x * s - wide / 2.,
                bounds.y + knob.y * s - wide / 2.,
            ),
            Size::new(wide, wide),
        );
        let round = between(0.42 * (1. - look.breaks), 1. - 0.6 * look.level, look.on);
        lay(
            Glow::Knob,
            look.light,
            place,
            there * round * pick(0.5, 0.42),
        );
        if look.level > 0. {
            let ring = Glow::Thick(look.level);
            lay(ring, look.light, whole, there * pick(0.62, 0.6));
        }
        if look.full > 0. {
            let ring = Glow::Thin(look.full, look.rest);
            let strength = between(pick(0.3, 0.34), pick(0.6, 0.75), look.rest);
            lay(ring, self.ember(), whole, look.breaks * strength);
        }
    }

    /// The thin ring's colour.
    fn ember(&self) -> [f32; 3] {
        if self.k.dark {
            [238., 140., 106.]
        } else {
            [196., 92., 54.]
        }
    }

    /// The rings, and the sun and the moon at the ends.
    fn rings(&self, frame: &mut Frame) {
        let (look, s) = (self.look, self.scale());
        let whole = self.k.text.a;
        let there = (1. - look.rest) * whole;
        let paint = |c: [f32; 3], a: f32| Color {
            a: a.clamp(0., 1.),
            ..Color::from_rgb(c[0] / 255., c[1] / 255., c[2] / 255.)
        };
        let ink = if self.k.dark {
            [255., 240., 228.]
        } else {
            [70., 46., 34.]
        };
        let faint = |light, dark, deep| match (self.deep(), self.k.dark) {
            (true, _) => deep,
            (_, true) => dark,
            _ => light,
        };
        let middle = Point::new(self.side / 2., self.side / 2.);
        let arc = |radius: f32, from: f32, to: f32| {
            Path::new(|b| {
                b.arc(Arc {
                    center: middle,
                    radius: radius * s,
                    start_angle: Radians(from.to_radians()),
                    end_angle: Radians(to.to_radians()),
                });
            })
        };
        let line = |color, width: f32, cap| {
            Stroke::default()
                .with_color(color)
                .with_width(width)
                .with_line_cap(cap)
        };

        if there > 0.004 {
            let track = paint(ink, faint(0.1, 0.12, 0.26) * there);
            frame.stroke(
                &arc(THICK, START, START + SWEEP),
                line(track, 12. * s, LineCap::Round),
            );
            let group = [self.k.group.r, self.k.group.g, self.k.group.b].map(|v| v * 255.);
            let lit = if self.k.dark {
                mix(look.light, [255.; 3], 0.1)
            } else {
                look.light
            };
            // Each piece reaches under the next, so no seam shows. Fading, what
            // lies over another shows twice, so it reaches less and less far.
            let under = 0.5 * there.powi(4);
            if look.level > 0. {
                // The round end, at the sun.
                let sun = along(THICK, 0.);
                let end = Path::new(|b| {
                    b.arc(Arc {
                        center: Point::new(sun.x * s, sun.y * s),
                        radius: 6. * s,
                        start_angle: Radians((START + 180.).to_radians()),
                        end_angle: Radians((START + 360.).to_radians()),
                    });
                    b.close();
                });
                frame.fill(&end, paint(mix(group, lit, strength(0.)), there));
            }
            for piece in 0..PIECES {
                let from = f32::from(piece) / f32::from(PIECES);
                if from >= look.level {
                    break;
                }
                let to = (f32::from(piece + 1) / f32::from(PIECES)).min(look.level);
                let before = if piece == 0 { under } else { 0. };
                let after = if to < look.level { under } else { 0. };
                frame.stroke(
                    &arc(
                        THICK,
                        START + SWEEP * from - before,
                        START + SWEEP * to + after,
                    ),
                    line(
                        paint(mix(group, lit, strength(from)), there),
                        12. * s,
                        LineCap::Butt,
                    ),
                );
            }
            let mark = if self.deep() {
                self.k.text
            } else {
                self.k.secondary
            };
            let mark = line(
                alpha(mark, 1. - look.rest),
                1.5 * s.max(0.8),
                LineCap::Round,
            );
            sun(frame, along(THICK + 25., 4. / SWEEP), s, mark);
            moon(frame, along(THICK + 25., 1. - 4. / SWEEP), s, mark);
        }

        let breaks = look.breaks * whole;
        if breaks > 0.004 {
            let circle = Path::circle(middle, THIN * s);
            let base = paint(ink, faint(0.1, 0.1, 0.2) * breaks);
            frame.stroke(&circle, line(base, 2., LineCap::Butt));
            let ember = paint(self.ember(), breaks);
            let ember = line(ember, between(2.6, 4., look.rest), LineCap::Round);
            if look.full > 0.999 {
                frame.stroke(&circle, ember);
            } else if look.full > 0.002 {
                frame.stroke(&arc(THIN, -90., -90. + 360. * look.full), ember);
            }
        }
    }

    /// The middle's words: big lines, and a small one under them.
    fn words(&self, pen: &mut Renderer, bounds: Rectangle, seen: Rectangle, pointed: bool) {
        let (big, small) = &self.says;
        let level = vec![format!("{}%", self.level)];
        let (big, small) = if pointed {
            (&level, "dimmed")
        } else {
            (big, *small)
        };
        let size = self.side * if big.len() > 1 { 0.107 } else { 0.167 };
        let (tall, under) = (size * if big.len() > 1 { 1.1 } else { 1.05 }, 23.);
        let x = bounds.center_x();
        let mut y = bounds.center_y() - (tall * big.len() as f32 + under) / 2.;
        let mut write = |words: &str, size: f32, font: Font, y: f32, colour| {
            let words = text::Text {
                content: words.to_string(),
                bounds: Size::new(self.side, size * 2.),
                size: Pixels(size),
                line_height: text::LineHeight::default(),
                font,
                align_x: text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                shaping: text::Shaping::default(),
                wrapping: text::Wrapping::None,
            };
            pen.fill_text(words, Point::new(x, y), colour, seen);
        };
        for line in big {
            write(line, size, serif_font(), y + tall / 2., self.k.text);
            y += tall;
        }
        write(
            small,
            (self.side * 0.0365).clamp(12.5, 14.),
            ui_font(Weight::Medium),
            y + 14.,
            alpha(self.k.text, 0.85),
        );
    }
}

/// A small sun with its middle at `at`, in units.
fn sun(frame: &mut Frame, at: Point, s: f32, stroke: Stroke<'_>) {
    let spot = |x: f32, y: f32| Point::new((at.x + x) * s, (at.y + y) * s);
    frame.stroke(&Path::circle(spot(0., 0.), 3.4 * s), stroke);
    for ray in 0..8 {
        let (y, x) = (ray as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
        let ray = Path::line(spot(5.7 * x, 5.7 * y), spot(7.4 * x, 7.4 * y));
        frame.stroke(&ray, stroke);
    }
}

/// A small moon: most of one circle, and a piece of another cut out of it.
fn moon(frame: &mut Frame, at: Point, s: f32, stroke: Stroke<'_>) {
    let path = Path::new(|b| {
        let mut arc = |x: f32, y: f32, radius: f32, from: f32, to: f32| {
            for i in 0..=20 {
                let angle = between(from, to, i as f32 / 20.).to_radians();
                let p = Point::new(
                    (at.x + x + radius * angle.cos()) * s,
                    (at.y + y + radius * angle.sin()) * s,
                );
                if i == 0 && radius > 5. {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
        };
        arc(-0.3, 0.1, 6., 17.5, 259.5);
        arc(2.2, -2.5, 4.9, 222.5, 52.5);
        b.close();
    });
    frame.stroke(&path, stroke);
}

impl Widget<Msg, Theme, Renderer> for Dial<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.side), Length::Fixed(self.side))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        layout::atomic(limits, self.side, self.side)
    }

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        // Its words are drawn here, so nothing else tells what they are.
        operation.text(None, layout.bounds(), &self.says.0.join(" "));
        operation.text(None, layout.bounds(), self.says.1);
    }

    fn draw(
        &self,
        tree: &Tree,
        pen: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // Its light spills over its sides.
        let Some(seen) = bounds.expand(SPILL * self.scale()).intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        let pointed = self.look.rest <= RESTS && (self.held || state.over);
        // Pictures are drawn over what else is in a layer, so each kind of
        // thing has its own, from the back to the front.
        pen.with_layer(seen, |pen| self.glows(pen, bounds, seen));
        pen.with_layer(seen, |pen| {
            let mut frame = Frame::new(pen, bounds.size());
            self.rings(&mut frame);
            let rings = frame.into_geometry();
            pen.with_translation(Vector::new(bounds.x, bounds.y), |pen| {
                pen.draw_geometry(rings);
            });
            self.words(pen, bounds, seen, pointed);
        });
        let there = (1. - self.look.rest) * self.k.text.a;
        if there > 0.004 {
            pen.with_layer(seen, |pen| {
                let at = along(THICK, self.look.level);
                let big = if pointed { KNOB * 1.1 } else { KNOB };
                let middle = Point::new(
                    bounds.x + at.x * self.scale(),
                    bounds.y + at.y * self.scale(),
                );
                pen.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle::new(
                            Point::new(middle.x - big, middle.y - big),
                            Size::new(2. * big, 2. * big),
                        ),
                        border: Border {
                            radius: big.into(),
                            ..Default::default()
                        },
                        shadow: Shadow {
                            color: alpha(Color::BLACK, 0.45 * there),
                            offset: Vector::new(0., 2.),
                            blur_radius: 8.,
                        },
                        ..Default::default()
                    },
                    alpha(Color::WHITE, there),
                );
            });
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        // The finger the event is about, if it's about one.
        let finger = match event {
            Event::Touch(
                touch::Event::FingerPressed { id, .. }
                | touch::Event::FingerMoved { id, .. }
                | touch::Event::FingerLifted { id, .. }
                | touch::Event::FingerLost { id, .. },
            ) => Some(*id),
            _ => None,
        };
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        let moved = matches!(
            event,
            Event::Mouse(mouse::Event::CursorMoved { .. })
                | Event::Touch(touch::Event::FingerMoved { .. })
        );
        let lifted = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
        );
        let left = matches!(event, Event::Window(window::Event::Unfocused));
        if pressed {
            state.pressed = true;
        } else if lifted || left {
            state.pressed = false;
        }
        if pressed || moved || left || matches!(event, Event::Mouse(mouse::Event::CursorLeft)) {
            state.keyed = false;
        }
        if finger.is_some() || pressed || moved {
            state.touched = finger.is_some();
        }
        // Turned by a key: nothing says that it was let go.
        if self.held && !state.pressed && state.hand.is_none() {
            shell.publish(Msg::EyeLetGo);
        }
        let keyed = state.keyed && self.look.rest <= RESTS && cursor.is_over(bounds);
        let under = self.under(bounds, cursor).or(keyed.then_some(On::Ring));
        // The pointer may be anywhere while it holds the ring.
        if let Some(hand) = &mut state.hand {
            let its_own = hand.finger == finger;
            let let_go = left || (lifted && its_own);
            // A break takes it out of the hand.
            if let_go || self.look.rest > RESTS {
                if hand.moved {
                    shell.publish(Msg::EyeLetGo);
                }
                state.hand = None;
            } else if moved && its_own {
                let pointer = self.pointer(bounds, cursor);
                if let Some(level) = pointer.and_then(|p| hand.turn(turned(p))) {
                    shell.publish(Msg::EyePull(level));
                }
                shell.capture_event();
            }
        } else if let Some(on) = under {
            match event {
                _ if pressed => {
                    let at = self.pointer(bounds, cursor).map_or(0., turned);
                    let now = f32::from(self.level) / 100.;
                    let mut hand = Hand {
                        finger,
                        slip: 0.,
                        at: now,
                        level: self.level,
                        moved: false,
                    };
                    if on == On::Knob {
                        // At its ends the knob reaches into the gap.
                        hand.slip = if at > 1. { 0. } else { now - at };
                    } else {
                        // Pressed further along, the ring turns there.
                        hand.at = at;
                        if let Some(level) = hand.turn(at) {
                            shell.publish(Msg::EyePull(level));
                        }
                    }
                    state.hand = Some(hand);
                    shell.capture_event();
                }
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key),
                    modifiers,
                    ..
                }) if !(modifiers.alt() || modifiers.control() || modifiers.logo()) => {
                    let by = match key {
                        Named::ArrowUp | Named::ArrowRight => KEY,
                        Named::ArrowDown | Named::ArrowLeft => -KEY,
                        _ => 0,
                    };
                    if by != 0 {
                        let level = (i16::from(self.level) + by).clamp(0, 100) as u8;
                        if level != self.level {
                            shell.publish(Msg::EyePull(level));
                        }
                        state.keyed = true;
                        shell.capture_event();
                    }
                }
                _ => (),
            }
        }

        let over = state.hand.is_some() || (under.is_some() && !state.touched);
        if over != state.over {
            state.over = over;
            // This very frame is drawn after this.
            if !matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
                shell.request_redraw();
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().hand.is_some() {
            return mouse::Interaction::Grabbing;
        }
        match self.under(layout.bounds(), cursor) {
            Some(On::Knob) => mouse::Interaction::Grab,
            Some(On::Ring) => mouse::Interaction::Pointer,
            None => mouse::Interaction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_on_the_ring_is_as_far_as_it_was_turned() {
        for i in 0..=20 {
            let at = i as f32 / 20.;
            assert!((turned(along(THICK, at)) - at).abs() < 0.001, "{at}");
        }
        // The sun is at the lower left, the moon at the lower right, and
        // between them there's the gap.
        let (sun, moon) = (along(THICK, 0.), along(THICK, 1.));
        assert!(sun.x < 90. && moon.x > 290. && (sun.y - moon.y).abs() < 0.01);
        assert!(turned(Point::new(SHEET / 2., SHEET)) > 1.);
    }

    fn hand(level: u8) -> Hand {
        Hand {
            finger: None,
            slip: 0.,
            at: f32::from(level) / 100.,
            level,
            moved: false,
        }
    }

    #[test]
    fn it_turns_with_the_pointer_and_stops_at_its_ends() {
        let mut at = hand(20);
        assert_eq!(at.turn(0.2), None, "taking it changes nothing");
        assert_eq!(at.turn(0.5), Some(50));
        assert_eq!(at.turn(0.98), Some(98));
        assert_eq!(at.turn(1.2), Some(100), "past the moon it's all of it");
        assert_eq!(at.turn(0.03), None, "and it doesn't jump to the sun");
        assert_eq!(at.turn(0.7), Some(70));
        let mut at = hand(10);
        assert_eq!(at.turn(1.3), Some(0), "past the sun it's off");
        assert_eq!(at.turn(0.97), None);
        // Taken by the knob's side: it moves by as much as the pointer.
        let mut at = Hand {
            slip: 0.02,
            ..hand(40)
        };
        assert_eq!(at.turn(0.38), None);
        assert_eq!(at.turn(0.48), Some(50));
    }

    /// The dial on a page, 380 wide at the top left: a unit is a point.
    struct Page {
        tree: Tree,
        pen: Renderer,
        level: u8,
    }

    impl Page {
        fn new(level: u8) -> Self {
            Self {
                tree: Tree {
                    tag: tree::Tag::of::<State>(),
                    state: tree::State::new(State::default()),
                    children: Vec::new(),
                },
                pen: crate::glass_card::tests::renderer(),
                level,
            }
        }

        /// What it says when `event` comes with the pointer at `at`.
        fn on(&mut self, event: Event, at: Point) -> Vec<Msg> {
            self.with(event, mouse::Cursor::Available(at))
        }

        fn with(&mut self, event: Event, cursor: mouse::Cursor) -> Vec<Msg> {
            let mut dial = Dial {
                k: Colors::new(sauron::config::ThemeMode::Dark),
                look: Look {
                    level: f32::from(self.level) / 100.,
                    on: 1.,
                    light: [255., 179., 71.],
                    full: 0.,
                    breaks: 0.,
                    rest: 0.,
                },
                side: SHEET,
                level: self.level,
                held: false,
                says: (Vec::new(), ""),
            };
            let node = Node::new(Size::new(SHEET, SHEET));
            let mut said = Vec::new();
            dial.update(
                &mut self.tree,
                &event,
                Layout::new(&node),
                cursor,
                &self.pen,
                &mut iced::advanced::clipboard::Null,
                &mut Shell::new(&mut said),
                &Rectangle::with_size(Size::new(SHEET, SHEET)),
            );
            for msg in &said {
                if let Msg::EyePull(level) = msg {
                    self.level = *level;
                }
            }
            said
        }

        fn key(&mut self, key: Named, modifiers: keyboard::Modifiers, at: Point) {
            let event = Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                modified_key: keyboard::Key::Named(key),
                physical_key: keyboard::key::Physical::Unidentified(
                    keyboard::key::NativeCode::Unidentified,
                ),
                location: keyboard::Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            });
            let _ = self.on(event, at);
        }
    }

    fn moved(position: Point) -> Event {
        Event::Mouse(mouse::Event::CursorMoved { position })
    }

    #[test]
    fn keys_go_on_turning_it_when_the_knob_leaves_the_pointer() {
        let none = keyboard::Modifiers::empty();
        let mut page = Page::new(0);
        // On the knob's half that is over the gap.
        let sun = along(THICK, 0.);
        let at = Point::new(sun.x + 6., sun.y + 12.);
        assert!(turned(at) > 1.);
        let _ = page.on(moved(at), at);
        for level in [5, 10, 15] {
            page.key(Named::ArrowUp, none, at);
            assert_eq!(page.level, level);
        }
        // Moved there by the pointer, it isn't on the ring any more.
        let _ = page.on(moved(at), at);
        page.key(Named::ArrowUp, none, at);
        assert_eq!(page.level, 15);
    }

    #[test]
    fn keys_meant_for_something_else_leave_it_alone() {
        let none = keyboard::Modifiers::empty();
        let mut page = Page::new(40);
        let at = along(THICK, 0.4);
        // Alt and an arrow go back and forward between pages.
        for held in [keyboard::Modifiers::ALT, keyboard::Modifiers::CTRL] {
            page.key(Named::ArrowLeft, held, at);
            assert_eq!(page.level, 40);
        }
        page.key(Named::ArrowLeft, none, at);
        assert_eq!(page.level, 35);
        // Something in front of the page has the pointer.
        let event = Event::Keyboard(keyboard::Event::KeyReleased {
            key: keyboard::Key::Named(Named::ArrowLeft),
            modified_key: keyboard::Key::Named(Named::ArrowLeft),
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: none,
        });
        let _ = page.with(event, mouse::Cursor::Levitating(at));
        assert!(!page.tree.state.downcast_ref::<State>().over);
    }

    #[test]
    fn a_finger_turns_it_as_the_pointer_does() {
        let mut page = Page::new(20);
        let (id, other) = (touch::Finger(1), touch::Finger(2));
        let at = |to: f32| along(THICK, to);
        let press = |id, position| Event::Touch(touch::Event::FingerPressed { id, position });
        let slide = |id, position| Event::Touch(touch::Event::FingerMoved { id, position });
        let _ = page.on(press(id, at(0.2)), at(0.2));
        let _ = page.on(slide(id, at(0.5)), at(0.5));
        assert_eq!(page.level, 50);
        // Another finger, or the pointer that follows this one, does nothing.
        let _ = page.on(slide(other, at(0.8)), at(0.8));
        let _ = page.on(moved(at(0.7)), at(0.7));
        assert_eq!(page.level, 50);
        let lift = Event::Touch(touch::Event::FingerLifted {
            id,
            position: at(0.5),
        });
        let said = page.on(lift, at(0.5));
        assert!(matches!(said[..], [Msg::EyeLetGo]));
        let state = page.tree.state.downcast_ref::<State>();
        assert!(state.hand.is_none() && !state.over, "nothing points at it");
    }
}
