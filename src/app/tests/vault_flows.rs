//! The vault: setup, face and phone unlock, scoped unlocks, the
//! password grace window, locking and removing encryption.

use super::*;
use crate::app::view::ask::{AskMsg, Step};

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
fn a_locked_keyring_keeps_the_password_sheet_and_offers_to_open_it() {
    let home = std::env::temp_dir().join(format!("sg-keyring-locked-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.face_enrolled = true;
    app.open(Modal::Pass(Mode::Decrypt));
    // A face unlock that met a locked login keyring.
    app.busy = true;
    app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
    let locked = vault::face::KEYRING_LOCKED;
    let _ = app.update(Msg::Done(Err(locked.into())));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert!(!app.busy && app.error == locked);
    assert!(app.halo.is_none(), "no face was checked: no failed ring");
    let _ = app.view();
    // Typing the folder password keeps the reason on screen.
    let _ = app.update(Msg::Pass("folder".into()));
    assert_eq!(app.error, locked);
    // The system dialog opens only from its question's button.
    let _ = app.update(Msg::ResetKeyringPrompt);
    let _ = app.update(Msg::UnlockKeyringInstead);
    assert_eq!(app.ask.step, Step::KeyringTyping);
    assert!(!app.busy, "it can be left while that window waits");
    let _ = app.view();
    // Cancelled there: back to the question.
    let _ = app.update(Msg::KeyringUnlocked(app.keyring_asked, Err(locked.into())));
    assert_eq!(app.ask.step, Step::First);
    assert!(!app.busy && app.error.contains("still locked"));
    assert!(matches!(app.modal, Some(Modal::ResetKeyring(..))));
    // Opened: the face check goes ahead (or says the camera is off).
    let _ = app.update(Msg::UnlockKeyringInstead);
    let _ = app.update(Msg::KeyringUnlocked(app.keyring_asked, Ok(())));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_ne!(app.error, locked);
    assert_eq!(app.busy, app.camera_on);
    // An answer after the sheet has gone starts nothing.
    app.busy = false;
    app.modal = None;
    let _ = app.update(Msg::KeyringUnlocked(app.keyring_asked, Ok(())));
    assert!(!app.busy && app.modal.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_locked_keyring_can_be_reset_from_the_unlock_sheet() {
    let (mut app, home) = home_app("reset-keyring-ui");
    let docs = vec![home.join("Docs")];
    let locked = vault::face::KEYRING_LOCKED;
    let at_unlock = |app: &App| {
        matches!(app.modal, Some(Modal::Pass(Mode::Decrypt)))
            && app
                .unlock_only
                .as_ref()
                .is_some_and(|(name, dirs)| name == "Docs" && *dirs == docs)
    };
    app.open(Modal::Pass(Mode::Decrypt));
    app.unlock_only = Some(("Docs".into(), docs.clone()));
    app.face_enrolled = true;
    app.error = locked.into();
    let _ = app.view();
    let _ = app.update(Msg::ResetKeyringPrompt);
    assert!(matches!(app.modal, Some(Modal::ResetKeyring(..))));
    let _ = app.view();
    // Esc and Cancel go back to the same unlock, still saying why.
    let _ = app.update(Msg::Close);
    assert!(at_unlock(&app) && app.error == locked);
    // The old password is known after all: the desktop's own dialog.
    let _ = app.update(Msg::ResetKeyringPrompt);
    let _ = app.update(Msg::UnlockKeyringInstead);
    assert_eq!(app.ask.step, Step::KeyringTyping);
    // Left meanwhile: what that window says later starts nothing.
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::KeyringUnlocked(app.keyring_asked, Ok(())));
    assert!(at_unlock(&app) && !app.busy && app.error == locked);
    // Not known: a second page, and Esc goes back to the first.
    let _ = app.update(Msg::ResetKeyringPrompt);
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy, "nothing is reset from the first page");
    let _ = app.update(Msg::Ask(AskMsg::KeyringForgotten));
    assert_eq!(app.ask.step, Step::KeyringReset);
    let _ = app.update(Msg::Close);
    assert_eq!(app.ask.step, Step::First);
    assert!(matches!(app.modal, Some(Modal::ResetKeyring(..))));
    let _ = app.update(Msg::Ask(AskMsg::KeyringForgotten));
    // Never without the folder password.
    app.count = Ok(1);
    app.open_dirs.insert(home.join("Private"));
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && app.error.contains("folder password"));
    // A failure stays on the sheet; done, it says to log in again.
    app.busy = true;
    let _ = app.update(Msg::KeyringReset(Err("Wrong password".into())));
    assert!(matches!(app.modal, Some(Modal::ResetKeyring(..))) && app.error == "Wrong password");
    app.busy = true;
    let _ = app.update(Msg::KeyringReset(Ok(home.join("aside"))));
    assert!(matches!(app.modal, Some(Modal::KeyringReset(..))) && !app.busy);
    let _ = app.view();
    let _ = app.update(Msg::Confirm);
    assert!(at_unlock(&app) && app.error.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn face_unlock_can_be_reset_from_its_settings() {
    let (mut app, home) = home_app("reset-face-ui");
    app.count = Ok(0);
    app.open_dirs.insert(home.join("Private"));
    app.open(Modal::FaceSettings);
    app.face_enrolled = true;
    let _ = app.view();
    let _ = app.update(Msg::ResetFacePrompt);
    // Re-read when the sheet opened: put the unlocked folder back.
    app.open_dirs.insert(home.join("Private"));
    assert!(matches!(app.modal, Some(Modal::ResetFace)));
    let _ = app.view();
    // Not without the folder password.
    let _ = app.update(Msg::Confirm);
    assert!(!app.busy && app.error.contains("folder password"));
    // A wrong one keeps the sheet; success goes back to the settings.
    app.busy = true;
    let _ = app.update(Msg::FaceProfileChanged(Err("Wrong password".into())));
    assert!(matches!(app.modal, Some(Modal::ResetFace)) && app.error == "Wrong password");
    app.busy = true;
    let _ = app.update(Msg::FaceProfileChanged(Ok(())));
    assert!(matches!(app.modal, Some(Modal::FaceSettings)) && !app.face_enrolled);
    // Esc goes back a step.
    app.open(Modal::ResetFace);
    let _ = app.update(Msg::Close);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));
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
    // Enrolling keeps the setup open and shows the result there.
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
fn the_browser_setup_walks_through_its_steps() {
    let home = std::env::temp_dir().join(format!("sg-guide-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    let _ = app.update(Msg::BrowserGuide(None));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(Guide::Intro))));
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
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(Guide::Intro))));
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
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(Guide::Intro))));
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
fn gocryptfs_updates_itself_only_for_people_who_use_the_vault() {
    let home = std::env::temp_dir().join(format!(
        "sg-gcfs-auto-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    let ubuntu = vault::GocryptfsVersion {
        major: 1,
        minor: 8,
        patch: 0,
    };
    let pinned = vault::GocryptfsVersion {
        major: 2,
        minor: 7,
        patch: 0,
    };
    let outdated = || vault::GocryptfsStatus::Outdated {
        path: PathBuf::from("/usr/bin/gocryptfs"),
        version: ubuntu,
        update_available: Some(pinned),
    };
    // No encrypted folders and not setting any up: nothing is downloaded.
    app.count = Ok(0);
    let _ = app.update(Msg::GocryptfsChecked(app.helper_check, outdated()));
    assert!(!app.installing_helper && !app.helper_auto_tried);
    // Setting up starts it while they choose, without reopening the setup after.
    app.modal = Some(Modal::BrowserSetup(Guide::Choose));
    let _ = app.auto_update_gocryptfs();
    assert!(app.installing_helper && app.helper_updating && app.helper_auto_tried);
    // Once a run: a failed download (offline) isn't retried on its own.
    let _ = app.update(Msg::GocryptfsInstalled(Err("offline".into())));
    assert!(!app.installing_helper && app.helper_status.contains("offline"));
    let _ = app.update(Msg::GocryptfsChecked(app.helper_check, outdated()));
    assert!(!app.installing_helper);
    // Someone with encrypted folders gets it at the startup check.
    app.modal = None;
    app.helper_auto_tried = false;
    app.count = Ok(1);
    let _ = app.update(Msg::GocryptfsChecked(app.helper_check, outdated()));
    assert!(app.installing_helper && app.helper_status.contains("Updating"));
    let _ = app.update(Msg::GocryptfsInstalled(Ok("Installed".into())));
    assert!(app.modal.is_none(), "an update never opens the setup");
    // A copy refused as unsafe is left to the person, as is an up-to-date one.
    app.helper_auto_tried = false;
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Refused {
            reason: "Unsafe vault executable: /x/gocryptfs".into(),
            can_install: true,
        },
    ));
    assert!(!app.installing_helper);
    let _ = app.update(Msg::GocryptfsChecked(
        app.helper_check,
        vault::GocryptfsStatus::Ready {
            path: PathBuf::from("/x/gocryptfs"),
            version: Some(pinned),
            update_available: None,
        },
    ));
    assert!(!app.installing_helper);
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

    // The setup: what it is, then the password.
    let _ = app.update(Msg::PhoneSetup);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Start))
    ));
    let _ = app.update(Msg::PhoneStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Password))
    ));
    let _ = app.update(Msg::PhoneStepBack);
    assert!(matches!(
        app.modal,
        Some(Modal::PhoneSetup(PhoneStep::Start))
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
    // Checked against the folders before the phone saves anything.
    assert!(app.busy && app.phone.is_none());
    let _ = app.update(Msg::PhonePassChecked(Err("Wrong password.".into())));
    assert!(!app.busy && app.phone.is_none() && app.pass.is_empty());
    assert_eq!(app.error, "Wrong password.");
    let _ = app.update(Msg::Pass("correct horse".into()));
    let _ = app.update(Msg::Confirm);
    let _ = app.update(Msg::PhonePassChecked(Ok(())));
    assert!(!app.busy);
    let run_id = app.phone.as_ref().expect("phone pairing started").id;
    assert_eq!(
        app.phone.as_ref().unwrap().stage,
        sauron::phone::Stage::Preparing
    );
    assert!(app.error.is_empty());

    // Events for a stale or wrong run id are ignored.
    let _ = app.update(Msg::PhoneEvent(
        run_id + 99,
        Event::Stage(sauron::phone::Stage::Approve),
    ));
    let _ = app.update(Msg::PhoneEvent(
        run_id + 99,
        Event::Paired(Err("stale failure".into())),
    ));
    let run = app.phone.as_ref().unwrap();
    assert!(run.stage == sauron::phone::Stage::Preparing && run.failed.is_none());
    assert!(app.error.is_empty());

    // Progress events for the active run update the code and the stage.
    let _ = app.update(Msg::PhoneEvent(
        run_id,
        Event::Qr("FIDO:/1234567890".into()),
    ));
    assert_eq!(app.phone.as_ref().unwrap().stage, sauron::phone::Stage::Qr);
    let _ = app.update(Msg::PhoneEvent(
        run_id,
        Event::Stage(sauron::phone::Stage::Connecting),
    ));
    assert!(app.phone.as_ref().unwrap().qr.is_some());
    assert_eq!(
        app.phone.as_ref().unwrap().stage,
        sauron::phone::Stage::Connecting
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
    app.unlock_pending_how = None;

    // Approved while something else is under way (a browser locking), it
    // only fills the password in: nothing opens, and nothing says it does.
    let _ = app.update(Msg::Open(Mode::Decrypt));
    let _ = app.update(Msg::PhoneUse(PhoneFill::Pass));
    let id = app.phone.as_ref().unwrap().id;
    app.busy = true;
    let _ = app.update(Msg::PhoneEvent(
        id,
        Event::Secret(Ok(Zeroizing::new(secret))),
    ));
    assert_eq!(&*app.pass, "correct horse");
    assert_eq!(app.unlock_pending_how, None);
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
        Some(Modal::PhoneSetup(PhoneStep::Start))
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
    // item, and says which one opened.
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
    assert_eq!(app.notice, "Documents is open.");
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
    assert!(!app.busy && app.error == "Enter your folder password.");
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

    // A browser asked for while another operation runs waits for its end,
    // then prompts for its own folders only (without opening everything).
    app.pending_browser = None;
    app.busy = true;
    let _ = app.update(Msg::OpenBrowser("zen".into(), Vec::new()));
    app.unlock_only = Some(("Documents".into(), vec![docs.clone()]));
    let _ = app.update(Msg::Done(Ok(VaultOutcome {
        decrypted: true,
        ..Default::default()
    })));
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(app.unlock_only, Some(("Zen".into(), vec![zen.clone()])));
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
        resume_id: None,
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
    assert!(!app.busy && app.error == "Enter your folder password.");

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
    assert!(!app.busy && app.error == "Enter your folder password.");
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

    // Encrypting Beta goes through the guided setup too, never the old
    // folder-and-password sheet, and nothing starts until it's run.
    let _ = app.update(Msg::Open(Mode::Encrypt));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    assert_eq!(app.guide_folders, vec![beta.clone()]);
    assert!(!app.busy);
    app.next();

    // With everything on the list encrypted, protecting another one is
    // still the guided setup, not the Lock sheet.
    app.c.encrypt_dirs.retain(|d| d != &beta);
    let _ = app.update(Msg::Open(Mode::Encrypt));
    assert!(matches!(app.modal, Some(Modal::BrowserSetup(_))));
    app.next();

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

    // Done: said once at the bottom of the page, and the badge is back.
    let _ = app.update(Msg::ItemLocked(
        "Documents".into(),
        vec![docs.clone()],
        Ok(()),
    ));
    assert!(!app.busy && app.locking.is_empty() && app.banner.is_none());
    assert_eq!(app.notice, "Documents is locked.");
    assert!(app.said.as_ref().is_some_and(|said| !said.bad));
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
        folders: Vec::new(),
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
        folders: Vec::new(),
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
fn a_browser_whose_encrypted_data_was_deleted_can_be_reset() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = home_app("orphaned-browser");
    let chrome = home.join(".config/google-chrome");
    let docs = home.join("Docs");
    for dir in [&chrome, &docs] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    app.c.encrypt_dirs = vec![chrome.clone(), docs.clone()];
    let offered = |app: &App, dir: &std::path::PathBuf| matches!(&app.modal, Some(Modal::StartFresh(_, dirs)) if dirs == std::slice::from_ref(dir));
    app.tab = Tab::Vault;
    for pick in [
        VaultPick::Browser("chrome"),
        VaultPick::Folder(docs.clone()),
    ] {
        app.vault_selected = Some(pick);
        let _ = app.view();
    }
    // Its button, opening it, and taking the folder off the list all offer it.
    let _ = app.update(Msg::UnprotectItem("Chrome".into(), vec![chrome.clone()]));
    assert!(offered(&app, &chrome));
    let _ = app.view();
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    assert!(offered(&app, &chrome));
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::Remove(1));
    assert!(offered(&app, &docs));
    assert_eq!(
        app.c.encrypt_dirs.len(),
        2,
        "not dropped while still closed"
    );
    let _ = app.update(Msg::Close);
    // Confirmed for the browser alone.
    let _ = app.update(Msg::UnprotectItem("Chrome".into(), vec![chrome.clone()]));
    let _ = app.update(Msg::Confirm);
    assert!(app.busy);
    let result = vault::start_fresh(&app.p, std::slice::from_ref(&chrome));
    let _ = app.update(Msg::StartedFresh(
        "Chrome".into(),
        vec![chrome.clone()],
        result,
    ));
    assert!(!app.busy && app.modal.is_none());
    std::fs::write(chrome.join("Local State"), "{}").unwrap();
    assert_eq!(app.c.encrypt_dirs, vec![docs.clone()]);
    assert_eq!(
        Config::load(&app.p).unwrap().encrypt_dirs,
        vec![docs.clone()]
    );
    std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(0o700)).unwrap();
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
fn the_browser_lock_question_waits_for_the_popup_on_screen() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("sg-lock-waits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let paths = AppPaths::from_home(home.clone());
    let chrome = sauron::browsers::BROWSERS
        .iter()
        .find(|b| b.id == "chrome")
        .unwrap();
    let profile = chrome.profile_dir(&home);
    std::fs::create_dir_all(&profile).unwrap();
    let here = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    symlink(
        format!("not-{}.example-4242", here.trim()),
        profile.join("SingletonLock"),
    )
    .unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.open(Modal::RemoveAll);

    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    assert!(
        matches!(app.modal, Some(Modal::RemoveAll)),
        "the popup on screen stays"
    );
    // Asked once it closes.
    let _ = app.update(Msg::Close);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserLockedElsewhere(ref id, _, _)) if id == "chrome"
    ));
    // And only once.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

