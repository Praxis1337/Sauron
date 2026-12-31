//! What the capsule says, worked out and measured once a frame (but not
//! drawn): the Day, Now and Status zones.
use super::super::{
    eyes::{Lit, Row},
    island::{Alert, Island, Peek, SignNow, GROWN_W},
    model::{Clock, Frame, Live, Totals, PILL_W},
    moment::Sign,
};
use super::{
    bloom::ARROW,
    calendar::{goal_text, today_counted},
    canvas::{fit, Canvas, Fonts},
    capsule_palette, need,
    pill::docked_least,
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
    /// Only the date and the time are on it, in its middle.
    pub(super) bare: bool,
    /// What covers the desktop's clock, sign included (docked).
    pub(super) least: f32,
    /// The desktop's own date and time (docked).
    pub(super) date: Option<String>,
    pub(super) time: Option<String>,
    /// The timer's hours, there at rest unless they're swapped: "3h 51m",
    /// and which they are.
    pub(super) timer: String,
    pub(super) note: &'static str,
    /// The week's (or Attendo's period's) hours and its goal, and how much
    /// of it the ring shows.
    pub(super) period: (String, String),
    pub(super) fill: f32,
    /// Today is counted, or the goal reached: it's all green.
    pub(super) good: bool,
    pub(super) alert_text: (Icon, String, String),
    /// What the Now and Status zones have to say, and how the Status
    /// zone's sign looks as it comes in.
    pub(super) marks: Marks,
    pub(super) sign: SignNow,
    /// The volume in the bars' place, and how far its line is there.
    pub(super) level: Option<(u8, f32)>,
    /// Whether the pointer is on it, for the other hours; and whether
    /// that's the timer's, the period's being there at rest.
    pub(super) peek: Peek,
    pub(super) total_first: bool,
    /// The timed thing in the capsule beside the island (an alert, an eye
    /// break, a file, the Focus timer), and how wide that capsule is (0
    /// when there's none).
    pub(super) live: Option<NowShow>,
    pub(super) now_w: f32,
    /// The room a moment's words take in the hours' place (0 without).
    #[cfg(test)]
    pub(super) words_w: f32,
    /// How wide the island is with only today's hours and the time. Beside
    /// another capsule its right edge is where that one would end, and the
    /// rest of it goes to the left: there's room for both.
    pub(super) rest_w: f32,
    /// How wide the capsule and the alert want to be.
    pub compact_w: f32,
    pub alert_w: f32,
    /// Half of the desktop's own clock's words under it, and how large they
    /// are drawn (0 with none there).
    own: (f32, f32),
    /// Eyes: the light in its glass, and the slider it turns into.
    pub(super) eyes: Lit,
}

/// Where the sign of the desktop's own clock can be past its words, in any
/// of the usual themes.
const OWN_SIGN_AT: (f32, f32) = (2., 36.);

impl Look {
    /// Whether that sign would show between the island, which ends `right`
    /// of the middle, and the capsule beside it. Their round ends show a
    /// little more of it.
    pub(super) fn shows_between(&self, right: f32) -> bool {
        let (words, scale) = self.own;
        let (from, to) = (right - words - 3., right - words + APART + 3.);
        words > 0. && from < OWN_SIGN_AT.1 * scale && to > OWN_SIGN_AT.0 * scale
    }
}

#[cfg(test)]
impl Look {
    /// What the Day zone says: the timer, its note, and the bar's time.
    pub fn said(&self) -> (String, &'static str, Option<String>) {
        (self.timer.clone(), self.note, self.time.clone())
    }
}

impl Look {
    /// How far from the middle the island is, for the capsule beside it.
    pub(super) fn aside(&self) -> f32 {
        if self.now_w > 0. {
            (self.rest_w - self.compact_w).min(0.) / 2.
        } else {
            0.
        }
    }

    /// Whether there's room for back, pause and next by the music.
    pub fn arrows_fit(&self) -> bool {
        // They spring a little past their place on the way out.
        self.rest_w / 2. + APART + MUSIC_OPEN + 0.1 * 2. * ARROW <= WIDEST / 2.
    }
}

/// What the capsule shows after Log time: the Now zone (one thing at a
/// time) and the Status zone (one sign: the camera or the screen in use,
/// the moon in Do not disturb, a bell for unseen notifications).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// Some notifications are unseen: the bell comes in.
    pub dot: bool,
    /// Do not disturb: the moon instead of the bell.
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
    /// The camera, or the screen, is in use: its sign is green, or yellow.
    pub camera: bool,
    pub screen: bool,
    /// The music waits for a call to end: its cover is grey.
    pub hushed: bool,
    /// The sign before a moment's words, while they're there.
    pub says: Option<Sign>,
}

