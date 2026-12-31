use iced::{
    advanced::{
        layout, mouse, overlay, renderer,
        widget::{tree, Operation, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    touch, window, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
};

/// A page, and the full-window dialog over it when there is one, which owns
/// pointer, keyboard, and focus events while visible. The page is the first
/// child either way, so it keeps its state as a dialog comes and goes.
pub struct Layers<'a, M> {
    pub base: Element<'a, M>,
    pub dialog: Option<Element<'a, M>>,
}

/// Its own state tag: never taken for another widget with the same children.
struct LayersTag;

impl<'a, M: 'a> Widget<M, Theme, Renderer> for Layers<'a, M> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<LayersTag>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(LayersTag)
    }
    fn children(&self) -> Vec<Tree> {
        let layers = std::iter::once(&self.base).chain(&self.dialog);
        layers.map(Tree::new).collect()
    }
    fn diff(&self, t: &mut Tree) {
        let layers: Vec<_> = std::iter::once(&self.base).chain(&self.dialog).collect();
        t.diff_children(&layers);
    }
    fn layout(&mut self, t: &mut Tree, r: &Renderer, l: &layout::Limits) -> layout::Node {
        let layers = std::iter::once(&mut self.base).chain(&mut self.dialog);
        let nodes = layers.zip(&mut t.children);
        let nodes = nodes.map(|(layer, t)| layer.as_widget_mut().layout(t, r, l));
        layout::Node::with_children(l.max(), nodes.collect())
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
        let mut kids = l.children();
        let base = kids.next().unwrap();
        let behind = match self.dialog {
            Some(_) => mouse::Cursor::Unavailable,
            None => c,
        };
        let page = self.base.as_widget();
        page.draw(&t.children[0], r, th, s, base, behind, v);
        let Some(front) = &self.dialog else {
            return;
        };
        // Its own layer, so it's drawn after everything in the base.
        let dialog = kids.next().unwrap();
        iced::advanced::Renderer::with_layer(r, dialog.bounds(), |r| {
            front
                .as_widget()
                .draw(&t.children[1], r, th, s, dialog, c, v);
        });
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
        let page = self.base.as_widget_mut();
        let at = l.children().next().unwrap();
        let Some(dialog) = &mut self.dialog else {
            return page.update(&mut t.children[0], e, at, c, r, b, s, v);
        };
        // Only the dialog hears events; the window behind it is inert. But
        // buttons learn how to look when a frame starts: without that they'd
        // all look as if they can't be pressed.
        if matches!(e, Event::Window(window::Event::RedrawRequested(_))) {
            let mut unheard = Vec::new();
            page.update(
                &mut t.children[0],
                e,
                at,
                mouse::Cursor::Unavailable,
                r,
                b,
                &mut Shell::new(&mut unheard),
                v,
            );
        }
        // Nor may a slider or a scrollbar held when it came stay held: they
        // hear the button go up, with the pointer nowhere.
        // And a field left in the middle of Ctrl+V would go on taking letters
        // for shortcuts.
        let let_go = matches!(
            e,
            Event::Mouse(mouse::Event::ButtonReleased(_))
                | Event::Keyboard(iced::keyboard::Event::ModifiersChanged(_))
                | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
        );
        if let_go {
            let away = mouse::Cursor::Unavailable;
            page.update(&mut t.children[0], e, at, away, r, b, s, v);
        }
        dialog.as_widget_mut().update(
            &mut t.children[1],
            e,
            l.children().nth(1).unwrap(),
            c,
            r,
            b,
            s,
            v,
        )
    }
    fn operate(&mut self, t: &mut Tree, l: Layout, r: &Renderer, o: &mut dyn Operation) {
        let mut kids = l.children();
        let (page, at) = (self.base.as_widget_mut(), kids.next().unwrap());
        let Some(dialog) = &mut self.dialog else {
            return page.operate(&mut t.children[0], at, r, o);
        };
        // Another page may come behind it, to be shown from its top.
        page.operate(&mut t.children[0], at, r, &mut ScrollOnly(o));
        let front = kids.next().unwrap();
        dialog
            .as_widget_mut()
            .operate(&mut t.children[1], front, r, o);
    }
    fn mouse_interaction(
        &self,
        t: &Tree,
        l: Layout,
        c: mouse::Cursor,
        v: &Rectangle,
        r: &Renderer,
    ) -> mouse::Interaction {
        let layers = std::iter::once(&self.base).chain(&self.dialog);
        let front = layers.zip(&t.children).zip(l.children()).last();
        front.map_or(mouse::Interaction::default(), |((layer, t), l)| {
            layer.as_widget().mouse_interaction(t, l, c, v, r)
        })
    }
    fn overlay<'b>(
        &'b mut self,
        t: &'b mut Tree,
        l: Layout<'b>,
        r: &Renderer,
        v: &Rectangle,
        tr: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        // A dialog never had one.
        if self.dialog.is_some() {
            return None;
        }
        let at = l.children().next()?;
        let page = self.base.as_widget_mut();
        page.overlay(t.children.first_mut()?, at, r, v, tr)
    }
}

