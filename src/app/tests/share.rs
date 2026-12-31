//! Cluster Share: the Home card, the PIN prompt, lookups and vault saves.

use super::*;
use crate::app::update::share::SendPayload;
use iced::widget::text_editor::{Action, Edit};
use sauron::share::{PeerInfo, ShareCmd, ShareEvent};
use std::fs;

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
        resume_id: None,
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

    // Listening can last all day: its dot is still, so Home isn't redrawn.
    app.share.pin = "982141".into();
    let _ = app.update(Msg::ShareToggleReceive(true));
    assert!(app.share.receiving && !app.share.home_animating());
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
        resume_id: None,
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
    app.focused = false;
    let said = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
        id: 2,
        saved_to: Some(home.join("Downloads/weights.bin")),
        received_text: None,
    }));
    assert!(said.units() > 0, "a notification says it");
    app.focused = true;
    assert!(app.share.active_transfer().is_none());
    let done = app.share.recent_done().expect("recent saved");
    // Said in a notification when the window isn't in front.
    use crate::app::update::share::ended_text;
    let mut t = app.share.transfers[0].clone();
    let peer = t.peer_host.clone();
    assert_eq!(
        ended_text(&t),
        Some(format!("weights.bin received from {peer}."))
    );
    t.direction = TransferDirection::Send;
    t.left_out = vec!["work/secret.txt".into()];
    assert_eq!(
        ended_text(&t),
        Some(format!(
            "weights.bin sent to {peer}, but 1 left out: work/secret.txt."
        ))
    );
    t.state = TransferState::Failed("Connection lost".into());
    assert_eq!(
        ended_text(&t),
        Some(format!(
            "weights.bin wasn't sent to {peer}: Connection lost"
        ))
    );
    t.state = TransferState::Cancelled;
    assert_eq!(ended_text(&t), None);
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
fn esc_cancels_the_share_pin_prompt_only_on_the_share_page() {
    use sauron::share::PeerInfo;
    let home = std::env::temp_dir().join(format!(
        "sauron-esc-pin-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.share.pin_target = Some(PeerInfo {
        host: "test".into(),
        user: "peer".into(),
        ip: "127.0.0.1".parse().unwrap(),
        tcp_port: 4242,
        relation: "local".into(),
        receiving: true,
    });
    app.share.pin_input = "123".into();

    // Another page: the prompt it can't see stays.
    app.tab = Tab::Home;
    let _ = app.update(Msg::Close);
    assert!(app.share.pin_target.is_some());

    app.tab = Tab::Share;
    let _ = app.update(Msg::Close);
    assert!(app.share.pin_target.is_none());
    assert!(app.share.pin_input.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_share_folder_that_cant_be_kept_is_refused_and_settings_still_save() {
    let (mut app, home) = calm_app("share-folder-name");
    let good = home.join("Received");
    std::fs::create_dir(&good).unwrap();
    let choose =
        |dir: &std::path::Path| Msg::ShareSaveDirChosen(Ok(Some(dir.display().to_string())));
    let _ = app.update(choose(&good));
    for name in ["My files ", "My\tfiles"] {
        let _ = app.update(choose(&home.join(name)));
        assert_eq!(app.c.share_save_dir, Some(good.clone()), "{name:?}");
        assert!(matches!(&app.share.banner, Some((why, true)) if why.contains("Rename it")));
    }
    let _ = app.update(Msg::SetTheme(ThemeMode::Dark));
    let saved = Config::load(&app.p).unwrap();
    assert_eq!(saved.theme, ThemeMode::Dark);
    assert_eq!(saved.share_save_dir, Some(good.clone()));
    // Choosing one that works takes the message away.
    let _ = app.update(choose(&good));
    assert!(app.share.banner.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

fn post(n: u8, receiving: bool) -> sauron::share::PeerInfo {
    sauron::share::PeerInfo {
        host: format!("c2r9p{n}"),
        user: "peer".into(),
        ip: std::net::IpAddr::from([10, 12, 9, n]),
        tcp_port: 41337,
        relation: "same row".into(),
        receiving,
    }
}

type Cmds = tokio::sync::mpsc::UnboundedReceiver<sauron::share::ShareCmd>;

/// An app on `tab` with a Share service whose commands the test reads.
fn share_app(name: &str, tab: Tab) -> (App, Cmds, PathBuf) {
    let (mut app, home) = calm_app(name);
    app.tab = tab;
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));
    (app, cmd_rx, home)
}

/// The four posts around, those in `off` with Receive off.
fn posts_around(app: &mut App, off: &[u8]) {
    let peers = (1..=4).map(|n| post(n, !off.contains(&n))).collect();
    let _ = app.update(Msg::ShareEvent(sauron::share::ShareEvent::PeersUpdated(
        peers,
    )));
}

/// The posts sent to since the last call, with the file's name.
fn sent(cmds: &mut Cmds) -> Vec<(String, String)> {
    let mut sent = Vec::new();
    while let Ok(cmd) = cmds.try_recv() {
        if let sauron::share::ShareCmd::Send { peer, paths, .. } = cmd {
            let name = paths[0].file_name().unwrap().to_string_lossy();
            sent.push((peer.host, name.into_owned()));
        }
    }
    sent
}

fn code_box(app: &App) -> Option<&str> {
    app.share.pin_target.as_ref().map(|p| p.host.as_str())
}

fn stage(app: &mut App, home: &std::path::Path, name: &str) {
    let file = home.join(name);
    std::fs::write(&file, name).unwrap();
    let _ = app.update(Msg::ShareFilesChosen(Ok(Some(vec![file]))));
}

fn enter_code(app: &mut App) {
    let _ = app.update(Msg::SharePinChanged("123456".into()));
    let _ = app.update(Msg::ShareConfirmSend);
}

/// batch.pdf on its way to the first three posts, none paired: the code box
/// is open for the first.
fn send_to_three(app: &mut App, home: &std::path::Path) {
    posts_around(app, &[]);
    stage(app, home, "batch.pdf");
    for n in 1..=3 {
        let _ = app.update(Msg::ShareTogglePeerSelect(post(n, true).ip));
    }
    let _ = app.update(Msg::ShareSendSelected);
    assert_eq!(code_box(app), Some("c2r9p1"));
}

#[test]
fn a_send_to_several_posts_goes_on_when_one_stops_receiving() {
    let (mut app, mut cmds, home) = share_app("share-batch", Tab::Share);
    send_to_three(&mut app, &home);
    // The code box names what it sends.
    let named = |app: &App| {
        window_texts(app, WINDOW)
            .iter()
            .any(|t| t.contains("batch.pdf"))
    };
    assert!(named(&app));
    let _ = app.update(Msg::SharePinChanged("12".into()));
    posts_around(&mut app, &[1]);
    assert_eq!(code_box(&app), Some("c2r9p2"));
    assert!(named(&app) && app.share.pin_input.is_empty());
    let (said, _) = app.share.banner.clone().expect("the banner says so");
    assert!(
        said.contains("c2r9p1") && !said.contains("c2r9p2"),
        "{said}"
    );
    // One that waits its turn stops too: named, and never asked for.
    posts_around(&mut app, &[1, 3]);
    assert_eq!(code_box(&app), Some("c2r9p2"));
    let (said, _) = app.share.banner.clone().unwrap();
    assert!(said.contains("c2r9p3"), "{said}");
    enter_code(&mut app);
    assert_eq!(code_box(&app), None);
    assert_eq!(sent(&mut cmds), [("c2r9p2".into(), "batch.pdf".into())]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_dropped_send_to_several_posts_never_comes_back() {
    let (mut app, mut cmds, home) = share_app("share-batch-dropped", Tab::Share);
    send_to_three(&mut app, &home);
    let others = |app: &mut App, peers| {
        let _ = app.update(Msg::ShareEvent(sauron::share::ShareEvent::PeersUpdated(
            peers,
        )));
    };
    // Back from another page, where posts in other clusters weren't asked:
    // none is given up before it could answer.
    let _ = app.update(Msg::Tab(Tab::Home));
    others(&mut app, vec![post(4, true)]);
    let _ = app.update(Msg::Tab(Tab::Share));
    others(&mut app, vec![post(2, true), post(4, true)]);
    assert_eq!(code_box(&app), Some("c2r9p1"));
    // Two stop receiving, the last one leaves the network.
    let long_ago = sauron::share::discovery::PEER_TTL + Duration::from_secs(1);
    app.share.told_visible = Instant::now().checked_sub(long_ago);
    others(
        &mut app,
        vec![post(1, false), post(2, false), post(4, true)],
    );
    assert_eq!(code_box(&app), None);
    let (said, _) = app.share.banner.clone().unwrap();
    assert!(said.contains("c2r9p1, c2r9p2, c2r9p3"), "{said}");
    // It's in your hand again, for nobody, and goes nowhere by itself.
    assert_eq!(app.share.staged.len(), 1);
    assert!(app.share.picks().is_empty());
    assert!(sent(&mut cmds).is_empty());
    let _ = app.update(Msg::ShareClearStaged);
    posts_around(&mut app, &[]);
    stage(&mut app, &home, "new.txt");
    let _ = app.update(Msg::ShareAskSend(post(4, true)));
    enter_code(&mut app);
    assert_eq!(code_box(&app), None);
    assert_eq!(sent(&mut cmds), [("c2r9p4".into(), "new.txt".into())]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn another_send_during_a_send_to_several_posts_skips_none() {
    let (mut app, mut cmds, home) = share_app("share-batch-mid", Tab::Share);
    send_to_three(&mut app, &home);
    // Nothing staged: Send on another post only asks for files.
    let _ = app.update(Msg::ShareAskSend(post(4, true)));
    assert_eq!(code_box(&app), Some("c2r9p1"));
    stage(&mut app, &home, "new.txt");
    let _ = app.update(Msg::ShareAskSend(post(4, true)));
    assert_eq!(code_box(&app), Some("c2r9p4"));
    // Its file taken away again: the others' turn.
    let _ = app.update(Msg::ShareRemoveStaged(0));
    assert_eq!(code_box(&app), Some("c2r9p1"));
    stage(&mut app, &home, "new.txt");
    let _ = app.update(Msg::ShareAskSend(post(4, true)));
    for _ in 0..4 {
        enter_code(&mut app);
    }
    assert_eq!(code_box(&app), None);
    let all = [
        ("4", "new.txt"),
        ("1", "batch.pdf"),
        ("2", "batch.pdf"),
        ("3", "batch.pdf"),
    ];
    let all = all.map(|(n, file)| (format!("c2r9p{n}"), file.to_string()));
    assert_eq!(sent(&mut cmds), all);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn trying_again_a_send_whose_code_isnt_known_asks_for_it() {
    let (mut app, mut cmds, home) = share_app("share-retry-code", Tab::Share);
    send_to_three(&mut app, &home);
    let _ = app.update(Msg::SharePinChanged("99".into()));
    app.share.pin_error = Some("Wrong code.".into());
    let old = home.join("old.pdf");
    std::fs::write(&old, "old").unwrap();
    let files = SendPayload::Files(vec![old]);
    app.share.retry_specs.insert(7, (post(4, true), files));
    let _ = app.update(Msg::ShareRetry(7));
    // Its own box, empty, naming the old file.
    assert_eq!(code_box(&app), Some("c2r9p4"));
    assert_eq!(app.share.asked_payload_name().as_deref(), Some("old.pdf"));
    assert!(app.share.pin_input.is_empty() && app.share.pin_error.is_none());
    enter_code(&mut app);
    // The one that was open comes back, with its own file.
    assert_eq!(code_box(&app), Some("c2r9p1"));
    assert_eq!(app.share.asked_payload_name().as_deref(), Some("batch.pdf"));
    let gone = [("c2r9p4".to_string(), "old.pdf".to_string())];
    assert_eq!(sent(&mut cmds), gone);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_post_already_asked_for_a_code_joins_the_send_to_several() {
    let (mut app, mut cmds, home) = share_app("share-batch-joins", Tab::Share);
    posts_around(&mut app, &[]);
    stage(&mut app, &home, "batch.pdf");
    let _ = app.update(Msg::ShareAskSend(post(4, true)));
    let _ = app.update(Msg::SharePress(post(1, true).ip));
    assert_eq!(code_box(&app), Some("c2r9p4"));
    enter_code(&mut app);
    enter_code(&mut app);
    assert_eq!(code_box(&app), None);
    let all = [4, 1].map(|n| (format!("c2r9p{n}"), "batch.pdf".to_string()));
    assert_eq!(sent(&mut cmds), all);
    std::fs::remove_dir_all(home).unwrap();
}

/// The page's text field in `app`, pasted `clip` with Ctrl+V through the
/// real widget; every message it gave goes to the app.
fn paste_on_page(app: &mut App, clip: &str) {
    use iced::advanced::{clipboard, widget, widget::operation, Layout, Shell};
    use iced::keyboard::{key, Event as Key, Location, Modifiers};
    struct Clip(String);
    impl clipboard::Clipboard for Clip {
        fn read(&self, _: clipboard::Kind) -> Option<String> {
            Some(self.0.clone())
        }
        fn write(&mut self, _: clipboard::Kind, _: String) {}
    }
    /// Focuses the field at `at`, unfocuses the others, counts them.
    struct Focus {
        at: usize,
        seen: usize,
    }
    impl operation::Operation for Focus {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn operation::Operation)) {
            operate(self);
        }
        fn focusable(
            &mut self,
            _: Option<&widget::Id>,
            _: iced::Rectangle,
            state: &mut dyn operation::Focusable,
        ) {
            if self.seen == self.at {
                state.focus();
            } else {
                state.unfocus();
            }
            self.seen += 1;
        }
    }
    let renderer = headless_renderer();
    let mut messages = Vec::new();
    {
        let mut view = app.render();
        let mut tree = widget::Tree::new(&view);
        let node = lay_out(&mut view, &mut tree, &renderer, WINDOW);
        let mut at = 0;
        loop {
            let mut focus = Focus { at, seen: 0 };
            view.as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut focus);
            if at >= focus.seen {
                break;
            }
            at += 1;
            let ctrl = Modifiers::CTRL;
            for event in [
                Key::ModifiersChanged(ctrl),
                Key::KeyPressed {
                    key: key::Key::Character("v".into()),
                    modified_key: key::Key::Character("v".into()),
                    physical_key: key::Physical::Code(key::Code::KeyV),
                    location: Location::Standard,
                    modifiers: ctrl,
                    text: None,
                    repeat: false,
                },
            ] {
                view.as_widget_mut().update(
                    &mut tree,
                    &iced::Event::Keyboard(event),
                    Layout::new(&node),
                    iced::mouse::Cursor::Unavailable,
                    &renderer,
                    &mut Clip(clip.into()),
                    &mut Shell::new(&mut messages),
                    &iced::Rectangle::with_size(WINDOW),
                );
            }
        }
    }
    for m in messages {
        if matches!(m, Msg::ShareTextEdit(_)) {
            let _ = app.update(m);
        }
    }
}

#[test]
fn a_pasted_snippet_keeps_its_lines() {
    use iced::widget::text_editor::{Action, Edit};
    use sauron::share::{transfer::MAX_TEXT_BYTES, ShareCmd, ShareEvent};
    let (mut app, mut cmds, home) = share_app("share-lines", Tab::Share);
    posts_around(&mut app, &[]);
    let _ = app.update(Msg::ShareToggleTextMode(true));
    let pasted = "cd project\nmake\n\tindented\n";
    paste_on_page(&mut app, pasted);
    assert_eq!(app.share.text_input, pasted);
    let _ = app.update(Msg::ShareTextEdit(Action::Edit(Edit::Enter)));
    let _ = app.update(Msg::ShareTextEdit(Action::Edit(Edit::Insert('x'))));
    let typed = format!("{pasted}\nx");
    let _ = app.update(Msg::ShareAskSend(post(1, true)));
    enter_code(&mut app);
    let mut sent = None;
    while let Ok(cmd) = cmds.try_recv() {
        if let ShareCmd::SendText { id, text, .. } = cmd {
            sent = Some((id, text));
        }
    }
    let (id, text) = sent.expect("sent");
    assert_eq!(text, typed);
    let in_field = |app: &App| app.share.text_editor.text();
    assert!(app.share.text_input.is_empty() && in_field(&app).is_empty());

    // A wrong code: it's asked for again, and Cancel brings the text back,
    // in its field too.
    let error = "Wrong code or interrupted handshake.".to_string();
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferFailed { id, error }));
    assert!(code_box(&app).is_some());
    let _ = app.update(Msg::ShareClearPeerSelection);
    assert_eq!(
        (&app.share.text_input, in_field(&app)),
        (&typed, typed.clone())
    );

    // Too much: cut at the limit.
    let _ = app.update(Msg::ShareClearStaged);
    let _ = app.update(Msg::ShareToggleTextMode(true));
    paste_on_page(&mut app, &"é\n".repeat(MAX_TEXT_BYTES));
    let kept = app.share.text_input.len();
    assert!(
        kept <= MAX_TEXT_BYTES && kept > MAX_TEXT_BYTES - 4,
        "{kept}"
    );
    assert_eq!(in_field(&app), app.share.text_input);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn accepting_an_offer_that_ended_doesnt_bring_it_back() {
    use sauron::share::{ShareEvent, TransferState};
    let (mut app, _cmds, home) = share_app("share-offer-ended", Tab::Share);
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 4,
        peer_host: "c2r9p1".into(),
        peer_ip: post(1, true).ip,
        name: "note".into(),
        is_dir: false,
        is_text: true,
        file_count: 1,
        total_bytes: 4,
        resume_id: None,
        paired: false,
    }));
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferCancelled { id: 4 }));
    // As when the Vault it waited for is unlocked at last.
    let _ = app.update(Msg::ShareAccept(4));
    assert_eq!(app.share.transfers[0].state, TransferState::Cancelled);
    assert!(!app.share.is_transferring());
    std::fs::remove_dir_all(home).unwrap();
}

