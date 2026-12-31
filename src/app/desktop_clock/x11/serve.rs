//! The island's event loop: one pass reads the X events, checks the tick
//! and the idle time, follows the pointer over an open card, catches up with
//! what's playing, the asks and the notifications, draws what changed, and
//! waits for the next.
use super::{
    above::Above,
    apps::{app_window, open_notice, open_player, started, Opening},
    desktop::{glass, ClockLook, Desktop},
    dock::Dock,
    list::{laid_list, list_of, note_at, ListMoves, Press, SWIPE_AWAY, SWIPE_START, WHEEL},
    lock::LockWatch,
    media_ctl::{folding_zone, now_is_music, pill_card, MediaCtl, Pressed},
    pace::{shows_through, GlassPace, GlassRead, RING},
    paint,
    pill_glass::{PillGlass, Place},
    pointer::{over_any, Drag, Hold, Rect},
    surface::{draw_edge, Rounded, Surface, EDGE},
    trace::{no_bar, placed},
    Beat, Output, Result, Served,
};
use crate::app::desktop_clock::{
    behind::{Behind, Frosting},
    bloom::{Bloom, Click, Side},
    dconf::Changed,
    eyes::EyesPill,
    island::{spot, Island, Mode, Shape, GROWN_H, GROWN_W, REMINDER},
    media::{Command, Media, Playing},
    model::{
        reminder, Ask, Change, Clock, EyesCmd, FocusCmd, Frame, Live, Privacy, Sample, Stay,
        Totals, FLOAT_H, PILL_W, TEST_ALERT,
    },
    moment::{Kind, Moment, Moments, Way, COOL, NIGHT, WARM},
    notify::{self, GnomeBanners, Notice, Notices, Tray},
    spark::{Lit, Spark},
    turning::Turning,
    turns::Rules,
    wallpaper::Wallpaper,
};
use std::{
    io::{ErrorKind, Read},
    os::unix::net::UnixStream,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use tokio::sync::watch;
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
};

/// Whether a button was let go of over the pill, `at` this place.
fn over_pill(e: &ButtonReleaseEvent, d: &Desktop, at: Rect) -> bool {
    let p = (i32::from(e.root_x) - d.x, i32::from(e.root_y) - d.y);
    over_any(p, &[at], 0)
}

/// What the island finds as it comes up (Do not disturb on, the camera in
/// use) is how things are, not something that just happened: for this long
/// the pill doesn't say it.
const FINDS: Duration = Duration::from_secs(3);

/// The last hours stay on the bar this long when there are no newer ones
/// yet: past midnight, or after the clock was set. Then only the time does.
const KEEPS: Duration = Duration::from_secs(4);

/// How far the idle reminder's window sits above the screen's bottom (its
/// top), and how often its glass is read.
const REMINDER_LIFT: i32 = 185;
const REMINDER_LOOK: Duration = Duration::from_millis(200);

/// The buttons of what the island asks, as they're laid out now.
#[derive(Default)]
struct Laid {
    of: Option<(u64, usize)>,
    /// When a button joined the ones already there.
    turned: Option<Instant>,
}

impl Laid {
    /// Whether they've been where they are long enough to be pressed: one
    /// more ("Dismiss all") takes the place of another, and a press on its
    /// way to that one must not answer every alert.
    fn still(&mut self, ask: Option<&Ask>, now: Instant) -> bool {
        let of = ask.map(|a| (a.id, a.buttons.len()));
        if of != self.of {
            // A button joined, or another ask took this one's place: the
            // second press of a double click was meant for the one before.
            self.turned = (self.of.is_some() && of.is_some()).then_some(now);
            self.of = of;
        }
        self.turned
            .is_none_or(|at| now.saturating_duration_since(at) >= crate::popup::TURNS)
    }
}

