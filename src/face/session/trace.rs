//! What the infrared camera did during the last face check, for the bug
//! report: counts and brightness only, never a picture. Kept in memory.
use super::lock;
use crate::face::{camera, Gray};
use std::{path::Path, sync::Mutex};

/// The last face check's camera, as one line.
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// What the camera did in the last face check since Sauron started.
pub fn camera_trace() -> Option<String> {
    lock(&LAST).clone()
}

/// Counts what the camera does during one face check; kept for
/// [`camera_trace`] when dropped, however the check ends.
#[derive(Default)]
pub(super) struct Trace {
    camera: Option<String>,
    pictures: u32,
    lit: u32,
    hazy: u32,
    /// The darkest and brightest pictures' brightness.
    range: Option<(u8, u8)>,
    /// Times the camera didn't open or sent no first picture.
    failed: u32,
    error: Option<String>,
    /// The camera was closed to switch off and opened again.
    restarted: bool,
    /// Lit pictures when it was restarted.
    lit_before: u32,
}

impl Trace {
    pub fn camera(&mut self, device: &Path) {
        if self.camera.is_none() {
            self.camera = Some(camera::describe(device));
        }
    }

    pub fn failed(&mut self, error: &std::io::Error) {
        self.failed += 1;
        self.error = Some(error.to_string());
    }

    /// Record a picture; `hazy` is `None` for an unlit one.
    pub fn picture(&mut self, frame: &Gray, hazy: Option<bool>) {
        self.pictures += 1;
        self.lit += u32::from(hazy.is_some());
        self.hazy += u32::from(hazy == Some(true));
        let now = frame.brightest();
        let (low, high) = self.range.unwrap_or((now, now));
        self.range = Some((low.min(now), high.max(now)));
    }

    /// Whether the camera may be restarted: once in a check.
    pub fn may_restart(&mut self) -> bool {
        if self.restarted {
            return false;
        }
        self.restarted = true;
        self.lit_before = self.lit;
        true
    }

    fn line(&self) -> String {
        let camera = self.camera.as_deref().unwrap_or("no infrared camera found");
        let mut parts = vec![format!(
            "{} pictures, {} lit, {} hazy",
            self.pictures, self.lit, self.hazy
        )];
        if let Some((low, high)) = self.range {
            parts.push(format!("brightness {low} to {high}"));
        }
        if self.restarted {
            parts.push(format!(
                "restarted once, {} lit after",
                self.lit - self.lit_before
            ));
        }
        if let Some(error) = &self.error {
            parts.push(format!("{} failed opens, last: {error}", self.failed));
        }
        format!("{camera}: {}", parts.join(", "))
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        *lock(&LAST) = Some(self.line());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_tells_dark_silent_and_working_cameras_apart() {
        let flat = |v| Gray::new(16, 16, vec![v; 256]);
        let mut dark = Trace::default();
        dark.camera = Some("Webcam".into());
        dark.picture(&flat(8), None);
        assert!(dark.may_restart());
        assert!(!dark.may_restart(), "only once");
        dark.picture(&flat(200), Some(false));
        assert_eq!(
            dark.line(),
            "Webcam: 2 pictures, 1 lit, 0 hazy, brightness 8 to 200, restarted once, 1 lit after"
        );
        let mut silent = Trace::default();
        silent.failed(&std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "no image",
        ));
        assert_eq!(
            silent.line(),
            "no infrared camera found: 0 pictures, 0 lit, 0 hazy, 1 failed opens, last: no image"
        );
    }
}
