//! Core App plumbing: settings save, audit log, sheet open/next, theme and
//! motion choice, coverage flags.

use super::{off_runtime_result, App, Modal, Msg};
use iced::Task;
use sauron::{config::ThemeMode, net_watch::Watch, vault};
use std::time::Instant;
use zeroize::Zeroize;

impl App {
    /// Reduce motion: the person's choice, or GNOME's when they made none.
    pub(super) fn calm(&self) -> bool {
        self.c.reduce_motion.unwrap_or(self.system_calm)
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
        if let Err(e) = self.audit.log_event(event, detail) {
            self.notice = format!("Audit log: {e}");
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
    pub(super) fn open(&mut self, m: Modal) {
        if matches!(m, Modal::FaceSettings | Modal::FaceSetup(_)) {
            self.face_enrolled = vault::face::enrolled(&self.p);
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
        self.no_backup_asked = false;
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
        self.logtime.selected_days_ago = None;
        self.unlock_only = None;
        self.close_pids.clear();
        self.remove_damaged = None;
        self.current_password.zeroize();
        self.pass.zeroize();
        self.again.zeroize();
        self.phone = None;
        self.halo = None;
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
        if self.modal.is_none()
            && std::mem::take(&mut self.update_prompt)
            && self.update_release.is_some()
        {
            self.open(Modal::Update);
        }
    }
    pub(super) fn save(&mut self) {
        self.notice = match self.c.save_atomic(&self.p) {
            Ok(()) => "Settings saved".into(),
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
    /// Everything that waits to be written, written now: settings, Focus
    /// tasks and notes, and the Log time checkpoint. Run before Sauron exits.
    pub(super) fn flush_before_exit(&mut self) {
        if self.ui_dirty_at.take().is_some() {
            self.save();
        }
        self.focus_flush_now();
        sauron::vault::flush_open_mounts(&self.p);
        if let Some(h) = &self.logtime.shutdown {
            h.flush_checkpoint();
        }
    }
    /// Start the connection watcher afresh (every connection counts as new).
    pub(super) fn reset_watch(&mut self) {
        *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Watch::default();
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
        (self.tcp_enabled() && self.tcp_unavailable())
            || self.sessions_unavailable
            || (self.c.watch_processes && (self.processes_unavailable || self.processes_hidden))
            || (self.c.screenshot_alerts && self.screenshots_unavailable)
    }
}