/// Show the island on `d` and run its event loop, until the app stops it
/// or the windows must be set up again.
pub(super) fn serve(
    d: Desktop,
    wake: &mut UnixStream,
    (updates, (moments, way)): (&mut watch::Receiver<Frame>, &mut (Moments, Way)),
    fonts: &mut paint::Fonts,
    (media, wallpaper, beat, clock_changes, wallpaper_changes, overview): (
        &Media,
        &Wallpaper,
        &Beat,
        &Changed,
        &[Changed; 2],
        &sauron::overview::Overview,
    ),
    (notices, tray, banners): (&mut Notices, &mut Tray, &mut GnomeBanners),
    send: &mut impl FnMut(Output) -> bool,
) -> Result<Served> {
    let mut pill = Surface::new(&d, "Sauron desktop clock", PILL_W, FLOAT_H, true)?;
    // The grown island's window, for every card, banner, ask and alert:
    // drawn over the capsule, as the same shape.
    let (grown_w, grown_h) = (GROWN_W, GROWN_H);
    // The card a click opened, until a click away (or the pointer leaving)
    // folds it back.
    let mut open_card: Option<Mode> = None;
    // What's playing, and the last thing that played (for its bars
    // tucking away).
    let mut media_version = 0;
    let mut bloom_version = 0;
    let mut last_playing: Option<Arc<Playing>> = None;
    // Every player, for the media page's chips.
    let mut players = media.players();
    // When music pauses by itself, as the media thread was last told.
    let mut rules_told: Option<Rules> = None;
    // The capsule's zones, where they take clicks, and the one under the
    // pointer.
    let mut zones: Option<paint::Zones> = None;
    // The pill's zones as last drawn, on the pill or on the island as it
    // folds back over it: the pointer goes by them there.
    let mut pill_zones: Option<paint::Zones> = None;
    let mut zone_hover: Option<paint::Zone> = None;
    // What the pointer is over on the cards: a tab, the list, the media
    // page, the Focus card's buttons.
    let mut tab_hover: Option<Mode> = None;
    let mut note_hover: Option<paint::NoteHit> = None;
    let mut media_hover: Option<paint::MediaHit> = None;
    let mut focus_hover: Option<paint::FocusHit> = None;
    // The pointer on the music: the bars held, the volume set.
    let mut ctl = MediaCtl::default();
    // Eyes on the pill, and the pill as its slider; and where across the
    // pill's window the pointer is, while it's on it.
    let mut eyes = EyesPill::new(Instant::now());
    // It's about to show itself, having said how to get to it.
    let mut shows = false;
    let mut over_x: Option<i32> = None;
    // The music on the pill: its arrows, its light, a song's change; and
    // whether the pill, as last drawn, has room for the arrows.
    let mut bloom = Bloom::new(Instant::now());
    let mut arrows_fit = false;
    // What the island asks: the last one shown (it fades out after it's
    // answered), the one just answered (so a second click can't answer it
    // again while the app catches up), and its button under the pointer.
    let mut last_ask: Option<Ask> = None;
    let mut answered: Option<u64> = None;
    // The ask's buttons, and since when: one more moves the others.
    let mut laid = Laid::default();
    // The ask the app was told is on show with the pointer off it.
    let mut unheld_told: Option<u64> = None;
    let mut ask_hover: Option<usize> = None;
    // Whether the app was last told the island is on screen.
    let mut shown_told: Option<bool> = None;
    // What the Now zone last said, to redraw when it changes.
    let mut last_now: Option<String> = None;
    // What the pointer is over on an opened banner; the banner last shown
    // (it fades out after it's gone), the one opened under the pointer, and
    // whether the pointer was over it.
    let mut banner_hover: Option<paint::BannerHit> = None;
    let mut last_banner: Option<Arc<Notice>> = None;
    let mut expanded: Option<Arc<Notice>> = None;
    let mut over_banner = false;
    // The opened banner's app's window, looked up once per banner.
    let mut app_win: Option<(Arc<Notice>, Option<Window>)> = None;
    // The list card's moving parts; how far it's scrolled, where it's
    // gliding to, and when that was last moved.
    let mut moves = ListMoves {
        dnd: (tray.dnd, None),
        ..Default::default()
    };
    let mut scroll = 0f32;
    let mut scroll_to = 0f32;
    let mut last_pass = Instant::now();
    // Whether the cards have the Media tab (something is shown playing).
    let mut tabs_media = false;
    let mut tray_version = tray.version;
    // Do not disturb, as Settings last had it and as the island last told
    // the app: the two switches are one. At first GNOME's own setting says
    // which it is, and Settings follows.
    let mut dnd_pref: Option<bool> = None;
    let mut dnd_told: Option<bool> = None;
    // The calendar card: the month shown and the day picked.
    let today = chrono::Local::now().date_naive();
    let mut cal = paint::Calendar::today(today);
    let mut turning = Turning::new(cal, today, Instant::now());
    // The capsule as the grown window has it (off the window's middle by
    // a monitor's side), and the top of the grown shape's place in the
    // window once there (grown up from a low pill, it's near the bottom).
    let mut capsule_shape = Shape::default();
    // Whether today's day was counted when last looked at.
    let mut counted: Option<bool> = None;
    let mut grown_top = 0f32;
    let mut next_flow = Instant::now();
    // Where the grown island is on screen now, and where it's going (the
    // same once it settles); whether the pointer holds an open card or a
    // banner.
    let mut grown_rect: Rect = (0, 0, 0, 0);
    let mut grown_goal: Rect = (0, 0, 0, 0);
    let mut card_hold = Hold::default();
    let mut banner_hold = Hold::default();
    let mut down_outside_card = false;
    let mut grown = Surface::new(&d, "Sauron Log time island", grown_w, grown_h, true)?;
    let mut island = Island::new(Instant::now());
    let mut grown_frost: Option<tiny_skia::Pixmap> = None;
    // What's behind the cards, rebuilt from the windows so their glass
    // follows it while they're open.
    let mut behind = Behind::new(&d.c, wallpaper, (d.w, d.h));
    // The pill's own glass, there while no card is over it.
    let mut pill_glass = PillGlass::new(&d, wallpaper, wallpaper_changes, Instant::now());
    // The wallpaper last shown in the glass: a new one (the first, read
    // when the glass first wanted it, or a changed one) reads the glass
    // again.
    let mut wallpaper_seen = wallpaper.version();
    let mut refrost = false;
    // When an open card's glass is read again: something changed behind
    // it, or a second went by (a window may have moved over it).
    let mut glass_pace = GlassPace::new(Instant::now());
    // When an eye break's countdown ring next moves on.
    let mut next_ring = Instant::now();
    // What the calendar card last showed of the time logged: today's and
    // the week's minutes, and the week's percent.
    let mut card_said: Option<(u64, u64, u64)> = None;
    let mut grown_input: Option<Vec<Rounded>> = None;
    // Where the capsule is on screen.
    let mut capsule_rect = (0, 0, 0, 0);
    // The desktop's clock, as GNOME shows it, read again when it changes.
    let mut gnome_clock = ClockLook::new(clock_changes.clone(), Instant::now());
    let mut last_clock: Option<String> = None;
    let mut grown_shape = Shape::default();
    let mut input_at: Option<Vec<Rounded>> = None;
    let mut next_wave = Instant::now();
    let mut reminder_card =
        Surface::new(&d, "Sauron idle reminder", REMINDER.0, REMINDER.1, false)?;
    let mut notice: Option<paint::Notice> = None;
    // Its own glass: a card may be open meanwhile, with another behind it.
    let mut notice_behind = Behind::new(&d.c, wallpaper, (d.w, d.h));
    let mut notice_frost: Option<tiny_skia::Pixmap> = None;
    let mut notice_look = Instant::now();
    let mut edges = Vec::new();
    for i in 0..4 {
        let (w, h) = if i % 2 == 0 {
            (d.w, EDGE)
        } else {
            (EDGE, d.h - 2 * EDGE)
        };
        edges.push(Surface::new(&d, "Sauron warning edge", w, h, false)?)
    }
    // The lights on the cards: from what's asked, on the Focus card, and by
    // the Do not disturb switch.
    let mut sparks = Sparks::default();
    let mut ask_lit: Option<u64> = None;
    let mut timer_lit: Option<(bool, bool, Option<u64>)> = None;
    // What the pill last said of: the camera and the screen in use, a call
    // the music paused for, how many notifications Do not disturb held.
    let came_up = Instant::now();
    let mut seen_use = Privacy::default();
    let mut call_said = media.call().map(|(at, _)| at);
    let mut did_said = media.said().map(|(at, _)| at);
    let mut waited = tray.waited;
    // The app's latest frame from the start: before the app's first, the
    // island doesn't listen to notifications it may not be meant to show.
    let mut clock = Clock::new();
    clock.frame = updates.borrow().clone();
    clock.can_dock = d.gap().is_some();
    let no_dock = (!clock.can_dock).then(|| no_bar(d.found, d.scale));
    let mut dock = Dock::new(no_dock, Instant::now());
    clock.bar_scale = d.scale;
    let mut pos = d.position(clock.frame.prefs.position);
    let mut drag: Option<Drag> = None;
    // The right button went down on its own, with nothing pressed since.
    let mut right_press = false;
    let mut dirty = true;
    let mut was_animating = false;
    let mut next_tick = Instant::now();
    let mut fullscreen = false;
    // The fullscreen window whose leaving it is listened for.
    let mut heard_full: Option<Window> = None;
    let mut lock = LockWatch::new(Instant::now());
    // The last hours shown, and since when they're the last.
    let mut kept: Option<(Instant, (Sample, Totals))> = None;
    let mut last_value = None;
    let mut next_idle = Instant::now();
    let mut test_seen = None;
    let mut test_until = None;
    let mut idle_left = None;
    let mut queued_event = None;
    // A click on the list looking for a closed app to start, by the
    // notification's key, and since when.
    let mut starting: Option<(u64, mpsc::Receiver<bool>, Instant)> = None;
    // The island over GNOME's overview, while that's open.
    let mut above: Option<Above> = None;
    let mut above_failed = false;
    let mut was_away = false;
    loop {
        // Still drawing: the app keeps counting on the island.
        beat.now();
        match wake.read(&mut [0; 256]) {
            Ok(0) => return Ok(Served::Stopped),
            Err(err)
                if err.kind() != ErrorKind::WouldBlock && err.kind() != ErrorKind::Interrupted =>
            {
                return Err(err.into())
            }
            _ => {}
        }
        if updates.has_changed().unwrap_or(false) {
            let frame = updates.borrow_and_update().clone();
            if frame.sample.is_none() {
                drag = None;
            }
            if frame.prefs.position != clock.frame.prefs.position
                || frame.prefs.docked != clock.frame.prefs.docked
            {
                pos = d.position(frame.prefs.position);
                drag = None;
            }
            if frame.test != test_seen {
                test_seen = frame.test;
                test_until = frame.test.map(|at| at + TEST_ALERT);
            }
            clock.frame = frame;
            let rules = Rules {
                calls: clock.frame.prefs.pause_in_calls,
                single: clock.frame.prefs.one_at_a_time,
            };
            if rules_told != Some(rules) {
                rules_told = Some(rules);
                media.send(Command::Rules(rules));
            }
            next_idle = Instant::now();
            next_tick = Instant::now();
            dirty = true;
        }
        if updates.has_changed().is_err() {
            return Ok(Served::Stopped);
        }
        while let Some(event) = match queued_event.take() {
            Some(event) => Some(event),
            None => d.c.poll_for_event()?,
        } {
            let now = Instant::now();
            if (clock.frame.sample.is_none() || clock.frame.stay != Stay::Whole)
                && matches!(
                    event,
                    Event::ButtonPress(_)
                        | Event::ButtonRelease(_)
                        | Event::MotionNotify(_)
                        | Event::KeyPress(_)
                )
            {
                continue;
            }
            match event {
                // A window that went away under us (the shell rebuilt its
                // overlay, a monitor changed): set the clock up again
                // instead of giving up on it.
                Event::Error(e)
                    if matches!(
                        e.error_kind,
                        x11rb::protocol::ErrorKind::Window
                            | x11rb::protocol::ErrorKind::Match
                            | x11rb::protocol::ErrorKind::Drawable
                    ) =>
                {
                    return Ok(Served::Rebuild)
                }
                Event::Error(e) => return Err(format!("X11: {e:?}").into()),
                Event::RandrScreenChangeNotify(e) if (e.width, e.height) != d.screen_size => {
                    return Ok(Served::Rebuild)
                }
                Event::RandrNotify(_) if d.moved() => return Ok(Served::Rebuild),
                // A window behind changed: the glass is read again only when
                // the change can show through the card.
                Event::DamageNotify(e) if grown.visible => {
                    let damage = (
                        i32::from(e.geometry.x) + i32::from(e.area.x),
                        i32::from(e.geometry.y) + i32::from(e.area.y),
                        i32::from(e.area.width),
                        i32::from(e.area.height),
                    );
                    let on_root = |(x, y, w, h): Rect| (x + d.x, y + d.y, w, h);
                    let region = on_root((grown.at.0, grown.at.1, grown.w, grown.h));
                    let cards = [on_root(grown_rect), on_root(grown_goal)];
                    if shows_through(damage, region, &cards, Frosting::DARK.reach()) {
                        glass_pace.damaged();
                    } else {
                        // Remembered: if the card grows over it, its next
                        // changes there send nothing until the glass is read.
                        glass_pace.ignored();
                    }
                }
                // The same for the floating pill's own glass.
                Event::DamageNotify(e) => pill_glass.damaged(
                    (
                        i32::from(e.geometry.x) + i32::from(e.area.x) - d.x,
                        i32::from(e.geometry.y) + i32::from(e.area.y) - d.y,
                        i32::from(e.area.width),
                        i32::from(e.area.height),
                    ),
                    (d.w, d.h),
                ),
                Event::PropertyNotify(e) if e.atom == d.area && d.moved() => {
                    return Ok(Served::Rebuild)
                }
                Event::PropertyNotify(e)
                    if e.atom == u32::from(AtomEnum::RESOURCE_MANAGER) && d.rescaled() =>
                {
                    return Ok(Served::Rebuild)
                }
                // Another window, or one that left fullscreen: the bar may be
                // back.
                Event::PropertyNotify(e) if e.atom == d.active || e.atom == d.state => {
                    next_tick = now
                }
                Event::Expose(e) => {
                    for s in [&pill, &grown, &reminder_card].into_iter().chain(&edges) {
                        if e.window == s.id && s.visible && e.count == 0 {
                            s.present(&d)?
                        }
                    }
                }
                Event::ButtonPress(e) => {
                    test_until = None;
                    right_press = e.detail == 3 && drag.is_none() && !eyes.held();
                    if pill.owns(e.event) {
                        let on = zones.and_then(|z| z.at(i32::from(e.event_x)));
                        // With Eyes' words there the pill itself is the
                        // slider, from the time too: the pointer is on it
                        // as they come. Not slid, that's a click on it.
                        let part = match on {
                            Some(paint::Zone::Eyes(part)) if eyes.takes(now) => Some(part),
                            _ => None,
                        };
                        if e.detail == 1 {
                            let music = on.is_some_and(paint::Zone::is_music);
                            if eyes.open() && on.is_some() && !music {
                                eyes.press(part, i32::from(e.root_x));
                            }
                            if part.is_none() {
                                bloom.press(on, now);
                            }
                        }
                        // A pointer already resting on it sent no motion:
                        // the press starts the wallpaper's read, before
                        // the release opens the card.
                        if let Some(b) = &behind {
                            b.ready();
                        }
                        if e.detail == 1 && part.is_none() {
                            drag = Some(Drag {
                                start: (e.root_x as i32, e.root_y as i32),
                                from: pill.at,
                                moved: false,
                            })
                        }
                        // The wheel on the music's bars: the volume, its
                        // level shown there a moment; nothing opens.
                        let on_now = on.is_some_and(paint::Zone::is_music);
                        let music = now_is_music(&clock.frame, last_playing.is_some());
                        if matches!(e.detail, 4 | 5) && on_now && music {
                            let up = e.detail == 4;
                            let md = last_playing.as_deref();
                            if let Some(c) = md.and_then(|md| ctl.wheel(up, md, true, now)) {
                                media.send(c)
                            }
                        } else if matches!(e.detail, 4 | 5) && !on_now {
                            // Over Eyes' words, or the time by them: the
                            // screen's dimming.
                            eyes.wheel(e.detail == 4, now);
                        }
                    } else if grown.owns(e.event) {
                        // The grown island is the island. On a card a click
                        // works its tabs and buttons; on a banner, or a
                        // notification in the list, it brings up the app it
                        // came from (the list, when its window can't be
                        // found).
                        // Where on the island, from the screen: over the bar
                        // the click comes through its hit area there.
                        let (ex, ey) = on_grown(
                            &grown,
                            grown_top,
                            (i32::from(e.root_x) - d.x, i32::from(e.root_y) - d.y),
                        );
                        // On a card, how far down its page.
                        let focusing = clock.frame.focus.is_some();
                        let py = ey - paint::page_top(island.mode, tabs_media, focusing);
                        let tab = (e.detail == 1 && island.mode.is_card())
                            .then(|| {
                                paint::tab_hit(
                                    capsule_shape,
                                    island.mode,
                                    tabs_media,
                                    focusing,
                                    ex,
                                    py,
                                )
                            })
                            .flatten();
                        let motion = clock.frame.prefs.motion;
                        let md = last_playing.clone();
                        if let Some(t) = tab {
                            open_card = Some(t);
                        } else if matches!(e.detail, 4 | 5) && island.mode == Mode::Media {
                            // The wheel anywhere on the music: the volume.
                            let up = e.detail == 4;
                            if let Some(c) = md.and_then(|md| ctl.wheel(up, &md, false, now)) {
                                media.send(c)
                            }
                        } else if matches!(e.detail, 1 | 4 | 5) && island.mode == Mode::Compact {
                            // A card folding away over the pill: the pointer
                            // is on the pill again. The wheel on the music's
                            // button turns the volume, a click opens the
                            // card of the zone it's on. While a banner still
                            // fades there, it opens Today, wherever it is.
                            let px = i32::from(e.root_x) - d.x - pill.at.0;
                            let py = i32::from(e.root_y) - d.y;
                            let left =
                                !island.was.is_card() && island.layer(island.was, now, motion) > 0.;
                            let tall = (capsule_rect.1, capsule_rect.1 + capsule_rect.3);
                            let zone = folding_zone(pill_zones, tall, (px, py)).filter(|_| !left);
                            let music = now_is_music(&clock.frame, last_playing.is_some());
                            if e.detail == 1 {
                                let focus_shown =
                                    clock.frame.focus.is_some() && clock.frame.live.is_none();
                                open_card =
                                    Some(pill_card(zone, focus_shown, last_playing.is_some()));
                            } else if zone == Some(paint::Zone::Now) && music {
                                let up = e.detail == 4;
                                if let Some(c) = md.and_then(|md| ctl.wheel(up, &md, true, now)) {
                                    media.send(c)
                                }
                            }
                        } else if island.mode == Mode::Card
                            && matches!(e.detail, 4 | 5)
                            && paint::on_list(capsule_shape, clock.frame.prefs.notifications, ex)
                        {
                            // The wheel scrolls the notifications.
                            scroll_to += if e.detail == 4 { -WHEEL } else { WHEEL };
                        } else if e.detail == 1 && island.mode == Mode::Notice {
                            // As a click on GNOME's own banner: it opens
                            // what it's about; with nothing to open, it's
                            // just read.
                            match last_banner.clone() {
                                Some(n) => {
                                    open_notice(&d, &n, e.time);
                                    tray.read(&n, now);
                                }
                                None => open_card = Some(Mode::Card),
                            }
                        } else if e.detail == 1 && island.mode == Mode::NoticeFull {
                            if let Some(n) = last_banner.clone() {
                                let window = app_win
                                    .as_ref()
                                    .filter(|(b, _)| Arc::ptr_eq(b, &n))
                                    .and_then(|(_, w)| *w);
                                use paint::BannerHit;
                                match paint::banner_hit(
                                    fonts,
                                    capsule_shape,
                                    &n,
                                    window.is_some(),
                                    ex,
                                    ey,
                                ) {
                                    Some(BannerHit::Read) => tray.read(&n, now),
                                    // Open, or the banner itself: what it's
                                    // about, as GNOME's would.
                                    Some(BannerHit::Open | BannerHit::Banner) => {
                                        open_notice(&d, &n, e.time);
                                        tray.read(&n, now);
                                    }
                                    None => {}
                                }
                            }
                        } else if e.detail == 1
                            && island.mode == Mode::Card
                            && paint::on_list(capsule_shape, clock.frame.prefs.notifications, ex)
                        {
                            let (groups, laid) = laid_list(
                                fonts,
                                tray,
                                &moves,
                                note_hover,
                                scroll,
                                &clock.frame.privacy,
                                now,
                            );
                            let any = !tray.list.is_empty();
                            use paint::NoteHit;
                            let hit = paint::notes_hit(
                                &laid,
                                capsule_shape,
                                any,
                                scroll,
                                ex,
                                py + paint::LIST_SHIFT,
                            );
                            let key = |ij| note_at(tray, &groups, ij).map(|n| n.key());
                            match hit {
                                Some(NoteHit::Clear) if motion => {
                                    // They all slide off: only those on the
                                    // list now, not one coming meanwhile.
                                    let keys: Vec<u64> =
                                        tray.list.iter().map(|n| n.key()).collect();
                                    moves.go_all(tray, &keys, now, true);
                                }
                                Some(NoteHit::Clear) => tray.clear(),
                                Some(NoteHit::Dnd) => tray.toggle_dnd(),
                                Some(NoteHit::Review) => {
                                    send(Output::Review);
                                    open_card = None;
                                }
                                Some(NoteHit::More(i)) => {
                                    if let Some(g) = groups.get(i) {
                                        let opening = !tray.is_open(&g.app);
                                        tray.toggle_group(&g.app);
                                        moves.unfolding.retain(|(a, ..)| *a != g.app);
                                        if motion {
                                            moves.unfolding.push((g.app.clone(), opening, now));
                                        }
                                    }
                                }
                                Some(NoteHit::Expand(i, j)) => {
                                    if let Some(k) = key((i, j)) {
                                        tray.toggle_full(k);
                                    }
                                }
                                Some(NoteHit::Dismiss(i, j)) => {
                                    if let Some(k) = key((i, j)) {
                                        moves.go(tray, k, now, motion);
                                    }
                                }
                                // A click opens it, once the button's up; a
                                // drag to the right swipes it away.
                                Some(NoteHit::Open(i, j)) => {
                                    if let Some(k) = key((i, j)) {
                                        moves.snap = None;
                                        moves.press = Some(Press {
                                            key: k,
                                            x: e.root_x,
                                            time: e.time,
                                            dx: 0.,
                                            moved: false,
                                        });
                                    }
                                }
                                Some(NoteHit::Below) => {
                                    scroll_to = scroll + (laid.view - 60.).max(WHEEL);
                                }
                                None => {}
                            }
                        } else if e.detail == 1 && island.mode == Mode::Media {
                            // A button, a player, the bars (held until
                            // let go), the speaker.
                            let pressed = match &md {
                                Some(md) => {
                                    let hit = paint::media_hit(
                                        fonts,
                                        capsule_shape,
                                        md,
                                        &players,
                                        ex,
                                        py,
                                    );
                                    ctl.card_press(hit, md, &players, now)
                                }
                                None => Pressed::default(),
                            };
                            if let Some(c) = pressed.send {
                                media.send(c)
                            }
                            if let Some(side) = pressed.song {
                                // The light starts from its button.
                                bloom.go(side, side.dir() * paint::BUTTONS, now);
                            }
                            if pressed.close {
                                open_card = None;
                            }
                            // The player's app: the card makes way for it,
                            // and stays when nothing came up.
                            if let Some(md) = md.filter(|_| pressed.app) {
                                if open_player(&d, &md, e.time) {
                                    if md.can_raise {
                                        media.send(Command::Raise(md.player.clone()));
                                    }
                                    open_card = None;
                                }
                            }
                        } else if e.detail == 1 && island.mode == Mode::Focus {
                            // The Focus card's buttons go to the app's timer.
                            let cmd =
                                clock.frame.focus.as_ref().and_then(|f| {
                                    paint::focus_hit(fonts, capsule_shape, f, ex, py)
                                });
                            if let Some(hit) = cmd {
                                // Stopped, the card folds and the pill
                                // says so.
                                if hit == paint::FocusHit::Stop {
                                    open_card = None;
                                }
                                if hit == paint::FocusHit::More {
                                    sparks.focus = timer_lit.map(|(_, rest, _)| {
                                        Spark::opens(if rest { COOL } else { WARM }, now)
                                    });
                                }
                                send(Output::Focus(match hit {
                                    paint::FocusHit::Toggle => FocusCmd::Toggle,
                                    paint::FocusHit::More => FocusCmd::More,
                                    paint::FocusHit::Stop => FocusCmd::Stop,
                                }));
                            }
                        } else if e.detail == 1 && island.mode == Mode::Card {
                            // The calendar: its arrows turn the month, a day
                            // up to today is picked.
                            let today = chrono::Local::now().date_naive();
                            let list = clock.frame.prefs.notifications;
                            if let Some(hit) = paint::cal_hit(capsule_shape, cal, list, ex, py) {
                                match hit {
                                    paint::CalHit::SignIn => {
                                        send(Output::SignIn);
                                    }
                                    paint::CalHit::Count => {
                                        send(Output::CountDay);
                                    }
                                    // The card makes way for the window.
                                    paint::CalHit::Settings => {
                                        send(Output::Settings);
                                        open_card = None;
                                    }
                                    _ => {}
                                }
                                let next = cal.click(hit, today).learn(&clock.frame);
                                let motion = clock.frame.prefs.motion;
                                turning.turn(cal, next, today, Instant::now(), motion);
                                cal = next;
                            }
                        } else if e.detail == 1 && island.mode == Mode::Ask {
                            // A button on what the island asks: the app
                            // answers it.
                            let ask = clock.frame.ask.as_ref().filter(|a| Some(a.id) != answered);
                            let still = laid.still(clock.frame.ask.as_ref(), Instant::now());
                            if let Some(a) = ask.filter(|_| still) {
                                if let Some(i) = paint::ask_hit(fonts, capsule_shape, a, ex, ey) {
                                    answered = Some(a.id);
                                    send(Output::Answer(a.id, i));
                                }
                            }
                        } else if e.detail == 1 {
                            open_card = Some(Mode::Card);
                        }
                    }
                    dirty = true;
                }
                Event::MotionNotify(e) => {
                    if let Some(g) = &mut drag {
                        g.update(e.root_x, e.root_y, &clock, &mut pos);
                        dirty = true;
                    }
                    // The capsule's zone under the pointer lights up.
                    let on_pill = pill.owns(e.event);
                    if on_pill {
                        let at = (i32::from(e.root_x) - d.x, i32::from(e.root_y) - d.y);
                        over_x = over_any(at, &[capsule_rect], 0).then(|| i32::from(e.event_x));
                        // Held, it follows the pointer, off it too.
                        if eyes.slide(i32::from(e.root_x), capsule_shape.w, now) {
                            drag = None;
                        }
                    }
                    // A click may open a card, whose glass shows the
                    // wallpaper: the first time, its read starts now, on
                    // the way to the click, not as the card opens.
                    if let Some(b) = behind.as_ref().filter(|_| on_pill) {
                        b.ready();
                    }
                    let hover = zones
                        .filter(|_| on_pill && drag.as_ref().is_none_or(|g| !g.moved))
                        .and_then(|z| z.at(i32::from(e.event_x)));
                    if hover != zone_hover {
                        zone_hover = hover;
                        dirty = true;
                    }
                    if on_pill {
                        let lit = bloom.lit(now);
                        bloom.pointer(hover, i32::from(e.event_x), now);
                        dirty |= bloom.lit(now) != lit;
                    }
                    // A bar held follows the pointer, on the card or off it.
                    if let Some(bar) = ctl.grabbing().filter(|_| grown.owns(e.event)) {
                        let p = (i32::from(e.root_x) - d.x, i32::from(e.root_y) - d.y);
                        let (ex, _) = on_grown(&grown, grown_top, p);
                        if let Some(c) = ctl.drag(paint::bar_at(capsule_shape, bar, ex), now) {
                            media.send(c)
                        }
                    }
                    // A notification follows the pointer to the right.
                    let on_grown = grown.owns(e.event);
                    if let Some(p) = moves.press.as_mut().filter(|_| on_grown) {
                        let dx = e.root_x.saturating_sub(p.x);
                        p.moved |= dx.abs() > SWIPE_START;
                        p.dx = f32::from(dx).max(0.);
                        dirty = true;
                    }
                }
                Event::LeaveNotify(e) if pill.owns(e.event) => {
                    over_x = None;
                    bloom.left(now);
                    if zone_hover.take().is_some() {
                        dirty = true;
                    }
                }
                Event::ButtonRelease(e)
                    if e.detail == 1
                        && eyes.held()
                        && !(over_pill(&e, &d, capsule_rect)
                            && eyes.clicks_through(i32::from(e.root_x))) =>
                {
                    // A quick slide can end before its motion is heard.
                    eyes.slide(i32::from(e.root_x), capsule_shape.w, now);
                    eyes.release(over_pill(&e, &d, capsule_rect), now);
                    drag = None;
                }
                Event::ButtonRelease(e) if e.detail == 1 && ctl.grabbing().is_some() => {
                    // A bar let go: the seek goes to the player, once; the
                    // volume's last value. The card stays until the
                    // pointer moves off it.
                    if let Some(bar) = ctl.grabbing() {
                        let p = (i32::from(e.root_x) - d.x, i32::from(e.root_y) - d.y);
                        let (ex, _) = on_grown(&grown, grown_top, p);
                        let at = paint::bar_at(capsule_shape, bar, ex);
                        if let Some(c) = ctl.release(Some(at), now) {
                            media.send(c)
                        }
                    }
                    card_hold.keep();
                    dirty = true;
                }
                Event::ButtonRelease(e) if e.detail == 1 && moves.press.is_some() => {
                    // Let go of a notification: a click opens it, a swipe
                    // far enough sends it off, else it springs back.
                    if let Some(p) = moves.press.take() {
                        if p.moved {
                            if p.dx > SWIPE_AWAY {
                                moves.go(tray, p.key, now, clock.frame.prefs.motion);
                            } else if clock.frame.prefs.motion {
                                moves.snap = Some((p.key, p.dx, now));
                            }
                        } else if let Some(n) = tray.find(p.key).cloned() {
                            match open_notice(&d, &n, p.time) {
                                Opening::Opened => {
                                    tray.read(&n, now);
                                    open_card = None;
                                }
                                // Nothing to open: it's read, and slides
                                // off the list, which stays.
                                Opening::Nothing => {
                                    moves.go(tray, p.key, now, clock.frame.prefs.motion)
                                }
                                // A closed app: looked for off this thread,
                                // and the list follows once it's known.
                                Opening::Starting(found) => starting = Some((p.key, found, now)),
                            }
                        }
                    }
                    dirty = true;
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    // On the time, not slid: a click like any other.
                    eyes.release(false, now);
                    if let Some(mut g) = drag.take() {
                        // A quick drag can finish before a separate motion event arrives.
                        g.update(e.root_x, e.root_y, &clock, &mut pos);
                        let py = i32::from(e.root_y) - d.y;
                        let (top, tall) = (capsule_rect.1, capsule_rect.3);
                        let on = zones
                            .filter(|_| !g.moved && (top..top + tall).contains(&py))
                            .and_then(|z| z.at(i32::from(e.event_x)));
                        let click = match bloom.release(on) {
                            // One that can't be paused: its card says more.
                            Click::Pause if last_playing.as_ref().is_none_or(|p| !p.can_toggle) => {
                                Click::Card
                            }
                            click => click,
                        };
                        if click == Click::Pause {
                            bloom.toggle(now);
                            media.send(Command::Toggle);
                        } else if let (Click::Song(side), Some(md)) = (click, &last_playing) {
                            // An arrow: the song on that side, if the player
                            // has one. The light starts from the arrow.
                            let (can, command) = match side {
                                Side::Back => (md.can_prev, Command::Previous),
                                Side::Next => (md.can_next, Command::Next),
                            };
                            let at = zones.and_then(|z| match side {
                                Side::Back => z.back,
                                Side::Next => z.next,
                            });
                            if let Some((a, b)) = at.filter(|_| can) {
                                let middle = (a + b - PILL_W) as f32 / 2.;
                                // Through both capsules, as one.
                                let (from, to) = zones.map_or((0, PILL_W), |z| z.extent());
                                let all = (from + to - PILL_W) as f32 / 2.;
                                let half = ((to - from) as f32 / 2.).max(1.);
                                bloom.go(side, (middle - all) / half, now);
                                media.send(command);
                            }
                        } else if !g.moved && click == Click::Card {
                            // A click grows the island into the card of the
                            // zone under it: Day the calendar, Now the Focus
                            // timer (or what's playing), Status the
                            // notifications. The card grows over the
                            // capsule. A click away folds it back.
                            let x = i32::from(e.event_x);
                            let focus_shown =
                                clock.frame.focus.is_some() && clock.frame.live.is_none();
                            let want = pill_card(
                                zones.and_then(|z| z.at(x)),
                                focus_shown,
                                last_playing.is_some(),
                            );
                            open_card = match open_card {
                                Some(current)
                                    if paint::Zone::of(current) == paint::Zone::of(want) =>
                                {
                                    Some(current)
                                }
                                _ => Some(want),
                            };
                        } else if g.moved {
                            let docked = clock.docked();
                            let (x, y, _) = d.place(pos, docked);
                            let (rx, ry) = d.relative(x, y);
                            let ry = if docked {
                                clock.frame.prefs.position.1
                            } else {
                                ry
                            };
                            send(Output::Change(Change::Position(rx, ry)));
                        }
                    } else {
                        // No click any more: whatever arrow it held is free.
                        bloom.release(None);
                    }
                    dirty = true;
                }
                // A right-click on the pill, docked or not: Settings ›
                // Island. Not after a drag, nor let go of elsewhere.
                Event::ButtonRelease(e) if e.detail == 3 && right_press => {
                    right_press = false;
                    let on_pill =
                        pill.owns(e.event) || grown.owns(e.event) && island.mode == Mode::Compact;
                    let at = (i32::from(e.root_x) - d.x, i32::from(e.root_y) - d.y);
                    if on_pill && over_any(at, &[capsule_rect], 0) {
                        send(Output::Settings);
                        open_card = None;
                        dirty = true;
                    }
                }
                _ => {}
            }
        }
        let now = Instant::now();
        // GNOME's overview takes every click: an open card folds, and the
        // island dims until it closes. The idle countdown stays lit.
        let in_overview = overview.open();
        if clock.in_overview && !in_overview {
            // A fullscreen window under it is back, over the bar.
            next_tick = now;
        }
        clock.in_overview = in_overview;
        if in_overview && open_card.take().is_some() {
            dirty = true;
        }
        let away = in_overview && clock.warning.is_none();
        if away != was_away {
            was_away = away;
            dirty = true;
            if let Some(a) = &mut above {
                a.look_again(now);
            } else if away && pill.visible && !above_failed {
                // GNOME hid the pill already: over it at once, as it was,
                // before anything else is worked out.
                above = Above::new(&d, now).ok();
                above_failed = above.is_none();
                if let Some(a) = &mut above {
                    a.show(&d, [&pill, &grown], 0., now)?;
                    d.c.flush()?;
                }
            }
        }
        island.set_away(away, now, clock.frame.prefs.motion);
        let dim = island.is_away(now, clock.frame.prefs.motion);
        let prefs = clock.frame.prefs;
        let wall = chrono::Local::now();
        if now >= next_tick {
            if d.c.get_selection_owner(d.compositor)?.reply()?.owner == 0 {
                return Err("X11 compositor stopped".into());
            }
            fullscreen = d.fullscreen(&mut heard_full);
            next_tick = now
                + Duration::from_millis(
                    1001u64
                        .saturating_sub(u64::from(wall.timestamp_subsec_millis()))
                        .max(1),
                );
        }
        // The overview has GNOME's bar even over a fullscreen window.
        let covered = fullscreen && !in_overview;
        let stay = clock.frame.stay;
        let on_bar = clock.docked();
        // During an eye break or a tour the island only covers the clock.
        let quiet_now = stay == Stay::Quiet;
        let new = clock.frame.sample.and_then(|sample| {
            sample
                .project(now, wall, clock.frame.weekly_goal_secs())
                .map(|totals| (sample, totals))
        });
        if new.is_some() {
            kept = new.map(|hours| (now, hours));
        }
        let old = kept.filter(|(at, _)| {
            on_bar && clock.frame.sample.is_some() && now.saturating_duration_since(*at) < KEEPS
        });
        let data = new
            .or(old.map(|(_, hours)| hours))
            .filter(|_| !covered && (stay == Stay::Whole || quiet_now && on_bar));
        // Without hours it still covers the bar's clock, with the time; but
        // never a lock screen, which may be there before the app knows.
        if stay != Stay::Locked {
            lock = LockWatch::new(now);
        } else if on_bar && lock.due(now) {
            lock.look(overview.locked(), d.covered());
        }
        let bare = data.is_none()
            && on_bar
            && !covered
            && !overview.locked()
            && match stay {
                Stay::Whole | Stay::Quiet => pill.visible || d.covered().is_none(),
                Stay::Locked => lock.lifted(),
                Stay::Unknown => false,
            };
        dirty |= bare != clock.bare;
        clock.bare = bare;
        // Whether it can ask, open and say things.
        let whole = data.is_some() && !quiet_now;
        if !whole {
            // Off screen: an open card is closed, so it doesn't come back by
            // itself and count what came meanwhile as seen.
            open_card = None;
            moves.press = None;
            drag = None;
            test_until = None;
            idle_left = None;
            dirty |= clock.set_warning(now, None);
        }
        if data.is_none() && !bare {
            last_value = None;
        }
        if now >= next_idle {
            idle_left = if whole && prefs.reminder {
                reminder(d.idle(), prefs.idle_mins, prefs.warn_secs)
            } else {
                None
            };
            next_idle = now + Duration::from_millis(if idle_left.is_some() { 100 } else { 1000 });
        }
        let test = test_until
            .filter(|end| *end > now)
            .map(|end| (end - now).as_secs() + 1);
        clock.testing = test.is_some();
        dirty |= clock.set_warning(now, test.or(idle_left));
        let motion = clock.frame.prefs.motion;
        // The closed app a click on the list looks for: once it's started,
        // the notification is read and the card folds, as for an open app;
        // with none to start, it's read and slides off the list.
        if let Some((key, found, since)) = &starting {
            let key = *key;
            match started(found, *since, now) {
                Some(true) => {
                    if let Some(n) = tray.find(key).cloned() {
                        tray.read(&n, now);
                    }
                    open_card = None;
                    starting = None;
                }
                Some(false) => {
                    moves.go(tray, key, now, motion);
                    starting = None;
                }
                None => {}
            }
            dirty |= starting.is_none();
        }
        // While a card is open, follow the pointer.
        if open_card.is_some() && grown.visible {
            let ((px, py), mask) = d.pointer()?;
            let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
            // On the card as drawn, where it's springing to, or the
            // capsule, with a few pixels of slack: mid-animation the drawn
            // shape can pass under a pointer that hasn't moved.
            let over = over_any((px, py), &[grown_rect, grown_goal, capsule_rect], 6);
            let (ex, ey) = on_grown(&grown, grown_top, (px, py));
            // How far down the card's page.
            let focusing = clock.frame.focus.is_some();
            let ly = ey - paint::page_top(island.mode, tabs_media, focusing);
            // The tab under the pointer lights up.
            let tab = island
                .mode
                .is_card()
                .then(|| paint::tab_hit(capsule_shape, island.mode, tabs_media, focusing, ex, ly))
                .flatten();
            if tab != tab_hover {
                tab_hover = tab;
                dirty = true;
            }
            // So does what's under it on the calendar.
            if island.mode == Mode::Card {
                let today = chrono::Local::now().date_naive();
                let list = clock.frame.prefs.notifications;
                let next = cal.learn(&clock.frame);
                let hit = paint::cal_hit(capsule_shape, next, list, ex, ly);
                let next = next.over(hit, today);
                if next != cal {
                    turning.turn(cal, next, today, now, clock.frame.prefs.motion);
                    cal = next;
                    dirty = true;
                }
            }
            // What's under the pointer on the list lights up; the list keeps
            // within what it can scroll.
            if island.mode == Mode::Card && clock.frame.prefs.notifications {
                let (_, laid) = laid_list(
                    fonts,
                    tray,
                    &moves,
                    note_hover,
                    scroll,
                    &clock.frame.privacy,
                    now,
                );
                scroll_to = scroll_to.clamp(0., laid.most_scroll());
                let any = !tray.list.is_empty();
                let hover = paint::notes_hit(
                    &laid,
                    capsule_shape,
                    any,
                    scroll,
                    ex,
                    ly + paint::LIST_SHIFT,
                )
                .filter(|_| moves.press.as_ref().is_none_or(|p| !p.moved));
                if hover != note_hover {
                    note_hover = hover;
                    dirty = true;
                }
            }
            // The Focus card's buttons light up.
            if island.mode == Mode::Focus {
                let hover = clock
                    .frame
                    .focus
                    .as_ref()
                    .and_then(|f| paint::focus_hit(fonts, capsule_shape, f, ex, ly));
                if hover != focus_hover {
                    focus_hover = hover;
                    dirty = true;
                }
            }
            // The seek bar shows its knob, a button or chip lights up.
            if island.mode == Mode::Media {
                let hover = last_playing
                    .as_deref()
                    .and_then(|md| paint::media_hit(fonts, capsule_shape, md, &players, ex, ly));
                if hover != media_hover {
                    media_hover = hover;
                    dirty = true;
                }
            }
            // A bar held whose button was let go unseen: let go of it.
            if ctl.grabbing().is_some() && mask & u16::from(KeyButMask::BUTTON1) == 0 {
                if let Some(c) = ctl.release(None, now) {
                    media.send(c)
                }
                card_hold.keep();
            }
            let down = mask & u16::from(buttons) != 0 && !over;
            // The pointer leaving it, or a click anywhere else, folds it back;
            // not while it swipes a notification away, or holds a bar.
            let held = card_hold.holds((px, py), over, now);
            let swiping = moves.press.is_some() || ctl.grabbing().is_some();
            if !swiping && (!held || down && !down_outside_card) {
                open_card = None;
                dirty = true;
            }
            down_outside_card = down;
        } else {
            down_outside_card = false;
            card_hold.reset();
        }
        // What's playing: its bars come out with it and tuck away after.
        let (version, playing) = media.latest();
        if version != media_version {
            media_version = version;
            dirty = true;
        }
        // What it did to the music by itself, said a moment.
        let call = media.call();
        // The card closed under a bar held: let go of it, unsaid.
        if open_card != Some(Mode::Media) {
            ctl.cancel();
        }
        // The music's controls as time goes by: a volume waiting its turn
        // is sent, what was set gives way to the player's own; a drag is
        // drawn once a frame at most.
        let (send_now, ctl_changed) = ctl.tick(playing.as_deref(), now);
        if let Some(c) = send_now {
            media.send(c)
        }
        dirty |= ctl_changed || ctl.frame_due(now);
        // The music on the pill: its arrows come out only over it, where
        // there's room and nothing else is open or said.
        let there = now_is_music(&clock.frame, playing.is_some());
        bloom.set_motion(motion);
        if bloom_version != version {
            bloom_version = version;
            bloom.play(playing.as_ref(), now);
        }
        // A timer has the music's place on the pill; the player's card may
        // still show it.
        if !there && !island.grown(now, motion) {
            bloom.stop(now);
        }
        let closed = open_card.is_none()
            && island.mode == Mode::Compact
            && !island.grown(now, motion)
            && !drag.as_ref().is_some_and(|g| g.moved);
        // What just happened lights the pill once nothing is over it, and
        // nothing more pressing is on it.
        moments.set_motion(motion);
        moments.bring(&clock.frame.moments);
        let mut say = |kind, title: &str, detail: String| {
            moments.say(Moment::new(kind, title, detail, now), now);
        };
        let settled = now.saturating_duration_since(came_up) > FINDS;
        // Do not disturb was switched: the pill says so, or, with the card
        // open, light at its switch.
        if tray.dnd != moves.dnd.0 {
            let on = tray.dnd;
            moves.dnd = (on, motion.then_some(now));
            if open_card == Some(Mode::Card) {
                sparks.dnd = Some(if on {
                    Spark::gathers(NIGHT, now)
                } else {
                    Spark::opens(NIGHT, now)
                });
            } else if settled && prefs.notifications {
                if on {
                    say(Kind::Quiet { on }, "Do not disturb", "On".into());
                } else {
                    let detail = match tray.waited {
                        0 => String::new(),
                        n => format!("{n} waited for you"),
                    };
                    say(Kind::Quiet { on }, "Banners are back", detail);
                }
            }
            dirty = true;
        }
        // One came meanwhile: the moon breathes once, no more.
        if tray.waited > waited && tray.dnd {
            island.breathe(now);
        }
        waited = tray.waited;
        // The camera or the screen in use, by whom: said once, then only
        // its sign stays. Free again, its light goes out.
        if clock.frame.privacy != seen_use {
            let (was, is) = (&seen_use, &clock.frame.privacy);
            for (screen, was, is) in [
                (false, &was.camera, &is.camera),
                (true, &was.screen, &is.screen),
            ] {
                match (was, is) {
                    (None, Some((who, _))) if settled => {
                        let title = if screen {
                            "Screen is shared"
                        } else {
                            "Camera in use"
                        };
                        say(Kind::Uses { screen }, title, who.clone());
                    }
                    (Some(_), None) if settled => say(Kind::Freed { screen }, "", String::new()),
                    _ => {}
                }
            }
            seen_use = clock.frame.privacy.clone();
        }
        // Attendo counted today, as it happens.
        let today = clock.frame.sample.as_ref().map(|s| s.date);
        let is = today.map(|d| paint::today_counted(&clock.frame, d));
        if is.is_some() && is != counted {
            if is == Some(true) && counted == Some(false) && settled {
                say(Kind::Goal, "Today is counted", String::new());
            }
            counted = is;
        }
        // The music paused for a call, or is back: in the cover's colours.
        if let Some((at, on)) = call.filter(|(at, _)| call_said != Some(*at)) {
            call_said = Some(at);
            let (title, detail) = if on {
                ("Music paused", "for your call")
            } else {
                ("Music is back", "")
            };
            let mut m = Moment::new(Kind::Call { on }, title, detail.into(), now);
            m.tones = last_playing.as_ref().map(|p| p.tones);
            moments.say(m, now);
        }
        // The same for what else it did to the music by itself: one player
        // paused for another, or back after it.
        if let Some((at, words)) = media.said().filter(|(at, _)| did_said != Some(*at)) {
            did_said = Some(at);
            if call.is_none_or(|(c, _)| c != at) {
                let kind = Kind::Call { on: false };
                let mut m = Moment::new(kind, &words, String::new(), now);
                m.tones = last_playing.as_ref().map(|p| p.tones);
                moments.say(m, now);
            }
        }
        // Eyes on the pill: the pointer resting on the time brings its words,
        // with nothing else open or said there.
        let slides = on_bar
            && whole
            && closed
            && !dim
            && clock.warning.is_none()
            // Open, it stays through a song's change. A press on the time
            // before that is a click on it.
            && (eyes.open()
                || drag.is_none() && !moments.showing() && bloom.names().is_none());
        let on = over_x.zip(zones);
        let at = on.and_then(|(x, z)| z.at(x));
        let on_time = on.is_some_and(|(x, z)| z.on_time(x));
        let on_pill = at.is_some_and(|z| !z.is_music());
        eyes.set_motion(motion);
        eyes.point(match at {
            Some(paint::Zone::Eyes(part)) => Some(part),
            _ => None,
        });
        dirty |= eyes.tick(clock.frame.eyes, (on_time, on_pill), slides, now);
        // It really showed itself: no need to say it again.
        if std::mem::take(&mut shows) && eyes.open() {
            send(Output::Eyes(EyesCmd::Known));
        }
        if on_time {
            moments.followed(now);
        }
        if let Some(cmd) = eyes.told(now) {
            send(Output::Eyes(cmd));
        }
        let pressing = matches!(clock.frame.live, Some(Live::Alert(_) | Live::Break(_)));
        // What just happened waits while the pill is a slider.
        let free = closed && !dim && whole && clock.warning.is_none() && !eyes.open();
        let free = free && !pressing && clock.frame.ask.is_none();
        let taught = moments.teaches();
        dirty |= moments.tick(free, now);
        // It said how to get to the slider: now it shows it.
        if taught && free && !moments.teaches() {
            eyes.show(now);
            shows = true;
            dirty = true;
        }
        // A file on its way lights as much of it as is done.
        way.set_motion(motion);
        let file = match clock.frame.live {
            Some(Live::Transfer { id, sent, percent }) => {
                Some((id, sent, f32::from(percent) / 100.))
            }
            _ => None,
        };
        dirty |= way.tick(file, now);
        let out = there
            && closed
            && !moments.showing()
            && arrows_fit
            && !dim
            && whole
            && clock.warning.is_none();
        dirty |= bloom.allow(out, now);
        dirty |= bloom.tick(now);
        island.set_bubble(playing.is_some(), now);
        let now_players = media.players();
        if !Arc::ptr_eq(&now_players, &players) {
            players = now_players;
            dirty = true;
        }
        // Nothing left to play, or the timer stopped: back to the calendar.
        if playing.is_none() && open_card == Some(Mode::Media)
            || clock.frame.focus.is_none() && open_card == Some(Mode::Focus)
        {
            open_card = Some(Mode::Card);
        }
        // What's slid off the list goes from it. The list glides to where
        // it's scrolled.
        moves.settle(tray, now);
        let pass = now
            .saturating_duration_since(last_pass)
            .as_secs_f32()
            .min(0.1);
        last_pass = now;
        let scrolling = (scroll_to - scroll).abs() > 0.5;
        if scrolling && motion {
            scroll += (scroll_to - scroll) * (1. - (-pass * 16.).exp());
        } else {
            scroll = scroll_to;
        }
        if let Some(p) = &playing {
            last_playing = Some(p.clone());
        } else if island.bubble(now, motion) <= 0. && !island.grown(now, motion) {
            last_playing = None;
        }
        // The app hears whether the island is on screen: while it isn't,
        // Sauron's own windows stand in for it.
        let on_screen = whole;
        if shown_told != Some(on_screen) && send(Output::Shown(on_screen)) {
            shown_told = Some(on_screen);
        }
        // What the island asks, until it's answered. In the overview it
        // waits: it couldn't be answered, and would cover GNOME's search.
        laid.still(clock.frame.ask.as_ref(), now);
        if answered.is_some_and(|id| clock.frame.ask.as_ref().is_none_or(|a| a.id != id)) {
            answered = None;
        }
        let ask = clock
            .frame
            .ask
            .clone()
            .filter(|a| Some(a.id) != answered && whole && !in_overview && !dim)
            // Nothing comes over the pill while it's slid.
            .filter(|_| !eyes.held());
        let new_ask = match (&ask, &last_ask) {
            (Some(a), Some(b)) => a.id != b.id,
            (a, _) => a.is_some(),
        };
        if let Some(a) = ask.as_ref().filter(|_| island.mode == Mode::Ask) {
            // It's on show: its light opens from its icon, once.
            if ask_lit != Some(a.id) {
                ask_lit = Some(a.id);
                sparks.ask = a.kind.light().map(|tones| Spark::opens(tones, now));
            }
        }
        if ask.is_some() {
            last_ask.clone_from(&ask);
        }
        // Its buttons light up under the pointer.
        // Its countdown runs only while it can be seen and isn't pointed at.
        let (hover, unheld) = if island.mode == Mode::Ask && grown.visible {
            let p = d.pointer()?.0;
            let (ex, ey) = on_grown(&grown, grown_top, p);
            let over = over_any(p, &[grown_rect, grown_goal], 0);
            (
                ask.as_ref()
                    .and_then(|a| paint::ask_hit(fonts, capsule_shape, a, ex, ey)),
                ask.as_ref().filter(|_| !over).map(|a| a.id),
            )
        } else {
            (None, None)
        };
        if unheld != unheld_told && send(Output::Unheld(unheld)) {
            unheld_told = unheld;
        }
        if hover != ask_hover {
            ask_hover = hover;
            dirty = true;
        }
        // GNOME's banners are hidden only while the island stands in for
        // them.
        let shows_notes = prefs.notifications;
        notices.listen(shows_notes);
        // New notifications: a banner when the island can show one, else
        // only the count: only while GNOME's own were already hidden when
        // they came, never both. The pointer over a banner keeps it. They
        // wait their turn while the island asks something.
        // In the overview they're GNOME's own, which can be clicked there.
        let quiet = notify::banners_pass(
            banners,
            notices.stands_in() && whole && shows_notes && !dim,
            tray,
            now,
            (whole, open_card.is_some()),
        );
        // Do not disturb switched in Settings reaches the island; switched
        // on the island (or in GNOME), it's told to Settings.
        if dnd_pref != Some(prefs.dnd) {
            if dnd_pref.is_some() {
                tray.set_dnd(prefs.dnd);
            }
            dnd_pref = Some(prefs.dnd);
        }
        if tray.dnd != prefs.dnd && dnd_told != Some(tray.dnd) {
            dnd_told = Some(tray.dnd);
            send(Output::Change(Change::Dnd(tray.dnd)));
        } else if tray.dnd == prefs.dnd {
            dnd_told = None;
        }
        // With notifications off, the island leaves them to GNOME.
        if !shows_notes && !tray.list.is_empty() {
            tray.clear();
        }
        for heard in notices.take() {
            if !shows_notes {
                continue;
            }
            // Come while the list is open: it drops in, lit.
            // What the pill says itself needs no banner over it.
            let told = match &heard {
                notify::Heard::New(n) => n.moment.filter(|id| moments.tells(*id)),
                _ => None,
            };
            if let Some(id) = told.filter(|_| !quiet) {
                tray.hold(id);
            }
            let new = notify::take_in(heard, tray, banners, now, quiet || told.is_some());
            if let Some(key) = new.filter(|_| motion && open_card == Some(Mode::Card)) {
                if tray.find(key).is_some() {
                    moves.coming.push((key, now));
                    moves.coming.truncate(notify::KEEP);
                }
            }
        }
        // What the pill never got to say has its banner after all.
        for id in moments.missed() {
            if !quiet {
                tray.raise(id, now);
            }
        }
        // The pointer coming onto a banner opens it; it stays open while the
        // banner lasts.
        let pointer = if island.mode.is_banner() && grown.visible {
            Some(d.pointer()?.0)
        } else {
            None
        };
        // As with a card: where the banner is going counts, and it springing
        // away from a still pointer doesn't let go of it.
        let held = match pointer {
            Some(p) => banner_hold.holds(p, over_any(p, &[grown_rect, grown_goal], 0), now),
            None => {
                banner_hold.reset();
                false
            }
        };
        if held && !over_banner && island.mode == Mode::Notice {
            expanded.clone_from(&last_banner);
            app_win = last_banner.clone().map(|n| (n.clone(), app_window(&d, &n)));
            dirty = true;
        }
        over_banner = held;
        let hover = match (pointer, &last_banner) {
            (Some(p), Some(n)) if held && island.mode == Mode::NoticeFull => {
                let can_open = app_win
                    .as_ref()
                    .is_some_and(|(b, w)| Arc::ptr_eq(b, n) && w.is_some());
                let (ex, ey) = on_grown(&grown, grown_top, p);
                paint::banner_hit(fonts, capsule_shape, n, can_open, ex, ey)
                    .filter(|h| *h != paint::BannerHit::Banner)
            }
            _ => None,
        };
        if hover != banner_hover {
            banner_hover = hover;
            dirty = true;
        }
        let banner = tray.banner_now(
            now,
            quiet && !dim,
            ask.is_some() || dim || eyes.held(),
            held,
        );
        // Its app updated the opened one: it stays open under the pointer.
        // Any other starts closed, also the next about the same thing.
        match (&banner, &expanded) {
            (Some(b), Some(e)) if Arc::ptr_eq(b, e) => {}
            (Some(b), Some(e)) if b.updates(e) => {
                app_win = app_win.take().map(|(_, w)| (b.clone(), w));
                expanded = Some(b.clone());
            }
            (Some(_), _) => expanded = None,
            // A question only holds it back.
            (None, _) if tray.until().is_none() => expanded = None,
            (None, _) => {}
        }
        let new_banner = match (&banner, &last_banner) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (a, _) => a.is_some(),
        };
        if banner.is_some() {
            last_banner.clone_from(&banner);
        }
        // The light it comes with; as it folds away it goes too.
        let shows = banner.is_some() && island.mode.is_banner();
        let banner_light = tray.light(now, shows).filter(|_| motion);
        // The list on screen sees everything on it.
        if island.mode == Mode::Card {
            tray.mark_seen();
        }
        // The Status zone's sign: the camera's or the screen's while in
        // use, the moon in Do not disturb, a bell while some wait unseen
        // once the banners are done. The Now zone while something plays.
        let marks = paint::Marks {
            dot: tray.unseen > 0 && banner.is_none(),
            moon: tray.dnd,
            count: tray.list.len(),
            media: playing.is_some(),
            level: ctl.pill_level(playing.as_deref(), now),
            bell: prefs.notifications,
            camera: clock.frame.privacy.camera.is_some(),
            screen: clock.frame.privacy.screen.is_some(),
            hushed: playing
                .as_ref()
                .is_some_and(|p| !p.playing && p.held.is_some() && call.is_some_and(|(_, on)| on)),
            says: moments.sign(),
        };
        // The Focus card's light: it opens as the card does, as the timer
        // goes on, gets more time or turns to a break; and is drawn in as
        // it pauses.
        let timer = clock
            .frame
            .focus
            .as_ref()
            .filter(|_| island.mode == Mode::Focus);
        let timer = timer.map(|f| (f.running, f.rest, f.length_secs));
        if timer != timer_lit {
            if let Some((running, rest, _)) = timer {
                let tones = if rest { COOL } else { WARM };
                sparks.focus = match (running, timer_lit) {
                    (true, _) => Some(Spark::opens(tones, now)),
                    (false, Some((true, ..))) => Some(Spark::gathers(tones, now)),
                    // Opened while it's paused: calm.
                    (false, _) => None,
                };
            }
            timer_lit = timer;
        }
        island.set_sign(marks.mark(), now);
        island.set_level(marks.level, now);
        // Under the pointer the island says the other hours: not under a card
        // or a drag.
        // Nor on the time, where Eyes' words come instead.
        let on = matches!(zone_hover, Some(paint::Zone::Day | paint::Zone::Status))
            && !on_time
            && !eyes.open();
        let busy = open_card.is_some()
            || island.mode != Mode::Compact
            || drag.as_ref().is_some_and(|g| g.moved);
        island.ask_peek(on && !busy && !dim && !bare, now);
        dirty |= island.tick_peek(now);
        sparks.tick(motion, now);
        if tray.version != tray_version {
            tray_version = tray.version;
            dirty = true;
        }
        let animate = clock.animate()
            || notice.as_ref().is_some_and(paint::Notice::is_going)
            || island.moving(now, motion)
            || moves.moving()
            || island.mode == Mode::Card && turning.moving(now)
            || scrolling
            || banner_light.is_some() && island.mode.is_banner()
            || sparks.on(island.mode)
            // Under any other card nothing shows of it.
            || island.mode == Mode::Media && bloom.card_moving(now)
            || eyes.moving(now)
            || !island.grown(now, motion) && (bloom.moving(now) || moments.moving());
        // The music bars dance while something plays, and an alert's
        // capsule throbs.
        let dancing = playing.as_ref().is_some_and(|p| p.playing);
        let throbs = matches!(clock.frame.live, Some(Live::Alert(_)));
        let waves = motion && data.is_some() && clock.warning.is_none() && (dancing || throbs);
        let wave = waves && now >= next_wave;
        if wave {
            next_wave = now + Duration::from_millis(50);
        }
        // An open card's glass follows what changes behind it, at most 5
        // times a second, and is looked at once a second; not while it
        // springs (reading it takes a few milliseconds).
        let card_open = grown.visible && island.mode.is_card();
        // A new wallpaper came in: the glass that shows it is read again at
        // once, below, even while a card springs open (else it would show
        // black until it settled).
        let wallpaper_now = wallpaper.version();
        if wallpaper_now != wallpaper_seen {
            wallpaper_seen = wallpaper_now;
            refrost = grown.visible;
        }
        let glass_read = (card_open && !island.moving(now, motion))
            .then(|| glass_pace.due(now))
            .flatten();
        // The media card's bars dance while something plays; paused, they
        // rest and nothing on it moves.
        let dances = card_open
            && motion
            && island.mode == Mode::Media
            && (playing.as_ref().is_some_and(|p| p.playing) || players.iter().any(|p| p.playing));
        let dance = dances && now >= next_flow;
        if dance {
            next_flow = now + Duration::from_millis(50);
        }
        // An ask's ring counts down, 10 times a second. A banner has
        // no ring: once it's in, nothing on it moves until it goes (its
        // running out redraws it), so it isn't drawn again meanwhile.
        let counting = island.mode == Mode::Ask && ask.as_ref().is_some_and(|a| a.until.is_some());
        let ticking = grown.visible && counting && now >= next_ring;
        if ticking {
            next_ring = now + RING;
        }
        let flow = glass_read.is_some() || dance || ticking;
        // What moves on its own on the open card, so it's drawn again with
        // each second's look at the glass even when the glass is the same:
        // the calendar's bars grow with the time logged; a running Focus
        // timer, or the music bars on its tabs; what's playing.
        let playing_now = playing.as_ref().is_some_and(|p| p.playing);
        let live = match island.mode {
            Mode::Card => true,
            Mode::Focus => {
                clock.frame.focus.as_ref().is_some_and(|f| f.running) || motion && playing_now
            }
            Mode::Media => playing_now,
            _ => false,
        };
        // It couldn't dock: tried again once the bar is free, but never from
        // under an open card or a drag.
        let held = grown.visible || open_card.is_some() || drag.is_some();
        if pill.visible && !held && clock.frame.prefs.docked && dock.try_again(now, || d.over_bar())
        {
            clock.can_dock = true;
            dirty = true;
        }
        gnome_clock.update(now);
        let counting = data.is_some();
        if bare && (grown.visible || island.mode != Mode::Compact) {
            // What was open is gone with the hours it showed.
            grown.hide(&d)?;
            grown_frost = None;
            if let Some(b) = behind.as_mut() {
                b.stop(&d.c);
            }
            island.set_mode(Mode::Compact, grown_shape, now);
            island.settle();
        }
        let drawn =
            data.or_else(|| bare.then(|| (Sample::blank(wall.date_naive()), Totals::default())));
        if let Some((sample, t)) = drawn {
            let value = if prefs.seconds {
                t.active
            } else {
                t.active / 60
            };
            // `can_dock` says there's a bar: `place` never floats it then.
            let docked = clock.docked();
            let (x, y, ph) = d.place(pos, docked);
            // On the bar, or with the dark theme, its glass is dark.
            let frosting = if docked || !clock.frame.light {
                Frosting::DARK
            } else {
                Frosting::SOFT
            };
            // The pill's glass, read again when it's due; under a card it
            // rests until the card folds.
            if grown.visible && island.mode != Mode::Compact {
                pill_glass.rest(&d);
            } else {
                let place = Place {
                    x,
                    y,
                    h: ph,
                    docked,
                };
                let moving = island.moving(now, motion);
                dirty |= pill_glass.keep_up(&d, &[pill.id, grown.id], place, moving, now);
            }
            // Docked, the island sits over the desktop's own clock: it
            // shows it, as GNOME would.
            let bar_clock = docked.then(|| gnome_clock.format(wall));
            // The Now zone's countdowns tick on their own.
            let now_says = paint::now_text(&clock.frame, now);
            let changed = last_value != Some((value, t.week.total_secs / 60, t.percent))
                || bar_clock != last_clock
                || now_says != last_now;
            // Where the grown island's window goes: over the capsule's
            // middle, kept on the monitor; growing up when the pill is low.
            let spot = spot((x, y, PILL_W, ph), (d.w, d.h));
            let (gx, gy) = (spot.x, spot.y);
            // The open card's glass read again: the card is drawn again when
            // it changed, or for the card's live parts at the second's look.
            let glass_new = match glass_read {
                Some(why) => {
                    let skip = [pill.id, grown.id];
                    let read = glass(&mut behind, &d, &skip, (gx, gy, grown_w, grown_h), frosting);
                    let new = read.is_some() && read != grown_frost;
                    if new {
                        grown_frost = read;
                    }
                    let redraw = new || why == GlassRead::Poll && live;
                    glass_pace.read(now, why, redraw);
                    redraw
                }
                None => false,
            };
            // A card, banner or ask shown before the wallpaper was in: its
            // glass is read again, once. For an open card this counts as
            // its next look.
            if std::mem::take(&mut refrost) && grown.visible && glass_read.is_none() {
                let skip = [pill.id, grown.id];
                let read = glass(&mut behind, &d, &skip, (gx, gy, grown_w, grown_h), frosting);
                let new = read.is_some() && read != grown_frost;
                if new {
                    grown_frost = read;
                    dirty = true;
                }
                if card_open {
                    glass_pace.read(now, GlassRead::Follow, new);
                }
            }
            // The calendar card shows the time logged in minutes (its bars
            // move on with the second's look): the pill's seconds, the
            // desktop's clock and the Now zone don't redraw it. The other
            // cards, banners and asks are drawn again for any of them.
            let card_says = (t.active / 60, t.week.total_secs / 60, t.percent);
            let shown_changed = if island.mode == Mode::Card {
                card_said != Some(card_says)
            } else {
                changed
            };
            // The grown island is bigger: draw it only when it changes, not
            // for every step of the music's bars.
            let grown_due = dirty
                || clock.animate()
                || was_animating
                || shown_changed
                || island.moving(now, motion)
                || turning.moving(now)
                || glass_new
                || dance
                || banner_light.is_some()
                || sparks.on(island.mode)
                || ticking;
            if dirty || animate || was_animating || wave || flow || changed || shown_changed {
                last_value = Some((value, t.week.total_secs / 60, t.percent));
                last_clock.clone_from(&bar_clock);
                last_now = now_says;
                // Docked, it may be as tall as a floating one.
                let resized = ph != pill.h || docked != dock.window_docked;
                if resized {
                    dock.window_docked = docked;
                    pill.free(&d)?;
                    pill = Surface::new(&d, "Sauron desktop clock", PILL_W, ph, true)?;
                }
                clock.eyes = eyes.lit(now);
                // A song just come has the room its name needs.
                let names = bloom.names().filter(|_| marks.media && !eyes.open());
                let look = paint::look(
                    &clock,
                    fonts,
                    &t,
                    &mut island,
                    docked,
                    bar_clock,
                    marks,
                    moments.words().or(names),
                    now,
                );
                arrows_fit = look.arrows_fit();
                let shine = bloom.shine(now);
                let moment = moments.shine(now);
                let lights = paint::Lights {
                    moment: moment.as_ref(),
                    going: way.going(now),
                };
                // The capsule's shape first; it's drawn once the island knows
                // what it's growing into.
                let (shape_img, capsule, _) = paint::pill(
                    &clock,
                    fonts,
                    &look,
                    ph,
                    &mut island,
                    None,
                    &shine,
                    lights,
                    false,
                    None,
                    None,
                    now,
                );
                // Beside the music it isn't in the middle; the cards still
                // are.
                let drawn = Shape {
                    x: capsule.x + spot.shift,
                    ..capsule
                };
                capsule_shape = Shape {
                    x: spot.shift,
                    ..capsule
                };
                // The island grows into an alert when one is due, and folds
                // back after.
                // Only a real drag folds it: a press that may still be a
                // click leaves an open card as it is.
                let dragging = drag.as_ref().is_some_and(|g| g.moved);
                let target = if dragging || away {
                    Mode::Compact
                } else if let Some(a) = look.alert {
                    Mode::Alert(a)
                } else if let Some(o) = open_card {
                    o
                } else if ask.is_some() {
                    Mode::Ask
                } else if let Some(b) = &banner {
                    let opened = expanded.as_ref().is_some_and(|e| Arc::ptr_eq(e, b));
                    if opened {
                        Mode::NoticeFull
                    } else {
                        Mode::Notice
                    }
                } else {
                    Mode::Compact
                };
                if target != island.mode {
                    if target == Mode::Card {
                        // The hours on it are brought up to date, if old.
                        if clock.frame.attendo.linked {
                            send(Output::TodayOpened);
                        }
                        // The calendar opens on today; the notifications
                        // beside it are all seen, from the top.
                        let today = wall.date_naive();
                        cal = paint::Calendar::today(today).learn(&clock.frame);
                        turning = Turning::new(cal, today, now);
                        tray.seen();
                        scroll = 0.;
                        scroll_to = 0.;
                        moves.unfolding.clear();
                    }
                    let from = if grown.visible { grown_shape } else { drawn };
                    if !grown.visible {
                        // The screen behind it, frosted.
                        let skip = [pill.id, grown.id];
                        grown_frost =
                            glass(&mut behind, &d, &skip, (gx, gy, grown_w, grown_h), frosting);
                        glass_pace.read(now, GlassRead::Poll, true);
                    }
                    island.set_mode(target, from, now);
                } else if (target.is_banner() && new_banner || target == Mode::Ask && new_ask)
                    && grown.visible
                {
                    // The next banner (or ask) takes this one's place.
                    island.renew(grown_shape, now);
                }
                // While the island is grown, the grown window draws it: the
                // capsule underneath stays empty, so it never shows through
                // or peeks out at the edges as the shape springs.
                let grown_now = island.grown(now, motion);
                let shown_media = playing
                    .clone()
                    .or_else(|| last_playing.clone())
                    .filter(|_| playing.is_some() || island.bubble(now, motion) > 0.);
                let hover = zone_hover.filter(|_| !grown_now && !dim);
                // Under the grown island the capsule is the empty picture
                // the first call drew: it isn't drawn again, and the same
                // empty frame sends nothing.
                let (img, at_zones) = if grown_now {
                    (shape_img, None)
                } else {
                    let (img, _, at_zones) = paint::pill(
                        &clock,
                        fonts,
                        &look,
                        ph,
                        &mut island,
                        shown_media.as_deref(),
                        &shine,
                        lights,
                        true,
                        hover,
                        pill_glass.frost(),
                        now,
                    );
                    (img, at_zones)
                };
                // As it grows, the capsule is emptied only once the island
                // is up over it: the bar's clock never shows between.
                let late = grown_now && !grown.visible && pill.visible && !resized;
                let emptied = if late {
                    Some(img)
                } else {
                    pill.show(&d, x, y, img)?;
                    None
                };
                if resized && docked {
                    if let Err(e) = pill.attach_dock_input(&d) {
                        // Preserve the preference, but never leave an unclickable timer.
                        clock.can_dock = false;
                        dock.failed(e.to_string(), d.over_bar(), now);
                        dirty = true;
                        continue;
                    }
                    dock.attached();
                }
                if let Some(at) = dock.placed(docked) {
                    placed(at);
                }
                // Clicks land only on the capsule, as wide as it is now. Over
                // the desktop's clock too: the island is Sauron's.
                let mut iw = capsule.w.round() as i32;
                let mut left = (PILL_W as f32 / 2. + capsule.x - capsule.w / 2.).round() as i32;
                // Each zone takes its own clicks.
                zones = at_zones.filter(|_| !grown_now);
                if let Some(z) = zones {
                    // The capsule beside it too, and the gap between them.
                    let (from, to) = z.extent();
                    (left, iw) = (from, to - from);
                }
                let shapes = vec![(left, 0, iw, ph, ph / 2)];
                pill_zones = zones.map(paint::Zones::folded).or(pill_zones);
                // Pause came out under a pointer that hasn't moved.
                let out = zones.filter(|z| z.pause.is_some());
                if let (Some(z), Some(x)) = (out, bloom.resting()) {
                    zone_hover = z.at(x);
                    bloom.pointer(zone_hover, x, now);
                }
                if resized || input_at.as_ref() != Some(&shapes) {
                    pill.set_input(&d, &shapes)?;
                    input_at = Some(shapes);
                }
                // Docked, the bar's whole height above and below it counts.
                let right = left + iw;
                capsule_rect = if !docked {
                    (x + left, y, right - left, ph)
                } else {
                    (x + left, 0, right - left, d.top.max(y + ph))
                };

                if island.grown(now, motion) {
                    if grown_due || !grown.visible {
                        let groups = tray.groups();
                        let mv = moves.now(now);
                        let list =
                            list_of(tray, &groups, &mv, note_hover, scroll, &clock.frame.privacy);
                        let laid = paint::list_layout(fonts, &list);
                        tabs_media = shown_media.is_some();
                        let can_open = match (&app_win, &last_banner) {
                            (Some((b, w)), Some(n)) => Arc::ptr_eq(b, n) && w.is_some(),
                            _ => false,
                        };
                        let (img, (rx, ry, rw, rh, rr), goal, folding) = paint::grown(
                            &clock,
                            fonts,
                            &look,
                            &t,
                            &sample,
                            &island,
                            shown_media.as_deref(),
                            &paint::Notes {
                                banner: banner.as_deref().or(last_banner.as_deref()),
                                light: banner_light,
                                waiting: tray.waiting(),
                                can_open,
                                banner_hover,
                                list,
                                laid: &laid,
                            },
                            &paint::Cards {
                                tab_hover,
                                players: &players,
                                media_hover,
                                media: ctl.ui(shown_media.as_deref(), now),
                                focus_hover,
                                ask: ask.as_ref().or(last_ask.as_ref()),
                                ask_hover,
                                sparks: sparks.now(now),
                                shine: &shine,
                            },
                            &turning.now(cal, now),
                            grown_frost.as_ref(),
                            capsule_shape,
                            spot.grow,
                            pill_glass
                                .frost()
                                .map(|f| (f, ((x - gx) as f32, (y - gy) as f32))),
                            now,
                        );
                        // The pill's content as it's drawn on the way back.
                        if let Some(z) = folding {
                            pill_zones = Some(z.moved(gx - x));
                        }
                        let showing = !grown.visible;
                        grown.show(&d, gx, gy, img)?;
                        card_said = Some(card_says);
                        if showing && docked {
                            // Docked, it reaches over the bar: its clicks
                            // there come through a hit area of its own.
                            grown.keep_dock_input(&d)?;
                        }
                        grown_shape = Shape {
                            x: rx + rw / 2. - grown_w as f32 / 2.,
                            w: rw,
                            h: rh,
                            r: rr,
                        };
                        let input = (
                            rx.round() as i32,
                            ry.round() as i32,
                            rw.round() as i32,
                            rh.round() as i32,
                            rr.round() as i32,
                        );
                        grown_top = goal.1;
                        let goal = (
                            goal.0.round() as i32,
                            goal.1.round() as i32,
                            goal.2.round() as i32,
                            goal.3.round() as i32,
                        );
                        // While it springs, it also takes clicks where it's
                        // going, so none fall through to the window behind.
                        let mut inputs = vec![input];
                        if (input.0, input.1, input.2, input.3) != goal {
                            inputs.push((goal.0, goal.1, goal.2, goal.3, input.4));
                        }
                        if grown_input.as_ref() != Some(&inputs) {
                            grown.set_input(&d, &inputs)?;
                            grown_input = Some(inputs);
                        }
                        grown_rect = (gx + input.0, gy + input.1, input.2, input.3);
                        let goal = (gx + goal.0, gy + goal.1, goal.2, goal.3);
                        // A new tab, or the list growing: a change behind
                        // that was let be may lie under the card now.
                        if goal != grown_goal {
                            glass_pace.reshaped();
                        }
                        grown_goal = goal;
                    }
                } else if grown.visible {
                    grown.hide(&d)?;
                    grown_frost = None;
                    if let Some(b) = behind.as_mut() {
                        b.stop(&d.c);
                    }
                }
                if let Some(img) = emptied {
                    pill.show(&d, x, y, img)?;
                }
            }
        } else {
            pill.hide(&d)?;
            grown.hide(&d)?;
            pill_glass.rest(&d);
            grown_frost = None;
            if let Some(b) = behind.as_mut() {
                b.stop(&d.c);
            }
            island.set_mode(Mode::Compact, grown_shape, now);
            island.settle();
        }
        // Docked, the pill takes the top bar's clicks through its hit area
        // there: kept there once a second, whatever GNOME did since.
        if pill.visible && dock.look_due(now) {
            pill.keep_dock_input(&d)?;
            if grown.visible {
                grown.keep_dock_input(&d)?;
            }
        }
        if dirty || animate || was_animating {
            if let Some(start) = clock.warning {
                let elapsed = now.duration_since(start);
                for (i, s) in edges.iter_mut().enumerate() {
                    draw_edge(&d, s, i, elapsed.as_secs_f32(), clock.frame.prefs.motion)?
                }
                if notice.as_ref().is_none_or(paint::Notice::is_going) {
                    notice = Some(paint::Notice::new(start, clock.remaining));
                    notice_look = now;
                }
            } else {
                for s in &mut edges {
                    s.hide(&d)?
                }
                if let Some(n) = notice.as_mut().filter(|n| !n.is_going()) {
                    // Someone moved, or the time is up.
                    let moved = d.idle().is_some_and(|ms| ms < 3000);
                    n.go(counting && moved, now);
                }
            }
            if clock.warning.is_none()
                && notice
                    .as_ref()
                    .is_some_and(|n| !clock.frame.prefs.motion || n.gone(now))
            {
                notice = None;
                notice_frost = None;
                reminder_card.hide(&d)?;
                if let Some(b) = notice_behind.as_mut() {
                    b.stop(&d.c);
                }
            }
            if let Some(n) = &mut notice {
                if clock.warning.is_some() {
                    n.counts(clock.remaining, clock.testing, now);
                }
                n.tick(now);
                let at = ((d.w - REMINDER.0) / 2, d.h - REMINDER_LIFT);
                if now >= notice_look {
                    notice_look = now + REMINDER_LOOK;
                    let mut skip = vec![pill.id, grown.id, reminder_card.id];
                    skip.extend(edges.iter().map(|s| s.id));
                    let area = (at.0, at.1, REMINDER.0, REMINDER.1);
                    let frosting = if clock.frame.light {
                        Frosting::SOFT
                    } else {
                        Frosting::DARK
                    };
                    notice_frost = glass(&mut notice_behind, &d, &skip, area, frosting);
                }
                let img = paint::notice(fonts, n, notice_frost.as_ref(), now, &clock);
                reminder_card.show(&d, at.0, at.1, img)?;
            }
            dirty = false;
            was_animating = animate;
        }
        // Over the overview, as the island's own windows have it, and until
        // it's lit again after.
        let dimmed = island.dimmed(now, clock.frame.prefs.motion);
        if pill.visible && (in_overview || dimmed > 0. && !overview.locked()) {
            if above.is_none() && !above_failed {
                above = Above::new(&d, now).ok();
                above_failed = above.is_none();
            }
            if let Some(a) = &mut above {
                a.show(&d, [&pill, &grown], dimmed, now)?;
            }
        } else {
            above_failed = false;
            if let Some(a) = above.take() {
                a.close(&d)?;
            }
        }
        d.c.flush()?;
        let wait = if animate {
            16i32
                .saturating_sub(now.elapsed().as_millis() as i32)
                .max(1)
        } else {
            let mut soonest = next_tick.min(next_idle);
            if on_bar && stay == Stay::Locked {
                soonest = soonest.min(lock.next);
            }
            // A banner runs out; one that can't show now waits as it is.
            if let Some(until) = tray.until().filter(|_| !quiet || dim) {
                soonest = soonest.min(until);
            }
            // Nothing moves under a fullscreen window (`data` is none).
            if waves {
                soonest = soonest.min(next_wave);
            }
            if let Some(at) = eyes.next() {
                soonest = soonest.min(at);
            }
            if let Some(at) = island.next_peek() {
                soonest = soonest.min(at);
            }
            if let Some(a) = &above {
                soonest = soonest.min(a.next(now));
            }
            // The music's arrows come or go, a song's name goes.
            if let Some(at) = bloom.next() {
                soonest = soonest.min(at);
            }
            // A moment's words go, or one waited too long.
            if let Some(at) = moments.next() {
                soonest = soonest.min(at);
            }
            if let Some(at) = way.next() {
                soonest = soonest.min(at);
            }
            // A volume waits its turn, a drag's next frame.
            if let Some(at) = ctl.next() {
                soonest = soonest.min(at);
            }
            if let Some(at) = pill_glass.next(now) {
                soonest = soonest.min(at);
            }
            if grown.visible && island.mode.is_card() {
                // Changed glass comes at most every 200 ms; otherwise it's
                // read once a second. The media card's bars dance.
                soonest = soonest.min(glass_pace.next());
                if dances {
                    soonest = soonest.min(next_flow);
                }
            }
            let wait = soonest
                .saturating_duration_since(Instant::now())
                .as_millis() as i32
                + 1;
            // Look at the pointer often enough to see a quick click, and
            // at a closed app being started.
            if open_card.is_some() || island.mode.is_banner() || starting.is_some() {
                wait.min(25)
            } else {
                wait
            }
        };
        // Uploading a frame can move input from the socket into x11rb's queue.
        // Check the queue first so a click never has to wait for the next tick.
        queued_event = d.c.poll_for_event()?;
        if queued_event.is_none() {
            d.wait(wake, overview.fd(), wait);
        }
    }
}

