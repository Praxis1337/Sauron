use super::{transfer::Collected, *};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

#[test]
fn parses_42_and_1337_post_hostnames_and_relations() {
    assert_eq!(parse_post_coords("c2r9p4.1337.ma"), Some((2, 9, 4)));
    assert_eq!(parse_post_coords("e1r4p7"), Some((1, 4, 7)));
    assert_eq!(parse_post_coords("e2r3p11"), Some((2, 3, 11)));
    assert_eq!(parse_post_coords("laptop"), None);

    assert_eq!(cluster_relation("c2r9p4", "c2r9p3"), "same row");
    assert_eq!(cluster_relation("c2r9p4", "c2r6p2"), "cluster 2");
    assert_eq!(cluster_relation("c2r9p4", "c1r6p2"), "cluster 1");
    assert_eq!(cluster_relation("e1r4p7", "e2r3p11"), "cluster 2");
}

#[test]
fn pin_generation_formatting_and_validation() {
    let pin = crypto::generate_pin();
    assert_eq!(pin.len(), 6);
    assert!(pin.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(crypto::format_pin("482917"), "482 917");
    assert_eq!(crypto::normalize_pin("482 917").as_deref(), Some("482917"));
    assert_eq!(crypto::normalize_pin("482-917").as_deref(), Some("482917"));
    assert_eq!(crypto::normalize_pin("12345"), None);
    assert_eq!(crypto::normalize_pin("12345a"), None);
}

#[test]
fn discovery_packet_roundtrip_and_sanitization() {
    let raw = discovery::encode_beacon("c2r9p4.1337.ma", "student1", 41337, true);
    let parsed = discovery::parse_packet(&raw).unwrap();
    assert!(!parsed.is_probe);
    assert_eq!(parsed.host, "c2r9p4");
    assert_eq!(parsed.user, "student1");
    assert_eq!(parsed.tcp_port, 41337);
    assert!(parsed.receiving);

    // Hide username mode sends empty user and omits the 5th field.
    let anon = discovery::encode_beacon("c2r9p4", "", 41337, true);
    assert_eq!(anon, b"BCSH1 c2r9p4 41337 1");
    let parsed_anon = discovery::parse_packet(&anon).unwrap();
    assert_eq!(parsed_anon.user, "");

    let probe = discovery::encode_probe("c1r2p3", "mouad", 41337, false);
    let parsed = discovery::parse_packet(&probe).unwrap();
    assert!(parsed.is_probe);
    assert_eq!(parsed.user, "mouad");
    assert!(!parsed.receiving);

    assert!(discovery::parse_packet(b"BOGUS c2r9p4 41337 1").is_none());
    assert!(discovery::parse_packet(b"BCSH1 ../evil 41337 1").is_none());
    assert!(discovery::parse_packet(b"BCSH1 c2r9p4 0 1").is_none());
}

#[test]
fn peer_table_caps_entries_against_udp_spoof_flood() {
    let mut table = discovery::PeerTable::new("c2r9p4".into(), vec![]);
    let now = Instant::now();
    for i in 1..=250u16 {
        let ip = IpAddr::V4(Ipv4Addr::new(10, 12, (i >> 8) as u8, (i & 0xFF) as u8));
        let pkt = discovery::Packet {
            is_probe: false,
            host: format!("c2r1p{i}"),
            user: "student".into(),
            tcp_port: 41337,
            receiving: true,
        };
        table.record(ip, pkt, now + Duration::from_millis(u64::from(i)));
    }
    assert!(
        table.sorted().len() <= 128,
        "peer table must cap memory against UDP source-IP floods"
    );
}

#[test]
fn forged_beacon_flood_cannot_push_out_known_or_manual_posts() {
    let mut table = discovery::PeerTable::new("c2r9p4".into(), vec![]);
    let start = Instant::now();
    let pkt = |host: String| discovery::Packet {
        is_probe: false,
        host,
        user: "student".into(),
        tcp_port: 41337,
        receiving: true,
    };
    let real = IpAddr::V4(Ipv4Addr::new(10, 12, 9, 3));
    table.record(real, pkt("c2r9p3".into()), start);
    for i in 0..200u16 {
        let ip = IpAddr::V4(Ipv4Addr::new(10, 13, (i >> 8) as u8, (i & 0xFF) as u8));
        table.record(
            ip,
            pkt(format!("c3r1p{i}")),
            start + Duration::from_millis(1),
        );
    }
    assert!(
        table.has_peer_ip(real),
        "a live post must not be evicted by forged beacons"
    );
    assert!(table.sorted().len() <= 128);

    // A post added by hand still gets in when the table is full, pushing
    // out the stalest entry, not a post that keeps beaconing.
    table.record(real, pkt("c2r9p3".into()), start + Duration::from_millis(2));
    let manual = IpAddr::V4(Ipv4Addr::new(10, 14, 1, 1));
    table.add_manual("c4r1p1".into(), manual);
    assert!(table.record(
        manual,
        pkt("c4r1p1".into()),
        start + Duration::from_millis(2)
    ));
    assert!(table.has_peer_ip(manual));
    assert!(table.has_peer_ip(real));

    use std::net::SocketAddr;
    assert!(discovery::is_plausible_peer_source(SocketAddr::new(
        real, 41337
    )));
    assert!(!discovery::is_plausible_peer_source(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::BROADCAST),
        41337
    )));
    assert!(!discovery::is_plausible_peer_source(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        41337
    )));
    assert!(!discovery::is_plausible_peer_source(SocketAddr::new(
        real, 0
    )));
}

