//! SCRFD face detection (InsightFace's `det_500m`), matching InsightFace's
//! own Python: pictures padded right and bottom with black to multiples of
//! 32, faces scoring at least 0.5, non-maximum suppression at 0.4 overlap.
//! Landmarks come in the same order as YuNet's (the picture's left eye
//! first), so alignment and head pose work the same.
use super::{yunet::Face, Gray};
use tract_onnx::prelude::*;

pub const SCORE_THRESHOLD: f32 = 0.5;
pub const NMS_THRESHOLD: f32 = 0.4;
const STRIDES: [usize; 3] = [8, 16, 32];

pub struct Detector {
    plan: TypedRunnableModel<TypedModel>,
    width: usize,
    height: usize,
    /// Padded to multiples of 32.
    pad_w: usize,
    pad_h: usize,
}

impl Detector {
    pub fn load(model: &[u8], width: usize, height: usize) -> Result<Self, String> {
        let pad = |n: usize| n.div_ceil(32) * 32;
        let (pad_w, pad_h) = (pad(width), pad(height));
        let plan = super::load_model_with(model, [1, 3, pad_h, pad_w], None, true)
            .map_err(|e| format!("Cannot load the face detection model: {e:#}"))?;
        Ok(Self {
            plan,
            width,
            height,
            pad_w,
            pad_h,
        })
    }

    pub fn detect(&self, image: &Gray) -> Result<Vec<Face>, String> {
        if (image.width, image.height) != (self.width, self.height) {
            return Err("Unexpected camera frame size.".into());
        }
        // Three identical channels, (v - 127.5) / 128; black padding.
        let plane = self.pad_w * self.pad_h;
        let mut blob = vec![-127.5f32 / 128.; 3 * plane];
        for y in 0..self.height {
            for x in 0..self.width {
                let v = (image.at(x, y) as f32 - 127.5) / 128.;
                let i = y * self.pad_w + x;
                blob[i] = v;
                blob[plane + i] = v;
                blob[2 * plane + i] = v;
            }
        }
        let input = tract_ndarray::Array4::from_shape_vec((1, 3, self.pad_h, self.pad_w), blob)
            .map_err(|e| e.to_string())?;
        let out = self
            .plan
            .run(tvec!(Tensor::from(input).into()))
            .map_err(|e| format!("Face detection failed: {e}"))?;
        let slices: Vec<&[f32]> = out
            .iter()
            .map(|t| t.as_slice::<f32>().map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        Ok(super::yunet::nms(
            decode(&slices, self.pad_w, SCORE_THRESHOLD),
            SCORE_THRESHOLD,
            NMS_THRESHOLD,
            5000,
        ))
    }
}

/// Turn SCRFD's nine outputs (scores, box distances and landmark offsets for
/// strides 8, 16 and 32) into faces. Two anchors sit on each grid cell,
/// cells row by row; distances and offsets are in strides.
pub fn decode(out: &[&[f32]], pad_w: usize, threshold: f32) -> Vec<Face> {
    let mut faces = Vec::new();
    for (level, stride) in STRIDES.into_iter().enumerate() {
        let (scores, boxes, points) = (out[level], out[level + 3], out[level + 6]);
        let columns = pad_w / stride;
        let s = stride as f32;
        for (i, &score) in scores.iter().enumerate() {
            if score < threshold {
                continue;
            }
            let cell = i / 2;
            let (cx, cy) = ((cell % columns) as f32 * s, (cell / columns) as f32 * s);
            let d = &boxes[i * 4..i * 4 + 4];
            let (x1, y1) = (cx - d[0] * s, cy - d[1] * s);
            let (x2, y2) = (cx + d[2] * s, cy + d[3] * s);
            let k = &points[i * 10..i * 10 + 10];
            faces.push(Face {
                bbox: [x1, y1, x2 - x1, y2 - y1],
                landmarks: [0, 1, 2, 3, 4].map(|j| [cx + k[2 * j] * s, cy + k[2 * j + 1] * s]),
                score,
            });
        }
    }
    faces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_anchors_row_by_row_two_per_cell() {
        // A 64-wide picture: stride 8 has 8 columns, 16 has 4, 32 has 2.
        let sizes = [8 * 8 * 2, 4 * 4 * 2, 2 * 2 * 2];
        let mut scores: Vec<Vec<f32>> = sizes.iter().map(|&n| vec![0.; n]).collect();
        let mut boxes: Vec<Vec<f32>> = sizes.iter().map(|&n| vec![0.; n * 4]).collect();
        let mut points: Vec<Vec<f32>> = sizes.iter().map(|&n| vec![0.; n * 10]).collect();
        // Stride 16, row 1, column 2, second anchor: index (1 * 4 + 2) * 2 + 1.
        let i = 13;
        scores[1][i] = 0.9;
        boxes[1][i * 4..i * 4 + 4].copy_from_slice(&[1., 0.5, 1., 2.]);
        points[1][i * 10..i * 10 + 2].copy_from_slice(&[-0.25, 0.5]);
        // Below the threshold: ignored.
        scores[0][3] = 0.4;
        let out: Vec<&[f32]> = scores
            .iter()
            .chain(&boxes)
            .chain(&points)
            .map(Vec::as_slice)
            .collect();
        let faces = decode(&out, 64, 0.5);
        assert_eq!(faces.len(), 1);
        let f = &faces[0];
        // Cell centre (32, 16).
        assert_eq!(f.bbox, [16., 8., 32., 40.]);
        assert_eq!(f.landmarks[0], [28., 24.]);
        assert_eq!(f.landmarks[1], [32., 16.]);
        assert_eq!(f.score, 0.9);
    }
}
