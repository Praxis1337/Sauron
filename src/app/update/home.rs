//! Home's widgets: Customize, holding a widget to move it, pulling an edge
//! to change its shape, hiding and adding widgets.

use crate::app::{
    home::{lerp_rect, Drag, Edge, Geo, Press, GAP, LONG_PRESS, SLIDE, SLOP},
    App, Msg,
};
use iced::{Point, Rectangle, Task};
use sauron::{
    cli::Tab,
    home_layout::{Layout, Placed, Shape, Widget},
};
use std::time::Instant;

fn drag_start(d: &Drag) -> Option<&Layout> {
    match d {
        Drag::Move { start, .. } | Drag::Resize { start, .. } => Some(start),
    }
}

fn ease_out(x: f32) -> f32 {
    1. - (1. - x.clamp(0., 1.)).powi(3)
}

impl App {
    /// The grid that fits the Home page right now. Mirrors the page's own
    /// padding (see `view::home`), so the grid never runs off the window.
    pub(in crate::app) fn home_geo(&self) -> Geo {
        let short = self.window_size.height < 640.;
        let (greeting, gap) = if short { (70., 16.) } else { (78., 24.) };
        // Title strip, status bar, the page's paddings, and a little slack.
        let width = self.window_size.width - self.side_width() - 1. - 72.;
        let height = self.window_size.height - 36. - 26. - greeting - gap - 8. - 8.;
        Geo::new(width, height)
    }

    /// The saved layout for this window, or the default for this width.
    fn home_saved(&self, g: &Geo) -> Layout {
        let ui = &self.c.ui;
        let large = ui.home_large.as_ref();
        large
            .filter(|(cols, l)| g.cols > *cols || l.fits(g.cols, g.rows))
            .map(|(_, l)| l)
            .or(ui.home.as_ref())
            .cloned()
            .unwrap_or_else(|| Layout::default_for(g.cols))
    }

    /// Home as arranged with all the room it needs.
    fn home_full(&self, g: &Geo) -> Layout {
        let ui = &self.c.ui;
        let large = ui.home_large.as_ref().map(|(_, l)| l);
        large.or(ui.home.as_ref()).cloned().unwrap_or_else(|| {
            // The default for fewer than four columns is a smaller one.
            Layout::default_for(if g.cols < 4 { 31 } else { g.cols })
        })
    }

    /// Saves `home`, and `large` for larger windows (`None` for both: back
    /// to the default).
    fn home_save(&mut self, home: Option<Layout>, large: Option<(u8, Layout)>) {
        let ui = &mut self.c.ui;
        if ui.home != home || ui.home_large != large {
            (ui.home, ui.home_large) = (home, large);
            self.ui_dirty_at = Some(Instant::now());
            self.home.dirty = true;
        }
    }

    /// Saves `after`, in which `w` was changed (`None`: all of them were
    /// tidied up). In a window too small to show Home as arranged, larger
    /// ones get the change to `w` only: the rest is as it was there.
    fn home_keep(&mut self, g: &Geo, w: Option<Widget>, before: &Layout, after: Layout) {
        let mut full = self.home_full(g);
        let large = (!full.fits(g.cols, g.rows)).then(|| {
            if let Some(w) = w {
                full = full.with_change(w, before, &after, (g.cols, g.rows));
            }
            (g.cols, full)
        });
        self.home_save(Some(after), large);
    }

    /// The layout as it shows now: the one being dragged, else the saved
    /// one fitted to the window (shrunk for now if the window is small).
    pub(in crate::app) fn home_shown(&self, g: &Geo) -> Layout {
        match &self.home.drag {
            Some(d) => d.live().clone(),
            None => self.home_saved(g).fit(g.cols, g.rows),
        }
    }