/// A Chrome profile in a fresh home whose lock names another computer.
fn chrome_locked_elsewhere(name: &str) -> (std::path::PathBuf, std::path::PathBuf, App) {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let paths = AppPaths::from_home(home.clone());
    let chrome = sauron::browsers::BROWSERS
        .iter()
        .find(|b| b.id == "chrome")
        .unwrap();
    let profile = chrome.profile_dir(&home);
    std::fs::create_dir_all(&profile).unwrap();
    let here = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    let lock = profile.join("SingletonLock");
    symlink(format!("not-{}.example-4242", here.trim()), &lock).unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));
    app.modal = None;
    (home, lock, app)
}

#[test]
fn a_second_launcher_click_never_queues_the_lock_question_twice() {
    let (home, lock, mut app) = chrome_locked_elsewhere("sg-lock-twice");
    // Clicked twice, because the window was behind another.
    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserLockedElsewhere(ref id, _, _)) if id == "chrome"
    ));
    // Cancel: the same question doesn't come back.
    let _ = app.update(Msg::Close);
    assert!(
        app.modal.is_none(),
        "the same question was asked a second time"
    );
    assert!(std::fs::symlink_metadata(&lock).is_ok());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_waiting_lock_question_is_dropped_once_it_stops_being_true() {
    let (home, lock, mut app) = chrome_locked_elsewhere("sg-lock-stale");
    app.open(Modal::RemoveAll);
    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    assert!(app.pending_lock_ask.is_some());
    // The browser closed on the other computer meanwhile.
    std::fs::remove_file(&lock).unwrap();
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none(), "asked about a lock that is gone");
    assert!(app.pending_lock_ask.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn asking_the_lock_question_directly_drops_a_waiting_copy() {
    let (home, _lock, mut app) = chrome_locked_elsewhere("sg-lock-direct");
    app.open(Modal::RemoveAll);
    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    assert!(app.pending_lock_ask.is_some());
    // That popup closed some way that doesn't show what waits.
    app.modal = None;
    let _ = app.update(Msg::OpenBrowser("chrome".into(), Vec::new()));
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserLockedElsewhere(ref id, _, _)) if id == "chrome"
    ));
    assert!(app.pending_lock_ask.is_none());
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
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

