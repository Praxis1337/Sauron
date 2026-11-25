use iced::{
    advanced::{
        layout, mouse, renderer,
        widget::{Operation, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    Element, Event, Length, Rectangle, Renderer, Size, Theme,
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
        // Its own layer, so it's drawn after everything in the base,
        // including the window background's shader.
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
