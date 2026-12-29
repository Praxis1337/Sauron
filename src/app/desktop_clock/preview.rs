//! The island as Settings › Island's preview shows it: drawn by the
//! island's own painter (`paint`), from the person's settings and a
//! made-up day. What the preview shows is then what the island would
//! show: where the seconds go, what a floating pill holds, the moon in Do
//! not disturb, how a banner grows.
use super::{
    behind::Frost,
    bloom::{Button, Shine},
    eyes::Lit,
    island::{ease, Grow, Island, Mode, Shape, GROWN_W, MORPH_FOR},
    media::Playing,
    model::{
        docked_height, Ask, Clock, Eyes, FocusNow, Frame, Live, Privacy, Sample, Totals, FLOAT_H,
        PILL_W,
    },
    moment::{Kind, Moment, Moments},
    notify::Notice,
    paint::{self, Calendar, Cards, Fonts, List, Marks, Notes},
    turning::CalNow,
    x11::GnomeClock,
};
use crate::app::attendo::{Report, Status, View};
use chrono::{DateTime, Local, NaiveDate, Timelike};
use sauron::{
    config::{Accent, ClockPrefs},
    logtime::Snapshot,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime},
};
use tiny_skia::Pixmap;

/// How long the island takes to grow into a banner or what it asks: the
/// preview needs frames for as long.
pub const GROWS_FOR: Duration = Duration::from_millis((MORPH_FOR * 1000.) as u64 + 50);

/// How long Attendo's ring takes to fill, after the card has grown.
const RING_FILLS: Duration = Duration::from_millis(900);

/// How many still pictures are kept: a view fading from one to another asks
/// for both on every pass.
const KEPT: usize = 6;

/// How long after its words came the island is shown saying them.
const SAYING: Duration = Duration::from_millis(1100);

/// Long enough after a change that nothing moves any more.
const SETTLED: Duration = Duration::from_secs(5);

/// What the island is busy with in the picture, beyond the time.
#[derive(Clone, Debug, PartialEq)]
pub enum Doing {
    Nothing,
    /// The camera is in use: its green sign.
    Camera,
    /// The Focus timer runs.
    Focus,
    /// Something plays, with what Sauron says of it.
    Music(Option<&'static str>),
    /// The music, with back, pause and next out as under the pointer.
    Buttons,
    /// The Today card, only its calendar.
    Day,
    /// The same card on Attendo's page.
    Attendo,
    /// A notification's banner peeks out.
    Banner,
    /// It asks something (an alert, an eye break, a Share offer), with
    /// the timed thing its pill shows meanwhile.
    Asks(Ask, Option<Live>),
}

impl Doing {
    /// Whether the island grows out of its pill for it.
    pub fn grows(&self) -> bool {
        matches!(self, Self::Banner | Self::Asks(..)) || self.is_card()
    }
    /// Whether it's the Today card.
    fn is_card(&self) -> bool {
        matches!(self, Self::Day | Self::Attendo)
    }
    /// How long it moves for: Attendo's ring fills once its page is open.
    pub fn moves_for(&self) -> Duration {
        match self {
            Self::Attendo => GROWS_FOR + RING_FILLS,
            _ if self.grows() => GROWS_FOR,
            _ => Duration::ZERO,
        }
    }
}

/// The picture asked for: the person's settings for the island, Sauron's
/// look, GNOME's clock as its top bar shows it, the bar's height, and
/// what the island is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub prefs: ClockPrefs,
    pub light: bool,
    pub accent: Accent,
    pub clock: GnomeClock,
    pub bar: i32,
    pub doing: Doing,
    /// The screen's dimming and the breaks, as the pill shows them.
    pub eyes: Eyes,
    /// What's behind the pill there, for its glass; it's black without.
    pub frost: Option<Arc<Frost>>,
}

/// The island's picture, at the size it's drawn on screen.
pub type Picture = iced::widget::image::Handle;

/// What of the passing time shows in a picture: the bar's clock, and the
/// timer's seconds when it counts them (the Today card shows neither), and
/// the day.
#[derive(PartialEq)]
struct Stamp {
    day: NaiveDate,
    clock: Option<String>,
    second: u32,
}

