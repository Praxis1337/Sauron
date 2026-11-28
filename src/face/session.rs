//! The enroll and verify loops, with the same timing, thresholds and messages
//! as the earlier Python version.
use super::{camera, clahe, normalize, sface, similarity, template, yunet, Gray, MIN_SIMILARITY};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// The two ONNX models, already checked against their pinned SHA-256.
pub struct Models {
    pub detector: Vec<u8>,
    pub recognizer: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    Done,
    Fail(String),
}

/// Collects five consistent samples, at least 0.18 s apart, for a new profile.
#[derive(Default)]
pub struct Enrollment {
    samples: Vec<Vec<f32>>,
    last: Option<Instant>,
}

impl Enrollment {
    pub fn observe(&mut self, vector: Vec<f32>, now: Instant) -> Step {
        if self
            .last
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(180))
        {
            return Step::Continue;
        }
        if self
            .samples
            .first()
            .is_some_and(|first| similarity(&vector, first) < MIN_SIMILARITY)
        {
            return Step::Continue;
        }
        self.samples.push(vector);
        self.last = Some(now);
        if self.samples.len() == 5 {
            Step::Done
        } else {
            Step::Continue
        }
    }

    /// The saved profile: the normalised mean of the samples.
    pub fn template(&self) -> Option<Vec<f32>> {
        template(&self.samples)
    }
}

/// Needs three matching exposures in a row; three misses in total fail.
pub struct Verification<'a> {
    reference: &'a [f32],
    matches: u32,
    misses: u32,
}

impl<'a> Verification<'a> {
    pub fn new(reference: &'a [f32]) -> Self {
        Self {
            reference,
            matches: 0,
            misses: 0,
        }
    }

    pub fn observe(&mut self, vector: &[f32]) -> Step {
        if similarity(vector, self.reference) >= MIN_SIMILARITY {
            self.matches += 1;
            if self.matches == 3 {
                return Step::Done;
            }
        } else {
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
                hazy
            }
            // The emitter is off: as good as a picture of the cover.
            None if now.duration_since(last_light) >= LIGHT_OFF => {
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

/// Fingerprint one frame: detect on the original, fall back to CLAHE for dim
/// exposures, and always align and encode the original image (saved profiles
/// were made that way).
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

/// Run the camera until `observe` is done or fails, or time runs out.
fn run(
    models: &Models,
    seconds: u64,
    mut observe: impl FnMut(Vec<f32>, Instant) -> Step,
) -> Result<(), String> {
    let (mut cam, first) = open_when_shown()?;
    let detector = yunet::Detector::load(&models.detector, cam.width, cam.height)?;
    let recognizer = sface::Recognizer::load(&models.recognizer)?;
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
        let Some(vector) = fingerprint(&detector, &recognizer, &frame)? else {
            continue;
        };
        usable += 1;
        match observe(vector, Instant::now()) {
            Step::Continue => (),
            Step::Done => return Ok(()),
            Step::Fail(message) => return Err(message),
        }
    }
    Err(if usable > 0 {
        "Could not get a consistent match. Face the camera and try again."
    } else {
        "No clear face detected. Check the camera shutter and face the IR camera."
    }
    .into())
}

/// Look for 15 seconds and return a new profile.
pub fn enroll(models: &Models) -> Result<Vec<f32>, String> {
    let mut enrollment = Enrollment::default();
    run(models, 15, |v, now| enrollment.observe(v, now))?;
    enrollment
        .template()
        .ok_or_else(|| "The camera finished without saving a face profile.".into())
}

/// Look for 6 seconds and require the enrolled face.
pub fn verify(models: &Models, reference: &[f32]) -> Result<(), String> {
    let mut verification = Verification::new(reference);
    run(models, 6, |v, _| verification.observe(&v))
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
        assert_eq!(watch.frame(None, at(2000)), Haze::Clear);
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

    #[test]
    fn enrollment_spaces_samples_and_drops_strangers() {
        let mut e = Enrollment::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert_eq!(e.observe(unit(0.), at(0)), Step::Continue);
        assert_eq!(e.observe(unit(0.1), at(100)), Step::Continue, "too soon");
        assert_eq!(
            e.observe(unit(2.0), at(300)),
            Step::Continue,
            "a different face"
        );
        for (i, ms) in [400, 600, 800].into_iter().enumerate() {
            assert_eq!(e.observe(unit(0.1 * i as f32), at(ms)), Step::Continue);
        }
        assert_eq!(e.observe(unit(0.2), at(1000)), Step::Done);
        assert_eq!(e.samples.len(), 5);
        let template = e.template().unwrap();
        assert!((similarity(&template, &unit(0.08)) - 1.).abs() < 1e-3);
    }

    #[test]
    fn verification_needs_three_in_a_row_and_fails_on_three_misses() {
        let reference = unit(0.);
        let mut v = Verification::new(&reference);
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

        let mut v = Verification::new(&reference);
        for _ in 0..2 {
            assert_eq!(v.observe(&unit(2.0)), Step::Continue);
        }
        assert!(matches!(v.observe(&unit(2.0)), Step::Fail(m) if m.contains("three usable")));
    }

    #[test]
    fn the_threshold_is_inclusive() {
        // Exactly 0.50 counts as a match, as in Python (`>=`).
        let reference = unit(0.);
        let mut v = Verification::new(&reference);
        let at_threshold = unit(std::f32::consts::FRAC_PI_3 - 1e-4);
        assert!(similarity(&at_threshold, &reference) >= 0.5);
        assert_eq!(v.observe(&at_threshold), Step::Continue);
        assert_eq!(v.matches, 1);
    }
}
