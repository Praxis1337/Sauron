//! Home's widgets: which ones are shown, in what shape, and where.
//!
//! Home is a grid of equal cells that fills the window. Each widget comes in a
//! few fixed shapes (a 1×1 square, a 2×1 wide card, a 1×2 tall card, a 2×2
//! large panel), and each shape has its own design.
//!
//! Widgets flow in order, left to right and top to bottom, each taking the
//! first spot it fits, so a smaller widget fills any hole a bigger one left:
//! Home never has gaps between widgets (only after the last ones). Moving a
//! widget changes its place in that order. Widgets never overlap and never
//! leave the grid: a change that would push one off the screen is refused,
//! and the caller keeps the last layout that worked.
//!
//! The layout is saved in `settings.ini` as one line, e.g.
//! `logtime:wide:0:0,session:square:2:0,vault:square:0:1`. Widgets missing
//! from the line are hidden; `none` means every widget is hidden.

use std::fmt::Write as _;

/// A widget that can sit on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Widget {
    LogTime,
    Session,
    Vault,
    Share,
    Eyes,
}

impl Widget {
    pub const ALL: [Widget; 5] = [
        Widget::LogTime,
        Widget::Session,
        Widget::Vault,
        Widget::Share,
        Widget::Eyes,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Widget::LogTime => "logtime",
            Widget::Session => "session",
            Widget::Vault => "vault",
            Widget::Share => "share",
            Widget::Eyes => "eyes",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.id() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Widget::LogTime => "Log time",
            Widget::Session => "Session",
            Widget::Vault => "Vault",
            Widget::Share => "Share",
            Widget::Eyes => "Eyes Comfort",
        }
    }

    /// The shapes this widget comes in, smallest first. Every widget has
    /// all four, each with its own design.
    pub fn shapes(self) -> &'static [Shape] {
        &[Shape::Square, Shape::Wide, Shape::Tall, Shape::Large]
    }

    pub fn allows(self, shape: Shape) -> bool {
        self.shapes().contains(&shape)
    }
}

/// A widget's shape, in grid cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    Square,
    Wide,
    Tall,
    Large,
}

impl Shape {
    /// Columns and rows it covers.
    pub fn size(self) -> (u8, u8) {
        match self {
            Shape::Square => (1, 1),
            Shape::Wide => (2, 1),
            Shape::Tall => (1, 2),
            Shape::Large => (2, 2),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Shape::Square => "Square",
            Shape::Wide => "Wide",
            Shape::Tall => "Tall",
            Shape::Large => "Large",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Shape::Square => "square",
            Shape::Wide => "wide",
            Shape::Tall => "tall",
            Shape::Large => "large",
        }
    }

    fn from_id(s: &str) -> Option<Self> {
        [Shape::Square, Shape::Wide, Shape::Tall, Shape::Large]
            .into_iter()
            .find(|x| x.id() == s)
    }
}

/// One widget on the grid: its top-left cell and its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub widget: Widget,
    pub shape: Shape,
    pub col: u8,
    pub row: u8,
}

impl Placed {
    pub fn cols(&self) -> u8 {
        self.shape.size().0
    }
    pub fn rows(&self) -> u8 {
        self.shape.size().1
    }
}

/// The widgets on Home. Widgets not listed are hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub items: Vec<Placed>,
}

impl Default for Layout {
    /// The three-column Home: see [`Layout::default_for`].
    fn default() -> Self {
        Self::default_for(3)
    }
}

impl Layout {
    /// Home before anyone customizes it, for a grid this wide: Log time
    /// across the top, the three tools under it, Eyes beside Log time. With
    /// four columns or more, Eyes and Session get wide.
    pub fn default_for(cols: u8) -> Self {
        let p = |widget, shape| Placed {
            widget,
            shape,
            col: 0,
            row: 0,
        };
        let wide = cols >= 4;
        let items = vec![
            p(Widget::LogTime, Shape::Wide),
            p(Widget::Eyes, if wide { Shape::Wide } else { Shape::Square }),
            p(Widget::Vault, Shape::Square),
            p(Widget::Share, Shape::Square),
            p(
                Widget::Session,
                if wide { Shape::Wide } else { Shape::Square },
            ),
        ];
        let l = Self { items };
        l.pack(cols.max(1), 31).unwrap_or(l)
    }

