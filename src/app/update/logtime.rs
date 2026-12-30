//! Iced state & update handler for the Log Time tab.

use crate::app::{types::LogRange, App, LogTimeStep, Modal, Msg, TimelineView};
use iced::Task;
use sauron::logtime::{
    seat::current_unix_secs,
    store::{month_key, Store},
    watcher::ShutdownHandle,
    Saving, Snapshot,
};
use std::time::Instant;

pub struct LogTimeState {
    pub snap: Snapshot,
    pub shutdown: Option<ShutdownHandle>,
    /// When the Log time setup step last changed (for gentle slide-in).
    pub step_changed_at: Instant,
    /// When `week_start` last changed (for the Step 3 live bar morph animation).
    pub week_changed_at: Instant,
    /// Selected timeline range (`None` = the session view).
    pub timeline_view: Option<TimelineView>,
    /// The week bar whose duration is visible on hover.
    pub hover_bar: Option<usize>,
    /// The week start the chart is morphing away from (see `week_changed_at`).
    pub week_from: u8,
    /// The timeline range being slid away from, and when the switch happened.
    pub view_from: TimelineView,
    pub view_changed_at: Instant,
    pub range: LogRange,
    /// Day inspected in the session sheet, relative to the current snapshot.
    pub selected_days_ago: Option<u8>,
    /// The worst the person was told about saving, until it's fine again.
    pub told: Saving,
}

impl LogTimeState {
    /// Keep day labels and their data on the same date until the watcher
    /// publishes its first snapshot after midnight.
    pub fn calendar_date(&self) -> chrono::NaiveDate {
        use chrono::{Local, TimeZone};
        if self.snap.as_of > 0 {
            if let Some(at) = Local.timestamp_opt(self.snap.as_of, 0).single() {
                return at.date_naive();
            }
        }
        Local::now().date_naive()
    }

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
            range: LogRange::Week,
            selected_days_ago: None,
            told: Saving::Fine,
        }
    }
}

impl App {
    // Every popup gets the blurred page behind it (see `sync_backdrop`).
    fn open_log_sheet(&mut self, modal: Modal) -> Task<Msg> {
        self.open(modal);
        Task::none()
    }

    /// Say once when the hours can't be saved, or soon won't be.
    fn tell_saving(&mut self) -> Task<Msg> {
        let saving = self.logtime.snap.saving;
        if saving == Saving::Fine {
            self.logtime.told = saving;
            self.desktop_clock.space = None;
        }
        if saving <= self.logtime.told {
            return Task::none();
        }
        self.logtime.told = saving;
        self.island_space()
    }

    pub(super) fn handle_logtime(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::LogTimeUpdated(snap, handle) => {
                let was_locked = self.logtime.snap.currently_locked;
                let now_locked = snap.currently_locked;
                let old_date = self.logtime.calendar_date();
                self.logtime.snap = *snap;
                if self.logtime.calendar_date() != old_date
                    && matches!(self.modal, Some(Modal::LogTimeDay))
                {
                    // Never silently switch the inspected date as days_ago advances.
                    self.next();
                }
                self.logtime.shutdown = Some(handle);
                self.clock_anchor();
                if !was_locked && now_locked {
                    self.clear_pass_grace();
                }
                return self.tell_saving();
            }
            Msg::LogTimeNotKept => {
                self.logtime.snap.saving = Saving::Failed;
                return self.tell_saving();
            }
            Msg::LogTimeSetWeekStart(day) => {
                let d = day % 7;
                if self.c.week_start != d {
                    self.logtime.week_from = self.c.week_start;
                    self.c.week_start = d;
                    self.clock_anchor();
                    self.logtime.week_changed_at = Instant::now();
                    self.save();
                }
            }
            Msg::LogTimeHoverBar(bar, true) => self.logtime.hover_bar = Some(bar),
            // The one it went to may have said so first.
            Msg::LogTimeHoverBar(bar, false) => {
                self.logtime.hover_bar.take_if(|lit| *lit == bar);
            }
            Msg::LogTimeTimelineView(view) => {
                let current = self.logtime.timeline_view.unwrap_or(TimelineView::Session);
                if current != view {
                    self.segment_moved = Some((
                        "log-session",
                        usize::from(current == TimelineView::FullDay),
                        Instant::now(),
                    ));
                    self.logtime.view_from = current;
                    self.logtime.view_changed_at = Instant::now();
                }
                self.logtime.timeline_view = Some(view);
            }
            Msg::LogTimeSelectDay(day) => {
                let selected = day.filter(|a| (1..=30).contains(a));
                if matches!(self.modal, Some(Modal::LogTimeDay))
                    && self.logtime.selected_days_ago == selected
                {
                    self.next();
                    return Task::none();
                }
                if self.modal.is_some() {
                    return Task::none();
                }
                self.logtime.selected_days_ago = selected;
                self.logtime.timeline_view = None;
                self.logtime.view_from = TimelineView::Session;
                return self.open_log_sheet(Modal::LogTimeDay);
            }
            Msg::LogTimeRange(range) => {
                if self.logtime.range != range {
                    let from = self.logtime.range == LogRange::Month;
                    if from != (range == LogRange::Month) {
                        self.segment_moved = Some(("log-range", usize::from(from), Instant::now()));
                    }
                    self.logtime.range = range;
                    self.logtime.hover_bar = None;
                    self.logtime.week_changed_at = Instant::now();
                }
            }
            Msg::LogTimeClock => return self.open_log_sheet(Modal::LogTimeClock),
            Msg::LogTimeHistory { previous, index } => {
                let sheet = Modal::LogTimeHistory {
                    previous,
                    index: index.map(|i| i.min(6)),
                };
                if let Some(Modal::LogTimeHistory { previous: old, .. }) = self.modal {
                    if old != previous {
                        self.segment_moved =
                            Some(("log-history", usize::from(old), Instant::now()));
                    }
                    self.modal = Some(sheet);
                } else {
                    return self.open_log_sheet(sheet);
                }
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
