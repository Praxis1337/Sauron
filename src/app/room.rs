//! The room on the Share page: where everybody near sits round you, the
//! threads of light between you and them, and what moves there.
//!
//! The nearest sit closest, on three arcs, and nobody covers anybody. Who
//! has a seat keeps it while they stay. `view/share` draws it all.

use iced::Point;
use sauron::share::{parse_post_coords, PeerInfo};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    time::{Duration, Instant},
};

/// The room's size, and what follows from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    pub width: f32,
    pub height: f32,
    pub small: bool,
}

/// A seat: which arc, and which place on it.
type Seat = (u8, u8);

/// The arcs, nearest first, in a room of 792 by 488 with you at (396, 322).
const BIG: [&[(f32, f32)]; 3] = [
    &[(304., 226.), (500., 222.), (196., 314.), (588., 308.)],
    &[
        (172., 150.),
        (632., 146.),
        (400., 124.),
        (68., 262.),
        (720., 266.),
    ],
    &[(712., 66.), (82., 70.), (270., 66.), (530., 66.)],
];
/// The same in a small one: 668 by 342, with you at (334, 210).
const SMALL: [&[(f32, f32)]; 3] = [
    &[(248., 148.), (420., 144.), (126., 158.), (542., 154.)],
    &[
        (334., 65.),
        (62., 222.),
        (606., 218.),
        (200., 63.),
        (468., 62.),
    ],
    &[(602., 64.), (66., 66.)],
];

impl Form {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            small: width < 720. || height < 420.,
        }
    }

    fn pick<T>(&self, small: T, big: T) -> T {
        if self.small {
            small
        } else {
            big
        }
    }

    /// The middle of your light. There's always the same room under it, for
    /// what you do next.
    pub fn you(&self) -> Point {
        Point::new(self.width / 2., self.height - self.pick(132., 166.))
    }

    /// How wide your light is.
    pub fn disc(&self) -> f32 {
        self.pick(56., 68.)
    }

    /// How wide a person is, with their name.
    pub fn person(&self) -> f32 {
        self.pick(118., 126.)
    }

    /// How many sit here, and how many can when they must.
    fn most(&self) -> (usize, usize) {
        self.pick((5, 8), (7, 11))
    }

    fn arcs(&self) -> [&'static [(f32, f32)]; 3] {
        self.pick(SMALL, BIG)
    }

    fn place(&self, (arc, n): Seat) -> Point {
        let (x, y) = self.arcs()[usize::from(arc)][usize::from(n)];
        let (width, you) = self.pick((668., 210.), (792., 322.));
        let half = self.person() / 2.;
        Point::new(
            (x * self.width / width).clamp(half, (self.width - half).max(half)),
            (y * self.you().y / you).max(HEAD),
        )
    }

    /// Where the rest are, when there are too many: the far corner.
    pub fn rest(&self) -> Point {
        self.place((2, 0))
    }
}

/// A person's name and post go this far above the middle of their light,
/// and the light this far below it.
pub const HEAD: f32 = 60.;
pub const FOOT: f32 = 18.;

/// Two people this near would cover each other.
fn covers(form: &Form, a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < form.person() && (a.y - b.y).abs() < 72.
}

/// How near a post is: 0 in your row, 1 in your cluster, 2 elsewhere; and
/// how far, to put the nearest first.
pub fn nearness(own: &str, post: &str) -> (u8, u32) {
    let (Some(a), Some(b)) = (parse_post_coords(own), parse_post_coords(post)) else {
        return (2, 9000);
    };
    let zone = match (a.0 == b.0, a.1 == b.1) {
        (true, true) => 0,
        (true, false) => 1,
        _ => 2,
    };
    // The names come from the network: any number may be in them.
    let away = |x: u32, y: u32, by: u32| x.abs_diff(y).min(99) * by;
    let far = away(a.0, b.0, 200) + away(a.1, b.1, 30) + away(a.2, b.2, 1);
    (zone, u32::from(zone) * 10_000 + far)
}

