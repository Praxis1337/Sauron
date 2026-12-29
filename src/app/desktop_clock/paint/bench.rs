//! The grown island drawn through the states it goes through, by hand:
//! how long each frame takes, and a fingerprint of every picture, so a
//! change to the drawing can be checked to leave each one the same.
//!
//! cargo test --release --locked --bin sauron grown_frame_cost -- --ignored --nocapture
//! SHOTS=<dir> cargo test --release --locked --bin sauron grown_pictures -- --ignored --nocapture
use super::super::{
    behind::Frost,
    bloom::Shine,
    eyes::Lit,
    island::{Alert, Grow, Island, Mode, Shape, FOCUS, GROWN_H, GROWN_W, MEDIA},
    media::Playing,
    model::{Ask, AskKind, Clock, Eyes, FocusNow, Privacy, Sample, Totals, FLOAT_H, PILL_W},
    notify::{BannerLight, Notice, Tray},
    picture,
    turning::CalNow,
};
use super::{
    grown, list_layout, look, pill, CalHit, Calendar, Cards, Fonts, List, Marks, NoteHit, Notes,
};
use chrono::{Datelike, Local, TimeZone};
use sauron::logtime::{DayTimeline, Snapshot};
use std::{
    hash::{Hash, Hasher},
    time::{Duration, Instant, SystemTime},
};
use tiny_skia::Pixmap;

/// Everything the island is drawn from, made up and the same every run.
struct World {
    clock: Clock,
    fonts: Fonts,
    sample: Sample,
    t: Totals,
    look: super::look::Look,
    island: Island,
    tray: Tray,
    capsule: Shape,
    glass: Pixmap,
    /// The pill's own.
    frost: Option<Frost>,
    /// How many times the screen behind has changed.
    stirs: u8,
    playing: Playing,
    ask: Ask,
    t0: Instant,
    wall: SystemTime,
}

/// One frame's state on top of the world's.
#[derive(Clone, Default)]
struct Shot {
    /// Time since the world began.
    at: Duration,
    glass: bool,
    scroll: f32,
    hover: Option<NoteHit>,
    cal_hover: Option<CalHit>,
    cal: Option<Calendar>,
    going: Vec<(u64, f32)>,
    coming: Vec<(u64, f32)>,
    leaving: Vec<(String, f32)>,
    swipe: Option<(u64, f32)>,
    dnd: f32,
    media: bool,
    banner: Option<usize>,
    ask: bool,
    tab_hover: Option<Mode>,
    /// The screen behind changed since the last frame: a video playing,
    /// a terminal scrolling.
    stir: bool,
    /// The screen is dimmed: the pill is lit as a card grows out of it.
    dimmed: bool,
    /// Grown up from a pill low on the screen.
    up: bool,
    /// The lights on the cards.
    sparks: super::Sparks,
    /// Grown from elsewhere: a pill on a small display.
    grow: Option<Grow>,
}

/// A picture `side` across, a soft gradient: a sender's face.
fn face_png(side: u32, hue: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(side, side, |x, y| {
        image::Rgba([
            hue.wrapping_add((x * 3) as u8),
            (y * 255 / side) as u8,
            200u8.wrapping_sub((x + y) as u8),
            255,
        ])
    });
    let mut data = std::io::Cursor::new(Vec::new());
    img.write_to(&mut data, image::ImageFormat::Png).unwrap();
    data.into_inner()
}

/// The blurred screen behind, as `behind::frosted` hands it over: a third
/// of the grown window, opaque.
fn backdrop() -> Pixmap {
    let (w, h) = (246u32, 160u32);
    let mut p = Pixmap::new(w, h).unwrap();
    for (i, px) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32, (i as u32 / w) as f32);
        px[0] = (40. + 120. * (x / w as f32) + 20. * (y * 0.3).sin()) as u8;
        px[1] = (60. + 90. * (y / h as f32)) as u8;
        px[2] = (110. + 60. * ((x + y) * 0.05).cos()) as u8;
        px[3] = 255;
    }
    p
}

fn world() -> World {
    world_with(Fonts::new())
}

