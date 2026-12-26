//! The cover of what's playing, from one song to the next: the last song's
//! stays until the next one's is read (or can't be), so nothing flashes in
//! between, and a few downloaded ones are kept, so going back is instant.
//! Pure state and timing, apart from the players, so it can be tested. Also
//! the three colours a cover's light is made of.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tiny_skia::Pixmap;

type Rgb = [u8; 3];

/// How long the last song's cover stays while the next one's is read.
const READS_FOR: Duration = Duration::from_millis(2500);
/// And while the next song has no cover's address: some players give it a
/// moment after the title.
const ADDRESS_IN: Duration = Duration::from_millis(1200);
/// How many downloaded covers are kept.
const KEPT: usize = 6;

/// A cover, small, its colour for the bars, and those of its light.
#[derive(Clone)]
pub struct Cover {
    pub pix: Pixmap,
    pub tone: Rgb,
    pub tones: [Rgb; 3],
}

#[derive(Default)]
pub struct Covers {
    /// The player they're of.
    player: String,
    /// The address of the song's cover.
    url: Option<String>,
    /// Each cover asked for has a number: one read for an older song (it
    /// changed meanwhile) is dropped.
    job: u64,
    shown: Option<(u64, Cover)>,
    /// The one shown is the last song's, and until when it may stay.
    until: Option<Instant>,
    kept: VecDeque<(String, u64, Cover)>,
}

impl Covers {
    /// `player`'s song has its cover at `url`. Returns the cover to read,
    /// with its number.
    pub fn want(&mut self, player: &str, url: Option<&str>, now: Instant) -> Option<(String, u64)> {
        let same = self.player == player;
        if same && self.url.as_deref() == url {
            return None;
        }
        if !same {
            // Never one player's cover on another's song.
            self.player = player.to_owned();
            self.shown = None;
        }
        self.url = url.map(str::to_owned);
        self.job += 1;
        let stays = |wait| self.shown.is_some().then_some(now + wait);
        let Some(url) = url else {
            self.until = stays(ADDRESS_IN);
            return None;
        };
        if let Some((_, job, cover)) = self.kept.iter().find(|(u, ..)| u == url) {
            self.shown = Some((*job, cover.clone()));
            self.until = None;
            return None;
        }
        self.until = stays(READS_FOR);
        Some((url.to_owned(), self.job))
    }

    /// Cover number `job` was read, or couldn't be. Whether what's shown
    /// changed.
    pub fn read(&mut self, job: u64, cover: Option<Cover>) -> bool {
        if job != self.job {
            return false;
        }
        self.until = None;
        // A file may be written over with the next song's cover: only an
        // address on the web always means the same one.
        if let Some((url, cover)) = self.url.as_ref().zip(cover.as_ref()) {
            if url.starts_with("https://") {
                self.kept.push_back((url.clone(), job, cover.clone()));
                if self.kept.len() > KEPT {
                    self.kept.pop_front();
                }
            }
        }
        self.shown = cover.map(|c| (job, c));
        true
    }

    /// Time going by: the last song's cover stayed long enough. Whether
    /// what's shown changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let over = self.until.is_some_and(|at| now >= at);
        if over {
            self.until = None;
            self.shown = None;
        }
        over
    }

    /// When [`Self::tick`] next has something to do.
    pub fn next(&self) -> Option<Instant> {
        self.until
    }

    /// The cover to show, with its number.
    pub fn shown(&self) -> Option<(u64, &Cover)> {
        self.shown.as_ref().map(|(job, c)| (*job, c))
    }

    /// Whether the one shown is still the last song's.
    pub fn waiting(&self) -> bool {
        self.until.is_some()
    }
}

