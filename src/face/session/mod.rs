//! The enroll and verify loops. Verifying keeps the timing, thresholds and
//! messages of the earlier Python version for SFace profiles (ArcFace uses
//! `Engine::threshold` and `Engine::strong`); enrolling is guided, asking the
//! person to roll their head around so the profile knows it from every side.
//!
//! - `pipeline`: the loaded models, finding a face and its fingerprint.
//! - `enroll`: the guided enrollment ring.
//! - `verify`: matching pictures against a saved profile.
//! - `camera_wait`: finding the camera and waiting while it is hidden.
//! - `miss`: the near-miss memory.
//! - `trace`: what the camera did, for the bug report.
//!
//! This file runs the camera for both loops and publishes the enrollment
//! view.
mod camera_wait;
mod enroll;
mod miss;
mod pipeline;
mod trace;
mod verify;

pub use super::models::Models;
pub use camera_wait::{
    camera_hidden, camera_present, classify, Attempt, Haze, HazeWatch, CAMERA_DARK, CAMERA_HIDDEN,
    CAMERA_NO_PICTURES, CAMERA_OFF, CAMERA_SILENT, CAMERA_STILL_HIDDEN,
};
pub use enroll::{Enrollment, Progress, Sample, ANGLES, TICKS};
pub use miss::{expire_miss, forget_miss, has_miss, remember_miss, since_boot, take_miss, Miss};
pub use pipeline::{fingerprint, Detector, Pipeline, Recognizer};
pub use trace::camera_trace;
pub use verify::{Verification, NO_MATCH};

use super::{camera, pose, preview, yunet, Gray, Profile, Reference};
use camera_wait::{open_when_shown, restart, HiddenWhile, NEXT_PICTURE_MS};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// Lock `m`, carrying on with its data even if a thread panicked holding it.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    Done,
    Fail(String),
}

/// One lit picture, and the single face in it if there is one.
pub struct Seen<'a> {
    pub frame: &'a Gray,
    pub face: Option<yunet::Face>,
    pub now: Instant,
    pipeline: &'a Pipeline,
}

impl Seen<'_> {
    /// The face's fingerprint; slow, so worked out only when asked for.
    pub fn fingerprint(&self) -> Result<Option<Vec<f32>>, String> {
        match &self.face {
            Some(face) => self.pipeline.embed(self.frame, face),
            None => Ok(None),
        }
    }

    /// A detection score worth learning a head angle from.
    pub fn confident(&self) -> f32 {
        self.pipeline.confident()
    }
}

/// Set to end the running camera job early (see [`stop`]).
static STOP: AtomicBool = AtomicBool::new(false);

/// What a job ended by [`stop`] fails with.
pub const STOPPED: &str = "Stopped before the face check finished.";

/// End the running camera job, if one runs: it fails with [`STOPPED`]
/// before its next picture. A face check that had already compared a
/// picture still counts as a failed try.
pub fn stop() {
    STOP.store(true, Ordering::Relaxed);
}

/// Let the next job run. Called before starting one, so a [`stop`] that
/// came just after the last job ended isn't kept for it.
pub fn allow() {
    STOP.store(false, Ordering::Relaxed);
}

fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// How a camera run ended without an error.
enum Ended {
    Done,
    /// Time ran out; `usable` pictures had a face.
    TimedOut {
        usable: u32,
    },
}

fn timed_out(usable: u32) -> String {
    if usable > 0 {
        "Could not get a consistent match. Face the camera and try again."
    } else {
        "No clear face detected. Check the camera shutter and face the IR camera."
    }
    .into()
}

