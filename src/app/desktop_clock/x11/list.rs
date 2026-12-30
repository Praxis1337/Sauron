//! The notification list card's motion: groups and notifications sliding
//! off or coming in, folding, swipes, the Do not disturb line; and the list
//! as drawn and clicked.
use crate::app::desktop_clock::{
    island::ease,
    model::Privacy,
    notify::{Group, Notice, Tray},
    paint,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// How long a notification takes to slide off the list, one just come
/// stays lit, a group takes to fold or unfold, one swiped not far enough
/// takes to spring back, and the Do not disturb line to come or go.
const GO: Duration = Duration::from_millis(420);
const COME: Duration = Duration::from_millis(1600);
const UNFOLD: Duration = Duration::from_millis(380);
const SNAP: Duration = Duration::from_millis(260);
const DND_LINE: Duration = Duration::from_millis(300);
/// How far right a notification must be swiped to go, and how far the
/// pointer moves before a press is a swipe and not a click.
pub(super) const SWIPE_AWAY: f32 = 110.;
pub(super) const SWIPE_START: i16 = 6;
/// How far one turn of the wheel scrolls the list.
pub(super) const WHEEL: f32 = 56.;

/// How far along something is that started `at` and takes `span`, from 0
/// to 1.
fn progress(now: Instant, at: Instant, span: Duration) -> f32 {
    (now.saturating_duration_since(at).as_secs_f32() / span.as_secs_f32()).clamp(0., 1.)
}

/// A press on a notification in the list: which, where the press began
/// (root x) and its time; how far right it's been dragged, and whether it
/// moved enough to be a swipe rather than a click.
pub(super) struct Press {
    pub(super) key: u64,
    pub(super) x: i16,
    pub(super) time: u32,
    pub(super) dx: f32,
    pub(super) moved: bool,
}

/// What on the list card is moving, and how far along it is.
#[derive(Default)]
pub(super) struct ListMotion {
    going: Vec<(u64, f32)>,
    coming: Vec<(u64, f32)>,
    unfold: Vec<(String, f32)>,
    swipe: Option<(u64, f32)>,
    dnd_line: f32,
}

/// The list card's moving parts, from when each started.
#[derive(Default)]
pub(super) struct ListMoves {
    /// Notifications sliding off, and just come: by key, since when.
    pub(super) going: Vec<(u64, Instant)>,
    pub(super) coming: Vec<(u64, Instant)>,
    /// Groups folding or unfolding: which app, opening, since when.
    pub(super) unfolding: Vec<(String, bool, Instant)>,
    /// A notification held down, until the button comes up.
    pub(super) press: Option<Press>,
    /// One springing back from a swipe too short: its key, from how far,
    /// since when.
    pub(super) snap: Option<(u64, f32, Instant)>,
    /// Do not disturb as last seen, and since when.
    pub(super) dnd: (bool, Option<Instant>),
}

impl ListMoves {
    pub(super) fn now(&self, now: Instant) -> ListMotion {
        let swipe = match (&self.press, self.snap) {
            (Some(p), _) if p.moved => Some((p.key, p.dx)),
            (_, Some((key, dx, at))) => Some((key, dx * (1. - ease(progress(now, at, SNAP))))),
            _ => None,
        };
        let line = self.dnd.1.map_or(1., |at| progress(now, at, DND_LINE));
        ListMotion {
            going: self
                .going
                .iter()
                .map(|(k, at)| (*k, progress(now, *at, GO)))
                .collect(),
            coming: self
                .coming
                .iter()
                .map(|(k, at)| (*k, progress(now, *at, COME)))
                .collect(),
            unfold: self
                .unfolding
                .iter()
                .map(|(app, opening, at)| {
                    let p = progress(now, *at, UNFOLD);
                    (app.clone(), if *opening { p } else { 1. - p })
                })
                .collect(),
            swipe,
            dnd_line: if self.dnd.0 { line } else { 1. - line },
        }
    }

    pub(super) fn moving(&self) -> bool {
        !self.going.is_empty()
            || !self.coming.is_empty()
            || !self.unfolding.is_empty()
            || self.snap.is_some()
            || self.dnd.1.is_some()
    }

    /// Send the one with this key off the list: sliding, or at once.
    pub(super) fn go(&mut self, tray: &mut Tray, key: u64, now: Instant, motion: bool) {
        if !motion {
            tray.remove(key, now);
        } else if !self.going.iter().any(|(k, _)| *k == key) {
            self.going.push((key, now));
        }
    }

    /// Clear all: these go, all at once, sliding or at once. Only these: one
    /// that comes while they slide off stays.
    pub(super) fn go_all(&mut self, tray: &mut Tray, keys: &[u64], now: Instant, motion: bool) {
        for &key in keys {
            self.go(tray, key, now, motion);
        }
    }

    /// Let go of what's done moving; the notifications and groups done
    /// sliding off go from the list.
    pub(super) fn settle(&mut self, tray: &mut Tray, now: Instant) {
        self.going.retain(|(key, at)| {
            let gone = now.saturating_duration_since(*at) >= GO;
            if gone {
                tray.remove(*key, now);
            }
            !gone
        });
        self.coming
            .retain(|(_, at)| now.saturating_duration_since(*at) < COME);
        self.unfolding
            .retain(|(.., at)| now.saturating_duration_since(*at) < UNFOLD);
        if self
            .snap
            .is_some_and(|(.., at)| now.saturating_duration_since(at) >= SNAP)
        {
            self.snap = None;
        }
        if self
            .dnd
            .1
            .is_some_and(|at| now.saturating_duration_since(at) >= DND_LINE)
        {
            self.dnd.1 = None;
        }
    }
}

/// The list card as drawn and clicked now.
pub(super) fn list_of<'a>(
    tray: &'a Tray,
    groups: &'a [Group],
    mv: &'a ListMotion,
    hover: Option<paint::NoteHit>,
    scroll: f32,
    privacy: &'a Privacy,
) -> paint::List<'a> {
    paint::List {
        items: &tray.list,
        groups,
        open: &tray.open,
        unfold: &mv.unfold,
        leaving: &[],
        going: &mv.going,
        coming: &mv.coming,
        full: &tray.full,
        swipe: mv.swipe,
        scroll,
        dnd_line: mv.dnd_line,
        hover,
        wall: std::time::SystemTime::now(),
        privacy,
    }
}

