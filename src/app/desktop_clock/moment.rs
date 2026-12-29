//! Moments: something of Sauron's own just ended (a Focus round, the day's
//! hours, a file on its way), and the pill lights up and says so in the
//! date's place for a few seconds. It looks as a song's change does
//! (`bloom`), so it gives the same [`Shine`] to draw. The app says what
//! happened; the island shows it once the pill is free, one at a time.
//! Pure state and timing, so it can be tested.
use super::bloom::{ease_gather, ease_light, Colour, Melt, Shine, Words, LASTS, NAME_ENDS, SINK};
use chrono::NaiveDate;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// How long one waits for the pill before it's old news.
const WAITS: Duration = Duration::from_secs(5);
/// The day's goal is worth waiting longer for: a card may be open.
const GOAL_WAITS: Duration = Duration::from_secs(30 * 60);
/// What's said only once waits for a card to be closed.
const ONCE_WAITS: Duration = Duration::from_secs(60);
/// How many ids are remembered, so none shows twice.
const REMEMBERS: usize = 32;

/// A small sign: the Status zone's one mark, and what stands before a
/// moment's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// Notifications are unseen.
    Bell,
    Camera,
    Screen,
    /// Do not disturb.
    Moon,
    /// A call: only before words.
    Phone,
}

/// What happened, the first to show first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// An app started to use the camera, or a program to share the screen.
    Uses { screen: bool },
    /// The music paused for a call, or came back after it.
    Call { on: bool },
    /// Do not disturb was switched, on or off.
    Quiet { on: bool },
    /// A file (or text) got there: sent, or received.
    Arrived { sent: bool },
    /// A Focus round or sprint is over, or its break.
    Focus,
    /// The same, and a break begins.
    Rest,
    /// The Focus timer was stopped part way.
    Stopped,
    /// An eye break begins, or was put off.
    Eyes,
    /// Today's target, or the week's goal.
    Goal,
    /// A tour just closed: the island is here. Light alone, the date stays.
    Here,
    /// The camera, or the screen, is free again: light alone, drawn in.
    Freed { screen: bool },
    /// The pill dims the screen: how, before it shows it by itself.
    Slides,
    /// A file is on its way: only its name and whose, no light of its own.
    /// Anything else to say goes before it.
    Starts,
}

/// Light in the colours of the Focus timer, of Do not disturb, of a break,
/// and of what's fine.
pub const WARM: [Colour; 3] = [[204., 92., 60.], [186., 60., 100.], [184., 112., 44.]];
pub const NIGHT: [Colour; 3] = [[92., 98., 214.], [128., 82., 196.], [48., 96., 176.]];
pub const COOL: [Colour; 3] = [[52., 112., 192.], [38., 136., 146.], [100., 86., 198.]];
pub const LEAF: [Colour; 3] = [[52., 132., 86.], [150., 122., 42.], [38., 122., 128.]];

/// The light of a file on its way: warm sending, cool receiving.
pub fn way_tones(sent: bool) -> [Colour; 3] {
    if sent {
        [[217., 119., 87.], [212., 160., 90.], [226., 104., 92.]]
    } else {
        [[70., 140., 214.], [84., 178., 190.], [110., 120., 210.]]
    }
}

impl Kind {
    /// The light's colours.
    fn tones(self) -> [Colour; 3] {
        match self {
            Kind::Arrived { sent } => way_tones(sent),
            Kind::Starts => way_tones(true),
            Kind::Focus | Kind::Here => [[217., 119., 87.], [226., 160., 80.], [190., 74., 96.]],
            Kind::Rest => [[217., 119., 87.], [120., 120., 200.], [70., 140., 214.]],
            Kind::Goal => [[92., 170., 104.], [212., 172., 72.], [70., 150., 130.]],
            Kind::Uses { screen: false } | Kind::Freed { screen: false } => LEAF,
            Kind::Uses { screen: true } | Kind::Freed { screen: true } => {
                [[214., 150., 40.], [196., 104., 52.], [150., 120., 50.]]
            }
            Kind::Quiet { .. } => NIGHT,
            // The song's own, when there's a cover to take them from.
            Kind::Call { .. } => [[214., 96., 64.], [150., 70., 140.], [70., 80., 170.]],
            Kind::Eyes | Kind::Slides => COOL,
            Kind::Stopped => WARM,
        }
    }

