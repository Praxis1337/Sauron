//! Infrared camera capture through V4L2, without OpenCV.
//!
//! Matches what `cv2.VideoCapture(path, cv2.CAP_V4L2)` does for Sauron: ask
//! for 640x480 and accept the driver's nearest size (640x360 on common IR
//! cameras), stream through mmap buffers, and turn each frame into 8-bit grey.
use super::{round_even, Gray};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::{fs::OpenOptionsExt, io::AsRawFd},
    path::{Path, PathBuf},
    ptr,
};

const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*code)
}
pub const GREY: u32 = fourcc(b"GREY");
pub const Y10: u32 = fourcc(b"Y10 ");
pub const Y12: u32 = fourcc(b"Y12 ");
pub const Y16: u32 = fourcc(b"Y16 ");
pub const YUYV: u32 = fourcc(b"YUYV");

const CAPTURE: u32 = 1; // V4L2_BUF_TYPE_VIDEO_CAPTURE
const MMAP: u32 = 1; // V4L2_MEMORY_MMAP
const BUFFERS: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    private: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
struct Format {
    kind: u32,
    _align: u32,
    pix: PixFormat,
    _rest: [u8; 200 - 48],
}

#[repr(C)]
#[derive(Default)]
struct FmtDesc {
    index: u32,
    kind: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Default)]
struct RequestBuffers {
    count: u32,
    kind: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
struct Buffer {
    index: u32,
    kind: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    timestamp: libc::timeval,
    timecode: [u32; 4],
    sequence: u32,
    memory: u32,
    /// Union; for mmap buffers its low 32 bits are the offset.
    m: u64,
    length: u32,
    reserved2: u32,
    request_fd: u32,
    _pad: u32,
}

// The kernel ABI on 64-bit Linux; a mismatch would corrupt ioctl arguments.
const _: () = assert!(std::mem::size_of::<Format>() == 208);
const _: () = assert!(std::mem::size_of::<FmtDesc>() == 64);
const _: () = assert!(std::mem::size_of::<RequestBuffers>() == 20);
const _: () = assert!(std::mem::size_of::<Buffer>() == 88);

impl Buffer {
    fn new(index: u32) -> Self {
        // SAFETY: plain-old-data kernel struct; all-zero is a valid value.
        let mut b: Buffer = unsafe { std::mem::zeroed() };
        b.index = index;
        b.kind = CAPTURE;
        b.memory = MMAP;
        b
    }
}

const fn ioc(dir: u64, nr: u64, size: usize) -> u64 {
    (dir << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr
}
const READ: u64 = 2;
const WRITE: u64 = 1;
const ENUM_FMT: u64 = ioc(READ | WRITE, 2, 64);
const S_FMT: u64 = ioc(READ | WRITE, 5, 208);
const REQBUFS: u64 = ioc(READ | WRITE, 8, 20);
const QUERYBUF: u64 = ioc(READ | WRITE, 9, 88);
const QBUF: u64 = ioc(READ | WRITE, 15, 88);
const DQBUF: u64 = ioc(READ | WRITE, 17, 88);
const STREAMON: u64 = ioc(WRITE, 18, 4);
const STREAMOFF: u64 = ioc(WRITE, 19, 4);

fn ioctl<T>(fd: &File, request: u64, arg: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: `arg` is a live, correctly sized struct for `request`.
        let r = unsafe { libc::ioctl(fd.as_raw_fd(), request as _, arg as *mut T) };
        if r != -1 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Pixel formats a device offers, as FOURCC codes.
pub fn formats(device: &Path) -> io::Result<Vec<u32>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(device)?;
    let mut found = Vec::new();
    loop {
        let mut desc = FmtDesc {
            index: found.len() as u32,
            kind: CAPTURE,
            ..Default::default()
        };
        match ioctl(&file, ENUM_FMT, &mut desc) {
            Ok(()) => found.push(desc.pixelformat),
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => return Ok(found),
            Err(e) => return Err(e),
        }
    }
}

pub fn fourcc_name(code: u32) -> String {
    String::from_utf8_lossy(&code.to_le_bytes()).into_owned()
}

/// Monochrome capture devices, by their stable /dev/v4l/by-path name when one
/// exists. Same rule as the Python version: every format must be grey.
pub fn discover() -> Vec<PathBuf> {
    let stable: Vec<(PathBuf, PathBuf)> = fs::read_dir("/dev/v4l/by-path")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.path().canonicalize().ok()?, e.path())))
        .collect();
    let mut devices: Vec<PathBuf> = fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("video"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    devices.sort();
    devices
        .into_iter()
        .filter(|d| {
            formats(d)
                .is_ok_and(|f| !f.is_empty() && f.iter().all(|c| [GREY, Y10, Y12, Y16].contains(c)))
        })
        .map(|d| {
            stable
                .iter()
                .find(|(real, _)| *real == d)
                .map(|(_, link)| link.clone())
                .unwrap_or(d)
        })
        .collect()
}