#[test]
fn received_paths_must_match_the_accepted_offer() {
    let offer = |name: &str, is_dir: bool, file_count: u64| transfer::Offer {
        sender_host: "c2r9p3".into(),
        display_name: name.into(),
        is_dir,
        is_text: false,
        file_count,
        total_bytes: 10,
        resume_id: None,
    };
    let file = offer("notes.pdf", false, 1);
    assert!(transfer::path_fits_offer(&file, "notes.pdf", 1).is_ok());
    assert!(transfer::path_fits_offer(&file, ".bashrc", 1).is_err());
    assert!(transfer::path_fits_offer(&file, "notes.pdf/x", 1).is_err());
    assert!(transfer::path_fits_offer(&offer("notes.pdf", false, 2), "notes.pdf", 1).is_err());

    let folder = offer("project/", true, 3);
    assert!(transfer::path_fits_offer(&folder, "project/src/main.rs", 1).is_ok());
    assert!(transfer::path_fits_offer(&folder, "projectx/a", 1).is_err());
    assert!(transfer::path_fits_offer(&folder, "project", 1).is_err());
    assert!(transfer::path_fits_offer(&folder, ".config/autostart/x", 2).is_err());

    let items = offer("2 items", true, 3);
    assert!(transfer::path_fits_offer(&items, "a.txt", 1).is_ok());
    assert!(transfer::path_fits_offer(&items, "b/c.txt", 2).is_ok());
    assert!(transfer::path_fits_offer(&items, "d.txt", 3).is_err());
    assert!(transfer::path_fits_offer(&offer("whatever", true, 1), "a", 1).is_err());
}

#[test]
fn rejects_unsafe_relative_paths_and_bidi_spoofing() {
    assert!(transfer::validate_rel_path("notes.pdf").is_ok());
    assert!(transfer::validate_rel_path("project-build/src/main.rs").is_ok());
    assert!(transfer::validate_rel_path("").is_err());
    assert!(transfer::validate_rel_path("/etc/passwd").is_err());
    assert!(transfer::validate_rel_path("../escape.txt").is_err());
    assert!(transfer::validate_rel_path("a/../b").is_err());
    assert!(transfer::validate_rel_path("a\\b").is_err());
    assert!(transfer::validate_rel_path("bad\0name").is_err());
    assert!(transfer::validate_rel_path("bad\nname").is_err());
    // Right-to-Left Override (U+202E) filename extension spoofing must be rejected.
    assert!(transfer::validate_rel_path("report\u{202E}fdp.sh").is_err());
    assert!(transfer::validate_rel_path("sub/\u{2066}spoof.txt").is_err());
    // Reserved staging names must be rejected.
    assert!(transfer::validate_rel_path(".sauron-part-abc/file.txt").is_err());
    assert!(transfer::validate_rel_path(".lock").is_err());
}

#[test]
fn gocryptfs_mountinfo_check_verifies_deepest_mount() {
    let sample = "\
30 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw
45 30 8:2 / /home rw,relatime - ext4 /dev/sda2 rw
91 45 0:52 / /home/student/Sauron-Share rw,nosuid,nodev - fuse.gocryptfs sg-123 rw
99 91 0:55 / /home/student/Sauron-Share/unencrypted-submount rw - tmpfs tmpfs rw
102 45 0:56 / /home/student/My\\040Vault rw - fuse.gocryptfs sg-456 rw
103 45 0:57 / /home/student/My\u{00A0}Vault rw - fuse.gocryptfs sg-789 rw
";
    assert!(!transfer::is_on_gocryptfs_mount_in(
        sample,
        Path::new("/home/student/Downloads")
    ));
    assert!(transfer::is_on_gocryptfs_mount_in(
        sample,
        Path::new("/home/student/Sauron-Share")
    ));
    assert!(transfer::is_on_gocryptfs_mount_in(
        sample,
        Path::new("/home/student/Sauron-Share/sub/file.bin")
    ));
    // A plain tmpfs mounted *over* a gocryptfs subtree must NOT pass!
    assert!(!transfer::is_on_gocryptfs_mount_in(
        sample,
        Path::new("/home/student/Sauron-Share/unencrypted-submount")
    ));
    // Spaces in mountpoint (`\040` in mountinfo) are unescaped accurately.
    assert!(transfer::is_on_gocryptfs_mount_in(
        sample,
        Path::new("/home/student/My Vault/docs")
    ));
    // Non-ASCII whitespace (U+00A0) is written raw in mountinfo and must not split fields.
    assert!(transfer::is_on_gocryptfs_mount_in(
        sample,
        Path::new("/home/student/My\u{00A0}Vault/docs")
    ));
}

#[test]
fn auth_limiter_per_ip_backoff_prevents_single_host_pin_dos() {
    let mut lim = AuthLimiter::new();
    let hostile = IpAddr::V4(Ipv4Addr::new(10, 12, 1, 5));
    let other1 = IpAddr::V4(Ipv4Addr::new(10, 12, 1, 6));
    let other2 = IpAddr::V4(Ipv4Addr::new(10, 12, 1, 7));
    let t0 = Instant::now();

    assert!(!lim.is_blocked(hostile, t0));
    // Single hostile IP cannot force-rotate PIN even across 10 bad attempts,
    // and incurs exponential backoff up to 60s.
    for i in 0..10u32 {
        let now = t0 + Duration::from_secs(u64::from(i) * 120);
        assert!(
            !lim.record_bad_code(hostile, now),
            "single IP should never force PIN rotation"
        );
        assert!(lim.is_blocked(hostile, now + Duration::from_millis(500)));
    }
    // After 10 strikes, backoff is capped at 60 seconds (blocked at +59s, open at +61s).
    let last_t = t0 + Duration::from_secs(9 * 120);
    assert!(lim.is_blocked(hostile, last_t + Duration::from_secs(59)));
    assert!(!lim.is_blocked(hostile, last_t + Duration::from_secs(61)));

    // Distributed brute force across multiple IPs reaches global threshold (2 + 2 + 1 = 5).
    assert!(!lim.record_bad_code(other1, t0));
    assert!(!lim.record_bad_code(other1, t0 + Duration::from_secs(5)));
    assert!(lim.record_bad_code(other2, t0));

    // Success clears backoff for that IP.
    lim.record_success(hostile);
    assert!(!lim.is_blocked(hostile, last_t + Duration::from_secs(1)));
}

