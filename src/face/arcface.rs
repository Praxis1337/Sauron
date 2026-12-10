//! ArcFace recognition (InsightFace's `w600k_r50`): the same 5-point
//! alignment to 112x112 as SFace, then a 512-number fingerprint. Matches
//! InsightFace's own Python (fingerprints agree to 0.9997 cosine or better).
use super::{sface, Gray};
use tract_onnx::prelude::*;

pub struct Recognizer {
    plan: TypedRunnableModel<TypedModel>,
}

impl Recognizer {
    pub fn load(model: &[u8]) -> Result<Self, String> {
        let plan = super::load_model(model, [1, 3, sface::SIZE, sface::SIZE], None)
            .map_err(|e| format!("Cannot load the face recognition model: {e:#}"))?;
        Ok(Self { plan })
    }

    /// The raw fingerprint of an aligned face: three identical channels,
    /// (v - 127.5) / 127.5.
    pub fn embed(&self, aligned: &Gray) -> Result<Vec<f32>, String> {
        let plane: Vec<f32> = aligned
            .data
            .iter()
            .map(|&v| (v as f32 - 127.5) / 127.5)
            .collect();
        let blob = [plane.as_slice(), &plane, &plane].concat();
        let input = tract_ndarray::Array4::from_shape_vec((1, 3, sface::SIZE, sface::SIZE), blob)
            .map_err(|e| e.to_string())?;
        let out = self
            .plan
            .run(tvec!(Tensor::from(input).into()))
            .map_err(|e| format!("Face recognition failed: {e}"))?;
        Ok(out[0]
            .as_slice::<f32>()
            .map_err(|e| e.to_string())?
            .to_vec())
    }
}
