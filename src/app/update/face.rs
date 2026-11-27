#![allow(unused_imports)]
use super::super::{
    check_updates, halo, notify, off_runtime, off_runtime_result, on_window, prepare_banner,
    running_browsers, system_theme, App, Detector, FaceCheck, Guide, Modal, Msg, PhoneFill,
    PhoneStep, Setup, Switch, UnlockHow,
};
use beaucold::{
    cli::Tab,
    config::ThemeMode,
    procs::Sharer,
    vault::{self, Mode, VaultOutcome},
};
use iced::Task;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

impl App {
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
                    self.open(Modal::FaceSettings);
                }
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
                    Err(e) => {
                        let note = format!("Your face profile is still in its old unencrypted file: {e} BeauCold tries again next time it starts.");
                        self.entry(note.clone());
                        self.log("face_profile_secured", &note);
                    }
                }
                // One keyring job at a time: the detailed log's key next.
                return self.open_log();
            }
            Msg::ModelsReady(result) => {
                self.busy = false;
                if !matches!(self.modal, Some(Modal::FaceSetup(Setup::Download))) {
                    return Task::none();
                }
                match result {
                    Ok(()) => return self.setup_step(self.setup_after(Setup::Download)),
                    Err(e) => self.error = e,
                }
            }
            Msg::FaceUnlock => {
                if self.busy
                    || self.update_busy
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
                self.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
                let paths = self.p.clone();
                let audit = self.audit.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            vault::face::unlock(&paths, Some(&audit))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    Msg::Done,
                );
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
                self.error = self.camera_prompt("Look straight at your infrared camera.");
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
            Msg::FaceProfileChanged(result) => {
                self.busy = false;
                let enrolling = matches!(self.halo, Some((_, _, FaceCheck::Enroll)));
                if matches!(self.modal, Some(Modal::FaceSetup(_))) {
                    // Stay in the setup; the Halo ring shows how it went.
                    self.face_enrolled = vault::face::enrolled(&self.p);
                    match result {
                        Ok(()) => self.set_halo(halo::Kind::Matched, FaceCheck::Enroll),
                        Err(error) => {
                            self.error = error;
                            self.set_halo(halo::Kind::Failed, FaceCheck::Enroll);
                        }
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::ForgetFace)) {
                    if let Err(error) = result {
                        self.error = error;
                        return Task::none();
                    }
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
            Msg::FaceConfigured(result) => {
                self.busy = false;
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
