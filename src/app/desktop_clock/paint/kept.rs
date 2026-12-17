//! What the painter keeps from one frame to the next, so the grown island
//! costs less to draw without looking any different: clear layers to draw
//! rows on, the glass under the card (the screen behind frosted and
//! stretched over its shape, tinted, edged and lit), and the senders'
//! faces cut round.
use super::super::{notify::Notice, picture::Picture};
use std::sync::Arc;
use tiny_skia::{IntRect, Mask, Pixmap};

/// How many clear layers are kept for the next frame: enough for the rows
/// of a page sliding in over another without making new ones.
const SPARE: usize = 4;
/// How many cut-out faces are kept: more than the list shows at once.
const FACES: usize = 32;

#[derive(Default)]
pub(super) struct Kept {
    /// Clear layers, ready to draw on.
    spare: Vec<Pixmap>,
    /// The glass last drawn under the card.
    glass: Option<Glass>,
    /// The senders' faces cut round, newest last.
    faces: Vec<Face>,
}

/// The glass under the card, and what it was drawn from: the small
/// blurred screen behind (if any) and how it looked (its shape, colours
/// and light, as bits). The same two make the same picture.
struct Glass {
    backdrop: Option<Pixmap>,
    look: Look,
    out: Pixmap,
}

/// How the glass looks, every number it's drawn from, as bits.
pub(super) type Look = [u32; 16];

/// A notification's picture cut round at one size, with the room for its
/// app's tile taken out.
struct Face {
    key: u64,
    size: u32,
    picture: Arc<Picture>,
    cut: Pixmap,
}

impl Kept {
    /// A clear layer `w × h`: one kept from before when there is one.
    pub(super) fn layer(&mut self, w: u32, h: u32) -> Pixmap {
        match self
            .spare
            .iter()
            .position(|p| p.width() == w && p.height() == h)
        {
            Some(i) => self.spare.swap_remove(i),
            None => Pixmap::new(w.max(1), h.max(1)).unwrap(),
        }
    }

    /// Done with `img`, its drawing all inside `part`: cleared and kept
    /// for the next one.
    pub(super) fn give_back(&mut self, mut img: Pixmap, part: Option<IntRect>) {
        if self.spare.len() >= SPARE {
            return;
        }
        if let Some(p) = part {
            let w = img.width() as usize * 4;
            let (x0, x1) = (p.left() as usize * 4, p.right() as usize * 4);
            for row in
                img.data_mut()[p.top() as usize * w..p.bottom() as usize * w].chunks_exact_mut(w)
            {
                row[x0..x1].fill(0);
            }
        }
        self.spare.push(img);
    }

    /// The glass under the card as drawn last time, when that was over the
    /// same `backdrop` with the same `look`. The backdrop is compared by
    /// its pixels: a new read of a screen that didn't change is the same.
    pub(super) fn glass(&self, backdrop: Option<&Pixmap>, look: &Look) -> Option<Pixmap> {
        let g = self.glass.as_ref()?;
        let same = match (&g.backdrop, backdrop) {
            (Some(a), Some(b)) => {
                a.width() == b.width() && a.height() == b.height() && a.data() == b.data()
            }
            (None, None) => true,
            _ => false,
        };
        (same && g.look == *look).then(|| g.out.clone())
    }

    /// Keep the glass `out`, drawn over `backdrop` with `look`, for next time.
    pub(super) fn keep_glass(&mut self, backdrop: Option<&Pixmap>, look: Look, out: &Pixmap) {
        self.glass = Some(Glass {
            backdrop: backdrop.cloned(),
            look,
            out: out.clone(),
        });
    }

    /// `n`'s picture cut round at `size`: `make` cuts it the first time.
    pub(super) fn face(
        &mut self,
        n: &Notice,
        picture: &Arc<Picture>,
        size: f32,
        make: impl FnOnce() -> Option<Pixmap>,
    ) -> Option<&Pixmap> {
        let (key, size) = (n.key(), size.to_bits());
        // The same notification keeps its picture; holding it here keeps
        // the comparison honest.
        let at = self
            .faces
            .iter()
            .position(|f| f.key == key && f.size == size && Arc::ptr_eq(&f.picture, picture));
        let at = match at {
            Some(i) => i,
            None => {
                if self.faces.len() >= FACES {
                    self.faces.remove(0);
                }
                self.faces.push(Face {
                    key,
                    size,
                    picture: picture.clone(),
                    cut: make()?,
                });
                self.faces.len() - 1
            }
        };
        self.faces.get(at).map(|f| &f.cut)
    }
}

/// The box round every pixel of `img` that isn't clear, or None when it's
/// all clear.
pub(super) fn part(img: &Pixmap) -> Option<IntRect> {
    inked(img.data(), img.width() as usize, 4)
}