/// What Share's service was told about its page since the last call.
fn told_visible(cmds: &mut Cmds) -> Vec<bool> {
    let mut told = Vec::new();
    while let Ok(cmd) = cmds.try_recv() {
        if let sauron::share::ShareCmd::SetVisible(v) = cmd {
            told.push(v);
        }
    }
    told
}

#[test]
fn share_is_announced_only_while_its_page_is_on_screen() {
    let (mut app, mut cmds, home) = share_app("share-visible", Tab::Home);
    app.c.auto_alert_modal = true;
    assert!(told_visible(&mut cmds).is_empty());
    let _ = app.update(Msg::Tab(Tab::Share));
    let _ = app.update(Msg::Tab(Tab::Share));
    assert_eq!(told_visible(&mut cmds), [true]);
    let _ = app.update(Msg::Tab(Tab::Monitor));
    assert_eq!(told_visible(&mut cmds), [false]);

    // Left with Show activity, in an alert's own window.
    let _ = app.update(Msg::Tab(Tab::Share));
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Activity, None))));
    assert!(app.tab == Tab::Monitor);
    assert_eq!(told_visible(&mut cmds), [true, false]);
    // And in an alert inside Sauron.
    let _ = app.update(Msg::Tab(Tab::Share));
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::AlertClosed(Err("no display".into())));
    let _ = app.update(Msg::ShowActivity);
    assert!(app.tab == Tab::Monitor);
    assert_eq!(told_visible(&mut cmds), [true, false]);

    // Its window closed, then shown again.
    let _ = app.update(Msg::Tab(Tab::Share));
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert_eq!(told_visible(&mut cmds), [true, false]);
    let _ = app.update(Msg::ShowWindow);
    assert_eq!(told_visible(&mut cmds), [true]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn share_code_confirmation_uses_the_visible_selection() {
    let (mut app, home) = home_app("share-confirm");
    app.tab = Tab::Share;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut next = move || loop {
        match rx.try_recv() {
            Ok(ShareCmd::SetVisible(_)) => (),
            other => return other,
        }
    };
    app.share.cmd = Some(tx.into());
    let peer = PeerInfo {
        host: "test".into(),
        user: "peer".into(),
        ip: "127.0.0.1".parse().unwrap(),
        tcp_port: 4242,
        relation: "local".into(),
        receiving: true,
    };
    let path = home.join("removed.txt");
    fs::write(&path, "demo").unwrap();
    let _ = app.update(Msg::ShareFilesChosen(Ok(Some(vec![path]))));
    let _ = app.update(Msg::ShareAskSend(peer.clone()));
    assert!(app.share.pin_target.is_some());
    let _ = app.update(Msg::ShareRemoveStaged(0));
    let _ = app.update(Msg::SharePinChanged("123456".into()));
    let _ = app.update(Msg::ShareConfirmSend);
    assert!(next().is_err());
    assert!(app.share.pin_target.is_none());

    let _ = app.update(Msg::ShareToggleTextMode(true));
    let paste = |text: &str| {
        Msg::ShareTextEdit(Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))))
    };
    let _ = app.update(paste("old"));
    let _ = app.update(Msg::ShareAskSend(peer));
    let _ = app.update(Msg::ShareTextEdit(Action::SelectAll));
    let _ = app.update(paste("corrected"));
    let _ = app.update(Msg::SharePinChanged("123456".into()));
    let _ = app.update(Msg::ShareConfirmSend);
    assert!(matches!(
        next(),
        Ok(ShareCmd::SendText { text, .. }) if text == "corrected"
    ));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn unavailable_vault_blocks_both_manual_and_automatic_file_receipt() {
    let (mut app, home) = home_app("vault-unavailable");
    app.c.share_encrypt_vault = true;
    app.c.share_auto_accept = true;
    app.c.save_atomic(&app.p).unwrap();
    app.c = Config::load(&app.p).unwrap();
    app.count = Ok(1);
    app.helper_ready = false;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.share.cmd = Some(tx.into());
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 2,
        peer_host: "test".into(),
        peer_ip: "127.0.0.1".parse().unwrap(),
        name: "demo.txt".into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 10,
        resume_id: None,
        paired: true,
    }));
    assert!(app.share.banner.as_ref().unwrap().0.contains("unavailable"));
    assert!(rx.try_recv().is_err());
    let _ = app.update(Msg::ShareAccept(2));
    assert!(app.share_uses_vault() && app.share_vault_locked());
    assert_eq!(app.share.save_dir, home.join("Sauron-Share"));
    assert!(app.share.banner.as_ref().unwrap().1);
    assert!(app.share.pending_vault_accept.is_none());
    assert!(rx.try_recv().is_err());
    let _ = app.update(Msg::ShareToggleVaultEncrypt(false));
    assert!(!app.share_uses_vault());
    fs::remove_dir_all(home).unwrap();
}