    pub fn get(&self, w: Widget) -> Option<&Placed> {
        self.items.iter().find(|p| p.widget == w)
    }

    pub fn shows(&self, w: Widget) -> bool {
        self.get(w).is_some()
    }

    /// Widgets that aren't on Home, in their usual order.
    pub fn hidden(&self) -> Vec<Widget> {
        Widget::ALL
            .into_iter()
            .filter(|w| !self.shows(*w))
            .collect()
    }

    fn index(&self, w: Widget) -> Option<usize> {
        self.items.iter().position(|p| p.widget == w)
    }

    /// Places the widgets, in order, on a `cols` × `rows` grid: each takes
    /// the first free spot it fits (top to bottom, left to right), so later,
    /// smaller widgets fill the holes bigger ones leave. `None` when one
    /// can't fit inside the grid: nothing may leave the screen.
    pub fn pack(&self, cols: u8, rows: u8) -> Option<Layout> {
        let (cols, rows) = (cols as usize, rows as usize);
        let mut grid = vec![false; cols * rows];
        let mut out = Vec::with_capacity(self.items.len());
        for p in &self.items {
            let (w, h) = (p.cols() as usize, p.rows() as usize);
            let fits = |grid: &[bool], c: usize, r: usize| {
                c + w <= cols
                    && r + h <= rows
                    && (r..r + h).all(|y| (c..c + w).all(|x| !grid[y * cols + x]))
            };
            let (c, r) = (0..rows)
                .flat_map(|r| (0..cols).map(move |c| (c, r)))
                .find(|&(c, r)| fits(&grid, c, r))?;
            for y in r..r + h {
                for x in c..c + w {
                    grid[y * cols + x] = true;
                }
            }
            out.push(Placed {
                widget: p.widget,
                shape: p.shape,
                col: c as u8,
                row: r as u8,
            });
        }
        Some(Layout { items: out })
    }