/// Lets an operation reach what scrolls, and nothing else.
struct ScrollOnly<'a>(&'a mut dyn Operation);

impl Operation for ScrollOnly<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }
    fn scrollable(
        &mut self,
        id: Option<&iced::advanced::widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.0.scrollable(id, bounds, content, translation, state);
    }
}

/// Finite clip box large enough to cover any window size or scroll offset
/// without triggering `f32::NEG_INFINITY + f32::INFINITY = NaN` in rectangle
/// intersections.
const FULL_CLIP: Rectangle = Rectangle {
    x: -1_000_000.0,
    y: -1_000_000.0,
    width: 2_000_000.0,
    height: 2_000_000.0,
};

/// Emit a degenerate transparent triangle whose clip bounds cover the whole
/// layer.
///
/// Workaround for a `wgpu-hal` (27.0.4) OpenGL/GLES bug: `C::ResolveAttachment`
/// calls `glBlitFramebuffer` without disabling `GL_SCISSOR_TEST`, so only the
/// last canvas mesh's scissor rectangle gets resolved into `iced_wgpu`'s shared
/// MSAA resolve texture, leaving older canvas drawings (like the phone QR code)
/// stuck on screen. Expanding the pass's final scissor rect ensures the entire
/// layer resolves cleanly.
fn draw_scissor_reset(r: &mut Renderer) {
    use iced::advanced::graphics::{
        color,
        mesh::{self, Mesh, Renderer as _, SolidVertex2D},
    };
    let v = SolidVertex2D {
        position: [0.0, 0.0],
        color: color::pack(iced::Color::TRANSPARENT),
    };
    r.draw_mesh(Mesh::Solid {
        buffers: mesh::Indexed {
            vertices: vec![v, v, v],
            indices: vec![0, 1, 2],
        },
        transformation: iced::Transformation::IDENTITY,
        clip_bounds: FULL_CLIP,
    });
}

/// Wraps a `canvas` widget so its MSAA resolve on OpenGL/GLES never leaves
/// stale pixels in `iced_wgpu`'s shared resolve texture:
/// 1. Draws the canvas in a layer clipped to `*v`, followed by a scissor-reset
///    mesh so the full clipped area resolves cleanly.
/// 2. Immediately runs a full-window wipe layer (`FULL_CLIP`) that resolves an
///    empty clear attachment across the entire window, leaving the shared MSAA
///    resolve texture transparent before any later layer or next frame.
pub struct CleanCanvas<'a, M> {
    inner: Element<'a, M>,
}

pub fn clean_canvas<'a, M: 'a>(canvas: impl Into<Element<'a, M>>) -> Element<'a, M> {
    Element::new(CleanCanvas {
        inner: canvas.into(),
    })
}

impl<'a, M: 'a> Widget<M, Theme, Renderer> for CleanCanvas<'a, M> {
    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.inner.as_widget().size_hint()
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
        let bounds = l.bounds();
        if bounds.width < 1.0 || bounds.height < 1.0 || !bounds.intersects(v) {
            return;
        }
        iced::advanced::Renderer::with_layer(r, *v, |r| {
            self.inner
                .as_widget()
                .draw(&t.children[0], r, th, s, l, c, v);
            draw_scissor_reset(r);
        });
        iced::advanced::Renderer::with_layer(r, FULL_CLIP, |r| {
            draw_scissor_reset(r);
        });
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
        // Scrolled out of view, a drawing that moves waits.
        if matches!(e, Event::Window(iced::window::Event::RedrawRequested(_)))
            && !l.bounds().intersects(v)
        {
            return;
        }
        self.inner
            .as_widget_mut()
            .update(&mut t.children[0], e, l, c, r, b, s, v)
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
}
