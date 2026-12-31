//! The app and its real island together, on a pretend X server. Each test
//! takes some seconds of real time and the whole display, so they run apart:
//! `cargo test -- --ignored on_a_pretend_display --test-threads=1`.
use super::{
    model::{Ask, AskKind},
    paint,
    tests::test_app,
    x11::fake::{FakeX, ROOT},
    *,
};
use chrono::Datelike;
use sauron::{logtime::Snapshot, share::ShareEvent};

type Rect = (i32, i32, i32, i32);

/// The app, its island's thread as the app starts it, and the display.
struct Live {
    app: App,
    x: FakeX,
    rx: mpsc::Receiver<Msg>,
    generation: u64,
    anchored: Instant,
    fonts: paint::Fonts,
    home: std::path::PathBuf,
}

fn counting(app: &mut App) {
    let wall = chrono::Local::now();
    app.logtime.snap = Snapshot {
        as_of: wall.timestamp(),
        current_session: "active".into(),
        today_weekday: wall.weekday().num_days_from_monday() as u8,
        today_secs: 3000,
        trailing_7_days: [(3000, true); 7],
        ..Default::default()
    };
    app.clock_anchor();
}

fn quiet_app(name: &str) -> (App, std::path::PathBuf) {
    let (mut app, home) = test_app(name, |c| {
        // Nothing of the owner's desktop: no calls, music or notifications.
        c.desktop_clock.pause_in_calls = false;
        c.desktop_clock.one_at_a_time = false;
        c.desktop_clock.notifications = false;
        c.desktop_clock.position = (500, 0);
        c.share_encrypt_vault = false;
    });
    app.welcome = None;
    app.modal = None;
    app.focused = false;
    let _ = app.update(Msg::Clock(Change::Enable(true)));
    counting(&mut app);
    (app, home)
}

/// A frame as the app sends it, with hours that count.
pub(super) fn frame(name: &str) -> Frame {
    let (mut app, home) = quiet_app(name);
    let (frames, rx) = watch::channel(Frame::default());
    let (_reader, writer) = UnixStream::pair().unwrap();
    app.desktop_clock.link = Some(Link {
        frames,
        wake: Arc::new(writer),
        beat: Beat::steady(),
    });
    app.sync_clock();
    let frame = rx.borrow().clone();
    let _ = std::fs::remove_dir_all(home);
    frame
}

impl Live {
    fn start(name: &str, monitors: Vec<Rect>) -> Self {
        let x = FakeX::start();
        x.world().monitors = monitors;
        let (app, home) = quiet_app(name);
        let generation = app.desktop_clock.generation;
        let now = Instant::now();
        let mut live = Self {
            rx: spawn(&generation),
            app,
            x,
            generation,
            anchored: now,
            fonts: paint::Fonts::new(),
            home,
        };
        live.pump(1500);
        assert!(live.app.desktop_clock.shown, "the island is on screen");
        live
    }

