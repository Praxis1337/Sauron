//! The card of light on the Eyes page: slid anywhere, it dims the screen, as
//! the island's pill does. How it looks comes from `crate::app::settle`.

use super::El;
use crate::{
    app::{settle::Look, Msg},
    theme::{alpha, mix, Colors},
};
use iced::{
    advanced::{
        layout::{self, Limits, Node},
        renderer,
        widget::{tree, Tree},
        Clipboard, Layout, Renderer as _, Shell, Widget,
    },
    gradient::Linear,
    keyboard::{self, key::Named},
    mouse, touch, window, Background, Border, Color, Event, Length, Point, Radians, Rectangle,
    Renderer, Shadow, Size, Theme, Vector,
};

/// How far from the card's sides the grip stops, in points.
const EDGE: f32 = 22.;
/// How near the grip it's taken where it is, instead of coming along.
const REACH: f32 = 14.;
/// On a break by more than this, the light can't be slid.
const RESTS: f32 = 0.02;
/// An arrow key slides it by this much.
const KEY: i16 = 5;
/// How far past the grip the light goes, as a part of the card.
const SPILLS: f32 = 0.36;

/// The card, as the page shows it.
pub(in crate::app::view) struct Slide {
    pub k: Colors,
    pub look: Look,
    pub height: f32,
    /// The dimming, 0 while it's off.
    pub level: u8,
    /// It's in the person's hand.
    pub held: bool,
}

/// The light in the person's hand.
struct Hand {
    /// The finger that has it, unless it's the pointer.
    finger: Option<touch::Finger>,
    /// How far the grip is from where it was taken.
    slip: f32,
    level: u8,
    moved: bool,
}

impl Hand {
    /// The dimming with the pointer at `at`, when it's another one.
    fn slide(&mut self, at: f32) -> Option<u8> {
        let level = ((at + self.slip).clamp(0., 1.) * 100.).round() as u8;
        (level != self.level).then(|| {
            (self.level, self.moved) = (level, true);
            level
        })
    }
}

/// What the card remembers from one frame to the next.
#[derive(Default)]
struct State {
    hand: Option<Hand>,
    /// The pointer is on it: the grip is taller.
    over: bool,
    /// The pointer's button, or a finger, is down, wherever it is.
    pressed: bool,
    /// The pointer is only where a finger was: nothing points at the card.
    touched: bool,
}

/// Where the grip is in a card this wide, slid this far.
fn place(wide: f32, level: f32) -> f32 {
    EDGE + (wide - 2. * EDGE) * level
}

/// How strong the light is at `x`, with the grip at `grip` (both as parts of
/// the card's width): it grows to the grip, and melts away past it.
fn strength(x: f32, grip: f32) -> f32 {
    if x <= grip {
        return 0.1 + 0.9 * (x / grip.max(0.001)).powf(1.5);
    }
    let away = (x - grip) / SPILLS;
    (1. - away).max(0.).powi(2)
}

/// The card with the light on it, mixed into its own colour.
fn lit(card: Color, light: Color, most: f32, grip: f32) -> Background {
    if most < 0.004 {
        return card.into();
    }
    // iced takes eight at most.
    let mut stops: Vec<f32> = [0.5 * grip, 0.8 * grip, grip]
        .into_iter()
        .chain([0.2, 0.42, 0.68, 1.].map(|part| grip + part * SPILLS))
        .filter(|x| *x > 0. && *x < 1.)
        .collect();
    stops.insert(0, 0.);
    if stops.len() < 8 {
        stops.push(1.);
    }
    stops
        .into_iter()
        .fold(
            Linear::new(Radians(std::f32::consts::FRAC_PI_2)),
            |all, x| all.add_stop(x, mix(card, light, most * strength(x, grip))),
        )
        .into()
}

impl Slide {
    pub(in crate::app::view) fn view<'a>(self) -> El<'a> {
        El::new(self)
    }

