//! Self-update: checking for a new Sauron, the update popup, and
//! installing a release.

use super::super::{
    attendo::Status, check_updates, off_runtime_result, on_window, system, types::UpdateCard, App,
    Modal, Msg, Tab,
};
use crate::update_card::link::{self, Heard, Offer, Say};
use iced::Task;
use sauron::{
    updates::{Back, Window},
    vault::Mode,
};
use std::{
    sync::{atomic::Ordering::Relaxed, Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// How long nothing must be in the way before a waiting update installs: a
/// window closed for a moment isn't.
pub(in crate::app) const FREE_FOR: Duration = Duration::from_secs(20);
/// How long an update that installs by itself waits, at most, for what's
/// merely open or half done: Sauron's window in use, a sheet, a paused
/// timer, Share waiting to receive. After that only running work holds it.
pub(in crate::app) const WAIT_MOST: Duration = Duration::from_secs(10 * 60);
/// How long until an update that failed is tried again by itself.
const RETRY: Duration = Duration::from_secs(60 * 60);
/// The window in front counts as in use this long after the last key press
/// or move of the pointer over it.
const IN_USE: Duration = Duration::from_secs(40);
static USED: Mutex<Option<Instant>> = Mutex::new(None);

/// A key was pressed, or the pointer moved, in Sauron's window.
pub(in crate::app) fn used() {
    *USED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

fn used_lately() -> bool {
    let last = *USED.lock().unwrap_or_else(|e| e.into_inner());
    last.is_some_and(|at| at.elapsed() < IN_USE)
}

/// Whether the thread that installs an update may restart Sauron now, asked
/// once the new copy is ready. Shared with that thread: while the app
/// handles a message it has to wait, so nothing the person starts and a
/// restart ever cross.
#[derive(Clone, Default)]
pub(in crate::app) struct Door(Arc<Mutex<Restart>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum Restart {
    /// The app is about to say.
    #[default]
    Wait,
    /// It was asked for, and waits for what's running to end.
    Later,
    /// Sauron is in use, and nobody asked for it.
    No,
    Yes(Back),
    /// The thread went ahead: Sauron closes in a moment.
    Taken,
    /// The other channel was picked: this build isn't wanted any more.
    Dropped,
    /// Sauron is turned off: it mustn't come back.
    Off,
}

impl Door {
    /// How long the thread waits for a message to be handled.
    const PATIENCE: Duration = Duration::from_secs(30);

    fn state(&self) -> MutexGuard<'_, Restart> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new answer, unless it's settled.
    pub(in crate::app) fn say(&self, to: Restart) {
        let mut state = self.state();
        if !matches!(*state, Restart::Taken | Restart::Dropped | Restart::Off) {
            *state = to;
        }
    }

    /// A message is being handled: no restart until it's done.
    pub(in crate::app) fn hold(&self) {
        self.say(Restart::Wait);
    }

    /// The install on its way isn't wanted any more: it ends, unless it's
    /// restarting Sauron already.
    pub(super) fn cancel(&self) {
        self.say(Restart::Dropped);
    }

    /// Whether the download is to end.
    fn ended(&self) -> bool {
        matches!(*self.state(), Restart::Dropped | Restart::Off)
    }

    /// Sauron closes for good.
    pub(in crate::app) fn shut(&self) {
        *self.state() = Restart::Off;
    }

    /// The install is over, or a new one begins.
    pub(in crate::app) fn reset(&self) {
        let mut state = self.state();
        if *state != Restart::Off {
            *state = Restart::Wait;
        }
    }

    pub(super) fn taken(&self) -> bool {
        *self.state() == Restart::Taken
    }

    pub(in crate::app) fn off(&self) -> bool {
        *self.state() == Restart::Off
    }

    /// The installing thread's question: how the new copy comes back, or
    /// None when Sauron can't restart now. After Some, the app starts
    /// nothing more.
    pub(in crate::app) fn take(&self) -> Option<Back> {
        let mut heard = Instant::now();
        loop {
            {
                let mut state = self.state();
                match *state {
                    Restart::Yes(back) => {
                        *state = Restart::Taken;
                        return Some(back);
                    }
                    Restart::Later => heard = Instant::now(),
                    Restart::Wait if heard.elapsed() < Self::PATIENCE => {}
                    _ => return None,
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn now(&self) -> Restart {
        *self.state()
    }
}

impl App {
    /// Checking for, offering and installing Sauron updates.
    pub(super) fn handle_updates(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::AskDevBuilds => {
                if self.c.update_channel == sauron::updates::Channel::Stable && self.modal.is_none()
                {
                    self.open(Modal::SwitchDev);
                }
            }
            Msg::CheckUpdates => {
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_failed = None;
                self.update_anim_at = Instant::now();
                self.update_checking = true;
                self.update_release = None;
                self.update_status = "Checking for updates…".into();
                return check_updates(false, self.c.update_channel);
            }
            Msg::ShowUpdates => {
                // Installing behind a hidden card: how far it is, here.
                if self.update_busy {
                    // Watched from here on, as one asked for. On Dev none
                    // is: it still waits for what's running.
                    self.update_on_its_own &= self.updates_itself();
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
                        let build = release.build;
                        let new = self.update_release.as_ref().map(|r| r.build) != Some(build);
                        if new {
                            self.update_retry_at = None;
                        }
                        // One that failed by itself says why until it's
                        // tried again.
                        if new || !auto || !self.updates_itself() {
                            self.update_failed = None;
                            self.update_status =
                                format!("Version {} is available", release.version);
                        }
                        let ask = !auto || self.update_skipped != Some(build);
                        self.update_release = Some(release);
                        // Looked for by hand on Dev: it installs right away,
                        // or as soon as what runs is done.
                        if !auto && self.updates_itself() {
                            return self.update(Msg::DownloadUpdate);
                        }
                        // One that installs by itself isn't offered (see
                        // `install_when_free`), but a card already open
                        // shows it rather than an older one.
                        let itself = self.updates_itself() && self.update_card != UpdateCard::Open;
                        if ask && !itself {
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
                        self.update_failed = None;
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
                self.update_failed = None;
                let task = self.update(Msg::DownloadUpdate);
                if !self.update_busy {
                    let busy = "Sauron is busy with something else. Try again in a moment.";
                    let why = self.update_failed.clone();
                    self.update_link
                        .say(&Say::Failed(why.unwrap_or_else(|| busy.into())));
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
                let free = !self.busy && !self.update_busy && !self.update_checking;
                if free && !self.update_on_its_own && self.update_release.is_some() {
                    let why = if self.updates_itself() {
                        // One of those never restarts over unsaved words.
                        self.focus_cannot_save()
                            .map(|why| format!("{why} Sauron updates once it's saved."))
                    } else {
                        self.would_lose_words()
                            .map(|why| format!("{why} Update again to go on without it."))
                    };
                    if let Some(why) = why {
                        self.update_status.clone_from(&why);
                        self.update_failed = Some(why);
                        return Task::none();
                    }
                }
                // Asked for on Dev: it skips the waiting, but like one that
                // comes by itself it never cuts off what's running.
                if self.updates_itself() && !self.update_on_its_own && !self.update_busy {
                    self.update_by = Some(Instant::now());
                    self.update_retry_at = None;
                    self.update_asked = true;
                }
                if self.busy || self.installing_helper || self.update_busy || self.update_checking {
                    return Task::none();
                }
                if let Some(release) = self.update_release.clone() {
                    self.update_busy = true;
                    self.update_on_its_own = self.updates_itself();
                    self.update_failed = None;
                    self.update_anim_at = Instant::now();
                    self.update_status = "Downloading and checking the signature…".into();
                    self.update_door.reset();
                    let stage = std::sync::Arc::clone(&self.update_stage);
                    let (door, off) = (self.update_door.clone(), self.update_door.clone());
                    let link = self.update_link.clone();
                    let got = std::sync::Arc::clone(&self.update_got);
                    let got_link = link.clone();
                    *got.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
                    // Turning Sauron off never waits for it.
                    return Task::perform(
                        off_runtime_result("update", move || {
                            sauron::updates::install_and_restart(
                                &release,
                                || door.take(),
                                |now| {
                                    stage.store(now, Relaxed);
                                    link.say(&Say::Stage(now));
                                },
                                |here, all| {
                                    let now = (here, all.unwrap_or(0));
                                    *got.lock().unwrap_or_else(|e| e.into_inner()) = now;
                                    got_link.say(&Say::Got(now.0, now.1));
                                },
                                || off.ended(),
                            )
                        }),
                        Msg::UpdateDownloaded,
                    );
                }
            }
            Msg::UpdateDownloaded(result) => {
                // Sauron is closing: nothing more is said about it.
                if self.update_door.off() {
                    return Task::none();
                }
                self.update_busy = false;
                self.update_door.reset();
                self.update_anim_at = Instant::now();
                let on_its_own = std::mem::take(&mut self.update_on_its_own);
                if result.is_err() && self.update_release.is_none() {
                    // The other channel was picked meanwhile: its own check
                    // had to wait for this.
                    sauron::updates::forget_ready();
                    self.update_status.clear();
                    if sauron::updates::is_released() {
                        return self.update(Msg::CheckUpdates);
                    }
                    return Task::none();
                }
                if on_its_own && result == Err(sauron::updates::NOT_NOW.into()) {
                    // Sauron came into use meanwhile: again once it's free.
                    if let Some(release) = &self.update_release {
                        self.update_status = format!("Version {} is available", release.version);
                    }
                    // A card left open would show an install that's over.
                    self.close_update_card();
                    return Task::none();
                }
                if let Err(error) = &result {
                    self.update_failed = Some(error.clone());
                    self.update_link.say(&Say::Failed(error.clone()));
                    if self.updates_itself() {
                        self.update_retry_at = Some(Instant::now() + RETRY);
                    }
                    if on_its_own {
                        // Nothing to press: it's tried again later. What
                        // would fail then too (no room, say) is told once;
                        // a lost connection isn't worth it.
                        // One asked for always says so.
                        self.update_status = error.clone();
                        let build = self.update_release.as_ref().map(|r| r.build);
                        let new =
                            self.update_told != build && !error.starts_with("Download failed");
                        if std::mem::take(&mut self.update_asked) || new {
                            self.update_told = build;
                            return system::notify(vec![format!(
                                "Sauron couldn't update. {error}"
                            )]);
                        }
                        return Task::none();
                    }
                    if self.update_card != UpdateCard::Open
                        && !matches!(self.modal, Some(Modal::Update))
                    {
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

    /// Whether new builds install without asking: always on the Dev
    /// channel, and never on Beta.
    pub(in crate::app) fn updates_itself(&self) -> bool {
        self.c.update_channel == sauron::updates::Channel::Dev
    }

    /// Whether an install holds everything else up: it's restarting Sauron.
    /// While it downloads, Sauron works as ever, and the restart waits for
    /// what's done meanwhile.
    pub(in crate::app) fn update_blocks(&self) -> bool {
        self.update_busy && self.update_door.taken()
    }

    /// Install the update that waits, once nothing has been in its way for
    /// a moment. One that failed is tried again later.
    pub(super) fn install_when_free(&mut self) -> Option<Task<Msg>> {
        if self.update_depth > 0 {
            return None;
        }
        let now = Instant::now();
        if self.update_release.is_none() || !self.updates_itself() {
            self.update_by = None;
        } else if self.update_by.is_none() {
            // Kept for a newer build that comes meanwhile: one after the
            // other must not put it off for good.
            self.update_by = Some(now + WAIT_MOST);
        }
        let waits = self.update_by.is_some()
            && self.update_retry_at.is_none_or(|at| now >= at)
            && !self.update_busy
            && !self.update_checking;
        if !waits || !self.may_restart_by_itself() {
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

    /// How the new copy comes back if an update restarts Sauron now, or
    /// that one nobody asked for mustn't. One that was asked for waits for
    /// what was already running.
    fn back(&self) -> Restart {
        // The other channel was picked since it started.
        if self.update_release.is_none() {
            return Restart::No;
        }
        if !self.update_on_its_own {
            if self.half_way() {
                return Restart::Later;
            }
            let window = if self.hidden {
                Window::None
            } else {
                Window::Settings
            };
            return Restart::Yes(Back {
                window,
                says_so: false,
            });
        }
        // Something came up since it started.
        if !self.updates_itself() || !self.may_restart_by_itself() {
            return Restart::No;
        }
        // A window behind others stays closed: opened again, it would come
        // up in front and take the keyboard.
        let window = match self.tab {
            _ if self.hidden || !self.focused => Window::None,
            Tab::Settings => Window::Settings,
            _ => Window::Home,
        };
        Restart::Yes(Back {
            window,
            says_so: true,
        })
    }

    /// Whether something that was started would be cut off by a restart that
    /// was asked for. Only what ends by itself, or is being done right now:
    /// a sheet left open, on screen or behind a closed window, never holds
    /// the update up.
    fn half_way(&self) -> bool {
        self.running() || self.choosing_folder
    }

    /// The same, without a folder chooser left open somewhere.
    fn running(&self) -> bool {
        let in_use = matches!(self.modal, Some(Modal::LockBusy(..) | Modal::LockAll));
        // The programs that kept a folder open are closing, to lock it.
        let closing = in_use && self.lock_busy_closing.is_some();
        let typed = [&self.pass, &self.again, &self.current_password]
            .iter()
            .any(|s| !s.is_empty());
        let minding = !self.hidden && used_lately() && (in_use || typed);
        self.busy
            || self.installing_helper
            // One that failed only waits to be asked again.
            || self.phone.as_ref().is_some_and(|run| run.failed.is_none())
            || closing
            || minding
            || !self.browsers_to_lock.is_empty()
    }

    /// Whether an update nobody asked for may restart Sauron now: never in
    /// the middle of running work; when something is merely open or half
    /// done, only once it has waited [`WAIT_MOST`].
    fn may_restart_by_itself(&self) -> bool {
        let waited = self.update_by.is_some_and(|by| Instant::now() >= by);
        !self.would_cut_off() && (waited || self.can_restart_by_itself())
    }

    /// Whether a restart would cut off work that's running, or lose what
    /// can't be had again.
    fn would_cut_off(&self) -> bool {
        let typing = !self.hidden && self.focused && used_lately() && self.half_typed();
        // An alert has its time to be seen; the new copy tells it again
        // (see `unanswered`), so one nobody answers doesn't hold it for good.
        let alert = self
            .update_alert_until
            .is_some_and(|until| Instant::now() < until);
        self.running()
            || typing
            || alert
            || self.eyes.popup_open
            || self.share.would_lose()
            || self.focus.timer.running
            || self.focus_unsaved()
            || self.attendo.view.status == Status::Disconnecting
    }

    /// Whether something is typed somewhere that isn't kept on disk.
    fn half_typed(&self) -> bool {
        self.focus.half_typed()
            || [
                &self.rule_port,
                &self.rule_label,
                &self.ignore_host,
                &self.ignore_label,
                &self.share.text_input,
                &self.share.add_host,
            ]
            .iter()
            .any(|typed| !typed.trim().is_empty())
    }

    /// The alerts nobody has answered yet, on screen or waiting.
    fn unanswered(&self) -> impl Iterator<Item = &Modal> {
        self.alert
            .iter()
            .chain(self.desktop_clock.alert.as_ref().map(|(_, m)| m))
            .chain(&self.modal)
            .chain(&self.alert_sent)
            .chain(&self.pending)
            .filter(|m| self.alert_told(m).is_some())
    }

    /// Note until when the alerts hold a restart (each new one has its time), and what the new copy says of it.
    fn note_alerts(&mut self) {
        let mut titles: Vec<String> = Vec::new();
        let alerts = self
            .unanswered()
            .count()
            .max(usize::from(self.alert.is_some()));
        let told = self.unanswered().filter_map(|m| self.alert_told(m));
        for title in told.map(|told| told.title) {
            if !titles.contains(&title) {
                titles.push(title);
            }
        }
        if alerts == 0 {
            self.update_alert_until = None;
        } else if alerts > self.update_alerts {
            self.update_alert_until = Some(Instant::now() + WAIT_MOST);
        }
        self.update_alerts = alerts;
        sauron::updates::unanswered_alerts(titles.join(" · "));
    }

    /// Whether Sauron can restart now without taking anything away from the
    /// person: its window isn't in use, nothing runs, asks or counts, and
    /// nothing typed or paused would be gone.
    fn can_restart_by_itself(&self) -> bool {
        (self.hidden || !self.focused || !used_lately())
            && !self.busy
            && !self.installing_helper
            && self.browsers_to_lock.is_empty()
            && !self.choosing_folder
            && (self.modal.is_none() || self.asks_at_start())
            && self.palette.is_none()
            && self.welcome.is_none()
            && self.phone.is_none()
            && self.pending.is_empty()
            && !self.something_urgent()
            && !self.focus.timer.under_way()
            && !self.half_typed()
            && !self.share.in_use()
            && !self.attendo.view.busy()
            && !self.home.editing
            // The new builds' notes are being read.
            && self.update_card != UpdateCard::Open
    }

    /// Whether the only sheet open is the one Sauron starts with behind a
    /// closed window, to unlock what's locked: nobody has seen it, and the
    /// new copy has it too.
    fn asks_at_start(&self) -> bool {
        matches!(self.modal, Some(Modal::Pass(Mode::Startup)))
            && self.hidden
            && self.pass.is_empty()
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
        if self.update_depth > 0 {
            return None;
        }
        self.note_alerts();
        self.update_door.say(self.back());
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
            failed: self.update_failed.clone(),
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
