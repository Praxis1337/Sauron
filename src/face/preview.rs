//! The small round mirror shown inside the enrollment ring: a crop that
//! follows the face, flipped like a mirror. From the colour webcam when
//! there is one (following the face the infrared camera finds), else from
//! the infrared picture, brightened. Pictures only ever live in memory, for
//! display.
use super::{camera::Rgb, yunet::Face, Gray};
use zeroize::Zeroizing;

/// Width and height of a preview, in pixels.
pub const SIZE: usize = 160;

/// One round preview, RGBA (straight alpha), `SIZE` by `SIZE`.
#[derive(Clone, PartialEq, Eq)]
pub struct Preview {
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// A picture of a face: wiped from memory when dropped.
impl Drop for Preview {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.rgba);
    }
}

/// The pixels, so the picture itself can back an image handle (no copy
/// that its drop wouldn't wipe).
impl AsRef<[u8]> for Preview {
    fn as_ref(&self) -> &[u8] {
        &self.rgba
    }
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Preview({0}x{0})", self.size)
    }
}

/// Keeps the crop steady from one picture to the next.
#[derive(Default)]
pub struct Framer {
    /// Centre x, centre y and side of the last crop.
    crop: Option<[f32; 3]>,
}

/// Where a face is, as fractions of the picture's width and height:
/// centre x, centre y, and size (the larger side) as a fraction of the
/// height. The same in both cameras, near enough: they sit side by side.
pub fn place(face: &Face, frame: &Gray) -> [f32; 3] {
    let [x, y, w, h] = face.bbox;
    let (fw, fh) = (frame.width as f32, frame.height as f32);
    [(x + w / 2.) / fw, (y + h / 2.) / fh, w.max(h) / fh]
}

impl Framer {
    /// A round mirror of an infrared picture, brightened.
    pub fn shot(&mut self, frame: &Gray, face: Option<&Face>) -> Preview {
        let target = face.map(|f| place(f, frame));
        let (w, h) = (frame.width, frame.height);
        let sample = |sx: f32, sy: f32| {
            let v = bilinear(w, h, sx, sy, |x, y| frame.at(x, y) as f32);
            [v, v, v]
        };
        self.render(w, h, target, sample, true)
    }

    /// A round mirror of a colour picture, around `face` (see [`place`]).
    pub fn shot_color(&mut self, image: &Rgb, face: Option<[f32; 3]>) -> Preview {
        let (w, h) = (image.width, image.height);
        let sample = |sx: f32, sy: f32| {
            [0, 1, 2].map(|c| bilinear(w, h, sx, sy, |x, y| image.data[(y * w + x) * 3 + c] as f32))
        };
        self.render(w, h, face, sample, false)
    }

    fn render(
        &mut self,
        width: usize,
        height: usize,
        face: Option<[f32; 3]>,
        sample: impl Fn(f32, f32) -> [f32; 3],
        stretch: bool,
    ) -> Preview {
        // An empty picture has nothing to show: a blank, see-through mirror.
        if width == 0 || height == 0 {
            return Preview {
                size: SIZE as u32,
                rgba: vec![0; SIZE * SIZE * 4],
            };
        }
        let (fw, fh) = (width as f32, height as f32);
        let largest = fw.min(fh);
        // At least 32 pixels around the face, unless the whole picture is
        // smaller than that (`clamp` panics when its floor tops its ceiling).
        let smallest = largest.min(32.);
        let target = match (face, self.crop) {
            (Some([cx, cy, size]), _) => {
                [cx * fw, cy * fh, (size * fh * 2.).clamp(smallest, largest)]
            }
            (None, Some(crop)) => crop,
            (None, None) => [fw / 2., fh / 2., largest],
        };
        let crop = match self.crop {
            Some(old) => [0, 1, 2].map(|i| old[i] + (target[i] - old[i]) * 0.35),
            None => target,
        };
        let side = crop[2].min(largest);
        let cx = crop[0].clamp(side / 2., fw - side / 2.);
        let cy = crop[1].clamp(side / 2., fh - side / 2.);
        self.crop = Some([cx, cy, side]);

        let step = side / SIZE as f32;
        let (left, top) = (cx + side / 2., cy - side / 2.);
        // Mirrored: the preview's left comes from the picture's right.
        // The working buffers are a face too, so they are wiped like the
        // preview itself when they go.
        let pixels: Zeroizing<Vec<[f32; 3]>> = Zeroizing::new(
            (0..SIZE * SIZE)
                .map(|i| {
                    let (ox, oy) = ((i % SIZE) as f32 + 0.5, (i / SIZE) as f32 + 0.5);
                    sample(left - ox * step, top + oy * step)
                })
                .collect(),
        );
        let (low, high) = if stretch {
            let mut sorted: Zeroizing<Vec<f32>> =
                Zeroizing::new(pixels.iter().map(|p| p[0]).collect());
            sorted.sort_unstable_by(f32::total_cmp);
            let low = sorted[sorted.len() * 2 / 100];
            (low, sorted[sorted.len() * 98 / 100].max(low + 24.))
        } else {
            (0., 255.)
        };
        let radius = SIZE as f32 / 2.;
        let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
        for (i, p) in pixels.iter().enumerate() {
            let (ox, oy) = ((i % SIZE) as f32 + 0.5, (i / SIZE) as f32 + 0.5);
            let edge = (radius - (ox - radius).hypot(oy - radius) + 0.5).clamp(0., 1.);
            for v in p {
                let v = if stretch {
                    16. + (v - low) / (high - low) * 219.
                } else {
                    *v
                };
                rgba.push(v.round().clamp(0., 255.) as u8);
            }
            rgba.push((edge * 255.) as u8);
        }
        Preview {
            size: SIZE as u32,
            rgba,
        }
    }
}

