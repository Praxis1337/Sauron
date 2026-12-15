//! The enroll and verify loops. Verifying keeps the timing, thresholds and
//! messages of the earlier Python version; enrolling is guided, asking the
//! person to roll their head around so the profile knows it from every side.
use super::{
    arcface, camera, clahe, normalize, pose, preview, profile_similarity, scrfd, sface, similarity,
    template, yunet, Engine, Gray, Profile, MIN_SIMILARITY,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// An engine's two ONNX models, already checked against their pinned SHA-256.
pub struct Models {
    pub engine: Engine,
    pub detector: Vec<u8>,
    pub recognizer: Vec<u8>,
}

/// A loaded face detector.
pub enum Detector {
    YuNet(yunet::Detector),
    Scrfd(scrfd::Detector),
}

/// A loaded recogniser. It doesn't depend on the camera, so it loads (the
/// slow part, for ArcFace) while the camera opens.
pub enum Recognizer {
    SFace(sface::Recognizer),
    ArcFace(arcface::Recognizer),
}

impl Recognizer {
    pub fn load(models: &Models) -> Result<Self, String> {
        Ok(match models.engine {
            Engine::SFace => Recognizer::SFace(sface::Recognizer::load(&models.recognizer)?),
            Engine::ArcFace => Recognizer::ArcFace(arcface::Recognizer::load(&models.recognizer)?),
        })
    }
}

/// The loaded detector and recogniser of one engine.
pub struct Pipeline {
    detector: Detector,
    recognizer: Recognizer,
}

impl Pipeline {
    pub fn load(models: &Models, width: usize, height: usize) -> Result<Self, String> {
        Self::with(models, Recognizer::load(models)?, width, height)
    }

    /// With a recogniser already loaded, for pictures of this size.
    pub fn with(
        models: &Models,
        recognizer: Recognizer,
        width: usize,
        height: usize,
    ) -> Result<Self, String> {
        let detector = match models.engine {
            Engine::SFace => {
                Detector::YuNet(yunet::Detector::load(&models.detector, width, height)?)
            }
            Engine::ArcFace => {
                Detector::Scrfd(scrfd::Detector::load(&models.detector, width, height)?)
            }
        };
        Ok(Self {
            detector,
            recognizer,
        })
    }

    pub fn engine(&self) -> Engine {
        match self.recognizer {
            Recognizer::SFace(_) => Engine::SFace,
            Recognizer::ArcFace(_) => Engine::ArcFace,
        }
    }

    fn detect(&self, frame: &Gray) -> Result<Vec<yunet::Face>, String> {
        match &self.detector {
            Detector::YuNet(detector) => detector.detect(frame),
            Detector::Scrfd(detector) => detector.detect(frame),
        }
    }

    /// A detection score worth learning a head angle from. SCRFD scores sit
    /// lower than YuNet's for the same face, and lower still for a face
    /// tilted down, so for SCRFD anything it reports will do.
    pub fn confident(&self) -> f32 {
        match self.detector {
            Detector::YuNet(_) => 0.85,
            Detector::Scrfd(_) => scrfd::SCORE_THRESHOLD,
        }
    }

    /// The single face in a frame: detect on the original, falling back to
    /// CLAHE for dim exposures. `None` without a face.
    pub fn find(&self, frame: &Gray) -> Result<Option<yunet::Face>, String> {
        let mut faces = self.detect(frame)?;
        if faces.is_empty() {
            faces = self.detect(&clahe::apply(frame, 2.0, 8, 8))?;
        }
        match faces.len() {
            0 => Ok(None),
            1 => Ok(faces.pop()),
            _ => Err("Multiple faces detected. Try again with only your face in view.".into()),
        }
    }

    /// A found face's unit-length fingerprint, aligned and encoded from the
    /// original image (saved profiles were made that way).
    pub fn embed(&self, frame: &Gray, face: &yunet::Face) -> Result<Option<Vec<f32>>, String> {
        let aligned = sface::align(frame, face);
        let raw = match &self.recognizer {
            Recognizer::SFace(recognizer) => recognizer.embed(&aligned)?,
            Recognizer::ArcFace(recognizer) => recognizer.embed(&aligned)?,
        };
        Ok(normalize(&raw))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    Done,
    Fail(String),
}

/// Ticks around the enrollment ring, 5 degrees apart.
pub const TICKS: usize = 72;
/// Head angles kept in the profile besides straight ahead, 30 degrees apart.
pub const ANGLES: usize = 12;
/// Straight-ahead pictures that set where the person's straight ahead is.
const STRAIGHT_SAMPLES: usize = 3;
/// How still the head must stay (in pose units) while looking straight.
const STEADY: f32 = 0.25;
/// How far the head must turn (in pose units) to light a tick.
const TURNED: f32 = 0.5;
/// Ticks lit on each side of the one the head points at.
const SPREAD: usize = 2;
/// How often, at most, the ring checks it is still the same person while
/// it only follows the head (a fingerprint takes several pictures' time).
const RECHECK: Duration = Duration::from_secs(1);
/// How long without a new tick before suggesting where to turn.
const HINT_AFTER: Duration = Duration::from_millis(2500);
/// With this share of the ring lit, a while without a new tick finishes the
/// enrollment anyway: some heads and cameras can't reach every last angle.
const NEARLY_DONE: f32 = 0.75;
/// How long without a new tick that takes, once [`NEARLY_DONE`].
const SETTLE_AFTER: Duration = Duration::from_secs(4);

/// One usable picture: its fingerprint and head pose.
pub struct Sample {
    pub vector: Vec<f32>,
    pub raw: pose::Raw,
}

/// What the enrollment ring shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// How much of looking straight ahead is done, 0 to 1.
    pub straight: f32,
    /// Which ticks are lit, clockwise from the right of the ring.
    pub lit: Vec<bool>,
    /// Where the head points now, once straight ahead is known.
    pub pose: Option<pose::Pose>,
    /// Where to turn next, after a while with no new tick.
    pub hint: Option<&'static str>,
}

/// The guided enrollment: look straight ahead, then roll the head around
/// until every tick of the ring is lit. Keeps one straight-ahead fingerprint
/// and one for each of [`ANGLES`] directions.
#[derive(Default)]
pub struct Enrollment {
    /// Similarity that counts as the same person; SFace's when unset.
    threshold: Option<f32>,
    straight: Vec<(Vec<f32>, pose::Raw)>,
    base: Option<pose::Raw>,
    angles: Vec<Option<(Vec<f32>, f32)>>,
    lit: Vec<bool>,
    last: Option<Instant>,
    pose: Option<pose::Pose>,
    /// When the last tick lit (or the ring started).
    news: Option<Instant>,
    /// When a fingerprint last confirmed it is the same person.
    checked: Option<Instant>,
}

impl Enrollment {
    pub fn new(engine: Engine) -> Self {
        Self {
            threshold: Some(engine.threshold()),
            ..Self::default()
        }
    }

    fn threshold(&self) -> f32 {
        self.threshold.unwrap_or(MIN_SIMILARITY)
    }

    /// [`Enrollment::observe_lazy`] with the fingerprint already worked out.
    pub fn observe(&mut self, sample: Option<Sample>, now: Instant) -> Step {
        match sample {
            Some(Sample { vector, raw }) => {
                let mut vector = Some(vector);
                self.observe_lazy(Some(raw), now, &mut || vector.take())
            }
            None => self.observe_lazy(None, now, &mut || None),
        }
    }

    /// One picture: the head pose of its usable face (`None`: no usable
    /// face). The ring follows the pose alone; `fingerprint` is called (it
    /// is slow) only to learn a new angle, to look straight ahead, or about
    /// once a second to check it is still the same person.
    pub fn observe_lazy(
        &mut self,
        raw: Option<pose::Raw>,
        now: Instant,
        fingerprint: &mut dyn FnMut() -> Option<Vec<f32>>,
    ) -> Step {
        if self.settled(now) {
            return Step::Done;
        }
        let Some(raw) = raw else {
            self.pose = None;
            return Step::Continue;
        };
        let Some(base) = self.base else {
            return self.look_straight(raw, now, fingerprint);
        };
        let pose = pose::Pose::from(raw, base);
        self.pose = Some(pose);
        let amount = pose.amount();
        if amount < TURNED {
            return Step::Continue;
        }
        let turn = pose.angle() / std::f32::consts::TAU;
        let slot = (turn * ANGLES as f32).round() as usize % ANGLES;
        let stale = self
            .checked
            .is_none_or(|t| now.duration_since(t) >= RECHECK);
        if self.angles[slot].is_none() || stale {
            let Some(vector) = fingerprint() else {
                return Step::Continue;
            };
            // Only the same person: close to something already learned. The
            // head moves smoothly, so each new angle is close to a neighbour.
            let known = self
                .straight
                .iter()
                .map(|(v, _)| v)
                .chain(self.angles.iter().flatten().map(|(v, _)| v));
            if known
                .map(|v| similarity(v, &vector))
                .fold(f32::NEG_INFINITY, f32::max)
                < self.threshold()
            {
                return Step::Continue;
            }
            self.checked = Some(now);
            if self.angles[slot].is_none() {
                self.angles[slot] = Some((vector, amount));
            }
        }
        let tick = (turn * TICKS as f32).round() as usize % TICKS;
        for i in 0..=2 * SPREAD {
            let t = (tick + TICKS + i - SPREAD) % TICKS;
            if !self.lit[t] {
                self.lit[t] = true;
                self.news = Some(now);
            }
        }
        if self.lit.iter().all(|&l| l) {
            Step::Done
        } else {
            Step::Continue
        }
    }

    /// Most of the ring is lit and nothing new has come for a while.
    fn settled(&self, now: Instant) -> bool {
        let lit = self.lit.iter().filter(|&&l| l).count();
        lit as f32 >= NEARLY_DONE * TICKS as f32
            && self
                .news
                .is_some_and(|t| now.duration_since(t) >= SETTLE_AFTER)
            && self.profile().is_some()
    }

    fn look_straight(
        &mut self,
        raw: pose::Raw,
        now: Instant,
        fingerprint: &mut dyn FnMut() -> Option<Vec<f32>>,
    ) -> Step {
        if self
            .last
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(180))
        {
            return Step::Continue;
        }
        let Some(vector) = fingerprint() else {
            return Step::Continue;
        };
        let sample = Sample { vector, raw };
        if let Some((first, first_raw)) = self.straight.first() {
            if similarity(&sample.vector, first) < self.threshold() {
                return Step::Continue;
            }
            // Still moving: start over from here.
            if pose::Pose::from(sample.raw, *first_raw).amount() > STEADY {
                self.straight.clear();
            }
        }
        self.straight.push((sample.vector, sample.raw));
        self.last = Some(now);
        if self.straight.len() == STRAIGHT_SAMPLES {
            let n = STRAIGHT_SAMPLES as f32;
            self.base = Some(pose::Raw {
                yaw: self.straight.iter().map(|(_, r)| r.yaw).sum::<f32>() / n,
                pitch: self.straight.iter().map(|(_, r)| r.pitch).sum::<f32>() / n,
            });
            self.angles = vec![None; ANGLES];
            self.lit = vec![false; TICKS];
            self.news = Some(now);
            self.checked = Some(now);
            self.pose = Some(pose::Pose::default());
        }
        Step::Continue
    }

    /// What the ring shows now.
    pub fn progress(&self, now: Instant) -> Progress {
        let stuck = self
            .news
            .is_some_and(|t| now.duration_since(t) >= HINT_AFTER);
        Progress {
            straight: if self.base.is_some() {
                1.
            } else {
                self.straight.len() as f32 / STRAIGHT_SAMPLES as f32
            },
            lit: if self.lit.is_empty() {
                vec![false; TICKS]
            } else {
                self.lit.clone()
            },
            pose: self.pose,
            hint: if stuck { Some(hint(&self.lit)) } else { None },
        }
    }

    /// The profile to save: the straight-ahead fingerprints' mean, then one
    /// fingerprint per angle seen. `None` until straight ahead and at least
    /// half the angles are known.
    pub fn profile(&self) -> Option<Vec<f32>> {
        self.base?;
        let straight: Vec<Vec<f32>> = self.straight.iter().map(|(v, _)| v.clone()).collect();
        let angles: Vec<&Vec<f32>> = self.angles.iter().flatten().map(|(v, _)| v).collect();
        if angles.len() * 2 < ANGLES {
            return None;
        }
        let mut profile = template(&straight)?;
        for v in angles {
            profile.extend_from_slice(v);
        }
        Some(profile)
    }
}

