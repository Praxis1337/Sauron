//! A saved face something other than Sauron changed: when it's said, and
//! what each button does.
use super::*;
use crate::app::view::ask::{AskMsg, Step};
use sauron::vault::face::{FaceCheckup, FACE_CHANGED};

fn note(app: &App, text: &str) {
    std::fs::create_dir_all(&app.p.face_dir).unwrap();
    std::fs::write(app.p.face_dir.join("changed"), text).unwrap();
}

/// Nothing open, one encrypted folder, and the face just found changed.
fn found(name: &str) -> (App, std::path::PathBuf) {
    let (mut app, home) = calm_app(name);
    let docs = home.join("Docs");
    std::fs::create_dir_all(&docs).unwrap();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(docs.as_os_str().as_encoded_bytes());
    let place = app.p.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(place.join("cipher")).unwrap();
    std::fs::write(place.join("path"), docs.as_os_str().as_encoded_bytes()).unwrap();
    app.c.encrypt_dirs.push(docs);
    app.count = Ok(1);
    app.helper_ready = true;
    app.focused = true;
    app.hidden = false;
    std::fs::create_dir_all(&app.p.face_dir).unwrap();
    std::fs::write(app.p.face_dir.join("enrolled"), "arcface").unwrap();
    app.refresh_face();
    assert!(app.face_enrolled);
    note(&app, "new cleared");
    app.face_checking = true;
    let _ = app.update(Msg::FaceChecked(Ok(FaceCheckup::Changed)));
    assert!(!app.face_checking && !app.face_enrolled && !app.face_old);
    (app, home)
}

fn asked(app: &App) -> crate::app::view::ask::Question {
    app.question().expect("a question")
}

fn yes(app: &App) -> Msg {
    asked(app).yes.unwrap().msg.expect("it can be pressed")
}