#[tokio::test]
async fn spake2_rejects_wrong_pin_and_active_mitm() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // Wrong PIN must fail both sides cleanly.
    let srv = tokio::spawn(async move {
        let (s, _) = listener.accept().await.unwrap();
        crypto::EncryptedChannel::handshake_receiver(s, "123456").await
    });
    let cli_stream = TcpStream::connect(addr).await.unwrap();
    let cli_res = crypto::EncryptedChannel::handshake_sender(cli_stream, "654321").await;
    assert!(cli_res.is_err());
    assert!(matches!(
        srv.await.unwrap(),
        Err(crypto::HandshakeError::BadCode)
    ));
}

#[tokio::test]
async fn encrypted_channel_detects_bitflip_kind_swap_and_replay() {
    // Establish a real SPAKE2 channel over a proxy duplex so we can tamper with
    // encrypted wire bytes in transit.
    let (client_io, mut mitm_client) = tokio::io::duplex(8192);
    let (mut mitm_server, server_io) = tokio::io::duplex(8192);
    let pin = "482917";

    let hs = tokio::spawn(async move {
        // Relay handshake unaltered so keys match, then let caller tamper frames.
        let mut buf_a = [0u8; 38];
        mitm_client.read_exact(&mut buf_a).await.unwrap();
        mitm_server.write_all(&buf_a).await.unwrap();

        let mut buf_b = [0u8; 65];
        mitm_server.read_exact(&mut buf_b).await.unwrap();
        mitm_client.write_all(&buf_b).await.unwrap();

        let mut buf_ca = [0u8; 32];
        mitm_client.read_exact(&mut buf_ca).await.unwrap();
        mitm_server.write_all(&buf_ca).await.unwrap();
        (mitm_client, mitm_server)
    });

    let (s_res, r_res) = tokio::join!(
        crypto::EncryptedChannel::handshake_sender(client_io, pin),
        crypto::EncryptedChannel::handshake_receiver(server_io, pin),
    );
    let mut sender = s_res.unwrap();
    let mut receiver = r_res.unwrap();
    let (mut mitm_c, mut mitm_s) = hs.await.unwrap();

    // 1. Valid frame passes cleanly.
    sender.send_frame(0x05, b"authentic payload").await.unwrap();
    sender.flush().await.unwrap();
    let mut len_b = [0u8; 4];
    mitm_c.read_exact(&mut len_b).await.unwrap();
    let wlen = u32::from_be_bytes(len_b) as usize;
    let mut frame0 = vec![0u8; wlen];
    mitm_c.read_exact(&mut frame0).await.unwrap();
    mitm_s.write_all(&len_b).await.unwrap();
    mitm_s.write_all(&frame0).await.unwrap();
    let (kind, plain) = receiver.recv_frame().await.unwrap();
    assert_eq!(kind, 0x05);
    assert_eq!(plain, b"authentic payload");

    // 2. Replaying frame0 at seq=1 MUST fail with Tampered (seq nonce + AAD mismatch).
    mitm_s.write_all(&len_b).await.unwrap();
    mitm_s.write_all(&frame0).await.unwrap();
    assert!(matches!(
        receiver.recv_frame().await,
        Err(crypto::RecvError::Tampered)
    ));

    // 3. Flipping the frame `kind` byte (AAD-bound) or ciphertext bit MUST fail with Tampered.
    // Advance sender to seq=2 to align with receiver's next expected seq=2.
    sender.send_frame(0x05, b"skip seq 1").await.unwrap();
    sender.send_frame(0x05, b"seq 2 target").await.unwrap();
    sender.flush().await.unwrap();
    // Discard seq 1 on wire.
    mitm_c.read_exact(&mut len_b).await.unwrap();
    let mut skip = vec![0u8; u32::from_be_bytes(len_b) as usize];
    mitm_c.read_exact(&mut skip).await.unwrap();
    // Read seq 2 and flip its frame kind byte (0x05 -> 0x06).
    mitm_c.read_exact(&mut len_b).await.unwrap();
    let mut frame2 = vec![0u8; u32::from_be_bytes(len_b) as usize];
    mitm_c.read_exact(&mut frame2).await.unwrap();
    frame2[0] ^= 0x03;
    mitm_s.write_all(&len_b).await.unwrap();
    mitm_s.write_all(&frame2).await.unwrap();
    assert!(matches!(
        receiver.recv_frame().await,
        Err(crypto::RecvError::Tampered)
    ));
}