fn file_offer(id: u64, name: &str, total_bytes: u64) -> Msg {
    Msg::ShareEvent(ShareEvent::IncomingOffer {
        id,
        peer_host: "c2r9p3".into(),
        peer_ip: "10.12.9.3".parse().unwrap(),
        name: name.into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes,
        resume_id: None,
        paired: false,
    })
}

/// The offers taken since the last call: which, where to, and whether that
/// must be encrypted.
fn accepted(cmds: &mut Cmds) -> Vec<(u64, PathBuf, bool)> {
    let mut taken = Vec::new();
    while let Ok(cmd) = cmds.try_recv() {
        if let ShareCmd::Accept {
            id,
            save_dir,
            require_gocryptfs,
        } = cmd
        {
            taken.push((id, save_dir, require_gocryptfs));
        }
    }
    taken
}

fn type_text(app: &mut App, text: &str) {
    let _ = app.update(Msg::ShareToggleTextMode(true));
    let _ = app.update(Msg::ShareTextEdit(Action::Edit(Edit::Paste(
        std::sync::Arc::new(text.into()),
    ))));
}

#[test]
fn a_code_for_a_batch_keeps_files_staged_meanwhile() {
    let (mut app, mut cmds, home) = share_app("draft-files", Tab::Share);
    send_to_three(&mut app, &home);
    stage(&mut app, &home, "new.txt");
    enter_code(&mut app);
    assert_eq!(sent(&mut cmds), [("c2r9p1".into(), "batch.pdf".into())]);
    let staged: Vec<_> = app.share.staged.iter().map(|s| s.name.clone()).collect();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(staged, ["new.txt"]);
}

