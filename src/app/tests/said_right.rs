//! What pages say and offer matches how things are: the Vault's ways to
//! unlock, Monitor's count, Home's states, Eyes' numbers, Focus' board.

use super::headless::window_texts;
use super::support::calm_app;
use super::*;
use crate::app::update::focus::FocusMsg;
use crate::app::{UnlockHow, VaultPick};
use iced::Size;

/// Encrypted as far as pages can tell.
fn encrypted(app: &mut App, home: &std::path::Path, name: &str) -> PathBuf {
    let dir = home.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(dir.as_os_str().as_encoded_bytes());
    let place = app.p.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(place.join("cipher")).unwrap();
    std::fs::write(place.join("path"), dir.as_os_str().as_encoded_bytes()).unwrap();
    app.c.encrypt_dirs.push(dir.clone());
    dir
}

fn texts(app: &App) -> Vec<String> {
    window_texts(app, app.window_size)
}

fn says(app: &App, words: &str) -> bool {
    texts(app).iter().any(|t| t.contains(words))
}

#[test]
fn the_vault_offers_only_ways_that_are_set_up() {
    let (mut app, home) = calm_app("ways");
    app.window_size = Size::new(1180., 800.);
    let docs = encrypted(&mut app, &home, "Docs");
    app.tab = Tab::Vault;
    app.vault_selected = Some(VaultPick::Folder(docs.clone()));
    (app.phone_enrolled, app.face_enrolled) = (false, false);
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == "Unlock"), "{shown:?}");
    assert!(!says(&app, "phone") && !says(&app, "Use face") && !says(&app, "Use password"));
    // A phone: it comes first, and the password stays a click away.
    app.phone_enrolled = true;
    assert!(says(&app, "Unlock with phone") && says(&app, "Use password"));
    assert!(!says(&app, "Use face"));
    // What opened it last comes first.
    app.face_enrolled = true;
    app.opened_how.insert(docs.clone(), UnlockHow::Password);
    assert_eq!(
        app.unlock_ways(std::slice::from_ref(&docs)),
        [UnlockHow::Password, UnlockHow::Phone, UnlockHow::Face]
    );
    assert!(says(&app, "Unlock with password") && says(&app, "Use phone"));
    // Not once it's turned off.
    app.opened_how.insert(docs.clone(), UnlockHow::Phone);
    app.phone_enrolled = false;
    assert_eq!(
        app.unlock_ways(&[docs]),
        [UnlockHow::Face, UnlockHow::Password]
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_browser_open_in_part_can_be_locked() {
    let (mut app, home) = calm_app("partly");
    app.window_size = Size::new(1180., 800.);
    let a = encrypted(&mut app, &home, ".config/mozilla");
    encrypted(&mut app, &home, ".cache/mozilla");
    let browser = sauron::browsers::BROWSERS
        .iter()
        .find(|b| b.id == "firefox")
        .unwrap();
    app.browsers = vec![crate::app::types::BrowserInfo {
        browser,
        folders: app.c.encrypt_dirs.clone(),
        whole: true,
        size: None,
        icon: None,
    }];
    app.tab = Tab::Vault;
    app.vault_selected = Some(VaultPick::Browser("firefox"));
    app.open_dirs.insert(a);
    let shown = texts(&app);
    for word in ["Lock now", "Unlock the rest"] {
        assert!(shown.iter().any(|t| t == word), "{word}: {shown:?}");
    }
    // Its row and the panel beside it say the same.
    assert!(shown.iter().any(|t| t == "Partly open"));
    assert!(shown.iter().any(|t| t == "Part of it is still open."));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn every_page_shows_the_same_number_to_review() {
    use crate::app::view::Detector;
    let (mut app, home) = calm_app("review");
    app.window_size = Size::new(1180., 800.);
    app.tab = Tab::Monitor;
    app.alert("a viewer".into(), Detector::Vnc, &"a viewer".into());
    app.alert(
        "a picture".into(),
        Detector::Screenshots,
        &"a picture".into(),
    );
    assert!(says(&app, "2 things to review"));
    // Seen in one area: the other still waits.
    let _ = app.update(Msg::AckArea(0));
    assert_eq!((app.review, app.unseen), ([0, 0, 1], 1));
    assert!(says(&app, "1 thing to review"));
    // Gone to look from the alert: it's still marked where to look, and the
    // page never calls that quiet.
    app.alert = Some(Modal::Session("ssh".into()));
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Activity, None))));
    assert_eq!(app.to_review(), 1);
    app.modal = None;
    assert!(says(&app, "1 thing to review") && !says(&app, "All good on this post"));
    // Answered: only that one is seen. The picture taken while nobody was
    // looking still waits.
    app.alert("a login".into(), Detector::Sessions, &"a login".into());
    app.alert = Some(Modal::Session("ssh".into()));
    assert_eq!(app.review, [1, 0, 1]);
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    assert_eq!(app.review, [0, 0, 1]);
    // Inside Sauron, the same; gone to look, it stays marked.
    app.alert("a login".into(), Detector::Sessions, &"a login".into());
    app.modal = Some(Modal::Session("ssh".into()));
    let _ = app.update(Msg::ShowActivity);
    assert!(matches!(app.modal, Some(Modal::Status(Some(0)))) && app.review == [1, 0, 1]);
    app.modal = Some(Modal::Session("ssh".into()));
    let _ = app.update(Msg::Close);
    assert_eq!(app.review, [0, 0, 1]);
    // Dismissed all at once: nothing is left anywhere.
    app.alert = Some(Modal::Screenshot("xwd".into()));
    let _ = app.update(Msg::AlertClosed(Ok((
        crate::popup::Choice::DismissAll,
        None,
    ))));
    assert_eq!((app.review, app.unseen), ([0; 3], 0));
    assert!(says(&app, "All good on this post") && says(&app, "Nothing unusual right now."));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_area_says_how_it_is_now() {
    let (mut app, home) = calm_app("area");
    app.modal = Some(Modal::Status(Some(2)));
    // On screen for a while: its words are in.
    app.opened = Instant::now() - Duration::from_secs(1);
    assert!(says(&app, "Not in use"));
    assert!(!says(&app, "Checked just now"));
    app.camera_in_use = true;
    assert!(says(&app, "A program is using it now."));
    app.camera_in_use = false;
    app.c.auto_alert_modal = true;
    assert!(says(&app, "Sauron tells you if your camera"));
    app.c.auto_alert_modal = false;
    assert!(says(&app, "it shows here") && !says(&app, "Sauron tells you"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_waiting_update_does_not_keep_settings_redrawing() {
    let (mut app, home) = calm_app("update-glow");
    app.system_calm = false;
    app.focused = true;
    app.tab = Tab::Settings;
    app.settings_section = crate::app::types::section::GENERAL;
    app.update_release = Some(super::support::release(9));
    app.tab_changed = Instant::now();
    assert!(app.update_glow().1 && app.animating());
    let before = Instant::now() - Duration::from_secs(9);
    (app.tab_changed, app.section_changed) = (before, before);
    (app.update_anim_at, app.logtime.view_changed_at) = (before, before);
    app.update_release = None;
    assert!(!app.animating(), "nothing else moves");
    app.update_release = Some(super::support::release(9));
    assert_eq!(app.update_glow(), (1., false));
    assert!(!app.animating());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_focus_board_fits_unless_its_panel_was_asked_for() {
    let (mut app, home) = calm_app("board");
    app.tab = Tab::Focus;
    app.window_size = Size::new(980., 700.);
    assert!(
        !app.focus_side_open(),
        "folded: three columns need the room"
    );
    let _ = app.update(Msg::Flow(FocusMsg::Inspector(true)));
    assert!(app.focus_side_open(), "opened by hand, it stays");
    let _ = app.update(Msg::Flow(FocusMsg::Inspector(false)));
    app.window_size = Size::new(1600., 900.);
    assert!(!app.focus_side_open(), "folded by hand, it stays folded");
    let _ = app.update(Msg::Flow(FocusMsg::Inspector(true)));
    assert!(app.focus_side_open());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn eyes_shows_the_numbers_that_were_picked() {
    let (mut app, home) = calm_app("eyes-numbers");
    app.window_size = Size::new(1180., 900.);
    app.tab = Tab::Eyes;
    app.c.eye_comfort.dim_enabled = true;
    app.c.eye_comfort.dim_level = 25;
    app.c.eye_comfort.interval_mins = 40;
    app.c.eye_comfort.reminder_enabled = true;
    app.eyes.timer.set_interval(40, Instant::now());
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == "Dimmed 25%"), "{shown:?}");
    assert!(!shown.iter().any(|t| t.contains("19%")));
    assert!(says(&app, "40:00 to your break") && says(&app, "Every 40 minutes"));
    // The note before a break isn't the break yet.
    app.eyes.timer.reset(Instant::now());
    app.eyes.timer.break_active = true;
    assert!(says(&app, "Break soon") && says(&app, "Get ready to look far away."));
    app.eyes.timer.start_break();
    assert!(says(&app, "Look far away") && says(&app, "Your break is on."));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_and_log_time_agree_on_todays_session() {
    let (mut app, home) = calm_app("log-word");
    app.tab = Tab::Home;
    app.logtime.snap.today_first_start = None;
    app.logtime.snap.currently_locked = false;
    assert!(says(&app, "Waiting") && !says(&app, "Counting"));
    app.logtime.snap.today_first_start = Some(chrono::Local::now().timestamp());
    assert!(says(&app, "Counting"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_message_shows_once_at_the_bottom_and_a_saved_setting_says_nothing() {
    let (mut app, home) = calm_app("said");
    app.tab = Tab::Monitor;
    (app.focused, app.hidden) = (true, false);
    let _ = app.update(Msg::Toggle(crate::app::Switch::Monitoring, false));
    assert!(app.said.is_none(), "the switch itself shows it");
    app.notice = "Folder password changed.".into();
    let _ = app.update(Msg::Nothing);
    let count = |app: &App| {
        let shown = texts(app);
        shown
            .iter()
            .filter(|t| t.contains("password changed"))
            .count()
    };
    assert_eq!(count(&app), 1);
    // Under a popup it waits, and asks for no frames meanwhile.
    let old = Instant::now() - Duration::from_secs(60);
    app.system_calm = false;
    app.open(Modal::HowKept);
    (app.opened, app.tab_changed, app.section_changed) = (old, old, old);
    app.backdrop.since = Some(old);
    app.said.as_mut().unwrap().at = old;
    let _ = app.update(Msg::Frame);
    assert!(app
        .said
        .as_ref()
        .is_some_and(|said| said.waiting && !said.moving()));
    app.modal = None;
    let _ = app.update(Msg::Nothing);
    assert!(
        app.said.as_ref().is_some_and(|said| said.moving()),
        "in it comes"
    );
    app.system_calm = true;
    assert_eq!(count(&app), 1);
    // Then it goes by itself, focused or not, and can be said again.
    app.focused = false;
    app.said.as_mut().unwrap().at = old;
    let _ = app.update(Msg::Nothing);
    app.focused = true;
    assert_eq!(count(&app), 0);
    app.notice = "Folder password changed.".into();
    let _ = app.update(Msg::Nothing);
    assert_eq!(count(&app), 1);
    // Or when it was read.
    let _ = app.update(Msg::SaidSeen);
    assert!(app.said.is_none() && app.notice.is_empty());
    // Good news nobody saw isn't told later; what went wrong is.
    app.notice = "Firefox is open.".into();
    let _ = app.update(Msg::Nothing);
    app.hidden = true;
    let _ = app.update(Msg::Nothing);
    assert!(app.said.is_none());
    app.notice = "Port 80 already exists.".into();
    let _ = app.update(Msg::Nothing);
    app.hidden = false;
    let _ = app.update(Msg::Nothing);
    assert!(app.said.as_ref().is_some_and(|said| said.bad));
    // Put right and saved: it goes at once.
    app.notice = crate::app::said::SAVED.into();
    let _ = app.update(Msg::Nothing);
    assert!(app.said.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_say_whether_face_unlock_is_on() {
    let (mut app, home) = calm_app("face-tab");
    app.window_size = Size::new(1180., 800.);
    encrypted(&mut app, &home, "Docs");
    app.count = Ok(1);
    app.face_enrolled = true;
    app.tab = Tab::Settings;
    app.settings_section = crate::app::types::section::ENCRYPTION;
    // Not known yet: it says neither, and looks.
    let _ = app.update(Msg::Nothing);
    assert!(app.face_reading && !says(&app, "Not set up."));
    assert!(says(&app, "Your face is saved."));
    let saved = |on| Msg::Ask(crate::app::view::ask::AskMsg::FaceSaved(on));
    let _ = app.update(saved(Ok(true)));
    assert!(!app.face_reading && says(&app, "Look at the camera."));
    let _ = app.update(saved(Ok(false)));
    assert!(says(&app, "Your face is still saved.") && says(&app, "Turn on…"));
    let _ = app.update(saved(Err("locked".into())));
    assert!(says(&app, "It can't work now.") && says(&app, "Fix…"));
    // What stopped it may be over by the next visit.
    app.tab = Tab::Home;
    let _ = app.update(Msg::Nothing);
    assert!(app.ask.face.is_none() && !app.face_reading);
    app.tab = Tab::Settings;
    let _ = app.update(Msg::Nothing);
    assert!(app.face_reading);
    // Off already: stopping doesn't say it turns off.
    let _ = app.update(saved(Ok(false)));
    app.modal = Some(Modal::StopEncrypting);
    app.opened = Instant::now() - Duration::from_secs(1);
    app.backdrop.since = Some(app.opened);
    assert!(says(&app, "Nothing is lost.") && !says(&app, "unlock turns off"));
    app.modal = None;
    // Nothing encrypted: the face can still be forgotten.
    let dirs = std::mem::take(&mut app.c.encrypt_dirs);
    app.count = Ok(0);
    assert!(says(&app, "Manage…") && !says(&app, "Turn on…"));
    (app.c.encrypt_dirs, app.count) = (dirs, Ok(1));
    // Something changed it: it looks again.
    app.ask.face = None;
    let _ = app.update(Msg::Nothing);
    assert!(app.face_reading);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn stopping_leads_to_its_three_questions() {
    let (mut app, home) = calm_app("stop");
    encrypted(&mut app, &home, "Docs");
    app.helper_ready = true;
    app.count = Ok(1);
    for (msg, wanted) in [
        (Msg::RemoveSelectPrompt, "Some of them"),
        (Msg::RemoveAllPrompt, "All of them"),
        (Msg::ErasePrompt, "I forgot my password"),
    ] {
        let _ = app.update(Msg::ShowStop);
        assert!(matches!(app.modal, Some(Modal::StopEncrypting)));
        // On screen for a while: its words are in.
        app.opened = Instant::now() - Duration::from_secs(1);
        app.backdrop.since = Some(app.opened);
        assert!(says(&app, wanted));
        let _ = app.update(msg);
        assert!(app.modal.is_some() && !matches!(app.modal, Some(Modal::StopEncrypting)));
        let _ = app.update(Msg::Close);
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_vaults_side_rests_once_its_light_is_in() {
    let (mut app, home) = calm_app("side");
    app.system_calm = false;
    app.focused = true;
    let docs = encrypted(&mut app, &home, "Docs");
    app.tab = Tab::Vault;
    let _ = app.update(Msg::SelectVault(VaultPick::Folder(docs.clone())));
    assert!(app.vault_side_moving());
    app.vault_look.as_mut().unwrap().1 = Instant::now() - Duration::from_secs(5);
    let _ = app.update(Msg::Nothing);
    assert!(
        !app.vault_side_moving(),
        "nothing changed: it stays at rest"
    );
    // Another state comes in with its own light.
    app.open_dirs.insert(docs);
    let _ = app.update(Msg::Nothing);
    assert!(app.vault_side_moving());
    let _ = app.update(Msg::VaultMore);
    assert!(says(&app, "Remove encryption…") && says(&app, "~/Docs"));
    std::fs::remove_dir_all(home).unwrap();
}
