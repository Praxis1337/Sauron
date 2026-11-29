//! Contrast Limited Adaptive Histogram Equalization, ported from OpenCV's
//! `CLAHE_Impl::apply` for 8-bit images so results match `cv2.createCLAHE`
//! (clip limit 2.0, 8x8 tiles in Sauron) bit for bit.
use super::{round_even, Gray};

const BINS: usize = 256;

/// `BORDER_REFLECT_101`: mirror without repeating the edge pixel.
fn reflect101(i: usize, n: usize) -> usize {
    if i < n {
        i
    } else {
        2 * (n - 1) - i
    }
}

pub fn apply(src: &Gray, clip_limit: f32, tiles_x: usize, tiles_y: usize) -> Gray {
    let (w, h) = (src.width, src.height);
    // OpenCV pads right and bottom up to whole tiles only when either side
    // does not divide evenly, and then pads *both* (a full tile if it did divide).
    let (ext_w, ext_h) = if w % tiles_x == 0 && h % tiles_y == 0 {
        (w, h)
    } else {
        (w + tiles_x - w % tiles_x, h + tiles_y - h % tiles_y)
    };
    let (tile_w, tile_h) = (ext_w / tiles_x, ext_h / tiles_y);
    let tile_total = tile_w * tile_h;
    let lut_scale = (BINS - 1) as f32 / tile_total as f32;
    let clip = if clip_limit > 0. {
        ((clip_limit * tile_total as f32 / BINS as f32) as usize).max(1)
    } else {
        0
    };

    // One lookup table per tile.
    let mut luts = vec![0u8; tiles_x * tiles_y * BINS];
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let mut hist = [0usize; BINS];
            for y in ty * tile_h..(ty + 1) * tile_h {
                let sy = reflect101(y, h);
                for x in tx * tile_w..(tx + 1) * tile_w {
                    hist[src.at(reflect101(x, w), sy) as usize] += 1;
                }
            }
            if clip > 0 {
                let mut clipped = 0;
                for bin in hist.iter_mut() {
                    if *bin > clip {
                        clipped += *bin - clip;
                        *bin = clip;
                    }
                }
                let batch = clipped / BINS;
                let mut residual = clipped - batch * BINS;
                for bin in hist.iter_mut() {
                    *bin += batch;
                }
                if let Some(step) = BINS.checked_div(residual) {
                    let step = step.max(1);
                    let mut i = 0;
                    while i < BINS && residual > 0 {
                        hist[i] += 1;
                        i += step;
                        residual -= 1;
                    }
                }
            }
            let lut = &mut luts[(ty * tiles_x + tx) * BINS..][..BINS];
            let mut sum = 0usize;
            for (i, bin) in hist.iter().enumerate() {
                sum += bin;
                lut[i] = round_even(sum as f32 * lut_scale).clamp(0, 255) as u8;
            }
        }
    }

    // Bilinear blend of the four surrounding tiles' tables, as in
    // `CLAHE_Interpolation_Body` (single precision throughout).
    let inv_tw = 1. / tile_w as f32;
    let inv_th = 1. / tile_h as f32;
    let columns: Vec<(usize, usize, f32, f32)> = (0..w)
        .map(|x| {
            let txf = x as f32 * inv_tw - 0.5;
            let tx1 = txf.floor();
            let xa = txf - tx1;
            let tx1 = tx1 as isize;
            let left = tx1.max(0) as usize;
            let right = ((tx1 + 1) as usize).min(tiles_x - 1);
            (left, right, xa, 1. - xa)
        })
        .collect();
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let tyf = y as f32 * inv_th - 0.5;
        let ty1 = tyf.floor();
        let ya = tyf - ty1;
        let ya1 = 1. - ya;
        let ty1 = ty1 as isize;
        let top = ty1.max(0) as usize;
        let bottom = ((ty1 + 1) as usize).min(tiles_y - 1);
        for (x, &(left, right, xa, xa1)) in columns.iter().enumerate() {
            let v = src.at(x, y) as usize;
            let lut = |tx: usize, ty: usize| luts[(ty * tiles_x + tx) * BINS + v] as f32;
            let res = (lut(left, top) * xa1 + lut(right, top) * xa) * ya1
                + (lut(left, bottom) * xa1 + lut(right, bottom) * xa) * ya;
            out[y * w + x] = round_even(res).clamp(0, 255) as u8;
        }
    }
    Gray::new(w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflects_without_repeating_the_edge() {
        assert_eq!(reflect101(4, 5), 4);
        assert_eq!(reflect101(5, 5), 3);
        assert_eq!(reflect101(6, 5), 2);
    }

    #[test]
    fn matches_opencv_reference_output() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/face");
        for size in ["64x48", "37x29"] {
            let input = Gray::read_pgm(&dir.join(format!("clahe-in-{size}.pgm"))).unwrap();
            let expected = Gray::read_pgm(&dir.join(format!("clahe-opencv-{size}.pgm"))).unwrap();
            assert_eq!(apply(&input, 2.0, 8, 8), expected, "{size}");
        }
    }

    #[test]
    fn flat_image_maps_every_pixel_alike() {
        let flat = Gray::new(64, 32, vec![100; 64 * 32]);
        let out = apply(&flat, 2.0, 8, 8);
        assert!(out.data.iter().all(|&v| v == out.data[0]));
    }
}
