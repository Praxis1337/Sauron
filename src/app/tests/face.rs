//! Face unlock in the app: cancelling the model download, and the picture
//! "Was this you?" shows.

use super::*;

#[test]
fn the_model_download_can_be_cancelled() {
    let (mut app, home) = calm_app("face-cancel");
    let _ = app.update(Msg::FaceSetup);
    let _ = app.update(Msg::SetupNext);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Download))) && app.busy);
    // Cancel works while it downloads: the setup closes at once.
    let _ = app.view();
    let _ = app.update(Msg::CancelFaceDownload);
    assert!(app.modal.is_none());
    // Busy until the download has really stopped, so another can't start
    // over the same file; then nothing is shown about the cancel.
    let _ = app.update(Msg::FaceSetup);
    assert!(app.modal.is_none());
    let _ = app.update(Msg::ModelsReady(
        Err(sauron::face::models::CANCELLED.into()),
    ));
    assert!(!app.busy && app.modal.is_none() && app.error.is_empty());
    // Elsewhere it does nothing.
    app.open(Modal::FaceSettings);
    let _ = app.update(Msg::CancelFaceDownload);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_picture_goes_with_the_question() {
    let (mut app, home) = calm_app("face-picture");
    // A picture left from a question that is no longer open is dropped on
    // the next tick.
    app.look_picture = Some(iced::widget::image::Handle::from_rgba(
        1,
        1,
        vec![9, 9, 9, 255],
    ));
    app.open(Modal::LearnLook);
    let _ = app.view();
    app.next();
    let _ = app.update(Msg::Tick);
    assert!(app.look_picture.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_picture_shown_is_the_one_wiped_not_a_copy() {
    // "Was this you?" shows the camera's picture itself: a copy made for
    // iced would be freed without being wiped.
    let shot = sauron::face::preview::Preview {
        size: 1,
        rgba: vec![9, 9, 9, 255],
    };
    let at = shot.rgba.as_ptr();
    let iced::widget::image::Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = super::super::face_phone::shown(shot)
    else {
        panic!("an RGBA picture");
    };
    assert_eq!((width, height), (1, 1));
    assert_eq!(pixels.as_ptr(), at);
    assert_eq!(&pixels[..], [9, 9, 9, 255]);
}

/// The Vault page's card: only for a face enrolled with the older models,
/// until it's done again or put off for good.
#[test]
fn an_old_face_is_asked_to_enroll_again_once() {
    let (mut app, home) = calm_app("face-again");
    assert!(!app.face_old, "nobody enrolled");
    std::fs::create_dir_all(&app.p.face_dir).unwrap();
    let marker = app.p.face_dir.join("enrolled");
    std::fs::write(&marker, "").unwrap();
    app.refresh_face();
    assert!(app.face_old && app.face_enrolled);
    app.tab = Tab::Vault;
    let _ = app.view();

    // The new models are here: the old face goes first, with the password.
    app.face_again = true;
    app.busy = true;
    app.modal = Some(Modal::FaceSetup(Setup::Download));
    let _ = app.update(Msg::ModelsReady(Ok(())));
    assert!(matches!(app.modal, Some(Modal::ForgetFace)));
    let _ = app.view();
    assert!(marker.exists(), "nothing is forgotten yet");
    // Cancel: back to the page, and the old face still works.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none() && !app.face_again && app.face_enrolled);

    // It couldn't be forgotten: the sheet stays, and says why.
    app.face_again = true;
    app.open(Modal::ForgetFace);
    assert!(app.face_again, "still the same thing");
    let _ = app.update(Msg::FaceProfileChanged(Err("No".into())));
    assert!(matches!(app.modal, Some(Modal::ForgetFace)));
    // Forgotten: on to the guided enrolment (its models may be missing here).
    std::fs::remove_file(&marker).unwrap();
    app.busy = true;
    let _ = app.update(Msg::FaceProfileChanged(Ok(())));
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Enroll))));
    assert!(!app.face_enrolled && !app.face_old);

    // Another sheet, later, is no longer about enrolling again.
    app.busy = false;
    app.open(Modal::FaceSettings);
    assert!(!app.face_again);
    let _ = app.update(Msg::FaceAgainLater);
    assert!(Config::load(&app.p).unwrap().face_again_dismissed);
    std::fs::remove_dir_all(home).unwrap();
}

