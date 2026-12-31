//! What each question says and offers, case by case.

mod setups;

use super::*;
use crate::app::{halo, FaceCheck, PhoneFill, VaultPick};
use sauron::vault::Mode;

fn home_app(name: &str) -> (App, PathBuf) {
    let home = std::env::temp_dir().join(format!("sg-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = sauron::config::AppPaths::from_home(home.clone());
    let config = sauron::config::Config::default();
    let (mut app, _) = App::new((paths, config, sauron::cli::Tab::Home));
    app.welcome = None;
    app.modal = None;
    (app, home)
}

/// An app that has (it thinks) encrypted folders, phone and face unlock.
fn ready(name: &str) -> (App, PathBuf) {
    let (mut app, home) = home_app(name);
    app.count = Ok(1);
    app.phone_enrolled = true;
    app.face_enrolled = true;
    app.camera_on = true;
    (app, home)
}

/// `home/name`, registered in the vault as an encrypted folder.
fn encrypted(app: &mut App, home: &Path, name: &str) -> PathBuf {
    let dir = home.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(dir.as_os_str().as_encoded_bytes());
    let place = app.p.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(place.join("cipher")).unwrap();
    std::fs::write(place.join("path"), dir.as_os_str().as_encoded_bytes()).unwrap();
    app.c.encrypt_dirs.push(dir.clone());
    dir
}

fn names(q: &Question) -> Vec<&str> {
    [&q.link, &q.no, &q.mid, &q.yes]
        .into_iter()
        .flatten()
        .map(|c| c.name.as_str())
        .collect()
}

fn notes(q: &Question) -> Vec<&str> {
    let all = q.parts.iter().chain(&q.after);
    all.filter_map(|p| match p {
        Part::Note(_, says) | Part::Lost(says) => Some(says.as_str()),
        _ => None,
    })
    .collect()
}

fn ask(app: &App) -> Question {
    let q = app.question().expect("a question");
    check(app, &q);
    q
}

/// What holds for every question.
fn check(app: &App, q: &Question) {
    let mut words = vec![q.title.as_str(), q.detail.as_str()];
    words.extend(q.warn.as_deref());
    words.extend(q.error.as_deref());
    words.extend(q.more.iter().map(String::as_str));
    for (name, value) in q.facts.iter().chain(&q.notes) {
        words.extend([name.as_str(), value.as_str()]);
    }
    words.extend(notes(q));
    words.extend(names(q));
    for w in words {
        assert!(!w.contains('\''), "a straight apostrophe: {w}");
        assert!(!w.contains("  ") && w == w.trim(), "{w:?}");
    }
    if q.red && q.has_field(Typed::Password) {
        assert!(
            !app.phone_may_answer(),
            "{}: a phone must not delete",
            q.page
        );
    }
    assert!(q.link.is_none() || !q.has_more(), "{}", q.page);
}

#[test]
fn the_unlock_question_says_what_opens_and_why_the_camera_wont() {
    let (mut app, home) = ready("ask-unlock");
    app.open(Modal::Pass(Mode::Decrypt));
    app.phone_enrolled = true;
    app.camera_on = true;
    let q = ask(&app);
    assert_eq!(q.title, "Unlock your folders");
    assert_eq!(
        names(&q),
        ["Forgot password?", "Not now", "Use face", "Unlock"]
    );
    assert!(app.phone_may_answer(), "a phone opens them by itself");
    app.camera_on = false;
    let q = ask(&app);
    assert!(q.detail.starts_with("Your camera is off."));
    assert!(q.mid.unwrap().msg.is_none());
    // One item, waiting to open.
    app.camera_on = true;
    app.unlock_only = Some(("Firefox".into(), vec![home.join(".config/mozilla")]));
    assert_eq!(
        ask(&app).detail,
        "Only this one opens. The others stay as they are."
    );
    app.pending_browser = Some(("firefox".into(), Vec::new()));
    let q = ask(&app);
    assert_eq!(q.title, "Unlock Firefox");
    assert_eq!(
        q.detail,
        "Firefox opens right after. The others stay as they are."
    );
    // A wrong password, whatever the Vault calls it.
    app.error = "Wrong password. Check it and try again.".into();
    assert_eq!(ask(&app).error.as_deref(), Some(WRONG));
    app.busy = true;
    let q = ask(&app);
    assert_eq!(q.title, "Opening Firefox");
    assert!(q.working && q.error.is_none());
    assert!(names(&q).len() == 4 && q.yes.unwrap().msg.is_none());
    app.busy = false;
    // Paused: only the password helps, and it's no error.
    app.error = vault_paused();
    let q = ask(&app);
    assert!(q.error.is_none() && q.mid.is_none());
    assert!(q.detail.starts_with("Face unlock is paused"));
    app.error = store::face::KEYRING_LOCKED.into();
    let q = ask(&app);
    assert_eq!(names(&q), ["Fix face unlock…", "Cancel", "Unlock"]);
    app.error = store::face::PASSWORD_NOT_SAVED.into();
    assert_eq!(names(&ask(&app)), ["Use password", "Finish setup"]);
    std::fs::remove_dir_all(home).unwrap();
}

fn vault_paused() -> String {
    format!("That wasn't you. {}", store::face::PAUSED)
}

#[test]
fn locking_everything_names_who_is_in_the_way_and_waits_for_them() {
    let (mut app, home) = ready("ask-lock-all");
    // The sheet looks again after a moment, on the app's runtime.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let _on = runtime.enter();
    let users = |names: &[(u32, &str)]| -> Vec<(u32, String)> {
        names.iter().map(|(p, n)| (*p, n.to_string())).collect()
    };
    let (mozilla, projects) = (home.join(".config/mozilla"), home.join("projects"));
    let both = vec![
        (
            mozilla.clone(),
            users(&[(1, "firefox"), (2, "Web Content")]),
        ),
        (projects, users(&[(3, "code"), (4, "code")])),
    ];
    let _ = app.open_lock_all(both);
    let q = ask(&app);
    assert_eq!(q.title, "Close these to lock");
    assert_eq!(names(&q), ["Cancel", "Close them and lock"]);
    let Some(Part::Lines(rows)) = q.parts.first() else {
        panic!("the programs")
    };
    let rows: Vec<_> = rows.iter().map(|r| (&*r.title, &*r.detail)).collect();
    assert_eq!(rows, [("Firefox", "Its own data"), ("code", "~/projects")]);
    // Asked to close: it waits, and can be left at any time.
    app.lock_busy_closing = Some(Instant::now());
    let q = ask(&app);
    assert_eq!(q.title, "Closing Firefox and code");
    assert!(q.working);
    assert_eq!(names(&q), ["Stop waiting"]);
    // One didn't.
    app.lock_busy_closing = None;
    app.ask.users.remove(0);
    app.ask.stuck = true;
    let q = ask(&app);
    assert_eq!(q.title, "code is still open");
    assert_eq!(
        q.error.as_deref(),
        Some("It didn’t close. Close it yourself, or try again.")
    );
    assert_eq!(names(&q), ["Cancel", "Close it and lock"]);
    // A terminal in a browser's folder isn't the browser.
    let _ = app.open_lock_busy(
        "Firefox".into(),
        vec![mozilla.clone()],
        users(&[(9, "bash")]),
    );
    let q = ask(&app);
    assert_eq!(q.title, "Firefox’s data is in use");
    let _ = app.open_lock_busy(
        "Firefox".into(),
        vec![mozilla],
        users(&[(9, "firefox-bin")]),
    );
    let q = ask(&app);
    assert_eq!(names(&q), ["Cancel", "Close Firefox and lock"]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_phone_never_presses_a_red_button() {
    let (mut app, home) = ready("ask-red");
    let docs = encrypted(&mut app, &home, "Docs");
    app.refresh_vault();
    let on = |app: &mut App, m: Modal| {
        app.open(m);
        app.phone_enrolled = true;
        app.face_enrolled = true;
        app.camera_on = true;
        ask(app);
        app.phone_may_answer()
    };
    for m in [
        Modal::ClearFolder(docs.clone(), 3),
        Modal::DeleteBackup(docs.clone()),
        Modal::ForgetFace,
        Modal::ResetFace,
        Modal::ChangePassword,
        Modal::FaceSettings,
    ] {
        // Whatever is known by then: face unlock is still being read here.
        assert!(!on(&mut app, m));
    }
    for m in [
        Modal::Pass(Mode::Decrypt),
        Modal::RemoveAll,
        Modal::RemoveEncryption("Docs".into(), vec![docs.clone()]),
        Modal::ShareVaultEnroll(home.join("In")),
        Modal::PhoneForget,
    ] {
        assert!(on(&mut app, m));
    }
    // Damaged files are left out for good: that button is red.
    app.remove_damaged = Some(store::DamagedFiles {
        folder: docs,
        files: (0..5).map(|n| format!("{n}.png")).collect(),
        folders: Vec::new(),
    });
    app.modal = Some(Modal::RemoveAll);
    let q = ask(&app);
    assert_eq!(q.title, "5 files can’t be opened");
    assert_eq!(notes(&q), ["And 2 more."]);
    assert!(q.red && q.warn.unwrap().contains("gone for good"));
    assert!(!app.phone_may_answer());
    // A whole folder isn't one more file, and it can still be got back.
    let damaged = app.remove_damaged.as_mut().unwrap();
    damaged.folders = vec!["0.png".into()];
    let q = ask(&app);
    assert_eq!(q.title, "1 folder and 4 files can’t be opened");
    assert!(!q.red && q.warn.unwrap().contains("encrypted files are kept"));
    // Nor does it in the guided setups' own way.
    app.open(Modal::FaceSetup(crate::app::Setup::Password));
    assert!(app.question().is_none() && app.phone_may_answer());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn removing_encryption_warns_about_the_phone_and_says_what_is_done() {
    let (mut app, home) = ready("ask-remove");
    let docs = encrypted(&mut app, &home, "Docs");
    let work = encrypted(&mut app, &home, "Work");
    let open = |app: &mut App, m: Modal| {
        app.open(m);
        app.phone_enrolled = true;
        app.face_enrolled = true;
    };
    let one = |dir: &PathBuf| Modal::RemoveEncryption("Docs".into(), vec![dir.clone()]);
    open(&mut app, one(&docs));
    let q = ask(&app);
    assert_eq!(notes(&q), ["You’ll need to pair your phone again."]);
    app.phone_enrolled = false;
    assert!(notes(&ask(&app)).is_empty());
    // The last one: nothing is left for either to open.
    app.c.encrypt_dirs.retain(|d| *d == docs);
    app.phone_enrolled = true;
    assert_eq!(notes(&ask(&app)), ["Phone and face unlock turn off."]);
    app.c.encrypt_dirs.push(work.clone());
    // Stopped halfway, for want of room.
    open(&mut app, Modal::RemoveAll);
    app.ask.restored = vec!["Docs".into()];
    app.ask.had_phone = true;
    app.phone_enrolled = false;
    app.c.encrypt_dirs.retain(|d| *d == work);
    app.error = format!(
        "Insufficient storage at {}. Estimated need 2355 MiB, available 900 MiB. 1 of 2 folders were already restored.",
        home.display()
    );
    let q = ask(&app);
    assert_eq!(q.detail, "Docs is back to normal. Work is still encrypted.");
    assert_eq!(
        q.error.as_deref(),
        Some("Not enough room in your home folder: it needs about 2.3 GB, and 900 MB is free.")
    );
    assert_eq!(
        notes(&q),
        ["Phone unlock is off now. Face unlock turns off at the end."]
    );
    assert_eq!(names(&q), ["Cancel", "Try again"]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn erasing_waits_for_open_folders_and_the_word() {
    let (mut app, home) = ready("ask-erase");
    app.open(Modal::EraseVault);
    app.phone_enrolled = true;
    app.face_enrolled = true;
    let q = ask(&app);
    assert!(q.red && q.yes.as_ref().unwrap().msg.is_none());
    assert!(q.detail.contains("your face or phone still opens them"));
    let _ = app.update(Msg::EraseText("ERASE".into()));
    assert!(ask(&app).yes.unwrap().msg.is_some());
    app.open_dirs.insert(home.join("Documents"));
    let q = ask(&app);
    assert_eq!(q.title, "Lock Documents first");
    assert!(!q.red && !q.has_field(Typed::Word));
    let _ = app.update(Msg::Ask(AskMsg::ToVault));
    assert!(app.modal.is_none() && app.tab == sauron::cli::Tab::Vault);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn face_unlock_says_whether_it_is_on_and_asks_only_to_change_it() {
    let (mut app, home) = ready("ask-face");
    std::fs::create_dir_all(&app.p.face_dir).unwrap();
    std::fs::write(app.p.face_dir.join("enrolled"), "").unwrap();
    encrypted(&mut app, &home, "Docs");
    app.open(Modal::FaceSettings);
    app.face_old = false;
    app.camera_on = true;
    app.ask.face = None;
    let q = ask(&app);
    assert!(q.working && !q.has_field(Typed::Password));
    let _ = app.update(Msg::Ask(AskMsg::FaceSaved(Ok(true))));
    app.face_old = false;
    app.camera_on = true;
    let q = ask(&app);
    assert_eq!(q.title, "Face unlock is on");
    assert!(!q.has_field(Typed::Password), "nothing to type to look");
    // Turning it off does ask, and Esc goes back.
    let _ = app.update(Msg::Ask(AskMsg::TurnFaceOff));
    let q = ask(&app);
    assert_eq!(q.title, "Turn face unlock off?");
    assert!(q.has_field(Typed::Password));
    let _ = app.update(Msg::Confirm);
    assert_eq!(app.error, "Enter your folder password.");
    assert_eq!(ask(&app).error.as_deref(), Some(EMPTY));
    let _ = app.update(Msg::Close);
    assert_eq!(app.ask.step, Step::First);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));
    // Off: the password turns it on. A wrong one is said there.
    let _ = app.update(Msg::Ask(AskMsg::FaceSaved(Ok(false))));
    app.camera_on = true;
    let q = ask(&app);
    assert_eq!(names(&q), ["Forget my face…", "Done", "Turn on"]);
    app.error = "Wrong password.".into();
    app.set_halo(halo::Kind::Failed, FaceCheck::Enable);
    let q = ask(&app);
    assert_eq!(
        (q.title.as_str(), q.error.as_deref()),
        ("Face unlock is off", Some(WRONG))
    );
    app.error = store::face::NO_MATCH.into();
    assert_eq!(ask(&app).title, "Face unlock isn’t on yet");
    app.halo = None;
    app.ask.face = Some(Err(store::face::KEYRING_LOCKED.into()));
    app.error.clear();
    assert_eq!(names(&ask(&app)), ["Done", "Fix it…"]);
    // From there, the keyring question comes back here.
    let _ = app.update(Msg::ResetKeyringPrompt);
    assert!(app.ask.from_face && matches!(app.modal, Some(Modal::ResetKeyring(..))));
    ask(&app);
    let _ = app.update(Msg::Close);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_backup_is_named_by_its_own_place() {
    let (mut app, home) = ready("ask-copy");
    let docs = home.join("Docs");
    let copy = PathBuf::from("/goinfre/you/sauron-backups/Docs-1");
    app.backups = vec![(docs.clone(), copy.clone())];
    app.open(Modal::DeleteBackup(docs));
    let q = ask(&app);
    let Some(Part::Paths(_, paths)) = q.parts.iter().find(|p| matches!(p, Part::Paths(..))) else {
        panic!("its path")
    };
    assert_eq!(*paths, [copy.display().to_string()]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn every_other_question_has_its_words() {
    let (mut app, home) = ready("ask-words");
    let docs = home.join("Documents");
    let risky = |w: &str| Modal::WarnAddFolder(home.join(".ssh"), vec![w.into()]);
    for (m, title) in [
        (
            Modal::StartFresh("Firefox".into(), vec![docs.clone()]),
            "Firefox’s encrypted files are gone",
        ),
        (
            Modal::BrowserLockedElsewhere("chrome".into(), Vec::new(), "my-laptop".into()),
            "may be open on my-laptop",
        ),
        (
            risky("contains apps or desktop shortcuts"),
            "Add .ssh anyway?",
        ),
        (
            Modal::ShareVaultEnroll(home.join("In")),
            "Encrypt files you receive?",
        ),
        (Modal::ChangePassword, "Change your folder password"),
        (Modal::RemoveSelect, "Nothing is encrypted"),
        (Modal::LearnLook, "Was that you at the camera?"),
        (
            Modal::KeyringReset(home.join("aside"), Mode::Decrypt, None),
            "Your keyring is reset",
        ),
        (Modal::PhoneForget, "Turn phone unlock off?"),
        (Modal::AttendoDisconnect, "Disconnect Attendo?"),
    ] {
        app.open(m);
        let q = ask(&app);
        assert!(q.title.contains(title), "{} is not {title}", q.title);
        let _ = app.view();
    }
    // The Attendo choice turns red only to erase.
    assert!(!ask(&app).red);
    let _ = app.update(Msg::Ask(AskMsg::EraseDays(true)));
    let q = ask(&app);
    assert!(q.red && names(&q) == ["Cancel", "Disconnect and erase"]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn copying_the_invite_moves_nothing() {
    use iced::advanced::{layout::Limits, widget::Tree, Layout};
    fn places(at: Layout<'_>, all: &mut Vec<iced::Rectangle>) {
        all.push(at.bounds());
        at.children().for_each(|child| places(child, all));
    }
    let (mut app, home) = ready("ask-invite");
    app.open(Modal::Discord);
    let pen = crate::glass_card::tests::renderer();
    let laid = |app: &App, name: &str| {
        let q = ask(app);
        assert_eq!(names(&q), ["Close", name, "Open Discord"]);
        let mut body = app.ask_body(app.k(), &q, 1.);
        let mut tree = Tree::new(&body);
        let room = Limits::new(iced::Size::ZERO, iced::Size::new(WIDTH, 3000.));
        let node = body.as_widget_mut().layout(&mut tree, &pen, &room);
        let mut all = Vec::new();
        places(Layout::new(&node), &mut all);
        all
    };
    let before = laid(&app, "Copy link");
    app.discord_copied_at = Some(Instant::now());
    let after = laid(&app, "Copied");
    assert_eq!(before.len(), after.len());
    // Only the word itself, in the middle of its button.
    let moved = before.iter().zip(&after).filter(|(a, b)| a != b);
    assert_eq!(moved.count(), 1);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_answered_question_leaves_and_never_holds_anything_up() {
    let (mut app, home) = ready("ask-leaves");
    app.focused = true;
    app.hidden = false;
    app.open(Modal::PhoneForget);
    let _ = app.update(Msg::Nothing);
    assert!(app.ask.shown.is_some());
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none() && app.ask.leaving() && app.animating());
    let _ = app.view();
    // Anything that opens takes its place at once.
    let _ = app.update(Msg::ChangePassword);
    assert!(!app.ask.leaving());
    // With an answer that worked: a tick, in the words that say so.
    app.ask.worked = Some("Done");
    app.next();
    let gone = app.ask.gone.as_ref().unwrap();
    assert!(gone.worked && gone.was.title == "Done" && gone.was.sign == Sign::Tick);
    assert!(gone.was.yes.as_ref().unwrap().msg.is_none());
    let _ = app.view();
    let _ = app.update(Msg::Close);
    assert!(!app.ask.leaving(), "a click sends it off");
    // Not with Reduce motion, nor in a window behind another.
    app.system_calm = true;
    app.open(Modal::PhoneForget);
    let _ = app.update(Msg::Nothing);
    let _ = app.update(Msg::Close);
    assert!(!app.ask.leaving());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn good_to_know_opens_and_closes_with_its_question() {
    let (mut app, home) = ready("ask-more");
    app.open(Modal::PhoneForget);
    let _ = app.update(Msg::Ask(AskMsg::More));
    assert!(app.ask.more);
    let _ = app.view();
    let _ = app.update(Msg::ChangePassword);
    assert!(!app.ask.more);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_phone_fills_the_current_password_only_where_it_is_asked() {
    assert_eq!(Typed::Password.fill(), Some(PhoneFill::Pass));
    assert_eq!(Typed::Current.fill(), Some(PhoneFill::Current));
    for typed in [Typed::New, Typed::NewAgain, Typed::Word] {
        assert_eq!(typed.fill(), None);
    }
    // Two ways to pick the same browser stay two switches.
    let key = |p| App::remove_flip_key(&p);
    assert_ne!(
        key(VaultPick::Browser("zen")),
        key(VaultPick::Folder("/zen".into()))
    );
}

#[test]
fn words_are_plain_and_lines_even() {
    let home = Path::new("/home/me");
    assert_eq!(
        plain(
            "Insufficient storage at /goinfre/x. Estimated need 2355 MiB, available 900 MiB.",
            home
        ),
        "Not enough room in /goinfre/x: it needs about 2.3 GB, and 900 MB is free."
    );
    assert_eq!(
        cut_restored("No. 1 of 2 folders were already restored."),
        "No."
    );
    assert_eq!(cut_restored("Nothing to cut."), "Nothing to cut.");
    assert_eq!(list(&["a".into(), "b".into(), "c".into()]), "a, b and c");
    let lines = crate::popup::balanced(
        "They appeared in Documents while it was locked, so it can’t be unlocked. Move them out.",
        56,
    );
    assert_eq!(lines.len(), 2);
    let long = |s: &String| s.chars().count();
    assert!(long(&lines[0]).abs_diff(long(&lines[1])) < 12, "{lines:?}");
}

fn users(names: &[(u32, &str)]) -> Vec<(u32, String)> {
    names.iter().map(|(p, n)| (*p, n.to_string())).collect()
}

fn rows(q: &Question) -> Vec<(&str, &str)> {
    q.parts
        .iter()
        .find_map(|p| match p {
            Part::Lines(rows) => Some(rows.iter().map(|r| (&*r.title, &*r.detail)).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn whatever_is_asked_to_close_is_named() {
    let (mut app, home) = ready("ask-named");
    let mozilla = home.join(".config/mozilla");
    let both = users(&[(1, "firefox"), (2, "Web Content"), (3, "code")]);
    app.open(Modal::LockAll);
    app.ask.users = vec![(mozilla.clone(), both.clone())];
    let q = ask(&app);
    assert_eq!(
        rows(&q),
        [("Firefox", "Its own data"), ("code", "Firefox’s data")]
    );
    assert_eq!(names(&q), ["Cancel", "Close them and lock"]);
    app.ask.users = vec![(home.join("projects"), users(&[(3, "code")]))];
    assert_eq!(ask(&app).title, "Close code to lock");
    // The same for that browser alone.
    app.open(Modal::LockBusy("Firefox".into(), vec![mozilla.clone()]));
    app.lock_busy_users = both.clone();
    let q = ask(&app);
    assert_eq!(q.title, "Firefox is still open");
    assert_eq!(
        rows(&q),
        [("Firefox", "The browser itself"), ("code", "1 process")]
    );
    assert_eq!(names(&q), ["Cancel", "Close them and lock"]);
    app.lock_busy_closing = Some(Instant::now());
    assert_eq!(ask(&app).title, "Closing Firefox and code");
    // Before its encryption goes, too: there's work to save in one.
    app.set_in_use_error(&[(mozilla, both)]);
    assert_eq!(
        app.error,
        "Close Firefox and code first, and save your work in them."
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn locking_everything_waits_for_a_job_that_already_runs() {
    let (mut app, home) = ready("ask-lock-waits");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let _on = runtime.enter();
    encrypted(&mut app, &home, "Docs");
    let _ = app.open_lock_all(vec![(home.join("Docs"), users(&[(1, "code")]))]);
    // They closed, while a browser that closed too locks by itself.
    app.busy = true;
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(matches!(app.modal, Some(Modal::LockAll)));
    assert_eq!(app.ask.users.len(), 1, "still named meanwhile");
    // Nothing is left to lock after it: what waited behind the question
    // shows, as after any other.
    app.busy = false;
    (app.c.auto_alert_modal, app.alert_window_failed) = (true, true);
    app.pending.push_back(Modal::PhoneForget);
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(!app.busy && matches!(app.modal, Some(Modal::PhoneForget)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_was_put_back_opens_without_its_reset_question() {
    let (mut app, home) = ready("ask-back");
    let docs = encrypted(&mut app, &home, "Docs");
    app.open(Modal::StartFresh("Docs".into(), vec![docs.clone()]));
    let q = ask(&app);
    assert_eq!(q.page, "fresh:back");
    let _ = app.update(q.yes.unwrap().msg.unwrap());
    assert!(!matches!(app.modal, Some(Modal::StartFresh(..))));
    assert_eq!(app.unlock_only, Some(("Docs".into(), vec![docs])));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_answer_belongs_to_the_question_that_asked() {
    let (mut app, home) = ready("ask-own");
    // Stopped halfway: the title names what's left.
    let work = encrypted(&mut app, &home, "Work");
    app.open(Modal::RemoveEncryption("Docs and Work".into(), vec![work]));
    app.ask.restored = vec!["Docs".into()];
    assert_eq!(ask(&app).title, "Remove encryption from Work?");
    // Left for the Vault page: the browser it was for won't open later.
    app.pending_browser = Some(("firefox".into(), Vec::new()));
    app.open(Modal::EraseVault);
    let _ = app.update(Msg::Ask(AskMsg::ToVault));
    assert!(app.pending_browser.is_none());
    // The desktop's window from an earlier try says nothing about this one.
    app.open(Modal::ResetKeyring(Mode::Decrypt, None));
    let _ = app.update(Msg::UnlockKeyringInstead);
    let first = app.keyring_asked;
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::ResetKeyringPrompt);
    let _ = app.update(Msg::UnlockKeyringInstead);
    let _ = app.update(Msg::KeyringUnlocked(first, Err("dismissed".into())));
    assert_eq!(app.ask.step, Step::KeyringTyping);
    // Another question open when a job ends isn't answered by it.
    app.focused = true;
    app.open(Modal::AttendoDisconnect);
    app.busy = true;
    let _ = app.update(Msg::Done(Ok(store::VaultOutcome {
        decrypted: true,
        ..Default::default()
    })));
    assert!(app.ask.gone.as_ref().is_none_or(|gone| !gone.worked));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_wrong_password_is_said_plainly_wherever_it_was_checked() {
    let home = Path::new("/home/me");
    let checked =
        "Could not verify the password for /home/me/Documents. Check the current password.";
    assert_eq!(plain(checked, home), WRONG);
    assert_eq!(plain("Wrong password.", home), WRONG);
}

#[test]
fn encrypting_received_files_names_who_uses_the_folder() {
    let (mut app, home) = ready("ask-share-use");
    let inbox = home.join("In");
    std::fs::create_dir_all(&inbox).unwrap();
    app.open(Modal::ShareVaultEnroll(inbox.clone()));
    assert!(!app.ask.had_files);
    // A file that arrives while the password is typed moves nothing.
    std::fs::write(inbox.join("new"), "x").unwrap();
    assert!(!notes(&ask(&app)).iter().any(|n| n.contains("already here")));
    let mut inside = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(&inbox)
        .spawn()
        .unwrap();
    app.pass = zeroize::Zeroizing::new("pw".into());
    let _ = app.update(Msg::Confirm);
    inside.kill().unwrap();
    inside.wait().unwrap();
    assert!(!app.busy);
    assert_eq!(
        app.error,
        "Close sleep first: it has files open in this folder."
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_waits_behind_a_question_is_never_lost() {
    let (mut app, home) = ready("ask-queue");
    let docs = encrypted(&mut app, &home, "Docs");
    (app.c.auto_alert_modal, app.alert_window_failed) = (true, true);
    app.open(Modal::StartFresh("Docs".into(), vec![docs.clone()]));
    app.pending.push_back(Modal::PhoneForget);
    let _ = app.update(ask(&app).yes.unwrap().msg.unwrap());
    assert!(matches!(app.modal, Some(Modal::Pass(_))));
    assert_eq!(app.pending.len(), 1, "it shows after the unlock");
    app.modal = None;
    // A lock that failed with nothing open: it shows then, without the
    // lock's error under it.
    app.busy = true;
    let _ = app.update(Msg::Done(Err("One folder couldn't be locked".into())));
    assert!(matches!(app.modal, Some(Modal::PhoneForget)));
    assert!(app.error.is_empty() && app.notice.contains("couldn't be locked"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn programs_that_closed_are_never_said_to_be_open() {
    let (mut app, home) = ready("ask-closed");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let _on = runtime.enter();
    let docs = encrypted(&mut app, &home, "Docs");
    let long_ago = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
    let busy = users(&[(1, "firefox")]);
    let _ = app.open_lock_busy("Docs".into(), vec![docs.clone()], busy.clone());
    (app.busy, app.lock_busy_closing) = (true, Some(long_ago));
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(!app.ask.stuck && app.lock_busy_closing.is_some());
    let _ = app.open_lock_all(vec![(docs, busy)]);
    app.lock_busy_closing = Some(long_ago);
    let _ = app.update(Msg::LockBusyCheck(app.lock_busy_gen));
    assert!(!app.ask.stuck && app.lock_busy_closing.is_some());
    // The keyring's window closed during another job: it goes on after it.
    app.busy = false;
    app.open(Modal::ResetKeyring(Mode::Decrypt, None));
    let _ = app.update(Msg::UnlockKeyringInstead);
    app.busy = true;
    let _ = app.update(Msg::KeyringUnlocked(app.keyring_asked, Ok(())));
    assert_eq!(app.ask.step, Step::KeyringTyping);
    app.busy = false;
    let _ = app.update(Msg::KeyringUnlocked(app.keyring_asked, Ok(())));
    assert!(matches!(app.modal, Some(Modal::Pass(_))));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn damaged_files_left_out_are_not_asked_about_again() {
    let (mut app, home) = ready("ask-damage-done");
    let work = encrypted(&mut app, &home, "Work");
    let damaged = |folder: &Path| store::DamagedFiles {
        folder: folder.to_owned(),
        files: vec!["a.png".into()],
        folders: Vec::new(),
    };
    app.open(Modal::RemoveAll);
    // Its folder still encrypted: the page stays, and offers to close
    // what's in the way.
    app.remove_damaged = Some(damaged(&work));
    app.set_in_use_error(&[(work.clone(), users(&[(1, "code")]))]);
    let q = ask(&app);
    assert_eq!(q.title, "1 file can’t be opened");
    assert!(q.help.is_some());
    // Docs is done; then Work had no room.
    app.remove_damaged = Some(damaged(&home.join("Docs")));
    app.ask.items = vec!["Docs".into(), "Work".into()];
    let plain = store::RemoveError {
        message: "Something else".into(),
        damaged: None,
    };
    // The list as the removal left it on disk.
    app.save();
    let _ = app.update(Msg::Reset(Err(plain)));
    assert!(app.remove_damaged.is_none());
    assert_eq!(
        ask(&app).detail,
        "Docs is back to normal. Work is still encrypted."
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_empty_password_after_a_wrong_one_keeps_its_field() {
    let (mut app, home) = ready("ask-empty-again");
    encrypted(&mut app, &home, "Docs");
    app.open(Modal::FaceSettings);
    app.face_enrolled = true;
    app.ask.face = Some(Ok(false));
    app.set_halo(halo::Kind::Failed, FaceCheck::Enable);
    for error in ["Wrong password.", "Enter your folder password."] {
        app.error = error.into();
        assert!(ask(&app).has_field(Typed::Password), "{error}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn your_session_leads_to_its_areas_and_each_can_be_turned_on_there() {
    use crate::app::{told::Told, view::Detector, Switch};
    let (mut app, home) = home_app("ask-session");
    app.c.watch_vnc = true;
    app.c.monitoring = true;
    let _ = app.update(Msg::Status(None));
    let q = ask(&app);
    assert!(q.title.starts_with("All good"), "{}", q.title);
    assert_eq!(rows(&q).len(), 3);
    // Every check off: never called good.
    let was = app.c.clone();
    for on in [
        &mut app.c.watch_vnc,
        &mut app.c.watch_ssh,
        &mut app.c.watch_tools,
        &mut app.c.watch_sessions,
        &mut app.c.watch_processes,
        &mut app.c.device_alerts,
        &mut app.c.screenshot_alerts,
    ] {
        *on = false;
    }
    app.c.custom_ports.clear();
    assert_eq!(ask(&app).title, "Nothing is being checked");
    app.c = was;
    // Paused, then resumed from here.
    app.c.monitoring = false;
    let q = ask(&app);
    assert_eq!(
        (&*q.title, names(&q)),
        ("Checks are paused", vec!["Close", "Resume checks"])
    );
    let _ = app.update(Msg::ResumeChecks);
    assert!(app.c.monitoring && matches!(app.modal, Some(Modal::Status(None))));
    // One area off, then on again.
    let _ = app.update(Msg::Status(Some(1)));
    let _ = app.update(Msg::Toggle(Switch::Processes, false));
    let q = ask(&app);
    assert_eq!(
        (&*q.title, names(&q)),
        ("This check is off", vec!["Close", "Turn it on"])
    );
    let _ = app.update(Msg::WatchArea(1));
    assert!(app.c.watch_processes);
    assert_eq!(names(&ask(&app)), ["Settings", "Done"]);
    // What happened is listed, the newest first, and the rest counted.
    for i in 0..6 {
        let told = Told::from(&*format!("Number {i}."));
        app.alert("raw".into(), Detector::Sessions, &told);
    }
    let q = ask(&app);
    assert_eq!(q.page, "area:programs", "only that area changed");
    let _ = app.update(Msg::Status(Some(0)));
    let q = ask(&app);
    assert_eq!(q.title, "6 things to review");
    assert_eq!(rows(&q).len(), 4);
    assert_eq!(rows(&q)[0].1, "Number 5.");
    assert_eq!(notes(&q), ["2 more are in the activity log."]);
    let _ = app.update(Msg::AckArea(0));
    assert!(app.modal.is_none() && app.happened.is_empty() && app.review[0] == 0);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_alert_inside_sauron_says_the_same_as_its_window() {
    let (mut app, home) = home_app("ask-alert");
    app.c.auto_alert_modal = true;
    app.alert_window_failed = true;
    let _ = app.update(Msg::Simulate);
    let q = ask(&app);
    assert_eq!(q.title, "Someone is connected to your computer");
    assert!(q.detail.contains("They may see your screen."));
    assert_eq!(names(&q), ["See activity", "OK"]);
    assert!(q.facts.iter().any(|(name, _)| name == "Port here"));
    // Another waits: all of them can go at once.
    app.pending
        .push_back(Modal::Session("From c1r1p1, at 10:00.".into()));
    let q = ask(&app);
    assert_eq!(names(&q), ["Dismiss all", "OK"]);
    let _ = app.update(Msg::DismissAlerts);
    assert!(app.modal.is_none() && app.pending.is_empty() && app.to_review() == 0);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_update_says_what_it_does_and_counts_as_it_downloads() {
    use sauron::updates::{Release, INSTALLING};
    use std::sync::atomic::Ordering;
    let (mut app, home) = home_app("ask-update");
    app.open(Modal::Update);
    assert_eq!(ask(&app).page, "update:idle");
    app.update_checking = true;
    app.update_status = "Checking for updates…".into();
    assert!(ask(&app).working);
    app.update_checking = false;
    app.update_status = "Up to date".into();
    assert_eq!(names(&ask(&app)), ["Look again", "Done"]);
    app.update_status = "dns error: can't resolve".into();
    let q = ask(&app);
    assert_eq!((q.page, q.more_name), ("update:unreached", "Details"));
    app.update_status = "Version 9.9.9 is available".into();
    app.update_release = Some(Release {
        channel: sauron::updates::Channel::Stable,
        build: 9999,
        commit: "a".repeat(40),
        version: "9.9.9".into(),
        notes: vec!["Vault: opens faster".into(), "Fixes".into()],
        banner: None,
    });
    let q = ask(&app);
    assert_eq!(
        (&*q.title, names(&q)),
        ("Sauron 9.9.9 is ready", vec!["Later", "Update"])
    );
    assert_eq!(q.notes[0], ("Vault".into(), "opens faster".into()));
    app.update_status = "connection reset".into();
    assert_eq!(ask(&app).page, "update:failed");
    // The number changes without its words fading in again.
    app.update_busy = true;
    app.update_stage
        .store(sauron::updates::DOWNLOADING, Ordering::Relaxed);
    *app.update_got.lock().unwrap() = (10, 100);
    app.follow_question(Instant::now(), false);
    let since = app.ask.shown.as_ref().unwrap().words_at;
    *app.update_got.lock().unwrap() = (42, 100);
    app.follow_question(Instant::now() + Duration::from_secs(1), true);
    let shown = app.ask.shown.as_ref().unwrap();
    assert_eq!(
        (&*shown.now.title, shown.words_at),
        ("Downloading 42%", since)
    );
    app.update_stage.store(INSTALLING, Ordering::Relaxed);
    let q = ask(&app);
    assert!(q.title == "Installing…" && names(&q).is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn attendo_s_days_open_one_at_a_time_and_esc_goes_back() {
    use crate::app::attendo::{Report, Status};
    let (mut app, home) = home_app("ask-attendo");
    let open = |index| Msg::LogTimeHistory {
        previous: false,
        index,
    };
    let _ = app.update(open(None));
    assert_eq!(ask(&app).page, "attendo:connect");
    // A first sign-in that didn't work says why.
    app.attendo.view.status = Status::Tls;
    assert_eq!(notes(&ask(&app)), ["Attendo certificate check failed."]);
    // Connected, with hours.
    app.attendo.view.linked = true;
    app.attendo.view.status = Status::Ready;
    app.attendo.view.report = Some(std::sync::Arc::new(Report::example(chrono::Local::now())));
    let q = ask(&app);
    assert_eq!(q.page, "attendo:days");
    assert!(q.title.ends_with("of 7 days counted"), "{}", q.title);
    assert_eq!(names(&q), ["Open Attendo", "Read again", "Done"]);
    let _ = app.update(open(Some(0)));
    let q = ask(&app);
    assert_eq!(q.page, "attendo:day");
    assert!(
        q.detail.starts_with("Attendo counted 4h 24m"),
        "{}",
        q.detail
    );
    assert!(app.ask_steps_back());
    let _ = app.update(Msg::Ask(AskMsg::Back));
    assert_eq!(ask(&app).page, "attendo:days");
    // Signed out: said first, the saved days a click away.
    app.attendo.view.status = Status::Login;
    let q = ask(&app);
    assert_eq!(
        (q.page, names(&q)),
        ("attendo:again", vec!["Saved days", "Not now", "Sign in"])
    );
    let _ = app.update(Msg::Ask(AskMsg::SavedDays));
    assert_eq!(ask(&app).page, "attendo:days");
    // Esc goes back a page; Done closes it, from any of them.
    let _ = app.update(Msg::Close);
    assert_eq!(ask(&app).page, "attendo:again");
    let _ = app.update(Msg::Ask(AskMsg::SavedDays));
    let done = ask(&app).yes.unwrap().msg.unwrap();
    let _ = app.update(done);
    assert!(app.modal.is_none());
    let _ = app.update(open(None));
    app.attendo.view.status = Status::Renderer;
    assert_eq!(ask(&app).page, "attendo:trouble");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_day_says_its_hours_and_shows_when() {
    use sauron::logtime::{DayTimeline, SegmentKind, TimelineSegment};
    let (mut app, home) = home_app("ask-day");
    app.logtime.selected_days_ago = Some(2);
    app.open(Modal::LogTimeDay);
    let q = ask(&app);
    assert_eq!((q.page, names(&q)), ("day:none", vec!["Done"]));
    let start = chrono::Local::now().timestamp() - 2 * 86_400;
    app.logtime.snap.trailing_7_days[2] = (3 * 3600, true);
    app.logtime.snap.timelines[2] = DayTimeline {
        active_secs: 3 * 3600,
        locked_secs: 600,
        gross_secs: 3 * 3600 + 600,
        first_start: Some(start),
        segments: vec![TimelineSegment {
            start,
            end: start + 3600,
            kind: SegmentKind::InUse,
        }],
        hosts: vec!["c1r6p2".into()],
    };
    let q = ask(&app);
    assert!(q.title.contains(" on ") && !q.counts, "{}", q.title);
    assert_eq!(q.facts, [("Computer".into(), "c1r6p2".into())]);
    assert!(q.parts.iter().any(|p| matches!(p, Part::Timeline(_))));
    // The week: the goal and its first day.
    app.modal = Some(Modal::LogTimeClock);
    let q = ask(&app);
    assert_eq!(names(&q), ["Island settings", "Done"]);
    let picks = |q: &Question| {
        q.parts
            .iter()
            .any(|p| matches!(p, Part::Pick(_, days) if days.len() == 7))
    };
    assert!(picks(&q));
    // Attendo's goal, with its week or your own.
    use crate::app::attendo::{Report, Status};
    app.attendo.view.linked = true;
    app.attendo.view.status = Status::Ready;
    app.attendo.view.report = Some(std::sync::Arc::new(Report::example(chrono::Local::now())));
    app.c.desktop_clock.follow_attendo = true;
    assert!(!picks(&ask(&app)));
    app.c.desktop_clock.follow_attendo = false;
    let q = ask(&app);
    assert!(picks(&q) && q.detail.starts_with("Attendo sets your goal, and you"));
    std::fs::remove_dir_all(home).unwrap();
}
