//! The code a phone scans, drawn crisply on the canvas: dark on a white tile
//! that keeps the quiet border scanners need.
use super::Msg;
use crate::theme::alpha;
use iced::{
    mouse,
    widget::canvas::{self, Frame, Geometry, Path},
    Color, Point, Rectangle, Renderer, Size, Theme,
};

pub struct Qr {
    pub width: usize,
    pub modules: Vec<bool>,
    /// How much of it is there.
    pub level: f32,
}

impl canvas::Program<Msg> for Qr {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let tile = Path::rounded_rectangle(Point::ORIGIN, Size::new(side, side), 18.into());
        frame.fill(&tile, alpha(Color::WHITE, self.level));
        // Four squares of white around. Each edge is on a whole pixel, and
        // shared by the squares beside it, so nothing between them shows.
        let cell = side / (self.width + 8) as f32;
        let edge = |i: usize| ((i + 4) as f32 * cell).round();
        let dark = Path::new(|b| {
            for (i, _) in self.modules.iter().enumerate().filter(|(_, on)| **on) {
                let (x, y) = (i % self.width, i / self.width);
                let at = Point::new(edge(x), edge(y));
                b.rectangle(at, Size::new(edge(x + 1) - at.x, edge(y + 1) - at.y));
            }
        });
        frame.fill(&dark, alpha(Color::BLACK, self.level));
        vec![frame.into_geometry()]
    }
}
