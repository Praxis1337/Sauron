//! Matching pictures against a saved profile: when a check passes, fails,
//! and which near miss it keeps.
use super::Step;
use crate::face::{profile_similarity, Reference};
use zeroize::Zeroizing;

/// Matching pictures in a row that pass a check.
const IN_A_ROW: u32 = 3;
/// Misses in total that fail a check.
const MAX_MISSES: u32 = 3;
/// Pictures close enough to the enrolled face a failed check needs before
/// its look may be learned: one picture alone could be a fluke.
const LEARN_FRAMES: u32 = 2;

/// Needs three matching exposures in a row; three misses in total fail.
/// One picture at or above `strong` from an enrolled face is enough on its
/// own; a learned look always needs the three. Pictures at least `anchor`
/// from an enrolled face are remembered (see [`Miss`](super::Miss)).
pub struct Verification<'a> {
    enrolled: &'a [f32],
    learned: &'a [f32],
    threshold: f32,
    strong: Option<f32>,
    anchor: Option<f32>,
    matches: u32,
    misses: u32,
    /// Pictures at or above `anchor` from the enrolled face, and the best.
    anchored: u32,
    /// Wiped when replaced or dropped.
    best: Option<(f32, Zeroizing<Vec<f32>>)>,
    /// Whether the last picture became `best`.
    kept: bool,
}

impl<'a> Verification<'a> {
    /// Every fingerprint of `reference` enrolled; no single-picture match
    /// and nothing remembered.
    pub fn new(reference: &'a [f32], threshold: f32) -> Self {
        Self {
            enrolled: reference,
            learned: &[],
            threshold,
            strong: None,
            anchor: None,
            matches: 0,
            misses: 0,
            anchored: 0,
            best: None,
            kept: false,
        }
    }

    /// The rules of the reference's engine: its threshold, strong match
    /// and anchor floor.
    pub fn for_reference(reference: &'a Reference) -> Self {
        let engine = reference.profile.engine;
        Self {
            learned: reference.learned_rows(),
            strong: engine.strong(),
            anchor: engine.anchor_floor(),
            ..Self::new(reference.enrolled_rows(), engine.threshold())
        }
    }

    /// The best look worth asking about after a failed check: at least
    /// [`LEARN_FRAMES`] pictures were as close to the enrolled face as the
    /// anchor floor, so the owner probably just looked different.
    pub fn near_miss(&self) -> Option<&(f32, Zeroizing<Vec<f32>>)> {
        self.best.as_ref().filter(|_| self.anchored >= LEARN_FRAMES)
    }

    /// Whether the last picture observed became the best look so far, so
    /// its picture is the one to show if the check fails.
    pub fn kept(&self) -> bool {
        self.kept
    }

    pub fn observe(&mut self, vector: &[f32]) -> Step {
        self.kept = false;
        let on_enrolled = profile_similarity(self.enrolled, vector);
        let score = on_enrolled.max(profile_similarity(self.learned, vector));
        if self.strong.is_some_and(|strong| on_enrolled >= strong) {
            return Step::Done;
        }
        if self.anchor.is_some_and(|anchor| on_enrolled >= anchor) {
            self.anchored += 1;
            if self
                .best
                .as_ref()
                .is_none_or(|(best, _)| on_enrolled > *best)
            {
                self.best = Some((on_enrolled, Zeroizing::new(vector.to_vec())));
                self.kept = true;
            }
        }
        if score >= self.threshold {
            self.matches += 1;
            if self.matches == IN_A_ROW {
                return Step::Done;
            }
        } else {
            self.matches = 0;
            self.misses += 1;
            if self.misses == MAX_MISSES {
                return Step::Fail(NO_MATCH.into());
            }
        }
        Step::Continue
    }
}

