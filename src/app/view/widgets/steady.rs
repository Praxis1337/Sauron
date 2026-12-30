//! Words that change without moving what's beside them.

use super::super::El;
use crate::app::Msg;
use iced::{
    advanced::{
        layout::{Limits, Node},
        renderer,
        widget::{Operation, Tree},
        Layout, Widget,
    },
    mouse, Alignment, Length, Rectangle, Renderer, Size, Theme,
};

/// `shown`, in the middle of the room the widest of it and `others` needs.
pub(in crate::app::view) fn steady<'a>(
    shown: impl Into<El<'a>>,
    others: impl IntoIterator<Item = El<'a>>,
) -> El<'a> {
    let mut all = vec![shown.into()];
    all.extend(others);
    El::new(Steady { all })
}

/// The first is what shows. The others are only measured: they're never
/// drawn, nor read out.
struct Steady<'a> {
    all: Vec<El<'a>>,
}

impl Widget<Msg, Theme, Renderer> for Steady<'_> {
    fn children(&self) -> Vec<Tree> {
        self.all.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.all);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let room = limits.loose();
        let mut sizes = self
            .all
            .iter_mut()
            .zip(&mut tree.children)
            .map(|(one, tree)| one.as_widget_mut().layout(tree, renderer, &room));
        let shown = sizes.next().unwrap_or_default();
        let wide = sizes.fold(shown.size().width, |wide, one| wide.max(one.size().width));
        let size = limits.resolve(
            Length::Shrink,
            Length::Shrink,
            Size::new(wide, shown.size().height),
        );
        Node::with_children(
            size,
            vec![shown.align(Alignment::Center, Alignment::Center, size)],
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(at) = layout.children().next() {
            self.all[0].as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                at,
                cursor,
                viewport,
            );
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(at) = layout.children().next() {
            self.all[0]
                .as_widget_mut()
                .operate(&mut tree.children[0], at, renderer, operation);
        }
    }
}