    /// Where the light starts, in half widths from the pill's middle: at
    /// the timer, or at the time logged.
    fn from(self) -> f32 {
        match self {
            Kind::Focus | Kind::Rest | Kind::Stopped => 0.7,
            // At the time, where the pointer goes.
            Kind::Slides => 0.6,
            Kind::Goal => -0.1,
            // Where it was going: out on the right, in on the left.
            Kind::Arrived { sent: true } => 0.9,
            Kind::Arrived { sent: false } => -0.9,
            Kind::Starts | Kind::Here => 0.,
            // At the sign before its words, or where the sign goes after.
            Kind::Uses { .. } | Kind::Quiet { on: true } | Kind::Eyes => -0.82,
            Kind::Freed { .. } | Kind::Quiet { on: false } | Kind::Call { .. } => 0.8,
        }
    }

    /// Whether its light is drawn in, instead of opening: something went
    /// quiet.
    fn gathers(self) -> bool {
        matches!(
            self,
            Kind::Quiet { on: true } | Kind::Call { on: true } | Kind::Freed { .. } | Kind::Stopped
        )
    }

    /// Whether it's light alone: the date stays.
    fn wordless(self) -> bool {
        matches!(self, Kind::Here | Kind::Freed { .. })
    }

    /// The sign before its words.
    fn sign(self) -> Option<Sign> {
        match self {
            Kind::Uses { screen: false } => Some(Sign::Camera),
            Kind::Uses { screen: true } => Some(Sign::Screen),
            Kind::Quiet { on: true } => Some(Sign::Moon),
            Kind::Call { on: true } => Some(Sign::Phone),
            _ => None,
        }
    }

    /// How long it's up: longer when there's something to learn.
    fn lasts(self) -> Duration {
        match self {
            Kind::Slides => LASTS + Duration::from_millis(1400),
            _ => LASTS,
        }
    }

    fn waits(self) -> Duration {
        match self {
            Kind::Goal => GOAL_WAITS,
            Kind::Slides => ONCE_WAITS,
            _ => WAITS,
        }
    }
}

/// One moment, as the app tells the island.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    pub id: u64,
    pub kind: Kind,
    /// "Focus done", and what there's to say of it: "25 minutes".
    pub title: String,
    pub detail: String,
    /// Its light's colours, when they aren't its kind's.
    pub tones: Option<[[u8; 3]; 3]>,
    /// When it's no longer worth showing.
    pub until: Instant,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

impl Moment {
    pub fn new(kind: Kind, title: &str, detail: String, now: Instant) -> Self {
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            kind,
            title: title.to_owned(),
            detail,
            tones: None,
            until: now + kind.waits(),
        }
    }
}

/// How long one is up before it counts as read.
const READ: Duration = Duration::from_millis(1500);

/// The one on the pill.
struct Showing {
    moment: Moment,
    at: Instant,
    ends: Instant,
    /// Its words are still there.
    named: bool,
}

/// The island's moments: the one on the pill and those waiting. Kept across
/// rebuilds of its windows, so none shows twice.
pub struct Moments {
    motion: bool,
    began: Instant,
    waiting: Vec<Moment>,
    /// The latest one taken in (their numbers only go up), and the ones that
    /// showed.
    newest: u64,
    shown: VecDeque<u64>,
    /// Gone without having shown.
    missed: Vec<u64>,
    now: Option<Showing>,
    words: Words,
    said: Melt<Words>,
}

fn remember(ids: &mut VecDeque<u64>, id: u64) {
    if ids.len() >= REMEMBERS {
        ids.pop_front();
    }
    ids.push_back(id);
}

impl Moments {
    pub fn new(now: Instant) -> Self {
        Self {
            motion: true,
            began: now,
            waiting: Vec::new(),
            newest: 0,
            shown: VecDeque::new(),
            missed: Vec::new(),
            now: None,
            words: Words::Day,
            said: Melt::done(now),
        }
    }

    /// Whether things may move (Reduce motion is off).
    pub fn set_motion(&mut self, motion: bool) {
        self.motion = motion;
    }

