//! Matching pictures against a saved profile: when a check passes, fails,
//! and which near miss it keeps.
use super::Step;
use crate::face::{profile_similarity, Engine};
use zeroize::Zeroizing;

/// Matching pictures in a row that pass a check.
const IN_A_ROW: u32 = 3;
/// Misses in total that fail a check.
const MAX_MISSES: u32 = 3;

/// Needs three matching exposures in a row; three misses in total fail.
/// One picture at or above `strong` is enough on its own. Misses scoring at
/// least `floor` are remembered (see [`Miss`](super::Miss)).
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
            if self.matches == IN_A_ROW {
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
            if self.misses == MAX_MISSES {
                return Step::Fail("Face did not match across three usable exposures.".into());
            }
        }
        Step::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face::{similarity, MIN_SIMILARITY};

    fn unit(angle: f32) -> Vec<f32> {
        vec![angle.cos(), angle.sin()]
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
