//! Face unlock: setup, enrollment and its mirror, look learning.

use super::super::{halo, App, FaceCheck, Modal, Msg, Setup, UnlockHow};
use iced::Task;
use sauron::{
    face::{keyring, Engine},
    vault::{self, Mode},
};
use zeroize::Zeroize;

/// The unlock sheet's password field.
pub(in crate::app) const PASS_FIELD: &str = "unlock-password";

impl App {
    /// Enrolling again: the old face goes first, once the new models are
    /// here and with the folder password.
    fn forget_for_new_face(&mut self) {
        self.refresh_vault();
        self.face_again = true;
        self.open(Modal::ForgetFace);
    }

    pub(super) fn handle_face(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::QuickFace => {
                if !self.busy {
                    self.open(Modal::Pass(Mode::Decrypt));
                    // With the camera off, the sheet explains why instead.
                    if self.camera_on {
                        return self.update(Msg::FaceUnlock);
                    }
                }
            }
            Msg::FaceSettings => {
                if !self.busy {
                    // Not enrolled again after all, and nothing forgotten:
                    // back to the page it came from.
                    if self.face_again && vault::face::enrolled(&self.p) {
                        self.next();
                    } else {
                        self.open(Modal::FaceSettings);
                    }
                }
            }
            Msg::FaceAgainLater => {
                self.c.face_again_dismissed = true;
                self.save();
            }
            Msg::FaceAgain => {
                if self.busy || self.update_blocks() || self.modal.is_some() {
                    return Task::none();
                }
                self.refresh_face();
                if !self.face_old {
                    return Task::none();
                }
                // Nothing is forgotten until the camera is on and the new
                // models are here: the enrolled face works until then.
                if !vault::face::camera_on() {
                    let off = vault::face::CAMERA_OFF;
                    self.say(false, "Your camera is off", off, Some(Msg::FaceAgain));
                    return Task::none();
                }
                self.banner = None;
                if vault::face::download_mb(&self.p, Engine::NEWEST) > 0 {
                    self.face_again = true;
                    return self.setup_step(Setup::Download);
                }
                self.forget_for_new_face();
            }
            Msg::FaceSetup => {
                if !self.busy {
                    return self.setup_step(Setup::Intro);
                }
            }
            Msg::FinishFaceSetup => {
                if !self.busy {
                    self.halo = None;
                    return self.setup_step(self.setup_after(Setup::Intro));
                }
            }
            Msg::SetupNext => {
                if let (false, Some(Modal::FaceSetup(step))) = (self.busy, &self.modal) {
                    let step = *step;
                    // A failed download is retried by going through it again.
                    let next = if step == Setup::Download {
                        Setup::Download
                    } else {
                        self.setup_after(step)
                    };
                    return self.setup_step(next);
                }
            }
            Msg::ProfileSecured(result) => {
                match result {
                    Ok(false) => (),
                    Ok(true) => {
                        let note = "Your face profile was moved into the encrypted keyring and the old unencrypted file was wiped.";
                        self.entry(note.into());
                        self.log("face_profile_secured", note);
                    }
                    Err(e) if e == keyring::LOCKED => {
                        // Said once; tried again every minute until it opens.
                        if !std::mem::replace(&mut self.profile_deferred, true) {
                            self.entry("Your old face profile is still unencrypted. Sauron will move it when the keyring opens.".into());
                        }
                        return Task::none();
                    }
                    // Another profile is enrolled: the old file is a
                    // leftover, never moved over it.
                    Err(e) if e == vault::face::LEGACY_CONFLICT => {
                        self.entry(e.clone());
                        self.log("face_profile_secured", &e);
                    }
                    Err(e) => {
                        let note = format!("Your face profile is still in its old unencrypted file: {e} Sauron tries again next time it starts.");
                        self.entry(note.clone());
                        self.log("face_profile_secured", &note);
                    }
                }
                self.profile_deferred = false;
                // One keyring job at a time: what the old detailed log left
                // next, once this is settled.
                return self.remove_old_log();
            }
            Msg::ProfileRetry => {
                if self.profile_deferred {
                    return self.secure_profile();
                }
            }
            Msg::CancelFaceDownload => {
                if matches!(self.modal, Some(Modal::FaceSetup(Setup::Download))) {
                    // The download stops within a moment; `busy` stays until
                    // it has, so another can't start over the same file.
                    vault::face::cancel_download();
                    self.error.clear();
                    self.next();
                }
            }
            Msg::FaceFacts => {
                if matches!(self.modal, Some(Modal::FaceSetup(Setup::Intro))) {
                    self.face_facts = !self.face_facts;
                }
            }
            Msg::FaceStop => {
                if matches!(
                    self.modal,
                    Some(Modal::FaceSetup(Setup::Enroll | Setup::Password))
                ) && self.face_can_stop()
                {
                    self.stop_face();
                    self.next();
                }
            }
            Msg::FaceUsePassword => {
                if !matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting()) {
                    return Task::none();
                }
                if self.face_can_stop() {
                    self.stop_face();
                } else if !self.busy && matches!(self.halo, Some((halo::Kind::Failed, ..))) {
                    self.halo = None;
                    // Why the camera won't help stays said.
                    if self.face_paused() {
                        self.error = vault::face::PAUSED.into();
                    } else {
                        self.error.clear();
                    }
                } else {
                    return Task::none();
                }
                return iced::widget::operation::focus(PASS_FIELD);
            }
            Msg::ModelsReady(result) => {
                self.busy = false;
                if !matches!(self.modal, Some(Modal::FaceSetup(Setup::Download))) {
                    return Task::none();
                }
                match result {
                    Ok(()) if self.face_again => self.forget_for_new_face(),
                    Ok(()) => return self.setup_step(self.setup_after(Setup::Download)),
                    Err(e) => self.error = e,
                }
            }
            Msg::FaceUnlock => {
                if self.busy
                    || self.update_blocks()
                    || !matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting())
                {
                    return Task::none();
                }
                self.camera_on = vault::face::camera_on();
                if !self.camera_on {
                    self.error = vault::face::CAMERA_OFF.into();
                    return Task::none();
                }
                self.busy = true;
                self.unlock_pending_how = Some(UnlockHow::Face);
                self.pass.zeroize();
                self.error = self.camera_prompt("Look at your infrared camera.");
                vault::face::allow_looking();
                self.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
                let paths = self.p.clone();
                let audit = self.audit.clone();
                let only = self
                    .unlock_only
                    .as_ref()
                    .map(|(_, folders)| folders.clone());
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            vault::face::unlock(&paths, Some(&audit), only.as_deref())
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    Msg::Done,
                );
            }
            Msg::UnlockKeyring => {
                if self.busy
                    || self.update_blocks()
                    || !matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting())
                {
                    return Task::none();
                }
                self.busy = true;
                return Task::perform(
                    async {
                        tokio::task::spawn_blocking(vault::face::unlock_keyring)
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::KeyringUnlocked,
                );
            }
            Msg::KeyringUnlocked(result) => {
                self.busy = false;
                if !matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting()) {
                    return Task::none();
                }
                match result {
                    Ok(()) => {
                        self.error.clear();
                        return self.update(Msg::FaceUnlock);
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::FaceEnroll => {
                if self.busy
                    || !matches!(
                        self.modal,
                        Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Enroll))
                    )
                {
                    return Task::none();
                }
                self.camera_on = vault::face::camera_on();
                if !self.camera_on {
                    self.error = vault::face::CAMERA_OFF.into();
                    return Task::none();
                }
                self.busy = true;
                self.pass.zeroize();
                self.scan = None;
                self.error = self.camera_prompt("Look straight at your infrared camera.");
                vault::face::allow_looking();
                self.set_halo(halo::Kind::Looking, FaceCheck::Enroll);
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::face::enroll(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::FaceProfileChanged,
                );
            }
            Msg::ForgetFacePrompt => {
                if !self.busy && matches!(self.modal, Some(Modal::FaceSettings)) {
                    self.refresh_vault();
                    self.open(Modal::ForgetFace);
                }
            }
            Msg::ResetFacePrompt => {
                if !self.busy && matches!(self.modal, Some(Modal::FaceSettings)) {
                    self.refresh_vault();
                    self.open(Modal::ResetFace);
                }
            }
            Msg::ResetKeyringPrompt => {
                let mode = match self.modal {
                    Some(Modal::Pass(mode)) if mode.decrypting() && !self.busy => mode,
                    _ => return Task::none(),
                };
                let only = self.unlock_only.clone();
                self.refresh_vault();
                self.open(Modal::ResetKeyring(mode, only));
            }
            Msg::ResetKeyringBack => {
                if self.busy {
                    return Task::none();
                }
                let (mode, only, error) = match &self.modal {
                    Some(Modal::ResetKeyring(mode, only)) => {
                        (*mode, only.clone(), vault::face::KEYRING_LOCKED)
                    }
                    Some(Modal::KeyringReset(_, mode, only)) => (*mode, only.clone(), ""),
                    _ => return Task::none(),
                };
                self.open(Modal::Pass(mode));
                self.unlock_only = only;
                self.error = error.into();
            }
            Msg::UnlockKeyringInstead => {
                if self.busy || !matches!(self.modal, Some(Modal::ResetKeyring(..))) {
                    return Task::none();
                }
                let back = self.update(Msg::ResetKeyringBack);
                return Task::batch([back, self.update(Msg::UnlockKeyring)]);
            }
            Msg::KeyringReset(result) => {
                self.busy = false;
                self.refresh_face();
                let (mode, only) = match &self.modal {
                    Some(Modal::ResetKeyring(mode, only)) => (*mode, only.clone()),
                    _ => return Task::none(),
                };
                match result {
                    Ok(aside) => {
                        self.log(
                            "login_keyring_reset",
                            &format!(
                                "The locked login keyring was set aside: {}",
                                aside.display()
                            ),
                        );
                        self.open(Modal::KeyringReset(aside, mode, only));
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::FaceProfileChanged(result) => {
                self.busy = false;
                self.scan = None;
                if std::mem::take(&mut self.face_stopping) {
                    // The setup was left; a face saved just before that is.
                    self.refresh_face();
                    return self.send_waiting();
                }
                let enrolling = matches!(self.halo, Some((_, _, FaceCheck::Enroll)));
                if matches!(self.modal, Some(Modal::FaceSetup(_))) {
                    // Stay in the setup, which shows how it went.
                    self.refresh_face();
                    match result {
                        Ok(()) => self.set_halo(halo::Kind::Matched, FaceCheck::Enroll),
                        Err(error) => {
                            self.error = error;
                            self.set_halo(halo::Kind::Failed, FaceCheck::Enroll);
                        }
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::ForgetFace | Modal::ResetFace)) {
                    if let Err(error) = result {
                        self.error = error;
                        return Task::none();
                    }
                }
                if self.face_again && matches!(self.modal, Some(Modal::ForgetFace)) {
                    // Forgotten: straight on to the guided enrolment, which
                    // then turns face unlock on again.
                    self.refresh_face();
                    return self.setup_step(self.setup_after(Setup::Download));
                }
                self.open(Modal::FaceSettings);
                match result {
                    Ok(()) if enrolling => self.set_halo(halo::Kind::Matched, FaceCheck::Enroll),
                    Ok(()) => (),
                    Err(error) => {
                        self.error = error;
                        if enrolling {
                            self.set_halo(halo::Kind::Failed, FaceCheck::Enroll);
                        }
                    }
                }
            }
            Msg::FaceForget => {
                if self.busy || !matches!(self.modal, Some(Modal::FaceSettings)) {
                    return Task::none();
                }
                // Only you may turn face unlock off: the folder password, from
                // the field on this sheet.
                if self.has_encrypted_folders() && self.pass.is_empty() {
                    self.error =
                        "Enter your folder password below to forget the saved password.".into();
                    return Task::none();
                }
                self.busy = true;
                let pass = std::mem::take(&mut self.pass);
                self.error.clear();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::face::forget(&paths, &pass))
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|_| "Saved face-unlock password cleared.".into())
                    },
                    Msg::FaceConfigured,
                );
            }
            Msg::LearnLook(yes) => {
                if self.busy || !matches!(self.modal, Some(Modal::LearnLook)) {
                    return Task::none();
                }
                if !yes {
                    vault::face::forget_look();
                    self.next();
                    return Task::none();
                }
                self.busy = true;
                self.error.clear();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::face::learn_look(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::LookLearned,
                );
            }
            Msg::LookLearned(result) => {
                self.busy = false;
                match result {
                    Ok(true) => {
                        let note = "Face unlock learned how you look now.";
                        self.entry(note.into());
                        self.log("FACE_LOOK_LEARNED", note);
                    }
                    Ok(false) => self.entry(
                        "Face unlock didn't learn that look: too much time passed, or face unlock changed since. Nothing was saved.".into(),
                    ),
                    Err(e) => self.entry(format!(
                        "Face unlock couldn't learn that look, and nothing was changed: {e}"
                    )),
                }
                if matches!(self.modal, Some(Modal::LearnLook)) {
                    self.next();
                }
            }
            Msg::FaceConfigured(result) => {
                self.busy = false;
                if std::mem::take(&mut self.face_stopping) {
                    // The setup was left; it may have been turned on already.
                    if let Ok(message) = result {
                        self.notice = message;
                    }
                    return self.send_waiting();
                }
                match result {
                    Ok(message) if matches!(self.modal, Some(Modal::FaceSetup(_))) => {
                        self.notice = message;
                        return self.setup_step(Setup::Done);
                    }
                    Ok(message) => {
                        self.notice = message;
                        self.next();
                    }
                    Err(error) => {
                        self.error = error;
                        self.halo_failed();
                    }
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }
}

impl App {
    /// Pick up the running enrollment's newest picture and progress.
    pub(in crate::app) fn poll_scan(&mut self) {
        if !(self.busy && matches!(self.halo, Some((_, _, FaceCheck::Enroll)))) {
            return;
        }
        let Some(view) = sauron::face::session::enroll_view() else {
            return;
        };
        let scan = self.scan.get_or_insert_with(halo::Scan::default);
        if scan.seq != view.seq {
            scan.update(view, std::time::Instant::now());
        }
    }
}