/// The unlock sheet with a face check running, in the window in front.
fn looking(name: &str) -> (App, std::path::PathBuf) {
    let (mut app, home) = home_app(name);
    app.focused = true;
    app.tab = Tab::Vault;
    app.open(Modal::Pass(Mode::Decrypt));
    app.face_enrolled = true;
    app.busy = true;
    app.unlock_pending_how = Some(UnlockHow::Face);
    app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
    (app, home)
}

fn opened() -> Msg {
    Msg::Done(Ok(vault::VaultOutcome {
        decrypted: true,
        ..Default::default()
    }))
}

#[test]
fn a_face_unlock_shows_it_worked_without_holding_anything_up() {
    let (mut app, home) = looking("face-done");
    assert!(app.face_alone(app.modal.as_ref().unwrap()));
    let _ = app.view();
    let _ = app.update(opened());
    // The app has moved on; only the picture of the sheet is still there.
    assert!(app.modal.is_none() && !app.busy && app.halo.is_none());
    assert!(app.face_done.is_some() && app.animating());
    let _ = app.view();
    // A click or Esc sends it off, not what's behind it, and so does
    // anything that opens.
    app.tab = Tab::Share;
    app.share.pin_target = Some(sauron::share::PeerInfo {
        host: "c1r1p1".into(),
        user: "peer".into(),
        ip: std::net::IpAddr::from([127, 0, 0, 1]),
        tcp_port: 1,
        relation: "same row".into(),
        receiving: true,
    });
    let _ = app.update(Msg::Close);
    assert!(app.face_done.is_none() && app.share.pin_target.is_some());
    app.share.pin_target = None;
    app.tab = Tab::Vault;
    for open in [Msg::FaceSettings, Msg::PaletteOpen] {
        app.face_opened(Some((halo::Kind::Looking, Instant::now())), None);
        assert!(app.face_done.is_some());
        let _ = app.update(open);
        assert!(app.face_done.is_none());
        app.palette = None;
        app.next();
    }
    // By itself, once it has had its moment.
    let long_ago = Instant::now().checked_sub(Duration::from_secs(4)).unwrap();
    app.face_done = Some(halo::Leaving::new(long_ago, None, None, long_ago));
    let _ = app.update(Msg::Frame);
    assert!(app.face_done.is_none());
    // Not in a window that isn't in front, nor with Reduce motion.
    app.focused = false;
    app.face_opened(Some((halo::Kind::Matched, Instant::now())), None);
    assert!(app.face_done.is_none());
    app.focused = true;
    app.system_calm = true;
    app.face_opened(Some((halo::Kind::Matched, Instant::now())), None);
    assert!(app.face_done.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_password_unlock_has_no_face_to_show() {
    let (mut app, home) = looking("face-not");
    app.halo = None;
    app.unlock_pending_how = None;
    let _ = app.update(opened());
    assert!(app.modal.is_none() && app.face_done.is_none());
    // Nor one typed after a face check that failed.
    let not_saved = vault::face::PASSWORD_NOT_SAVED;
    app.open(Modal::Pass(Mode::Decrypt));
    app.busy = true;
    app.unlock_pending_how = Some(UnlockHow::Face);
    app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
    let _ = app.update(Msg::Done(Err(not_saved.into())));
    assert!(app.halo.is_some() && app.error == not_saved);
    let _ = app.update(Msg::Confirm);
    assert!(app.halo.is_none() && !app.error.is_empty());
    assert!(
        !app.face_alone(app.modal.as_ref().unwrap()),
        "the field stays"
    );
    app.set_halo(halo::Kind::Failed, FaceCheck::Unlock);
    app.busy = true;
    let _ = app.update(opened());
    assert!(app.modal.is_none() && app.face_done.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_password_can_be_used_while_the_camera_looks() {
    let (mut app, home) = looking("face-password");
    let _ = app.update(Msg::FaceUsePassword);
    assert!(app.halo.is_none() && app.face_stopping);
    assert!(app.busy, "until the camera has stopped");
    let _ = app.view();
    // No second check, and no unlock, starts over the one ending.
    let _ = app.update(Msg::FaceUnlock);
    let _ = app.update(Msg::Pass("folder".into()));
    assert!(app.halo.is_none() && *app.pass == *"folder");
    let _ = app.update(Msg::Done(Err(vault::face::STOPPED.into())));
    assert!(!app.busy && !app.face_stopping && app.error.is_empty());
    assert!(matches!(app.modal, Some(Modal::Pass(Mode::Decrypt))));
    assert_eq!(*app.pass, *"folder", "what was typed stays");
    // Sent before the camera had stopped: it goes ahead right after.
    for sent in [true, false] {
        app.busy = true;
        app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
        let _ = app.update(Msg::FaceUsePassword);
        let _ = app.update(Msg::Pass("folder".into()));
        let _ = app.update(Msg::Confirm);
        assert!(app.confirm_waiting && app.busy);
        let _ = app.view();
        if !sent {
            // Changed again since: that wasn't sent.
            let _ = app.update(Msg::Pass("folders".into()));
        }
        let _ = app.update(Msg::Done(Err(vault::face::STOPPED.into())));
        assert!(!app.confirm_waiting && !app.face_stopping);
        assert_eq!(app.busy, sent, "{}", app.error);
        app.busy = false;
    }
    // The try that used up the last one says so.
    app.busy = true;
    app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
    let _ = app.update(Msg::FaceUsePassword);
    let last = format!("{} {}", vault::face::STOPPED, vault::face::PAUSED);
    let _ = app.update(Msg::Done(Err(last)));
    assert_eq!(app.error, vault::face::PAUSED);
    // Recognised already: too late to give it up.
    app.busy = true;
    app.set_halo(halo::Kind::Matched, FaceCheck::Unlock);
    let _ = app.update(Msg::FaceUsePassword);
    assert!(app.halo.is_some() && !app.face_stopping);
    vault::face::allow_looking();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_failed_face_check_says_why_and_leads_to_the_password() {
    let (mut app, home) = looking("face-failed");
    let _ = app.update(Msg::Done(Err(vault::face::NO_MATCH.into())));
    assert!(matches!(app.halo, Some((halo::Kind::Failed, ..))));
    assert!(matches!(app.halo_from, Some((halo::Kind::Looking, _))));
    let m = app.modal.take().unwrap();
    assert!(app.face_alone(&m));
    // Errors the form has a button for show in the form.
    app.error = vault::face::PASSWORD_NOT_SAVED.into();
    assert!(!app.face_alone(&m));
    app.error = format!("{} {}", vault::face::NO_MATCH, vault::face::PAUSED);
    assert!(app.face_alone(&m) && app.face_paused());
    app.modal = Some(m);
    let _ = app.view();
    let _ = app.update(Msg::FaceUsePassword);
    assert!(app.halo.is_none() && app.error == vault::face::PAUSED);
    let _ = app.view();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_setup_can_be_left_while_its_camera_runs() {
    let (mut app, home) = home_app("face-leave");
    let _ = app.update(Msg::FaceSetup);
    let _ = app.update(Msg::FaceFacts);
    assert!(app.face_facts);
    let _ = app.view();
    for (step, purpose) in [
        (Setup::Enroll, FaceCheck::Enroll),
        (Setup::Password, FaceCheck::Enable),
    ] {
        app.open(Modal::FaceSetup(step));
        assert!(!app.face_facts, "for the next time it opens");
        app.busy = true;
        app.set_halo(halo::Kind::Looking, purpose);
        let _ = app.view();
        let _ = app.update(Msg::FaceStop);
        assert!(app.modal.is_none() && app.busy && app.face_stopping);
        // Another sheet waits as usual; the folder password can be sent.
        app.open(Modal::DeleteBackup(home.join("backup")));
        assert!(!app.password_can_wait());
        app.open(Modal::Pass(Mode::Decrypt));
        let _ = app.update(Msg::Pass("folder".into()));
        let _ = app.update(Msg::Confirm);
        assert!(app.confirm_waiting);
        let _ = app.view();
        let why = vault::face::STOPPED.to_string();
        let _ = app.update(match step {
            Setup::Enroll => Msg::FaceProfileChanged(Err(why)),
            _ => Msg::FaceConfigured(Err(why)),
        });
        assert!(!app.face_stopping && !app.confirm_waiting && app.halo.is_none());
        assert!(app.busy, "the password went ahead: {}", app.error);
        app.busy = false;
        app.modal = None;
    }
    vault::face::allow_looking();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn every_face_step_draws_in_every_state() {
    for calm in [false, true] {
        let (mut app, home) = if calm {
            calm_app("face-views-calm")
        } else {
            home_app("face-views")
        };
        let kinds = [
            halo::Kind::Looking,
            halo::Kind::Hidden,
            halo::Kind::Matched,
            halo::Kind::Failed,
        ];
        let steps = [
            Setup::Intro,
            Setup::Download,
            Setup::Enroll,
            Setup::Password,
            Setup::Done,
        ];
        for step in steps {
            app.open(Modal::FaceSetup(step));
            let _ = app.view();
        }
        for (modal, purpose) in [
            (Modal::FaceSetup(Setup::Enroll), FaceCheck::Enroll),
            (Modal::FaceSetup(Setup::Password), FaceCheck::Enable),
            (Modal::FaceSettings, FaceCheck::Enroll),
            (Modal::FaceSettings, FaceCheck::Enable),
            (Modal::Pass(Mode::Decrypt), FaceCheck::Unlock),
        ] {
            app.open(modal);
            app.face_enrolled = true;
            for kind in kinds {
                app.set_halo(kind, purpose);
                app.busy = kind != halo::Kind::Failed;
                let _ = app.view();
            }
            app.busy = false;
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}

/// The unlock sheet and the same sheet leaving darken the page as much, with
/// its picture and without: no jump between them.
#[test]
fn a_leaving_face_sheet_keeps_the_page_as_dark_as_the_sheet_did() {
    let (mut app, home) = calm_app("face-tint");
    app.window_size = WINDOW;
    app.tab = Tab::Vault;
    app.face_enrolled = true;
    let mut renderer = headless_renderer();
    let mut corner = |app: &App| {
        let pixels = window_pixels(app, &mut renderer, WINDOW);
        // Away from the window's rounded corner and the sheet.
        let at = (600 * WINDOW.width as usize + 60) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    let mut seen = Vec::new();
    for picture in [true, false] {
        app.open(Modal::Pass(Mode::Decrypt));
        app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
        app.opened = Instant::now() - Duration::from_secs(5);
        app.backdrop.since = Some(app.opened);
        let white = || iced::widget::image::Handle::from_rgba(1, 1, vec![255; 4]);
        app.backdrop.image = picture.then(white);
        let sheet = corner(&app);
        app.modal = None;
        app.halo = None;
        let now = Instant::now() + Duration::from_secs(60);
        app.face_done = Some(halo::Leaving::new(now, None, None, now));
        assert_eq!(corner(&app), sheet, "picture: {picture}");
        app.face_done = None;
        seen.push(sheet);
    }
    // The white page under 30% of black.
    assert!(seen[0].iter().all(|c| (176..=181).contains(c)), "{seen:?}");
    assert_ne!(seen[0], seen[1]);
    std::fs::remove_dir_all(home).unwrap();
}

/// The camera isn't really started here: only what the window says.
#[test]
fn looking_at_the_camera_starts_the_same_way_for_every_purpose() {
    let (mut app, home) = home_app("face-start");
    for purpose in [FaceCheck::Unlock, FaceCheck::Enroll, FaceCheck::Enable] {
        app.busy = false;
        app.halo = None;
        app.error = "Not recognised.".into();
        app.start_looking("Look here.", purpose);
        assert!(app.busy);
        let (kind, _, what) = app.halo.unwrap();
        assert_eq!((kind, what), (halo::Kind::Looking, purpose));
        assert_eq!(app.error, app.camera_prompt("Look here."));
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_face_unlock_names_the_one_item_it_opens() {
    let (mut app, home) = looking("face-item");
    app.unlock_only = Some(("Docs".into(), vec![home.join("Docs")]));
    let _ = app.view();
    let _ = app.update(opened());
    let item = app.face_done.as_ref().and_then(|d| d.item.clone());
    assert_eq!(item.as_deref(), Some("Docs"));
    // Even while the next one, asked for meanwhile, is opening.
    app.unlock_only = Some(("Firefox".into(), Vec::new()));
    let (_, says) = app.face_words(halo::Kind::Matched, FaceCheck::Unlock);
    assert_eq!(says, "Opening Docs.");
    let _ = app.view();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_setup_never_starts_the_camera_with_nobody_looking() {
    let (mut app, home) = home_app("face-unseen");
    app.focused = false;
    let _ = app.update(Msg::FaceSetup);
    let _ = app.setup_step(Setup::Enroll);
    assert!(!app.busy && app.halo.is_none(), "it waits for Start");
    std::fs::remove_dir_all(home).unwrap();
}

/// A face enrolled by an earlier version, with the models it uses in place.
fn older_face(app: &mut App) {
    use sauron::face::{models, Engine};
    let dir = app.p.face_dir.join("models");
    std::fs::create_dir_all(&dir).unwrap();
    let list = include_str!("../../../assets/face-models.tsv");
    for name in models::files(Engine::SFace) {
        let line = list.lines().find(|l| l.starts_with(name)).unwrap();
        let size = line.split('\t').nth(2).unwrap().parse().unwrap();
        // Empty inside: only the size says whether a model is missing.
        let file = std::fs::File::create(dir.join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    std::fs::write(app.p.face_dir.join("enrolled"), "").unwrap();
    app.refresh_face();
    assert!(app.face_enrolled && app.face_old);
}

#[test]
fn an_older_face_is_checked_without_a_word_about_downloading() {
    let (mut app, home) = home_app("face-older");
    // Nobody enrolled and no models: those really are to come.
    assert!(app.camera_prompt("Look.").starts_with("Downloading"));
    older_face(&mut app);
    assert_eq!(app.camera_prompt("Look."), "Look.");
    app.open(Modal::FaceSettings);
    let _ = app.update(Msg::Pass("folder".into()));
    let _ = app.update(Msg::Confirm);
    assert!(app.busy);
    let (_, says) = app.face_words(halo::Kind::Looking, FaceCheck::Enable);
    assert_eq!(says, "One quick look to be sure it's you.");
    // Enrolling again does get the new ones.
    app.face_again = true;
    assert!(app.camera_prompt("Look.").starts_with("Downloading"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn finishing_the_setup_of_an_older_face_asks_for_the_password() {
    let (mut app, home) = home_app("face-older-finish");
    older_face(&mut app);
    app.open(Modal::Pass(Mode::Decrypt));
    app.busy = true;
    let _ = app.update(Msg::Done(Err(vault::face::PASSWORD_NOT_SAVED.into())));
    let _ = app.update(Msg::FinishFaceSetup);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Password))));
    assert!(!app.busy, "nothing downloads");
    // One of its own models went missing: that one is fetched.
    let model = sauron::face::models::files(sauron::face::Engine::SFace)[0];
    std::fs::remove_file(app.p.face_dir.join("models").join(model)).unwrap();
    assert!(app.setup_after(Setup::Intro) == Setup::Download);
    std::fs::remove_dir_all(home).unwrap();
}