/// Bilinear sample of a `width` x `height` picture read through `at`.
fn bilinear(
    width: usize,
    height: usize,
    sx: f32,
    sy: f32,
    at: impl Fn(usize, usize) -> f32,
) -> f32 {
    let sx = sx.clamp(0., width as f32 - 1.);
    let sy = sy.clamp(0., height as f32 - 1.);
    let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
    let (ax, ay) = (sx - x0 as f32, sy - y0 as f32);
    let top = at(x0, y0) * (1. - ax) + at(x1, y0) * ax;
    let bottom = at(x0, y1) * (1. - ax) + at(x1, y1) * ax;
    top * (1. - ay) + bottom * ay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_round_mirrored_and_follow_the_face() {
        // Left half dark, right half bright.
        let (w, h) = (320, 240);
        let data = (0..w * h)
            .map(|i| if i % w < w / 2 { 20 } else { 200 })
            .collect();
        let frame = Gray::new(w, h, data);
        let mut framer = Framer::default();
        let shot = framer.shot(&frame, None);
        assert_eq!(shot.rgba.len(), SIZE * SIZE * 4);
        let px = |x: usize, y: usize| &shot.rgba[(y * SIZE + x) * 4..(y * SIZE + x) * 4 + 4];
        // Corners are outside the circle; the middle row is opaque.
        assert_eq!(px(0, 0)[3], 0);
        assert_eq!(px(20, SIZE / 2)[3], 255);
        // Mirrored: the bright right half shows on the left.
        assert!(px(20, SIZE / 2)[0] > px(SIZE - 20, SIZE / 2)[0]);
        // A face pulls the crop toward it, smoothly.
        let face = Face {
            bbox: [250., 100., 40., 50.],
            landmarks: [[0.; 2]; 5],
            score: 0.9,
        };
        framer.shot(&frame, Some(&face));
        let [cx, _, side] = framer.crop.unwrap();
        assert!(cx > 160. && cx < 270., "{cx}");
        assert!(side < 240.);
    }

    #[test]
    fn tiny_or_empty_pictures_still_make_a_preview() {
        let face = Face {
            bbox: [2., 2., 10., 10.],
            landmarks: [[0.; 2]; 5],
            score: 0.9,
        };
        // Smaller than the 32-pixel least crop on its short side.
        for (w, h) in [(24, 16), (40, 20), (1, 1)] {
            let frame = Gray::new(w, h, vec![100; w * h]);
            let shot = Framer::default().shot(&frame, Some(&face));
            assert_eq!(shot.rgba.len(), SIZE * SIZE * 4, "{w}x{h}");
        }
        let image = Rgb {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        let shot = Framer::default().shot_color(&image, Some([0.5, 0.5, 0.3]));
        assert!(shot.rgba.iter().all(|&b| b == 0));
    }

    #[test]
    fn colour_previews_keep_their_colours_and_follow_the_infrared_face() {
        // A red left half and a blue right half.
        let (w, h) = (320, 180);
        let data = (0..w * h)
            .flat_map(|i| {
                if i % w < w / 2 {
                    [200, 10, 10]
                } else {
                    [10, 10, 200]
                }
            })
            .collect();
        let image = Rgb {
            width: w,
            height: h,
            data,
        };
        let mut framer = Framer::default();
        let shot = framer.shot_color(&image, None);
        let px = |x: usize| &shot.rgba[(SIZE / 2 * SIZE + x) * 4..(SIZE / 2 * SIZE + x) * 4 + 4];
        // Mirrored: blue on the left, red on the right, colours untouched.
        assert_eq!(px(10), [10, 10, 200, 255]);
        assert_eq!(px(SIZE - 10), [200, 10, 10, 255]);
        // A face found at the infrared picture's right third pulls it there.
        framer.shot_color(&image, Some([0.75, 0.5, 0.3]));
        assert!(framer.crop.unwrap()[0] > w as f32 / 2.);
    }
}