/// The same world, drawing with fonts already loaded (and what they keep).
fn world_with(mut fonts: Fonts) -> World {
    let t0 = Instant::now();
    let wall = Local.with_ymd_and_hms(2026, 12, 16, 15, 30, 0).unwrap();
    let mut snap = Snapshot {
        as_of: wall.timestamp(),
        current_session: "active".into(),
        today_weekday: wall.weekday().num_days_from_monday() as u8,
        today_secs: 13338,
        today_locked_secs: 1080,
        trailing_7_days: [
            (13338, true),
            (350 * 60, true),
            (276 * 60, true),
            (0, false),
            (0, false),
            (370 * 60, true),
            (312 * 60, true),
        ],
        ..Default::default()
    };
    for (ago, day) in snap.timelines.iter_mut().enumerate() {
        *day = DayTimeline {
            active_secs: ((ago * 7919) % 9 * 3600 + ago * 60) as u64,
            ..Default::default()
        };
    }
    let mut clock = Clock::new();
    clock.frame.prefs.notifications = true;
    clock.frame.prefs.motion = true;
    clock.frame.focus = Some(FocusNow {
        elapsed_ms: 600_000,
        length_secs: Some(25 * 60),
        running: false,
        rest: false,
        at: None,
        label: "Sprint".into(),
        task: Some("Write the report".into()),
    });
    let sample = Sample::new(&snap, snap.week_for(0), t0, wall.timestamp()).unwrap();
    let active: [u64; 31] = std::array::from_fn(|ago| ((ago * 4271) % 8 * 3700) as u64);
    let uncounted: [bool; 31] = std::array::from_fn(|ago| ago % 11 == 5);
    let sample = sample.with_days(active, uncounted);
    clock.frame.sample = Some(sample);
    let t = sample
        .project(t0, wall, clock.frame.weekly_goal_secs())
        .unwrap();
    let mut island = Island::new(t0);
    let look = look(
        &clock,
        &mut fonts,
        &t,
        &mut island,
        false,
        None,
        Marks::default(),
        None,
        t0,
    );
    let (_, capsule, _) = pill(
        &clock,
        &mut fonts,
        &look,
        FLOAT_H,
        &mut island,
        None,
        &Shine::still(&Playing::example(t0)),
        super::Lights::default(),
        false,
        None,
        None,
        t0,
    );
    // The cards are over the middle, wherever the pill is.
    let capsule = Shape { x: 0., ..capsule };
    let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(wall.timestamp() as u64);
    let mut tray = Tray::default();
    let says = [
        (
            "Discord",
            "Mouad",
            "are you coming to the meeting later?",
            true,
        ),
        (
            "Slack",
            "Design team",
            "New mockups for the island are up",
            false,
        ),
        ("Firefox", "Download finished", "report-final.pdf", false),
        ("Discord", "Sara", "sent a picture", true),
        (
            "Thunderbird",
            "Invoice December",
            "Your invoice is ready to view and pay before the end of the month, thank you",
            false,
        ),
        ("Signal", "Lina", "ok see you at 6", true),
        (
            "Calendar",
            "Standup in 5 minutes",
            "Room 2 · with the whole team",
            false,
        ),
        (
            "Telegram",
            "Omar",
            "check this out, it's the thing we talked about yesterday",
            true,
        ),
        ("Files", "Copy finished", "48 files copied to Backup", false),
        ("Terminal", "Build done", "cargo test passed", false),
    ];
    for (i, (app, title, body, face)) in says.into_iter().enumerate().rev() {
        let mut n = Notice::example(app, title, body);
        n.at = wall - Duration::from_secs(60 * (i as u64 * 7 + 1));
        if face {
            n.picture = picture::from_bytes(&face_png(80, (i as u8).wrapping_mul(40)));
        }
        tray.add(n, t0, true);
    }
    let mut playing = Playing::example(t0);
    let mut art = Pixmap::new(64, 64).unwrap();
    art.fill(tiny_skia::Color::from_rgba8(180, 90, 60, 255));
    playing.art = Some(art);
    let ask = Ask {
        id: 1,
        kind: AskKind::Break,
        title: "Time for an eye break".into(),
        body: "Look 6 metres away for 20 seconds.".into(),
        buttons: vec!["Start".into(), "Later".into()],
        meta: String::new(),
        until: None,
    };
    World {
        clock,
        fonts,
        sample,
        t,
        look,
        island,
        tray,
        capsule,
        glass: backdrop(),
        frost: None,
        stirs: 0,
        playing,
        ask,
        t0,
        wall,
    }
}

/// One frame of the grown window, as the worker asks for it; with the
/// shape it drew, for the next change to start from.
fn draw(w: &mut World, s: &Shot) -> (Pixmap, Shape) {
    let (img, shape, _) = draw_settled(w, s);
    (img, shape)
}

/// The same, with where the shape will be once settled (x, y, width,
/// height in the window), which the pointer's hits are measured from.
fn draw_settled(w: &mut World, s: &Shot) -> (Pixmap, Shape, (f32, f32, f32, f32)) {
    let mut cal = s.cal.unwrap_or(Calendar::today(w.sample.date));
    cal.hover = s.cal_hover;
    let cal = CalNow::still(cal.learn(&w.clock.frame), w.sample.date);
    draw_look(w, s, &cal)
}

