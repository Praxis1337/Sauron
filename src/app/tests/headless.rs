//! The window laid out and drawn without a screen, by iced's own software
//! renderer: which texts it shows, and its pixels.
//!
//! `app.view()` on its own only builds the widgets. Laying them out and
//! drawing them, as here, is what runs the rest: sizes, text and canvases.

use super::*;
use iced::advanced::{
    layout::{Limits, Node},
    renderer::{Headless, Style},
    widget::{operation::Operation, tree::Tag, Id, Tree},
    Layout, Renderer as _,
};
use iced::{Point, Rectangle, Size};

/// The window size most tests lay out and draw. A page that arranges itself
/// by the window's size reads `app.window_size`: set that too to test it.
pub(super) const WINDOW: Size = Size::new(1000., 700.);

/// iced's headless software (tiny-skia) renderer, as its own tests use.
pub(super) fn headless_renderer() -> iced::Renderer {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(<iced::Renderer as Headless>::new(
            iced::Font::default(),
            iced::Pixels(16.),
            Some("tiny-skia"),
        ))
        .unwrap()
}

/// Lays `view` out in a window of `size`.
pub(super) fn lay_out(
    view: &mut iced::Element<'_, Msg>,
    tree: &mut Tree,
    renderer: &iced::Renderer,
    size: Size,
) -> Node {
    let limits = Limits::new(Size::ZERO, size);
    view.as_widget_mut().layout(tree, renderer, &limits)
}

/// Draws a laid-out `view` on a fresh frame, nothing left from the last one.
pub(super) fn draw(
    view: &iced::Element<'_, Msg>,
    tree: &Tree,
    node: &Node,
    renderer: &mut iced::Renderer,
    size: Size,
) -> Vec<u8> {
    let window = Rectangle::new(Point::ORIGIN, size);
    renderer.reset(window);
    view.as_widget().draw(
        tree,
        renderer,
        &iced::Theme::Dark,
        &Style::default(),
        Layout::new(node),
        iced::mouse::Cursor::Unavailable,
        &window,
    );
    let pixels = Size::new(size.width as u32, size.height as u32);
    renderer.screenshot(pixels, 1., iced::Color::BLACK)
}

/// The window as the software renderer draws it now, in RGBA.
pub(super) fn window_pixels(app: &App, renderer: &mut iced::Renderer, size: Size) -> Vec<u8> {
    let mut view = app.render();
    let mut tree = Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, renderer, size);
    draw(&view, &tree, &node, renderer, size)
}

/// Every text the window shows now, in order, what is scrolled out of sight
/// included.
pub(super) fn window_texts(app: &App, size: Size) -> Vec<String> {
    let places = window_places(app, size).into_iter();
    places.map(|(text, _)| text).collect()
}

/// Every text the window shows now, and where it's laid out.
pub(super) fn window_places(app: &App, size: Size) -> Vec<(String, Rectangle)> {
    struct Texts(Vec<(String, Rectangle)>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
            self.0.push((text.to_owned(), bounds));
        }
    }
    let renderer = headless_renderer();
    let mut view = app.render();
    let mut tree = Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, &renderer, size);
    let mut texts = Texts(Vec::new());
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    texts.0
}

/// What the window sends when the last `name` written in it is clicked.
pub(super) fn click(app: &App, name: &str, size: Size) -> Vec<Msg> {
    use iced::mouse::{Button, Cursor, Event::*};
    let places = window_places(app, size);
    let found = places.iter().rev().find(|(text, _)| text == name);
    let at = found.unwrap_or_else(|| panic!("no {name:?}: {places:?}")).1;
    let renderer = headless_renderer();
    let mut view = app.render();
    let mut tree = Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, &renderer, size);
    let mut said = Vec::new();
    for event in [ButtonPressed(Button::Left), ButtonReleased(Button::Left)] {
        let mut shell = iced::advanced::Shell::new(&mut said);
        view.as_widget_mut().update(
            &mut tree,
            &iced::Event::Mouse(event),
            Layout::new(&node),
            Cursor::Available(at.center()),
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut shell,
            &Rectangle::new(Point::ORIGIN, size),
        );
    }
    said
}

/// A text field's state in the widget tree.
pub(super) type FieldState =
    iced::widget::text_input::State<<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>;

/// The text fields' states in `tree`, in order.
pub(super) fn text_fields(tree: &mut Tree) -> Vec<&mut FieldState> {
    if tree.tag == Tag::of::<FieldState>() {
        return vec![tree.state.downcast_mut::<FieldState>()];
    }
    tree.children.iter_mut().flat_map(text_fields).collect()
}
