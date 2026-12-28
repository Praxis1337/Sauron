//! The app shell: windows, quitting, popups and Esc, the intro, and
//! cross-area edge cases.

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
            left_out: Vec::new(),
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
fn the_intro_shows_whats_coming_after_the_tools_and_before_the_notice() {
    use super::welcome::{Step, Welcome};
    let (mut app, home) = home_app("intro");
    for island in [true, false] {
        let intro = Welcome::intro(island);
        assert_eq!(intro.steps.contains(&Step::Island), island);
        let last = intro.last();
        app.welcome = Some(intro);
        // Every step draws, going forward and back.
        for _ in 0..last {
            let _ = app.view();
            let _ = app.update(Msg::WelcomeNext);
        }
        let _ = app.view();
        let on = |app: &App| {
            let w = app.welcome.as_ref().unwrap();
            w.at(w.step)
        };
        assert_eq!(on(&app), Step::Notice, "the closing notice stays last");
        let _ = app.update(Msg::WelcomeBack);
        assert_eq!(on(&app), Step::Coming);
        let _ = app.view();
        // Skip leads to the notice, which has to be accepted.
        let _ = app.update(Msg::WelcomeBack);
        let _ = app.update(Msg::WelcomeDone);
        assert_eq!(on(&app), Step::Notice);
        let _ = app.update(Msg::WelcomeDone);
        assert!(app.welcome.as_ref().is_some_and(|w| w.leaving.is_none()));
        assert!(!app.c.notice_accepted);
    }
    // Someone who only needs to accept the notice lands on it, not on the ideas.
    let only = Welcome::notice_only();
    assert_eq!(only.at(only.step), Step::Notice);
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
fn esc_closes_popups_whose_done_is_their_only_close() {
    let home = std::env::temp_dir().join(format!(
        "sauron-esc-done-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    for modal in [
        Modal::LogTimeClock,
        Modal::EyeRuleInfo,
        Modal::Discord,
        Modal::FocusTask(u64::MAX),
    ] {
        app.open(modal);
        let _ = app.view();
        let _ = app.update(Msg::Close);
        assert!(app.modal.is_none());
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_hidden_window_draws_nothing_and_reads_the_vault_less_often() {
    let (mut app, home) = home_app("hidden-window");
    assert!(!app.hidden);
    assert_eq!(app.vault_read_ticks(), 2);
    let _ = app.update(Msg::Background);
    // The page stays until the window is gone, so it closes on it.
    assert!(!app.hidden && !app.focused);
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden);
    assert_eq!(app.vault_read_ticks(), 10);
    let _ = app.view();
    // Shown again by any path: the page is back and the vault read at once.
    app.vault_reading = false;
    let _ = app.update(Msg::ShowWindow);
    assert!(!app.hidden);
    assert!(app.vault_reading, "read again on show");
    assert_eq!(app.vault_read_ticks(), 2);
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    let _ = app.update(Msg::ShowSettings);
    assert!(!app.hidden && app.tab == Tab::Settings);
    std::fs::remove_dir_all(home).unwrap();
}

/// The page goes empty only once the last hide asked has reached the
/// window, and never after a show.
#[test]
fn a_hide_empties_the_page_only_once_the_window_is_gone() {
    let (mut app, home) = home_app("hide-order");
    // Hidden, then shown before the hide came back: stays drawn.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::ShowWindow);
    let _ = app.update(Msg::WindowHidden);
    assert!(!app.hidden, "shown since");
    // Hide, show, hide: the first hide's answer comes while the second
    // window is still on screen.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::ShowWindow);
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert!(!app.hidden, "the later hide is still on its way");
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden);
    // A stray answer after a show changes nothing.
    let _ = app.update(Msg::ShowWindow);
    let _ = app.update(Msg::WindowHidden);
    assert!(!app.hidden && app.hides_pending == 0);
    std::fs::remove_dir_all(home).unwrap();
}

/// Open Settings from Home.
fn show_settings(app: &mut App) {
    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.update(Msg::Tab(Tab::Settings));
}

#[test]
fn new_marks_go_once_their_section_has_been_seen() {
    use crate::app::types::section::{ENCRYPTION, GENERAL, ISLAND, LOG_TIME, SHARE};
    let (mut app, home) = home_app("new-marks");
    app.focused = true;
    // Settings opens on the section it was last on: one with nothing new.
    app.settings_section = SHARE;
    // An account from an older version: the marks are there to see.
    assert!(app.new_marks_anywhere() && app.new_marks_in(ISLAND));
    assert!(!app.new_marks_in(SHARE), "nothing new in that section");
    // A section on screen is seen and saved at once (a quit or a logout
    // keeps it), and its marks stay for that visit.
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ISLAND));
    let _ = app.view();
    assert!(!Config::load(&app.p).unwrap().new_marks_unseen(ISLAND));
    assert!(app.new_marks_in(ISLAND), "still there on the first visit");
    assert!(app.new_marks_glinting());
    let _ = app.update(Msg::Tab(Tab::Home));
    assert!(!app.new_marks_in(ISLAND));
    assert!(app.new_marks_in(LOG_TIME) && app.new_marks_anywhere());
    // Each section changed to is seen, too.
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(LOG_TIME));
    let _ = app.update(Msg::SettingsSection(GENERAL));
    assert!(app.new_marks_in(LOG_TIME) && app.new_marks_in(GENERAL));
    let _ = app.view();
    // A hidden window shows nothing: a section changed to then isn't seen.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    let _ = app.update(Msg::SettingsSection(ENCRYPTION));
    assert!(Config::load(&app.p).unwrap().new_marks_unseen(ENCRYPTION));
    let _ = app.update(Msg::ShowWindow);
    // Left without the sidebar (gocryptfs installed from Settings ›
    // Encryption opens the Vault): the marks seen are gone all the same.
    app.tab = Tab::Vault;
    let _ = app.update(Msg::Frame);
    assert!(!app.new_marks_in(ENCRYPTION) && !app.new_marks_in(GENERAL));
    // It's saved: the next start doesn't show them again.
    let next = Config::load(&app.p).unwrap();
    for seen in [ISLAND, LOG_TIME, GENERAL, ENCRYPTION] {
        assert!(!next.new_marks_unseen(seen));
    }
    assert!(!app.new_marks_anywhere());
    // Reduce motion keeps the marks still.
    app.c.reduce_motion = Some(true);
    assert!(!app.new_marks_glinting());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn opening_settings_straight_to_a_section_leaves_the_one_before_unseen() {
    use crate::app::types::section::{GENERAL, ISLAND, KEYBOARD, PROTECTION};
    // Home's status card, Log time's "Island settings" and the shortcuts
    // list each open Settings on a section of their own: General, where
    // Settings was last, never came on screen.
    for (name, msg, lands_on) in [
        ("status", Msg::StatusSettings, PROTECTION),
        ("island", Msg::IslandSettings, ISLAND),
        ("shortcuts", Msg::ShowShortcuts, KEYBOARD),
    ] {
        let (mut app, home) = home_app(&format!("new-marks-straight-{name}"));
        app.focused = true;
        assert_eq!(app.settings_section, GENERAL);
        let _ = app.update(msg);
        assert_eq!((app.tab, app.settings_section), (Tab::Settings, lands_on));
        let saved = Config::load(&app.p).unwrap();
        assert!(
            saved.new_marks_unseen(GENERAL),
            "{name}: General's marks used up though General was never shown"
        );
        // The section it did open on is seen.
        assert_eq!(
            !saved.new_marks_unseen(ISLAND),
            lands_on == ISLAND,
            "{name}"
        );
        let _ = app.update(Msg::Tab(Tab::Home));
        assert!(app.new_marks_in(GENERAL), "{name}");
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn new_marks_wait_while_the_intro_or_a_popup_covers_settings() {
    use super::welcome::Welcome;
    use crate::app::types::section::GENERAL;
    let unseen = |app: &App| Config::load(&app.p).is_ok_and(|c| c.new_marks_unseen(GENERAL));
    // The notice to accept again covers the whole window.
    let (mut app, home) = home_app("new-marks-covered");
    app.focused = true;
    app.c.welcome_seen = true;
    app.welcome = Some(Welcome::notice_only());
    let _ = app.update(Msg::ShowSettings);
    assert_eq!(app.tab, Tab::Settings);
    assert!(unseen(&app), "General seen while the intro covered it");
    // A popup over Settings: its blurred page isn't read either.
    app.welcome = None;
    app.open(Modal::Discord);
    let _ = app.update(Msg::Frame);
    assert!(unseen(&app), "General seen under a popup");
    // Uncovered, the section is on screen: seen.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    assert!(!unseen(&app));
    assert!(app.new_marks_in(GENERAL), "still there on this visit");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn new_marks_seen_do_not_come_back_when_the_window_is_shown_again() {
    use crate::app::types::section::ENCRYPTION;
    let (mut app, home) = home_app("new-marks-hide-show");
    app.focused = true;
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ENCRYPTION));
    assert!(!Config::load(&app.p).unwrap().new_marks_unseen(ENCRYPTION));
    assert!(app.new_marks_in(ENCRYPTION), "there for this visit");
    // The window closes (Sauron stays in the background) and is opened
    // again later, still on that section: that was another visit.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden);
    let _ = app.update(Msg::ShowWindow);
    assert!(!app.hidden);
    assert!(
        !app.new_marks_in(ENCRYPTION),
        "marks seen before still say New after a hide and show"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn island_marks_wait_for_the_island_to_be_on() {
    use crate::app::types::section::ISLAND;
    let (mut app, home) = home_app("new-marks-island-off");
    app.focused = true;
    // Off, Settings › Island shows only its switch: nothing new to point at,
    // and a visit doesn't use its marks up.
    app.c.desktop_clock.enabled = false;
    assert!(!app.new_marks_in(ISLAND));
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ISLAND));
    let _ = app.view();
    let _ = app.update(Msg::Tab(Tab::Home));
    // On again, its new rows carry them.
    app.c.desktop_clock.enabled = true;
    assert!(app.new_marks_in(ISLAND));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_new_account_sees_no_new_marks() {
    use super::welcome::Welcome;
    let (mut app, home) = home_app("new-marks-fresh");
    app.c.welcome_seen = false;
    let mut intro = Welcome::notice_only();
    intro.agreed = true;
    app.welcome = Some(intro);
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.c.welcome_seen);
    assert!(!app.new_marks_anywhere(), "nothing to compare with");
    // Someone who had Sauron already keeps theirs through the same intro.
    let (mut old, old_home) = home_app("new-marks-updated");
    old.c.welcome_seen = true;
    let mut intro = Welcome::notice_only();
    intro.agreed = true;
    old.welcome = Some(intro);
    let _ = old.update(Msg::WelcomeDone);
    assert!(old.new_marks_anywhere());
    std::fs::remove_dir_all(home).unwrap();
    std::fs::remove_dir_all(old_home).unwrap();
}

#[test]
fn the_island_preview_shows_the_row_pointed_at_or_just_changed() {
    use crate::app::desktop_clock::{Change, Tool};
    use crate::app::types::{section::ISLAND, IslandRow};
    let (mut app, home) = home_app("island-preview");
    app.focused = true;
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ISLAND));
    assert_eq!(
        app.island_preview.0,
        IslandRow::Show,
        "it starts from the island"
    );
    // The pointer over a row shows it; staying on it doesn't start it again.
    let _ = app.update(Msg::IslandPreview(IslandRow::Alerts));
    let since = app.island_preview.1;
    assert_eq!(app.island_preview.0, IslandRow::Alerts);
    let _ = app.update(Msg::IslandPreview(IslandRow::Alerts));
    assert_eq!(app.island_preview.1, since);
    // Every state draws, with the island docked, floating or off.
    let rows = [
        IslandRow::Show,
        IslandRow::Dock,
        IslandRow::Timer,
        IslandRow::Seconds,
        IslandRow::Notifications,
        IslandRow::Dnd,
        IslandRow::Focus,
        IslandRow::Breaks,
        IslandRow::Privacy,
        IslandRow::Alerts,
        IslandRow::Share,
        IslandRow::Calls,
        IslandRow::OneAtATime,
    ];
    for (enabled, docked) in [(true, true), (true, false), (false, true)] {
        app.c.desktop_clock.enabled = enabled;
        app.c.desktop_clock.docked = docked;
        for row in rows {
            let _ = app.update(Msg::IslandPreview(row));
            let _ = app.view();
        }
    }
    // A change made in Settings shows its own row; others leave it be.
    assert_eq!(IslandRow::of(Change::Dnd(true)), Some(IslandRow::Dnd));
    assert_eq!(
        IslandRow::of(Change::Tool(Tool::Share, false)),
        Some(IslandRow::Share)
    );
    assert_eq!(
        IslandRow::of(Change::PauseInCalls(false)),
        Some(IslandRow::Calls)
    );
    assert_eq!(IslandRow::of(Change::Goal(30)), None);
    // Opening Settings again starts from the island itself.
    show_settings(&mut app);
    assert_eq!(app.island_preview.0, IslandRow::Show);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_popup_opened_while_hidden_gets_its_blurred_page_on_show() {
    let (mut app, home) = home_app("hidden-popup");
    // Long enough ago for a popup opened then to have begun fading in.
    let long_ago = Instant::now();
    std::thread::sleep(Duration::from_millis(120));
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    // An empty window has no picture to take.
    let _ = app.update(Msg::ShowDiscord);
    assert!(app.modal.is_some());
    assert!(app.backdrop.since.is_none() && app.backdrop.seen.is_none());
    let opened = app.opened;
    std::thread::sleep(Duration::from_millis(5));
    let _ = app.update(Msg::ShowWindow);
    assert!(app.opened > opened, "it fades in as the window shows");
    // The window's last frame is the empty one drawn while hidden: the
    // picture waits for frames of the page, and the popup isn't drawn yet.
    assert!(
        app.backdrop.since.is_none(),
        "taken before the page was drawn"
    );
    assert!(app.page_still_due(), "the popup waits, undrawn");
    // Undrawn however long it has been open: drawn now, it would be in
    // its own picture.
    assert_eq!(
        app.backdrop_fade(long_ago),
        0.,
        "drawn before its picture was taken"
    );
    // The frames to count come to a window without the keyboard, too.
    app.focused = false;
    assert!(app.animating(), "no frames come to be counted");
    app.focused = true;
    // A background job ending with nothing to say draws nothing.
    let _ = app.update(Msg::Nothing);
    let _ = app.update(Msg::Nothing);
    assert!(
        app.page_still_due() && app.backdrop.since.is_none(),
        "counted as frames of the page"
    );
    let _ = app.update(Msg::Frame);
    assert!(
        app.backdrop.since.is_none(),
        "one frame may still be on its way"
    );
    let _ = app.update(Msg::Frame);
    assert_eq!(app.backdrop.seen, Some(app.opened));
    assert!(app.backdrop.since.is_some());
    // Hiding and showing again with the picture taken changes nothing:
    // the popup is there at once, not held back for a picture it has.
    app.c.reduce_motion = Some(true);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(app.backdrop_fade(app.opened), 1.);
    let opened = app.opened;
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    let _ = app.update(Msg::ShowWindow);
    assert_eq!(app.opened, opened);
    assert!(app.page_still_due());
    assert_eq!(app.backdrop_fade(app.opened), 1., "drawn as it was");
    std::fs::remove_dir_all(home).unwrap();
}