/// The same, with the calendar as it looks part way to another month, day
/// or page.
fn draw_look(w: &mut World, s: &Shot, cal: &CalNow) -> (Pixmap, Shape, (f32, f32, f32, f32)) {
    let groups = w.tray.groups();
    let privacy = Privacy::default();
    let list = List {
        items: &w.tray.list,
        groups: &groups,
        open: &w.tray.open,
        unfold: &[],
        leaving: &s.leaving,
        going: &s.going,
        coming: &s.coming,
        full: &w.tray.full,
        swipe: s.swipe,
        scroll: s.scroll,
        dnd_line: s.dnd,
        hover: s.hover,
        wall: w.wall,
        privacy: &privacy,
    };
    let laid = list_layout(&mut w.fonts, &list);
    let banner = s.banner.map(|i| w.tray.list[i].clone());
    let notes = Notes {
        banner: banner.as_deref(),
        light: banner.as_deref().map(|n| BannerLight {
            tones: n.tones(),
            level: 0.8,
        }),
        waiting: 1,
        can_open: true,
        banner_hover: None,
        list,
        laid: &laid,
    };
    let cards = Cards {
        tab_hover: s.tab_hover,
        players: &[],
        media_hover: None,
        media: Default::default(),
        shine: &Shine::still(&w.playing),
        focus_hover: None,
        ask: s.ask.then_some(&w.ask),
        ask_hover: None,
        sparks: s.sparks,
    };
    w.look.eyes = if s.dimmed {
        Lit::still(Eyes {
            dim: true,
            level: 60,
            tint: Some((255, 179, 71)),
            next: None,
        })
    } else {
        Lit::default()
    };
    let over_grown = ((GROWN_W - PILL_W) as f32 / 2., 0.);
    let (img, (rx, _, rw, rh, rr), settled, _) = grown(
        &w.clock,
        &mut w.fonts,
        &w.look,
        &w.t,
        &w.sample,
        &w.island,
        s.media.then_some(&w.playing),
        &notes,
        &cards,
        cal,
        s.glass.then_some(&w.glass),
        w.capsule,
        s.grow.unwrap_or(if s.up { Grow::UP } else { Grow::DOWN }),
        w.frost.as_ref().map(|f| (f, over_grown)),
        w.t0 + s.at,
    );
    let shape = Shape {
        x: rx + rw / 2. - GROWN_W as f32 / 2.,
        w: rw,
        h: rh,
        r: rr,
    };
    (img, shape, settled)
}

/// A named run of frames: the island's changes and each frame's state.
struct Run {
    name: &'static str,
    /// Before each frame: changes to the world (the island's mode).
    steps: Vec<(Option<Change>, Shot)>,
}

#[derive(Clone, Copy)]
enum Change {
    /// Grow into this mode from the shape drawn last.
    Mode(Mode),
    /// Notifications on the Today card, or not.
    List(bool),
    /// Reduce motion on, or off.
    Still(bool),
    /// The list's group unfolded, every notification on it.
    Unfold,
}

const FRAME: Duration = Duration::from_millis(16);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Frames every 16 ms for `count` frames from `start`, with `shot` changed
/// by `f` for each.
fn frames(start: Duration, count: u32, base: &Shot, f: impl Fn(u32, &mut Shot)) -> Vec<Shot> {
    (0..count)
        .map(|i| {
            let mut s = base.clone();
            s.at = start + FRAME * i;
            f(i, &mut s);
            s
        })
        .collect()
}