/// The three colours of a cover's light, the most telling first: those
/// that take the most of it and are far enough from each other.
pub fn tones(pixels: impl Iterator<Item = [u8; 3]>) -> Option<[Rgb; 3]> {
    // Alike colours together: 8 steps of red, green and blue.
    let mut boxes = vec![([0f32; 3], 0f32); 512];
    for p in pixels {
        let at = p.iter().fold(0, |at, v| at * 8 + usize::from(*v >> 5));
        let [r, g, b] = p.map(f32::from);
        let chroma = (r.max(g).max(b) - r.min(g).min(b)) / 255.;
        // Colourful pixels count for more than greys.
        let w = 0.08 + chroma;
        let (sum, weight) = &mut boxes[at];
        for (s, v) in sum.iter_mut().zip([r, g, b]) {
            *s += v * w;
        }
        *weight += w;
    }
    let boxes: Vec<([f32; 3], f32)> = boxes
        .into_iter()
        .filter(|(_, w)| *w > 0.)
        .map(|(sum, w)| (sum.map(|s| s / w), w))
        .collect();
    let all: f32 = boxes.iter().map(|(_, w)| w).sum();
    let heaviest = |a: &(f32, [f32; 3]), b: &(f32, [f32; 3])| a.0.total_cmp(&b.0);
    let first = boxes
        .iter()
        .map(|(c, w)| (*w, *c))
        .max_by(heaviest)
        .map(|(_, c)| c)?;
    let mut out = vec![first];
    while out.len() < 3 {
        let far = |c: &[f32; 3]| {
            out.iter()
                .map(|o| {
                    let d: f32 = o.iter().zip(c).map(|(a, b)| (a - b) * (a - b)).sum();
                    d.sqrt()
                })
                .fold(f32::MAX, f32::min)
        };
        let next = boxes
            .iter()
            .filter(|(c, w)| far(c) > 60. && *w > all * 0.02)
            .map(|(c, w)| (w * far(c), *c))
            .max_by(heaviest);
        match next {
            Some((_, c)) => out.push(c),
            // All one colour: its neighbours, for the light to move in.
            None => {
                let near = beside(rounded(out[0]));
                let n = out.len();
                out.push(near[n].map(f32::from));
            }
        }
    }
    Some([rich(out[0]), rich(out[1]), rich(out[2])])
}

/// Colour `t` and two beside it: the light of a song without a cover.
pub fn beside(t: Rgb) -> [Rgb; 3] {
    let [r, g, b] = t.map(f32::from);
    let toward = |o: [f32; 3]| {
        let c = [r, g, b];
        rounded(std::array::from_fn(|i| c[i] + (o[i] - c[i]) * 0.35))
    };
    [t, toward([b, r, g]), toward([g, b, r])]
}

fn rounded(c: [f32; 3]) -> Rgb {
    c.map(|v| v.round().clamp(0., 255.) as u8)
}

