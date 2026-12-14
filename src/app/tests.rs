use super::*;
#[test]
fn other_open_profiles_preserve_the_existing_browser_subscription() {
    use std::hash::Hasher;
    let ids = |profiles: &[&str]| {
        iced::advanced::subscription::into_recipes(Subscription::batch(
            profiles
                .iter()
                .map(|path| browser_watch(PathBuf::from(path))),
        ))
        .into_iter()
        .map(|recipe| {
            let mut hash = iced::advanced::subscription::Hasher::default();
            recipe.hash(&mut hash);
            hash.finish()
        })
        .collect::<Vec<_>>()
    };
    let single = ids(&["firefox"]);
    let both = ids(&["chromium", "firefox"]);
    assert_eq!(single[0], both[1]);
    assert_ne!(both[0], both[1]);
}

#[test]
fn setup_prompts_after_install_and_skips_an_existing_install() {
    let home = std::env::temp_dir().join(format!("sg-setup-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    let _ = app.update(Msg::GocryptfsInstalled(Ok("Installed".into())));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    let _ = app.update(Msg::Close);
    let bin = app.p.data_dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy("/bin/true", bin.join("gocryptfs")).unwrap();
    let _ = app.update(Msg::InstallGocryptfs);
    assert!(!app.installing_helper);
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn camera_and_microphone_alerts_can_be_left_running() {
    use sauron::devices::{Device, Event, User};
    let home = std::env::temp_dir().join(format!("sg-devices-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let user = |pid, program: &str| User {
        pid,
        uid: Some(1000),
        program: program.into(),
    };
    let on = |device, users, stopped| {
        Msg::Devices(Event::On {
            device,
            users,
            stopped,
        })
    };
    // Sauron's own face check is not news, on or off.
    let _ = app.update(on(
        Device::Camera,
        vec![user(std::process::id(), "sauron")],
        false,
    ));
    assert!(app.alert.is_none() && app.camera_in_use);
    let _ = app.update(Msg::Devices(Event::Off(Device::Camera)));
    assert!(app.feed.is_empty() && !app.camera_in_use);
    // A recorder turning the microphone on raises an alert.
    let _ = app.update(on(Device::Microphone, vec![user(42, "parec")], false));
    let Some(alert) = &app.alert else {
        panic!("no alert")
    };
    assert_eq!(App::alert_button(alert), "Leave it running");
    let (title, detail) = app.alert_text(alert).unwrap();
    assert_eq!(title, "Your microphone turned on");
    assert!(detail.contains("parec (pid 42, uid 1000) is using your microphone"));
    assert!(detail.contains("You can leave it running"));
    assert!(app.microphone_in_use);
    let _ = app.update(Msg::Devices(Event::Off(Device::Microphone)));
    assert!(app.feed[0].text.contains("microphone turned off"));
    // Nobody visible, and a use too short to name: both still reported.
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(on(Device::Camera, vec![], false));
    assert!(matches!(&app.alert, Some(Modal::Device(_, d)) if d.contains("can't see")));
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(on(Device::Microphone, vec![], true));
    assert!(matches!(&app.alert, Some(Modal::Device(_, d)) if d.contains("for a moment")));
    // Switched off: no more alerts, and the choice is saved.
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(Msg::Toggle(Switch::Devices, false));
    let _ = app.update(on(Device::Microphone, vec![user(43, "arecord")], false));
    assert!(app.alert.is_none());
    assert!(!Config::load(&app.p).unwrap().device_alerts);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn face_setup_walks_through_its_steps() {
    let home = std::env::temp_dir().join(format!("sg-face-setup-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    let _ = app.update(Msg::FaceSetup);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Intro))));
    // No models yet: the next step downloads them straight away.
    let _ = app.update(Msg::SetupNext);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Download))));
    assert!(app.busy);
    // A failed download stays on the step and can be retried.
    let _ = app.update(Msg::ModelsReady(Err("offline".into())));
    assert!(!app.busy && app.error == "offline");
    let _ = app.update(Msg::SetupNext);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Download))) && app.busy);
    let _ = app.update(Msg::ModelsReady(Ok(())));
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Enroll))));
    // Enrolling keeps the setup open and shows the result in the ring.
    app.busy = true;
    app.halo = Some((halo::Kind::Looking, Instant::now(), FaceCheck::Enroll));
    let _ = app.update(Msg::FaceProfileChanged(Err("No clear face".into())));
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Enroll))));
    assert!(matches!(app.halo, Some((halo::Kind::Failed, ..))));
    app.halo = Some((halo::Kind::Looking, Instant::now(), FaceCheck::Enroll));
    let _ = app.update(Msg::FaceProfileChanged(Ok(())));
    assert!(matches!(app.halo, Some((halo::Kind::Matched, ..))));
    let _ = app.update(Msg::SetupNext);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Password))));
    // Turning it on finishes the setup.
    let _ = app.update(Msg::FaceConfigured(Ok("Face unlock enabled.".into())));
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Done))));
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn screenshots_alert_once_and_respect_the_setting() {
    use sauron::screenshots::{Event, Shot};
    let home = std::env::temp_dir().join(format!("sg-shots-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let shot = |pid| {
        Msg::Screenshot(Event::Shot(Shot {
            pid: Some(pid),
            uid: Some(1000),
            program: "xwd".into(),
            width: 1920,
            height: 1080,
        }))
    };
    let _ = app.update(shot(41));
    assert!(matches!(&app.alert, Some(Modal::Screenshot(d)) if d.contains("xwd")));
    assert_eq!(app.unseen, 1);
    // The running-program scan finding the same program adds no window.
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let sharer = Sharer {
        pid: 41,
        uid: 1000,
        program: "xwd".into(),
        tool: "Screen capture",
    };
    let _ = app.update(Msg::Processes(
        app.process_generation,
        Ok(sauron::procs::Scan {
            found: vec![sharer],
            hidden: false,
        }),
    ));
    assert!(app.alert.is_none() && app.pending.is_empty());
    // ...and a screenshot by a program already reported adds none either.
    let _ = app.update(shot(41));
    assert!(app.alert.is_none());
    // Unavailable is reported once and counts as limited coverage.
    let _ = app.update(Msg::Screenshot(Event::Unavailable("no X11".into())));
    assert!(app.limited_coverage());
    // Switched off: nothing alerts, and the choice is saved.
    let _ = app.update(Msg::Toggle(Switch::Screenshots, false));
    let _ = app.update(shot(99));
    assert!(app.alert.is_none());
    assert!(!Config::load(&app.p).unwrap().screenshot_alerts);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn alerts_open_one_window_at_a_time_and_fall_back_to_the_sheet() {
    let home = std::env::temp_dir().join(format!("sg-alerts-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::Sessions(0, Ok(BTreeSet::from(["c1".into()]))));
    // The first alert has the window; the second waits, and the app stays usable.
    assert!(matches!(app.alert, Some(Modal::Threat(..))));
    assert_eq!(app.pending.len(), 1);
    assert!(app.modal.is_none());
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    assert!(matches!(app.alert, Some(Modal::Session(_))));
    assert!(app.pending.is_empty() && app.unseen > 0);
    // Show activity switches to the Monitor tab and marks alerts seen.
    app.tab = Tab::Settings;
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Activity, None))));
    assert!(app.alert.is_none() && app.tab == Tab::Monitor && app.unseen == 0);
    // Alerts sent to the window that it closed without dealing with wait
    // their turn again; Dismiss all drops them.
    app.c.auto_alert_modal = false;
    app.alert = Some(Modal::Session("a".into()));
    app.alert_sent.push_back(Modal::Session("b".into()));
    app.alert_sent.push_back(Modal::Session("c".into()));
    let _ = app.update(Msg::AlertClosed(Ok((
        crate::popup::Choice::Ok,
        Some(vec![0, 2]),
    ))));
    assert!(app.alert_sent.is_empty());
    assert!(matches!(&app.pending.front(), Some(Modal::Session(s)) if s == "b"));
    assert_eq!(app.pending.len(), 1);
    app.alert = Some(Modal::Session("c".into()));
    app.alert_sent.push_back(Modal::Session("d".into()));
    let _ = app.update(Msg::AlertClosed(Ok((
        crate::popup::Choice::DismissAll,
        Some(vec![0, 1]),
    ))));
    assert!(app.pending.is_empty() && app.alert_sent.is_empty());
    app.c.auto_alert_modal = true;
    // If the window can't open, the alert appears inside Sauron instead.
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::AlertClosed(Err("no display".into())));
    assert!(app.alert_window_failed && matches!(app.modal, Some(Modal::Threat(..))));
    std::fs::remove_dir_all(home).unwrap();
}

