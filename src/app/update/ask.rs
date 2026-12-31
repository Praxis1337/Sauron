//! What a question's own controls do (see `view::ask`).

use super::super::attendo::Command;
use super::super::view::ask::{AskMsg, Step};
use super::super::{off_runtime_result, App, Modal, Msg};
use iced::Task;
use sauron::{
    cli::Tab,
    vault::{self, Mode},
};
use std::time::Duration;
use zeroize::Zeroize;

impl App {
    pub(super) fn handle_ask(&mut self, msg: AskMsg) -> Task<Msg> {
        match msg {
            AskMsg::More => self.ask.more = !self.ask.more,
            AskMsg::Connect => {
                let task = self.attendo_command(Command::SignIn);
                // Its window may not open now: a locked screen.
                self.ask.tried |= self.attendo.view.busy();
                return task;
            }
            AskMsg::Retry => return self.retry_unlock(),
            AskMsg::Back if self.busy => (),
            AskMsg::Back => match (&self.modal, self.ask.step) {
                (Some(Modal::FaceSettings), Step::FaceOff) => {
                    return self.update(Msg::FaceSettings);
                }
                (Some(Modal::ResetKeyring(..)), _) => self.ask_step(Step::First),
                (
                    Some(Modal::LogTimeHistory {
                        previous,
                        index: Some(_),
                    }),
                    _,
                ) => {
                    let previous = *previous;
                    return self.update(Msg::LogTimeHistory {
                        previous,
                        index: None,
                    });
                }
                (Some(Modal::LogTimeHistory { .. }), _) => self.ask_step(Step::First),
                _ => (),
            },
            AskMsg::ToVault => {
                if !self.busy {
                    // Not opened after all, as when it's cancelled.
                    if let Some((id, _)) = self.pending_browser.take() {
                        self.waiting_browser.retain(|(waiting, _)| *waiting != id);
                    }
                    self.next();
                    if self.modal.is_none() {
                        return self.update(Msg::Tab(Tab::Vault));
                    }
                }
            }
            AskMsg::EraseDays(on) => {
                if matches!(self.modal, Some(Modal::AttendoDisconnect)) && !self.attendo.view.busy()
                {
                    self.ask.erase_days = on;
                    self.error.clear();
                }
            }
            AskMsg::TurnFaceOff => {
                if !self.busy && matches!(self.modal, Some(Modal::FaceSettings)) {
                    self.ask_step(Step::FaceOff);
                }
            }
            AskMsg::FaceSaved(saved) => {
                self.ask.face = Some(saved);
                self.face_reading = false;
                self.read_face_change();
            }
            AskMsg::Done => {
                if matches!(self.modal, Some(Modal::LogTimeHistory { .. })) {
                    self.next();
                }
            }
            AskMsg::SavedDays => {
                if matches!(self.modal, Some(Modal::LogTimeHistory { .. })) {
                    self.ask_step(Step::SavedDays);
                }
            }
            AskMsg::KeyringForgotten => {
                if !self.busy && matches!(self.modal, Some(Modal::ResetKeyring(..))) {
                    self.refresh_vault();
                    self.ask_step(Step::KeyringReset);
                }
            }
        }
        Task::none()
    }

    /// On to another page of the open question, with nothing typed in it.
    pub(super) fn ask_step(&mut self, step: Step) {
        self.ask.step = step;
        self.ask.more = false;
        self.pass.zeroize();
        self.error.clear();
    }

    /// "Try again" after files were found in the way of an unlock: with the
    /// password if it's still remembered, or asking for it.
    fn retry_unlock(&mut self) -> Task<Msg> {
        let Some(mode) = self.unlock_mode().filter(|_| !self.busy) else {
            return Task::none();
        };
        if vault::occupied_path(&self.error).is_some_and(|at| vault::occupied_entries(&at) > 0) {
            self.ask.note = "They’re still there.".into();
            return Task::none();
        }
        self.ask.note.clear();
        self.halo = None;
        // The same item, or all of them, as before.
        self.unlock_item_starting = self.unlock_only.is_some();
        let task = self.update(Msg::Open(mode));
        self.unlock_item_starting = false;
        task
    }

