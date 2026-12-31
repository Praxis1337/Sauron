//! Core App plumbing: settings save, audit log, sheet open/next, theme and
//! motion choice, coverage flags.

use super::{off_runtime_result, App, Modal, Msg};
use iced::Task;
use sauron::{config::ThemeMode, net_watch::Watch, vault};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{mpsc, Mutex},
    time::Instant,
};
use zeroize::Zeroize;

/// One job for a [`Worker`].
type Job = Box<dyn FnOnce() + Send>;

/// One long-lived thread for a small job that comes back every few seconds
/// (reading the vault's state, looking for a protected browser). Like
/// `off_runtime`, the work stays off Tokio's blocking pool, so quitting
/// never waits for it; unlike it, no new thread is started each time. Its
/// jobs run one after another, so it suits jobs that don't overlap anyway.
pub(super) struct Worker {
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
}

impl Worker {
    /// A worker whose thread starts with its first job.
    pub(super) const fn new() -> Self {
        Self {
            jobs: Mutex::new(None),
        }
    }

    /// Run `f` on the worker's thread.
    pub(super) async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.send(Box::new(move || {
            let _ = tx.send(f());
        }))?;
        rx.await.map_err(|e| e.to_string())
    }

    fn send(&self, job: Job) -> Result<(), String> {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let job = match jobs.as_ref() {
            Some(sender) => match sender.send(job) {
                Ok(()) => return Ok(()),
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        // The first job, or the thread is gone: start it.
        let (sender, receiver) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name(sauron::THREAD_NAME.into())
            .spawn(move || {
                // A job that panics loses its answer (its caller hears an
                // error), not the thread.
                for job in receiver {
                    let _ = catch_unwind(AssertUnwindSafe(job));
                }
            })
            .map_err(|e| e.to_string())?;
        sender.send(job).map_err(|e| e.to_string())?;
        *jobs = Some(sender);
        Ok(())
    }
}

impl App {
    /// Reduce motion: GNOME's animations are turned off, so things change in
    /// place in Sauron too.
    pub(super) fn calm(&self) -> bool {
        self.system_calm
    }

    pub(super) fn appearance(&self) -> ThemeMode {
        if self.c.theme == ThemeMode::System {
            self.system_theme
        } else {
            self.c.theme
        }
    }
    /// Add an entry to `audit.log`.
    pub(super) fn log(&mut self, event: &str, detail: &str) {
        if let Some(waiting) = &mut self.log_waiting {
            waiting.push((event.to_owned(), detail.to_owned()));
            return;
        }
        if let Err(e) = self.audit.log_event(event, detail) {
            self.notice = format!("The activity log can't be saved: {e}");
        }
    }
    /// What's logged from now on waits for [`Self::log_together`], in the
    /// same message: someone guessing passwords brings dozens of lines at
    /// once, and each alone waits for the disk.
    pub(super) fn log_waits(&mut self) {
        self.log_waiting.get_or_insert_default();
    }
    pub(super) fn log_together(&mut self) {
        let lines = self.log_waiting.take().unwrap_or_default();
        if let Err(e) = self.audit.log_events(&lines) {
            self.notice = format!("The activity log can't be saved: {e}");
        }
    }
    /// Delete what the encrypted detailed log of earlier versions left.
    pub(super) fn remove_old_log(&self) -> Task<Msg> {
        let paths = self.p.clone();
        Task::perform(
            off_runtime_result("old detailed log", move || {
                let runtime = sauron::instance::folder().ok();
                vault::remove_old_log(&paths, runtime.as_deref())
            }),
            Msg::OldLogRemoved,
        )
    }
    /// Read again whether a face is enrolled, and with which models.
    pub(super) fn refresh_face(&mut self) {
        self.face_enrolled = vault::face::enrolled(&self.p);
        self.face_old = vault::face::enrolled_with_old_models(&self.p);
        self.read_face_change();
    }
    /// Save the settings without a word: nobody asked to save, so no
    /// "Settings saved" over whatever the page says now. A write that fails
    /// shows.
    pub(super) fn save_quietly(&mut self) {
        if let Err(e) = self.c.save_atomic(&self.p) {
            self.notice = e.to_string();
        }
    }
    /// An island setting is about to change: its switch slides over, or its
    /// chosen part does.
    pub(super) fn clock_slides(&mut self, change: super::desktop_clock::Change) {
        use super::desktop_clock::Change;
        use sauron::config::{ClockPrefs, TimerShows};
        let now = Instant::now();
        if let Some(id) = change.switch() {
            self.flipped = Some((id.into(), now));
        }
        let p = self.c.desktop_clock;
        self.segment_moved = match change {
            Change::Shows(_) => TimerShows::ALL
                .iter()
                .position(|v| *v == p.shows)
                .map(|at| ("clock.shows", at, now)),
            Change::NeedWeekdays(_) => Some(("clock.weekdays", usize::from(p.need_weekdays), now)),
            Change::Warn(_) => ClockPrefs::WARN_CHOICES
                .iter()
                .position(|v| *v == p.warn_secs)
                .map(|at| ("clock.warn", at, now)),
            _ => return,
        };
    }
    pub(super) fn open(&mut self, m: Modal) {
        if matches!(m, Modal::FaceSettings | Modal::FaceSetup(_)) {
            self.refresh_face();
        }
        // Something asks over What's new (a protected browser opened from
        // GNOME): it makes way, and comes back after if it wasn't seen.
        if self.welcome.as_ref().is_some_and(|w| w.news) {
            self.drop_tour();
        }
        if !matches!(m, Modal::ForgetFace | Modal::FaceSetup(_)) {
            self.face_again = false;
        }
        self.phone_enrolled = vault::phone::enrolled(&self.p);
        if Self::uses_camera(Some(&m)) {
            self.camera_on = vault::face::camera_on();
        }
        self.current_password.zeroize();
        self.pass.zeroize();
        self.again.zeroize();
        self.error.clear();
        self.opened = Instant::now();
        self.palette = None;
        self.palette_closing = None;
        self.phone = None;
        self.halo = None;
        self.face_done = None;
        // The page hears nothing of the pointer behind it.
        (self.home.hover, self.logtime.hover_bar) = (None, None);
        // Nor is a menu of it what Esc closes first.
        (self.focus.new_menu, self.focus.context) = (false, None);
        (self.focus.drag, self.focus.note_drag) = (None, None);
        self.ask.reset();
        if let Modal::ShareVaultEnroll(folder) = &m {
            // Read once: a file arriving meanwhile must not move the field.
            self.ask.had_files =
                std::fs::read_dir(folder).is_ok_and(|mut files| files.next().is_some());
        }
        self.face_facts = false;
        self.confirm_waiting = false;
        self.erase_confirm.clear();
        self.close_pids.clear();
        self.remove_damaged = None;
        self.discord_copied_at = None;
        // Another sheet over an item's unlock: it's no longer that item's.
        if !self.unlock_item_starting {
            self.unlock_only = None;
        }
        self.modal = Some(m);
    }
    pub(super) fn next(&mut self) {
        self.question_leaves();
        self.logtime.selected_days_ago = None;
        self.unlock_only = None;
        self.close_pids.clear();
        self.remove_damaged = None;
        self.current_password.zeroize();
        self.pass.zeroize();
        self.again.zeroize();
        self.phone = None;
        self.halo = None;
        self.confirm_waiting = false;
        super::halo::forget();
        if !self.ask.leaving() {
            super::signs::forget();
        }
        self.face_again = false;
        self.modal = None;
        self.error.clear();
        if std::mem::take(&mut self.setup_pending) {
            self.directory_setup();
            if self.modal.is_some() {
                return;
            }
        }
        if self.c.auto_alert_modal && self.alert_window_failed {
            if let Some(warning) = self.pending.pop_front() {
                self.open(warning);
            }
        }
        // A browser's question asked while another popup was open, if its
        // lock still names another computer.
        if self.modal.is_none() {
            if let Some(ask) = self
                .pending_lock_ask
                .take()
                .and_then(|ask| self.still_locked_elsewhere(ask))
            {
                self.open(ask);
            }
        }
    }
    pub(super) fn save(&mut self) {
        self.notice = match self.c.save_atomic(&self.p) {
            Ok(()) => super::said::SAVED.into(),
            Err(e) => e.to_string(),
        };
    }
    pub(super) fn active(&self) -> bool {
        self.c.monitoring
            && (self.c.watch_sessions
                || self.c.watch_processes
                || self.tcp_enabled()
                || self.c.device_alerts
                || self.c.screenshot_alerts)
    }
    /// Everything that waits to be written, written now: settings, the
    /// ignored connections' count, Focus tasks and notes, and the Log time
    /// checkpoint. Run before Sauron exits.
    pub(super) fn flush_before_exit(&mut self) {
        if self.ui_dirty_at.take().is_some() {
            self.save();
        }
        self.write_ignored();
        self.focus_flush_now();
        sauron::vault::flush_open_mounts(&self.p);
        if let Some(h) = &self.logtime.shutdown {
            h.flush_checkpoint();
        }
    }
    /// Start the connection watcher afresh (every connection counts as new).
    pub(super) fn reset_watch(&mut self) {
        *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Watch::default();
        self.someone_connected = false;
    }
    /// A connection table can't be read right now.
    pub(super) fn tcp_unavailable(&self) -> bool {
        self.watch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unavailable
            .contains(&true)
    }
    pub(super) fn tcp_enabled(&self) -> bool {
        self.c.watch_vnc
            || self.c.watch_ssh
            || self.c.watch_tools
            || !self.c.custom_ports.is_empty()
    }
    pub(super) fn limited_coverage(&self) -> bool {
        (0..3).any(|area| self.limited_area(area))
    }
    /// Some of this area's checks (by its place in Monitor) can't run on
    /// this post.
    pub(super) fn limited_area(&self, area: usize) -> bool {
        match area {
            0 => (self.tcp_enabled() && self.tcp_unavailable()) || self.sessions_unavailable,
            1 => self.c.watch_processes && (self.processes_unavailable || self.processes_hidden),
            _ => self.c.screenshot_alerts && self.screenshots_unavailable,
        }
    }
}