/// Run the camera until `observe` is done or fails, or time runs out.
fn run(
    models: &Models,
    seconds: u64,
    mut observe: impl FnMut(Seen) -> Step,
) -> Result<Ended, String> {
    let mut trace = trace::Trace::default();
    // The recogniser loads while the camera opens: for ArcFace that's most
    // of the wait before the first look.
    let (opened, recognizer) = std::thread::scope(|scope| {
        let loading = scope.spawn(|| Recognizer::load(models));
        let opened = open_when_shown(&mut trace);
        let recognizer = loading
            .join()
            .unwrap_or_else(|_| Err("Cannot load the face recognition model.".into()));
        (opened, recognizer)
    });
    let (mut cam, first) = opened?;
    let pipeline = Pipeline::with(models, recognizer?, cam.width, cam.height)?;
    let _clear = HiddenWhile;
    let look = Duration::from_secs(seconds);
    // The time to look starts once the camera is showing.
    let mut deadline = Instant::now() + look;
    let mut usable = 0;
    let mut hidden = HazeWatch::default();
    let mut first = Some(first);
    while hidden.waiting() || Instant::now() < deadline {
        if stopped() {
            return Err(STOPPED.into());
        }
        let frame = match first.take() {
            Some(frame) => frame,
            None => cam.frame(NEXT_PICTURE_MS).map_err(|_| CAMERA_SILENT)?,
        };
        let lit = frame.is_lit();
        let hazy = lit.then(|| frame.is_hazy());
        trace.picture(&frame, hazy);
        let now = Instant::now();
        let haze = hidden.frame(hazy, now);
        // The light never came on: restart the camera once, then start over.
        if hidden.never_lit(now) && trace.may_restart() {
            let (reopened, picture) = restart(cam, &mut trace)?;
            cam = reopened;
            first = Some(picture);
            hidden = HazeWatch::default();
            deadline = Instant::now() + look;
            continue;
        }
        match haze {
            Haze::Clear => (),
            Haze::Hidden => continue,
            Haze::Shown => deadline = Instant::now() + look,
            Haze::GaveUp => return Err(hidden.gave_up().into()),
        }
        // The IR emitter pulses on alternating exposures; skip unlit frames.
        if !lit {
            continue;
        }
        let face = pipeline.find(&frame)?;
        if face.is_some() {
            usable += 1;
        }
        let seen = Seen {
            frame: &frame,
            face,
            now: Instant::now(),
            pipeline: &pipeline,
        };
        match observe(seen) {
            Step::Continue => (),
            Step::Done => return Ok(Ended::Done),
            Step::Fail(message) => return Err(message),
        }
    }
    Ok(Ended::TimedOut { usable })
}

/// What the app shows while enrolling: the round preview and the ring.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Goes up with every new picture.
    pub seq: u64,
    pub preview: Option<Arc<preview::Preview>>,
    pub progress: Progress,
}

/// The running enrollment's view; `None` when none runs.
static VIEW: Mutex<Option<View>> = Mutex::new(None);

/// What the running enrollment shows, if one runs.
pub fn enroll_view() -> Option<View> {
    lock(&VIEW).clone()
}

fn publish(view: Option<View>) {
    *lock(&VIEW) = view;
}

/// Change the running enrollment's view (the ring and the mirror come from
/// different threads); `seq` goes up.
fn update_view(change: impl FnOnce(&mut View)) {
    let mut slot = lock(&VIEW);
    let view = slot.get_or_insert_with(View::default);
    change(view);
    view.seq += 1;
}