/// With slow first frames the picture is taken late, and the popup fades
/// in from then: frames keep coming until it's all there.
#[test]
fn a_popup_shown_on_slow_frames_gets_frames_until_it_has_faded_in() {
    for calm in [false, true] {
        let (mut app, home) = home_app(&format!("late-popup-{calm}"));
        app.welcome = None;
        app.tab = Tab::Vault;
        app.c.reduce_motion = Some(calm);
        let _ = app.update(Msg::Background);
        let _ = app.update(Msg::WindowHidden);
        let _ = app.update(Msg::ShowDiscord);
        let _ = app.update(Msg::ShowWindow);
        // No frame for so long that the wait for them runs out.
        while app.page_still_due() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = app.update(Msg::Frame);
        assert!(app.backdrop.since.is_some(), "calm {calm}");
        // Asked first: a stall between the two lines can't fail it.
        let mut frames = app.animating();
        let mut fade = app.backdrop_fade(app.opened);
        assert!(fade < 1., "calm {calm}: nothing left to check");
        let mut polls = 0;
        while fade < 1. {
            assert!(
                frames,
                "calm {calm}: frames stopped with the popup at {fade}, {polls} polls in"
            );
            std::thread::sleep(Duration::from_millis(8));
            polls += 1;
            frames = app.animating();
            fade = app.backdrop_fade(app.opened);
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}

/// The vault's background reading reuses one thread instead of starting
/// a new one every few seconds.
#[test]
fn background_vault_reads_come_back_from_one_thread() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let worker = super::helpers::Worker::new();
    let ids: Vec<_> = (0..3)
        .map(|_| {
            runtime
                .block_on(worker.run(|| std::thread::current().id()))
                .unwrap()
        })
        .collect();
    assert!(ids.iter().all(|id| *id == ids[0]));
    assert_ne!(ids[0], std::thread::current().id());
    // A job that panics loses only its own answer.
    assert!(runtime
        .block_on(worker.run(|| -> u8 { panic!("test panic") }))
        .is_err());
    assert_eq!(runtime.block_on(worker.run(|| 7)).unwrap(), 7);
}

/// A pinned page opens on the press, like the others; held and moved, it
/// still changes place.
#[test]
fn a_pinned_page_opens_on_the_press_and_can_still_be_dragged() {
    let (mut app, home) = calm_app("pin-press");
    app.c.ui.sidebar_pins = Some(vec![Tab::Eyes, Tab::Share]);
    let _ = app.update(Msg::SideDragStart(Tab::Eyes));
    assert_eq!(app.tab, Tab::Eyes);
    let _ = app.update(Msg::SideDragEnd);
    assert_eq!(app.c.ui.pins(), [Tab::Eyes, Tab::Share], "only a click");
    let _ = app.update(Msg::SideDragStart(Tab::Eyes));
    let _ = app.update(Msg::SideDragMove(100.));
    let _ = app.update(Msg::SideDragMove(140.));
    let _ = app.update(Msg::SideDragEnd);
    assert_eq!(app.c.ui.pins(), [Tab::Share, Tab::Eyes]);
    assert_eq!(app.tab, Tab::Eyes);
    // The first pin is the list's first page.
    let _ = app.update(Msg::SideJump(1));
    assert_eq!(app.tab, Tab::Share);
    std::fs::remove_dir_all(home).unwrap();
}

/// Someone who had Sauron before a big update, looking at its window.
fn updated_app(name: &str) -> (App, std::path::PathBuf) {
    let (mut app, home) = home_app(name);
    app.welcome = None;
    app.modal = None;
    app.focused = true;
    app.c.reduce_motion = Some(true);
    app.c.welcome_seen = true;
    app.c.notice_accepted = true;
    app.c.beta_intro_revision = sauron::config::BETA_INTRO_REVISION;
    (app, home)
}

#[test]
fn whats_new_opens_once_after_an_update_and_waits_for_a_popup() {
    use super::welcome::Step;
    let (mut app, home) = updated_app("news-once");
    // The unlock prompt comes first, and a hidden window sees nothing.
    app.modal = Some(Modal::Discord);
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none());
    app.modal = None;
    app.hidden = true;
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none());
    app.hidden = false;
    let _ = app.update(Msg::Frame);
    let tour = app.welcome.as_ref().expect("What's new");
    assert!(tour.news);
    assert_eq!(tour.counted() as usize, tour.steps.len());
    // Every step draws; Next on the last one changes nothing.
    for _ in 0..4 {
        let _ = app.view();
        let _ = app.update(Msg::WelcomeNext);
    }
    let w = app.welcome.as_ref().unwrap();
    assert_eq!(w.at(w.step), Step::NewAttendo);
    // Done closes it, with nothing to accept, and it's remembered.
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.welcome.is_none());
    assert!(!Config::load(&app.p).unwrap().news_unseen());
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none(), "once");
    // Settings shows it again.
    let _ = app.update(Msg::ShowNews);
    assert!(app.welcome.as_ref().is_some_and(|w| w.news));
    let _ = app.update(Msg::Close);
    assert!(app.welcome.is_none(), "Esc closes it");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn whats_new_leads_to_the_island_s_settings_but_the_intro_cannot_be_left_by_it() {
    use super::welcome::Welcome;
    use crate::app::types::section::ISLAND;
    let (mut app, home) = updated_app("news-island");
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_some());
    let _ = app.update(Msg::WelcomeIsland);
    assert!(app.welcome.is_none());
    assert_eq!((app.tab, app.settings_section), (Tab::Settings, ISLAND));
    assert!(!app.c.news_unseen());
    app.welcome = Some(Welcome::intro(true));
    let _ = app.update(Msg::WelcomeIsland);
    assert!(app.welcome.is_some(), "its notice comes first");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn someone_new_sees_the_intro_and_not_whats_new_after_it() {
    use super::welcome::Welcome;
    let (mut app, home) = updated_app("news-new");
    (app.c.welcome_seen, app.c.notice_accepted) = (false, false);
    app.c.beta_intro_revision = 0;
    let _ = app.update(Msg::Frame);
    assert!(app.welcome.is_none(), "the intro isn't done");
    let mut intro = Welcome::intro(true);
    (intro.step, intro.agreed) = (intro.last(), true);
    app.welcome = Some(intro);
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.welcome.is_none() && !app.c.news_unseen());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn someone_who_only_had_the_notice_left_sees_whats_new_next() {
    use super::welcome::Welcome;
    let (mut app, home) = updated_app("news-after-notice");
    app.c.notice_accepted = false;
    let mut notice = Welcome::notice_only();
    notice.agreed = true;
    app.welcome = Some(notice);
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.c.notice_accepted);
    assert!(app.welcome.as_ref().is_some_and(|w| w.news));
    std::fs::remove_dir_all(home).unwrap();
}