/// Somebody to seat.
#[derive(Clone, Copy, Debug)]
pub struct Guest {
    pub ip: IpAddr,
    pub zone: u8,
    pub far: u32,
    /// They can receive.
    pub on: bool,
    /// They stay in sight: picked, busy, or just found.
    pub must: bool,
}

/// Who sits where, the nearest first, and how many have no seat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seating {
    pub seats: Vec<(IpAddr, Seat)>,
    pub more: usize,
}

type Remembered = HashMap<(bool, IpAddr), (u8, Seat)>;

/// Seats who fits. `kept` is where they sat: they stay there if they can.
pub fn seat(form: &Form, guests: &[Guest], kept: &Remembered) -> Seating {
    let mut all: Vec<&Guest> = guests.iter().collect();
    all.sort_by_key(|g| (g.far + if g.on { 0 } else { 1200 }, g.ip));
    let (most, cap) = form.most();
    // "1 more" would take the room of that one.
    let most = if all.len() == most + 1 {
        most + 1
    } else {
        most
    };
    let mut shown: Vec<&Guest> = all.iter().copied().filter(|g| g.must).take(cap).collect();
    for g in &all {
        if shown.len() >= most {
            break;
        }
        if !shown.iter().any(|s| s.ip == g.ip) {
            shown.push(g);
        }
    }
    let nobody = Remembered::new();
    let mut kept = kept;
    loop {
        let more = all.len() - shown.len();
        shown.sort_by_key(|g| (g.far, g.ip));
        let (seats, lost) = try_seats(form, &shown, more > 0, kept);
        if lost == 0 {
            return Seating { seats, more };
        }
        // Everybody moves up; if that's not enough, the last one waits
        // outside, someone nothing goes on with if there's one.
        if !kept.is_empty() {
            kept = &nobody;
            continue;
        }
        let last = shown.iter().rposition(|g| !g.must);
        shown.remove(last.unwrap_or(shown.len() - 1));
    }
}

/// Seats for `shown`, and how many of them found none.
fn try_seats(
    form: &Form,
    shown: &[&Guest],
    more: bool,
    kept: &Remembered,
) -> (Vec<(IpAddr, Seat)>, usize) {
    let mut used: Vec<Point> = more.then(|| form.rest()).into_iter().collect();
    let mut found: HashMap<IpAddr, Seat> = HashMap::new();
    let free = |used: &[Point], at: Point| !used.iter().any(|u| covers(form, *u, at));
    for g in shown {
        if let Some((zone, seat)) = kept.get(&(form.small, g.ip)) {
            let at = form.place(*seat);
            if *zone == g.zone && free(&used, at) {
                found.insert(g.ip, *seat);
                used.push(at);
            }
        }
    }
    for g in shown {
        if found.contains_key(&g.ip) {
            continue;
        }
        let z = i8::try_from(g.zone).unwrap_or(2);
        let seat = [z, z + 1, z + 2, z - 1, z - 2]
            .into_iter()
            .filter(|arc| (0..3).contains(arc))
            .flat_map(|arc| {
                let places = form.arcs()[arc as usize].len() as u8;
                (0..places).map(move |n| (arc as u8, n))
            })
            .find(|seat| free(&used, form.place(*seat)));
        if let Some(seat) = seat {
            found.insert(g.ip, seat);
            used.push(form.place(seat));
        }
    }
    let seats: Vec<_> = shown
        .iter()
        .filter_map(|g| Some((g.ip, *found.get(&g.ip)?)))
        .collect();
    let lost = shown.len() - seats.len();
    (seats, lost)
}

/// A thread of light: a curve from one point to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub from: Point,
    pub by: Point,
    pub to: Point,
}

