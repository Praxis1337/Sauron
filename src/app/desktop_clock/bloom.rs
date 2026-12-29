//! Bloom: how the music on the pill opens its arrows and changes song.
//! Resting the pointer on the music brings back and next out on either side
//! of it, and pause in its bars' place. Pressing an arrow lights the pill in the cover's colours, from that
//! arrow on; the old cover and the date melt away, the new cover and the
//! song's name come out of the blur, and then the light sinks and the date
//! is back. The player's card shines and melts the same way, from its own
//! buttons. Pure state and timing, so it can be tested: the event loop says
//! what the pointer and the player do, and `paint::bloom` draws the
//! [`Shine`] it gives.
use super::{
    island::{ease, spring},
    media::Playing,
    moment::Sign,
    paint::Zone,
};
use std::{
    f32::consts::{PI, TAU},
    sync::Arc,
    time::{Duration, Instant},
};

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// How long the pointer rests on the music before the arrows come out, and
/// how far it may still stray meanwhile.
const REST: Duration = ms(120);
const STRAY: i32 = 2;
/// How long they stay once it's off.
const LEAVE: Duration = ms(350);
/// How long they take to come out, and to go.
const OPENS: f32 = 0.42;
const CLOSES: f32 = 0.3;
/// How long after they start out they take a click.
const READY: Duration = ms(250);
/// How long the light waits for the new song before it sinks.
const GIVE_UP: Duration = ms(2400);
/// How long the light lasts once the song is there, how long it takes to
/// sink at its end, and how long before that the date comes back.
pub(super) const LASTS: Duration = ms(2600);
pub(super) const SINK: Duration = ms(1100);
pub(super) const NAME_ENDS: Duration = ms(500);
/// Going back less far into a song than this is another song; further, most
/// players start the same one again.
const RESTARTS: Duration = ms(2000);
/// How long a picture or words take to melt away, and to come.
const GOES: f32 = 0.38;
const COMES: f32 = 0.55;
/// How late the words come after it.
const WORDS_LATE: f32 = 0.07;
const NAME_LATE: f32 = 0.05;
/// How long the colours take to turn into the new cover's.
const TURNS: f32 = 0.7;
/// How long the light of a change cut short takes to go.
const CUT: f32 = 0.35;
/// How long the flash behind the cover lasts.
const FLASHES: f32 = 0.8;
/// How long the light takes to calm as the music pauses.
const CALMS: f32 = 0.35;
/// How long everything that melts, turns or flashes moves at most.
pub(super) const SETTLES: Duration = ms(850);

/// One of the arrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Back,
    Next,
}

impl Side {
    /// The arrow of the pill's `zone`.
    pub fn of(zone: Option<Zone>) -> Option<Self> {
        match zone {
            Some(Zone::Back) => Some(Side::Back),
            Some(Zone::Next) => Some(Side::Next),
            _ => None,
        }
    }

    /// Which way the song goes: -1 back, 1 next.
    pub fn dir(self) -> f32 {
        match self {
            Side::Back => -1.,
            Side::Next => 1.,
        }
    }
}

/// What comes out as the pointer rests on the music: an arrow, or pause
/// (play, while it's paused).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Song(Side),
    Pause,
}

impl Button {
    /// The button of the pill's `zone`.
    pub fn of(zone: Option<Zone>) -> Option<Self> {
        if zone == Some(Zone::Pause) {
            return Some(Button::Pause);
        }
        Side::of(zone).map(Button::Song)
    }
}

/// How a press on a button stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    /// The button wasn't ready yet: the click is the music's.
    Early,
    Ready,
    /// It went from under the mouse: the click does nothing.
    Withdrawn,
}

/// What a click on the pill does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// It goes to the song on that side.
    Song(Side),
    /// It pauses the music, or plays it again.
    Pause,
    /// Nothing: the button was let go of elsewhere.
    Nothing,
    /// It isn't a button's: the zone under it opens its card.
    Card,
}

pub type Colour = [f32; 3];

fn colour(c: [u8; 3]) -> Colour {
    c.map(f32::from)
}

