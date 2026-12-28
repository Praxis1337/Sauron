//! Finding the infrared camera and waiting for it while it is hidden
//! (retracted, covered or switched off), and the messages that say so.
use super::lock;
use super::trace::Trace;
use crate::face::{camera, Gray};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// No infrared camera at all: on most laptops the camera key or privacy
/// switch removes the device until it is turned back on.
pub const CAMERA_OFF: &str =
    "Your camera is turned off. Turn it on with your camera key or privacy switch, then try again.";
/// The camera stopped sending pictures part-way through.
pub const CAMERA_SILENT: &str =
    "Your camera stopped sending pictures. It may have been hidden: show your camera, then try again.";
/// Shown while waiting. A hidden (retracted or covered) camera sends no
/// picture at all, though the device is still there; but so does a stuck
/// one, so this doesn't claim to know which it is.
pub const CAMERA_HIDDEN: &str =
    "Sauron can't see you. If your camera is hidden, pop it up or open its cover to continue.";
/// The camera stayed hidden for the whole wait.
pub const CAMERA_STILL_HIDDEN: &str =
    "Your camera stayed hidden, so Sauron stopped waiting. Show your camera, then try again.";
/// The camera was there for the whole wait, but never sent a picture.
pub const CAMERA_NO_PICTURES: &str =
    "Your infrared camera isn't sending pictures. If it isn't hidden or covered, restart the computer, then try again.";
/// Pictures came for the whole wait, and not one was lit.
pub const CAMERA_DARK: &str =
    "Your camera's infrared light didn't turn on. If the camera isn't hidden or covered, restart the computer, then try again.";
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
/// How long to wait for each picture after the first.
pub(super) const NEXT_PICTURE_MS: i32 = 3000;
/// How long to wait between attempts to open a hidden camera.
const RETRY_EVERY: Duration = Duration::from_millis(500);
/// How long a camera is left closed to restart it. Linux switches an unused
/// USB camera off after 2 s.
const POWER_DOWN: Duration = Duration::from_secs(3);
/// Attempts without a picture before the camera is restarted.
const SILENT_BEFORE_RESTART: u32 = 2;
/// How long a camera may send only unlit pictures before it is restarted.
/// A working one lights its first picture within a second.
const DARK_BEFORE_RESTART: Duration = Duration::from_secs(4);

/// Set while a face check is waiting for a hidden camera, so the app can ask
/// the person to show it. Only one face check runs at a time.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the running face check is waiting for a hidden camera.
pub fn camera_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

/// Clears [`HIDDEN`] however the wait ends.
pub(super) struct HiddenWhile;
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

/// Whether the device itself went away, as when a camera key switches it off.
fn vanished(error: &std::io::Error) -> bool {
    error
        .raw_os_error()
        .is_some_and(|code| [libc::ENODEV, libc::ENOENT, libc::ENXIO].contains(&code))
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
    /// Whether any picture was lit.
    ever_lit: bool,
}

impl HazeWatch {
    /// Waiting for the camera to be shown; the look timer is paused.
    pub fn waiting(&self) -> bool {
        self.since.is_some()
    }

    /// Whether the camera has sent only unlit pictures for long enough to
    /// restart it. A hidden camera lights its first ones, so it isn't.
    pub fn never_lit(&self, now: Instant) -> bool {
        !self.ever_lit
            && self.dark_run >= DARK_RUN
            && self
                .last_light
                .is_some_and(|first| now.duration_since(first) >= DARK_BEFORE_RESTART)
    }

    /// What to say after [`Haze::GaveUp`].
    pub fn gave_up(&self) -> &'static str {
        if self.ever_lit {
            CAMERA_STILL_HIDDEN
        } else {
            CAMERA_DARK
        }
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
                self.ever_lit = true;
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
    let mut known = lock(&KNOWN_CAMERA);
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

/// Wait this long, or until the job is told to stop.
fn pause(time: Duration) {
    let until = Instant::now() + time;
    while !super::stopped() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50).min(time));
    }
}