/// The camera's name, USB id and firmware version, for the bug report.
pub fn describe(device: &Path) -> String {
    let real = device.canonicalize().unwrap_or_else(|_| device.into());
    let Some(node) = real.file_name() else {
        return "unknown camera".into();
    };
    let sys = Path::new("/sys/class/video4linux").join(node);
    let read = |path: PathBuf| {
        fs::read_to_string(path)
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "?".into())
    };
    // `device` is the USB interface; its parent is the camera itself.
    let usb = sys.join("device/..");
    format!(
        "{} ({}:{}, firmware {})",
        read(sys.join("name")),
        read(usb.join("idVendor")),
        read(usb.join("idProduct")),
        read(usb.join("bcdDevice"))
    )
}

/// Convert one raw frame to 8-bit grey the way OpenCV's V4L2 backend does:
/// GREY as is; 10, 12 and 16-bit little-endian samples scaled by 1/4, 1/16 and
/// 1/256 with OpenCV's rounding.
pub fn to_gray(
    format: u32,
    raw: &[u8],
    width: usize,
    height: usize,
    stride: usize,
) -> Option<Gray> {
    let bytes = if format == GREY { 1 } else { 2 };
    // A driver can report any geometry: refuse empty or overflowing frames
    // instead of panicking on the arithmetic.
    let row_bytes = width.checked_mul(bytes)?;
    let needed = stride
        .checked_mul(height.checked_sub(1)?)?
        .checked_add(row_bytes)?;
    if width == 0 || stride < row_bytes || raw.len() < needed {
        return None;
    }
    let scale = match format {
        GREY => 1.,
        Y10 => 1. / 4.,
        Y12 => 1. / 16.,
        Y16 => 1. / 256.,
        _ => return None,
    };
    let mut data = Vec::with_capacity(width * height);
    for y in 0..height {
        let row = &raw[y * stride..];
        for x in 0..width {
            data.push(if format == GREY {
                row[x]
            } else {
                let v = u16::from_le_bytes([row[2 * x], row[2 * x + 1]]) as f32;
                round_even(v * scale).clamp(0, 255) as u8
            });
        }
    }
    Some(Gray::new(width, height, data))
}

/// An 8-bit RGB picture, rows top to bottom, three bytes a pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// YUYV (two pixels in four bytes: Y0 U Y1 V) to RGB, BT.601 limited range.
/// An odd width still takes a whole last pair, whose second pixel is unused.
pub fn yuyv_to_rgb(raw: &[u8], width: usize, height: usize, stride: usize) -> Option<Rgb> {
    let row_bytes = width.div_ceil(2).checked_mul(4)?;
    let needed = stride
        .checked_mul(height.checked_sub(1)?)?
        .checked_add(row_bytes)?;
    if width == 0 || stride < row_bytes || raw.len() < needed {
        return None;
    }
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let row = raw.get(y * stride..y * stride + row_bytes)?;
        for x in 0..width {
            let pair = row.get((x / 2) * 4..(x / 2) * 4 + 4)?;
            let luma = pair[if x % 2 == 0 { 0 } else { 2 }] as f32 - 16.;
            let (u, v) = (pair[1] as f32 - 128., pair[3] as f32 - 128.);
            let c = 1.164 * luma;
            for channel in [c + 1.596 * v, c - 0.392 * u - 0.813 * v, c + 2.017 * u] {
                data.push(channel.round().clamp(0., 255.) as u8);
            }
        }
    }
    Some(Rgb {
        width,
        height,
        data,
    })
}

