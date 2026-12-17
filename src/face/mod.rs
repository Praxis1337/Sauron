//! Native face unlock pipeline, used by `vault::face`. It replaced the earlier
//! Python and OpenCV implementation and matches its results.
//!
//! Camera capture, CLAHE, face detection (YuNet or SCRFD), fingerprints
//! (SFace or ArcFace) and matching.
pub mod arcface;
pub mod camera;
pub mod clahe;
pub mod compact;
pub mod gnome_keyring;
pub mod keyring;
pub(crate) mod memory;
pub mod models;
pub mod npy;
pub mod pose;
pub mod preview;
pub mod scrfd;
pub mod session;
pub mod sface;
pub mod yunet;

mod gray;
pub use gray::Gray;

/// Load an ONNX model for a fixed input shape. Shapes stored for intermediate
/// tensors and outputs are dropped: YuNet records them for 640x640, while
/// Sauron (like OpenCV) runs it at the camera's own size.
pub(crate) fn load_model(
    bytes: &[u8],
    shape: [usize; 4],
    outputs: Option<&[&str]>,
) -> tract_onnx::prelude::TractResult<
    tract_onnx::prelude::TypedRunnableModel<tract_onnx::prelude::TypedModel>,
> {
    load_model_with(bytes, shape, outputs, false)
}

/// [`load_model`], optionally making every `Resize` a fixed 2x upscale.
/// SCRFD's two upsampling `Resize` nodes take a size worked out while the
/// model runs, which tract ignores (it leaves the map unscaled, and the
/// results are garbage); they always double, so they get a fixed scale.
pub(crate) fn load_model_with(
    bytes: &[u8],
    shape: [usize; 4],
    outputs: Option<&[&str]>,
    double_resize: bool,
) -> tract_onnx::prelude::TractResult<
    tract_onnx::prelude::TypedRunnableModel<tract_onnx::prelude::TypedModel>,
> {
    use tract_onnx::prelude::*;
    let onnx = tract_onnx::onnx();
    let mut proto = onnx.proto_model_for_read(&mut std::io::Cursor::new(bytes))?;
    if let Some(graph) = proto.graph.as_mut() {
        graph.value_info.clear();
        for output in graph.output.iter_mut() {
            output.r#type = None;
        }
        // Weights kept as 16-bit on disk run as 32-bit, as originally.
        compact::expand(graph);
        if double_resize {
            let mut scales = Vec::new();
            for node in graph.node.iter_mut().filter(|n| n.op_type == "Resize") {
                let name = format!("{}_double", node.output[0]);
                // Inputs: data, roi, then scales (sizes dropped).
                node.input.truncate(2);
                node.input.push(name.clone());
                scales.push(name);
            }
            for name in scales {
                graph.initializer.push(tract_onnx::pb::TensorProto {
                    name,
                    dims: vec![4],
                    data_type: tract_onnx::pb::tensor_proto::DataType::Float as i32,
                    float_data: vec![1., 1., 2., 2.],
                    ..Default::default()
                });
            }
        }
    }
    let mut model = onnx
        .model_for_proto_model(&proto)?
        .with_input_fact(0, f32::fact(shape).into())?;
    if let Some(names) = outputs {
        model.set_output_names(names)?;
    }
    model.into_optimized()?.into_runnable()
}

/// Cosine similarity SFace needs to count as the enrolled face.
pub const MIN_SIMILARITY: f32 = 0.50;

/// Which models made a profile; a profile only matches its own kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// YuNet and SFace from OpenCV: 128-number fingerprints. Every profile
    /// made before ArcFace, and the earlier Python version's.
    SFace,
    /// SCRFD (`det_500m`) and ArcFace (`w600k_r50`) from InsightFace:
    /// 512-number fingerprints. Tells people apart far better.
    ArcFace,
}

impl Engine {
    /// What new enrollments use.
    pub const NEWEST: Engine = Engine::ArcFace;

    /// Numbers in one fingerprint.
    pub fn width(self) -> usize {
        match self {
            Engine::SFace => SFACE_WIDTH,
            Engine::ArcFace => ARCFACE_WIDTH,
        }
    }

