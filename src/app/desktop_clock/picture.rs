//! A notification's picture: the sender's face in a chat app's (Discord
//! sends the person's avatar), a cover, a thumbnail. Apps send it as raw
//! pixels (`image-data`), as an image file, or (GTK apps) as an icon that
//! names a file or holds the file's bytes. Each is cut square and made
//! small as it arrives, so a large one costs little to keep.
use std::{path::PathBuf, sync::Arc};
use zbus::zvariant::Value;

/// The side, in pixels, pictures are kept at: twice the largest they're
/// drawn, so they stay sharp.
pub const SIDE: u32 = 80;
/// The largest picture read, either side, in pixels.
const SIDE_MOST: i32 = 2048;
/// The largest image file read.
const FILE_MOST: u64 = 8 << 20;

/// A square picture, `side` by `side`, premultiplied RGBA (as tiny-skia
/// draws).
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub side: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({0}x{0})", self.side)
    }
}

/// Through a variant's wrapping (`v`).
fn inner<'a, 'b>(v: &'a Value<'b>) -> &'a Value<'b> {
    match v {
        Value::Value(v) => inner(v),
        v => v,
    }
}

fn bytes(v: &Value) -> Option<Vec<u8>> {
    let Value::Array(a) = inner(v) else {
        return None;
    };
    a.inner()
        .iter()
        .map(|b| match b {
            Value::U8(b) => Some(*b),
            _ => None,
        })
        .collect()
}

/// An `image-data` hint, `(iiibiiay)`: width, height, bytes per row,
/// whether it has alpha, bits per sample, channels, then the pixels.
pub fn from_image_data(v: &Value) -> Option<Arc<Picture>> {
    let Value::Structure(s) = inner(v) else {
        return None;
    };
    let f = s.fields();
    if f.len() != 7 {
        return None;
    }
    let int = |i: usize| match inner(&f[i]) {
        Value::I32(n) => Some(*n),
        _ => None,
    };
    let (w, h, stride, bits, channels) = (int(0)?, int(1)?, int(2)?, int(4)?, int(5)?);
    let alpha = matches!(inner(&f[3]), Value::Bool(true));
    if !(1..=SIDE_MOST).contains(&w)
        || !(1..=SIDE_MOST).contains(&h)
        || bits != 8
        || channels != if alpha { 4 } else { 3 }
    {
        return None;
    }
    let (w, h, stride, channels) = (w as usize, h as usize, stride as usize, channels as usize);
    let data = bytes(&f[6])?;
    if stride < w * channels || data.len() < stride * (h - 1) + w * channels {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &data[y * stride..y * stride + w * channels];
        for p in row.chunks_exact(channels) {
            rgba.extend_from_slice(&[p[0], p[1], p[2], if alpha { p[3] } else { 255 }]);
        }
    }
    let image = image::RgbaImage::from_raw(w as u32, h as u32, rgba)?;
    Some(Arc::new(square(image)))
}

/// An image file's bytes (PNG, JPEG or WebP).
pub fn from_bytes(data: &[u8]) -> Option<Arc<Picture>> {
    let image = image::load_from_memory(data).ok()?;
    if image.width() > SIDE_MOST as u32 * 2 || image.height() > SIDE_MOST as u32 * 2 {
        return None;
    }
    Some(Arc::new(square(image.into_rgba8())))
}

/// A local path or `file://` URI, as apps name their image: None for an
/// icon's name ("dialog-information").
pub fn path_of(s: &str) -> Option<PathBuf> {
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

/// An image file, as a path or `file://` URI.
pub fn from_file(s: &str) -> Option<Arc<Picture>> {
    let path = path_of(s)?;
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, FILE_MOST + 1), &mut data).ok()?;
    if data.len() as u64 > FILE_MOST {
        return None;
    }
    from_bytes(&data)
}

/// A GTK app's icon, a serialized `GIcon` `(sv)`: a file's (its URI or
/// path) or its bytes. A themed icon's name gives none.
pub fn from_gicon(v: &Value) -> Option<Arc<Picture>> {
    let Value::Structure(s) = inner(v) else {
        return None;
    };
    let [kind, value] = s.fields() else {
        return None;
    };
    let Value::Str(kind) = inner(kind) else {
        return None;
    };
    match kind.as_str() {
        "file" => match inner(value) {
            Value::Str(uri) => from_file(uri.as_str()),
            _ => None,
        },
        "bytes" => from_bytes(&bytes(value)?),
        _ => None,
    }
}

/// Cut to its middle square, made at most [`SIDE`] across, and
/// premultiplied.
fn square(image: image::RgbaImage) -> Picture {
    let (w, h) = image.dimensions();
    let s = w.min(h);
    let cropped = image::imageops::crop_imm(&image, (w - s) / 2, (h - s) / 2, s, s).to_image();
    let side = s.min(SIDE);
    let small = if side == s {
        cropped
    } else {
        image::imageops::resize(&cropped, side, side, image::imageops::FilterType::Triangle)
    };
    let mut rgba = small.into_raw();
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    Picture { side, rgba }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, StructureBuilder};

    fn image_data(w: i32, h: i32, stride: i32, alpha: bool, data: Vec<u8>) -> Value<'static> {
        image_data_in(w, h, stride, alpha, if alpha { 4 } else { 3 }, data)
    }

    fn image_data_in(
        w: i32,
        h: i32,
        stride: i32,
        alpha: bool,
        channels: i32,
        data: Vec<u8>,
    ) -> Value<'static> {
        Value::Structure(
            StructureBuilder::new()
                .add_field(w)
                .add_field(h)
                .add_field(stride)
                .add_field(alpha)
                .add_field(8i32)
                .add_field(channels)
                .add_field(data)
                .build(),
        )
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
        // Wrapped in a variant, as hints are.
        let wrapped = Value::Value(Box::new(image_data(3, 2, 12, false, data.clone())));
        assert_eq!(from_image_data(&wrapped), Some(p));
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
        assert_eq!(from_image_data(&Value::from("nope")), None);
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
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
        let gicon = |kind: &str, v: Value<'static>| {
            Value::Structure(
                StructureBuilder::new()
                    .add_field(kind.to_owned())
                    .append_field(Value::Value(Box::new(v)))
                    .build(),
            )
        };
        let sent = from_gicon(&gicon("bytes", Value::from(png(2, 2)))).unwrap();
        assert_eq!(sent.side, 2);
        std::fs::write(&file, png(3, 3)).unwrap();
        assert_eq!(
            from_gicon(&gicon("file", Value::from(uri))).unwrap().side,
            3
        );
        let mut names = Array::new("s".try_into().unwrap());
        names.append(Value::from("mail-unread")).unwrap();
        assert_eq!(from_gicon(&gicon("themed", Value::Array(names))), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
