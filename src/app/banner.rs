use super::{off_runtime, off_runtime_result, App, Msg};
use iced::Task;
use sauron::vault;

/// Decode a verified release banner, center-crop it to 2x HiDPI (`880x252`),
/// and round its top corners to match the update sheet's 18 px radius.
pub(super) fn prepare_banner(bytes: &[u8]) -> Option<iced::widget::image::Handle> {
    let rgba = render_banner_rgba(bytes)?;
    Some(iced::widget::image::Handle::from_rgba(
        BANNER_WIDTH,
        BANNER_HEIGHT,
        rgba,
    ))
}

pub(super) const BANNER_WIDTH: u32 = 880;
pub(super) const BANNER_HEIGHT: u32 = 252;
const BANNER_RADIUS: f32 = 36.;

pub(super) fn render_banner_rgba(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rgba = fit_banner(bytes, BANNER_WIDTH, BANNER_HEIGHT)?;
    round_top_corners(&mut rgba, BANNER_RADIUS);
    Some(rgba.into_raw())
}

/// A verified banner, decoded and center-cropped to `w × h`.
pub(crate) fn fit_banner(bytes: &[u8], w: u32, h: u32) -> Option<image::RgbaImage> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (own_w, own_h) = reader.into_dimensions().ok()?;
    if own_w == 0 || own_h == 0 || own_w > 4096 || own_h > 4096 {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    let filter = image::imageops::FilterType::Lanczos3;
    Some(img.resize_to_fill(w, h, filter).to_rgba8())
}

/// Round a picture's top two corners by `radius` pixels.
pub(crate) fn round_top_corners(rgba: &mut image::RgbaImage, radius: f32) {
    let (w, r) = (rgba.width(), radius as u32);
    for y in 0..r {
        let dy = radius - (y as f32 + 0.5);
        for x in 0..r {
            let dx = radius - (x as f32 + 0.5);
            let cov = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
            for px in [x, w - 1 - x] {
                let p = rgba.get_pixel_mut(px, y);
                p[3] = (f32::from(p[3]) * cov).round() as u8;
            }
        }
    }
}

impl App {
    /// Check gocryptfs installation and version off the UI thread. Each check
    /// gets a new number, so a slower, older one can't overwrite it.
    pub(super) fn check_gocryptfs(&mut self) -> Task<Msg> {
        self.helper_check += 1;
        let check = self.helper_check;
        let paths = self.p.clone();
        let fallback = vault::GocryptfsStatus::Missing {
            reason: "Could not check gocryptfs.".into(),
            can_install: false,
        };
        let job = move || vault::check_gocryptfs(&paths);
        Task::perform(off_runtime("gocryptfs check", job), move |result| {
            Msg::GocryptfsChecked(check, result.unwrap_or(fallback))
        })
    }
}

/// Run an update check off the UI thread.
pub(super) fn check_updates(auto: bool, channel: sauron::updates::Channel) -> Task<Msg> {
    Task::perform(
        off_runtime_result("update check", move || sauron::updates::check(channel)),
        move |result| Msg::UpdatesChecked(auto, channel, result),
    )
}
