//! The sidebar: search and its actions, pins, folded sections,
//! number jumps, and going back and forward between pages.

use crate::app::{types::Switch, update::focus::FocusMsg, App, Msg};
use iced::Task;
use sauron::{
    cli::Tab,
    sidebar::{self, Section},
};
use std::time::{Duration, Instant};

/// The search field's id, so the compact search button can focus it.
pub(in crate::app) const SEARCH_FIELD: &str = "sidebar-search";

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
/// A section folding or opening.
pub(in crate::app) const FOLD: f32 = 0.22;
/// The selection settling on the page clicked. It shows at half strength
/// at once, so a click never looks missed.
pub(in crate::app) const SELECT: f32 = 0.12;
pub(in crate::app) const SELECT_FROM: f32 = 0.5;
/// A count popping in.
pub(in crate::app) const POP: f32 = 0.16;
/// Ctrl held this long shows the page numbers.
pub(in crate::app) const NUMBERS_AFTER: f32 = 0.5;
/// A page's height and the gap under it, for dragging pins.
const ROW_STEP: f32 = 38.;
/// Pages remembered for Back.
const HISTORY: usize = 30;

/// Something search can do besides opening a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideAction {
    /// Start or pause the Focus timer.
    Focus,
    /// Lock every open folder.
    Lock,
    /// Pause or resume monitoring.
    Checks,
    /// Look for a new version.
    Updates,
}

impl SideAction {
    pub const ALL: [SideAction; 4] = [Self::Focus, Self::Lock, Self::Checks, Self::Updates];

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Focus => &["timer", "pomodoro", "sprint", "work", "start", "pause"],
            Self::Lock => &["vault", "lock", "folders", "browsers", "close"],
            Self::Checks => &["monitor", "pause", "resume", "watch", "stop"],
            Self::Updates => &["update", "version", "upgrade", "release"],
        }
    }
}

/// One row of the search panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Page(Tab),
    Action(SideAction),
}

/// A pinned page held by the mouse (it opened on the press): where the
/// pointer started and how far
/// it has gone up or down.
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct PinDrag {
    pub tab: Tab,
    origin: Option<f32>,
    pub dy: f32,
}

impl PinDrag {
    /// Moved far enough to be a drag, not a click.
    pub fn lifted(&self) -> bool {
        self.dy.abs() > 4.
    }

    /// How many places up (negative) or down it would land.
    pub fn shift(&self) -> i32 {
        (self.dy / ROW_STEP).round() as i32
    }
}

/// The pins as they'd be with `drag` dropped where it is now.
pub(in crate::app) fn dragged_pins(pins: &[Tab], drag: &PinDrag) -> Vec<Tab> {
    let mut out = pins.to_vec();
    let Some(from) = out.iter().position(|t| *t == drag.tab) else {
        return out;
    };
    let to = (from as i32 + drag.shift()).clamp(0, out.len() as i32 - 1) as usize;
    let tab = out.remove(from);
    out.insert(to, tab);
    out
}

/// What the sidebar is doing: its motions, the search panel, history,
/// and a held pin.
#[derive(Default)]
pub(in crate::app) struct SideState {
    /// The cursor is in the search field.
    pub focused: bool,
    /// When `focused` last changed.
    pub focus_at: Option<Instant>,
    /// The search panel (recent pages and actions) is up. It outlasts the
    /// field's focus until the mouse button comes up, so a click on one of
    /// its rows lands.
    pub panel: bool,
    /// The row Enter runs, moved with the arrow keys.
    pub cursor: usize,
    /// When the search found a different set of rows.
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
    /// Pages visited, latest first.
    pub recent: Vec<Tab>,
    /// Pages to go back to (latest last), and forward to again.
    pub back: Vec<Tab>,
    pub forward: Vec<Tab>,
    /// The next page change is a step back or forward, not a new visit.
    jumping: bool,
    /// Since when Ctrl is held.
    pub ctrl_at: Option<Instant>,
    /// A pinned page held by the mouse.
    pub drag: Option<PinDrag>,
}

impl SideState {
    pub(in crate::app) fn new() -> Self {
        Self::default()
    }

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
            // The numbers come up a moment after Ctrl goes down.
            || within(self.ctrl_at, 600)
    }

    /// What the sidebar waits on that isn't motion: the numbers come up a
    /// moment after Ctrl goes down. Reduce motion keeps only this.
    pub(in crate::app) fn waiting(&self) -> bool {
        self.ctrl_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(600))
    }

    fn set_focus(&mut self, on: bool) {
        if self.focused != on {
            self.focused = on;
            self.focus_at = Some(Instant::now());
            if on {
                self.panel = true;
                self.cursor = 0;
                self.results_at = Some(Instant::now());
            }
        }
    }
}

impl App {
    /// The search panel shows: something is typed, or the field has (or
    /// just had) the cursor.
    pub(in crate::app) fn side_panel_open(&self) -> bool {
        !self.side_query.trim().is_empty() || self.side.focused || self.side.panel
    }

