//! The pointer on the music: the strip that grows out of the pill's Now
//! zone when the pointer rests there, the seek bar and the volume held and
//! dragged, the wheel, and the speaker's mute. Pure state and timing, apart
//! from X11, so it can be tested: the event loop tells it what the pointer
//! did and sends the player what it answers.
//!
//! - A press on a bar holds it until the button is let go (X11's own grab
//!   for a press keeps the motion and the release coming, wherever the
//!   pointer goes): it follows the pointer, clamped to the bar's ends.
//! - The seek is sent once, on release, and shown at once: the player's own
//!   position counts again once it agrees, or after a moment.
//! - The volume is sent while it's dragged, at most ten times a second, and
//!   its last value on release. The value set is shown until the player
//!   reports it, or a moment passes: an older value coming back (the
//!   player catching up) never moves the knob back.
use crate::app::desktop_clock::{
    island::Mode,
    media::{Command, Player, Playing},
    model::Frame,
    paint::{bar_px, Bar, MediaHit, MediaUi, StripHit, Zone},
};
use std::time::{Duration, Instant};

/// How long the pointer rests on the pill's Now zone before the strip grows.
pub(super) const DWELL: Duration = Duration::from_millis(220);
/// How long the pointer is off the strip before it folds back.
pub(super) const LEAVE: Duration = Duration::from_millis(350);
/// The volume is sent at most this often while it changes.
const SEND_EVERY: Duration = Duration::from_millis(100);
/// How long the volume set is shown over the player's own, at most, once
/// it's left alone (a player that ignores it then shows its own again).
const ECHO: Duration = Duration::from_millis(1500);
/// How close the player's volume must be to the one set to agree.
const AGREE: f32 = 0.01;
/// How long a seek is shown over the player's position at most, and how
/// close the player must come to agree.
const SEEK_HOLD: Duration = Duration::from_secs(2);
const SEEK_AGREE: Duration = Duration::from_secs(1);
/// The volume the player said before one was set isn't its answer to it: it
/// counts as one only after this long.
const STALE: Duration = Duration::from_millis(200);
/// One turn of the wheel: 5% of the volume.
const STEP: f32 = 0.05;
/// How long the level shows after a turn of the wheel.
const LEVEL_FOR: Duration = Duration::from_millis(1100);
/// A drag is drawn at most this often.
const FRAME: Duration = Duration::from_millis(16);
/// A muted player comes back to this without a level to come back to.
const UNMUTE: f32 = 0.5;

/// A bar held: which, where along it (0 to 1), and how what it shows looks
/// last drawn (to draw again only when that changes).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grab {
    bar: Bar,
    frac: f32,
    /// The bar's length in pixels, and the track's length for a seek.
    px: f32,
    length: Duration,
}

impl Grab {
    /// What the bar shows: the knob's pixel, and the time's second.
    fn shows(&self) -> (i32, u64) {
        (
            (self.frac * self.px).round() as i32,
            self.length.mul_f32(self.frac).as_secs(),
        )
    }
}

/// Whether the pill's Now zone shows the music (its bars): nothing timed
/// is there instead, so a click on it opens the media card.
pub(super) fn now_is_music(frame: &Frame, playing: bool) -> bool {
    playing && frame.live.is_none() && frame.focus.is_none()
}

/// The card a click on the pill's `zone` opens: Day and Status the Today
/// card, Now the Focus timer's card when it shows the timer, or else the
/// player's.
pub(super) fn pill_card(zone: Option<Zone>, focus_shown: bool, playing: bool) -> Mode {
    match zone {
        Some(Zone::Now) if focus_shown => Mode::Focus,
        Some(Zone::Now) if playing => Mode::Media,
        _ => Mode::Card,
    }
}

/// A click while the strip folds back over the pill: on one of the pill's
/// zones (`zone`) it's a click on the pill, and opens that zone's card;
/// anywhere else it was on what's left of the strip, the music.
pub(super) fn folding_click(zone: Option<Zone>, focus_shown: bool, playing: bool) -> Mode {
    match zone {
        None => Mode::Media,
        z => pill_card(z, focus_shown, playing),
    }
}

/// What a click on the card or the strip does: what the player is told,
/// whether the card closes or opens, and which side a new track comes in
/// from.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Pressed {
    pub(super) send: Option<Command>,
    pub(super) close: bool,
    pub(super) open: bool,
    /// The player's app comes up.
    pub(super) app: bool,
    pub(super) swap: Option<f32>,
}