    /// The app's latest ones: those not seen before wait their turn.
    pub fn bring(&mut self, latest: &[Moment]) {
        for m in latest {
            if m.id > self.newest {
                self.newest = m.id;
                if m.kind == Kind::Slides {
                    // Asked for again meanwhile: once is enough.
                    if self.teaches() {
                        continue;
                    }
                    self.waiting.retain(|w| w.kind != Kind::Slides);
                }
                self.waiting.push(m.clone());
            }
        }
    }

    /// One of the island's own: it waits its turn as the app's do. What it
    /// said of the same thing before is over (Do not disturb switched on,
    /// then off).
    pub fn say(&mut self, m: Moment, now: Instant) {
        let same = |k: Kind| std::mem::discriminant(&k) == std::mem::discriminant(&m.kind);
        self.waiting.retain(|w| !same(w.kind));
        if let Some(s) = self.now.as_mut().filter(|s| same(s.moment.kind)) {
            s.ends = now;
        }
        self.waiting.push(m);
    }

    /// Whether the pill says this one, did, or is about to: its
    /// notification needs no banner over it.
    pub fn tells(&self, id: u64) -> bool {
        self.shown.contains(&id) || self.waiting.iter().any(|m| m.id == id)
    }

    /// Those that never got to show, since last asked: their notifications
    /// get their banners after all.
    pub fn missed(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.missed)
    }

    /// Whether one is on the pill.
    pub fn showing(&self) -> bool {
        self.now.is_some()
    }

    /// Whether it's saying now that the pill dims the screen.
    pub fn teaches(&self) -> bool {
        let slides = |s: &Showing| s.moment.kind == Kind::Slides;
        self.now.as_ref().is_some_and(slides)
    }

    /// The pointer is where it said: it has been read, and leaves early.
    pub fn followed(&mut self, now: Instant) {
        if let Some(s) = self.now.as_mut().filter(|s| s.moment.kind == Kind::Slides) {
            s.ends = s.ends.min((s.at + READ).max(now) + SINK);
        }
    }

    /// Time going by; `free`: nothing is over the pill or more pressing on
    /// it. Whether anything shown changed.
    pub fn tick(&mut self, free: bool, now: Instant) -> bool {
        let mut changed = false;
        let (waiting, old) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|m| now < m.until);
        self.waiting = waiting;
        self.missed.extend(old.iter().map(|m: &Moment| m.id));
        if !free {
            // Something covers it: it's over, and doesn't come back.
            if let Some(s) = self.now.take() {
                // Too soon to have been read: its banner says it.
                if now.saturating_duration_since(s.at) < READ {
                    self.shown.retain(|id| *id != s.moment.id);
                    self.missed.push(s.moment.id);
                }
                self.words = Words::Day;
                self.said = Melt::done(now);
                changed = true;
            }
            return changed;
        }
        // What a file is called gives way to anything else.
        if self.waiting.iter().any(|m| m.kind != Kind::Starts) {
            self.waiting.retain(|m| m.kind != Kind::Starts);
            self.now.take_if(|s| s.moment.kind == Kind::Starts);
        }
        if let Some(s) = &mut self.now {
            if s.named && now + NAME_ENDS >= s.ends {
                s.named = false;
                let was = std::mem::replace(&mut self.words, Words::Day);
                self.said.start(was, 0., 0., now);
                changed = true;
            }
            if now >= s.ends {
                // The slider comes next, before anything else that waits.
                let slides = s.moment.kind == Kind::Slides;
                self.now = None;
                changed = true;
                if slides {
                    // They wait for that too.
                    for w in &mut self.waiting {
                        w.until = w.until.max(now + WAITS);
                    }
                    return changed;
                }
            }
        }
        if self.now.is_none() {
            let next = (0..self.waiting.len()).min_by_key(|&i| self.waiting[i].kind);
            if let Some(m) = next.map(|i| self.waiting.remove(i)) {
                remember(&mut self.shown, m.id);
                // Light alone leaves the date where it is.
                let named = !m.kind.wordless();
                if named {
                    let (title, detail) = (m.title.clone(), m.detail.clone());
                    let says = match m.kind.sign() {
                        Some(sign) => Words::Sign(sign, title, detail),
                        None => Words::Song(title, detail),
                    };
                    let was = std::mem::replace(&mut self.words, says);
                    self.said.start(was, 0., 0.07, now);
                }
                self.now = Some(Showing {
                    at: now,
                    ends: now + m.kind.lasts(),
                    moment: m,
                    named,
                });
                changed = true;
            }
        }
        changed
    }

    /// When [`Self::tick`] next has something to do.
    pub fn next(&self) -> Option<Instant> {
        let on = self.now.as_ref().map(|s| {
            if s.named {
                s.ends.checked_sub(NAME_ENDS).unwrap_or(s.ends)
            } else {
                s.ends
            }
        });
        let old = self.waiting.iter().map(|m| m.until).min();
        [on, old].into_iter().flatten().min()
    }

    /// Whether anything moves now.
    pub fn moving(&self) -> bool {
        self.motion && self.now.is_some()
    }

    /// The words in the date's place, to make room for.
    pub fn words(&self) -> Option<(&str, &str)> {
        match &self.words {
            Words::Song(title, detail) | Words::Sign(_, title, detail) => Some((title, detail)),
            Words::Day => None,
        }
    }

    /// The sign before them.
    pub fn sign(&self) -> Option<Sign> {
        match &self.words {
            Words::Sign(sign, ..) => Some(*sign),
            _ => None,
        }
    }

    /// How it looks now, if one shows.
    pub fn shine(&self, now: Instant) -> Option<Shine> {
        let s = self.now.as_ref()?;
        let since = |at: Instant| now.saturating_duration_since(at).as_secs_f32();
        let tones = s.moment.tones.map(|t| t.map(|c| c.map(f32::from)));
        let tones = tones.unwrap_or_else(|| s.moment.kind.tones());
        let mut shine = Shine::plain(tones, self.words.clone());
        if self.motion {
            let sinks = s.ends.saturating_duration_since(now).as_secs_f32() / SINK.as_secs_f32();
            let (age, t, from) = (since(s.at), since(self.began), s.moment.kind.from());
            let light = if s.moment.kind.gathers() {
                ease_gather(age, t, from)
            } else {
                ease_light(age, t, sinks, from)
            };
            (shine.level, shine.reach, shine.spots, shine.sway) = light;
            if s.moment.kind == Kind::Starts {
                shine.level = 0.;
            }
            shine.words = self.said.melting(now);
        } else if s.moment.kind == Kind::Here {
            // Light is all it says: without motion it's there, still.
            (shine.level, shine.reach, shine.spots, shine.sway) = ease_light(10., 0., 1., 0.);
        }
        Some(shine)
    }
}