/// A colour (YUYV) camera to show while enrolling: the one on the same USB
/// device as `infrared` if there is one (the laptop's own webcam), else the
/// first. By its stable /dev/v4l/by-path name when it has one.
pub fn discover_color(infrared: Option<&Path>) -> Option<PathBuf> {
    let port = |p: &Path| -> Option<String> {
        let name = p.file_name()?.to_str()?;
        let before = name.split("-video").next()?;
        Some(before.rsplit_once(':')?.0.to_string())
    };
    let stable: Vec<PathBuf> = fs::read_dir("/dev/v4l/by-path")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    let mut found: Vec<PathBuf> = (0..64)
        .map(|i| PathBuf::from(format!("/dev/video{i}")))
        .filter(|d| formats(d).is_ok_and(|f| f.contains(&YUYV)))
        .map(|d| {
            stable
                .iter()
                .find(|link| link.canonicalize().ok().as_ref() == Some(&d))
                .cloned()
                .unwrap_or(d)
        })
        .collect();
    let near = infrared.and_then(port);
    found.sort_by_key(|d| near.is_none() || port(d) != near);
    found.into_iter().next()
}

struct Mapped {
    ptr: *mut libc::c_void,
    len: usize,
}

pub struct Camera {
    file: File,
    buffers: Vec<Mapped>,
    pub width: usize,
    pub height: usize,
    pub format: u32,
    stride: usize,
}

