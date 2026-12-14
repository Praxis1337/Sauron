//! The timer on the top bar as an island: a capsule that springs to fit what
//! it shows and, like one shape, grows into a short alert, then folds back.
//! Pure state and timing, so it can be tested; the drawing is in `paint` and
//! the windows in `x11`.
use std::time::{Duration, Instant};

/// How long a short alert stays before the island folds back.
pub const ALERT_FOR: Duration = Duration::from_millis(2600);
/// How tall an alert grows, and the card the island grows into on a click.
/// The window they grow in is a little bigger, so the spring can overshoot.
pub const ALERT_H: f32 = 38.;
pub const CARD: (f32, f32) = (336., 184.);
pub const GROWN_H: i32 = 196;
pub const GROWN_W: i32 = 960;

/// Something worth a moment of the island's attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    /// The idle reminder is counting down (stays while it lasts).
    Idle,
    /// The week's goal was just reached.
    Goal,
    /// Today's share of the goal was just reached.
    Today,
}

/// What the island is grown into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Compact,
    Alert(Alert),
    /// Grown into the week's card on a click.
    Card,
}

/// A rounded rectangle's size, from the island's top. `x`: how far its
/// middle is from the window's middle (with the clock on it, the capsule
/// leans right of the screen's centre).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub x: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// Springs past the end a little and settles: CSS's
/// `cubic-bezier(.3, 1.5, .55, 1)`, close enough.
pub fn spring(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let (c1, c3) = (1.3_f32, 2.3_f32);
    1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2)
}

/// Eases out without overshoot.
pub fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

fn secs(now: Instant, at: Instant) -> f32 {
    now.saturating_duration_since(at).as_secs_f32()
}

pub struct Island {
    /// The capsule's width: moving from, to, and since when.
    width: (f32, f32, Instant),
    /// When the island started: the gauge's surface and the pulse keep
    /// time from here.
    pub content_at: Instant,
    alert: Option<(Alert, Instant)>,
    /// The last week left and whether today's target was met, to see a change.
    last: Option<(u64, bool)>,
    /// The grown shape: what it is now, what it was, from which shape, since when.
    pub mode: Mode,
    pub was: Mode,
    from: Shape,
    pub since: Instant,
}

impl Island {
    pub fn new(now: Instant) -> Self {
        Self {
            width: (0., 0., now),
            content_at: now,
            alert: None,
            last: None,
            mode: Mode::Compact,
            was: Mode::Compact,
            from: Shape {
                x: 0.,
                w: 0.,
                h: 0.,
                r: 0.,
            },
            since: now.checked_sub(Duration::from_secs(5)).unwrap_or(now),
        }
    }

    /// The capsule's width now. Without motion it jumps.
    pub fn width(&self, now: Instant, motion: bool) -> f32 {
        let (from, to, at) = self.width;
        if !motion || from == 0. {
            return to;
        }
        from + (to - from) * spring(secs(now, at) / 0.5)
    }

    /// Aim for a new width; the capsule springs there from where it is.
    pub fn aim(&mut self, to: f32, now: Instant, motion: bool) {
        if (to - self.width.1).abs() < 0.5 {
            return;
        }
        let from = if self.width.1 == 0. {
            0.
        } else {
            self.width(now, motion)
        };
        self.width = (from, to, now);
    }

    /// Look at the latest totals: an alert starts when the week's goal or
    /// today's target is newly met. The first look only remembers.
    pub fn notice(&mut self, left: u64, today_done: bool, now: Instant) {
        if let Some((was_left, was_done)) = self.last {
            if was_left > 0 && left == 0 {
                self.alert = Some((Alert::Goal, now));
            } else if !was_done && today_done {
                self.alert = Some((Alert::Today, now));
            }
        }
        self.last = Some((left, today_done));
    }

    /// The alert to show now, if any. The idle countdown wins over the rest.
    pub fn alert(&self, idle: bool, now: Instant) -> Option<Alert> {
        if idle {
            return Some(Alert::Idle);
        }
        self.alert
            .filter(|(_, at)| now.saturating_duration_since(*at) < ALERT_FOR)
            .map(|(a, _)| a)
    }

    /// Timings of a change, as (delay, length) for the width and the
    /// height: the card opens wide first, then tall.
    fn timing(&self) -> ((f32, f32), (f32, f32)) {
        match (self.was, self.mode) {
            (_, Mode::Card) => ((0., 0.42), (0.14, 0.6)),
            (Mode::Card, _) => ((0.06, 0.42), (0., 0.4)),
            _ => ((0., 0.5), (0.08, 0.55)),
        }
    }

    /// The grown shape now, springing from where it was to `to`.
    pub fn shape(&self, to: Shape, now: Instant, motion: bool) -> Shape {
        if !motion {
            return to;
        }
        let ((wd, wl), (hd, hl)) = self.timing();
        let t = secs(now, self.since);
        let sw = spring((t - wd) / wl);
        let sh = spring((t - hd) / hl);
        let f = self.from;
        Shape {
            x: f.x + (to.x - f.x) * sw,
            w: f.w + (to.w - f.w) * sw,
            h: (f.h + (to.h - f.h) * sh).max(8.),
            r: f.r + (to.r - f.r) * ease((t - hd) / hl),
        }
    }

    /// Grow into `mode`, starting from the shape it has now.
    pub fn set_mode(&mut self, mode: Mode, current: Shape, now: Instant) {
        if mode != self.mode {
            self.from = current;
            self.was = self.mode;
            self.mode = mode;
            self.since = now;
        }
    }