#[derive(Debug, Default)]
pub(super) struct MediaCtl {
    grab: Option<Grab>,
    /// The player all this is about.
    player: String,
    /// The volume set, and when, shown until the player agrees.
    volume: Option<(f32, Instant)>,
    /// The last volume sent, and when; one waiting its turn.
    sent: Option<(f32, Instant)>,
    waiting: Option<f32>,
    /// The volume before mute.
    unmuted: Option<f32>,
    /// The point just seeked to, and when, shown until the player agrees.
    seek: Option<(Duration, Instant)>,
    /// Until when the level shows: in the pill (a turn on it), or on the
    /// slider.
    level_until: Option<(Instant, bool)>,
    /// The strip: since when the pointer rests on the Now zone, whether
    /// it's out, since when the pointer is off it.
    dwell: Option<Instant>,
    strip: bool,
    off_since: Option<Instant>,
    /// A drag to draw, and when one last was.
    redraw: bool,
    drawn_at: Option<Instant>,
}

impl MediaCtl {
    /// The bar held, if one is.
    pub(super) fn grabbing(&self) -> Option<Bar> {
        self.grab.map(|g| g.bar)
    }

    /// A press on `bar`, `frac` along it, `px` long: it's held, if the
    /// player lets it be moved. The volume follows at once.
    pub(super) fn press(
        &mut self,
        bar: Bar,
        frac: f32,
        px: f32,
        md: &Playing,
        now: Instant,
    ) -> Option<Command> {
        let length = match bar {
            Bar::Seek if md.can_seek => md.length?,
            Bar::Volume if md.volume.is_some() => Duration::ZERO,
            _ => return None,
        };
        self.grab = Some(Grab {
            bar,
            frac: frac.clamp(0., 1.),
            px,
            length,
        });
        self.redraw = true;
        match bar {
            Bar::Volume => self.set_volume(frac, now),
            Bar::Seek => None,
        }
    }

    /// A press of the first button on the open media card, on `hit`.
    pub(super) fn card_press(
        &mut self,
        hit: Option<MediaHit>,
        md: &Playing,
        players: &[Player],
        now: Instant,
    ) -> Pressed {
        let send = |c: Command| Pressed {
            send: Some(c),
            ..Pressed::default()
        };
        match hit {
            Some(MediaHit::Toggle) => send(Command::Toggle),
            Some(MediaHit::Previous) if md.can_prev => Pressed {
                swap: Some(-1.),
                ..send(Command::Previous)
            },
            Some(MediaHit::Next) if md.can_next => Pressed {
                swap: Some(1.),
                ..send(Command::Next)
            },
            Some(MediaHit::Seek(f)) => Pressed {
                send: self.press(Bar::Seek, f, bar_px(Bar::Seek), md, now),
                ..Pressed::default()
            },
            Some(MediaHit::Volume(f)) => Pressed {
                send: self.press(Bar::Volume, f, bar_px(Bar::Volume), md, now),
                ..Pressed::default()
            },
            Some(MediaHit::Mute) => Pressed {
                send: self.mute(md, now),
                ..Pressed::default()
            },
            // The name under the title, or the chip of the player shown:
            // its app. Another's chip shows that one first.
            Some(MediaHit::App) => Pressed {
                app: true,
                ..Pressed::default()
            },
            Some(MediaHit::Player(i)) if players.get(i).is_some_and(|p| p.name == md.player) => {
                Pressed {
                    app: true,
                    ..Pressed::default()
                }
            }
            Some(MediaHit::Player(i) | MediaHit::More(i)) => Pressed {
                send: players.get(i).map(|p| Command::Pick(p.name.clone())),
                ..Pressed::default()
            },
            Some(MediaHit::Close) => Pressed {
                close: true,
                ..Pressed::default()
            },
            _ => Pressed::default(),
        }
    }

    /// A press of the first button on the strip, on `hit`: a button, or
    /// the card.
    pub(super) fn strip_press(&mut self, hit: Option<StripHit>, md: &Playing) -> Pressed {
        let send = |c: Command| Pressed {
            send: Some(c),
            ..Pressed::default()
        };
        match hit {
            Some(StripHit::Open) => {
                self.close_strip();
                Pressed {
                    open: true,
                    ..Pressed::default()
                }
            }
            Some(StripHit::Toggle) => send(Command::Toggle),
            Some(StripHit::Previous) if md.can_prev => Pressed {
                swap: Some(-1.),
                ..send(Command::Previous)
            },
            Some(StripHit::Next) if md.can_next => Pressed {
                swap: Some(1.),
                ..send(Command::Next)
            },
            _ => Pressed::default(),
        }
    }

    /// The pointer moved, held: the bar follows it.
    pub(super) fn drag(&mut self, frac: f32, now: Instant) -> Option<Command> {
        let g = self.grab.as_mut()?;
        let was = g.shows();
        g.frac = frac.clamp(0., 1.);
        self.redraw |= g.shows() != was;
        match g.bar {
            Bar::Volume => self.set_volume(frac, now),
            Bar::Seek => None,
        }
    }