/// Where to turn: toward the middle of the longest run of unlit ticks.
fn hint(lit: &[bool]) -> &'static str {
    if !lit.contains(&true) {
        return "Move your head slowly in a circle.";
    }
    let n = lit.len();
    let (mut best, mut best_len) = (0, 0);
    for start in (0..n).filter(|&i| !lit[i] && lit[(i + n - 1) % n]) {
        let len = (0..n).take_while(|j| !lit[(start + j) % n]).count();
        if len > best_len {
            (best, best_len) = (start, len);
        }
    }
    if best_len == 0 {
        return "Move your head slowly in a circle.";
    }
    let middle = (best as f32 + (best_len as f32 - 1.) / 2.) / n as f32;
    // Eight directions, clockwise from the right (the screen's y points down).
    [
        "Turn your head a little more to the right.",
        "Tilt your head down and to the right.",
        "Tilt your head down a little more.",
        "Tilt your head down and to the left.",
        "Turn your head a little more to the left.",
        "Tilt your head up and to the left.",
        "Tilt your head up a little more.",
        "Tilt your head up and to the right.",
    ][(middle * 8.).round() as usize % 8]
}

/// Needs three matching exposures in a row; three misses in total fail.
/// One picture at or above `strong` is enough on its own. Misses scoring at
/// least `floor` are remembered (see [`Miss`]).
pub struct Verification<'a> {
    reference: &'a [f32],
    threshold: f32,
    strong: Option<f32>,
    floor: Option<f32>,
    matches: u32,
    misses: u32,
    /// Misses at or above `floor`, and the best of them.
    near: u32,
    /// Wiped when replaced or dropped.
    best_near: Option<(f32, Zeroizing<Vec<f32>>)>,
}

