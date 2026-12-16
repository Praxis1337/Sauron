//! The guided enrollment: look straight ahead, then roll the head around
//! until every tick of the ring is lit, and the hint shown when stuck.
use super::Step;
use crate::face::{pose, similarity, template, Engine, MIN_SIMILARITY};
use std::time::{Duration, Instant};

/// Ticks around the enrollment ring, 5 degrees apart.
pub const TICKS: usize = 72;
/// Head angles kept in the profile besides straight ahead, 30 degrees apart.
pub const ANGLES: usize = 12;
/// Straight-ahead pictures that set where the person's straight ahead is.
const STRAIGHT_SAMPLES: usize = 3;
/// The least time between two straight-ahead pictures.
const STRAIGHT_GAP: Duration = Duration::from_millis(180);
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

    /// Whether straight ahead is known, so the ring has started.
    pub(super) fn looked_straight(&self) -> bool {
        self.base.is_some()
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
            .is_some_and(|t| now.duration_since(t) < STRAIGHT_GAP)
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
