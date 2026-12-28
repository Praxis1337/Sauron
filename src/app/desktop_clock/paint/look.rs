//! What the capsule says, worked out and measured once a frame (but not
//! drawn): the Day, Now and Status zones.
use super::super::{
    island::{Alert, Island, GROWN_W},
    model::{Clock, Frame, Live, Totals, PILL_W},
};
use super::{
    bloom::ARROW,
    canvas::{fit, Canvas, Fonts},
    island_palette, need,
};
use crate::{icons::Icon, theme::mix};
use iced::Color;
use sauron::config::{ClockPrefs, TimerShows};
use std::time::Instant;

/// Everything the island says, worked out once a frame.
pub struct Look {
    pub tone: Color,
    pub alert: Option<Alert>,
    /// The island sits on the top bar.
    pub docked: bool,
    /// The desktop's own date and time, drawn where it shows it (docked).
    pub(super) clock: Option<String>,
    pub(super) clock_w: f32,
    pub(super) timer: String,
    pub(super) note: &'static str,
    pub(super) fill: f32,
    pub(super) alert_text: (Icon, String, String),
    /// The unread dot and the moon by the clock, and the dot's size and
    /// ripple as it pops in.
    pub(super) marks: Marks,
    pub(super) said: Option<String>,
    pub(super) dot: (f32, Option<f32>),
    /// The timed thing in the Now zone (an alert, an eye break, a file,
    /// the Focus timer), and how wide the zone is (with the line before
    /// it; 0 when it's empty).
    pub(super) live: Option<NowShow>,
    pub(super) now_w: f32,
    /// The room a moment's words take in the Day zone's place (0 without).
    pub(super) words_w: f32,
    /// How wide the capsule and the alert want to be.
    pub compact_w: f32,
    pub alert_w: f32,
}

#[cfg(test)]
impl Look {
    /// What the Day zone says: the timer, its note, and the bar's clock.
    pub fn said(&self) -> (String, &'static str, Option<String>) {
        (self.timer.clone(), self.note, self.clock.clone())
    }
}

impl Look {
    /// Whether there's room for the arrows on either side of the music.
    pub fn arrows_fit(&self) -> bool {
        // They spring a little past their place on the way out.
        self.compact_w + 2. * ARROW * 1.1 <= WIDEST
    }
}

/// What the capsule shows after Log time: the Now zone (one thing at a
/// time) and the Status zone (one dot: the camera or the screen in use,
/// unseen notifications, the moon in Do not disturb).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// Some notifications are unseen: the dot lights up, and pops in.
    pub dot: bool,
    /// Do not disturb: the moon instead of the dot.
    pub moon: bool,
    /// How many notifications are on the list.
    pub count: usize,
    /// Something is playing: its bars, in the Now zone, when nothing else
    /// is there.
    pub media: bool,
    /// The player's volume in percent, shown as a line in place of the
    /// bars a moment after the wheel turned it on them.
    pub level: Option<u8>,
    /// The island shows notifications.
    pub bell: bool,
    /// The camera, or the screen, is in use: the dot is green, or orange.
    pub camera: bool,
    pub screen: bool,
}

/// What the Status zone's one mark says, the most important first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Camera,
    Screen,
    Moon,
    Unseen,
    /// Notifications on the list, all seen.
    Seen,
}

impl Marks {
    /// The Status zone's mark: none when there's nothing to say.
    pub(super) fn mark(self) -> Option<Mark> {
        Some(if self.camera {
            Mark::Camera
        } else if self.screen {
            Mark::Screen
        } else if !self.bell {
            return None;
        } else if self.moon {
            Mark::Moon
        } else if self.dot && self.count > 0 {
            Mark::Unseen
        } else if self.count > 0 {
            Mark::Seen
        } else {
            return None;
        })
    }

    /// Whether there's a Status zone at all.
    pub fn status(self) -> bool {
        self.mark().is_some()
    }
}

/// The music bars' width.
pub(super) const BARS_W: f32 = 14.;
/// The Status mark's width.
pub(super) const MARK_W: f32 = 12.;
/// The room between the bars and the words by them.
pub(super) const SAID_GAP: f32 = 7.;
/// The room on each side of the line between two zones.
pub(super) const ZONE_GAP: f32 = 10.;