/// How long the light of a file on its way takes to reach where it's got
/// to, and to go once it's over; how often it's drawn meanwhile.
const REACHES: f32 = 0.45;
const FADES: f32 = 0.35;
const STEP: Duration = Duration::from_millis(50);

/// A file on its way, as the pill's light shows it: `share` of it done (0
/// to 1), filling from the left as it's sent and from the right as it
/// comes; `a` of the light there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Going {
    pub sent: bool,
    pub share: f32,
    pub a: f32,
}

/// The light of the file on its way. It eases from one percent to the next
/// a few times a second, and stands still in between.
#[derive(Default)]
pub struct Way {
    motion: bool,
    /// Which, which way, how far it was and is, since when.
    file: Option<(u64, bool, f32, f32, Instant)>,
    /// It's over, since then.
    gone: Option<Instant>,
    step: Option<Instant>,
}

impl Way {
    pub fn set_motion(&mut self, motion: bool) {
        self.motion = motion;
    }

    /// The file on its way now, if any: its id, whether it's being sent,
    /// and how far (0 to 1). Whether it's to be drawn again.
    pub fn tick(&mut self, file: Option<(u64, bool, f32)>, now: Instant) -> bool {
        let mut changed = false;
        match file {
            Some((id, sent, to)) => {
                let same = self
                    .file
                    .is_some_and(|f| f.0 == id && f.3 == to && self.gone.is_none());
                if !same {
                    let from = match self.file {
                        Some(f) if f.0 == id => self.share(now).min(to),
                        _ => 0.,
                    };
                    self.file = Some((id, sent, from, to, now));
                    self.gone = None;
                    changed = true;
                }
            }
            None if self.file.is_some() && self.gone.is_none() => {
                self.gone = Some(now);
                changed = true;
            }
            None => {}
        }
        if self.step.is_some_and(|at| now >= at) {
            changed = true;
        }
        if changed {
            if self.going(now).is_none() {
                self.file = None;
                self.gone = None;
            }
            self.step = self.easing(now).then_some(now + STEP);
        }
        changed
    }