    /// How many cells each widget covers on screen, `(widget, cols, rows)`.
    ///
    /// Packing can still leave a gap no widget fits (a single cell beside a
    /// wide widget, or a fifth column when every widget left is two wide).
    /// A gap is an empty cell with a widget to its right in the same row or
    /// below it in the same column, or a column nothing uses at all. The
    /// widget on its left grows into it, else the one above. Open space
    /// after the widgets (to the right of the last ones, under the bottom
    /// ones) stays open: nothing stretches into it.
    pub fn spans(&self, cols: u8, rows: u8) -> Vec<(Widget, u8, u8)> {
        let (cw, rh) = (cols as usize, rows as usize);
        let mut spans: Vec<(u8, u8)> = self.items.iter().map(|p| p.shape.size()).collect();
        let mut owner: Vec<Option<usize>> = vec![None; cw * rh];
        let at = |c: usize, r: usize| r * cw + c;
        for (i, p) in self.items.iter().enumerate() {
            for y in p.row as usize..(p.row as usize + p.rows() as usize).min(rh) {
                for x in p.col as usize..(p.col as usize + p.cols() as usize).min(cw) {
                    owner[at(x, y)] = Some(i);
                }
            }
        }
        let Some(last_row) = (0..rh)
            .rev()
            .find(|&r| (0..cw).any(|c| owner[at(c, r)].is_some()))
        else {
            return Vec::new();
        };
        // Columns no widget uses at all, before anything grows.
        let unused: Vec<bool> = (0..cw)
            .map(|c| (0..=last_row).all(|r| owner[at(c, r)].is_none()))
            .collect();
        loop {
            // A gap between widgets: something to its right or below it.
            let between = |owner: &[Option<usize>], c: usize, r: usize| {
                owner[at(c, r)].is_none()
                    && ((c + 1..cw).any(|x| owner[at(x, r)].is_some())
                        || (r + 1..=last_row).any(|y| owner[at(c, y)].is_some()))
            };
            // A cell of a column nothing used: only the widget on its left
            // may take it (nothing grows down into the open space).
            let is_gap = |owner: &[Option<usize>], c: usize, r: usize| {
                between(owner, c, r) || (unused[c] && owner[at(c, r)].is_none())
            };
            let mut grew = false;
            'cells: for r in 0..=last_row {
                for c in 0..cw {
                    if !is_gap(&owner, c, r) {
                        continue;
                    }
                    // The widget on the left grows right, when the column
                    // beside it is free for all its rows.
                    if c > 0 {
                        if let Some(i) = owner[at(c - 1, r)] {
                            let p = &self.items[i];
                            let (w, h) = spans[i];
                            let ys = p.row as usize..(p.row as usize + h as usize).min(rh);
                            if p.col as usize + w as usize == c
                                && ys.clone().all(|y| owner[at(c, y)].is_none())
                            {
                                for y in ys {
                                    owner[at(c, y)] = Some(i);
                                }
                                spans[i].0 += 1;
                                grew = true;
                                break 'cells;
                            }
                        }
                    }
                    // Else the widget above grows down, when every cell under
                    // it is a gap between widgets.
                    if r > 0 && between(&owner, c, r) {
                        if let Some(i) = owner[at(c, r - 1)] {
                            let p = &self.items[i];
                            let (w, h) = spans[i];
                            let xs = p.col as usize..(p.col as usize + w as usize).min(cw);
                            if p.row as usize + h as usize == r
                                && xs.clone().all(|x| between(&owner, x, r))
                            {
                                for x in xs {
                                    owner[at(x, r)] = Some(i);
                                }
                                spans[i].1 += 1;
                                grew = true;
                                break 'cells;
                            }
                        }
                    }
                }
            }
            if !grew {
                break;
            }
        }
        self.items
            .iter()
            .zip(spans)
            .map(|(p, (w, h))| (p.widget, w, h))
            .collect()
    }

    /// The cells one widget covers on screen (see [`Layout::spans`]).
    pub fn span_of(&self, w: Widget, cols: u8, rows: u8) -> (u8, u8) {
        self.spans(cols, rows)
            .into_iter()
            .find(|(x, ..)| *x == w)
            .map(|(_, c, r)| (c, r))
            .unwrap_or((1, 1))
    }

    /// The layout as shown on a grid of this size. When the window is too
    /// small for it, the biggest widgets take smaller shapes until it fits;
    /// the saved layout itself doesn't change, so it comes back when the
    /// window grows. As a last resort, widgets drop off the end.
    pub fn fit(&self, cols: u8, rows: u8) -> Layout {
        if let Some(l) = self.pack(cols, rows) {
            return l;
        }
        let mut work = self.clone();
        loop {
            // Shrink the biggest widget (the last one first) one step.
            let pick = work
                .items
                .iter()
                .enumerate()
                .filter(|(_, p)| p.shape != Shape::Square)
                .max_by_key(|(i, p)| (p.cols() * p.rows(), *i))
                .map(|(i, _)| i);
            let Some(i) = pick else { break };
            let p = &mut work.items[i];
            p.shape = smaller(p.widget, p.shape);
            if let Some(l) = work.pack(cols, rows) {
                return l;
            }
        }
        while !work.items.is_empty() {
            work.items.pop();
            if let Some(l) = work.pack(cols, rows) {
                return l;
            }
        }
        Layout { items: Vec::new() }
    }

    /// The layout with `w` moved in the order so it lands as close as it can
    /// to the cell (`col`, `row`); the others flow around it. `None` when no
    /// order fits the grid.
    pub fn moved(&self, w: Widget, col: u8, row: u8, cols: u8, rows: u8) -> Option<Layout> {
        let from = self.index(w)?;
        let mut rest = self.clone();
        let item = rest.items.remove(from);
        let mut best: Option<(u32, usize, Layout)> = None;
        for at in 0..=rest.items.len() {
            let mut l = rest.clone();
            l.items.insert(at, item);
            let Some(l) = l.pack(cols, rows) else {
                continue;
            };
            let p = l.get(w)?;
            let d = (p.col.abs_diff(col) as u32).pow(2) + (p.row.abs_diff(row) as u32).pow(2);
            // Ties keep it where it was.
            let rank = (d, at.abs_diff(from));
            if best.as_ref().is_none_or(|(bd, ba, _)| rank < (*bd, *ba)) {
                best = Some((rank.0, rank.1, l));
            }
        }
        best.map(|(_, _, l)| l)
    }

    /// The layout with `w` given `shape`, the others flowing around it.
    pub fn reshaped(&self, w: Widget, shape: Shape, cols: u8, rows: u8) -> Option<Layout> {
        if !w.allows(shape) {
            return None;
        }
        let mut l = self.clone();
        l.items.get_mut(self.index(w)?)?.shape = shape;
        l.pack(cols, rows)
    }

    /// The layout with a hidden widget brought back at the end, in its
    /// smallest shape that fits. `None` when there's no room.
    pub fn with_added(&self, w: Widget, cols: u8, rows: u8) -> Option<Layout> {
        if self.shows(w) {
            return self.pack(cols, rows);
        }
        w.shapes().iter().find_map(|&shape| {
            let mut l = self.clone();
            l.items.push(Placed {
                widget: w,
                shape,
                col: 0,
                row: 0,
            });
            l.pack(cols, rows)
        })
    }

    /// The layout without `w`; the others close the gap.
    pub fn without(&self, w: Widget, cols: u8, rows: u8) -> Layout {
        let l = Layout {
            items: self
                .items
                .iter()
                .copied()
                .filter(|p| p.widget != w)
                .collect(),
        };
        l.pack(cols, rows).unwrap_or(l)
    }

    /// The `settings.ini` value.
    pub fn to_ini(&self) -> String {
        if self.items.is_empty() {
            return "none".into();
        }
        let mut s = String::new();
        for (i, p) in self.items.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            let _ = write!(s, "{}:{}:{}:{}", p.widget.id(), p.shape.id(), p.col, p.row);
        }
        s
    }

    /// Reads the `settings.ini` value. Unknown widgets, shapes a widget
    /// doesn't come in, and repeats are skipped; an unreadable value gives
    /// `None` (the caller uses the default).
    pub fn from_ini(s: &str) -> Option<Layout> {
        let s = s.trim();
        if s == "none" {
            return Some(Layout { items: Vec::new() });
        }
        let mut items: Vec<Placed> = Vec::new();
        for part in s.split(',') {
            let mut f = part.trim().split(':');
            let (Some(w), Some(shape), Some(c), Some(r), None) =
                (f.next(), f.next(), f.next(), f.next(), f.next())
            else {
                continue;
            };
            let (Some(widget), Some(shape), Ok(col), Ok(row)) = (
                Widget::from_id(w),
                Shape::from_id(shape),
                c.parse::<u8>(),
                r.parse::<u8>(),
            ) else {
                continue;
            };
            if !widget.allows(shape) || items.iter().any(|p| p.widget == widget) {
                continue;
            }
            items.push(Placed {
                widget,
                shape,
                col: col.min(31),
                row: row.min(31),
            });
        }
        if items.is_empty() {
            None
        } else {
            // The saved cells give the order the widgets flow in.
            items.sort_by_key(|p| (p.row, p.col));
            Some(Layout { items })
        }
    }
}

