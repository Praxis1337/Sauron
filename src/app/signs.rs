//! The signs questions open with (a lock, a folder, a bin…), and the soft
//! light behind them.
//!
//! Like the face check's icon ([`super::halo`]), each is drawn at the blur
//! asked for, because iced can blur nothing itself: a sign comes into focus
//! as its question opens and melts into the next one.
use super::halo::{self, Kind, Place, Spot};
use iced::{widget::image::Handle, Color};
use std::{collections::HashMap, sync::Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sign {
    /// An open padlock.
    Open,
    Lock,
    Face,
    Trash,
    Folder,
    /// A program's window.
    App,
    Globe,
    Screen,
    Share,
    Key,
    Again,
    Disk,
    Phone,
    Seal,
    /// A file that isn't there, in dashes.
    Gone,
    /// An exclamation mark in a circle.
    Stop,
    Tick,
    Cross,
    Clock,
    File,
    Next,
    Eye,
    Shield,
    /// Discord's face.
    Chat,
    Person,
    Camera,
    Mic,
    Calendar,
    Cup,
    Down,
    Pause,
    Finger,
    House,
    /// Something to say: a speech bubble.
    Talk,
}

impl Sign {
    /// Its lines on a 24-unit grid, as SVG path data: only `M`, `L`, `C`
    /// and `Z`, in absolute numbers.
    fn lines(self) -> &'static str {
        match self {
            Sign::Open => "M 7.5 11 L 16.5 11 C 17.88 11 19 12.12 19 13.5 L 19 18 C 19 19.38 17.88 20.5 16.5 20.5 L 7.5 20.5 C 6.12 20.5 5 19.38 5 18 L 5 13.5 C 5 12.12 6.12 11 7.5 11 Z M 8 11 L 8 8 C 8.01 6.09 9.36 4.46 11.24 4.09 C 13.11 3.73 14.98 4.74 15.7 6.5",
            Sign::Lock => "M 7.5 11 L 16.5 11 C 17.88 11 19 12.12 19 13.5 L 19 18 C 19 19.38 17.88 20.5 16.5 20.5 L 7.5 20.5 C 6.12 20.5 5 19.38 5 18 L 5 13.5 C 5 12.12 6.12 11 7.5 11 Z M 8 11 L 8 8 C 8 5.79 9.79 4 12 4 C 14.21 4 16 5.79 16 8 L 16 11",
            Sign::Face => "M 4.5 8.5 L 4.5 6.5 C 4.5 5.4 5.4 4.5 6.5 4.5 L 8.5 4.5 M 15.5 4.5 L 17.5 4.5 C 18.6 4.5 19.5 5.4 19.5 6.5 L 19.5 8.5 M 19.5 15.5 L 19.5 17.5 C 19.5 18.6 18.6 19.5 17.5 19.5 L 15.5 19.5 M 8.5 19.5 L 6.5 19.5 C 5.4 19.5 4.5 18.6 4.5 17.5 L 4.5 15.5 M 9.3 10 L 9.3 10.8 M 14.7 10 L 14.7 10.8 M 9.5 14.7 C 11 16 13 16 14.5 14.7",
            Sign::Trash => "M 5 7.5 L 19 7.5 M 9.5 7.5 L 9.5 5.3 L 14.5 5.3 L 14.5 7.5 M 7 7.5 L 7.8 19.2 L 16.2 19.2 L 17 7.5 M 10.3 11 L 10.3 16 M 13.7 11 L 13.7 16",
            Sign::Folder => "M 3.5 7.5 C 3.5 6.4 4.4 5.5 5.5 5.5 L 9.5 5.5 L 11.5 8 L 18.5 8 C 19.6 8 20.5 8.9 20.5 10 L 20.5 17 C 20.5 18.1 19.6 19 18.5 19 L 5.5 19 C 4.4 19 3.5 18.1 3.5 17 L 3.5 7.5 Z",
            Sign::App => "M 6.5 5 L 17.5 5 C 18.88 5 20 6.12 20 7.5 L 20 16.5 C 20 17.88 18.88 19 17.5 19 L 6.5 19 C 5.12 19 4 17.88 4 16.5 L 4 7.5 C 4 6.12 5.12 5 6.5 5 Z M 4 9.2 L 20 9.2 M 7 7.1 L 7 7.2 M 9.3 7.1 L 9.3 7.2",
            Sign::Globe => "M 3.5 12 C 3.5 7.31 7.31 3.5 12 3.5 C 16.69 3.5 20.5 7.31 20.5 12 C 20.5 16.69 16.69 20.5 12 20.5 C 7.31 20.5 3.5 16.69 3.5 12 Z M 3.5 12 L 20.5 12 M 12 3.5 C 14.6 6 15.8 8.8 15.8 12 C 15.8 15.2 14.6 18 12 20.5 C 9.4 18 8.2 15.2 8.2 12 C 8.2 8.8 9.4 6 12 3.5 Z",
            Sign::Screen => "M 5.7 5 L 18.3 5 C 19.52 5 20.5 5.98 20.5 7.2 L 20.5 14.3 C 20.5 15.52 19.52 16.5 18.3 16.5 L 5.7 16.5 C 4.48 16.5 3.5 15.52 3.5 14.3 L 3.5 7.2 C 3.5 5.98 4.48 5 5.7 5 Z M 9 20 L 15 20 M 12 16.5 L 12 20",
            Sign::Share => "M 12 14.5 L 12 4.5 M 8.3 8 L 12 4.3 L 15.7 8 M 5 13.5 L 5 17.5 C 5 18.6 5.9 19.5 7 19.5 L 17 19.5 C 18.1 19.5 19 18.6 19 17.5 L 19 13.5",
            Sign::Key => "M 4.5 15.5 C 4.5 13.29 6.29 11.5 8.5 11.5 C 10.71 11.5 12.5 13.29 12.5 15.5 C 12.5 17.71 10.71 19.5 8.5 19.5 C 6.29 19.5 4.5 17.71 4.5 15.5 Z M 11.5 12.5 L 19 5 M 16 8 L 18.5 10.5",
            Sign::Again => "M 18.7 8.5 C 16.98 5.23 13.13 3.71 9.63 4.91 C 6.14 6.11 4.04 9.67 4.68 13.31 C 5.33 16.95 8.53 19.58 12.23 19.5 C 15.92 19.42 19.01 16.66 19.5 13 M 19 4.5 L 19 8.7 L 14.8 8.7",
            Sign::Disk => "M 6 5 L 18 5 L 20.5 13.5 L 20.5 17 C 20.5 18.1 19.6 19 18.5 19 L 5.5 19 C 4.4 19 3.5 18.1 3.5 17 L 3.5 13.5 L 6 5 Z M 3.5 13.5 L 20.5 13.5 M 16.5 16.3 L 16.5 16.4 M 13.5 16.3 L 13.5 16.4",
            Sign::Phone => "M 9.6 3 L 14.4 3 C 15.84 3 17 4.16 17 5.6 L 17 18.4 C 17 19.84 15.84 21 14.4 21 L 9.6 21 C 8.16 21 7 19.84 7 18.4 L 7 5.6 C 7 4.16 8.16 3 9.6 3 Z M 10.8 18.3 L 13.2 18.3",
            Sign::Seal => "M 12 3.3 L 14.3 5 L 17.2 4.9 L 18 7.7 L 20.4 9.3 L 19.4 12 L 20.4 14.7 L 18 16.3 L 17.2 19.1 L 14.3 19 L 12 20.7 L 9.7 19 L 6.8 19.1 L 6 16.3 L 3.6 14.7 L 4.6 12 L 3.6 9.3 L 6 7.7 L 6.8 4.9 L 9.7 5 L 12 3.3 Z M 8.8 12.2 L 11 14.4 L 15.2 10",
            Sign::Gone => "M 7 4.5 L 13.5 4.5 L 18 9 L 18 19.5 L 7 19.5 L 7 4.5 Z M 13.3 4.7 L 13.3 9.2 L 18 9.2",
            Sign::Stop => "M 12 7.5 L 12 13 M 12 16.5 L 12 16.6 M 3.5 12 C 3.5 7.31 7.31 3.5 12 3.5 C 16.69 3.5 20.5 7.31 20.5 12 C 20.5 16.69 16.69 20.5 12 20.5 C 7.31 20.5 3.5 16.69 3.5 12 Z",
            Sign::Tick => "M 5.5 12.5 L 9.8 16.8 L 18.5 8",
            Sign::Cross => "M 7 7 L 17 17 M 17 7 L 7 17",
            Sign::Clock => "M 3.5 12 C 3.5 7.31 7.31 3.5 12 3.5 C 16.69 3.5 20.5 7.31 20.5 12 C 20.5 16.69 16.69 20.5 12 20.5 C 7.31 20.5 3.5 16.69 3.5 12 Z M 12 7.3 L 12 12 L 15 14",
            Sign::File => "M 7 4.5 L 13.5 4.5 L 18 9 L 18 19.5 L 7 19.5 L 7 4.5 Z M 13.3 4.7 L 13.3 9.2 L 18 9.2",
            Sign::Next => "M 10 7.5 L 14.5 12 L 10 16.5",
            Sign::Eye => "M 2.8 12 C 5 8 8.2 6 12 6 C 15.8 6 19 8 21.2 12 C 19 16 15.8 18 12 18 C 8.2 18 5 16 2.8 12 Z M 9.2 12 C 9.2 10.45 10.45 9.2 12 9.2 C 13.55 9.2 14.8 10.45 14.8 12 C 14.8 13.55 13.55 14.8 12 14.8 C 10.45 14.8 9.2 13.55 9.2 12 Z",
            Sign::Person => "M 8.3 8.5 C 8.3 6.46 9.96 4.8 12 4.8 C 14.04 4.8 15.7 6.46 15.7 8.5 C 15.7 10.54 14.04 12.2 12 12.2 C 9.96 12.2 8.3 10.54 8.3 8.5 Z M 4.8 19.5 C 5.6 15.7 8.4 13.8 12 13.8 C 15.6 13.8 18.4 15.7 19.2 19.5",
            Sign::Camera => "M 6 7 L 13 7 C 14.38 7 15.5 8.12 15.5 9.5 L 15.5 14.5 C 15.5 15.88 14.38 17 13 17 L 6 17 C 4.62 17 3.5 15.88 3.5 14.5 L 3.5 9.5 C 3.5 8.12 4.62 7 6 7 Z M 15.5 11 L 20.5 8 L 20.5 16 L 15.5 13",
            Sign::Mic => "M 12 3.5 L 12 3.5 C 13.66 3.5 15 4.84 15 6.5 L 15 11.5 C 15 13.16 13.66 14.5 12 14.5 L 12 14.5 C 10.34 14.5 9 13.16 9 11.5 L 9 6.5 C 9 4.84 10.34 3.5 12 3.5 Z M 5.5 11.5 C 5.5 15.09 8.41 18 12 18 C 15.59 18 18.5 15.09 18.5 11.5 M 12 18 L 12 20.5",
            Sign::Calendar => "M 6.5 5.5 L 17.5 5.5 C 18.88 5.5 20 6.62 20 8 L 20 17 C 20 18.38 18.88 19.5 17.5 19.5 L 6.5 19.5 C 5.12 19.5 4 18.38 4 17 L 4 8 C 4 6.62 5.12 5.5 6.5 5.5 Z M 4 10 L 20 10 M 8.5 3.5 L 8.5 7.5 M 15.5 3.5 L 15.5 7.5",
            Sign::Cup => "M 6 9 L 16 9 L 16 14 C 16 16.21 14.21 18 12 18 L 10 18 C 7.79 18 6 16.21 6 14 L 6 9 Z M 16 10.5 L 17.5 10.5 C 18.6 10.5 19.5 11.4 19.5 12.5 C 19.5 13.6 18.6 14.5 17.5 14.5 L 16 14.5 M 9 6.5 L 9 4.5 M 13 6.5 L 13 4.5",
            Sign::Down => "M 12 4.5 L 12 15 M 8 11 L 12 15 L 16 11 M 5 19.5 L 19 19.5",
            Sign::Pause => "M 9 6 L 9 18 M 15 6 L 15 18",
            Sign::Finger => "M 7 17.5 C 7.7 15.9 8 14.2 8 12 C 8 9.79 9.79 8 12 8 C 14.21 8 16 9.79 16 12 C 16 13.4 15.9 14.7 15.7 16 M 12 12 C 12 15 11.5 17.6 10.3 20 M 15 19.5 C 15.2 19 15.3 18.6 15.4 18.1 M 5 14.5 C 5.2 13.7 5.2 12.9 5.2 12 C 5.2 9.61 6.45 7.4 8.5 6.17 C 10.55 4.94 13.09 4.88 15.2 6 M 18.3 9.5 C 18.7 10.8 18.8 12.2 18.7 14",
            Sign::House => "M 4 11.5 L 12 4.5 L 20 11.5 M 6.5 10 L 6.5 19 L 17.5 19 L 17.5 10 M 10.3 19 L 10.3 14 L 13.7 14 L 13.7 19",
            Sign::Talk => "M 4 7 C 4 5.62 5.12 4.5 6.5 4.5 L 17.5 4.5 C 18.88 4.5 20 5.62 20 7 L 20 14 C 20 15.38 18.88 16.5 17.5 16.5 L 11 16.5 L 7 20 L 7 16.5 L 6.5 16.5 C 5.12 16.5 4 15.38 4 14 L 4 7 Z",
            Sign::Shield => "M 12 3 L 19.5 5.5 L 19.5 11.5 C 19.5 16.1 16.5 19.5 12 21.2 C 7.5 19.5 4.5 16.1 4.5 11.5 L 4.5 5.5 Z",
            Sign::Chat => "M 8.2 7.2 C 10.7 6.4 13.3 6.4 15.8 7.2 M 7 17.2 C 10.3 18.6 13.7 18.6 17 17.2 M 8.5 6 L 7.8 5 C 6 5.4 4.9 5.9 4.5 6.3 C 2.9 9.4 2.3 12.7 2.6 16.4 C 4.1 17.6 5.6 18.3 7.2 18.7 L 8.2 17 M 15.5 6 L 16.2 5 C 18 5.4 19.1 5.9 19.5 6.3 C 21.1 9.4 21.7 12.7 21.4 16.4 C 19.9 17.6 18.4 18.3 16.8 18.7 L 15.8 17 M 7.9 12.5 C 7.9 11.89 8.39 11.4 9 11.4 C 9.61 11.4 10.1 11.89 10.1 12.5 C 10.1 13.11 9.61 13.6 9 13.6 C 8.39 13.6 7.9 13.11 7.9 12.5 Z M 13.9 12.5 C 13.9 11.89 14.39 11.4 15 11.4 C 15.61 11.4 16.1 11.89 16.1 12.5 C 16.1 13.11 15.61 13.6 15 13.6 C 14.39 13.6 13.9 13.11 13.9 12.5 Z",
        }
    }

    fn path(self) -> Option<tiny_skia::Path> {
        let mut b = tiny_skia::PathBuilder::new();
        let mut parts = self.lines().split_ascii_whitespace();
        while let Some(command) = parts.next() {
            let mut n = || parts.next().and_then(|v| v.parse::<f32>().ok());
            match command {
                "M" => b.move_to(n()?, n()?),
                "L" => b.line_to(n()?, n()?),
                "C" => b.cubic_to(n()?, n()?, n()?, n()?, n()?, n()?),
                "Z" => b.close(),
                _ => return None,
            }
        }
        b.finish()
    }
}

