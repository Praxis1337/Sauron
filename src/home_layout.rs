//! Home's widgets: which ones are shown, in what shape, and where.
//!
//! Home is a grid of equal cells that fills the window. Each widget comes in a
//! few fixed shapes (a 1×1 square, a 2×1 wide card, a 1×2 tall card, a 2×2
//! large panel), and each shape has its own design.
//!
//! Widgets are free: each stays in the cell you drop it in, and the others
//! move only when it lands on them (to the nearest free spot). Gaps stay
//! where you leave them; [`Layout::tidy`] packs everything, in reading
//! order, with no gaps. Widgets never overlap and never leave the grid: a
//! change that would push one off the screen is refused, and the caller
//! keeps the last layout that worked.
//!
//! The layout is saved in `settings.ini` as one line, e.g.
//! `logtime:wide:0:0,session:square:2:0,vault:square:0:1`. Widgets missing
//! from the line are hidden; `none` means every widget is hidden. Changed in
//! a window too small for it, a second line keeps the layout for larger ones.

use std::fmt::Write as _;

/// A widget that can sit on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Widget {
    LogTime,
    Session,
    Vault,
    Share,
    Eyes,
    Focus,
}

impl Widget {
    pub const ALL: [Widget; 6] = [
        Widget::LogTime,
        Widget::Focus,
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
            Widget::Focus => "focus",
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
            Widget::Focus => "Focus & Flow",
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

/// A request to put one widget in an exact cell (and shape) while the
/// others make room around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub widget: Widget,
    pub shape: Shape,
    pub col: u8,
    pub row: u8,
}

impl Layout {
    /// Home before anyone customizes it, for a grid this wide: Log time
    /// across the top, the three tools under it, Eyes beside Log time, and
    /// Focus & Flow on the next row. With four columns or more, Eyes,
    /// Session and Focus get wide.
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
            p(
                Widget::Eyes,
                if wide { Shape::Large } else { Shape::Square },
            ),
            p(Widget::Vault, Shape::Square),
            p(Widget::Share, Shape::Square),
            p(
                Widget::Focus,
                if wide { Shape::Wide } else { Shape::Square },
            ),
        ];
        let l = Self { items };
        l.tidy(cols.max(1), 31).unwrap_or(l)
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

    /// Places every widget on a `cols` × `rows` grid. The pinned widget goes
    /// exactly where asked; each other widget keeps its cell when it's free,
    /// else takes the nearest free spot. `None` when something can't fit
    /// inside the grid: nothing may leave the screen.
    pub fn resolve(&self, pin: Option<Pin>, cols: u8, rows: u8) -> Option<Layout> {
        let (cw, rh) = (cols as usize, rows as usize);
        let mut grid = vec![false; cw * rh];
        let fits = |grid: &[bool], c: usize, r: usize, w: usize, h: usize| {
            c + w <= cw && r + h <= rh && (r..r + h).all(|y| (c..c + w).all(|x| !grid[y * cw + x]))
        };
        let take = |grid: &mut [bool], c: usize, r: usize, w: usize, h: usize| {
            for y in r..r + h {
                for x in c..c + w {
                    grid[y * cw + x] = true;
                }
            }
        };
        let mut out: Vec<Placed> = Vec::with_capacity(self.items.len() + 1);
        if let Some(pin) = pin {
            let (w, h) = pin.shape.size();
            let (c, r) = (pin.col as usize, pin.row as usize);
            if !pin.widget.allows(pin.shape) || !fits(&grid, c, r, w as usize, h as usize) {
                return None;
            }
            take(&mut grid, c, r, w as usize, h as usize);
            out.push(Placed {
                widget: pin.widget,
                shape: pin.shape,
                col: pin.col,
                row: pin.row,
            });
        }
        // Top to bottom, left to right: the earlier widget keeps its cell.
        let mut rest: Vec<&Placed> = self
            .items
            .iter()
            .filter(|p| pin.is_none_or(|pin| pin.widget != p.widget))
            .collect();
        rest.sort_by_key(|p| (p.row, p.col));
        for p in rest {
            let (w, h) = (p.cols() as usize, p.rows() as usize);
            let (pc, pr) = (p.col as usize, p.row as usize);
            let spot = if fits(&grid, pc, pr, w, h) {
                Some((pc, pr))
            } else {
                let mut best: Option<(usize, usize, usize)> = None;
                for r in 0..rh {
                    for c in 0..cw {
                        if !fits(&grid, c, r, w, h) {
                            continue;
                        }
                        let d = c.abs_diff(pc) + r.abs_diff(pr);
                        if best.is_none_or(|(bd, br, bc)| (d, r, c) < (bd, br, bc)) {
                            best = Some((d, r, c));
                        }
                    }
                }
                best.map(|(_, r, c)| (c, r))
            };
            let (c, r) = spot?;
            take(&mut grid, c, r, w, h);
            out.push(Placed {
                widget: p.widget,
                shape: p.shape,
                col: c as u8,
                row: r as u8,
            });
        }
        out.sort_by_key(|p| (p.row, p.col));
        Some(Layout { items: out })
    }

