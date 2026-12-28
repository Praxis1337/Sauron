//! What the mouse wheel does. iced moves a page 60 pixels at each click of
//! the wheel, all at once, which looks slow however fast it's drawn. Here a
//! click [`glide`]s: everything inside gets it in small steps, one a frame,
//! that add up to the same distance.
use iced::{
    advanced::{
        layout, mouse, overlay, renderer,
        widget::{tree, Operation, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    keyboard,
    mouse::ScrollDelta,
    window, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
};
use std::time::Instant;

/// `content`, where a click of the wheel glides to its new place. Not when
/// `calm`: then it jumps there.
pub fn glide<'a, M: 'a>(content: impl Into<Element<'a, M>>, calm: bool) -> Element<'a, M> {
    Element::new(Wheel {
        inner: content.into(),
        how: How::Glides { calm },
    })
}

/// A text editor inside a [`glide`]. An editor moves by whole lines, at
/// least one for whatever it hears, so the small steps are gathered into
/// lines for it.
pub fn by_lines<'a, M: 'a>(editor: impl Into<Element<'a, M>>) -> Element<'a, M> {
    Element::new(Wheel {
        inner: editor.into(),
        how: How::Lines,
    })
}

#[derive(Clone, Copy)]
enum How {
    Glides { calm: bool },
    Lines,
}

struct Wheel<'a, M> {
    inner: Element<'a, M>,
    how: How,
}

/// The way left to go, in clicks of the wheel.
#[derive(Default)]
struct Glide {
    left: Vector,
    /// The last frame, while it glides.
    last: Option<Instant>,
    modifiers: keyboard::Modifiers,
}

impl Glide {
    /// How fast it closes in: 95 % of the way in 0.15 s.
    const PACE: f32 = 20.;
    /// What's left of a click when it lands: under half a pixel.
    const LANDS: f32 = 0.008;

    /// Whether `delta` is clicks of a wheel, to glide. A touchpad, or a fine
    /// wheel, sends parts of a click, or pixels: it's smooth already, and
    /// must stay under the finger. With Ctrl the wheel changes a value.
    fn takes(&self, delta: ScrollDelta) -> Option<Vector> {
        let ScrollDelta::Lines { x, y } = delta else {
            return None;
        };
        let whole = |v: f32| (v - v.round()).abs() < 0.01;
        let clicks = whole(x) && whole(y) && (x.abs() > 0.5 || y.abs() > 0.5);
        (clicks && !self.modifiers.control()).then_some(Vector::new(x, y))
    }

    fn add(&mut self, clicks: Vector) {
        // The other way: it turns back at once, whatever was left to go.
        let on = |left: f32, more: f32| if left * more < 0. { more } else { left + more };
        self.left = Vector::new(on(self.left.x, clicks.x), on(self.left.y, clicks.y));
    }

    fn stop(&mut self) {
        self.left = Vector::ZERO;
        self.last = None;
    }

    fn moving(&self) -> bool {
        self.left != Vector::ZERO
    }

    /// The step to take in the frame of `now`.
    fn step(&mut self, now: Instant) -> Option<Vector> {
        // The same frame may be told more than once.
        if !self.moving() || self.last == Some(now) {
            return None;
        }
        // The first frame moves already, by a usual frame's step.
        let dt = self.last.map_or(1. / 60., |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        let part = 1. - (-Self::PACE * dt).exp();
        let mut step = self.left * part;
        let rest = self.left - step;
        if rest.x.abs().max(rest.y.abs()) < Self::LANDS {
            step = self.left;
            self.stop();
        } else {
            self.left = rest;
            self.last = Some(now);
        }
        Some(step)
    }
}

/// How far an editor is from what it heard, under a line.
#[derive(Default)]
struct Lines(f32);

impl Lines {
    /// iced moves an editor this many lines at a click.
    const A_CLICK: f32 = 4.;

    /// The whole lines there are to move now, in clicks: to the nearest one,
    /// so the last line of a click doesn't wait for the glide to land.
    fn gather(&mut self, clicks: f32) -> Option<f32> {
        self.0 += clicks * Self::A_CLICK;
        let whole = self.0.round();
        self.0 -= whole;
        (whole != 0.).then_some(whole / Self::A_CLICK)
    }
}

fn wheel(clicks: Vector) -> Event {
    Event::Mouse(mouse::Event::WheelScrolled {
        delta: ScrollDelta::Lines {
            x: clicks.x,
            y: clicks.y,
        },
    })
}

/// Gives `inner` one step of the wheel, on a shell of its own: who takes the
/// step doesn't take the event it came with from the others.
#[allow(clippy::too_many_arguments)]
fn hand_on<M>(
    step: Vector,
    inner: &mut dyn Widget<M, Theme, Renderer>,
    kid: &mut Tree,
    l: Layout,
    c: mouse::Cursor,
    r: &Renderer,
    b: &mut dyn Clipboard,
    s: &mut Shell<'_, M>,
    v: &Rectangle,
) {
    let mut said = Vec::new();
    let mut own = Shell::new(&mut said);
    inner.update(kid, &wheel(step), l, c, r, b, &mut own, v);
    let (relayout, rebuild) = (own.is_layout_invalid(), own.are_widgets_invalid());
    said.into_iter().for_each(|m| s.publish(m));
    if relayout {
        s.invalidate_layout();
    }
    if rebuild {
        s.invalidate_widgets();
    }
}

impl<'a, M: 'a> Widget<M, Theme, Renderer> for Wheel<'a, M> {
    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.inner.as_widget().size_hint()
    }
    fn tag(&self) -> tree::Tag {
        match self.how {
            How::Glides { .. } => tree::Tag::of::<Glide>(),
            How::Lines => tree::Tag::of::<Lines>(),
        }
    }
    fn state(&self) -> tree::State {
        match self.how {
            How::Glides { .. } => tree::State::new(Glide::default()),
            How::Lines => tree::State::new(Lines::default()),
        }
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inner)]
    }
    fn diff(&self, t: &mut Tree) {
        t.diff_children(std::slice::from_ref(&self.inner));
    }
    fn layout(&mut self, t: &mut Tree, r: &Renderer, l: &layout::Limits) -> layout::Node {
        self.inner.as_widget_mut().layout(&mut t.children[0], r, l)
    }
    fn draw(
        &self,
        t: &Tree,
        r: &mut Renderer,
        th: &Theme,
        s: &renderer::Style,
        l: Layout,
        c: mouse::Cursor,
        v: &Rectangle,
    ) {
        self.inner
            .as_widget()
            .draw(&t.children[0], r, th, s, l, c, v)
    }
    fn update(
        &mut self,
        t: &mut Tree,
        e: &Event,
        l: Layout,
        c: mouse::Cursor,
        r: &Renderer,
        b: &mut dyn Clipboard,
        s: &mut Shell<'_, M>,
        v: &Rectangle,
    ) {
        let inner = self.inner.as_widget_mut();
        let kid = &mut t.children[0];
        let calm = match self.how {
            How::Glides { calm } => calm,
            How::Lines => {
                let Event::Mouse(mouse::Event::WheelScrolled {
                    delta: ScrollDelta::Lines { y, .. },
                }) = e
                else {
                    return inner.update(kid, e, l, c, r, b, s, v);
                };
                if c.is_over(l.bounds()) {
                    match t.state.downcast_mut::<Lines>().gather(*y) {
                        Some(y) => inner.update(kid, &wheel(Vector::new(0., y)), l, c, r, b, s, v),
                        // Heard, and the page under the editor stays put.
                        None => s.capture_event(),
                    }
                }
                return;
            }
        };
        let glide = t.state.downcast_mut::<Glide>();
        match e {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if !calm => {
                if let Some(clicks) = glide.takes(*delta) {
                    glide.add(clicks);
                    s.capture_event();
                    s.request_redraw();
                    return;
                }
                // Moved by hand from here.
                glide.stop();
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                if calm {
                    glide.stop();
                }
                if let Some(step) = glide.step(*now) {
                    hand_on(step, inner, kid, l, c, r, b, s, v);
                }
                // Also when there was no step to take: iced tells a frame
                // again after a message, and only its last word on the next
                // one counts.
                if glide.moving() {
                    s.request_redraw();
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                // Shift turns the wheel sideways: what's left was asked for
                // without it, or with it.
                if glide.moving() && glide.modifiers != *m {
                    hand_on(glide.left, inner, kid, l, c, r, b, s, v);
                    glide.stop();
                    s.request_redraw();
                }
                glide.modifiers = *m;
            }
            // A click or a key may change what's under the pointer.
            Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Keyboard(keyboard::Event::KeyPressed { .. })
            | Event::Touch(_) => glide.stop(),
            _ => {}
        }
        inner.update(kid, e, l, c, r, b, s, v)
    }
    fn operate(&mut self, t: &mut Tree, l: Layout, r: &Renderer, o: &mut dyn Operation) {
        self.inner
            .as_widget_mut()
            .operate(&mut t.children[0], l, r, o)
    }
    fn mouse_interaction(
        &self,
        t: &Tree,
        l: Layout,
        c: mouse::Cursor,
        v: &Rectangle,
        r: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .as_widget()
            .mouse_interaction(&t.children[0], l, c, v, r)
    }
    fn overlay<'b>(
        &'b mut self,
        t: &'b mut Tree,
        l: Layout<'b>,
        r: &Renderer,
        v: &Rectangle,
        tr: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        self.inner
            .as_widget_mut()
            .overlay(&mut t.children[0], l, r, v, tr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{column, mouse_area, scrollable, text_editor, Space};
    use iced::Point;
    use std::time::Duration;

    /// Content in a window of its own, told events as iced tells them.
    struct Window<'a, M> {
        inner: Element<'a, M>,
        tree: Tree,
        node: layout::Node,
        pen: Renderer,
        start: Instant,
        frames: u32,
    }

    /// What an event led to: the messages, whether someone took it, and
    /// whether another frame is asked for.
    struct Said<M> {
        messages: Vec<M>,
        taken: bool,
        again: bool,
    }

    const OVER: Point = Point::new(50., 50.);

    impl<'a, M: 'a> Window<'a, M> {
        fn new(inner: Element<'a, M>) -> Self {
            use iced::advanced::renderer::Headless;
            let pen = iced::futures::executor::block_on(<Renderer as Headless>::new(
                iced::Font::default(),
                iced::Pixels(13.),
                Some("tiny-skia"),
            ))
            .unwrap();
            let mut inner = inner;
            let mut tree = Tree::new(&inner);
            let limits = layout::Limits::new(Size::ZERO, Size::new(300., 200.));
            let node = inner.as_widget_mut().layout(&mut tree, &pen, &limits);
            Self {
                inner,
                tree,
                node,
                pen,
                start: Instant::now(),
                frames: 0,
            }
        }

        fn tell(&mut self, e: &Event, at: Point) -> Said<M> {
            let mut messages = Vec::new();
            let mut shell = Shell::new(&mut messages);
            self.inner.as_widget_mut().update(
                &mut self.tree,
                e,
                Layout::new(&self.node),
                mouse::Cursor::Available(at),
                &self.pen,
                &mut iced::advanced::clipboard::Null,
                &mut shell,
                &Rectangle::with_size(Size::new(300., 200.)),
            );
            let taken = shell.is_event_captured();
            let again = shell.redraw_request() == window::RedrawRequest::NextFrame;
            Said {
                messages,
                taken,
                again,
            }
        }

        fn wheel(&mut self, y: f32) -> Said<M> {
            self.tell(&wheel(Vector::new(0., y)), OVER)
        }

        /// The next frame of a 60 Hz screen, with the pointer `at`.
        fn frame(&mut self, at: Point) -> Said<M> {
            self.frames += 1;
            let now = self.start + Duration::from_secs(1) * self.frames / 60;
            let frame = Event::Window(window::Event::RedrawRequested(now));
            // As iced does: again after a message, and the last one's word
            // on the next frame counts.
            let mut said = self.tell(&frame, at);
            for _ in 0..2 {
                if said.messages.is_empty() {
                    break;
                }
                let mut again = self.tell(&frame, at);
                let done = again.messages.is_empty();
                said.messages.append(&mut again.messages);
                said.again = again.again;
                if done {
                    break;
                }
            }
            said
        }

        /// Frames until none is asked for: how many, and what was said.
        fn rest(&mut self) -> (u32, Vec<M>) {
            let mut said = Vec::new();
            for n in 1..200 {
                let frame = self.frame(OVER);
                said.extend(frame.messages);
                if !frame.again {
                    return (n, said);
                }
            }
            panic!("it never lands");
        }
    }

    /// A page `tall`, that says how far it's scrolled.
    fn page<'a>(tall: f32) -> Element<'a, f32> {
        scrollable(Space::new().width(280).height(tall))
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(|v| v.absolute_offset().y)
            .into()
    }

    #[test]
    fn a_click_glides_to_where_it_used_to_jump() {
        let mut plain = Window::new(page(2000.));
        let jump = plain.wheel(-1.).messages;
        assert_eq!(jump, [60.], "what iced does");

        let mut w = Window::new(glide(page(2000.), false));
        let click = w.wheel(-1.);
        assert!(click.messages.is_empty() && click.taken && click.again);
        let (frames, seen) = w.rest();
        // It moves in the first frame already, only forward, in steps that
        // get smaller, and lands where the jump did.
        assert!((10.0..25.).contains(&seen[0]), "{seen:?}");
        assert!(seen.windows(2).all(|s| s[1] > s[0]), "{seen:?}");
        // (The last one takes the half pixel that's left.)
        let steps: Vec<f32> = seen.windows(2).map(|s| s[1] - s[0]).collect();
        assert!(steps.windows(2).all(|s| s[1] < s[0] + 0.5), "{steps:?}");
        assert!((seen.last().unwrap() - 60.).abs() < 0.01, "{seen:?}");
        // Nearly there after 0.15 s, and done soon after.
        assert!(seen[8] > 56., "{seen:?}");
        assert!((10..=18).contains(&frames), "{frames}");
        // At rest it asks for nothing.
        let after = w.frame(OVER);
        assert!(after.messages.is_empty() && !after.again);
    }

    #[test]
    fn clicks_add_up_and_turning_back_is_immediate() {
        let mut w = Window::new(glide(page(2000.), false));
        // Fast clicks, one every other frame: 25 of them.
        let mut seen = Vec::new();
        for _ in 0..25 {
            let _ = w.wheel(-1.);
            for _ in 0..2 {
                seen.extend(w.frame(OVER).messages);
            }
        }
        assert_eq!(seen.len(), 50, "it moves in every frame");
        seen.extend(w.rest().1);
        assert!((seen.last().unwrap() - 1500.).abs() < 0.1);
        // Two down, then one up before they're done: up from there.
        let _ = w.wheel(-2.);
        let there = w.frame(OVER).messages[0];
        let _ = w.wheel(1.);
        let (_, back) = w.rest();
        assert!(back[0] < there);
        assert!((back.last().unwrap() - (there - 60.)).abs() < 0.1);
    }

    #[test]
    fn hovering_follows_the_real_pointer_while_it_glides() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum On {
            Enter(u8),
            Leave(u8),
        }
        let area = |i| {
            mouse_area(Space::new().width(100).height(100))
                .on_enter(On::Enter(i))
                .on_exit(On::Leave(i))
        };
        let mut w = Window::new(glide(column![area(0), area(1)], false));
        let _ = w.wheel(-1.);
        assert_eq!(w.frame(OVER).messages, [On::Enter(0)]);
        // Over to the other one, on the way: told once, and it stays so.
        let there = Point::new(50., 150.);
        assert_eq!(w.frame(there).messages, [On::Leave(0), On::Enter(1)]);
        for _ in 0..20 {
            assert!(w.frame(there).messages.is_empty());
        }
    }

    #[test]
    fn a_button_ends_it_and_letting_go_of_shift_finishes_it() {
        let mut w = Window::new(glide(page(2000.), false));
        let _ = w.wheel(-1.);
        let _ = w.frame(OVER);
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let _ = w.tell(&press, OVER);
        assert!(w.frame(OVER).messages.is_empty());

        let wide = scrollable(Space::new().width(2000).height(100))
            .direction(scrollable::Direction::Horizontal(Default::default()))
            .width(Length::Fill)
            .on_scroll(|v| v.absolute_offset().x);
        let mut w = Window::new(glide(wide, false));
        let held = |m| Event::Keyboard(keyboard::Event::ModifiersChanged(m));
        let _ = w.tell(&held(keyboard::Modifiers::SHIFT), OVER);
        let _ = w.wheel(-1.);
        assert!(w.frame(OVER).messages[0] < 60.);
        let last = w.tell(&held(keyboard::Modifiers::empty()), OVER).messages;
        assert!((last[0] - 60.).abs() < 0.01, "{last:?}");
        assert!(w.rest().1.is_empty());
    }

    #[test]
    fn touchpads_pixels_ctrl_and_calm_go_straight_through() {
        let by = |delta| Event::Mouse(mouse::Event::WheelScrolled { delta });
        let mut w = Window::new(glide(page(2000.), false));
        // Parts of a click, as X11 tells a touchpad.
        assert_eq!(w.wheel(-0.25).messages, [15.]);
        // Pixels, as Wayland does.
        let pixels = by(ScrollDelta::Pixels { x: 0., y: -7. });
        assert_eq!(w.tell(&pixels, OVER).messages, [22.]);
        assert!(!w.frame(OVER).again || w.frame(OVER).messages.is_empty());
        // Ctrl: one click is one event, for what counts them (a slider).
        let ctrl = |m| Event::Keyboard(keyboard::Event::ModifiersChanged(m));
        let _ = w.tell(&ctrl(keyboard::Modifiers::CTRL), OVER);
        assert_eq!(w.wheel(-1.).messages, [82.]);
        let _ = w.tell(&ctrl(keyboard::Modifiers::empty()), OVER);
        assert!(w.wheel(-1.).messages.is_empty());
        // A finger on the touchpad takes over from the glide.
        assert_eq!(w.wheel(-0.5).messages, [112.]);
        assert!(w.frame(OVER).messages.is_empty());

        let mut calm = Window::new(glide(page(2000.), true));
        assert_eq!(calm.wheel(-1.).messages, [60.]);
    }

    #[test]
    fn the_same_frame_told_twice_moves_once() {
        let mut g = Glide::default();
        g.add(Vector::new(0., -1.));
        let now = Instant::now();
        assert!(g.step(now).is_some());
        assert_eq!(g.step(now), None);
        // A late frame, however late, lands and doesn't go past.
        let step = g.step(now + Duration::from_secs(2)).unwrap();
        assert!(step.y > -1. && !g.moving());
    }

    #[test]
    fn a_text_editor_moves_as_many_lines_as_before() {
        let words = (0..80).map(|i| format!("{i}\n")).collect::<String>();
        let content = text_editor::Content::with_text(&words);
        let editor = || {
            text_editor(&content)
                .height(Length::Fixed(150.))
                .on_action(|a| match a {
                    text_editor::Action::Scroll { lines } => lines,
                    _ => 0,
                })
        };
        let mut plain = Window::new(editor().into());
        assert_eq!(plain.wheel(-1.).messages, [4]);

        let mut w = Window::new(glide(by_lines(editor()), false));
        for (clicks, lines) in [(-1., 4), (-3., 12), (2., -8), (-1., 4)] {
            let _ = w.wheel(clicks);
            let (_, seen) = w.rest();
            assert_eq!(seen.iter().sum::<i32>(), lines, "{clicks}: {seen:?}");
            // Whole lines only, and nothing said in between.
            assert!(seen.iter().all(|l| *l != 0), "{seen:?}");
        }
        // Away from the editor it hears nothing.
        let away = Point::new(50., 190.);
        let _ = w.tell(&wheel(Vector::new(0., -1.)), away);
        for _ in 0..30 {
            assert!(w.frame(away).messages.is_empty());
        }
    }
}