    /// Open the face unlock settings, looking whether it's on. What was
    /// known before shows until that's read.
    pub(super) fn open_face_settings(&mut self) -> Task<Msg> {
        self.refresh_vault();
        self.open(Modal::FaceSettings);
        if !self.face_enrolled || !self.has_encrypted_folders() {
            self.ask.face = None;
            return Task::none();
        }
        self.read_face_saved()
    }

    /// Settings › Encryption says whether face unlock is on: looked at when
    /// it comes on screen, and again once something changed it.
    pub(super) fn sync_face_saved(&mut self) -> Option<Task<Msg>> {
        let shown = self.tab == Tab::Settings
            && self.settings_section == super::super::types::section::ENCRYPTION
            && !self.hidden;
        // What stopped it may be over: looked at again next time.
        if !shown && self.modal.is_none() {
            self.ask.face.take_if(|face| face.is_err());
        }
        if !shown
            || self.modal.is_some()
            || self.face_reading
            || self.ask.face.is_some()
            || !self.face_enrolled
            || !self.has_encrypted_folders()
        {
            return None;
        }
        self.face_reading = true;
        Some(self.read_face_saved())
    }

    /// Look whether face unlock is on, in the background.
    pub(super) fn read_face_saved(&self) -> Task<Msg> {
        let paths = self.p.clone();
        Task::perform(
            off_runtime_result("face unlock check", move || {
                vault::face::password_saved(&paths)
            }),
            |saved| Msg::Ask(AskMsg::FaceSaved(saved)),
        )
    }

    /// Back from the login keyring's question to where it was asked.
    pub(super) fn leave_keyring(&mut self) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        let (mode, only, error) = match &self.modal {
            Some(Modal::ResetKeyring(..)) if self.ask.from_face => {
                return self.open_face_settings();
            }
            Some(Modal::ResetKeyring(mode, only)) => {
                (*mode, only.clone(), vault::face::KEYRING_LOCKED)
            }
            Some(Modal::KeyringReset(_, mode, only)) => (*mode, only.clone(), ""),
            _ => return Task::none(),
        };
        self.open(Modal::Pass(mode));
        self.unlock_only = only;
        self.error = error.into();
        Task::none()
    }

    /// The desktop's own window asks for the login keyring's password. The
    /// question can be left meanwhile, so nothing is held for it.
    pub(super) fn unlock_keyring_first(&mut self) -> Task<Msg> {
        if self.busy
            || self.ask.step == Step::KeyringTyping
            || !matches!(self.modal, Some(Modal::ResetKeyring(..)))
        {
            return Task::none();
        }
        self.ask_step(Step::KeyringTyping);
        self.keyring_asked = self.keyring_asked.wrapping_add(1);
        let asked = self.keyring_asked;
        Task::perform(
            off_runtime_result("keyring unlock", vault::face::unlock_keyring),
            move |result| Msg::KeyringUnlocked(asked, result),
        )
    }

    /// The desktop's window closed: on to the camera, or back to asking. One
    /// left open from an earlier try says nothing about this one.
    pub(super) fn keyring_unlocked(&mut self, asked: u64, result: Result<(), String>) -> Task<Msg> {
        if asked != self.keyring_asked
            || self.ask.step != Step::KeyringTyping
            || !matches!(self.modal, Some(Modal::ResetKeyring(..)))
        {
            return Task::none();
        }
        if let Err(e) = result {
            self.ask_step(Step::First);
            self.error = if e == vault::face::KEYRING_LOCKED {
                "It's still locked. Try again, or choose I don't know it.".into()
            } else {
                e
            };
            return Task::none();
        }
        if self.busy {
            // A browser that just closed is locking: go on after it.
            return Task::perform(tokio::time::sleep(Duration::from_millis(500)), move |_| {
                Msg::KeyringUnlocked(asked, Ok(()))
            });
        }
        self.ask.face = None;
        let from_face = self.ask.from_face;
        let back = self.leave_keyring();
        if from_face {
            return back;
        }
        self.error.clear();
        Task::batch([back, self.update(Msg::FaceUnlock)])
    }

    /// The mode of a keyring question asked from the face unlock settings.
    pub(super) const FROM_FACE: Mode = Mode::Decrypt;
}