impl Marks {
    /// The Status zone's sign, the most important one: none when there's
    /// nothing to say, or while a moment's words say the same.
    pub fn mark(self) -> Option<Sign> {
        let sign = if self.camera {
            Sign::Camera
        } else if self.screen {
            Sign::Screen
        } else if !self.bell {
            return None;
        } else if self.moon {
            Sign::Moon
        } else if self.dot && self.count > 0 {
            Sign::Bell
        } else {
            return None;
        };
        Some(sign).filter(|s| self.says != Some(*s))
    }

    /// Whether there's a Status zone at all.
    pub fn status(self) -> bool {
        self.mark().is_some()
    }
}

/// The music bars' width.
pub(super) const BARS_W: f32 = 14.;
/// The Status sign's size.
pub(super) const MARK_W: f32 = 15.;
/// The room a sign takes before a moment's words.
pub(super) const SIGN_ROOM: f32 = 15. + 7.;

/// The room between the island and the capsule beside it.
pub(super) const APART: f32 = 5.;
/// The music's capsule: its cover and how far that is from the start, the
/// middle of the bars (where back comes out), and how wide it is: at rest,
/// with the volume's line in the bars' place, and with back, pause and next
/// out.
pub(super) const MUSIC_COVER: f32 = 17.;
pub(super) const MUSIC_INSET: f32 = 5.5;
pub(super) const MUSIC_BARS: f32 = 37.;
const MUSIC_REST: f32 = 54.;
const MUSIC_LINE: f32 = 75.;
pub(super) const MUSIC_OPEN: f32 = MUSIC_BARS + 2. * ARROW + 14.;
/// The room at either end of a capsule with something timed.
pub(super) const LIVE_ENDS: (f32, f32) = (10., 11.);

/// How wide the capsule beside the island is: one thing, what's timed or
/// else what's playing (its cover and bars).
fn now_w(g: &mut Canvas, live: Option<&NowShow>, media: bool) -> f32 {
    if let Some(l) = live {
        return LIVE_ENDS.0 + NOW_ICON + 5. + g.width(l.text(), 13) + LIVE_ENDS.1;
    }
    if media {
        MUSIC_REST
    } else {
        0.
    }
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

/// How wide the Status zone is, with the room before it.
pub(super) fn status_w(m: Marks) -> f32 {
    if !m.status() {
        return 0.;
    }
    SIGN_GAP + MARK_W
}

/// The room before the Status sign.
const SIGN_GAP: f32 = 8.;
/// The widest the capsules get together, in their window.
pub(super) const WIDEST: f32 = PILL_W as f32 - 4.;
/// The ring at the island's start: its room, and that after it.
pub(super) const RING: f32 = 15.;
pub(super) const RING_GAP: f32 = 6.;
/// The island's ends: before its ring (or a sign), before words without
/// one, and after its last part.
pub(super) const ENDS: (f32, f32, f32) = (7., 12., 11.);
/// The least room between its two ends' words.
const BETWEEN: f32 = 20.;
/// The room between hours and the words after them, and between the date
/// and the time.
pub(super) const NOTE_GAP: f32 = 5.;
pub(super) const DATE_GAP: f32 = 8.;

/// The desktop's clock in two: its date, if it has one, and its time.
fn clock_parts(clock: &str) -> (Option<String>, String) {
    let cut = clock
        .rsplit_once('\u{2002}')
        .or_else(|| clock.rsplit_once("  "))
        // Only the day of the week before it: "Wed 15:30".
        .or_else(|| {
            let named = clock.starts_with(|c: char| c.is_alphabetic());
            clock.split_once(' ').filter(|_| named)
        });
    match cut {
        Some((date, time)) => (Some(date.trim().to_owned()), time.trim().to_owned()),
        None => (None, clock.to_owned()),
    }
}

/// Hours as the island says them: "3h 51m", or "3h 51m 08s".
fn hours(secs: u64, seconds: bool) -> String {
    let mut s = format!("{}h {:02}m", secs / 3600, secs / 60 % 60);
    if seconds {
        s.push_str(&format!(" {:02}s", secs % 60));
    }
    s
}

/// Each part of such hours: its number, its small unit, and how far from
/// the start each is. How wide it all is comes with it.
pub(super) fn hour_parts<'a>(
    g: &mut Canvas,
    s: &'a str,
) -> (Vec<(&'a str, &'a str, f32, f32)>, f32) {
    let was = std::mem::replace(&mut g.bold, true);
    let mut x = 0.;
    let parts = s.split(' ').map(|p| {
        let (number, unit) = p.split_at(p.len() - 1);
        let at = x + g.width(number, 14) + 0.5;
        let part = (number, unit, x, at);
        x = at + g.width(unit, 11) + 4.;
        part
    });
    let parts = parts.collect();
    g.bold = was;
    (parts, x - 4.)
}

