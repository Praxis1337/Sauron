//! Finding the infrared camera and waiting for it while it is hidden
//! (retracted, covered or switched off), and the messages that say so.
use super::lock;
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
/// How long to wait for each picture after the first.
pub(super) const NEXT_PICTURE_MS: i32 = 3000;
/// How long to wait between attempts to open a hidden camera.
const RETRY_EVERY: Duration = Duration::from_millis(500);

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

/// Open the camera and wait for its first picture. A hidden camera sends
/// none (or disappears), so keep trying for a while, flagging [`HIDDEN`]
/// so the app can ask the person to show it.
pub(super) fn open_when_shown() -> Result<(camera::Camera, Gray), String> {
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
        std::thread::sleep(RETRY_EVERY);
    }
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
}
