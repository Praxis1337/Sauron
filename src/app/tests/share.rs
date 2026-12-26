//! Cluster Share: the Home card, the PIN prompt, lookups and vault saves.

use super::*;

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
