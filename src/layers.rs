use iced::{
    advanced::{
        layout, mouse, overlay, renderer,
        widget::{tree, Operation, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
};

/// A full-window dialog owns pointer, keyboard, and focus events while visible.
pub struct Layers<'a, M> {
    pub base: Element<'a, M>,
    pub dialog: Element<'a, M>,
}
impl<'a, M: 'a> Widget<M, Theme, Renderer> for Layers<'a, M> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.base), Tree::new(&self.dialog)]
    }
    fn diff(&self, t: &mut Tree) {
        t.diff_children(&[&self.base, &self.dialog]);
    }
    fn layout(&mut self, t: &mut Tree, r: &Renderer, l: &layout::Limits) -> layout::Node {
        layout::Node::with_children(
            l.max(),
            vec![
                self.base.as_widget_mut().layout(&mut t.children[0], r, l),
                self.dialog.as_widget_mut().layout(&mut t.children[1], r, l),
            ],
        )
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
        self.base.as_widget().draw(
            &t.children[0],
            r,
            th,
            s,
            kids.next().unwrap(),
            mouse::Cursor::Unavailable,
            v,
        );
        // Its own layer, so it's drawn after everything in the base.
        let dialog = kids.next().unwrap();
        iced::advanced::Renderer::with_layer(r, dialog.bounds(), |r| {
            self.dialog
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
        // Only the dialog hears events; the window behind it is inert.
        self.dialog.as_widget_mut().update(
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
        self.dialog
            .as_widget_mut()
            .operate(&mut t.children[1], l.children().nth(1).unwrap(), r, o)
    }
    fn mouse_interaction(
        &self,
        t: &Tree,
        l: Layout,
        c: mouse::Cursor,
        v: &Rectangle,
        r: &Renderer,
    ) -> mouse::Interaction {
        self.dialog.as_widget().mouse_interaction(
            &t.children[1],
            l.children().nth(1).unwrap(),
            c,
            v,
            r,
        )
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

/// Tells the app when its content comes into view or leaves it, and when
/// the pointer comes over it or leaves.
///
/// It says where things stand the first time it's drawn, in view or not
/// (and again when its `key` changes). So what the app knows never stays
/// left over from widgets that are gone: a page built again says again
/// what shows.
pub struct Watch<'a, M, K> {
    inner: Element<'a, M>,
    key: K,
    shown: Box<dyn Fn(bool) -> M + 'a>,
    over: Box<dyn Fn(bool) -> M + 'a>,
}

/// What a [`Watch`] last told the app.
struct Watched<K> {
    key: K,
    shown: Option<bool>,
    over: Option<bool>,
}

/// `content`, watched: `shown` is told whether it's in view, `over`
/// whether the pointer is on it.
pub fn watch<'a, M: 'a, K: Clone + PartialEq + 'static>(
    content: impl Into<Element<'a, M>>,
    key: K,
    shown: impl Fn(bool) -> M + 'a,
    over: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    Element::new(Watch {
        inner: content.into(),
        key,
        shown: Box::new(shown),
        over: Box::new(over),
    })
}

impl<'a, M: 'a, K: Clone + PartialEq + 'static> Widget<M, Theme, Renderer> for Watch<'a, M, K> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Watched<K>>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Watched {
            key: self.key.clone(),
            shown: None,
            over: None,
        })
    }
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
        self.inner
            .as_widget()
            .draw(&t.children[0], r, th, s, l, c, v);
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
        let told = t.state.downcast_mut::<Watched<K>>();
        if told.key != self.key {
            *told = Watched {
                key: self.key.clone(),
                shown: None,
                over: None,
            };
        }
        let bounds = l.bounds();
        // In view or not is known once it's laid out where it's drawn.
        if let Event::Window(iced::window::Event::RedrawRequested(_)) = e {
            let shown = bounds.intersects(v);
            if told.shown != Some(shown) {
                told.shown = Some(shown);
                s.publish((self.shown)(shown));
            }
        }
        // Only the part of it in view can have the pointer on it.
        let over = c.position_over(bounds).is_some_and(|at| v.contains(at));
        if told.over != Some(over) {
            told.over = Some(over);
            s.publish((self.over)(over));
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
    fn overlay<'b>(
        &'b mut self,
        t: &'b mut Tree,
        l: Layout<'b>,
        r: &Renderer,
        v: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        self.inner
            .as_widget_mut()
            .overlay(&mut t.children[0], l, r, v, translation)
    }
}
