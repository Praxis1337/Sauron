//! Self-update: checking for a new Sauron, the update popup, and
//! installing a release.

use super::super::{check_updates, on_window, prepare_banner, types::UpdateCard, App, Modal, Msg};
use crate::update_card::link::{self, Heard, Offer, Say};
use iced::Task;
use std::{sync::atomic::Ordering::Relaxed, time::Instant};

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
                if self.update_release.is_some() && self.update_card != UpdateCard::Failed {
                    self.update_prompt = true;
                    return Task::none();
                }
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
                        let build = release.build;
                        let ask = !auto || self.update_skipped != Some(build);
                        self.update_banner = release.banner.as_deref().and_then(prepare_banner);
                        self.update_release = Some(release);
                        if ask {
                            self.update_prompt = true;
                            // The check's own popup is done: the card has it.
                            if matches!(self.modal, Some(Modal::Update))
                                && self.update_card != UpdateCard::Failed
                            {
                                return self.update(Msg::Close);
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
            Msg::UpdateCard(Heard::Update) => {
                if self.update_busy {
                    return Task::none();
                }
                let task = self.update(Msg::DownloadUpdate);
                if !self.update_busy {
                    self.update_link.say(&Say::Failed(
                        "Sauron is busy with something else. Try again in a moment.".into(),
                    ));
                }
                return task;
            }
            Msg::UpdateCard(Heard::Later) => {
                self.update_skipped = self.update_release.as_ref().map(|r| r.build);
            }
            Msg::UpdateCard(Heard::Closed(how)) => {
                self.update_card = match how {
                    Ok(()) => UpdateCard::Closed,
                    Err(error) => {
                        self.log("update_card_failed", &error);
                        self.update_prompt = !self.update_busy;
                        UpdateCard::Failed
                    }
                };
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
                    let unseen = std::sync::Arc::clone(&self.update_unseen);
                    let link = self.update_link.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                sauron::updates::install_and_restart(
                                    &release,
                                    || unseen.load(Relaxed),
                                    |now| {
                                        stage.store(now, Relaxed);
                                        link.say(&Say::Stage(now));
                                    },
                                )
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
                    self.update_link.say(&Say::Failed(error.clone()));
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

    /// An alert or an eye break has the middle of the screen, or is about to.
    fn something_urgent(&self) -> bool {
        self.alert.is_some() || self.eyes.popup_open || self.desktop_clock.alert.is_some()
    }

    /// Close the update card, if it's open.
    pub(super) fn close_update_card(&mut self) {
        if self.update_card == UpdateCard::Open {
            self.update_link.say(&Say::Close);
            self.update_card = UpdateCard::Closing;
        }
    }

    /// Keep the update card in step after every message: it opens once an
    /// update waits to be offered and nothing more urgent is on screen, and
    /// makes room for an alert, to come back after it. Where the card can't
    /// open, the update is offered in Sauron's own window.
    pub(super) fn sync_update_card(&mut self) -> Option<Task<Msg>> {
        self.update_unseen.store(self.hidden, Relaxed);
        if self.update_depth > 0 {
            return None;
        }
        if self.something_urgent() {
            if self.update_card == UpdateCard::Open && !self.update_busy {
                self.close_update_card();
                self.update_prompt = true;
            }
            return None;
        }
        if !self.update_prompt || self.update_busy {
            return None;
        }
        let Some(release) = &self.update_release else {
            self.update_prompt = false;
            return None;
        };
        let offer = Offer {
            version: release.version.clone(),
            notes: release.notes.clone(),
            banner: release.banner.clone(),
        };
        match self.update_card {
            UpdateCard::Closing => return None,
            UpdateCard::Open => self.update_link.say(&Say::Offer(offer)),
            UpdateCard::Failed => {
                if self.modal.is_some() {
                    return None;
                }
                self.open(Modal::Update);
            }
            UpdateCard::Closed => {
                self.update_prompt = false;
                self.update_card = UpdateCard::Open;
                return Some(self.open_update_card(offer));
            }
        }
        self.update_prompt = false;
        None
    }

    fn open_update_card(&self, offer: Offer) -> Task<Msg> {
        if cfg!(test) {
            return Task::none();
        }
        let dark = crate::theme::Colors::new(self.appearance()).dark;
        let (calm, link) = (self.calm(), self.update_link.clone());
        let (out, heard) = iced::futures::channel::mpsc::unbounded();
        let on_error = out.clone();
        // A thread of its own, as long as the card is open: quitting never
        // waits for it.
        let opened = std::thread::Builder::new()
            .name(sauron::THREAD_NAME.into())
            .spawn(move || {
                let program = std::path::Path::new(crate::app::SELF_EXE);
                link::show(program, dark, calm, &offer, &link, |h| {
                    let _ = out.unbounded_send(h);
                });
            });
        if let Err(e) = opened {
            let _ = on_error.unbounded_send(Heard::Closed(Err(e.to_string())));
        }
        Task::run(heard, Msg::UpdateCard)
    }
}