    /// The button let go (at `frac`, when known): the seek goes to the
    /// player now, once; the volume's last value, if it's still waiting.
    pub(super) fn release(&mut self, frac: Option<f32>, now: Instant) -> Option<Command> {
        let mut g = self.grab.take()?;
        if let Some(f) = frac {
            g.frac = f.clamp(0., 1.);
        }
        self.redraw = true;
        match g.bar {
            Bar::Seek => {
                let to = g.length.mul_f32(g.frac);
                self.seek = Some((to, now));
                Some(Command::Seek(to))
            }
            Bar::Volume => {
                let set = self.set_volume(g.frac, now);
                set.or_else(|| self.waiting.take().map(|v| self.send(v, now)))
            }
        }
    }

    /// The bar let go of without a word to the player (the card closed).
    pub(super) fn cancel(&mut self) {
        if self.grab.take().is_some() {
            self.redraw = true;
        }
    }

    /// One turn of the wheel: the volume up or down 5%, on a 5% step. On
    /// the pill it also shows its level there a moment.
    pub(super) fn wheel(
        &mut self,
        up: bool,
        md: &Playing,
        on_pill: bool,
        now: Instant,
    ) -> Option<Command> {
        let v = self.volume(md)?;
        let to = ((v + if up { STEP } else { -STEP }) / STEP).round() * STEP;
        self.level_until = Some((now + LEVEL_FOR, on_pill));
        // A turn on the pill isn't the pointer resting there.
        if on_pill {
            self.dwell = None;
        }
        self.redraw = true;
        self.set_volume(to, now)
    }

    /// The speaker: mute, or back to the level before.
    pub(super) fn mute(&mut self, md: &Playing, now: Instant) -> Option<Command> {
        let v = self.volume(md)?;
        let to = if v > 0. {
            self.unmuted = Some(v);
            0.
        } else {
            self.unmuted.take().filter(|v| *v > 0.).unwrap_or(UNMUTE)
        };
        self.redraw = true;
        self.set_volume(to, now)
    }

    /// A new volume: shown at once, sent now or once a moment has gone by
    /// since the last.
    fn set_volume(&mut self, v: f32, now: Instant) -> Option<Command> {
        let v = v.clamp(0., 1.);
        if self.volume.is_none_or(|(was, _)| was != v) {
            self.redraw = true;
        }
        self.volume = Some((v, now));
        match self.sent {
            // Already sent, a moment ago.
            Some((s, at)) if s == v && now.saturating_duration_since(at) < ECHO => {
                self.waiting = None;
                None
            }
            Some((_, at)) if now.saturating_duration_since(at) < SEND_EVERY => {
                self.waiting = Some(v);
                None
            }
            _ => Some(self.send(v, now)),
        }
    }

    fn send(&mut self, v: f32, now: Instant) -> Command {
        self.sent = Some((v, now));
        self.waiting = None;
        Command::Volume(f64::from(v))
    }

    /// Time going by: a volume that waited its turn is sent, the strip
    /// grows or folds, what was set gives way to the player's own once it
    /// agrees or a moment passes. Returns what to send, and whether
    /// anything shown changed.
    pub(super) fn tick(&mut self, md: Option<&Playing>, now: Instant) -> (Option<Command>, bool) {
        let mut changed = false;
        let Some(md) = md else {
            // Nothing playing: nothing of this shows.
            changed = self.grab.is_some() || self.strip || self.level_until.is_some();
            *self = Self::default();
            return (None, changed);
        };
        // Another player: the volume set for the last one isn't its.
        if self.player != md.player {
            if !self.player.is_empty() {
                changed |= self.volume.is_some();
                self.volume = None;
                self.sent = None;
                self.waiting = None;
                self.unmuted = None;
            }
            self.player.clone_from(&md.player);
        }
        let send = match (self.waiting, self.sent) {
            (Some(v), Some((_, at))) if now.saturating_duration_since(at) >= SEND_EVERY => {
                Some(self.send(v, now))
            }
            (Some(v), None) => Some(self.send(v, now)),
            _ => None,
        };
        // The volume set holds while it's held, or waits to be sent; then
        // until the player says the same, or a moment passes.
        if let Some((v, at)) = self.volume.filter(|_| !self.volume_held()) {
            let agrees = md.volume.is_some_and(|r| (r as f32 - v).abs() < AGREE)
                && now.saturating_duration_since(at) >= STALE;
            if agrees || now.saturating_duration_since(at) >= ECHO {
                self.volume = None;
                changed |= !agrees;
            }
        }
        if let Some((to, at)) = self.seek.filter(|_| self.grab.is_none()) {
            let shown = seek_shown(to, at, md, now);
            let agrees = shown.abs_diff(md.position(now)) < SEEK_AGREE;
            if agrees || now.saturating_duration_since(at) >= SEEK_HOLD {
                self.seek = None;
                changed |= !agrees;
            }
        }
        if self.level_until.is_some_and(|(until, _)| now >= until) {
            self.level_until = None;
            changed = true;
        }
        if self
            .dwell
            .is_some_and(|at| now.saturating_duration_since(at) >= DWELL)
        {
            self.dwell = None;
            self.strip = true;
            self.off_since = None;
            changed = true;
        }
        if self.strip
            && self
                .off_since
                .is_some_and(|at| now.saturating_duration_since(at) >= LEAVE)
        {
            self.close_strip();
            changed = true;
        }
        (send, changed)
    }

