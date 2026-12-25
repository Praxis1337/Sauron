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
    assert!(app.confirm_dev_builds);
    assert_eq!(app.c.update_channel, Channel::Stable);
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, false));
    assert!(!app.confirm_dev_builds);
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, true));
    assert_eq!(app.c.update_channel, Channel::Stable);
    let _ = app.update(Msg::AskDevBuilds);
    let _ = app.update(Msg::Toggle(Switch::DevBuilds, true));
    assert!(!app.confirm_dev_builds);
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
    // The unlock sheet still answers (here: asking for the passphrase).
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    let _ = app.update(Msg::Confirm);
    assert_eq!(app.error, "Enter a passphrase.");
    // A second check waits for the first; its result ends the check.
    let _ = app.update(Msg::CheckUpdates);
    assert!(app.update_status.is_empty() || !app.update_status.starts_with("Checking"));
    let _ = app.update(Msg::UpdatesChecked(true, app.c.update_channel, Ok(None)));
    assert!(!app.update_checking);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn banner_decoding_crops_rounds_top_corners_and_rejects_garbage() {
    assert!(render_banner_rgba(b"not a png").is_none());
    let src = image::RgbaImage::from_pixel(64, 32, image::Rgba([10, 132, 255, 255]));
    let mut encoded = Vec::new();
    image::DynamicImage::ImageRgba8(src)
        .write_to(
            &mut std::io::Cursor::new(&mut encoded),
            image::ImageFormat::Png,
        )
        .unwrap();
    let rgba = render_banner_rgba(&encoded).unwrap();
    assert_eq!(rgba.len(), (BANNER_WIDTH * BANNER_HEIGHT * 4) as usize);
    let alpha_at = |x: u32, y: u32| rgba[((y * BANNER_WIDTH + x) * 4 + 3) as usize];
    // Top corners are masked transparent; center and bottom corners stay opaque.
    assert_eq!(alpha_at(0, 0), 0);
    assert_eq!(alpha_at(BANNER_WIDTH - 1, 0), 0);
    assert_eq!(alpha_at(BANNER_WIDTH / 2, BANNER_HEIGHT / 2), 255);
    assert_eq!(alpha_at(0, BANNER_HEIGHT - 1), 255);
    assert_eq!(alpha_at(BANNER_WIDTH - 1, BANNER_HEIGHT - 1), 255);
}

#[test]
fn update_sheet_uses_custom_banner_when_present_and_dynamic_hero_when_absent() {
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

    // 1. Release WITHOUT a banner on R2 -> `update_banner` is None (uses dynamic version hero).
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
    assert!(app.update_banner.is_none());
    let _ = app.view();

    // 2. Release WITH a verified banner on R2 -> `update_banner` is Some (renders picture only).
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
    assert!(app.update_banner.is_some());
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

fn release(build: u64) -> sauron::updates::Release {
    sauron::updates::Release {
        channel: sauron::updates::Channel::Dev,
        build,
        commit: "c".repeat(40),
        version: "0.9.0".into(),
        notes: vec![],
        banner: None,
    }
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
fn dev_builds_install_on_their_own_while_unnoticed_unless_switched_off() {
    use sauron::updates::Channel;
    let (mut app, home) = calm_app("update-auto");
    // Never on Beta.
    assert!(app.c.auto_update);
    app.hidden = true;
    told(&mut app, 70);
    assert!(!app.update_busy);
    assert_eq!(app.update_card, UpdateCard::Open);
    let _ = app.update(Msg::UpdateCard(crate::update_card::link::Heard::Closed(
        Ok(()),
    )));

    // On Dev it can't while the window is open: it's offered, once.
    use crate::update_card::link::Heard;
    app.c.update_channel = Channel::Dev;
    app.hidden = false;
    told(&mut app, 71);
    assert!(!app.update_busy && app.update_card == UpdateCard::Open);
    let _ = app.update(Msg::UpdateCard(Heard::Later));
    let _ = app.update(Msg::UpdateCard(Heard::Closed(Ok(()))));
    told(&mut app, 71);
    assert!(!app.update_busy && app.update_card == UpdateCard::Closed);
    // Nor while a focus session counts, or the window only just closed.
    let long_free = |app: &mut App| {
        let _ = app.update(Msg::Tick);
        let ago = std::time::Instant::now().checked_sub(crate::app::update::updates::FREE_FOR);
        if let (Some(since), Some(ago)) = (&mut app.update_free_since, ago) {
            *since = ago;
        }
    };
    app.hidden = true;
    app.focus.timer.running = true;
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(!app.update_busy && app.update_free_since.is_none());
    app.focus.timer.running = false;
    let _ = app.update(Msg::Tick);
    assert!(!app.update_busy && app.update_free_since.is_some());
    // Then it installs by itself, without waiting for the next check.
    long_free(&mut app);
    let _ = app.update(Msg::Tick);
    assert!(app.update_busy && app.update_card == UpdateCard::Closed);

    // It failed: this build is offered, not downloaded over and over.
    let _ = app.update(Msg::UpdateDownloaded(Err("No network.".into())));
    assert_eq!(app.update_card, UpdateCard::Open);
    told(&mut app, 71);
    assert!(!app.update_busy);
    let _ = app.update(Msg::UpdateCard(crate::update_card::link::Heard::Closed(
        Ok(()),
    )));

    // Switched off: a new build is offered as on Beta.
    app.c.auto_update = false;
    told(&mut app, 72);
    assert!(!app.update_busy);
    assert_eq!(app.update_card, UpdateCard::Open);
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
