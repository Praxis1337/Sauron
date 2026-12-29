//! The pill's own glass: what's behind it, frosted, and when that's read
//! again. Docked, it's the wallpaper under GNOME's top bar, which hides the
//! desktop's clock as black would; read again only when the wallpaper or the
//! pill's place changes. Floating, it's the screen behind, as for the cards,
//! followed at a slower pace: the pill is always there.
use super::{
    desktop::{glass, Desktop},
    pace::{overlap, GlassPace},
    pointer::Rect,
};
use crate::app::desktop_clock::{
    behind::{Behind, Frost, Frosting},
    dconf::Changed,
    model::PILL_W,
    wallpaper::{Wallpaper, WALLPAPER_RECHECK},
};
use std::time::{Duration, Instant};
use x11rb::protocol::xproto::Window;

/// While the first wallpaper is being read, how often the pill looks
/// whether it's in, and for how long: it's black until then.
const FIRST_LOOK: Duration = Duration::from_millis(50);
const FIRST_FOR: Duration = Duration::from_secs(4);

/// The least between two looks at it.
const FRAME: Duration = Duration::from_millis(16);

/// What the glass was last read for: when one of these changes, it's read
/// again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    /// The pill window's corner on the monitor, and its height.
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) h: i32,
    pub(super) docked: bool,
}

pub(super) struct PillGlass {
    behind: Option<Behind>,
    wallpaper: Wallpaper,
    /// GNOME's settings for the wallpaper changed.
    changed: [Changed; 2],
    /// The place and the wallpaper it was read for; None before the first
    /// read, and while a card is over the pill.
    at: Option<(Place, u64)>,
    frost: Option<Frost>,
    reads: u32,
    pace: GlassPace,
    /// When the wallpaper's settings are next looked at anyway.
    next_look: Instant,
    came_up: Instant,
}

impl PillGlass {
    pub(super) fn new(
        d: &Desktop,
        wallpaper: &Wallpaper,
        changed: &[Changed; 2],
        now: Instant,
    ) -> Self {
        Self {
            behind: Behind::new(&d.c, wallpaper, (d.w, d.h)),
            wallpaper: wallpaper.clone(),
            changed: changed.clone(),
            at: None,
            frost: None,
            reads: 0,
            pace: GlassPace::pill(now),
            next_look: now,
            came_up: now,
        }
    }

    /// The glass as last read. None: the pill is black.
    pub(super) fn frost(&self) -> Option<&Frost> {
        self.frost.as_ref()
    }

    /// Read it again if it's due, the pill at `place`, leaving the windows
    /// in `skip` out. Something is moving: only a change of place counts.
    /// True when the pill must be drawn again.
    pub(super) fn keep_up(
        &mut self,
        d: &Desktop,
        skip: &[Window],
        place: Place,
        moving: bool,
        now: Instant,
    ) -> bool {
        let size = (d.w.max(1) as u32, d.h.max(1) as u32);
        // Both are taken: one change may touch the two.
        let said = self.changed.each_ref().map(|c| c.take() == Some(true));
        if said.contains(&true) {
            self.wallpaper.changed(size, now);
        } else if now >= self.next_look {
            self.next_look = now + WALLPAPER_RECHECK;
            let _ = self.wallpaper.get(size, now);
        }
        let at = (place, self.wallpaper.version());
        let why = match self.at {
            Some(was) if was == at => {
                let due = (!place.docked && !moving).then(|| self.pace.due(now));
                let Some(why) = due.flatten() else {
                    return false;
                };
                Some(why)
            }
            _ => None,
        };
        self.at = Some(at);
        let area = around(place, (d.w, d.h));
        let picture = if place.docked {
            if let Some(b) = &mut self.behind {
                b.stop(&d.c);
            }
            let b = self.behind.as_ref();
            b.and_then(|b| b.frost_wallpaper(area, Frosting::DARK))
        } else {
            glass(&mut self.behind, d, skip, area, Frosting::DARK)
        };
        let from = (area.0 - place.x, area.1 - place.y, area.2, area.3);
        let new = picture.filter(|p| {
            let same = |f: &Frost| f.picture == *p && f.area == from;
            !self.frost.as_ref().is_some_and(same)
        });
        let why = why.unwrap_or(super::pace::GlassRead::Poll);
        self.pace.read(now, why, new.is_some());
        let Some(picture) = new else {
            return false;
        };
        self.reads = self.reads.wrapping_add(1).max(1);
        self.frost = Some(Frost {
            picture,
            area: from,
            read: self.reads,
        });
        true
    }

    /// A card is over the pill, or it's off screen: nothing is followed,
    /// and the glass is read anew once it's back. It keeps its picture, for
    /// the card to grow out of.
    pub(super) fn rest(&mut self, d: &Desktop) {
        if self.at.take().is_some() {
            if let Some(b) = &mut self.behind {
                b.stop(&d.c);
            }
        }
    }

    /// A window changed at `damage`, from the monitor's corner.
    pub(super) fn damaged(&mut self, damage: Rect, (mw, mh): (i32, i32)) {
        if let Some((place, _)) = self.at.filter(|(p, _)| !p.docked) {
            if overlap(damage, around(place, (mw, mh))).is_some() {
                self.pace.damaged();
            }
        }
    }

    /// When the loop should next wake for it, if it should.
    pub(super) fn next(&self, now: Instant) -> Option<Instant> {
        let (place, _) = self.at?;
        if self.frost.is_none() && now.saturating_duration_since(self.came_up) < FIRST_FOR {
            return Some(now + FIRST_LOOK);
        }
        // Overdue while something moves: no sooner than the next frame.
        (!place.docked).then(|| self.pace.next().max(now + FRAME))
    }
}

/// What the glass is read from: the pill's window and as far around it as
/// the blur reaches, kept on a monitor `mw × mh`.
fn around(p: Place, (mw, mh): (i32, i32)) -> Rect {
    let reach = Frosting::DARK.reach();
    let (left, top) = ((p.x - reach).max(0), (p.y - reach).max(0));
    let right = (p.x + PILL_W + reach).min(mw).max(left);
    let bottom = (p.y + p.h + reach).min(mh).max(top);
    (left, top, right - left, bottom - top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glass_is_read_around_the_pill_and_on_the_monitor() {
        let at = |x, y, h| Place {
            x,
            y,
            h,
            docked: false,
        };
        let full = (1920, 1080);
        assert_eq!(Frosting::DARK.reach(), 93);
        // In the open: the blur's reach on every side.
        assert_eq!(
            around(at(700, 500, 38), full),
            (607, 407, PILL_W + 186, 38 + 186)
        );
        // Docked: from the monitor's top.
        assert_eq!(around(at(730, 2, 28), full), (637, 0, PILL_W + 186, 123));
        // In a corner: never past the edges, where there's nothing to read.
        let (x, y, w, h) = around(at(1920 - PILL_W, 1042, 38), full);
        assert_eq!((x + w, y + h), full);
        // Off a tiny monitor: empty, not negative.
        let (_, _, w, h) = around(at(900, 900, 38), (300, 200));
        assert_eq!((w, h), (0, 0));
    }
}
