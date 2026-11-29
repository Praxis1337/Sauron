//! Native face unlock pipeline, used by `vault::face`. It replaced the earlier
//! Python and OpenCV implementation and matches its results.
//!
//! Camera capture, CLAHE, YuNet detection, SFace fingerprints and matching.
pub mod camera;
pub mod clahe;
pub mod gnome_keyring;
pub mod keyring;
pub mod models;
pub mod npy;
pub mod session;
pub mod sface;
pub mod yunet;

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
    use tract_onnx::prelude::*;
    let onnx = tract_onnx::onnx();
    let mut proto = onnx.proto_model_for_read(&mut std::io::Cursor::new(bytes))?;
    if let Some(graph) = proto.graph.as_mut() {
        graph.value_info.clear();
        for output in graph.output.iter_mut() {
            output.r#type = None;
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

/// Cosine similarity needed to count as the enrolled face.
pub const MIN_SIMILARITY: f32 = 0.50;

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

/// The same check the Python version applies to a saved profile.
pub fn valid_profile(v: &[f32]) -> bool {
    let norm = v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    v.len() == 128 && v.iter().all(|x| x.is_finite()) && (norm - 1.).abs() <= 1e-8 + 1e-5
}

use std::{fs, io, path::Path};

/// An 8-bit greyscale image, rows top to bottom, no padding between rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Gray {
    pub fn new(width: usize, height: usize, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width * height, "image size mismatch");
        Self {
            width,
            height,
            data,
        }
    }

    pub fn at(&self, x: usize, y: usize) -> u8 {
        self.data[y * self.width + x]
    }

    /// Whether the IR emitter lit this exposure. Mirrors the Python check: on a
    /// 1-in-8 subsample, skip frames whose 99th percentile is under 32 and whose
    /// 5th-to-99th percentile spread is under 20.
    pub fn is_lit(&self) -> bool {
        let mut sample: Vec<u8> = (0..self.height)
            .step_by(8)
            .flat_map(|y| (0..self.width).step_by(8).map(move |x| (x, y)))
            .map(|(x, y)| self.at(x, y))
            .collect();
        if sample.is_empty() {
            return false;
        }
        sample.sort_unstable();
        let (low, high) = (percentile(&sample, 5.), percentile(&sample, 99.));
        !(high < 32. && high - low < 20.)
    }

    /// Whether this lit exposure shows something right against the lens (a
    /// closed cover, or the inside of a pop-up camera's housing) instead of a
    /// room. Measured on this machine's IR camera: a room always has dark
    /// areas (5th percentile at the sensor's black level, about 9) and edges
    /// stronger than its typical brightness; a hidden camera sees an even haze
    /// (5th percentile 13-61) whose strongest edges stay well under half its
    /// typical brightness.
    pub fn is_hazy(&self) -> bool {
        let mut sample: Vec<u8> = (0..self.height)
            .step_by(8)
            .flat_map(|y| (0..self.width).step_by(8).map(move |x| (x, y)))
            .map(|(x, y)| self.at(x, y))
            .collect();
        if sample.is_empty() {
            return false;
        }
        sample.sort_unstable();
        let (low, middle) = (percentile(&sample, 5.), percentile(&sample, 50.));
        // Edges between 8x8 block averages, so sensor noise doesn't count.
        let (w, h) = (self.width / 8, self.height / 8);
        if w < 2 || h < 2 {
            return false;
        }
        let blocks: Vec<f32> = (0..h)
            .flat_map(|by| (0..w).map(move |bx| (bx, by)))
            .map(|(bx, by)| {
                let mut sum = 0u32;
                for y in by * 8..by * 8 + 8 {
                    for x in bx * 8..bx * 8 + 8 {
                        sum += u32::from(self.at(x, y));
                    }
                }
                sum as f32 / 64.
            })
            .collect();
        let mut edges: Vec<u8> = Vec::with_capacity(w * h);
        for by in 0..h - 1 {
            for bx in 0..w - 1 {
                let here = blocks[by * w + bx];
                let step = (blocks[by * w + bx + 1] - here)
                    .abs()
                    .max((blocks[(by + 1) * w + bx] - here).abs());
                edges.push(step.round().min(255.) as u8);
            }
        }
        edges.sort_unstable();
        let strongest = percentile(&edges, 99.);
        low >= 12. && strongest * 2. < middle
    }

    /// Read a binary PGM (P5, 8-bit), used for fixtures and comparison tools.
    pub fn read_pgm(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        parse_pgm(&bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not an 8-bit P5 PGM"))
    }

    pub fn write_pgm(&self, path: &Path) -> io::Result<()> {
        let mut out = format!("P5\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.extend_from_slice(&self.data);
        fs::write(path, out)
    }
}

/// NumPy's default ("linear") percentile on sorted data.
fn percentile(sorted: &[u8], q: f64) -> f64 {
    let pos = q / 100. * (sorted.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    let frac = pos - lo as f64;
    sorted[lo] as f64 + (sorted[hi] as f64 - sorted[lo] as f64) * frac
}

fn parse_pgm(bytes: &[u8]) -> Option<Gray> {
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b'#') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(std::str::from_utf8(&bytes[start..i]).ok()?);
    }
    i += 1; // single whitespace after maxval
    let (w, h, max) = (fields[1].parse().ok()?, fields[2].parse().ok()?, fields[3]);
    if fields[0] != "P5" || max != "255" {
        return None;
    }
    let data = bytes.get(i..i + w * h)?.to_vec();
    Some(Gray::new(w, h, data))
}

/// OpenCV's `cvRound`: round half to even (`f32::round_ties_even` needs Rust 1.77).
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
    }

    #[test]
    fn rounds_like_opencv() {
        assert_eq!(round_even(2.5), 2);
        assert_eq!(round_even(3.5), 4);
        assert_eq!(round_even(-0.5), 0);
        assert_eq!(round_even(1.49), 1);
        assert_eq!(round_even(1.51), 2);
    }

    #[test]
    fn pgm_round_trip_and_comments() {
        let img = Gray::new(3, 2, vec![0, 1, 2, 253, 254, 255]);
        let path = std::env::temp_dir().join(format!("bc-pgm-{}.pgm", std::process::id()));
        img.write_pgm(&path).unwrap();
        assert_eq!(Gray::read_pgm(&path).unwrap(), img);
        fs::remove_file(path).unwrap();
        let parsed = parse_pgm(b"P5\n# made by hand\n2 1\n255\n\x07\x08").unwrap();
        assert_eq!(parsed.data, vec![7, 8]);
        assert!(parse_pgm(b"P2\n1 1\n255\n0").is_none());
    }

    /// Check the haze test on frames captured with
    /// `cargo run --example face_check -- capture <device> <n> <dir>`:
    /// `BC_FRAMES=<dir> cargo test captured_frames -- --ignored --nocapture`
    #[test]
    #[ignore = "needs frames captured on real hardware"]
    fn captured_frames() {
        let dir = std::env::var("BC_FRAMES").expect("BC_FRAMES=<dir of .pgm frames>");
        let mut files: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        for file in files
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == "pgm"))
        {
            let frame = Gray::read_pgm(file).unwrap();
            println!(
                "{} lit={} hazy={}",
                file.file_name().unwrap().to_string_lossy(),
                frame.is_lit(),
                frame.is_hazy()
            );
        }
    }

    #[test]
    fn haze_from_a_hidden_camera_is_told_apart_from_a_room() {
        // A hidden camera: an even grey haze with soft blobs and sensor noise.
        let (w, h) = (640, 360);
        let haze: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let blob = 40. * (-((x - 380.).powi(2) + (y - 90.).powi(2)) / 9000.).exp();
                let noise = ((i * 7919) % 23) as f32 - 11.;
                (70. + blob + noise).clamp(0., 255.) as u8
            })
            .collect();
        assert!(Gray::new(w, h, haze).is_hazy());
        // A room: dark background with a lit face-sized shape and hard edges.
        let room: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let noise = ((i * 7919) % 7) as u8;
                if (250..400).contains(&x) && (60..300).contains(&y) {
                    150 + noise
                } else {
                    8 + noise
                }
            })
            .collect();
        assert!(!Gray::new(w, h, room).is_hazy());
        // A plain dark (unlit) exposure is not haze either.
        assert!(!Gray::new(w, h, vec![7; w * h]).is_hazy());
    }

    #[test]
    fn dark_ir_exposures_are_skipped() {
        let dark = Gray::new(64, 64, vec![8; 64 * 64]);
        assert!(!dark.is_lit());
        let mut lit = dark.clone();
        for (i, v) in lit.data.iter_mut().enumerate() {
            *v = (i % 200) as u8;
        }
        assert!(lit.is_lit());
    }
}