    /// Whether a drag is to be drawn now: it changed what it shows, and
    /// the last frame was long enough ago.
    pub(super) fn frame_due(&mut self, now: Instant) -> bool {
        let due = self.redraw
            && self
                .drawn_at
                .is_none_or(|at| now.saturating_duration_since(at) >= FRAME);
        if due {
            self.redraw = false;
            self.drawn_at = Some(now);
        }
        due
    }

    /// Whether the volume set stays shown however long ago it was set: its
    /// bar is held, or it waits to be sent.
    fn volume_held(&self) -> bool {
        self.grab.is_some_and(|g| g.bar == Bar::Volume) || self.waiting.is_some()
    }

    /// When something here next changes on its own. What [`Self::tick`]
    /// leaves alone while a bar is held has no time: one gone by would
    /// wake the loop over and over.
    pub(super) fn next(&self) -> Option<Instant> {
        [
            self.waiting.and(self.sent).map(|(_, at)| at + SEND_EVERY),
            self.volume
                .filter(|_| !self.volume_held())
                .map(|(_, at)| at + ECHO),
            self.seek
                .filter(|_| self.grab.is_none())
                .map(|(_, at)| at + SEEK_HOLD),
            self.level_until.map(|(until, _)| until),
            self.dwell.map(|at| at + DWELL),
            self.off_since.filter(|_| self.strip).map(|at| at + LEAVE),
            self.drawn_at.filter(|_| self.redraw).map(|at| at + FRAME),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The volume shown: where it's held, or the one just set, or the
    /// player's. None when the player has none.
    pub(super) fn volume(&self, md: &Playing) -> Option<f32> {
        let reported = md.volume? as f32;
        Some(match self.grab {
            Some(g) if g.bar == Bar::Volume => g.frac,
            _ => self.volume.map_or(reported, |(v, _)| v),
        })
    }

    /// Where the track is shown, when it isn't where the player says: the
    /// point held, or the one just seeked to.
    pub(super) fn position(&self, md: &Playing, now: Instant) -> Option<Duration> {
        match (self.grab, self.seek) {
            (Some(g), _) if g.bar == Bar::Seek => Some(g.length.mul_f32(g.frac)),
            (_, Some((to, at))) => Some(seek_shown(to, at, md, now)),
            _ => None,
        }
    }

    /// The level shown in the pill, in percent, a moment after a turn of
    /// the wheel on it.
    pub(super) fn pill_level(&self, md: Option<&Playing>, now: Instant) -> Option<u8> {
        let (until, on_pill) = self.level_until?;
        let v = self.volume(md?)?;
        (on_pill && now < until).then(|| (v * 100.).round() as u8)
    }

    /// What the card and the strip show of all this.
    pub(super) fn ui(&self, md: Option<&Playing>, now: Instant) -> MediaUi {
        let Some(md) = md else {
            return MediaUi::default();
        };
        MediaUi {
            position: self.position(md, now),
            grab: self.grabbing(),
            volume: self.volume(md),
            level: self
                .level_until
                .is_some_and(|(until, on_pill)| !on_pill && now < until),
            strip_hover: None,
        }
    }

    /// The pointer on the pill's Now zone while it shows the music, or not:
    /// resting there a moment brings the strip out.
    pub(super) fn on_now(&mut self, on: bool, now: Instant) {
        if !on {
            self.dwell = None;
        } else if !self.strip && self.dwell.is_none() {
            self.dwell = Some(now);
        }
    }

    /// Whether the strip is out.
    pub(super) fn strip(&self) -> bool {
        self.strip
    }

    /// The pointer over the strip (or the pill under it), or off it: off a
    /// moment, it folds back.
    pub(super) fn over_strip(&mut self, over: bool, now: Instant) {
        if over {
            self.off_since = None;
        } else if self.strip {
            self.off_since.get_or_insert(now);
        }
    }

    /// The strip folds back (the card opened, something else came).
    pub(super) fn close_strip(&mut self) {
        self.strip = false;
        self.dwell = None;
        self.off_since = None;
    }
}

/// Where a seek to `to` sent at `at` is now: it moves on while playing.
fn seek_shown(to: Duration, at: Instant, md: &Playing, now: Instant) -> Duration {
    let p = if md.playing {
        to + now.saturating_duration_since(at)
    } else {
        to
    };
    md.length.map_or(p, |l| p.min(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t0: Instant, n: u64) -> Instant {
        t0 + Duration::from_millis(n)
    }

    /// A volume to a thousandth, to compare.
    fn r(v: Option<f32>) -> Option<f32> {
        v.map(|v| (v * 1000.).round() / 1000.)
    }

    fn volume(c: Option<Command>) -> Option<f64> {
        match c {
            Some(Command::Volume(v)) => Some((v * 1000.).round() / 1000.),
            None => None,
            c => panic!("not a volume: {c:?}"),
        }
    }

    #[test]
    fn a_click_on_the_pill_opens_its_zones_card() {
        assert_eq!(pill_card(Some(Zone::Day), false, true), Mode::Card);
        assert_eq!(pill_card(Some(Zone::Status), false, true), Mode::Card);
        assert_eq!(pill_card(None, false, true), Mode::Card);
        assert_eq!(pill_card(Some(Zone::Now), false, true), Mode::Media);
        assert_eq!(pill_card(Some(Zone::Now), true, true), Mode::Focus);
        assert_eq!(pill_card(Some(Zone::Now), false, false), Mode::Card);
    }

    #[test]
    fn a_click_while_the_strip_folds_goes_where_it_lands() {
        // On the pill's clock while the strip folds: the Today card, as
        // without the strip; on its bars, the player.
        assert_eq!(folding_click(Some(Zone::Day), false, true), Mode::Card);
        assert_eq!(folding_click(Some(Zone::Status), false, true), Mode::Card);
        assert_eq!(folding_click(Some(Zone::Now), false, true), Mode::Media);
        // Off the pill, on what's left of the strip: the music.
        assert_eq!(folding_click(None, false, true), Mode::Media);
    }

    #[test]
    fn a_seek_drag_sends_one_seek_on_release() {
        let t0 = Instant::now();
        let md = Playing::example(t0);
        let mut c = MediaCtl::default();
        assert_eq!(c.press(Bar::Seek, 0.25, 300., &md, t0), None);
        assert_eq!(c.grabbing(), Some(Bar::Seek));
        // Along the bar, off it, past its end: nothing goes to the player,
        // and the bar shows where the pointer is (clamped).
        for (i, f) in [0.3, 0.5, 1.7, -0.4, 0.8].into_iter().enumerate() {
            assert_eq!(c.drag(f, ms(t0, 10 * i as u64)), None);
        }
        let length = md.length.unwrap();
        assert_eq!(c.position(&md, ms(t0, 60)), Some(length.mul_f32(0.8)));
        // The player's own reports don't move it while it's held.
        let sent = c.release(Some(0.75), ms(t0, 100));
        assert_eq!(sent, Some(Command::Seek(length.mul_f32(0.75))));
        assert_eq!(c.grabbing(), None);
        assert_eq!(c.release(Some(0.2), ms(t0, 120)), None, "only once");
        // Shown there at once, moving on as it plays, until the player
        // agrees or a moment passes.
        let shown = c.position(&md, ms(t0, 600)).unwrap();
        assert_eq!(shown, length.mul_f32(0.75) + Duration::from_millis(500));
        assert_eq!(c.tick(Some(&md), ms(t0, 600)), (None, false));
        assert!(c.position(&md, ms(t0, 600)).is_some());
        assert_eq!(c.tick(Some(&md), ms(t0, 2200)), (None, true));
        assert_eq!(c.position(&md, ms(t0, 2200)), None);
    }

    #[test]
    fn a_seek_shows_until_the_player_agrees() {
        let t0 = Instant::now();
        // 72 s into 223.
        let md = Playing::example(t0);
        let length = md.length.unwrap();
        let mut c = MediaCtl::default();
        // A seek to where the player already is: it agrees at once.
        let here = md.position(t0).as_secs_f32() / length.as_secs_f32();
        c.press(Bar::Seek, here, 300., &md, t0);
        c.release(None, t0);
        assert_eq!(c.tick(Some(&md), ms(t0, 50)), (None, false));
        assert_eq!(c.position(&md, ms(t0, 50)), None);
    }

    #[test]
    fn players_without_seeking_or_volume_take_no_drag() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        md.can_seek = false;
        md.volume = None;
        let mut c = MediaCtl::default();
        assert_eq!(c.press(Bar::Seek, 0.5, 300., &md, t0), None);
        assert_eq!(c.press(Bar::Volume, 0.5, 100., &md, t0), None);
        assert_eq!(c.grabbing(), None);
        assert_eq!(c.release(Some(0.5), t0), None);
        assert_eq!(c.wheel(true, &md, false, t0), None);
        assert_eq!(c.mute(&md, t0), None);
        assert_eq!(c.volume(&md), None);
        assert_eq!(c.ui(Some(&md), t0).volume, None);
        // No length: nothing to seek in either.
        let mut md = Playing::example(t0);
        md.length = None;
        assert_eq!(c.press(Bar::Seek, 0.5, 300., &md, t0), None);
        assert_eq!(c.grabbing(), None);
    }

    #[test]
    fn the_volume_is_sent_at_most_ten_times_a_second_and_its_last_value() {
        let t0 = Instant::now();
        let md = Playing::example(t0);
        let mut c = MediaCtl::default();
        let mut sent = Vec::new();
        sent.extend(volume(c.press(Bar::Volume, 0.2, 100., &md, t0)));
        // A drag, a motion every 8 ms for 400 ms, the loop ticking between.
        for i in 1..=50u64 {
            let now = ms(t0, i * 8);
            sent.extend(volume(c.drag(0.2 + 0.01 * i as f32, now)));
            sent.extend(volume(c.tick(Some(&md), now).0));
        }
        sent.extend(volume(c.release(Some(0.7), ms(t0, 405))));
        assert_eq!(sent.first(), Some(&0.2), "the press, at once");
        assert_eq!(sent.last(), Some(&0.7), "the last, on release");
        assert!(sent.len() <= 1 + 4 + 1, "throttled: {sent:?}");
        assert!(sent.len() >= 4, "still live while dragged: {sent:?}");
        // The knob stayed under the pointer all along.
        assert_eq!(r(c.volume(&md)), Some(0.7));
        // Nothing more waits.
        assert_eq!(c.tick(Some(&md), ms(t0, 600)).0, None);
    }

    #[test]
    fn an_old_volume_coming_back_never_moves_the_knob_back() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        md.volume = Some(0.2);
        let mut c = MediaCtl::default();
        c.press(Bar::Volume, 0.3, 100., &md, t0);
        c.drag(0.6, ms(t0, 150));
        c.tick(Some(&md), ms(t0, 150));
        // The player catches up with the first value: an echo.
        md.volume = Some(0.3);
        c.tick(Some(&md), ms(t0, 200));
        assert_eq!(c.volume(&md), Some(0.6), "held: the pointer's");
        c.release(Some(0.6), ms(t0, 250));
        md.volume = Some(0.3);
        c.tick(Some(&md), ms(t0, 400));
        assert_eq!(c.volume(&md), Some(0.6), "let go: the value set");
        // The player says the same: its own counts again.
        md.volume = Some(0.6);
        assert_eq!(c.tick(Some(&md), ms(t0, 500)), (None, false));
        md.volume = Some(0.55);
        assert_eq!(r(c.volume(&md)), Some(0.55));
        // A player that ignores it: its own shows again after a moment.
        md.volume = Some(0.2);
        c.wheel(true, &md, false, ms(t0, 3000));
        assert_eq!(r(c.volume(&md)), Some(0.25));
        c.tick(Some(&md), ms(t0, 3500));
        assert_eq!(r(c.volume(&md)), Some(0.25));
        assert!(c.tick(Some(&md), ms(t0, 4600)).1);
        assert_eq!(r(c.volume(&md)), Some(0.2));
    }

    #[test]
    fn down_and_back_up_never_starts_from_an_old_reading() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        md.volume = Some(0.5);
        let mut c = MediaCtl::default();
        c.tick(Some(&md), t0);
        c.wheel(false, &md, true, t0);
        c.wheel(true, &md, true, ms(t0, 120));
        // The player still says the 50% from before both: no answer yet.
        c.tick(Some(&md), ms(t0, 130));
        md.volume = Some(0.45);
        c.tick(Some(&md), ms(t0, 140));
        assert_eq!(r(c.volume(&md)), Some(0.5));
        c.wheel(true, &md, true, ms(t0, 260));
        assert_eq!(r(c.volume(&md)), Some(0.55));
    }