/// The lights on the cards, each since it was lit.
#[derive(Default)]
struct Sparks {
    ask: Option<Spark>,
    focus: Option<Spark>,
    dnd: Option<Spark>,
}

impl Sparks {
    /// Those over go; without motion there are none.
    fn tick(&mut self, motion: bool, now: Instant) {
        for s in [&mut self.ask, &mut self.focus, &mut self.dnd] {
            s.take_if(|s| !motion || s.lit(now).is_none());
        }
    }

    /// Whether one is on this card.
    fn on(&self, mode: Mode) -> bool {
        match mode {
            Mode::Ask => self.ask.is_some(),
            Mode::Focus => self.focus.is_some(),
            Mode::Card => self.dnd.is_some(),
            _ => false,
        }
    }

    /// How they look now.
    fn now(&self, now: Instant) -> paint::Sparks {
        let lit = |s: Option<Spark>| -> Option<Lit> { s?.lit(now) };
        paint::Sparks {
            ask: lit(self.ask),
            focus: lit(self.focus),
            dnd: lit(self.dnd),
        }
    }
}

/// Where `p` (from the monitor's corner) is on the grown island: from the
/// grown window's left, and down from `top`, where the grown shape's top
/// is in the window once there. Every hit is measured from there.
fn on_grown(grown: &Surface, top: f32, p: (i32, i32)) -> (f32, f32) {
    let (x, y) = grown.local(p);
    (x, y - top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_as_a_button_joins_the_others_answers_nothing() {
        let ask = |id, buttons: &[&str]| Ask {
            id,
            kind: crate::app::desktop_clock::model::AskKind::Alert,
            title: "Someone signed in remotely".into(),
            body: String::new(),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            meta: String::new(),
            until: None,
        };
        let one = ask(1, &["OK", "See activity"]);
        let more = ask(1, &["OK", "See activity", "Dismiss all"]);
        let start = Instant::now();
        let mut laid = Laid::default();
        assert!(laid.still(Some(&one), start));
        assert!(!laid.still(Some(&more), start));
        assert!(laid.still(Some(&more), start + crate::popup::TURNS));
        // So does another ask in its place; the first of all, at once.
        assert!(!laid.still(Some(&ask(2, &["OK"])), start));
        assert!(laid.still(Some(&ask(2, &["OK"])), start + crate::popup::TURNS));
        laid.still(None, start);
        assert!(laid.still(Some(&ask(3, &["OK"])), start));
    }

    /// The real loop on a pretend X server: a banner opened under the
    /// pointer, updated by its app.
    #[test]
    #[ignore = "runs the real island on a pretend display, alone"]
    fn on_a_pretend_display_an_opened_banner_stays_open_as_its_app_updates_it() {
        use super::super::fake::FakeX;
        use std::os::unix::net::UnixStream;
        let x = FakeX::start();
        let mut frame =
            crate::app::desktop_clock::on_a_pretend_display::frame("island-frame-banner");
        frame.prefs.notifications = true;
        let (_tx, mut updates) = watch::channel(frame);
        let (mut reader, writer) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let (mut notices, heard) = Notices::pretend();
        let thread = std::thread::spawn(move || {
            let now = Instant::now();
            let mut tray = Tray::default();
            let mut banners = GnomeBanners::pretend(&mut tray, now);
            let mut moments = (Moments::new(now), Way::default());
            let wallpaper = Wallpaper::default();
            let overview = sauron::overview::Overview::start().unwrap();
            let media = Media::start();
            let served = serve(
                Desktop::open().unwrap(),
                &mut reader,
                (&mut updates, &mut moments),
                &mut paint::Fonts::new(),
                (
                    &media,
                    &wallpaper,
                    &crate::app::desktop_clock::Beat::new(),
                    &Changed::deaf(),
                    &[Changed::deaf(), Changed::deaf()],
                    &overview,
                ),
                (&mut notices, &mut tray, &mut banners),
                &mut |_| true,
            );
            served.map(|_| ()).map_err(|e| e.to_string())
        });
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        let until = |yes: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !yes() && start.elapsed() < Duration::from_secs(8) {
                wait(10);
            }
        };
        let tall = || {
            let w = x.world();
            let id = w.named("Sauron Log time island").unwrap().0;
            w.tall.get(&id).copied().unwrap_or(0)
        };
        until(&|| x.world().named("Sauron Log time island").is_some());
        wait(1000);
        let first = Notice::example("Zen", "report.pdf", "10%");
        let mut key = first.key();
        heard
            .lock()
            .unwrap()
            .push_back(notify::Heard::New(Box::new(first)));
        until(&|| tall() <= 40);
        let peek = tall();
        // The pointer rests on it: it opens.
        let at = x.world().named("Sauron Log time island").unwrap().1;
        x.world().pointer = (at.0 + GROWN_W / 2, at.1 + 16);
        until(&|| tall() >= 100);
        wait(400);
        let opened = tall();
        // Its app updates it, twice.
        let mut after = Vec::new();
        for says in ["40%", "80%"] {
            let next = Notice::example("Zen", "report.pdf", says).updating(key);
            key = next.key();
            heard
                .lock()
                .unwrap()
                .push_back(notify::Heard::New(Box::new(next)));
            wait(900);
            after.push(tall());
        }
        // Left alone it runs out; the next word on the same thing only peeks.
        x.world().pointer = (5, 900);
        until(&|| {
            tall() <= 40 && {
                wait(1500);
                tall() < peek
            }
        });
        let next = Notice::example("Zen", "report.pdf", "done").updating(key);
        heard
            .lock()
            .unwrap()
            .push_back(notify::Heard::New(Box::new(next)));
        wait(900);
        let again = tall();
        drop(writer);
        thread.join().unwrap().unwrap();
        assert!(opened > peek + 40, "it opens under the pointer");
        assert_eq!(after, [opened, opened], "it folded under a resting pointer");
        assert!(
            again <= peek + 2,
            "it opened by itself: {again}, not {peek}"
        );
    }
}