fn between(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

impl Curve {
    pub fn at(&self, t: f32) -> Point {
        between(
            between(self.from, self.by, t),
            between(self.by, self.to, t),
            t,
        )
    }

    /// Only its first `t`.
    pub fn upto(&self, t: f32) -> Self {
        Self {
            from: self.from,
            by: between(self.from, self.by, t),
            to: self.at(t),
        }
    }

    fn back(self) -> Self {
        Self {
            from: self.to,
            by: self.by,
            to: self.from,
        }
    }
}

/// The thread between you and somebody at `to`, bent so it crosses none of
/// `others`. It starts and ends at the edge of the lights. `here`: it comes
/// to you.
pub fn thread(form: &Form, to: Point, others: &[Point], here: bool) -> Curve {
    let you = form.you();
    let away = you.distance(to).max(1.);
    let side = (-(to.y - you.y) / away, (to.x - you.x) / away);
    let mut best: Option<(f32, Curve)> = None;
    for bend in [0.14, -0.14, 0.26, -0.26, 0.04, -0.38, 0.38f32] {
        let k = if to.x < you.x { -bend } else { bend } * away;
        let curve = Curve {
            from: you,
            by: Point::new(
                (you.x + to.x) / 2. + side.0 * k,
                (you.y + to.y) / 2. + side.1 * k,
            ),
            to,
        };
        let mut worse = bend.abs() * 4.;
        for i in 0..21 {
            let p = curve.at(0.1 + i as f32 * 0.04);
            if p.y > you.y + form.disc() / 2. {
                worse += 3.;
            }
            if p.x < 14. || p.x > form.width - 14. || p.y < 14. {
                worse += 9.;
            }
            let crossed = |o: &&Point| {
                (p.x - o.x).abs() < form.person() / 2. + 14. && p.y > o.y - HEAD && p.y < o.y + FOOT
            };
            worse += 3. * others.iter().filter(crossed).count() as f32;
        }
        if best.is_none_or(|(least, _)| worse < least) {
            best = Some((worse, curve));
        }
    }
    let whole = best.map_or(
        Curve {
            from: you,
            by: between(you, to, 0.5),
            to,
        },
        |(_, curve)| curve,
    );
    // Only what's between the two lights.
    let step = |i: i32| i as f32 / 100.;
    let start = (0..50).map(step).find(|t| {
        let p = whole.at(*t);
        p.distance(you) >= form.disc() / 2. + 3.
    });
    let end = (0..50)
        .map(|i| 1. - step(i))
        .find(|t| whole.at(*t).distance(to) >= FOOT);
    let (start, end) = (start.unwrap_or(0.5), end.unwrap_or(0.5));
    let (from, mid, to) = (whole.at(start), whole.at((start + end) / 2.), whole.at(end));
    let cut = Curve {
        from,
        by: Point::new(
            2. * mid.x - (from.x + to.x) / 2.,
            2. * mid.y - (from.y + to.y) / 2.,
        ),
        to,
    };
    if here {
        cut.back()
    } else {
        cut
    }
}

/// What opens over the page, one press away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// What you hold.
    Held,
    /// Some text to send.
    Text,
    /// Where files go, and who may send them.
    Save,
}

/// What the card under your light is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    /// The code of this person.
    Code(IpAddr),
    /// Everyone picked can be sent to at once.
    Send,
    /// They can't receive.
    Off(IpAddr),
    /// A transfer on its way, that didn't work, or that left something out.
    Going(u64),
    Failed(u64),
    LeftOut(u64),
}

/// What's under your light when there's no card there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Below {
    /// Files are held over the window, or a thread is being pulled.
    Drop,
    Pull,
    /// Only a line under the card.
    Asked,
    Offer(u64),
    /// Something arrived.
    Note(u64),
    Held,
    Choose,
}

/// A thread being pulled from your light: where it is, and who it would pick.
#[derive(Clone, Copy, Debug)]
pub struct Pull {
    pub at: Point,
    pub to: Option<IpAddr>,
}

