use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static UNIT_SEQ: AtomicU64 = AtomicU64::new(0);

struct UnitTempDir {
    path: std::path::PathBuf,
}

impl UnitTempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = UNIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sg_net_unit_{label}_{}_{nanos}_{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for UnitTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn unit_endpoint_decodes_ipv4_ipv6_and_high_ports() {
    assert_eq!(
        endpoint("0100007F:1712"),
        Some((IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 5906))
    );
    assert_eq!(
        endpoint("2A0200C0:D903"),
        Some((IpAddr::V4(Ipv4Addr::new(192, 0, 2, 42)), 55555))
    );
    assert_eq!(
        endpoint("0100007F:FFFF"),
        Some((IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 65535))
    );
    assert_eq!(
        endpoint("00000000000000000000000001000000:170E"),
        Some((IpAddr::V6(Ipv6Addr::LOCALHOST), 5902))
    );
    // ::ffff:127.0.0.1 normalizes to 127.0.0.1
    assert_eq!(
        endpoint("0000000000000000FFFF00000100007F:170F"),
        Some((IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 5903))
    );
}

#[test]
fn unit_endpoint_rejects_malformed_hex_lengths_and_signs() {
    for bad in [
        "",
        ":170C",
        "0100007:170C",
        "0100007F0:170C",
        "0000000000000000000000000100000:170C",
        "000000000000000000000000010000000:170C",
        "+100007F:170C",
        "0100007F:+70C",
        "0100007F:",
        "0100007F:10000",
        "ZZZZZZZZ:170C",
        "0100007F:ZZZZ",
    ] {
        assert_eq!(endpoint(bad), None, "expected None for {bad:?}");
    }
}

#[test]
fn unit_classifies_inbound_listeners_and_outbound_screen_senders() {
    let c = Config::default();
    assert_eq!(inbound(&c, 5901), Some("VNC"));
    // RDP, Veyon and Epoptes aren't on these Linux posts.
    assert_eq!(inbound(&c, 3389), None);
    assert_eq!(inbound(&c, 11100), None);
    assert_eq!(outbound(&c, 789), None);
    assert_eq!(inbound(&c, 4000), Some("NoMachine"));
    // Watched in both directions, as the shell monitor does.
    for port in [22, 4242, 1337, 6568, 7070, 21117, 5900] {
        assert!(inbound(&c, port).is_some(), "{port} in");
        assert!(outbound(&c, port).is_some(), "{port} out");
    }
    assert_eq!(inbound(&c, 22), Some("SSH"));
    assert_eq!(inbound(&c, 4242), Some("42-ftpkg"));
    assert_eq!(inbound(&c, 1337), Some("42-CRC"));
    assert_eq!(outbound(&c, 6568), Some("AnyDesk"));
    assert_eq!(outbound(&c, 5500), Some("Reverse VNC"));
    assert_eq!(outbound(&c, 5938), Some("TeamViewer"));
    assert_eq!(inbound(&c, 443), None);
    let off = Config {
        watch_tools: false,
        watch_vnc: false,
        ..Config::default()
    };
    assert_eq!(inbound(&off, 4000), None);
    assert_eq!(outbound(&off, 5938), None);
    assert_eq!(outbound(&off, 5500), None);
}

#[test]
fn unit_peer_detail_shows_direction() {
    let peer = Peer {
        protocol: "TeamViewer",
        ip: [192, 0, 2, 9].into(),
        remote: 5938,
        local_ip: [10, 0, 0, 5].into(),
        local: 40000,
        outbound: true,
        state: "ESTAB",
    };
    assert_eq!(
        peer.detail(),
        "TeamViewer OUTBOUND (TCP) · local=10.0.0.5:40000 remote=192.0.2.9:5938 state=ESTAB"
    );
    let inbound_peer = Peer {
        protocol: "VNC",
        remote: 51000,
        local: 5900,
        outbound: false,
        state: "SYN-RECV",
        ..peer
    };
    assert_eq!(
        inbound_peer.detail(),
        "VNC INBOUND (TCP) · local=10.0.0.5:5900 remote=192.0.2.9:51000 state=SYN-RECV"
    );
    assert_eq!(
        inbound_peer.closed_detail(),
        "CLOSED VNC INBOUND (TCP) · local=10.0.0.5:5900 remote=192.0.2.9:51000"
    );
}

#[test]
fn unit_reports_like_the_shell_monitor() {
    let tmp = UnitTempDir::new("rci");
    let (tcp, tcp6, log) = (
        tmp.path.join("tcp"),
        tmp.path.join("tcp6"),
        tmp.path.join("log"),
    );
    let header = "sl  local_address rem_address   st\n";
    // 10.0.0.5 is this computer.
    let rows = [
        "0: 0500000A:0016 0301170A:C738 06", // SSH from 10.23.1.3, just ended (TIME_WAIT)
        "1: 0500000A:0539 1F01170A:D000 01", // 1337 from 10.23.1.31: routine telemetry
        "2: 0500000A:0539 0901170A:D001 01", // 1337 from 10.23.1.9: reported
        "3: 0500000A:D002 0A0A0A0A:1092 01", // out to 10.10.10.10:4242
        "4: 00000000:0016 00000000:0000 0A", // listening: not a connection
    ];
    fs::write(&tcp, format!("{header}{}\n", rows.join("\n"))).unwrap();
    fs::write(&tcp6, header).unwrap();
    fs::write(&log, "old line before Sauron started: viewer\n").unwrap();
    let mut cfg = Config::default();
    assert!(cfg.allow_crc_telemetry);
    assert!(cfg.allow_bocal);
    // Test the non-Bocal-ignored shell monitor parity explicitly.
    cfg.allow_bocal = false;
    let mut watch = Watch::default();
    let t0 = Instant::now();
    let found = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0);
    let mut seen: Vec<(&str, IpAddr, bool)> = found
        .iter()
        .map(|p| (p.protocol, p.ip, p.outbound))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("42-CRC", IpAddr::V4(Ipv4Addr::new(10, 23, 1, 9)), false),
            ("42-ftpkg", IpAddr::V4(Ipv4Addr::new(10, 10, 10, 10)), true),
            ("SSH", IpAddr::V4(Ipv4Addr::new(10, 23, 1, 3)), false),
        ]
    );
    assert!(watch.vnc_events.is_empty(), "history isn't reported");
    // The connections end; x11vnc writes about a viewer.
    fs::write(&tcp, header).unwrap();
    fs::write(
        &log,
        "old line before Sauron started: viewer\n\
         22/11 authentication failed for 10.23.1.3\n\
         22/11 Client 10.23.1.3 gone\n\
         22/11 unrelated line\n",
    )
    .unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_secs(1))
        .is_empty());
    assert_eq!(watch.closed.len(), 3);
    assert_eq!(watch.vnc_events.len(), 2);
    assert!(watch.vnc_events[0].contains("authentication failed"));
}