/// The music's place in the pill: its cover, how far that is from the
/// place's left and from the bars, the room after them, and how far it is
/// from the Day zone's room. A little before it still counts as the music:
/// a click just beside it isn't Today's.
pub(super) const MUSIC_COVER: f32 = 16.;
pub(super) const MUSIC_INSET: f32 = 4.;
pub(super) const MUSIC_GAP: f32 = 14.;
const MUSIC_END: f32 = 14.;
pub(super) const MUSIC_OFF: f32 = 2.;
pub(super) const MUSIC_NEAR: f32 = 6.;

/// How wide the Now zone is, with the line before it (the music has none):
/// one thing, what's timed or else what's playing (its cover and bars). The
/// arrows, when they're out, come on top.
fn now_w(g: &mut Canvas, live: Option<&NowShow>, media: bool, said: Option<&str>) -> f32 {
    if let Some(l) = live {
        return 2. * ZONE_GAP + 1. + NOW_ICON + 5. + g.width(l.text(), 13);
    }
    if !media {
        return 0.;
    }
    let w = BARS_W + said.map_or(0., |s| SAID_GAP + g.width(s, 12));
    ZONE_GAP + MUSIC_OFF + MUSIC_INSET + MUSIC_COVER + MUSIC_GAP + w + MUSIC_END
}

/// The Focus timer as the pill shows it: its clock, how far round, and
/// whether it's running.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FocusShow {
    pub(super) time: String,
    pub(super) progress: f32,
    pub(super) running: bool,
    /// A break: its ring is cool.
    pub(super) rest: bool,
}

/// The Focus timer's little ring in the pill (and the room an icon takes
/// in its place).
pub(super) const NOW_ICON: f32 = 13.;

/// The one timed thing the Now zone shows, the most important first: a
/// Monitor alert, an eye break about to start, a file on its way, the Focus
/// timer.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum NowShow {
    /// A shield and what happened, in red: the pill turns red too.
    Alert(String),
    /// An eye, and the time left with how much of it (1 to 0).
    Break(String, f32),
    /// An arrow, up as it's sent and down as it comes, and how far (0 to 1).
    Transfer {
        says: String,
        done: f32,
        sent: bool,
    },
    Focus(FocusShow),
}

impl NowShow {
    pub(super) fn text(&self) -> &str {
        match self {
            Self::Alert(s) | Self::Break(s, _) | Self::Transfer { says: s, .. } => s,
            Self::Focus(f) => &f.time,
        }
    }

    fn of(frame: &Frame, now: Instant) -> Option<Self> {
        Some(match &frame.live {
            Some(Live::Alert(s)) => Self::Alert(s.clone()),
            Some(Live::Break(until)) => {
                let total = f32::from(sauron::eye_comfort::WARNING_SECS as u16);
                let left = until.saturating_duration_since(now).as_secs_f32();
                Self::Break(Live::break_clock(*until, now), (left / total).clamp(0., 1.))
            }
            Some(Live::Transfer { sent, percent, .. }) => Self::Transfer {
                says: format!("{percent}%"),
                done: f32::from(*percent) / 100.,
                sent: *sent,
            },
            None => {
                let f = frame.focus.as_ref()?;
                Self::Focus(FocusShow {
                    time: f.clock(now),
                    progress: f.progress(now),
                    running: f.running,
                    rest: f.rest,
                })
            }
        })
    }
}

/// What the Now zone says now (a countdown ticks on its own), to see it
/// change.
pub fn now_text(frame: &Frame, now: Instant) -> Option<String> {
    NowShow::of(frame, now).map(|l| l.text().to_owned())
}

/// How wide the Status zone is, with the line before it.
pub(super) fn status_w(m: Marks) -> f32 {
    if !m.status() {
        return 0.;
    }
    2. * ZONE_GAP + 1. + MARK_W
}

/// The room around the capsule's content.
pub(super) const PAD: f32 = 14.;
/// The widest the capsule gets, in its window.
pub(super) const WIDEST: f32 = PILL_W as f32 - 4.;
/// The room on each side of the line between the clock and the timer.
pub(super) const GAP: f32 = 12.;
/// The liquid gauge's width and height.
pub(super) const GAUGE: (f32, f32) = (9.5, 15.);
/// The room between the gauge and the timer.
const GAUGE_GAP: f32 = 8.;
/// Where the timer starts, from the gauge's left edge.
pub(super) const TIMER_X: f32 = GAUGE.0 + GAUGE_GAP;