#[test]
fn a_code_for_a_retry_keeps_the_text_typed_meanwhile() {
    let (mut app, mut cmds, home) = share_app("draft-text", Tab::Share);
    posts_around(&mut app, &[]);
    // A send that failed on the way, for real.
    stage(&mut app, &home, "old.pdf");
    let _ = app.update(Msg::ShareAskSend(post(4, true)));
    enter_code(&mut app);
    let id = app.share.transfers[0].id;
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferFailed {
        id,
        error: "Could not reach c2r9p4 — make sure Sauron is open and Receive is on.".into(),
    }));
    type_text(&mut app, "a long command\nnobody else has");
    let _ = app.update(Msg::ShareRetry(id));
    assert_eq!(code_box(&app), Some("c2r9p4"));
    // The text is still on the page, beside the code box.
    assert_eq!(app.share.text_input, "a long command\nnobody else has");
    enter_code(&mut app);
    assert_eq!(sent(&mut cmds).len(), 2);
    let left = app.share.text_input.clone();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(left, "a long command\nnobody else has");
}

#[test]
fn sending_files_keeps_the_text_and_the_other_way_round() {
    let (mut app, mut cmds, home) = share_app("draft-both", Tab::Share);
    posts_around(&mut app, &[]);
    // Paired by a first send.
    stage(&mut app, &home, "first.pdf");
    let _ = app.update(Msg::ShareAskSend(post(1, true)));
    enter_code(&mut app);
    let id = app.share.transfers[0].id;
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferState {
        id,
        state: sauron::share::TransferState::WaitingAccept,
    }));
    type_text(&mut app, "kept");
    let _ = app.update(Msg::ShareTextDone);
    stage(&mut app, &home, "second.pdf");
    let _ = app.update(Msg::ShareAskSend(post(1, true)));
    assert_eq!(sent(&mut cmds).len(), 2);
    let left = app.share.text_input.clone();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(left, "kept");
}

