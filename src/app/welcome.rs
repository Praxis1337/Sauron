//! The tours over the whole window: the beta intro shown once to someone
//! new, and What's new after a big update. Soft warm washes drifting over warm charcoal,
//! drawn live (the same picture as design/welcome/render.py, without a
//! video file), with the story of Sauron told step by step on top.

use iced::widget::image::Handle;
use std::time::Instant;

/// One screen of a tour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Beta,
    Community,
    Island,
    LogTime,
    Share,
    Monitor,
    Vault,
    /// What's coming next, after the tools.
    Coming,
    /// The closing invite, with the notice to accept.
    Notice,
    // The What's new tour's.
    NewIsland,
    NewMessages,
    NewAttendo,
}

impl Step {
    /// Drawn on the panel the tools share: words, and a picture beside.
    pub fn on_panel(self) -> bool {
        !matches!(
            self,
            Self::Beta | Self::Community | Self::Coming | Self::Notice
        )
    }

    /// One of the intro's tools.
    pub fn is_tool(self) -> bool {
        matches!(
            self,
            Self::Island | Self::LogTime | Self::Share | Self::Monitor | Self::Vault
        )
    }
}

/// A tour over the whole window: the intro for someone new, or What's new
/// for someone who had Sauron already.
pub struct Welcome {
    pub start: Instant,
    pub leaving: Option<Instant>,
    /// Asked for a snapshot of the window, to blur it out.
    pub snapping: bool,
    /// The window as it was when Get started was pressed, sharp and blurred.
    pub snapshot: Option<(Handle, Handle)>,
    /// The What's new tour: nothing to accept, so it can close at any step.
    pub news: bool,
    /// The island can be here: shown on it.
    pub island: bool,
    /// Every step was there to see, not the notice alone.
    pub full: bool,
    pub steps: Vec<Step>,
    /// The place of the step on screen, of the one just left, and when the
    /// move happened. Steps only change on Next or Back.
    pub step: u8,
    pub prev: Option<u8>,
    pub step_at: Instant,
    /// How long the step just left had been there: its picture goes on
    /// from where it was as it fades.
    pub prev_lt: f32,
    /// The notice on the last step is ticked; Get started waits for it.
    pub agreed: bool,
}

impl Welcome {
    fn with(news: bool, island: bool, steps: Vec<Step>) -> Self {
        Self {
            start: Instant::now(),
            leaving: None,
            snapping: false,
            snapshot: None,
            news,
            island,
            full: true,
            steps,
            step: 0,
            prev: None,
            step_at: Instant::now(),
            prev_lt: 0.,
            agreed: false,
        }
    }

    /// The whole intro, with a step on the island when there can be one.
    pub fn intro(island: bool) -> Self {
        use Step::*;
        let mut steps = vec![
            Beta, Community, Island, LogTime, Share, Monitor, Vault, Coming, Notice,
        ];
        steps.retain(|s| island || *s != Island);
        Self::with(false, island, steps)
    }

    /// Opened straight on the last step: for someone who saw the intro
    /// before it had the notice, which they still need to accept once.
    pub fn notice_only() -> Self {
        let intro = Self::intro(false);
        Self {
            step: intro.last(),
            full: false,
            ..intro
        }
    }

    /// What's new, for someone who had Sauron before it.
    pub fn news(island: bool) -> Self {
        use Step::*;
        let mut steps = vec![NewIsland, NewMessages, NewAttendo];
        steps.retain(|s| island || *s == NewAttendo);
        Self::with(true, island, steps)
    }

    /// The last step's place.
    pub fn last(&self) -> u8 {
        (self.steps.len() as u8).saturating_sub(1)
    }

    /// How many steps the counter names: the intro's closing one has none.
    pub fn counted(&self) -> u8 {
        self.last() + u8::from(self.news)
    }

    /// The step at place `i`.
    pub fn at(&self, i: u8) -> Step {
        self.steps
            .get(usize::from(i))
            .copied()
            .unwrap_or(Step::Notice)
    }

    /// Whether it has finished fading out, so it can go.
    pub fn gone(&self) -> bool {
        self.leaving
            .is_some_and(|at| at.elapsed().as_secs_f32() > LEAVE)
    }

    /// Move to `step`, so the one on screen fades out and the new one in.
    pub fn go(&mut self, step: u8) {
        let step = step.min(self.last());
        if step != self.step {
            self.prev = Some(self.step);
            self.prev_lt = self.step_at.elapsed().as_secs_f32();
            self.step = step;
            self.step_at = Instant::now();
        }
    }
}

/// How long the background takes to fade in, in seconds.
pub const ARRIVE: f32 = 0.8;
/// How long the blur out takes, in seconds.
pub const LEAVE: f32 = 1.1;