/// The runs, in order: each starts from where the last left the island.
fn runs(w: &World) -> Vec<Run> {
    let key = |i: usize| w.tray.list[i].key();
    let glass = Shot {
        glass: true,
        ..Shot::default()
    };
    let mut runs = Vec::new();
    let with = |change: Option<Change>, shots: Vec<Shot>| {
        let mut steps: Vec<_> = shots.into_iter().map(|s| (None, s)).collect();
        if let Some(first) = steps.first_mut() {
            first.0 = change;
        }
        steps
    };
    // The Today card opening, every frame of it, then settled.
    runs.push(Run {
        name: "open",
        steps: with(
            Some(Change::Mode(Mode::Card)),
            frames(ms(1000), 60, &glass, |_, _| {}),
        ),
    });
    let settled = Shot {
        at: ms(3000),
        ..glass.clone()
    };
    runs.push(Run {
        name: "settled",
        steps: with(None, vec![settled.clone()]),
    });
    // Settled, with something moving behind it: the glass is new each frame.
    runs.push(Run {
        name: "settled-moving",
        steps: with(
            None,
            vec![Shot {
                stir: true,
                ..settled.clone()
            }],
        ),
    });
    runs.push(Run {
        name: "settled-plain",
        steps: with(
            None,
            vec![Shot {
                glass: false,
                ..settled.clone()
            }],
        ),
    });
    // The pointer over each thing that lights up.
    let hovers = [
        Some(NoteHit::Open(0, 0)),
        Some(NoteHit::Dismiss(0, 0)),
        Some(NoteHit::Expand(0, 0)),
        Some(NoteHit::Button(0, 0, 0)),
        Some(NoteHit::Dnd),
        Some(NoteHit::Clear),
        Some(NoteHit::ClearApp(0)),
        Some(NoteHit::More(0)),
        Some(NoteHit::Below),
    ];
    let mut shots: Vec<Shot> = hovers
        .iter()
        .map(|&hover| Shot {
            hover,
            ..settled.clone()
        })
        .collect();
    shots.push(Shot {
        cal_hover: Some(CalHit::Previous),
        ..settled.clone()
    });
    shots.push(Shot {
        dnd: 0.5,
        ..settled.clone()
    });
    shots.push(Shot {
        dnd: 1.,
        ..settled.clone()
    });
    runs.push(Run {
        name: "hover",
        steps: with(None, shots),
    });
    // Scrolling down the whole list a notch at a time.
    runs.push(Run {
        name: "scroll",
        steps: with(
            Some(Change::Unfold),
            frames(ms(3000), 30, &glass, |i, s| {
                s.scroll = i as f32 * 17.3;
                s.hover = (i % 2 == 1).then_some(NoteHit::Below);
            }),
        ),
    });
    // A notification swiped, one going, one coming in.
    runs.push(Run {
        name: "slide-note",
        steps: with(
            None,
            frames(ms(3000), 24, &glass, |i, s| {
                let f = i as f32 / 23.;
                s.swipe = Some((key(0), 140. * f));
                s.going = vec![(key(1), f)];
                s.coming = vec![(key(2), f)];
            }),
        ),
    });
    // The whole group sliding away, as Clear all does.
    runs.push(Run {
        name: "clear-all",
        steps: with(
            None,
            frames(ms(3000), 16, &glass, |i, s| {
                s.leaving = vec![(String::new(), i as f32 / 15.)];
            }),
        ),
    });
    // The pages: Today to Focus to Media and back, with music on.
    let paged = Shot {
        media: true,
        ..glass.clone()
    };
    for (name, mode, start) in [
        ("to-focus", Mode::Focus, 4000),
        ("to-media", Mode::Media, 6000),
        ("to-today", Mode::Card, 8000),
    ] {
        runs.push(Run {
            name,
            steps: with(
                Some(Change::Mode(mode)),
                frames(ms(start), 40, &paged, |i, s| {
                    s.tab_hover = (i % 10 == 3).then_some(Mode::Media)
                }),
            ),
        });
    }
    // Without notifications: the calendar alone, opening.
    runs.push(Run {
        name: "close",
        steps: with(
            Some(Change::Mode(Mode::Compact)),
            frames(ms(10_000), 60, &glass, |_, _| {}),
        ),
    });
    let mut steps = with(
        Some(Change::List(false)),
        frames(ms(12_000), 1, &glass, |_, _| {}),
    );
    steps.extend(with(
        Some(Change::Mode(Mode::Card)),
        frames(ms(12_000), 60, &glass, |_, _| {}),
    ));
    runs.push(Run {
        name: "calendar-only",
        steps,
    });
    // Banners: a peek, opened, and a question; an alert.
    let mut steps = with(
        Some(Change::List(true)),
        frames(ms(14_000), 1, &glass, |_, _| {}),
    );
    let banner = Shot {
        banner: Some(0),
        ..glass.clone()
    };
    steps.extend(with(
        Some(Change::Mode(Mode::Compact)),
        frames(ms(14_000), 50, &banner, |_, _| {}),
    ));
    steps.extend(with(
        Some(Change::Mode(Mode::Notice)),
        frames(ms(16_000), 50, &banner, |_, _| {}),
    ));
    steps.extend(with(
        Some(Change::Mode(Mode::NoticeFull)),
        frames(ms(18_000), 50, &banner, |_, _| {}),
    ));
    let asking = Shot {
        ask: true,
        ..glass.clone()
    };
    steps.extend(with(
        Some(Change::Mode(Mode::Ask)),
        frames(ms(20_000), 50, &asking, |_, _| {}),
    ));
    steps.extend(with(
        Some(Change::Mode(Mode::Alert(Alert::Idle))),
        frames(ms(22_000), 50, &glass, |_, _| {}),
    ));
    runs.push(Run {
        name: "banners",
        steps,
    });
    // Reduce motion: everything jumps.
    let mut steps = with(
        Some(Change::Still(true)),
        frames(ms(24_000), 1, &glass, |_, _| {}),
    );
    steps.extend(with(
        Some(Change::Mode(Mode::Card)),
        frames(ms(24_000), 4, &paged, |_, _| {}),
    ));
    steps.extend(with(
        Some(Change::Mode(Mode::Focus)),
        frames(ms(25_000), 4, &paged, |_, _| {}),
    ));
    steps.extend(with(
        Some(Change::Mode(Mode::Media)),
        frames(ms(26_000), 4, &paged, |_, _| {}),
    ));
    runs.push(Run {
        name: "still",
        steps,
    });
    // A card growing out of the pill and folding back, as the first run
    // does; then with the screen dimmed: the light costs next to nothing.
    for (name, dimmed, start) in [("fold", false, 28_000), ("fold-dimmed", true, 32_000)] {
        let shot = Shot {
            dimmed,
            ..glass.clone()
        };
        let mut steps = vec![(Some(Change::Still(false)), shot.clone())];
        steps[0].1.at = ms(start);
        for (mode, after) in [
            (Mode::Compact, 100),
            (Mode::Card, 1500),
            (Mode::Compact, 2500),
        ] {
            steps.extend(with(
                Some(Change::Mode(mode)),
                frames(ms(start + after), 40, &shot, |_, _| {}),
            ));
        }
        runs.push(Run { name, steps });
    }
    runs
}