/// The island's fonts and what its drawing keeps, and the last pictures
/// drawn: the view asks for the same ones on every pass.
struct Painter {
    fonts: Fonts,
    /// Where every scene begins, on the painter's own clock: a picture
    /// depends only on how far into its scene it is.
    epoch: Instant,
    last: Vec<(Scene, Stamp, Picture)>,
}

/// One painter for the window: its fonts are read once.
static PAINTER: Mutex<Option<Painter>> = Mutex::new(None);
/// The painter's fonts are being read, off the window's thread.
static WARMING: AtomicBool = AtomicBool::new(false);

fn painter() -> std::sync::MutexGuard<'static, Option<Painter>> {
    PAINTER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the painter's fonts are still to be read: reading them can take
/// a moment the first time, so [`warm_up`] does it off the window's thread
/// (pictures wait for it, see [`picture`]).
pub fn needs_warming() -> bool {
    let cold = painter().is_none();
    if cold {
        WARMING.store(true, Ordering::Relaxed);
    }
    cold
}

/// Read the painter's fonts. Not for the window's thread.
pub fn warm_up() {
    painter().get_or_insert_with(Painter::new);
    WARMING.store(false, Ordering::Relaxed);
}

/// The island in `scene` at the time `wall`, `moved` into its scene
/// (None once it's still, or with Reduce motion). None while the painter
/// is being warmed up: the picture comes a moment later.
pub fn picture(scene: &Scene, wall: DateTime<Local>, moved: Option<Duration>) -> Option<Picture> {
    use std::sync::TryLockError::{Poisoned, WouldBlock};
    if WARMING.load(Ordering::Relaxed) {
        return None;
    }
    let mut guard = match PAINTER.try_lock() {
        Ok(guard) => guard,
        Err(Poisoned(e)) => e.into_inner(),
        Err(WouldBlock) => return None,
    };
    guard
        .get_or_insert_with(Painter::new)
        .picture(scene, wall, moved)
}

impl Painter {
    fn new() -> Self {
        Self {
            fonts: Fonts::new(),
            epoch: Instant::now(),
            last: Vec::new(),
        }
    }

    /// The picture, drawn again only when what it shows changed. One still
    /// moving is drawn each time.
    fn picture(
        &mut self,
        scene: &Scene,
        wall: DateTime<Local>,
        moved: Option<Duration>,
    ) -> Option<Picture> {
        let moved = moved.filter(|m| *m < scene.doing.moves_for());
        if moved.is_some() {
            return self.draw(scene, wall, moved);
        }
        let card = scene.doing.is_card();
        let stamp = Stamp {
            day: wall.date_naive(),
            clock: (scene.prefs.docked && !card).then(|| scene.clock.format(wall)),
            second: if scene.prefs.seconds && !card {
                wall.second()
            } else {
                0
            },
        };
        let kept = self.last.iter();
        if let Some((_, _, picture)) = kept.clone().find(|(s, at, _)| s == scene && *at == stamp) {
            return Some(picture.clone());
        }
        let picture = self.draw(scene, wall, None)?;
        self.last.retain(|(s, ..)| s != scene);
        if self.last.len() >= KEPT {
            self.last.remove(0);
        }
        self.last.push((scene.clone(), stamp, picture.clone()));
        Some(picture)
    }

