//! The intro and What's new: when each opens, and what it makes way for.

use super::*;

#[test]
fn the_intro_shows_whats_coming_after_the_tools_and_before_the_notice() {
    use super::welcome::{Step, Welcome};
    let (mut app, home) = home_app("intro");
    for island in [true, false] {
        let intro = Welcome::intro(island);
        assert_eq!(intro.steps.contains(&Step::Island), island);
        let last = intro.last();
        app.welcome = Some(intro);
        // Every step draws, going forward and back.
        for _ in 0..last {
            let _ = app.view();
            let _ = app.update(Msg::WelcomeNext);
        }
        let _ = app.view();
        let on = |app: &App| {
            let w = app.welcome.as_ref().unwrap();
            w.at(w.step)
        };
        assert_eq!(on(&app), Step::Notice, "the closing notice stays last");
        let _ = app.update(Msg::WelcomeBack);
        assert_eq!(on(&app), Step::Coming);
        let _ = app.view();
        // Skip leads to the notice, which has to be accepted.
        let _ = app.update(Msg::WelcomeBack);
        let _ = app.update(Msg::WelcomeDone);
        assert_eq!(on(&app), Step::Notice);
        let _ = app.update(Msg::WelcomeDone);
        assert!(app.welcome.as_ref().is_some_and(|w| w.leaving.is_none()));
        assert!(!app.c.notice_accepted);
    }
    // Someone who only needs to accept the notice lands on it, not on the ideas.
    let only = Welcome::notice_only();
    assert_eq!(only.at(only.step), Step::Notice);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn whats_new_opens_once_after_an_update_and_waits_for_a_popup() {
    use super::welcome::Step;
    let (mut app, home) = updated_app("news-once");
    // The unlock prompt comes first, and a hidden window sees nothing.
    app.modal = Some(Modal::Discord);
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none());
    app.modal = None;
    app.hidden = true;
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none());
    app.hidden = false;
    let _ = app.update(Msg::Frame);
    let tour = app.welcome.as_ref().expect("What's new");
    assert!(tour.news);
    assert_eq!(tour.counted() as usize, tour.steps.len());
    // Every step draws; Next on the last one changes nothing.
    for _ in 0..4 {
        let _ = app.view();
        let _ = app.update(Msg::WelcomeNext);
    }
    let w = app.welcome.as_ref().unwrap();
    assert_eq!(w.at(w.step), Step::NewAttendo);
    // Done closes it, with nothing to accept, and it's remembered.
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.welcome.is_none());
    assert!(!Config::load(&app.p).unwrap().news_unseen());
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none(), "once");
    // Settings shows it again.
    let _ = app.update(Msg::ShowNews);
    assert!(app.welcome.as_ref().is_some_and(|w| w.news));
    let _ = app.update(Msg::Close);
    assert!(app.welcome.is_none(), "Esc closes it");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn whats_new_leads_to_the_island_s_settings_but_the_intro_cannot_be_left_by_it() {
    use super::welcome::Welcome;
    use crate::app::types::section::ISLAND;
    let (mut app, home) = updated_app("news-island");
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_some());
    let _ = app.update(Msg::WelcomeIsland);
    assert!(app.welcome.is_none());
    assert_eq!((app.tab, app.settings_section), (Tab::Settings, ISLAND));
    assert!(!app.c.news_unseen());
    app.welcome = Some(Welcome::intro(true));
    let _ = app.update(Msg::WelcomeIsland);
    assert!(app.welcome.is_some(), "its notice comes first");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn someone_new_sees_the_intro_and_not_whats_new_after_it() {
    use super::welcome::Welcome;
    let (mut app, home) = updated_app("news-new");
    (app.c.welcome_seen, app.c.notice_accepted) = (false, false);
    app.c.beta_intro_revision = 0;
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none(), "the intro isn't done");
    let mut intro = Welcome::intro(true);
    (intro.step, intro.agreed) = (intro.last(), true);
    app.welcome = Some(intro);
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.welcome.is_none() && !app.c.news_unseen());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn someone_who_only_had_the_notice_left_sees_whats_new_next() {
    use super::welcome::Welcome;
    let (mut app, home) = updated_app("news-after-notice");
    app.c.notice_accepted = false;
    let mut notice = Welcome::notice_only();
    notice.agreed = true;
    app.welcome = Some(notice);
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.c.notice_accepted);
    assert!(app.welcome.as_ref().is_some_and(|w| w.news));
    std::fs::remove_dir_all(home).unwrap();
}