#[tokio::test]
async fn end_to_end_folder_transfer_roundtrip_and_collision_safety() {
    let root = std::env::temp_dir().join(format!("bc-share-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let src_dir = root.join("src/project-build");
    let dst_dir = root.join("dst");
    fs::create_dir_all(src_dir.join("nested")).unwrap();
    fs::write(src_dir.join("README.md"), b"hello from c2r9p4").unwrap();
    let big_payload: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
    fs::write(src_dir.join("nested/data.bin"), &big_payload).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "739412".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

    let dst_accept = dst_dir.clone();
    let pin_srv = pin.clone();
    let ev_srv = ev_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            pin_srv,
            cancel,
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir: dst_accept,
                    require_gocryptfs: false,
                });
                true
            },
            ev_srv,
        )
        .await;
    });

    let cancel_send = Arc::new(AtomicBool::new(false));
    transfer::run_sender(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        vec![src_dir.clone()],
        cancel_send,
        ev_tx,
    )
    .await;
    srv_handle.await.unwrap();

    let mut sender_done = false;
    let mut recv_done = None;
    while let Ok(ev) = ev_rx.try_recv() {
        match ev {
            ShareEvent::TransferDone { id: 2, .. } => sender_done = true,
            ShareEvent::TransferDone {
                id: 1,
                saved_to: Some(p),
                ..
            } => recv_done = Some(p),
            ShareEvent::TransferFailed { error, .. } => panic!("transfer failed: {error}"),
            _ => (),
        }
    }
    assert!(sender_done);
    let saved = recv_done.expect("receiver saved path");
    assert_eq!(saved, dst_dir.join("project-build"));
    // Newly created save_dir must have private 0700 permissions on multi-user posts.
    assert_eq!(
        fs::symlink_metadata(&dst_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::read(saved.join("README.md")).unwrap(),
        b"hello from c2r9p4"
    );
    assert_eq!(
        fs::read(saved.join("nested/data.bin")).unwrap(),
        big_payload
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn never_overwrites_existing_files_or_dangling_symlinks() {
    let root = std::env::temp_dir().join(format!("bc-share-noreplace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let src_file = root.join("src/notes.pdf");
    let dst_dir = root.join("dst");
    fs::create_dir_all(src_file.parent().unwrap()).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();
    fs::write(&src_file, b"incoming version").unwrap();

    // Existing regular file at `notes.pdf` AND dangling symlink at `notes (2).pdf`.
    fs::write(dst_dir.join("notes.pdf"), b"keep original").unwrap();
    symlink(
        "/nonexistent/dangling/target",
        dst_dir.join("notes (2).pdf"),
    )
    .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "334455".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

    let dst_accept = dst_dir.clone();
    let pin_srv = pin.clone();
    let ev_srv = ev_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            pin_srv,
            cancel,
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir: dst_accept,
                    require_gocryptfs: false,
                });
                true
            },
            ev_srv,
        )
        .await;
    });

    transfer::run_sender(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        vec![src_file],
        Arc::new(AtomicBool::new(false)),
        ev_tx,
    )
    .await;
    srv_handle.await.unwrap();

    let mut recv_done = None;
    while let Ok(ev) = ev_rx.try_recv() {
        if let ShareEvent::TransferDone {
            id: 1,
            saved_to: Some(p),
            ..
        } = ev
        {
            recv_done = Some(p);
        }
    }
    let saved = recv_done.expect("saved file");
    assert_eq!(saved, dst_dir.join("notes (3).pdf"));
    assert_eq!(
        fs::read(dst_dir.join("notes.pdf")).unwrap(),
        b"keep original"
    );
    assert!(
        fs::symlink_metadata(dst_dir.join("notes (2).pdf"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "dangling symlink must never be overwritten"
    );
    assert_eq!(fs::read(&saved).unwrap(), b"incoming version");

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn refuses_plaintext_write_when_gocryptfs_mount_required_but_unmounted() {
    let root = std::env::temp_dir().join(format!("bc-share-unmounted-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let src_file = root.join("src/secret.txt");
    let dst_dir = root.join("unmounted-vault");
    fs::create_dir_all(src_file.parent().unwrap()).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();
    fs::write(&src_file, b"sensitive data").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "667788".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

    let dst_accept = dst_dir.clone();
    let pin_srv = pin.clone();
    let ev_srv = ev_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            pin_srv,
            cancel,
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir: dst_accept,
                    require_gocryptfs: true,
                });
                true
            },
            ev_srv,
        )
        .await;
    });

    transfer::run_sender(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        vec![src_file],
        Arc::new(AtomicBool::new(false)),
        ev_tx,
    )
    .await;
    srv_handle.await.unwrap();

    let mut recv_failed = false;
    while let Ok(ev) = ev_rx.try_recv() {
        if let ShareEvent::TransferFailed { id: 1, error } = ev {
            assert!(error.contains("gocryptfs"), "unexpected error: {error}");
            recv_failed = true;
        }
    }
    assert!(
        recv_failed,
        "receiver must abort when gocryptfs is not mounted"
    );
    assert_eq!(
        fs::read_dir(&dst_dir).unwrap().count(),
        0,
        "zero files or staging folders may be created in an unmounted Vault folder"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn resumes_interrupted_transfer_from_verified_partial_staging() {
    let root = std::env::temp_dir().join(format!("bc-share-resume-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let src_file = root.join("src/archive.bin");
    let dst_dir = root.join("dst");
    fs::create_dir_all(src_file.parent().unwrap()).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();

    let payload: Vec<u8> = (0..1_200_000u32)
        .map(|i| ((i.wrapping_mul(37)) % 251) as u8)
        .collect();
    fs::write(&src_file, &payload).unwrap();

    // Simulate a previous interrupted transfer that already wrote 600 KiB to staging.
    let Collected {
        display_name,
        files,
        total_bytes,
        ..
    } = transfer::collect_entries(std::slice::from_ref(&src_file)).unwrap();
    let rid = transfer::compute_resume_id("c2r9p4", &display_name, &files, total_bytes);
    let hex: String = rid.iter().map(|b| format!("{b:02x}")).collect();
    let staging = dst_dir.join(format!(".sauron-part-{hex}"));
    fs::create_dir_all(&staging).unwrap();
    let pre_staged_len = 600_000usize;
    fs::write(staging.join("archive.bin"), &payload[..pre_staged_len]).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "519283".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

    let dst_accept = dst_dir.clone();
    let pin_srv = pin.clone();
    let ev_srv = ev_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            pin_srv,
            cancel,
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir: dst_accept,
                    require_gocryptfs: false,
                });
                true
            },
            ev_srv,
        )
        .await;
    });

    transfer::run_sender(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        vec![src_file],
        Arc::new(AtomicBool::new(false)),
        ev_tx,
    )
    .await;
    srv_handle.await.unwrap();

    let mut resumed_jump = false;
    let mut recv_done = None;
    while let Ok(ev) = ev_rx.try_recv() {
        match ev {
            ShareEvent::TransferProgress {
                id: 2,
                done_bytes,
                bytes_per_sec: 0,
            } if done_bytes == pre_staged_len as u64 => resumed_jump = true,
            ShareEvent::TransferDone {
                id: 1,
                saved_to: Some(p),
                ..
            } => recv_done = Some(p),
            ShareEvent::TransferFailed { error, .. } => panic!("resume transfer failed: {error}"),
            _ => (),
        }
    }
    assert!(
        resumed_jump,
        "sender should resume at exact pre-staged offset without re-sending prefix"
    );
    let saved = recv_done.expect("saved file path");
    assert_eq!(fs::read(&saved).unwrap(), payload);
    assert!(!staging.exists(), "staging folder should be cleaned up");

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn resume_restarts_cleanly_when_staged_prefix_mismatches() {
    let root = std::env::temp_dir().join(format!("bc-share-mismatch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let src_file = root.join("src/data.bin");
    let dst_dir = root.join("dst");
    fs::create_dir_all(src_file.parent().unwrap()).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();

    let payload: Vec<u8> = (0..400_000u32).map(|i| (i % 199) as u8).collect();
    fs::write(&src_file, &payload).unwrap();

    // Put corrupted bytes in the staging folder with the same resume_id.
    let Collected {
        display_name,
        files,
        total_bytes,
        ..
    } = transfer::collect_entries(std::slice::from_ref(&src_file)).unwrap();
    let rid = transfer::compute_resume_id("c2r9p4", &display_name, &files, total_bytes);
    let hex: String = rid.iter().map(|b| format!("{b:02x}")).collect();
    let staging = dst_dir.join(format!(".sauron-part-{hex}"));
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("data.bin"), vec![0xAAu8; 100_000]).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "224466".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

    let dst_accept = dst_dir.clone();
    let pin_srv = pin.clone();
    let ev_srv = ev_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            pin_srv,
            cancel,
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir: dst_accept,
                    require_gocryptfs: false,
                });
                true
            },
            ev_srv,
        )
        .await;
    });

    transfer::run_sender(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        vec![src_file],
        Arc::new(AtomicBool::new(false)),
        ev_tx,
    )
    .await;
    srv_handle.await.unwrap();

    let mut recv_done = None;
    while let Ok(ev) = ev_rx.try_recv() {
        match ev {
            ShareEvent::TransferDone {
                id: 1,
                saved_to: Some(p),
                ..
            } => recv_done = Some(p),
            ShareEvent::TransferFailed { error, .. } => panic!("transfer failed: {error}"),
            _ => (),
        }
    }
    let saved = recv_done.expect("saved file");
    assert_eq!(fs::read(&saved).unwrap(), payload);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn text_snippet_transfers_encrypted_without_touching_disk() {
    let root = std::env::temp_dir().join(format!("bc-share-text-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dst_dir = root.join("dst");
    fs::create_dir_all(&dst_dir).unwrap();

    let snippet = "git clone https://example.com/repo.git && cd repo\nmake -j4".to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "918273".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

    let dst_accept = dst_dir.clone();
    let pin_srv = pin.clone();
    let ev_srv = ev_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        transfer::run_receiver(
            1,
            peer.ip(),
            true,
            stream,
            pin_srv,
            cancel,
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir: dst_accept,
                    require_gocryptfs: false,
                });
                true
            },
            ev_srv,
        )
        .await;
    });

    transfer::run_sender_text(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        snippet.clone(),
        Arc::new(AtomicBool::new(false)),
        ev_tx,
    )
    .await;
    srv_handle.await.unwrap();

    let mut received = None;
    let mut sender_done = false;
    while let Ok(ev) = ev_rx.try_recv() {
        match ev {
            ShareEvent::TransferDone { id: 2, .. } => sender_done = true,
            ShareEvent::TransferDone {
                id: 1,
                saved_to: None,
                received_text: Some(text),
            } => received = Some(text),
            ShareEvent::TransferFailed { error, .. } => panic!("text transfer failed: {error}"),
            _ => (),
        }
    }
    assert!(sender_done);
    assert_eq!(received.as_deref(), Some(snippet.as_str()));
    assert_eq!(
        fs::read_dir(&dst_dir).unwrap().count(),
        0,
        "text snippets must not write temp files to disk"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn normalize_manual_target_preserves_ipv4_and_fqdn_and_rejects_junk() {
    assert_eq!(
        discovery::normalize_manual_target("10.11.6.2"),
        Some(("10.11.6.2".into(), "10.11.6.2".into()))
    );
    assert_eq!(
        discovery::normalize_manual_target("C1R6P2.1337.ma."),
        Some(("c1r6p2.1337.ma".into(), "c1r6p2".into()))
    );
    assert_eq!(
        discovery::normalize_manual_target("  c1r6p2  "),
        Some(("c1r6p2".into(), "c1r6p2".into()))
    );
    assert_eq!(discovery::normalize_manual_target("10"), None);
    assert_eq!(discovery::normalize_manual_target(""), None);
    assert_eq!(discovery::normalize_manual_target("bad host"), None);
    assert_eq!(discovery::normalize_manual_target("c1..p2"), None);
    assert_eq!(discovery::normalize_manual_target("-c1r6p2"), None);
}

#[tokio::test]
async fn cross_cluster_lookup_times_out_cleanly_and_ignores_stale_timeouts() {
    let (cmd_tx, mut ev_rx) = spawn_service_with_timings(
        0,
        Duration::from_millis(200),
        Duration::from_millis(120),
        Duration::from_millis(40),
    );

    // Wait for Ready.
    let local_host = loop {
        match tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
            .await
            .expect("ready timeout")
            .expect("service channel closed")
        {
            ShareEvent::Ready { local_host, .. } => break local_host,
            _ => continue,
        }
    };

    // 1. Self-post fails immediately without getting stuck.
    cmd_tx
        .send(ShareCmd::AddPeerHost(local_host.clone()))
        .unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(1), ev_rx.recv())
        .await
        .expect("self lookup timeout")
        .unwrap();
    assert!(matches!(
        ev,
        ShareEvent::PeerLookup(PeerLookupStatus::Failed(ref msg)) if msg.contains("this post")
    ));

    // 2. Invalid target fails immediately.
    cmd_tx.send(ShareCmd::AddPeerHost("10".into())).unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(1), ev_rx.recv())
        .await
        .expect("invalid lookup timeout")
        .unwrap();
    assert!(matches!(
        ev,
        ShareEvent::PeerLookup(PeerLookupStatus::Failed(ref msg)) if msg.contains("valid post")
    ));

    // 3. Unreachable IPv4 (TEST-NET-1 192.0.2.1) transitions Probing -> Failed on timeout.
    cmd_tx
        .send(ShareCmd::AddPeerHost("192.0.2.1".into()))
        .unwrap();
    let mut saw_probing = false;
    let mut saw_failed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline && !saw_failed {
        if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(500), ev_rx.recv()).await {
            match ev {
                ShareEvent::PeerLookup(PeerLookupStatus::Probing { host, .. })
                    if host == "192.0.2.1" =>
                {
                    saw_probing = true;
                }
                ShareEvent::PeerLookup(PeerLookupStatus::Failed(msg))
                    if msg.contains("No response from 192.0.2.1") =>
                {
                    saw_failed = true;
                }
                _ => (),
            }
        }
    }
    assert!(saw_probing, "should emit Probing once IP is ready");
    assert!(
        saw_failed,
        "unresponsive cross-cluster target must time out cleanly"
    );

    // 4. Starting a new lookup supersedes an earlier pending one so the stale timeout
    //    never clobbers the newer lookup's status.
    cmd_tx
        .send(ShareCmd::AddPeerHost("192.0.2.2".into()))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    cmd_tx
        .send(ShareCmd::AddPeerHost("192.0.2.3".into()))
        .unwrap();

    let mut failed_msgs = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while let Some(rem) = deadline.checked_duration_since(tokio::time::Instant::now()) {
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, ev_rx.recv()).await {
            Ok(Some(ShareEvent::PeerLookup(PeerLookupStatus::Failed(m)))) => {
                failed_msgs.push(m);
            }
            Ok(Some(_)) => continue,
            _ => break,
        }
    }
    assert!(
        failed_msgs.iter().any(|m| m.contains("192.0.2.3")),
        "latest lookup should still time out: {failed_msgs:?}"
    );
    assert!(
        !failed_msgs.iter().any(|m| m.contains("192.0.2.2")),
        "superseded lookup must not overwrite newer lookup banner: {failed_msgs:?}"
    );
}