/// The colour webcam, shown in the mirror while the infrared camera does the
/// recognising. Runs in its own thread so it never slows the ring; stops
/// (and closes the camera) when dropped. Its pictures are never recognised
/// or saved.
struct ColorMirror {
    stop: Arc<AtomicBool>,
    /// Whether it is sending pictures, so the infrared mirror isn't needed.
    live: Arc<AtomicBool>,
    /// Where the infrared camera last saw the face; see [`preview::place`].
    face: Arc<Mutex<Option<[f32; 3]>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ColorMirror {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(AtomicBool::new(false));
        let face = Arc::new(Mutex::new(None));
        let (s, l, f) = (stop.clone(), live.clone(), face.clone());
        let thread = std::thread::Builder::new()
            .name("face-mirror".into())
            .spawn(move || {
                let infrared = camera::discover().into_iter().next();
                let Some(device) = camera::discover_color(infrared.as_deref()) else {
                    return;
                };
                let Ok(mut cam) = camera::Camera::open_color(&device) else {
                    return;
                };
                let mut framer = preview::Framer::default();
                while !s.load(Ordering::Relaxed) {
                    match cam.color_frame(300) {
                        Ok(image) => {
                            let place = *lock(&f);
                            let shot = Arc::new(framer.shot_color(&image, place));
                            update_view(|v| v.preview = Some(shot));
                            l.store(true, Ordering::Relaxed);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => (),
                        Err(_) => break,
                    }
                }
                l.store(false, Ordering::Relaxed);
            })
            .ok();
        Self {
            stop,
            live,
            face,
            thread,
        }
    }

    fn live(&self) -> bool {
        self.live.load(Ordering::Relaxed)
    }

    fn follow(&self, place: [f32; 3]) {
        *lock(&self.face) = Some(place);
    }
}

impl Drop for ColorMirror {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Clears [`VIEW`] however the enrollment ends.
struct ViewWhile;
impl Drop for ViewWhile {
    fn drop(&mut self) {
        publish(None);
    }
}

/// How long the guided enrollment may take once the camera shows.
const ENROLL_SECONDS: u64 = 60;
/// How long a face check looks once the camera shows.
const VERIFY_SECONDS: u64 = 6;

/// Guide the person through looking straight ahead and rolling their head
/// around, and return the new profile. If time runs out with at least half
/// the angles seen, that profile is kept.
pub fn enroll(models: &Models) -> Result<Profile, String> {
    let mut enrollment = Enrollment::new(models.engine);
    let mut framer = preview::Framer::default();
    let _clear = ViewWhile;
    // Dropped (stopping the webcam) before the view is cleared.
    let mirror = ColorMirror::start();
    let ended = run(models, ENROLL_SECONDS, |seen| {
        let raw = seen
            .face
            .as_ref()
            .filter(|f| pose::usable(f, seen.frame, seen.confident()))
            .and_then(pose::measure);
        let mut failure = None;
        let step = enrollment.observe_lazy(raw, seen.now, &mut || {
            seen.fingerprint().unwrap_or_else(|e| {
                failure = Some(e);
                None
            })
        });
        if let Some(e) = failure {
            return Step::Fail(e);
        }
        if let Some(face) = &seen.face {
            mirror.follow(preview::place(face, seen.frame));
        }
        // Without a colour webcam, the infrared picture is the mirror.
        let infrared =
            (!mirror.live()).then(|| Arc::new(framer.shot(seen.frame, seen.face.as_ref())));
        let progress = enrollment.progress(seen.now);
        update_view(|v| {
            v.progress = progress;
            if let Some(shot) = infrared {
                v.preview = Some(shot);
            }
        });
        step
    })?;
    drop(mirror);
    match (ended, enrollment.profile()) {
        (_, Some(data)) => Ok(Profile {
            engine: models.engine,
            data,
        }),
        (Ended::TimedOut { usable }, None) if !enrollment.looked_straight() => Err(timed_out(usable)),
        _ => Err("Sauron didn't see enough of your face's angles. Try again, and roll your head a little further in each direction.".into()),
    }
}

/// Why a face check didn't pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// What to tell the person.
    pub message: String,
    /// Whether a face was compared with the profile first. Only then is it
    /// a failed try: a busy camera or a missing model says nothing about
    /// whose face it was.
    pub compared: bool,
}

impl Refused {
    /// A problem met before any face was compared.
    pub fn before_looking(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            compared: false,
        }
    }
}

/// Look for [`VERIFY_SECONDS`] and require the enrolled face.
pub fn verify(models: &Models, reference: &Reference) -> Result<(), Refused> {
    if models.engine != reference.profile.engine {
        return Err(Refused::before_looking(
            "The face models don't match the saved face profile.",
        ));
    }
    forget_miss();
    let mut verification = Verification::for_reference(reference);
    let mut compared = false;
    // The picture of the closest look, shown if "Was this you?" is asked.
    let mut picture = None;
    let ended = run(models, VERIFY_SECONDS, |seen| match seen.fingerprint() {
        Ok(Some(vector)) => {
            compared = true;
            let step = verification.observe(&vector);
            if verification.kept() {
                picture = Some(preview::Framer::default().shot(seen.frame, seen.face.as_ref()));
            }
            step
        }
        Ok(None) => Step::Continue,
        Err(e) => Step::Fail(e),
    });
    let result = match ended {
        Ok(Ended::Done) => Ok(()),
        Ok(Ended::TimedOut { usable }) => Err(timed_out(usable)),
        Err(e) => Err(e),
    };
    // A failed check that was probably the owner: kept briefly, with its
    // picture, in case the folder password comes next.
    if let (Err(_), Some((score, fingerprint))) = (&result, verification.near_miss()) {
        let miss = Miss::new(reference.profile.engine, *score, fingerprint.clone());
        remember_miss(miss.with_picture(picture));
    }
    result.map_err(|message| Refused { message, compared })
}
