//! Iced state & update handler for the Log Time tab.

use crate::app::{App, Msg};
use beaucold::logtime::{
    seat::current_unix_secs,
    store::{month_key, Store},
    watcher::ShutdownHandle,
    Snapshot,
};
use iced::Task;

pub struct LogTimeState {
    pub snap: Snapshot,
    pub shutdown: Option<ShutdownHandle>,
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
        Self {
            snap,
            shutdown: None,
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
                    self.save();
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }
}