/// Open the camera and wait for its first picture. A hidden camera sends
/// none (or disappears), so keep trying for a while, flagging [`HIDDEN`]
/// so the app can ask the person to show it. A camera that is there but
/// silent is also restarted once.
pub(super) fn open_when_shown(trace: &mut Trace) -> Result<(camera::Camera, Gray), String> {
    let _clear = HiddenWhile;
    let give_up = Instant::now() + HIDDEN_WAIT;
    let mut silent = 0;
    loop {
        if super::stopped() {
            return Err(super::STOPPED.into());
        }
        // Whether the camera was there, whatever it did next.
        let mut there = false;
        let attempt = match only_camera() {
            Ok(device) => {
                trace.camera(&device);
                let first = camera::Camera::open(&device).and_then(|mut cam| {
                    let frame = cam.frame(FIRST_PICTURE_MS)?;
                    Ok((cam, frame))
                });
                match first {
                    Ok(opened) => return Ok(opened),
                    Err(e) => {
                        there = !vanished(&e);
                        trace.failed(&e);
                        classify(&e)
                    }
                }
            }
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
            return Err(if there {
                CAMERA_NO_PICTURES
            } else {
                CAMERA_STILL_HIDDEN
            }
            .into());
        }
        silent = if there { silent + 1 } else { 0 };
        if silent >= SILENT_BEFORE_RESTART && trace.may_restart() {
            pause(POWER_DOWN);
        } else {
            pause(RETRY_EVERY);
        }
    }
}

/// Close a camera that sends only unlit pictures, long enough for it to
/// switch off, and open it again.
pub(super) fn restart(
    cam: camera::Camera,
    trace: &mut Trace,
) -> Result<(camera::Camera, Gray), String> {
    let size = (cam.width, cam.height);
    drop(cam);
    pause(POWER_DOWN);
    let (cam, frame) = open_when_shown(trace)?;
    // The models were set up for this picture size.
    if (cam.width, cam.height) != size {
        return Err(CAMERA_SILENT.into());
    }
    Ok((cam, frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_told_to_stop_ends_before_it_opens_the_camera() {
        super::super::stop();
        let ended = open_when_shown(&mut Trace::default()).err();
        super::super::allow();
        assert_eq!(ended.as_deref(), Some(super::super::STOPPED));
    }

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

    /// Every picture unlit from the first: the light never came on, which is
    /// worth a restart and isn't called hidden.
    #[test]
    fn a_light_that_never_turns_on_is_not_a_hidden_camera() {
        let t = Instant::now();
        let mut watch = HazeWatch::default();
        let (mut restart_at, mut gave_up_at) = (None, None);
        for ms in (0..40_000).step_by(66) {
            let now = t + Duration::from_millis(ms);
            let haze = watch.frame(None, now);
            if watch.never_lit(now) {
                restart_at.get_or_insert(ms);
            }
            if haze == Haze::GaveUp {
                gave_up_at = Some(ms);
                break;
            }
        }
        assert!((4000..4100).contains(&restart_at.unwrap()));
        assert!((30_000..30_100).contains(&gave_up_at.unwrap()));
        assert_eq!(watch.gave_up(), CAMERA_DARK);
    }

    /// The slow first start measured on a working camera: its first pictures
    /// are too dim to count as lit for up to 0.7 s.
    #[test]
    fn a_slow_start_is_neither_hidden_nor_restarted() {
        let t = Instant::now();
        let mut watch = HazeWatch::default();
        for i in 0..60u64 {
            let now = t + Duration::from_millis(i * 66);
            let lit = i >= 10 && i % 2 == 0;
            assert_eq!(watch.frame(lit.then_some(false), now), Haze::Clear);
            assert!(!watch.never_lit(now));
        }
    }

    /// A camera whose light worked and then went off is hidden, as before.
    #[test]
    fn a_light_that_goes_off_is_still_hidden() {
        let t = Instant::now();
        let mut watch = HazeWatch::default();
        watch.frame(Some(false), t);
        for ms in (66..20_000).step_by(66) {
            let now = t + Duration::from_millis(ms);
            watch.frame(None, now);
            assert!(!watch.never_lit(now));
        }
        assert!(watch.waiting());
        assert_eq!(watch.gave_up(), CAMERA_STILL_HIDDEN);
    }

    #[test]
    fn a_missing_camera_is_told_from_a_silent_one() {
        use std::io::{Error, ErrorKind};
        assert!(vanished(&Error::from_raw_os_error(libc::ENODEV)));
        assert!(!vanished(&Error::from_raw_os_error(libc::EIO)));
        assert!(!vanished(&Error::new(ErrorKind::TimedOut, "no picture")));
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
}
