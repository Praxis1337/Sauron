//! The app's side of the island: its settings, what it's told, and the
//! asks and notes it shows for the other tools.

use super::*;
use sauron::{
    cli::Tab,
    config::{AppPaths, Config},
    logtime::{watcher::ShutdownHandle, Snapshot},
};
use std::time::Duration;

/// A fresh app, its home under `name`, its config changed by `set`
/// before launch.
pub(super) fn test_app(name: &str, set: impl FnOnce(&mut Config)) -> (App, std::path::PathBuf) {
    let home = std::env::temp_dir().join(format!("sauron-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut config = Config {
        logtime_setup_seen: true,
        ..Default::default()
    };
    set(&mut config);
    let (app, _) = App::new((AppPaths::from_home(home.clone()), config, Tab::Home));
    (app, home)
}

/// Turn the island on and link a worker that's ready: what it's sent.
fn link(app: &mut App) -> watch::Receiver<Frame> {
    let _ = app.update(Msg::Clock(Change::Enable(true)));
    let generation = app.desktop_clock.generation;
    let (frames, rx) = watch::channel(Frame::default());
    let (_reader, writer) = UnixStream::pair().unwrap();
    let _ = app.update(Msg::ClockEvent(
        generation,
        Event::Ready(Link {
            frames,
            wake: Arc::new(writer),
            beat: Beat::steady(),
        }),
    ));
    rx
}

#[test]
fn the_bug_report_says_where_the_island_is_and_why() {
    use x11::Placed;
    let why = || Placed::Floating(Some("no bar".into()));
    assert_eq!(placement(true, Placed::TopBar), "on the top bar");
    assert_eq!(
        placement(true, why()),
        "floating, though set to the top bar: no bar"
    );
    // Off the bar on purpose: no reason to give.
    assert_eq!(placement(false, why()), "floating, as set in Settings");
    let (mut app, home) = test_app("island-status", |c| c.desktop_clock.enabled = false);
    assert_eq!(app.island_status(), "off");
    app.c.desktop_clock.enabled = true;
    app.desktop_clock.error = Some("no display".into());
    assert_eq!(app.island_status(), "unavailable: no display");
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn the_bug_report_says_why_the_island_isn_t_shown() {
    let (mut app, home) = test_app("island-away", |c| c.desktop_clock.enabled = true);
    assert_eq!(app.island_away(), Some("still starting"));
    let _frames = link(&mut app);
    app.desktop_clock.sample = None;
    app.logtime.snap.currently_locked = false;
    app.eyes.popup_open = false;
    app.welcome = None;
    assert_eq!(app.island_away(), Some("no Log time session yet"));
    assert!(app.island_status().ends_with(": no Log time session yet"));
    app.logtime.snap.currently_locked = true;
    assert_eq!(app.island_away(), Some("the session is locked"));
    app.eyes.popup_open = true;
    assert_eq!(app.island_away(), Some("an eye break is on"));
    app.welcome = Some(crate::app::welcome::Welcome::intro(true));
    assert_eq!(app.island_away(), Some("a tour is open"));
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn the_island_asks_nothing_during_a_tour_an_eye_break_or_a_lock() {
    let (mut app, rx, home) = island_app("island-hidden");
    app.logtime.snap.currently_locked = false;
    app.eyes.popup_open = false;
    let _ = app.update(Msg::Simulate);
    let asks = |app: &App| {
        app.sync_clock();
        rx.borrow().ask.is_some()
    };
    // The hours stay, over the desktop's clock, except on a locked screen.
    let today = chrono::Local::now().date_naive();
    app.desktop_clock.sample = Some(model::Sample::blank(today));
    let shows = || (rx.borrow().sample.is_some(), rx.borrow().stay);
    assert!(asks(&app));
    assert_eq!(shows(), (true, model::Stay::Whole));
    app.logtime.snap.currently_locked = true;
    assert!(!asks(&app), "the session is locked");
    assert_eq!(shows(), (false, model::Stay::Locked));
    app.logtime.snap.currently_locked = false;
    app.eyes.popup_open = true;
    assert!(!asks(&app), "an eye break is on");
    assert_eq!(shows(), (true, model::Stay::Quiet));
    app.eyes.popup_open = false;
    app.welcome = Some(crate::app::welcome::Welcome::intro(true));
    assert!(!asks(&app), "a tour is open");
    assert_eq!(shows(), (true, model::Stay::Quiet));
    app.welcome = None;
    assert!(asks(&app), "back once it's over");
    assert_eq!(shows(), (true, model::Stay::Whole));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_clock_that_can_t_start_says_so_only_when_just_turned_on() {
    let (mut app, home) = test_app("clock-notice", |c| c.desktop_clock.enabled = true);
    app.notice.clear();
    let fail = |app: &mut App| {
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(
            generation,
            Event::Failed("Desktop clock needs a native X11 session".into()),
        ));
    };
    // At launch (on from before): only Settings says why.
    fail(&mut app);
    assert!(app.notice.is_empty(), "{}", app.notice);
    assert!(app.desktop_clock.error.is_some());
    // Turned on by hand: the notice, once.
    let _ = app.update(Msg::Clock(Change::Enable(true)));
    fail(&mut app);
    assert!(app.notice.contains("unavailable"));
    app.notice.clear();
    fail(&mut app);
    assert!(app.notice.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

/// An app with the island on and on screen, and what it's sent.
fn island_app(name: &str) -> (App, watch::Receiver<Frame>, std::path::PathBuf) {
    let (mut app, home) = test_app(name, |_| {});
    app.welcome = None;
    app.modal = None;
    let rx = link(&mut app);
    let generation = app.desktop_clock.generation;
    let _ = app.update(Msg::ClockEvent(generation, Event::Shown(true)));
    (app, rx, home)
}

fn answer(app: &mut App, id: u64, button: usize) {
    let generation = app.desktop_clock.generation;
    let _ = app.update(Msg::ClockEvent(generation, Event::Answer(id, button)));
}

#[test]
fn monitor_alerts_ask_in_the_island_one_at_a_time_and_fall_back_to_their_window() {
    use crate::app::Modal;
    let (mut app, rx, home) = island_app("island-alerts");
    let _ = app.update(Msg::Simulate);
    let ask = rx.borrow().ask.clone().expect("the island asks");
    assert_eq!(ask.kind, model::AskKind::Alert);
    assert_eq!(ask.buttons, ["OK", "See activity"]);
    assert!(matches!(rx.borrow().live, Some(model::Live::Alert(_))));
    assert!(app.alert.is_none(), "no alert window");
    // A second one waits its turn behind it.
    let _ = app.raise(Modal::Session("ssh from 10.0.0.9".into()));
    app.sync_clock();
    let ask = rx.borrow().ask.clone().unwrap();
    assert_eq!(ask.meta, "1 of 2");
    assert_eq!(ask.buttons.last().map(String::as_str), Some("Dismiss all"));
    // OK: the next one.
    answer(&mut app, ask.id, 0);
    let next = rx.borrow().ask.clone().unwrap();
    assert_ne!(next.id, ask.id);
    assert_eq!(next.title, "Someone signed in remotely");
    assert!(next.meta.is_empty());
    // An answer to one that's gone does nothing.
    answer(&mut app, ask.id, 0);
    assert_eq!(rx.borrow().ask.as_ref().map(|a| a.id), Some(next.id));
    answer(&mut app, next.id, 0);
    assert!(rx.borrow().ask.is_none() && rx.borrow().live.is_none());
    assert_eq!(app.unseen, 0);

    // Off screen (a full-screen app), the alert waiting goes to its own
    // window, and new ones do too.
    let _ = app.update(Msg::Simulate);
    assert!(rx.borrow().ask.is_some());
    let generation = app.desktop_clock.generation;
    let _ = app.update(Msg::ClockEvent(generation, Event::Shown(false)));
    assert!(rx.borrow().ask.is_none());
    assert!(app.alert.is_some(), "its window");
    std::fs::remove_dir_all(home).unwrap();
}

/// Make the island's loop look stuck: its last pass a minute ago.
/// False where the machine has been up for less than that.
fn stall(app: &mut App) -> bool {
    let Some(then) = Instant::now().checked_sub(Duration::from_secs(60)) else {
        return false;
    };
    app.desktop_clock.link.as_mut().unwrap().beat = Beat(Arc::new((then, AtomicU64::new(0))));
    true
}

#[test]
fn a_screenshot_alert_hides_by_itself_and_the_others_wait() {
    use crate::app::Modal;
    let (mut app, rx, home) = island_app("island-timed");
    let unheld = |app: &mut App, id| {
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(generation, Event::Unheld(id)));
    };
    app.unseen = 2;
    let _ = app.raise(Modal::Screenshot("GNOME took a screenshot".into()));
    let _ = app.raise(Modal::Session("ssh from 10.0.0.9".into()));
    app.sync_clock();
    let shot = rx.borrow().ask.clone().unwrap();
    assert!(shot.until.is_none(), "not on show yet");
    unheld(&mut app, Some(shot.id));
    let (until, total) = rx.borrow().ask.as_ref().unwrap().until.unwrap();
    // The pointer on it stops the countdown.
    unheld(&mut app, None);
    assert!(rx.borrow().ask.as_ref().unwrap().until.is_none());
    let _ = app.hide_timed_alert(until + total);
    assert_eq!(app.desktop_clock.alert.as_ref().unwrap().0, shot.id);
    // Off it again: it starts over, and hides once it's up.
    unheld(&mut app, Some(shot.id));
    let (until, _) = rx.borrow().ask.as_ref().unwrap().until.unwrap();
    let _ = app.hide_timed_alert(until - Duration::from_millis(1));
    assert_eq!(app.desktop_clock.alert.as_ref().unwrap().0, shot.id);
    let _ = app.hide_timed_alert(until);
    app.sync_clock();
    // The next one takes its place. Nobody answered: still unseen.
    let login = rx.borrow().ask.clone().unwrap();
    assert_eq!(login.title, "Someone signed in remotely");
    assert_eq!(app.unseen, 2);
    // A remote login has no countdown.
    unheld(&mut app, Some(login.id));
    assert!(rx.borrow().ask.as_ref().unwrap().until.is_none());
    let _ = app.hide_timed_alert(until + total * 100);
    assert!(app.desktop_clock.alert.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_island_that_stops_drawing_hands_its_alert_to_a_window() {
    let (mut app, rx, home) = island_app("island-stuck");
    let _ = app.update(Msg::Simulate);
    assert!(rx.borrow().ask.is_some() && app.alert.is_none());
    if stall(&mut app) {
        // Within a second, the next tick: its own window.
        let _ = app.update(Msg::Tick);
        assert!(app.desktop_clock.alert.is_none());
        assert!(app.alert.is_some(), "its window");
        // And the next one too, never handed to the island.
        assert!(!app.island_shows(true));
        // Drawing again: the island is counted on again.
        app.desktop_clock.link.as_ref().unwrap().beat.now();
        assert!(app.island_shows(true));
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_island_that_stops_drawing_hands_the_eye_break_note_to_its_window() {
    let (mut app, rx, home) = island_app("island-stuck-eyes");
    app.c.eye_comfort.reminder_enabled = true;
    app.logtime.snap.currently_locked = false;
    let soon = Instant::now() - Duration::from_secs(35);
    app.eyes.timer.postpone_mins(1, soon);
    let _ = app.tick_eye_break();
    let _ = app.update(Msg::Background);
    assert!(rx.borrow().ask.is_some() && !app.eyes.popup_open);
    if stall(&mut app) {
        let _ = app.update(Msg::Tick);
        assert!(app.desktop_clock.note.is_none());
        assert!(app.eyes.popup_open, "the note's own window");
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_crash_on_the_island_s_thread_is_a_failure_the_app_hears() {
    assert_eq!(failure(|| Ok(())), None, "stopped by the app");
    assert_eq!(failure(|| Err("no X11".into())).as_deref(), Some("no X11"));
    let crashed = failure(|| panic!("a bug in the island"));
    assert!(crashed.is_some_and(|why| why.contains("internal error")));
}

#[test]
fn the_island_s_switch_for_alerts_leaves_them_to_their_window() {
    let (mut app, rx, home) = island_app("island-alerts-off");
    let _ = app.update(Msg::Simulate);
    assert!(rx.borrow().ask.is_some());
    let _ = app.update(Msg::Clock(Change::Tool(Tool::Alerts, false)));
    assert!(rx.borrow().ask.is_none());
    assert!(app.alert.is_some(), "it moved to its window");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_note_before_an_eye_break_asks_in_the_island() {
    let (mut app, rx, home) = island_app("island-eyes");
    app.c.eye_comfort.reminder_enabled = true;
    app.logtime.snap.currently_locked = false;
    let soon = || Instant::now() - Duration::from_secs(35);
    app.eyes.timer.postpone_mins(1, soon());
    let _ = app.tick_eye_break();
    let _ = app.update(Msg::Background);
    assert!(!app.eyes.popup_open, "no note window");
    let ask = rx.borrow().ask.clone().expect("the island asks");
    assert_eq!(ask.kind, model::AskKind::Break);
    assert_eq!(ask.buttons, ["Start now", "Snooze 10 min"]);
    assert!(matches!(rx.borrow().live, Some(model::Live::Break(_))));
    // Snooze.
    answer(&mut app, ask.id, 1);
    assert!(rx.borrow().ask.is_none());
    assert!(!app.eyes.timer.break_active);
    assert_eq!(app.eyes.timer.remaining_secs(), 600);
    // Unanswered, the break starts once its time is up.
    app.eyes.timer.postpone_mins(1, soon());
    let _ = app.tick_eye_break();
    assert!(app.desktop_clock.note.is_some());
    app.desktop_clock.note = app
        .desktop_clock
        .note
        .map(|(id, _)| (id, Instant::now() - Duration::from_secs(1)));
    let _ = app.tick_eye_break();
    assert!(app.desktop_clock.note.is_none());
    assert!(app.eyes.popup_open, "the break's window");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_island_opens_its_settings_and_leaves_a_popup_alone() {
    use crate::app::{types::section, Modal};
    let (mut app, _rx, home) = island_app("island-settings");
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden);
    app.modal = Some(Modal::Discord);
    let generation = app.desktop_clock.generation;
    let _ = app.update(Msg::ClockEvent(generation, Event::Settings));
    assert_eq!(
        (app.tab, app.settings_section),
        (Tab::Settings, section::ISLAND)
    );
    assert!(!app.hidden, "its window is back");
    assert!(matches!(app.modal, Some(Modal::Discord)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_pill_says_when_focus_is_over() {
    use crate::app::focus::{Mode, TimerEvent};
    let (mut app, rx, home) = island_app("island-moment");
    app.focus.timer.mode = Mode::Sprint;
    app.focus.timer.sprint_min = 25;
    app.focus.timer.more(300.);
    assert_eq!(app.focus.timer.planned_min(), 30, "with what was put on it");
    let id = app.focus_moment(TimerEvent::SprintFinished, 30).unwrap();
    app.sync_clock();
    let said = rx.borrow().moments.clone();
    assert_eq!((said.len(), said[0].id), (1, id));
    assert_eq!(said[0].detail, "30 minutes");
    // Not with the timer's switch off: the notification says it all.
    app.c.desktop_clock.tools.focus = false;
    assert_eq!(app.focus_moment(TimerEvent::PomodoroFinished, 25), None);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn share_offers_ask_in_the_island() {
    use sauron::share::ShareEvent;
    let (mut app, rx, home) = island_app("island-share");
    let _ = app.update(Msg::ShareToggleReceive(true));
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 4,
        peer_host: "e1r3p2".into(),
        peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
        name: "report.pdf".into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 2_400_000,
        resume_id: None,
        paired: false,
    }));
    let ask = rx.borrow().ask.clone().expect("the island asks");
    assert_eq!(ask.kind, model::AskKind::Share);
    assert_eq!(ask.title, "e1r3p2 wants to send you a file");
    assert!(ask.body.starts_with("report.pdf"));
    assert_eq!(ask.buttons, ["Accept", "Decline"]);
    // Its progress once it comes.
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferState {
        id: 4,
        state: sauron::share::TransferState::Active {
            done_bytes: 1_200_000,
            bytes_per_sec: 1,
        },
    }));
    assert!(rx.borrow().ask.is_none());
    let half = model::Live::Transfer {
        id: 4,
        sent: false,
        percent: 50,
    };
    assert_eq!(rx.borrow().live, Some(half));
    let last = |rx: &watch::Receiver<Frame>| rx.borrow().moments.last().cloned().unwrap();
    assert_eq!(last(&rx).title, "Receiving");
    assert_eq!(last(&rx).detail, "report.pdf from e1r3p2");
    // It's here: the pill says so.
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
        id: 4,
        saved_to: None,
        received_text: None,
    }));
    assert_eq!(rx.borrow().live, None);
    assert_eq!(last(&rx).title, "Received");
    assert_eq!(last(&rx).kind, moment::Kind::Arrived { sent: false });
    std::fs::remove_dir_all(home).unwrap();
}

/// Accept pressed on the island, with Sauron's window hidden on Home.
/// Returns whether the offer was taken, the page and whether the window
/// is still hidden.
fn accept_on_the_island(name: &str, is_text: bool, vault_locked: bool) -> (bool, Tab, bool) {
    use sauron::share::{ShareCmd, ShareEvent};
    let (mut app, rx, home) = island_app(name);
    app.c.share_save_dir = Some(home.clone());
    app.c.share_encrypt_vault = vault_locked;
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));
    let _ = app.update(Msg::ShareToggleReceive(true));
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 4,
        peer_host: "e1r3p2".into(),
        peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
        name: "report.pdf".into(),
        is_dir: false,
        is_text,
        file_count: 1,
        total_bytes: 2_400,
        resume_id: None,
        paired: false,
    }));
    assert!(app.hidden && app.tab == Tab::Home);
    let ask = rx.borrow().ask.clone().expect("the island asks");
    answer(&mut app, ask.id, 0);
    let mut taken = false;
    while let Ok(cmd) = cmd_rx.try_recv() {
        taken |= matches!(cmd, ShareCmd::Accept { id: 4, .. });
    }
    // Taken, it's no longer offered.
    assert_eq!(app.share.pending_offers(), usize::from(!taken));
    let end = (taken, app.tab, app.hidden);
    std::fs::remove_dir_all(home).unwrap();
    end
}

#[test]
fn accepting_on_the_island_opens_share_only_when_the_offer_cant_be_taken() {
    let in_place = (true, Tab::Home, true);
    assert_eq!(accept_on_the_island("island-file", false, false), in_place);
    assert_eq!(accept_on_the_island("island-text", true, false), in_place);
    let locked = accept_on_the_island("island-locked", false, true);
    assert_eq!(locked, (false, Tab::Share, false));
}

#[test]
fn an_expired_attendo_session_asks_once_in_the_island() {
    use crate::app::attendo::{Command, Failure, Status};
    let (mut app, rx, home) = island_app("island-attendo");
    app.c.desktop_clock.attendo_linked = true;
    app.attendo.view.linked = true;
    let expired = || {
        Msg::AttendoResult(Err(Failure {
            status: Status::Login,
            detail: None,
        }))
    };
    let _ = app.update(expired());
    let ask = rx.borrow().ask.clone().expect("the island asks");
    assert_eq!(ask.kind, model::AskKind::Attendo);
    assert_eq!(ask.buttons, ["Sign in", "Later"]);
    // Later: it's gone, and the same session never asks again; the
    // Today card still offers it.
    answer(&mut app, ask.id, 1);
    let _ = app.update(expired());
    assert!(rx.borrow().ask.is_none());
    assert!(rx.borrow().attendo.needs_sign_in());
    assert_eq!(app.attendo.view.command(), Command::SignIn);
    // Signed in from another page meanwhile: nothing left to ask.
    app.attendo.told = false;
    let _ = app.update(expired());
    assert!(rx.borrow().ask.is_some());
    app.attendo.view.status = Status::Ready;
    app.sync_clock();
    assert!(rx.borrow().ask.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn hours_that_cannot_be_saved_are_said_once_each_way() {
    use sauron::logtime::{watcher::ShutdownHandle, Saving};
    let (mut app, rx, home) = island_app("island-space");
    let went = |app: &mut App, saving| {
        let mut snap = app.logtime.snap.clone();
        snap.saving = saving;
        let handle = ShutdownHandle::noop_for_tests();
        let _ = app.update(Msg::LogTimeUpdated(Box::new(snap), handle));
    };
    went(&mut app, Saving::Low);
    let ask = rx.borrow().ask.clone().expect("the island says so");
    assert_eq!(ask.kind, model::AskKind::Space);
    assert_eq!(ask.title, "Your home folder is almost full");
    // OK: not again for the same thing, but again once hours are lost.
    answer(&mut app, ask.id, 1);
    went(&mut app, Saving::Low);
    assert!(rx.borrow().ask.is_none());
    went(&mut app, Saving::Full);
    let ask = rx.borrow().ask.clone().expect("it got worse");
    assert_eq!(ask.title, "Your hours aren't being saved");
    // Room again: it goes by itself, and may come back.
    went(&mut app, Saving::Fine);
    assert!(rx.borrow().ask.is_none());
    assert!(app.space_text().is_none());
    let _ = app.update(Msg::LogTimeNotKept);
    assert!(rx.borrow().ask.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn live_link_tracks_lock_background_day_selection_and_disable() {
    let (mut app, home) = test_app("clock-test", |_| {});
    let rx = link(&mut app);
    let generation = app.desktop_clock.generation;
    let _ = app.update(Msg::SetTheme(ThemeMode::Light));
    assert!(rx.borrow().light);
    let _ = app.update(Msg::SetTheme(ThemeMode::Dark));
    assert!(!rx.borrow().light);
    let _ = app.update(Msg::SetTheme(ThemeMode::System));
    let _ = app.update(Msg::SystemThemeChanged(iced::theme::Mode::Light));
    assert!(rx.borrow().light);
    let _ = app.update(Msg::SystemThemeChanged(iced::theme::Mode::Dark));
    assert!(!rx.borrow().light);
    // Archived startup totals are never projected.
    assert!(rx.borrow().sample.is_none());
    let snapshot = |locked| {
        Msg::LogTimeUpdated(
            Box::new(Snapshot {
                as_of: chrono::Local::now().timestamp(),
                currently_locked: locked,
                current_session: "live".into(),
                today_weekday: 4,
                today_secs: 120,
                ..Default::default()
            }),
            ShutdownHandle::noop_for_tests(),
        )
    };
    let _ = app.update(snapshot(false));
    let _ = app.update(Msg::Background);
    assert_eq!(rx.borrow().sample.unwrap().today, 4);
    let _ = app.update(Msg::LogTimeSetWeekStart(6));
    assert_eq!(rx.borrow().sample.unwrap().today, 5);
    let _ = app.update(snapshot(true));
    assert!(rx.borrow().sample.is_none());
    let _ = app.update(snapshot(false));
    assert!(rx.borrow().sample.is_some());
    let _ = app.update(Msg::Clock(Change::Enable(false)));
    assert!(rx.has_changed().is_err());
    let _ = app.update(Msg::Clock(Change::Enable(true)));
    let _ = app.update(Msg::ClockEvent(generation, Event::Change(Change::Goal(30))));
    assert_eq!(app.c.desktop_clock.weekly_goal_mins, 1800);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn gnome_s_animation_setting_reaches_the_island() {
    use crate::app::system::DesktopLook;
    let (mut app, rx, home) = island_app("island-calm");
    assert!(rx.borrow().prefs.motion, "GNOME isn't read in tests");
    for calm in [true, false] {
        let theme = ThemeMode::Dark;
        let _ = app.update(Msg::DesktopLook(DesktopLook { theme, calm }));
        assert_eq!(rx.borrow().prefs.motion, !calm);
    }
    std::fs::remove_dir_all(home).unwrap();
}

/// A Monitor alert that waits for an answer, on the island.
fn mic_alert(app: &mut App) {
    let mic = sauron::devices::Device::Microphone;
    let _ = app.raise(crate::app::Modal::Device(mic, "firefox is using it".into()));
    app.sync_clock();
}

#[test]
fn the_eye_break_note_has_its_own_window_while_an_alert_has_the_island() {
    use crate::eye_popup::WarningChoice;
    let (mut app, rx, home) = island_app("island-alert-eyes");
    app.c.eye_comfort.reminder_enabled = true;
    app.logtime.snap.currently_locked = false;
    let kind = || rx.borrow().ask.as_ref().map(|a| a.kind);
    // The alert is there before the note, or comes while it's up.
    for note_first in [false, true] {
        if !note_first {
            mic_alert(&mut app);
        }
        let soon = Instant::now() - Duration::from_secs(35);
        app.eyes.timer.postpone_mins(1, soon);
        let _ = app.update(Msg::Tick);
        assert_eq!(app.eyes.popup_open, !note_first);
        if note_first {
            assert_eq!(kind(), Some(model::AskKind::Break));
            mic_alert(&mut app);
            assert_eq!(kind(), Some(model::AskKind::Alert));
            let _ = app.update(Msg::Tick);
        }
        assert!(app.eyes.popup_open, "the note's own window");
        assert!(app.desktop_clock.note.is_none(), "asked once");
        // The window closed, the island is back with the alert alone.
        let _ = app.update(Msg::EyeWarningClosed(Ok(WarningChoice::Snooze(10))));
        assert_eq!(app.eyes.timer.remaining_secs(), 600);
        assert_eq!(kind(), Some(model::AskKind::Alert));
        let id = rx.borrow().ask.as_ref().unwrap().id;
        answer(&mut app, id, 0);
        assert_eq!(kind(), None);
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_share_offer_is_notified_while_an_alert_has_the_island() {
    use sauron::share::{ShareEvent, TransferState};
    let (mut app, rx, home) = island_app("island-alert-share");
    let _ = app.update(Msg::ShareToggleReceive(true));
    app.focused = false;
    let offer = |app: &mut App, id| {
        app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
            id,
            peer_host: "e1r3p2".into(),
            peer_ip: std::net::IpAddr::from([10, 11, 1, 2]),
            name: "report.pdf".into(),
            is_dir: false,
            is_text: false,
            file_count: 1,
            total_bytes: 2_400_000,
            resume_id: None,
            paired: false,
        }))
        .units()
    };
    assert_eq!(offer(&mut app, 1), 0, "the island asks");
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferState {
        id: 1,
        state: TransferState::Cancelled,
    }));
    mic_alert(&mut app);
    // Whether the island or GNOME shows the notifications.
    for (id, notes) in [(2, true), (3, false)] {
        app.c.desktop_clock.notifications = notes;
        assert_eq!(offer(&mut app, id), 1, "a notification");
    }
    // The alert answered: the island takes the offer's answer.
    let alert = rx.borrow().ask.as_ref().unwrap().id;
    answer(&mut app, alert, 0);
    assert_eq!(
        rx.borrow().ask.as_ref().unwrap().kind,
        model::AskKind::Share
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_the_island_never_got_to_say_is_notified_once() {
    use crate::app::attendo::{Failure, Status};
    use sauron::logtime::Saving;
    let low = |app: &mut App| {
        let mut snap = app.logtime.snap.clone();
        snap.saving = Saving::Low;
        let handle = ShutdownHandle::noop_for_tests();
        app.update(Msg::LogTimeUpdated(Box::new(snap), handle))
            .units()
    };
    let expired = |app: &mut App| {
        app.attendo.view.linked = true;
        let _ = app.update(Msg::AttendoResult(Err(Failure {
            status: Status::Login,
            detail: None,
        })));
    };
    let failed = |app: &mut App| {
        let why = Event::Failed("no X11".into());
        app.update(Msg::ClockEvent(app.desktop_clock.generation, why))
            .units()
    };
    // Its thread fails before it was up.
    let (mut app, home) = test_app("island-unsaid-start", |c| c.desktop_clock.enabled = true);
    assert_eq!(low(&mut app), 0, "kept for the island");
    assert_eq!(failed(&mut app), 1);
    assert_eq!(low(&mut app), 0, "said once");
    std::fs::remove_dir_all(home).unwrap();
    // It fails, or is turned off, with both unanswered.
    for off in [false, true] {
        let (mut app, _rx, home) = island_app(&format!("island-unsaid-{off}"));
        low(&mut app);
        expired(&mut app);
        assert!(app.desktop_clock.space.is_some() && app.desktop_clock.sign_in.is_some());
        let told = if off {
            app.update(Msg::Clock(Change::Enable(false))).units()
        } else {
            failed(&mut app)
        };
        assert_eq!(told, 2);
        assert_eq!(low(&mut app), 0, "said once");
        // Nor does the island say it again, back on.
        let rx = link(&mut app);
        assert!(rx.borrow().ask.is_none());
        std::fs::remove_dir_all(home).unwrap();
    }
}

/// A tour the person closes hands over to the island, which lights up where
/// it sits. One that only makes way for something else says nothing.
#[test]
fn the_island_lights_up_only_after_a_tour_the_person_closed() {
    use crate::app::{welcome::Welcome, Modal};
    let (mut app, _rx, home) = island_app("tour-hands-over");
    let mut told = |end: fn(&mut App)| {
        app.desktop_clock.moments.clear();
        app.modal = None;
        app.welcome = Some(Welcome::news(true));
        end(&mut app);
        assert!(app.welcome.is_none());
        let here = |m: &moment::Moment| m.kind == moment::Kind::Here;
        app.desktop_clock.moments.iter().any(here)
    };
    assert!(told(|app| {
        app.system_calm = true;
        let _ = app.update(Msg::WelcomeDone);
    }));
    assert!(told(|app| {
        let long_ago = Instant::now().checked_sub(Duration::from_secs(60));
        app.welcome.as_mut().unwrap().leaving = long_ago;
        app.drop_left_welcome();
    }));
    assert!(!told(|app| app.open(Modal::Discord)));
    assert!(!told(App::end_news));
    std::fs::remove_dir_all(home).unwrap();
}

/// Slid or clicked on the island's pill, Eyes changes as on its page, and
/// the island hears it back.
#[test]
fn the_island_s_pill_dims_the_screen_and_turns_breaks_on() {
    use super::{Event, EyesCmd};
    let (mut app, home) = test_app("eyes-island", |c| {
        c.eye_comfort.dim_enabled = false;
        c.eye_comfort.reminder_enabled = false;
        c.eye_comfort.tint = sauron::eye_comfort::EyeTint::Neutral;
    });
    // As the island says it.
    let _ = app.clock_event(Event::Eyes(EyesCmd::Dim {
        on: true,
        level: 60,
    }));
    let e = app.island_eyes();
    assert_eq!((e.dim, e.level, e.tint, e.next), (true, 60, None, None));
    assert!(app.c.eye_comfort.overlay_argb().is_some());
    // Slid to nothing: off, and the level it goes back to is kept.
    let _ = app.eyes_from_island(EyesCmd::Dim {
        on: false,
        level: 60,
    });
    let e = app.island_eyes();
    assert_eq!((e.dim, e.level), (false, 60));
    assert!(app.c.eye_comfort.overlay_argb().is_none());
    let _ = app.update(Msg::EyeTint(sauron::eye_comfort::EyeTint::CoolBlue));
    assert_eq!(app.island_eyes().tint, Some((0x4a, 0x90, 0xe2)));
    // Breaks: on, counting down whole minutes; asked for again, the
    // countdown goes on.
    let _ = app.eyes_from_island(EyesCmd::Breaks(true));
    let next = app.island_eyes().next.unwrap();
    assert_eq!((next.mins, next.done), (20, 0));
    app.eyes.timer.postpone_mins(5, std::time::Instant::now());
    let _ = app.eyes_from_island(EyesCmd::Breaks(true));
    assert_eq!(app.island_eyes().next.unwrap().mins, 5);
    let _ = app.eyes_from_island(EyesCmd::Breaks(false));
    assert!(app.island_eyes().next.is_none());
    let _ = std::fs::remove_dir_all(home);
}

/// The pill says once that it dims the screen: the first time that's on,
/// where it can be slid, and never to someone who did.
#[test]
fn the_pill_says_once_that_it_can_be_slid() {
    use super::EyesCmd;
    let told = |app: &App| {
        let slides = |m: &&moment::Moment| m.kind == moment::Kind::Slides;
        app.desktop_clock.moments.iter().filter(slides).count()
    };
    let (mut app, _rx, home) = island_app("teaches-slider");
    let tick = |app: &mut App| drop(app.tick_eye_break());
    app.c.eye_comfort.dim_enabled = false;
    app.c.eye_comfort.reminder_enabled = false;
    tick(&mut app);
    assert_eq!(told(&app), 0, "nothing to dim");
    // Not off the top bar, nor under the hand that slides the light.
    app.c.eye_comfort.dim_enabled = true;
    app.c.desktop_clock.docked = false;
    tick(&mut app);
    app.c.desktop_clock.docked = true;
    app.eyes.held = true;
    tick(&mut app);
    assert!(told(&app) == 0 && !app.c.eye_slider_seen);
    app.eyes.held = false;
    tick(&mut app);
    tick(&mut app);
    assert!(told(&app) == 1 && !app.c.eye_slider_seen);
    // It never could: again, later. It did: never again.
    let long_ago = || Instant::now().checked_sub(Duration::from_secs(400));
    app.desktop_clock.moments.clear();
    app.eyes.taught = long_ago();
    tick(&mut app);
    assert_eq!(told(&app), 1);
    let _ = app.eyes_from_island(EyesCmd::Known);
    app.eyes.taught = long_ago();
    tick(&mut app);
    assert!(told(&app) == 1 && app.c.eye_slider_seen);
    // Not while the island asks something.
    app.desktop_clock.moments.clear();
    app.c.eye_slider_seen = false;
    app.eyes.taught = long_ago();
    assert!(app.island_note() && !app.pill_can_teach());
    app.teach_slider_once();
    assert_eq!(told(&app), 0);
    app.desktop_clock.note = None;
    // Slid before it was said: known.
    app.desktop_clock.moments.clear();
    app.c.eye_slider_seen = false;
    app.eyes.taught = None;
    let _ = app.eyes_from_island(EyesCmd::Dim {
        on: true,
        level: 30,
    });
    tick(&mut app);
    assert!(told(&app) == 0 && app.c.eye_slider_seen);
    app.c.save_atomic(&app.p).unwrap();
    let saved = sauron::config::Config::load(&app.p);
    assert!(saved.is_ok_and(|c| c.eye_slider_seen));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn while_the_island_waits_for_a_display_hours_are_told_elsewhere() {
    use sauron::logtime::{watcher::ShutdownHandle, Saving};
    let (mut app, _rx, home) = island_app("island-waits-space");
    let clock = |app: &mut App, e| {
        let generation = app.desktop_clock.generation;
        let _ = app.update(Msg::ClockEvent(generation, e));
    };
    clock(&mut app, Event::Waiting("no display".into()));
    let mut snap = app.logtime.snap.clone();
    snap.saving = Saving::Full;
    let handle = ShutdownHandle::noop_for_tests();
    let _ = app.update(Msg::LogTimeUpdated(Box::new(snap), handle));
    assert!(app.desktop_clock.space.is_none());
    // It says itself whether it still waits.
    clock(&mut app, Event::Shown(false));
    assert!(app.desktop_clock.waiting.is_none());
    std::fs::remove_dir_all(home).unwrap();
}
