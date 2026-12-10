//! Head pose from YuNet's five landmarks, for guided enrollment.
//!
//! Two ratios that change as the head turns, measured in the face's own
//! frame (rotated so the eyes are level, so tilting the head sideways
//! changes nothing):
//! - yaw: how far the nose tip sits off the line from the eyes' midpoint to
//!   the mouth's midpoint, in eye distances;
//! - pitch: how far down the nose tip sits between the eye line and the
//!   mouth, as a fraction of that distance.
//!
//! Both depend on the person's face, so the enrollment first records them
//! while the person looks straight at the camera, and measures each later
//! picture from there.
use super::{yunet::Face, Gray};

/// Yaw change (in eye distances) that counts as a full turn on the ring.
pub const YAW_FULL: f32 = 0.30;
/// Pitch change (fraction of eyes-to-mouth) that counts as a full tilt up.
pub const PITCH_UP_FULL: f32 = 0.16;
/// The same looking down, which moves the landmarks far less: measured on
/// a real infrared camera, a comfortable look down changed the pitch well
/// under half as much as a look up, and people still found it hard at 0.08.
pub const PITCH_DOWN_FULL: f32 = 0.06;

/// The raw ratios of one picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Raw {
    pub yaw: f32,
    pub pitch: f32,
}

/// Where the head points, as seen in the mirrored preview, relative to the
/// person's own straight-ahead: `x` positive to the right of the screen (the
/// person's right), `y` positive down. 1.0 is a full turn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
}

impl Pose {
    pub fn from(raw: Raw, straight: Raw) -> Self {
        // The camera sees the person's right on the left of the picture;
        // the mirrored preview flips it back.
        Self {
            x: -(raw.yaw - straight.yaw) / YAW_FULL,
            // Looking up brings the nose tip toward the eyes in the picture.
            y: {
                let change = raw.pitch - straight.pitch;
                change
                    / if change > 0. {
                        PITCH_DOWN_FULL
                    } else {
                        PITCH_UP_FULL
                    }
            },
        }
    }

    /// How far from straight ahead.
    pub fn amount(self) -> f32 {
        self.x.hypot(self.y)
    }

    /// The direction on screen, in radians from the right, clockwise (the
    /// screen's y axis points down), in `0..TAU`.
    pub fn angle(self) -> f32 {
        self.y.atan2(self.x).rem_euclid(std::f32::consts::TAU)
    }
}

fn mid(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
}

/// Measure one detected face; `None` when the landmarks are too close
/// together or out of order to say anything.
pub fn measure(face: &Face) -> Option<Raw> {
    let [right_eye, left_eye, nose, right_mouth, left_mouth] = face.landmarks;
    let eyes = mid(right_eye, left_eye);
    let mouth = mid(right_mouth, left_mouth);
    let (dx, dy) = (left_eye[0] - right_eye[0], left_eye[1] - right_eye[1]);
    let distance = dx.hypot(dy);
    if !distance.is_finite() || distance < 4. {
        return None;
    }
    let (cos, sin) = (dx / distance, dy / distance);
    // Into the face's frame: u along the eye line, v down the face.
    let level = |p: [f32; 2]| {
        let (x, y) = (p[0] - eyes[0], p[1] - eyes[1]);
        (x * cos + y * sin, -x * sin + y * cos)
    };
    let (nose_u, nose_v) = level(nose);
    let (mouth_u, mouth_v) = level(mouth);
    if mouth_v < distance * 0.3 {
        return None;
    }
    // The midline's u at the nose's height, between eyes (0) and mouth.
    let midline = mouth_u * (nose_v / mouth_v);
    Some(Raw {
        yaw: (nose_u - midline) / distance,
        pitch: nose_v / mouth_v,
    })
}

/// Whether a detection is good enough to learn from: scoring at least
/// `confident`, big enough and wholly inside the picture.
pub fn usable(face: &Face, frame: &Gray, confident: f32) -> bool {
    let [x, y, w, h] = face.bbox;
    let (fw, fh) = (frame.width as f32, frame.height as f32);
    face.score >= confident
        && w >= fw * 0.12
        && x >= 0.
        && y >= 0.
        && x + w <= fw
        && y + h <= fh
        && face
            .landmarks
            .iter()
            .all(|p| (0. ..fw).contains(&p[0]) && (0. ..fh).contains(&p[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(nose: [f32; 2]) -> Face {
        Face {
            bbox: [100., 80., 120., 150.],
            // Right eye, left eye, nose, right and left mouth corners.
            landmarks: [[130., 130.], [190., 130.], nose, [138., 190.], [182., 190.]],
            score: 0.95,
        }
    }

    #[test]
    fn straight_ahead_is_the_middle() {
        let straight = measure(&face([160., 160.])).unwrap();
        assert!(straight.yaw.abs() < 1e-6);
        assert!((straight.pitch - 0.5).abs() < 1e-6);
        let pose = Pose::from(straight, straight);
        assert!(pose.amount() < 1e-6);
    }

    #[test]
    fn turning_and_tilting_move_the_pose_the_mirrored_way() {
        let straight = measure(&face([160., 160.])).unwrap();
        // Nose toward the picture's left: the person turned to their right,
        // which the mirrored preview shows on the right.
        let right = Pose::from(measure(&face([142., 160.])).unwrap(), straight);
        assert!((right.x - 1.).abs() < 1e-4, "{right:?}");
        assert!(right.y.abs() < 1e-4);
        assert!(right.angle() < 1e-3 || right.angle() > std::f32::consts::TAU - 1e-3);
        // Nose lower, toward the mouth: looking down, which counts extra.
        let down = Pose::from(measure(&face([160., 163.6])).unwrap(), straight);
        assert!((down.y - 1.).abs() < 1e-3, "{down:?}");
        assert!((down.angle() - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
        // Nose higher, toward the eyes: looking up.
        let up = Pose::from(measure(&face([160., 150.4])).unwrap(), straight);
        assert!((up.y + 1.).abs() < 1e-3, "{up:?}");
    }

    #[test]
    fn a_sideways_head_tilt_alone_is_not_a_turn() {
        // The whole face rotated 20 degrees in the picture.
        let (s, c) = 20f32.to_radians().sin_cos();
        let turn = |p: [f32; 2]| {
            let (x, y) = (p[0] - 160., p[1] - 160.);
            [160. + x * c - y * s, 160. + x * s + y * c]
        };
        let upright = face([160., 160.]);
        let mut tilted = upright.clone();
        for p in tilted.landmarks.iter_mut() {
            *p = turn(*p);
        }
        let (a, b) = (measure(&upright).unwrap(), measure(&tilted).unwrap());
        assert!((a.yaw - b.yaw).abs() < 1e-4 && (a.pitch - b.pitch).abs() < 1e-4);
    }

    #[test]
    fn unusable_detections_are_refused() {
        let frame = Gray::new(640, 480, vec![0; 640 * 480]);
        assert!(usable(&face([160., 160.]), &frame, 0.85));
        let mut weak = face([160., 160.]);
        weak.score = 0.81;
        assert!(!usable(&weak, &frame, 0.85));
        let mut small = face([160., 160.]);
        small.bbox[2] = 40.;
        assert!(!usable(&small, &frame, 0.85));
        let mut cut = face([160., 160.]);
        cut.bbox[0] = 560.;
        assert!(!usable(&cut, &frame, 0.85));
        let mut squashed = face([160., 160.]);
        squashed.landmarks[3][1] = 135.;
        squashed.landmarks[4][1] = 135.;
        assert!(measure(&squashed).is_none());
    }
}