/// The window's snapshot, sharp, and a softly blurred copy (made small and
/// blurred; the GPU smooths it as it scales it back up).
pub fn blurred(shot: &iced::window::Screenshot) -> Option<(Handle, Handle)> {
    let (w, h) = (shot.size.width, shot.size.height);
    let full = image::RgbaImage::from_raw(w, h, shot.rgba.to_vec())?;
    let soft = soften(&full);
    Some((Handle::from_rgba(w, h, full.into_raw()), soft))
}

/// Only the softly blurred copy: what sits behind popups.
pub fn blurred_soft(shot: &iced::window::Screenshot) -> Option<Handle> {
    let (w, h) = (shot.size.width, shot.size.height);
    image::RgbaImage::from_raw(w, h, shot.rgba.to_vec()).map(|full| soften(&full))
}

/// `picture` made small and blurred; the GPU smooths it as it scales it
/// back up.
fn soften(picture: &image::RgbaImage) -> Handle {
    let (w, h) = picture.dimensions();
    let small = image::imageops::resize(
        picture,
        (w / 4).max(1),
        (h / 4).max(1),
        image::imageops::FilterType::Triangle,
    );
    let soft = image::imageops::blur(&small, 7.);
    let (sw, sh) = soft.dimensions();
    Handle::from_rgba(sw, sh, soft.into_raw())
}

/// The washes are computed small and smoothly scaled up.
const W: u32 = 240;
const H: u32 = 156;

const BASE: [f32; 3] = [0x22 as f32 / 255., 0x21 as f32 / 255., 0x1f as f32 / 255.];

/// (colour, orbit centre x, y, orbit size x, y, speed, phase, radius, strength)
type Wash = ([u8; 3], f32, f32, f32, f32, f32, f32, f32, f32);

#[rustfmt::skip]
const WASHES: [Wash; 5] = [
    ([0xa8, 0x55, 0x3c], 0.28, 0.36, 0.20, 0.14, 0.55, 0.0, 0.44, 0.60), // clay
    ([0x9c, 0x6a, 0x48], 0.72, 0.28, 0.18, 0.15, 0.42, 1.7, 0.40, 0.55), // peach
    ([0x6e, 0x60, 0x48], 0.60, 0.74, 0.20, 0.12, 0.48, 3.1, 0.46, 0.60), // sand
    ([0x8a, 0x4e, 0x4c], 0.18, 0.80, 0.16, 0.10, 0.36, 4.4, 0.34, 0.50), // rose
    ([0x4f, 0x5e, 0x4c], 0.90, 0.66, 0.10, 0.16, 0.60, 2.4, 0.28, 0.45), // sage
];

/// The background `t` seconds in.
pub fn frame(t: f32) -> Handle {
    // At first the washes are gathered at the centre; they bloom outward.
    let bloom = 1. - (1. - (t / 1.8).clamp(0., 1.)).powi(3);
    // Where each wash is now.
    let washes = WASHES.map(|(colour, cx, cy, ax, ay, speed, phase, radius, strength)| {
        let a = t * speed * 0.5 + phase;
        let x = cx + ax * a.sin() + 0.03 * (a * 2.3).sin();
        let y = cy + ay * (a * 0.8).cos();
        let (x, y) = (0.5 + (x - 0.5) * bloom, 0.5 + (y - 0.5) * bloom);
        let r = radius * (1. + 0.08 * (a * 1.7).sin()) * 0.5 * (0.35 + 0.65 * bloom);
        (colour.map(|c| c as f32 / 255.), x, y, 2. * r * r, strength)
    });
    // It rises out of the plain base as it blooms.
    let fade = (t / 1.2).clamp(0., 1.);
    let fade = fade * fade * (3. - 2. * fade);
    let aspect = W as f32 / H as f32;
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    for py in 0..H {
        let fy = py as f32 / H as f32;
        for px in 0..W {
            let fx = px as f32 / W as f32;
            let mut c = BASE;
            for (colour, x, y, spread, strength) in washes {
                let d2 = ((fx - x) * aspect).powi(2) + (fy - y).powi(2);
                let glow = (-d2 / spread).exp() * strength;
                for i in 0..3 {
                    // Laid on like a wash of colour.
                    c[i] += (colour[i] - c[i]) * glow;
                }
            }
            for i in 0..3 {
                let v = BASE[i] + (c[i] - BASE[i]) * fade;
                rgba.push((v.clamp(0., 1.) * 255. + 0.5) as u8);
            }
            rgba.push(255);
        }
    }
    Handle::from_rgba(W, H, rgba)
}

/// One still frame of the washes, made once: the tours' background with
/// Reduce motion, and what's under the island in its previews when there's no
/// wallpaper to read.
pub fn still() -> Handle {
    static STILL: std::sync::OnceLock<Handle> = std::sync::OnceLock::new();
    STILL.get_or_init(|| frame(6.)).clone()
}