    /// Cosine similarity needed to count as the enrolled face. ArcFace's
    /// scores sit lower for everyone: measured on an infrared campus camera,
    /// strangers reached 0.22 and the owner's worst picture 0.44.
    pub fn threshold(self) -> f32 {
        match self {
            Engine::SFace => MIN_SIMILARITY,
            Engine::ArcFace => 0.40,
        }
    }

    /// A similarity so high that one picture is enough to unlock (else it
    /// takes three matching pictures in a row). On the campus camera the
    /// owner's typical picture scored 0.88 and a stranger's best 0.22.
    /// `None`: always three in a row (SFace, as it always was).
    pub fn strong(self) -> Option<f32> {
        match self {
            Engine::SFace => None,
            Engine::ArcFace => Some(0.60),
        }
    }

    /// How close a look must be to the faces you enrolled (never to looks
    /// learned since) before it may be learned, or still be used once
    /// learned: the threshold itself, so a learned look never sits further
    /// from your enrolled face than a normal match may. Checked against
    /// enrolment only, so learning can't drift step by step toward someone
    /// else. `None`: never learn.
    pub fn anchor_floor(self) -> Option<f32> {
        match self {
            Engine::SFace => None,
            Engine::ArcFace => Some(Engine::ArcFace.threshold()),
        }
    }

    /// Written in the enrolled marker, so the interface can tell which kind
    /// of profile is saved without opening the keyring.
    pub fn tag(self) -> &'static str {
        match self {
            Engine::SFace => "",
            Engine::ArcFace => "arcface-r50",
        }
    }

    pub fn from_tag(tag: &str) -> Option<Engine> {
        [Engine::SFace, Engine::ArcFace]
            .into_iter()
            .find(|e| e.tag() == tag.trim())
    }
}

/// A saved face profile: one or more unit-length fingerprints, made by
/// `engine`'s models.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub engine: Engine,
    /// The fingerprints one after the other.
    pub data: Vec<f32>,
}

impl Profile {
    /// Bytes for the keyring. SFace profiles stay the 1-D `.npy` vector the
    /// Python version saved; ArcFace profiles are a 2-D array, one row per
    /// fingerprint, so the two can't be mistaken for each other.
    pub fn encode(&self) -> Vec<u8> {
        match self.engine {
            Engine::SFace => npy::encode_vector(&self.data),
            Engine::ArcFace => npy::encode_matrix(&self.data, self.engine.width()),
        }
    }

    /// Read a saved profile; `None` unless it is valid.
    pub fn decode(bytes: &[u8]) -> Option<Profile> {
        let (dims, data) = npy::read_array(bytes).ok()?;
        let engine = match dims[..] {
            [_] => Engine::SFace,
            [_, ARCFACE_WIDTH] => Engine::ArcFace,
            _ => return None,
        };
        let profile = Profile { engine, data };
        profile.valid().then_some(profile)
    }

    /// Each fingerprint finite and unit length (the check the Python version
    /// applied), and between 1 and [`MAX_FINGERPRINTS`] of them.
    pub fn valid(&self) -> bool {
        let width = self.engine.width();
        let count = self.data.len() / width;
        self.data.len().is_multiple_of(width)
            && (1..=MAX_FINGERPRINTS).contains(&count)
            && self.data.chunks_exact(width).all(|f| {
                let norm = f.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
                f.iter().all(|x| x.is_finite()) && (norm - 1.).abs() <= 1e-8 + 1e-5
            })
    }

    /// How closely a fingerprint matches: its best match among the profile's.
    pub fn similarity(&self, v: &[f32]) -> f32 {
        profile_similarity(&self.data, v)
    }

    /// Learn a look after a near miss: only when it is at least the engine's
    /// anchor floor from one of the `enrolled` fingerprints (the first rows,
    /// as enrolment saved them), and at most [`MAX_LEARNED`] learned looks
    /// are kept, the oldest going first. Returns whether it was learned.
    pub fn learn_anchored(&mut self, v: &[f32], enrolled: usize) -> bool {
        let width = self.engine.width();
        let Some(floor) = self.engine.anchor_floor() else {
            return false;
        };
        let count = self.data.len() / width;
        if v.len() != width || count == 0 {
            return false;
        }
        let enrolled = enrolled.clamp(1, count);
        if profile_similarity(&self.data[..enrolled * width], v) < floor {
            return false;
        }
        let learned = count - enrolled;
        if learned >= MAX_LEARNED || count >= MAX_FINGERPRINTS {
            if learned == 0 {
                return false;
            }
            // The oldest learned look goes; the enrolled ones never do.
            self.data.drain(enrolled * width..(enrolled + 1) * width);
        }
        self.data.extend_from_slice(v);
        true
    }