/// Left open behind other windows, What's new keeps nothing from the
/// person: not the island, not a page or a password they're asked for.
#[test]
fn whats_new_makes_way_for_anything_asked_for() {
    let (mut app, home) = updated_app("news-way");
    let _ = app.update(Msg::Frame);
    assert!(app.toured());
    app.focused = false;
    assert!(app.welcome.is_some() && !app.toured(), "the island is back");
    // A sheet: shown, and the tour comes again after it.
    app.open(Modal::Discord);
    assert!(app.welcome.is_none() && app.c.news_unseen());
    app.focused = true;
    let _ = app.update(Msg::Close);
    assert!(app.welcome.is_some());
    // Its window closed: seen.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden && app.welcome.is_none() && !app.c.news_unseen());
    // The intro stays: its notice has to be accepted.
    app.welcome = Some(super::welcome::Welcome::intro(true));
    app.end_news();
    assert!(app.toured());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn whats_new_left_behind_does_not_stop_attendo_or_cover_settings() {
    let (mut app, home) = updated_app("news-behind");
    let _ = app.update(Msg::Frame);
    app.c.desktop_clock.attendo_linked = true;
    let refresh = || Msg::Attendo(crate::app::attendo::Command::Refresh);
    let _ = app.update(refresh());
    assert!(!app.attendo.view.busy(), "not under the tour");
    app.focused = false;
    let _ = app.update(refresh());
    assert!(app.welcome.is_some() && app.attendo.view.busy());
    // Settings asked for, by a second launch: shown, not the tour.
    let _ = app.update(Msg::ShowSettings);
    assert!(app.welcome.is_none() && app.tab == Tab::Settings);
    std::fs::remove_dir_all(home).unwrap();
}

/// The people at the foot of Settings › General ask for frames only while
/// their rows show: not with Reduce motion, not under a sheet or the
/// palette, and not for rows seen on an earlier visit to the page.
#[test]
fn the_people_in_general_move_only_while_they_show() {
    use crate::app::{
        credits::Event,
        types::section::{GENERAL, SHARE},
    };
    let (mut app, home) = home_app("credits");
    app.welcome = None;
    app.modal = None;
    app.focused = true;
    app.c.reduce_motion = Some(false);
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(GENERAL));
    // The test keeps no time: a row is seen an hour from now, so it's
    // still arriving however slowly these lines run.
    let far = Instant::now() + Duration::from_secs(3600);
    let see = |app: &mut App, i: usize| {
        let since = app.credits_since();
        app.credits.pace(true, Instant::now());
        app.credits.hear(Event::Shown(i), since, far);
    };
    // Nothing of them in view yet: nothing moves.
    assert!(!app.credits_moving(Instant::now()) && !app.credits_arriving(far));
    let _ = app.view();
    // A row scrolls into view: it arrives, then its snow keeps falling.
    see(&mut app, 2);
    assert!(app.credits_arriving(far) && app.credits_moving(Instant::now()));
    assert!(app.animating());
    assert!(
        !app.credits_arriving(far + Duration::from_secs(30)) && app.credits_moving(Instant::now())
    );
    let _ = app.update(Msg::Credits(Event::Over(2, true)));
    let _ = app.view();
    // Behind other windows it still finishes arriving, then rests.
    app.focused = false;
    assert!(app.animating(), "it finishes arriving");
    assert!(app.credits_arriving(far) && !app.credits_moving(Instant::now()));
    app.focused = true;
    // A sheet or the palette over the page: the snow waits.
    app.open(Modal::Discord);
    assert!(!app.credits_moving(Instant::now()));
    app.modal = None;
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette.is_some() && !app.credits_moving(Instant::now()));
    let _ = app.update(Msg::PaletteClose);
    app.palette_closing = None;
    assert!(app.credits_moving(Instant::now()));
    // Reduce motion: all of it is there, and still.
    app.c.reduce_motion = Some(true);
    assert!(!app.credits_moving(Instant::now()) && !app.credits_arriving(far));
    let _ = app.view();
    app.c.reduce_motion = Some(false);
    // Scrolled out of view again.
    let _ = app.update(Msg::Credits(Event::Hidden(2)));
    assert!(!app.credits_moving(Instant::now()));
    // Seen, then the section was left: on coming back it has to be seen
    // again before it moves.
    let _ = app.update(Msg::Credits(Event::Shown(0)));
    assert!(app.credits_moving(Instant::now()));
    let _ = app.update(Msg::SettingsSection(SHARE));
    assert!(!app.credits_moving(Instant::now()));
    let _ = app.update(Msg::SettingsSection(GENERAL));
    assert!(
        !app.credits_moving(Instant::now()),
        "seen on the earlier visit"
    );
    let _ = app.update(Msg::Credits(Event::Shown(0)));
    assert!(app.credits_moving(Instant::now()));
    // Every layout draws, in both themes: the button under the words
    // (920), beside them (980, 1240),
    // and the sections as tabs (780).
    for theme in [
        sauron::config::ThemeMode::Dark,
        sauron::config::ThemeMode::Light,
    ] {
        app.c.theme = theme;
        for width in [780., 920., 980., 1240.] {
            app.window_size = iced::Size::new(width, 640.);
            let _ = app.view();
        }
    }
    // Left alone they come to rest, and the page asks for no more frames
    // until the pointer is on one of them.
    let since = app.credits_since();
    let late = Instant::now() + Duration::from_secs(20);
    app.pace_credits_at(late);
    assert!(app.credits.showing(since) && !app.credits_moving(late));
    app.credits.hear(Event::Over(0, true), since, late);
    app.pace_credits_at(late);
    assert!(app.credits_moving(late));
    // Another page: nothing of them moves there.
    let _ = app.update(Msg::Tab(Tab::Home));
    assert!(!app.credits_moving(Instant::now()));
    std::fs::remove_dir_all(home).unwrap();
}