/// The mood of a question: its light and its sign's colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Light {
    /// An everyday question: Sauron's clay, or the chosen accent.
    #[default]
    Warm,
    /// Something is in the way, or worth a thought.
    Amber,
    /// Something goes for good.
    Rose,
    /// It's done, on, or safely locked.
    Green,
    /// Discord's.
    Violet,
    /// Nothing to say.
    Quiet,
}

impl Light {
    fn colours(self) -> [Color; 3] {
        let own = |c: [(u8, u8, u8); 3]| c.map(|(r, g, b)| Color::from_rgb8(r, g, b));
        halo::colours(match self {
            Light::Warm => Kind::Looking,
            Light::Amber => Kind::Hidden,
            Light::Rose => Kind::Failed,
            Light::Green => Kind::Matched,
            Light::Violet => return own([(110, 120, 245), (150, 120, 240), (90, 150, 240)]),
            Light::Quiet => return own([(160, 155, 145); 3]),
        })
    }

    /// The colour of a sign in this light.
    pub fn ink(self, dark: bool) -> Color {
        let glyph = match self {
            Light::Warm => halo::Glyph::Face,
            Light::Amber => halo::Glyph::CameraOff,
            Light::Rose => halo::Glyph::Wrong,
            Light::Green => halo::Glyph::Tick,
            Light::Violet if dark => return Color::from_rgb8(0xe2, 0xe4, 0xff),
            Light::Violet => return Color::from_rgb8(0x3a, 0x40, 0xa8),
            Light::Quiet if dark => return Color::from_rgb8(0xf0, 0xed, 0xe6),
            Light::Quiet => return Color::from_rgb8(0x4a, 0x46, 0x3e),
        };
        let [r, g, b] = halo::ink(glyph, dark);
        Color::from_rgb8(r, g, b)
    }
}

