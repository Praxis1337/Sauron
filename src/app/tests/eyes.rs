//! Eyes Comfort: the controls, the coat and the 20-20-20 break.

use super::*;

#[test]
fn eyes_comfort_controls_update_state_and_render_both_home_and_eyes_tab() {
    let home = std::env::temp_dir().join(format!(
        "sauron-eyes-ui-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Home));

    // Home slider turns dimming on and adjusts level cleanly.
    let _ = app.update(Msg::EyeDimLevel(40));
    assert!(app.c.eye_comfort.dim_enabled);
    assert_eq!(app.c.eye_comfort.dim_level, 40);
    let _ = app.view();

    // Switch to Eyes tab, change tint, toggle 20-20-20 reminder, switch to 30m, open info sheet.
    let _ = app.update(Msg::Tab(Tab::Eyes));
    let _ = app.update(Msg::EyeTint(sauron::eye_comfort::EyeTint::CoolBlue));
    let _ = app.update(Msg::EyeTintStrength(50));
    let _ = app.update(Msg::EyeReminderToggle(true));
    let _ = app.update(Msg::EyeInterval(30));
    assert_eq!(app.eyes.timer.interval_mins(), 30);
    assert_eq!(app.eyes.timer.remaining_secs(), 1800);
    let _ = app.view();

    let _ = app.update(Msg::EyeShowInfo);
    assert!(matches!(app.modal, Some(Modal::EyeRuleInfo)));
    let _ = app.view();
    let _ = app.update(Msg::Close);

    // Postponing updates remaining seconds cleanly.
    let _ = app.update(Msg::EyePostpone(40));
    assert_eq!(app.eyes.timer.remaining_secs(), 2400);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn eyes_coat_switch_badge_and_break_window_stay_consistent() {
    use sauron::eye_comfort::EyeTint;
    let home = std::env::temp_dir().join(format!(
        "sauron-eyes-fixes-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));

    // Home's slider at 0 turns the coat off, even with a tint picked.
    let _ = app.update(Msg::EyeTint(EyeTint::WarmAmber));
    let _ = app.update(Msg::EyeTintStrength(60));
    let _ = app.update(Msg::EyeDimLevel(40));
    assert!(app.c.eye_comfort.dim_enabled);
    let _ = app.update(Msg::EyeDimLevel(0));
    assert!(!app.c.eye_comfort.dim_enabled);
    assert!(app.c.eye_comfort.overlay_argb().is_none());

    // "On" but drawing nothing never sticks: the switch follows the badge.
    app.c.eye_comfort.dim_enabled = true;
    app.c.eye_comfort.dim_level = 0;
    let _ = app.update(Msg::EyeTintStrength(0));
    assert!(!app.c.eye_comfort.dim_enabled);
    assert_eq!(app.c.eye_comfort.effective_opacity_pct(), 0);

    // One break window at a time: postponing while it's open doesn't let a
    // second one open.
    let _ = app.update(Msg::EyeReminderToggle(true));
    let _ = app.update(Msg::EyeTakeBreakNow);
    assert!(app.eyes.popup_open && app.eyes.timer.break_active);
    let _ = app.update(Msg::EyePostpone(30));
    assert!(!app.eyes.timer.break_active);
    let _ = app.update(Msg::EyeTakeBreakNow);
    assert!(
        !app.eyes.timer.break_active,
        "a second break window must not open"
    );
    let _ = app.update(Msg::EyeBreakClosed(Ok(
        crate::eye_popup::EyeBreakChoice::Done,
    )));
    assert!(!app.eyes.popup_open);
    let _ = app.update(Msg::EyeTakeBreakNow);
    assert!(app.eyes.popup_open);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_note_comes_30_s_before_the_break_and_can_snooze_or_start_it() {
    use crate::eye_popup::WarningChoice;
    use std::time::Duration;
    let home = std::env::temp_dir().join(format!(
        "sauron-eyes-warn-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Eyes));
    app.c.eye_comfort.reminder_enabled = true;
    app.logtime.snap.currently_locked = false;

    // 35 s into a 1-minute countdown: 25 s left, so the note shows (once),
    // and the countdown waits on it.
    let soon = || std::time::Instant::now() - Duration::from_secs(35);
    app.eyes.timer.postpone_mins(1, soon());
    let _ = app.tick_eye_break();
    assert!(app.eyes.popup_open && app.eyes.timer.break_active);
    let waiting = app.eyes.timer.remaining_secs();
    let _ = app.tick_eye_break();
    assert_eq!(
        app.eyes.timer.remaining_secs(),
        waiting,
        "it waits on the note"
    );
    let _ = app.view();

    // "Snooze 10 min".
    let _ = app.update(Msg::EyeWarningClosed(Ok(WarningChoice::Snooze(10))));
    assert!(!app.eyes.popup_open && !app.eyes.timer.break_active);
    assert_eq!(app.eyes.timer.remaining_secs(), 600);

    // Time's up (or "Start now"): the break window opens.
    app.eyes.timer.postpone_mins(1, soon());
    let _ = app.tick_eye_break();
    assert!(app.eyes.popup_open);
    let _ = app.update(Msg::EyeWarningClosed(Ok(WarningChoice::Start)));
    assert!(app.eyes.popup_open && app.eyes.timer.break_active);
    let _ = app.update(Msg::EyeBreakClosed(Ok(
        crate::eye_popup::EyeBreakChoice::Done,
    )));
    assert!(!app.eyes.popup_open);
    assert_eq!(app.eyes.timer.remaining_secs(), 20 * 60);

    // Reminders turned off while the note was up: no break follows.
    app.eyes.timer.postpone_mins(1, soon());
    let _ = app.tick_eye_break();
    assert!(app.eyes.popup_open);
    app.c.eye_comfort.reminder_enabled = false;
    let _ = app.update(Msg::EyeWarningClosed(Ok(WarningChoice::Start)));
    assert!(!app.eyes.popup_open && !app.eyes.timer.break_active);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_postpone_from_the_page_outlives_the_break_window() {
    use crate::eye_popup::EyeBreakChoice as C;
    let (mut app, home) = home_app("eyes-postpone-in-break");
    app.logtime.snap.currently_locked = false;
    let _ = app.update(Msg::EyeReminderToggle(true));
    // The page pressed during the break, how its window closes, and the
    // minutes to the next one.
    for (pressed, closes, next) in [
        (Msg::Nothing, Ok(C::Done), 20),
        (Msg::EyePostpone(30), Ok(C::Done), 30),
        (Msg::EyePostpone(40), Err("it crashed".to_owned()), 40),
        (Msg::EyeResetTimer, Ok(C::Done), 20),
        // Later on the card itself, whatever the page said.
        (Msg::Nothing, Ok(C::Postpone(40)), 40),
        (Msg::EyePostpone(30), Ok(C::Postpone(10)), 10),
    ] {
        let _ = app.update(Msg::EyeTakeBreakNow);
        assert!(app.eyes.popup_open && app.eyes.timer.break_active);
        let _ = app.update(pressed);
        let _ = app.update(Msg::EyeBreakClosed(closes));
        assert!(!app.eyes.popup_open && !app.eyes.timer.break_active);
        assert_eq!(app.eyes.timer.remaining_secs(), next * 60);
    }
    std::fs::remove_dir_all(home).unwrap();
}