#[test]
fn unit_not_found_resets_log_state_and_partial_buffer() {
    let tmp = UnitTempDir::new("notfound_reset");
    let tcp = tmp.path.join("tcp");
    let tcp6 = tmp.path.join("tcp6");
    let log = tmp.path.join("x11vnc.log");
    fs::write(&tcp, "sl  local_address rem_address   st\n").unwrap();
    fs::write(&tcp6, "sl  local_address rem_address   st\n").unwrap();
    fs::write(&log, "").unwrap();

    let cfg = Config::default();
    let mut watch = Watch::default();
    let t0 = Instant::now();
    assert!(watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0).is_empty());
    assert!(watch.log.is_some());

    // Write partial line without newline
    fs::write(&log, "Got connection from client ").unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(100))
        .is_empty());
    assert_eq!(watch.partial, "Got connection from client ");

    // Remove log file -> NotFound must clear self.log and self.partial
    fs::remove_file(&log).unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(200))
        .is_empty());
    assert!(watch.log.is_none());
    assert!(watch.partial.is_empty());

    // Recreate log file -> partial buffer must not bleed into new line
    fs::write(&log, "192.0.2.55\n").unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(300))
        .is_empty());
}

#[test]
fn unit_github_ssh_skips_only_outbound_github_when_allowed() {
    let tmp = UnitTempDir::new("github_ssh");
    let (tcp, tcp6, log) = (
        tmp.path.join("tcp"),
        tmp.path.join("tcp6"),
        tmp.path.join("log"),
    );
    let header = "sl  local_address rem_address   st\n";
    // 10.0.0.5 (0500000A) is this machine.
    // 140.82.121.4 (0479528C) is github.com (in 140.82.112.0/20).
    // 20.205.243.166 (A6F3CD14) is regional GitHub git edge (/32).
    // 1.1.1.1 (01010101) is a non-GitHub public host.
    let rows_v4 = [
        "0: 0500000A:C001 0479528C:0016 01", // outbound SSH to github.com (ESTABLISHED)
        "1: 0500000A:C002 A6F3CD14:0016 06", // outbound SSH to regional GitHub (TIME_WAIT)
        "2: 0500000A:0016 0479528C:D123 01", // INBOUND SSH from GitHub IP: must still alert
        "3: 0500000A:C003 01010101:0016 01", // outbound SSH to non-GitHub IP: must alert
    ];
    // 2606:50c0:8000::1 is GitHub IPv6 (2606:50c0::/32).
    let gh_v6 = "C0500626000000800000000001000000";
    let local_v6 = "00000000000000000000000001000000";
    let rows_v6 = [format!("0: {local_v6}:C004 {gh_v6}:0016 01")];
    fs::write(&tcp, format!("{header}{}\n", rows_v4.join("\n"))).unwrap();
    fs::write(&tcp6, format!("{header}{}\n", rows_v6.join("\n"))).unwrap();
    fs::write(&log, "").unwrap();

    let t0 = Instant::now();
    // By default, nothing is ignored: every GitHub outbound SSH connection alerts too.
    let mut strict = Watch::default();
    let cfg_warn = Config::default();
    assert!(!cfg_warn.allow_github_ssh);
    let all = strict.poll_paths(&cfg_warn, &tcp, &tcp6, &log, t0);
    assert_eq!(all.len(), 5);

    // When explicitly enabled, outbound GitHub SSH is ignored while inbound still alerts.
    let mut allowed = Watch::default();
    let cfg_allow = Config {
        allow_github_ssh: true,
        ..Config::default()
    };
    let found = allowed.poll_paths(&cfg_allow, &tcp, &tcp6, &log, t0);
    let mut summary: Vec<(IpAddr, bool)> = found.iter().map(|p| (p.ip, p.outbound)).collect();
    summary.sort();
    assert_eq!(
        summary,
        [
            (IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), true),
            (IpAddr::V4(Ipv4Addr::new(140, 82, 121, 4)), false),
        ]
    );
}