/// The people's arrival plays once: Sauron remembers it has, and from
/// then on they're simply there, after a restart too.
#[test]
fn the_people_arrive_once_and_it_is_remembered() {
    use crate::app::{credits::Event, types::section::GENERAL};
    let (mut app, home) = home_app("credits-once");
    app.welcome = None;
    app.modal = None;
    app.focused = true;
    app.c.reduce_motion = Some(false);
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(GENERAL));
    let since = app.credits_since();
    let after = |s: u64| since + Duration::from_secs(s);
    // Seen for the first time: it arrives, and nothing is saved before
    // it has.
    app.credits.pace(true, since);
    app.credits.hear(Event::Shown(0), since, since);
    assert!(app.credits_arriving(since));
    app.pace_credits_at(since);
    assert!(!app.c.credits_seen);
    // One row arrived, the others never looked at: not remembered.
    app.pace_credits_at(after(10));
    assert!(!app.c.credits_seen);
    // Under a sheet the arrival waits, and nothing is remembered there.
    app.credits.pace(true, after(10));
    app.credits.hear(Event::Shown(1), since, after(10));
    app.credits.hear(Event::Shown(2), since, after(10));
    app.open(Modal::Discord);
    app.pace_credits_at(after(10));
    assert!(!app.credits_arriving(after(10)));
    app.pace_credits_at(after(30));
    assert!(!app.c.credits_seen);
    app.modal = None;
    // All three arrived, in sight: remembered, on disk too.
    app.pace_credits_at(after(30));
    assert!(app.credits_arriving(after(30)) && !app.c.credits_seen);
    app.pace_credits_at(after(40));
    assert!(app.c.credits_seen);
    assert!(Config::load(&app.p).unwrap().credits_seen);
    // A row scrolled out and back on the same visit still arrives.
    app.credits.hear(Event::Hidden(2), since, after(50));
    app.credits.hear(Event::Shown(2), since, after(50));
    assert!(app.credits_arriving(after(50)));
    // The next visit: nothing arrives, the rows are there and the snow
    // still falls.
    let _ = app.update(Msg::Tab(Tab::Home));
    show_settings(&mut app);
    let _ = app.update(Msg::Credits(Event::Shown(2)));
    assert!(!app.credits_arriving(app.credits_since()) && app.credits_moving(Instant::now()));
    let _ = app.view();
    // After a restart it's the same.
    let config = Config::load(&app.p).unwrap();
    let (mut again, _) = App::new((app.p.clone(), config, Tab::Settings));
    again.welcome = None;
    again.modal = None;
    again.focused = true;
    again.c.reduce_motion = Some(false);
    again.settings_section = GENERAL;
    let _ = again.update(Msg::Credits(Event::Shown(0)));
    assert!(!again.credits_arriving(again.credits_since()) && again.credits_moving(Instant::now()));
    let _ = again.view();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_that_cant_be_read_are_never_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let home = std::env::temp_dir().join(format!("sg-unread-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let mine = Config {
        theme: ThemeMode::Light,
        focus_vault: Some(home.join("Notes")),
        ..Config::default()
    };
    mine.save_atomic(&paths).unwrap();
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&paths.settings_file, mode).unwrap()
    };
    allow(0o000);
    let (c, warnings, _) = Config::load_at_start(&paths).unwrap();
    assert_eq!(warnings.len(), 1);
    // Someone who had settings isn't new here.
    assert!(c.welcome_seen && c.notice_accepted && !c.news_unseen());
    let (mut app, _) = App::new((paths.clone(), c, Tab::Home));
    let file = paths.settings_file.display().to_string();
    assert!(app.notice.contains(&file), "{}", app.notice);
    // Not saved, even once the file could be: these aren't its settings.
    allow(0o600);
    app.notice.clear();
    let _ = app.update(Msg::SetTheme(ThemeMode::Dark));
    assert_eq!(app.c.theme, ThemeMode::Dark, "for now");
    assert!(app.notice.starts_with("Not saved") && app.notice.contains(&file));
    // The next start has them all.
    let (again, ..) = Config::load_at_start(&paths).unwrap();
    assert_eq!(again, mine);
    std::fs::remove_dir_all(home).unwrap();
}