/// A little richer, and neither too dark nor too bright to shine.
fn rich(c: [f32; 3]) -> Rgb {
    let grey = (c[0] + c[1] + c[2]) / 3.;
    let c = c.map(|v| (grey + (v - grey) * 1.25).max(0.));
    let top = c.iter().copied().fold(1., f32::max);
    let to = top.clamp(150., 230.);
    rounded(c.map(|v| v * to / top))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(v: u8) -> Cover {
        let mut pix = Pixmap::new(1, 1).unwrap();
        pix.data_mut().copy_from_slice(&[v, v, v, 255]);
        Cover {
            pix,
            tone: [v; 3],
            tones: [[v; 3]; 3],
        }
    }

    /// The colour of the cover shown.
    fn seen(c: &Covers) -> Option<u8> {
        c.shown().map(|(_, c)| c.tone[0])
    }

    #[test]
    fn the_last_cover_stays_until_the_next_is_read() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut c = Covers::default();
        let (_, a) = c.want("p", Some("https://x/a"), t0).unwrap();
        assert_eq!(seen(&c), None);
        assert!(!c.waiting(), "nothing to keep");
        assert!(c.read(a, Some(cover(1))));
        assert_eq!(seen(&c), Some(1));
        assert!(c.want("p", Some("https://x/a"), ms(10)).is_none());
        let (_, b) = c.want("p", Some("https://x/b"), ms(1000)).unwrap();
        assert!(c.waiting());
        assert_eq!(seen(&c), Some(1));
        assert!(!c.tick(ms(2000)));
        // An older one coming late is dropped.
        assert!(!c.read(a, Some(cover(9))));
        assert!(c.read(b, Some(cover(2))));
        assert_eq!((seen(&c), c.waiting(), c.next()), (Some(2), false, None));
        // Back to the first: known already, with the same number.
        assert!(c.want("p", Some("https://x/a"), ms(3000)).is_none());
        assert_eq!(c.shown().map(|(n, c)| (n, c.tone[0])), Some((a, 1)));
        assert!(!c.waiting());
    }

    #[test]
    fn a_cover_that_never_comes_makes_way() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let ready = || {
            let mut c = Covers::default();
            let (_, a) = c.want("p", Some("https://x/a"), t0).unwrap();
            c.read(a, Some(cover(1)));
            c
        };
        // Too slow: it makes way, and the new one still shows once read.
        let mut c = ready();
        let (_, b) = c.want("p", Some("https://x/b"), t0).unwrap();
        assert_eq!(c.next(), Some(t0 + READS_FOR));
        assert!(!c.tick(ms(2499)));
        assert!(c.tick(ms(2500)));
        assert!(!c.tick(ms(2501)), "once");
        assert_eq!((seen(&c), c.next()), (None, None));
        assert!(c.read(b, Some(cover(2))));
        assert_eq!(seen(&c), Some(2));
        // It can't be read.
        let mut c = ready();
        let (_, b) = c.want("p", Some("https://x/b"), t0).unwrap();
        assert!(c.read(b, None));
        assert_eq!((seen(&c), c.waiting()), (None, false));
        // No address, then one a moment later.
        let mut c = ready();
        assert!(c.want("p", None, t0).is_none());
        assert_eq!(seen(&c), Some(1));
        assert!(c.want("p", Some("https://x/b"), ms(500)).is_some());
        assert!(!c.tick(ms(1300)));
        // None at all.
        let mut c = ready();
        c.want("p", None, t0);
        assert!(c.tick(t0 + ADDRESS_IN));
        assert_eq!(seen(&c), None);
        // Another player's song never has this one's.
        let mut c = ready();
        assert!(c.want("q", Some("https://x/b"), t0).is_some());
        assert_eq!((seen(&c), c.waiting()), (None, false));
    }

    #[test]
    fn only_addresses_on_the_web_are_kept_and_only_a_few() {
        let t0 = Instant::now();
        let mut c = Covers::default();
        for i in 0..20u8 {
            let url = format!("https://x/{i}");
            let (_, job) = c.want("p", Some(&url), t0).unwrap();
            c.read(job, Some(cover(i)));
        }
        assert_eq!(c.kept.len(), KEPT);
        assert!(c.want("p", Some("https://x/0"), t0).is_some());
        let mut c = Covers::default();
        for url in ["file:///a", "file:///b"] {
            let (_, job) = c.want("p", Some(url), t0).unwrap();
            c.read(job, Some(cover(1)));
        }
        assert!(c.want("p", Some("file:///a"), t0).is_some(), "read again");
    }

    #[test]
    fn a_cover_s_light_has_its_three_colours() {
        let of = |parts: &[([u8; 3], usize)]| {
            tones(parts.iter().flat_map(|(c, n)| std::iter::repeat_n(*c, *n))).unwrap()
        };
        // Mostly grey, with red, blue and a speck of green: the greys give
        // way, and the speck is too little to count.
        let t = of(&[
            ([90, 90, 90], 300),
            ([200, 40, 40], 400),
            ([40, 60, 200], 200),
            ([20, 220, 20], 3),
        ]);
        assert!(t[0][0] > 150 && t[0][1] < 80, "red first: {t:?}");
        assert!(t[1][2] > 150 && t[1][0] < 80, "then blue: {t:?}");
        assert!(t.iter().all(|c| c[1] < 200), "no green: {t:?}");
        // One colour: that one and two beside it.
        let t = of(&[([200, 60, 30], 100)]);
        assert!(t[0][0] > 150);
        assert!(t[0] != t[1] && t[1] != t[2], "{t:?}");
        // Black and white have a light too, never black.
        for grey in [0, 255] {
            let t = of(&[([grey; 3], 50)]);
            assert!(t.iter().all(|c| c.iter().all(|v| *v <= 230)), "{t:?}");
        }
        assert!(tones(std::iter::empty()).is_none());
    }
}
