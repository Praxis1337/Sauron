//! Iced state & update handler for the Log Time tab.

use crate::app::{App, LogTimeStep, Modal, Msg, TimelineView};
use iced::Task;
use sauron::logtime::{
    seat::current_unix_secs,
    store::{month_key, Store},
    watcher::ShutdownHandle,
    Snapshot,
};
use std::time::Instant;

pub struct LogTimeState {
    pub snap: Snapshot,
    pub shutdown: Option<ShutdownHandle>,
    /// When the Log time setup step last changed (for gentle slide-in).
    pub step_changed_at: Instant,
    /// When `week_start` last changed (for the Step 3 live bar morph animation).
    pub week_changed_at: Instant,
    /// Selected Today timeline range (`None` = the session view).
    pub timeline_view: Option<TimelineView>,
    /// The week bar under the mouse, brightened while its tooltip shows.
    pub hover_bar: Option<usize>,
    /// The week start the chart is morphing away from (see `week_changed_at`).
    pub week_from: u8,
    /// The timeline range being slid away from, and when the switch happened.
    pub view_from: TimelineView,
    pub view_changed_at: Instant,
    /// The stat card under the mouse (`0` Today, `1` week, `2` month).
    pub hover_card: Option<u8>,
    /// Selected past day to inspect in the timeline (`Some(1..=6)` = `days_ago`, `None` = Today).
    pub selected_days_ago: Option<u8>,
}

impl LogTimeState {
    pub fn new(data_dir: &std::path::Path, week_start: u8) -> Self {
        let now = current_unix_secs();
        let snap = match Store::open(data_dir) {
            Ok(store) => {
                let archived = store.load_recent_archived(now);
                let month = month_key(now);
                let admin = store.load_admin_month_mins(&month);
                sauron::logtime::calc::compute_snapshot(
                    &archived,
                    None,
                    now,
                    store.events_log.clone(),
                    admin,
                )
            }
            Err(_) => Snapshot::default(),
        };
        let now_inst = Instant::now();
        Self {
            snap,
            shutdown: None,
            step_changed_at: now_inst,
            week_changed_at: now_inst,
            timeline_view: None,
            hover_bar: None,
            week_from: week_start % 7,
            view_from: TimelineView::Session,
            view_changed_at: now_inst,
            hover_card: None,
            selected_days_ago: None,
        }
    }
}

impl App {
    pub(super) fn handle_logtime(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::LogTimeUpdated(snap, handle) => {
                let was_locked = self.logtime.snap.currently_locked;
                let now_locked = snap.currently_locked;
                self.logtime.snap = *snap;
                self.logtime.shutdown = Some(handle);
                if !was_locked && now_locked {
                    self.clear_pass_grace();
                }
            }
            Msg::LogTimeSetWeekStart(day) => {
                let d = day % 7;
                if self.c.week_start != d {
                    self.logtime.week_from = self.c.week_start;
                    self.c.week_start = d;
                    self.logtime.week_changed_at = Instant::now();
                    self.save();
                }
            }
            Msg::LogTimeHoverBar(bar) => {
                self.logtime.hover_bar = bar;
            }
            Msg::LogTimeTimelineView(view) => {
                let current = self.logtime.timeline_view.unwrap_or(TimelineView::Session);
                if current != view {
                    self.logtime.view_from = current;
                    self.logtime.view_changed_at = Instant::now();
                }
                self.logtime.timeline_view = Some(view);
            }
            Msg::LogTimeSelectDay(day) => {
                let next = day.filter(|&a| (1..=6).contains(&a));
                // Clicking the already-selected past day toggles back to Today.
                self.logtime.selected_days_ago = if self.logtime.selected_days_ago == next {
                    None
                } else {
                    next
                };
                self.logtime.view_from =
                    self.logtime.timeline_view.unwrap_or(TimelineView::Session);
                self.logtime.view_changed_at = Instant::now();
            }
            Msg::LogTimeHoverCard(card) => {
                self.logtime.hover_card = card;
            }
            Msg::LogTimeShowSetup => {
                self.logtime.step_changed_at = Instant::now();
                self.logtime.week_changed_at = Instant::now();
                self.open(Modal::LogTimeSetup(LogTimeStep::HowItWorks));
            }
            Msg::LogTimeStepNext => {
                if let Some(Modal::LogTimeSetup(step)) = self.modal {
                    let next = match step {
                        LogTimeStep::HowItWorks => Some(LogTimeStep::Limitations),
                        LogTimeStep::Limitations => {
                            self.logtime.week_changed_at = Instant::now();
                            Some(LogTimeStep::WeekStart)
                        }
                        LogTimeStep::WeekStart => None,
                    };
                    if let Some(next_step) = next {
                        self.logtime.step_changed_at = Instant::now();
                        self.modal = Some(Modal::LogTimeSetup(next_step));
                    } else {
                        return self.handle_logtime(Msg::LogTimeSetupDone);
                    }
                }
            }
            Msg::LogTimeStepBack => {
                if let Some(Modal::LogTimeSetup(step)) = self.modal {
                    let prev = match step {
                        LogTimeStep::HowItWorks => None,
                        LogTimeStep::Limitations => Some(LogTimeStep::HowItWorks),
                        LogTimeStep::WeekStart => Some(LogTimeStep::Limitations),
                    };
                    if let Some(prev_step) = prev {
                        self.logtime.step_changed_at = Instant::now();
                        self.modal = Some(Modal::LogTimeSetup(prev_step));
                    }
                }
            }
            Msg::LogTimeSetupDone => {
                if !self.c.logtime_setup_seen {
                    self.c.logtime_setup_seen = true;
                    self.save();
                }
                if matches!(self.modal, Some(Modal::LogTimeSetup(_))) {
                    self.next();
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }
}