#[test]
fn a_changed_face_is_said_until_its_answered() {
    let (mut app, home) = found("changed-said");
    // Not over something else, nor in a hidden window.
    app.open(Modal::PhoneForget);
    let _ = app.tick_face_changed();
    assert!(matches!(app.modal, Some(Modal::PhoneForget)) && app.face_notified);
    app.next();
    app.hidden = true;
    let _ = app.tick_face_changed();
    assert!(app.modal.is_none());
    app.hidden = false;
    let _ = app.tick_face_changed();
    let q = asked(&app);
    assert_eq!(q.title, "Your saved face was changed");
    assert!(q.detail.contains("Your folders are locked") && q.mid.is_none());
    assert!(q.more.iter().any(|m| m.contains("was deleted")));
    let _ = app.view();
    // Something took its place, unanswered: it comes back.
    app.open(Modal::PhoneForget);
    app.next();
    let _ = app.tick_face_changed();
    assert!(matches!(app.modal, Some(Modal::FaceChanged)));
    // Later: not again, in this run or the next, and face unlock stays off.
    let _ = app.update(Msg::Close);
    let _ = app.tick_face_changed();
    assert!(app.modal.is_none() && app.face_changed.unwrap().seen);
    let text = std::fs::read_to_string(app.p.face_dir.join("changed")).unwrap();
    assert_eq!(text, "seen cleared");
    app.refresh_face();
    assert!(!app.face_enrolled);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_steps_go_from_the_password_to_a_new_face() {
    let (mut app, home) = found("changed-steps");
    let _ = app.tick_face_changed();
    let next = yes(&app);
    let _ = app.update(next);
    assert_eq!(app.ask.step, Step::FaceSafe);
    let q = asked(&app);
    assert_eq!(q.yes.as_ref().unwrap().name, "Change password…");
    assert!(app.face_changed.unwrap().seen);
    let _ = app.view();
    let next = yes(&app);
    let _ = app.update(next);
    assert!(matches!(app.modal, Some(Modal::ChangePassword)));
    let _ = app.update(Msg::PasswordChanged(Ok(())));
    // Back, with the first step done.
    assert!(matches!(app.modal, Some(Modal::FaceChanged)));
    app.camera_on = true;
    let q = asked(&app);
    assert_eq!(q.yes.as_ref().unwrap().name, "Enroll again…");
    assert!(!app.notice.contains("Face unlock"), "{}", app.notice);
    let _ = app.view();
    app.camera_on = false;
    assert!(asked(&app).yes.unwrap().msg.is_none());
    // The changed face is deleted with the password, and says so.
    app.face_again = true;
    app.open(Modal::ForgetFace);
    let q = asked(&app);
    assert!(q.detail.contains("deletes the changed face") && !q.red && q.warn.is_none());
    // Deleting the note by hand changes nothing: Sauron remembers.
    std::fs::remove_file(app.p.face_dir.join("changed")).unwrap();
    app.refresh_face();
    assert!(app.face_changed.is_some() && !app.face_enrolled);
    std::fs::remove_dir_all(home).unwrap();
}

/// Once the changed face is deleted, nothing is said any more, and the
/// guided enrolment goes on.
#[test]
fn deleting_the_changed_face_goes_on_to_a_new_one() {
    let (mut app, home) = found("changed-forgotten");
    app.face_pass_changed = true;
    app.face_again = true;
    app.open(Modal::ForgetFace);
    std::fs::remove_file(app.p.face_dir.join("changed")).unwrap();
    std::fs::remove_file(app.p.face_dir.join("enrolled")).unwrap();
    app.busy = true;
    let _ = app.update(Msg::FaceProfileChanged(Ok(())));
    assert!(app.face_changed.is_none() && !app.face_pass_changed);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(_))));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn open_folders_can_be_locked_from_the_warning() {
    let (mut app, home) = found("changed-open");
    let docs = app.c.encrypt_dirs[0].clone();
    app.open_dirs.insert(docs);
    let _ = app.tick_face_changed();
    let q = asked(&app);
    assert!(q.detail.contains("Your folders are open"));
    // Read here: not said again outside while something else is asked.
    assert!(app.face_notified);
    assert!(matches!(q.mid.unwrap().msg, Some(Msg::LockAll)));
    let _ = app.view();
    app.busy = true;
    let q = asked(&app);
    assert!(q.working && q.yes.unwrap().msg.is_none());
    // It couldn't: said there, and it can be answered.
    let _ = app.update(Msg::Done(Err("No".into())));
    assert_eq!(asked(&app).error.as_deref(), Some("No"));
    // Locked: the warning is still to be answered.
    app.open_dirs.clear();
    app.busy = true;
    let _ = app.update(Msg::Done(Ok(Default::default())));
    assert!(app.modal.is_none());
    let _ = app.tick_face_changed();
    assert!(asked(&app).detail.contains("locked"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_unlock_popup_says_it_and_goes_on_with_the_password() {
    let (mut app, home) = found("changed-unlock");
    app.open(Modal::Pass(Mode::Decrypt));
    app.busy = true;
    app.unlock_pending_how = Some(UnlockHow::Face);
    app.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
    let _ = app.update(Msg::Done(Err(FACE_CHANGED.into())));
    let q = asked(&app);
    assert_eq!((q.page, app.face_told), ("unlock:changed", true));
    let _ = app.view();
    let next = yes(&app);
    let _ = app.update(next);
    let q = asked(&app);
    assert_eq!(q.page, "unlock");
    assert!(q.mid.is_none() && q.error.is_none() && q.detail.contains("Face unlock is off"));
    // Told already: once the folders are open, only what to do is left.
    app.next();
    let _ = app.tick_face_changed();
    assert!(app.modal.is_none());
    let docs = app.c.encrypt_dirs[0].clone();
    app.open_dirs.insert(docs);
    let _ = app.tick_face_changed();
    assert_eq!(asked(&app).page, "changed:safe");
    std::fs::remove_dir_all(home).unwrap();
}

/// The login keyring stays locked, or Sauron's own can't be opened: there's
/// a way on from both questions that delete the changed face.
#[test]
fn a_changed_face_behind_a_broken_keyring_can_be_repaired() {
    let locked = format!("Try again. {}", sauron::face::keyring::LOCKED);
    let broken = "Try again. Sauron's keyring can't be opened: its password is missing.";
    for again in [false, true] {
        for (error, help) in [(locked.as_str(), "Fix it…"), (broken, "Reset face unlock…")] {
            let (mut app, home) = found("changed-stuck");
            app.open(Modal::ForgetFace);
            app.face_again = again;
            let offered = |app: &App| asked(app).help.map(|h| h.name);
            assert_eq!(offered(&app), None);
            app.error = error.into();
            assert_eq!(offered(&app).as_deref(), Some(help), "again: {again}");
            if help == "Fix it…" {
                let _ = app.update(Msg::ResetKeyringPrompt);
                assert!(matches!(app.modal, Some(Modal::ResetKeyring(..))));
                // Back to the settings, which still say what happened.
                let _ = app.update(Msg::Close);
                assert!(matches!(app.modal, Some(Modal::FaceSettings)));
                assert_eq!(asked(&app).page, "face:changed");
            } else {
                let _ = app.update(Msg::ResetFacePrompt);
                assert!(matches!(app.modal, Some(Modal::ResetFace)));
            }
            std::fs::remove_dir_all(home).unwrap();
        }
    }
}

/// A check given up for the password had no time to say it: the warning
/// still follows.
#[test]
fn the_warning_follows_a_check_that_was_given_up() {
    let (mut app, home) = found("changed-given-up");
    app.open(Modal::Pass(Mode::Decrypt));
    app.busy = true;
    app.face_stopping = true;
    app.unlock_pending_how = Some(UnlockHow::Face);
    let _ = app.update(Msg::Done(Err(FACE_CHANGED.into())));
    assert!(!app.face_told);
    app.next();
    let _ = app.tick_face_changed();
    assert_eq!(asked(&app).page, "changed");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_warning_says_only_what_is_true() {
    let (mut app, home) = found("changed-true");
    app.modal = Some(Modal::FaceChanged);
    app.phone_enrolled = true;
    assert!(asked(&app).detail.contains("your password or your phone"));
    let says = |app: &App, words: &str| asked(app).more.iter().any(|m| m.contains(words));
    assert!(says(&app, "was deleted") && !says(&app, "activity log"));
    app.face_changed = Some(sauron::vault::face::Change {
        logged: true,
        ..Default::default()
    });
    assert!(says(&app, "keeps trying") && says(&app, "activity log"));
    // One item is locked while another is open.
    app.open_dirs.insert(home.join("Other"));
    app.modal = Some(Modal::Pass(Mode::Decrypt));
    app.error = FACE_CHANGED.into();
    assert!(asked(&app).detail.contains("This is still locked"));
    // And it does keep trying.
    app.face_check_due = None;
    note(&app, "new");
    let _ = app.update(Msg::FaceChecked(Ok(FaceCheckup::Changed)));
    assert!(app.face_check_due.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_and_the_setup_lead_to_a_new_face() {
    let (mut app, home) = found("changed-settings");
    for start in [Msg::FaceSettings, Msg::FaceSetup, Msg::FinishFaceSetup] {
        app.modal = None;
        let _ = app.update(start);
        app.camera_on = true;
        let q = asked(&app);
        assert_eq!(q.page, "face:changed");
        assert!(matches!(q.yes.unwrap().msg, Some(Msg::FaceAgain)));
        assert!(matches!(q.link.unwrap().msg, Some(Msg::ForgetFacePrompt)));
        let _ = app.view();
    }
    // What was read before can't say it's on.
    let _ = app.update(Msg::Ask(AskMsg::FaceSaved(Ok(true))));
    assert!(app.ask.face.is_none());
    // A face saved in an earlier run and never turned on.
    std::fs::remove_file(app.p.face_dir.join("changed")).unwrap();
    app.refresh_face();
    assert!(app.face_enrolled);
    app.face_unsure_override = true;
    let _ = app.update(Msg::FinishFaceSetup);
    app.ask.face = Some(Ok(false));
    assert_eq!(asked(&app).page, "face:unsure");
    app.face_unsure_override = false;
    assert_eq!(asked(&app).page, "face:off");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_check_waits_for_other_work_and_is_never_lost() {
    let (mut app, home) = calm_app("changed-due");
    let _ = app.update(Msg::FaceTouched);
    // Written over and over: never put off.
    let due = app.face_check_due;
    let _ = app.update(Msg::FaceTouched);
    assert!(due.is_some() && app.face_check_due == due);
    app.face_check_due = Some(Instant::now());
    app.busy = true;
    let _ = app.tick_face_check();
    assert!(app.face_check_due.is_some(), "a vault job is running");
    app.busy = false;
    app.face_checking = true;
    let _ = app.tick_face_check();
    assert!(app.face_check_due.is_some(), "written again during a check");
    // Not looked at: later, unless it's due sooner anyway.
    let soon = app.face_check_due;
    let _ = app.update(Msg::FaceChecked(Ok(FaceCheckup::Later)));
    assert!(!app.face_checking && app.face_check_due == soon);
    let _ = app.tick_face_check();
    assert!(app.face_check_due.is_none());
    let _ = app.update(Msg::FaceChecked(Err("gone".into())));
    assert!(app.face_check_due.is_some_and(|at| at > Instant::now()));
    let _ = app.update(Msg::FaceChecked(Ok(FaceCheckup::Fine)));
    assert!(app.modal.is_none() && app.face_changed.is_none());
    std::fs::remove_dir_all(home).unwrap();
}
