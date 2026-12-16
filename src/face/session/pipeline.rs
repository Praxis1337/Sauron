//! One engine's models, loaded: finding the single face in a picture and
//! working out its fingerprint.
use crate::face::{arcface, clahe, models::Models, normalize, scrfd, sface, yunet, Engine, Gray};

/// The error for a picture with more than one face in it.
const MULTIPLE_FACES: &str = "Multiple faces detected. Try again with only your face in view.";
/// A YuNet detection score worth learning a head angle from.
const YUNET_CONFIDENT: f32 = 0.85;

/// A picture with CLAHE applied, for dim exposures the detector misses.
fn brighten(frame: &Gray) -> Gray {
    clahe::apply(frame, 2.0, 8, 8)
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
            Detector::YuNet(_) => YUNET_CONFIDENT,
            Detector::Scrfd(_) => scrfd::SCORE_THRESHOLD,
        }
    }

    /// The single face in a frame: detect on the original, falling back to
    /// CLAHE for dim exposures. `None` without a face.
    pub fn find(&self, frame: &Gray) -> Result<Option<yunet::Face>, String> {
        let mut faces = self.detect(frame)?;
        if faces.is_empty() {
            faces = self.detect(&brighten(frame))?;
        }
        match faces.len() {
            0 => Ok(None),
            1 => Ok(faces.pop()),
            _ => Err(MULTIPLE_FACES.into()),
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

/// Fingerprint one frame with YuNet and SFace; see [`Pipeline::find`] and
/// [`Pipeline::embed`].
pub fn fingerprint(
    detector: &yunet::Detector,
    recognizer: &sface::Recognizer,
    frame: &Gray,
) -> Result<Option<Vec<f32>>, String> {
    let mut faces = detector.detect(frame)?;
    if faces.is_empty() {
        faces = detector.detect(&brighten(frame))?;
    }
    match faces.len() {
        0 => Ok(None),
        1 => Ok(normalize(
            &recognizer.embed(&sface::align(frame, &faces[0]))?,
        )),
        _ => Err(MULTIPLE_FACES.into()),
    }
}