    fn since(&self, at: Instant, now: Instant) -> f32 {
        now.saturating_duration_since(at).as_secs_f32()
    }

    fn easing(&self, now: Instant) -> bool {
        self.motion
            && (self.gone.is_some()
                || self
                    .file
                    .is_some_and(|(.., at)| self.since(at, now) < REACHES))
    }

    fn share(&self, now: Instant) -> f32 {
        let Some((.., from, to, at)) = self.file else {
            return 0.;
        };
        if !self.motion {
            return to;
        }
        let t = (self.since(at, now) / REACHES).min(1.);
        from + (to - from) * t * (2. - t)
    }

    /// When it's next to be drawn.
    pub fn next(&self) -> Option<Instant> {
        self.step
    }

    /// How it looks now, if there's any of it.
    pub fn going(&self, now: Instant) -> Option<Going> {
        let (_, sent, ..) = self.file?;
        let a = match self.gone {
            Some(at) if self.motion => 1. - self.since(at, now) / FADES,
            Some(_) => 0.,
            None => 1.,
        };
        (a > 0.).then(|| Going {
            sent,
            share: self.share(now),
            a,
        })
    }
}

/// Which goal was reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reached {
    Today,
    Week,
}

/// The hours as last looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hours {
    pub date: NaiveDate,
    /// Logged today, and on the week's days before.
    pub active: u64,
    pub before: u64,
    /// Today's target, if there's one, and the week's goal.
    pub need: Option<u64>,
    pub goal: u64,
}

/// Tells when a goal is reached by time going by: never by the goal, a
/// setting or an Attendo report changing, and once a day at most.
#[derive(Debug, Default)]
pub struct GoalWatch {
    last: Option<Hours>,
    told: Option<NaiveDate>,
}