/// Left open behind other windows, What's new keeps nothing from the
/// person: not the island, not a page or a password they're asked for.
#[test]
fn whats_new_makes_way_for_anything_asked_for() {
    let (mut app, home) = updated_app("news-way");
    let _ = app.update(Msg::Frame);
    assert!(app.toured());
    app.focused = false;
    assert!(app.welcome.is_some() && !app.toured(), "the island is back");
    // A sheet: shown, and the tour comes again after it.
    app.open(Modal::Discord);
    assert!(app.welcome.is_none() && app.c.news_unseen());
    app.focused = true;
    let _ = app.update(Msg::Close);
    assert!(app.welcome.is_some());
    // Its window closed: seen.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden && app.welcome.is_none() && !app.c.news_unseen());
    // The intro stays: its notice has to be accepted.
    app.welcome = Some(super::welcome::Welcome::intro(true));
    app.end_news();
    assert!(app.toured());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn whats_new_left_behind_does_not_stop_attendo_or_cover_settings() {
    let (mut app, home) = updated_app("news-behind");
    let _ = app.update(Msg::Frame);
    app.c.desktop_clock.attendo_linked = true;
    let refresh = || Msg::Attendo(crate::app::attendo::Command::Refresh);
    let _ = app.update(refresh());
    assert!(!app.attendo.view.busy(), "not under the tour");
    app.focused = false;
    let _ = app.update(refresh());
    assert!(app.welcome.is_some() && app.attendo.view.busy());
    // Settings asked for, by a second launch: shown, not the tour.
    let _ = app.update(Msg::ShowSettings);
    assert!(app.welcome.is_none() && app.tab == Tab::Settings);
    std::fs::remove_dir_all(home).unwrap();
}

/// Words only this step shows.
fn heading(step: super::welcome::Step) -> &'static str {
    use super::welcome::Step::*;
    match step {
        Beta => "Welcome to Sauron.",
        Community => "Built by the community,\nfor the community.",
        Island => "It all happens up here.",
        LogTime => "Know your log time.",
        Share => "Send files straight to another post.",
        Monitor => "Know what touches your session.",
        Vault => "Lock your folders and browser.",
        Coming => "This is just the start.",
        Notice => "You shape what's next.",
        NewIsland => "Meet the island.",
        NewMessages => "Messages and music, right there.",
        NewAttendo => "Your week, as Attendo counts it.",
    }
}

/// Drawn for real, the pictures beside the tools included, in a window
/// `width` wide, still and halfway through arriving. What the pictures look
/// like isn't checked, only that nothing panics and the words are the step's.
fn every_step_draws_at(width: f32) {
    use super::welcome::{Step, Welcome};
    const TICK: &str = "Tick the box above to get started.";
    let mut renderer = headless_renderer();
    let (mut app, home) = calm_app(&format!("tours-draw-{width}"));
    let mut draws = |tour: fn(bool) -> Welcome, island: bool, step: Step, agreed: bool| {
        for calm in [true, false] {
            app.window_size = iced::Size::new(width, 700.);
            app.system_calm = calm;
            let mut w = tour(island);
            w.step = w.steps.iter().position(|s| *s == step).unwrap() as u8;
            w.agreed = agreed;
            w.start -= Duration::from_secs(3);
            w.step_at -= Duration::from_millis(600);
            app.welcome = Some(w);
            let picture = window_pixels(&app, &mut renderer, app.window_size);
            let blank = picture.chunks(4).all(|pixel| pixel == &picture[..4]);
            assert!(!blank, "{step:?} at {width} is blank");
            if calm {
                let texts = window_texts(&app, app.window_size);
                let says = |text: &str| texts.iter().any(|t| t == text);
                assert!(says(heading(step)), "{step:?} at {width}: {texts:?}");
                assert_eq!(says(TICK), step == Step::Notice && !agreed);
            }
        }
    };
    for tour in [Welcome::intro, Welcome::news] {
        for step in tour(true).steps {
            draws(tour, true, step, false);
        }
    }
    // Without the island, these two show the week instead.
    draws(Welcome::intro, false, Step::LogTime, false);
    draws(Welcome::news, false, Step::NewAttendo, false);
    draws(Welcome::intro, true, Step::Notice, true);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn every_step_of_the_tours_draws_in_a_narrow_window() {
    every_step_draws_at(820.);
}

#[test]
fn every_step_of_the_tours_draws_in_a_wide_window() {
    every_step_draws_at(1100.);
}
