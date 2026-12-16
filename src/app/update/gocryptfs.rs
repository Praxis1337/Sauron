//! The gocryptfs helper the vault runs on: installing, updating and
//! checking which version is there.

use super::super::{App, Msg};
use iced::Task;
use sauron::vault;

impl App {
    /// Installing, updating and checking gocryptfs.
    pub(super) fn handle_gocryptfs(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::InstallGocryptfs => {
                if self.installing_helper || self.update_busy {
                    return Task::none();
                }
                if vault::gocryptfs_path(&self.p).is_ok() {
                    self.helper_ready = true;
                    self.directory_setup();
                    return Task::none();
                }
                self.installing_helper = true;
                self.helper_updating = false;
                // A check still running from before is out of date now.
                self.helper_check += 1;
                self.helper_status = "Downloading and checking gocryptfs…".into();
                return self.install_gocryptfs_task();
            }
            Msg::UpdateGocryptfs => {
                if self.installing_helper || self.update_busy || self.busy {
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
                        self.helper_ready = vault::gocryptfs_path(&self.p).is_ok();
                        let verb = if updating { "Update" } else { "Installation" };
                        self.helper_status = format!("{verb} failed: {e}");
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
            }
            _ => unreachable!(),
        }
        Task::none()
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