impl Camera {
    /// The infrared camera, in its best grey format.
    pub fn open(device: &Path) -> io::Result<Self> {
        let offered = formats(device)?;
        let format = [GREY, Y16, Y12, Y10]
            .into_iter()
            .find(|f| offered.contains(f))
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "not a monochrome camera"))?;
        Self::open_as(device, format, 640, 480)
    }

    /// A colour camera in YUYV, about 640x360: only shown, never recognised.
    pub fn open_color(device: &Path) -> io::Result<Self> {
        if !formats(device)?.contains(&YUYV) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "not a YUYV camera",
            ));
        }
        Self::open_as(device, YUYV, 640, 360)
    }

    fn open_as(device: &Path, format: u32, width: u32, height: u32) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(device)?;
        // SAFETY: plain-old-data kernel struct.
        let mut fmt: Format = unsafe { std::mem::zeroed() };
        fmt.kind = CAPTURE;
        fmt.pix.width = width;
        fmt.pix.height = height;
        fmt.pix.pixelformat = format;
        ioctl(&file, S_FMT, &mut fmt)?;
        if fmt.pix.pixelformat != format {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "camera refused the requested format",
            ));
        }
        let (width, height) = (fmt.pix.width as usize, fmt.pix.height as usize);
        let bytes = if format == GREY { 1 } else { 2 };
        let stride = (fmt.pix.bytesperline as usize).max(width * bytes);

        let mut req = RequestBuffers {
            count: BUFFERS,
            kind: CAPTURE,
            memory: MMAP,
            ..Default::default()
        };
        ioctl(&file, REQBUFS, &mut req)?;
        let mut cam = Camera {
            file,
            buffers: Vec::new(),
            width,
            height,
            format,
            stride,
        };
        for index in 0..req.count {
            let mut buf = Buffer::new(index);
            ioctl(&cam.file, QUERYBUF, &mut buf)?;
            // SAFETY: maps the driver buffer described by QUERYBUF; unmapped in Drop.
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    buf.length as usize,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    cam.file.as_raw_fd(),
                    (buf.m as u32) as libc::off_t,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            cam.buffers.push(Mapped {
                ptr,
                len: buf.length as usize,
            });
            ioctl(&cam.file, QBUF, &mut buf)?;
        }
        let mut kind = CAPTURE as libc::c_int;
        ioctl(&cam.file, STREAMON, &mut kind)?;
        Ok(cam)
    }

    /// Wait up to `timeout_ms` for the next frame.
    pub fn frame(&mut self, timeout_ms: i32) -> io::Result<Gray> {
        let (format, width, height, stride) = (self.format, self.width, self.height, self.stride);
        self.next(timeout_ms, |raw| {
            to_gray(format, raw, width, height, stride)
        })
    }

    /// Wait up to `timeout_ms` for the next frame of a colour camera.
    pub fn color_frame(&mut self, timeout_ms: i32) -> io::Result<Rgb> {
        let (width, height, stride) = (self.width, self.height, self.stride);
        self.next(timeout_ms, |raw| yuyv_to_rgb(raw, width, height, stride))
    }

    fn next<T>(
        &mut self,
        timeout_ms: i32,
        convert: impl FnOnce(&[u8]) -> Option<T>,
    ) -> io::Result<T> {
        let mut pfd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        match unsafe { libc::poll(&mut pfd, 1, timeout_ms) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The camera did not return an image.",
                ))
            }
            _ => (),
        }
        let mut buf = Buffer::new(0);
        ioctl(&self.file, DQBUF, &mut buf)?;
        let Some(mapped) = self.buffers.get(buf.index as usize) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The camera returned an unknown buffer.",
            ));
        };
        let used = (buf.bytesused as usize).min(mapped.len);
        // SAFETY: the driver filled `used` bytes of this mapping and hands it to
        // us until we queue it again below.
        let raw = unsafe { std::slice::from_raw_parts(mapped.ptr as *const u8, used) };
        let image = convert(raw);
        ioctl(&self.file, QBUF, &mut buf)?;
        image.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short camera frame"))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        let mut kind = CAPTURE as libc::c_int;
        let _ = ioctl(&self.file, STREAMOFF, &mut kind);
        for m in &self.buffers {
            // SAFETY: each mapping came from mmap in `open` with this length.
            unsafe { libc::munmap(m.ptr, m.len) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers_match_the_kernel_headers() {
        assert_eq!(ENUM_FMT, 0xC040_5602);
        assert_eq!(S_FMT, 0xC0D0_5605);
        assert_eq!(REQBUFS, 0xC014_5608);
        assert_eq!(QUERYBUF, 0xC058_5609);
        assert_eq!(QBUF, 0xC058_560F);
        assert_eq!(DQBUF, 0xC058_5611);
        assert_eq!(STREAMON, 0x4004_5612);
        assert_eq!(STREAMOFF, 0x4004_5613);
    }

    #[test]
    fn converts_yuyv_to_rgb() {
        // Two pixels: black and white luma, no colour; then a red pair.
        let grey = yuyv_to_rgb(&[16, 128, 235, 128], 2, 1, 4).unwrap();
        assert_eq!(grey.data, vec![0, 0, 0, 255, 255, 255]);
        let red = yuyv_to_rgb(&[81, 90, 81, 240], 2, 1, 4).unwrap();
        assert!(
            red.data[0] > 230 && red.data[1] < 20 && red.data[2] < 20,
            "{:?}",
            red.data
        );
        // Row padding is skipped; short frames refused.
        let padded = yuyv_to_rgb(&[16, 128, 16, 128, 9, 9, 235, 128, 235, 128], 2, 2, 6).unwrap();
        assert_eq!(padded.data[6..9], [255, 255, 255]);
        assert!(yuyv_to_rgb(&[0; 7], 2, 2, 4).is_none());
        // An odd width: the last pixel's pair is read whole, never past the row.
        let odd = yuyv_to_rgb(&[16, 128, 235, 128, 235, 128, 16, 128], 3, 1, 8).unwrap();
        assert_eq!(odd.data, vec![0, 0, 0, 255, 255, 255, 255, 255, 255]);
        // Rows too short for the last pair are refused, not read past.
        assert!(yuyv_to_rgb(&[16, 128, 235, 128, 235, 128], 3, 1, 6).is_none());
    }

    #[test]
    fn converts_grey_and_deep_formats_with_row_padding() {
        // 2x2 GREY with 3 bytes per row.
        let g = to_gray(GREY, &[1, 2, 0, 3, 4], 2, 2, 3).unwrap();
        assert_eq!(g.data, vec![1, 2, 3, 4]);
        // Y10: 1023 -> 255.75 -> 255 (clamped), 6 -> 1.5 -> 2 (half to even), 10 -> 2.5 -> 2.
        let raw: Vec<u8> = [1023u16, 6, 10, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(
            to_gray(Y10, &raw, 2, 2, 4).unwrap().data,
            vec![255, 2, 2, 0]
        );
        let raw: Vec<u8> = [0xffffu16, 384]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(to_gray(Y16, &raw, 2, 1, 4).unwrap().data, vec![255, 2]);
        assert!(to_gray(GREY, &[1, 2, 3], 2, 2, 2).is_none(), "short frame");
        assert!(to_gray(GREY, &[1, 2], 2, 0, 2).is_none(), "no rows");
        assert!(
            to_gray(Y16, &[0; 8], usize::MAX, 2, 4).is_none(),
            "overflowing width"
        );
        assert!(
            to_gray(GREY, &[0; 8], 2, usize::MAX, usize::MAX).is_none(),
            "overflowing size"
        );
        assert_eq!(fourcc_name(GREY), "GREY");
    }
}
