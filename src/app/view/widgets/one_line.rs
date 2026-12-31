//! Text that stays on one line and ends in "…" when it doesn't fit.

use super::super::El;
use crate::app::Msg;
use iced::{
    advanced::{
        layout::{Limits, Node},
        renderer,
        text::{self, paragraph::Plain, Renderer as _},
        widget::{tree, Operation, Tree},
        Layout, Widget,
    },
    alignment, mouse, Color, Font, Length, Pixels, Rectangle, Renderer, Size, Theme,
};

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// `content` on one line as wide as there's room for. What doesn't fit gives
/// way to "…", so a word is never cut in the middle of a letter.
pub(in crate::app::view) fn one_line<'a>(
    content: impl ToString,
    size: f32,
    color: Color,
    font: Option<Font>,
) -> El<'a> {
    El::new(OneLine {
        content: content.to_string(),
        size,
        color,
        font,
        fills: true,
    })
}

/// The same, but what's after it in a row follows the last word.
pub(in crate::app::view) fn one_line_then<'a>(
    content: impl ToString,
    size: f32,
    color: Color,
) -> El<'a> {
    El::new(OneLine {
        content: content.to_string(),
        size,
        color,
        font: None,
        fills: false,
    })
}

struct OneLine {
    content: String,
    size: f32,
    color: Color,
    font: Option<Font>,
    /// It takes all the width there is, whatever it says.
    fills: bool,
}

/// What's drawn, and what it was worked out for.
#[derive(Default)]
struct State {
    shown: Plain<Paragraph>,
    asked: Option<(String, f32, Font, f32)>,
}

impl OneLine {
    fn laid(&self, content: String, font: Font) -> Plain<Paragraph> {
        Plain::new(text::Text {
            content,
            bounds: Size::INFINITE,
            size: Pixels(self.size),
            line_height: text::LineHeight::default(),
            font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::None,
        })
    }

    /// The most of the text that fits in `width`, with its "…".
    fn cut(&self, font: Font, width: f32) -> Plain<Paragraph> {
        let whole = self.laid(self.content.clone(), font);
        if whole.min_width() <= width {
            return whole;
        }
        let ends: Vec<usize> = self.content.char_indices().map(|(at, _)| at).collect();
        let upto = |n: usize| {
            let kept = self.content[..ends[n]].trim_end();
            self.laid(format!("{kept}…"), font)
        };
        // `fits` letters do (none at worst); `over` don't.
        let (mut fits, mut over) = (0, ends.len());
        let mut best = upto(0);
        while over - fits > 1 {
            let middle = fits + (over - fits) / 2;
            let tried = upto(middle);
            if tried.min_width() <= width {
                (fits, best) = (middle, tried);
            } else {
                over = middle;
            }
        }
        best
    }
}

impl Widget<Msg, Theme, Renderer> for OneLine {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        let font = self.font.unwrap_or_else(|| renderer.default_font());
        let width = limits.max().width;
        let same = state.asked.as_ref().is_some_and(|(content, size, f, w)| {
            *content == self.content && (*size, *f, *w) == (self.size, font, width)
        });
        if !same {
            state.shown = self.cut(font, width);
            state.asked = Some((self.content.clone(), self.size, font, width));
        }
        let text = state.shown.min_bounds();
        if !self.fills {
            return Node::new(Size::new(text.width.min(width), text.height));
        }
        Node::new(limits.resolve(Length::Fill, Length::Shrink, text))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else {
            return;
        };
        let shown = tree.state.downcast_ref::<State>().shown.raw();
        renderer.fill_paragraph(shown, bounds.position(), self.color, seen);
    }

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(None, layout.bounds(), &self.content);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_fit_ends_in_dots_and_never_overflows() {
        let line = |content: &str| OneLine {
            content: content.into(),
            size: 14.,
            color: Color::BLACK,
            font: None,
            fills: true,
        };
        let text = line("Try Focus: attach the timer to a task");
        let whole = text.laid(text.content.clone(), Font::default()).min_width();
        for width in [0.5, 0.2, 0.9].map(|part| whole * part) {
            let cut = text.cut(Font::default(), width);
            assert!(cut.min_width() <= width, "{} > {width}", cut.min_width());
            assert!(cut.min_width() > width * 0.7, "it uses the room it has");
        }
        // It fits: nothing is taken away.
        assert_eq!(text.cut(Font::default(), whole).min_width(), whole);
        // Letters of several bytes, and nothing at all.
        line("éàç 日本語 テスト").cut(Font::default(), 30.);
        line("").cut(Font::default(), 0.);
    }
}