impl<'a> Verification<'a> {
    pub fn new(reference: &'a [f32], threshold: f32) -> Self {
        Self {
            reference,
            threshold,
            strong: None,
            floor: None,
            matches: 0,
            misses: 0,
            near: 0,
            best_near: None,
        }
    }

    /// The rules of `engine`: its threshold, strong match and learn floor.
    pub fn for_engine(reference: &'a [f32], engine: Engine) -> Self {
        Self {
            strong: engine.strong(),
            floor: engine.learn_floor(),
            ..Self::new(reference, engine.threshold())
        }
    }

    /// The best near miss, if the owner probably just looks different: at
    /// least two pictures scored between the learn floor and the threshold.
    pub fn near_miss(&self) -> Option<&(f32, Zeroizing<Vec<f32>>)> {
        self.best_near.as_ref().filter(|_| self.near >= 2)
    }

    pub fn observe(&mut self, vector: &[f32]) -> Step {
        let score = profile_similarity(self.reference, vector);
        if self.strong.is_some_and(|strong| score >= strong) {
            return Step::Done;
        }
        if score >= self.threshold {
            self.matches += 1;
            if self.matches == 3 {
                return Step::Done;
            }
        } else {
            if self.floor.is_some_and(|floor| score >= floor) {
                self.near += 1;
                if self
                    .best_near
                    .as_ref()
                    .is_none_or(|(best, _)| score > *best)
                {
                    self.best_near = Some((score, Zeroizing::new(vector.to_vec())));
                }
            }
            self.matches = 0;
            self.misses += 1;
            if self.misses == 3 {
                return Step::Fail("Face did not match across three usable exposures.".into());
            }
        }
        Step::Continue
    }
}

/// No infrared camera at all: on most laptops the camera key or privacy
/// switch removes the device until it is turned back on.
pub const CAMERA_OFF: &str =
    "Your camera is turned off. Turn it on with your camera key or privacy switch, then try again.";
/// The camera stopped sending pictures part-way through.
pub const CAMERA_SILENT: &str =
    "Your camera stopped sending pictures. It may have been hidden: show your camera, then try again.";
/// Shown while waiting: a hidden (retracted or covered) camera sends no
/// picture at all, though the device is still there.
pub const CAMERA_HIDDEN: &str =
    "Your camera is hidden. Show your camera (pop it up or open its cover) to continue.";
/// The camera stayed hidden for the whole wait.
pub const CAMERA_STILL_HIDDEN: &str =
    "Your camera stayed hidden, so Sauron stopped waiting. Show your camera, then try again.";
