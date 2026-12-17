//! Self-update: checking for a new Sauron, the update popup, and
//! installing a release.

use super::super::{check_updates, on_window, prepare_banner, App, Modal, Msg};
use iced::Task;
use std::time::Instant;

impl App {
    /// Checking for, offering and installing Sauron updates.
    pub(super) fn handle_updates(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::AskDevBuilds => {
                self.confirm_dev_builds = self.c.update_channel == sauron::updates::Channel::Stable;
            }
            Msg::CheckUpdates => {
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_failed = None;
                self.update_anim_at = Instant::now();
                self.update_checking = true;
                self.update_release = None;
                self.update_banner = None;
                self.update_status = "Checking for updates…".into();
                return check_updates(false, self.c.update_channel);
            }
            Msg::ShowUpdates => {
                self.open(Modal::Update);
                // Nothing known yet: look right away.
                if self.update_release.is_none() && self.update_status.is_empty() {
                    return self.update(Msg::CheckUpdates);
                }
            }
            Msg::AutoCheckUpdates => {
                // Never interrupt a manual check or an install in progress.
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_checking = true;
                return check_updates(true, self.c.update_channel);
            }
            Msg::UpdatesChecked(auto, channel, result) => {
                self.update_checking = false;
                if channel != self.c.update_channel {
                    return self.update(Msg::CheckUpdates);
                }
                self.update_anim_at = Instant::now();
                if let Err(error) = &result {
                    if !auto {
                        self.update_failed = Some(error.clone());
                    }
                }
                if result.is_ok() {
                    self.update_checked_at = Some(Instant::now());
                }
                match result {
                    Ok(Some(release)) => {
                        self.update_status = format!("Version {} is available", release.version);
                        let ask = !auto || self.update_skipped != Some(release.build);
                        self.update_banner = release.banner.as_deref().and_then(prepare_banner);
                        self.update_release = Some(release);
                        if ask {
                            if self.modal.is_none() {
                                self.open(Modal::Update);
                            } else if !matches!(self.modal, Some(Modal::Update)) {
                                self.update_prompt = true;
                            }
                        }
                    }
                    Ok(None) => {
                        self.update_release = None;
                        self.update_banner = None;
                        self.update_status = "Up to date".into();
                    }
                    // Background checks fail quietly (offline, local build…).
                    Err(error) if !auto => self.update_status = error,
                    Err(_) => {}
                }
            }
            Msg::UpdateLater => {
                // Only when the popup can close, so the skip never half-acts.
                if !self.busy && !self.update_busy {
                    self.update_skipped = self.update_release.as_ref().map(|r| r.build);
                    return self.update(Msg::Close);
                }
            }
            Msg::DownloadUpdate => {
                if self.busy || self.installing_helper || self.update_busy || self.update_checking {
                    return Task::none();
                }
                if let Some(release) = self.update_release.clone() {
                    self.update_busy = true;
                    self.update_failed = None;
                    self.update_anim_at = Instant::now();
                    self.update_status = "Downloading and checking the signature…".into();
                    let stage = std::sync::Arc::clone(&self.update_stage);
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                sauron::updates::install_and_restart_with(&release, &stage)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::UpdateDownloaded,
                    );
                }
            }
            Msg::UpdateDownloaded(result) => {
                self.update_busy = false;
                self.update_anim_at = Instant::now();
                if let Err(error) = &result {
                    self.update_failed = Some(error.clone());
                }
                self.update_status = match result {
                    Ok(()) => {
                        // The same closing as Turn off: the new copy starts
                        // from what's on disk, and waits for this one.
                        self.close_for_good();
                        return on_window(iced::window::close);
                    }
                    Err(error) => error,
                };
            }
            _ => unreachable!(),
        }
        Task::none()
    }
}