/// Play `run` on the world: each frame's picture, in order.
fn play(w: &mut World, run: &Run, last: &mut Shape, mut each: impl FnMut(&Pixmap)) {
    for (change, shot) in &run.steps {
        match change {
            Some(Change::Mode(mode)) => w.island.set_mode(*mode, *last, w.t0 + shot.at),
            Some(Change::List(on)) => w.clock.frame.prefs.notifications = *on,
            Some(Change::Still(on)) => w.clock.frame.prefs.motion = !on,
            Some(Change::Unfold) => w.tray.open = vec![String::new()],
            None => {}
        }
        if shot.stir {
            stir(w);
        }
        let (img, shape) = draw(w, shot);
        *last = shape;
        each(&img);
    }
    // The screen behind back as it was, for the runs after.
    if run.steps.iter().any(|(_, s)| s.stir) {
        w.glass = backdrop();
    }
}

/// The screen behind changes: one pixel in its middle (under the card),
/// different every time.
fn stir(w: &mut World) {
    w.stirs = w.stirs.wrapping_add(1);
    let (width, height) = (w.glass.width() as usize, w.glass.height() as usize);
    // Opaque, so any red is a whole premultiplied colour.
    w.glass.data_mut()[(height / 2 * width + width / 2) * 4] = w.stirs;
}

/// A picture's fingerprint.
fn print(img: &Pixmap) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    img.data().hash(&mut h);
    h.finish()
}

/// Every frame of every run: its fingerprint in `SHOTS/prints.txt`, and the
/// frames named in `KEEP` as PNG, to hold one build's pictures against
/// another's.
#[test]
#[ignore]
fn grown_pictures() {
    let dir = std::path::PathBuf::from(std::env::var("SHOTS").expect("SHOTS=<dir>"));
    std::fs::create_dir_all(&dir).unwrap();
    // The frames kept whole: settled, opening, sliding, hover, pages.
    const KEEP: [(&str, usize); 17] = [
        ("open", 8),
        ("open", 20),
        ("open", 59),
        ("settled", 0),
        ("settled-moving", 0),
        ("settled-plain", 0),
        ("hover", 0),
        ("hover", 1),
        ("scroll", 12),
        ("slide-note", 10),
        ("clear-all", 7),
        ("to-focus", 12),
        ("to-focus", 39),
        ("to-media", 39),
        ("calendar-only", 30),
        ("banners", 120),
        ("still", 3),
    ];
    let mut w = world();
    let mut last = w.capsule;
    let mut prints = String::new();
    for run in runs(&w) {
        let mut i = 0;
        play(&mut w, &run, &mut last, |img| {
            prints.push_str(&format!("{} {i} {:016x}\n", run.name, print(img)));
            if KEEP.contains(&(run.name, i)) {
                let png = dir.join(format!("{}-{i}.png", run.name));
                // Premultiplied, as drawn: the bytes are what's compared.
                let (w, h) = (img.width(), img.height());
                image::save_buffer(png, img.data(), w, h, image::ColorType::Rgba8).unwrap();
            }
            i += 1;
        });
    }
    std::fs::write(dir.join("prints.txt"), prints).unwrap();
}

/// How long a frame takes in each run: average, median and worst, over
/// five rounds of all the runs (each settled card 40 times a round, 200 in
/// all). "settled" has the same screen behind every frame, so the glass is
/// kept; "settled-moving" has it change every frame, as when a video
/// plays behind the card, so the glass is drawn again each time.
#[test]
#[ignore]
fn grown_frame_cost() {
    let mut fonts = Fonts::new();
    let names: Vec<&str> = runs(&world()).iter().map(|r| r.name).collect();
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); names.len()];
    for _ in 0..5 {
        let mut w = world_with(fonts);
        let mut last = w.capsule;
        for (r, run) in runs(&w).iter().enumerate() {
            let again = if run.name.starts_with("settled") {
                40
            } else {
                1
            };
            for _ in 0..again {
                let mut at = Instant::now();
                play(&mut w, run, &mut last, |_| {
                    times[r].push(at.elapsed().as_secs_f64() * 1000.);
                    at = Instant::now();
                });
            }
        }
        fonts = w.fonts;
    }
    println!(
        "{:<14} {:>7} {:>7} {:>7} {:>6}",
        "run", "avg", "median", "worst", "frames"
    );
    for (name, mut t) in names.into_iter().zip(times) {
        t.sort_by(f64::total_cmp);
        let avg = t.iter().sum::<f64>() / t.len() as f64;
        println!(
            "{:<14} {:>7.2} {:>7.2} {:>7.2} {:>6}",
            name,
            avg,
            t[t.len() / 2],
            t[t.len() - 1],
            t.len()
        );
    }
}

/// With something moving behind the card, each frame's glass is drawn
/// again from the new screen: the same picture as a painter that never
/// kept anything draws over that screen.
#[test]
fn the_glass_follows_the_screen_behind_as_it_changes() {
    let settled = Shot {
        at: ms(3000),
        glass: true,
        ..Shot::default()
    };
    let mut w = world();
    w.island.set_mode(Mode::Card, w.capsule, w.t0);
    let (before, _) = draw(&mut w, &settled);
    for _ in 0..2 {
        stir(&mut w);
        let (kept, _) = draw(&mut w, &settled);
        let mut fresh = world();
        fresh.glass = w.glass.clone();
        fresh.island.set_mode(Mode::Card, fresh.capsule, fresh.t0);
        let (drawn, _) = draw(&mut fresh, &settled);
        assert!(kept.data() == drawn.data(), "the glass kept from before");
        assert!(kept.data() != before.data(), "the screen behind shows");
    }
}