/// The next smaller shape the widget comes in.
fn smaller(w: Widget, s: Shape) -> Shape {
    let (cw, ch) = s.size();
    w.shapes()
        .iter()
        .copied()
        .filter(|x| {
            let (xw, xh) = x.size();
            xw * xh < cw * ch && xw <= cw && xh <= ch
        })
        .max_by_key(|x| {
            let (xw, xh) = x.size();
            // Prefer keeping the width (a wide card stays a row).
            (xw * xh, xw)
        })
        .unwrap_or(Shape::Square)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(l: &Layout) -> bool {
        for (i, a) in l.items.iter().enumerate() {
            for b in &l.items[i + 1..] {
                let x = a.col < b.col + b.cols() && b.col < a.col + a.cols();
                let y = a.row < b.row + b.rows() && b.row < a.row + a.rows();
                if x && y {
                    return true;
                }
            }
        }
        false
    }

    fn inside(l: &Layout, cols: u8, rows: u8) -> bool {
        l.items
            .iter()
            .all(|p| p.col + p.cols() <= cols && p.row + p.rows() <= rows)
    }

    /// No empty cell comes before the last widget's cell.
    fn no_holes(l: &Layout, cols: u8, rows: u8) -> bool {
        let mut used = vec![false; cols as usize * rows as usize];
        for p in &l.items {
            for y in p.row..p.row + p.rows() {
                for x in p.col..p.col + p.cols() {
                    used[y as usize * cols as usize + x as usize] = true;
                }
            }
        }
        let last = used.iter().rposition(|u| *u).unwrap_or(0);
        used[..last].iter().all(|u| *u)
    }

    #[test]
    fn default_fills_three_by_two() {
        let l = Layout::default().pack(3, 2).unwrap();
        assert_eq!(l.items.len(), 5);
        assert!(!overlaps(&l) && inside(&l, 3, 2) && no_holes(&l, 3, 2));
        assert_eq!(l, Layout::default().fit(3, 2));
        let lt = l.get(Widget::LogTime).unwrap();
        assert_eq!((lt.col, lt.row, lt.shape), (0, 0, Shape::Wide));
    }

    #[test]
    fn wider_default_fills_four_columns() {
        let l = Layout::default_for(4);
        assert!(no_holes(&l, 4, 2) && inside(&l, 4, 2));
        let cells: u8 = l.items.iter().map(|p| p.cols() * p.rows()).sum();
        assert_eq!(cells, 8);
    }

    #[test]
    fn smaller_widgets_fill_the_holes() {
        // A wide widget that doesn't fit at the end of a row leaves a hole;
        // the square after it fills it.
        let l =
            Layout::from_ini("vault:square:0:0,share:square:1:0,logtime:wide:2:0,eyes:square:0:1")
                .unwrap()
                .pack(3, 3)
                .unwrap();
        let e = l.get(Widget::Eyes).unwrap();
        assert_eq!((e.col, e.row), (2, 0));
        assert!(no_holes(&l, 3, 3));
    }

    #[test]
    fn a_column_nothing_fits_is_filled_by_growing() {
        // Five columns and only wide widgets: column 4 can't be used, so
        // the widgets beside it grow into it.
        let l = Layout::from_ini(
            "share:wide:0:0,logtime:wide:2:0,session:wide:0:1,eyes:large:2:1,vault:large:0:2",
        )
        .unwrap()
        .pack(5, 4)
        .unwrap();
        let spans = l.spans(5, 4);
        let mut used = [[false; 5]; 4];
        for (w, c, r) in &spans {
            let p = l.get(*w).unwrap();
            for y in p.row..p.row + r {
                for x in p.col..p.col + c {
                    assert!(!used[y as usize][x as usize], "overlap");
                    used[y as usize][x as usize] = true;
                }
            }
        }
        // Every cell up to the last widget is covered.
        let flat: Vec<bool> = used.iter().flatten().copied().collect();
        let last = flat.iter().rposition(|u| *u).unwrap();
        assert!(flat[..last].iter().all(|u| *u));
        // A tall widget at the end of a row never stretches into the open
        // space beside it; the hole under its tall neighbour is filled.
        let l = Layout::from_ini(
            "eyes:tall:0:0,share:wide:1:0,logtime:square:3:0,session:wide:4:0,vault:tall:1:1",
        )
        .unwrap()
        .pack(6, 4)
        .unwrap();
        assert_eq!(l.get(Widget::Vault).map(|p| (p.col, p.row)), Some((1, 1)));
        assert_eq!(l.span_of(Widget::Vault, 6, 4), (1, 2));
        assert_eq!(l.span_of(Widget::Eyes, 6, 4), (1, 3));
        // A layout without holes doesn't grow.
        let d = Layout::default().pack(3, 2).unwrap();
        assert!(d
            .spans(3, 2)
            .iter()
            .all(|(w, c, r)| (*c, *r) == d.get(*w).unwrap().shape.size()));
    }

    #[test]
    fn ini_round_trip_and_bad_values() {
        let l = Layout::default();
        assert_eq!(Layout::from_ini(&l.to_ini()), Some(l));
        assert_eq!(Layout::from_ini("none"), Some(Layout { items: vec![] }));
        assert_eq!(Layout::from_ini("garbage"), None);
        // Unknown shapes and repeats are skipped.
        let l = Layout::from_ini("vault:huge:0:0,eyes:square:1:0,eyes:wide:0:1").unwrap();
        assert_eq!(l.items.len(), 1);
        assert_eq!(l.items[0].widget, Widget::Eyes);
    }

    #[test]
    fn moving_changes_the_order_and_leaves_no_gap() {
        let l = Layout::default().pack(3, 3).unwrap();
        // Session to the top-left corner: it goes first, the others flow on.
        let r = l.moved(Widget::Session, 0, 0, 3, 3).unwrap();
        assert_eq!(r.items[0].widget, Widget::Session);
        let s = r.get(Widget::Session).unwrap();
        assert_eq!((s.col, s.row), (0, 0));
        assert!(!overlaps(&r) && inside(&r, 3, 3) && no_holes(&r, 3, 3));
        // Log time to the end.
        let r = l.moved(Widget::LogTime, 1, 2, 3, 3).unwrap();
        assert_eq!(r.items.last().unwrap().widget, Widget::LogTime);
        assert!(no_holes(&r, 3, 3));
    }

    #[test]
    fn refuses_what_would_leave_the_screen() {
        let l = Layout::default();
        // Large Log time on a full 3×2 grid: no room for everyone.
        assert!(l.reshaped(Widget::LogTime, Shape::Large, 3, 2).is_none());
        // Fits with a third row.
        assert!(l.reshaped(Widget::LogTime, Shape::Large, 3, 3).is_some());
    }

    #[test]
    fn hiding_closes_the_gap() {
        let l = Layout::default().pack(3, 2).unwrap();
        let r = l.without(Widget::Vault, 3, 2);
        assert!(no_holes(&r, 3, 2));
        let s = r.get(Widget::Share).unwrap();
        assert_eq!((s.col, s.row), (0, 1));
    }

    #[test]
    fn small_window_shrinks_for_now() {
        let mut l = Layout::default();
        l.items[0].shape = Shape::Large;
        let shown = l.fit(3, 2);
        assert!(!overlaps(&shown) && inside(&shown, 3, 2));
        assert_eq!(shown.items.len(), 5);
        // The saved layout is untouched.
        assert_eq!(l.items[0].shape, Shape::Large);
        // Too small for everything: some drop off rather than overflow.
        let tiny = l.fit(2, 2);
        assert!(tiny.items.len() <= 4 && inside(&tiny, 2, 2) && !overlaps(&tiny));
    }

    #[test]
    fn add_back_only_into_free_room() {
        let l = Layout::default().without(Widget::Eyes, 3, 2);
        let back = l.with_added(Widget::Eyes, 3, 2).unwrap();
        assert_eq!(back.get(Widget::Eyes).unwrap().shape, Shape::Square);
        // A full 2×2: Log time across the top, Vault and Share under it.
        let full = Layout::from_ini("logtime:wide:0:0,vault:square:0:1,share:square:1:1").unwrap();
        assert!(full.with_added(Widget::Eyes, 2, 2).is_none());
        assert!(full.with_added(Widget::Eyes, 3, 2).is_some());
    }
}