    /// Draw `scene` as the island's worker would: its look worked out,
    /// then the pill, or the shape it has grown into.
    fn draw(
        &mut self,
        scene: &Scene,
        wall: DateTime<Local>,
        moved: Option<Duration>,
    ) -> Option<Picture> {
        let mut p = scene.prefs;
        let card = scene.doing.is_card();
        // Only the calendar's side, as with notifications off.
        p.notifications &= !card;
        let report = card.then(|| Report::example(wall));
        let began = self.epoch;
        let now = began + moved.unwrap_or(SETTLED);
        let (asks, live) = match &scene.doing {
            Doing::Asks(ask, live) => (
                Some(still(ask, began)),
                live.clone().map(|l| still_live(l, began)),
            ),
            _ => (None, None),
        };
        let (sample, t) = match &report {
            Some(report) => example_month(wall, now, report)?,
            None => example_day(wall, now, p)?,
        };
        let mut clock = Clock::new();
        clock.eyes = Lit::still(scene.eyes);
        clock.frame = Frame {
            sample: Some(sample),
            focus: (scene.doing == Doing::Focus).then(example_focus),
            live,
            privacy: Privacy::default(),
            // Only what grows moves: the pill's ring stays still.
            prefs: ClockPrefs {
                motion: moved.is_some(),
                ..p
            },
            light: scene.light,
            accent: scene.accent,
            attendo: report.map_or_else(View::default, |report| View {
                status: Status::Ready,
                report: Some(Arc::new(report)),
                linked: true,
                detail: None,
            }),
            ..Frame::default()
        };
        let music = match scene.doing {
            Doing::Music(said) => {
                let mut md = Playing::example(now);
                md.playing = said.is_none();
                Some(md)
            }
            Doing::Buttons => Some(Playing::example(now)),
            _ => None,
        };
        let marks = Marks {
            media: music.is_some(),
            moon: p.dnd,
            bell: p.notifications,
            camera: scene.doing == Doing::Camera,
            ..Marks::default()
        };
        let height = if p.docked {
            docked_height(scene.bar, 1.)
        } else {
            FLOAT_H
        };
        let bar_clock = p.docked.then(|| scene.clock.format(wall));
        let mut island = Island::new(began);
        island.set_bubble(music.is_some(), began);
        // What it says of the music, in the light it comes with.
        let mut moments = Moments::new(began);
        if let Doing::Music(Some(said)) = scene.doing {
            let kind = Kind::Call { on: false };
            let mut m = Moment::new(kind, said, String::new(), began);
            m.tones = music.as_ref().map(|p| p.tones);
            moments.say(m, began);
            moments.tick(true, began);
        }
        let moment = moments.shine(began + SAYING);
        let fonts = &mut self.fonts;
        let look = paint::look(
            &clock,
            fonts,
            &t,
            &mut island,
            p.docked,
            bar_clock,
            marks,
            moments.words(),
            now,
        );
        let grows = scene.doing.grows();
        let shine = match &music {
            // As under the pointer: all three out, pause lit.
            Some(md) if scene.doing == Doing::Buttons && look.arrows_fit() => Shine {
                open: 1.,
                lit: Some(Button::Pause),
                rest: 0.56,
                ..Shine::still(md)
            },
            Some(md) => Shine::still(md),
            None => Shine::still(&Playing::example(now)),
        };
        let (img, capsule, zones) = paint::pill(
            &clock,
            fonts,
            &look,
            height,
            &mut island,
            music.as_ref(),
            &shine,
            paint::Lights {
                moment: moment.as_ref(),
                going: None,
            },
            !grows,
            None,
            scene.frost.as_deref(),
            now,
        );
        if !grows {
            // With the capsule beside it, if there's one.
            let (a, b) = zones?.extent();
            let (middle, w) = ((a + b) as f32 / 2., (b - a) as f32);
            return Some(cut(&img, middle, w, capsule.h));
        }
        // What grows is over the middle, wherever the pill was.
        let drawn = capsule;
        let capsule = Shape { x: 0., ..capsule };
        let banner = (scene.doing == Doing::Banner).then(example_banner);
        let mode = match scene.doing {
            Doing::Banner => Mode::Notice,
            _ if card => Mode::Card,
            _ => Mode::Ask,
        };
        island.set_mode(mode, drawn, began);
        let nothing = Privacy::default();
        let list = empty_list(&nothing);
        let laid = paint::list_layout(fonts, &list);
        let notes = Notes {
            banner: banner.as_ref(),
            light: None,
            waiting: 0,
            can_open: true,
            banner_hover: None,
            list,
            laid: &laid,
        };
        let cards = Cards {
            tab_hover: None,
            players: &[],
            media_hover: None,
            media: Default::default(),
            shine: &shine,
            focus_hover: None,
            ask: asks.as_ref(),
            ask_hover: None,
            sparks: Default::default(),
        };
        let mut cal = Calendar::today(sample.date);
        cal.page = scene.doing == Doing::Attendo;
        let mut cal = CalNow::still(cal.learn(&clock.frame), sample.date);
        if let Some(m) = moved {
            let filling = m.saturating_sub(GROWS_FOR / 2).as_secs_f32();
            cal.swept = ease(filling / RING_FILLS.as_secs_f32());
        }
        // The pill's window lies over the grown one's middle.
        let over_grown = ((GROWN_W - PILL_W) as f32 / 2., 0.);
        let (img, _, (_, _, w, h), _) = paint::grown(
            &clock,
            fonts,
            &look,
            &t,
            &sample,
            &island,
            None,
            &notes,
            &cards,
            &cal,
            None,
            capsule,
            Grow::DOWN,
            scene.frost.as_deref().map(|f| (f, over_grown)),
            now,
        );
        // Room for the whole of it, and for springing a little past: the
        // picture keeps one size while it grows.
        let (w, h) = (w.max(capsule.w) * SPRINGS, h.max(capsule.h) * SPRINGS);
        Some(cut(&img, GROWN_W as f32 / 2. + capsule.x, w, h))
    }
}