    /// The pages you went to lately, latest first, the current one leading.
    pub(in crate::app) fn side_recent(&self) -> Vec<Tab> {
        let mut out = vec![self.tab];
        out.extend(self.side.recent.iter().copied().filter(|t| *t != self.tab));
        out.truncate(3);
        out
    }

    /// An action's name as it reads right now.
    pub(in crate::app) fn side_action_name(&self, a: SideAction) -> &'static str {
        match a {
            SideAction::Focus if self.focus.timer.running => "Pause the focus timer",
            SideAction::Focus => "Start a focus session",
            SideAction::Lock => "Lock the vault now",
            SideAction::Checks if self.c.monitoring => "Pause checks",
            SideAction::Checks => "Resume checks",
            SideAction::Updates => "Check for updates",
        }
    }

    fn side_action_msg(&self, a: SideAction) -> Msg {
        match a {
            SideAction::Focus => Msg::Flow(FocusMsg::Toggle),
            SideAction::Lock => Msg::LockAll,
            SideAction::Checks => Msg::Toggle(Switch::Monitoring, !self.c.monitoring),
            SideAction::Updates => Msg::CheckUpdates,
        }
    }

    /// The rows the search panel shows, in order: with nothing typed, the
    /// recent pages and every action; else the pages found, then the
    /// actions that match, best first.
    pub(in crate::app) fn side_hits(&self) -> Vec<Hit> {
        let q = self.side_query.trim().to_lowercase();
        if q.is_empty() {
            let mut out: Vec<Hit> = self.side_recent().into_iter().map(Hit::Page).collect();
            out.extend(SideAction::ALL.map(Hit::Action));
            return out;
        }
        let mut out: Vec<Hit> = sidebar::search(&q).into_iter().map(Hit::Page).collect();
        let mut actions: Vec<(u8, usize, SideAction)> = SideAction::ALL
            .iter()
            .enumerate()
            .filter_map(|(i, &a)| {
                Some((
                    sidebar::rank(&q, self.side_action_name(a), a.keywords())?,
                    i,
                    a,
                ))
            })
            .collect();
        actions.sort_by_key(|(rank, i, _)| (*rank, *i));
        out.extend(actions.into_iter().map(|(_, _, a)| Hit::Action(a)));
        out
    }

    /// The pages the sidebar lists, as Ctrl+1 to Ctrl+9 count them.
    pub(in crate::app) fn side_listed(&self) -> Vec<Tab> {
        sidebar::listed(&self.c.ui.pins(), &self.c.ui.sidebar_collapsed, self.tab)
    }

    /// Ctrl has been held long enough to show the page numbers.
    pub(in crate::app) fn side_numbers(&self) -> bool {
        self.focused
            && self
                .side
                .ctrl_at
                .is_some_and(|t| t.elapsed().as_secs_f32() >= NUMBERS_AFTER)
    }

    /// The page is changing from `from` to `to`: remember it for Back and
    /// for the recent pages, and mark its news seen.
    pub(in crate::app) fn side_visit(&mut self, from: Tab, to: Tab) {
        let s = &mut self.side;
        s.tab_from = Some(from);
        if s.jumping {
            s.jumping = false;
        } else {
            s.back.push(from);
            if s.back.len() > HISTORY {
                s.back.remove(0);
            }
            s.forward.clear();
        }
        s.recent.retain(|t| *t != from && *t != to);
        s.recent.insert(0, from);
        s.recent.insert(0, to);
        s.recent.truncate(4);
        s.panel = false;
        s.set_focus(false);
        let seen = &mut self.c.ui.sidebar_seen;
        let mut changed = false;
        for news in sidebar::NEWS.iter().filter(|n| n.tab == to) {
            if !seen.iter().any(|s| s == news.id) {
                seen.push(news.id.to_owned());
                changed = true;
            }
        }
        if changed {
            self.ui_dirty_at = Some(Instant::now());
        }
    }

    pub(super) fn handle_sidebar(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::SideQuery(q) => {
                let before = self.side_hits();
                self.side_query = q;
                self.side.set_focus(true);
                if self.side_hits() != before {
                    self.side.results_at = Some(Instant::now());
                    self.side.cursor = 0;
                }
            }
            Msg::SideSearch => {
                self.palette = None;
                if self.compact() && !self.side_search_open {
                    self.side_search_open = true;
                    self.side.open_at = Some(Instant::now());
                }
                self.side.set_focus(true);
                return iced::widget::operation::focus(SEARCH_FIELD);
            }
            Msg::SideSubmit => {
                let hit = self.side_hits().get(self.side.cursor).copied();
                self.side_query.clear();
                self.side_search_open = false;
                self.side.panel = false;
                let blur = self.side_blur();
                return match hit {
                    Some(Hit::Page(tab)) => Task::batch([self.update(Msg::Tab(tab)), blur]),
                    Some(Hit::Action(a)) => {
                        let msg = self.side_action_msg(a);
                        Task::batch([self.update(msg), blur])
                    }
                    None => blur,
                };
            }
            Msg::SideRun(a) => {
                self.side_query.clear();
                self.side_search_open = false;
                self.side.panel = false;
                let blur = self.side_blur();
                let msg = self.side_action_msg(a);
                return Task::batch([self.update(msg), blur]);
            }
            Msg::SideArrow(step) => {
                if self.side_panel_open() || self.side_search_open {
                    let last = self.side_hits().len().saturating_sub(1) as i32;
                    self.side.cursor = (self.side.cursor as i32 + step).clamp(0, last) as usize;
                }
            }
            Msg::SideSearchClose => {
                self.side_search_open = false;
                self.side_query.clear();
                self.side.panel = false;
                return self.side_blur();
            }
            Msg::SideProbe => {
                return iced::widget::operation::is_focused(SEARCH_FIELD).map(Msg::SideFocused);
            }
            Msg::SideFocused(on) => self.side.set_focus(on),
            // The button came up: a click on a panel row has landed by now,
            // so the panel can go.
            Msg::SideRelease => {
                if !self.side.focused {
                    self.side.panel = false;
                }
            }
            Msg::SidePin(tab) if sidebar::pinnable(tab) => {
                let mut pins = self.c.ui.pins();
                let before = pins.clone();
                match pins.iter().position(|t| *t == tab) {
                    Some(i) => {
                        pins.remove(i);
                    }
                    None => pins.push(tab),
                }
                self.side.moved = Some((tab, before, Instant::now()));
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
                self.side.fold = Some((section, Instant::now()));
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::SideHover(tab, true) => {
                if self.side_hover != Some(tab) {
                    self.side.hover_at = Some(Instant::now());
                }
                self.side_hover = Some(tab);
            }
            // Leaving one page may come after entering the next.
            Msg::SideHover(tab, false) => {
                if self.side_hover == Some(tab) {
                    self.side_hover = None;
                }
            }
            Msg::SideCtrl(down) => {
                if !down {
                    self.side.ctrl_at = None;
                } else if self.side.ctrl_at.is_none() {
                    self.side.ctrl_at = Some(Instant::now());
                }
            }
            // The page behind a popup or a tour stays as it is.
            Msg::SideJump(_) | Msg::SideBack | Msg::SideForward
                if self.modal.is_some() || self.welcome.is_some() || self.palette.is_some() => {}
            Msg::SideJump(n) => {
                if let Some(tab) = n
                    .checked_sub(1)
                    .and_then(|i| self.side_listed().get(i).copied())
                {
                    return self.update(Msg::Tab(tab));
                }
            }
            Msg::SideBack => {
                if let Some(tab) = self.side.back.pop() {
                    self.side.forward.push(self.tab);
                    self.side.jumping = true;
                    let go = self.update(Msg::Tab(tab));
                    self.side.jumping = false;
                    return go;
                }
            }
            Msg::SideForward => {
                if let Some(tab) = self.side.forward.pop() {
                    self.side.back.push(self.tab);
                    self.side.jumping = true;
                    let go = self.update(Msg::Tab(tab));
                    self.side.jumping = false;
                    return go;
                }
            }
            Msg::SideDragStart(tab) => {
                self.side.drag = Some(PinDrag {
                    tab,
                    origin: None,
                    dy: 0.,
                });
                // It opens on the press, like every other page.
                return self.update(Msg::Tab(tab));
            }
            Msg::SideDragMove(y) => {
                if let Some(d) = &mut self.side.drag {
                    let origin = *d.origin.get_or_insert(y);
                    d.dy = y - origin;
                }
            }
            Msg::SideDragEnd => {
                let Some(drag) = self.side.drag.take() else {
                    return Task::none();
                };
                if !drag.lifted() {
                    return Task::none();
                }
                let pins = self.c.ui.pins();
                let moved = dragged_pins(&pins, &drag);
                if moved != pins {
                    self.c.ui.sidebar_pins = Some(moved);
                    self.ui_dirty_at = Some(Instant::now());
                }
            }
            Msg::SideIcons(on) => {
                self.c.ui.sidebar_icons = on;
                self.side_search_open = false;
                self.ui_dirty_at = Some(Instant::now());
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// Take the cursor out of the search field.
    pub(super) fn side_blur(&mut self) -> Task<Msg> {
        self.side.set_focus(false);
        // Focusing an id nothing has leaves every field unfocused.
        iced::widget::operation::focus(iced::widget::Id::unique())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_pin_moves_it_by_whole_rows() {
        let pins = [Tab::LogTime, Tab::Focus, Tab::Vault];
        let drag = |dy| PinDrag {
            tab: Tab::LogTime,
            origin: Some(0.),
            dy,
        };
        assert!(!drag(3.).lifted());
        assert_eq!(dragged_pins(&pins, &drag(10.)), pins.to_vec());
        assert_eq!(
            dragged_pins(&pins, &drag(40.)),
            vec![Tab::Focus, Tab::LogTime, Tab::Vault]
        );
        // Past the end it stops at the end.
        assert_eq!(
            dragged_pins(&pins, &drag(500.)),
            vec![Tab::Focus, Tab::Vault, Tab::LogTime]
        );
    }
}
