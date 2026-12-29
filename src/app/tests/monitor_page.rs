//! The Monitor page: what its top card says and offers in every state, what
//! happened, and the everyday actions under the tiles.

use super::headless::{headless_renderer, lay_out, window_pixels, window_texts};
use super::support::calm_app;
use super::*;
use crate::app::{told::Told, view::Detector};
use iced::{
    advanced::{
        widget::{operation::Operation, Id, Tree},
        Layout,
    },
    Rectangle, Size,
};

/// The smallest window: its sidebar is folded, so it only says what the
/// page does.
const SMALL: Size = Size::new(780., 520.);

fn monitor_app(name: &str) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    app.tab = Tab::Monitor;
    app.window_size = SMALL;
    (app, home)
}

/// Whether the page shows exactly these words.
fn shows(app: &App, words: &str) -> bool {
    window_texts(app, app.window_size)
        .iter()
        .any(|t| t == words)
}

/// The top card's title, its line, and the page's buttons, and none of the
/// other buttons.
fn stands(app: &App, title: &str, line: &str, buttons: &[&str]) {
    let shown = window_texts(app, app.window_size);
    let has = |words: &str| shown.iter().any(|t| t == words);
    assert!(has(title) && has(line), "{title} {line}: {shown:?}");
    for button in [
        "Resume checks",
        "Mark as seen",
        "See more",
        "Lock everything",
        "Activity log",
        "Pause checks",
    ] {
        assert_eq!(has(button), buttons.contains(&button), "{title}: {button}");
    }
}

fn every_check_off(app: &mut App) {
    for on in [
        &mut app.c.watch_vnc,
        &mut app.c.watch_ssh,
        &mut app.c.watch_tools,
        &mut app.c.watch_sessions,
        &mut app.c.watch_processes,
        &mut app.c.device_alerts,
        &mut app.c.screenshot_alerts,
    ] {
        *on = false;
    }
    app.c.custom_ports.clear();
}

fn happens(app: &mut App, detector: Detector, title: &str) {
    let told = Told {
        title: title.into(),
        says: format!("{title}, in a sentence."),
        ..Told::default()
    };
    app.alert("raw".into(), detector, &told);
}