/// The box round every point of `mask` that lets anything through.
pub(super) fn mask_part(mask: &Mask) -> Option<IntRect> {
    inked(mask.data(), mask.width() as usize, 1)
}

/// The box round every pixel of an image `w` pixels wide, `bpp` bytes each,
/// with a byte that isn't zero.
fn inked(data: &[u8], w: usize, bpp: usize) -> Option<IntRect> {
    let stride = w * bpp;
    let rows = || data.chunks_exact(stride);
    let top = rows().position(|r| first_ink(r).is_some())?;
    let bottom = data.len() / stride - rows().rev().position(|r| first_ink(r).is_some())?;
    let (mut left, mut right) = (stride, 0);
    for row in rows().skip(top).take(bottom - top) {
        // Only what's left of the box so far, and right of it.
        if let Some(i) = first_ink(&row[..left]) {
            left = i;
        }
        if let Some(i) = last_ink(&row[right..]) {
            right += i + 1;
        }
    }
    IntRect::from_ltrb(
        (left / bpp) as i32,
        top as i32,
        right.div_ceil(bpp) as i32,
        bottom as i32,
    )
}

/// Where the first byte that isn't zero is, looking 16 at a time.
fn first_ink(bytes: &[u8]) -> Option<usize> {
    let (chunks, rest) = bytes.as_chunks::<16>();
    for (n, c) in chunks.iter().enumerate() {
        if u128::from_ne_bytes(*c) != 0 {
            return c.iter().position(|&b| b != 0).map(|i| n * 16 + i);
        }
    }
    let at = chunks.len() * 16;
    rest.iter().position(|&b| b != 0).map(|i| at + i)
}

/// Where the last byte that isn't zero is, looking 16 at a time.
fn last_ink(bytes: &[u8]) -> Option<usize> {
    let (rest, chunks) = bytes.as_rchunks::<16>();
    for (n, c) in chunks.iter().enumerate().rev() {
        if u128::from_ne_bytes(*c) != 0 {
            let start = rest.len() + n * 16;
            return c.iter().rposition(|&b| b != 0).map(|i| start + i);
        }
    }
    rest.iter().rposition(|&b| b != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drawn_part_is_the_box_round_everything_drawn() {
        let mut img = Pixmap::new(97, 41).unwrap();
        assert_eq!(part(&img), None);
        let dot = |img: &mut Pixmap, x: usize, y: usize| {
            let i = (y * 97 + x) * 4;
            img.data_mut()[i + 3] = 1;
        };
        dot(&mut img, 50, 20);
        assert_eq!(part(&img), IntRect::from_xywh(50, 20, 1, 1));
        // Across chunk edges, and at the very ends of a row.
        for (x, y) in [(3, 7), (96, 30), (0, 12), (17, 40)] {
            dot(&mut img, x, y);
        }
        assert_eq!(part(&img), IntRect::from_ltrb(0, 7, 97, 41));

        // Cleared and kept, it comes back clear.
        let mut kept = Kept::default();
        let p = part(&img);
        kept.give_back(img, p);
        let again = kept.layer(97, 41);
        assert!(again.data().iter().all(|&b| b == 0));
        assert_eq!(
            kept.layer(97, 41).width(),
            97,
            "a new one when none is left"
        );

        let mut mask = Mask::new(30, 10).unwrap();
        assert_eq!(mask_part(&mask), None);
        mask.data_mut()[3 * 30 + 29] = 9;
        mask.data_mut()[8 * 30 + 4] = 9;
        assert_eq!(mask_part(&mask), IntRect::from_ltrb(4, 3, 30, 9));
    }

    #[test]
    fn the_glass_is_drawn_again_only_when_it_or_the_screen_behind_changes() {
        let mut kept = Kept::default();
        let mut backdrop = Pixmap::new(4, 3).unwrap();
        backdrop.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        let look = [7; 16];
        let out = Pixmap::new(30, 12).unwrap();
        assert!(kept.glass(Some(&backdrop), &look).is_none());
        kept.keep_glass(Some(&backdrop), look, &out);
        // A new read of the same screen: the same glass.
        let read_again = backdrop.clone();
        assert!(kept.glass(Some(&read_again), &look).is_some());
        let mut moved = look;
        moved[3] = 8;
        assert!(
            kept.glass(Some(&backdrop), &moved).is_none(),
            "the shape moved"
        );
        assert!(kept.glass(None, &look).is_none(), "no glass now");
        backdrop.data_mut()[5] = 99;
        assert!(
            kept.glass(Some(&backdrop), &look).is_none(),
            "the screen behind changed"
        );
        kept.keep_glass(None, look, &out);
        assert!(kept.glass(None, &look).is_some());
    }
}