    /// How far along the pointer is, wherever it is: 0 and 1 are the ends.
    fn along(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<f32> {
        let x = cursor.land().position()?.x - bounds.x - EDGE;
        Some(x / (bounds.width - 2. * EDGE).max(1.))
    }

    fn can(&self) -> bool {
        self.look.rest <= RESTS
    }
}

impl Widget<Msg, Theme, Renderer> for Slide {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.height))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        layout::atomic(limits, Length::Fill, self.height)
    }

    fn draw(
        &self,
        tree: &Tree,
        pen: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let (bounds, k, look) = (layout.bounds(), self.k, self.look);
        let [r, g, b] = look.light.map(|v| v / 255.);
        let light = Color {
            r,
            g,
            b,
            a: k.group.a,
        };
        let grip = place(bounds.width, look.level);
        let most = if k.dark { 0.46 } else { 0.5 };
        pen.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    color: k.card_edge,
                    width: 1.,
                    radius: 20.into(),
                },
                ..Default::default()
            },
            lit(k.group, light, most * look.on, grip / bounds.width.max(1.)),
        );
        // The grip: under the words, whatever its place.
        let state = tree.state.downcast_ref::<State>();
        let grown = self.can() && (self.held || state.over);
        let tall = self.height * if grown { 0.26 } else { 0.22 };
        let there = k.text.a * (0.35 + 0.65 * look.on);
        let white = if k.dark || look.on > 0.5 {
            Color::WHITE
        } else {
            k.secondary
        };
        pen.fill_quad(
            renderer::Quad {
                bounds: Rectangle::new(
                    Point::new(
                        bounds.x + grip - 2.5,
                        bounds.y + 0.6 * self.height - tall / 2.,
                    ),
                    Size::new(5., tall),
                ),
                border: Border {
                    radius: 2.5.into(),
                    ..Default::default()
                },
                shadow: Shadow {
                    color: alpha(Color::BLACK, 0.4 * k.text.a * look.on),
                    offset: Vector::new(0., 1.),
                    blur_radius: 6.,
                },
                ..Default::default()
            },
            Color { a: there, ..white },
        );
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
        if finger.is_some() || pressed || moved {
            state.touched = finger.is_some();
        }
        // Slid by a key: nothing says that it was let go.
        if self.held && !state.pressed && state.hand.is_none() {
            shell.publish(Msg::EyeLetGo);
        }
        let over = self.can() && cursor.is_over(bounds);
        // The pointer may be anywhere while it holds the light.
        if let Some(hand) = &mut state.hand {
            let its_own = hand.finger == finger;
            // A break takes it out of the hand.
            if left || (lifted && its_own) || !self.can() {
                if hand.moved {
                    shell.publish(Msg::EyeLetGo);
                }
                state.hand = None;
            } else if moved && its_own {
                let at = self.along(bounds, cursor);
                if let Some(level) = at.and_then(|at| hand.slide(at)) {
                    shell.publish(Msg::EyePull(level));
                }
                shell.capture_event();
            }
        } else if over {
            match event {
                _ if pressed => {
                    let at = self.along(bounds, cursor).unwrap_or(0.);
                    let now = f32::from(self.level) / 100.;
                    let near = (at - now).abs() * (bounds.width - 2. * EDGE) <= REACH;
                    let mut hand = Hand {
                        finger,
                        slip: if near { now - at } else { 0. },
                        level: self.level,
                        moved: false,
                    };
                    // Pressed further along, the light comes there.
                    if let Some(level) = hand.slide(at) {
                        shell.publish(Msg::EyePull(level));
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
                        shell.capture_event();
                    }
                }
                _ => (),
            }
        }

        let over = state.hand.is_some() || (over && !state.touched);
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
        let held = tree.state.downcast_ref::<State>().hand.is_some();
        if held || (self.can() && cursor.is_over(layout.bounds())) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 744.;
    const HIGH: f32 = 290.;

    /// The card on a page, at the top left.
    struct Page {
        tree: Tree,
        pen: Renderer,
        level: u8,
        rest: f32,
        held: bool,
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
                rest: 0.,
                held: false,
            }
        }

        /// What it says when `event` comes with the pointer at `at`.
        fn on(&mut self, event: Event, at: Point) -> Vec<Msg> {
            self.with(event, mouse::Cursor::Available(at))
        }

        fn with(&mut self, event: Event, cursor: mouse::Cursor) -> Vec<Msg> {
            let mut card = Slide {
                k: Colors::new(sauron::config::ThemeMode::Dark),
                look: Look {
                    level: f32::from(self.level) / 100.,
                    on: 1.,
                    rest: self.rest,
                    ..Look::default()
                },
                height: HIGH,
                level: self.level,
                held: self.held,
            };
            let node = Node::new(Size::new(WIDE, HIGH));
            let mut said = Vec::new();
            card.update(
                &mut self.tree,
                &event,
                Layout::new(&node),
                cursor,
                &self.pen,
                &mut iced::advanced::clipboard::Null,
                &mut Shell::new(&mut said),
                &Rectangle::with_size(Size::new(WIDE, HIGH)),
            );
            for msg in &said {
                match msg {
                    Msg::EyePull(level) => (self.level, self.held) = (*level, true),
                    Msg::EyeLetGo => self.held = false,
                    _ => panic!("nothing else"),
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

    /// Where the grip is at `level`.
    fn at(level: f32) -> Point {
        Point::new(place(WIDE, level / 100.), 100.)
    }

    fn moved(position: Point) -> Event {
        Event::Mouse(mouse::Event::CursorMoved { position })
    }

    fn press() -> Event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    }

    fn lift() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }

    #[test]
    fn it_comes_to_the_pointer_and_follows_it_to_its_ends() {
        let mut page = Page::new(0);
        let _ = page.on(press(), at(40.));
        assert_eq!(page.level, 40);
        let _ = page.on(moved(at(73.)), at(73.));
        assert_eq!(page.level, 73);
        // Out of the card, above or beside it: still in the hand.
        let away = Point::new(WIDE + 300., -200.);
        let _ = page.on(moved(away), away);
        assert_eq!(page.level, 100);
        let away = Point::new(-50., 900.);
        let _ = page.on(moved(away), away);
        assert_eq!(page.level, 0, "all the way back it's off");
        let _ = page.on(lift(), away);
        assert!(!page.held);
        let _ = page.on(moved(at(50.)), at(50.));
        assert_eq!(page.level, 0, "let go, it stays");
    }

    #[test]
    fn taken_by_the_grip_it_does_not_jump() {
        let mut page = Page::new(40);
        let beside = Point::new(at(40.).x + 10., 100.);
        assert!(page.on(press(), beside).is_empty());
        let on = Point::new(at(60.).x + 10., 100.);
        let _ = page.on(moved(on), on);
        assert_eq!(page.level, 60);
    }

    #[test]
    fn arrows_slide_it_under_the_pointer_and_nothing_else_does() {
        let none = keyboard::Modifiers::empty();
        let mut page = Page::new(40);
        for level in [45, 50, 55] {
            page.key(Named::ArrowRight, none, at(5.));
            assert_eq!(page.level, level);
        }
        page.key(Named::ArrowDown, none, at(5.));
        assert_eq!(page.level, 50);
        // Said to be let go by the next event: no button is down.
        let _ = page.on(moved(at(5.)), at(5.));
        assert!(!page.held && page.level == 50);
        // Alt and an arrow go back and forward between pages.
        for with in [keyboard::Modifiers::ALT, keyboard::Modifiers::CTRL] {
            page.key(Named::ArrowLeft, with, at(5.));
        }
        // Not from outside, nor with a button of the card under the pointer.
        page.key(Named::ArrowLeft, none, Point::new(50., HIGH + 20.));
        let _ = page.with(press(), mouse::Cursor::Levitating(at(90.)));
        assert_eq!(page.level, 50);
    }

    #[test]
    fn a_break_takes_it_out_of_the_hand() {
        let mut page = Page::new(20);
        let _ = page.on(press(), at(50.));
        page.rest = 1.;
        let said = page.on(moved(at(80.)), at(80.));
        assert!(matches!(said[..], [Msg::EyeLetGo]));
        let _ = page.on(press(), at(80.));
        assert_eq!(page.level, 50);
    }

    #[test]
    fn a_finger_slides_it_as_the_pointer_does() {
        let mut page = Page::new(20);
        let (id, other) = (touch::Finger(1), touch::Finger(2));
        let press = |id, position| Event::Touch(touch::Event::FingerPressed { id, position });
        let slide = |id, position| Event::Touch(touch::Event::FingerMoved { id, position });
        let _ = page.on(press(id, at(20.)), at(20.));
        let _ = page.on(slide(id, at(50.)), at(50.));
        assert_eq!(page.level, 50);
        // Another finger, or the pointer that follows this one, does nothing.
        let _ = page.on(slide(other, at(80.)), at(80.));
        let _ = page.on(moved(at(70.)), at(70.));
        assert_eq!(page.level, 50);
        let position = at(50.);
        let lift = Event::Touch(touch::Event::FingerLifted { id, position });
        assert!(matches!(page.on(lift, position)[..], [Msg::EyeLetGo]));
        let state = page.tree.state.downcast_ref::<State>();
        assert!(state.hand.is_none() && !state.over, "nothing points at it");
    }

    #[test]
    fn the_light_is_strongest_at_the_grip_and_has_no_edge() {
        for grip in [0.03, 0.2, 0.5, 0.97] {
            assert!((strength(grip, grip) - 1.).abs() < 0.001);
            assert!(strength(grip + 0.01, grip) > 0.9);
            assert!(strength(grip + SPILLS, grip) < 0.001);
            // A gradient holds eight stops: none may be left out.
            let (card, light) = (Color::BLACK, Color::WHITE);
            let Background::Gradient(iced::Gradient::Linear(all)) = lit(card, light, 0.5, grip)
            else {
                panic!("lit");
            };
            let stops: Vec<_> = all.stops.iter().flatten().collect();
            assert!(stops.len() >= 5 && stops.first().is_some_and(|s| s.offset == 0.));
            assert!(stops.windows(2).all(|two| two[0].offset < two[1].offset));
            let top = stops.iter().map(|s| s.color.r).fold(0., f32::max);
            assert!((top - 0.5).abs() < 0.001, "{grip}: {top}");
        }
        assert!(matches!(
            lit(Color::BLACK, Color::WHITE, 0., 0.5),
            Background::Color(_)
        ));
    }
}