/// Somebody in the room, on their way to a seat or out.
#[derive(Clone, Debug)]
pub struct Placed {
    pub peer: PeerInfo,
    from: Point,
    pub seat: Point,
    moved: Instant,
    came: Instant,
    left: Option<Instant>,
}

/// How long people take to change seats, and to come or go.
const MOVES: Duration = Duration::from_millis(700);
const COMES: Duration = Duration::from_millis(500);
/// How long the light takes to change, and what's under yours to come.
const LIGHTS: Duration = Duration::from_millis(600);
const SHOWS: Duration = Duration::from_millis(400);
/// The ring that goes through the room, and the flash of something arriving.
const RIPPLES: Duration = Duration::from_millis(1500);
/// A send that went well says so this long.
pub const FRESH: Duration = Duration::from_millis(4500);
/// What just came under the pointer can't be answered yet: a double-click
/// on the last one would answer it too.
pub const SETTLES: Duration = Duration::from_millis(700);

fn part(since: Instant, now: Instant, whole: Duration) -> f32 {
    (now.saturating_duration_since(since).as_secs_f32() / whole.as_secs_f32()).min(1.)
}

fn soft(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl Placed {
    pub fn at(&self, now: Instant) -> Point {
        between(self.from, self.seat, soft(part(self.moved, now, MOVES)))
    }

    /// How much of them shows.
    pub fn there(&self, now: Instant) -> f32 {
        let came = part(self.came, now, COMES);
        self.left
            .map_or(came, |left| came * (1. - part(left, now, COMES)))
    }

    pub fn leaving(&self) -> bool {
        self.left.is_some()
    }

    fn moving(&self, now: Instant) -> bool {
        self.left.is_some_and(|left| part(left, now, COMES) < 1.)
            || part(self.came, now, COMES) < 1.
            || (self.from != self.seat && part(self.moved, now, MOVES) < 1.)
    }
}

/// Something that is on or off, on its way there.
#[derive(Clone, Copy, Debug)]
struct Fade {
    on: bool,
    from: f32,
    at: Instant,
}

impl Fade {
    fn new(now: Instant) -> Self {
        let at = now.checked_sub(LIGHTS).unwrap_or(now);
        Self {
            on: false,
            from: 0.,
            at,
        }
    }

    fn level(&self, now: Instant) -> f32 {
        let to = f32::from(u8::from(self.on));
        self.from + (to - self.from) * soft(part(self.at, now, LIGHTS))
    }

    fn go(&mut self, on: bool, now: Instant, still: bool) {
        if self.on != on {
            let from = if still {
                f32::from(u8::from(on))
            } else {
                self.level(now)
            };
            *self = Self { on, from, at: now };
        }
    }

    fn moving(&self, now: Instant) -> bool {
        let to = f32::from(u8::from(self.on));
        self.from != to && part(self.at, now, LIGHTS) < 1.
    }
}

/// What the room remembers.
pub struct Room {
    pub menu: Option<Menu>,
    menu_at: Instant,
    /// The text held before its menu was opened, if text was.
    pub text_was: Option<String>,
    /// Whom the card under your light tells about.
    pub looking: Option<IpAddr>,
    /// Found by their post: they stay in sight.
    pub found: HashSet<IpAddr>,
    /// Transfers that ended and were read about.
    pub seen: HashSet<u64>,
    /// When transfers ended.
    pub ended: HashMap<u64, Instant>,
    pub pull: Option<Pull>,
    /// The code's field has the cursor for this person already.
    pub asked: Option<IpAddr>,
    /// Everyone's field has it.
    pub list_ready: bool,
    kept: Remembered,
    pub placed: Vec<Placed>,
    pub more: usize,
    form: Option<Form>,
    receiving: Fade,
    lifted: Fade,
    ripple: Option<Instant>,
    arrived: Option<Instant>,
    shown: (Option<Card>, Below),
    card_at: Instant,
    below_at: Instant,
    /// Since when it's seen: at once with Reduce motion.
    below_seen: Instant,
}

/// What [`Room::follow`] needs to know.
pub struct Now<'a> {
    pub form: Form,
    pub own: &'a str,
    pub peers: &'a [PeerInfo],
    pub must: &'a dyn Fn(&PeerInfo) -> bool,
    pub receiving: bool,
    pub card: Option<Card>,
    pub below: Below,
    /// Nothing moves: Reduce motion, or nobody looks.
    pub still: bool,
}