/// A question's light at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub light: Light,
    /// Sauron is at work: the light gathers, brightens and goes round.
    pub working: bool,
    /// Seconds since it became so.
    pub since: f32,
    /// How much of it shows.
    pub level: f32,
    /// Reduce motion: it stays where it is, and only breathes at work.
    pub calm: bool,
    /// How far out it goes: 1 around a question's sign.
    pub reach: f32,
    /// How much lower than its place it is.
    pub down: f32,
}

/// How far from the middle its three spots are.
pub const RING: f32 = 44.;
/// How long the light takes to open out once something worked.
const BURST: f32 = 1.5;

impl Glow {
    fn spots(&self, place: Place, t: f32, out: &mut Vec<Spot>) {
        let (cx, cy) = (place.width / 2., place.cy + self.down);
        let ring = RING * self.reach;
        let size = 62. * self.reach.min(1.35);
        let c = self.light.colours();
        // Opening, the spots swing round to their places.
        let (turn, apart, bright) = if self.working {
            let round = if self.calm { 0. } else { self.since * 2.6 };
            (round, 0.6, 0.62 * (1. + 0.12 * (t * 3.).sin()))
        } else {
            let left = if self.calm {
                0.
            } else {
                (-3.2 * self.since).exp()
            };
            (-1.6 * left, 2.09, 0.36)
        };
        let level = self.level * bright;
        out.push(Spot::new(cx, cy, 120., c[1], self.level * 0.10));
        for (i, colour) in c.into_iter().enumerate() {
            let a = 0.95 + turn - i as f32 * apart;
            out.push(Spot::new(
                cx + ring * a.cos(),
                cy + ring * a.sin(),
                size,
                colour,
                level,
            ));
        }
    }
}