fn go(app: &mut App, tabs: &[Tab]) {
    for t in tabs {
        let _ = app.update(Msg::Tab(*t));
    }
}

/// An alert, and Show activity in its own window.
fn activity_from_the_window(app: &mut App) {
    app.c.auto_alert_modal = true;
    let _ = app.update(Msg::Simulate);
    assert!(app.alert.is_some());
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Activity, None))));
}

/// The same with no window for it: the alert shows inside Sauron.
fn activity_from_the_sheet(app: &mut App) {
    app.c.auto_alert_modal = true;
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::AlertClosed(Err("no display".into())));
    assert!(matches!(app.modal, Some(Modal::Threat(..))));
    let _ = app.update(Msg::ShowActivity);
    assert!(app.modal.is_none());
}

#[test]
fn an_alert_s_show_activity_is_a_page_change_like_any_other() {
    for (name, show) in [
        ("activity-window", activity_from_the_window as fn(&mut App)),
        ("activity-sheet", activity_from_the_sheet),
    ] {
        let (mut app, home) = updated_app(name);
        app.c.news_revision = u32::MAX as _;
        // Back goes to the page it came from, and the next page counts.
        go(&mut app, &[Tab::Monitor, Tab::Home]);
        show(&mut app);
        assert_eq!(app.tab, Tab::Monitor);
        let _ = app.update(Msg::SideBack);
        assert_eq!(app.tab, Tab::Home, "{name}");
        go(&mut app, &[Tab::Monitor, Tab::Vault]);
        let _ = app.update(Msg::SideBack);
        assert_eq!(app.tab, Tab::Monitor, "{name}");
        // It ends Home's Customize.
        app.alert_window_failed = false;
        go(&mut app, &[Tab::Home]);
        let _ = app.update(Msg::HomeCustomize(true));
        show(&mut app);
        assert!(!app.home.editing, "{name}");
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn back_after_a_tasks_link_returns_to_the_note() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = updated_app("tasks-link");
    app.c.news_revision = u32::MAX as _;
    go(&mut app, &[Tab::Notes]);
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Tasks".into())));
    assert_eq!(app.tab, Tab::Focus);
    let _ = app.update(Msg::SideBack);
    assert_eq!(app.tab, Tab::Notes);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn page_shortcuts_wait_for_popups_and_tours_to_close() {
    let (mut app, home) = updated_app("shortcuts-wait");
    app.c.logtime_setup_seen = false;
    app.c.news_revision = u32::MAX as _;
    go(&mut app, &[Tab::Settings, Tab::Home, Tab::Vault, Tab::Home]);
    let _ = app.update(Msg::SideBack);
    assert_eq!(app.tab, Tab::Vault);
    let listed = app.side_listed();
    let logtime = listed.iter().position(|t| *t == Tab::LogTime).unwrap() + 1;
    // Each would go to another page.
    let stays = |app: &mut App, what: &str| {
        for msg in [Msg::SideJump(logtime), Msg::SideBack, Msg::SideForward] {
            let _ = app.update(msg);
            assert_eq!(app.tab, Tab::Vault, "{what}");
        }
    };
    let _ = app.update(Msg::ShowDiscord);
    assert!(app.modal.is_some());
    stays(&mut app, "a popup");
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette.is_some());
    stays(&mut app, "the palette");
    let _ = app.update(Msg::Close);
    // What's new stays at its step, and the intro gets no popup under it.
    app.c.news_revision = 0;
    let _ = app.update(Msg::Frame);
    let _ = app.update(Msg::WelcomeNext);
    stays(&mut app, "What's new");
    assert!(app.welcome.as_ref().is_some_and(|w| w.news && w.step == 1));
    app.welcome = Some(super::welcome::Welcome::intro(true));
    stays(&mut app, "the intro");
    assert!(app.modal.is_none() && app.welcome.is_some());
    // Nothing over the page: they work again.
    app.welcome = None;
    app.c.news_revision = u32::MAX as _;
    let _ = app.update(Msg::SideBack);
    assert_eq!(app.tab, Tab::Home);
    std::fs::remove_dir_all(home).unwrap();
}

/// Leaving the page before the people have all arrived doesn't use the
/// arrival up: it plays again on the next visit, and is remembered then.
#[test]
fn an_arrival_left_early_plays_again() {
    use crate::app::{credits::Event, types::section::GENERAL};
    let (mut app, home) = home_app("credits-early");
    app.welcome = None;
    app.modal = None;
    app.focused = true;
    app.c.reduce_motion = Some(false);
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(GENERAL));
    for i in 0..3 {
        let _ = app.update(Msg::Credits(Event::Shown(i)));
    }
    // Left at once, then back.
    let _ = app.update(Msg::Tab(Tab::Home));
    assert!(!app.c.credits_seen);
    show_settings(&mut app);
    let since = app.credits_since();
    assert!(
        !app.credits_moving(Instant::now()),
        "not there before they're seen again"
    );
    app.credits.pace(true, since);
    for i in 0..3 {
        app.credits.hear(Event::Shown(i), since, since);
    }
    assert!(app.credits_arriving(since), "it plays again");
    app.pace_credits_at(since + Duration::from_secs(10));
    assert!(app.c.credits_seen && Config::load(&app.p).unwrap().credits_seen);
    // With Reduce motion the rows are there without arriving, and that
    // isn't remembered as the arrival: it still plays once motion is on.
    let (mut calm, calm_home) = calm_app("credits-calm");
    calm.focused = true;
    show_settings(&mut calm);
    let _ = calm.update(Msg::SettingsSection(GENERAL));
    for i in 0..3 {
        let _ = calm.update(Msg::Credits(Event::Shown(i)));
    }
    let _ = calm.update(Msg::Tab(Tab::Home));
    assert!(!calm.c.credits_seen);
    calm.c.reduce_motion = Some(false);
    show_settings(&mut calm);
    let since = calm.credits_since();
    calm.credits.pace(true, since);
    calm.credits.hear(Event::Shown(0), since, since);
    assert!(calm.credits_arriving(since));
    std::fs::remove_dir_all(home).unwrap();
    std::fs::remove_dir_all(calm_home).unwrap();
}