impl Room {
    pub fn new() -> Self {
        let now = Instant::now();
        let long_ago = now.checked_sub(MOVES).unwrap_or(now);
        Self {
            menu: None,
            menu_at: long_ago,
            text_was: None,
            looking: None,
            found: HashSet::new(),
            seen: HashSet::new(),
            ended: HashMap::new(),
            pull: None,
            asked: None,
            list_ready: false,
            kept: HashMap::new(),
            placed: Vec::new(),
            more: 0,
            form: None,
            receiving: Fade::new(now),
            lifted: Fade::new(now),
            ripple: None,
            arrived: None,
            shown: (None, Below::Choose),
            card_at: long_ago,
            below_at: long_ago,
            below_seen: long_ago,
        }
    }

    pub fn open(&mut self, menu: Option<Menu>) {
        if self.menu != menu {
            self.menu = menu;
            self.menu_at = Instant::now();
        }
    }

    /// A ring of light goes through the room.
    pub fn send_ripple(&mut self) {
        self.ripple = Some(Instant::now());
    }

    pub fn flash(&mut self) {
        self.arrived = Some(Instant::now());
    }

    /// The transfers there still are: the others are forgotten.
    pub fn keep_only(&mut self, ids: &HashSet<u64>) {
        self.seen.retain(|id| ids.contains(id));
        self.ended.retain(|id, _| ids.contains(id));
    }

    /// The page was left: nothing is open on it any more, and everybody is
    /// there at once when it's back.
    pub fn leave(&mut self) {
        self.open(None);
        (self.looking, self.pull, self.asked) = (None, None, None);
        self.form = None;
        self.placed.clear();
        self.found.clear();
    }

    /// Whether it was brought up to a room like this one.
    pub fn is(&self, form: Form) -> bool {
        self.form == Some(form)
    }

    /// How far the light of who was just sent something has opened.
    pub fn bloom(&self, id: u64, now: Instant) -> Option<f32> {
        let at = self.ended.get(&id)?;
        Some(part(*at, now, RIPPLES)).filter(|t| *t < 1.)
    }

