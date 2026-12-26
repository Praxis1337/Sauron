//! A notification's picture: the sender's face in a chat app's (Discord
//! sends the person's avatar), a cover, a thumbnail. Apps send it as raw
//! pixels (`image-data`), as an image file, or (GTK apps) as an icon that
//! names a file or holds the file's bytes. Each is cut square and made
//! small as it arrives, so a large one costs little to keep.
use super::notify::{
    files::read_plain,
    wire::{GIcon, ImageData},
};
use std::{path::PathBuf, sync::Arc};

/// The side, in pixels, pictures are kept at: twice the largest they're
/// drawn, so they stay sharp.
const SIDE: u32 = 80;
/// The largest picture sent as pixels, either side: room for a whole
/// screenshot. It's made [`SIDE`] across as it arrives, so a large one only
/// costs memory for a moment.
const PIXELS_SIDE_MOST: u32 = 2048;
/// The largest image file read (or a GTK icon's bytes), either side. A
/// file holds its pixels compressed (and at most [`FILE_MOST`]), so it may
/// be larger than pixels sent whole; decoding it is capped by memory.
const FILE_SIDE_MOST: u32 = 4096;
/// The largest image file read.
pub(super) const FILE_MOST: u64 = 8 << 20;
/// The most bytes a picture sent as pixels may hold: the largest read, at
/// 4 bytes a pixel (16 MiB).
pub(super) const PIXELS_MOST: usize = PIXELS_SIDE_MOST as usize * PIXELS_SIDE_MOST as usize * 4;
/// How much memory decoding a picture file may take: the largest read, at
/// 8 bits a sample, is 64 MiB. A file that would take more (a 16-bit one
/// that large) is left out, never half read.
const DECODE_MOST: u64 = FILE_SIDE_MOST as u64 * FILE_SIDE_MOST as u64 * 4;

/// Whether a picture `w × h` sent as pixels is small enough to be read.
pub(super) fn fits(w: i32, h: i32) -> bool {
    let most = PIXELS_SIDE_MOST as i32;
    (1..=most).contains(&w) && (1..=most).contains(&h)
}

/// A square picture, `side` by `side`, premultiplied RGBA (as tiny-skia
/// draws).
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub side: u32,
    pub rgba: Vec<u8>,
    /// The colours of its light, the most telling first; none when it has
    /// next to no colour.
    pub tones: Option<[[u8; 3]; 3]>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({0}x{0})", self.side)
    }
}

/// An `image-data` hint: width, height, bytes per row, whether it has
/// alpha, bits per sample, channels, then the pixels. Any app on the bus
/// can send one, so every size is checked and every sum is checked for
/// overflow: a bad one is none, it never stops the thread reading it.
pub fn from_image_data(i: &ImageData) -> Option<Arc<Picture>> {
    let alpha = i.alpha;
    if !fits(i.width, i.height)
        || i.stride <= 0
        || i.bits != 8
        || i.channels != if alpha { 4 } else { 3 }
    {
        return None;
    }
    let w = usize::try_from(i.width).ok()?;
    let h = usize::try_from(i.height).ok()?;
    let stride = usize::try_from(i.stride).ok()?;
    let channels = usize::try_from(i.channels).ok()?;
    let row = w.checked_mul(channels)?;
    // The last row needn't be padded to the full stride.
    let need = stride.checked_mul(h - 1)?.checked_add(row)?;
    if stride < row || i.data.len() < need {
        return None;
    }
    let mut rgba = Vec::with_capacity(w.checked_mul(h)?.checked_mul(4)?);
    for y in 0..h {
        let start = y.checked_mul(stride)?;
        let pixels = i.data.get(start..start.checked_add(row)?)?;
        for p in pixels.chunks_exact(channels) {
            rgba.extend_from_slice(&[p[0], p[1], p[2], if alpha { p[3] } else { 255 }]);
        }
    }
    let image = image::RgbaImage::from_raw(w as u32, h as u32, rgba)?;
    Some(Arc::new(square(image)))
}

/// An image file's bytes (PNG, JPEG or WebP). Its size is read first: a
/// small file can say it's huge, and one too large isn't decoded at all.
/// One within it is decoded with its memory capped, then made small.
pub fn from_bytes(data: &[u8]) -> Option<Arc<Picture>> {
    let image = decode(data).ok()?;
    Some(Arc::new(square(image.into_rgba8())))
}

