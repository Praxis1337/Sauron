//! Face and phone unlock plumbing: the Halo ring, the face setup steps,
//! the camera prompt and starting a phone run.

use super::{halo, off_runtime_result, App, FaceCheck, Modal, Msg, PhoneFill, PhoneRun, Setup};
use iced::advanced::graphics::core::Bytes;
use iced::widget::image::Handle;
use iced::Task;
use sauron::face::preview::Preview;
use sauron::vault;
use std::time::Instant;

impl App {
    /// Move an old unencrypted face profile into the keyring, then remove
    /// models the enrolled profile no longer needs.
    pub(super) fn secure_profile(&self) -> Task<Msg> {
        let paths = self.p.clone();
        Task::perform(
            off_runtime_result("face profile", move || {
                let secured = vault::face::secure_legacy_profile(&paths);
                vault::face::drop_unused_models(&paths);
                secured
            }),
            Msg::ProfileSecured,
        )
    }
    /// On the tick: ask "Was this you?" once nothing else is open, with the
    /// picture the camera took; close it once it can no longer be answered.
    /// The picture goes as soon as the question does.
    pub(super) fn tick_learn_look(&mut self) {
        if matches!(self.modal, Some(Modal::LearnLook)) {
            if !self.busy && !vault::face::look_to_confirm() {
                self.next();
            }
        } else if self.modal.is_none()
            && !self.busy
            && self.welcome.is_none()
            && self.palette.is_none()
            && vault::face::look_to_confirm()
        {
            self.look_picture = vault::face::look_picture().map(shown);
            self.open(Modal::LearnLook);
        }
        if !matches!(self.modal, Some(Modal::LearnLook)) {
            self.look_picture = None;
        }
    }
    /// What to show while the camera runs; the first time, the face models
    /// download before the camera starts.
    pub(super) fn camera_prompt(&self, look: &str) -> String {
        match vault::face::download_mb(&self.p) {
            0 => look.to_string(),
            mb => format!("Downloading the face models ({mb} MB, once), then: {look}"),
        }
    }
    /// Start talking to the phone; the subscription runs it.
    pub(super) fn start_phone(
        &mut self,
        job: sauron::phone::Job,
        fill: Option<PhoneFill>,
        salt: [u8; 32],
    ) {
        self.phone_runs += 1;
        self.phone = Some(PhoneRun {
            id: self.phone_runs,
            job,
            fill,
            salt,
            qr: None,
            stage: sauron::phone::Stage::Preparing,
            status: "Getting ready…".into(),
        });
    }
    /// Show the Halo ring in a new state; the clock restarts only on a change.
    pub(super) fn set_halo(&mut self, kind: halo::Kind, purpose: FaceCheck) {
        if self.halo.map(|(k, _, p)| (k, p)) != Some((kind, purpose)) {
            self.halo = Some((kind, Instant::now(), purpose));
        }
    }
    /// The running face check ended badly: the ring turns red. With the login
    /// keyring locked there was no check, so the ring goes.
    pub(super) fn halo_failed(&mut self) {
        if self.error == vault::face::KEYRING_LOCKED {
            self.halo = None;
        }
        if let Some((_, _, purpose)) = self.halo {
            self.set_halo(halo::Kind::Failed, purpose);
        }
    }
    /// Sheets that offer the face check, where a switched-off camera matters.
    pub(super) fn uses_camera(m: Option<&Modal>) -> bool {
        matches!(
            m,
            Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Enroll | Setup::Password))
        ) || matches!(m, Some(Modal::Pass(mode)) if mode.decrypting())
    }
    /// The setup step after `step`, skipping what is already done.
    pub(super) fn setup_after(&self, step: Setup) -> Setup {
        match step {
            Setup::Intro if vault::face::download_mb(&self.p) > 0 => Setup::Download,
            Setup::Intro | Setup::Download if !self.face_enrolled => Setup::Enroll,
            Setup::Intro | Setup::Download | Setup::Enroll => Setup::Password,
            Setup::Password | Setup::Done => Setup::Done,
        }
    }
    /// Show a setup step; the download step starts downloading at once.
    pub(super) fn setup_step(&mut self, step: Setup) -> Task<Msg> {
        self.open(Modal::FaceSetup(step));
        if step != Setup::Download {
            return Task::none();
        }
        self.busy = true;
        let paths = self.p.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || vault::face::prepare_models(&paths))
                    .await
                    .map_err(|e| e.to_string())?
            },
            Msg::ModelsReady,
        )
    }
}

/// The "Was this you?" picture as iced shows it, without copying it: the
/// handle holds the picture itself, so the picture is wiped (by
/// [`Preview`]'s drop) once the question and the renderer have both let go
/// of it. The copy the renderer makes to draw it (the GPU texture and its
/// upload buffer, or the software renderer's pixels) is freed without being
/// wiped, because iced offers no way to wipe it; so are the camera frames
/// the picture was cut from (see docs/unlock-methods.md).
pub(super) fn shown(shot: Preview) -> Handle {
    let size = shot.size;
    Handle::from_rgba(size, size, Bytes::from_owner(shot))
}
