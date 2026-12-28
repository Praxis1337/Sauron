//! The people behind Sauron, at the foot of Settings › General, and the snow
//! that falls in the sponsor's title for a moment.
use iced::{
    mouse,
    widget::{
        canvas::{self, Frame, Geometry, Path},
        image::Handle,
    },
    window, Color, Event, Point, Rectangle, Renderer, Size, Theme,
};
use std::{sync::OnceLock, time::Instant};

/// How a person's title is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Title {
    Blue,
    Gold,
    /// White on winter blue, with snow falling in it.
    Snow,
}

pub struct Person {
    pub name: &'static str,
    pub title: &'static str,
    pub look: Title,
    /// Their GitHub name and address, as one line.
    pub handle: &'static str,
    pub url: &'static str,
    picture: &'static [u8],
}

pub const PEOPLE: [Person; 3] = [
    Person {
        name: "Mouad",
        title: "The Big Brother",
        look: Title::Blue,
        handle: "@mouad-suuu · github.com/mouad-suuu",
        url: "https://github.com/mouad-suuu",
        picture: include_bytes!("../../assets/mouad.jpg"),
    },
    Person {
        name: "Solarian",
        title: "Minister of Foreign Affairs",
        look: Title::Gold,
        handle: "@SolarianDuck · github.com/SolarianStar",
        url: "https://github.com/SolarianStar",
        picture: include_bytes!("../../assets/solarian.jpg"),
    },
    Person {
        name: "Mohamed Boutrig",
        title: "Sponsor",
        look: Title::Snow,
        handle: "@moboutrig · github.com/moboutrig",
        url: "https://github.com/moboutrig",
        picture: include_bytes!("../../assets/mohamed.jpg"),
    },
];

/// A row's picture and the row's own padding: the view lays the rows out
/// with these.
pub const FACE: f32 = 38.;
pub const PAD_X: f32 = 12.;
pub const PAD_Y: f32 = 9.;

/// The pictures are drawn at twice their size, for sharp screens.
const SHARP: f32 = 2.;

/// Person `i`'s picture, cut round.
pub fn portrait(i: usize) -> Option<Handle> {
    static FACES: [OnceLock<Option<Handle>>; PEOPLE.len()] =
        [const { OnceLock::new() }; PEOPLE.len()];
    FACES
        .get(i)?
        .get_or_init(|| {
            let face = round_face(&PEOPLE[i])?;
            let (w, h) = face.dimensions();
            Some(Handle::from_rgba(w, h, face.into_raw()))
        })
        .clone()
}