/// With Reduce motion on, switching pages (Focus to Media, by the Now
/// card's tabs or the pill's zones) shows the new page alone: the same
/// picture as that page opened on its own, the old one gone at once.
#[test]
fn without_motion_a_switched_page_is_drawn_alone() {
    let shot = Shot {
        at: ms(2000),
        media: true,
        ..Shot::default()
    };
    let still = |mut w: World| {
        w.clock.frame.prefs.motion = false;
        w
    };
    let mut w = still(world());
    w.island.set_mode(Mode::Focus, w.capsule, w.t0);
    let (_, focus) = draw(&mut w, &shot);
    w.island.set_mode(Mode::Media, focus, w.t0 + ms(1500));
    let (switched, _) = draw(&mut w, &shot);
    let mut fresh = still(world());
    fresh
        .island
        .set_mode(Mode::Media, fresh.capsule, fresh.t0 + ms(1500));
    let (alone, _) = draw(&mut fresh, &shot);
    assert!(switched.data() == alone.data(), "only the Media page shows");
}

/// Over GNOME's overview nothing blends, so a shadow would come out as a
/// solid block: there's none, though the glass drawn just before had one.
#[test]
fn over_the_overview_there_s_no_shadow() {
    let mut w = world();
    w.island.set_mode(Mode::Card, w.capsule, w.t0);
    let shot = Shot {
        at: ms(3000),
        glass: true,
        ..Shot::default()
    };
    let (_, _, (x, y, wide, high)) = draw_settled(&mut w, &shot);
    let mut under = |in_overview| {
        w.clock.in_overview = in_overview;
        let (img, ..) = draw_settled(&mut w, &shot);
        let at = ((x + wide / 2.) as u32, (y + high + 6.) as u32);
        img.pixel(at.0, at.1).unwrap().alpha()
    };
    assert!(under(false) > 20);
    assert_eq!(under(true), 0);
}

/// Grown up from a pill low on the screen, every card, banner and ask is
/// the same picture as grown down from it, only moved to the window's
/// bottom (where the pill's bottom edge is): its content too, so what's
/// drawn and what's clicked stay together.
#[test]
fn grown_up_each_shape_sits_on_the_window_s_bottom() {
    let paged = Shot {
        at: ms(2000),
        media: true,
        ..Shot::default()
    };
    let cases = [
        // Focus on its own: with music on too, it's as tall as the Media
        // page grown up (see below).
        (
            Mode::Focus,
            Shot {
                media: false,
                ..paged.clone()
            },
        ),
        (Mode::Media, paged.clone()),
        (
            Mode::NoticeFull,
            Shot {
                banner: Some(0),
                ..paged.clone()
            },
        ),
        (
            Mode::Notice,
            Shot {
                banner: Some(0),
                ..paged.clone()
            },
        ),
        (
            Mode::Ask,
            Shot {
                ask: true,
                ..paged.clone()
            },
        ),
    ];
    let row = |img: &Pixmap, y: usize| {
        let w = img.width() as usize * 4;
        img.data()[y * w..(y + 1) * w].to_vec()
    };
    for (mode, shot) in cases {
        let mut w = world();
        w.island.set_mode(mode, w.capsule, w.t0);
        let (down, shape) = draw(&mut w, &shot);
        let (up, _) = draw(&mut w, &Shot { up: true, ..shot });
        let dy = GROWN_H as usize - shape.h as usize;
        assert_eq!(shape.h.fract(), 0., "{mode:?}: whole pixels to compare");
        for y in 0..GROWN_H as usize {
            let up = row(&up, y);
            if y < dy {
                // Only its shadow, which is black (its edge may round a
                // shade over).
                let light = up
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[0].max(p[1]).max(p[2]));
                assert!(light.max() <= Some(2), "{mode:?}: row {y}, above it");
                continue;
            }
            // Its shadow fades by the window's sides, so what shows through
            // its edges differs; its light, laid from another height, may
            // round a shade away.
            let down = row(&down, y - dy);
            let pixels = up.as_chunks::<4>().0.iter().zip(down.as_chunks::<4>().0);
            for (x, (a, b)) in pixels.enumerate() {
                let edge = a[3] < 255 || b[3] < 255;
                let same = a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2);
                assert!(edge || same, "{mode:?}: ({x}, {y}) {a:?} {b:?}");
            }
        }
    }
    // Folded back, the capsule's shape is on the window's bottom too, as
    // the pill is. (Its ring's arcs smooth a shade differently so far
    // down, so it's only looked for there.)
    let mut w = world();
    let (up, shape) = draw(&mut w, &Shot { up: true, ..paged });
    let dy = GROWN_H as usize - shape.h as usize;
    let clear = |y: usize| row(&up, y).iter().all(|&v| v == 0);
    assert!((0..dy - 1).all(clear), "nothing above the capsule");
    assert!(!clear(GROWN_H as usize - 1) && !clear(dy), "the capsule");
}