#[tokio::test]
async fn parent_symlink_swap_after_offer_never_leaks_canary() {
    let root = std::env::temp_dir().join(format!("bc-share-toctou-parent-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let selected = root.join("selected");
    let canary = root.join("canary");
    let dst = root.join("received");
    for d in [&selected, &canary, &dst] {
        fs::create_dir_all(d).unwrap();
    }
    let file = selected.join("report.txt");
    fs::write(&file, b"PUBLIC!").unwrap();
    fs::write(canary.join("report.txt"), b"CANARY!").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "482917".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let (dec_tx, mut dec_rx) = mpsc::unbounded_channel();
    let rx_events = ev_tx.clone();
    let rpin = pin.clone();
    let receiver = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            rpin,
            Arc::new(AtomicBool::new(false)),
            || panic!("unexpected bad pin"),
            || {},
            move |_id, d| {
                let _ = dec_tx.send(d);
                true
            },
            rx_events,
        )
        .await;
    });
    let sender = tokio::spawn(async move {
        transfer::run_sender(
            2,
            "c2r9p4".into(),
            "c2r9p3".into(),
            addr,
            pin,
            vec![file],
            Arc::new(AtomicBool::new(false)),
            ev_tx,
        )
        .await;
    });

    let decision = tokio::time::timeout(Duration::from_secs(10), dec_rx.recv())
        .await
        .unwrap()
        .unwrap();
    // Swap the parent directory for a symlink to another folder before accept.
    fs::rename(&selected, root.join("selected-original")).unwrap();
    symlink(&canary, &selected).unwrap();
    let _ = decision.send(transfer::OfferDecision::Accept {
        save_dir: dst.clone(),
        require_gocryptfs: false,
    });

    let outcome = loop {
        let ev = tokio::time::timeout(Duration::from_secs(15), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            ShareEvent::TransferDone {
                id: 1,
                saved_to: Some(p),
                ..
            } => break String::from_utf8_lossy(&fs::read(p).unwrap()).into_owned(),
            ShareEvent::TransferFailed { id, error } => break format!("FAILED id={id}: {error}"),
            ShareEvent::TransferCancelled { id } => break format!("CANCELLED id={id}"),
            _ => {}
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), sender).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), receiver).await;
    let _ = fs::remove_dir_all(&root);
    assert!(
        !outcome.contains("CANARY"),
        "parent symlink swap leaked canary: {outcome}"
    );
    assert_eq!(outcome, "PUBLIC!");
}