    /// Packs the widgets in reading order, each in the first free spot it
    /// fits, so smaller ones fill the holes bigger ones leave: no gaps
    /// between widgets. `None` when they can't all fit.
    pub fn tidy(&self, cols: u8, rows: u8) -> Option<Layout> {
        let (cw, rh) = (cols as usize, rows as usize);
        let mut grid = vec![false; cw * rh];
        let mut order: Vec<&Placed> = self.items.iter().collect();
        order.sort_by_key(|p| (p.row, p.col));
        let mut out = Vec::with_capacity(order.len());
        for p in order {
            let (w, h) = (p.cols() as usize, p.rows() as usize);
            let fits = |grid: &[bool], c: usize, r: usize| {
                c + w <= cw
                    && r + h <= rh
                    && (r..r + h).all(|y| (c..c + w).all(|x| !grid[y * cw + x]))
            };
            let (c, r) = (0..rh)
                .flat_map(|r| (0..cw).map(move |c| (c, r)))
                .find(|&(c, r)| fits(&grid, c, r))?;
            for y in r..r + h {
                for x in c..c + w {
                    grid[y * cw + x] = true;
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

    /// The layout as shown on a grid of this size. When the window is too
    /// small for it, the biggest widgets take smaller shapes until it fits;
    /// the saved layout itself doesn't change, so it comes back when the
    /// window grows. As a last resort, widgets drop off the end.
    pub fn fit(&self, cols: u8, rows: u8) -> Layout {
        if let Some(l) = self.resolve(None, cols, rows) {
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
                .max_by_key(|(i, p)| (p.cols() * p.rows(), p.row, p.col, *i))
                .map(|(i, _)| i);
            let Some(i) = pick else { break };
            let p = &mut work.items[i];
            p.shape = smaller(p.widget, p.shape);
            if let Some(l) = work.resolve(None, cols, rows) {
                return l;
            }
        }
        while !work.items.is_empty() {
            work.items.pop();
            if let Some(l) = work.resolve(None, cols, rows) {
                return l;
            }
        }
        Layout { items: Vec::new() }
    }

    /// The layout with `w` dropped in the cell (`col`, `row`); the widgets
    /// it lands on move to the nearest free spots. `None` when they can't.
    pub fn moved(&self, w: Widget, col: u8, row: u8, cols: u8, rows: u8) -> Option<Layout> {
        let p = self.get(w)?;
        let pin = Pin {
            widget: w,
            shape: p.shape,
            col,
            row,
        };
        self.resolve(Some(pin), cols, rows)
    }

    /// The layout with `w` given `shape`, keeping its top-left corner if the
    /// others can make room, else anywhere it fits.
    pub fn reshaped(&self, w: Widget, shape: Shape, cols: u8, rows: u8) -> Option<Layout> {
        let p = self.get(w)?;
        if !w.allows(shape) {
            return None;
        }
        let pin = Pin {
            widget: w,
            shape,
            col: p.col,
            row: p.row,
        };
        self.resolve(Some(pin), cols, rows).or_else(|| {
            let mut l = self.clone();
            let x = l.items.iter_mut().find(|x| x.widget == w)?;
            x.shape = shape;
            // Let it look for a spot after the others.
            x.col = cols.saturating_sub(1);
            x.row = rows.saturating_sub(1);
            l.resolve(None, cols, rows)
        })
    }

    /// The layout with a hidden widget brought back in its smallest shape
    /// that fits, in the first free spot; nothing else moves. `None` when
    /// there's no room.
    pub fn with_added(&self, w: Widget, cols: u8, rows: u8) -> Option<Layout> {
        if self.shows(w) {
            return Some(self.clone());
        }
        for &shape in w.shapes() {
            let (sw, sh) = shape.size();
            for r in 0..rows {
                for c in 0..cols {
                    if c + sw > cols || r + sh > rows {
                        continue;
                    }
                    let pin = Pin {
                        widget: w,
                        shape,
                        col: c,
                        row: r,
                    };
                    if let Some(l) = self.resolve(Some(pin), cols, rows) {
                        let moved = self.items.iter().any(|p| l.get(p.widget) != Some(p));
                        if !moved {
                            return Some(l);
                        }
                    }
                }
            }
        }
        None
    }

    /// The layout without `w`; its cells stay empty.
    pub fn without(&self, w: Widget) -> Layout {
        Layout {
            items: self
                .items
                .iter()
                .copied()
                .filter(|p| p.widget != w)
                .collect(),
        }
    }

    /// Whether every widget keeps its shape and cell on a grid this size.
    pub fn fits(&self, cols: u8, rows: u8) -> bool {
        self.resolve(None, cols, rows)
            .is_some_and(|l| self.items.iter().all(|p| l.get(p.widget) == Some(p)))
    }

    /// This layout with only what changed for `w` between `before` and
    /// `after`, both on a smaller grid of `cols` × `rows`: it's gone, new, in
    /// another shape or in another cell. The others keep their shapes and
    /// cells, and `w` takes the free spot nearest to where it's wanted.
    pub fn with_change(
        &self,
        w: Widget,
        before: &Layout,
        after: &Layout,
        (cols, rows): (u8, u8),
    ) -> Layout {
        let mut l = self.without(w);
        let Some(to) = after.get(w) else {
            return l;
        };
        let mut p = *to;
        match (before.get(w), self.get(w)) {
            (Some(was), Some(mine)) if was.shape != to.shape => {
                (p.col, p.row) = (mine.col, mine.row);
            }
            (Some(_), Some(mine)) => p.shape = mine.shape,
            // Added back where there was no room for it: never gone here.
            (None, Some(_)) => return self.clone(),
            _ => {}
        }
        let free = |c: u8, r: u8| {
            l.items.iter().all(|o| {
                c + p.cols() <= o.col
                    || o.col + o.cols() <= c
                    || r + p.rows() <= o.row
                    || o.row + o.rows() <= r
            })
        };
        // Within the cells in use if it can: the larger window may have no
        // more. Else below them, before beside them.
        let right = l.items.iter().map(|o| o.col + o.cols()).fold(cols, u8::max);
        let below = l.items.iter().map(|o| o.row + o.rows()).fold(rows, u8::max);
        let spot = (0..=below)
            .flat_map(|r| (0..=right).map(move |c| (c, r)))
            .filter(|&(c, r)| free(c, r))
            .min_by_key(|&(c, r)| {
                let past = (c + p.cols() > right, r + p.rows() > below);
                (past, c.abs_diff(p.col) + r.abs_diff(p.row), r, c)
            });
        if let Some((c, r)) = spot {
            (p.col, p.row) = (c, r);
        }
        l.items.push(p);
        l.items.sort_by_key(|p| (p.row, p.col));
        l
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

    /// The default Home: five widgets (Session hidden by default), a full 3 × 2.
    fn five() -> Layout {
        Layout::default()
    }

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

    fn at(l: &Layout, w: Widget) -> (u8, u8) {
        let p = l.get(w).unwrap();
        (p.col, p.row)
    }

    #[test]
    fn default_fills_three_by_two() {
        let l = five().resolve(None, 3, 2).unwrap();
        assert_eq!(l.items.len(), 5);
        assert!(!overlaps(&l) && inside(&l, 3, 2) && no_holes(&l, 3, 2));
        assert_eq!(l, five().fit(3, 2));
        assert_eq!(at(&l, Widget::LogTime), (0, 0));
    }

    #[test]
    fn wider_default_fills_four_columns() {
        let l = Layout::default_for(4);
        assert!(no_holes(&l, 4, 3) && inside(&l, 4, 3));
        assert_eq!(l.get(Widget::Eyes).map(|p| p.shape), Some(Shape::Large));
        assert!(!l.shows(Widget::Session));
        let cells: u8 = l.items.iter().map(|p| p.cols() * p.rows()).sum();
        assert_eq!(cells, 10);
    }

    #[test]
    fn widgets_stay_where_they_are_dropped() {
        let l = five().resolve(None, 4, 3).unwrap();
        // Vault to an empty cell far away: only it moves, a gap is left.
        let r = l.moved(Widget::Vault, 3, 2, 4, 3).unwrap();
        assert_eq!(at(&r, Widget::Vault), (3, 2));
        for p in &l.items {
            if p.widget != Widget::Vault {
                assert_eq!(r.get(p.widget), Some(p));
            }
        }
        assert!(!no_holes(&r, 4, 3));
        // Focus onto Log time: Log time moves to the nearest free spot.
        let r = l.moved(Widget::Focus, 0, 0, 4, 3).unwrap();
        assert_eq!(at(&r, Widget::Focus), (0, 0));
        assert_ne!(at(&r, Widget::LogTime), (0, 0));
        assert!(!overlaps(&r) && inside(&r, 4, 3));
        // Past the right edge: refused.
        assert!(l.moved(Widget::LogTime, 3, 0, 4, 3).is_none());
    }

    #[test]
    fn tidy_packs_without_gaps() {
        let l =
            Layout::from_ini("vault:square:3:2,share:square:1:1,logtime:wide:2:0,eyes:square:0:2")
                .unwrap();
        let t = l.tidy(4, 3).unwrap();
        assert!(no_holes(&t, 4, 3) && !overlaps(&t));
        // Reading order is kept: Log time (top) comes first.
        assert_eq!(at(&t, Widget::LogTime), (0, 0));
        // A square fills the hole a wide widget leaves at a row's end.
        let t =
            Layout::from_ini("vault:square:0:0,share:square:1:0,logtime:wide:2:0,eyes:square:0:1")
                .unwrap()
                .tidy(3, 3)
                .unwrap();
        assert_eq!(at(&t, Widget::Eyes), (2, 0));
        assert!(no_holes(&t, 3, 3));
    }

    #[test]
    fn ini_round_trip_and_bad_values() {
        let l = five();
        assert_eq!(Layout::from_ini(&l.to_ini()), Some(l));
        assert_eq!(Layout::from_ini("none"), Some(Layout { items: vec![] }));
        assert_eq!(Layout::from_ini("garbage"), None);
        // Unknown shapes and repeats are skipped.
        let l = Layout::from_ini("vault:huge:0:0,eyes:square:1:0,eyes:wide:0:1").unwrap();
        assert_eq!(l.items.len(), 1);
        assert_eq!(l.items[0].widget, Widget::Eyes);
    }

    #[test]
    fn refuses_what_would_leave_the_screen() {
        let l = five();
        // Large Log time on a full 3×2 grid: no room for everyone.
        assert!(l.reshaped(Widget::LogTime, Shape::Large, 3, 2).is_none());
        assert!(l.reshaped(Widget::LogTime, Shape::Large, 3, 3).is_some());
    }

    #[test]
    fn hiding_leaves_the_cells_empty() {
        let l = five().resolve(None, 3, 2).unwrap();
        let r = l.without(Widget::Vault);
        assert_eq!(r.get(Widget::Share), l.get(Widget::Share));
    }

    #[test]
    fn small_window_shrinks_for_now() {
        let mut l = five();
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
    fn one_change_leaves_the_rest_and_never_overlaps() {
        let large =
            Layout::from_ini("logtime:large:0:0,eyes:square:2:0,vault:large:3:0,focus:wide:0:2")
                .unwrap();
        let small = large.fit(3, 3);
        for w in [Widget::Eyes, Widget::Vault, Widget::Focus, Widget::LogTime] {
            let mut edits = vec![small.without(w)];
            for shape in w.shapes() {
                edits.extend(small.reshaped(w, *shape, 3, 3));
            }
            for (c, r) in (0..3).flat_map(|c| (0..3).map(move |r| (c, r))) {
                edits.extend(small.moved(w, c, r, 3, 3));
            }
            for after in edits {
                let l = large.with_change(w, &small, &after, (3, 3));
                assert!(!overlaps(&l) && inside(&l, 6, 5), "{l:?}");
                assert_eq!(l.without(w), large.without(w));
                assert_eq!(l.shows(w), after.shows(w));
            }
        }
        // Left out for want of room and added back: as it was here.
        let without = small.without(Widget::Vault);
        let back = without.with_added(Widget::Vault, 3, 3).unwrap();
        let l = large.with_change(Widget::Vault, &without, &back, (3, 3));
        assert_eq!(l, large);
        // Moved, it keeps the shape it has there; reshaped, its place.
        let after = small.moved(Widget::Eyes, 2, 2, 3, 3).unwrap();
        let l = large.with_change(Widget::Eyes, &small, &after, (3, 3));
        assert_eq!(at(&l, Widget::Eyes), (2, 2));
        let after = small.reshaped(Widget::Eyes, Shape::Tall, 3, 3);
        if let Some(after) = after {
            let l = large.with_change(Widget::Eyes, &small, &after, (3, 3));
            assert_eq!(at(&l, Widget::Eyes), (2, 0));
        }
    }

    #[test]
    fn add_back_only_into_free_room() {
        let l = five().without(Widget::Eyes);
        let back = l.with_added(Widget::Eyes, 3, 2).unwrap();
        assert_eq!(back.get(Widget::Eyes).unwrap().shape, Shape::Square);
        // A full 2×2: Log time across the top, Vault and Share under it.
        let full = Layout::from_ini("logtime:wide:0:0,vault:square:0:1,share:square:1:1").unwrap();
        assert!(full.with_added(Widget::Eyes, 2, 2).is_none());
        assert!(full.with_added(Widget::Eyes, 3, 2).is_some());
    }
}