    /// The app goes on for `ms`: it hears its island, as its subscription
    /// would have it (a new thread for each new start).
    fn pump(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            while let Ok(msg) = self.rx.try_recv() {
                let _ = self.app.update(msg);
                self.app.sync_clock();
            }
            if self.anchored.elapsed() > Duration::from_secs(2) {
                self.anchored = Instant::now();
                counting(&mut self.app);
                self.app.sync_clock();
            }
            let now = self.app.desktop_clock.generation;
            if now != self.generation && self.app.island_usable() {
                self.generation = now;
                self.rx = spawn(&now);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn ask(&self) -> Ask {
        let link = self.app.desktop_clock.link.as_ref().unwrap();
        let ask = link.frames.borrow().ask.clone();
        ask.expect("the island asks")
    }

    fn offer(&mut self, id: u64, from: &str) {
        let _ = self.app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
            id,
            peer_host: from.into(),
            peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
            name: format!("from-{from}.pdf"),
            is_dir: false,
            is_text: false,
            file_count: 1,
            total_bytes: 2_400,
            resume_id: None,
            paired: false,
        }));
        self.app.sync_clock();
    }

    /// Click the button `i` of `ask` on the grown island.
    fn click(&mut self, ask: &Ask, i: usize) {
        let (x, y) = paint::ask_button_at(&mut self.fonts, ask, i);
        self.click_at((x.round() as i32, y.round() as i32));
    }

    fn click_at(&mut self, (x, y): (i32, i32)) {
        let (id, at) = self.x.world().named("Sauron Log time island").unwrap();
        self.x.click(id, (at.0 + x, at.1 + y));
    }

    fn end(self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// An alert as Monitor raises it for a remote session.
fn signed_in(from: &str) -> crate::app::Modal {
    crate::app::Modal::Session(crate::app::told::Told::session(&format!(
        "pts/3 sam from {from}"
    )))
}

const ONE: Rect = (0, 0, 1920, 1080);

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn double_click_on_ok_takes_no_file() {
    use sauron::share::ShareCmd;
    let mut l = Live::start("island-double", vec![ONE]);
    l.app.c.share_save_dir = Some(l.home.clone());
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = l.app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));
    let _ = l.app.update(Msg::ShareToggleReceive(true));
    let _ = l.app.raise(signed_in("10.0.0.9"));
    l.offer(7, "e1r3p2");
    l.pump(1200);
    let alert = l.ask();
    assert_eq!(alert.kind, AskKind::Alert);
    l.click(&alert, 0);
    l.pump(150);
    let next = l.ask();
    assert_eq!(next.kind, AskKind::Share, "OK took the first press");
    l.click(&alert, 0);
    l.pump(300);
    let mut taken = false;
    while let Ok(cmd) = cmd_rx.try_recv() {
        taken |= matches!(cmd, ShareCmd::Accept { id: 7, .. });
    }
    let waiting = l.app.share.pending_offers();
    // Read, then pressed: it answers.
    if !taken {
        l.pump(800);
        l.click(&next, 0);
        l.pump(300);
        assert_eq!(l.app.share.pending_offers(), 0, "a press later answers");
    }
    l.end();
    assert!(!taken, "the file was accepted by OK's second click");
    assert_eq!(waiting, 1);
}

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn double_click_on_ok_leaves_the_next_alert() {
    let mut l = Live::start("island-double-alerts", vec![ONE]);
    for from in ["10.0.0.9", "10.0.0.10", "10.0.0.11", "10.0.0.12"] {
        let _ = l.app.raise(signed_in(from));
    }
    l.app.sync_clock();
    l.pump(1200);
    let first = l.ask();
    l.click(&first, 0);
    l.pump(150);
    let second = l.ask();
    assert_ne!(second.id, first.id);
    l.click(&first, 0);
    l.pump(300);
    let now = l.ask();
    l.end();
    assert_eq!(now.id, second.id, "the second alert went unread");
}

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn a_newer_offer_waits_behind_the_one_on_show() {
    use sauron::share::ShareCmd;
    let mut l = Live::start("island-newer", vec![ONE]);
    l.app.c.share_save_dir = Some(l.home.clone());
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = l.app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));
    let _ = l.app.update(Msg::ShareToggleReceive(true));
    l.offer(1, "e1r3p2");
    l.pump(1000);
    let first = l.ask();
    l.offer(2, "e2r5p9");
    let now = l.ask();
    // The press on its way to the first one's Accept.
    l.click(&first, 0);
    l.pump(300);
    let mut taken = Vec::new();
    while let Ok(cmd) = cmd_rx.try_recv() {
        if let ShareCmd::Accept { id, .. } = cmd {
            taken.push(id);
        }
    }
    l.end();
    assert_eq!(taken, [1], "the press answers the one being read");
    assert_eq!(now.id, first.id, "the one being read was replaced");
}

/// The last monitor goes for `ms`, and comes back.
fn away(name: &str, meanwhile: Vec<Rect>, ms: u64) {
    let mut l = Live::start(name, vec![ONE]);
    l.x.monitors(meanwhile);
    l.pump(ms);
    l.x.monitors(vec![ONE]);
    l.pump(5000);
    let status = l.app.island_status();
    let (shown, usable) = (l.app.desktop_clock.shown, l.app.island_usable());
    l.end();
    assert!(shown && usable, "the island never came back: {status}");
}

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn monitor_off_a_short_while() {
    away("island-off-short", vec![], 10_000);
}

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn monitor_off_over_a_minute() {
    away("island-off-long", vec![], 66_000);
}

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn low_resolution_for_a_moment() {
    away("island-low", vec![(0, 0, 640, 480)], 3000);
}

#[test]
#[ignore = "runs the real island on a pretend display, alone"]
fn the_island_stays_under_a_full_screen_film() {
    let two = (1920, 0, 1920, 1080);
    let mut l = Live::start("island-film", vec![ONE, two]);
    let active = |l: &mut Live, stack: &[u32], id: u32| {
        l.x.world().stack(stack, id);
        l.x.root_changed("_NET_ACTIVE_WINDOW");
        l.pump(1500);
        l.app.desktop_clock.shown
    };
    {
        let mut w = l.x.world();
        w.window(50, "mpv\0mpv\0", "film.mkv", ONE);
        w.states(50, &["_NET_WM_STATE_FULLSCREEN"]);
        w.window(51, "gedit\0Gedit\0", "notes", (2100, 200, 600, 400));
        w.window(
            52,
            "gnome-calculator\0Gnome-calculator\0",
            "Calculator",
            (700, 300, 360, 500),
        );
        w.window(53, "mpv\0mpv\0", "other.mkv", two);
        w.states(53, &["_NET_WM_STATE_FULLSCREEN"]);
        w.window(54, "zen\0zen\0", "Page", (0, 27, 1920, 1053));
        w.states(
            54,
            &[
                "_NET_WM_STATE_MAXIMIZED_VERT",
                "_NET_WM_STATE_MAXIMIZED_HORZ",
            ],
        );
        assert_eq!(ROOT, 1);
    }
    let film = active(&mut l, &[50], 50);
    let beside = active(&mut l, &[50, 51], 51);
    let over = active(&mut l, &[50, 52], 52);
    // A film on the other screen only, or one under a maximised window,
    // leaves the bar there.
    // Playing here while another has the focus on the other screen.
    let both = active(&mut l, &[50, 53], 53);
    let other = active(&mut l, &[53, 51], 51);
    let under = active(&mut l, &[50, 54], 54);
    l.end();
    assert!(!film);
    assert!(other && under);
    assert!(!beside && !over && !both, "drawn over the film");
}