    /// Finish the change now: no folding back on screen.
    pub fn settle(&mut self) {
        self.since = self
            .since
            .checked_sub(Duration::from_secs(5))
            .unwrap_or(self.since);
    }

    /// Whether the grown shape is still moving to where it's going.
    pub fn morphing(&self, now: Instant, motion: bool) -> bool {
        motion && secs(now, self.since) < 0.8
    }

    /// Whether the grown window should be on screen: grown, or folding back.
    pub fn grown(&self, now: Instant, motion: bool) -> bool {
        self.mode != Mode::Compact || self.morphing(now, motion)
    }

    /// How far the content of `mode` has come in (1) or gone (0): what's
    /// arriving fades and sharpens in after a beat, what's leaving goes quickly.
    pub fn layer(&self, mode: Mode, now: Instant, motion: bool) -> f32 {
        if !motion {
            return if mode == self.mode { 1. } else { 0. };
        }
        let t = secs(now, self.since);
        if mode == self.mode {
            ease((t - 0.12) / 0.3)
        } else if mode == self.was {
            1. - ease(t / 0.16)
        } else {
            0.
        }
    }

    /// How far row `i` of the card has come in: one after another.
    pub fn row(&self, i: usize, now: Instant, motion: bool) -> f32 {
        if self.mode != Mode::Card {
            return self.layer(Mode::Card, now, motion);
        }
        if !motion {
            return 1.;
        }
        ease((secs(now, self.since) - 0.16 - 0.06 * i as f32) / 0.4)
    }

    /// Whether anything is still moving: the width, the fade, the grown
    /// shape, or an alert running out.
    pub fn moving(&self, now: Instant, motion: bool) -> bool {
        motion && (secs(now, self.width.2) < 0.55 || self.morphing(now, motion))
            || self
                .alert
                .is_some_and(|(_, at)| secs(now, at) < ALERT_FOR.as_secs_f32() + 0.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_island_springs_past_its_new_width_and_settles() {
        let now = Instant::now();
        let mut i = Island::new(now);
        i.aim(120., now, true);
        assert_eq!(i.width(now, true), 120., "the first width is taken at once");
        i.aim(200., now, true);
        let mid = i.width(now + Duration::from_millis(300), true);
        assert!(mid > 200., "it overshoots on the way ({mid})");
        assert_eq!(i.width(now + Duration::from_secs(1), true), 200.);
        assert!(i.moving(now + Duration::from_millis(100), true));
        assert!(!i.moving(now + Duration::from_secs(1), true));
        // Without motion it jumps.
        i.aim(150., now, false);
        assert_eq!(i.width(now, false), 150.);
    }

    #[test]
    fn alerts_start_on_a_change_and_fold_back() {
        let now = Instant::now();
        let mut i = Island::new(now);
        // Already met when the clock starts: nothing to announce.
        i.notice(0, true, now);
        assert_eq!(i.alert(false, now), None);
        let mut i = Island::new(now);
        i.notice(600, false, now);
        i.notice(600, true, now);
        assert_eq!(i.alert(false, now), Some(Alert::Today));
        i.notice(0, true, now);
        assert_eq!(i.alert(false, now), Some(Alert::Goal));
        assert_eq!(i.alert(true, now), Some(Alert::Idle), "idle wins");
        assert_eq!(i.alert(false, now + ALERT_FOR), None);
    }

    #[test]
    fn an_alert_grows_from_the_capsule_and_folds_back() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let capsule = Shape {
            x: 40.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let banner = Shape {
            x: 0.,
            w: 260.,
            h: ALERT_H,
            r: ALERT_H / 2.,
        };
        assert!(!i.grown(now, true));
        i.set_mode(Mode::Alert(Alert::Goal), capsule, now);
        assert!(i.grown(now, true));
        assert_eq!(
            i.shape(banner, now, true),
            capsule,
            "it starts as the capsule"
        );
        let early = i.shape(banner, now + Duration::from_millis(60), true);
        assert!(early.h < capsule.h + 1., "the height follows a beat later");
        let later = now + Duration::from_secs(1);
        assert_eq!(i.shape(banner, later, true), banner);
        assert_eq!(i.layer(Mode::Alert(Alert::Goal), later, true), 1.);
        // Folding back, then gone.
        i.set_mode(Mode::Compact, banner, later);
        assert!(i.grown(later + Duration::from_millis(300), true));
        assert!(!i.grown(later + Duration::from_secs(1), true));
        // Without motion every change is instant.
        i.set_mode(Mode::Alert(Alert::Idle), capsule, later);
        assert_eq!(i.shape(banner, later, false), banner);
    }

    #[test]
    fn the_card_grows_from_the_capsule_wide_first_then_tall() {
        let now = Instant::now();
        let mut i = Island::new(now);
        let capsule = Shape {
            x: 60.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let card = Shape {
            x: 60.,
            w: CARD.0,
            h: CARD.1,
            r: 24.,
        };
        i.set_mode(Mode::Card, capsule, now);
        assert_eq!(
            i.shape(card, now, true),
            capsule,
            "it starts as the capsule"
        );
        let early = i.shape(card, now + Duration::from_millis(150), true);
        let wide = (early.w - capsule.w) / (card.w - capsule.w);
        let tall = (early.h - capsule.h) / (card.h - capsule.h);
        assert!(wide > tall, "width leads ({wide} vs {tall})");
        assert_eq!(i.row(0, now + Duration::from_millis(100), true), 0.);
        let later = now + Duration::from_secs(1);
        assert_eq!(i.shape(card, later, true), card);
        assert_eq!(i.row(3, later, true), 1.);
        i.set_mode(Mode::Compact, card, later);
        assert!(!i.grown(later + Duration::from_secs(1), true));
    }
}