/// The notification at a group's place and its own in the group.
pub(super) fn note_at(
    tray: &Tray,
    groups: &[Group],
    (i, j): (usize, usize),
) -> Option<Arc<Notice>> {
    let k = *groups.get(i)?.items.get(j)?;
    tray.list.get(k).cloned()
}

/// The list card's groups, and the list laid out as drawn now.
pub(super) fn laid_list(
    fonts: &mut paint::Fonts,
    tray: &Tray,
    moves: &ListMoves,
    hover: Option<paint::NoteHit>,
    scroll: f32,
    privacy: &Privacy,
    now: Instant,
) -> (Vec<Group>, paint::Laid) {
    let groups = tray.groups();
    let laid = {
        let mv = moves.now(now);
        let list = list_of(tray, &groups, &mv, hover, scroll, privacy);
        paint::list_layout(fonts, &list)
    };
    (groups, laid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_all_takes_only_what_was_there_when_clicked() {
        let now = Instant::now();
        let (mut tray, mut moves) = (Tray::default(), ListMoves::default());
        tray.add(Notice::example("Mail", "One", ""), now, true);
        tray.add(Notice::example("Chat", "Two", ""), now, true);
        let keys: Vec<u64> = tray.list.iter().map(|n| n.key()).collect();
        moves.go_all(&mut tray, &keys, now, true);
        // One comes while they slide off: it stays.
        let late = Notice::example("Chat", "Three", "");
        let late_key = late.key();
        tray.add(late, now + Duration::from_millis(100), true);
        moves.settle(&mut tray, now + GO);
        let left: Vec<u64> = tray.list.iter().map(|n| n.key()).collect();
        assert_eq!(left, [late_key]);
        assert!(!moves.moving());
        // Without motion they go at once.
        moves.go_all(&mut tray, &left, now, false);
        assert!(tray.list.is_empty());
    }

    #[test]
    fn the_unfolded_list_stays_unfolded_as_one_goes() {
        let now = Instant::now();
        let (mut tray, mut moves) = (Tray::default(), ListMoves::default());
        for i in 0..8 {
            tray.add(Notice::example("Chat", &i.to_string(), ""), now, true);
        }
        let mut fonts = paint::Fonts::new();
        let none = Privacy::default();
        let mut shown = |tray: &Tray, moves: &ListMoves, at| {
            let laid = laid_list(&mut fonts, tray, moves, None, 0., &none, at).1;
            laid.groups[0].notes.len()
        };
        assert_eq!(shown(&tray, &moves, now), 4);
        // Show more, as serve does it; then the x on the newest.
        let group = tray.groups()[0].app.clone();
        tray.toggle_group(&group);
        assert_eq!(shown(&tray, &moves, now), 8);
        let key = tray.list[0].key();
        moves.go(&mut tray, key, now, true);
        assert_eq!(shown(&tray, &moves, now + GO / 2), 8, "sliding off");
        moves.settle(&mut tray, now + GO);
        assert_eq!(tray.list.len(), 7);
        assert_eq!(shown(&tray, &moves, now + GO), 7, "the rest stay on show");
    }
}
