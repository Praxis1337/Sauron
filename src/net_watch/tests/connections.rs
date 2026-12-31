//! Reading the connection tables: what is reported, and what is ignored.

use super::*;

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
        owner: None,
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
        owner: None,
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
    let tmp = TestDir::new("rci");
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
    fs::write(&log, "21/11 Client 10.23.1.8 gone\n").unwrap();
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
        "21/11 Client 10.23.1.8 gone\n\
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

/// Everything at once: what a poll hands over, and in which order.
#[test]
fn unit_a_busy_poll_reports_each_thing_once_and_in_order() {
    let outside = |last: u8| format!("{last:02X}0200C0"); // 192.0.2.x
    let bocal = |last: u8| format!("{last:02X}01170A"); // 10.23.1.x, ignored
    let line = |text: &str| format!("17/12/2026 09:05:00 {text}\n");
    let connected = |ip: &str| line(&format!("Got connection from client {ip}"));
    let told = |peers: &[Peer]| -> Vec<String> {
        let one = |p: &Peer| format!("{} {} {}", p.protocol, p.ip, p.state);
        peers.iter().map(one).collect()
    };
    let told_ignored = |ignored: &[(Peer, String)]| -> Vec<String> {
        let because = |(_, reason): &(Peer, String)| reason == "Bocal (10.23.0.0/16)";
        assert!(ignored.iter().all(because), "{ignored:?}");
        let peers: Vec<Peer> = ignored.iter().map(|(p, _)| p.clone()).collect();
        told(&peers)
    };

    let mut m = Machine::new("busy_poll");
    let server = listening(ANY, 5900, 0, 31);
    let stays = viewer_from(&outside(11), 5900);
    m.log("");
    m.rows(&[
        server.clone(),
        stays.clone(),
        viewer_from(&outside(10), 22),
        viewer_from(&bocal(3), 22),
    ]);
    assert_eq!(
        told(&m.peers(0)),
        ["SSH 192.0.2.10 ESTAB", "VNC 192.0.2.11 ESTAB"]
    );
    assert_eq!(told_ignored(&m.watch.ignored), ["SSH 10.23.1.3 ESTAB"]);

    // A viewer the log names just before its connection shows.
    let mut log = connected("192.0.2.12");
    m.log(&log);
    assert_eq!(told(&m.peers(1)), ["VNC 192.0.2.12 LOG"]);
    assert!(m.watch.ignored.is_empty() && m.watch.closed.is_empty());

    m.rows(&[
        server,
        stays,
        viewer_from(&bocal(4), 22),
        viewer_from(&outside(12), 5900),
        viewer_from(&outside(13), 5900),
        viewer_from(&outside(14), 22),
    ]);
    m.ends([192, 0, 2, 11], 5900); // still in the tables
    m.ends([192, 0, 2, 15], 5900);
    m.ends([10, 23, 1, 5], 5900);
    m.ends([192, 0, 2, 16], 22);
    let news = [
        connected("192.0.2.17"),
        connected("192.0.2.13"),
        line("Client 192.0.2.10 gone"),
        connected("10.23.1.6"),
        line("other words"),
        line("authentication failed"),
    ];
    log.extend(news.iter().map(String::as_str));
    m.log(&log);
    // The tables' own, then the brief ones, then the log's.
    assert_eq!(
        told(&m.peers(2)),
        [
            "SSH 192.0.2.14 ESTAB",
            "VNC 192.0.2.13 ESTAB",
            "SSH 192.0.2.16 ENDED",
            "VNC 192.0.2.15 ENDED",
            "VNC 192.0.2.17 LOG",
        ]
    );
    assert_eq!(told(&m.watch.closed), ["SSH 192.0.2.10 ESTAB"]);
    assert_eq!(
        told_ignored(&m.watch.ignored),
        [
            "SSH 10.23.1.4 ESTAB",
            "VNC 10.23.1.5 ENDED",
            "VNC 10.23.1.6 LOG",
        ]
    );
    assert_eq!(
        told_ignored(&m.watch.ignored_closed),
        ["SSH 10.23.1.3 ESTAB"]
    );
    let worth_telling = [0, 1, 2, 3, 5].map(|at| news[at].trim_end());
    assert_eq!(m.watch.vnc_events, worth_telling);

    // Nothing new: nothing is told again.
    assert!(m.peers(3).is_empty());
    assert!(m.watch.closed.is_empty() && m.watch.ignored.is_empty());
    assert!(m.watch.ignored_closed.is_empty() && m.watch.vnc_events.is_empty());
}