    /// Where a widget is drawn this frame: following the cursor, sliding to
    /// its new place, or in its cell.
    pub(in crate::app) fn home_rect(&self, g: &Geo, p: &Placed) -> Rectangle {
        let target = g.rect(p.col, p.row, p.cols(), p.rows());
        if let Some(Drag::Move { widget, at, .. }) = &self.home.drag {
            if *widget == p.widget {
                return Rectangle {
                    x: at.x,
                    y: at.y,
                    ..target
                };
            }
        }
        match self.home.slides.get(&p.widget) {
            Some((from, t0)) => {
                let t = t0.elapsed().as_secs_f32() / SLIDE;
                if t >= 1. {
                    target
                } else {
                    lerp_rect(*from, target, ease_out(t))
                }
            }
            None => target,
        }
    }

    /// Home shows the large Share widget, which takes dropped files.
    pub(in crate::app) fn home_drop_target(&self) -> bool {
        let g = self.home_geo();
        self.home_shown(&g)
            .get(Widget::Share)
            .is_some_and(|p| p.shape == Shape::Large)
    }

    /// Something on Home is moving, so frames keep coming.
    pub(in crate::app) fn home_animating(&self) -> bool {
        let h = &self.home;
        h.press.is_some()
            || h.drag.is_some()
            || h.slides
                .values()
                .any(|(_, at)| at.elapsed().as_secs_f32() < SLIDE + 0.05)
            || h.note
                .as_ref()
                .is_some_and(|(_, _, at)| at.elapsed().as_secs_f32() < 2.2)
            || h.saved_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < 2.6)
            || (!self.calm()
                && h.edit_changed
                    .is_some_and(|at| at.elapsed().as_secs_f32() < 0.3))
    }

    /// Slides every widget whose place changes from `before` to `after`,
    /// starting from where it's drawn now.
    fn home_slide(&mut self, g: &Geo, before: &Layout, after: &Layout, except: Option<Widget>) {
        // Reduce motion: widgets land in place.
        if self.calm() {
            return;
        }
        let now = Instant::now();
        let drawn: Vec<(Widget, Rectangle)> = before
            .items
            .iter()
            .map(|p| (p.widget, self.home_rect(g, p)))
            .collect();
        for p in &after.items {
            if Some(p.widget) == except || before.get(p.widget) == Some(p) {
                continue;
            }
            if let Some((_, r)) = drawn.iter().find(|(w, _)| *w == p.widget) {
                self.home.slides.insert(p.widget, (*r, now));
            }
        }
    }

    /// Makes `after` the saved layout, sliding widgets into place. `w` is
    /// the widget changed (see `home_keep`).
    fn home_commit(&mut self, g: &Geo, w: Option<Widget>, after: Layout) {
        let before = self.home_shown(g);
        self.home_slide(g, &before, &after, None);
        if after != before {
            self.home_keep(g, w, &before, after);
        }
    }

    fn home_note(&mut self, w: Widget, text: String) {
        self.home.note = Some((w, text, Instant::now()));
    }

    /// What clicking a widget opens.
    fn home_open(w: Widget) -> Msg {
        match w {
            Widget::LogTime => Msg::Tab(Tab::LogTime),
            Widget::Session => Msg::Tab(Tab::Monitor),
            Widget::Vault => Msg::Tab(Tab::Vault),
            Widget::Share => Msg::Tab(Tab::Share),
            Widget::Eyes => Msg::Tab(Tab::Eyes),
            Widget::Focus => Msg::Tab(Tab::Focus),
        }
    }

    pub(in crate::app) fn handle_home(&mut self, msg: Msg) -> Task<Msg> {
        let g = self.home_geo();
        match msg {
            Msg::HomeCustomize(on) => self.home_customize(on),
            Msg::HomeHover(w, true) => self.home.hover = Some(w),
            // The one it went to may have said so first.
            Msg::HomeHover(w, false) => {
                self.home.hover.take_if(|lit| *lit == w);
            }
            Msg::HomePress(widget) => {
                self.home.press = Some(Press {
                    widget,
                    edge: None,
                    at: Instant::now(),
                    origin: self.home.cursor,
                    last: self.home.cursor,
                });
            }
            Msg::HomeEdge(widget, edge) => {
                if self.home.editing {
                    self.home.press = Some(Press {
                        widget,
                        edge: Some(edge),
                        at: Instant::now(),
                        origin: self.home.cursor,
                        last: self.home.cursor,
                    });
                }
            }
            Msg::HomeMove(p) => self.home_moved(&g, p),
            Msg::HomeRelease => {
                let press = self.home.press.take();
                if let Some(drag) = self.home.drag.take() {
                    // Land: the moved widget slides from under the cursor
                    // into its cell.
                    let live = drag.live().clone();
                    let w = drag.widget();
                    if let (Drag::Move { at, .. }, Some(p), false) =
                        (&drag, live.get(w), self.calm())
                    {
                        let target = g.rect(p.col, p.row, p.cols(), p.rows());
                        self.home.slides.insert(
                            w,
                            (
                                Rectangle {
                                    x: at.x,
                                    y: at.y,
                                    ..target
                                },
                                Instant::now(),
                            ),
                        );
                    }
                    if let Some(start) = drag_start(&drag).filter(|s| **s != live) {
                        self.home_keep(&g, Some(w), start, live);
                    }
                } else if let Some(p) = press {
                    let still = match (p.origin, p.last) {
                        (Some(a), Some(b)) => a.distance(b) <= SLOP,
                        _ => true,
                    };
                    if !self.home.editing
                        && p.edge.is_none()
                        && still
                        && p.at.elapsed().as_secs_f32() < LONG_PRESS
                    {
                        return self.update(Self::home_open(p.widget));
                    }
                }
            }
            Msg::HomeShape(w, shape) => {
                let shown = self.home_shown(&g);
                if shown.get(w).is_some_and(|p| p.shape == shape) {
                    return Task::none();
                }
                match shown.reshaped(w, shape, g.cols, g.rows) {
                    Some(l) => self.home_commit(&g, Some(w), l),
                    None => self.home_note(
                        w,
                        format!("No room for {} here", shape.name().to_lowercase()),
                    ),
                }
            }
            Msg::HomeHide(w) => {
                let after = self.home_shown(&g).without(w);
                self.home_commit(&g, Some(w), after);
            }
            Msg::HomeAdd(w) => {
                if let Some(l) = self.home_shown(&g).with_added(w, g.cols, g.rows) {
                    self.home_commit(&g, Some(w), l);
                }
            }
            Msg::HomeTidy => {
                if let Some(l) = self.home_shown(&g).tidy(g.cols, g.rows) {
                    self.home_commit(&g, None, l);
                }
            }
            Msg::HomeReset => {
                // Back to the default, which follows the window's width.
                let before = self.home_shown(&g);
                let after = Layout::default_for(g.cols).fit(g.cols, g.rows);
                self.home_slide(&g, &before, &after, None);
                self.home_save(None, None);
            }
            _ => {}
        }
        Task::none()
    }

    pub(in crate::app) fn home_customize(&mut self, on: bool) {
        if self.home.editing == on {
            return;
        }
        self.home.editing = on;
        self.home.edit_changed = Some(Instant::now());
        self.home.cursor = None;
        self.home.press = None;
        self.home.drag = None;
        if !on && std::mem::take(&mut self.home.dirty) {
            self.home.saved_at = Some(Instant::now());
        }
    }

    /// Each frame: a press held long enough (outside Customize) turns
    /// Customize on and picks the widget up.
    pub(in crate::app) fn home_frame(&mut self) {
        let Some(p) = &self.home.press else { return };
        if self.home.editing
            || p.edge.is_some()
            || self.home.drag.is_some()
            || p.at.elapsed().as_secs_f32() < LONG_PRESS
        {
            return;
        }
        let w = p.widget;
        self.home_customize(true);
        // `home_customize` cleared the press: keep holding.
        self.home.press = Some(Press {
            widget: w,
            edge: None,
            at: Instant::now(),
            origin: None,
            last: None,
        });
        let g = self.home_geo();
        self.home_begin_move(&g, w);
    }

    fn home_moved(&mut self, g: &Geo, at: Point) {
        self.home.cursor = Some(at);
        let editing = self.home.editing;
        let Some(press) = self.home.press.as_mut() else {
            return;
        };
        let origin = *press.origin.get_or_insert(at);
        press.last = Some(at);
        let (w, edge) = (press.widget, press.edge);
        let d = iced::Vector::new(at.x - origin.x, at.y - origin.y);
        if self.home.drag.is_none() {
            let far = origin.distance(at) > SLOP;
            match edge {
                Some(e) => self.home_begin_resize(g, w, e),
                None if editing && far => self.home_begin_move(g, w),
                // Outside Customize, wandering off cancels the click and
                // the long press.
                None if far => self.home.press = None,
                None => {}
            }
        }
        match self.home.drag.clone() {
            Some(Drag::Move { .. }) => self.home_drag_move(g, d),
            Some(Drag::Resize { .. }) => self.home_drag_resize(g, d),
            None => {}
        }
    }

    fn home_begin_move(&mut self, g: &Geo, w: Widget) {
        let start = self.home_saved(g).fit(g.cols, g.rows);
        let Some(p) = start.get(w) else { return };
        let r = g.rect(p.col, p.row, p.cols(), p.rows());
        let from = Point::new(r.x, r.y);
        self.home.slides.remove(&w);
        self.home.drag = Some(Drag::Move {
            widget: w,
            live: start.clone(),
            start,
            from,
            at: from,
            edge: false,
            blocked: false,
        });
    }

    fn home_drag_move(&mut self, g: &Geo, d: iced::Vector) {
        let Some(Drag::Move {
            widget,
            start,
            live,
            from,
            ..
        }) = self.home.drag.clone()
        else {
            return;
        };
        let Some(p) = live.get(widget).copied() else {
            return;
        };
        let (pw, ph) = (g.span_w(p.cols()), g.span_h(p.rows()));
        // It follows the cursor, but never past the edges of the screen.
        let want = Point::new(from.x + d.x, from.y + d.y);
        let x = want.x.clamp(0., (g.width - pw).max(0.));
        let y = want.y.clamp(0., (g.height - ph).max(0.));
        // Only a real push past the edge says so, not every touch of it.
        let edge = (x - want.x).abs() > 28. || (y - want.y).abs() > 28.;
        let col = ((x / g.step_x()).round() as u8).min(g.cols.saturating_sub(p.cols()));
        let row = ((y / g.step_y()).round() as u8).min(g.rows.saturating_sub(p.rows()));
        let mut next_live = live.clone();
        let mut blocked = false;
        if (col, row) != (p.col, p.row) {
            // It lands exactly in that cell; widgets it lands on step to the
            // nearest free spot, and go back when it moves on. If they can't
            // make room, it keeps the last cell that worked.
            match start.moved(widget, col, row, g.cols, g.rows) {
                Some(l) => next_live = l,
                None => blocked = true,
            }
        }
        if next_live != live {
            self.home_slide(g, &live, &next_live, Some(widget));
        }
        if let Some(Drag::Move {
            live,
            at,
            edge: e,
            blocked: b,
            ..
        }) = self.home.drag.as_mut()
        {
            *live = next_live;
            *at = Point::new(x, y);
            *e = edge;
            *b = blocked;
        }
    }

    /// The shapes `w` can take from where it is, with the layout each gives.
    fn home_room(&self, g: &Geo, start: &Layout, w: Widget, edge: Edge) -> Vec<(Shape, Layout)> {
        let Some(p) = start.get(w) else {
            return Vec::new();
        };
        w.shapes()
            .iter()
            .copied()
            .filter(|s| {
                let (sw, sh) = s.size();
                (edge.x() || sw == p.cols()) && (edge.y() || sh == p.rows())
            })
            .filter_map(|shape| start.reshaped(w, shape, g.cols, g.rows).map(|l| (shape, l)))
            .collect()
    }

    fn home_begin_resize(&mut self, g: &Geo, w: Widget, edge: Edge) {
        let start = self.home_saved(g).fit(g.cols, g.rows);
        let Some(p) = start.get(w).copied() else {
            return;
        };
        let room = self.home_room(g, &start, w, edge);
        let (max_w, max_h) = room.iter().fold((0, 0), |(a, b), (s, _)| {
            (a.max(s.size().0), b.max(s.size().1))
        });
        // Why it stops: a bigger shape it has but that doesn't fit, or
        // simply its largest.
        let missing = w.shapes().iter().find(|s| {
            let (sw, sh) = s.size();
            (edge.x() || sw == p.cols())
                && (edge.y() || sh == p.rows())
                && (sw > max_w || sh > max_h)
        });
        let why = match missing {
            Some(s) => format!("No room for {} here", s.name().to_lowercase()),
            None => format!("{} is at its largest", w.name()),
        };
        self.home.slides.remove(&w);
        self.home.drag = Some(Drag::Resize {
            widget: w,
            edge,
            live: start.clone(),
            start,
            ghost_w: g.span_w(p.cols()),
            ghost_h: g.span_h(p.rows()),
            stopped: false,
            why,
        });
    }

    fn home_drag_resize(&mut self, g: &Geo, d: iced::Vector) {
        let Some(Drag::Resize {
            widget,
            edge,
            start,
            live,
            ..
        }) = self.home.drag.clone()
        else {
            return;
        };
        let Some(p0) = start.get(widget).copied() else {
            return;
        };
        let room = self.home_room(g, &start, widget, edge);
        if room.is_empty() {
            return;
        }
        let px_w = |s: &Shape| g.span_w(s.size().0);
        let px_h = |s: &Shape| g.span_h(s.size().1);
        let min_w = room.iter().map(|(s, _)| px_w(s)).fold(f32::MAX, f32::min);
        let max_w = room.iter().map(|(s, _)| px_w(s)).fold(0., f32::max);
        let min_h = room.iter().map(|(s, _)| px_h(s)).fold(f32::MAX, f32::min);
        let max_h = room.iter().map(|(s, _)| px_h(s)).fold(0., f32::max);
        let want_w = g.span_w(p0.cols()) + if edge.x() { d.x } else { 0. };
        let want_h = g.span_h(p0.rows()) + if edge.y() { d.y } else { 0. };
        // The outline follows the cursor and simply stops where no bigger
        // shape fits.
        let gw = want_w.clamp(min_w, max_w);
        let gh = want_h.clamp(min_h, max_h);
        let stopped = want_w > gw + 1. || want_h > gh + 1.;
        // Snap to the nearest shape that fits.
        let fw = (gw + GAP) / g.step_x();
        let fh = (gh + GAP) / g.step_y();
        let best = room
            .iter()
            .min_by(|(a, _), (b, _)| {
                let da = (a.size().0 as f32 - fw).powi(2) + (a.size().1 as f32 - fh).powi(2);
                let db = (b.size().0 as f32 - fw).powi(2) + (b.size().1 as f32 - fh).powi(2);
                da.total_cmp(&db)
            })
            .map(|(_, l)| l.clone());
        let next_live = best.unwrap_or_else(|| live.clone());
        if next_live != live {
            self.home_slide(g, &live, &next_live, None);
        }
        if let Some(Drag::Resize {
            live,
            ghost_w,
            ghost_h,
            stopped: s,
            ..
        }) = self.home.drag.as_mut()
        {
            *live = next_live;
            *ghost_w = gw;
            *ghost_h = gh;
            *s = stopped;
        }
    }
}