    /// Brings the room up to what's true now, softly.
    pub fn follow(&mut self, to: &Now, now: Instant) {
        // Another window size: the room is that size at once.
        let resized = self.form != Some(to.form);
        let still = to.still || resized;
        self.form = Some(to.form);
        self.receiving.go(to.receiving, now, to.still);
        let lifted = matches!(to.below, Below::Drop | Below::Pull);
        self.lifted.go(lifted, now, to.still);
        let past = now.checked_sub(MOVES).unwrap_or(now);
        let when = if to.still { past } else { now };
        if self.shown.0 != to.card {
            self.card_at = when;
        }
        if self.shown.1 != to.below {
            (self.below_at, self.below_seen) = (now, when);
        }
        self.shown = (to.card, to.below);

        let guests: Vec<Guest> = to
            .peers
            .iter()
            .map(|p| {
                let (zone, far) = nearness(to.own, &p.host);
                Guest {
                    ip: p.ip,
                    zone,
                    far,
                    on: p.receiving,
                    must: self.found.contains(&p.ip) || (to.must)(p),
                }
            })
            .collect();
        let seating = seat(&to.form, &guests, &self.kept);
        self.more = seating.more;
        // Those who left the network come back to another seat.
        self.kept
            .retain(|(_, ip), _| guests.iter().any(|g| g.ip == *ip));
        let mut placed = Vec::with_capacity(seating.seats.len());
        for (ip, seat) in seating.seats {
            let (Some(peer), Some(guest)) = (
                to.peers.iter().find(|p| p.ip == ip),
                guests.iter().find(|g| g.ip == ip),
            ) else {
                continue;
            };
            self.kept.insert((to.form.small, ip), (guest.zone, seat));
            let at = to.form.place(seat);
            let before = self.placed.iter().find(|p| p.peer.ip == ip && !p.leaving());
            placed.push(match before {
                Some(p) if still => Placed {
                    peer: peer.clone(),
                    from: at,
                    seat: at,
                    came: if to.still { past } else { p.came },
                    ..p.clone()
                },
                Some(p) if p.seat == at => Placed {
                    peer: peer.clone(),
                    ..p.clone()
                },
                Some(p) => Placed {
                    peer: peer.clone(),
                    from: p.at(now),
                    seat: at,
                    moved: now,
                    ..p.clone()
                },
                None => Placed {
                    peer: peer.clone(),
                    from: at,
                    seat: at,
                    moved: when,
                    came: when,
                    left: None,
                },
            });
        }
        if !still {
            for p in &self.placed {
                let gone = !placed.iter().any(|q| q.peer.ip == p.peer.ip);
                let left = *p.left.as_ref().unwrap_or(&now);
                if gone && part(left, now, COMES) < 1. {
                    placed.push(Placed {
                        left: Some(left),
                        ..p.clone()
                    });
                }
            }
        }
        self.placed = placed;
        if to.still {
            (self.ripple, self.arrived) = (None, None);
            self.menu_at = self.menu_at.min(past);
        }
    }

    /// Something in the room moves.
    pub fn moving(&self, now: Instant) -> bool {
        let on = |at: Option<Instant>| at.is_some_and(|at| part(at, now, RIPPLES) < 1.);
        self.placed.iter().any(|p| p.moving(now))
            // The light of who was just sent something.
            || self.ended.values().any(|at| part(*at, now, RIPPLES) < 1.)
            || self.receiving.moving(now)
            || self.lifted.moving(now)
            || on(self.ripple)
            || on(self.arrived)
            || part(self.menu_at, now, SHOWS) < 1.
            || part(self.card_at, now, SHOWS) < 1.
            || part(self.below_seen, now, SHOWS) < 1.
    }

    /// Whether what's under your light has been there long enough to be
    /// meant when it's pressed.
    pub fn settled(&self) -> bool {
        self.below_at.elapsed() >= SETTLES
    }

    /// How far each has come: the light of Receive, the light while
    /// something is held over the room, the card, what's under it, the menu.
    pub fn light(&self, now: Instant) -> f32 {
        self.receiving.level(now)
    }
    pub fn lift(&self, now: Instant) -> f32 {
        self.lifted.level(now)
    }
    pub fn card_in(&self, now: Instant) -> f32 {
        soft(part(self.card_at, now, SHOWS))
    }
    pub fn below_in(&self, now: Instant) -> f32 {
        soft(part(self.below_seen, now, SHOWS))
    }
    pub fn menu_in(&self, now: Instant) -> f32 {
        soft(part(self.menu_at, now, SHOWS))
    }

    /// How far the ring has gone, and the flash.
    pub fn ripple(&self, now: Instant) -> Option<f32> {
        self.ripple
            .map(|at| part(at, now, RIPPLES))
            .filter(|t| *t < 1.)
    }
    pub fn arrival(&self, now: Instant) -> Option<f32> {
        self.arrived
            .map(|at| part(at, now, RIPPLES))
            .filter(|t| *t < 1.)
    }

    /// Whom a thread pulled to `at` would pick, of those `can` says.
    pub fn nearest(&self, at: Point, can: impl Fn(&PeerInfo) -> bool) -> Option<IpAddr> {
        self.placed
            .iter()
            .filter(|p| !p.leaving() && can(&p.peer))
            .map(|p| {
                let middle = Point::new(p.seat.x, p.seat.y - 14.);
                (middle.distance(at), p.peer.ip)
            })
            .filter(|(away, _)| *away < 62.)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, ip)| ip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "c2r3p13";