#[test]
fn unit_github_dns_cache_rejects_private_ips_and_respects_ttl() {
    let mut cache = GitHubCache::default();
    let t0 = Instant::now();
    let dynamic_pub: IpAddr = Ipv4Addr::new(93, 184, 216, 34).into();
    let lan_ip: IpAddr = Ipv4Addr::new(10, 23, 1, 5).into();
    let mut calls = 0usize;

    // Spoofed LAN IP returned by resolver is never accepted.
    assert!(!cache.matches_with(lan_ip, t0, || {
        calls += 1;
        BTreeSet::from([lan_ip, dynamic_pub])
    }));
    assert_eq!(calls, 0);

    // Public IP returned by resolver is cached until TTL expires.
    assert!(cache.matches_with(dynamic_pub, t0, || {
        calls += 1;
        BTreeSet::from([lan_ip, dynamic_pub])
    }));
    assert_eq!(calls, 1);
    assert!(!cache.ips.contains(&lan_ip));
    assert!(
        cache.matches_with(dynamic_pub, t0 + Duration::from_secs(30), || {
            calls += 1;
            BTreeSet::new()
        })
    );
    assert_eq!(calls, 1);

    // After TTL, cache refreshes.
    assert!(
        !cache.matches_with(dynamic_pub, t0 + Duration::from_secs(61), || {
            calls += 1;
            BTreeSet::new()
        })
    );
    assert_eq!(calls, 2);
    assert!(is_github_git_ip(Ipv4Addr::new(140, 82, 121, 4).into()));
    assert!(is_github_git_ip(
        Ipv6Addr::new(0x2a0a, 0xa440, 0, 1, 0, 0, 0, 1).into()
    ));
    assert!(!is_github_git_ip(lan_ip));
}

#[test]
fn unit_ignored_connections_are_captured_for_silent_logging_without_alerting() {
    let tmp = UnitTempDir::new("ignored");
    let (tcp, tcp6, log) = (
        tmp.path.join("tcp"),
        tmp.path.join("tcp6"),
        tmp.path.join("log"),
    );
    let header = "sl  local_address rem_address   st\n";
    let rows = [
        // 10.23.1.3 inbound SSH (matches custom school server rule)
        "0: 0500000A:0016 0301170A:C738 01",
        // 10.23.1.31 inbound 42-CRC telemetry (built-in toggle)
        "1: 0500000A:0539 1F01170A:D000 01",
        // 140.82.121.4 outbound SSH to GitHub (built-in toggle)
        "2: 0500000A:C739 0479528C:0016 01",
        // 10.23.1.99 inbound SSH (NOT ignored -> must alert!)
        "3: 0500000A:0016 6301170A:C740 01",
    ];
    fs::write(&tcp, format!("{header}{}\n", rows.join("\n"))).unwrap();
    fs::write(&tcp6, header).unwrap();
    fs::write(&log, "").unwrap();

    let mut cfg = Config {
        allow_github_ssh: true,
        allow_crc_telemetry: true,
        allow_bocal: false,
        ..Config::default()
    };
    cfg.ignored_hosts
        .insert("10.23.1.3".into(), "School SSH".into());

    let mut watch = Watch::default();
    let t0 = Instant::now();
    let alerted = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0);
    assert_eq!(alerted.len(), 1);
    assert_eq!(alerted[0].ip, IpAddr::V4(Ipv4Addr::new(10, 23, 1, 99)));
    assert_eq!(alerted[0].state, "ESTAB");

    // All three ignored connections are recorded in `watch.ignored`, never in `alerted`.
    assert_eq!(watch.ignored.len(), 3);
    let reasons: BTreeSet<String> = watch.ignored.iter().map(|(_, r)| r.clone()).collect();
    assert!(reasons.contains("School SSH"));
    assert!(reasons.contains("42-CRC telemetry"));
    assert!(reasons.contains("GitHub SSH"));

    // When ignored sockets close, they surface in `watch.ignored_closed` only.
    fs::write(&tcp, header).unwrap();
    let alerted2 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_secs(1));
    assert!(alerted2.is_empty());
    assert_eq!(watch.closed.len(), 1);
    assert_eq!(watch.ignored_closed.len(), 3);
}