impl GoalWatch {
    pub fn look(&mut self, h: Hours) -> Option<Reached> {
        let last = self.last.replace(h)?;
        if last.date != h.date || self.told == Some(h.date) {
            return None;
        }
        let crossed = |goal: u64, had: u64| last.active + had < goal && h.active + had >= goal;
        let week = last.goal == h.goal && last.before == h.before && crossed(h.goal, h.before);
        let today = last.need == h.need && h.need.is_some_and(|n| crossed(n, 0));
        let reached = if week {
            Reached::Week
        } else if today {
            Reached::Today
        } else {
            return None;
        };
        self.told = Some(h.date);
        Some(reached)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn one(kind: Kind, now: Instant) -> Moment {
        Moment::new(kind, "Focus done", "25 minutes".into(), now)
    }

    /// How to get to the slider is said once, however often it's asked for;
    /// it leaves early once followed, and the slider comes before what else
    /// waits.
    #[test]
    fn the_slider_s_words_make_way_for_it() {
        let t = Instant::now();
        let at = |n| t + ms(n);
        let says = || Moment::new(Kind::Slides, "Point at the time", "to dim".into(), t);
        let mut all = Moments::new(t);
        all.bring(&[says()]);
        all.bring(&[says(), says()]);
        all.tick(true, t);
        assert!(all.teaches() && all.waiting.is_empty());
        all.bring(&[says()]);
        assert!(all.waiting.is_empty());
        assert_eq!(all.now.as_ref().unwrap().ends, at(4000));
        // Something else happens, then the pointer gets to the time.
        all.bring(&[one(Kind::Focus, at(1900))]);
        all.followed(at(2000));
        all.followed(at(2100));
        let ends = at(2000) + SINK;
        assert_eq!(all.now.as_ref().unwrap().ends, ends);
        all.tick(true, ends - NAME_ENDS);
        assert!(all.teaches() && all.words().is_none());
        all.tick(true, ends);
        assert!(!all.showing() && all.waiting.len() == 1);
        // Still there once the slider has gone.
        all.tick(false, ends + ms(16));
        all.tick(true, ends + ms(4000));
        assert!(all.showing() && !all.teaches() && all.missed().is_empty());
        // Only its own words leave for a pointer.
        let before = all.now.as_ref().unwrap().ends;
        all.followed(ends + ms(4020));
        assert_eq!(all.now.as_ref().unwrap().ends, before);
    }

    #[test]
    fn here_is_light_alone_and_the_date_stays() {
        let t = Instant::now();
        let later = |ms| t + Duration::from_millis(ms);
        let here = || Moment::new(Kind::Here, "", String::new(), t);
        let mut all = Moments::new(t);
        all.set_motion(true);
        all.bring(&[here()]);
        assert!(all.tick(true, t));
        assert_eq!(all.words(), None);
        let s = all.shine(later(600)).unwrap();
        assert!(s.level > 0.5 && s.says == Words::Day && s.words.is_whole());
        assert_eq!(all.next(), Some(t + LASTS));
        assert!(all.tick(true, t + LASTS));
        assert!(!all.moving() && all.next().is_none());
        // Without motion it's there, still.
        let mut all = Moments::new(t);
        all.set_motion(false);
        all.bring(&[here()]);
        all.tick(true, t);
        let s = all.shine(later(100)).unwrap();
        assert!(s.level > 0.5 && s.reach > 0. && !all.moving());
    }

    #[test]
    fn a_moment_shows_once_then_the_date_is_back() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        let m = one(Kind::Focus, t);
        all.bring(std::slice::from_ref(&m));
        assert!(all.tells(m.id));
        assert!(all.tick(true, t));
        assert_eq!(all.words(), Some(("Focus done", "25 minutes")));
        assert!(all.moving());
        assert!(all.shine(t + ms(600)).unwrap().level > 0.9);
        // The same frame again brings nothing new.
        all.bring(std::slice::from_ref(&m));
        assert!(all.tick(true, t + LASTS - NAME_ENDS));
        assert_eq!(all.words(), None);
        assert!(all.tick(true, t + LASTS));
        assert!(!all.showing() && !all.moving());
        assert!(all.shine(t + LASTS).is_none());
        assert_eq!(all.next(), None, "nothing keeps the island awake");
        assert!(all.tells(m.id), "its banner may come late");
    }

