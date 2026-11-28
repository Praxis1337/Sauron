//! YuNet face detection, matching OpenCV 4.10's `cv::FaceDetectorYN`.
use super::Gray;
use tract_onnx::prelude::*;

const STRIDES: [usize; 3] = [8, 16, 32];
const OUTPUTS: [&str; 12] = [
    "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16", "bbox_32",
    "kps_8", "kps_16", "kps_32",
];
/// OpenCV's defaults, as used by Sauron (`create(model, "", size, 0.80)`).
pub const SCORE_THRESHOLD: f32 = 0.80;
pub const NMS_THRESHOLD: f32 = 0.3;
pub const TOP_K: usize = 5000;

/// One detection: box (x, y, width, height), five landmarks (right eye,
/// left eye, nose tip, right and left mouth corners) and a confidence score.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub bbox: [f32; 4],
    pub landmarks: [[f32; 2]; 5],
    pub score: f32,
}

pub struct Detector {
    plan: TypedRunnableModel<TypedModel>,
    width: usize,
    height: usize,
    pad_w: usize,
    pad_h: usize,
}

fn pad32(n: usize) -> usize {
    ((n - 1) / 32 + 1) * 32
}

impl Detector {
    pub fn load(model: &[u8], width: usize, height: usize) -> Result<Self, String> {
        let (pad_w, pad_h) = (pad32(width), pad32(height));
        let plan = super::load_model(model, [1, 3, pad_h, pad_w], Some(&OUTPUTS))
            .map_err(|e| format!("Cannot load the face detection model: {e:#}"))?;
        Ok(Self {
            plan,
            width,
            height,
            pad_w,
            pad_h,
        })
    }

    /// Detect faces in a grey frame, seen by the network as three identical
    /// channels, padded right and bottom with zeros like `copyMakeBorder`.
    pub fn detect(&self, image: &Gray) -> Result<Vec<Face>, String> {
        if (image.width, image.height) != (self.width, self.height) {
            return Err("Unexpected camera frame size.".into());
        }
        let plane = self.pad_w * self.pad_h;
        let mut blob = vec![0f32; 3 * plane];
        for y in 0..self.height {
            for x in 0..self.width {
                let v = image.at(x, y) as f32;
                let i = y * self.pad_w + x;
                blob[i] = v;
                blob[plane + i] = v;
                blob[2 * plane + i] = v;
            }
        }
        let input = tract_ndarray::Array4::from_shape_vec((1, 3, self.pad_h, self.pad_w), blob)
            .map_err(|e| e.to_string())?;
        let outputs = self
            .plan
            .run(tvec!(Tensor::from(input).into()))
            .map_err(|e| format!("Face detection failed: {e}"))?;
        let views: Vec<&[f32]> = outputs
            .iter()
            .map(|t| t.as_slice::<f32>().map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let faces = decode(&views, self.pad_w, self.pad_h, SCORE_THRESHOLD);
        Ok(if faces.len() > 1 {
            nms(faces, SCORE_THRESHOLD, NMS_THRESHOLD, TOP_K)
        } else {
            faces
        })
    }
}

/// Turn the 12 raw outputs (cls, obj, bbox, kps for strides 8, 16, 32) into faces.
pub fn decode(out: &[&[f32]], pad_w: usize, pad_h: usize, threshold: f32) -> Vec<Face> {
    let mut faces = Vec::new();
    for (i, &stride) in STRIDES.iter().enumerate() {
        let (cols, rows) = (pad_w / stride, pad_h / stride);
        let (cls, obj, bbox, kps) = (out[i], out[i + 3], out[i + 6], out[i + 9]);
        let s = stride as f32;
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let score = (cls[idx].clamp(0., 1.) * obj[idx].clamp(0., 1.)).sqrt();
                if score < threshold {
                    continue;
                }
                let cx = (c as f32 + bbox[idx * 4]) * s;
                let cy = (r as f32 + bbox[idx * 4 + 1]) * s;
                // C `exp` works in double precision here.
                let w = ((bbox[idx * 4 + 2] as f64).exp() * stride as f64) as f32;
                let h = ((bbox[idx * 4 + 3] as f64).exp() * stride as f64) as f32;
                let mut landmarks = [[0f32; 2]; 5];
                for (n, point) in landmarks.iter_mut().enumerate() {
                    point[0] = (kps[idx * 10 + 2 * n] + c as f32) * s;
                    point[1] = (kps[idx * 10 + 2 * n + 1] + r as f32) * s;
                }
                faces.push(Face {
                    bbox: [cx - w / 2., cy - h / 2., w, h],
                    landmarks,
                    score,
                });
            }
        }
    }
    faces
}