#[test]
fn unit_not_found_resets_log_state_and_partial_buffer() {
    let tmp = TestDir::new("notfound_reset");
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
    assert!(watch.log.at.is_some());

    // Write partial line without newline
    fs::write(&log, "Got connection from client ").unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(100))
        .is_empty());
    assert_eq!(watch.log.partial, "Got connection from client ");

    // Remove log file -> NotFound must clear the position and the partial line
    fs::remove_file(&log).unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(200))
        .is_empty());
    assert!(watch.log.at.is_none());
    assert!(watch.log.partial.is_empty());

    // Recreate log file -> partial buffer must not bleed into new line
    fs::write(&log, "192.0.2.55\n").unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(300))
        .is_empty());
}

#[test]
fn unit_github_ssh_skips_only_outbound_github_when_allowed() {
    let tmp = TestDir::new("github_ssh");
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
fn unit_github_ssh_exemption_uses_only_published_ranges() {
    let lan_ip: IpAddr = Ipv4Addr::new(10, 23, 1, 5).into();
    // Any address a resolver might hand out is not enough on its own.
    assert!(!is_github_git_ip(Ipv4Addr::new(93, 184, 216, 34).into()));
    assert!(is_github_git_ip(Ipv4Addr::new(140, 82, 121, 4).into()));
    assert!(is_github_git_ip(
        Ipv6Addr::new(0x2a0a, 0xa440, 0, 1, 0, 0, 0, 1).into()
    ));
    assert!(!is_github_git_ip(lan_ip));
}

#[test]
fn unit_ignored_connections_are_captured_for_silent_logging_without_alerting() {
    let tmp = TestDir::new("ignored");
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

/// The audit log names the rule that fits best, not the first that fits.
#[test]
fn unit_a_connection_two_rules_ignore_is_named_by_the_closer_one() {
    let tmp = TestDir::new("two-rules");
    let [tcp, tcp6, log] = ["tcp", "tcp6", "log"].map(|name| tmp.path.join(name));
    let header = "sl  local_address rem_address   st\n";
    let rows = [
        // 10.23.1.31, the 42 network's telemetry, inside Bocal's network.
        "0: 0500000A:0539 1F01170A:D000 01",
        // Out to GitHub, whose address is on the person's own list too.
        "1: 0500000A:C739 0479528C:0016 01",
        // Bocal's network, and on the list.
        "2: 0500000A:0016 0301170A:C738 01",
    ];
    fs::write(&tcp, format!("{header}{}\n", rows.join("\n"))).unwrap();
    fs::write(&tcp6, header).unwrap();
    fs::write(&log, "").unwrap();
    let mut cfg = Config {
        allow_github_ssh: true,
        allow_crc_telemetry: true,
        allow_bocal: true,
        ..Config::default()
    };
    for ip in ["140.82.121.4", "10.23.1.31", "10.23.1.3"] {
        cfg.ignored_hosts.insert(ip.into(), "Mine".into());
    }
    let reasons = |cfg: &Config| {
        let mut watch = Watch::default();
        let alerts = watch.poll_paths(cfg, &tcp, &tcp6, &log, Instant::now());
        assert!(alerts.is_empty());
        watch.ignored.sort_by_key(|(peer, _)| peer.ip);
        let found = watch.ignored.into_iter();
        found.map(|(_, reason)| reason).collect::<Vec<_>>()
    };
    let best = ["Bocal (10.23.0.0/16)", "42-CRC telemetry", "GitHub SSH"];
    assert_eq!(reasons(&cfg), best);
    // With the switches off, the person's own list says why.
    cfg.allow_github_ssh = false;
    cfg.allow_crc_telemetry = false;
    cfg.allow_bocal = false;
    assert_eq!(reasons(&cfg), ["Mine"; 3]);
}

/// Watches this machine for a quarter of a minute as the app does, asking
/// ports included, and prints what it reports:
/// `cargo test --lib live_watch -- --ignored --nocapture`
#[test]
#[ignore = "reads this machine's connections and connects to its listening ports"]
fn live_watch() {
    let cfg = Config {
        vnc_ask_ports: true,
        ..Config::default()
    };
    let mut watch = Watch::default();
    for round in 0..30 {
        for peer in watch.poll(&cfg) {
            println!("{round:2} NEW    {}", peer.detail());
        }
        for peer in std::mem::take(&mut watch.closed) {
            println!("{round:2} CLOSED {}", peer.closed_detail());
        }
        if let Some(ask) = watch.take_ask() {
            let at = ask.at;
            let answered = ask.run();
            println!("{round:2} ASKED  {at}: {:?}", answered.asked.answer);
            watch.answered(answered);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Both ends of a connection this machine has with itself, as the kernel
/// lists them: `ip`:`from` to the server on `ip`:`port`.
fn with_itself(ip: &str, from: u16, port: u16) -> [String; 2] {
    let row = |local: u16, remote: u16| {
        format!(
            "   1: {ip}:{local:04X} {ip}:{remote:04X} 01 00000000:00000000 00:00000000 00000000     0 0 9 1 0000000000000000 20 4 30 10 -1"
        )
    };
    [row(from, port), row(port, from)]
}

#[test]
fn this_machine_s_own_web_server_is_not_remote_access() {
    let mut told = Vec::new();
    for port in [5500, 4000, 4242, 1337, 7070, 21116] {
        for (ip, at) in [(LOOPBACK, "loopback"), ("0500000A", "own address")] {
            let mut m = Machine::new(&format!("own_web_{port}_{ip}"));
            let server = listening(ANY, port, own_uid(), 31);
            let page = |from: u16| with_itself(ip, from, port);
            m.rows(&[&[server.clone()][..], &page(0xBBD8), &page(0xBBDA)].concat());
            let mut found = m.peers(0);
            // A reload: other connections.
            m.rows(&[&[server][..], &page(0xBBE0)].concat());
            found.extend(m.peers(1));
            for peer in found {
                told.push(format!("{at} {port}: {}", peer.detail()));
            }
        }
    }
    assert!(told.is_empty(), "{} alerts", told.len());
}

#[test]
fn what_a_tunnel_reaches_is_still_told() {
    // A viewer through an SSH tunnel comes from this machine's own address.
    for (port, name) in [(5900, "VNC"), (22, "SSH")] {
        let mut m = Machine::new(&format!("tunnel_{port}"));
        m.rows(&with_itself(LOOPBACK, 0xBBD8, port));
        let peers = m.peers(0);
        assert!(
            peers.iter().any(|p| p.protocol == name && !p.outbound),
            "{peers:?}"
        );
    }
    // And a reverse one that really leaves.
    let mut m = Machine::new("tunnel_out");
    m.rows(&[format!(
        "   1: 0500000A:BBD8 {OUTSIDE}:157C 01 00000000:00000000 00:00000000 00000000     0 0 9 1 0000000000000000 20 4 30 10 -1"
    )]);
    assert_eq!(m.poll(0), [("Reverse VNC", 0xBBD8)]);
    // A tool's client from elsewhere.
    let mut m = Machine::new("tunnel_tools");
    m.rows(&[viewer(4000)]);
    assert_eq!(m.poll(0), [("NoMachine", 4000)]);
}

#[test]
fn a_connection_ignored_while_open_has_not_closed() {
    let mut wrong = Vec::new();
    // Its address goes on the list; or its check is turned off.
    for off in [false, true] {
        let mut m = Machine::new(&format!("ignored_later_{off}"));
        m.rows(&[viewer(22)]);
        assert_eq!(m.poll(0), [("SSH", 22)]);
        if off {
            m.cfg.watch_ssh = false;
        } else {
            m.cfg
                .ignored_hosts
                .insert("192.0.2.42".into(), "laptop".into());
        }
        m.poll(1);
        wrong.extend(m.watch.closed.iter().map(Peer::closed_detail));
        // Then it really ends.
        m.rows(&[]);
        m.poll(2);
    }
    assert!(wrong.is_empty());
}
