//! The whole window's content, put to sleep while the window is hidden.
//!
//! iced builds, lays out and draws every window after each batch of
//! messages, hidden or not, and Sauron gets a few each second in the
//! background (the clock tick, vault readings, network events). While the
//! window is hidden, `Dormant` stands in for the page: it lays out to
//! nothing, draws nothing and hears nothing. It also leaves the page's
//! widget state alone (scroll positions, the text field with the cursor,
//! its selection), so the page comes back exactly as it was when the window
//! shows again. A plain empty widget in its place would drop all of that.

use iced::{
    advanced::{
        layout, mouse, overlay, renderer,
        widget::{tree, Operation, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
};

/// The page, or `None` while the window is hidden.
pub(in crate::app) struct Dormant<'a, M> {
    page: Option<Element<'a, M>>,
}

/// Its own state tag, so the window's root is always this widget and its
/// kept state is never mistaken for another widget's.
struct Marker;

impl<'a, M> Dormant<'a, M> {
    pub(in crate::app) fn new(page: Option<Element<'a, M>>) -> Self {
        Self { page }
    }
}

impl<'a, M: 'a> From<Dormant<'a, M>> for Element<'a, M> {
    fn from(d: Dormant<'a, M>) -> Self {
        Element::new(d)
    }
}

impl<M> Widget<M, Theme, Renderer> for Dormant<'_, M> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Marker>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Marker)
    }
    fn children(&self) -> Vec<Tree> {
        self.page.iter().map(Tree::new).collect()
    }
    fn diff(&self, t: &mut Tree) {
        // Asleep: the page's state stays exactly as it was.
        if let Some(page) = &self.page {
            t.diff_children(std::slice::from_ref(page));
        }
    }
    fn layout(&mut self, t: &mut Tree, r: &Renderer, l: &layout::Limits) -> layout::Node {
        match (&mut self.page, t.children.first_mut()) {
            (Some(page), Some(kid)) => {
                let node = page.as_widget_mut().layout(kid, r, l);
                layout::Node::with_children(node.size(), vec![node])
            }
            _ => layout::Node::new(Size::ZERO),
        }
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
        if let (Some(page), Some(kid), Some(at)) =
            (&self.page, t.children.first(), l.children().next())
        {
            page.as_widget().draw(kid, r, th, s, at, c, v);
        }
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
        if let (Some(page), Some(kid), Some(at)) =
            (&mut self.page, t.children.first_mut(), l.children().next())
        {
            page.as_widget_mut().update(kid, e, at, c, r, b, s, v);
        }
    }
    fn operate(&mut self, t: &mut Tree, l: Layout, r: &Renderer, o: &mut dyn Operation) {
        if let (Some(page), Some(kid), Some(at)) =
            (&mut self.page, t.children.first_mut(), l.children().next())
        {
            page.as_widget_mut().operate(kid, at, r, o);
        }
    }
    fn mouse_interaction(
        &self,
        t: &Tree,
        l: Layout,
        c: mouse::Cursor,
        v: &Rectangle,
        r: &Renderer,
    ) -> mouse::Interaction {
        match (&self.page, t.children.first(), l.children().next()) {
            (Some(page), Some(kid), Some(at)) => {
                page.as_widget().mouse_interaction(kid, at, c, v, r)
            }
            _ => mouse::Interaction::None,
        }
    }
    fn overlay<'b>(
        &'b mut self,
        t: &'b mut Tree,
        l: Layout<'b>,
        r: &Renderer,
        v: &Rectangle,
        tr: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        match (&mut self.page, t.children.first_mut(), l.children().next()) {
            (Some(page), Some(kid), Some(at)) => page.as_widget_mut().overlay(kid, at, r, v, tr),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type El = Element<'static, ()>;
    type Field =
        iced::widget::text_input::State<<Renderer as iced::advanced::text::Renderer>::Paragraph>;

    fn shown() -> Dormant<'static, ()> {
        let field: El = iced::widget::text_input("", "draft").into();
        Dormant::new(Some(iced::widget::column![field].into()))
    }

    fn field(t: &mut Tree) -> &mut Field {
        t.children[0].children[0].state.downcast_mut::<Field>()
    }

    #[test]
    fn asleep_keeps_the_pages_widget_state_for_when_it_wakes() {
        let mut t = Tree::new(&shown() as &dyn Widget<(), Theme, Renderer>);
        field(&mut t).focus();
        // Hidden: nothing to lay out or draw, the state left alone.
        t.diff(&Dormant::<()>::new(None) as &dyn Widget<(), Theme, Renderer>);
        assert_eq!(t.tag, tree::Tag::of::<Marker>());
        assert!(field(&mut t).is_focused());
        // Shown again: the same field still has the cursor.
        t.diff(&shown() as &dyn Widget<(), Theme, Renderer>);
        assert!(field(&mut t).is_focused(), "kept across the hide");
        // A plain empty widget in its place loses it.
        let mut fresh = Tree::new(&shown() as &dyn Widget<(), Theme, Renderer>);
        field(&mut fresh).focus();
        let empty: El = iced::widget::Space::new().into();
        fresh.diff(empty.as_widget());
        fresh.diff(&shown() as &dyn Widget<(), Theme, Renderer>);
        assert!(!field(&mut fresh).is_focused());
    }

    #[test]
    fn starting_hidden_builds_the_page_on_first_show() {
        let mut t = Tree::new(&Dormant::<()>::new(None) as &dyn Widget<(), Theme, Renderer>);
        assert!(t.children.is_empty());
        t.diff(&shown() as &dyn Widget<(), Theme, Renderer>);
        assert!(!field(&mut t).is_focused());
    }
}