/// The Day zone's timer and its width: the timer's width alone, and the
/// whole zone's (the gauge, the timer and its note, and before them the
/// clock and its line when there's a `clock_w`).
pub(super) fn day_span(
    g: &mut Canvas,
    clock_w: Option<f32>,
    timer: &str,
    note: &str,
) -> (f32, f32) {
    let tw = g.width(timer, 14);
    let nw = if note.is_empty() {
        0.
    } else {
        6. + g.width(note, 12)
    };
    let timer_w = TIMER_X + tw + nw;
    let day_w = clock_w.map_or(0., |w| w + GAP + 1. + GAP) + timer_w;
    (tw, day_w)
}

/// The room between a moment's words, or a song's title, and what follows.
pub(super) const WORDS_GAP: f32 = 8.;

/// How wide a moment's words are: the title in bold, then its detail.
fn words_span(g: &mut Canvas, (title, detail): (&str, &str)) -> f32 {
    g.bold = true;
    let w = g.width(title, 14);
    g.bold = false;
    if detail.is_empty() {
        return w;
    }
    // A hair more, so rounding never cuts the last letter.
    w + WORDS_GAP + g.width(detail, 12) + 1.
}

/// An alert's content measured: its title's width, its detail's, and all
/// of it with the icon.
pub(super) fn alert_span(g: &mut Canvas, title: &str, sub: &str) -> (f32, f32, f32) {
    let tw = g.width(title, 13);
    let sw = g.width(sub, 12);
    (tw, sw, 16. + 8. + tw + 9. + sw)
}

/// `s` made `by` pixels shorter; None when that leaves too little to read.
fn cut(g: &mut Canvas, s: &str, px: u8, by: f32) -> Option<String> {
    let room = g.width(s, px) - by;
    (room >= 30.).then(|| fit(g, s, px, room))
}

