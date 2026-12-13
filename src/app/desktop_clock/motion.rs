//! The same downsample-and-blur transition as Sauron's welcome view. Only
//! widget pixels are sampled. A compositor can additionally blur behind it.
use super::model::{Clock, PANEL};
use std::time::Instant;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Default)]
pub struct Reveal {
    soft: Option<(Instant, Pixmap)>,
}

impl Reveal {
    pub fn render(&mut self, m: &Clock, now: Instant, sharp: Pixmap, above: bool) -> Pixmap {
        let t = m.progress(now, 0., 0.26);
        if t >= 0.9999 {
            self.soft = None;
            return sharp;
        }
        let (w, h) = (PANEL.0 as u32, PANEL.1 as u32);
        let mut output = Pixmap::new(w, h).unwrap();
        let mut paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        if self
            .soft
            .as_ref()
            .is_none_or(|(opened, _)| *opened != m.opened)
        {
            let mut reduced = Pixmap::new(w / 4, h / 4).unwrap();
            reduced.draw_pixmap(
                0,
                0,
                sharp.as_ref(),
                &paint,
                Transform::from_scale(0.25, 0.25),
                None,
            );
            let small = image::RgbaImage::from_raw(w / 4, h / 4, reduced.take()).unwrap();
            let blurred = image::imageops::blur(&small, 1.7);
            let mut soft = Pixmap::new(w / 4, h / 4).unwrap();
            soft.data_mut().copy_from_slice(blurred.as_raw());
            self.soft = Some((m.opened, soft));
        }
        let entering = m.page == m.from;
        let scale = if entering { 0.94 + 0.06 * t } else { 1. };
        let dx = (1. - scale) * w as f32 * 0.5;
        let dy = if above { (1. - scale) * h as f32 } else { 0. };
        let transform = Transform::from_row(scale, 0., 0., scale, dx, dy);
        if let Some((_, soft)) = &self.soft {
            paint.opacity = if entering { 0.35 + 0.65 * t } else { 1. };
            output.draw_pixmap(
                0,
                0,
                soft.as_ref(),
                &paint,
                transform.pre_scale(w as f32 / soft.width() as f32, 4.),
                None,
            );
        }
        paint.opacity = t;
        output.draw_pixmap(0, 0, sharp.as_ref(), &paint, transform, None);
        output
    }
}
