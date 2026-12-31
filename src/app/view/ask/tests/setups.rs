//! The three setups, page by page.

use super::*;
use crate::app::{attendo, types::BrowserInfo, Guide, LogTimeStep, PhoneStep};
use sauron::{
    phone::{Event, Stage},
    vault::{self, SpacePlan},
};

fn at(app: &mut App, page: Modal) -> Question {
    app.modal = Some(page);
    ask(app)
}

fn yes(q: &Question) -> bool {
    q.yes.as_ref().is_some_and(|c| c.msg.is_some())
}

/// Pairing under way.
fn pairing(name: &str) -> (App, PathBuf) {
    let (mut app, home) = home_app(name);
    app.count = Ok(1);
    app.open(Modal::PhoneSetup(PhoneStep::Password));
    let _ = app.update(Msg::Pass("one two".into()));
    let _ = app.update(Msg::PhonePassChecked(Ok(())));
    (app, home)
}

fn tell(app: &mut App, event: Event) -> Question {
    let id = app.phone.as_ref().expect("asked the phone").id;
    let _ = app.update(Msg::PhoneEvent(id, event));
    ask(app)
}

#[test]
fn pairing_follows_the_phone_on_one_page() {
    let (mut app, home) = pairing("setup-pair");
    let q = ask(&app);
    assert_eq!(q.title, "Getting a code ready");
    assert_eq!((q.dots, q.soft > 0), (Some((2, 3)), true));
    // Paired already or not, it asks for the scan and nothing else.
    let q = tell(&mut app, Event::Qr("FIDO:/123456".into()));
    assert_eq!(
        (q.title.as_str(), q.ring),
        ("Scan this with your phone", Ring::Code)
    );
    assert_eq!(names(&q), ["Back"]);
    let q = tell(&mut app, Event::Stage(Stage::Connecting));
    assert!(q.working && q.detail == "This takes a few seconds.");
    // Taking long: what can slow it down.
    app.phone.as_mut().unwrap().stage_at -= std::time::Duration::from_secs(9);
    assert!(ask(&app).detail.contains("headphones"));
    let q = tell(&mut app, Event::Stage(Stage::Approve));
    assert_eq!((q.title.as_str(), q.soft), ("Approve on your phone", 0));
    // Some phones need a second code: it says the first one worked.
    let _ = tell(&mut app, Event::Qr("FIDO:/654321".into()));
    let q = tell(&mut app, Event::Stage(Stage::Qr));
    assert_eq!(q.title, "Almost done");
    assert!(q.detail.contains("saved the passkey") && q.detail.contains("new code"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_phone_that_fails_can_be_asked_again() {
    let (mut app, home) = pairing("setup-again");
    let first = app.phone.as_ref().unwrap().id;
    let q = tell(
        &mut app,
        Event::Paired(Err("Couldn't reach your phone (Gone). Keep Bluetooth on, on the phone, and stay near this computer.".into())),
    );
    assert_eq!(q.title, "Couldn’t reach your phone");
    assert_eq!(names(&q), ["Back", "Try again"]);
    assert_eq!(q.facts[0].1, "Gone");
    // What the phone says after that changes nothing.
    let q = tell(&mut app, Event::Stage(Stage::Approve));
    assert_eq!(q.title, "Couldn’t reach your phone");
    // Something else is under way: it waits, and stays busy.
    app.busy = true;
    assert!(!yes(&ask(&app)));
    let _ = app.update(Msg::PhoneAgain);
    assert!(app.busy && app.phone.as_ref().unwrap().id == first);
    app.busy = false;
    let _ = app.update(Msg::PhoneAgain);
    let run = app.phone.as_ref().expect("asked again");
    assert!(run.id != first && run.failed.is_none() && run.fill.is_none());
    assert_eq!(&*app.pass, "one two");
    // Pressed twice, it's the same try.
    let again = run.id;
    let _ = app.update(Msg::PhoneAgain);
    assert_eq!(app.phone.as_ref().unwrap().id, again);
    // Back goes to the password, as typed.
    let _ = app.update(Msg::PhoneCancel);
    assert_eq!(ask(&app).title, "Your folder password");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_everyday_unlock_shows_the_phone_in_place_of_the_question() {
    let (mut app, home) = ready("setup-daily");
    app.open(Modal::Pass(Mode::Decrypt));
    let salt = [0; 32];
    let job = |salt| sauron::phone::Job::Secret {
        credential: vec![1],
        salt,
    };
    app.start_phone(job(salt), Some(PhoneFill::Pass), salt);
    let q = tell(&mut app, Event::Qr("FIDO:/123456".into()));
    assert!(q.dots.is_none() && !q.detail.contains("yourself"));
    assert_eq!(names(&q), ["Cancel"]);
    let _ = app.update(Msg::PhoneCancel);
    app.busy = true;
    app.unlock_pending_how = Some(crate::app::UnlockHow::Phone);
    let q = ask(&app);
    assert_eq!(
        (q.title.as_str(), q.detail.as_str()),
        ("Approved", "Opening your folders.")
    );
    app.busy = false;
    app.unlock_pending_how = None;
    // Where something is deleted, the approval presses nothing.
    app.modal = Some(Modal::EraseVault);
    app.start_phone(job(salt), Some(PhoneFill::Pass), salt);
    let q = tell(&mut app, Event::Qr("FIDO:/123456".into()));
    assert!(q
        .detail
        .ends_with("you still press the button here yourself."));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn phone_setup_needs_a_folder_first() {
    let (mut app, home) = home_app("setup-none");
    let q = at(&mut app, Modal::PhoneSetup(PhoneStep::Start));
    assert_eq!(names(&q), ["Not now", "Protect a folder"]);
    app.count = Ok(1);
    app.phone_enrolled = true;
    let q = at(&mut app, Modal::PhoneSetup(PhoneStep::Start));
    assert_eq!(names(&q), ["Cancel", "Continue"]);
    let q = at(&mut app, Modal::PhoneSetup(PhoneStep::Password));
    assert!(q.has_field(Typed::Password) && yes(&q));
    app.busy = true;
    app.ask.pairing = Some(Pairing::Checking);
    assert_eq!(ask(&app).title, "Checking your password");
    app.ask.pairing = Some(Pairing::Sealing);
    assert_eq!(ask(&app).title, "Almost there");
    // Busy with something else, a browser locking: the page only waits.
    app.ask.pairing = None;
    let q = ask(&app);
    assert!(q.title == "Your folder password" && !yes(&q));
    app.busy = false;
    let q = at(&mut app, Modal::PhoneSetup(PhoneStep::Done));
    assert!(q.bloom && q.dots == Some((3, 3)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn choosing_what_to_protect() {
    let (mut app, home) = home_app("setup-choose");
    let find = |id| {
        let all = sauron::browsers::BROWSERS.iter();
        all.into_iter().find(|b| b.id == id).unwrap()
    };
    app.browsers = vec![
        BrowserInfo {
            browser: find("firefox"),
            size: Some(412 << 20),
            folders: Vec::new(),
            whole: true,
            icon: None,
        },
        BrowserInfo {
            browser: find("chrome"),
            size: None,
            folders: Vec::new(),
            whole: true,
            icon: None,
        },
    ];
    let q = at(&mut app, Modal::BrowserSetup(Guide::Choose));
    assert!(!yes(&q), "nothing chosen yet");
    let rows = |q: &Question| match &q.parts[0] {
        Part::Lines(rows) => rows.iter().map(|r| r.detail.clone()).collect::<Vec<_>>(),
        _ => panic!("no rows"),
    };
    assert_eq!(
        rows(&q),
        ["412 MB", "Open it once first", "Any folder in your home"]
    );
    let _ = app.update(Msg::GuidePick("firefox", true));
    assert!(yes(&ask(&app)));
    // A path typed by hand is a click away.
    assert!(!ask(&app).has_field(Typed::Path));
    let _ = app.update(Msg::Ask(AskMsg::More));
    assert!(ask(&app).has_field(Typed::Path));
    // The system's folder window is open: what's chosen there counts.
    app.choosing_folder = true;
    assert!(!yes(&ask(&app)));
    let _ = app.update(Msg::GuideNext);
    assert!(matches!(
        app.modal,
        Some(Modal::BrowserSetup(Guide::Choose))
    ));
    // Chosen after the setup went on, it isn't added: it wouldn't be
    // protected, and the last page would say it is.
    let late = home.join("Late");
    std::fs::create_dir_all(&late).unwrap();
    app.modal = Some(Modal::BrowserSetup(Guide::Working));
    let _ = app.update(Msg::GuideFolderChosen(Ok(Some(late.display().to_string()))));
    assert!(app.guide_folders.is_empty() && !app.choosing_folder);
    app.modal = Some(Modal::BrowserSetup(Guide::Choose));
    let _ = app.update(Msg::GuideFolderChosen(Ok(Some(late.display().to_string()))));
    assert_eq!(app.guide_folders, [late]);
    // An older vault first: nothing else can be done.
    app.legacy_vault = true;
    let q = ask(&app);
    assert!(!yes(&q) && q.help.is_some() && notes(&q).len() == 1);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_space_page_says_what_becomes_of_the_originals() {
    let (mut app, home) = home_app("setup-space");
    let page = || Modal::BrowserSetup(Guide::Check);
    let q = at(&mut app, page());
    assert!(q.working && !yes(&q));
    for (plan, title) in [
        (SpacePlan::BackupAfter, "There’s room for everything"),
        (SpacePlan::MoveFirst, "Your home folder is short of space"),
    ] {
        app.guide_plan = Some(Ok(plan));
        let q = at(&mut app, page());
        assert_eq!(q.title, title);
        assert!(yes(&q) && q.detail.contains("The school can read or clear it"));
    }
    app.guide_plan = Some(Err(vault::NO_SPACE.into()));
    let q = at(&mut app, page());
    assert_eq!(
        (q.title.as_str(), names(&q)),
        ("There’s no space to do this", vec!["Back"])
    );
    // Without a backup, only the word goes on.
    app.guide_plan = Some(Err(vault::NO_BACKUP.into()));
    let q = at(&mut app, page());
    assert!(q.has_field(Typed::Delete) && !yes(&q));
    let _ = app.update(Msg::EraseText("DELETE".into()));
    assert!(yes(&ask(&app)));
    // A browser that runs comes before that, and one press closes it.
    app.guide_open = vec![("firefox", vec![1])];
    let q = ask(&app);
    assert_eq!(q.title, "Close Firefox first");
    assert_eq!(names(&q), ["Back", "Close Firefox"]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn protected_says_what_is_left_to_do() {
    let (mut app, home) = home_app("setup-done");
    app.guide_picked.insert("firefox");
    let q = at(&mut app, Modal::BrowserSetup(Guide::Working));
    assert_eq!(
        (q.title.as_str(), names(&q).len()),
        ("Protecting Firefox", 0)
    );
    app.ask.had_phone = true;
    app.guide_notes = vec![
        vault::backup_reminder(&home.join(".config/mozilla"), Path::new("/goinfre/copy")),
        "Something else.".into(),
    ];
    let q = at(&mut app, Modal::BrowserSetup(Guide::Done));
    assert_eq!(q.title, "Firefox is protected");
    assert_eq!(names(&q), ["Pair phone", "Done"]);
    assert_eq!(
        notes(&q),
        [
            "What’s protected has changed, so pair your phone again.",
            "Something else.",
            "Your backup is on this computer. Move it somewhere safe."
        ]
    );
    assert_eq!(
        q.facts,
        [("Backup of ~/.config/mozilla".into(), "/goinfre/copy".into())]
    );
    // Some were kept, some weren't: which.
    let gone = home.join(".config/chrome").display().to_string();
    app.guide_notes.push(format!(
        "{gone} is encrypted. As you chose, its original was deleted: there's no backup."
    ));
    assert_eq!(
        notes(&ask(&app)).last(),
        Some(&"There’s no backup of ~/.config/chrome.")
    );
    app.ask.had_phone = false;
    app.guide_notes =
        vec!["/x is encrypted. As you chose, its original was deleted: there's no backup.".into()];
    let q = ask(&app);
    assert_eq!(names(&q), ["Done"]);
    assert_eq!(
        notes(&q),
        ["As you chose, there’s no backup of your originals."]
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn log_time_connects_attendo_and_carries_on() {
    let (mut app, home) = home_app("setup-attendo");
    let page = || Modal::LogTimeSetup(LogTimeStep::Attendo);
    let q = at(&mut app, page());
    assert_eq!(names(&q), ["Not now", "Connect"]);
    app.ask.tried = true;
    app.attendo.view.status = attendo::Status::SigningIn;
    let q = ask(&app);
    assert_eq!(
        (q.title.as_str(), names(&q)),
        ("Sign in to Attendo", vec!["Not now"])
    );
    // Its window was closed: nothing is wrong, and it can be tried again.
    app.attendo.view.status = attendo::Status::Off;
    let q = ask(&app);
    assert_eq!(names(&q), ["Not now", "Try again"]);
    app.attendo.view.status = attendo::Status::Offline;
    let q = ask(&app);
    assert_eq!(q.title, "Couldn’t connect Attendo");
    assert!(q.detail.starts_with("Could not reach Attendo"));
    // Put off while its window was open, a sign-in that works still counts.
    for from in [LogTimeStep::Attendo, LogTimeStep::Week] {
        app.modal = Some(Modal::LogTimeSetup(from));
        let _ = app.update(Msg::AttendoResult(Ok(Some(std::sync::Arc::new(
            attendo::sample_report(),
        )))));
        assert!(matches!(
            app.modal,
            Some(Modal::LogTimeSetup(LogTimeStep::Done))
        ));
        let q = ask(&app);
        assert_eq!(q.title, "Attendo is connected");
        assert!(matches!(q.ring, Ring::Days(n) if n <= 7));
    }
    // Opened again later: what it counts, and nothing to set up.
    app.c.logtime_setup_seen = true;
    let q = at(&mut app, Modal::LogTimeSetup(LogTimeStep::Start));
    assert!(names(&q) == ["Done"] && q.dots.is_none());
    std::fs::remove_dir_all(home).unwrap();
}