    #[test]
    fn one_player_s_volume_never_goes_to_another() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        md.volume = Some(0.5);
        let mut c = MediaCtl::default();
        c.tick(Some(&md), t0);
        c.wheel(true, &md, false, t0);
        c.wheel(true, &md, false, ms(t0, 20));
        md.player = "org.mpris.MediaPlayer2.vlc".into();
        md.volume = Some(0.2);
        assert_eq!(c.tick(Some(&md), ms(t0, 200)), (None, true));
        assert_eq!(r(c.volume(&md)), Some(0.2));
    }

    #[test]
    fn the_speaker_mutes_and_brings_the_level_back() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        md.volume = Some(0.65);
        let mut c = MediaCtl::default();
        assert_eq!(volume(c.mute(&md, t0)), Some(0.));
        assert_eq!(r(c.volume(&md)), Some(0.));
        md.volume = Some(0.);
        let later = ms(t0, 500);
        assert_eq!(volume(c.mute(&md, later)), Some(0.65));
        // At 0 with no level before: half.
        let mut c = MediaCtl::default();
        assert_eq!(volume(c.mute(&md, t0)), Some(0.5));
        // A click soon after another waits its turn, then goes.
        let mut c = MediaCtl::default();
        md.volume = Some(0.4);
        c.mute(&md, t0);
        assert_eq!(c.mute(&md, ms(t0, 30)), None);
        assert_eq!(r(c.volume(&md)), Some(0.4));
        assert_eq!(volume(c.tick(Some(&md), ms(t0, 100)).0), Some(0.4));
    }

    #[test]
    fn the_wheel_steps_five_percent_and_stays_in_range() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        md.volume = Some(0.53);
        let mut c = MediaCtl::default();
        assert_eq!(
            volume(c.wheel(true, &md, false, t0)),
            Some(0.6),
            "onto a step"
        );
        let mut c = MediaCtl::default();
        assert_eq!(volume(c.wheel(false, &md, false, t0)), Some(0.5));
        md.volume = Some(0.98);
        let mut c = MediaCtl::default();
        assert_eq!(volume(c.wheel(true, &md, false, t0)), Some(1.));
        md.volume = Some(0.02);
        let mut c = MediaCtl::default();
        assert_eq!(volume(c.wheel(false, &md, false, t0)), Some(0.));
        // Quick turns add up, from what's shown, not what the player said.
        md.volume = Some(0.5);
        let mut c = MediaCtl::default();
        let mut t = t0;
        for _ in 0..4 {
            c.wheel(true, &md, true, t);
            t += Duration::from_millis(20);
        }
        assert_eq!(r(c.volume(&md)), Some(0.7));
        assert_eq!(volume(c.tick(Some(&md), ms(t0, 100)).0), Some(0.7));
        // On the pill it shows the level there, a moment.
        assert_eq!(c.pill_level(Some(&md), ms(t0, 200)), Some(70));
        assert!(!c.ui(Some(&md), ms(t0, 200)).level);
        assert_eq!(c.pill_level(Some(&md), ms(t0, 1300)), None);
        // On the card, on its slider.
        c.wheel(false, &md, false, ms(t0, 2000));
        assert!(c.ui(Some(&md), ms(t0, 2100)).level);
        assert_eq!(c.pill_level(Some(&md), ms(t0, 2100)), None);
    }

    #[test]
    fn the_strip_grows_after_a_rest_and_folds_after_leaving() {
        let t0 = Instant::now();
        let md = Playing::example(t0);
        let mut c = MediaCtl::default();
        c.on_now(true, t0);
        c.tick(Some(&md), ms(t0, 100));
        assert!(!c.strip(), "passing over isn't resting");
        c.on_now(true, ms(t0, 150));
        assert_eq!(c.next(), Some(ms(t0, 220)), "the loop wakes for it");
        c.on_now(false, ms(t0, 200));
        c.tick(Some(&md), ms(t0, 300));
        assert!(!c.strip(), "left before the moment");
        c.on_now(true, ms(t0, 400));
        assert!(c.tick(Some(&md), ms(t0, 620)).1);
        assert!(c.strip());
        // Off it a little, then back: it stays.
        c.over_strip(false, ms(t0, 700));
        c.tick(Some(&md), ms(t0, 900));
        c.over_strip(true, ms(t0, 950));
        c.tick(Some(&md), ms(t0, 1200));
        assert!(c.strip());
        // Off for good: it folds back.
        c.over_strip(false, ms(t0, 1300));
        c.tick(Some(&md), ms(t0, 1600));
        assert!(c.strip());
        assert_eq!(c.next(), Some(ms(t0, 1650)));
        assert!(c.tick(Some(&md), ms(t0, 1650)).1);
        assert!(!c.strip());
        // A turn of the wheel on the pill opens nothing.
        c.on_now(true, ms(t0, 2000));
        c.wheel(true, &md, true, ms(t0, 2100));
        c.tick(Some(&md), ms(t0, 2400));
        assert!(!c.strip());
        // With nothing playing, nothing of it.
        c.on_now(true, ms(t0, 3000));
        c.tick(Some(&md), ms(t0, 3300));
        assert!(c.strip());
        c.tick(None, ms(t0, 3400));
        assert!(!c.strip());
    }

    #[test]
    fn clicks_on_the_card_and_the_strip() {
        let t0 = Instant::now();
        let mut md = Playing::example(t0);
        let players = [Player {
            name: "org.mpris.MediaPlayer2.zen".into(),
            app: "Zen".into(),
            playing: false,
            tone: [1, 2, 3],
        }];
        let mut c = MediaCtl::default();
        let p = c.card_press(Some(MediaHit::Next), &md, &players, t0);
        assert_eq!((p.send, p.swap), (Some(Command::Next), Some(1.)));
        let p = c.card_press(Some(MediaHit::Player(0)), &md, &players, t0);
        assert_eq!(p.send, Some(Command::Pick(players[0].name.clone())));
        assert!(!p.app, "another player's chip only shows it");
        // The chip of the one shown, and the name under the title: its app.
        md.player = players[0].name.clone();
        for hit in [MediaHit::Player(0), MediaHit::App] {
            let p = c.card_press(Some(hit), &md, &players, t0);
            assert!(p.app && p.send.is_none() && !p.close, "{hit:?}");
        }
        assert!(c.card_press(Some(MediaHit::Close), &md, &players, t0).close);
        // The seek bar: held, nothing sent yet.
        let p = c.card_press(Some(MediaHit::Seek(0.4)), &md, &players, t0);
        assert_eq!(p, Pressed::default());
        assert_eq!(c.grabbing(), Some(Bar::Seek));
        c.cancel();
        // The volume: held and sent at once.
        let p = c.card_press(Some(MediaHit::Volume(0.4)), &md, &players, t0);
        assert_eq!(p.send, Some(Command::Volume(f64::from(0.4f32))));
        c.release(None, t0);
        md.can_prev = false;
        let p = c.card_press(Some(MediaHit::Previous), &md, &players, t0);
        assert_eq!(p, Pressed::default(), "greyed: nothing");
        // The strip: its buttons, or the card.
        let p = c.strip_press(Some(StripHit::Toggle), &md);
        assert_eq!(p.send, Some(Command::Toggle));
        c.on_now(true, t0);
        c.tick(Some(&md), ms(t0, 300));
        assert!(c.strip());
        let p = c.strip_press(Some(StripHit::Open), &md);
        assert!(p.open && p.send.is_none());
        assert!(!c.strip(), "the card takes its place");
        // Music on the Now zone only when nothing timed is there.
        let mut frame = Frame::default();
        assert!(now_is_music(&frame, true) && !now_is_music(&frame, false));
        frame.live = Some(crate::app::desktop_clock::model::Live::Transfer(5));
        assert!(!now_is_music(&frame, true));
    }

    #[test]
    fn a_drag_is_drawn_when_it_moves_a_pixel_at_most_every_frame() {
        let t0 = Instant::now();
        let md = Playing::example(t0);
        let mut c = MediaCtl::default();
        c.press(Bar::Seek, 0.5, 100., &md, t0);
        assert!(c.frame_due(t0));
        c.drag(0.501, ms(t0, 2));
        assert!(!c.frame_due(ms(t0, 2)), "the same pixel and second");
        c.drag(0.6, ms(t0, 5));
        assert!(!c.frame_due(ms(t0, 10)), "too soon after the last");
        assert_eq!(c.next(), Some(ms(t0, 16)));
        assert!(c.frame_due(ms(t0, 20)));
        assert!(!c.frame_due(ms(t0, 60)), "drawn");
    }

    #[test]
    fn a_bar_held_still_never_wakes_the_island_for_nothing() {
        let t0 = Instant::now();
        let md = Playing::example(t0);
        // The volume, held still past the time it's shown for.
        let mut c = MediaCtl::default();
        c.press(Bar::Volume, 0.4, 100., &md, t0);
        assert!(c.frame_due(t0));
        let late = ms(t0, 5000);
        c.tick(Some(&md), late);
        assert_eq!(c.volume(&md), Some(0.4), "still where it's held");
        assert_eq!(c.next(), None, "a time gone by: the loop would spin");
        // Let go, it's timed again, and gives way to the player's own.
        c.release(None, late);
        assert!(c.next().is_some());
        c.tick(Some(&md), ms(t0, 9000));
        assert_eq!(c.volume(&md), md.volume.map(|v| v as f32));
        // A seek just sent, then either bar held past the time it's shown.
        for bar in [Bar::Seek, Bar::Volume] {
            let mut c = MediaCtl::default();
            c.press(Bar::Seek, 0.9, 100., &md, t0);
            c.release(None, t0);
            c.press(bar, 0.5, 100., &md, ms(t0, 100));
            assert!(c.frame_due(ms(t0, 100)));
            c.tick(Some(&md), late);
            assert_eq!(c.next(), None, "{bar:?}");
        }
    }
}