#[test]
fn an_interrupted_file_is_accepted_when_the_rest_fits() {
    let (mut app, mut cmds, home) = share_app("resume-space", Tab::Share);
    let dir = home.join("Received");
    let rid = [7u8; 16];
    let hex: String = rid.iter().map(|b| format!("{b:02x}")).collect();
    let part = dir.join(format!(".sauron-part-{hex}"));
    std::fs::create_dir_all(&part).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(dir.display().to_string()))));
    let free = sauron::share::transfer::free_space_bytes(&dir).unwrap();
    // Two thirds of a file too big for the disk as it is now are here.
    let total = free + free / 4;
    let had = std::fs::File::create(part.join("big.iso")).unwrap();
    had.set_len(total / 3 * 2).unwrap();
    let mut asked = file_offer(2, "big.iso", total);
    if let Msg::ShareEvent(ShareEvent::IncomingOffer { resume_id, .. }) = &mut asked {
        *resume_id = Some(rid);
    }
    let _ = app.update(asked);
    let _ = app.update(Msg::ShareAccept(2));
    let taken = accepted(&mut cmds);
    let said = app.share.banner.clone();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(taken, [(2, dir, false)], "{said:?}");
}

#[test]
fn a_save_folder_that_is_a_link_works_or_is_refused() {
    let (mut app, mut cmds, home) = share_app("link", Tab::Share);
    let real = home.join("real");
    std::fs::create_dir(&real).unwrap();
    let link = home.join("goinfre");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(
        link.display().to_string(),
    ))));
    let _ = app.update(file_offer(2, "a.txt", 10));
    let _ = app.update(Msg::ShareAccept(2));
    let taken = accepted(&mut cmds);
    let refused = app.c.share_save_dir.is_none() && app.share.banner.is_some();
    let real = std::fs::canonicalize(&real).unwrap();
    let _ = std::fs::remove_dir_all(home);
    assert!(refused || taken == [(2, real, false)], "{taken:?}");
}