/// An image file's bytes, decoded within [`FILE_SIDE_MOST`] and
/// [`DECODE_MOST`]: the size its header says is checked before anything
/// is allocated for its pixels.
fn decode(data: &[u8]) -> image::ImageResult<image::DynamicImage> {
    let reader = || image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format();
    // Its header alone first: a small file can say it's huge.
    let (w, h) = reader()?.into_dimensions()?;
    if w > FILE_SIDE_MOST || h > FILE_SIDE_MOST {
        return Err(image::ImageError::Limits(
            image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
        ));
    }
    let mut decoder = reader()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(FILE_SIDE_MOST);
    limits.max_image_height = Some(FILE_SIDE_MOST);
    limits.max_alloc = Some(DECODE_MOST);
    decoder.limits(limits);
    decoder.decode()
}

/// A local path or `file://` URI, as apps name their image: None for an
/// icon's name ("dialog-information").
fn path_of(s: &str) -> Option<PathBuf> {
    let path = match s.strip_prefix("file://") {
        Some(rest) => unescape(rest)?,
        None => s.to_owned(),
    };
    path.starts_with('/').then(|| PathBuf::from(path))
}

/// A URI's `%XX` escapes, undone.
fn unescape(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        if c == b'%' {
            let hex = [b.next()?, b.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).ok()
}

/// An image file, as a path or `file://` URI. Only a plain file is read:
/// any app may name a FIFO or a device here.
pub fn from_file(s: &str) -> Option<Arc<Picture>> {
    let data = read_plain(&path_of(s)?, FILE_MOST)?;
    from_bytes(&data)
}

/// A GTK app's icon: a file's (its URI or path) or its bytes.
pub fn from_gicon(icon: &GIcon) -> Option<Arc<Picture>> {
    match icon {
        GIcon::File(uri) => from_file(uri),
        GIcon::Bytes(data) if data.len() as u64 <= FILE_MOST => from_bytes(data),
        GIcon::Bytes(_) => None,
    }
}

/// Cut to its middle square, made at most [`SIDE`] across, and
/// premultiplied.
fn square(image: image::RgbaImage) -> Picture {
    let (w, h) = image.dimensions();
    let s = w.min(h);
    // Made small straight from the middle square: a large picture isn't
    // copied whole once more first.
    let cropped = image::imageops::crop_imm(&image, (w - s) / 2, (h - s) / 2, s, s);
    let side = s.min(SIDE);
    let small = if side == s {
        cropped.to_image()
    } else {
        image::imageops::resize(&*cropped, side, side, image::imageops::FilterType::Triangle)
    };
    let mut rgba = small.into_raw();
    let tones = light_of(&rgba);
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    Picture { side, rgba, tones }
}

/// The colours of a picture's light, from its solid pixels.
fn light_of(rgba: &[u8]) -> Option<[[u8; 3]; 3]> {
    let pixels = rgba.as_chunks::<4>().0.iter();
    let solid: Vec<[u8; 3]> = pixels
        .filter(|p| p[3] > 128)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    let colourful = |p: &&[u8; 3]| p.iter().max().unwrap() - p.iter().min().unwrap() > 40;
    if solid.iter().filter(colourful).count() * 12 < solid.len().max(12) {
        return None;
    }
    super::covers::tones(solid.into_iter())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_data(w: i32, h: i32, stride: i32, alpha: bool, data: Vec<u8>) -> ImageData {
        image_data_in(w, h, stride, alpha, if alpha { 4 } else { 3 }, data)
    }

    fn image_data_in(
        w: i32,
        h: i32,
        stride: i32,
        alpha: bool,
        channels: i32,
        data: Vec<u8>,
    ) -> ImageData {
        ImageData {
            width: w,
            height: h,
            stride,
            alpha,
            bits: 8,
            channels,
            data,
        }
    }

    #[test]
    fn a_chat_app_s_picture_arrives_as_pixels() {
        // 3 by 2, no alpha, rows padded to 12 bytes: the middle square is
        // kept (leaning left when it can't be exactly in the middle).
        let mut data = Vec::new();
        for y in 0..2u8 {
            for x in 0..3u8 {
                data.extend_from_slice(&[x * 100, y * 100, 7]);
            }
            data.extend_from_slice(&[0, 0, 0]);
        }
        let p = from_image_data(&image_data(3, 2, 12, false, data.clone())).unwrap();
        assert_eq!(p.side, 2);
        assert_eq!(&p.rgba[..4], &[0, 0, 7, 255]);
        assert_eq!(&p.rgba[4..8], &[100, 0, 7, 255]);
        // Alpha is premultiplied.
        let half = from_image_data(&image_data(1, 1, 4, true, vec![200, 100, 0, 128])).unwrap();
        assert_eq!(half.rgba, vec![100, 50, 0, 128]);
        // A large one is made small.
        let big =
            from_image_data(&image_data(256, 256, 1024, true, vec![255; 256 * 1024])).unwrap();
        assert_eq!(big.side, SIDE);
        assert_eq!(big.rgba.len(), (SIDE * SIDE * 4) as usize);
        // Too few bytes, a row narrower than its pixels, the wrong channels,
        // or too large: none.
        assert_eq!(
            from_image_data(&image_data(3, 2, 12, false, data[..20].to_vec())),
            None
        );
        assert_eq!(
            from_image_data(&image_data(3, 2, 8, false, data.clone())),
            None
        );
        assert_eq!(
            from_image_data(&image_data_in(3, 2, 12, true, 3, data)),
            None
        );
        assert_eq!(
            from_image_data(&image_data(4096, 1, 0, false, vec![])),
            None
        );
    }

    #[test]
    fn a_malformed_picture_is_none_and_never_a_crash() {
        // A negative row stride once wrapped the length check and panicked
        // the notifications thread.
        for stride in [-1, 0, i32::MIN] {
            assert_eq!(
                from_image_data(&image_data(1, 2, stride, false, vec![0; 64])),
                None,
                "stride {stride}"
            );
        }
        // Sizes whose products overflow, or rows past the bytes sent.
        assert_eq!(
            from_image_data(&image_data(2048, 2048, i32::MAX, true, vec![0; 64])),
            None
        );
        assert_eq!(
            from_image_data(&image_data(-3, 2, 12, false, vec![0; 64])),
            None
        );
        assert_eq!(
            from_image_data(&image_data(2, 2, 6, false, vec![0; 11])),
            None
        );
        // The last row needn't be padded.
        assert!(from_image_data(&image_data(2, 2, 8, false, vec![9; 14])).is_some());
        // A GTK icon's bytes past the file limit aren't read.
        let big = GIcon::Bytes(vec![0; FILE_MOST as usize + 1]);
        assert_eq!(from_gicon(&big), None);
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// The standard CRC-32 a PNG chunk ends with.
    fn crc32(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    /// A PNG of 1 pixel whose header says it's `w × h`.
    fn png_saying(w: u32, h: u32) -> Vec<u8> {
        let mut bomb = png(1, 1);
        bomb[16..20].copy_from_slice(&w.to_be_bytes());
        bomb[20..24].copy_from_slice(&h.to_be_bytes());
        let crc = crc32(&bomb[12..29]);
        bomb[29..33].copy_from_slice(&crc.to_be_bytes());
        bomb
    }

    #[test]
    fn a_picture_too_large_is_never_decoded() {
        // The largest file read, either side, and one pixel more.
        assert_eq!(from_bytes(&png(FILE_SIDE_MOST, 1)).unwrap().side, 1);
        assert_eq!(from_bytes(&png(1, FILE_SIDE_MOST + 1)), None);
        assert!(fits(2048, 2048) && !fits(2049, 1) && !fits(0, 1));
        // A file of a few bytes that says it's 30000 px square (decoded, it
        // would take 3.6 GB): turned down from its header alone, before
        // anything is allocated for it.
        let bomb = png_saying(30000, 30000);
        let reader = image::ImageReader::new(std::io::Cursor::new(&bomb))
            .with_guessed_format()
            .unwrap();
        assert_eq!(reader.into_dimensions().unwrap(), (30000, 30000));
        assert!(matches!(decode(&bomb), Err(image::ImageError::Limits(_))));
        assert_eq!(from_bytes(&bomb), None);
        // Within the sides, but more than the decoding may take (a 16-bit
        // RGBA one 4096 square needs 128 MiB): refused by the memory cap,
        // from its header, before its pixels are read.
        let mut deep = image::ImageBuffer::<image::Rgba<u16>, _>::new(1, 1);
        deep.put_pixel(0, 0, image::Rgba([1, 2, 3, 4]));
        let mut file = std::io::Cursor::new(Vec::new());
        deep.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let mut deep = file.into_inner();
        deep[16..24].copy_from_slice(&[0, 0, 0x10, 0, 0, 0, 0x10, 0]);
        let crc = crc32(&deep[12..29]);
        deep[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(matches!(decode(&deep), Err(image::ImageError::Limits(_))));
        assert_eq!(from_bytes(&deep), None);
        // Pixels sent wider than the largest read: none.
        let wide = image_data(PIXELS_SIDE_MOST as i32 + 1, 1, 8200, true, vec![0; 8200]);
        assert_eq!(from_image_data(&wide), None);
    }

    #[test]
    fn a_large_picture_is_made_small_not_left_out() {
        // A screenshot tool's 1920x1080 PNG, as a file or a GTK icon's bytes.
        let shot = png(1920, 1080);
        assert_eq!(from_bytes(&shot).map(|p| p.side), Some(SIDE));
        assert_eq!(from_gicon(&GIcon::Bytes(shot)).map(|p| p.side), Some(SIDE));
        // A chat app's 1200x800 picture sent as pixels.
        let (w, h) = (1200, 800);
        let pixels = image_data(w, h, w * 3, false, vec![90; (w * h * 3) as usize]);
        assert_eq!(from_image_data(&pixels).map(|p| p.side), Some(SIDE));
        // Pixels as large as were ever read: still shown.
        let side = 2048;
        let largest = image_data(
            side,
            side,
            side * 4,
            true,
            vec![1; (side * side * 4) as usize],
        );
        assert_eq!(from_image_data(&largest).map(|p| p.side), Some(SIDE));
    }

    #[test]
    fn a_picture_looks_as_it_always_has() {
        // A gradient with a see-through corner, 300 by 200: its middle
        // square, made 80 px across with the same filter as ever.
        let image = image::RgbaImage::from_fn(300, 200, |x, y| {
            let a = if x < 120 && y < 60 { 100 } else { 255 };
            image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, a])
        });
        let mut file = std::io::Cursor::new(Vec::new());
        image.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let read = from_bytes(file.get_ref()).unwrap();
        assert_eq!(*read, square(image.clone()));
        let cropped = image::imageops::crop_imm(&image, 50, 0, 200, 200).to_image();
        let small =
            image::imageops::resize(&cropped, 80, 80, image::imageops::FilterType::Triangle);
        assert_eq!(read.side, 80);
        // Premultiplied: an opaque pixel is as it was.
        let at = (79 * 80 + 79) * 4;
        assert_eq!(&read.rgba[at..at + 4], &small.get_pixel(79, 79).0[..]);
    }

    #[test]
    fn a_picture_named_by_its_file_or_sent_as_bytes() {
        let dir = std::env::temp_dir().join(format!("sauron-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a face.png");
        std::fs::write(&file, png(4, 6)).unwrap();
        let p = from_file(file.to_str().unwrap()).unwrap();
        assert_eq!((p.side, &p.rgba[..4]), (4, &[10, 20, 30, 255][..]));
        let uri = format!("file://{}", file.to_str().unwrap().replace(' ', "%20"));
        assert_eq!(from_file(&uri), Some(p.clone()));
        // An icon's name, a folder, a missing file or one that isn't an
        // image: none.
        assert_eq!(path_of("dialog-information"), None);
        assert_eq!(from_file(dir.to_str().unwrap()), None);
        assert_eq!(from_file("/nonexistent/sauron.png"), None);
        std::fs::write(&file, b"not an image").unwrap();
        assert_eq!(from_file(file.to_str().unwrap()), None);

        // A GTK app's icon: its bytes, or its file.
        let sent = from_gicon(&GIcon::Bytes(png(2, 2))).unwrap();
        assert_eq!(sent.side, 2);
        std::fs::write(&file, png(3, 3)).unwrap();
        assert_eq!(from_gicon(&GIcon::File(uri)).unwrap().side, 3);
        // A link to a picture, as many icons are (hicolor's, Flatpak's
        // exports): read like the picture itself.
        let link = dir.join("icon-link.png");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(from_file(link.to_str().unwrap()).unwrap().side, 3);
        // A FIFO or a device named as the picture: none, at once. Read on
        // a thread of its own: were it to wait, the test fails instead of
        // hanging.
        let fifo = dir.join("face.png");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let named = fifo.to_str().unwrap().to_owned();
        std::thread::spawn(move || {
            let _ = tx.send((from_file(&named), from_file("/dev/zero")));
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5))
                .expect("never waits"),
            (None, None)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