/// Quitting drops the async runtime, which waits for every task on its
/// blocking pool. Waits that never end (like listening for another copy
/// of Sauron) must run on their own threads, or quitting hangs.
#[test]
fn quitting_never_waits_for_endless_background_waits() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.spawn(async {
        let _ = off_runtime("endless wait", || {
            std::thread::sleep(Duration::from_secs(3600))
        })
        .await;
    });
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    drop(runtime);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_locked_keyring_moves_the_old_face_profile_once_it_opens() {
    let home = std::env::temp_dir().join(format!("sg-deferred-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    let feed = app.feed.len();
    // Locked: said once, then tried again every minute without a word.
    for _ in 0..2 {
        let _ = app.update(Msg::ProfileSecured(Err(
            sauron::face::keyring::LOCKED.into()
        )));
        assert!(app.profile_deferred);
        let _ = app.update(Msg::ProfileRetry);
    }
    assert_eq!(app.feed.len(), feed + 1);
    // Moved (or nothing to move): no more retries.
    let _ = app.update(Msg::ProfileSecured(Ok(false)));
    assert!(!app.profile_deferred);
    // Events go to audit.log alone, alerts included.
    app.log("camera", "cheese is using your camera");
    let _ = app.update(Msg::OldLogRemoved(Ok(true)));
    let audit = std::fs::read_to_string(&app.p.audit_log).unwrap();
    assert!(
        audit.contains("camera: cheese is using your camera"),
        "{audit}"
    );
    assert!(audit.contains("detailed_log_removed"), "{audit}");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn another_accounts_shell_alerts_and_the_log_keeps_the_whole_command() {
    let home = std::env::temp_dir().join(format!("sg-foreign-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = false;
    app.c.allow_bocal = false;
    let hash = "f".repeat(64);
    let activity = sauron::foreign::Activity {
        user: "bocal".into(),
        uid: 1500,
        pid: 4242,
        tty: "pts/0".into(),
        command: format!("bash -c curl {hash}"),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: None,
        parents: Vec::new(),
    };
    let before = app.unseen;
    let _ = app.update(Msg::Foreign(activity));
    assert_eq!(app.unseen, before + 1);
    let alert = app.last_alert.clone().unwrap();
    assert!(alert.contains("bocal is active on terminal pts/0"));
    assert!(!alert.contains(&hash), "the alert stays readable");
    let plain = std::fs::read_to_string(&app.p.audit_log).unwrap_or_default();
    assert!(plain.contains("bocal"), "{plain}");
    assert!(
        plain.contains("curl") && plain.contains(&hash),
        "audit.log keeps the full executed command: {plain}"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_browser_setup_walks_through_its_steps() {
    let home = std::env::temp_dir().join(format!("sg-guide-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    let _ = app.update(Msg::BrowserGuide(None));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(Guide::Vault))));
    let _ = app.update(Msg::GuideNext);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Browsers))
    ));
    let _ = app.update(Msg::GuideNext);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    // Nothing chosen: no going on.
    let _ = app.update(Msg::GuideNext);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    // Until the setup was finished once, a browser's card starts with
    // the explanation too.
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::BrowserGuide(Some("firefox")));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(Guide::Vault))));
    // After that it starts at choosing, already picked.
    let _ = app.update(Msg::Close);
    app.c.browser_intro_seen = true;
    let _ = app.update(Msg::BrowserGuide(Some("firefox")));
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    assert!(app.guide_picked.contains("firefox"));
    let _ = app.update(Msg::GuidePick("firefox", false));
    assert!(app.guide_picked.is_empty());
    let _ = app.update(Msg::GuideBack);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Browsers))
    ));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn console_activity_only_reaches_the_audit_log() {
    let home = std::env::temp_dir().join(format!("sg-console-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    let (unseen, feed) = (app.unseen, app.feed.len());
    let xorg = sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 3049762,
        tty: "tty7".into(),
        command: "/usr/lib/xorg/Xorg -core :0 vt7".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: Some("the desktop's display server"),
        parents: Vec::new(),
    };
    let _ = app.update(Msg::Foreign(xorg));
    assert_eq!(
        (app.unseen, app.feed.len()),
        (unseen, feed),
        "no alert, no feed line"
    );
    assert!(app.alert.is_none() && app.modal.is_none());
    let audit = std::fs::read_to_string(&app.p.audit_log).unwrap();
    assert!(
        audit.contains("foreign_activity") && audit.contains("tty=tty7"),
        "{audit}"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_login_already_over_still_alerts_once() {
    let home = std::env::temp_dir().join(format!("sg-wtmp-login-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = false;
    app.c.allow_bocal = false;
    app.user_name = "me".into();
    let login = sauron::logins::Login {
        user: "bocal".into(),
        line: "pts/0".into(),
        host: "10.23.1.3".into(),
        time: 1_795_000_000,
    };
    let before = app.unseen;
    let _ = app.update(Msg::Login(login.clone()));
    assert_eq!(app.unseen, before + 1);
    // logind saw the same login: one alert, not two.
    let _ = app.update(Msg::Sessions(
        0,
        Ok(BTreeSet::from([
            "bocal (uid 1500) from 10.23.1.3, session 7".into(),
        ])),
    ));
    assert_eq!(app.unseen, before + 1);
    // A login from somewhere else is its own alert.
    let other = sauron::logins::Login {
        host: "10.23.1.9".into(),
        ..login
    };
    let _ = app.update(Msg::Login(other));
    assert_eq!(app.unseen, before + 2);
    std::fs::remove_dir_all(home).unwrap();
}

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
fn login_warning_survives_outage_without_repeating_or_acting_on_stale_results() {
    let home = std::env::temp_dir().join(format!("sg-sessions-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let sample = Msg::Sessions(0, Ok(BTreeSet::from(["c42".into()])));
    let _ = app.update(sample.clone());
    assert!(matches!(app.alert, Some(Modal::Session(_))));
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(Msg::Sessions(0, Err(())));
    assert!(app.limited_coverage());
    let _ = app.update(sample.clone());
    assert!(!app.limited_coverage());
    assert!(app.alert.is_none() && app.modal.is_none());
    let _ = app.update(Msg::Toggle(Switch::Sessions, false));
    app.save();
    assert!(!Config::load(&app.p).unwrap().watch_sessions);
    let _ = app.update(Msg::Toggle(Switch::Sessions, true));
    let _ = app.update(sample);
    assert!(app.alert.is_none() && app.modal.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn erase_waits_for_typed_confirmation_and_remove_all_needs_a_password() {
    let home = std::env::temp_dir().join(format!(
        "sg-reset-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    let _ = app.update(Msg::ErasePrompt);
    assert!(matches!(app.modal, Some(Modal::EraseVault)));
    let _ = app.update(Msg::EraseText("erase".into()));
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && app.error.contains("ERASE"));
    let _ = app.update(Msg::EraseText("ERASE".into()));
    let _ = app.update(Msg::Confirm);
    assert!(app.busy, "typing ERASE starts the erase");
    let _ = app.update(Msg::Reset(Ok("Vault erased.".into())));
    assert!(!app.busy && app.modal.is_none() && app.erase_confirm.is_empty());

    let _ = app.update(Msg::RemoveAllPrompt);
    assert!(matches!(app.modal, Some(Modal::RemoveAll)));
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && !app.error.is_empty(), "a password is required");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn startup_puts_back_a_deleted_protected_folder() {
    let home = std::env::temp_dir().join(format!(
        "sg-heal-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let paths = AppPaths::from_home(home.clone());
    let folder = home.join("Documents/very_secret_files_pls");
    use sha2::Digest;
    let digest = sha2::Sha256::digest(folder.as_os_str().as_encoded_bytes());
    let store = paths.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(store.join("cipher")).unwrap();
    std::fs::set_permissions(
        &paths.vault_dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    std::fs::write(store.join("path"), folder.as_os_str().as_encoded_bytes()).unwrap();
    std::fs::write(store.join("mount-id"), "1:1").unwrap();

    let (app, _) = App::new((paths, Config::default(), Tab::Monitor));
    assert!(folder.is_dir(), "the deleted folder is back");
    assert!(app.feed.iter().any(|f| f.text.contains("put it back")));
    assert_eq!(app.count, Ok(1));
    // Still locked, so the recreated folder is closed until unlocked.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn master_switch_keeps_selected_detectors_and_vault_preferences() {
    let home = std::env::temp_dir().join(format!(
        "sg-switch-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    let _ = app.update(Msg::Toggle(Switch::Monitoring, false));
    assert!(!app.active());
    assert!(app.c.watch_vnc && !app.c.auto_alert_modal);
    let _ = app.update(Msg::Background);
    assert!(!app.focused);
    let _ = app.update(Msg::Toggle(Switch::Monitoring, true));
    assert!(app.active());
    assert!(Config::load(&app.p).unwrap().monitoring);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn shutdown_does_not_wait_for_session_watch_or_off_runtime_tasks() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let _ = off_runtime("slow test", move || {
            let _ = started_tx.send(());
            std::thread::sleep(Duration::from_secs(30));
        })
        .await;
    });
    let (sess_tx, sess_rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _watcher = crate::sessions::watch(move |result| {
            let _ = tx.send(result);
        })
        .unwrap();
        let _ = rx.recv().await;
        let _ = sess_tx.send(());
        std::future::pending::<()>().await;
    });
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    sess_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let start = Instant::now();
    drop(rt);
    assert!(start.elapsed() < Duration::from_secs(1));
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
fn forget_face_asks_for_password_when_folders_are_unlocked_and_stays_on_error() {
    let home = std::env::temp_dir().join(format!(
        "sg-forget-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    // Simulate an unlocked encrypted folder: 0 locked, 1 unlocked.
    app.count = Ok(0);
    app.open_dirs.insert(home.join("Private"));
    assert!(app.has_encrypted_folders());
    app.open(Modal::ForgetFace);
    // Empty password stays on ForgetFace with an error instead of calling forget_face.
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && matches!(app.modal, Some(Modal::ForgetFace)));
    assert!(!app.error.is_empty());
    // A wrong-password error also stays on ForgetFace so the user can retry.
    app.busy = true;
    let _ = app.update(Msg::FaceProfileChanged(Err("Wrong password".into())));
    assert!(!app.busy && matches!(app.modal, Some(Modal::ForgetFace)));
    assert_eq!(app.error, "Wrong password");
    // Success returns cleanly to FaceSettings.
    app.busy = true;
    let _ = app.update(Msg::FaceProfileChanged(Ok(())));
    assert!(!app.busy && matches!(app.modal, Some(Modal::FaceSettings)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn gocryptfs_status_tracks_missing_outdated_and_available_updates() {
    let home = std::env::temp_dir().join(format!(
        "sg-gcfs-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    let old = vault::GocryptfsVersion {
        major: 1,
        minor: 7,
        patch: 1,
    };
    let current = vault::GocryptfsVersion {
        major: 1,
        minor: 8,
        patch: 0,
    };
    let newer = vault::GocryptfsVersion {
        major: 2,
        minor: 4,
        patch: 0,
    };
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Missing {
            reason: "Not found".into(),
            can_install: true,
        },
    ));
    assert!(!app.helper_ready && !app.helper_outdated && app.helper_can_install);
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Outdated {
            path: PathBuf::from("/usr/bin/gocryptfs"),
            version: old,
            update_available: Some(newer),
        },
    ));
    assert!(app.helper_ready && app.helper_outdated && app.helper_update == Some(newer));
    assert!(app.helper_status.contains("1.7.1") && app.helper_status.contains("2.4.0"));
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Ready {
            path: PathBuf::from("/usr/bin/gocryptfs"),
            version: Some(current),
            update_available: None,
        },
    ));
    assert!(app.helper_ready && !app.helper_outdated && app.helper_update.is_none());
    assert!(app.helper_status.contains("1.8.0"));
    // An answer from an older check is ignored.
    let stale = app.helper_check.wrapping_sub(1);
    let _ = app.update(Msg::GocryptfsChecked(
        stale,
        vault::GocryptfsStatus::Missing {
            reason: "old".into(),
            can_install: true,
        },
    ));
    assert!(app.helper_ready && app.helper_status.contains("1.8.0"));
    // A refused copy keeps its reason; an unreadable one isn't called fine.
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Refused {
            reason: "Unsafe vault executable: /x/gocryptfs".into(),
            can_install: true,
        },
    ));
    assert!(
        !app.helper_ready
            && app
                .helper_refused
                .as_deref()
                .is_some_and(|r| r.contains("Unsafe"))
    );
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Unreadable {
            path: PathBuf::from("/usr/bin/gocryptfs"),
            error: "it exited with exit status: 1".into(),
            update_available: Some(newer),
        },
    ));
    assert!(app.helper_ready && app.helper_refused.is_none() && app.helper_update == Some(newer));
    assert!(app
        .helper_status
        .contains("Couldn't read the gocryptfs version"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn phone_unlock_flow_ignores_stale_events_cancels_on_close_and_fills_passwords() {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    use aes_gcm::{Aes256Gcm, Nonce};
    use sauron::phone::Event;
    use sha2::{Digest, Sha256};

    let home = std::env::temp_dir().join(format!(
        "sg-phone-flow-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));

    // PhoneUse without setup shows an error and starts nothing.
    let _ = app.update(Msg::Open(Mode::Decrypt));
    let _ = app.update(Msg::PhoneUse(PhoneFill::Pass));
    assert!(app.phone.is_none());
    assert_eq!(app.error, vault::phone::NOT_SET_UP);

    // PhoneSetup walks through the guided iOS steps: Security -> HowItWorks -> Password.
    let _ = app.update(Msg::PhoneSetup);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Security))
    ));
    let _ = app.update(Msg::PhoneStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::HowItWorks))
    ));
    let _ = app.update(Msg::PhoneStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Password))
    ));
    let _ = app.update(Msg::PhoneStepBack);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::HowItWorks))
    ));
    let _ = app.update(Msg::PhoneStepNext);
    // Password step requires encrypted folders first.
    let _ = app.update(Msg::Confirm);
    assert!(app.phone.is_none() && app.error.contains("encrypted folders first"));

    // Register an encrypted folder fixture.
    let folder = home.join("Private");
    std::fs::create_dir_all(&folder).unwrap();
    let digest = Sha256::digest(folder.as_os_str().as_encoded_bytes());
    let store = app.p.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(store.join("cipher")).unwrap();
    std::fs::set_permissions(
        &app.p.vault_dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    std::fs::write(store.join("path"), folder.as_os_str().as_encoded_bytes()).unwrap();
    std::fs::write(store.join("mount-id"), "1:1").unwrap();
    std::fs::write(store.join("cipher/gocryptfs.conf"), b"conf-v1").unwrap();
    app.refresh_vault();
    assert!(app.has_encrypted_folders() && !app.phone_enrolled);

    // Empty password refuses; entering one starts pairing.
    let _ = app.update(Msg::Confirm);
    assert!(app.phone.is_none() && app.error == "Enter your folder password.");
    let _ = app.update(Msg::Pass("correct horse".into()));
    let _ = app.update(Msg::Confirm);
    let run_id = app.phone.as_ref().expect("phone pairing started").id;
    assert_eq!(
        app.phone.as_ref().unwrap().stage,
        sauron::phone::Stage::Preparing
    );
    assert!(app.error.is_empty());

    // Events for a stale or wrong run id are ignored.
    let _ = app.update(Msg::PhoneEvent(
        run_id + 99,
        Event::Status("wrong run".into()),
    ));
    let _ = app.update(Msg::PhoneEvent(
        run_id + 99,
        Event::Paired(Err("stale failure".into())),
    ));
    assert_eq!(app.phone.as_ref().unwrap().status, "Getting ready…");
    assert!(app.error.is_empty());

    // Progress events for the active run update QR, stage and status.
    let _ = app.update(Msg::PhoneEvent(
        run_id,
        Event::Qr("FIDO:/1234567890".into()),
    ));
    assert_eq!(app.phone.as_ref().unwrap().stage, sauron::phone::Stage::Qr);
    let _ = app.update(Msg::PhoneEvent(
        run_id,
        Event::Stage(sauron::phone::Stage::Connecting),
    ));
    let _ = app.update(Msg::PhoneEvent(
        run_id,
        Event::Status("Connecting to your phone…".into()),
    ));
    assert!(app.phone.as_ref().unwrap().qr.is_some());
    assert_eq!(
        app.phone.as_ref().unwrap().stage,
        sauron::phone::Stage::Connecting
    );
    assert_eq!(
        app.phone.as_ref().unwrap().status,
        "Connecting to your phone…"
    );

    // Close cancels the running phone request first without closing the modal.
    let _ = app.update(Msg::Close);
    assert!(app.phone.is_none());
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Password))
    ));
    assert_eq!(&*app.pass, "correct horse");
    // Late event from the cancelled run is ignored.
    let _ = app.update(Msg::PhoneEvent(
        run_id,
        Event::Paired(Err("late error".into())),
    ));
    assert!(app.error.is_empty());
    // Finishing setup transitions cleanly to the Ready celebration step.
    app.busy = true;
    let _ = app.update(Msg::PhoneSaved(Ok(())));
    assert!(
        !app.busy
            && app.pass.is_empty()
            && matches!(app.modal, Some(Modal::PhoneSetup(PhoneStep::Done)))
    );
    // Close on Done closes the sheet.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());

    // Write a valid phone-key bound to conf-v1 so PhoneUse can run offline.
    let cred = b"cred-1";
    let salt = [3u8; 32];
    let secret = [7u8; 32];
    let nonce = [9u8; 12];
    let mut bind_hash = Sha256::new();
    bind_hash.update(Sha256::digest(b"conf-v1"));
    let binding = format!("{:x}", bind_hash.finalize());
    let mut aad = b"sauron-phone 1".to_vec();
    for part in [cred.as_slice(), salt.as_slice(), binding.as_bytes()] {
        aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
        aad.extend_from_slice(part);
    }
    let mut key = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(Some(&salt), &secret)
        .expand(b"sauron phone unlock v1", &mut key)
        .unwrap();
    let sealed = Aes256Gcm::new_from_slice(&key)
        .unwrap()
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: b"correct horse",
                aad: &aad,
            },
        )
        .unwrap();
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let record = format!(
        "sauron-phone 1\ncredential {}\nsalt {}\nbinding {}\nnonce {}\npassword {}\n",
        hex(cred),
        hex(&salt),
        binding,
        hex(&nonce),
        hex(&sealed),
    );
    let record_path = app.p.vault_dir.join("phone-key");
    std::fs::write(&record_path, record).unwrap();
    app.refresh_vault();
    assert!(app.phone_enrolled);

    // Current-password fill populates current_password without submitting.
    app.open(Modal::ChangePassword);
    let _ = app.update(Msg::PhoneUse(PhoneFill::Current));
    let cur_id = app.phone.as_ref().unwrap().id;
    // Switching to another modal cancels an in-flight phone request.
    app.open(Modal::ChangePassword);
    assert!(app.phone.is_none());
    let _ = app.update(Msg::PhoneEvent(
        cur_id,
        Event::Secret(Ok(Zeroizing::new(secret))),
    ));
    assert!(app.current_password.is_empty());

    let _ = app.update(Msg::PhoneUse(PhoneFill::Current));
    let cur_id = app.phone.as_ref().unwrap().id;
    let _ = app.update(Msg::PhoneEvent(
        cur_id,
        Event::Secret(Ok(Zeroizing::new(secret))),
    ));
    assert_eq!(&*app.current_password, "correct horse");
    assert!(!app.busy && matches!(app.modal, Some(Modal::ChangePassword)));

    // Folder-password fill submits the active prompt and records phone_used.
    let _ = app.update(Msg::Open(Mode::Decrypt));
    let _ = app.update(Msg::PhoneUse(PhoneFill::Pass));
    let dec_id = app.phone.as_ref().unwrap().id;
    let _ = app.update(Msg::PhoneEvent(
        dec_id,
        Event::Secret(Ok(Zeroizing::new([8u8; 32]))),
    ));
    assert!(!app.busy && !app.error.is_empty());
    let _ = app.update(Msg::PhoneUse(PhoneFill::Pass));
    let dec_id = app.phone.as_ref().unwrap().id;
    let _ = app.update(Msg::PhoneEvent(
        dec_id,
        Event::Secret(Ok(Zeroizing::new(secret))),
    ));
    assert!(app.busy, "the decrypted password submitted Unlock");
    assert!(std::fs::read_to_string(&app.p.audit_log)
        .unwrap()
        .contains("phone_used"));
    app.busy = false;

    // After a password change, phone unlock is turned off and its record removed.
    app.open(Modal::ChangePassword);
    let _ = app.update(Msg::PasswordChanged(Ok(())));
    assert!(!app.phone_enrolled && !record_path.exists());
    assert!(app.notice.contains("Phone unlock was turned off"));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn vault_split_inspector_tracks_selection_unlock_method_and_quick_actions() {
    let home = std::env::temp_dir().join(format!(
        "sg-vault-split-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(home.join("Private")).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));

    // QuickPhone opens guided setup when no phone is paired yet.
    let _ = app.update(Msg::QuickPhone);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Security))
    ));
    let _ = app.update(Msg::Close);

    // LockAll with nothing protected opens the browser & folder guide.
    let _ = app.update(Msg::LockAll);
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    let _ = app.update(Msg::Close);

    // Selecting a Vault item records it cleanly.
    let private = home.join("Private");
    let _ = app.update(Msg::SelectVault(VaultPick::Folder(private.clone())));
    assert_eq!(app.vault_selected, Some(VaultPick::Folder(private)));

    // Unlock method updates last_opened_how only after a successful decrypt.
    app.unlock_pending_how = Some(UnlockHow::Phone);
    let _ = app.update(Msg::Done(Err("wrong key".into())));
    assert_eq!(app.last_opened_how, None);

    app.unlock_pending_how = Some(UnlockHow::Phone);
    let _ = app.update(Msg::Done(Ok(VaultOutcome {
        decrypted: true,
        ..Default::default()
    })));
    assert_eq!(app.last_opened_how, Some(UnlockHow::Phone));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn share_vault_encryption_requires_active_vault_and_blocks_accept_while_locked() {
    use sauron::share::{ShareEvent, TransferDirection, TransferState};
    use std::net::{IpAddr, Ipv4Addr};

    let home = std::env::temp_dir().join(format!(
        "sg-share-vault-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Share));

    // With Vault off, the Share Vault encryption option is unavailable and toggling is a no-op.
    assert!(!app.share_vault_enabled());
    let _ = app.update(Msg::ShareToggleVaultEncrypt(true));
    assert!(!app.c.share_encrypt_vault);
    assert!(app.modal.is_none());

    // Turn Vault on (gocryptfs ready + at least one encrypted folder).
    app.helper_ready = true;
    app.count = Ok(1);
    assert!(app.share_vault_enabled());

    // Enabling Vault encryption when ~/Sauron-Share isn't enrolled yet opens the enrollment modal.
    let _ = app.update(Msg::ShareToggleVaultEncrypt(true));
    assert!(matches!(
        &app.modal,
        Some(Modal::ShareVaultEnroll(p)) if p == &home.join("Sauron-Share")
    ));
    let _ = app.update(Msg::Close);

    // When Share Vault encryption is enabled while Vault is locked, accepting a file offer
    // refuses to write plaintext and prompts for Vault unlock first.
    app.c.share_encrypt_vault = true;
    assert!(app.share_vault_locked());
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 2,
        peer_host: "c2r9p3".into(),
        peer_ip: IpAddr::V4(Ipv4Addr::new(10, 12, 9, 3)),
        name: "secret.pdf".into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 1024,
        paired: false,
    }));
    let _ = app.update(Msg::ShareAccept(2));
    assert_eq!(app.share.pending_vault_accept, Some(2));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert!(matches!(
        app.share.transfers[0].state,
        TransferState::PendingAccept
    ));
    assert_eq!(app.share.transfers[0].direction, TransferDirection::Receive);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_share_card_tracks_send_receive_progress_and_completion() {
    use sauron::share::{ShareEvent, TransferDirection, TransferState};
    use std::net::{IpAddr, Ipv4Addr};

    let home = std::env::temp_dir().join(format!(
        "sg-home-share-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.focused = true;

    // Quiet idle Home card costs zero redraws.
    assert!(!app.share.home_animating());
    let _ = app.view();

    // Listening mode animates radar + clickable PIN chip on Home.
    app.share.pin = "982141".into();
    let _ = app.update(Msg::ShareToggleReceive(true));
    assert!(app.share.home_animating());
    let _ = app.view();

    // Incoming offer surfaces on Home.
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 2,
        peer_host: "c2r9p3".into(),
        peer_ip: IpAddr::V4(Ipv4Addr::new(10, 12, 9, 3)),
        name: "weights.bin".into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 1000,
        paired: false,
    }));
    assert!(app.share.pending_offer().is_some());
    let _ = app.view();

    // Active file receive shows live download progress on Home.
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferProgress {
        id: 2,
        done_bytes: 640,
        bytes_per_sec: 95_000_000,
    }));
    let active = app.share.active_transfer().expect("active receive");
    assert_eq!(active.direction, TransferDirection::Receive);
    assert!(matches!(
        active.state,
        TransferState::Active {
            done_bytes: 640,
            ..
        }
    ));
    let _ = app.view();

    // Completion transitions to recent_done (Saved) without losing details.
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
        id: 2,
        saved_to: Some(home.join("Downloads/weights.bin")),
        received_text: None,
    }));
    assert!(app.share.active_transfer().is_none());
    let done = app.share.recent_done().expect("recent saved");
    assert_eq!(done.direction, TransferDirection::Receive);
    assert_eq!(done.name, "weights.bin");
    assert!(!done.saved_in_vault);
    let _ = app.view();

    // Clearing finished transfers + turning receive off returns cleanly to quiet idle.
    let _ = app.update(Msg::ShareClearDone);
    let _ = app.update(Msg::ShareToggleReceive(false));
    assert!(app.share.recent_done().is_none());
    assert!(!app.share.home_animating());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn logtime_view_renders_clean_cards_and_home_summary() {
    let home = std::env::temp_dir().join(format!(
        "sauron-logtime-ui-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::LogTime));

    app.logtime.snap.today_secs = 4 * 3600 + 12 * 60;
    app.logtime.snap.week_secs = 18 * 3600 + 40 * 60;
    app.logtime.snap.month_secs = 72 * 3600 + 5 * 60;
    let _ = app.view();

    // Selecting Sunday (`6`) updates Config on disk and re-renders both Log time and Home cleanly.
    let _ = app.update(Msg::LogTimeSetWeekStart(6));
    assert_eq!(app.c.week_start, 6);
    assert_eq!(Config::load(&paths).unwrap().week_start, 6);
    let _ = app.view();

    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.view();

    // The first visit owns the modal until setup finishes.
    let _ = app.update(Msg::Tab(Tab::LogTime));
    assert!(matches!(app.modal, Some(Modal::LogTimeSetup(_))));
    let _ = app.update(Msg::LogTimeSetupDone);
    assert!(app.modal.is_none());
    app.logtime.snap.trailing_7_days[1] = (3 * 3600, true);
    app.logtime.snap.timelines[1] = sauron::logtime::DayTimeline {
        active_secs: 3 * 3600,
        locked_secs: 20 * 60,
        gross_secs: 3 * 3600 + 20 * 60,
        first_start: Some(1_795_000_000),
        segments: vec![
            sauron::logtime::TimelineSegment {
                start: 1_795_000_000,
                end: 1_795_005_400,
                kind: sauron::logtime::SegmentKind::InUse,
            },
            sauron::logtime::TimelineSegment {
                start: 1_795_005_400,
                end: 1_795_006_600,
                kind: sauron::logtime::SegmentKind::Locked,
            },
        ],
        hosts: vec!["c1r6p2".into()],
    };
    let _ = app.update(Msg::LogTimeSelectDay(Some(1)));
    assert_eq!(app.logtime.selected_days_ago, Some(1));
    let _ = app.view();
    assert!(matches!(app.modal, Some(Modal::LogTimeDay)));
    let _ = app.update(Msg::LogTimeTimelineView(TimelineView::FullDay));
    assert_eq!(app.logtime.timeline_view, Some(TimelineView::FullDay));
    // Clicking the same day again closes its sheet.
    let _ = app.update(Msg::LogTimeSelectDay(Some(1)));
    assert_eq!(app.logtime.selected_days_ago, None);
    assert!(app.modal.is_none());
    for range in [
        types::LogRange::Previous,
        types::LogRange::Month,
        types::LogRange::Week,
    ] {
        let _ = app.update(Msg::LogTimeRange(range));
        assert_eq!(app.logtime.range, range);
        let _ = app.view();
    }
    let _ = app.update(Msg::LogTimeSelectDay(Some(13)));
    assert_eq!(app.logtime.selected_days_ago, Some(13));
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::LogTimeClock);
    assert!(matches!(app.modal, Some(Modal::LogTimeClock)));
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::LogTimeHistory {
        previous: false,
        index: 0,
    });
    let _ = app.update(Msg::LogTimeHistory {
        previous: true,
        index: 6,
    });
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeHistory {
            previous: true,
            index: 6
        })
    ));
    let _ = app.update(Msg::Close);
    assert!(app.backdrop.since.is_none() && app.backdrop.image.is_none());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn discord_modal_opens_copies_link_and_closes() {
    let home = std::env::temp_dir().join(format!(
        "sauron-discord-ui-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.focused = true;

    let _ = app.update(Msg::ShowDiscord);
    assert!(matches!(app.modal, Some(Modal::Discord)));
    assert!(app.discord_copied_at.is_none());
    let _ = app.view();

    let _ = app.update(Msg::CopyDiscordLink);
    assert!(app.discord_copied_at.is_some());
    assert!(app.animating());
    let _ = app.view();

    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn logtime_first_time_setup_wizard_steps_and_persists() {
    let home = std::env::temp_dir().join(format!(
        "sauron-logtime-setup-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Home));
    app.focused = true;

    assert!(!app.c.logtime_setup_seen);
    assert!(app.modal.is_none());

    // First visit to Log time opens Step 1 of the animated setup wizard.
    let _ = app.update(Msg::Tab(Tab::LogTime));
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::HowItWorks))
    ));
    assert!(app.animating());
    let _ = app.view();

    // Step 1 -> Step 2 (Limitations) -> Step 3 (WeekStart).
    let _ = app.update(Msg::LogTimeStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::Limitations))
    ));
    let _ = app.view();

    let _ = app.update(Msg::LogTimeStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::WeekStart))
    ));
    let _ = app.update(Msg::LogTimeSetWeekStart(6));
    assert_eq!(app.c.week_start, 6);
    let _ = app.view();

    // Finishing marks logtime_setup_seen on disk and closes the wizard.
    let _ = app.update(Msg::LogTimeSetupDone);
    assert!(app.modal.is_none());
    assert!(app.c.logtime_setup_seen);
    let loaded = Config::load(&paths).unwrap();
    assert!(loaded.logtime_setup_seen);
    assert_eq!(loaded.week_start, 6);

    // Visiting Log time again does NOT reopen the first-time popup.
    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.update(Msg::Tab(Tab::LogTime));
    assert!(app.modal.is_none());

    // Reopening manually ("How it works") still works anytime.
    let _ = app.update(Msg::LogTimeShowSetup);
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::HowItWorks))
    ));

    std::fs::remove_dir_all(home).unwrap();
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
fn share_manual_lookup_banner_clears_on_discovery_or_timeout_error() {
    use sauron::share::{PeerInfo, PeerLookupStatus, ShareEvent};
    use std::net::{IpAddr, Ipv4Addr};

    let home = std::env::temp_dir().join(format!(
        "sauron-share-lookup-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Share));

    // Submitting before ShareService connects shows a clear error rather than getting stuck.
    let _ = app.update(Msg::ShareAddHostChanged("c1r6p2".into()));
    let _ = app.update(Msg::ShareAddHostSubmit);
    assert!(app.share.looking_host.is_none());
    assert!(app
        .share
        .banner
        .as_ref()
        .is_some_and(|(m, err)| *err && m.contains("still starting")));

    // Connect a Share command channel.
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));

    // Submitting a cluster post shows "Looking…" immediately.
    let _ = app.update(Msg::ShareAddHostChanged("c1r6p2".into()));
    let _ = app.update(Msg::ShareAddHostSubmit);
    assert_eq!(app.share.looking_host.as_deref(), Some("c1r6p2"));
    assert!(app
        .share
        .banner
        .as_ref()
        .is_some_and(|(m, err)| !err && m.contains("Looking for Sauron on c1r6p2")));

    // Drain commands up to AddPeerHost("c1r6p2").
    let mut saw_add = false;
    while let Ok(cmd) = cmd_rx.try_recv() {
        if matches!(cmd, sauron::share::ShareCmd::AddPeerHost(ref h) if h == "c1r6p2") {
            saw_add = true;
        }
    }
    assert!(saw_add);

    // Probing updates resolved IP; when the peer responds (even under a different reported host),
    // PeersUpdated matches by IP and clears the "Looking…" banner cleanly.
    let peer_ip = IpAddr::V4(Ipv4Addr::new(10, 11, 6, 2));
    let _ = app.update(Msg::ShareEvent(ShareEvent::PeerLookup(
        PeerLookupStatus::Probing {
            host: "c1r6p2".into(),
            ip: peer_ip,
        },
    )));
    assert_eq!(app.share.looking_ip, Some(peer_ip));

    let _ = app.update(Msg::ShareEvent(ShareEvent::PeersUpdated(vec![PeerInfo {
        host: "c1r6p2-alias".into(),
        user: "peer".into(),
        ip: peer_ip,
        tcp_port: 41337,
        relation: "cluster 1".into(),
        receiving: true,
    }])));
    assert!(app.share.looking_host.is_none());
    assert!(app.share.looking_ip.is_none());
    assert!(app.share.banner.is_none());

    // When a second lookup times out / fails, banner switches to error and stops looking.
    let _ = app.update(Msg::ShareAddHostChanged("c9r9p9".into()));
    let _ = app.update(Msg::ShareAddHostSubmit);
    let _ = app.update(Msg::ShareEvent(ShareEvent::PeerLookup(
        PeerLookupStatus::Failed("No response from c9r9p9".into()),
    )));
    assert!(app.share.looking_host.is_none());
    assert!(app.share.looking_ip.is_none());
    assert!(app
        .share
        .banner
        .as_ref()
        .is_some_and(|(m, err)| *err && m.contains("No response from c9r9p9")));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn ignored_connections_log_silently_without_popups_notifications_or_badges() {
    let home = std::env::temp_dir().join(format!(
        "sauron-ignore-silent-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Settings));

    // Add a custom school server IP via the Settings ignore form.
    let _ = app.update(Msg::IgnoreHost("10.23.1.3".into()));
    let _ = app.update(Msg::IgnoreLabel("School SSH".into()));
    let _ = app.update(Msg::SaveIgnoreRule);
    assert_eq!(
        app.c.ignored_hosts.get("10.23.1.3").map(String::as_str),
        Some("School SSH")
    );
    assert_eq!(
        Config::load(&paths)
            .unwrap()
            .ignored_hosts
            .get("10.23.1.3")
            .map(String::as_str),
        Some("School SSH")
    );

    let ignored_peer = sauron::net_watch::Peer {
        protocol: "SSH",
        ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 23, 1, 3)),
        remote: 41538,
        local_ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 12, 8, 2)),
        local: 22,
        outbound: false,
        state: "ESTAB",
    };

    let _ = app.update(Msg::Network {
        previous: [false, false],
        peers: Vec::new(),
        closed: Vec::new(),
        ignored: vec![(ignored_peer.clone(), "School SSH".into())],
        ignored_closed: vec![(ignored_peer, "School SSH".into())],
        vnc_events: Vec::new(),
    });

    // Zero popups, zero alerts, zero review counts!
    assert_eq!(app.unseen, 0);
    assert_eq!(app.review, [0, 0, 0]);
    assert!(app.alert.is_none());
    assert!(app.modal.is_none());
    assert!(app.pending.is_empty());

    // Both open and close were written to audit.log with full protocol/direction/state info.
    let audit_txt = std::fs::read_to_string(&paths.audit_log).unwrap();
    assert!(audit_txt.contains("ignored_connection: [ignored: School SSH] SSH INBOUND (TCP)"));
    assert!(audit_txt.contains("local=10.12.8.2:22 remote=10.23.1.3:41538 state=ESTAB"));
    assert!(audit_txt
        .contains("ignored_connection_closed: [ignored: School SSH] CLOSED SSH INBOUND (TCP)"));

    // Removing the rule updates Config cleanly.
    let _ = app.update(Msg::DropIgnoreRule("10.23.1.3".into()));
    assert!(!app.c.ignored_hosts.contains_key("10.23.1.3"));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn resized_window_size_persists_on_background_and_restores_on_start() {
    let home = std::env::temp_dir().join(format!(
        "sauron-ui-size-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Home));

    let _ = app.update(Msg::Resized(iced::Size::new(1280., 820.)));
    assert_eq!(app.c.ui.window_width, 1280);
    assert_eq!(app.c.ui.window_height, 820);
    assert!(app.ui_dirty_at.is_some());

    // Closing to background flushes the pending UX save immediately.
    let _ = app.update(Msg::Background);
    assert!(app.ui_dirty_at.is_none());

    let loaded = Config::load(&paths).unwrap();
    assert_eq!(loaded.ui.window_width, 1280);
    assert_eq!(loaded.ui.window_height, 820);

    let (restored, _) = App::new((paths, loaded, Tab::Home));
    assert_eq!(restored.window_size, iced::Size::new(1280., 820.));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn password_grace_skips_unlock_prompt_within_3_min_but_never_bypasses_sensitive_actions() {
    let home = std::env::temp_dir().join(format!(
        "sauron-pass-grace-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));

    // Arm the 3-minute grace window as if a typed password unlock succeeded.
    app.pending_grace_pass = Some(Zeroizing::new("secret-pass".into()));
    let _ = app.update(Msg::Done(Ok(VaultOutcome {
        decrypted: true,
        ..Default::default()
    })));
    assert!(app.pass_grace_remaining().is_some());

    // Normal decrypt uses cached password directly without opening Modal::Pass.
    let _ = app.update(Msg::Open(Mode::Decrypt));
    assert!(app.busy);
    assert!(app.modal.is_none());
    app.busy = false;

    // Sensitive actions ALWAYS open their password modal and NEVER bypass it.
    let _ = app.update(Msg::ChangePassword);
    assert!(matches!(app.modal, Some(Modal::ChangePassword)));
    assert!(app.pass.is_empty() && app.current_password.is_empty());
    let _ = app.update(Msg::Close);

    let _ = app.update(Msg::FaceSettings);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));
    assert!(app.pass.is_empty());
    let _ = app.update(Msg::Close);

    let _ = app.update(Msg::PhoneRemove);
    assert!(matches!(app.modal, Some(Modal::PhoneForget)));
    assert!(app.pass.is_empty());
    let _ = app.update(Msg::Close);

    let _ = app.update(Msg::RemoveAllPrompt);
    assert!(matches!(app.modal, Some(Modal::RemoveAll)));
    assert!(app.pass.is_empty());
    let _ = app.update(Msg::Close);

    // Explicit LockAll clears the grace cache immediately.
    let _ = app.update(Msg::LockAll);
    assert!(app.pass_grace_remaining().is_none());

    // Re-arm, then verify screen lock clears it immediately too.
    app.arm_pass_grace(Zeroizing::new("secret-pass".into()));
    assert!(app.pass_grace_remaining().is_some());
    let snap = sauron::logtime::Snapshot {
        currently_locked: true,
        ..Default::default()
    };
    let shutdown = sauron::logtime::watcher::ShutdownHandle::noop_for_tests();
    let _ = app.update(Msg::LogTimeUpdated(Box::new(snap), shutdown));
    assert!(app.pass_grace_remaining().is_none());

    // Re-arm, then verify ClearPassGrace clears it manually.
    app.arm_pass_grace(Zeroizing::new("secret-pass".into()));
    let _ = app.update(Msg::ClearPassGrace);
    assert!(app.pass_grace_remaining().is_none());

    std::fs::remove_dir_all(home).unwrap();
}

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
fn bocal_subnet_is_ignored_by_default_and_can_be_re_enabled_in_settings() {
    let home = std::env::temp_dir().join(format!(
        "sauron-bocal-ignore-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Monitor));
    assert!(app.c.allow_bocal);
    assert!(app.c.allow_crc_telemetry);

    // By default, Bocal sessions from 10.23.1.3 and routine Bocal/MOTD SSH commands stay silent.
    let mut sessions = BTreeSet::new();
    sessions.insert("bocal (uid 1000) from 10.23.1.3, session 734".into());
    let _ = app.update(Msg::Sessions(app.session_generation, Ok(sessions)));
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "bocal".into(),
        uid: 1000,
        pid: 4242,
        tty: "?".into(),
        command: "iperf3 -c 10.23.1.3 -p 5242".into(),
        reason: sauron::foreign::Reason::Ssh,
        maybe_normal: None,
        parents: Vec::new(),
    }));
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 4243,
        tty: "?".into(),
        command: "run-parts --lsbsysinit /etc/update-motd.d".into(),
        reason: sauron::foreign::Reason::Ssh,
        maybe_normal: None,
        parents: Vec::new(),
    }));
    // Commands on Bocal's own SSH terminal, and root's under its sudo
    // (Ansible's become), stay silent too.
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "bocal".into(),
        uid: 1000,
        pid: 4244,
        tty: "pts/4".into(),
        command: "-bash".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: None,
        parents: Vec::new(),
    }));
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 4245,
        tty: "pts/4".into(),
        command: "journalctl -n 50 --no-pager".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: None,
        parents: vec!["root".into(), "bocal".into()],
    }));
    assert_eq!(app.unseen, 0);
    let audit_txt = std::fs::read_to_string(&paths.audit_log).unwrap();
    assert!(audit_txt.contains("ignored_remote_session: [ignored: Bocal (10.23.0.0/16)]"));
    assert!(audit_txt.contains("ignored_foreign_activity: [ignored: Bocal (10.23.0.0/16)]"));

    // Turning off the Bocal ignore toggle in Settings persists and re-enables alerts.
    let _ = app.update(Msg::Toggle(Switch::Bocal, false));
    assert!(!app.c.allow_bocal);
    assert!(!Config::load(&paths).unwrap().allow_bocal);

    let mut sessions2 = app.sessions.clone();
    sessions2.insert("bocal (uid 1000) from 10.23.1.3, session 735".into());
    let _ = app.update(Msg::Sessions(app.session_generation, Ok(sessions2)));
    assert_eq!(app.unseen, 1);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn unlocking_one_vault_item_asks_for_it_alone_and_forgets_it_when_closed() {
    let home = std::env::temp_dir().join(format!("sg-unlock-one-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.modal = None;
    let docs = home.join("Documents");

    // The password sheet opens for that item only, and says so.
    let _ = app.update(Msg::UnlockItem(
        "Documents".into(),
        vec![docs.clone()],
        UnlockHow::Password,
    ));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(
        app.unlock_only,
        Some(("Documents".to_string(), vec![docs.clone()]))
    );
    let _ = app.view();

    // Closing it forgets the item: the next unlock opens everything.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    assert_eq!(app.unlock_only, None);

    // Phone not set up: its setup opens instead, and nothing is remembered.
    let _ = app.update(Msg::UnlockItem(
        "Documents".into(),
        vec![docs.clone()],
        UnlockHow::Phone,
    ));
    assert!(!matches!(app.modal, Some(Modal::Pass(_))));
    assert_eq!(app.unlock_only, None);
    app.next();

    // Within the 3-minute password session it unlocks at once, for that
    // item, and says the others stay locked.
    app.arm_pass_grace(Zeroizing::new("pw".into()));
    let _ = app.update(Msg::UnlockItem(
        "Documents".into(),
        vec![docs.clone()],
        UnlockHow::Password,
    ));
    assert!(app.busy && app.modal.is_none());
    assert_eq!(
        app.unlock_only,
        Some(("Documents".to_string(), vec![docs.clone()]))
    );
    let _ = app.update(Msg::Done(Ok(sauron::vault::VaultOutcome {
        decrypted: true,
        ..Default::default()
    })));
    assert!(!app.busy);
    assert_eq!(
        app.notice,
        "Documents unlocked. Your other items stay locked."
    );
    assert_eq!(app.unlock_only, None);

    // A failure with no sheet open forgets the item too: the next unlock,
    // from anywhere, opens everything.
    let _ = app.update(Msg::UnlockItem(
        "Documents".into(),
        vec![docs],
        UnlockHow::Password,
    ));
    assert!(app.busy);
    let _ = app.update(Msg::Done(Err("Wrong password.".into())));
    assert_eq!(app.unlock_only, None);
    // With no sheet open the error shows in the status line, and the
    // remembered password that failed is forgotten.
    assert_eq!(app.notice, "Wrong password.");
    assert!(app.pass_grace.is_none());

    // Another sheet opened over an item's unlock (a browser asking to be
    // unlocked, say) is for everything, not that item.
    let _ = app.update(Msg::UnlockItem(
        "Documents".into(),
        vec![home.join("Documents")],
        UnlockHow::Password,
    ));
    assert!(app.unlock_only.is_some());
    let _ = app.update(Msg::Open(Mode::Decrypt));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(app.unlock_only, None);
    app.next();

    // A browser closing locks its folder as a vault action: nothing else
    // runs meanwhile, and it ends either way.
    let profile = home.join(".mozilla");
    app.open_dirs.insert(profile.clone());
    let _ = app.update(Msg::BrowserClosed(profile.clone()));
    assert!(app.busy);
    let _ = app.update(Msg::BrowserLocked(profile, Err("busy".into())));
    assert!(!app.busy);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn removing_encryption_separately_works_for_locked_items_and_picker() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;

    let home = std::env::temp_dir().join(format!(
        "sg-unprotect-one-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    std::fs::create_dir_all(&paths.vault_dir).unwrap();
    std::fs::set_permissions(&paths.vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    let alpha = home.join("Alpha");
    let beta = home.join("Beta");
    let register = |dir: &PathBuf| {
        std::fs::create_dir_all(dir).unwrap();
        let digest = sha2::Sha256::digest(dir.as_os_str().as_encoded_bytes());
        let store = paths.vault_dir.join(format!("sg-{digest:x}"));
        std::fs::create_dir_all(store.join("cipher")).unwrap();
        std::fs::write(store.join("path"), dir.as_os_str().as_encoded_bytes()).unwrap();
        std::fs::write(store.join("mount-id"), "1:1").unwrap();
        std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();
        store
    };
    let alpha_store = register(&alpha);
    let beta_store = register(&beta);

    let cfg = Config {
        encrypt_dirs: vec![alpha.clone(), beta.clone()],
        ..Config::default()
    };
    cfg.save_atomic(&paths).unwrap();
    let (mut app, _) = App::new((paths.clone(), cfg, Tab::Vault));
    app.modal = None;
    // Alpha is locked; Beta is unlocked.
    app.open_dirs.insert(beta.clone());
    app.arm_pass_grace(Zeroizing::new("pw".into()));

    // Unprotecting a locked item opens its own confirmation sheet and still
    // requires entering the password (never bypassed by the 3-min grace cache).
    let _ = app.update(Msg::UnprotectItem("Alpha".into(), vec![alpha.clone()]));
    assert!(matches!(
        &app.modal,
        Some(Modal::RemoveEncryption(name, dirs)) if name == "Alpha" && dirs == &vec![alpha.clone()]
    ));
    let _ = app.view();
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && app.error == "Enter your current directory password.");
    app.next();

    // Settings -> "Choose…" opens the multi-item picker; toggling items builds
    // the exact confirmation list.
    let _ = app.update(Msg::RemoveSelectPrompt);
    assert!(matches!(app.modal, Some(Modal::RemoveSelect)));
    let _ = app.view();
    let _ = app.update(Msg::RemoveSelectConfirm);
    assert!(matches!(app.modal, Some(Modal::RemoveSelect)));
    assert!(!app.error.is_empty());

    let _ = app.update(Msg::RemoveSelectToggle(
        VaultPick::Folder(alpha.clone()),
        true,
    ));
    let _ = app.update(Msg::RemoveSelectToggle(
        VaultPick::Folder(beta.clone()),
        true,
    ));
    let _ = app.update(Msg::RemoveSelectToggle(
        VaultPick::Folder(beta.clone()),
        false,
    ));
    let _ = app.update(Msg::RemoveSelectConfirm);
    assert!(matches!(
        &app.modal,
        Some(Modal::RemoveEncryption(name, dirs)) if name == "Alpha" && dirs == &vec![alpha.clone()]
    ));

    // Partial failure when removing 2 folders prunes the already-restored one
    // from the open modal so retrying only resumes the remaining folder.
    let _ = app.update(Msg::UnprotectItem(
        "Alpha and Beta".into(),
        vec![alpha.clone(), beta.clone()],
    ));
    std::fs::remove_dir_all(&alpha_store).unwrap();
    let _ = app.update(Msg::EncryptionRemoved(
        vec![alpha.clone(), beta.clone()],
        Err("Disk full. 1 of 2 folders were already restored.".into()),
    ));
    assert!(matches!(
        &app.modal,
        Some(Modal::RemoveEncryption(_, dirs)) if dirs == &vec![beta.clone()]
    ));

    // Removing the last encrypted item clears the 3-minute password grace.
    std::fs::remove_dir_all(&beta_store).unwrap();
    let mut cfg = Config::load(&paths).unwrap();
    cfg.encrypt_dirs.clear();
    cfg.save_atomic(&paths).unwrap();
    let _ = app.update(Msg::EncryptionRemoved(
        vec![beta.clone()],
        Ok("Encryption removed.".into()),
    ));
    assert!(app.modal.is_none());
    assert!(app.c.encrypt_dirs.is_empty());
    assert!(app.pass_grace.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn browser_and_share_unlocks_scope_to_their_own_folders() {
    use sauron::share::ShareEvent;
    use sha2::Digest;
    use std::net::{IpAddr, Ipv4Addr};
    use std::os::unix::fs::PermissionsExt;

    let home = std::env::temp_dir().join(format!(
        "sg-scoped-unlock-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    std::fs::create_dir_all(&paths.vault_dir).unwrap();
    std::fs::set_permissions(&paths.vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    let zen = home.join(".zen");
    let docs = home.join("Documents");
    let share_dir = home.join("Sauron-Share");
    for dir in [&zen, &docs, &share_dir] {
        std::fs::create_dir_all(dir).unwrap();
        let digest = sha2::Sha256::digest(dir.as_os_str().as_encoded_bytes());
        let store = paths.vault_dir.join(format!("sg-{digest:x}"));
        std::fs::create_dir_all(store.join("cipher")).unwrap();
        std::fs::write(store.join("path"), dir.as_os_str().as_encoded_bytes()).unwrap();
        std::fs::write(store.join("mount-id"), "1:1").unwrap();
        std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();
    }

    let cfg = Config {
        encrypt_dirs: vec![zen.clone(), docs.clone(), share_dir.clone()],
        share_encrypt_vault: true,
        ..Config::default()
    };
    cfg.save_atomic(&paths).unwrap();
    let (mut app, _) = App::new((paths, cfg, Tab::Vault));
    app.modal = None;
    app.helper_ready = true;
    app.refresh_vault();

    // Opening a locked browser asks only for that browser's folders.
    let _ = app.update(Msg::OpenBrowser("zen".into(), Vec::new()));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(app.unlock_only, Some(("Zen".into(), vec![zen.clone()])));
    assert_eq!(app.notice, "Unlock to open Zen Browser.");
    let _ = app.view();
    let _ = app.update(Msg::Close);
    app.pending_browser = None;

    // With the 3-minute password session active, opening Zen starts an
    // immediate unlock scoped to Zen alone.
    app.arm_pass_grace(Zeroizing::new("pw".into()));
    let _ = app.update(Msg::OpenBrowser("zen".into(), Vec::new()));
    assert!(app.busy && app.modal.is_none());
    assert_eq!(app.unlock_only, Some(("Zen".into(), vec![zen.clone()])));
    app.busy = false;
    app.clear_pass_grace();
    app.unlock_only = None;

    // A pending browser waiting while another operation finishes re-prompts
    // scoped only to that browser's folders (without opening everything).
    app.pending_browser = Some(("zen".into(), Vec::new()));
    app.unlock_only = Some(("Documents".into(), vec![docs.clone()]));
    let _ = app.update(Msg::Done(Ok(VaultOutcome {
        decrypted: true,
        ..Default::default()
    })));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(app.unlock_only, Some(("Zen".into(), vec![zen.clone()])));
    assert_eq!(app.notice, "Unlock to open Zen Browser.");
    let _ = app.update(Msg::Close);
    app.pending_browser = None;

    // ShareUnlockVault unlocks only the Share vault mountpoint.
    let _ = app.update(Msg::ShareUnlockVault);
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(
        app.unlock_only,
        Some(("Sauron-Share".into(), vec![share_dir.clone()]))
    );
    let _ = app.update(Msg::Close);

    // ShareAccept while locked scopes unlock to the Share vault folder,
    // both with the password sheet and with the 3-minute session.
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 2,
        peer_host: "c2r9p3".into(),
        peer_ip: IpAddr::V4(Ipv4Addr::new(10, 12, 9, 3)),
        name: "secret.pdf".into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 1024,
        paired: false,
    }));
    let _ = app.update(Msg::ShareAccept(2));
    assert_eq!(app.share.pending_vault_accept, Some(2));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(
        app.unlock_only,
        Some(("Sauron-Share".into(), vec![share_dir.clone()]))
    );
    let _ = app.update(Msg::Close);

    app.arm_pass_grace(Zeroizing::new("pw".into()));
    let _ = app.update(Msg::ShareAccept(2));
    assert!(app.busy && app.modal.is_none());
    assert_eq!(
        app.unlock_only,
        Some(("Sauron-Share".into(), vec![share_dir]))
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn clear_folder_requires_password_or_grace_and_reopens_scoped_unlock() {
    let home = std::env::temp_dir().join(format!(
        "sg-clear-ui-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.modal = None;

    let docs = home.join("Docs");
    std::fs::create_dir_all(&docs).unwrap();
    let _ = app.update(Msg::ClearFolderAsk(docs.clone()));
    assert!(matches!(app.modal, Some(Modal::ClearFolder(ref p, _)) if p == &docs));
    let _ = app.view();

    // Without password or 3-minute grace, Confirm refuses.
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && app.error == "Enter your current folder password.");

    // Typing a password lets Confirm start clearing.
    let _ = app.update(Msg::Pass("pw".into()));
    let _ = app.update(Msg::Confirm);
    assert!(app.busy && app.error.is_empty());
    app.busy = false;
    app.pending_grace_pass = None;

    // After clearing finishes without an active grace session, it opens the
    // password sheet scoped ONLY to that one folder.
    let _ = app.update(Msg::FolderCleared(docs.clone(), Ok(2)));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(app.unlock_only, Some(("Docs".into(), vec![docs.clone()])));
    assert!(app.notice.contains("Deleted 2 items"));
    let _ = app.update(Msg::Close);

    // Even with an active 3-minute session, deleting asks for the password
    // again; FolderCleared then kicks off a scoped unlock for that one folder.
    app.arm_pass_grace(Zeroizing::new("pw".into()));
    let _ = app.update(Msg::ClearFolderAsk(docs.clone()));
    let _ = app.view();
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && app.error == "Enter your current folder password.");
    let _ = app.update(Msg::Pass("pw".into()));
    let _ = app.update(Msg::Confirm);
    assert!(app.busy && app.error.is_empty());
    let _ = app.update(Msg::FolderCleared(docs.clone(), Ok(1)));
    assert!(app.busy && app.modal.is_none());
    assert_eq!(app.unlock_only, Some(("Docs".into(), vec![docs])));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn directory_setup_and_encrypt_folder_add_without_relocking_existing_vault() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;

    let home = std::env::temp_dir().join(format!(
        "sg-encrypt-add-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    std::fs::create_dir_all(&paths.vault_dir).unwrap();
    std::fs::set_permissions(&paths.vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    let alpha = home.join("Alpha");
    let beta = home.join("Beta");
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    std::fs::write(alpha.join("note"), b"alpha").unwrap();
    std::fs::write(beta.join("note"), b"beta").unwrap();

    // Alpha is already encrypted in the gocryptfs vault; Beta is newly added & unmanaged.
    let digest = sha2::Sha256::digest(alpha.as_os_str().as_encoded_bytes());
    let store = paths.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(store.join("cipher")).unwrap();
    std::fs::write(store.join("path"), alpha.as_os_str().as_encoded_bytes()).unwrap();
    std::fs::write(store.join("mount-id"), "1:1").unwrap();
    std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();

    let cfg = Config {
        encrypt_dirs: vec![alpha.clone(), beta.clone()],
        ..Config::default()
    };
    let (mut app, _) = App::new((paths, cfg, Tab::Vault));
    app.modal = None;
    app.refresh_vault();

    // directory_setup checks legacy_vault, NOT count != Ok(0): with Alpha
    // locked (count == Ok(1)) and Beta unmanaged, the guided setup opens
    // with Beta chosen.
    assert_eq!(app.count, Ok(1));
    assert!(!app.legacy_vault);
    app.directory_setup();
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    assert_eq!(app.guide_folders, vec![beta.clone()]);
    app.next();

    // With a legacy vault present, directory_setup still asks to Decrypt first.
    app.legacy_vault = true;
    app.directory_setup();
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    app.legacy_vault = false;
    app.next();

    // folders_to_add selects only unmanaged Beta when the vault already has Alpha.
    assert_eq!(app.folders_to_add(), vec![beta.clone()]);

    // Encrypting Beta goes through the guided setup too, never the old
    // folder-and-password sheet, and nothing starts until it's run.
    let _ = app.update(Msg::Open(Mode::Encrypt));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    assert_eq!(app.guide_folders, vec![beta.clone()]);
    assert!(!app.busy);
    app.next();

    // When all folders are managed, folders_to_add is empty so Lock behavior stays intact.
    app.c.encrypt_dirs.retain(|d| d != &beta);
    assert!(app.folders_to_add().is_empty());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn password_changed_clears_face_password_and_phone_hides_when_unenrolled() {
    let home = std::env::temp_dir().join(format!(
        "sg-pass-face-phone-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    std::fs::create_dir_all(&paths.vault_dir).unwrap();
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Settings));
    app.modal = None;

    // Simulate both phone and face unlock enrolled.
    let phone_record = paths.vault_dir.join("phone-key");
    std::fs::write(&phone_record, "sauron-phone 1\n").unwrap();
    app.refresh_vault();
    assert!(app.phone_enrolled);
    app.face_enrolled = true;
    app.face_forget_override = Some(Ok(()));

    app.open(Modal::ChangePassword);
    let _ = app.update(Msg::PasswordChanged(Ok(())));
    assert!(!app.phone_enrolled && !phone_record.exists());
    assert!(
        app.notice.contains("Phone unlock was turned off"),
        "{}",
        app.notice
    );
    assert!(
        app.notice
            .contains("Face unlock's saved password was cleared"),
        "{}",
        app.notice
    );

    // If clearing the face keyring fails, the notice reports that error too.
    app.face_enrolled = true;
    app.face_forget_override = Some(Err("keyring locked".into()));
    let _ = app.update(Msg::PasswordChanged(Ok(())));
    assert!(
        app.notice
            .contains("Face unlock's saved password could not be cleared: keyring locked"),
        "{}",
        app.notice
    );

    // Once phone-key is gone (e.g. after a folder-set change), refresh_vault sets
    // phone_enrolled = false so no "Use phone" button is offered for a broken pairing.
    app.refresh_vault();
    assert!(!app.phone_enrolled);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn medium_fixes_occupied_grace_outgoing_share_send_change_busy_and_ui_labels() {
    use sauron::share::{PeerInfo, TransferDirection, TransferState};
    use sha2::Digest;
    use std::net::{IpAddr, Ipv4Addr};
    use std::os::unix::fs::PermissionsExt;

    let home = std::env::temp_dir().join(format!(
        "sg-medium-ui-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    std::fs::create_dir_all(&paths.vault_dir).unwrap();
    std::fs::set_permissions(&paths.vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    let alpha = home.join("Alpha");
    let beta = home.join("Beta");
    let gamma = home.join("Gamma");
    for dir in [&alpha, &beta, &gamma] {
        std::fs::create_dir_all(dir).unwrap();
        let digest = sha2::Sha256::digest(dir.as_os_str().as_encoded_bytes());
        let store = paths.vault_dir.join(format!("sg-{digest:x}"));
        std::fs::create_dir_all(store.join("cipher")).unwrap();
        std::fs::write(store.join("path"), dir.as_os_str().as_encoded_bytes()).unwrap();
        std::fs::write(store.join("mount-id"), "1:1").unwrap();
        std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();
    }

    let cfg = Config {
        encrypt_dirs: vec![alpha.clone(), beta.clone(), gamma.clone()],
        ..Config::default()
    };
    let (mut app, _) = App::new((paths, cfg, Tab::Vault));
    app.modal = None;
    app.helper_ready = true;
    app.refresh_vault();

    // #6: 3-minute-session unlock that fails with OCCUPIED opens Modal::Pass(Decrypt)
    // keeping unlock_only (and the active grace session) so "Clear folder…" is one click away.
    app.arm_pass_grace(Zeroizing::new("pw".into()));
    let _ = app.update(Msg::UnlockItem(
        "Alpha".into(),
        vec![alpha.clone()],
        UnlockHow::Password,
    ));
    assert!(app.busy && app.modal.is_none());
    let occ_err = format!("{}{}", vault::OCCUPIED, alpha.display());
    let _ = app.update(Msg::Done(Err(occ_err.clone())));
    assert!(!app.busy);
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(app.unlock_only, Some(("Alpha".into(), vec![alpha.clone()])));
    assert_eq!(app.error, occ_err);
    assert!(app.pass_grace_remaining().is_some());
    // Busy password sheet with unlock_only renders cleanly (singular busy text).
    app.busy = true;
    let _ = app.view();
    app.busy = false;
    app.next();

    // #7: Outgoing Share Send reading from Alpha blocks LockAll, LockItem(Alpha),
    // and RemoveEncryption(Alpha), while leaving unrelated Beta unblocked.
    app.open_dirs.insert(alpha.clone());
    app.open_dirs.insert(beta.clone());
    let peer = PeerInfo {
        host: "c2r9p3".into(),
        user: "peer".into(),
        ip: IpAddr::V4(Ipv4Addr::new(10, 12, 9, 3)),
        tcp_port: 4242,
        relation: "same row".into(),
        receiving: true,
    };
    app.share.retry_specs.insert(
        7,
        (
            peer,
            crate::app::update::share::SendPayload::Files(vec![alpha.join("report.pdf")]),
        ),
    );
    app.share
        .transfers
        .push(crate::app::update::share::ShareTransfer {
            id: 7,
            direction: TransferDirection::Send,
            peer_host: "c2r9p3".into(),
            name: "report.pdf".into(),
            is_dir: false,
            is_text: false,
            file_count: 1,
            total_bytes: 2048,
            state: TransferState::Active {
                done_bytes: 512,
                bytes_per_sec: 1024,
            },
        });

    let _ = app.update(Msg::LockAll);
    assert!(!app.busy);
    assert!(app.notice.contains("Share transfer"), "{}", app.notice);

    app.notice.clear();
    let _ = app.update(Msg::LockItem("Alpha".into(), vec![alpha.clone()]));
    assert!(!app.busy);
    let banner = app.banner.clone().expect("a banner says why");
    assert!(
        !banner.ok && banner.text.contains("Share transfer"),
        "{}",
        banner.text
    );

    // Unrelated Beta is NOT blocked by an outgoing send from Alpha.
    let _ = app.update(Msg::LockItem("Beta".into(), vec![beta.clone()]));
    assert!(app.busy);
    app.busy = false;

    // RemoveEncryption on Alpha is also blocked while sending from Alpha.
    let _ = app.update(Msg::UnprotectItem("Alpha".into(), vec![alpha.clone()]));
    let _ = app.update(Msg::Pass("pw".into()));
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy);
    assert!(app.error.contains("Share transfer"), "{}", app.error);
    app.next();

    // Once the outgoing transfer finishes, Alpha is no longer blocked.
    app.share.transfers[0].state = TransferState::Done {
        saved_to: None,
        received_text: None,
    };
    assert!(!app.share_transfer_uses(std::slice::from_ref(&alpha)));

    // #8: Settings -> Encryption -> "Change…" is disabled while busy.
    app.tab = Tab::Settings;
    app.settings_section = 1;
    app.busy = true;
    let _ = app.view();
    let _ = app.update(Msg::ChangePassword);
    assert!(app.modal.is_none());
    app.busy = false;
    let _ = app.update(Msg::ChangePassword);
    assert!(matches!(app.modal, Some(Modal::ChangePassword)));
    app.next();

    // #11: Home/Monitor show "X of N open", and Vault folder inspector renders cleanly.
    app.open_dirs.clear();
    app.count = Ok(3);
    assert_eq!(app.vault_open_label(), None);
    app.open_dirs.insert(alpha.clone());
    app.count = Ok(2);
    assert_eq!(app.vault_open_label().as_deref(), Some("1 of 3 open"));
    app.tab = Tab::Home;
    let _ = app.view();
    app.tab = Tab::Monitor;
    let _ = app.view();
    app.tab = Tab::Vault;
    app.vault_selected = Some(VaultPick::Folder(alpha));
    let _ = app.view();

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
fn locking_an_item_says_what_happened_and_waits_for_programs_using_it() {
    let home = std::env::temp_dir().join(format!(
        "sauron-lock-feedback-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.modal = None;
    let docs = home.join("Documents");

    // While it locks: busy, and its badge says "Locking…".
    let _ = app.update(Msg::LockItem("Documents".into(), vec![docs.clone()]));
    assert!(app.busy);
    assert_eq!(app.locking, vec![docs.clone()]);
    let _ = app.view();

    // Done: a green banner that fades, and the badge is back.
    let _ = app.update(Msg::ItemLocked(
        "Documents".into(),
        vec![docs.clone()],
        Ok(()),
    ));
    assert!(!app.busy && app.locking.is_empty());
    let b = app.banner.clone().expect("a banner");
    assert!(b.ok && b.visible() && b.retry.is_none());
    assert_eq!(b.title, "Documents locked");
    let _ = app.view();

    // Failed: a red banner that stays, with "Try again".
    let _ = app.update(Msg::ItemLocked(
        "Documents".into(),
        vec![docs.clone()],
        Err("No space left.".into()),
    ));
    let b = app.banner.clone().expect("a banner");
    assert!(!b.ok && b.visible());
    assert!(matches!(b.retry, Some(Msg::LockItem(..))));
    let _ = app.view();
    let _ = app.update(Msg::DismissBanner);
    assert!(app.banner.is_none());

    // A browser that closed but couldn't lock is said loudly too.
    let profile = home.join(".mozilla");
    app.open_dirs.insert(profile.clone());
    let _ = app.update(Msg::BrowserLocked(profile, Err("busy".into())));
    let b = app.banner.clone().expect("a banner");
    assert!(!b.ok && b.title.contains("couldn't be locked"));

    // The "in use" sheet: once nothing uses the item any more, it closes
    // and locks it by itself.
    app.open(Modal::LockBusy("Documents".into(), vec![docs.clone()]));
    app.lock_busy_users = vec![(4242, "code".into())];
    let _ = app.view();
    // "Close them and lock" starts closing (and keeps looking).
    let _ = app.update(Msg::Confirm);
    assert!(app.lock_busy_closing.is_some());
    assert!(matches!(app.modal, Some(Modal::LockBusy(..))));
    let _ = app.view();
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(app.modal.is_none(), "nothing uses it now: the sheet closes");
    assert!(app.busy && app.locking == vec![docs]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_intro_shows_whats_coming_after_the_tools_and_before_the_notice() {
    use super::welcome::{Welcome, COMING_STEP, LAST_STEP};
    let home = std::env::temp_dir().join(format!(
        "sauron-intro-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.welcome = Some(Welcome::new());
    // Every step draws, the new one included, going forward and back.
    for _ in 0..LAST_STEP {
        let _ = app.view();
        let _ = app.update(Msg::WelcomeNext);
    }
    let _ = app.view();
    assert_eq!(app.welcome.as_ref().unwrap().step, LAST_STEP);
    let _ = app.update(Msg::WelcomeBack);
    assert_eq!(app.welcome.as_ref().unwrap().step, COMING_STEP);
    assert_eq!(COMING_STEP + 1, LAST_STEP, "the closing notice stays last");
    let _ = app.view();
    // Someone who only needs to accept the notice lands on it, not on the ideas.
    assert_eq!(Welcome::notice_only().step, LAST_STEP);
    std::fs::remove_dir_all(home).unwrap();
}

fn home_app(name: &str) -> (App, PathBuf) {
    let home = std::env::temp_dir().join(format!("sg-home-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (app, _) = App::new((paths, Config::default(), Tab::Home));
    (app, home)
}

#[test]
fn home_click_opens_the_widgets_page() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("click");
    let _ = app.update(Msg::HomePress(Widget::LogTime));
    let _ = app.update(Msg::HomeMove(iced::Point::new(50., 50.)));
    let _ = app.update(Msg::HomeRelease);
    assert_eq!(app.tab, Tab::LogTime);
    assert!(!app.home.editing);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_long_press_picks_a_widget_up() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("long");
    let _ = app.update(Msg::HomePress(Widget::Vault));
    app.home.press.as_mut().unwrap().at -= Duration::from_millis(600);
    let _ = app.update(Msg::Frame);
    assert!(app.home.editing);
    assert!(matches!(
        app.home.drag,
        Some(home::Drag::Move {
            widget: Widget::Vault,
            ..
        })
    ));
    // Letting go without moving doesn't open the Vault tab.
    let _ = app.update(Msg::HomeRelease);
    assert_eq!(app.tab, Tab::Home);
    // Esc leaves Customize.
    let _ = app.update(Msg::Close);
    assert!(!app.home.editing);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_moving_a_widget_pushes_others_and_stays_on_screen() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("move");
    let _ = app.update(Msg::HomeCustomize(true));
    let _ = app.update(Msg::HomePress(Widget::Focus));
    let _ = app.update(Msg::HomeMove(iced::Point::new(500., 300.)));
    // Far past the top-left corner: it stops at the edge.
    let _ = app.update(Msg::HomeMove(iced::Point::new(-2000., -2000.)));
    match &app.home.drag {
        Some(home::Drag::Move { edge, at, .. }) => {
            assert!(*edge);
            assert_eq!((at.x, at.y), (0., 0.));
        }
        other => panic!("not moving: {other:?}"),
    }
    let _ = app.update(Msg::HomeRelease);
    let l = app.c.ui.home.as_ref().unwrap();
    let s = l.get(Widget::Focus).unwrap();
    assert_eq!((s.col, s.row), (0, 0));
    let lt = l.get(Widget::LogTime).unwrap();
    assert_ne!((lt.col, lt.row), (0, 0));
    assert!(app.ui_dirty_at.is_some());
    // Done says it was saved.
    let _ = app.update(Msg::HomeCustomize(false));
    assert!(app.home.saved_at.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_pulling_an_edge_snaps_to_shapes_and_stops_at_the_limit() {
    use sauron::home_layout::{Shape, Widget};
    let (mut app, home) = home_app("resize");
    let _ = app.update(Msg::HomeCustomize(true));
    // Log time is wide and can't get wider: the outline stops.
    let _ = app.update(Msg::HomeEdge(Widget::LogTime, home::Edge::Right));
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 100.)));
    let _ = app.update(Msg::HomeMove(iced::Point::new(1100., 100.)));
    match &app.home.drag {
        Some(home::Drag::Resize { stopped, live, .. }) => {
            assert!(*stopped);
            assert_eq!(live.get(Widget::LogTime).unwrap().shape, Shape::Wide);
        }
        other => panic!("not resizing: {other:?}"),
    }
    let _ = app.update(Msg::HomeRelease);
    // Pulling the corner down makes it Large; the others make room. In
    // Customize the cursor is followed, so the pull starts where it's
    // pressed.
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 100.)));
    assert!(app.home.press.is_none() && app.home.cursor.is_some());
    let _ = app.update(Msg::HomeEdge(Widget::LogTime, home::Edge::Corner));
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 100.)));
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 260.)));
    let _ = app.update(Msg::HomeRelease);
    assert_eq!(
        app.c
            .ui
            .home
            .as_ref()
            .unwrap()
            .get(Widget::LogTime)
            .unwrap()
            .shape,
        Shape::Large
    );
    assert_eq!(app.c.ui.home.as_ref().unwrap().items.len(), 5);
    // No room left for a large Vault: refused, it stays square.
    let _ = app.update(Msg::HomeShape(Widget::Vault, Shape::Large));
    assert_eq!(
        app.c
            .ui
            .home
            .as_ref()
            .unwrap()
            .get(Widget::Vault)
            .unwrap()
            .shape,
        Shape::Square
    );
    // Hide and bring back.
    let _ = app.update(Msg::HomeHide(Widget::Eyes));
    assert!(!app.c.ui.home.as_ref().unwrap().shows(Widget::Eyes));
    let _ = app.update(Msg::HomeAdd(Widget::Eyes));
    assert!(app.c.ui.home.as_ref().unwrap().shows(Widget::Eyes));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_large_share_takes_dropped_files() {
    use sauron::home_layout::{Layout, Shape, Widget};
    let (mut app, home) = home_app("drop");
    // Small Share: a file dropped on Home does nothing.
    let _ = app.update(Msg::ShareFileDropped(home.join("a.txt")));
    assert_eq!(app.tab, Tab::Home);
    // Large Share: it goes to the Share tab, ready to send.
    let g = app.home_geo();
    let l = Layout::default_for(g.cols)
        .reshaped(Widget::Share, Shape::Large, g.cols, g.rows)
        .unwrap_or_else(|| Layout::from_ini("share:large:0:0").unwrap());
    app.c.ui.home = Some(l);
    let _ = app.update(Msg::ShareFileHovered(true));
    assert!(app.share.drag_hover);
    let _ = app.update(Msg::ShareFileDropped(home.join("a.txt")));
    assert_eq!(app.tab, Tab::Share);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_widgets_stay_where_dropped_and_tidy_closes_gaps() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("free");
    let _ = app.update(Msg::HomeCustomize(true));
    // Vault (top-left of the second row) dragged two cells right and one
    // down: it lands there and leaves a gap behind.
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 300.)));
    let _ = app.update(Msg::HomePress(Widget::Vault));
    let g = app.home_geo();
    let _ = app.update(Msg::HomeMove(iced::Point::new(
        100. + 2. * g.step_x(),
        300. + g.step_y(),
    )));
    let _ = app.update(Msg::HomeRelease);
    let l = app.c.ui.home.clone().unwrap();
    let v = l.get(Widget::Vault).unwrap();
    assert_eq!((v.col, v.row), (2, 2));
    // Tidy up packs it back with no gap.
    let _ = app.update(Msg::HomeTidy);
    let t = app.c.ui.home.clone().unwrap();
    let v = t.get(Widget::Vault).unwrap();
    assert_eq!((v.col, v.row), (2, 1));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_tasks_notes_and_timer_work_and_save_as_markdown() {
    use crate::app::update::focus::FocusMsg;
    use sauron::focus::Section;
    let (mut app, home) = home_app("focus");
    let _ = app.update(Msg::Tab(Tab::Focus));
    // A first visit has one task to try things on.
    assert_eq!(app.focus.tasks.len(), 1);
    // Add a task in a list.
    let _ = app.update(Msg::Flow(FocusMsg::NewTask(
        "Read the cub3d subject #project".into(),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let id = app.focus.tasks.last().unwrap().id;
    assert_eq!(
        app.focus.tasks.last().unwrap().list.as_deref(),
        Some("project")
    );
    // Attach the timer, run it a minute.
    let _ = app.update(Msg::Flow(FocusMsg::Attach(id)));
    let _ = app.update(Msg::Flow(FocusMsg::Toggle));
    assert!(app.focus.timer.running);
    let _ = app.focus.timer.advance(0.);
    app.focus.last_tick = Some(Instant::now() - Duration::from_secs(4));
    let _ = app.focus_tick();
    assert!(app.focus.task(id).unwrap().spent >= 3);
    // Tick it: Done, and the timer lets go of it.
    let _ = app.update(Msg::Flow(FocusMsg::Tick(id)));
    assert_eq!(app.focus.task(id).unwrap().section, Section::Done);
    assert!(app.focus.attached_task().is_none());
    // Saved as Markdown once typing stops.
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(md.contains("## Done\n- [x] Read the cub3d subject #project"));
    // A new note: name it, write in it, saved as a file.
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    assert_eq!(
        app.focus.notes[0].name, "Untitled",
        "a new note goes on top"
    );
    let _ = app.update(Msg::Flow(FocusMsg::Name("Plans".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert_eq!(app.focus.notes[0].name, "Plans");
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new("see [[Plans]]".into()),
        )),
    )));
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert!(app.focus.dir.join("Plans.md").is_file());
    // Renaming again moves the file and fixes links to it.
    let _ = app.update(Msg::Flow(FocusMsg::Name("Roadmap".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert!(app.focus.dir.join("Roadmap.md").is_file() && !app.focus.dir.join("Plans.md").exists());
    assert_eq!(app.focus.notes[0].text, "see [[Roadmap]]");
    // A folder in front of the name moves it there; links keep working.
    let _ = app.update(Msg::Flow(FocusMsg::Name("School/Roadmap".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert!(app.focus.dir.join("School/Roadmap.md").is_file());
    assert!(!app.focus.dir.join("Roadmap.md").exists());
    assert_eq!(app.focus.notes[0].folder, "School");
    assert_eq!(app.focus.notes[0].text, "see [[Roadmap]]");
    assert_eq!(app.focus.name_draft, "School/Roadmap");
    // It's read back from its folder, and the vault has its .obsidian.
    app.focus_load();
    assert!(app.focus.notes.iter().any(|n| n.path() == "School/Roadmap"));
    assert!(app.focus.dir.join(".obsidian").is_dir());
    // A bad name is refused.
    let _ = app.update(Msg::Flow(FocusMsg::Name("a:b".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert_eq!(app.focus.notes[app.focus.note].name, "Roadmap");
    assert!(!app.focus.error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::Name(".hidden/Roadmap".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert_eq!(app.focus.notes[app.focus.note].folder, "School");
    // Delete takes two presses, and keeps the file in .trash.
    let _ = app.update(Msg::Flow(FocusMsg::Delete));
    assert!(app.focus.dir.join("School/Roadmap.md").is_file());
    let _ = app.update(Msg::Flow(FocusMsg::Delete));
    assert!(!app.focus.dir.join("School/Roadmap.md").exists());
    assert!(app.focus.dir.join(".trash/Roadmap.md").is_file());
    assert!(app.focus.notes.iter().all(|n| n.name != "Roadmap"));
    // A [[link]] to a note that doesn't exist makes it.
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Ideas".into())));
    assert_eq!(app.focus.notes[app.focus.note].name, "Ideas");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_editor_archive_lists_attach_custom_lengths_and_read_checkboxes() {
    use crate::app::{
        focus::{Mode, Pane, Part, TimerEvent},
        update::focus::{timer_alert_text, FocusMsg},
    };
    use sauron::focus::Section;

    let (mut app, home) = home_app("focus-full");
    let _ = app.update(Msg::Tab(Tab::Focus));

    // 1. Custom empty lists in sidebar persist in Tasks.md HTML comment.
    let _ = app.update(Msg::Flow(FocusMsg::StartAddList(true)));
    let _ = app.update(Msg::Flow(FocusMsg::ListDraft("bad list".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddList));
    assert!(!app.focus.error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::ListDraft("#Reading".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddList));
    assert!(app.focus.lists().contains(&"reading".to_string()));
    assert_eq!(app.focus.list.as_deref(), Some("reading"));
    assert!(app.focus.is_removable_empty_list("reading"));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(md.contains("<!-- lists: reading -->"), "{md}");

    // Reloading preserves the empty custom list.
    app.focus_load();
    assert!(app.focus.lists().contains(&"reading".to_string()));

    // 2. Task editor: title, list, soft date, steps (add/rename/tick/reorder/remove), Esc, two-press Delete.
    let _ = app.update(Msg::Flow(FocusMsg::List(None)));
    let id = app.focus.tasks[0].id;
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    assert!(app.focus.task_editor.is_some());
    let _ = app.view();

    // Blank title is refused; valid title updates.
    let _ = app.update(Msg::Flow(FocusMsg::TaskTitle("   ".into())));
    assert!(!app.focus.task_editor.as_ref().unwrap().error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::TaskTitle("Finish minishell".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskDate("Fri".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewList("side-proj".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskApplyNewList));
    assert_eq!(
        app.focus.task(id).unwrap().list.as_deref(),
        Some("side-proj")
    );
    assert!(!app.focus.is_removable_empty_list("side-proj"));

    // Steps: add, rename, tick, reorder, remove.
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewStep("Signals".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskAddStep));
    let count = app.focus.task(id).unwrap().steps.len();
    assert_eq!(count, 3);
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepText(2, "Handle SIGINT".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepToggle(2)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepMove(2, -1)));
    assert_eq!(
        app.focus.task(id).unwrap().steps[1],
        ("Handle SIGINT".into(), true)
    );
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepRemove(0)));
    assert_eq!(app.focus.task(id).unwrap().steps.len(), 2);

    // Escape lets go of the selected task.
    let _ = app.update(Msg::Close);
    assert!(app.focus.task_editor.is_none());

    // Round-trip through Tasks.md.
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(
        md.contains("- [ ] Finish minishell #side-proj 📅 Fri"),
        "{md}"
    );
    assert!(md.contains("\t- [x] Handle SIGINT"), "{md}");

    // 3. Attach from anywhere (including a Next task and from Timer picker).
    for n in 1..=3 {
        let _ = app.update(Msg::Flow(FocusMsg::NewTask(format!("Task {n} #project"))));
        let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    }
    let next_id = app
        .focus
        .tasks
        .iter()
        .find(|t| t.section == Section::Next)
        .unwrap()
        .id;
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Tasks)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::Attach(next_id)));
    assert_eq!(app.focus.attached, Some(next_id));
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskPicker(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::Attach(id)));
    assert_eq!(app.focus.attached, Some(id));
    assert!(!app.focus.task_picker);
    let _ = app.update(Msg::Flow(FocusMsg::Detach));
    assert_eq!(app.focus.attached, None);

    // 4. Two-press TaskDelete removes the task cleanly.
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(next_id)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    assert!(app.focus.task(next_id).is_some(), "first press only arms");
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    assert!(app.focus.task(next_id).is_none());
    assert!(app.focus.task_editor.is_none());

    // 5. Clear Done archives finished tasks into ## Archive (scoped to active list filter).
    let (proj_id, proj_title) = app
        .focus
        .tasks
        .iter()
        .find(|t| t.list.as_deref() == Some("project"))
        .map(|t| (t.id, t.title.clone()))
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Tick(id)));
    let _ = app.update(Msg::Flow(FocusMsg::Tick(proj_id)));
    let _ = app.update(Msg::Flow(FocusMsg::List(Some("project".into()))));
    let _ = app.update(Msg::Flow(FocusMsg::ClearDone));
    assert!(app.focus.clear_done_armed.is_some());
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ClearDone));
    assert!(app.focus.task(proj_id).is_none());
    assert!(
        app.focus.task(id).is_some(),
        "Done task in another list stays untouched"
    );
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(
        md.contains(&format!("## Archive\n- [x] {proj_title} #project")),
        "{md}"
    );
    // Reload preserves archive verbatim without bringing the archived task back into Done.
    app.focus_load();
    assert!(!app.focus.tasks.iter().any(|t| t.title == proj_title));
    assert!(!app.focus.archive.is_empty());

    // Remove empty custom list from sidebar.
    let _ = app.update(Msg::Flow(FocusMsg::RemoveList("reading".into())));
    assert!(!app.focus.lists().contains(&"reading".to_string()));

    // 6. Custom Sprint & Pomodoro lengths persist in settings.ini and restore on restart.
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.update(Msg::Flow(FocusMsg::SprintCustomToggle));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::SprintDraft("40".into())));
    let _ = app.update(Msg::Flow(FocusMsg::SprintApply));
    assert_eq!(app.focus.timer.sprint_min, 40);
    assert_eq!(app.c.focus_sprint_min, 40);

    let _ = app.update(Msg::Flow(FocusMsg::Mode(Mode::Pomodoro)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::PomoStep {
        work: true,
        delta: 5,
    }));
    let _ = app.update(Msg::Flow(FocusMsg::PomoBreakDraft("8".into())));
    let _ = app.update(Msg::Flow(FocusMsg::PomoApply));
    assert_eq!(app.focus.timer.work_min, 30);
    assert_eq!(app.focus.timer.break_min, 8);
    let reloaded_cfg = Config::load(&app.p).unwrap();
    assert_eq!(reloaded_cfg.focus_sprint_min, 40);
    assert_eq!(reloaded_cfg.focus_pomo_work_min, 30);
    assert_eq!(reloaded_cfg.focus_pomo_break_min, 8);
    let (restarted, _) = App::new((app.p.clone(), reloaded_cfg, Tab::Focus));
    assert_eq!(restarted.focus.timer.sprint_min, 40);
    assert_eq!(restarted.focus.timer.work_min, 30);
    assert_eq!(restarted.focus.timer.break_min, 8);

    // 7. Timer alert wording for Sprint & Pomodoro.
    assert_eq!(
        timer_alert_text(TimerEvent::SprintFinished, Some("minishell")),
        "Sprint done — minishell."
    );
    assert!(timer_alert_text(
        TimerEvent::BreakStarted {
            break_min: 8,
            round: 1
        },
        None
    )
    .contains("8 min break"));
    assert!(timer_alert_text(TimerEvent::BreakEnded { round: 2 }, None).contains("round 2"));
    assert!(timer_alert_text(TimerEvent::PomodoroFinished, None).contains("4 rounds"));

    // 8. Clickable checkboxes in a note's Read view. There's no pinned
    // scratchpad: Notes starts empty.
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    assert!(app.focus.notes.is_empty());
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    let _ = app.update(Msg::Flow(FocusMsg::Name("Errands".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new("- [ ] buy coffee\n\t- [x] grind beans\n".into()),
        )),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ToggleCheckbox(0)));
    let _ = app.update(Msg::Flow(FocusMsg::ToggleCheckbox(1)));
    assert_eq!(
        app.focus.notes[0].text,
        "- [x] buy coffee\n\t- [ ] grind beans\n"
    );
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert_eq!(
        std::fs::read_to_string(app.focus.dir.join("Errands.md")).unwrap(),
        "- [x] buy coffee\n\t- [ ] grind beans\n"
    );

    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new("# Plan\n- [ ] step one\n".into()),
        )),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ToggleCheckbox(1)));
    assert_eq!(app.focus.notes[0].text, "# Plan\n- [x] step one\n");

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_inspector_follows_the_selected_task_and_folds_to_a_rail() {
    use crate::app::{
        focus::{Pane, Part},
        update::focus::FocusMsg,
    };
    use sauron::focus::Section;

    let (mut app, home) = home_app("focus-inspector");
    let _ = app.update(Msg::Tab(Tab::Focus));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask(
        "Read the cub3d subject".into(),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let id = app.focus.tasks.last().unwrap().id;
    assert_eq!(app.focus.pane, Pane::Timer);

    // Hidden: a rail with the clock. Picking a task opens the inspector on it.
    let _ = app.update(Msg::Flow(FocusMsg::Inspector(false)));
    assert!(!app.focus.inspector);
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    assert!(app.focus.inspector);
    assert_eq!(app.focus.pane, Pane::Task);
    assert_eq!(app.focus.task_editor.as_ref().map(|d| d.id), Some(id));
    let _ = app.view();

    // Picking it again keeps what's typed; other tabs keep the selection.
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewStep("Make a map".into())));
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    assert_eq!(
        app.focus.task_editor.as_ref().unwrap().new_step,
        "Make a map"
    );
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.view();
    assert!(app.focus.task_editor.is_some());

    // The picker closes when leaving the Timer tab.
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskPicker(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Task)));
    assert!(!app.focus.task_picker);

    // Dragging a card: a press without moving selects it; carried past a
    // few pixels it lands where it's dropped, before the card it's over.
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Revise exam rank 03".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Peer eval".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("ft_printf".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let next: Vec<u64> = app
        .focus
        .tasks
        .iter()
        .filter(|t| t.section == Section::Next)
        .map(|t| t.id)
        .collect();
    assert!(!next.is_empty());
    let carried = app.focus.now().last().unwrap().id;
    let _ = app.update(Msg::Flow(FocusMsg::CardPress(carried)));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(12., 11.))));
    assert!(
        !app.focus.drag.as_ref().unwrap().lifted,
        "a small wobble is a click"
    );
    let _ = app.update(Msg::Flow(FocusMsg::CardRelease));
    assert_eq!(app.focus.task_editor.as_ref().map(|d| d.id), Some(carried));
    let _ = app.update(Msg::Flow(FocusMsg::CardPress(carried)));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(260., 40.))));
    assert!(app.focus.drag.as_ref().unwrap().lifted);
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::CardOverColumn(Section::Next)));
    let _ = app.update(Msg::Flow(FocusMsg::CardOver(next[0])));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::CardRelease));
    assert!(app.focus.drag.is_none());
    let order: Vec<u64> = app
        .focus
        .tasks
        .iter()
        .filter(|t| t.section == Section::Next)
        .map(|t| t.id)
        .collect();
    assert_eq!(
        order[0], carried,
        "dropped just before the card it was over"
    );
    // Esc while carrying puts it back.
    let _ = app.update(Msg::Flow(FocusMsg::CardPress(next[0])));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(0., 0.))));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(90., 0.))));
    let _ = app.update(Msg::Close);
    assert!(app.focus.drag.is_none());

    // Home's widget ticks any step of a task, and unticks it again.
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewStep("Make a map".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskAddStep));
    let _ = app.update(Msg::Flow(FocusMsg::StepToggle(id, 0)));
    assert!(app.focus.task(id).unwrap().steps[0].1);
    assert!(
        app.focus.task_editor.as_ref().unwrap().steps[0].1,
        "the inspector follows"
    );
    let _ = app.update(Msg::Flow(FocusMsg::StepToggle(id, 0)));
    assert!(!app.focus.task(id).unwrap().steps[0].1);

    // Notes: search filters the list (and the page still draws).
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteQuery("nothing like this".into())));
    let _ = app.view();
    assert_eq!(app.focus.part, Part::Notes);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_links_never_write_over_tasks_and_quit_saves_pending_edits() {
    use crate::app::{focus::Part, update::focus::FocusMsg};
    let (mut app, home) = home_app("focus-links");
    let _ = app.update(Msg::Tab(Tab::Focus));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Keep me".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let tasks_md = app.focus.dir.join("Tasks.md");
    assert!(std::fs::read_to_string(&tasks_md)
        .unwrap()
        .contains("Keep me"));

    // [[Tasks]] opens the task list; it never becomes a note over Tasks.md.
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Tasks".into())));
    assert_eq!(app.focus.part, Part::Tasks);
    assert!(!app
        .focus
        .notes
        .iter()
        .any(|n| n.name.eq_ignore_ascii_case("tasks")));
    // A name that can't be a file is refused, not made into a note.
    let before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("../escape".into())));
    assert_eq!(app.focus.notes.len(), before);
    assert!(!app.focus.error.is_empty());
    // A heading link opens (or makes) the note itself.
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Ideas#Step 1".into())));
    assert_eq!(app.focus.notes[app.focus.note].name, "Ideas");
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert!(std::fs::read_to_string(&tasks_md)
        .unwrap()
        .contains("Keep me"));

    // An edit still inside its 700 ms pause is written when Sauron quits.
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Last second".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    app.focus.tasks_dirty = Some(Instant::now());
    let _ = app.update(Msg::Quit);
    assert!(std::fs::read_to_string(&tasks_md)
        .unwrap()
        .contains("Last second"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_read_only_note_refuses_edits_saves_and_open_link_overwrite() {
    use crate::app::{focus::Part, update::focus::FocusMsg};
    use iced::widget::text_editor;

    let (mut app, home) = home_app("focus-readonly");
    let focus_dir = sauron::focus::folder(&app.p.data_dir, None);
    std::fs::create_dir_all(&focus_dir).unwrap();
    let original_bytes = vec![0xff, 0xfe, 0x00, 0x42, 0x43];
    let bad_path = focus_dir.join("Legacy.md");
    std::fs::write(&bad_path, &original_bytes).unwrap();
    std::fs::write(focus_dir.join("Normal.md"), "ok").unwrap();
    app.focus_load();

    let _ = app.update(Msg::Tab(Tab::Focus));
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));

    // OpenLink must open the existing read-only entry rather than creating a new note over it.
    let count_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Legacy".into())));
    assert_eq!(app.focus.notes.len(), count_before);
    assert_eq!(app.focus.notes[app.focus.note].name, "Legacy");
    assert!(app.focus.notes[app.focus.note].read_only);
    assert!(
        app.focus.error.contains("Legacy.md"),
        "expected filename in error: {}",
        app.focus.error
    );

    // Editor refuses edits on a read-only note and names the file.
    app.focus.error.clear();
    let _ = app.update(Msg::Flow(FocusMsg::Edit(text_editor::Action::Edit(
        text_editor::Edit::Insert('x'),
    ))));
    assert!(app.focus.notes[app.focus.note].text.is_empty());
    assert!(app.focus.notes_dirty.is_none());
    assert!(
        app.focus.error.contains("Legacy.md"),
        "expected filename in error: {}",
        app.focus.error
    );

    // Even if in-memory text were dirtied, focus_save_notes refuses to write over it.
    app.focus.error.clear();
    let idx = app.focus.note;
    app.focus.notes[idx].text = "clobber".into();
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert!(
        app.focus.error.contains("Legacy.md"),
        "expected filename in error: {}",
        app.focus.error
    );
    assert_eq!(
        std::fs::read(&bad_path).unwrap(),
        original_bytes,
        "original non-UTF-8 file must never be overwritten"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_risky_folder_in_the_setup_asks_first_and_returns_to_the_setup() {
    let home = std::env::temp_dir().join(format!(
        "sg-guide-warn-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join("Notes")).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.c.browser_intro_seen = true;
    app.open_guide(None);

    // A plain folder goes straight in.
    app.dir = home.join("Notes").to_string_lossy().into_owned();
    let _ = app.update(Msg::GuideAddTyped);
    assert_eq!(app.guide_folders, vec![home.join("Notes")]);

    // A hidden configuration folder asks; Cancel leaves it out.
    app.dir = home.join(".ssh").to_string_lossy().into_owned();
    let _ = app.update(Msg::GuideAddTyped);
    assert!(matches!(app.modal, Some(Modal::WarnAddFolder(..))));
    let _ = app.update(Msg::SkipAddFolder);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    assert_eq!(app.guide_folders.len(), 1);

    // Add anyway keeps it, and the setup carries on.
    app.dir = home.join(".ssh").to_string_lossy().into_owned();
    let _ = app.update(Msg::GuideAddTyped);
    let Some(Modal::WarnAddFolder(path, _)) = &app.modal else {
        panic!("expected the warning");
    };
    let path = path.clone();
    let _ = app.update(Msg::ConfirmAddFolder(path));
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    assert_eq!(
        app.guide_folders,
        vec![home.join("Notes"), home.join(".ssh")]
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_quick_switcher_and_command_palette_open_notes_and_run_commands() {
    use crate::app::{
        focus::Part,
        update::palette::{Command, PaletteHit},
    };
    let home = std::env::temp_dir().join(format!(
        "sg-palette-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let paths = AppPaths::from_home(home.clone());
    let dir = sauron::focus::folder(&paths.data_dir, None);
    std::fs::create_dir_all(dir.join("School")).unwrap();
    std::fs::write(
        dir.join("School/Exam plan.md"),
        "# Exam plan\n\n## Signals\n",
    )
    .unwrap();
    std::fs::write(dir.join("Ideas.md"), "x").unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));

    // Ctrl+P, a few letters, Enter: Notes page with that note open.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("exa".into()));
    assert!(matches!(app.palette_hits()[0], PaletteHit::Jump(_)));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.palette.is_none());
    assert_eq!(app.tab, Tab::Notes);
    assert_eq!(app.focus.part, Part::Notes);
    assert_eq!(app.focus.notes[app.focus.note].path(), "School/Exam plan");

    // Headings are found too, and picking one jumps to Read view with it highlighted.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("signals".into()));
    let heading_idx = app
        .palette_hits()
        .iter()
        .position(|h| matches!(h, PaletteHit::Jump(j) if j.heading.as_deref() == Some("Signals")))
        .unwrap();
    let _ = app.update(Msg::PalettePick(heading_idx));
    assert!(app.focus.read);
    assert_eq!(app.focus.highlight_heading.as_deref(), Some("Signals"));

    // Esc closes the palette.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());

    // A name nothing has offers to make it.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("Lab notes".into()));
    let hits = app.palette_hits();
    let last = hits.len() - 1;
    assert_eq!(hits[last], PaletteHit::Create("Lab notes".into()));
    let _ = app.update(Msg::PalettePick(last));
    assert_eq!(app.focus.notes[app.focus.note].name, "Lab notes");

    // Ctrl+P runs commands by name; the arrows move the highlight.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("graph".into()));
    assert_eq!(app.palette_hits()[0], PaletteHit::Command(Command::Graph));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.focus.graph);
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::SideArrow(1));
    assert_eq!(app.palette.as_ref().unwrap().cursor, 1);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn palette_does_everything_respects_modals_and_fixes_folder_edge_cases() {
    use crate::app::{
        focus::Part,
        update::{
            focus::FocusMsg,
            palette::{Command, PaletteHit},
        },
    };
    let home = std::env::temp_dir().join(format!(
        "sg-palette-full-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let paths = AppPaths::from_home(home.clone());
    let dir = sauron::focus::folder(&paths.data_dir, None);
    std::fs::create_dir_all(dir.join("School/C")).unwrap();
    std::fs::write(dir.join("School/C/Pipes.md"), "# Pipes\n").unwrap();
    std::fs::write(dir.join("Index.md"), "see [[School/C/Pipes]] and [[Pipes]]").unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.focus_load();

    // Moving a note between folders rewrites explicit `[[Folder/Note]]` links.
    let pipes_idx = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "School/C/Pipes")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Note(pipes_idx)));
    let _ = app.update(Msg::Flow(FocusMsg::Name("Archive/Pipes".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Archive/Pipes]] and [[Pipes]]");

    // Renaming a note inside a folder rewrites both explicit path and bare links.
    let _ = app.update(Msg::Flow(FocusMsg::Name("Archive/Dup2".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Archive/Dup2]] and [[Dup2]]");

    // Backlinks & graph edges reflect the updated links.
    assert_eq!(
        sauron::focus::backlink_notes(&app.focus.notes, "Archive/Dup2").len(),
        1
    );
    assert_eq!(sauron::focus::graph_edges(&app.focus.notes).len(), 1);
    let _ = app.update(Msg::Flow(FocusMsg::ToggleBacklinks));
    assert!(app.focus.backlinks_open);

    // Trailing slash is refused rather than stripping `/` into a top-level note.
    let _ = app.update(Msg::Flow(FocusMsg::Name("Archive/".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert!(!app.focus.error.is_empty());
    assert_eq!(app.focus.notes[app.focus.note].path(), "Archive/Dup2");

    // Folding a folder and jumping to a note inside it unfolds the folder chain.
    app.focus.folded_folders.insert("Archive".into());
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("dup2".into()));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(!app.focus.folded_folders.contains("Archive"));
    assert_eq!(app.tab, Tab::Notes);

    // Invalid names and top-level `Tasks` do not offer `Create`, while `School/Tasks` does.
    let _ = app.update(Msg::PaletteOpen);
    for bad in ["Tasks", ".hidden/a", "a:b", "School/"] {
        let _ = app.update(Msg::PaletteQuery(bad.into()));
        assert!(
            !app.palette_hits()
                .iter()
                .any(|h| matches!(h, PaletteHit::Create(_))),
            "unexpected Create hit for {bad:?}"
        );
    }
    let _ = app.update(Msg::PaletteQuery("School/Tasks".into()));
    assert!(app
        .palette_hits()
        .contains(&PaletteHit::Create("School/Tasks".into())));

    // On Graph view: Edit and Read are both offered in Ctrl+P, Graph is hidden,
    // and Create from Ctrl+P exits Graph view.
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("view".into()));
    let hits = app.palette_hits();
    assert!(hits.contains(&PaletteHit::Command(Command::Edit)));
    assert!(hits.contains(&PaletteHit::Command(Command::Read)));
    let _ = app.update(Msg::PaletteQuery("graph".into()));
    assert!(!app
        .palette_hits()
        .contains(&PaletteHit::Command(Command::Graph)));
    let _ = app.update(Msg::PaletteQuery("Fresh note".into()));
    let create_idx = app
        .palette_hits()
        .iter()
        .position(|h| matches!(h, PaletteHit::Create(_)))
        .unwrap();
    let _ = app.update(Msg::PalettePick(create_idx));
    assert!(!app.focus.graph);
    assert_eq!(app.focus.notes[app.focus.note].name, "Fresh note");

    // New folder makes just the folder: no note is forced into it.
    let notes_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::StartAddFolder(true)));
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft(
        "Projects/Minishell".into(),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert_eq!(app.focus.notes.len(), notes_before);
    assert!(app.focus.dir.join("Projects/Minishell").is_dir());
    assert!(app
        .focus
        .folder_list()
        .contains(&"Projects/Minishell".to_string()));

    // Tab moves inside the palette instead of leaving it.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::Focus(false));
    assert_eq!(app.palette.as_ref().unwrap().cursor, 1);

    // Palette never opens behind a modal, and opening a modal closes the palette.
    app.open(Modal::Status(None));
    assert!(app.palette.is_none());
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette.is_none());
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());

    // Unified command palette navigates pages, runs app commands, and finds notes.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("vault".into()));
    assert!(app.palette_hits().contains(&PaletteHit::Page(Tab::Vault)));
    let page_idx = app
        .palette_hits()
        .iter()
        .position(|h| *h == PaletteHit::Page(Tab::Vault))
        .unwrap();
    let _ = app.update(Msg::PalettePick(page_idx));
    assert_eq!(app.tab, Tab::Vault);

    let was_monitoring = app.c.monitoring;
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("monitoring".into()));
    assert!(app
        .palette_hits()
        .contains(&PaletteHit::Command(Command::Monitoring)));
    let _ = app.update(Msg::PaletteSubmit);
    assert_eq!(app.c.monitoring, !was_monitoring);

    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("protection".into()));
    let _ = app.update(Msg::PaletteSubmit);
    assert_eq!(app.tab, Tab::Settings);
    assert_eq!(app.settings_section, 1);

    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("dup2".into()));
    assert!(app
        .palette_hits()
        .iter()
        .any(|h| matches!(h, PaletteHit::Jump(_))));
    let _ = app.update(Msg::PaletteSubmit);
    assert_eq!(app.tab, Tab::Notes);
    assert_eq!(app.focus.part, Part::Notes);
    assert_eq!(app.focus.notes[app.focus.note].path(), "Archive/Dup2");

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn palette_and_notes_motion_stops_once_its_time_is_up() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = home_app("motion");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let long_ago = Instant::now() - Duration::from_secs(2);

    // The palette: the highlight fades across, then Esc leaves a copy that
    // fades out but takes no keys.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::SideArrow(1));
    let p = app.palette.as_ref().unwrap();
    assert_eq!((p.moved_from, p.cursor), (0, 1));
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());
    assert!(app.palette_showing(), "fading out");
    app.palette_closing.as_mut().unwrap().1 = long_ago;
    assert!(!app.palette_showing(), "gone once faded");
    // Reopening drops the fading copy at once.
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette_closing.is_none());
    let _ = app.update(Msg::Close);

    // Notes: each transition runs for a while, then stops asking for frames.
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    assert_eq!(app.focus.mode_from, 0);
    assert!(app.focus.notes_animating());
    app.focus.mode_at = long_ago;
    let _ = app.update(Msg::Flow(FocusMsg::ToggleBacklinks));
    assert!(app.focus.notes_animating());
    app.focus.backlinks_at = long_ago;
    let _ = app.update(Msg::Flow(FocusMsg::FoldFolder("School".into())));
    assert!(app.focus.notes_animating());
    app.focus.fold_at.insert("School".into(), long_ago);
    let _ = app.update(Msg::Flow(FocusMsg::StartAddFolder(true)));
    assert!(app.focus.notes_animating());
    app.focus.folder_input_at = long_ago;
    assert!(!app.focus.notes_animating());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn notes_move_into_folders_by_drag_menu_and_undo() {
    use crate::app::{focus::NoteTarget, update::focus::FocusMsg};
    let (mut app, home) = home_app("note-moves");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let long_ago = Instant::now() - Duration::from_secs(2);
    let new_note = |app: &mut App, folder: &str, name: &str, text: &str| {
        let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(folder.into())));
        assert!(app.focus.naming, "named right in the list");
        let _ = app.update(Msg::Flow(FocusMsg::NamingDraft(name.into())));
        let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
        assert!(!app.focus.naming);
        let _ = app.update(Msg::Flow(FocusMsg::Edit(
            iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
                std::sync::Arc::new(text.into()),
            )),
        )));
        app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    };
    new_note(&mut app, "School", "Exam plan", "plan");
    new_note(&mut app, "", "Ideas", "see [[Exam plan]]");
    new_note(&mut app, "", "Reading", "books");
    let dir = app.focus.dir.clone();
    assert!(dir.join("School/Exam plan.md").exists());
    let idx = |app: &App, path: &str| {
        app.focus
            .notes
            .iter()
            .position(|n| n.path() == path)
            .unwrap()
    };

    // A press and release without moving just opens the note.
    let reading = idx(&app, "Reading");
    let _ = app.update(Msg::Flow(FocusMsg::NotePress(reading)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 20.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert_eq!(app.focus.notes[app.focus.note].path(), "Reading");

    // Drag Ideas onto the folded School folder: held a moment, it opens;
    // dropped, the note moves there and Undo is offered.
    app.focus.folded_folders.insert("School".into());
    let ideas = idx(&app, "Ideas");
    let _ = app.update(Msg::Flow(FocusMsg::NotePress(ideas)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 20.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(40., 60.))));
    assert!(app.focus.note_drag.as_ref().unwrap().lifted.is_some());
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("School".into()))));
    app.focus.note_drag.as_mut().unwrap().over_at = long_ago;
    let _ = app.update(Msg::Frame);
    assert!(
        !app.focus.folded_folders.contains("School"),
        "held over it, it opens"
    );
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(dir.join("School/Ideas.md").exists() && !dir.join("Ideas.md").exists());
    assert_eq!(app.focus.note_moved.as_ref().unwrap().path, "School/Ideas");
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::UndoMove));
    assert!(dir.join("Ideas.md").exists() && !dir.join("School/Ideas.md").exists());
    assert!(app.focus.note_moved.is_none());

    // A note with that name already there: nothing moves, the folder shakes.
    new_note(&mut app, "School", "Reading", "other");
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "Reading".into(),
        "School".into(),
    )));
    assert!(dir.join("Reading.md").exists());
    assert_eq!(app.focus.refused.as_ref().unwrap().0, "School");
    assert!(!app.focus.error.is_empty());

    // The right-click menu moves, renames and trashes.
    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Note(
        "Ideas".into(),
    )))));
    let _ = app.update(Msg::Flow(FocusMsg::ContextMoveList));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "Ideas".into(),
        "School".into(),
    )));
    assert!(app.focus.context.is_none());
    assert!(dir.join("School/Ideas.md").exists());
    let _ = app.update(Msg::Flow(FocusMsg::RenameNote("School/Ideas".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("Ideas 2".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    assert!(dir.join("School/Ideas 2.md").exists());
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("School/Ideas 2".into())));
    assert!(!dir.join("School/Ideas 2.md").exists());

    // A new note left unnamed and empty goes away on Esc; the menus close.
    let before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::NewMenu(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn("School".into())));
    assert!(!app.focus.new_menu);
    assert_eq!(app.focus.notes.len(), before + 1);
    let _ = app.update(Msg::Close);
    assert_eq!(app.focus.notes.len(), before);
    // A folder made inside another, named in the list.
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn("School".into())));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("C".into())));
    let notes_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert_eq!(
        app.focus.notes.len(),
        notes_before,
        "an empty folder, no note in it"
    );
    assert!(dir.join("School/C").is_dir());
    let _ = app.view();
    // It is kept across a reload, and it can take a note by drag or menu.
    app.focus_load();
    assert!(app.focus.folder_list().contains(&"School/C".to_string()));
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "Reading".into(),
        "School/C".into(),
    )));
    assert!(dir.join("School/C/Reading.md").exists());
    // Only an empty folder can be deleted.
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("School/C".into())));
    assert!(dir.join("School/C").is_dir() && !app.focus.error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("Empty".into())));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("Empty".into())));
    assert!(!dir.join("Empty").exists());
    assert!(!app.focus.folder_list().contains(&"Empty".to_string()));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn notes_palette_menus_empty_folders_and_naming_edge_cases() {
    use crate::app::{
        focus::NoteTarget,
        update::{
            focus::FocusMsg,
            palette::{Command, PaletteHit},
        },
    };
    let (mut app, home) = home_app("notes-polish");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    let long_ago = Instant::now() - Duration::from_secs(2);

    // Closing Ctrl+P keeps its hits for the fade-out copy instead of flashing empty.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("graph".into()));
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());
    let closing = &app.palette_closing.as_ref().unwrap().0;
    assert!(app
        .palette_hits_for(closing)
        .contains(&PaletteHit::Command(Command::Graph)));
    let _ = app.view();

    // Esc on a right-click menu closes it without flashing the New menu open.
    app.focus.new_menu = false;
    app.focus.new_menu_at = long_ago;
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("A/B".into())));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert!(dir.join("A/B").is_dir());

    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Folder(
        "A".into(),
    )))));
    let _ = app.update(Msg::Close);
    assert!(app.focus.context.is_none());
    assert!(!app.focus.new_menu);
    assert_eq!(app.focus.new_menu_at, long_ago);

    // Folding from a folder's right-click menu closes the menu.
    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Folder(
        "A".into(),
    )))));
    let _ = app.update(Msg::Flow(FocusMsg::FoldFolder("A".into())));
    assert!(app.focus.context.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::FoldFolder("A".into())));

    // Esc closes the inline New folder input and clears its parent.
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn("A".into())));
    assert!(app.focus.adding_folder && app.focus.folder_parent == "A");
    let _ = app.update(Msg::Close);
    assert!(!app.focus.adding_folder && app.focus.folder_parent.is_empty());

    // Deleting a nested empty folder (A/B) keeps its empty parent (A) visible.
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("A/B".into())));
    assert!(!dir.join("A/B").exists() && dir.join("A").is_dir());
    assert!(app.focus.folder_list().contains(&"A".to_string()));

    // Fold all folders is offered in Ctrl+P even when only empty folders exist.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("fold all".into()));
    assert!(app
        .palette_hits()
        .contains(&PaletteHit::Command(Command::FoldAll)));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.focus.folded_folders.contains("A"));
    assert!(app.focus.fold_at.contains_key("A"));

    // External empty folder creation refreshes via focus_tick without a note edit.
    std::fs::create_dir_all(dir.join("ExternalEmpty")).unwrap();
    app.focus.tasks_dirty = None;
    app.focus.notes_dirty = None;
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app
        .focus
        .folder_list()
        .contains(&"ExternalEmpty".to_string()));

    // Confirming an inline note name persists it to disk even when empty.
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn("A".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("EmptyNamed".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    assert!(dir.join("A/EmptyNamed.md").is_file());
    app.focus_load();
    assert!(app.focus.notes.iter().any(|n| n.path() == "A/EmptyNamed"));

    // Starting another action mid-naming cleans up the abandoned unsaved note.
    let count_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert_eq!(app.focus.notes.len(), count_before + 1);
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
    assert_eq!(app.focus.notes.len(), count_before);
    assert!(!app.focus.naming);
    let _ = app.update(Msg::Close);

    // Moving a note into a brand-new folder via top rename tracks that folder on disk.
    let i = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "A/EmptyNamed")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Note(i)));
    let _ = app.update(Msg::Flow(FocusMsg::Name("MovedDir/EmptyNamed".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "MovedDir/EmptyNamed".into(),
        String::new(),
    )));
    assert!(app.focus.folder_list().contains(&"MovedDir".to_string()));
    let _ = app.view();

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn folders_can_be_dragged_renamed_moved_and_undone() {
    use crate::app::{focus::NoteTarget, update::focus::FocusMsg};
    let (mut app, home) = home_app("folder-drag-rename");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    let long_ago = Instant::now() - Duration::from_secs(2);

    let make_folder = |app: &mut App, path: &str| {
        let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
        let _ = app.update(Msg::Flow(FocusMsg::FolderDraft(path.into())));
        let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    };
    let make_note = |app: &mut App, folder: &str, name: &str, text: &str| {
        let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(folder.into())));
        let _ = app.update(Msg::Flow(FocusMsg::NamingDraft(name.into())));
        let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
        let _ = app.update(Msg::Flow(FocusMsg::Edit(
            iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
                std::sync::Arc::new(text.into()),
            )),
        )));
        app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    };

    make_folder(&mut app, "School/C");
    make_folder(&mut app, "Archive");
    make_note(&mut app, "School/C", "Pipes", "# Pipes");
    make_note(
        &mut app,
        "",
        "Index",
        "see [[School/C/Pipes]] and [[Pipes]]",
    );
    assert!(dir.join("School/C/Pipes.md").is_file());

    // Pressing and releasing a folder without dragging folds and unfolds it.
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(app.focus.folded_folders.contains("School"));
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(!app.focus.folded_folders.contains("School"));

    // Dragging School onto folded Archive: held over Archive opens it; dropping
    // moves School (with School/C/Pipes), rewrites links, and offers Undo.
    app.focus.folded_folders.insert("Archive".into());
    let pipes_idx = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "School/C/Pipes")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Note(pipes_idx)));
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 50.))));
    assert!(app.focus.note_drag.as_ref().unwrap().lifted.is_some());
    // Hovering over itself or its own subfolder is ignored.
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("School/C".into()))));
    assert!(app.focus.note_drag.as_ref().unwrap().over.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("Archive".into()))));
    app.focus.note_drag.as_mut().unwrap().over_at = long_ago;
    let _ = app.update(Msg::Frame);
    assert!(!app.focus.folded_folders.contains("Archive"));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));

    assert!(dir.join("Archive/School/C/Pipes.md").is_file());
    assert!(!dir.join("School").exists());
    assert_eq!(app.focus.name_draft, "Archive/School/C/Pipes");
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Archive/School/C/Pipes]] and [[Pipes]]");
    assert_eq!(
        app.focus
            .note_moved
            .as_ref()
            .map(|m| (m.is_folder, m.path.as_str())),
        Some((true, "Archive/School"))
    );
    let _ = app.view();

    // Undo puts School and all links right back.
    let _ = app.update(Msg::Flow(FocusMsg::UndoMove));
    assert!(dir.join("School/C/Pipes.md").is_file());
    assert!(!dir.join("Archive/School").exists());
    assert!(app.focus.note_moved.is_none());
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[School/C/Pipes]] and [[Pipes]]");

    // Dragging nested School/C to the top level promotes it to C.
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School/C".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 50.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some(String::new()))));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(dir.join("C/Pipes.md").is_file() && dir.join("School").is_dir());
    assert!(app.focus.folder_list().contains(&"School".to_string()));
    assert!(app.focus.folder_list().contains(&"C".to_string()));

    // Moving onto a folder that already has a same-named child shakes and refuses.
    make_folder(&mut app, "Archive/C");
    let _ = app.update(Msg::Flow(FocusMsg::MoveFolder(
        "C".into(),
        "Archive".into(),
    )));
    assert!(dir.join("C/Pipes.md").is_file());
    assert_eq!(app.focus.refused.as_ref().unwrap().0, "Archive");
    assert!(!app.focus.error.is_empty());

    // Right-click folder menu expands Move to… and supports inline Rename + Esc cancel.
    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Folder(
        "C".into(),
    )))));
    let _ = app.update(Msg::Flow(FocusMsg::ContextMoveList));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::RenameFolder("C".into())));
    assert_eq!(app.focus.renaming_folder.as_deref(), Some("C"));
    let _ = app.view();
    // Slashes are refused in inline rename.
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDraft("Bad/Name".into())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDone));
    assert!(!app.focus.error.is_empty());
    assert_eq!(app.focus.renaming_folder.as_deref(), Some("C"));
    // Valid rename updates disk, notes, fold state, and explicit links.
    app.focus.folded_folders.insert("C".into());
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDraft("Systems".into())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDone));
    assert!(app.focus.renaming_folder.is_none());
    assert!(dir.join("Systems/Pipes.md").is_file() && !dir.join("C").exists());
    assert!(app.focus.folded_folders.contains("Systems"));
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Systems/Pipes]] and [[Pipes]]");

    // Esc cancels inline folder rename without touching disk.
    let _ = app.update(Msg::Flow(FocusMsg::RenameFolder("Systems".into())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDraft("Other".into())));
    let _ = app.update(Msg::Close);
    assert!(app.focus.renaming_folder.is_none());
    assert!(dir.join("Systems/Pipes.md").is_file());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn new_system_edge_case_regressions() {
    use crate::app::update::{
        focus::FocusMsg,
        palette::{Command, PaletteHit},
    };
    let (mut app, home) = home_app("repro-bugs");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    let long_ago = Instant::now() - Duration::from_secs(2);

    // Seed an existing note and two folders.
    std::fs::write(dir.join("Important.md"), "keep me").unwrap();
    std::fs::create_dir_all(dir.join("School")).unwrap();
    std::fs::create_dir_all(dir.join("Archive")).unwrap();
    app.focus_load();

    // Bug 1: external 3s reload while inline-naming a brand-new note must not
    // wipe the new note and make Enter rename `Important.md`.
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert!(app.focus.naming);
    app.focus.notes_dirty = Some(long_ago);
    let _ = app.focus_tick(); // settles 700ms save without writing empty Untitled
    std::fs::write(dir.join("Tasks.md"), "## Now\n- [ ] External edit\n").unwrap();
    app.ticks = 3;
    let _ = app.focus_tick();
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("Scratch".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    assert!(
        dir.join("Important.md").is_file(),
        "Bug 1: Important.md was hijacked/renamed during inline naming!"
    );
    assert!(
        dir.join("Scratch.md").is_file(),
        "Bug 1: new note Scratch.md should exist"
    );

    // Bug 2: leaving a folder row clears `over` unless `over` already moved to
    // another target (preventing drops in empty sidebar whitespace).
    let scratch_i = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "Scratch")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::NotePress(scratch_i)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 50.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("School".into()))));
    assert_eq!(
        app.focus.note_drag.as_ref().unwrap().over.as_deref(),
        Some("School")
    );
    // Moving directly onto Archive then receiving late NoteLeave("School") keeps Archive.
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("Archive".into()))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteLeave("School".into())));
    assert_eq!(
        app.focus.note_drag.as_ref().unwrap().over.as_deref(),
        Some("Archive")
    );
    // Leaving Archive into empty sidebar space clears `over` so release doesn't drop.
    let _ = app.update(Msg::Flow(FocusMsg::NoteLeave("Archive".into())));
    assert!(app.focus.note_drag.as_ref().unwrap().over.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(dir.join("Scratch.md").is_file());

    // Bug 3: picking a state-toggling command in Ctrl+P keeps its frozen row in
    // the closing fade snapshot instead of losing it on the next frame.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("show the graph".into()));
    let before = app.palette_hits();
    assert_eq!(before[0], PaletteHit::Command(Command::Graph));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.focus.graph);
    let closing = &app.palette_closing.as_ref().unwrap().0;
    assert_eq!(
        closing.closing_rows.first().map(|r| &r.hit),
        Some(&PaletteHit::Command(Command::Graph))
    );
    let _ = app.view();

    // Bug 4: Undo after deleting a moved empty folder must not create a phantom folder.
    let _ = app.update(Msg::Flow(FocusMsg::MoveFolder(
        "School".into(),
        "Archive".into(),
    )));
    assert!(dir.join("Archive/School").is_dir());
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("Archive/School".into())));
    assert!(!dir.join("Archive/School").exists());
    assert!(app.focus.note_moved.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::UndoMove));
    assert!(!app.focus.folder_list().contains(&"School".to_string()));
    // Direct rename_folder on a missing folder also refuses with NotFound.
    assert!(sauron::focus::rename_folder(&dir, "MissingFolder", "NewFolder").is_err());

    // Bug 5: pressing Enter on a blank `New folder here` input cancels cleanly
    // without touching the parent folder's fold state or animation.
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn("Archive".into())));
    app.focus.fold_at.insert("Archive".into(), long_ago);
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("   ".into())));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert!(!app.focus.adding_folder && app.focus.folder_parent.is_empty());
    assert_eq!(app.focus.fold_at.get("Archive").copied(), Some(long_ago));

    // Bug 6: adding or deleting notes clears stale graph_hover / graph_hover_prev.
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    let _ = app.update(Msg::Flow(FocusMsg::GraphHover(Some(0))));
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert!(app.focus.graph_hover.is_none() && app.focus.graph_hover_prev.is_none());
    let _ = app.update(Msg::Close); // cancel Untitled

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn notes_trash_markdown_and_shortcuts_in_the_app() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = home_app("trash-view");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("Plan".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new(
                "# Plan\n## Step\n### Sub\n**bold** *it* `code` [[Plan]] #tag\n> quote\n1. one\n---\n```\nlet x = 1;\n```\n".into(),
            ),
        )),
    )));
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    // Ctrl+E reads it; the richer Markdown draws without trouble.
    let _ = app.update(Msg::Flow(FocusMsg::ToggleRead));
    assert!(app.focus.read);
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ToggleRead));
    assert!(!app.focus.read);
    // F2 names it in the list.
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(app.focus.naming);
    let _ = app.update(Msg::Close);
    // Trash it (menu), see it in the trash, restore it.
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("Plan".into())));
    assert!(app.focus.notes.iter().all(|n| n.name != "Plan"));
    assert_eq!(app.focus.trash.len(), 1);
    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.view();
    let file = app.focus.trash[0].file.clone();
    let _ = app.update(Msg::Flow(FocusMsg::RestoreNote(file)));
    assert!(app.focus.trash.is_empty() && !app.focus.trash_open);
    assert_eq!(app.focus.notes[app.focus.note].name, "Plan");
    // Empty asks twice.
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("Plan".into())));
    let _ = app.update(Msg::Flow(FocusMsg::EmptyTrash));
    assert_eq!(app.focus.trash.len(), 1, "first press only arms it");
    let _ = app.update(Msg::Flow(FocusMsg::EmptyTrash));
    assert!(app.focus.trash.is_empty());
    // Ctrl+/ opens Settings on the shortcuts; the new sections draw.
    let _ = app.update(Msg::ShowShortcuts);
    assert_eq!((app.tab, app.settings_section), (Tab::Settings, 6));
    let _ = app.view();
    let _ = app.update(Msg::SettingsSection(5));
    let _ = app.view();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn trash_exits_on_mode_or_note_actions_and_esc() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = home_app("trash-stuck");
    let _ = app.update(Msg::Tab(Tab::Notes));
    std::fs::write(app.focus.dir.join("Alpha.md"), "# Heading\nBody").unwrap();
    app.focus_load();

    // Clicking Edit, Read, Ctrl+E, Graph, NewNote, OpenLink, JumpHeading,
    // RenameNote, or Esc all exit Trash.
    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    assert!(app.focus.trash_open);
    let _ = app.update(Msg::Flow(FocusMsg::Read(false)));
    assert!(!app.focus.trash_open, "Read(false) left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    assert!(!app.focus.trash_open, "Read(true) left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::ToggleRead));
    assert!(!app.focus.trash_open, "ToggleRead left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    assert!(
        !app.focus.trash_open && app.focus.graph,
        "Graph(true) left Trash stuck open"
    );

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert!(!app.focus.trash_open, "NewNoteIn left Trash stuck open");
    let _ = app.update(Msg::Close); // cancel Untitled

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Alpha".into())));
    assert!(!app.focus.trash_open, "OpenLink left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::JumpHeading(0, "Heading".into())));
    assert!(!app.focus.trash_open, "JumpHeading left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::RenameNote("Alpha".into())));
    assert!(!app.focus.trash_open, "RenameNote left Trash stuck open");
    let _ = app.update(Msg::Close); // cancel rename

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Close);
    assert!(!app.focus.trash_open, "Esc left Trash stuck open");

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn f2_does_not_delete_new_note_or_fire_in_trash_and_graph() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = home_app("f2-naming");
    let _ = app.update(Msg::Tab(Tab::Notes));
    std::fs::write(app.focus.dir.join("Existing.md"), "keep").unwrap();
    app.focus_load();
    let before = app.focus.notes.len();

    // Start creating a new note, then press F2 while already naming it.
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert!(app.focus.naming);
    assert_eq!(app.focus.notes.len(), before + 1);
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(
        app.focus.naming && app.focus.notes.len() == before + 1,
        "F2 while naming a new note deleted the note!"
    );
    let _ = app.update(Msg::Close);

    // F2 should not start renaming while Trash or Graph is open.
    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(
        !app.focus.naming,
        "F2 should be ignored while Trash is open"
    );

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(false)));
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(
        !app.focus.naming,
        "F2 should be ignored while Graph is open"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn restore_preserves_read_only_records_folder_and_clears_graph_hover() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = home_app("restore-ro");
    let _ = app.update(Msg::Tab(Tab::Notes));
    std::fs::create_dir_all(app.focus.dir.join("Binary")).unwrap();
    std::fs::write(app.focus.dir.join("Binary/Raw.md"), [0xff, 0xfe, 0x00]).unwrap();
    app.focus_load();
    assert!(app.focus.notes[0].read_only);

    // Trash it, then remove the now-empty folder.
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("Binary/Raw".into())));
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("Binary".into())));
    assert!(!app.focus.disk_folders.contains(&"Binary".to_string()));
    app.focus.graph_hover = Some(0);
    app.focus.graph_hover_prev = Some(0);

    let file = app.focus.trash[0].file.clone();
    let _ = app.update(Msg::Flow(FocusMsg::RestoreNote(file)));
    assert!(
        app.focus.notes[0].read_only,
        "Restored non-UTF-8 note lost read_only protection!"
    );
    assert!(
        !app.focus.error.is_empty(),
        "Restored read-only note should display its read-only warning"
    );
    assert!(
        app.focus.disk_folders.contains(&"Binary".to_string()),
        "Restored note's recreated folder missing from disk_folders"
    );
    assert!(
        app.focus.graph_hover.is_none() && app.focus.graph_hover_prev.is_none(),
        "RestoreNote left stale graph_hover indices"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn ctrl_slash_dismisses_palette_and_settings_refreshes_trash_count() {
    let (mut app, home) = home_app("shortcuts-palette");
    let _ = app.update(Msg::Tab(Tab::Notes));

    // Bug 7: Ctrl+/ while Command Palette is open must not leave palette floating over Settings.
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette.is_some());
    let _ = app.update(Msg::ShowShortcuts);
    assert!(
        app.palette.is_none(),
        "Ctrl+/ left Command Palette open over Settings"
    );
    assert_eq!((app.tab, app.settings_section), (Tab::Settings, 6));

    // Bug 12: External change in .trash/ is picked up when viewing Settings › Focus and Notes.
    std::fs::create_dir_all(app.focus.dir.join(".trash")).unwrap();
    std::fs::write(app.focus.dir.join(".trash/External.md"), "obsidian").unwrap();
    let _ = app.update(Msg::SettingsSection(5));
    assert_eq!(
        app.focus.trash.len(),
        1,
        "Settings › Focus and Notes did not refresh external .trash count"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn remove_encryption_modal_surfaces_damaged_files_and_skip_recovery() {
    use sha2::{Digest, Sha256};
    let (mut app, home) = home_app("remove-damaged-ui");
    let brave = home.join(".config/BraveSoftware/Brave-Browser");
    std::fs::create_dir_all(&brave).unwrap();
    let store = app.p.vault_dir.join(format!(
        "sg-{:x}",
        Sha256::digest(brave.as_os_str().as_encoded_bytes())
    ));
    std::fs::create_dir_all(store.join("cipher")).unwrap();
    std::fs::write(store.join("path"), brave.as_os_str().as_encoded_bytes()).unwrap();
    std::fs::write(store.join("mount-id"), "1:1").unwrap();
    app.c.encrypt_dirs = vec![brave.clone()];

    let _ = app.update(Msg::UnprotectItem("Brave".into(), vec![brave.clone()]));
    assert!(matches!(app.modal, Some(Modal::RemoveEncryption(..))));
    assert!(app.remove_damaged.is_none());

    // Damaged-file error populates remove_damaged and renders cleanly in the modal.
    let damaged = vault::DamagedFiles {
        folder: brave.clone(),
        files: vec!["Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log".to_string()],
    };
    let _ = app.update(Msg::EncryptionRemoved(
        vec![brave.clone()],
        Err(vault::RemoveError {
            message: "1 encrypted file failed its integrity check".into(),
            damaged: Some(damaged.clone()),
        }),
    ));
    assert_eq!(app.remove_damaged.as_ref(), Some(&damaged));
    assert!(app.error.is_empty());
    let _ = app.view();

    // Clicking Skip without entering password prompts for password and keeps damaged list.
    let _ = app.update(Msg::RemoveSkippingDamaged);
    assert!(app.error.contains("password"), "{}", app.error);
    assert_eq!(app.remove_damaged.as_ref(), Some(&damaged));

    // Wrong password error preserves remove_damaged so user can retry Skip without losing it.
    let _ = app.update(Msg::EncryptionRemoved(
        vec![brave.clone()],
        Err(vault::RemoveError::plain(
            "Wrong password. Check it and try again.",
        )),
    ));
    assert!(app.error.contains("Wrong password"));
    assert_eq!(app.remove_damaged.as_ref(), Some(&damaged));

    // Closing the modal clears remove_damaged.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    assert!(app.remove_damaged.is_none());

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

#[test]
fn remove_all_modal_handles_damaged_files_and_skip_recovery() {
    let (mut app, home) = home_app("remove-all-damaged");
    let brave = home.join(".config/BraveSoftware/Brave-Browser");
    std::fs::create_dir_all(&brave).unwrap();
    app.c.encrypt_dirs = vec![brave.clone()];

    let _ = app.update(Msg::RemoveAllPrompt);
    assert!(matches!(app.modal, Some(Modal::RemoveAll)));
    assert!(app.remove_damaged.is_none());

    let damaged = vault::DamagedFiles {
        folder: brave.clone(),
        files: vec!["Default/café résumé [1].log".to_string()],
    };
    let _ = app.update(Msg::Reset(Err(vault::RemoveError {
        message: "1 encrypted file failed its integrity check".into(),
        damaged: Some(damaged.clone()),
    })));
    assert_eq!(app.remove_damaged.as_ref(), Some(&damaged));
    assert!(app.error.is_empty());
    let _ = app.view();

    // Skip without password prompts for password and keeps the damaged list.
    let _ = app.update(Msg::RemoveSkippingDamaged);
    assert!(app.error.contains("password"), "{}", app.error);
    assert_eq!(app.remove_damaged.as_ref(), Some(&damaged));

    // Success clears remove_damaged and closes the modal.
    let _ = app.update(Msg::Reset(Ok("Encryption removed.".into())));
    assert!(app.remove_damaged.is_none());
    assert!(app.modal.is_none());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn palette_rename_closes_trash_view() {
    let (mut app, home) = home_app("palette-rename-trash");
    let _ = app.update(Msg::Tab(Tab::Notes));
    app.focus.trash_open = true;
    app.focus.trash_armed = Some(("Exam.md".into(), Instant::now()));

    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("rename note".into()));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(!app.focus.trash_open);
    assert!(app.focus.trash_armed.is_none());
    assert!(!app.focus.graph);

    std::fs::remove_dir_all(home).unwrap();
}

mod regressions;

#[test]
fn every_popup_and_the_palette_sit_over_one_blurred_page() {
    let home = std::env::temp_dir().join(format!(
        "sauron-backdrop-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.focused = true;
    let picture = || Some(iced::widget::image::Handle::from_rgba(1, 1, vec![0; 4]));

    // A popup from any tab asks for the page's picture once.
    let _ = app.update(Msg::ShowDiscord);
    let first = app.backdrop.since.expect("asked for the blurred page");
    let _ = app.update(Msg::Backdrop(first, picture()));
    assert!(app.backdrop.image.is_some());
    let _ = app.view();
    // One popup leading to another keeps the same picture.
    let _ = app.update(Msg::LogTimeClock);
    let _ = app.update(Msg::ShowDiscord);
    assert_eq!(app.backdrop.since, Some(first));
    assert!(app.backdrop.image.is_some());
    // A late picture for an older stack is ignored.
    let _ = app.update(Msg::Close);
    assert!(app.backdrop.since.is_none() && app.backdrop.image.is_none());
    let _ = app.update(Msg::Backdrop(first, picture()));
    assert!(app.backdrop.image.is_none());
    // Resizing drops the picture but keeps the tint; closing clears it all.
    let _ = app.update(Msg::ShowDiscord);
    let at = app.backdrop.since.unwrap();
    let _ = app.update(Msg::Backdrop(at, picture()));
    let _ = app.update(Msg::Resized(iced::Size::new(900., 700.)));
    assert!(app.backdrop.image.is_none() && app.backdrop.since.is_some());
    let _ = app.view();
    let _ = app.update(Msg::Close);
    // The command palette gets it too, and keeps it when a command opens a
    // popup from it.
    let _ = app.update(Msg::PaletteOpen);
    let at = app.backdrop.since.expect("the palette asked too");
    let _ = app.update(Msg::Backdrop(at, picture()));
    let _ = app.view();
    let _ = app.update(Msg::ShowDiscord);
    assert_eq!(app.backdrop.since, Some(at));
    assert!(app.backdrop.image.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_port_is_kept_as_typed_and_checked_when_saved() {
    let home = std::env::temp_dir().join(format!("sg-port-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    app.c.custom_ports.clear();
    let _ = app.update(Msg::RuleLabel("Web".into()));
    for typed in ["80a", "70000", "0", "-5", "8.5", "+80", ""] {
        let _ = app.update(Msg::RulePort(typed.into()));
        assert_eq!(app.rule_port, typed, "never changed while typed");
        let _ = app.update(Msg::SaveRule);
        assert_eq!(app.rule_port, typed, "the draft stays to be corrected");
        assert_eq!(
            app.notice, "The port must be a whole number from 1 to 65535.",
            "{typed}"
        );
        assert!(app.c.custom_ports.is_empty(), "{typed}");
    }
    let _ = app.update(Msg::RulePort(" 80 ".into()));
    let _ = app.update(Msg::SaveRule);
    assert_eq!(app.c.custom_ports.get(&80).map(String::as_str), Some("Web"));
    assert!(app.rule_port.is_empty());
    // The same number however it's written.
    let _ = app.update(Msg::RuleLabel("Again".into()));
    let _ = app.update(Msg::RulePort("0080".into()));
    let _ = app.update(Msg::SaveRule);
    assert_eq!(app.notice, "Port 80 already exists.");
    assert_eq!(app.rule_port, "0080");
    assert_eq!(app.c.custom_ports.len(), 1);
    let _ = app.update(Msg::RulePort("65535".into()));
    let _ = app.update(Msg::SaveRule);
    assert!(app.c.custom_ports.contains_key(&65535));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_browser_locked_on_another_computer_opens_only_if_the_person_says_so() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("sg-lock-elsewhere-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let paths = AppPaths::from_home(home.clone());
    let chrome = sauron::browsers::BROWSERS
        .iter()
        .find(|b| b.id == "chrome")
        .unwrap();
    let profile = chrome.profile_dir(&home);
    std::fs::create_dir_all(&profile).unwrap();
    let here = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    let elsewhere = format!("not-{}.example", here.trim());
    let lock = profile.join("SingletonLock");
    symlink(format!("{elsewhere}-4242"), &lock).unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.modal = None;

    // The background check leaves it.
    assert!(!chrome.clear_stale_lock(&home));

    let _ = app.update(Msg::OpenBrowser(
        "chrome".into(),
        vec!["--new-window".into()],
    ));
    match &app.modal {
        Some(Modal::BrowserLockedElsewhere(id, args, host)) => {
            assert_eq!(id, "chrome");
            assert_eq!(args, &vec!["--new-window".to_string()]);
            assert_eq!(host, &elsewhere);
        }
        _ => panic!("asks first"),
    }
    let _ = app.view();
    // Cancel: nothing opens, the lock stays.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    assert!(std::fs::symlink_metadata(&lock).is_ok());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_near_miss_is_forgotten_when_the_screen_locks_or_the_unlock_is_cancelled() {
    use sauron::face::{session, Engine};
    let home = std::env::temp_dir().join(format!(
        "sauron-near-miss-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    let remember = || {
        session::remember_miss(session::Miss::new(
            Engine::ArcFace,
            0.35,
            Zeroizing::new(vec![0.; 512]),
        ))
    };
    // The screen locked: what face unlock nearly matched is gone.
    remember();
    app.logtime.snap.currently_locked = true;
    let _ = app.update(Msg::Tick);
    assert!(!session::has_miss());
    // Closing the unlock sheet without unlocking drops it too.
    app.logtime.snap.currently_locked = false;
    remember();
    app.open(Modal::Pass(sauron::vault::Mode::Decrypt));
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    assert!(!session::has_miss());
    // Nothing waits for "Was this you?", so the tick doesn't ask.
    let _ = app.update(Msg::Tick);
    assert!(!matches!(app.modal, Some(Modal::LearnLook)));
    std::fs::remove_dir_all(home).unwrap();
}