#[test]
fn two_offers_that_dont_fit_together() {
    let (mut app, mut cmds, home) = share_app("two-offers", Tab::Share);
    let dir = home.join("Received");
    std::fs::create_dir(&dir).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(dir.display().to_string()))));
    let free = sauron::share::transfer::free_space_bytes(&dir).unwrap();
    for id in [2, 4] {
        let _ = app.update(file_offer(id, "big.iso", free / 10 * 7));
    }
    let _ = app.update(Msg::ShareAccept(2));
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferProgress {
        id: 2,
        done_bytes: 1 << 20,
        bytes_per_sec: 1,
    }));
    let _ = app.update(Msg::ShareAccept(4));
    let taken: Vec<u64> = accepted(&mut cmds).iter().map(|t| t.0).collect();
    let said = app.share.banner.clone();
    // Nearly done with the first: the second fits what is left by then.
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferCancelled { id: 2 }));
    let _ = app.update(Msg::ShareAccept(4));
    let after: Vec<u64> = accepted(&mut cmds).iter().map(|t| t.0).collect();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(taken, [2], "{said:?}");
    assert!(said.is_some_and(|(m, err)| err && m.contains("free")));
    assert_eq!(after, [4]);
}

#[test]
fn the_banner_goes_when_the_send_is_cancelled() {
    let (mut app, _cmds, home) = share_app("banner", Tab::Share);
    let mut stuck = Vec::new();
    for waiting in [true, false] {
        posts_around(&mut app, &[]);
        stage(&mut app, &home, "notes.pdf");
        let _ = app.update(Msg::ShareAskSend(post(3, true)));
        if code_box(&app).is_some() {
            enter_code(&mut app);
        }
        let id = app.share.transfers[0].id;
        if waiting {
            let _ = app.update(Msg::ShareEvent(ShareEvent::TransferState {
                id,
                state: sauron::share::TransferState::WaitingAccept,
            }));
        }
        let _ = app.update(Msg::ShareCancel(id));
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferCancelled { id }));
        // Left, and back.
        let _ = app.update(Msg::Tab(Tab::Home));
        let _ = app.update(Msg::Tab(Tab::Share));
        stuck.extend(app.share.banner.clone());
        app.share.banner = None;
    }
    // One about something else stays.
    app.share.banner = Some(("Skipped symlink: x".into(), true));
    let id = app.share.transfers[0].id;
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferCancelled { id }));
    assert!(app.share.banner.is_some());
    let _ = std::fs::remove_dir_all(home);
    assert!(stuck.is_empty(), "{stuck:?}");
}

