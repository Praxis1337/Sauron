//! The sidebar: search, pins and folded sections.

use crate::app::{App, Msg};
use iced::Task;
use sauron::{
    cli::Tab,
    sidebar::{self, Section},
};
use std::time::{Duration, Instant};

/// The search field's id, so Ctrl+K can put the cursor in it.
pub(in crate::app) const SEARCH_FIELD: &str = "sidebar-search";

/// What the sidebar is in the middle of: when each motion started.
#[derive(Default)]
pub(in crate::app) struct SideMotion {
    /// The cursor is in the search field.
    pub focused: bool,
    /// When `focused` last changed.
    pub focus_at: Option<Instant>,
    /// When the search found a different set of pages.
    pub results_at: Option<Instant>,
    /// When the pointer came onto the page under it.
    pub hover_at: Option<Instant>,
    /// A page pinned or unpinned, the pins before, and when.
    pub moved: Option<(Tab, Vec<Tab>, Instant)>,
    /// A section folded or opened, and when.
    pub fold: Option<(Section, Instant)>,
    /// When the folded sidebar's search popover opened.
    pub open_at: Option<Instant>,
    /// The page that was selected before the current one.
    pub tab_from: Option<Tab>,
}

/// Search focus: 180ms in, 140ms out.
pub(in crate::app) const FOCUS_IN: f32 = 0.18;
pub(in crate::app) const FOCUS_OUT: f32 = 0.14;
/// Each result rises in over 160ms, 30ms after the one above.
pub(in crate::app) const RESULT: f32 = 0.16;
pub(in crate::app) const STAGGER: f32 = 0.03;
/// The pin on a hovered page.
pub(in crate::app) const HOVER: f32 = 0.14;
/// A pinned or unpinned page moving.
pub(in crate::app) const MOVE: f32 = 0.26;
/// A section folding or opening, and the selection changing page.
pub(in crate::app) const FOLD: f32 = 0.22;
/// A count popping in.
pub(in crate::app) const POP: f32 = 0.16;

impl SideMotion {
    /// Whether anything in the sidebar is still moving.
    pub(in crate::app) fn busy(&self) -> bool {
        let within = |at: Option<Instant>, ms: u64| {
            at.is_some_and(|t| t.elapsed() < Duration::from_millis(ms))
        };
        within(self.focus_at, 200)
            || within(self.results_at, 400)
            || within(self.hover_at, 160)
            || within(self.moved.as_ref().map(|m| m.2), 280)
            // Opening staggers its pages; folding pops the counts after.
            || within(self.fold.map(|f| f.1), 600)
            || within(self.open_at, 240)
    }

    fn set_focus(&mut self, on: bool) {
        if self.focused != on {
            self.focused = on;
            self.focus_at = Some(Instant::now());
        }
    }
}

impl App {
    pub(super) fn handle_sidebar(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::SideQuery(q) => {
                if sidebar::search(&q) != sidebar::search(&self.side_query) {
                    self.side_motion.results_at = Some(Instant::now());
                }
                self.side_query = q;
                self.side_motion.set_focus(true);
            }
            Msg::SideSearch => {
                if self.compact() && !self.side_search_open {
                    self.side_search_open = true;
                    self.side_motion.open_at = Some(Instant::now());
                }
                self.side_motion.set_focus(true);
                return iced::widget::operation::focus(SEARCH_FIELD);
            }
            Msg::SideSubmit => {
                if let Some(&tab) = sidebar::search(&self.side_query).first() {
                    return Task::batch([self.update(Msg::Tab(tab)), self.side_blur()]);
                }
            }
            Msg::SideSearchClose => {
                self.side_search_open = false;
                self.side_query.clear();
                return self.side_blur();
            }
            Msg::SideProbe => {
                return iced::widget::operation::is_focused(SEARCH_FIELD).map(Msg::SideFocused);
            }
            Msg::SideFocused(on) => self.side_motion.set_focus(on),
            Msg::SidePin(tab) if sidebar::pinnable(tab) => {
                let mut pins = self.c.ui.pins();
                let before = pins.clone();
                match pins.iter().position(|t| *t == tab) {
                    Some(i) => {
                        pins.remove(i);
                    }
                    None => pins.push(tab),
                }
                self.side_motion.moved = Some((tab, before, Instant::now()));
                self.c.ui.sidebar_pins = Some(pins);
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::SidePin(_) => {}
            Msg::SideSection(section) => {
                let folded = &mut self.c.ui.sidebar_collapsed;
                match folded.iter().position(|s| *s == section) {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push(section),
                }
                self.side_motion.fold = Some((section, Instant::now()));
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::SideHover(tab, true) => {
                if self.side_hover != Some(tab) {
                    self.side_motion.hover_at = Some(Instant::now());
                }
                self.side_hover = Some(tab);
            }
            // Leaving one page may come after entering the next.
            Msg::SideHover(tab, false) => {
                if self.side_hover == Some(tab) {
                    self.side_hover = None;
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// Take the cursor out of the search field.
    pub(super) fn side_blur(&mut self) -> Task<Msg> {
        self.side_motion.set_focus(false);
        // Focusing an id nothing has leaves every field unfocused.
        iced::widget::operation::focus(iced::widget::Id::unique())
    }
}
