//! Iced state & update handler for the Log Time tab.

use crate::app::{App, LogTimeStep, Modal, Msg, TimelineHalf};
use beaucold::logtime::{
    seat::current_unix_secs,
    store::{month_key, Store},
    watcher::ShutdownHandle,
    Snapshot,
};
use iced::Task;
use std::time::Instant;

pub struct LogTimeState {
    pub snap: Snapshot,
    pub shutdown: Option<ShutdownHandle>,
    /// When the Log time setup step last changed (for gentle slide-in).
    pub step_changed_at: Instant,
    /// When `week_start` last changed (for the Step 3 live bar morph animation).
    pub week_changed_at: Instant,
    /// Selected 12-hour timeline window (`None` = auto-follow current time of day).
    pub timeline_half: Option<TimelineHalf>,
}

impl LogTimeState {
    pub fn new(data_dir: &std::path::Path) -> Self {
        let now = current_unix_secs();
        let snap = match Store::open(data_dir) {
            Ok(store) => {
                let archived = store.load_recent_archived(now);
                let month = month_key(now);
                let admin = store.load_admin_month_mins(&month);
                beaucold::logtime::calc::compute_snapshot(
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
            timeline_half: None,
        }
    }
}

impl App {
    pub(super) fn handle_logtime(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::LogTimeUpdated(snap, handle) => {
                self.logtime.snap = *snap;
                self.logtime.shutdown = Some(handle);
            }
            Msg::LogTimeSetWeekStart(day) => {
                let d = day % 7;
                if self.c.week_start != d {
                    self.c.week_start = d;
                    self.logtime.week_changed_at = Instant::now();
                    self.save();
                }
            }
            Msg::LogTimeTimelineHalf(half) => {
                self.logtime.timeline_half = Some(half);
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