/// An encrypted folder on the list, as the vault keeps it, without gocryptfs.
fn enrolled(app: &mut App, dir: &std::path::Path) {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(&app.p.vault_dir).unwrap();
    std::fs::set_permissions(&app.p.vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.as_os_str().as_encoded_bytes();
    let store = format!("sg-{:x}", sha2::Sha256::digest(path));
    let store = app.p.vault_dir.join(store);
    std::fs::create_dir_all(store.join("cipher")).unwrap();
    std::fs::write(store.join("path"), path).unwrap();
    std::fs::write(store.join("mount-id"), "1:1").unwrap();
    std::fs::write(store.join("cipher/gocryptfs.conf"), b"{}").unwrap();
    app.c.encrypt_dirs.push(dir.to_owned());
    app.helper_ready = true;
}

#[test]
fn a_file_saved_in_the_clear_isnt_said_to_be_in_the_vault() {
    let (mut app, mut cmds, home) = share_app("in-vault", Tab::Share);
    let vault = home.join("Sauron-Share");
    enrolled(&mut app, &vault);
    let plain = home.join("Downloads");
    std::fs::create_dir(&plain).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(
        plain.display().to_string(),
    ))));
    let _ = app.update(file_offer(2, "x.pdf", 1000));
    let _ = app.update(Msg::ShareAccept(2));
    assert_eq!(accepted(&mut cmds), [(2, plain.clone(), false)]);
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferProgress {
        id: 2,
        done_bytes: 10,
        bytes_per_sec: 1,
    }));
    let _ = app.update(Msg::ShareToggleVaultEncrypt(true));
    assert!(app.c.share_encrypt_vault, "{}", app.error);
    let _ = app.update(Msg::LockAll);
    let lock_all = app.notice.clone();
    let uses = app.share_transfer_uses(std::slice::from_ref(&vault));
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
        id: 2,
        saved_to: Some(plain.join("x.pdf")),
        received_text: None,
    }));
    let done = app.share.recent_done().unwrap().saved_in_vault;
    let _ = std::fs::remove_dir_all(home);
    assert!(!done, "a file in Downloads is said to be in the Vault");
    assert!(!uses && !lock_all.starts_with("Wait for"), "{lock_all}");
}