/// A check whose pictures didn't match.
pub const NO_MATCH: &str = "Face did not match across three usable exposures.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face::{similarity, Engine, Profile, MIN_SIMILARITY};

    fn unit(angle: f32) -> Vec<f32> {
        vec![angle.cos(), angle.sin()]
    }

    /// [`unit`], as wide as an ArcFace fingerprint.
    fn wide(angle: f32) -> Vec<f32> {
        let mut v = unit(angle);
        v.resize(512, 0.);
        v
    }

    fn arc(enrolled: &[Vec<f32>], learned: &[Vec<f32>]) -> Reference {
        Reference {
            profile: Profile {
                engine: Engine::ArcFace,
                data: [enrolled, learned].concat().concat(),
            },
            enrolled: enrolled.len(),
        }
    }

    /// A fingerprint `score` from `wide(0.)`.
    fn at(score: f32) -> Vec<f32> {
        wide(score.acos())
    }

    #[test]
    fn one_strong_picture_is_enough_and_near_misses_are_kept() {
        let reference = arc(&[wide(0.)], &[]);
        // ArcFace rules: strong 0.60, threshold and anchor 0.40.
        let mut v = Verification::for_reference(&reference);
        assert_eq!(v.observe(&at(0.65)), Step::Done);
        // Between threshold and strong: still three in a row.
        let mut v = Verification::for_reference(&reference);
        assert_eq!(v.observe(&at(0.5)), Step::Continue);
        assert_eq!(v.observe(&at(0.5)), Step::Continue);
        assert_eq!(v.observe(&at(0.5)), Step::Done);
        // SFace keeps its old rules: no single-picture unlock, no learning.
        let sface = Reference::enrolled(Profile {
            engine: Engine::SFace,
            data: [1., 0.].repeat(64),
        });
        let mut v = Verification::for_reference(&sface);
        assert_eq!(v.observe(&[1., 0.].repeat(64)), Step::Continue);
        assert!(v.near_miss().is_none());
    }

    #[test]
    fn only_looks_as_close_as_a_match_on_several_pictures_may_be_learned() {
        let reference = arc(&[wide(0.)], &[]);
        // Below the threshold, as near misses used to be: never kept.
        let mut v = Verification::for_reference(&reference);
        for score in [0.35, 0.38, 0.39] {
            v.observe(&at(score));
        }
        assert!(v.near_miss().is_none());
        // One picture as close as a match is not enough on its own.
        let mut v = Verification::for_reference(&reference);
        assert_eq!(v.observe(&at(0.45)), Step::Continue);
        assert!(v.kept());
        v.observe(&at(0.1));
        assert!(!v.kept());
        assert!(v.near_miss().is_none());
        // Two are; the closest is kept, and says so as it is seen.
        assert_eq!(v.observe(&at(0.42)), Step::Continue);
        assert!(!v.kept(), "not closer than the best");
        v.observe(&at(0.1));
        assert!(matches!(v.observe(&at(0.1)), Step::Fail(m) if m == NO_MATCH));
        let (score, _) = v.near_miss().unwrap();
        assert!((score - 0.45).abs() < 1e-4);
    }

    #[test]
    fn a_learned_look_never_unlocks_on_one_picture_or_anchors_learning() {
        // A learned look far from the enrolled face, and a picture that
        // matches it closely but the enrolled face hardly at all.
        let learned = wide(1.2);
        let reference = arc(&[wide(0.)], std::slice::from_ref(&learned));
        let probe = wide(1.25);
        assert!(similarity(&probe, &learned) > 0.99);
        assert!(similarity(&probe, &wide(0.)) < 0.4);
        let mut v = Verification::for_reference(&reference);
        assert_eq!(
            v.observe(&probe),
            Step::Continue,
            "no single-picture unlock"
        );
        assert!(
            !v.kept(),
            "close only to a learned look: never learned from"
        );
        assert_eq!(v.observe(&probe), Step::Continue);
        // Three in a row still pass, as for any match.
        assert_eq!(v.observe(&probe), Step::Done);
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