/// The light behind a sign, as a picture to lay under `place`. Several
/// glows are one melting into another; `burst` is how many seconds ago it
/// opened out in green.
pub fn light(place: Place, glows: &[Glow], burst: Option<f32>, t: f32, dark: bool) -> Handle {
    let mut spots = Vec::with_capacity(glows.len() * 4 + 3);
    for glow in glows.iter().filter(|g| g.level > 0.005) {
        glow.spots(place, t, &mut spots);
    }
    if let Some(p) = burst.map(|s| s / BURST).filter(|p| (0. ..1.).contains(p)) {
        let q = 1. - (1. - p).powi(3);
        for (i, c) in Light::Green.colours().into_iter().enumerate() {
            let a = i as f32 * 2.09 + 0.6;
            spots.push(Spot::new(
                place.width / 2. + q * 95. * a.cos(),
                place.cy + q * 60. * a.sin(),
                60. + 150. * q,
                c,
                0.75 * (1. - p).powf(1.4),
            ));
        }
    }
    halo::paint(place, &spots, None, dark)
}

/// Lights at rest, kept: a page may show one for hours.
type Rested = (Light, bool, u32, u32, [u8; 3]);
static STILL: Mutex<Option<HashMap<Rested, Handle>>> = Mutex::new(None);

/// How bright the light on a page's own card is: a little more than a
/// popup's, as the card is lighter than the glass.
pub const STEADY: f32 = 1.5;