/// How long to wait for a hidden camera to be shown.
const HIDDEN_WAIT: Duration = Duration::from_secs(30);
/// How long every lit picture must look like haze before Sauron says the
/// camera is hidden.
const HAZE_GRACE: Duration = Duration::from_millis(1500);
/// Clear pictures in a row that count as the camera being shown. A hidden
/// camera now and then sends a single dim exposure that isn't haze.
const CLEAR_RUN: u32 = 3;
/// No lit picture for this long means the IR emitter is off. A working
/// camera lights every other exposure (about 15 a second); a hidden one
/// switches its emitter off within about 1.5 s, and back on once shown.
const LIGHT_OFF: Duration = Duration::from_secs(1);
/// Unlit pictures in a row that, with [`LIGHT_OFF`], mean the emitter is off.
/// A working camera alternates lit and unlit pictures.
const DARK_RUN: u32 = 6;
/// How long one attempt waits for a first picture.
const FIRST_PICTURE_MS: i32 = 1500;

/// Set while a face check is waiting for a hidden camera, so the app can ask
/// the person to show it. Only one face check runs at a time.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the running face check is waiting for a hidden camera.
pub fn camera_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

/// Clears [`HIDDEN`] however the wait ends.
struct HiddenWhile;
impl Drop for HiddenWhile {
    fn drop(&mut self) {
        HIDDEN.store(false, Ordering::Relaxed);
    }
}

/// What one attempt to get a picture found.
#[derive(Debug, PartialEq, Eq)]
pub enum Attempt {
    Picture,
    /// No picture, or the device vanished: hidden or switched off. Try again.
    Hidden,
    /// Something waiting won't fix.
    Fail(String),
}

/// Sort an error from opening the camera or reading its first picture.
pub fn classify(error: &std::io::Error) -> Attempt {
    match (error.kind(), error.raw_os_error()) {
        (std::io::ErrorKind::TimedOut, _) => Attempt::Hidden,
        (_, Some(code)) if [libc::ENODEV, libc::ENOENT, libc::EIO, libc::ENXIO].contains(&code) => {
            Attempt::Hidden
        }
        (_, Some(libc::EBUSY)) => {
            Attempt::Fail("Another app is using the camera. Close it and try again.".into())
        }
        _ => Attempt::Fail(
            "Cannot open the camera. Close other camera applications and retry.".into(),
        ),
    }
}
/// What [`HazeWatch`] makes of a lit picture.
#[derive(Debug, PartialEq, Eq)]
pub enum Haze {
    /// A normal picture; carry on.
    Clear,
    /// Looks hidden (or about to be called hidden): skip this picture.
    Hidden,
    /// Was hidden and is now shown: restart the time to look.
    Shown,
    /// Stayed hidden too long.
    GaveUp,
}

/// Notices a hidden camera, which sends a moment of hazy pictures (of its
/// cover or housing) and then switches its IR light off; says so through
/// [`HIDDEN`], and notices when the camera is shown again.
#[derive(Default)]
pub struct HazeWatch {
    since: Option<Instant>,
    announced: bool,
    clear_run: u32,
    /// The last lit picture, or the first picture of all.
    last_light: Option<Instant>,
    /// Unlit pictures since the last lit one.
    dark_run: u32,
}

impl HazeWatch {
    /// Waiting for the camera to be shown; the look timer is paused.
    pub fn waiting(&self) -> bool {
        self.since.is_some()
    }

    /// Record one picture: `None` for an unlit exposure, else whether the lit
    /// picture is haze. Unlit pictures still count toward giving up, since a
    /// hidden camera may stop lighting its emitter.
    pub fn frame(&mut self, hazy: Option<bool>, now: Instant) -> Haze {
        let last_light = *self.last_light.get_or_insert(now);
        let hazy = match hazy {
            Some(_) => {
                self.last_light = Some(now);
                self.dark_run = 0;
                hazy
            }
            // The emitter is off: as good as a picture of the cover. Several
            // unlit pictures in a row, not just time passing, since a slow
            // computer may take over a second to look at one picture.
            None if {
                self.dark_run += 1;
                self.dark_run >= DARK_RUN && now.duration_since(last_light) >= LIGHT_OFF
            } =>
            {
                self.since.get_or_insert(last_light);
                Some(true)
            }
            None => None,
        };
        let waited_out = self
            .since
            .is_some_and(|since| now.duration_since(since) >= HIDDEN_WAIT);
        match hazy {
            _ if waited_out => Haze::GaveUp,
            None if self.waiting() => Haze::Hidden,
            None => Haze::Clear,
            Some(true) => {
                self.clear_run = 0;
                let since = *self.since.get_or_insert(now);
                if now.duration_since(since) >= HAZE_GRACE && !self.announced {
                    self.announced = true;
                    HIDDEN.store(true, Ordering::Relaxed);
                }
                Haze::Hidden
            }
            Some(false) => {
                if !self.waiting() {
                    return Haze::Clear;
                }
                self.clear_run += 1;
                if self.clear_run < CLEAR_RUN {
                    return Haze::Hidden;
                }
                self.since = None;
                self.clear_run = 0;
                if std::mem::take(&mut self.announced) {
                    HIDDEN.store(false, Ordering::Relaxed);
                    return Haze::Shown;
                }
                Haze::Clear
            }
        }
    }
}

/// The infrared camera found last time, so later checks needn't open it.
static KNOWN_CAMERA: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Whether an infrared camera is connected and switched on. Finding the
/// camera means opening every video device, which powers the camera up for
/// a moment; so once found, only its device entry is checked (a camera
/// switched off with its key or switch disappears), and it is searched for
/// again only when that entry is gone.
pub fn camera_present() -> bool {
    let mut known = KNOWN_CAMERA.lock().unwrap_or_else(|e| e.into_inner());
    if known.as_ref().is_some_and(|path| path.exists()) {
        return true;
    }
    *known = camera::discover().into_iter().next();
    known.is_some()
}