#[test]
fn the_top_card_says_how_the_post_is_and_what_to_do() {
    let (mut app, home) = monitor_app("monitor-states");
    let everyday = ["Activity log", "Pause checks"];
    let calm = ("All good on this post", "Nothing unusual right now.");
    stands(&app, calm.0, calm.1, &everyday);
    assert!(shows(&app, "What Sauron keeps an eye on for you."));

    app.sessions_unavailable = true;
    stands(
        &app,
        "All good, as far as Sauron can see",
        "Some checks can’t run here, so a few things may go unnoticed.",
        &everyday,
    );

    // In use wins over limited.
    let using = "A program is using it now.";
    let more = ["See more", "Activity log", "Pause checks"];
    app.microphone_in_use = true;
    stands(&app, "Your microphone is on", using, &more);
    app.camera_in_use = true;
    stands(&app, "Your camera and microphone are on", using, &more);
    app.microphone_in_use = false;
    stands(&app, "Your camera is on", using, &more);

    let was = app.c.clone();
    every_check_off(&mut app);
    stands(
        &app,
        "Nothing is being checked",
        "Every check is off. Open one to turn it on.",
        &["Activity log"],
    );
    app.c = was;

    // To review wins over all of those, and paused over everything.
    happens(&mut app, Detector::Sessions, "Someone signed in");
    let review = ["Mark as seen", "Activity log", "Pause checks"];
    stands(&app, "1 thing to review", "Remote access, today.", &review);
    app.c.monitoring = false;
    stands(
        &app,
        "Checks are paused",
        "Resume them to hear about anything unusual.",
        &["Resume checks", "Activity log", "Mark as seen"],
    );
    assert!(!shows(&app, "Someone signed in"));
    let _ = app.update(Msg::ResumeChecks);
    let _ = app.update(Msg::Ack);
    stands(&app, "Your camera is on", using, &more);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_happened_is_listed_the_newest_first() {
    let (mut app, home) = monitor_app("monitor-events");
    happens(&mut app, Detector::Sessions, "First");
    happens(&mut app, Detector::Sessions, "Second");
    assert!(shows(&app, "2 things to review") && shows(&app, "Remote access, today."));
    assert!(shows(&app, "Second, in a sentence.") && shows(&app, "2 to review"));
    // Several areas: only their names.
    happens(&mut app, Detector::Devices, "Third");
    assert!(shows(&app, "Remote access, Camera & screen."));
    assert!(!shows(&app, "1 more is in the activity log."));
    happens(&mut app, Detector::Devices, "Fourth");
    let shown = window_texts(&app, SMALL);
    let titles: Vec<&str> = shown
        .iter()
        .map(String::as_str)
        .filter(|t| ["First", "Second", "Third", "Fourth"].contains(t))
        .collect();
    assert_eq!(titles, ["Fourth", "Third", "Second"]);
    assert!(shows(&app, "1 more is in the activity log."));
    // One area seen: what's left is still listed.
    let _ = app.update(Msg::AckArea(2));
    assert!(shows(&app, "First") && !shows(&app, "Fourth"));
    let _ = app.update(Msg::Ack);
    assert!(shows(&app, "All good on this post") && !shows(&app, "First"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn lock_everything_only_shows_while_something_is_open() {
    let (mut app, home) = monitor_app("monitor-lock");
    assert!(!shows(&app, "Lock everything"));
    app.open_dirs.insert(home.join("Docs"));
    assert!(shows(&app, "Lock everything"));
    app.open_dirs.clear();
    assert!(!shows(&app, "Lock everything"));
    std::fs::remove_dir_all(home).unwrap();
}

/// Texts that go past the right side of the window.
struct Past(f32, Vec<String>);

impl Operation for Past {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }
    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
        if bounds.x + bounds.width > self.0 {
            self.1.push(text.to_owned());
        }
    }
}

#[test]
fn the_page_fits_from_the_smallest_window_to_a_large_one() {
    let (mut app, home) = monitor_app("monitor-sizes");
    app.open_dirs.insert(home.join("Docs"));
    app.camera_in_use = true;
    app.microphone_in_use = true;
    let mut renderer = headless_renderer();
    for reviewing in [false, true] {
        if reviewing {
            for title in ["One", "Two", "Three", "Four"] {
                happens(&mut app, Detector::Devices, title);
            }
        }
        // 870 wide has the least room: the sidebar just unfolded, so the
        // tiles take one column.
        for size in [SMALL, Size::new(870., 560.), Size::new(1600., 1000.)] {
            app.window_size = size;
            let mut view = app.render();
            let mut tree = Tree::new(&view);
            let node = lay_out(&mut view, &mut tree, &renderer, size);
            let mut past = Past(size.width, Vec::new());
            view.as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut past);
            assert!(past.1.is_empty(), "{size:?}: {:?}", past.1);
            drop(view);
            assert!(!window_pixels(&app, &mut renderer, size).is_empty());
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_page_rests_once_its_light_is_in() {
    let (mut app, home) = monitor_app("monitor-rests");
    app.focused = true;
    app.system_calm = false;
    app.tab_changed = Instant::now();
    assert!(app.animating());
    let old = Instant::now() - Duration::from_secs(9);
    (app.tab_changed, app.section_changed) = (old, old);
    (app.update_anim_at, app.logtime.view_changed_at) = (old, old);
    assert!(!app.animating());
    // Something to review stays at rest too, once its news has shown.
    happens(&mut app, Detector::Sessions, "Someone signed in");
    app.flash = None;
    app.feed.clear();
    assert!(shows(&app, "1 thing to review") && !app.animating());
    std::fs::remove_dir_all(home).unwrap();
}