    /// Add a fingerprint. When the profile is full, it replaces the most
    /// similar one other than the first (looking straight ahead), so the
    /// profile keeps covering different looks.
    pub fn learn(&mut self, v: &[f32]) {
        let width = self.engine.width();
        if v.len() != width {
            return;
        }
        let count = self.data.len() / width;
        if count < MAX_FINGERPRINTS {
            self.data.extend_from_slice(v);
            return;
        }
        let closest = (1..count).max_by(|&a, &b| {
            let at = |i: usize| similarity(&self.data[i * width..(i + 1) * width], v);
            at(a).total_cmp(&at(b))
        });
        if let Some(i) = closest {
            self.data[i * width..(i + 1) * width].copy_from_slice(v);
        }
    }
}

/// What the keyring holds for an enrolled face: the profile and how many of
/// its last rows were learned after near misses, saved together so one
/// write changes both.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub profile: Profile,
    /// `None` for a record saved before the count was kept in it; the count
    /// is then in the old `learned` file (none: nothing learned).
    pub learned: Option<usize>,
}

/// Starts a record that keeps its learned count. Older records are a bare
/// `.npy` profile, which starts with `\x93NUMPY`, so the two can't be confused.
const RECORD_MAGIC: &[u8] = b"SAURON-FACE\0";
/// The record layout: magic, version, learned count (one byte), profile.
const RECORD_VERSION: u8 = 2;

impl Record {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = RECORD_MAGIC.to_vec();
        out.push(RECORD_VERSION);
        out.push(u8::try_from(self.learned.unwrap_or(0)).unwrap_or(u8::MAX));
        out.extend_from_slice(&self.profile.encode());
        out
    }

    /// Read a record of either layout; `None` unless its profile is valid.
    /// The learned count is returned as saved: check it before trusting it.
    pub fn decode(bytes: &[u8]) -> Option<Record> {
        match bytes.strip_prefix(RECORD_MAGIC) {
            Some([RECORD_VERSION, learned, profile @ ..]) => Some(Record {
                profile: Profile::decode(profile)?,
                learned: Some(usize::from(*learned)),
            }),
            // A newer layout, or damaged.
            Some(_) => None,
            None => Some(Record {
                profile: Profile::decode(bytes)?,
                learned: None,
            }),
        }
    }
}

/// A saved profile as a face check uses it: the enrolled looks first, then
/// the learned looks still close enough to them.
#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub profile: Profile,
    /// How many of the profile's first rows were enrolled.
    pub enrolled: usize,
}

impl Reference {
    /// A profile with nothing learned.
    pub fn enrolled(profile: Profile) -> Self {
        let enrolled = profile.data.len() / profile.engine.width();
        Self { profile, enrolled }
    }

    /// The record's profile, its last `learned` rows learned after near
    /// misses. `None`: the count can't be trusted, so as many rows as could
    /// have been learned are treated as learned, never the other way round.
    /// A learned row below the engine's anchor floor from every enrolled row
    /// is left out: looks learned by earlier versions, under looser rules,
    /// stop counting. An engine that never learns keeps no learned rows.
    pub fn from_record(record: &Record, learned: Option<usize>) -> Self {
        let engine = record.profile.engine;
        let width = engine.width();
        let rows = record.profile.data.len() / width;
        let learned = learned.unwrap_or(MAX_LEARNED).min(rows.saturating_sub(1));
        let (enrolled, extra) = record.profile.data.split_at((rows - learned) * width);
        let mut data = enrolled.to_vec();
        if let Some(floor) = engine.anchor_floor() {
            for look in extra.chunks_exact(width) {
                if profile_similarity(enrolled, look) >= floor {
                    data.extend_from_slice(look);
                }
            }
        }
        Self {
            profile: Profile { engine, data },
            enrolled: rows - learned,
        }
    }