/// The single infrared camera, as the earlier Python version required.
fn only_camera() -> Result<std::path::PathBuf, String> {
    let mut found = camera::discover();
    match found.len() {
        0 => Err(CAMERA_OFF.into()),
        1 => Ok(found.remove(0)),
        _ => Err(
            "More than one infrared camera was found, so Sauron can't tell which one to use."
                .into(),
        ),
    }
}

/// Fingerprint one frame with YuNet and SFace; see [`Pipeline::fingerprint`].
pub fn fingerprint(
    detector: &yunet::Detector,
    recognizer: &sface::Recognizer,
    frame: &Gray,
) -> Result<Option<Vec<f32>>, String> {
    let mut faces = detector.detect(frame)?;
    if faces.is_empty() {
        faces = detector.detect(&clahe::apply(frame, 2.0, 8, 8))?;
    }
    match faces.len() {
        0 => Ok(None),
        1 => Ok(normalize(
            &recognizer.embed(&sface::align(frame, &faces[0]))?,
        )),
        _ => Err("Multiple faces detected. Try again with only your face in view.".into()),
    }
}

/// Open the camera and wait for its first picture. A hidden camera sends
/// none (or disappears), so keep trying for a while, flagging [`HIDDEN`]
/// so the app can ask the person to show it.
fn open_when_shown() -> Result<(camera::Camera, Gray), String> {
    let _clear = HiddenWhile;
    let give_up = Instant::now() + HIDDEN_WAIT;
    loop {
        let attempt = match only_camera() {
            Ok(device) => match camera::Camera::open(&device) {
                Ok(mut cam) => match cam.frame(FIRST_PICTURE_MS) {
                    Ok(frame) => return Ok((cam, frame)),
                    Err(e) => classify(&e),
                },
                Err(e) => classify(&e),
            },
            // A camera that pops into the screen can vanish while hidden.
            Err(message) if message == CAMERA_OFF => Attempt::Hidden,
            Err(message) => Attempt::Fail(message),
        };
        match attempt {
            Attempt::Fail(message) => return Err(message),
            Attempt::Picture => unreachable!("a picture returns above"),
            Attempt::Hidden => HIDDEN.store(true, Ordering::Relaxed),
        }
        if Instant::now() >= give_up {
            return Err(CAMERA_STILL_HIDDEN.into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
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
    // The recogniser loads while the camera opens: for ArcFace that's most
    // of the wait before the first look.
    let (opened, recognizer) = std::thread::scope(|scope| {
        let loading = scope.spawn(|| Recognizer::load(models));
        let opened = open_when_shown();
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
        let frame = match first.take() {
            Some(frame) => frame,
            None => cam.frame(3000).map_err(|_| CAMERA_SILENT)?,
        };
        let lit = frame.is_lit();
        match hidden.frame(lit.then(|| frame.is_hazy()), Instant::now()) {
            Haze::Clear => (),
            Haze::Hidden => continue,
            Haze::Shown => deadline = Instant::now() + look,
            Haze::GaveUp => return Err(CAMERA_STILL_HIDDEN.into()),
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
    VIEW.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn publish(view: Option<View>) {
    *VIEW.lock().unwrap_or_else(|e| e.into_inner()) = view;
}

/// Change the running enrollment's view (the ring and the mirror come from
/// different threads); `seq` goes up.
fn update_view(change: impl FnOnce(&mut View)) {
    let mut slot = VIEW.lock().unwrap_or_else(|e| e.into_inner());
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
                            let place = *f.lock().unwrap_or_else(|e| e.into_inner());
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
        *self.face.lock().unwrap_or_else(|e| e.into_inner()) = Some(place);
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
        (Ended::TimedOut { usable }, None) if enrollment.base.is_none() => Err(timed_out(usable)),
        _ => Err("Sauron didn't see enough of your face's angles. Try again, and roll your head a little further in each direction.".into()),
    }
}

/// Look for 6 seconds and require the enrolled face.
pub fn verify(models: &Models, reference: &Profile) -> Result<(), String> {
    if models.engine != reference.engine {
        return Err("The face models don't match the saved face profile.".into());
    }
    forget_miss();
    let mut verification = Verification::for_engine(&reference.data, reference.engine);
    let ended = run(models, 6, |seen| match seen.fingerprint() {
        Ok(Some(vector)) => verification.observe(&vector),
        Ok(None) => Step::Continue,
        Err(e) => Step::Fail(e),
    });
    let result = match ended {
        Ok(Ended::Done) => Ok(()),
        Ok(Ended::TimedOut { usable }) => Err(timed_out(usable)),
        Err(e) => Err(e),
    };
    // A failed check that was probably the owner: kept briefly, in case
    // the folder password comes next.
    if let (Err(_), Some((score, fingerprint))) = (&result, verification.near_miss()) {
        remember_miss(Miss::new(reference.engine, *score, fingerprint.clone()));
    }
    result
}

/// A failed face check that was probably the owner looking different.
/// The fingerprint is wiped from memory when the miss is dropped.
#[derive(Clone, Debug)]
pub struct Miss {
    pub at: Instant,
    /// [`since_boot`] when it happened, to notice a suspend since.
    pub booted: Duration,
    pub engine: Engine,
    pub score: f32,
    pub fingerprint: Zeroizing<Vec<f32>>,
}

/// More suspended time than this between a miss and now means the computer
/// slept: the miss is dropped, whoever comes back may be someone else.
const SLEEP_SLACK: Duration = Duration::from_secs(5);

impl Miss {
    /// A near miss happening now.
    pub fn new(engine: Engine, score: f32, fingerprint: Zeroizing<Vec<f32>>) -> Self {
        Self {
            at: Instant::now(),
            booted: since_boot(),
            engine,
            score,
            fingerprint,
        }
    }

    /// Happened within `within`, with no suspend since. [`Instant`] stops
    /// while the computer sleeps; the boot clock doesn't, so a gap between
    /// the two is time spent suspended.
    pub fn fresh(&self, within: Duration) -> bool {
        let awake = self.at.elapsed();
        let total = since_boot().saturating_sub(self.booted);
        self.booted != Duration::MAX
            && awake <= within
            && total <= within
            && total.saturating_sub(awake) <= SLEEP_SLACK
    }
}

/// Time since boot, counting time suspended (`CLOCK_BOOTTIME`).
pub fn since_boot() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec for the call to fill.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) } != 0 {
        return Duration::MAX;
    }
    Duration::new(
        t.tv_sec.max(0) as u64,
        t.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// The last failed check's near miss, kept in memory only.
static MISS: Mutex<Option<Miss>> = Mutex::new(None);

/// Take the last near miss if it happened within `within` and the computer
/// hasn't slept since. A stale one is dropped either way.
pub fn take_miss(within: Duration) -> Option<Miss> {
    MISS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .filter(|m| m.fresh(within))
}

/// Drop the near miss once it is older than `within` or the computer slept;
/// checked on the app's regular tick, so it never lingers unused.
pub fn expire_miss(within: Duration) {
    let mut miss = MISS.lock().unwrap_or_else(|e| e.into_inner());
    if miss.as_ref().is_some_and(|m| !m.fresh(within)) {
        *miss = None;
    }
}

/// Whether a near miss is remembered.
pub fn has_miss() -> bool {
    MISS.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Forget any near miss (wiping it): the screen locked, the unlock was
/// cancelled, Sauron is quitting, or a check that isn't an unlock (the
/// detailed log's) must never teach face unlock a look.
pub fn forget_miss() {
    *MISS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Remember a near miss (for tests of what happens next).
pub fn remember_miss(miss: Miss) {
    *MISS.lock().unwrap_or_else(|e| e.into_inner()) = Some(miss);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hazy_pictures_mean_hidden_and_pause_the_timer() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let (haze, clear, unlit) = (Some(true), Some(false), None);
        let mut watch = HazeWatch::default();
        assert_eq!(watch.frame(clear, at(0)), Haze::Clear);
        assert_eq!(watch.frame(unlit, at(30)), Haze::Clear);
        // A moment of haze (a hand passing) is skipped but not announced.
        assert_eq!(watch.frame(haze, at(100)), Haze::Hidden);
        assert!(watch.waiting());
        for ms in [130, 160] {
            assert_eq!(watch.frame(clear, at(ms)), Haze::Hidden);
        }
        assert_eq!(watch.frame(clear, at(190)), Haze::Clear);
        assert!(!watch.waiting());
        // Haze that lasts is announced. A single dim clear picture (seen on a
        // real hidden camera) doesn't end it; showing the camera does.
        assert_eq!(watch.frame(haze, at(1000)), Haze::Hidden);
        assert_eq!(watch.frame(clear, at(1100)), Haze::Hidden);
        assert_eq!(watch.frame(haze, at(1200)), Haze::Hidden);
        assert_eq!(watch.frame(haze, at(2600)), Haze::Hidden);
        assert!(watch.announced);
        for ms in [5000, 5030] {
            assert_eq!(watch.frame(clear, at(ms)), Haze::Hidden);
        }
        assert_eq!(watch.frame(clear, at(5060)), Haze::Shown);
        assert!(!watch.waiting());
        // Hidden for the whole wait, even once the emitter stops: give up.
        assert_eq!(watch.frame(haze, at(6000)), Haze::Hidden);
        assert_eq!(watch.frame(unlit, at(20_000)), Haze::Hidden);
        assert_eq!(watch.frame(unlit, at(36_000)), Haze::GaveUp);
    }

    /// The pattern recorded on a real hidden camera: lit frames for about
    /// 1.3 s, then the emitter switches off until the camera is shown.
    #[test]
    fn an_emitter_that_switches_off_means_hidden() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut watch = HazeWatch::default();
        let mut ms = 0;
        while ms < 1300 {
            assert_eq!(watch.frame(Some(false), at(ms)), Haze::Clear);
            assert_eq!(watch.frame(None, at(ms + 66)), Haze::Clear);
            ms += 133;
        }
        // Dark from here on: hidden after a second, announced after 1.5 more.
        for ms in [2000, 2100, 2200, 2300] {
            assert_eq!(watch.frame(None, at(ms)), Haze::Clear);
        }
        assert_eq!(watch.frame(None, at(2400)), Haze::Hidden);
        assert_eq!(watch.frame(None, at(4000)), Haze::Hidden);
        assert!(watch.announced);
        // Shown: the emitter comes back with clear pictures.
        for (i, ms) in [20_000, 20_133, 20_266].into_iter().enumerate() {
            let expected = if i < 2 { Haze::Hidden } else { Haze::Shown };
            assert_eq!(watch.frame(Some(false), at(ms)), expected);
            let unlit = if i < 2 { Haze::Hidden } else { Haze::Clear };
            assert_eq!(watch.frame(None, at(ms + 66)), unlit);
        }
    }

    /// A slow computer: one lit picture looked at every 1.7 s, the unlit
    /// one between them read straight after. Never hidden.
    #[test]
    fn slow_pictures_are_not_a_hidden_camera() {
        let t = Instant::now();
        let mut watch = HazeWatch::default();
        for i in 0..20u64 {
            let ms = i * 1700;
            assert_eq!(
                watch.frame(Some(false), t + Duration::from_millis(ms)),
                Haze::Clear
            );
            assert_eq!(
                watch.frame(None, t + Duration::from_millis(ms + 1690)),
                Haze::Clear
            );
        }
        assert!(!watch.waiting());
    }

    #[test]
    fn a_silent_or_vanished_camera_counts_as_hidden() {
        use std::io::{Error, ErrorKind};
        assert_eq!(
            classify(&Error::new(ErrorKind::TimedOut, "no picture")),
            Attempt::Hidden
        );
        assert_eq!(
            classify(&Error::from_raw_os_error(libc::ENODEV)),
            Attempt::Hidden
        );
        assert_eq!(
            classify(&Error::from_raw_os_error(libc::ENOENT)),
            Attempt::Hidden
        );
        assert!(
            matches!(classify(&Error::from_raw_os_error(libc::EBUSY)), Attempt::Fail(m) if m.contains("Another app"))
        );
        assert!(matches!(
            classify(&Error::from_raw_os_error(libc::EACCES)),
            Attempt::Fail(_)
        ));
    }

    fn unit(angle: f32) -> Vec<f32> {
        vec![angle.cos(), angle.sin()]
    }

    fn sample(angle: f32, raw: pose::Raw) -> Option<Sample> {
        Some(Sample {
            vector: unit(angle),
            raw,
        })
    }

    const STRAIGHT: pose::Raw = pose::Raw {
        yaw: 0.02,
        pitch: 0.55,
    };

    /// The raw ratios for a head pointing `degrees` round the ring (clockwise
    /// from the right), turned by `amount`.
    fn turned(degrees: f32, amount: f32) -> pose::Raw {
        let a = degrees.to_radians();
        pose::Raw {
            yaw: STRAIGHT.yaw - amount * a.cos() * pose::YAW_FULL,
            pitch: STRAIGHT.pitch
                + amount
                    * a.sin()
                    * if a.sin() > 0. {
                        pose::PITCH_DOWN_FULL
                    } else {
                        pose::PITCH_UP_FULL
                    },
        }
    }

    fn looked_straight(t: Instant) -> Enrollment {
        let mut e = Enrollment::default();
        for (i, ms) in [0, 200, 400].into_iter().enumerate() {
            let at = t + Duration::from_millis(ms);
            assert_eq!(
                e.observe(sample(0.01 * i as f32, STRAIGHT), at),
                Step::Continue
            );
        }
        assert_eq!(e.progress(t).straight, 1.);
        e
    }

    #[test]
    fn looking_straight_needs_three_steady_pictures_of_one_face() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut e = Enrollment::default();
        assert_eq!(e.observe(sample(0., STRAIGHT), at(0)), Step::Continue);
        assert_eq!(e.observe(sample(0.1, STRAIGHT), at(100)), Step::Continue);
        assert_eq!(e.straight.len(), 1, "too soon");
        assert_eq!(e.observe(sample(2.0, STRAIGHT), at(300)), Step::Continue);
        assert_eq!(e.straight.len(), 1, "a different face");
        assert_eq!(e.observe(None, at(400)), Step::Continue);
        // Moving while it should look straight starts over.
        assert_eq!(
            e.observe(sample(0.1, turned(0., 0.6)), at(500)),
            Step::Continue
        );
        assert_eq!(e.straight.len(), 1);
        assert!(e.base.is_none());
        for ms in [700, 900] {
            assert_eq!(
                e.observe(sample(0.1, turned(0., 0.6)), at(ms)),
                Step::Continue
            );
        }
        let (base, moved) = (e.base.unwrap(), turned(0., 0.6));
        assert!((base.yaw - moved.yaw).abs() < 1e-6 && (base.pitch - moved.pitch).abs() < 1e-6);
        assert_eq!(e.progress(at(900)).straight, 1.);
    }

    #[test]
    fn rolling_the_head_around_lights_every_tick_and_keeps_each_angle() {
        let t = Instant::now();
        let mut e = looked_straight(t);
        // A small turn lights nothing.
        assert_eq!(e.observe(sample(0.05, turned(90., 0.3)), t), Step::Continue);
        assert!(!e.progress(t).lit.contains(&true));
        // A stranger turning their head lights nothing either.
        assert_eq!(e.observe(sample(2.5, turned(90., 0.8)), t), Step::Continue);
        assert!(!e.progress(t).lit.contains(&true));
        let mut done = false;
        for step in 0..72 {
            let degrees = step as f32 * 5.;
            // The fingerprint drifts as the head turns, but stays close.
            let step = e.observe(sample(0.003 * step as f32, turned(degrees, 0.8)), t);
            done = step == Step::Done;
            if done {
                assert!(degrees > 330., "finished early at {degrees}");
                break;
            }
        }
        assert!(done);
        let profile = e.profile().unwrap();
        assert_eq!(profile.len(), 2 * (1 + ANGLES));
    }

    #[test]
    fn the_ring_lights_where_the_head_points() {
        let t = Instant::now();
        let mut e = looked_straight(t);
        // Looking down lights the bottom of the ring (a quarter turn round).
        e.observe(sample(0., turned(90., 0.8)), t);
        let lit: Vec<usize> = (0..TICKS).filter(|&i| e.progress(t).lit[i]).collect();
        assert_eq!(lit, vec![16, 17, 18, 19, 20]);
        assert!(e.angles[3].is_some());
        assert!(e.profile().is_none(), "too few angles to keep");
    }

    #[test]
    fn a_stuck_enrollment_suggests_the_missing_side() {
        let t = Instant::now();
        let mut e = looked_straight(t);
        assert_eq!(e.progress(t).hint, None);
        // Everything but the upper left (around 225 degrees) is done.
        for step in 0..72 {
            let degrees = step as f32 * 5.;
            if !(190. ..=260.).contains(&degrees) {
                e.observe(sample(0., turned(degrees, 0.8)), t);
            }
        }
        assert_eq!(e.progress(t + Duration::from_secs(1)).hint, None);
        assert_eq!(
            e.progress(t + Duration::from_secs(3)).hint,
            Some("Tilt your head up and to the left.")
        );
        // More than half the angles: enough to keep if time runs out.
        assert!(e.profile().is_some());
        assert_eq!(hint(&[false; 8]), "Move your head slowly in a circle.");
    }

    #[test]
    fn a_nearly_full_ring_finishes_after_a_pause() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut e = looked_straight(t);
        // Everything but the top (looking up, around 270 degrees).
        for step in 0..72 {
            let degrees = step as f32 * 5.;
            if !(225. ..=315.).contains(&degrees) {
                assert_eq!(
                    e.observe(sample(0., turned(degrees, 0.8)), t),
                    Step::Continue
                );
            }
        }
        // Still trying: not yet.
        assert_eq!(e.observe(None, at(3000)), Step::Continue);
        assert_eq!(e.observe(sample(0., STRAIGHT), at(3500)), Step::Continue);
        // A pause with three quarters lit: done, with what it has.
        assert_eq!(e.observe(None, at(4100)), Step::Done);
        assert_eq!(e.profile().unwrap().len(), 2 * (1 + ANGLES - 3));
        // Less than three quarters never settles.
        let mut e = looked_straight(t);
        for step in 0..30 {
            e.observe(sample(0., turned(step as f32 * 5., 0.8)), t);
        }
        assert_eq!(e.observe(None, at(60_000)), Step::Continue);
    }

    #[test]
    fn a_near_miss_goes_stale_with_time_or_a_suspend() {
        let miss = |ago: Duration, slept: Duration| Miss {
            at: Instant::now() - ago,
            // Clamped: a runner just started may have been up for less.
            booted: since_boot().saturating_sub(ago + slept),
            engine: Engine::ArcFace,
            score: 0.35,
            fingerprint: Zeroizing::new(vec![1.; 512]),
        };
        let within = Duration::from_secs(120);
        assert!(miss(Duration::ZERO, Duration::ZERO).fresh(within));
        assert!(miss(Duration::from_secs(60), Duration::ZERO).fresh(within));
        assert!(!miss(Duration::from_secs(300), Duration::ZERO).fresh(within));
        // The monotonic clock says seconds ago, the boot clock a minute:
        // the computer slept in between.
        assert!(!miss(Duration::from_secs(1), Duration::from_secs(60)).fresh(within));
    }

    #[test]
    fn one_strong_picture_is_enough_and_near_misses_are_kept() {
        let reference = unit(0.);
        // ArcFace rules: strong 0.60, threshold 0.40, learn floor 0.30.
        let mut v = Verification::for_engine(&reference, Engine::ArcFace);
        let at = |score: f32| unit(score.acos());
        assert_eq!(v.observe(&at(0.65)), Step::Done);
        // Between threshold and strong: still three in a row.
        let mut v = Verification::for_engine(&reference, Engine::ArcFace);
        assert_eq!(v.observe(&at(0.5)), Step::Continue);
        assert_eq!(v.observe(&at(0.5)), Step::Continue);
        assert_eq!(v.observe(&at(0.5)), Step::Done);
        // Near misses: one is not enough to count, two are; the best is kept.
        let mut v = Verification::for_engine(&reference, Engine::ArcFace);
        v.observe(&at(0.35));
        assert!(v.near_miss().is_none());
        v.observe(&at(0.2));
        v.observe(&at(0.32));
        let (score, _) = v.near_miss().unwrap();
        assert!((score - 0.35).abs() < 1e-4);
        // SFace keeps its old rules: no single-picture unlock, no learning.
        let mut v = Verification::for_engine(&reference, Engine::SFace);
        assert_eq!(v.observe(&at(0.99)), Step::Continue);
        v.observe(&at(0.45));
        v.observe(&at(0.45));
        assert!(v.near_miss().is_none());
    }

    #[test]
    fn verification_matches_any_learned_angle() {
        let mut profile = unit(0.);
        profile.extend(unit(1.5));
        let mut v = Verification::new(&profile, MIN_SIMILARITY);
        for _ in 0..2 {
            assert_eq!(v.observe(&unit(1.45)), Step::Continue);
        }
        assert_eq!(v.observe(&unit(1.55)), Step::Done);
    }

    #[test]
    fn verification_needs_three_in_a_row_and_fails_on_three_misses() {
        let reference = unit(0.);
        let mut v = Verification::new(&reference, MIN_SIMILARITY);
        assert_eq!(v.observe(&unit(0.1)), Step::Continue);
        assert_eq!(v.observe(&unit(0.1)), Step::Continue);
        assert_eq!(
            v.observe(&unit(2.0)),
            Step::Continue,
            "a miss resets the run"
        );
        assert_eq!(v.observe(&unit(0.1)), Step::Continue);
        assert_eq!(v.observe(&unit(0.1)), Step::Continue);
        assert_eq!(v.observe(&unit(0.1)), Step::Done);

        let mut v = Verification::new(&reference, MIN_SIMILARITY);
        for _ in 0..2 {
            assert_eq!(v.observe(&unit(2.0)), Step::Continue);
        }
        assert!(matches!(v.observe(&unit(2.0)), Step::Fail(m) if m.contains("three usable")));
    }

    #[test]
    fn the_threshold_is_inclusive() {
        // Exactly 0.50 counts as a match, as in Python (`>=`).
        let reference = unit(0.);
        let mut v = Verification::new(&reference, MIN_SIMILARITY);
        let at_threshold = unit(std::f32::consts::FRAC_PI_3 - 1e-4);
        assert!(similarity(&at_threshold, &reference) >= 0.5);
        assert_eq!(v.observe(&at_threshold), Step::Continue);
        assert_eq!(v.matches, 1);
    }
}