/// Grown up, the Now card sits on the pill. Switching its tabs must leave
/// them where they are, under the pointer that clicked one: the pointer
/// on the Focus tab of the Media page is still on the card, and on the
/// Focus tab, once the Focus page shows (and back again).
#[test]
fn grown_up_the_now_card_s_tabs_stay_under_the_pointer() {
    use super::tabs::{tab_hit, tabs_at};
    let shot = Shot {
        at: ms(3000),
        media: true,
        up: true,
        ..Shot::default()
    };
    let mut w = world();
    let capsule = w.capsule;
    w.island.set_mode(Mode::Media, capsule, w.t0);
    let (_, media, (mx, my, mw, mh)) = draw_settled(&mut w, &shot);
    assert_eq!(my + mh, GROWN_H as f32, "on the pill's bottom edge");
    // The pointer on the Focus tab, in the window, as the worker finds it:
    // down from the card's top, past its page's top.
    let x = super::card_left(capsule, MEDIA.0) + tabs_at(Mode::Media).0 + 20.;
    let y = my + super::page_top(Mode::Media, true, true) + tabs_at(Mode::Media).1 + 8.;
    assert_eq!(
        tab_hit(capsule, Mode::Media, true, true, x, y - my),
        Some(Mode::Focus)
    );
    // The Focus tab clicked, then the Media tab without moving.
    for page in [Mode::Focus, Mode::Media] {
        w.island.set_mode(page, media, w.t0 + shot.at);
        let (_, _, (sx, sy, sw, sh)) = draw_settled(&mut w, &shot);
        assert_eq!((sx, sy, sw, sh), (mx, my, mw, mh), "{page:?}: stays still");
        let hit = tab_hit(capsule, page, true, true, x, y - sy);
        assert_eq!(hit, Some(Mode::Focus), "{page:?}: on the same tab");
    }
}

/// Do not disturb's switch, off, shows on dark glass and on light, over a
/// white window too.
#[test]
fn the_do_not_disturb_switch_shows_on_light_glass() {
    for light in [false, true] {
        let mut w = world();
        w.clock.frame.light = light;
        if light {
            w.glass.fill(tiny_skia::Color::WHITE);
        }
        w.island.set_mode(Mode::Card, w.capsule, w.t0);
        let shot = Shot {
            at: ms(3000),
            glass: true,
            ..Shot::default()
        };
        let (img, _, (x, y, _, _)) = draw_settled(&mut w, &shot);
        // The toolbar's middle; its pill ends in the switch, 24 wide.
        let (left, wide) = {
            let (groups, privacy) = (w.tray.groups(), Privacy::default());
            let list = List {
                items: &w.tray.list,
                groups: &groups,
                open: &w.tray.open,
                unfold: &[],
                leaving: &[],
                going: &[],
                coming: &[],
                full: &w.tray.full,
                swipe: None,
                scroll: 0.,
                dnd_line: 0.,
                hover: None,
                wall: w.wall,
                privacy: &privacy,
            };
            list_layout(&mut w.fonts, &list).dnd
        };
        let cy = (y + super::list::TOOLS.0 - super::LIST_SHIFT + super::list::TOOLS.1 / 2.) as u32;
        let at = |px: f32| {
            let c = img.pixel((x + px) as u32, cy).unwrap().demultiply();
            (i32::from(c.red()) + i32::from(c.green()) + i32::from(c.blue())) / 3
        };
        let switch = left + wide - 8. - 24.;
        let (card, pill) = (at(left - 3.), at(switch - 4.));
        let (knob, track) = (at(switch + 7.), at(switch + 18.));
        let seen = |a: i32, b: i32| (a - b).abs();
        assert!(seen(pill, card) >= 10, "light {light}: {pill} on {card}");
        assert!(seen(track, pill) >= 20, "light {light}: {track} on {pill}");
        assert!(seen(knob, track) >= 40, "light {light}: {knob} on {track}");
    }
}

/// So do the Today card's arrows, whatever the month's number of weeks;
/// and where a small display has no room for all of it below the pill.
#[test]
fn the_calendar_s_arrows_stay_under_the_pointer() {
    let small = Grow {
        up: false,
        edge: 77.,
    };
    for grow in [Grow::UP, small, Grow::DOWN] {
        arrows_stay(grow);
    }
}

fn arrows_stay(grow: Grow) {
    let mut w = world();
    w.clock.frame.prefs.notifications = false;
    w.island.set_mode(Mode::Card, w.capsule, w.t0);
    let today = w.sample.date;
    let mut cal = Calendar::today(today);
    let mut heights = Vec::new();
    let mut tops = Vec::new();
    for _ in 0..5 {
        let shot = Shot {
            at: ms(3000),
            grow: Some(grow),
            cal: Some(cal),
            ..Shot::default()
        };
        let (_, _, (_, y, _, _)) = draw_settled(&mut w, &shot);
        tops.push(y);
        heights.push(super::cal_height(cal));
        cal = cal.click(CalHit::Previous, today);
    }
    assert!(heights.iter().any(|h| *h != heights[0]), "{heights:?}");
    assert!(tops.iter().all(|y| *y == tops[0]), "{grow:?}: {tops:?}");
}