fn hours_w(g: &mut Canvas, s: &str) -> f32 {
    hour_parts(g, s).1
}

/// The time's width: it's bold.
fn time_w(g: &mut Canvas, time: &str) -> f32 {
    let was = std::mem::replace(&mut g.bold, true);
    let w = g.width(time, 14);
    g.bold = was;
    w
}

/// The room GNOME's clock takes on its bar beside its text: on the right its
/// sign (Do not disturb, or something unseen), as much on the left (the
/// clock is in the middle), and the pill's round ends.
const OWN_SIGN: f32 = 80.;

/// How wide the desktop's own clock's words are under the island, at their
/// usual size.
fn own_clock_w(g: &mut Canvas, clock: Option<&str>) -> f32 {
    let Some(clock) = clock else { return 0. };
    let was = std::mem::replace(&mut g.bold, true);
    let w = g.width(clock, 15);
    g.bold = was;
    w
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
    let k = capsule_palette();
    let p = m.frame.prefs;
    let need = need(m, t);
    let to_go = need
        .filter(|_| p.shows == TimerShows::ToGo)
        .map(|n| n.saturating_sub(t.active));
    // Green once the day is counted, or the goal reached.
    let sample = m.frame.sample.as_ref();
    let counted = sample.is_some_and(|s| today_counted(&m.frame, s.date));
    let alert = island.alert(m.warning.is_some());
    let good = t.left == 0 || to_go == Some(0) || counted;
    let tone = match alert {
        Some(Alert::Idle) => k.danger,
        None if good => k.success,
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
    let timer = hours(shown, p.seconds);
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
    let (mut date, time) = match clock.as_deref().map(clock_parts) {
        Some((date, time)) => (date, Some(time)),
        None => (None, None),
    };
    let goal = m.frame.weekly_goal_secs();
    let period = (
        hours(t.week.total_secs, false),
        format!("of {}", goal_text(goal)),
    );
    let mut live = NowShow::of(&m.frame, now);
    // With no hours there's nothing to open: no signs either.
    let marks = if m.bare {
        Marks {
            media: marks.media,
            level: marks.level,
            hushed: marks.hushed,
            ..Marks::default()
        }
    } else {
        marks
    };
    // One thing at a time: what's playing only when nothing else is.
    let marks = Marks {
        media: marks.media && live.is_none(),
        ..marks
    };
    // The island's two ends: the hours, then the time and a sign.
    let sign_w = status_w(marks);
    let time_w = time.as_deref().map_or(0., |t| time_w(&mut g, t));
    let around = |lead: f32, trail: f32| {
        let trail = trail + sign_w;
        let trail = if trail > 0. { BETWEEN + trail } else { 0. };
        lead + trail + ENDS.2
    };
    // Today's hours and the period's take each other's place.
    let note = if note.is_empty() { "today" } else { note };
    let note_w = NOTE_GAP + g.width(note, 12);
    let ring_w = ENDS.0 + RING + RING_GAP;
    let timer_lead = if m.bare {
        0.
    } else {
        ring_w + hours_w(&mut g, &timer) + note_w
    };
    let at_rest = around(timer_lead, time_w);
    let full = now_w(&mut g, live.as_ref(), marks.media);
    // Docked it hides the desktop's clock, as far as there's room.
    let own = own_clock_w(&mut g, clock.as_deref()) * m.bar_scale;
    let own_sign = if own > 0. { OWN_SIGN * m.bar_scale } else { 0. };
    let least = if docked {
        docked_least(m.bar_scale).max(own + own_sign).min(WIDEST)
    } else {
        84.
    };
    // (The music's capsule widens for the volume's line.)
    let beside = if marks.media {
        MUSIC_LINE
    } else {
        full.min(MUSIC_LINE)
    };
    let rest_w = at_rest.max(if full > 0. && docked {
        // The capsule beside it covers the sign of the desktop's clock, so
        // it keeps the room its buttons, or its words, need.
        let needs = if marks.media {
            MUSIC_OPEN + 0.1 * 2. * ARROW
        } else {
            full
        };
        let own = (own + own_sign)
            .min(WIDEST - 2. * (APART + needs))
            .max(own + 2. * APART);
        docked_least(m.bar_scale)
            .max(own)
            .min(WIDEST - 2. * (APART + beside))
    } else {
        least
    });
    // The capsule beside it has what's left on the right: what it says is
    // cut for it.
    let by = full - (WIDEST / 2. - rest_w / 2. - APART);
    if by > 0. {
        if let Some(NowShow::Alert(s)) = &mut live {
            *s = cut(&mut g, s, 13, by).unwrap_or_else(|| "!".into());
        }
    }
    let mut now_w = now_w(&mut g, live.as_ref(), marks.media);
    if marks.media && marks.level.is_some() {
        now_w = MUSIC_LINE;
    }
    let most = if now_w > 0. {
        (WIDEST + rest_w) / 2.
    } else {
        WIDEST
    };
    // The period and the date, if there's room for it; as wide whichever
    // hours it says, so nothing moves under the pointer.
    let peek = island.peek(now, p.motion);
    let period_lead = if m.bare {
        0.
    } else {
        ring_w + hours_w(&mut g, &period.0) + NOTE_GAP + g.width(&period.1, 12)
    };
    let lead = period_lead.max(timer_lead);
    let date_w = date.as_deref().map_or(0., |d| g.width(d, 12) + DATE_GAP);
    if around(lead, time_w + date_w) > most {
        date = None;
    }
    let date_w = if date.is_some() { date_w } else { 0. };
    // A moment's words get the room they need, if there's that much.
    let sign = marks.says.map_or(0., |_| SIGN_ROOM);
    let start = if sign > 0. { ENDS.0 } else { ENDS.1 };
    let room = most - around(start, time_w);
    let words_w = words.map_or(0., |w| (sign + words_span(&mut g, w)).min(room));
    let compact_w = around(lead, time_w + date_w).max(if words_w > 0. {
        around(start + words_w, time_w)
    } else {
        0.
    });
    let compact_w = compact_w.max(rest_w).min(most);
    let (.., alert_w) = alert_span(&mut g, &alert_text.1, &alert_text.2);
    let alert_w = alert_w + 36.;
    Look {
        docked,
        bare: m.bare,
        least,
        tone,
        alert,
        date,
        time,
        timer,
        note,
        period,
        fill,
        good,
        alert_text,
        marks,
        sign: island.sign(now, p.motion),
        level: island.level(now, p.motion),
        peek,
        total_first: p.total_first,
        live,
        now_w,
        #[cfg(test)]
        words_w,
        rest_w,
        compact_w,
        alert_w: alert_w.clamp(220., GROWN_W as f32 - 8.),
        own: if docked {
            (own / 2., m.bar_scale)
        } else {
            (0., 0.)
        },
        // It's slid only on the bar, by its time, and with its hours there.
        eyes: if m.bare || !docked {
            Lit {
                row: Row::Hours,
                come: 1.,
                was: None,
                fill: 0.,
                grip: 0.,
                ..m.eyes
            }
        } else {
            m.eyes
        },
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
        assert_eq!(now_w(&mut g, None, false), 0.);
        let music = now_w(&mut g, None, true);
        assert!(music > 0.);
        let timer = FocusShow {
            time: "18:42".into(),
            progress: 0.3,
            running: true,
            rest: false,
        };
        let timer = NowShow::Focus(timer);
        assert_eq!(
            now_w(&mut g, Some(&timer), true),
            now_w(&mut g, Some(&timer), false),
            "the timer goes first"
        );
        // The Status zone: one sign, there only with something to say.
        let bell = Marks {
            bell: true,
            ..Marks::default()
        };
        assert_eq!(status_w(bell), 0., "nothing on the list");
        let seen = Marks { count: 3, ..bell };
        assert_eq!(status_w(seen), 0., "nothing is left once all are seen");
        let unseen = Marks { dot: true, ..seen };
        assert_eq!(unseen.mark(), Some(Sign::Bell));
        assert!(status_w(unseen) > 0.);
        let moon = Marks { moon: true, ..bell };
        assert_eq!(moon.mark(), Some(Sign::Moon));
        // One moon is enough: the words have it.
        let says = Some(Sign::Moon);
        assert_eq!(Marks { says, ..moon }.mark(), None);
        let says = Some(Sign::Phone);
        assert_eq!(Marks { says, ..moon }.mark(), Some(Sign::Moon));
        assert_eq!(
            Marks {
                camera: true,
                moon: true,
                ..seen
            }
            .mark(),
            Some(Sign::Camera),
            "the camera first"
        );
        // The camera's and the screen's show with notifications off too.
        let alone = Marks {
            screen: true,
            ..Marks::default()
        };
        assert_eq!(alone.mark(), Some(Sign::Screen));
        assert_eq!(
            status_w(Marks {
                count: 3,
                ..Marks::default()
            }),
            0.,
            "notifications off"
        );
    }

    /// GNOME's clock and its crossed bell are under the island, whatever
    /// it shows: with no hours yet, or grown into a short banner.
    #[test]
    fn the_island_is_wider_than_the_clock_under_it() {
        let mut fonts = Fonts::new();
        let now = Instant::now();
        for (clock, own) in [
            // As GNOME 42 draws them, the bell on both sides.
            ("Dec 29\u{2002}20:55:22", 186.),
            ("Mon Dec 29\u{2002}20:55:22", 218.),
        ] {
            for bare in [true, false] {
                for media in [false, true] {
                    let mut m = Clock::new();
                    m.bare = bare;
                    let marks = Marks {
                        media,
                        bell: true,
                        moon: true,
                        ..Marks::default()
                    };
                    let t = Totals::default();
                    let mut island = Island::new(now);
                    let clock = Some(clock.to_owned());
                    let l = look(
                        &m,
                        &mut fonts,
                        &t,
                        &mut island,
                        true,
                        clock,
                        marks,
                        None,
                        now,
                    );
                    assert!(l.least >= own, "{} for {own}", l.least);
                    if media {
                        // The music's buttons still have their room, and
                        // its capsule is over the bell.
                        assert!(l.arrows_fit(), "{}", l.rest_w);
                        assert!(l.rest_w / 2. + APART + MUSIC_REST > own / 2.);
                    } else {
                        assert!(l.rest_w >= l.least && l.compact_w >= l.least);
                    }
                    assert_eq!(l.marks.mark().is_none(), bare);
                    // The date is there as well.
                    assert!(l.date.is_some());
                }
            }
        }
    }

    /// Whatever the desktop's clock says, however long, and whatever is
    /// beside it, both capsules stay in the window.
    #[test]
    fn a_full_island_never_outgrows_its_window() {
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
        let alert = Live::Alert("A login from another computer".into());
        let clocks = [
            "14:30",
            "Wed Dec 16\u{2002}14:30:42",
            "Wed Dec 16\u{2002}02:30:42 PM",
        ];
        for clock in clocks {
            for scale in [1., 1.5, 2.] {
                for (live, level) in [(None, None), (None, Some(50)), (Some(&alert), None)] {
                    let mut m = Clock::new();
                    m.bar_scale = scale;
                    m.frame.live = live.cloned();
                    m.frame.prefs.seconds = true;
                    let marks = Marks { level, ..marks };
                    let mut island = Island::new(now);
                    for peek in [false, true] {
                        island.ask_peek(peek, now);
                        let at = now + std::time::Duration::from_secs(1);
                        island.tick_peek(at);
                        let clock = Some(clock.to_owned());
                        let f = &mut fonts;
                        let l = look(&m, f, &totals, &mut island, true, clock, marks, None, at);
                        let right = l.rest_w / 2. + APART + l.now_w;
                        assert!(right <= WIDEST / 2. + 0.5, "{scale}: {right}");
                        let left = l.compact_w - l.rest_w / 2.;
                        assert!(left <= WIDEST / 2. + 0.5, "{scale}: {left}");
                        assert!(l.compact_w >= l.rest_w);
                    }
                }
            }
        }
    }

    #[test]
    fn the_desktop_s_clock_comes_in_two() {
        let parts = |s| {
            let (date, time) = clock_parts(s);
            (date.unwrap_or_default(), time)
        };
        let is = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(parts("Dec 28\u{2002}14:20"), is("Dec 28", "14:20"));
        let long = "Mon Dec 28\u{2002}2:20 PM";
        assert_eq!(parts(long), is("Mon Dec 28", "2:20 PM"));
        assert_eq!(parts("Mon 14:20"), is("Mon", "14:20"));
        assert_eq!(parts("14:20"), is("", "14:20"));
        assert_eq!(parts("2:20 PM"), is("", "2:20 PM"));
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