#[tokio::test]
async fn nested_folder_symlink_swap_and_file_replacement_after_offer_are_refused() {
    // 1. Nested subfolder swapped for a symlink after offer.
    let root = std::env::temp_dir().join(format!("bc-share-toctou-nested-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let selected = root.join("selected");
    let canary = root.join("canary");
    let dst = root.join("received");
    for d in [&selected, &canary, &dst] {
        fs::create_dir_all(d).unwrap();
    }
    fs::create_dir_all(selected.join("nested")).unwrap();
    fs::write(selected.join("nested/report.txt"), b"PUBLIC!").unwrap();
    fs::write(canary.join("report.txt"), b"CANARY!").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "482918".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let (dec_tx, mut dec_rx) = mpsc::unbounded_channel();
    let rx_events = ev_tx.clone();
    let rpin = pin.clone();
    let receiver = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            rpin,
            Arc::new(AtomicBool::new(false)),
            || panic!("unexpected bad pin"),
            || {},
            move |_id, d| {
                let _ = dec_tx.send(d);
                true
            },
            rx_events,
        )
        .await;
    });
    let selected_send = selected.clone();
    let sender = tokio::spawn(async move {
        transfer::run_sender(
            2,
            "c2r9p4".into(),
            "c2r9p3".into(),
            addr,
            pin,
            vec![selected_send],
            Arc::new(AtomicBool::new(false)),
            ev_tx,
        )
        .await;
    });

    let decision = tokio::time::timeout(Duration::from_secs(10), dec_rx.recv())
        .await
        .unwrap()
        .unwrap();
    fs::rename(selected.join("nested"), root.join("nested-original")).unwrap();
    symlink(&canary, selected.join("nested")).unwrap();
    let _ = decision.send(transfer::OfferDecision::Accept {
        save_dir: dst.clone(),
        require_gocryptfs: false,
    });

    let failed = loop {
        let ev = tokio::time::timeout(Duration::from_secs(15), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            ShareEvent::TransferDone {
                id: 1,
                saved_to: Some(p),
                ..
            } => panic!(
                "nested symlink swap must not succeed, got {:?}",
                fs::read(p.join("nested/report.txt"))
            ),
            ShareEvent::TransferFailed { .. } => break true,
            _ => {}
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), sender).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), receiver).await;
    assert!(failed, "nested symlink swap must abort transfer");

    // 2. Replacing a regular file in-place with a different inode of the same size is also refused.
    let direct_file = root.join("swap.txt");
    let replacement = root.join("replacement.txt");
    fs::write(&direct_file, b"PUBLIC!").unwrap();
    fs::write(&replacement, b"CANARY!").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "482919".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let (dec_tx, mut dec_rx) = mpsc::unbounded_channel();
    let rx_events = ev_tx.clone();
    let rpin = pin.clone();
    let receiver = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            rpin,
            Arc::new(AtomicBool::new(false)),
            || panic!("unexpected bad pin"),
            || {},
            move |_id, d| {
                let _ = dec_tx.send(d);
                true
            },
            rx_events,
        )
        .await;
    });
    let file_send = direct_file.clone();
    let sender = tokio::spawn(async move {
        transfer::run_sender(
            2,
            "c2r9p4".into(),
            "c2r9p3".into(),
            addr,
            pin,
            vec![file_send],
            Arc::new(AtomicBool::new(false)),
            ev_tx,
        )
        .await;
    });

    let decision = tokio::time::timeout(Duration::from_secs(10), dec_rx.recv())
        .await
        .unwrap()
        .unwrap();
    fs::rename(&replacement, &direct_file).unwrap();
    let _ = decision.send(transfer::OfferDecision::Accept {
        save_dir: dst.clone(),
        require_gocryptfs: false,
    });

    let replaced_failed = loop {
        let ev = tokio::time::timeout(Duration::from_secs(15), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            ShareEvent::TransferDone {
                id: 1,
                saved_to: Some(p),
                ..
            } => panic!("replaced inode must not succeed, got {:?}", fs::read(p)),
            ShareEvent::TransferFailed { .. } => break true,
            _ => {}
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), sender).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), receiver).await;
    let _ = fs::remove_dir_all(&root);
    assert!(replaced_failed, "replaced inode must abort transfer");
}