#[allow(clippy::too_many_arguments)]
pub fn look(
    m: &Clock,
    fonts: &mut Fonts,
    t: &Totals,
    island: &mut Island,
    docked: bool,
    clock: Option<String>,
    marks: Marks,
    words: Option<(&str, &str)>,
    now: Instant,
) -> Look {
    let mut g = Canvas::new(fonts, 1, 1);
    let k = island_palette(m, docked);
    let p = m.frame.prefs;
    let need = need(m, t);
    let to_go = need
        .filter(|_| p.shows == TimerShows::ToGo)
        .map(|n| n.saturating_sub(t.active));
    let alert = island.alert(m.warning.is_some());
    let tone = match alert {
        Some(Alert::Idle) => k.danger,
        None if t.left == 0 || to_go == Some(0) => k.success,
        None => k.accent,
    };
    let tone = if k.dark {
        mix(tone, Color::WHITE, 0.12)
    } else {
        tone
    };
    let shown = match (to_go, p.shows) {
        (Some(left), _) => left,
        (None, TimerShows::Week) => t.week.total_secs,
        _ => t.active,
    };
    let mut timer = format!("{:02}:{:02}", shown / 3600, shown / 60 % 60);
    if p.seconds {
        timer.push_str(&format!(":{:02}", shown % 60))
    }
    let note = match (to_go, p.shows) {
        (Some(0), _) => "done",
        (Some(_), _) => "to go",
        (None, TimerShows::Week) => "week",
        _ => "",
    };
    let warn = u64::from(ClockPrefs::warns_for(p.idle_mins, p.warn_secs).max(1));
    let fill = match (m.warning.is_some(), to_go, need) {
        (true, ..) => m.remaining as f32 / warn as f32,
        (false, Some(_), Some(n)) if n > 0 => t.active as f32 / n as f32,
        _ => t.percent as f32 / 100.,
    };
    let alert_text = (
        Icon::AlertCircle,
        "Still there?".to_owned(),
        format!("Idle in {}:{:02}", m.remaining / 60, m.remaining % 60),
    );
    let clock_w = clock.as_ref().map_or(0., |c| g.width(c, 14));
    let (_, day_w) = day_span(&mut g, clock.is_some().then_some(clock_w), &timer, note);
    let mut live = NowShow::of(&m.frame, now);
    // One thing at a time: what's playing only when nothing else is.
    let marks = Marks {
        media: marks.media && live.is_none(),
        ..marks
    };
    // What Sauron did to the music, by its bars.
    let mut said = m
        .said
        .clone()
        .filter(|_| marks.media && marks.level.is_none());
    // The Status mark always has its place: with little room left (a long
    // date, seconds, a note), what the Now zone says is cut for it.
    let rest = PAD + day_w + status_w(marks) + PAD - 4.;
    let full = now_w(&mut g, live.as_ref(), marks.media, said.as_deref());
    let by = rest + full - WIDEST;
    if by > 0. {
        if let Some(NowShow::Alert(s)) = &mut live {
            *s = cut(&mut g, s, 13, by).unwrap_or_else(|| "!".into());
        } else if let Some(s) = said.take() {
            said = cut(&mut g, &s, 12, by);
        }
    }
    let now_w = now_w(&mut g, live.as_ref(), marks.media, said.as_deref());
    // A moment's words get the room they need, if there's that much.
    let most = day_w.max(WIDEST - (rest - day_w) - now_w);
    let words_w = words.map_or(0., |w| words_span(&mut g, w).min(most));
    let compact_w = rest + (words_w - day_w).max(0.) + now_w;
    let (.., alert_w) = alert_span(&mut g, &alert_text.1, &alert_text.2);
    let alert_w = alert_w + 36.;
    Look {
        docked,
        tone,
        alert,
        clock,
        clock_w,
        timer,
        note,
        fill,
        alert_text,
        marks,
        said,
        dot: island.dot(now, p.motion),
        live,
        now_w,
        words_w,
        compact_w,
        alert_w: alert_w.clamp(220., GROWN_W as f32 - 8.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::desktop_clock::model::FocusNow;

    #[test]
    fn the_now_and_status_zones_size_to_what_they_show() {
        let mut fonts = Fonts::new();
        // The Now zone is there only while something plays; the count
        // widens the Status zone.
        let mut g = Canvas::new(&mut fonts, 1, 1);
        assert_eq!(now_w(&mut g, None, false, None), 0.);
        let music = now_w(&mut g, None, true, None);
        let said = now_w(&mut g, None, true, Some("Music resumed"));
        assert!(said > music + 50., "the words widen it");
        assert!(music > 0.);
        let timer = FocusShow {
            time: "18:42".into(),
            progress: 0.3,
            running: true,
            rest: false,
        };
        let timer = NowShow::Focus(timer);
        assert_eq!(
            now_w(&mut g, Some(&timer), true, None),
            now_w(&mut g, Some(&timer), false, None),
            "the timer goes first"
        );
        // The Status zone: one dot, there only with something to say.
        let bell = Marks {
            bell: true,
            ..Marks::default()
        };
        assert_eq!(status_w(bell), 0., "nothing on the list");
        let seen = Marks { count: 3, ..bell };
        assert_eq!(seen.mark(), Some(Mark::Seen));
        assert!(status_w(seen) > 0.);
        assert_eq!(Marks { dot: true, ..seen }.mark(), Some(Mark::Unseen));
        assert_eq!(Marks { moon: true, ..bell }.mark(), Some(Mark::Moon));
        assert_eq!(
            Marks {
                camera: true,
                moon: true,
                ..seen
            }
            .mark(),
            Some(Mark::Camera),
            "the camera first"
        );
        // The camera's and the screen's show with notifications off too.
        let alone = Marks {
            screen: true,
            ..Marks::default()
        };
        assert_eq!(alone.mark(), Some(Mark::Screen));
        assert_eq!(
            status_w(Marks {
                count: 3,
                ..Marks::default()
            }),
            0.,
            "notifications off"
        );
    }

    #[test]
    fn a_full_pill_keeps_room_for_the_status_mark() {
        let mut fonts = Fonts::new();
        let now = Instant::now();
        let totals = Totals {
            active: 3 * 3600 + 42 * 60 + 17,
            left: 3600,
            week: Default::default(),
            percent: 50,
        };
        let marks = Marks {
            media: true,
            camera: true,
            ..Marks::default()
        };
        let mut look_of = |date: &str, said: Option<&str>, marks: Marks, live: Option<Live>| {
            let mut m = Clock::new();
            m.frame.live = live;
            m.frame.prefs.seconds = true;
            m.said = said.map(str::to_owned);
            let clock = Some(date.to_owned());
            let mut island = Island::new(now);
            look(
                &m,
                &mut fonts,
                &totals,
                &mut island,
                true,
                clock,
                marks,
                None,
                now,
            )
        };
        // Room for the words: they're whole.
        let words = "Paused for your call";
        let short = look_of("14:30", Some(words), marks, None);
        assert_eq!(short.said.as_deref(), Some(words));
        assert!(short.compact_w <= WIDEST);
        // Longer and longer dates: the words are cut, then left out, and
        // the pill never outgrows its window.
        let mut date = String::from("14:30");
        let (mut cut, mut gone) = (false, false);
        for _ in 0..16 {
            date.insert_str(0, "Dec ");
            let bare = look_of(&date, None, marks, None);
            if bare.compact_w > WIDEST {
                break;
            }
            let l = look_of(&date, Some(words), marks, None);
            assert!(l.compact_w <= WIDEST + 0.5, "{date}: {}", l.compact_w);
            match l.said.as_deref() {
                Some(s) if s != words => cut |= s.ends_with('…'),
                None => gone = true,
                _ => {}
            }
            // The volume's level takes the bars' place, no more; and the
            // arrows come only where they fit whole.
            let level = Marks {
                level: Some(50),
                ..marks
            };
            assert_eq!(look_of(&date, None, level, None).compact_w, bare.compact_w);
            assert!(!bare.arrows_fit() || bare.compact_w + 56. <= WIDEST);
            let alert = Some(Live::Alert("A login from another computer".into()));
            let l = look_of(&date, None, marks, alert);
            assert!(l.compact_w <= WIDEST + 0.5, "{date}: {}", l.compact_w);
        }
        assert!(cut || gone, "the words gave way");
    }

    #[test]
    fn the_now_zone_shows_the_most_important() {
        use std::time::Duration;
        let now = Instant::now();
        let mut frame = Frame {
            focus: Some(FocusNow {
                elapsed_ms: 60_000,
                length_secs: Some(25 * 60),
                running: true,
                rest: false,
                at: Some(now),
                label: "Sprint".into(),
                task: None,
            }),
            ..Frame::default()
        };
        assert!(matches!(NowShow::of(&frame, now), Some(NowShow::Focus(_))));
        assert_eq!(now_text(&frame, now).as_deref(), Some("24:00"));
        // A file on its way, then an eye break, then an alert, each over
        // the one before.
        frame.live = Some(Live::Transfer {
            id: 1,
            sent: false,
            percent: 62,
        });
        assert_eq!(now_text(&frame, now).as_deref(), Some("62%"));
        frame.live = Some(Live::Break(now + Duration::from_secs(24)));
        assert_eq!(now_text(&frame, now).as_deref(), Some("0:24"));
        assert_eq!(
            now_text(&frame, now + Duration::from_millis(1500)).as_deref(),
            Some("0:23")
        );
        frame.live = Some(Live::Alert("Remote login".into()));
        assert!(matches!(NowShow::of(&frame, now), Some(NowShow::Alert(_))));
    }

    #[test]
    fn a_minute_left_before_idle_reads_as_one() {
        let mut fonts = Fonts::new();
        let now = Instant::now();
        let totals = Totals {
            active: 3600,
            left: 3600,
            week: Default::default(),
            percent: 50,
        };
        let mut says = |left| {
            let mut m = Clock::new();
            m.set_warning(now, Some(left));
            let mut island = Island::new(now);
            let marks = Marks::default();
            let l = look(
                &m,
                &mut fonts,
                &totals,
                &mut island,
                true,
                None,
                marks,
                None,
                now,
            );
            assert_eq!(l.alert, Some(Alert::Idle));
            l.alert_text.2
        };
        assert_eq!(says(60), "Idle in 1:00");
        assert_eq!(says(59), "Idle in 0:59");
        assert_eq!(says(5), "Idle in 0:05");
    }
}