    fn forms() -> [Form; 4] {
        [
            Form::new(792., 488.),
            Form::new(778., 460.),
            Form::new(668., 342.),
            Form::new(635., 318.),
        ]
    }

    fn guest(n: u8, host: &str, on: bool) -> Guest {
        let (zone, far) = nearness(OWN, host);
        Guest {
            ip: IpAddr::from([10, 12, 3, n]),
            zone,
            far,
            on,
            must: false,
        }
    }

    fn crowd(n: u8) -> Vec<Guest> {
        (1..=n)
            .map(|i| {
                let host = match i % 3 {
                    0 => format!("c2r3p{i}"),
                    1 => format!("c2r{}p{i}", 4 + i % 5),
                    _ => format!("c{}r1p{i}", 3 + i % 4),
                };
                guest(i, &host, i % 4 != 0)
            })
            .collect()
    }

    fn apart(form: &Form, s: &Seating) {
        let mut at: Vec<Point> = s.seats.iter().map(|(_, seat)| form.place(*seat)).collect();
        at.extend((s.more > 0).then(|| form.rest()));
        for (i, a) in at.iter().enumerate() {
            assert!(a.y >= HEAD && a.y < form.height - FOOT, "{form:?} {a:?}");
            assert!(a.x >= form.person() / 2. && a.x <= form.width - form.person() / 2.);
            for b in &at[i + 1..] {
                assert!(!covers(form, *a, *b), "{form:?}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn nobody_covers_anybody_and_all_are_counted() {
        for form in forms() {
            for n in 0..40 {
                let all = crowd(n);
                let s = seat(&form, &all, &HashMap::new());
                assert_eq!(s.seats.len() + s.more, usize::from(n));
                assert_ne!(s.more, 1, "one more would fit in that place");
                assert!(
                    n == 0 || s.seats.len() >= usize::from(n.min(4)),
                    "{form:?} {n}"
                );
                apart(&form, &s);
            }
        }
    }

    #[test]
    fn the_nearest_sit_closest_and_the_picked_stay() {
        let form = Form::new(792., 488.);
        let all = [
            guest(1, "c1r4p7", true),
            guest(2, "c2r7p2", true),
            guest(3, "c2r3p11", true),
        ];
        let s = seat(&form, &all, &HashMap::new());
        let arcs: Vec<_> = s.seats.iter().map(|(ip, seat)| (*ip, seat.0)).collect();
        assert_eq!(arcs, [(all[2].ip, 0), (all[1].ip, 1), (all[0].ip, 2)]);
        let mut many = crowd(30);
        let far = many
            .iter_mut()
            .max_by_key(|g| g.far)
            .map(|g| {
                g.must = true;
                g.ip
            })
            .unwrap();
        for form in forms() {
            let s = seat(&form, &many, &HashMap::new());
            assert!(s.seats.iter().any(|(ip, _)| *ip == far));
            apart(&form, &s);
        }
        // Everybody at once: as many as there's room for.
        many.iter_mut().for_each(|g| g.must = true);
        for form in forms() {
            let s = seat(&form, &many, &HashMap::new());
            assert!(s.seats.len() >= 5 && s.seats.len() + s.more == 30);
            apart(&form, &s);
        }
    }

    #[test]
    fn how_near_a_post_is_comes_from_its_name() {
        assert_eq!(nearness(OWN, "c2r3p1").0, 0);
        assert_eq!(nearness(OWN, "c2r4p13").0, 1);
        assert_eq!(nearness(OWN, "c3r3p13").0, 2);
        assert_eq!(nearness(OWN, "laptop").0, 2);
        assert_eq!(nearness("laptop", "c2r3p1").0, 2);
        // A made-up one can't overflow.
        let _ = nearness("c0r0p0", "c4294967295r4294967295p4294967295");
        assert!(nearness(OWN, "c2r3p12").1 < nearness(OWN, "c2r3p1").1);
    }

    fn peer(g: &Guest, host: &str) -> PeerInfo {
        PeerInfo {
            host: host.into(),
            user: "someone".into(),
            ip: g.ip,
            tcp_port: 1,
            relation: String::new(),
            receiving: g.on,
        }
    }

    fn now(form: Form, peers: &[PeerInfo]) -> Now<'_> {
        Now {
            form,
            own: OWN,
            peers,
            must: &|_| false,
            receiving: false,
            card: None,
            below: Below::Choose,
            still: false,
        }
    }

    #[test]
    fn who_sits_down_keeps_the_seat_and_leaves_softly() {
        let form = Form::new(792., 488.);
        let a = peer(&guest(1, "c2r3p11", true), "c2r3p11");
        let b = peer(&guest(2, "c2r3p12", true), "c2r3p12");
        let mut room = Room::new();
        let t = Instant::now();
        room.follow(&now(form, std::slice::from_ref(&a)), t);
        let seat = room.placed[0].seat;
        assert!(room.placed[0].there(t) < 0.01 && room.moving(t));
        let later = t + COMES;
        assert_eq!(room.placed[0].there(later), 1.);
        assert!(!room.moving(t + MOVES));
        // Someone nearer comes: nobody has to get up.
        let both = [a.clone(), b.clone()];
        room.follow(&now(form, &both), later);
        let at = |room: &Room, ip| room.placed.iter().find(|p| p.peer.ip == ip).unwrap().seat;
        assert_eq!(at(&room, a.ip), seat);
        assert_ne!(at(&room, b.ip), seat);
        // Gone: still seen a moment, then no more.
        room.follow(&now(form, std::slice::from_ref(&b)), later);
        assert!(room.placed.iter().any(|p| p.peer.ip == a.ip && p.leaving()));
        room.follow(&now(form, std::slice::from_ref(&b)), later + COMES);
        assert_eq!(room.placed.len(), 1);
        // Reduce motion: at once.
        let calm = Now {
            still: true,
            ..now(form, &both)
        };
        room.follow(&calm, later + COMES);
        assert!(room.placed.iter().all(|p| p.there(later + COMES) == 1.));
    }

    #[test]
    fn a_thread_goes_from_light_to_light_round_the_names() {
        for form in forms() {
            let all = crowd(12);
            let s = seat(&form, &all, &HashMap::new());
            let at: Vec<Point> = s.seats.iter().map(|(_, seat)| form.place(*seat)).collect();
            for to in &at {
                let others: Vec<Point> = at.iter().copied().filter(|p| p != to).collect();
                let out = thread(&form, *to, &others, false);
                assert!(out.from.distance(form.you()) >= form.disc() / 2.);
                assert!((FOOT - 0.1..FOOT + 12.).contains(&out.to.distance(*to)));
                for i in 0..=20 {
                    let p = out.at(i as f32 / 20.);
                    assert!(p.x > 0. && p.x < form.width && p.y > 0., "{form:?} {p:?}");
                }
                let here = thread(&form, *to, &others, true);
                assert_eq!((here.from, here.to), (out.to, out.from));
                let half = out.upto(0.5);
                assert!(half.to.distance(out.at(0.5)) < 0.01);
                assert!(half.at(0.5).distance(out.at(0.25)) < 0.01);
            }
        }
    }

    #[test]
    fn a_double_click_cannot_answer_what_just_came() {
        let form = Form::new(792., 488.);
        let mut room = Room::new();
        assert!(room.settled());
        let offered = Now {
            below: Below::Offer(2),
            still: true,
            ..now(form, &[])
        };
        room.follow(&offered, Instant::now());
        assert!(!room.settled());
    }
}