/// How far past its size a growing shape springs (`island::spring`: about
/// 4%), with a little to spare.
const SPRINGS: f32 = 1.06;

/// A made-up day for the timer to count: a Saturday with 4h 12m so far
/// and 22h 10m in the week, which leaves 1h 49m of today's share of a 30h
/// goal. Its seconds are the clock's, so they tick when they show. (Never
/// None: the day is made up to be whole.)
fn example_day(wall: DateTime<Local>, now: Instant, p: ClockPrefs) -> Option<(Sample, Totals)> {
    const H: u64 = 3600;
    const M: u64 = 60;
    let today = 4 * H + 12 * M + u64::from(wall.second());
    let snap = Snapshot {
        as_of: wall.timestamp(),
        current_session: "preview".into(),
        today_weekday: 5,
        today_secs: today,
        trailing_7_days: [
            (today, true),
            (3 * H + 40 * M, true),
            (3 * H + 31 * M, true),
            (3 * H + 45 * M, true),
            (3 * H + 20 * M, true),
            (3 * H + 42 * M, true),
            (0, false),
        ],
        ..Snapshot::default()
    };
    let sample = Sample::new(&snap, snap.week_for(0), now, wall.timestamp())?;
    Some((sample, sample.project(now, wall, p.weekly_goal_secs())?))
}

/// The day for the Today card: the third of Attendo's period, 14h 08m of
/// 30h with today's 4h 12m, two days counted.
fn example_month(wall: DateTime<Local>, now: Instant, report: &Report) -> Option<(Sample, Totals)> {
    const TODAY: u64 = (4 * 60 + 12) * 60;
    let today = wall.date_naive();
    let (mut active, mut uncounted) = ([0u64; 31], [false; 31]);
    for day in &report.history {
        let ago = usize::try_from((today - day.date).num_days()).unwrap_or(0);
        if (1..31).contains(&ago) {
            active[ago] = day.seconds.unwrap_or(0);
            uncounted[ago] = day.counted == Some(false);
        }
    }
    let none = (0, false);
    let snap = Snapshot {
        as_of: wall.timestamp(),
        current_session: "preview".into(),
        // Third of seven, whatever the real weekday: the period's place.
        today_weekday: 2,
        today_secs: TODAY,
        trailing_7_days: [
            (TODAY, true),
            (active[1], true),
            (active[2], true),
            none,
            none,
            none,
            none,
        ],
        ..Snapshot::default()
    };
    let s = Sample::new(&snap, snap.week_for(0), now, wall.timestamp())?;
    let sample = s.with_days(active, uncounted).with_attendo(
        s.slot_dates,
        s.slot_ago,
        s.uncounted,
        Some((report.start, report.end)),
        Some((report.start, report.counted)),
    );
    let goal = report.target.unwrap_or(30 * 3600);
    Some((sample, sample.project(now, wall, goal)?))
}

/// A Sprint with 21:34 to go, running (still: it has no tick to count on
/// from).
fn example_focus() -> FocusNow {
    FocusNow {
        elapsed_ms: (25 * 60 - (21 * 60 + 34)) * 1000,
        length_secs: Some(25 * 60),
        running: true,
        rest: false,
        at: None,
        label: "Sprint".into(),
        task: None,
    }
}

/// A chat message, as it arrives.
fn example_banner() -> Notice {
    Notice::example("Discord", "Mouad", "are you at the cluster?")
}

/// `ask` with its countdown always as far from its end: the picture stays
/// the same however long it's looked at.
fn still(ask: &Ask, began: Instant) -> Ask {
    Ask {
        until: ask.until.map(|(_, total)| (began + left_of(total), total)),
        ..ask.clone()
    }
}

