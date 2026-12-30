//! The gocryptfs helper the vault runs on: installing, updating and
//! checking which version is there.

use super::super::{App, Modal, Msg};
use iced::Task;
use sauron::vault;

impl App {
    /// Installing, updating and checking gocryptfs.
    pub(super) fn handle_gocryptfs(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::InstallGocryptfs => {
                if self.installing_helper || self.update_blocks() {
                    return Task::none();
                }
                if vault::gocryptfs_path(&self.p).is_ok() {
                    // It's fine now, as after following a notice's advice:
                    // look again, so the notice goes.
                    self.helper_ready = true;
                    self.directory_setup();
                    return self.check_gocryptfs();
                }
                self.installing_helper = true;
                self.helper_updating = false;
                // A check still running from before is out of date now.
                self.helper_check += 1;
                self.helper_status = "Downloading and checking gocryptfs…".into();
                return self.install_gocryptfs_task();
            }
            Msg::UpdateGocryptfs => {
                if self.installing_helper || self.update_blocks() || self.busy {
                    return Task::none();
                }
                self.installing_helper = true;
                self.helper_updating = true;
                self.helper_check += 1;
                self.helper_status = "Updating gocryptfs…".into();
                return self.install_gocryptfs_task();
            }
            Msg::GocryptfsInstalled(result) => {
                let updating = std::mem::take(&mut self.helper_updating);
                self.installing_helper = false;
                match result {
                    Ok(message) => {
                        self.helper_ready = true;
                        self.helper_status = message;
                        if !updating {
                            if self.modal.is_some() {
                                self.setup_pending = true;
                            } else {
                                self.directory_setup();
                            }
                        }
                        return self.check_gocryptfs();
                    }
                    Err(e) => {
                        let verb = if updating && self.helper_ready {
                            "Update"
                        } else {
                            "Installation"
                        };
                        self.helper_ready = vault::gocryptfs_path(&self.p).is_ok();
                        self.helper_status = format!("{verb} failed: {e}");
                        self.log("gocryptfs_install_failed", &format!("{verb} failed: {e}"));
                    }
                }
            }
            Msg::GocryptfsChecked(check, status) => {
                if self.installing_helper || check != self.helper_check {
                    return Task::none();
                }
                let min = vault::MIN_GOCRYPTFS_VERSION;
                let min_str = format!("{}.{}.{}", min.0, min.1, min.2);
                self.helper_refused = None;
                match status {
                    vault::GocryptfsStatus::Ready {
                        path,
                        version,
                        update_available,
                    } => {
                        self.set_helper(
                            true,
                            false,
                            version,
                            update_available,
                            update_available.is_some(),
                        );
                        self.helper_status = match (version, update_available) {
                            (Some(v), Some(next)) => {
                                format!("gocryptfs {v} · {next} available ({})", path.display())
                            }
                            (Some(v), None) => format!("gocryptfs {v} · {}", path.display()),
                            (None, _) => format!("Using {}", path.display()),
                        };
                    }
                    vault::GocryptfsStatus::Unreadable {
                        path,
                        error,
                        update_available,
                    } => {
                        self.set_helper(
                            true,
                            false,
                            None,
                            update_available,
                            update_available.is_some(),
                        );
                        self.helper_status = match update_available {
                            Some(next) => format!(
                                "Couldn't read the gocryptfs version ({error}) · {next} available · {}",
                                path.display()
                            ),
                            None => format!(
                                "Couldn't read the gocryptfs version ({error}) · {}",
                                path.display()
                            ),
                        };
                    }
                    vault::GocryptfsStatus::Outdated {
                        path,
                        version,
                        update_available,
                    } => {
                        self.set_helper(
                            true,
                            true,
                            Some(version),
                            update_available,
                            update_available.is_some(),
                        );
                        self.helper_status = match update_available {
                            Some(next) => format!(
                                "gocryptfs {version} is outdated ({min_str}+ recommended; {next} available)"
                            ),
                            None => format!(
                                "gocryptfs {version} is outdated ({min_str}+ recommended) · {}",
                                path.display()
                            ),
                        };
                    }
                    vault::GocryptfsStatus::Refused {
                        reason,
                        can_install,
                    } => {
                        self.set_helper(false, false, None, None, can_install);
                        self.helper_status = reason.clone();
                        self.helper_refused = Some(reason.clone());
                        self.log("gocryptfs_refused", &reason);
                    }
                    vault::GocryptfsStatus::Missing {
                        reason,
                        can_install,
                    } => {
                        self.set_helper(false, false, None, None, can_install);
                        self.helper_status = reason;
                    }
                }
                return self.auto_update_gocryptfs();
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// Anyone who has encrypted folders, or is setting them up, gets the
    /// gocryptfs Sauron pins without being asked: a missing copy, or one
    /// older than the pinned release (a system 1.8.0, say), is replaced by it.
    /// A refused copy is left for the person to decide. Tried once a run;
    /// Settings keeps its button for another try.
    pub(in crate::app) fn auto_update_gocryptfs(&mut self) -> Task<Msg> {
        let setting_up = matches!(self.modal, Some(Modal::BrowserSetup(_)));
        let needed = self.helper_update.is_some()
            || (!self.helper_ready && self.helper_can_install && self.helper_refused.is_none());
        if !needed
            || self.helper_auto_tried
            || self.installing_helper
            || self.update_blocks()
            || !(setting_up || self.has_encrypted_folders())
        {
            return Task::none();
        }
        self.helper_auto_tried = true;
        self.installing_helper = true;
        // Never opens the setup on its own when done, unlike Install.
        self.helper_updating = true;
        self.helper_check += 1;
        self.helper_status = if self.helper_ready {
            "Updating gocryptfs…".into()
        } else {
            "Downloading and checking gocryptfs…".into()
        };
        self.install_gocryptfs_task()
    }

    /// Download and install gocryptfs off the UI thread.
    fn install_gocryptfs_task(&self) -> Task<Msg> {
        let paths = self.p.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || vault::install_gocryptfs(&paths))
                    .await
                    .map_err(|e| e.to_string())?
            },
            Msg::GocryptfsInstalled,
        )
    }

    /// What the last check found about the gocryptfs helper; the status
    /// line is set by the caller.
    fn set_helper(
        &mut self,
        ready: bool,
        outdated: bool,
        version: Option<vault::GocryptfsVersion>,
        update: Option<vault::GocryptfsVersion>,
        can_install: bool,
    ) {
        self.helper_ready = ready;
        self.helper_outdated = outdated;
        self.helper_version = version;
        self.helper_update = update;
        self.helper_can_install = can_install;
    }
}