    /// The enrolled fingerprints, one after the other.
    pub fn enrolled_rows(&self) -> &[f32] {
        let end = self.enrolled * self.profile.engine.width();
        &self.profile.data[..end.min(self.profile.data.len())]
    }

    /// The learned fingerprints still in use.
    pub fn learned_rows(&self) -> &[f32] {
        &self.profile.data[self.enrolled_rows().len()..]
    }
}

/// Scale a fingerprint to unit length; `None` for an unusable one.
pub fn normalize(v: &[f32]) -> Option<Vec<f32>> {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (length.is_finite() && length != 0.).then(|| v.iter().map(|x| x / length).collect())
}

/// Cosine similarity of two unit-length fingerprints.
pub fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The enrolled profile: the normalised mean of the sample fingerprints.
pub fn template(samples: &[Vec<f32>]) -> Option<Vec<f32>> {
    let n = samples.first()?.len();
    let mean: Vec<f32> = (0..n)
        .map(|i| samples.iter().map(|s| s[i]).sum::<f32>() / samples.len() as f32)
        .collect();
    normalize(&mean)
}

/// Numbers in one SFace fingerprint.
pub const SFACE_WIDTH: usize = 128;
/// Numbers in one ArcFace fingerprint.
pub const ARCFACE_WIDTH: usize = 512;
/// Most fingerprints a profile may hold: one looking straight ahead and one
/// for each angle the guided enrollment asks for.
pub const MAX_FINGERPRINTS: usize = 16;
/// Looks learned after near misses, kept apart from the enrolled ones.
pub const MAX_LEARNED: usize = 3;

/// An SFace profile (one or more 128-number fingerprints) that passes the
/// checks; see [`Profile::valid`].
pub fn valid_profile(v: &[f32]) -> bool {
    Profile {
        engine: Engine::SFace,
        data: v.to_vec(),
    }
    .valid()
}

/// How closely a fingerprint matches a profile: its best match among the
/// profile's fingerprints, so any learned angle can recognise the person.
pub fn profile_similarity(profile: &[f32], v: &[f32]) -> f32 {
    if v.is_empty() {
        return f32::NEG_INFINITY;
    }
    profile
        .chunks_exact(v.len())
        .map(|f| similarity(f, v))
        .fold(f32::NEG_INFINITY, f32::max)
}

