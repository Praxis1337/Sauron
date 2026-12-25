//! Self-update: checking for a new Sauron, the update popup, and
//! installing a release.

use super::super::{check_updates, on_window, prepare_banner, types::UpdateCard, App, Modal, Msg};
use crate::update_card::link::{self, Heard, Offer, Say};
use iced::Task;
use std::{
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

/// How long nothing must be in the way before a waiting update installs: a
/// window closed for a moment isn't.
pub(in crate::app) const FREE_FOR: Duration = Duration::from_secs(20);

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
                // Installing behind a hidden card: how far it is, here.
                if self.update_busy {
                    if self.update_card != UpdateCard::Open {
                        self.open(Modal::Update);
                    }
                    return Task::none();
                }
                self.update_failed = None;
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
                        self.update_failed = None;
                        self.update_status = format!("Version {} is available", release.version);
                        let build = release.build;
                        let ask = !auto || self.update_skipped != Some(build);
                        self.update_banner = release.banner.as_deref().and_then(prepare_banner);
                        self.update_release = Some(release);
                        if auto && self.updates_itself() && self.update_auto_failed != Some(build) {
                            if self.can_restart_unnoticed() {
                                self.update_on_its_own = true;
                                return self.update(Msg::DownloadUpdate);
                            }
                            // Not now: it's offered, once, and installs by
                            // itself when it can (see `install_when_free`).
                            if ask && self.update_wait_told != Some(build) {
                                self.update_wait_told = Some(build);
                                self.update_prompt = true;
                            }
                        } else if ask {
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
            // It folds away by itself; the install goes on without it.
            Msg::UpdateCard(Heard::Hide) => self.update_card = UpdateCard::Closing,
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
                    let got = std::sync::Arc::clone(&self.update_got);
                    let got_link = link.clone();
                    *got.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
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
                                    |here, all| {
                                        let now = (here, all.unwrap_or(0));
                                        *got.lock().unwrap_or_else(|e| e.into_inner()) = now;
                                        got_link.say(&Say::Got(now.0, now.1));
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
                let on_its_own = std::mem::take(&mut self.update_on_its_own);
                if let Err(error) = &result {
                    self.update_failed = Some(error.clone());
                    self.update_link.say(&Say::Failed(error.clone()));
                    if on_its_own {
                        // Not downloaded again every half hour: offered.
                        self.update_auto_failed = self.update_release.as_ref().map(|r| r.build);
                        self.update_prompt = true;
                    } else if self.update_card != UpdateCard::Open {
                        // Hidden: the card is back to say so.
                        self.update_prompt = true;
                    }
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

    /// Whether new builds install without asking: on the Dev channel only,
    /// unless switched off in Settings.
    fn updates_itself(&self) -> bool {
        self.c.auto_update && self.c.update_channel == sauron::updates::Channel::Dev
    }

    /// Install the update that had to wait, once Sauron could restart
    /// unnoticed for a moment: the window was closed, a timer ended. Not
    /// while the card asks, nor again after it failed.
    pub(super) fn install_when_free(&mut self) -> Option<Task<Msg>> {
        if self.update_depth > 0 {
            return None;
        }
        let build = self.update_release.as_ref().map(|r| r.build);
        let waits = build.is_some()
            && self.updates_itself()
            && self.update_auto_failed != build
            && !self.update_busy
            && !self.update_checking
            && !self.update_prompt
            && matches!(self.update_card, UpdateCard::Closed | UpdateCard::Failed);
        if !waits || !self.can_restart_unnoticed() {
            self.update_free_since = None;
            return None;
        }
        let since = *self.update_free_since.get_or_insert_with(Instant::now);
        if since.elapsed() < FREE_FOR {
            return None;
        }
        self.update_free_since = None;
        self.update_on_its_own = true;
        Some(self.update(Msg::DownloadUpdate))
    }

    /// Whether Sauron can restart now without taking anything away from the
    /// person: its window is closed, and nothing runs, asks or counts.
    fn can_restart_unnoticed(&self) -> bool {
        self.hidden
            && !self.busy
            && !self.installing_helper
            && !self.choosing_folder
            && self.modal.is_none()
            && self.welcome.is_none()
            && self.phone.is_none()
            && self.pending.is_empty()
            && !self.something_urgent()
            && !self.focus.timer.running
            && !self.share.is_transferring()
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
            failed: self
                .update_failed
                .clone()
                .filter(|_| self.update_auto_failed != Some(release.build)),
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