/// The colours go on under what's cut away, so the rim stays clean when the
/// picture is scaled.
fn round_face(who: &Person) -> Option<image::RgbaImage> {
    let side = (FACE * SHARP) as u32;
    let mut img = image::load_from_memory(who.picture)
        .ok()?
        .resize_to_fill(side, side, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let middle = side as f32 / 2.;
    for (x, y, p) in img.enumerate_pixels_mut() {
        let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
        let cover = (middle - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
        p[3] = (f32::from(p[3]) * cover).round() as u8;
    }
    Some(img)
}

/// How many flakes fall in the sponsor's title.
const FLAKES: u32 = 18;

/// One snowflake: where it is, its size and how white it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flake {
    x: f32,
    y: f32,
    r: f32,
    white: f32,
}

/// A number from 0 to 1 that's always the same for the same two.
fn unit(i: u32, n: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ n.wrapping_mul(0x85eb_ca6b).rotate_left(13);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297a_2d39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// The flakes after `t` seconds, in a title this big. The near ones are
/// larger, whiter and faster; each starts again from the top, somewhere
/// else, once it's through.
fn flakes(t: f32, width: f32, height: f32) -> impl Iterator<Item = Flake> {
    let lane = height + 4.;
    (0..FLAKES).map(move |i| {
        let near = (i % 3) as usize;
        let fallen = unit(i, 0) * lane + [3.2, 5., 7.5][near] * t.max(0.);
        let lap = (fallen / lane).floor();
        Flake {
            x: unit(i, lap as u32 + 1) * width + 2.2 * (t * 1.1 + i as f32 * 1.7).sin(),
            y: fallen - lap * lane - 2.,
            r: [0.6, 0.9, 1.4][near],
            white: [0.6, 0.85, 0.95][near],
        }
    })
}

/// How far inside a pill (a box with round ends) a point is; under 0 it's
/// outside.
fn in_pill(x: f32, y: f32, width: f32, height: f32) -> f32 {
    let r = height / 2.;
    let dx = ((x - width / 2.).abs() - (width / 2. - r).max(0.)).max(0.);
    r - (dx * dx + (y - r).powi(2)).sqrt()
}

/// Snow falling in a title, and a little of it lying at the bottom. It
/// falls for a few seconds once it's in view, and again under the pointer.
pub struct Snow {
    /// It may fall: not with Reduce motion, nor in a window behind others.
    pub moves: bool,
}

/// How far the snow has fallen.
#[derive(Default)]
pub struct Falling {
    /// Seconds of falling at full speed.
    t: f32,
    /// How fast it falls now, 0 to 1.
    speed: f32,
    /// How long it has been in view and moving.
    age: f32,
    /// The last frame, while it falls.
    last: Option<Instant>,
    kept: canvas::Cache,
}

impl Falling {
    /// It falls by itself for this long, then slows down to rest.
    const LIVELY: f32 = 3.;

    /// Another frame, with the pointer `over` it or not. Whether it needs
    /// one more.
    fn step(&mut self, over: bool, now: Instant) -> bool {
        // A frame that comes late doesn't make it jump.
        let dt = self
            .last
            .map_or(0., |l| now.saturating_duration_since(l).as_secs_f32())
            .min(0.1);
        self.age += dt;
        let falls = over || self.age < Self::LIVELY;
        let to = if falls { 1. } else { 0. };
        self.speed += (to - self.speed) * (1. - (-6. * dt).exp());
        if dt > 0. {
            self.t += self.speed * dt;
            self.kept.clear();
        }
        let more = falls || self.speed > 0.02;
        self.last = more.then_some(now);
        more
    }
}

impl<M> canvas::Program<M> for Snow {
    type State = Falling;

    fn update(
        &self,
        falling: &mut Falling,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        if !self.moves {
            falling.last = None;
            return None;
        }
        let over = cursor.is_over(bounds);
        let more = match event {
            Event::Window(window::Event::RedrawRequested(now)) => falling.step(over, *now),
            // The pointer came over it at rest.
            Event::Mouse(_) => over && falling.last.is_none(),
            _ => false,
        };
        more.then(canvas::Action::request_redraw)
    }

    fn draw(
        &self,
        falling: &Falling,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let snow = falling.kept.draw(renderer, bounds.size(), |frame| {
            draw_snow(frame, bounds.size(), falling.t)
        });
        vec![snow]
    }
}

fn draw_snow(frame: &mut Frame, size: Size, t: f32) {
    let (w, h) = (size.width, size.height);
    if w < 2. || h < 2. {
        return;
    }
    let white = |a: f32| Color { a, ..Color::WHITE };
    for f in flakes(t, w, h) {
        // Nothing of it shows past the title's round ends.
        let inside = (in_pill(f.x, f.y, w, h) / (f.r * 1.7)).clamp(0., 1.);
        if inside <= 0. {
            continue;
        }
        let at = Point::new(f.x, f.y);
        frame.fill(&Path::circle(at, f.r * 1.7), white(0.3 * f.white * inside));
        frame.fill(&Path::circle(at, f.r * 0.85), white(f.white * inside));
    }
    // What has settled: a low drift along the bottom, inside the ends.
    let r = h / 2.;
    let floor = |x: f32| {
        let dx = ((x - w / 2.).abs() - (w / 2. - r).max(0.)).max(0.);
        r + (r * r - dx * dx).max(0.).sqrt()
    };
    let top =
        |x: f32| (h - 2.1 - 0.8 * (x * 0.16).sin() - 0.5 * (x * 0.41 + 1.).sin()).min(floor(x));
    let steps = (w / 2.).ceil() as u32;
    let across = |i: u32| w * i as f32 / steps as f32;
    let drift = Path::new(|b| {
        b.move_to(Point::new(0., floor(0.)));
        for i in 0..=steps {
            b.line_to(Point::new(across(i), top(across(i))));
        }
        for i in (0..=steps).rev() {
            b.line_to(Point::new(across(i), floor(across(i))));
        }
        b.close();
    });
    frame.fill(&drift, white(0.85));
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas::Program as _;
    use std::time::Duration;

    #[test]
    fn the_list_names_three_people_and_the_sponsor_last() {
        assert_eq!(PEOPLE.len(), 3);
        for who in &PEOPLE {
            assert!(who.url.starts_with("https://github.com/"));
            assert!(image::load_from_memory(who.picture).is_ok(), "{}", who.name);
        }
        let last = &PEOPLE[2];
        assert_eq!((last.name, last.title), ("Mohamed Boutrig", "Sponsor"));
        assert_eq!(last.look, Title::Snow);
        assert_eq!(last.url, "https://github.com/moboutrig");
    }

    #[test]
    fn pictures_are_cut_round_with_a_clean_rim() {
        for (i, who) in PEOPLE.iter().enumerate() {
            let face = round_face(who).unwrap();
            let side = face.width();
            assert_eq!(side, (FACE * SHARP) as u32);
            assert_eq!(face.get_pixel(0, 0)[3], 0);
            assert_eq!(face.get_pixel(side / 2, side / 2)[3], 255);
            // The colours go on under what's cut away: no dark rim.
            let whole = image::load_from_memory(who.picture)
                .unwrap()
                .resize_to_fill(side, side, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            assert_eq!(face.get_pixel(0, 0).0[..3], whole.get_pixel(0, 0).0[..3]);
            // Made once.
            assert_eq!(portrait(i).unwrap(), portrait(i).unwrap());
        }
        assert!(portrait(PEOPLE.len()).is_none());
    }

    #[test]
    fn the_snow_falls_for_a_moment_then_only_under_the_pointer() {
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        let bounds = Rectangle::with_size(Size::new(67., 17.));
        let on = mouse::Cursor::Available(Point::new(30., 8.));
        let off = mouse::Cursor::Available(Point::new(30., 80.));
        let tell = |snow: &Snow, f: &mut Falling, event: Event, cursor| {
            let action: Option<canvas::Action<()>> = snow.update(f, &event, bounds, cursor);
            action.is_some()
        };
        let frame = |s: f32| Event::Window(window::Event::RedrawRequested(at(s)));
        let moved = || {
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::ORIGIN,
            })
        };
        let snow = Snow { moves: true };
        let mut f = Falling::default();
        // In view: it asks for frames until it has come to rest.
        let mut s = 0.;
        while tell(&snow, &mut f, frame(s), off) {
            s += 1. / 60.;
            assert!(s < 5., "it never rests");
        }
        assert!(s > Falling::LIVELY && f.t > 2.5, "{s} {}", f.t);
        // At rest nothing moves, and the pointer elsewhere wakes nothing.
        let rests = f.t;
        assert!(!tell(&snow, &mut f, moved(), off));
        assert!(!tell(&snow, &mut f, frame(60.), off));
        assert_eq!(f.t, rests);
        // Over it, it falls on from where it was, and rests again after.
        assert!(tell(&snow, &mut f, moved(), on));
        assert!(tell(&snow, &mut f, frame(61.), on));
        assert!(f.t - rests < 0.01, "no jump");
        for i in 1..60 {
            assert!(tell(&snow, &mut f, frame(61. + i as f32 / 60.), on));
        }
        assert!(f.t > rests + 0.5);
        let left = (0..60)
            .take_while(|i| tell(&snow, &mut f, frame(62. + *i as f32 / 60.), off))
            .count();
        assert!((5..59).contains(&left), "{left}");
        // Reduce motion, or a window behind others: it asks for nothing.
        let still = Snow { moves: false };
        let mut f = Falling::default();
        assert!(!tell(&still, &mut f, frame(0.), on) && !tell(&still, &mut f, moved(), on));
        assert_eq!(f.t, 0.);
    }

    #[test]
    fn snow_keeps_falling_inside_its_title() {
        let (w, h) = (67., 17.);
        let at = |t: f32| flakes(t, w, h).collect::<Vec<_>>();
        assert_eq!(at(3.), at(3.), "the same at the same moment");
        assert_ne!(at(3.), at(3.1));
        for t in [0., 0.4, 7., 250., 9000.] {
            let all = at(t);
            assert_eq!(all.len(), FLAKES as usize);
            for f in &all {
                assert!((-2. ..=h + 2.).contains(&f.y), "{t}: {f:?}");
                assert!((-3. ..=w + 3.).contains(&f.x), "{t}: {f:?}");
            }
            // They're spread over the title, not all in one place.
            let left = all.iter().filter(|f| f.x < w / 2.).count();
            assert!((4..=14).contains(&left), "{t}: {left}");
        }
        // A flake falls, then starts again from the top.
        let (mut fell, mut again) = (0, 0);
        for i in 0..400 {
            let (a, b) = (at(i as f32 * 0.1)[2], at((i + 1) as f32 * 0.1)[2]);
            if b.y > a.y {
                fell += 1;
            } else {
                assert!(b.y < a.y - h, "it only goes up to start again: {a:?} {b:?}");
                again += 1;
            }
        }
        assert!(fell > 300 && again > 5, "{fell} {again}");
        // The title's round ends: its corners are outside, its middle in.
        assert!(in_pill(0.5, 0.5, w, h) < 0. && in_pill(w - 0.5, h - 0.5, w, h) < 0.);
        assert!(in_pill(w / 2., h / 2., w, h) > 8. && in_pill(1., h / 2., w, h) > 0.);
    }
}
