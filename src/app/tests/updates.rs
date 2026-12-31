//! Self-updates and the update sheet, and the dock and startup settings.

use super::*;
use crate::app::types::UpdateCard;

#[test]
fn dev_update_channel_requires_confirmation() {
    use sauron::updates::Channel;
    let home = std::env::temp_dir().join(format!("sauron-dev-confirm-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let config = Config {
        update_channel: Channel::Stable,
        ..Config::default()
    };
    let (mut app, _) = App::new((paths, config, Tab::Settings));
    let _ = app.update(Msg::AskDevBuilds);
    assert!(matches!(app.modal, Some(Modal::SwitchDev)));
    assert_eq!(app.c.update_channel, Channel::Stable);
    // Staying on Beta: nothing changes, and Dev has to be asked for again.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, true));
    assert_eq!(app.c.update_channel, Channel::Stable);
    let _ = app.update(Msg::AskDevBuilds);
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, true));
    assert!(app.modal.is_none());
    assert_eq!(Config::load(&app.p).unwrap().update_channel, Channel::Dev);
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, false));
    assert_eq!(
        Config::load(&app.p).unwrap().update_channel,
        Channel::Stable
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_background_update_check_never_blocks_locking_or_quitting() {
    let home = std::env::temp_dir().join(format!("sg-update-check-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    let _ = app.update(Msg::AutoCheckUpdates);
    assert!(app.update_checking && !app.update_busy);
    // The unlock sheet still answers (here: asking for the password).
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    let _ = app.update(Msg::Confirm);
    assert_eq!(app.error, "Enter your folder password.");
    // A second check waits for the first; its result ends the check.
    let _ = app.update(Msg::CheckUpdates);
    assert!(app.update_status.is_empty() || !app.update_status.starts_with("Checking"));
    let _ = app.update(Msg::UpdatesChecked(true, app.c.update_channel, Ok(None)));
    assert!(!app.update_checking);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn banner_decoding_crops_rounds_top_corners_and_rejects_garbage() {
    const W: u32 = 880;
    const H: u32 = 252;
    assert!(super::super::fit_banner(b"not a png", W, H).is_none());
    let src = image::RgbaImage::from_pixel(64, 32, image::Rgba([10, 132, 255, 255]));
    let mut encoded = Vec::new();
    image::DynamicImage::ImageRgba8(src)
        .write_to(
            &mut std::io::Cursor::new(&mut encoded),
            image::ImageFormat::Png,
        )
        .unwrap();
    let mut rgba = super::super::fit_banner(&encoded, W, H).unwrap();
    super::super::round_top_corners(&mut rgba, 36.);
    let rgba = rgba.into_raw();
    assert_eq!(rgba.len(), (W * H * 4) as usize);
    let alpha_at = |x: u32, y: u32| rgba[((y * W + x) * 4 + 3) as usize];
    // Top corners are masked transparent; center and bottom corners stay opaque.
    assert_eq!(alpha_at(0, 0), 0);
    assert_eq!(alpha_at(W - 1, 0), 0);
    assert_eq!(alpha_at(W / 2, H / 2), 255);
    assert_eq!(alpha_at(0, H - 1), 255);
    assert_eq!(alpha_at(W - 1, H - 1), 255);
}

#[test]
fn a_release_is_offered_with_or_without_a_banner() {
    let home = std::env::temp_dir().join(format!(
        "sauron-update-banner-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    // Where the update card can't open, this sheet offers the update.
    app.update_card = UpdateCard::Failed;
    app.welcome = None;
    app.modal = None;

    // A dev check finishes after the user selects stable.
    app.c.update_channel = sauron::updates::Channel::Stable;
    app.update_checking = true;
    let _ = app.update(Msg::UpdatesChecked(
        true,
        sauron::updates::Channel::Dev,
        Ok(None),
    ));
    assert!(app.update_checking);
    assert!(app.update_checked_at.is_none());

    // A release with no banner, then one with: both offered in the popup.
    let no_banner = sauron::updates::Release {
        channel: sauron::updates::Channel::Stable,
        build: 40,
        commit: "a".repeat(40),
        version: "0.6.7-alpha".into(),
        notes: vec!["Fixes: cleaner update dialog".into()],
        banner: None,
    };
    let _ = app.update(Msg::UpdatesChecked(
        false,
        app.c.update_channel,
        Ok(Some(no_banner)),
    ));
    assert!(matches!(app.modal, Some(Modal::Update)));
    let _ = app.view();

    let mut png = Vec::new();
    let img = ::image::RgbaImage::from_pixel(440, 126, ::image::Rgba([201, 100, 66, 255]));
    img.write_to(
        &mut std::io::Cursor::new(&mut png),
        ::image::ImageFormat::Png,
    )
    .unwrap();
    let with_banner = sauron::updates::Release {
        channel: sauron::updates::Channel::Stable,
        build: 41,
        commit: "b".repeat(40),
        version: "0.6.8-alpha".into(),
        notes: vec!["New feature: custom banner shown cleanly".into()],
        banner: Some(png),
    };
    let _ = app.update(Msg::UpdatesChecked(
        false,
        app.c.update_channel,
        Ok(Some(with_banner)),
    ));
    assert!(matches!(app.modal, Some(Modal::Update)));
    let _ = app.view();

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_pin_favorite_and_startup_updates_config_and_notice() {
    let (mut app, home) = home_app("pin-fav-startup");
    app.c.start_at_login = false;
    app.c.favorite_added = false;
    let _ = app.update(Msg::Tab(Tab::Settings));
    let _ = app.view();

    // Non-release builds refuse to overwrite desktop entries and leave config unchanged.
    let _ = app.update(Msg::PinFavoriteAndStartup);
    assert!(!app.c.start_at_login);
    assert!(!app.c.favorite_added);
    assert!(
        app.notice.contains("released builds only"),
        "{}",
        app.notice
    );

    // Errors from the background action do not mark start_at_login or favorite_added true.
    let _ = app.update(Msg::FavoriteAndStartupDone(Err(
        "Could not enable Start at login: denied".into(),
    )));
    assert!(!app.c.start_at_login);
    assert!(!app.c.favorite_added);
    assert!(app.notice.contains("denied"), "{}", app.notice);

    // Only a successful completion updates config and shows confirmation.
    let _ = app.update(Msg::FavoriteAndStartupDone(Ok(
        "Pinned Sauron to GNOME favourites and enabled Start at login.".into(),
    )));
    assert!(app.c.start_at_login);
    assert!(app.c.favorite_added);
    assert!(app.notice.contains("GNOME favourites"));

    std::fs::remove_dir_all(home).unwrap();
}

/// `app` hears of build `build` from a background check.
fn told(app: &mut App, build: u64) {
    let _ = app.update(Msg::UpdatesChecked(
        true,
        app.c.update_channel,
        Ok(Some(release(build))),
    ));
}

#[test]
fn an_update_is_offered_in_its_own_window_and_waits_for_alerts() {
    use crate::update_card::link::Heard;
    let (mut app, home) = calm_app("update-card");
    told(&mut app, 50);
    // In the card, never over the page.
    assert_eq!(app.update_card, UpdateCard::Open);
    assert!(app.modal.is_none() && !app.update_prompt);

    // An alert takes the screen: the card makes room, and is back after it.
    app.alert = Some(Modal::Discord);
    let _ = app.update(Msg::TrafficHover(false));
    assert_eq!(app.update_card, UpdateCard::Closing);
    let _ = app.update(Msg::UpdateCard(Heard::Closed(Ok(()))));
    assert_eq!(app.update_card, UpdateCard::Closed);
    app.alert = None;
    let _ = app.update(Msg::TrafficHover(false));
    assert_eq!(app.update_card, UpdateCard::Open);

    // Later: not asked again for this build, but for the next one.
    let _ = app.update(Msg::UpdateCard(Heard::Later));
    let _ = app.update(Msg::UpdateCard(Heard::Closed(Ok(()))));
    told(&mut app, 50);
    assert_eq!(app.update_card, UpdateCard::Closed);
    told(&mut app, 51);
    assert_eq!(app.update_card, UpdateCard::Open);

    // Update pressed: it installs.
    let _ = app.update(Msg::UpdateCard(Heard::Update));
    assert!(app.update_busy);
    // The card failing to open sends the offer to the page.
    app.update_busy = false;
    let _ = app.update(Msg::UpdateCard(Heard::Closed(Err("no display".into()))));
    assert!(matches!(app.modal, Some(Modal::Update)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_check_by_hand_hands_its_find_to_the_card() {
    let (mut app, home) = calm_app("update-by-hand");
    let _ = app.update(Msg::ShowUpdates);
    assert!(matches!(app.modal, Some(Modal::Update)));
    let _ = app.update(Msg::UpdatesChecked(
        false,
        app.c.update_channel,
        Ok(Some(release(60))),
    ));
    assert!(app.modal.is_none());
    assert_eq!(app.update_card, UpdateCard::Open);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn dev_builds_install_on_their_own_and_never_ask() {
    use sauron::updates::Channel;
    let (mut app, home) = calm_app("update-auto");
    // Never on Beta.
    app.hidden = true;
    told(&mut app, 70);
    assert!(!app.update_busy);
    assert_eq!(app.update_card, UpdateCard::Open);
    let _ = app.update(Msg::UpdateCard(crate::update_card::link::Heard::Closed(
        Ok(()),
    )));

    // On Dev nothing is asked. It waits while a focus session counts, and
    // until nothing has been in the way for a moment.
    use sauron::updates::{Back, Window, NOT_NOW};
    app.c.update_channel = Channel::Dev;
    app.hidden = false;
    app.focused = false;
    told(&mut app, 71);
    assert!(!app.update_busy && app.update_card == UpdateCard::Closed);
    let long_free = |app: &mut App| {
        let _ = app.update(Msg::Tick);
        let ago = std::time::Instant::now().checked_sub(crate::app::update::updates::FREE_FOR);
        if let (Some(since), Some(ago)) = (&mut app.update_free_since, ago) {
            *since = ago;
        }
    };
    app.focus.timer.running = true;
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(!app.update_busy && app.update_free_since.is_none());
    app.focus.timer = Default::default();
    let _ = app.update(Msg::Tick);
    assert!(!app.update_busy && app.update_free_since.is_some());
    // Then it installs by itself, without waiting for the next check.
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(app.update_busy && app.update_card == UpdateCard::Closed);
    // The window, behind others, doesn't come up again in front of them.
    use crate::app::update::updates::Restart;
    let back = |app: &App| app.update_door.now();
    let quiet = Back {
        window: Window::None,
        says_so: true,
    };
    assert_eq!(back(&app), Restart::Yes(quiet));

    // Used again while it downloads: nothing restarts, and it's tried again
    // later, still without asking.
    app.focused = true;
    crate::app::update::updates::used();
    let _ = app.update(Msg::Tick);
    assert_eq!(back(&app), Restart::No);
    let _ = app.update(Msg::UpdateDownloaded(Err(NOT_NOW.into())));
    assert!(!app.update_busy && app.update_card == UpdateCard::Closed);
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(!app.update_busy, "still in use");
    app.focused = false;
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(app.update_busy);

    // It failed: nothing is asked, and it's not downloaded over and over.
    let failed = |app: &mut App, why: &str| {
        let _ = app.update(Msg::UpdateDownloaded(Err(why.into())));
        assert!(!app.update_busy && !app.update_prompt);
        assert_eq!(app.update_card, UpdateCard::Closed);
        assert_eq!(app.update_failed.as_deref(), Some(why));
    };
    failed(&mut app, "Download failed: no network.");
    assert_eq!(app.update_told, None, "a lost connection isn't told");
    told(&mut app, 71);
    assert!(app.update_failed.is_some(), "still says why");
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(!app.update_busy, "not yet");
    // Later it's tried again by itself.
    app.update_retry_at = Some(std::time::Instant::now());
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(app.update_busy && app.update_failed.is_none());
    // What only the person can mend is told, once.
    failed(&mut app, "It needs 75.0 MB free.");
    assert_eq!(app.update_told, Some(71));
    // A newer build doesn't wait for that, nor for a "Later" of before.
    app.update_skipped = Some(72);
    told(&mut app, 72);
    assert_eq!(app.update_card, UpdateCard::Closed);
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(app.update_busy);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_is_left_open_holds_a_dev_build_only_for_a_while() {
    use crate::app::update::updates::{Restart, WAIT_MOST};
    let (mut app, home) = updating_by_itself("update-while");
    let by = app.update_by.expect("waits from now on");
    assert!(by <= std::time::Instant::now() + WAIT_MOST);
    // Everything that can be left lying there at once.
    app.share.receiving = true;
    app.share.text_input = "half a message".into();
    app.focus.timer.elapsed = 300.;
    app.focus.new_task = "Buy".into();
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    app.hidden = false;
    app.focused = true;
    crate::app::update::updates::used();
    let _ = app.update(Msg::Tick);
    assert_eq!(app.update_door.now(), Restart::No);
    // A newer build doesn't start the wait over.
    app.update_release = Some(release(91));
    let _ = app.update(Msg::Tick);
    assert_eq!(app.update_by, Some(by));
    app.update_by = Some(std::time::Instant::now());
    // Being typed right now, it isn't lost; left there, it is.
    let _ = app.update(Msg::Tick);
    assert_eq!(app.update_door.now(), Restart::No);
    app.focused = false;
    let restarts = |app: &mut App, what: &str, yes: bool| {
        let _ = app.update(Msg::Tick);
        let now = matches!(app.update_door.now(), Restart::Yes(_));
        assert_eq!(now, yes, "{what}");
    };
    restarts(&mut app, "waited long enough", true);
    // But running work is never cut off, however long it takes.
    app.busy = true;
    restarts(&mut app, "locking a folder", false);
    app.busy = false;
    app.focus.timer.running = true;
    restarts(&mut app, "a focus session", false);
    app.focus.timer.running = false;
    // An alert has its time to be seen, then it no longer holds it.
    app.alert = Some(Modal::Session("tty7".into()));
    restarts(&mut app, "an alert", false);
    app.update_alert_until = Some(std::time::Instant::now());
    restarts(&mut app, "an alert nobody answers", true);
    app.pending.push_back(Modal::Session("tty8".into()));
    restarts(&mut app, "one more, just come", false);
    app.pending.clear();
    app.alert = None;
    let _ = app.update(Msg::Tick);
    assert_eq!(app.update_alert_until, None, "the next has its own time");
    app.choosing_folder = true;
    restarts(&mut app, "a folder chooser forgotten somewhere", true);
    app.choosing_folder = false;
    app.focused = true;
    crate::app::update::updates::used();
    app.pass = "secret".to_owned().into();
    restarts(&mut app, "typing a password", false);
    app.pass = Default::default();
    app.focused = false;
    restarts(&mut app, "nothing runs", true);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn looked_for_by_hand_a_dev_build_installs_right_away() {
    let (mut app, home) = calm_app("update-dev-by-hand");
    app.c.update_channel = sauron::updates::Channel::Dev;
    let found = |app: &mut App, build: u64| {
        let channel = app.c.update_channel;
        let _ = app.update(Msg::UpdatesChecked(
            false,
            channel,
            Ok(Some(release(build))),
        ));
    };
    found(&mut app, 60);
    assert!(app.update_busy);
    assert_eq!(app.update_card, UpdateCard::Closed);
    // It restarts Sauron at once, but not in the middle of work; looking at
    // how far it is changes nothing.
    use crate::app::update::updates::Restart;
    let _ = app.update(Msg::ShowUpdates);
    assert!(matches!(app.update_door.now(), Restart::Yes(_)));
    app.focus.timer.running = true;
    let _ = app.update(Msg::Tick);
    assert_eq!(app.update_door.now(), Restart::No);
    // Pressing Update meanwhile doesn't end the session either.
    let _ = app.update(Msg::UpdateDownloaded(Err(sauron::updates::NOT_NOW.into())));
    app.update_card = UpdateCard::Closed;
    let _ = app.update(Msg::DownloadUpdate);
    assert!(app.update_busy);
    assert_eq!(app.update_door.now(), Restart::No);
    app.focus.timer = Default::default();
    let _ = app.update(Msg::Tick);
    assert!(matches!(app.update_door.now(), Restart::Yes(_)));
    // Asked for, a failure is told, even a lost connection; then not again.
    assert!(app.update_asked);
    let _ = app.update(Msg::UpdateDownloaded(Err("Download failed: x".into())));
    assert!(!app.update_asked && app.update_told == Some(60));
    // Something else runs: it installs by itself after.
    app.update_busy = false;
    app.modal = None;
    app.busy = true;
    found(&mut app, 61);
    assert!(!app.update_busy && !app.update_prompt);
    assert_eq!(app.update_card, UpdateCard::Closed);
    assert!(app.update_by.is_some() && !app.update_on_its_own);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn hiding_the_card_keeps_the_install_going_and_a_failure_brings_it_back() {
    use crate::update_card::link::Heard;
    let (mut app, home) = calm_app("update-hidden");
    told(&mut app, 80);
    let _ = app.update(Msg::UpdateCard(Heard::Update));
    let _ = app.update(Msg::UpdateCard(Heard::Hide));
    let _ = app.update(Msg::UpdateCard(Heard::Closed(Ok(()))));
    assert!(app.update_busy && app.update_card == UpdateCard::Closed);
    // Asked for, how far it is shows in Sauron's window.
    let _ = app.update(Msg::ShowUpdates);
    assert!(matches!(app.modal, Some(Modal::Update)) && !app.update_prompt);
    *app.update_got.lock().unwrap() = (4, 16);
    assert_eq!(app.downloaded(), Some(0.25));
    app.modal = None;
    let _ = app.update(Msg::UpdateDownloaded(Err("No network.".into())));
    assert!(!app.update_busy);
    assert_eq!(app.update_card, UpdateCard::Open);
    assert_eq!(app.update_failed.as_deref(), Some("No network."));
    std::fs::remove_dir_all(home).unwrap();
}

/// An app whose own-initiative update is downloading, with nothing in the
/// way of the restart.
fn updating_by_itself(name: &str) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    app.c.update_channel = sauron::updates::Channel::Dev;
    app.hidden = true;
    app.focused = false;
    app.update_release = Some(release(90));
    app.update_busy = true;
    app.update_on_its_own = true;
    let _ = app.update(Msg::Tick);
    (app, home)
}

#[test]
fn an_update_waits_for_what_a_restart_would_lose() {
    use crate::app::attendo::Status;
    use crate::app::update::updates::Restart;
    use sauron::share::{TransferDirection, TransferState};
    let (mut app, home) = updating_by_itself("update-keeps");
    let free = |app: &mut App, what: &str, yes: bool| {
        let _ = app.update(Msg::Tick);
        let free = matches!(app.update_door.now(), Restart::Yes(_));
        assert_eq!(free, yes, "{what}");
    };
    free(&mut app, "nothing in the way", true);
    let was = std::mem::replace(&mut app.attendo.view.status, Status::SigningIn);
    free(&mut app, "typing the Attendo password", false);
    app.attendo.view.status = was;
    app.share.choosing = true;
    free(&mut app, "choosing files", false);
    app.share.choosing = false;
    app.share.receiving = true;
    free(&mut app, "waiting to receive", false);
    app.share.receiving = false;
    app.share.text_input = "half a message".into();
    free(&mut app, "a message typed", false);
    app.share.text_input.clear();
    // A text received is only on that page: held until it's copied.
    app.share
        .transfers
        .push(crate::app::update::share::ShareTransfer {
            id: 2,
            direction: TransferDirection::Receive,
            peer_host: "c1r1p1".into(),
            peer_ip: None,
            name: "Text".into(),
            is_dir: false,
            is_text: true,
            file_count: 1,
            total_bytes: 5,
            left_out: Vec::new(),
            state: TransferState::Done {
                saved_to: None,
                received_text: Some("hello".into()),
            },
        });
    free(&mut app, "a text not copied yet", false);
    let _ = app.update(Msg::ShareCopyText(2));
    free(&mut app, "copied", true);
    app.focus.new_task = "Buy".into();
    free(&mut app, "a task half typed", false);
    app.focus.new_task.clear();
    // The name a field opens with isn't typed; another is.
    app.focus.notes = vec![sauron::focus::Note {
        name: "Plan".into(),
        folder: String::new(),
        text: String::new(),
        modified: None,
        revision: Default::default(),
        read_only: false,
    }];
    app.focus.note = 0;
    app.focus.name_draft = "Plan".into();
    app.focus.naming = true;
    app.focus.naming_draft = "Plan".into();
    free(&mut app, "a name left as it was", true);
    app.focus.naming_draft = "Plan B".into();
    free(&mut app, "a new name", false);
    app.focus.naming = false;
    // The phone is asked; one that failed only waits to be asked again.
    let job = sauron::phone::Job::Secret {
        credential: vec![1],
        salt: [0; 32],
    };
    app.start_phone(job, Some(PhoneFill::Pass), [0; 32]);
    free(&mut app, "waiting for the phone", false);
    let id = app.phone.as_ref().unwrap().id;
    let failed = sauron::phone::Event::Secret(Err("No answer.".into()));
    let _ = app.update(Msg::PhoneEvent(id, failed));
    assert!(app.phone.is_some());
    // Merely open, it only puts one off for a while.
    let by = app.update_by.replace(Instant::now());
    free(&mut app, "a phone that didn't answer", true);
    app.update_by = by;
    app.phone = None;
    // The sheet Sauron starts with behind a closed window; a secret typed
    // into it, or the window open on it, holds the update.
    app.modal = Some(Modal::Pass(Mode::Startup));
    free(&mut app, "the unlock sheet nobody has seen", true);
    app.hidden = false;
    free(&mut app, "the unlock sheet on screen", false);
    app.hidden = true;
    app.modal = None;
    app.focus.timer.elapsed = 300.;
    free(&mut app, "a paused timer", false);
    app.focus.timer.finished = true;
    free(&mut app, "a finished one", true);
    app.focus.timer = Default::default();
    app.rule_label = "Printer".into();
    free(&mut app, "a rule half typed", false);
    app.rule_label.clear();
    free(&mut app, "nothing again", true);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn sauron_works_as_ever_while_an_update_downloads_by_itself() {
    use crate::app::update::updates::Restart;
    let (mut app, home) = updating_by_itself("update-works");
    assert!(app.update_busy && !app.update_blocks());
    // A sheet still answers, and closes.
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    let _ = app.update(Msg::Confirm);
    assert_eq!(app.error, "Enter your folder password.");
    assert_eq!(app.update_door.now(), Restart::No);
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    // The new copy is starting: nothing new begins any more, and no
    // message changes that.
    let _ = app.update(Msg::Tick);
    assert!(app.update_door.take().is_some());
    assert!(app.update_blocks());
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    app.error.clear();
    let _ = app.update(Msg::Confirm);
    assert!(app.error.is_empty());
    assert_eq!(app.update_door.now(), Restart::Taken);
    // It failed to start: Sauron goes on.
    app.modal = None;
    let _ = app.update(Msg::UpdateDownloaded(Err("It didn't start.".into())));
    assert!(!app.update_blocks());
    // Nor does one that was asked for hold anything up while it downloads:
    // it waits for what's running, or half way, however long.
    app.update_busy = true;
    assert!(!app.update_on_its_own && !app.update_blocks());
    app.busy = true;
    let _ = app.update(Msg::Tick);
    assert_eq!(app.update_door.now(), Restart::Later);
    app.busy = false;
    let waits = |what: &str, app: &mut App, later: bool| {
        let _ = app.update(Msg::Tick);
        assert_eq!(app.update_door.now() == Restart::Later, later, "{what}");
        assert_eq!(
            matches!(app.update_door.now(), Restart::Yes(_)),
            !later,
            "{what}"
        );
    };
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    waits("an empty sheet", &mut app, false);
    app.pass = "secret".to_owned().into();
    waits("a password behind a closed window", &mut app, false);
    app.pass = Default::default();
    app.modal = Some(Modal::LockBusy("Notes".into(), vec![home.join("Notes")]));
    waits("a folder in use", &mut app, false);
    app.lock_busy_closing = Some(std::time::Instant::now());
    waits("its programs closing", &mut app, true);
    app.modal = Some(Modal::LockAll);
    waits("the same for everything at once", &mut app, true);
    app.modal = None;
    waits("that sheet gone", &mut app, false);
    app.lock_busy_closing = None;
    app.choosing_folder = true;
    waits("a folder being chosen", &mut app, true);
    app.choosing_folder = false;
    waits("nothing", &mut app, false);
    // And Sauron can be turned off, for good.
    let _ = app.update(Msg::Quit);
    assert_eq!(app.update_door.now(), Restart::Off);
    let _ = app.update(Msg::Tick);
    assert!(app.update_door.take().is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_restart_never_crosses_a_message_or_a_quit() {
    use crate::app::update::updates::{Door, Restart};
    use sauron::updates::{Back, Window};
    let yes = Restart::Yes(Back {
        window: Window::None,
        says_so: true,
    });
    // While a message is handled the installing thread waits for its end.
    let door = Door::default();
    door.hold();
    let asks = {
        let door = door.clone();
        std::thread::spawn(move || door.take())
    };
    std::thread::sleep(Duration::from_millis(60));
    assert!(!asks.is_finished());
    door.say(yes);
    assert!(asks.join().unwrap().is_some());
    door.hold();
    assert_eq!(door.now(), Restart::Taken, "settled");
    // Sauron is in use, or turned off: no.
    let door = Door::default();
    door.say(Restart::No);
    assert!(door.take().is_none());
    door.shut();
    door.say(yes);
    door.reset();
    assert!(door.off() && door.take().is_none());
}

#[test]
fn switching_the_channel_stops_one_on_its_way() {
    use crate::app::update::updates::Restart;
    use sauron::updates::NOT_NOW;
    // The other channel: this build isn't offered any more.
    let (mut app, home) = updating_by_itself("update-switch-channel");
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, false));
    assert!(app.update_release.is_none());
    assert_eq!(app.update_door.now(), Restart::Dropped, "its download ends");
    let _ = app.update(Msg::UpdateDownloaded(Err(NOT_NOW.into())));
    assert!(!app.update_busy && app.update_failed.is_none());
    assert_eq!(app.update_card, UpdateCard::Closed);
    std::fs::remove_dir_all(home).unwrap();
    // Nor is one that was asked for installed any more.
    let (mut app, home) = updating_by_itself("update-switch-asked");
    app.update_on_its_own = false;
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, false));
    assert_eq!(app.update_door.now(), Restart::Dropped);
    let _ = app.update(Msg::Tick);
    assert!(app.update_door.take().is_none());
    let _ = app.update(Msg::UpdateDownloaded(Err(NOT_NOW.into())));
    assert!(!app.update_busy && app.update_failed.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_open_card_moves_on_to_the_build_it_would_install() {
    let (mut app, home) = calm_app("update-newer");
    // On Dev the card opens only when asked for: What's new.
    app.c.update_channel = sauron::updates::Channel::Dev;
    told(&mut app, 95);
    assert_eq!(app.update_card, UpdateCard::Closed);
    let _ = app.update(Msg::ShowUpdates);
    assert_eq!(app.update_card, UpdateCard::Open);
    told(&mut app, 96);
    assert_eq!(app.update_release.as_ref().map(|r| r.build), Some(96));
    assert!(!app.update_prompt, "the card was given the new one");
    assert_eq!(app.update_card, UpdateCard::Open);
    // An install that had to wait doesn't leave it showing its progress.
    app.update_busy = true;
    app.update_on_its_own = true;
    let _ = app.update(Msg::UpdateDownloaded(Err(sauron::updates::NOT_NOW.into())));
    assert_eq!(app.update_card, UpdateCard::Closing);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_closed_browser_is_locked_before_an_update_restarts_sauron() {
    use crate::app::update::updates::Restart;
    // The retry's timer needs a runtime, which iced gives the app.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let _inside = runtime.enter();
    for on_its_own in [true, false] {
        let (mut app, home) = updating_by_itself(&format!("update-browser-{on_its_own}"));
        app.update_on_its_own = on_its_own;
        let profile = home.join(".config/browser");
        app.open_dirs.insert(profile.clone());
        // Closed while the update downloads: it locks at once, and the
        // restart waits for it.
        let _ = app.update(Msg::BrowserClosed(profile.clone()));
        assert!(app.busy, "locking");
        let waits = |app: &App| match app.update_door.now() {
            Restart::No => on_its_own,
            Restart::Later => !on_its_own,
            _ => false,
        };
        assert!(waits(&app));
        // Closed while something else runs: its turn comes, and the
        // restart waits for that too.
        let _ = app.update(Msg::BrowserClosed(profile.clone()));
        app.busy = false;
        let _ = app.update(Msg::Tick);
        assert!(waits(&app));
        app.open_dirs.clear();
        let _ = app.update(Msg::BrowserClosed(profile));
        assert!(matches!(app.update_door.now(), Restart::Yes(_)));
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn turned_off_a_stopped_download_says_nothing() {
    let (mut app, home) = updating_by_itself("update-off-quiet");
    app.update_on_its_own = false;
    let _ = app.update(Msg::Quit);
    let _ = app.update(Msg::UpdateDownloaded(Err("It was cancelled.".into())));
    assert!(app.update_failed.is_none() && !app.update_prompt);
    assert_eq!(app.update_card, UpdateCard::Closed);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_failed_check_is_forgotten_once_one_works() {
    let (mut app, home) = calm_app("update-error");
    let channel = app.c.update_channel;
    let failed = "Download failed: curl: (6) Could not resolve host".to_string();
    let _ = app.update(Msg::UpdatesChecked(false, channel, Err(failed)));
    assert!(app.update_failed.is_some());
    // The background check, every 30 minutes.
    let _ = app.update(Msg::UpdatesChecked(true, channel, Ok(None)));
    let left = app.update_failed.clone();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(app.update_status, "Up to date");
    assert_eq!(left, None);
}

/// An app with words in a note that can't be saved, and a build to install.
fn with_unsaved_words(name: &str, dev: bool) -> (App, PathBuf, PathBuf) {
    use crate::app::update::focus::FocusMsg as F;
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = super::pages::notes_app(name, &[("One.md", "text")]);
    let dir = app.focus.dir.clone();
    let _ = app.update(Msg::Flow(F::Note(0)));
    paste(&mut app, "typed ");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    if dev {
        app.c.update_channel = sauron::updates::Channel::Dev;
    }
    app.update_release = Some(release(90));
    (app, home, dir)
}

#[test]
fn an_update_refused_for_unsaved_words_says_why() {
    use crate::update_card::link::Heard;
    use std::os::unix::fs::PermissionsExt;
    for dev in [false, true] {
        let (mut app, home, dir) = with_unsaved_words(&format!("update-unsaved-{dev}"), dev);
        let _ = app.update(Msg::UpdateCard(Heard::Update));
        let why = app.update_failed.clone().unwrap_or_default();
        let first = app.update_busy;
        let _ = app.update(Msg::DownloadUpdate);
        let second = app.update_busy;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(home).unwrap();
        assert!(!first && why.contains("One.md"), "{dev}: {why}");
        // On Dev it only ever waits for them; else the second press goes on.
        assert_eq!(second, !dev);
        assert_eq!(why.contains("Update again"), !dev, "{why}");
    }
}
