//! Face and phone unlock plumbing: how a face check shows, the face setup steps,
//! the camera prompt and starting a phone run.

use super::{halo, off_runtime_result, App, FaceCheck, Modal, Msg, PhoneFill, PhoneRun, Setup};
use iced::advanced::graphics::core::Bytes;
use iced::widget::image::Handle;
use iced::Task;
use sauron::face::{preview::Preview, Engine};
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
        // Its question may still be on its way out with it.
        if !matches!(self.modal, Some(Modal::LearnLook)) && !self.ask.leaving() {
            self.look_picture = None;
        }
    }
    /// The models the next face job uses: a face enrolled with older ones
    /// keeps them until it's enrolled again.
    pub(super) fn face_engine(&self) -> Engine {
        if self.face_again {
            Engine::NEWEST
        } else {
            vault::face::engine(&self.p)
        }
    }
    /// What to show while the camera runs; the first time, the face models
    /// download before the camera starts.
    pub(super) fn camera_prompt(&self, look: &str) -> String {
        match vault::face::download_mb(&self.p, self.face_engine()) {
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
            stage_at: Instant::now(),
            codes: 0,
            failed: None,
        });
    }
    /// Show the face check in a new state; the clock restarts only on a
    /// change, and the state before melts into it.
    pub(super) fn set_halo(&mut self, kind: halo::Kind, purpose: FaceCheck) {
        if self.halo.map(|(k, _, p)| (k, p)) != Some((kind, purpose)) {
            self.halo_from = self
                .halo
                .filter(|(_, _, p)| *p == purpose)
                .map(|(k, since, _)| (k, since.elapsed().as_secs_f32()));
            self.halo = Some((kind, Instant::now(), purpose));
        }
    }
    /// The running unlock has recognised the person: say so while their
    /// folders open.
    pub(super) fn poll_recognised(&mut self) {
        let looking = matches!(
            self.halo,
            Some((
                halo::Kind::Looking | halo::Kind::Hidden,
                _,
                FaceCheck::Unlock
            ))
        );
        if self.busy && looking && vault::face::recognised() {
            self.set_halo(halo::Kind::Matched, FaceCheck::Unlock);
        }
    }
    /// The folder password can be typed and sent while the camera given up
    /// for it (or a setup just left) is still stopping.
    pub(super) fn password_can_wait(&self) -> bool {
        self.face_stopping && matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting())
    }

    /// The camera has stopped: a password sent meanwhile goes ahead.
    pub(super) fn send_waiting(&mut self) -> Task<Msg> {
        let unlocking = matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting());
        if std::mem::take(&mut self.confirm_waiting) && unlocking && !self.pass.is_empty() {
            return self.update(Msg::Confirm);
        }
        Task::none()
    }

    /// The folders a face check opened are open: its sheet stays in view a
    /// moment, then leaves. Nothing waits for it, and it only shows where
    /// it can move, with nothing else asking for attention.
    pub(super) fn face_opened(
        &mut self,
        seen: Option<(halo::Kind, Instant)>,
        item: Option<String>,
    ) {
        let Some((kind, since)) = seen else { return };
        let now = Instant::now();
        let (at, from) = if kind == halo::Kind::Matched {
            (since, self.halo_from)
        } else {
            (now, Some((kind, since.elapsed().as_secs_f32())))
        };
        self.face_done = Some(halo::Leaving::new(at, from, item, now));
        self.follow_face_done(now);
    }
    /// After every message: that sheet goes once it has left, or as soon
    /// as anything else is in front or the window isn't.
    pub(super) fn follow_face_done(&mut self, now: Instant) {
        let Some(leaving) = &self.face_done else {
            return;
        };
        if leaving.over(now)
            || self.modal.is_some()
            || self.palette.is_some()
            || self.welcome.is_some()
            || !self.focused
            || self.hidden
            || self.calm()
        {
            self.face_done = None;
            halo::forget();
        }
    }
    /// A camera job starts, for `purpose`; `look` is what to do meanwhile.
    /// Every job starts here: [`stop_face`](Self::stop_face) leaves the
    /// camera told to stop, and the next one would end at once. `busy` stays
    /// until the job answers.
    pub(super) fn start_looking(&mut self, look: &str, purpose: FaceCheck) {
        self.busy = true;
        self.error = self.camera_prompt(look);
        vault::face::allow_looking();
        self.set_halo(halo::Kind::Looking, purpose);
    }
    /// Whether the camera job now running can be ended early: until the
    /// face is recognised, and not twice.
    pub(super) fn face_can_stop(&self) -> bool {
        self.busy
            && !self.face_stopping
            && matches!(
                self.halo,
                Some((halo::Kind::Looking | halo::Kind::Hidden, ..))
            )
    }
    /// End it. `busy` stays until it has, so no other starts meanwhile.
    pub(super) fn stop_face(&mut self) {
        vault::face::stop_looking();
        // It may still be getting models that went missing.
        vault::face::cancel_download();
        self.face_stopping = true;
        self.halo = None;
        self.scan = None;
        self.error.clear();
    }
    /// The running face check ended badly: it goes out of focus. With the
    /// login keyring locked there was no check, so its picture goes.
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
            Some(
                Modal::FaceSettings
                    | Modal::FaceChanged
                    | Modal::FaceSetup(Setup::Enroll | Setup::Password)
            )
        ) || matches!(m, Some(Modal::Pass(mode)) if mode.decrypting())
    }
    /// The setup step after `step`, skipping what is already done.
    pub(super) fn setup_after(&self, step: Setup) -> Setup {
        match step {
            Setup::Intro if vault::face::download_mb(&self.p, self.face_engine()) > 0 => {
                Setup::Download
            }
            Setup::Intro | Setup::Download if !self.face_enrolled => Setup::Enroll,
            Setup::Intro | Setup::Download | Setup::Enroll => Setup::Password,
            Setup::Password | Setup::Done => Setup::Done,
        }
    }
    /// Show a setup step; the download step starts downloading at once.
    pub(super) fn setup_step(&mut self, step: Setup) -> Task<Msg> {
        self.open(Modal::FaceSetup(step));
        match step {
            Setup::Download => (),
            // The camera starts by itself, for someone who's there to see it
            // (a download can end with the window closed): the step only
            // asks for a look.
            Setup::Enroll if self.camera_on && self.focused && !self.hidden => {
                return self.update(Msg::FaceEnroll)
            }
            _ => return Task::none(),
        }
        self.busy = true;
        let (paths, engine) = (self.p.clone(), self.face_engine());
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || vault::face::prepare_models(&paths, engine))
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