/// A light at rest on a window's own card (the alert window).
pub fn on_card(place: Place, light: Light, dark: bool) -> Handle {
    let mut spots = Vec::new();
    let glow = Glow {
        light,
        working: false,
        since: 60.,
        level: 1.,
        calm: true,
        reach: 1.,
        down: 0.,
    };
    glow.spots(place, 0., &mut spots);
    halo::paint_whole(place, &spots, dark)
}

/// One light at rest on a page's card, drawn once.
pub fn still(place: Place, light: Light, dark: bool) -> Handle {
    let [c, ..] = light.colours();
    let byte = |v: f32| (v * 255.) as u8;
    let key = (
        light,
        dark,
        place.width as u32,
        place.height as u32,
        [byte(c.r), byte(c.g), byte(c.b)],
    );
    let mut kept = STILL.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.get_or_insert_default();
    // Another width or accent: the old ones go.
    if kept.len() > 12 {
        kept.clear();
    }
    kept.entry(key)
        .or_insert_with(|| {
            let glow = Glow {
                light,
                working: false,
                since: 60.,
                level: STEADY,
                calm: true,
                reach: 1.,
                down: 0.,
            };
            self::light(place, &[glow], None, 0., dark)
        })
        .clone()
}

/// Blurs closer together than this look the same.
const BLUR_STEP: f32 = 0.35;

