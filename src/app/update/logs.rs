use super::super::{halo, off_runtime, off_runtime_result, App, FaceCheck, Modal, Msg};
use iced::Task;
use sauron::{
    cli::Tab,
    face::keyring,
    vault::{self},
};
use std::time::Instant;
use zeroize::Zeroize;

impl App {
    pub(super) fn handle_logs(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::LogOpened(result) => {
                self.log_opening = false;
                match result {
                    Ok((writer, note)) => {
                        self.detailed_log = Some(writer);
                        self.log_status = "Recording.".into();
                        // Dated when Sauron started, before what was queued
                        // since, and not counted as something to read.
                        let started = self.started;
                        self.record_queued(
                            "detailed_log",
                            "Sauron started; this run's entries follow.",
                            started,
                        );
                        // Already counted as unread (or not, if silent) when queued.
                        for (kind, detail, when) in std::mem::take(&mut self.log_queue) {
                            self.record_queued(&kind, &detail, when);
                        }
                        if let Some((count, first, last)) = self.log_dropped.take() {
                            let format = "%Y-%m-%d %H:%M:%S";
                            self.record(
                                "detailed_log",
                                &format!(
                                    "{count} entries were lost while the keyring was locked, between {} and {}.",
                                    first.format(format),
                                    last.format(format)
                                ),
                            );
                        }
                        if let Some(note) = note {
                            self.entry(note.clone());
                            self.log("detailed_log", &note);
                        }
                        if std::mem::take(&mut self.profile_deferred) {
                            return self.secure_profile();
                        }
                    }
                    Err(e) if e == keyring::LOCKED => {
                        self.log_status = "Waiting for the login keyring. Up to 1,000 events stay in memory until it opens or Sauron quits.".into();
                    }
                    Err(e) => {
                        self.log_status = format!(
                            "Waiting for the keyring ({e}). Up to 1,000 events are kept until it opens."
                        );
                    }
                }
            }
            Msg::LogRetry => return self.open_log(keyring::Access::Background),
            Msg::LogUnlock if !self.busy => return self.open_log(keyring::Access::Interactive),
            Msg::LogUnlock => (),
            Msg::ShowLog => {
                // Opened from Settings → General → Help, at any time.
                if self.busy {
                    return Task::none();
                }
                self.log_report = None;
                self.open(Modal::DetailedLog);
            }
            Msg::OpenAuditLog => {
                let path = self.p.audit_log.clone();
                if !path.exists() {
                    let _ = self
                        .audit
                        .log_event("audit_log_opened", "Audit log created.");
                }
                return Task::perform(
                    off_runtime_result("audit log", move || {
                        let status = sauron::tools::command("xdg-open")
                            .arg(&path)
                            .status()
                            .map_err(|e| format!("Couldn't open a text editor: {e}"))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!(
                                "Couldn't open a text editor. The audit log is at {}.",
                                path.display()
                            ))
                        }
                    }),
                    Msg::BackupOpened,
                );
            }
            Msg::ClearLogAsk => {
                if self.log_report.is_some() && matches!(self.modal, Some(Modal::DetailedLog)) {
                    self.log_confirm_clear = true;
                }
            }
            Msg::ClearLogCancel => self.log_confirm_clear = false,
            Msg::ClearLog => {
                // Only from the open viewer, after the password or face check.
                if !self.log_confirm_clear || self.log_report.is_none() || self.busy {
                    return Task::none();
                }
                let Some(writer) = self.detailed_log.clone() else {
                    self.error = "The detailed log isn't open yet. Try again in a moment.".into();
                    return Task::none();
                };
                self.busy = true;
                return Task::perform(
                    off_runtime_result("detailed log", move || {
                        sauron::vault::log::remove_exports();
                        writer
                            .lock()
                            .map_err(|_| "The detailed log is busy.".to_string())?
                            .clear()
                            .map_err(|e| format!("Couldn't clear the detailed log: {e}"))
                    }),
                    Msg::LogCleared,
                );
            }
            Msg::LogCleared(result) => {
                self.busy = false;
                self.log_confirm_clear = false;
                match result {
                    Ok(()) => {
                        // The fresh log starts by saying so; that note alone
                        // doesn't turn the dot red.
                        self.record("log_cleared", "You cleared the detailed log.");
                        self.log_unread = 0;
                        self.log_report = None;
                        self.next();
                        self.notice = "Detailed log cleared.".into();
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::LogSetUpVault => {
                self.next();
                self.tab = Tab::Vault;
                self.tab_changed = Instant::now();
            }
            Msg::BugReport => {
                let on = |ok: bool| if ok { "working" } else { "unavailable" };
                let status = vec![
                    format!(
                        "Monitoring: {}",
                        if self.c.monitoring { "on" } else { "off" }
                    ),
                    format!("Remote logins: {}", on(!self.sessions_unavailable)),
                    format!("Programs: {}", on(!self.processes_unavailable)),
                    format!("Connections: {}", on(!self.tcp_unavailable())),
                    format!("Screenshots: {}", on(!self.screenshots_unavailable)),
                    format!("gocryptfs: {}", self.helper_status),
                    format!(
                        "Face unlock: {}",
                        if self.face_enrolled {
                            "set up"
                        } else {
                            "not set up"
                        }
                    ),
                    format!("Detailed log: {}", self.log_status),
                    format!(
                        "Encrypted folders: {} ({} unlocked now)",
                        self.c.encrypt_dirs.len(),
                        self.open_dirs.len()
                    ),
                    format!(
                        "Alert window: {}",
                        if self.alert_window_failed {
                            "failed to open (alerts use the in-app sheet)"
                        } else {
                            "working"
                        }
                    ),
                    format!(
                        "Camera: {}, microphone: {}",
                        if self.camera_in_use { "in use" } else { "idle" },
                        if self.microphone_in_use {
                            "in use"
                        } else {
                            "idle"
                        }
                    ),
                    format!(
                        "Eyes Comfort coat: {}",
                        match (self.eyes.overlay.running(), self.eyes.overlay.showing()) {
                            (false, _) => "unavailable",
                            (true, true) => "showing",
                            (true, false) => "off",
                        }
                    ),
                    format!(
                        "Log time: {:?}{}",
                        self.logtime.snap.current_source,
                        if self.logtime.snap.currently_locked {
                            ", locked"
                        } else {
                            ""
                        }
                    ),
                    format!(
                        "Share: {}, {} nearby",
                        if self.share.receiving {
                            "receiving on"
                        } else {
                            "receiving off"
                        },
                        self.share.peers.len()
                    ),
                    format!(
                        "Updates: {} channel{}",
                        self.c.update_channel.name(),
                        match &self.update_failed {
                            Some(e) => format!(", last attempt failed: {e}"),
                            None if self.update_status.is_empty() => String::new(),
                            None => format!(", last check: {}", self.update_status),
                        }
                    ),
                ];
                let paths = self.p.clone();
                return Task::perform(
                    off_runtime_result("bug report", move || sauron::report::save(&paths, &status)),
                    Msg::BugReportSaved,
                );
            }
            Msg::BugReportSaved(result) => match result {
                Ok(path) => {
                    self.notice = format!("Opened bug report at {}.", path.display());
                    // Open it in the text editor, to read and check it.
                    return Task::perform(
                        off_runtime("show bug report", move || {
                            let _ = sauron::tools::command("xdg-open").arg(path).status();
                        }),
                        |_| Msg::Frame,
                    );
                }
                Err(e) => self.notice = e,
            },
            Msg::LogInEditor => {
                let Some(report) = self.log_report.clone() else {
                    return Task::none();
                };
                return Task::perform(
                    off_runtime_result("detailed log", move || {
                        let path = sauron::vault::log::export_for_reading(&report)?;
                        let status = sauron::tools::command("xdg-open")
                            .arg(&path)
                            .status()
                            .map_err(|e| format!("Couldn't open a text editor: {e}"))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!(
                                "Couldn't open a text editor. The log is at {}.",
                                path.display()
                            ))
                        }
                    }),
                    Msg::LogOpenedInEditor,
                );
            }
            Msg::LogOpenedInEditor(result) => {
                if let Err(e) = result {
                    self.error = e;
                }
            }
            Msg::LogFace => {
                if self.busy || !matches!(self.modal, Some(Modal::DetailedLog)) {
                    return Task::none();
                }
                self.camera_on = vault::face::camera_on();
                if !self.camera_on {
                    self.error = vault::face::CAMERA_OFF.into();
                    return Task::none();
                }
                self.busy = true;
                self.pass.zeroize();
                self.error = self.camera_prompt("Look at your infrared camera.");
                self.set_halo(halo::Kind::Looking, FaceCheck::Confirm);
                let paths = self.p.clone();
                let audit = self.audit.clone();
                return Task::perform(
                    off_runtime_result("detailed log", move || {
                        sauron::vault::log::show_with_face(&paths, Some(&audit))
                    }),
                    Msg::LogShown,
                );
            }
            Msg::LogShown(result) => {
                self.busy = false;
                match result {
                    Ok(report) => {
                        self.pass.zeroize();
                        self.halo = None;
                        self.error.clear();
                        self.log_report = Some(report);
                        // Seen: the status dot goes back to green.
                        self.log_unread = 0;
                    }
                    Err(e) => {
                        self.error = e;
                        self.halo_failed();
                    }
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }
}
