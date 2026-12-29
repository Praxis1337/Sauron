//! Audit log, bug report, old-log cleanup.

use super::super::{desktop_clock, off_runtime, off_runtime_result, App, Msg};
use iced::Task;
use sauron::face::keyring;

impl App {
    pub(super) fn handle_logs(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::OldLogRemoved(result) => match result {
                Ok(true) => self.log(
                    "detailed_log_removed",
                    "The encrypted detailed log of earlier versions and its key were deleted: audit.log keeps the same entries.",
                ),
                Ok(false) => (),
                // Locked keyring or a file that won't go: tried again at the
                // next start, with nothing to say meanwhile.
                Err(e) if e == keyring::LOCKED => (),
                Err(e) => self.log(
                    "detailed_log_removed",
                    &format!("The old detailed log couldn't be deleted yet: {e}"),
                ),
            },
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
                                "Couldn't open a text editor. The activity log is at {}.",
                                path.display()
                            ))
                        }
                    }),
                    Msg::BackupOpened,
                );
            }
            Msg::BugReport => {
                let on = |ok: bool| if ok { "working" } else { "unavailable" };
                let mut status = vec![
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
                        if self.face_changed.is_some() {
                            "off, the saved face was changed outside Sauron"
                        } else if self.face_enrolled {
                            "set up"
                        } else {
                            "not set up"
                        }
                    ),
                    format!(
                        "Infrared camera, last face check: {}",
                        sauron::vault::face::camera_trace()
                            .unwrap_or_else(|| "none since Sauron started".into())
                    ),
                    format!(
                        "Encrypted folders: {} ({} unlocked now)",
                        self.c.encrypt_dirs.len(),
                        self.open_count()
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
                    format!("Island: {}", self.island_status()),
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
                    off_runtime_result("bug report", move || {
                        status.extend(desktop_clock::screens());
                        sauron::report::save(&paths, &status)
                    }),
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
                        |_| Msg::Nothing,
                    );
                }
                Err(e) => self.notice = e,
            },
            _ => unreachable!(),
        }
        Task::none()
    }
}