    #[test]
    fn one_covered_before_it_was_read_gives_its_banner_back() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        let (a, b) = (one(Kind::Focus, t), one(Kind::Goal, t));
        all.bring(&[a.clone(), b.clone()]);
        all.tick(true, t);
        all.tick(false, t + ms(300));
        assert_eq!(all.missed(), [a.id]);
        assert!(!all.tells(a.id));
        // Read by then: it's done, and is never taken in again.
        all.tick(true, t + ms(400));
        all.tick(false, t + ms(400) + READ);
        assert!(all.missed().is_empty() && all.tells(b.id));
        all.bring(&[a, b]);
        assert!(!all.tick(true, t + ms(3000)) && !all.showing());
    }

    #[test]
    fn one_that_never_showed_gives_its_banner_back() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        let m = one(Kind::Focus, t);
        all.bring(std::slice::from_ref(&m));
        assert!(!all.tick(false, t));
        assert_eq!(all.next(), Some(m.until));
        assert!(all.missed().is_empty());
        all.tick(true, m.until);
        assert!(!all.showing());
        assert_eq!(all.missed(), [m.id]);
        assert!(!all.tells(m.id));
    }

    #[test]
    fn something_over_the_pill_ends_it() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        all.bring(&[one(Kind::Focus, t)]);
        all.tick(true, t);
        assert!(all.tick(false, t + ms(300)));
        assert_eq!(all.words(), None);
        assert!(!all.tick(true, t + ms(400)), "it doesn't come back");
    }

    #[test]
    fn focus_goes_before_the_goal_which_waits() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        let goal = Moment::new(Kind::Goal, "Today's target done", "4h 18m".into(), t);
        all.bring(&[goal, one(Kind::Focus, t)]);
        all.tick(true, t);
        assert_eq!(all.words().unwrap().0, "Focus done");
        all.tick(true, t + LASTS);
        assert_eq!(all.words().unwrap().0, "Today's target done");
    }

    #[test]
    fn with_reduce_motion_only_the_words_change() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        all.set_motion(false);
        all.bring(&[one(Kind::Rest, t)]);
        all.tick(true, t);
        let shine = all.shine(t + ms(500)).unwrap();
        assert_eq!(shine.level, 0.);
        assert!(shine.words.is_whole());
        assert!(!all.moving());
        assert!(all.next().is_some(), "the words still go in time");
    }

    #[test]
    fn a_file_s_name_gives_way_to_its_arrival() {
        let t = Instant::now();
        let mut all = Moments::new(t);
        let say = |kind, title| Moment::new(kind, title, String::new(), t);
        all.bring(&[say(Kind::Starts, "Receiving")]);
        all.tick(true, t);
        assert_eq!(all.words().unwrap().0, "Receiving");
        assert_eq!(all.shine(t + ms(500)).unwrap().level, 0.);
        all.bring(&[say(Kind::Arrived { sent: false }, "Received")]);
        all.tick(true, t + ms(600));
        assert_eq!(all.words().unwrap().0, "Received");
        assert!(all.missed().is_empty());
    }

    #[test]
    fn a_file_s_light_stands_still_between_percents() {
        let t = Instant::now();
        let mut w = Way::default();
        w.set_motion(true);
        assert!(!w.tick(None, t) && w.next().is_none());
        assert!(w.tick(Some((1, true, 0.4)), t));
        assert_eq!(w.next(), Some(t + STEP));
        let mut now = t;
        while let Some(at) = w.next() {
            assert!(at > now, "never twice at once");
            now = at;
            w.tick(Some((1, true, 0.4)), now);
            assert!(now < t + ms(700));
        }
        assert_eq!(w.going(now).unwrap().share, 0.4);
        assert!(!w.tick(Some((1, true, 0.4)), now + ms(500)));
        // Over: it goes, and then nothing's left to draw.
        assert!(w.tick(None, now));
        while let Some(at) = w.next() {
            now = at;
            w.tick(None, now);
        }
        assert_eq!(w.going(now), None);
        // Without motion it's simply there, then simply gone.
        w.set_motion(false);
        w.tick(Some((2, false, 0.7)), now);
        assert_eq!(w.going(now).unwrap().share, 0.7);
        assert_eq!(w.next(), None);
        w.tick(None, now);
        assert_eq!(w.going(now), None);
    }

    fn hours(active: u64) -> Hours {
        Hours {
            date: NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(),
            active,
            before: 1000,
            need: Some(500),
            goal: 3000,
        }
    }

    #[test]
    fn a_goal_is_told_once_as_time_reaches_it() {
        let mut w = GoalWatch::default();
        assert_eq!(w.look(hours(600)), None, "the first look only remembers");
        let mut w = GoalWatch::default();
        w.look(hours(499));
        assert_eq!(w.look(hours(500)), Some(Reached::Today));
        w.look(hours(490));
        assert_eq!(w.look(hours(501)), None, "once a day");
        let next = |active| Hours {
            date: NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
            ..hours(active)
        };
        assert_eq!(w.look(next(499)), None);
        assert_eq!(w.look(next(500)), Some(Reached::Today));
    }

    #[test]
    fn the_week_goes_before_today() {
        let mut w = GoalWatch::default();
        let last_day = |active| Hours {
            need: Some(2000),
            ..hours(active)
        };
        w.look(last_day(1999));
        assert_eq!(w.look(last_day(2000)), Some(Reached::Week));
    }

    #[test]
    fn changing_the_goal_reaches_nothing() {
        let mut w = GoalWatch::default();
        w.look(hours(400));
        let lower = |active| Hours {
            need: Some(300),
            goal: 1200,
            ..hours(active)
        };
        assert_eq!(w.look(lower(401)), None, "a lower goal");
        let report = Hours {
            before: 2700,
            ..lower(402)
        };
        assert_eq!(w.look(report), None, "a new report");
        let off = Hours {
            need: None,
            ..report
        };
        assert_eq!(w.look(off), None);
        assert_eq!(w.look(report), None, "the target shown again");
    }
}
