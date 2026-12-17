//! Reduce motion: what still moves, and what stops.

use super::*;

#[test]
fn reduce_motion_stops_transition_frames_but_keeps_timed_ones() {
    let (mut app, home) = calm_app("calm-frames");
    assert!(app.calm());
    // A page change needs no frames: it's in place at once.
    let _ = app.update(Msg::Tab(Tab::Settings));
    assert!(!app.animating());
    // Without Reduce motion the same change slides.
    app.c.reduce_motion = Some(false);
    let _ = app.update(Msg::Tab(Tab::Monitor));
    assert!(app.animating());
    app.c.reduce_motion = Some(true);
    assert!(!app.animating());

    // The Ctrl page numbers still come up after their delay.
    app.side.ctrl_at = Some(Instant::now());
    assert!(app.animating());
    app.side.ctrl_at = Some(Instant::now() - Duration::from_millis(700));
    assert!(!app.animating());

    // A popup still waits for the page's picture, then needs a frame.
    app.open(Modal::ForgetFace);
    assert!(app.animating());
    app.opened = Instant::now() - Duration::from_secs(1);
    assert!(!app.animating());
    app.modal = None;
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn reduce_motion_stills_share_listening_and_phone_setup() {
    let (mut app, home) = calm_app("calm-still");
    app.focused = true;
    app.tab = Tab::Home;
    app.tab_changed = Instant::now() - Duration::from_secs(5);
    assert!(!app.animating());
    // Listening draws a still picture under Reduce motion: no frames.
    app.share.receiving = true;
    assert!(app.share.home_animating());
    assert!(!app.animating());
    app.c.reduce_motion = Some(false);
    assert!(app.animating());
    app.c.reduce_motion = Some(true);
    app.share.receiving = false;

    // The phone setup's pictures are still too, once the popup has shown.
    app.open(Modal::PhoneSetup(PhoneStep::Security));
    app.opened = Instant::now() - Duration::from_secs(1);
    assert!(!app.animating());
    app.c.reduce_motion = Some(false);
    assert!(app.animating());
    app.modal = None;
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn reduce_motion_keeps_a_lifted_note_opening_folders() {
    let (mut app, home) = calm_app("calm-drag");
    let _ = app.update(Msg::Tab(Tab::Notes));
    app.focus.mode_at = Instant::now() - Duration::from_secs(2);
    app.focus.note_drag = Some(crate::app::focus::NoteDrag {
        path: "a.md".into(),
        is_folder: false,
        start: None,
        at: iced::Point::ORIGIN,
        lifted: Some(Instant::now()),
        over: None,
        over_at: Instant::now(),
    });
    assert!(app.focus_animating(), "the held folder needs frames");
    app.focus.note_drag = None;
    // A fresh view switch is motion only.
    app.focus.mode_at = Instant::now();
    assert!(!app.focus_animating());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn reduce_motion_palette_shows_after_its_hold_and_closes_at_once() {
    let (mut app, home) = calm_app("calm-palette");
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette_showing());
    assert!(app.animating(), "a frame after the hold shows it");
    let _ = app.view();
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());
    assert!(app.palette_closing.is_none());
    assert!(!app.palette_showing());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn reduce_motion_closes_the_intro_without_blurring_it() {
    use super::welcome::Welcome;
    let (mut app, home) = calm_app("calm-intro");
    let mut w = Welcome::notice_only();
    w.agreed = true;
    app.welcome = Some(w);
    let _ = app.view();
    assert!(!app.animating(), "a still picture");
    let task = app.update(Msg::WelcomeDone);
    assert!(app.welcome.is_none());
    assert_eq!(task.units(), 0, "no screenshot to blur");
    assert!(app.c.notice_accepted);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn reduce_motion_home_widgets_land_in_place_and_saved_still_shows() {
    use sauron::home_layout::Widget;
    let (mut app, home) = calm_app("calm-home");
    let _ = app.update(Msg::HomeCustomize(true));
    let _ = app.update(Msg::HomePress(Widget::Focus));
    let _ = app.update(Msg::HomeMove(iced::Point::new(500., 300.)));
    let _ = app.update(Msg::HomeMove(iced::Point::new(-2000., -2000.)));
    let _ = app.update(Msg::HomeRelease);
    let s = app.c.ui.home.as_ref().unwrap().get(Widget::Focus).unwrap();
    assert_eq!((s.col, s.row), (0, 0), "moved");
    assert!(app.home.slides.is_empty(), "no slides");
    // "Layout saved" keeps its time on screen, then goes.
    let _ = app.update(Msg::HomeCustomize(false));
    assert!(app.home.saved_at.is_some());
    assert!(app.home_animating());
    let _ = app.view();
    app.home.saved_at = Some(Instant::now() - Duration::from_secs(3));
    assert!(!app.home_animating());
    std::fs::remove_dir_all(home).unwrap();
}

/// GNOME's animation setting reaches Reduce motion while the window is
/// hidden (the island follows `calm`), and focusing the window doesn't
/// read it again over what the background watch said.
#[test]
fn gnome_s_animation_setting_is_followed_while_the_window_is_hidden() {
    use crate::app::system::DesktopLook;
    use sauron::config::ThemeMode;
    let (mut app, home) = home_app("calm-follows-gnome");
    app.welcome = None;
    assert_eq!(app.c.reduce_motion, None);
    let _ = app.update(Msg::Background);
    assert!(!app.focused);
    assert!(!app.calm());
    let look = |calm| {
        Msg::DesktopLook(DesktopLook {
            theme: ThemeMode::Dark,
            calm,
        })
    };
    let _ = app.update(look(true));
    assert!(app.calm(), "followed while hidden");
    assert!(crate::app::view::calm(), "motion helpers too");
    let _ = app.update(Msg::WindowFocus(true));
    assert!(app.calm(), "focus keeps what the watch said");
    let _ = app.update(look(false));
    assert!(!app.calm());
    // The person's own choice wins over GNOME's.
    app.c.reduce_motion = Some(true);
    assert!(app.calm());
    std::fs::remove_dir_all(home).unwrap();
}