#[test]
fn esc_on_forget_face_and_folder_warning_goes_back_like_cancel() {
    let home = std::env::temp_dir().join(format!(
        "sauron-esc-back-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Vault));

    app.open(Modal::ForgetFace);
    app.busy = true;
    let _ = app.update(Msg::Close);
    assert!(matches!(app.modal, Some(Modal::ForgetFace)));
    app.busy = false;
    let _ = app.update(Msg::Close);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));

    app.open(Modal::WarnAddFolder(home.join(".ssh"), vec![]));
    app.busy = true;
    let _ = app.update(Msg::Close);
    assert!(matches!(app.modal, Some(Modal::WarnAddFolder(..))));
    app.busy = false;
    let _ = app.update(Msg::Close);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_folder_emptied_by_a_move_cut_short_is_named_at_the_start_with_its_backup() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::DirBuilderExt;
    let private = |dir: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .unwrap();
    };
    let home = std::env::temp_dir().join(format!("sg-cut-short-{}", std::process::id()));
    let mut p = AppPaths::from_home(home.clone());
    p.local_disk = home.join("goinfre");
    let kept = p.local_disk.join("sauron-backups/Notes-1");
    private(&kept);
    std::fs::write(kept.join("thesis"), b"two years of work").unwrap();
    // Deleted too, as it looked empty.
    let notes = home.join("Notes");
    let name = notes.as_os_str().as_encoded_bytes();
    let note = p
        .vault_dir
        .join(format!(".move-sg-{:x}", Sha256::digest(name)));
    private(&note);
    std::fs::write(note.join("path"), name).unwrap();
    std::fs::write(
        note.join("backup-path"),
        kept.as_os_str().as_encoded_bytes(),
    )
    .unwrap();

    let start = |listed: &[PathBuf]| {
        let config = Config {
            encrypt_dirs: listed.to_vec(),
            ..Config::default()
        };
        App::new((p.clone(), config, Tab::Home)).0
    };
    let mut app = start(&[]);
    let place = kept.to_str().unwrap();
    assert!(app.notice.contains(place) && app.notice.contains("Notes"));
    let _ = app.update(Msg::BackupReminder);
    assert!(app.feed[0].text.contains(place));
    // The setup has it chosen already, and back in its place.
    let _ = app.update(Msg::BrowserGuide(None));
    assert_eq!(app.guide_folders, std::slice::from_ref(&notes));
    assert!(notes.is_dir());
    assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 1);
    // The same when it's on the list already.
    std::fs::remove_dir(&notes).unwrap();
    let mut app = start(std::slice::from_ref(&notes));
    let _ = app.update(Msg::BrowserGuide(None));
    assert_eq!(app.guide_folders, std::slice::from_ref(&notes));
    assert!(notes.is_dir());

    // On another computer: only where to go.
    std::fs::rename(&p.local_disk, home.join("elsewhere")).unwrap();
    std::fs::write(note.join("computer"), "c1r2p3").unwrap();
    let mut app = start(&[]);
    assert!(app.notice.contains("Log in there") && app.notice.contains("c1r2p3"));
    let _ = app.update(Msg::BrowserGuide(None));
    assert!(app.guide_folders.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_browser_asked_for_while_sauron_is_busy_is_asked_about_after() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = calm_app("browser-waits");
    let (zen, docs) = (home.join(".zen"), home.join("Documents"));
    let private = std::fs::Permissions::from_mode(0o700);
    std::fs::create_dir_all(&app.p.vault_dir).unwrap();
    std::fs::set_permissions(&app.p.vault_dir, private).unwrap();
    std::fs::create_dir(&zen).unwrap();
    let path = zen.as_os_str().as_encoded_bytes();
    let store = format!("sg-{:x}", sha2::Sha256::digest(path));
    let store = app.p.vault_dir.join(store);
    std::fs::create_dir_all(store.join("cipher")).unwrap();
    std::fs::write(store.join("path"), path).unwrap();
    std::fs::write(store.join("mount-id"), "1:1").unwrap();
    std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();

    let asked = |app: &App| {
        matches!(app.modal, Some(Modal::Pass(Mode::Decrypt)))
            && app.unlock_only == Some(("Zen".into(), vec![zen.clone()]))
    };
    let link = vec!["https://intra.42.fr".to_string()];
    let click = || Msg::OpenBrowser("zen".into(), link.clone());
    // Whatever was running, and however it ended.
    for ended in [
        Msg::BrowserLocked(zen.clone(), Ok(())),
        Msg::ItemLocked("Documents".into(), vec![docs.clone()], Ok(())),
        Msg::Done(Err("No".into())),
        Msg::PhoneForgotten(Err("No".into())),
    ] {
        let said = format!("{ended:?}");
        app.busy = true;
        app.locking = vec![zen.clone()];
        let _ = app.update(click());
        assert!(app.modal.is_none(), "{said}");
        assert_eq!(app.notice, "Zen Browser opens once its data is locked.");
        let _ = app.update(ended);
        assert!(asked(&app), "{said}");
        assert_eq!(app.pending_browser, Some(("zen".into(), link.clone())));
        // Asked once: Cancel is the end of it.
        let _ = app.update(Msg::Close);
        assert!(app.modal.is_none() && app.pending_browser.is_none());
        let _ = app.update(Msg::Tick);
        assert!(app.modal.is_none(), "{said}");
    }
    // Clicked twice while its unlock runs: that's one request. Another link
    // waits for it, and goes with it on Cancel.
    let _ = app.update(click());
    assert!(asked(&app));
    app.busy = true;
    let _ = app.update(click());
    assert!(app.waiting_browser.is_empty());
    let _ = app.update(Msg::OpenBrowser("zen".into(), Vec::new()));
    assert!(!app.waiting_browser.is_empty());
    app.busy = false;
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none() && app.waiting_browser.is_empty());
    // One left over from an unlock that never started doesn't count as asked.
    app.pending_browser = Some(("zen".into(), link.clone()));
    app.busy = true;
    let _ = app.update(click());
    assert!(app.waiting_browser.pop_front().is_some());
    app.pending_browser = None;
    app.busy = false;
    // A popup on screen isn't pushed aside: once it closes.
    app.open(Modal::RemoveAll);
    app.busy = true;
    let _ = app.update(click());
    let _ = app.update(Msg::BrowserLocked(zen.clone(), Ok(())));
    assert!(matches!(app.modal, Some(Modal::RemoveAll)));
    let _ = app.update(Msg::Close);
    assert!(asked(&app));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn a_browser_never_starts_while_the_vault_locks_it() {
    use std::{cell::Cell, os::fd::AsRawFd};
    let v = RealVault::new("locking", &[".zen"]);
    let zen = v.home.join(".zen");
    let started = v.home.join("started");
    v.fake_zen(&format!(
        "exec 9>>'{}/p/places.sqlite'\ntouch '{}'\nexec sleep 30",
        zen.display(),
        started.display()
    ));
    let browser = sauron::browsers::BROWSERS
        .iter()
        .find(|b| b.id == "zen")
        .unwrap();
    let asked = Cell::new(0);
    let click = |running: bool| {
        crate::open_browser_with(&v.p, browser, &[], || {
            asked.set(asked.get() + 1);
            running
        })
    };
    // Its data is open, but a vault operation holds the lock.
    let work = std::fs::File::open(&v.p.vault_dir).unwrap();
    // SAFETY: a plain lock on a file this test holds open.
    let locked = unsafe { libc::flock(work.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(locked, 0);
    assert!(click(true).is_some());
    assert_eq!(asked.get(), 1, "the running Sauron takes it");
    assert!(!started.exists());
    // No Sauron to ask: it waits for the end, then opens it.
    let work = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(work);
    });
    assert!(click(false).is_some());
    assert!(work.is_finished(), "it waited");
    let users = || sauron::browsers::users_of(std::path::Path::new("/proc"), &zen);
    let until = Instant::now() + Duration::from_secs(10);
    while !(started.exists() && !users().is_empty()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(started.exists());

    // Opened again just as its lock began: nothing went wrong, so no banner.
    let mut app = v.app();
    app.busy = true;
    let busy = "failed to unmount: Device or resource busy".to_string();
    let _ = app.update(Msg::BrowserLocked(zen.clone(), Err(busy)));
    assert!(!app.busy && app.banner.is_none());
    sauron::browsers::close(&users());
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn the_phone_only_fills_the_password_in_face_unlock_settings() {
    use sauron::phone::Event;
    let v = RealVault::new("phone-fills", &["Docs"]);
    let (salt, secret) = ([3u8; 32], [7u8; 32]);
    vault::phone::set_up(&v.p, "right", b"cred", salt, &secret).unwrap();
    std::fs::create_dir_all(&v.p.face_dir).unwrap();
    std::fs::write(v.p.face_dir.join("enrolled"), "").unwrap();
    let mut app = v.app();
    let _ = app.update(Msg::FaceSettings);
    let _ = app.update(Msg::FaceForget);
    assert!(!app.busy && app.error == "Enter your folder password.");
    let _ = app.update(Msg::PhoneUse(PhoneFill::Pass));
    let id = app.phone.as_ref().expect("asked the phone").id;
    let answer = Event::Secret(Ok(Zeroizing::new(secret)));
    let _ = app.update(Msg::PhoneEvent(id, answer));
    assert!(!app.busy && app.halo.is_none(), "the camera stays off");
    assert_eq!(*app.pass, *"right");
    // The person's own button then does what it says.
    let _ = app.update(Msg::FaceForget);
    assert!(app.busy && app.halo.is_none() && app.pass.is_empty());
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn the_password_is_checked_before_a_phone_is_paired() {
    let v = RealVault::new("phone-check", &["Docs"]);
    let wrong = vault::phone::check_password(&v.p, "wrong").unwrap_err();
    assert!(wrong.contains("password"), "{wrong}");
    assert_eq!(vault::phone::check_password(&v.p, "right"), Ok(()));
    assert!(!vault::phone::enrolled(&v.p), "nothing is saved yet");
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn each_folder_says_how_it_was_opened_itself() {
    let v = RealVault::new("opened-how", &["Alpha", "Beta"]);
    let (alpha, beta) = (v.home.join("Alpha"), v.home.join("Beta"));
    let dirs = [alpha.clone(), beta.clone()];
    let pw = || Zeroizing::new("right".to_owned());
    let lock = || vault::execute(&v.p, Mode::Encrypt, &dirs, pw(), None).unwrap();
    // A new vault is open: closed before Sauron starts.
    lock();
    let start = || {
        let mut app = v.app();
        app.helper_ready = true;
        app.refresh_vault();
        app
    };
    let said = |app: &mut App, dir: &PathBuf| {
        let _ = app.update(Msg::SelectVault(VaultPick::Folder(dir.clone())));
        // It's behind "More", and only while it's open.
        app.vault_more = true;
        let texts = window_texts(app, WINDOW);
        let i = texts.iter().position(|t| t == "Opened with");
        i.map_or_else(String::new, |i| texts[i + 1].clone())
    };
    let never = "";
    let mut app = start();
    assert_eq!(said(&mut app, &alpha), never);
    // Alpha alone, by each way in: Beta was never opened.
    for (how, words) in [
        (UnlockHow::Password, "Your password"),
        (UnlockHow::Phone, "Your phone"),
    ] {
        app.unlock_pending_how = Some(how);
        let done = vault::unlock_only(&v.p, std::slice::from_ref(&alpha), pw(), None);
        let _ = app.update(Msg::Done(done.map_err(|e| e.to_string())));
        assert_eq!(said(&mut app, &alpha), words);
        assert_eq!(said(&mut app, &beta), never);
        if how == UnlockHow::Password {
            lock();
            app.refresh_vault();
            assert_eq!(said(&mut app, &alpha), never, "locked again");
        }
    }
    // Then everything, with the face: Alpha was open already.
    app.unlock_pending_how = Some(UnlockHow::Face);
    let done = vault::execute(&v.p, Mode::Decrypt, &dirs, pw(), None);
    let _ = app.update(Msg::Done(done.map_err(|e| e.to_string())));
    assert_eq!(said(&mut app, &alpha), "Your phone");
    assert_eq!(said(&mut app, &beta), "Your face");
    assert_eq!(app.last_opened_how, Some(UnlockHow::Face), "Home's own");
    // Locked, then opened outside this window: the last way in isn't said.
    lock();
    app.refresh_vault();
    vault::unlock_only(&v.p, std::slice::from_ref(&alpha), pw(), None).unwrap();
    app.refresh_vault();
    assert_eq!(said(&mut app, &alpha), never);
    lock();
    // Started anew, it doesn't know.
    let mut app = start();
    assert_eq!(said(&mut app, &alpha), never);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn locking_everything_goes_on_once_its_programs_have_closed() {
    let v = RealVault::new("lock-all-after", &["Alpha", "Beta"]);
    let mut app = v.app();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let _on = runtime.enter();
    let alpha = v.home.join("Alpha");
    let mut inside = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(&alpha)
        .spawn()
        .unwrap();
    let _ = app.update(Msg::LockAll);
    assert!(matches!(app.modal, Some(Modal::LockAll)) && !app.busy);
    assert_eq!(app.ask.users[0].0, alpha);
    // Asked to close, and only then.
    assert!(inside.try_wait().unwrap().is_none());
    let _ = app.update(Msg::Confirm);
    assert!(!inside.wait().unwrap().success());
    // A browser that closed too is still locking by itself: it waits.
    app.busy = true;
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(matches!(app.modal, Some(Modal::LockAll)));
    // Then everything locks, and an alert that came meanwhile isn't lost.
    app.busy = false;
    (app.c.auto_alert_modal, app.alert_window_failed) = (true, true);
    app.pending.push_back(Modal::PhoneForget);
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(app.busy && app.modal.is_none());
    assert_eq!(app.pending.len(), 1);
}

#[test]
fn two_browsers_asked_for_while_sauron_is_busy_both_open() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = calm_app("browsers-wait");
    std::fs::create_dir_all(&app.p.vault_dir).unwrap();
    std::fs::set_permissions(&app.p.vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let zen = home.join(".zen");
    for profile in [zen.clone(), home.join(".config/google-chrome")] {
        std::fs::create_dir_all(&profile).unwrap();
        let path = profile.as_os_str().as_encoded_bytes();
        let store = format!("sg-{:x}", sha2::Sha256::digest(path));
        let store = app.p.vault_dir.join(store);
        std::fs::create_dir_all(store.join("cipher")).unwrap();
        std::fs::write(store.join("path"), path).unwrap();
        std::fs::write(store.join("mount-id"), "1:1").unwrap();
        std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();
    }
    app.busy = true;
    app.locking = vec![zen.clone()];
    for id in ["zen", "chrome"] {
        let _ = app.update(Msg::OpenBrowser(id.into(), vec![format!("https://{id}")]));
    }
    let _ = app.update(Msg::BrowserLocked(zen, Ok(())));
    let mut asked = Vec::new();
    for _ in 0..3 {
        asked.extend(app.pending_browser.clone().map(|(id, _)| id));
        let _ = app.update(Msg::Close);
        let _ = app.update(Msg::Tick);
    }
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(asked, ["zen", "chrome"]);
}