type Drawn = (Sign, u16, u8, [u8; 3]);

/// The signs drawn so far.
static SIGNS: Mutex<Option<HashMap<Drawn, Handle>>> = Mutex::new(None);

/// No question shows any more: its pictures go.
pub fn forget() {
    *SIGNS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// How much wider than its sign a picture is: room for the blur.
pub fn room(size: u16) -> f32 {
    f32::from(size) + if size > 30 { 62. } else { 4. }
}

/// `sign`, this big and this blurred, in a square of [`room`].
pub fn picture(sign: Sign, size: u16, blur: f32, ink: Color) -> Handle {
    let step = (blur.max(0.) / BLUR_STEP).round().min(250.) as u8;
    let byte = |v: f32| (v.clamp(0., 1.) * 255. + 0.5) as u8;
    let ink = [byte(ink.r), byte(ink.g), byte(ink.b)];
    let mut kept = SIGNS.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_default()
        .entry((sign, size, step, ink))
        .or_insert_with(|| {
            let pen = if size > 30 { 1.45 } else { 1.7 };
            let dashes = (sign == Sign::Gone).then_some([2.6, 2.3]);
            halo::stroked(
                sign.path(),
                halo::Pen {
                    side: room(size),
                    size: f32::from(size),
                    width: pen,
                    dashes,
                },
                f32::from(step) * BLUR_STEP,
                ink,
            )
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Sign; 34] = [
        Sign::Finger,
        Sign::House,
        Sign::Talk,
        Sign::Person,
        Sign::Camera,
        Sign::Mic,
        Sign::Calendar,
        Sign::Cup,
        Sign::Down,
        Sign::Pause,
        Sign::Eye,
        Sign::Shield,
        Sign::Chat,
        Sign::Open,
        Sign::Lock,
        Sign::Face,
        Sign::Trash,
        Sign::Folder,
        Sign::App,
        Sign::Globe,
        Sign::Screen,
        Sign::Share,
        Sign::Key,
        Sign::Again,
        Sign::Disk,
        Sign::Phone,
        Sign::Seal,
        Sign::Gone,
        Sign::Stop,
        Sign::Tick,
        Sign::Cross,
        Sign::Clock,
        Sign::File,
        Sign::Next,
    ];

    fn alphas(h: &Handle) -> (usize, Vec<u8>) {
        match h {
            Handle::Rgba { width, pixels, .. } => (
                *width as usize,
                pixels.iter().skip(3).step_by(4).copied().collect(),
            ),
            _ => panic!("an RGBA picture"),
        }
    }

    #[test]
    fn every_sign_draws_sharp_and_soft_without_being_cut() {
        for sign in ALL {
            assert!(sign.path().is_some(), "{sign:?}");
            for size in [18, 52] {
                let (_, sharp) = alphas(&picture(sign, size, 0., Color::WHITE));
                assert!(*sharp.iter().max().unwrap() > 200, "{sign:?} {size}");
            }
            let (w, soft) = alphas(&picture(sign, 52, 10., Color::WHITE));
            let peak = *soft.iter().max().unwrap();
            assert!((4..150).contains(&peak), "{sign:?} {peak}");
            let edge = (0..w).map(|x| soft[x]).max().unwrap();
            assert!(edge <= 6, "{sign:?} {edge}");
        }
    }

    #[test]
    fn the_light_goes_round_only_at_work() {
        let place = Place {
            width: 470.,
            height: 230.,
            cy: 79.,
            spread: 1.,
        };
        let at = |working, calm, since| {
            let glow = Glow {
                light: Light::Warm,
                working,
                since,
                level: 1.,
                calm,
                reach: 1.,
                down: 0.,
            };
            alphas(&light(place, &[glow], None, 0., true)).1
        };
        assert_ne!(at(true, false, 1.), at(true, false, 1.5));
        assert_eq!(at(false, false, 4.), at(false, false, 9.));
        assert_eq!(at(true, true, 1.), at(true, true, 1.5), "Reduce motion");
        let rest = at(false, false, 9.);
        assert!(rest.iter().any(|&a| a > 40) && *rest.last().unwrap() == 0);
    }
}