#[test]
fn a_save_folder_of_another_account_is_refused() {
    let (mut app, mut cmds, home) = share_app("foreign", Tab::Share);
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some("/usr/share".into()))));
    let said = app.share.banner.clone();
    let _ = app.update(file_offer(2, "a.txt", 10));
    let _ = app.update(Msg::ShareAccept(2));
    let taken = accepted(&mut cmds);
    let _ = std::fs::remove_dir_all(home);
    assert!(said.is_some_and(|(_, err)| err));
    assert_ne!(taken[0].1, PathBuf::from("/usr/share"));
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn lock_all_waits_for_a_file_arriving_in_the_vault() {
    let vault = RealVault::new("lock", &["Sauron-Share"]);
    let mut app = vault.app();
    let (cmd_tx, mut cmds) = tokio::sync::mpsc::unbounded_channel();
    let _ = app.update(Msg::ShareService(std::sync::Arc::new(cmd_tx)));
    let dir = vault.home.join("Sauron-Share");
    let _ = app.update(Msg::ShareToggleVaultEncrypt(true));
    assert!(app.c.share_encrypt_vault && !app.share_vault_locked());
    let _ = app.update(file_offer(2, "x.pdf", 1000));
    let _ = app.update(Msg::ShareAccept(2));
    assert_eq!(accepted(&mut cmds), [(2, dir.clone(), true)]);
    // As the receiver does, in this same program.
    let part = dir.join(".sauron-part-00");
    std::fs::create_dir(&part).unwrap();
    let held = std::fs::File::create(part.join(".lock")).unwrap();
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferProgress {
        id: 2,
        done_bytes: 10,
        bytes_per_sec: 1,
    }));
    let _ = app.update(Msg::LockAll);
    app.notice.clear();
    let plain = vault.home.join("Plain");
    std::fs::create_dir(&plain).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(
        plain.display().to_string(),
    ))));
    let uses = app.share_transfer_uses(std::slice::from_ref(&dir));
    let _ = app.update(Msg::LockAll);
    let (busy, said) = (app.busy, app.notice.clone());
    if busy {
        // What Lock all has just started.
        let _ = vault::execute(
            &app.p,
            Mode::Encrypt,
            std::slice::from_ref(&dir),
            Zeroizing::default(),
            None,
        );
    }
    drop(held);
    assert!(uses && !busy && said.starts_with("Wait for the active"));
}

#[test]
fn a_saved_folder_that_is_a_link_is_the_one_it_leads_to() {
    let (_, home) = calm_app("share-old-link");
    let real = home.join("real");
    std::fs::create_dir(&real).unwrap();
    let real = std::fs::canonicalize(real).unwrap();
    std::os::unix::fs::symlink(&real, home.join("goinfre")).unwrap();
    let c = Config {
        share_save_dir: Some(home.join("goinfre")),
        ..Config::default()
    };
    let (app, _) = App::new((AppPaths::from_home(home.clone()), c, Tab::Home));
    assert_eq!(app.c.share_save_dir, Some(real));
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn what_an_interrupted_receive_has_here_leaves_room_for_another() {
    let (mut app, mut cmds, home) = share_app("resume-both", Tab::Share);
    let dir = home.join("Received");
    let rid = [9u8; 16];
    let hex: String = rid.iter().map(|b| format!("{b:02x}")).collect();
    let part = dir.join(format!(".sauron-part-{hex}"));
    std::fs::create_dir_all(&part).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(dir.display().to_string()))));
    let free = sauron::share::transfer::free_space_bytes(&dir).unwrap();
    // Nearly all of it is here (a file with a hole: it takes no room).
    let total = free / 2;
    let had = std::fs::File::create(part.join("big.iso")).unwrap();
    had.set_len(total / 10 * 9).unwrap();
    let mut asked = file_offer(2, "big.iso", total);
    if let Msg::ShareEvent(ShareEvent::IncomingOffer { resume_id, .. }) = &mut asked {
        *resume_id = Some(rid);
    }
    let _ = app.update(asked);
    let _ = app.update(Msg::ShareAccept(2));
    // It's only connecting when the next one is accepted.
    let _ = app.update(file_offer(3, "other.iso", free / 10 * 7));
    let _ = app.update(Msg::ShareAccept(3));
    let taken = accepted(&mut cmds);
    let said = app.share.banner.clone();
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(taken.len(), 2, "{taken:?} {said:?}");
}

#[test]
fn the_same_files_sent_twice_count_what_is_here_once() {
    let (mut app, mut cmds, home) = share_app("resume-twice", Tab::Share);
    let dir = home.join("Received");
    let rid = [5u8; 16];
    let hex: String = rid.iter().map(|b| format!("{b:02x}")).collect();
    let part = dir.join(format!(".sauron-part-{hex}"));
    std::fs::create_dir_all(&part).unwrap();
    let _ = app.update(Msg::ShareSaveDirChosen(Ok(Some(dir.display().to_string()))));
    let free = sauron::share::transfer::free_space_bytes(&dir).unwrap();
    // Two thirds of it are here: it fits twice only if that counts twice.
    let total = free / 10 * 9;
    let had = std::fs::File::create(part.join("big.iso")).unwrap();
    had.set_len(total / 3 * 2).unwrap();
    for id in [2, 3] {
        let mut asked = file_offer(id, "big.iso", total);
        if let Msg::ShareEvent(ShareEvent::IncomingOffer { resume_id, .. }) = &mut asked {
            *resume_id = Some(rid);
        }
        let _ = app.update(asked);
        let _ = app.update(Msg::ShareAccept(id));
    }
    let taken = accepted(&mut cmds);
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(taken.len(), 1, "{taken:?}");
}