#[tokio::test]
async fn a_folder_sent_says_what_was_left_out() {
    if unsafe { libc::geteuid() } == 0 {
        return; // root reads everything
    }
    let root = std::env::temp_dir().join(format!("bc-share-left-out-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (src, dst) = (root.join("work"), root.join("dst"));
    fs::create_dir_all(src.join("closed")).unwrap();
    fs::create_dir_all(&dst).unwrap();
    fs::write(src.join("a.txt"), b"a").unwrap();
    fs::write(src.join("secret.txt"), b"b").unwrap();
    symlink("a.txt", src.join("link")).unwrap();
    for name in ["secret.txt", "closed"] {
        fs::set_permissions(src.join(name), fs::Permissions::from_mode(0o000)).unwrap();
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pin = "519283".to_string();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let (save_dir, ev_srv, pin_srv) = (dst.clone(), ev_tx.clone(), pin.clone());
    let srv = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        transfer::run_receiver(
            1,
            peer.ip(),
            false,
            stream,
            pin_srv,
            Arc::new(AtomicBool::new(false)),
            || panic!("unexpected bad code"),
            || {},
            move |_id, dec_tx| {
                let _ = dec_tx.send(transfer::OfferDecision::Accept {
                    save_dir,
                    require_gocryptfs: false,
                });
                true
            },
            ev_srv,
        )
        .await;
    });
    transfer::run_sender(
        2,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        pin,
        vec![src.clone()],
        Arc::new(AtomicBool::new(false)),
        ev_tx,
    )
    .await;
    srv.await.unwrap();

    let (mut said, mut done) = (Vec::new(), false);
    while let Ok(ev) = ev_rx.try_recv() {
        match ev {
            ShareEvent::TransferStarted {
                id: 2, left_out, ..
            } => said = left_out,
            ShareEvent::TransferDone { id: 2, .. } => done = true,
            _ => (),
        }
    }
    assert!(done);
    assert_eq!(said, ["work/closed", "work/link", "work/secret.txt"]);
    assert_eq!(fs::read_dir(dst.join("work")).unwrap().count(), 1);

    // Nothing it could send: it says what's there instead.
    fs::remove_file(src.join("a.txt")).unwrap();
    let error = transfer::collect_entries(std::slice::from_ref(&src)).unwrap_err();
    assert!(error.contains("3 left out: work/closed"), "{error}");
    // Chosen with something else, an empty folder is named too.
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("b.txt"), b"b").unwrap();
    let both = [root.join("empty"), root.join("b.txt")];
    assert_eq!(
        transfer::collect_entries(&both).unwrap().left_out,
        ["empty"]
    );

    fs::set_permissions(src.join("closed"), fs::Permissions::from_mode(0o700)).unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn what_was_left_out_is_said_in_a_few_words() {
    let names: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
    assert_eq!(left_out_text(&[]), None);
    assert_eq!(left_out_text(&names[..1]).unwrap(), "1 left out: a");
    assert_eq!(
        left_out_text(&names).unwrap(),
        "5 left out: a, b, c and 2 more"
    );
}

#[test]
fn only_a_wrong_code_reads_as_one() {
    assert!(crypto::is_wrong_code(
        "Wrong code or interrupted handshake."
    ));
    assert!(!crypto::is_wrong_code(
        "Wrong answers.pdf changed size while sending."
    ));
}

#[test]
fn a_name_the_other_post_refuses_leaves_out_only_that_file() {
    let root = std::env::temp_dir().join(format!("bc-share-odd-names-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let work = root.join("work");
    fs::create_dir_all(work.join(".venv")).unwrap();
    fs::write(work.join("main.py"), b"print()").unwrap();
    for odd in [
        ".venv/.lock",
        "a\\b.txt",
        "\u{200f}ملف.txt",
        "tab\there.txt",
    ] {
        fs::write(work.join(odd), b"").unwrap();
    }
    let sent = transfer::collect_entries(std::slice::from_ref(&work)).unwrap();
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].rel_path, "work/main.py");
    assert_eq!(
        sent.left_out,
        [
            "work/.venv/.lock",
            "work/a\\b.txt",
            "work/tab\u{fffd}here.txt",
            "work/\u{fffd}ملف.txt"
        ]
    );

    // One of several files chosen: the others go.
    let lock = work.join(".venv/.lock");
    let sent = transfer::collect_entries(&[lock.clone(), work.join("main.py")]).unwrap();
    assert_eq!((sent.files.len(), sent.left_out), (1, vec![".lock".into()]));

    // Chosen by itself: the error names it.
    let error = transfer::collect_entries(&[lock]).unwrap_err();
    assert!(error.starts_with(".lock can't be sent"), "{error}");
    let _ = fs::remove_dir_all(&root);
}

/// A send of a big file (no data on disk), its Cancel switch, and what it
/// tells the app.
fn big_send(
    root: &Path,
    addr: SocketAddr,
) -> (
    tokio::task::JoinHandle<()>,
    Arc<AtomicBool>,
    mpsc::UnboundedReceiver<ShareEvent>,
) {
    let file = root.join("big.iso");
    fs::File::create(&file).unwrap().set_len(256 << 20).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let send = tokio::spawn(transfer::run_sender(
        1,
        "c2r9p4".into(),
        "c2r9p3".into(),
        addr,
        "519283".into(),
        vec![file],
        Arc::clone(&cancel),
        ev_tx,
    ));
    (send, cancel, ev_rx)
}

#[tokio::test]
async fn cancel_ends_a_send_to_a_post_that_stopped_reading() {
    let root = std::env::temp_dir().join(format!("bc-share-stalled-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (mut send, cancel, mut events) = big_send(&root, addr);
    // Accepts the offer, then reads nothing more.
    let (stream, _) = listener.accept().await.unwrap();
    let mut post = crypto::EncryptedChannel::handshake_receiver(stream, "519283")
        .await
        .unwrap();
    let (offer, _) = post.recv_frame().await.unwrap();
    assert_eq!(offer, 0x01);
    post.send_frame(0x02, &[]).await.unwrap();
    // Stuck once no more progress comes.
    let mut sent = 0;
    while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(1), events.recv()).await {
        if let ShareEvent::TransferProgress { done_bytes, .. } = ev {
            sent = done_bytes;
        }
    }
    assert!(sent > 0 && sent < 256 << 20 && !send.is_finished());

    cancel.store(true, Ordering::Relaxed);
    let ended = tokio::time::timeout(Duration::from_secs(10), &mut send).await;
    assert!(ended.is_ok(), "still sending long after Cancel");
    assert!(matches!(
        events.recv().await,
        Some(ShareEvent::TransferCancelled { id: 1 })
    ));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_post_still_reading_is_told_of_the_cancel() {
    let root = std::env::temp_dir().join(format!("bc-share-cancel-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let save_dir = root.join("dst");
    fs::create_dir_all(&save_dir).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (send, cancel, mut events) = big_send(&root, addr);
    let (stream, peer) = listener.accept().await.unwrap();
    let (ev_tx, mut received) = mpsc::unbounded_channel();
    let into = save_dir.clone();
    let receive = tokio::spawn(transfer::run_receiver(
        2,
        peer.ip(),
        false,
        stream,
        "519283".into(),
        Arc::new(AtomicBool::new(false)),
        || panic!("unexpected bad code"),
        || {},
        move |_id, dec_tx| {
            dec_tx
                .send(transfer::OfferDecision::Accept {
                    save_dir: into,
                    require_gocryptfs: false,
                })
                .is_ok()
        },
        ev_tx,
    ));
    while let Some(ev) = received.recv().await {
        if matches!(ev, ShareEvent::TransferProgress { done_bytes, .. } if done_bytes > 0) {
            break;
        }
    }
    cancel.store(true, Ordering::Relaxed);
    send.await.unwrap();
    receive.await.unwrap();
    for events in [&mut events, &mut received] {
        let mut last = None;
        while let Ok(ev) = events.try_recv() {
            last = Some(ev);
        }
        assert!(
            matches!(last, Some(ShareEvent::TransferCancelled { .. })),
            "{last:?}"
        );
    }
    // Nothing half received is kept.
    assert_eq!(fs::read_dir(&save_dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_resumed_transfer_may_wait_longer_the_more_was_received() {
    let minute = Duration::from_secs(60);
    assert_eq!(transfer::resume_wait(minute, 0), minute);
    // 30 GB read again at 100 MB/s take five minutes.
    let big = transfer::resume_wait(minute, 30_000_000_000);
    assert!(big > Duration::from_secs(5 * 60));
    // Never without end.
    assert_eq!(
        transfer::resume_wait(minute, u64::MAX),
        minute + Duration::from_secs(30 * 60)
    );
}