/// By a monitor's side the window stays on the monitor and the capsule is
/// off its middle: an alert grows under the capsule, as far as the window
/// lets it, not in the window's middle; and a card stays in the window.
#[test]
fn off_the_window_s_middle_shapes_grow_under_the_capsule_and_stay_in() {
    let mut w = world();
    w.capsule.x = 150.;
    w.island.set_mode(Mode::Alert(Alert::Idle), w.capsule, w.t0);
    let (_, shape) = draw(
        &mut w,
        &Shot {
            at: ms(2000),
            ..Shot::default()
        },
    );
    let ew = GROWN_W as f32;
    let left = (ew / 2. + 150. - shape.w / 2.).clamp(1., ew - 1. - shape.w);
    assert_eq!(shape.x, left + shape.w / 2. - ew / 2.);
    assert!(shape.x > 100., "under the capsule ({})", shape.x);
    // A card that would reach past the window's side stays in it, its
    // content (and so its clicks) right in its shape.
    w.capsule.x = 200.;
    for (mode, width) in [(Mode::Focus, FOCUS.0), (Mode::Media, MEDIA.0)] {
        w.island.set_mode(mode, w.capsule, w.t0 + ms(3000));
        let (_, shape) = draw(
            &mut w,
            &Shot {
                at: ms(6000),
                media: true,
                ..Shot::default()
            },
        );
        let left = ew / 2. + shape.x - shape.w / 2.;
        assert!(left + shape.w <= ew - 1., "{mode:?} in the window");
        // Its content (the Now card's pages share the wider's width, each
        // in its middle).
        let content = super::card_left(w.capsule, width);
        assert!(
            content >= left && content + width <= left + shape.w + 0.01,
            "{mode:?}: {content} in {left}+{}",
            shape.w
        );
    }
}

/// The pill's own glass: the same picture a third of the size, around it.
fn frost() -> Frost {
    Frost {
        picture: backdrop(),
        area: (-93, 0, PILL_W + 186, FLOAT_H + 93),
        read: 1,
    }
}

/// The pill as it's drawn in its own window.
fn drawn_pill(w: &mut World) -> (Pixmap, Shape) {
    let mut island = Island::new(w.t0);
    let (img, shape, _) = pill(
        &w.clock,
        &mut w.fonts,
        &w.look,
        FLOAT_H,
        &mut island,
        None,
        &Shine::still(&w.playing),
        super::Lights::default(),
        true,
        None,
        w.frost.as_ref(),
        w.t0,
    );
    (img, shape)
}

/// A card folds back into the pill's own glass: its last frame is the pill
/// as its window then draws it, on dark glass and on light.
#[test]
fn a_card_folds_into_the_pill_s_own_glass() {
    for light in [false, true] {
        let mut w = world();
        w.clock.frame.light = light;
        w.frost = Some(frost());
        let (alone, shape) = drawn_pill(&mut w);
        let shot = Shot {
            at: ms(3000),
            glass: true,
            ..Shot::default()
        };
        let (folded, _) = draw(&mut w, &shot);
        let off = ((GROWN_W - PILL_W) / 2) as u32;
        let half = shape.w / 2. - shape.r;
        let mut seen = 0;
        for y in 2..FLOAT_H as u32 - 2 {
            for x in (PILL_W as f32 / 2. - half) as u32..(PILL_W as f32 / 2. + half) as u32 {
                let (a, b) = (
                    alone.pixel(x, y).unwrap(),
                    folded.pixel(x + off, y).unwrap(),
                );
                assert_eq!((a.alpha(), b.alpha()), (255, 255), "({x}, {y})");
                let far = |a: u8, b: u8| a.abs_diff(b);
                let most = far(a.red(), b.red())
                    .max(far(a.green(), b.green()))
                    .max(far(a.blue(), b.blue()));
                assert!(most <= 3, "light {light} ({x}, {y}): {a:?} {b:?}");
                seen += 1;
            }
        }
        assert!(seen > 1000);
    }
}

/// The pill hides what's under it, its colour is its frost's, darker; and
/// it's black while there's none.
#[test]
fn the_pill_is_smoked_glass() {
    let mut w = world();
    let bare = |img: &Pixmap, shape: Shape| {
        // Just inside its top, clear of its words.
        let p = img.pixel((PILL_W as f32 / 2. + shape.x) as u32, 3).unwrap();
        (p.red(), p.green(), p.blue(), p.alpha())
    };
    let (img, shape) = drawn_pill(&mut w);
    let (r, g, b, _) = bare(&img, shape);
    assert_eq!((r, g, b), (0, 0, 0));
    let mut red = frost();
    red.picture
        .fill(tiny_skia::Color::from_rgba8(110, 20, 20, 255));
    w.frost = Some(red);
    let (img, shape) = drawn_pill(&mut w);
    let (r, g, b, a) = bare(&img, shape);
    assert_eq!(a, 255);
    assert!((50..=70).contains(&r) && g < 25 && b < 25, "{r} {g} {b}");
}