fn blend(a: Colour, b: Colour, t: f32) -> Colour {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn secs(now: Instant, at: Instant) -> f32 {
    now.saturating_duration_since(at).as_secs_f32()
}

/// What the Day zone says.
#[derive(Clone, Debug, PartialEq)]
pub enum Words {
    /// The date and the time logged, as always.
    Day,
    /// The song just come: its title and artist. Or what a moment says.
    Song(String, String),
    /// What a moment says, its sign before it.
    Sign(Sign, String, String),
}

/// Something melting into another: what it was, how much of it was still
/// there, since when, and which way they move.
pub(super) struct Melt<T> {
    old: Option<(T, f32)>,
    at: Instant,
    dir: f32,
    /// How late the new one comes.
    late: f32,
}

impl<T> Melt<T> {
    pub(super) fn done(now: Instant) -> Self {
        Self {
            old: None,
            at: now.checked_sub(SETTLES).unwrap_or(now),
            dir: 0.,
            late: 0.,
        }
    }

    /// How far the new one is there, from 0 to 1.
    fn come(&self, now: Instant) -> f32 {
        if self.old.is_none() {
            return 1.;
        }
        ease((secs(now, self.at) - self.late) / COMES)
    }

    /// `was` starts to melt away, from however much of it was there.
    pub(super) fn start(&mut self, was: T, dir: f32, late: f32, now: Instant) {
        let there = self.come(now);
        self.old = Some((was, there * there));
        self.at = now;
        self.dir = dir;
        self.late = late;
    }

    /// What's left of the old one: it, and how much.
    fn left(&self, now: Instant) -> Option<(&T, f32)> {
        let (old, there) = self.old.as_ref()?;
        let left = there * (1. - ease(secs(now, self.at) / GOES));
        (left > 0.).then_some((old, left))
    }

    /// How it looks now.
    pub(super) fn melting(&self, now: Instant) -> Melting<T>
    where
        T: Clone,
    {
        Melting {
            come: self.come(now),
            old: self.left(now).map(|(old, a)| (old.clone(), a)),
            dir: self.dir,
        }
    }
}

/// A song change under way, since an arrow was pressed.
struct Change {
    at: Instant,
    dir: f32,
    /// The song when it was pressed, and how far in it was.
    was: Arc<Playing>,
    position: Duration,
    /// When the light is gone; unknown until the new song comes.
    ends: Option<Instant>,
    /// Its name shows.
    named: bool,
    /// The light when it was pressed: how strong, how wide, where.
    level: f32,
    reach: f32,
    spots: [f32; 3],
}

/// The light over the pill `s` seconds after it started `x` half widths
/// from the middle, `t` since the island's start, `left` of its sinking to
/// go: how strong, how wide, where its colours are and how they sway.
pub(super) fn ease_light(s: f32, t: f32, left: f32, x: f32) -> (f32, f32, [f32; 3], [f32; 3]) {
    let level = (0.35 + 0.65 * ease(s / 0.5)) * (s / 0.25).min(1.) * smooth(left);
    let far = ease(s);
    let reach = REACH * (STARTS + (1. - STARTS) * far);
    let spots = std::array::from_fn(|i| {
        let to = SPOTS[i] + SWAY * (t * 0.9 + i as f32 * 1.9).sin();
        x + (to - x) * far
    });
    let sway = std::array::from_fn(|i| (t * 1.1 + i as f32 * 2.4).sin());
    (level, reach, spots, sway)
}

/// The same drawn in, to `x`: it comes up all over the pill, gathers there
/// and goes out.
pub(super) fn ease_gather(s: f32, t: f32, x: f32) -> (f32, f32, [f32; 3], [f32; 3]) {
    let (_, _, spots, sway) = ease_light(GATHERS, t, 1., x);
    let left = 1. - smooth(s / GATHERS);
    let level = 0.85 * smooth(s / 0.22) * (1. - smooth((s - 0.75 * GATHERS) / 0.6));
    let reach = REACH * (0.25 + 0.75 * left);
    (level, reach, spots.map(|to| x + (to - x) * left), sway)
}

/// How long light takes to be drawn in to one place.
const GATHERS: f32 = 1.15;

/// Where the light's three colours rest across the pill, from its middle,
/// in half widths of it; how far they reach, and how far they sway.
const SPOTS: [f32; 3] = [-0.55, 0.02, 0.62];
const REACH: f32 = 0.62;
const SWAY: f32 = 0.07;
/// How wide the light is as it starts, of all it can be.
const STARTS: f32 = 0.55;

pub struct Bloom {
    motion: bool,
    began: Instant,
    /// Whether the arrows may be out now.
    allowed: bool,
    /// The pointer on the music: where it rests, and since when.
    rest: Option<(i32, Instant)>,
    /// When the arrows go, once it's off.
    leaves: Option<Instant>,
    /// The arrows: how far out they were, whether they're out, since when.
    open: (f32, bool, Instant),
    /// Where the pointer was as they came out, whether it hasn't moved
    /// since, and the button it's on; when that one starts to take a click,
    /// if it doesn't yet.
    came_at: i32,
    still: bool,
    onto: Option<Button>,
    soon: Option<Instant>,
    /// The mouse is down on this button, and how that press stands.
    down: Option<(Button, Press)>,
    /// What's playing, whose cover shows.
    song: Option<Arc<Playing>>,
    cover: Melt<Arc<Playing>>,
    /// The song's name on the player's card.
    name: Melt<Arc<Playing>>,
    words: Words,
    said: Melt<Words>,
    /// The light's colours and the bars': from, to, since when.
    tones: ([Colour; 4], [Colour; 4], Instant),
    playing: (f32, bool, Instant),
    /// Pause melting into play, or back; and when it was last pressed, and
    /// whether that was to play.
    toggled: Melt<bool>,
    pressed: Option<(bool, Instant)>,
    change: Option<Change>,
    /// A change cut short by another player: how its light was, going.
    cut: Option<(f32, f32, [f32; 3], Instant)>,
    /// When the flash behind the cover began.
    flash: Option<Instant>,
}

impl Bloom {
    pub fn new(now: Instant) -> Self {
        let long_ago = now.checked_sub(SETTLES).unwrap_or(now);
        Self {
            motion: true,
            began: now,
            allowed: false,
            rest: None,
            leaves: None,
            open: (0., false, long_ago),
            came_at: 0,
            still: false,
            onto: None,
            soon: None,
            down: None,
            song: None,
            cover: Melt::done(now),
            name: Melt::done(now),
            words: Words::Day,
            said: Melt::done(now),
            tones: ([[0.; 3]; 4], [[0.; 3]; 4], long_ago),
            playing: (0., false, long_ago),
            toggled: Melt::done(now),
            pressed: None,
            change: None,
            cut: None,
            flash: None,
        }
    }

    /// The song just come, while the pill says its name: it takes the room
    /// it needs.
    pub fn names(&self) -> Option<(&str, &str)> {
        match &self.words {
            Words::Song(title, by) => Some((title, by)),
            _ => None,
        }
    }

    /// Whether things may move (Reduce motion is off).
    pub fn set_motion(&mut self, motion: bool) {
        self.motion = motion;
    }

    /// Whether the arrows may be out: the music is on the pill, with room
    /// for them, and nothing is open over it. Whether that changed anything.
    pub fn allow(&mut self, allowed: bool, now: Instant) -> bool {
        self.allowed = allowed;
        if allowed {
            return false;
        }
        self.rest = None;
        self.leaves = None;
        // An arrow held as a banner takes the pill's place does nothing
        // any more once it's let go of.
        if let Some((_, press @ Press::Ready)) = &mut self.down {
            *press = Press::Withdrawn;
        }
        self.set_open(false, now)
    }

    /// The pointer is on the pill at `x`, over `zone`.
    pub fn pointer(&mut self, zone: Option<Zone>, x: i32, now: Instant) {
        // A stir before pause is even drawn is still resting there.
        self.still &= zone == Some(Zone::Now) && (x - self.came_at).abs() <= STRAY;
        if !self.allowed || zone.is_none() {
            return self.left(now);
        }
        if !zone.is_some_and(Zone::is_music) {
            // Elsewhere on the pill they stay out: folding would take the
            // pill's ends away from under it.
            self.rest = None;
            self.onto = None;
            self.soon = None;
            self.leaves = None;
            return;
        }
        self.leaves = None;
        if self.open.1 {
            // An arrow is pressed by going to it: one that came out under
            // a pointer that never moved isn't. Pause is where the pointer
            // rests, and is easily undone.
            let went =
                (x - self.came_at).abs() > STRAY || matches!(self.onto, Some(Button::Song(_)));
            let gone_to = Button::of(zone).filter(|b| went || *b == Button::Pause);
            if gone_to != self.onto {
                self.onto = gone_to;
                let ready = self.open.2 + READY;
                self.soon = Some(ready).filter(|at| gone_to.is_some() && now < *at);
            }
        } else if self.rest.is_none_or(|(at, _)| (x - at).abs() > STRAY) {
            // It rests from its last move on: passing by opens nothing.
            self.rest = Some((x, now));
        }
    }

    /// Where the pointer rests since before the buttons came out: what came
    /// out under it, it's on without another move.
    pub fn resting(&self) -> Option<i32> {
        (self.still && self.open.1).then_some(self.came_at)
    }

    /// The pointer is off the pill.
    pub fn left(&mut self, now: Instant) {
        self.still = false;
        self.rest = None;
        self.onto = None;
        self.soon = None;
        if self.open.1 && self.leaves.is_none() {
            self.leaves = Some(now + LEAVE);
        }
    }

    /// The first button is down on `zone`.
    pub fn press(&mut self, zone: Option<Zone>, now: Instant) {
        self.down = Button::of(zone).map(|b| {
            let ready = self.lit(now) == Some(b);
            (b, if ready { Press::Ready } else { Press::Early })
        });
    }

    /// And let go, over `zone` (none off the pill): what the click does.
    pub fn release(&mut self, zone: Option<Zone>) -> Click {
        match self.down.take() {
            Some((b, Press::Ready)) if Button::of(zone) == Some(b) => match b {
                Button::Song(side) => Click::Song(side),
                Button::Pause => Click::Pause,
            },
            Some(_) if !zone.is_some_and(Zone::is_music) => Click::Nothing,
            Some((_, Press::Ready | Press::Withdrawn)) => Click::Nothing,
            _ => Click::Card,
        }
    }

    /// The button under the pointer that would take a click.
    pub fn lit(&self, now: Instant) -> Option<Button> {
        self.onto.filter(|_| now >= self.open.2 + READY)
    }

    /// Pause was pressed: its light closes in, or opens as the music plays
    /// again. The glyph turns once the player says so.
    pub fn toggle(&mut self, now: Instant) {
        // Pressed again before the player has answered, it's the other way.
        let waits = |(_, at): &(bool, Instant)| {
            *at >= self.playing.2 && now.saturating_duration_since(*at) < SETTLES
        };
        let on = match self.pressed.filter(waits) {
            Some((on, _)) => on,
            None => self.playing.1,
        };
        self.pressed = Some((!on, now));
    }

    /// The song on `side` was asked for: the light starts at its arrow,
    /// `x` half widths from the pill's middle.
    pub fn go(&mut self, side: Side, x: f32, now: Instant) {
        let Some(was) = self.song.clone() else {
            return;
        };
        // Pressed again while it still shines, the light goes on from how
        // it is.
        let level = self.level(now);
        let (reach, spots) = if level > 0.1 {
            (self.reach(now), self.spots(now))
        } else {
            (STARTS, [x; 3])
        };
        self.change = Some(Change {
            at: now,
            dir: side.dir(),
            position: was.position(now),
            was,
            ends: None,
            named: self.words != Words::Day,
            level,
            reach,
            spots,
        });
    }

    /// What's playing now, whenever that changes.
    pub fn play(&mut self, song: Option<&Arc<Playing>>, now: Instant) {
        let on = song.is_some_and(|p| p.playing);
        if on != self.playing.1 {
            self.toggled.start(self.playing.1, 0., 0., now);
            self.playing = (self.playing(now), on, now);
        }
        let Some(p) = song else {
            // Gone: its cover stays as the music tucks away.
            return self.stop(now);
        };
        let Some(last) = self.song.replace(p.clone()) else {
            let to = tones(p);
            self.tones = (to, to, now);
            return;
        };
        let mut dir = 0.;
        let mut came = false;
        let shone = (self.level(now), self.reach(now), self.spots(now));
        if self
            .change
            .as_ref()
            .is_some_and(|c| c.was.player != p.player)
        {
            self.stop(now);
            let (level, reach, spots) = shone;
            self.cut = Some((level, reach, spots, now));
        }
        if let Some(c) = &mut self.change {
            let name = Words::Song(p.title.clone(), p.artist.clone());
            let new = p.new_song(if c.ends.is_some() { &last } else { &c.was });
            dir = c.dir;
            if new && self.words != name {
                came = true;
                if c.ends.is_some() {
                    // It may be sinking already: it comes back from there.
                    (c.level, c.reach, c.spots) = shone;
                    c.at = now;
                }
                c.named = true;
                c.ends = Some(now + LASTS);
                let was = std::mem::replace(&mut self.words, name);
                self.said.start(was, dir, WORDS_LATE, now);
            } else if c.named && c.ends.is_some() && last.title == p.title {
                // Its artist, a moment later.
                self.words = name;
            } else if c.ends.is_none()
                && c.dir < 0.
                && c.position > RESTARTS
                && p.position(now) < RESTARTS
            {
                // The same song from its start: no other is coming.
                self.sink(now);
            }
        }
        let turned = p.cover != last.cover || p.cover == 0 && p.player != last.player;
        // Its cover melts only into another: a player may give the new title
        // first, or the next song of the same album has the same one.
        if last.player != p.player || p.new_song(&last) {
            self.name.start(last.clone(), dir, NAME_LATE, now);
        }
        if turned {
            self.cover.start(last, dir, 0., now);
        }
        if self.change.is_some() {
            if turned || came && !p.cover_waits {
                let flashing = self.flash.filter(|at| secs(now, *at) < FLASHES);
                self.flash = flashing.or(Some(now));
            }
        } else if turned {
            self.flash = None;
        }
        let to = tones(p);
        if to != self.tones.1 {
            self.tones = (self.tones(now), to, now);
        }
    }

    /// The light sinks from now on, and a name still there goes.
    fn sink(&mut self, now: Instant) {
        if let Some(c) = &mut self.change {
            c.ends = Some(now + SINK);
        }
    }

    /// The change is over at once: something else took the music's place,
    /// or it's gone.
    pub fn stop(&mut self, now: Instant) {
        self.change = None;
        self.flash = None;
        self.words = Words::Day;
        self.said = Melt::done(now);
    }

    fn set_open(&mut self, open: bool, now: Instant) -> bool {
        if self.open.1 == open {
            return false;
        }
        self.open = (self.opening(now), open, now);
        self.onto = None;
        self.soon = None;
        true
    }

    /// Time going by. Whether anything shown changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some((x, at)) = self.rest.filter(|_| !self.open.1) {
            if now >= at + REST {
                self.rest = None;
                self.came_at = x;
                self.still = true;
                changed |= self.set_open(true, now);
            }
        }
        if self.soon.is_some_and(|at| now >= at) {
            self.soon = None;
            changed = true;
        }
        // Held down, an arrow stays until it's let go of.
        if self.down.is_none() && self.leaves.is_some_and(|at| now >= at) {
            self.leaves = None;
            changed |= self.set_open(false, now);
        }
        let waited = |c: &Change| c.ends.is_none() && now >= c.at + GIVE_UP;
        if self.change.as_ref().is_some_and(waited) {
            self.sink(now);
            changed = true;
        }
        if let Some(c) = &mut self.change {
            if let Some(ends) = c.ends {
                if c.named && now + NAME_ENDS >= ends {
                    c.named = false;
                    let was = std::mem::replace(&mut self.words, Words::Day);
                    self.said.start(was, 0., 0., now);
                    changed = true;
                }
                if now >= ends {
                    self.change = None;
                    changed = true;
                }
            }
        }
        changed
    }

    /// When [`Self::tick`] next has something to do. Never a moment it has
    /// already seen to: that would wake the loop over and over.
    pub fn next(&self) -> Option<Instant> {
        let change = self.change.as_ref().map(|c| match c.ends {
            None => c.at + GIVE_UP,
            Some(ends) if c.named => ends.checked_sub(NAME_ENDS).unwrap_or(ends),
            Some(ends) => ends,
        });
        [
            self.rest.filter(|_| !self.open.1).map(|(_, at)| at + REST),
            self.leaves.filter(|_| self.down.is_none()),
            self.soon,
            change,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Whether anything moves now, and is to be drawn again at once.
    pub fn moving(&self, now: Instant) -> bool {
        let still = |at: Instant| now.saturating_duration_since(at) < SETTLES;
        self.motion
            && (self.change.is_some()
                || still(self.open.2)
                || still(self.tones.2)
                || still(self.playing.2)
                || self.pressed.is_some_and(|(_, at)| still(at))
                || self.cover.old.is_some() && still(self.cover.at)
                || self.cut.is_some_and(|(.., at)| still(at))
                || self.said.old.is_some() && still(self.said.at))
    }

    /// The same for the player's card, which has the song's name.
    pub fn card_moving(&self, now: Instant) -> bool {
        let name = self.name.old.is_some() && secs(now, self.name.at) < SETTLES.as_secs_f32();
        self.moving(now) || self.motion && name
    }

    /// How far out the arrows are: 0 in, 1 out (it springs a little past).
    pub fn opening(&self, now: Instant) -> f32 {
        let (from, out, at) = self.open;
        let to = f32::from(u8::from(out));
        if !self.motion {
            return to;
        }
        let t = secs(now, at);
        let done = if out {
            spring(t / OPENS)
        } else {
            ease(t / CLOSES)
        };
        from + (to - from) * done
    }

    /// How much the music plays: 1, or 0 once it's calm.
    fn playing(&self, now: Instant) -> f32 {
        let (from, on, at) = self.playing;
        let to = f32::from(u8::from(on));
        if !self.motion {
            return to;
        }
        from + (to - from) * ease(secs(now, at) / CALMS)
    }

    /// How strong pause's own light is since it was pressed, and how far
    /// open: it opens to play, and closes to pause.
    fn pressed_light(&self, now: Instant) -> Option<(f32, f32)> {
        let (on, at) = self.pressed.filter(|_| self.motion)?;
        let s = secs(now, at) / FLASHES;
        let open = if on { ease(s) } else { 1. - ease(s) };
        (s < 1.).then(|| ((PI * s).sin(), open))
    }

    fn tones(&self, now: Instant) -> [Colour; 4] {
        let (from, to, at) = self.tones;
        let t = if self.motion {
            smooth(secs(now, at) / TURNS)
        } else {
            1.
        };
        std::array::from_fn(|i| blend(from[i], to[i], t))
    }

    /// How strong the light over the whole pill is, from 0 to 1.
    fn level(&self, now: Instant) -> f32 {
        let Some(c) = self.change.as_ref().filter(|_| self.motion) else {
            return match self.cut {
                Some((level, _, _, at)) if self.motion => {
                    level * (1. - smooth(secs(now, at) / CUT))
                }
                _ => 0.,
            };
        };
        let s = secs(now, c.at);
        let sunk = c.ends.map_or(1., |at| {
            smooth(at.saturating_duration_since(now).as_secs_f32() / SINK.as_secs_f32())
        });
        let want = (0.35 + 0.65 * ease(s / 0.5)) * sunk;
        c.level + (want - c.level) * (s / 0.25).min(1.)
    }

    /// How wide the light cut short was and where, while it goes.
    fn cutting(&self, now: Instant) -> Option<(f32, [f32; 3])> {
        let (_, reach, spots, at) = self.cut?;
        (secs(now, at) < CUT).then_some((reach, spots))
    }

    /// How wide it is, of all it can be.
    fn reach(&self, now: Instant) -> f32 {
        let Some(c) = &self.change else {
            return self.cutting(now).map_or(1., |(reach, _)| reach);
        };
        c.reach + (1. - c.reach) * ease(secs(now, c.at))
    }

    /// Where its colours are, in half widths from the pill's middle.
    fn spots(&self, now: Instant) -> [f32; 3] {
        if let (None, Some((_, spots))) = (&self.change, self.cutting(now)) {
            return spots;
        }
        let t = secs(now, self.began);
        let far = self
            .change
            .as_ref()
            .map(|c| (ease(secs(now, c.at)), c.spots));
        std::array::from_fn(|i| {
            let to = SPOTS[i] + SWAY * (t * 0.9 + i as f32 * 1.9).sin();
            far.map_or(to, |(e, from)| from[i] + (to - from[i]) * e)
        })
    }

    /// How `m` looks now: whole at once without motion.
    fn melting<T: Clone>(&self, m: &Melt<T>, now: Instant) -> Melting<T> {
        if !self.motion {
            return Melting::whole();
        }
        m.melting(now)
    }

    /// Everything that's drawn of it now.
    pub fn shine(&self, now: Instant) -> Shine {
        let t = secs(now, self.began);
        let playing = self.playing(now);
        let breath = if self.motion {
            (t / 5. * TAU).sin() * playing
        } else {
            0.
        };
        let [a, b, c, bars] = self.tones(now);
        let flash = self.flash.filter(|_| self.motion).map_or(0., |at| {
            let s = secs(now, at) / FLASHES;
            if s < 1. {
                (PI * s).sin()
            } else {
                0.
            }
        });
        let open = self.opening(now).max(0.);
        // How far the card's light wanders: home again once it's calm, so
        // it never jumps when something else has it drawn.
        let wander = if self.motion { playing } else { 0. };
        Shine {
            open,
            lit: self.lit(now),
            tones: [a, b, c],
            bars,
            // At rest a little of it stays round the music.
            rest: (0.34 + 0.22 * open.min(1.)) * (0.35 + 0.65 * playing) * (1. + 0.12 * breath),
            play: playing,
            on: self.playing.1,
            toggled: self.melting(&self.toggled, now),
            pressed: self.pressed_light(now),
            breath,
            wander: std::array::from_fn(|i| {
                let i = i as f32;
                let (x, y) = ((t * 0.32 + i * 1.9).sin(), (t * 0.42 + i * 2.4).cos());
                (x * wander, y * wander)
            }),
            level: self.level(now),
            spread: (self.reach(now) - STARTS) / (1. - STARTS),
            reach: REACH * self.reach(now) * (1. + 0.08 * breath),
            spots: self.spots(now),
            sway: std::array::from_fn(|i| (t * 1.1 + i as f32 * 2.4).sin()),
            flash,
            dip: 1. - 0.8 * flash,
            cover: self.melting(&self.cover, now),
            name: self.melting(&self.name, now),
            words: self.melting(&self.said, now),
            says: self.words.clone(),
        }
    }
}

fn tones(p: &Playing) -> [Colour; 4] {
    let [a, b, c] = p.tones.map(colour);
    [a, b, c, colour(p.tone)]
}

/// Something new coming out of the blur (`come`, from 0 to 1) as the old
/// melts away (how much of it is left), both moving `dir`'s way.
pub struct Melting<T> {
    pub come: f32,
    pub old: Option<(T, f32)>,
    pub dir: f32,
}

impl<T> Melting<T> {
    fn whole() -> Self {
        Self {
            come: 1.,
            old: None,
            dir: 0.,
        }
    }

    /// Whether it's simply there.
    pub fn is_whole(&self) -> bool {
        self.come >= 1. && self.old.is_none()
    }
}

impl Melting<Arc<Playing>> {
    /// The same, of songs borrowed.
    pub fn by_ref(&self) -> Melting<&Playing> {
        Melting {
            come: self.come,
            old: self.old.as_ref().map(|(p, a)| (&**p, *a)),
            dir: self.dir,
        }
    }
}

/// How the music looks at one moment, on the pill and on its card.
pub struct Shine {
    /// How far out the arrows and pause are, and which would take a click.
    pub open: f32,
    pub lit: Option<Button>,
    /// Whether the music plays, pause and play melting into each other, and
    /// the light since it was pressed: how strong, how far open (0 to 1).
    pub on: bool,
    pub toggled: Melting<bool>,
    pub pressed: Option<(f32, f32)>,
    /// The light's colours, and the bars'.
    pub tones: [Colour; 3],
    pub bars: Colour,
    /// How strong the light round the music is, and the one over the whole
    /// pill.
    pub rest: f32,
    pub level: f32,
    /// For the light on the player's card: how much the music plays, how
    /// deep it breathes (-1 to 1), where its colours have wandered (-1 to
    /// 1 each way), and how far a change's light has spread from the button
    /// pressed (0 to 1).
    pub play: f32,
    pub breath: f32,
    pub wander: [(f32, f32); 3],
    pub spread: f32,
    /// How far that one's colours reach and where they are, in half widths
    /// of the pill from its middle; how far up or down they sway (-1 to 1).
    pub reach: f32,
    pub spots: [f32; 3],
    pub sway: [f32; 3],
    /// The flash behind the cover as a new one comes, and how tall the bars
    /// are meanwhile.
    pub flash: f32,
    pub dip: f32,
    pub cover: Melting<Arc<Playing>>,
    /// The song's name on the player's card.
    pub name: Melting<Arc<Playing>>,
    pub words: Melting<Words>,
    /// What the Day zone says.
    pub says: Words,
}

impl Shine {
    /// No music, only these colours and words: a moment's, still dark.
    pub(super) fn plain(tones: [Colour; 3], says: Words) -> Self {
        Self {
            open: 0.,
            lit: None,
            on: false,
            toggled: Melting::whole(),
            pressed: None,
            tones,
            bars: tones[0],
            rest: 0.,
            level: 0.,
            play: 0.,
            breath: 0.,
            wander: [(0., 0.); 3],
            spread: 1.,
            reach: 0.,
            spots: SPOTS,
            sway: [0.; 3],
            flash: 0.,
            dip: 1.,
            cover: Melting::whole(),
            name: Melting::whole(),
            words: Melting::whole(),
            says,
        }
    }

    /// The music at rest, for the preview in Settings.
    pub fn still(p: &Playing) -> Self {
        let [a, b, c, bars] = tones(p);
        Self {
            bars,
            rest: if p.playing { 0.34 } else { 0.12 },
            play: if p.playing { 1. } else { 0. },
            ..Self::plain([a, b, c], Words::Day)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUSIC: Option<Zone> = Some(Zone::Now);
    const NEXT: Option<Zone> = Some(Zone::Next);
    const BACK: Option<Zone> = Some(Zone::Back);

    fn song(at: Instant, title: &str, cover: u64) -> Arc<Playing> {
        let mut p = Playing::example(at);
        p.title = title.into();
        p.cover = cover;
        p.tones = [[cover as u8; 3]; 3];
        Arc::new(p)
    }

    /// Song "a" playing, the pointer nowhere yet.
    fn ready(t0: Instant) -> Bloom {
        let mut b = Bloom::new(t0);
        b.play(Some(&song(t0, "a", 1)), t0);
        b.allow(true, t0);
        b
    }

    /// With the arrows out at 1 s, the pointer resting at 100.
    fn out(t0: Instant) -> Bloom {
        let mut b = ready(t0);
        b.pointer(MUSIC, 100, t0);
        assert!(b.tick(t0 + REST));
        b
    }

    /// Next pressed at 1 s.
    fn pressed(t0: Instant) -> Bloom {
        let mut b = out(t0);
        b.go(Side::Next, 0.5, t0 + ms(1000));
        b
    }

    #[test]
    fn the_arrows_come_out_once_the_pointer_rests() {
        let t0 = Instant::now();
        let mut b = ready(t0);
        assert_eq!(b.next(), None);
        // Passing by: each move starts the wait again.
        for i in 0..10 {
            b.pointer(MUSIC, 100 + i * 4, t0 + ms(i as u64 * 100));
            assert!(!b.tick(t0 + ms(i as u64 * 100 + 99)));
        }
        assert_eq!(b.next(), Some(t0 + ms(900) + REST));
        assert!(b.tick(t0 + ms(1020)));
        assert_eq!(b.next(), None, "nothing left to wait for");
        assert_eq!(b.opening(t0 + ms(1020)), 0.);
        assert_eq!(b.opening(t0 + ms(1500)), 1.);
        // Off it they stay a moment, and coming back keeps them.
        b.left(t0 + ms(2000));
        b.left(t0 + ms(2200));
        assert_eq!(b.next(), Some(t0 + ms(2350)), "from when it left");
        b.pointer(MUSIC, 130, t0 + ms(2300));
        assert!(!b.tick(t0 + ms(2600)));
        // Over the rest of the pill they stay too, or its ends would go from
        // under the pointer.
        for (i, zone) in [Zone::Status, Zone::Day].into_iter().enumerate() {
            b.pointer(Some(zone), 20, t0 + ms(2700 + i as u64 * 100));
            assert_eq!(b.next(), None);
        }
        b.pointer(None, 5, t0 + ms(3000));
        assert!(b.tick(t0 + ms(3350)));
        assert_eq!(b.opening(t0 + ms(3700)), 0.);
        assert_eq!(b.next(), None);
    }

    #[test]
    fn they_stay_in_where_they_have_no_place() {
        let t0 = Instant::now();
        let mut b = ready(t0);
        b.pointer(MUSIC, 100, t0);
        assert!(!b.allow(false, t0), "nothing was out");
        assert!(!b.tick(t0 + ms(500)));
        b.pointer(MUSIC, 100, t0 + ms(600));
        assert_eq!(b.next(), None);
        let mut b = out(t0);
        assert!(b.allow(false, t0 + ms(800)), "a card opened over them");
        assert_eq!(b.opening(t0 + ms(1200)), 0.);
        assert_eq!(b.next(), None);
    }

    #[test]
    fn an_arrow_is_pressed_only_by_going_to_it() {
        let t0 = Instant::now();
        // It came out under the pointer, which never went to it.
        let mut b = out(t0);
        b.pointer(NEXT, 101, t0 + ms(900));
        assert_eq!(b.lit(t0 + ms(900)), None);
        b.press(NEXT, t0 + ms(900));
        assert_eq!(b.release(NEXT), Click::Card);
        // Gone to, and pressed before it's ready.
        let mut b = out(t0);
        b.pointer(NEXT, 130, t0 + ms(200));
        b.press(NEXT, t0 + ms(300));
        // Being ready by the time it's let go changes nothing.
        assert_eq!(b.release(NEXT), Click::Card);
        // It lights up once it is, without the pointer moving again.
        let ready = t0 + REST + READY;
        assert_eq!((b.lit(t0 + ms(300)), b.next()), (None, Some(ready)));
        assert!(b.tick(ready));
        assert_eq!(b.lit(ready), Some(Button::Song(Side::Next)));
        assert_eq!(b.next(), None);
        b.press(NEXT, ready);
        assert_eq!(b.release(NEXT), Click::Song(Side::Next));
        b.pointer(BACK, 70, t0 + ms(1000));
        assert_eq!(b.lit(t0 + ms(1000)), Some(Button::Song(Side::Back)));
        // Pressed, and let go of elsewhere: nothing.
        for off in [None, NEXT, MUSIC, Some(Zone::Day)] {
            b.press(BACK, t0 + ms(1000));
            assert_eq!(b.release(off), Click::Nothing, "{off:?}");
        }
        // Pressed elsewhere and let go of on it: that isn't its click.
        for from in [MUSIC, Some(Zone::Day), Some(Zone::Status)] {
            b.press(from, t0 + ms(1000));
            assert_eq!(b.release(BACK), Click::Card);
        }
        assert_eq!(b.release(BACK), Click::Card, "no press at all");
        // Held, it stays out however far the pointer goes.
        b.press(BACK, t0 + ms(1000));
        b.left(t0 + ms(1100));
        assert_eq!(b.next(), None);
        assert!(!b.tick(t0 + ms(5000)));
        b.release(None);
        assert!(b.tick(t0 + ms(5000)));
    }

    #[test]
    fn pause_takes_a_click_where_the_pointer_rests() {
        let t0 = Instant::now();
        const PAUSE: Option<Zone> = Some(Zone::Pause);
        let mut b = out(t0);
        // It came out under the pointer, which doesn't move.
        let x = b.resting().unwrap();
        b.pointer(PAUSE, x, t0 + REST);
        assert_eq!(b.resting(), None, "told once");
        // Nor does a stir before it's drawn there lose it.
        let mut b = out(t0);
        b.pointer(MUSIC, x + 1, t0 + ms(125));
        assert_eq!(b.resting(), Some(x));
        b.pointer(PAUSE, x, t0 + ms(130));
        // Too soon, the click is the music's: it opens the player.
        b.press(PAUSE, t0 + ms(200));
        assert_eq!(b.release(PAUSE), Click::Card);
        let ready = t0 + REST + READY;
        assert_eq!(b.next(), Some(ready));
        assert!(b.tick(ready));
        assert_eq!(b.lit(ready), Some(Button::Pause));
        b.press(PAUSE, ready);
        assert_eq!(b.release(PAUSE), Click::Pause);
        // Let go of elsewhere, nothing; on the cover, the player.
        for off in [None, MUSIC, NEXT] {
            b.press(PAUSE, ready);
            assert_eq!(b.release(off), Click::Nothing, "{off:?}");
        }
        b.press(MUSIC, ready);
        assert_eq!(b.release(MUSIC), Click::Card);
        // Slipping from it onto an arrow isn't going to that arrow.
        b.pointer(NEXT, x + 1, ready);
        assert_eq!(b.lit(ready), None);
        b.pointer(NEXT, x + 9, ready);
        assert_eq!(b.lit(ready), Some(Button::Song(Side::Next)));
        // Gone and folded, nothing rests on it.
        b.left(ready);
        assert_eq!(b.resting(), None);
    }

    #[test]
    fn pausing_turns_the_glyph_once_the_player_has() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut b = out(t0);
        assert!(b.shine(at(2000)).on && b.shine(at(2000)).pressed.is_none());
        b.toggle(at(2000));
        let (strong, open) = b.shine(at(2200)).pressed.unwrap();
        assert!(strong > 0.5 && open < 1., "it closes in");
        assert!(b.moving(at(2200)) && b.shine(at(2200)).on);
        let mut p = Arc::into_inner(song(t0, "a", 1)).unwrap();
        p.playing = false;
        b.play(Some(&Arc::new(p)), at(2300));
        let s = b.shine(at(2350));
        assert!(!s.on && !s.toggled.is_whole());
        assert!(s.toggled.old.unwrap().0, "pause melts away");
        assert!(!b.moving(at(4000)), "then it rests");
        assert!(b.shine(at(4000)).toggled.is_whole());
        // Twice before the player answers: the second plays it again.
        let mut twice = out(t0);
        twice.toggle(at(2000));
        twice.toggle(at(2100));
        let open = |n| twice.shine(at(n)).pressed.unwrap().1;
        assert!(open(2200) < open(2400), "it opens");
        // Played again, the light opens instead.
        b.toggle(at(5000));
        let open = |n| b.shine(at(n)).pressed.unwrap().1;
        assert!(open(5100) < open(5300));
        b.set_motion(false);
        assert!(b.shine(at(5200)).pressed.is_none());
    }

    #[test]
    fn an_arrow_held_as_a_banner_comes_does_nothing() {
        let t0 = Instant::now();
        let mut b = out(t0);
        b.pointer(NEXT, 130, t0 + ms(600));
        b.press(NEXT, t0 + ms(600));
        b.allow(false, t0 + ms(650));
        assert_eq!(b.release(None), Click::Nothing);
        // Nor where the music is again, words having come over it.
        for zone in [Zone::Pause, Zone::Next] {
            let mut b = out(t0);
            b.pointer(Some(zone), 130, t0 + ms(600));
            b.press(Some(zone), t0 + ms(600));
            b.allow(false, t0 + ms(650));
            assert_eq!(b.release(MUSIC), Click::Nothing);
        }
        // The next click is its own.
        b.press(MUSIC, t0 + ms(900));
        assert_eq!(b.release(MUSIC), Click::Card);
    }

    #[test]
    fn a_title_before_its_cover_melts_the_cover_once() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut b = pressed(t0);
        // The new title, still with the last song's cover.
        b.play(Some(&song(at(1200), "b", 1)), at(1200));
        let s = b.shine(at(1400));
        assert!(s.cover.is_whole(), "it doesn't melt into itself");
        let before = b.shine(at(1499)).flash;
        b.play(Some(&song(at(1500), "b", 2)), at(1500));
        let s = b.shine(at(1501));
        assert!((s.flash - before).abs() < 0.05, "one flash, unbroken");
        assert_eq!(s.cover.old.unwrap().0.cover, 1);
    }

    #[test]
    fn a_song_that_comes_as_the_light_sinks_brings_it_back_softly() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut b = pressed(t0);
        assert!(b.tick(at(3400)));
        let sunk = b.shine(at(4200)).level;
        assert!(sunk < 0.5);
        b.play(Some(&song(at(4200), "b", 2)), at(4200));
        let mut last = sunk;
        for i in 0..60 {
            let level = b.shine(at(4200 + i * 16)).level;
            assert!((level - last).abs() < 0.12, "{i}: {last} to {level}");
            last = level;
        }
        assert!(last > 0.9);
    }

    #[test]
    fn the_light_waits_for_the_song_then_its_name_shows_a_while() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut b = pressed(t0);
        assert!(b.moving(at(1000)));
        let first = b.shine(at(1050));
        assert!(first.level > 0. && first.level < 0.5);
        assert!(first.spots.iter().all(|x| *x > 0.2), "from its arrow");
        assert_eq!(first.says, Words::Day, "no song yet");
        assert!(first.cover.is_whole());
        // The song first, its cover still the last one's.
        let mut p = Playing::example(at(1300));
        (p.title, p.cover, p.cover_waits) = ("b".into(), 1, true);
        p.tones = [[1; 3]; 3];
        b.play(Some(&Arc::new(p)), at(1300));
        let s = b.shine(at(1350));
        assert_eq!(s.says, Words::Song("b".into(), "Lumen Drive".into()));
        assert_eq!(s.words.old.unwrap().0, Words::Day);
        assert!(s.cover.is_whole(), "nothing to turn into yet");
        // Then the cover, and its colours.
        b.play(Some(&song(at(1600), "b", 2)), at(1600));
        let s = b.shine(at(1700));
        assert_eq!(s.cover.old.as_ref().unwrap().0.cover, 1);
        assert!(s.flash > 0.);
        assert!(s.tones[0][0] > 1. && s.tones[0][0] < 2.);
        assert!(s.level > 0.9);
        // The date is back a little before the light is gone.
        assert_eq!(b.next(), Some(at(1300) + LASTS - NAME_ENDS));
        assert!(b.tick(at(3400)));
        assert_eq!(b.shine(at(3400)).says, Words::Day);
        assert!(b.shine(at(3400)).level > 0.);
        assert!(b.tick(at(3900)));
        assert_eq!((b.shine(at(3900)).level, b.next()), (0., None));
        assert!(b.shine(at(4500)).words.is_whole());
        assert!(!b.moving(at(4500)));
    }

    #[test]
    fn with_no_new_song_the_light_sinks_and_no_name_shows() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        // The player never says a new one.
        let mut b = pressed(t0);
        assert_eq!(b.next(), Some(at(1000) + GIVE_UP));
        assert!(b.tick(at(3400)));
        assert_eq!(b.shine(at(3400)).says, Words::Day);
        assert!(b.tick(at(4500)));
        assert_eq!((b.shine(at(4500)).level, b.next()), (0., None));
        // Back, far into the song: it only starts again.
        let mut b = out(t0);
        b.go(Side::Back, -0.1, at(1000));
        let mut p = Playing::example(at(1200));
        (p.title, p.cover, p.tones) = ("a".into(), 1, [[1; 3]; 3]);
        b.play(Some(&Arc::new(p.starting(at(1200)))), at(1200));
        assert_eq!(b.next(), Some(at(1200) + SINK));
        assert_eq!(b.shine(at(1200)).says, Words::Day);
        // Another player took over: no name, and the light goes at once,
        // but not in one frame.
        let mut b = pressed(t0);
        let was = b.shine(at(1300));
        let mut p = Playing::example(at(1300));
        (p.title, p.player) = ("c".into(), "other".into());
        b.play(Some(&Arc::new(p)), at(1300));
        let is = b.shine(at(1300));
        assert!(was.level > 0.3 && (was.level - is.level).abs() < 0.001);
        assert_eq!((was.reach, was.spots), (is.reach, is.spots));
        assert_eq!(is.says, Words::Day);
        assert!(b.moving(at(1500)) && b.next().is_none());
        assert_eq!(b.shine(at(1650)).level, 0.);
        assert_eq!(b.shine(at(1650)).says, Words::Day);
        // Nothing plays any more.
        let mut b = pressed(t0);
        b.play(None, at(1100));
        assert_eq!((b.shine(at(1100)).level, b.next()), (0., None));
    }

    #[test]
    fn pressed_again_it_goes_on_from_where_it_is() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut b = pressed(t0);
        b.play(Some(&song(at(1200), "b", 2)), at(1200));
        let was = b.shine(at(1500));
        b.go(Side::Next, 0.5, at(1500));
        let is = b.shine(at(1500));
        assert!((was.level - is.level).abs() < 0.001);
        assert!((was.reach - is.reach).abs() < 0.001);
        assert_eq!(was.spots, is.spots);
        assert_eq!(is.says, was.says, "the name stays until the next");
        b.play(Some(&song(at(1700), "c", 3)), at(1700));
        let s = b.shine(at(1700));
        assert!(matches!(&s.says, Words::Song(t, _) if t == "c"));
        assert!(matches!(&s.words.old, Some((Words::Song(t, _), _)) if t == "b"));
        // Twice at once: the first song's name gives way to the second's.
        let mut b = pressed(t0);
        b.go(Side::Next, 0.5, at(1050));
        b.play(Some(&song(at(1200), "b", 2)), at(1200));
        b.play(Some(&song(at(1400), "c", 3)), at(1400));
        assert!(matches!(&b.shine(at(1400)).says, Words::Song(t, _) if t == "c"));
        // Pressed at the last, with no song after it: its name still goes.
        b.go(Side::Next, 0.5, at(1500));
        assert!(b.tick(at(1500) + GIVE_UP));
        assert!(b.tick(at(1500) + GIVE_UP + SINK));
        assert_eq!(b.shine(at(6000)).says, Words::Day);
        assert_eq!(b.next(), None);
    }

    #[test]
    fn a_song_that_changes_by_itself_only_melts_its_cover() {
        let t0 = Instant::now();
        let mut b = ready(t0);
        b.play(Some(&song(t0, "b", 2)), t0 + ms(100));
        let s = b.shine(t0 + ms(200));
        assert_eq!((s.level, s.flash), (0., 0.));
        assert_eq!(s.says, Words::Day);
        assert!(s.cover.old.is_some());
        assert_eq!(b.next(), None);
        assert!(s.name.old.is_some(), "the card's name too");
        // The same cover again: only the card has something to draw.
        b.play(Some(&song(t0, "c", 2)), t0 + ms(1500));
        assert!(b.card_moving(t0 + ms(1600)) && !b.moving(t0 + ms(1600)));
        assert!(!b.card_moving(t0 + ms(2400)));
        // The same song, paused: nothing melts.
        let mut p = Playing::example(t0);
        (p.title, p.cover, p.playing) = ("c".into(), 2, false);
        p.tones = [[2; 3]; 3];
        b.play(Some(&Arc::new(p)), t0 + ms(2500));
        assert!(b.shine(t0 + ms(2550)).cover.is_whole());
        let calm = b.shine(t0 + ms(3500)).rest;
        assert!(calm < 0.15, "paused, the light is faint: {calm}");
        // And still: whatever has it drawn, the card's is in one place.
        let (a, b) = (b.shine(t0 + ms(3500)), b.shine(t0 + ms(9000)));
        assert_eq!(a.wander, [(0., 0.); 3]);
        assert_eq!((a.wander, a.breath), (b.wander, b.breath));
    }

    #[test]
    fn another_player_melts_the_card_without_the_light() {
        let t0 = Instant::now();
        let mut b = ready(t0);
        let mut p = Playing::example(t0);
        // Even one playing a song of the same name.
        (p.title, p.player, p.cover) = ("a".into(), "other".into(), 2);
        b.play(Some(&Arc::new(p)), t0 + ms(100));
        let s = b.shine(t0 + ms(200));
        assert_eq!((s.level, s.flash), (0., 0.));
        assert_ne!(s.name.old.unwrap().0.player, "other");
        assert!(s.cover.old.is_some());
    }

    #[test]
    fn without_motion_everything_just_switches_and_still_ends() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut b = ready(t0);
        b.set_motion(false);
        b.pointer(MUSIC, 100, t0);
        assert_eq!(b.next(), Some(t0 + REST), "it's woken for the arrows");
        assert!(b.tick(t0 + REST));
        assert_eq!(b.opening(t0 + REST), 1.);
        // Out at once, they still aren't pressed at once.
        b.pointer(NEXT, 130, at(200));
        assert_eq!(b.lit(at(200)), None);
        assert_eq!(b.lit(at(400)), Some(Button::Song(Side::Next)));
        assert!(b.tick(at(400)));
        b.go(Side::Next, 0.5, at(1000));
        b.play(Some(&song(at(1200), "b", 2)), at(1200));
        let s = b.shine(at(1200));
        assert_eq!((s.level, s.flash), (0., 0.));
        assert!(s.cover.is_whole() && s.words.is_whole());
        assert!(matches!(s.says, Words::Song(..)));
        assert_eq!(s.tones[0], [2.; 3]);
        assert!(!b.moving(at(1200)));
        assert!(b.tick(at(1200) + LASTS - NAME_ENDS));
        assert_eq!(b.shine(at(3400)).says, Words::Day);
    }

    #[test]
    fn every_moment_it_asks_for_is_seen_to() {
        // The loop wakes when it says: each time something is done, and it
        // never asks for a moment gone by again.
        for motion in [true, false] {
            let t0 = Instant::now();
            let mut b = ready(t0);
            b.set_motion(motion);
            b.pointer(MUSIC, 100, t0);
            let mut woken = 0;
            while let Some(at) = b.next() {
                assert!(b.tick(at), "{woken}");
                assert!(b.next().is_none_or(|n| n > at));
                woken += 1;
                if woken == 1 {
                    b.go(Side::Next, 0.5, at);
                    b.play(Some(&song(at, "b", 2)), at + ms(300));
                    b.left(at + ms(400));
                }
                assert!(woken < 10);
            }
            assert_eq!(woken, 4, "out, in, the date back, the end");
        }
    }
}