/// OpenCV's `cvRound`: round half to even, like `f32::round_ties_even`.
pub(crate) fn round_even(x: f32) -> i32 {
    let floor = x.floor();
    let diff = x - floor;
    // Below half rounds down; exactly half rounds to the even neighbour.
    let r = if diff > 0.5 {
        floor + 1.
    } else if diff < 0.5 || floor % 2. == 0. {
        floor
    } else {
        floor + 1.
    };
    r as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learning_stays_near_enrolment_and_keeps_few_looks() {
        let unit = |pairs: &[(usize, f32)]| {
            let mut v = vec![0f32; 512];
            for &(i, x) in pairs {
                v[i] = x;
            }
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.iter().map(|x| x / n).collect::<Vec<f32>>()
        };
        let enrolled = unit(&[(0, 1.)]);
        let mut p = Profile {
            engine: Engine::ArcFace,
            data: enrolled.clone(),
        };
        // A look near the enrolled face is learned.
        let near = unit(&[(0, 0.6), (1, 0.8)]);
        assert!(p.learn_anchored(&near, 1));
        // A look that only resembles the learned one, not the enrolled face,
        // is refused: learning can't walk toward someone else.
        let drift = unit(&[(0, 0.2), (1, 0.98)]);
        assert!(p.similarity(&drift) >= 0.30);
        assert!(!p.learn_anchored(&drift, 1));
        let stranger = unit(&[(2, 1.)]);
        assert!(!p.learn_anchored(&stranger, 1));
        // At most MAX_LEARNED learned looks; the oldest goes, enrolment stays.
        for i in 0..5 {
            assert!(p.learn_anchored(&unit(&[(0, 0.7), (3 + i, 0.7)]), 1));
        }
        assert_eq!(p.data.len() / 512, 1 + MAX_LEARNED);
        assert_eq!(&p.data[..512], &enrolled[..]);
        // SFace never learns.
        let mut s = Profile {
            engine: Engine::SFace,
            data: unit(&[(0, 1.)])[..128].to_vec(),
        };
        assert!(!s.learn_anchored(&near[..128], 1));
    }

    #[test]
    fn learned_looks_must_be_as_close_as_a_match() {
        // The anchor floor is never below the threshold.
        let arc = Engine::ArcFace;
        assert!(arc.anchor_floor().unwrap() >= arc.threshold());
        let at = |score: f32| {
            let mut v = vec![0f32; 512];
            v[0] = score;
            v[1] = (1. - score * score).sqrt();
            v
        };
        let mut enrolled = vec![0f32; 512];
        enrolled[0] = 1.;
        let mut p = Profile {
            engine: arc,
            data: enrolled.clone(),
        };
        // 0.38 from the enrolled face used to be learned; no longer.
        assert!(!p.learn_anchored(&at(0.38), 1));
        assert!(p.learn_anchored(&at(0.41), 1));
    }

    #[test]
    fn looks_learned_under_the_old_rules_stop_counting() {
        let at = |score: f32, side: usize| {
            let mut v = vec![0f32; 512];
            v[0] = score;
            v[side] = (1. - score * score).sqrt();
            v
        };
        let mut enrolled = vec![0f32; 512];
        enrolled[0] = 1.;
        // One enrolled row, then a look learned at 0.38 (the old floor) and
        // one at 0.45.
        let record = Record {
            profile: Profile {
                engine: Engine::ArcFace,
                data: [enrolled.clone(), at(0.38, 1), at(0.45, 2)].concat(),
            },
            learned: Some(2),
        };
        let r = Reference::from_record(&record, Some(2));
        assert_eq!(r.enrolled, 1);
        assert_eq!(r.enrolled_rows(), &enrolled[..]);
        assert_eq!(r.learned_rows(), &at(0.45, 2)[..]);
        // Nothing learned: every row is enrolled and kept.
        let r = Reference::from_record(&record, Some(0));
        assert_eq!((r.enrolled, r.learned_rows().len()), (3, 0));
        // A count that can't be trusted: as many rows as could have been
        // learned are treated as learned (here all but the first).
        let r = Reference::from_record(&record, None);
        assert_eq!(r.enrolled, 1);
        assert_eq!(r.profile.data.len(), 1024);
        // An engine that never learns keeps no learned rows.
        let sface = Record {
            profile: Profile {
                engine: Engine::SFace,
                data: [enrolled[..128].to_vec(), at(0.9, 1)[..128].to_vec()].concat(),
            },
            learned: None,
        };
        let r = Reference::from_record(&sface, Some(1));
        assert_eq!((r.enrolled, r.profile.data.len()), (1, 128));
        assert_eq!(Reference::enrolled(sface.profile.clone()).enrolled, 2);
    }

    #[test]
    fn matching_math() {
        let a = normalize(&[3., 4.]).unwrap();
        assert_eq!(a, vec![0.6, 0.8]);
        assert!(normalize(&[0., 0.]).is_none());
        assert!(normalize(&[f32::NAN, 1.]).is_none());
        assert!((similarity(&a, &a) - 1.).abs() < 1e-6);
        assert!(similarity(&a, &[0.8, -0.6]).abs() < 1e-6);
        let t = template(&[vec![1., 0.], vec![0., 1.]]).unwrap();
        assert!((t[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        let mut profile = vec![0f32; 128];
        profile[0] = 1.;
        assert!(valid_profile(&profile));
        profile[0] = 1.1;
        assert!(!valid_profile(&profile));
        assert!(!valid_profile(&[1.]));
        // Several fingerprints, each checked; matching takes the best.
        profile[0] = 1.;
        let mut two = profile.clone();
        two.extend((0..128).map(|i| if i == 1 { 1. } else { 0. }));
        assert!(valid_profile(&two));
        let mut probe = vec![0f32; 128];
        probe[1] = 1.;
        assert!((profile_similarity(&two, &probe) - 1.).abs() < 1e-6);
        assert!(profile_similarity(&profile, &probe).abs() < 1e-6);
        two[200] = 0.5;
        assert!(!valid_profile(&two));
        assert!(!valid_profile(&two[..200]));
        assert!(!valid_profile(&vec![0.; 128 * 17]));
    }

    #[test]
    fn profiles_know_their_models() {
        let unit = |width: usize, at: usize| {
            let mut v = vec![0f32; width];
            v[at] = 1.;
            v
        };
        // SFace: the Python version's 1-D vector, still readable.
        let old = Profile {
            engine: Engine::SFace,
            data: unit(128, 0),
        };
        let bytes = old.encode();
        assert_eq!(npy::read_vector(&bytes).unwrap(), old.data);
        assert_eq!(Profile::decode(&bytes), Some(old));
        // ArcFace: rows of 512, never mistaken for four SFace fingerprints.
        let new = Profile {
            engine: Engine::ArcFace,
            data: [unit(512, 0), unit(512, 1)].concat(),
        };
        let back = Profile::decode(&new.encode()).unwrap();
        assert_eq!(back, new);
        assert!((back.similarity(&unit(512, 1)) - 1.).abs() < 1e-6);
        let as_vector = npy::encode_vector(&new.data);
        assert_ne!(
            Profile::decode(&as_vector).map(|p| p.engine),
            Some(Engine::ArcFace)
        );
        // Invalid rows are refused.
        let mut bad = new.clone();
        bad.data[3] = 0.5;
        assert!(Profile::decode(&bad.encode()).is_none());
        assert!(Profile::decode(&npy::encode_matrix(&unit(256, 0), 256)).is_none());
        // Tags for the enrolled marker.
        assert_eq!(Engine::from_tag(""), Some(Engine::SFace));
        assert_eq!(Engine::from_tag("arcface-r50\n"), Some(Engine::ArcFace));
        assert_eq!(Engine::from_tag("other"), None);
    }

    #[test]
    fn records_keep_the_learned_count_with_the_profile() {
        let mut data = vec![0f32; 1024];
        data[0] = 1.;
        data[513] = 1.;
        let profile = Profile {
            engine: Engine::ArcFace,
            data,
        };
        let record = Record {
            profile: profile.clone(),
            learned: Some(1),
        };
        let bytes = record.encode();
        assert!(bytes.starts_with(RECORD_MAGIC));
        assert_eq!(Record::decode(&bytes), Some(record));
        // A bare profile from before: read, with no count of its own.
        assert_eq!(
            Record::decode(&profile.encode()),
            Some(Record {
                profile: profile.clone(),
                learned: None
            })
        );
        // An unknown layout or a damaged profile is refused.
        let mut newer = bytes.clone();
        newer[RECORD_MAGIC.len()] = RECORD_VERSION + 1;
        assert_eq!(Record::decode(&newer), None);
        assert_eq!(Record::decode(&bytes[..bytes.len() - 4]), None);
    }

    #[test]
    fn learning_adds_then_replaces_the_closest_look() {
        let unit = |at: usize| {
            let mut v = vec![0f32; 512];
            v[at] = 1.;
            v
        };
        let mut profile = Profile {
            engine: Engine::ArcFace,
            data: unit(0),
        };
        profile.learn(&unit(1));
        assert_eq!(profile.data.len(), 1024);
        profile.learn(&[1.; 128]);
        assert_eq!(profile.data.len(), 1024, "wrong width ignored");
        for i in 2..MAX_FINGERPRINTS {
            profile.learn(&unit(i));
        }
        assert_eq!(profile.data.len(), 512 * MAX_FINGERPRINTS);
        // Full: the new look replaces its closest, never the first.
        let mut near5 = unit(5);
        near5[300] = 0.1;
        let near5 = normalize(&near5).unwrap();
        profile.learn(&near5);
        assert_eq!(profile.data.len(), 512 * MAX_FINGERPRINTS);
        assert_eq!(&profile.data[5 * 512..6 * 512], near5.as_slice());
        assert_eq!(profile.data[0], 1.);
        assert!(profile.valid());
    }

    #[test]
    fn rounds_like_opencv() {
        assert_eq!(round_even(2.5), 2);
        assert_eq!(round_even(3.5), 4);
        assert_eq!(round_even(-0.5), 0);
        assert_eq!(round_even(1.49), 1);
        assert_eq!(round_even(1.51), 2);
    }
}