/// The same for the timed thing in the pill.
fn still_live(live: Live, began: Instant) -> Live {
    match live {
        Live::Break(_) => {
            let total = Duration::from_secs(sauron::eye_comfort::WARNING_SECS as u64);
            Live::Break(began + left_of(total))
        }
        other => other,
    }
}

/// What's left of a countdown `total` long in the preview: most of it.
/// With [`SETTLED`] past, as a still picture is drawn.
fn left_of(total: Duration) -> Duration {
    SETTLED + total.mul_f32(0.8)
}

/// The notification list with nothing on it (its card isn't shown).
fn empty_list(privacy: &Privacy) -> List<'_> {
    List {
        items: &[],
        groups: &[],
        open: &[],
        unfold: &[],
        leaving: &[],
        going: &[],
        coming: &[],
        full: &[],
        swipe: None,
        scroll: 0.,
        dnd_line: 0.,
        hover: None,
        wall: SystemTime::now(),
        privacy,
    }
}

/// The part of `img` `w` wide round `middle` and `h` tall from its top,
/// with a pixel to spare, as a picture for the window (tiny-skia keeps
/// its colours multiplied by their opacity; the window wants them plain).
fn cut(img: &Pixmap, middle: f32, w: f32, h: f32) -> Picture {
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let left = ((middle - w / 2.).floor() as i32 - 1).clamp(0, iw - 1);
    let right = ((middle + w / 2.).ceil() as i32 + 1).clamp(left + 1, iw);
    let bottom = (h.ceil() as i32 + 1).clamp(1, ih);
    let pixels = img.pixels();
    let mut rgba = Vec::with_capacity(((right - left) * bottom * 4) as usize);
    for y in 0..bottom {
        let row = (y * iw) as usize;
        for p in &pixels[row + left as usize..row + right as usize] {
            let c = p.demultiply();
            rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
    }
    Picture::from_rgba((right - left) as u32, bottom as u32, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sauron::config::TimerShows;

    fn scene(doing: Doing) -> Scene {
        Scene {
            prefs: ClockPrefs::default(),
            light: false,
            accent: Accent::default(),
            clock: GnomeClock::default(),
            bar: 26,
            doing,
            eyes: Eyes::default(),
            frost: None,
        }
    }

    /// A picture's width and height.
    fn size(picture: &Picture) -> (u32, u32) {
        match picture {
            Picture::Rgba { width, height, .. } => (*width, *height),
            _ => panic!("not drawn here"),
        }
    }

    fn at(second: u32) -> DateTime<Local> {
        use chrono::TimeZone;
        Local
            .with_ymd_and_hms(2026, 12, 17, 23, 35, second)
            .unwrap()
    }

    /// The pill's look for `scene`, as the picture is drawn from.
    fn look_of(scene: &Scene, wall: DateTime<Local>) -> (String, &'static str, Option<String>) {
        let now = Instant::now();
        let (sample, t) = example_day(wall, now, scene.prefs).unwrap();
        let mut clock = Clock::new();
        clock.frame.sample = Some(sample);
        clock.frame.prefs = scene.prefs;
        let docked = scene.prefs.docked;
        let look = paint::look(
            &clock,
            &mut Fonts::new(),
            &t,
            &mut Island::new(now),
            docked,
            docked.then(|| scene.clock.format(wall)),
            Marks::default(),
            None,
            now,
        );
        look.said()
    }

    #[test]
    fn seconds_go_on_the_timer_and_the_clock_is_gnome_s() {
        let mut s = scene(Doing::Nothing);
        let (timer, note, clock) = look_of(&s, at(7));
        assert_eq!((timer.as_str(), note), ("4h 12m", "today"));
        // GNOME's clock has no seconds unless GNOME's own setting says so.
        assert_eq!(clock.as_deref(), Some("23:35"));
        s.prefs.seconds = true;
        let (timer, _, clock) = look_of(&s, at(7));
        assert_eq!(timer, "4h 12m 07s");
        assert_eq!(clock.as_deref(), Some("23:35"));
        s.prefs.seconds = false;
        // What's left of today's share, and the week.
        s.prefs.shows = TimerShows::ToGo;
        assert_eq!(
            look_of(&s, at(0)),
            ("1h 49m".into(), "to go", clock.clone())
        );
        s.prefs.shows = TimerShows::Week;
        assert_eq!(look_of(&s, at(0)), ("22h 10m".into(), "week", clock));
        // Floating, the island has no clock at all.
        s.prefs.docked = false;
        assert_eq!(look_of(&s, at(0)).2, None);
    }

    #[test]
    fn the_today_card_is_drawn_once_a_day_and_the_buttons_widen_the_pill() {
        let mut painter = Painter::new();
        let mut draw = |doing: Doing, s| painter.picture(&scene(doing), at(s), None).unwrap();
        let (day, page) = (draw(Doing::Day, 7), draw(Doing::Attendo, 7));
        assert!(
            size(&day).0 >= 284 && size(&day).1 >= 395,
            "{:?}",
            size(&day)
        );
        assert_eq!(size(&day), size(&page));
        assert_ne!(day.id(), page.id());
        // Both are kept, and the seconds don't draw them again.
        assert_eq!(day.id(), draw(Doing::Day, 8).id());
        assert_eq!(page.id(), draw(Doing::Attendo, 9).id());
        let plain = size(&draw(Doing::Music(None), 7)).0;
        assert!(size(&draw(Doing::Buttons, 7)).0 > plain + 40);
    }

    #[test]
    fn the_example_period_adds_up() {
        let report = Report::example(at(0));
        let (sample, t) = example_month(at(0), Instant::now(), &report).unwrap();
        assert_eq!(t.week.total_secs, (12 * 60 + 52) * 60);
        assert_eq!(sample.so_far, Some((report.start, 2)));
        let counted: u64 = report.daily.iter().flatten().sum();
        assert_eq!(counted, report.total);
    }

    #[test]
    fn the_picture_is_the_island_s_size_and_kept_until_it_changes() {
        let mut painter = Painter::new();
        let mut draw =
            |scene: &Scene, second: u32| painter.picture(scene, at(second), None).unwrap();
        let mut docked = scene(Doing::Nothing);
        docked.prefs.seconds = true;
        let a = draw(&docked, 7);
        assert_eq!(size(&a).1, 22, "the pill fills a 26 px bar but 4");
        // The same picture is handed out again, not drawn again.
        assert_eq!(a.id(), draw(&docked, 7).id());
        // The seconds tick, so the next second is another picture.
        assert_ne!(a.id(), draw(&docked, 8).id());
        // Floating it's taller, and narrower without the clock.
        let mut floating = docked.clone();
        floating.prefs.docked = false;
        let f = draw(&floating, 7);
        assert_eq!(size(&f).1, FLOAT_H as u32);
        assert!(size(&f).0 < size(&a).0, "{:?} {:?}", size(&f), size(&a));
        // The Focus timer and the music have a capsule beside it.
        let plain = size(&a).0;
        for doing in [Doing::Focus, Doing::Music(None)] {
            let wider = draw(&scene(doing.clone()), 7);
            assert!(size(&wider).0 > plain + 40, "{doing:?}");
        }
    }

    #[test]
    fn a_banner_grows_out_of_the_pill_in_a_picture_of_one_size() {
        let mut painter = Painter::new();
        let banner = scene(Doing::Banner);
        let sizes: Vec<_> = [0, 100, 300, 600]
            .map(|ms| {
                let moved = Some(Duration::from_millis(ms));
                size(&painter.picture(&banner, at(7), moved).unwrap())
            })
            .into();
        let settled = size(&painter.picture(&banner, at(7), None).unwrap());
        assert!(sizes.iter().all(|s| *s == settled), "{sizes:?}");
        // Taller than the pill it grew from.
        assert!(settled.1 > 30, "{settled:?}");
        // What it asks is a card.
        let ask = Ask {
            id: 1,
            kind: crate::app::desktop_clock::model::AskKind::Share,
            title: "c2r3p4 wants to send you a file".into(),
            body: "report.pdf".into(),
            buttons: vec!["Accept".into(), "Decline".into()],
            meta: String::new(),
            until: None,
        };
        let asks = scene(Doing::Asks(ask, None));
        let card = size(&painter.picture(&asks, at(7), None).unwrap());
        assert!(card.1 > 100 && card.0 > 400, "{card:?}");
    }
}
