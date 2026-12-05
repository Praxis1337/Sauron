//! Home's widget grid: its size on screen, and what a press or drag is doing.
//!
//! The layout itself (which widgets, their shapes and cells) lives in
//! [`sauron::home_layout`] and is saved with the settings. This is the
//! on-screen side: the grid that fits the window, Customize, and the widget
//! being held, moved or resized.

use iced::{Point, Rectangle};
use sauron::home_layout::{Layout, Widget};
use std::{collections::HashMap, time::Instant};

/// Space between widgets.
pub const GAP: f32 = 14.;
/// A cell is never narrower than this: wider windows get more columns.
pub const MIN_CELL: f32 = 180.;
/// Hold this long (outside Customize) to pick a widget up.
pub const LONG_PRESS: f32 = 0.45;
/// How far a press may wander before it's a drag rather than a click.
pub const SLOP: f32 = 7.;
/// How long widgets take to slide to a new place.
pub const SLIDE: f32 = 0.26;

/// Which edge of a widget is being pulled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Right,
    Bottom,
    Corner,
}

impl Edge {
    pub fn x(self) -> bool {
        self != Edge::Bottom
    }
    pub fn y(self) -> bool {
        self != Edge::Right
    }
}

/// The grid as it fits the window right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geo {
    pub cols: u8,
    pub rows: u8,
    pub cell_w: f32,
    pub cell_h: f32,
    pub width: f32,
    pub height: f32,
}

impl Geo {
    pub fn new(width: f32, height: f32) -> Self {
        let width = width.max(MIN_CELL);
        let cols = (((width + GAP) / (MIN_CELL + GAP)).floor() as u8).clamp(1, 12);
        let cell_w = (width - GAP * (cols as f32 - 1.)) / cols as f32;
        // Rows of about 130 px, stretched a little to use the height.
        let rows = (((height + GAP) / (130. + GAP)).floor() as u8).clamp(1, 8);
        let cell_h = ((height + GAP) / rows as f32 - GAP).clamp(110., 180.);
        Self {
            cols,
            rows,
            cell_w,
            cell_h,
            width,
            height: rows as f32 * (cell_h + GAP) - GAP,
        }
    }

    pub fn step_x(&self) -> f32 {
        self.cell_w + GAP
    }
    pub fn step_y(&self) -> f32 {
        self.cell_h + GAP
    }
    pub fn span_w(&self, cols: u8) -> f32 {
        cols as f32 * self.cell_w + (cols as f32 - 1.) * GAP
    }
    pub fn span_h(&self, rows: u8) -> f32 {
        rows as f32 * self.cell_h + (rows as f32 - 1.) * GAP
    }

    pub fn rect(&self, col: u8, row: u8, cols: u8, rows: u8) -> Rectangle {
        Rectangle {
            x: col as f32 * self.step_x(),
            y: row as f32 * self.step_y(),
            width: self.span_w(cols),
            height: self.span_h(rows),
        }
    }
}

/// A press on a widget that hasn't become a drag yet.
#[derive(Debug, Clone)]
pub struct Press {
    pub widget: Widget,
    /// `None`: the body (move, or a click). `Some`: an edge (resize).
    pub edge: Option<Edge>,
    pub at: Instant,
    /// Where the cursor was at the first move after the press.
    pub origin: Option<Point>,
    pub last: Option<Point>,
}

/// A widget being moved or resized.
#[derive(Debug, Clone)]
pub enum Drag {
    Move {
        widget: Widget,
        /// The layout when the drag began: others go back to these spots
        /// when the moving widget passes on.
        start: Layout,
        /// Where everything would land right now.
        live: Layout,
        /// The widget's top-left when it was picked up, and now (pixels).
        from: Point,
        at: Point,
        /// It is pressed against the edge of the screen.
        edge: bool,
        /// The others can't make room under it: it lands at the last spot
        /// that worked.
        blocked: bool,
    },
    Resize {
        widget: Widget,
        edge: Edge,
        start: Layout,
        live: Layout,
        /// The outline following the cursor (pixels), from the widget's
        /// top-left, which stays put.
        ghost_w: f32,
        ghost_h: f32,
        /// The outline reached the most this widget can take here.
        stopped: bool,
        why: String,
    },
}

impl Drag {
    pub fn widget(&self) -> Widget {
        match self {
            Drag::Move { widget, .. } | Drag::Resize { widget, .. } => *widget,
        }
    }
    pub fn live(&self) -> &Layout {
        match self {
            Drag::Move { live, .. } | Drag::Resize { live, .. } => live,
        }
    }
}

/// Home's on-screen state.
#[derive(Debug, Default)]
pub struct HomeUi {
    pub editing: bool,
    pub edit_changed: Option<Instant>,
    pub hover: Option<Widget>,
    pub press: Option<Press>,
    pub drag: Option<Drag>,
    /// Widgets sliding to a new place: where each started and when.
    pub slides: HashMap<Widget, (Rectangle, Instant)>,
    /// A short note on one widget ("No room for Large here").
    pub note: Option<(Widget, String, Instant)>,
    pub saved_at: Option<Instant>,
    /// The layout changed since Customize was turned on.
    pub dirty: bool,
    /// Where the cursor last was over Home, while customizing: a press
    /// starts from there.
    pub cursor: Option<iced::Point>,
}

pub fn lerp_rect(a: Rectangle, b: Rectangle, t: f32) -> Rectangle {
    let l = |x: f32, y: f32| x + (y - x) * t;
    Rectangle {
        x: l(a.x, b.x),
        y: l(a.y, b.y),
        width: l(a.width, b.width),
        height: l(a.height, b.height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_fits_the_window() {
        // The default window: three columns, three rows.
        let g = Geo::new(659., 433.);
        assert_eq!((g.cols, g.rows), (3, 3));
        assert!(g.height <= 433.5);
        assert!(g.span_w(g.cols) <= 659.5);
        // A wide screen gets more columns, never wider cells than two.
        let g = Geo::new(1640., 800.);
        assert!(g.cols >= 7);
        assert!(g.cell_w < 2. * MIN_CELL);
        // The smallest window still has two rows.
        assert!(Geo::new(560., 340.).rows >= 2);
    }
}