/// `cv::dnn::NMSBoxes` on boxes truncated to integers, as OpenCV does.
pub fn nms(faces: Vec<Face>, score_threshold: f32, iou_threshold: f32, top_k: usize) -> Vec<Face> {
    let rect = |f: &Face| f.bbox.map(|v| v as i32);
    let mut order: Vec<usize> = (0..faces.len())
        .filter(|&i| faces[i].score > score_threshold)
        .collect();
    // Stable sort by descending score, then keep the top K.
    order.sort_by(|&a, &b| faces[b].score.total_cmp(&faces[a].score));
    order.truncate(top_k);
    let mut kept: Vec<usize> = Vec::new();
    for i in order {
        let keep = kept
            .iter()
            .all(|&k| overlap(rect(&faces[i]), rect(&faces[k])) <= iou_threshold);
        if keep {
            kept.push(i);
        }
    }
    kept.into_iter().map(|i| faces[i].clone()).collect()
}

/// Intersection over union of integer rectangles (x, y, w, h).
fn overlap(a: [i32; 4], b: [i32; 4]) -> f32 {
    let area = |r: [i32; 4]| (r[2] as f64) * (r[3] as f64);
    let (aa, ab) = (area(a), area(b));
    if aa + ab <= 0. {
        return 1.;
    }
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let w = (a[0] + a[2]).min(b[0] + b[2]) - x1;
    let h = (a[1] + a[3]).min(b[1] + b[3]) - y1;
    let inter = if w > 0 && h > 0 {
        w as f64 * h as f64
    } else {
        0.
    };
    (inter / (aa + ab - inter)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_to_multiples_of_32() {
        assert_eq!((pad32(640), pad32(360), pad32(1)), (640, 384, 32));
    }

    #[test]
    fn decodes_one_confident_cell() {
        // A 32x32 input gives 4x4 cells at stride 8, 2x2 at 16 and 1x1 at 32.
        let (c8, c16, c32) = (16, 4, 1);
        let mut cls = [vec![0f32; c8], vec![0f32; c16], vec![0f32; c32]];
        let obj = [vec![1f32; c8], vec![1f32; c16], vec![1f32; c32]];
        let mut bbox = [vec![0f32; c8 * 4], vec![0f32; c16 * 4], vec![0f32; c32 * 4]];
        let mut kps = [
            vec![0f32; c8 * 10],
            vec![0f32; c16 * 10],
            vec![0f32; c32 * 10],
        ];
        // Stride 8, row 1, column 2: score sqrt(0.81 * 1) = 0.9.
        let idx = 4 + 2;
        cls[0][idx] = 0.81;
        bbox[0][idx * 4..idx * 4 + 4].copy_from_slice(&[0.5, 0.25, 0., (2f32).ln()]);
        kps[0][idx * 10..idx * 10 + 2].copy_from_slice(&[0.5, -0.5]);
        let views: Vec<&[f32]> = cls
            .iter()
            .chain(obj.iter())
            .chain(bbox.iter())
            .chain(kps.iter())
            .map(|v| v.as_slice())
            .collect();
        let faces = decode(&views, 32, 32, 0.8);
        assert_eq!(faces.len(), 1);
        let f = &faces[0];
        assert!((f.score - 0.9).abs() < 1e-6);
        // cx = (2 + 0.5) * 8 = 20, cy = (1 + 0.25) * 8 = 10, w = 8, h = 16.
        assert_eq!(f.bbox, [16., 2., 8., 16.]);
        assert_eq!(f.landmarks[0], [20., 4.]);
        assert_eq!(f.landmarks[1], [16., 8.]);
    }

    #[test]
    fn nms_keeps_the_best_of_overlapping_boxes() {
        let face = |x: f32, score: f32| Face {
            bbox: [x, 0., 100., 100.],
            landmarks: [[0.; 2]; 5],
            score,
        };
        let kept = nms(
            vec![
                face(0., 0.85),
                face(10., 0.95),
                face(300., 0.9),
                face(5., 0.81),
            ],
            0.8,
            0.3,
            5000,
        );
        let xs: Vec<f32> = kept.iter().map(|f| f.bbox[0]).collect();
        assert_eq!(xs, vec![10., 300.]);
        // Truncation to integers happens before comparing boxes.
        assert_eq!(overlap([0, 0, 10, 10], [0, 0, 10, 10]), 1.);
        assert_eq!(overlap([0, 0, 10, 10], [20, 0, 10, 10]), 0.);
    }
}
