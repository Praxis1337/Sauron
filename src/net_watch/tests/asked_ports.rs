//! Asking an unknown port whether it is VNC: which ports, how often, and
//! what isn't mistaken for a viewer.

use super::*;

#[test]
fn unit_tells_a_vnc_greeting() {
    assert!(ask::is_greeting(b"RFB 003.008\n"));
    assert!(ask::is_greeting(b"RFB 003.003\n"));
    for other in [
        &b"SSH-2.0-Open"[..],
        b"RFB 003.008",
        b"RFB 003.008 ",
        b"rfb 003.008\n",
        b"RFB 003-008\n",
        b"RFB 00a.008\n",
        b"",
    ] {
        assert!(!ask::is_greeting(other), "{other:?}");
    }

    // A real port that greets, one that says something else, one that says
    // nothing, and one nobody listens on.
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let at = listener.local_addr().unwrap();
    let serve = std::thread::spawn(move || {
        use std::io::Write;
        for words in [&b"RFB 003.008\n"[..], b"SSH-2.0-OpenSSH_9\r\n", b""] {
            let (mut viewer, _) = listener.accept().unwrap();
            viewer.write_all(words).unwrap();
            if words.is_empty() {
                // Says nothing until the asker has hung up.
                let _ = std::io::Read::read(&mut viewer, &mut [0u8; 1]);
            }
        }
    });
    // Plenty of time for the two that answer, so a busy machine can't fail
    // them; the silent one is given up on quickly.
    let (long, short) = (Duration::from_secs(20), Duration::from_millis(50));
    let asked = ask::ask_within(at, long, long);
    assert_eq!(asked.answer, ask::Answer::Vnc);
    assert!(asked
        .from
        .is_some_and(|from| from.ip().is_loopback() && from.port() != at.port()));
    assert_eq!(ask::ask_within(at, long, long).answer, ask::Answer::Other);
    // Not a word is no answer yet, which is not the same as another one.
    assert_eq!(ask::ask_within(at, long, short).answer, ask::Answer::Silent);
    serve.join().unwrap();
}

#[test]
fn unit_asks_a_port_nothing_explains_and_only_once() {
    // Ports only this test uses, so others asking don't count here.
    let mut m = Machine::new("vnc_ask");
    m.watch.asker = Some(greets_on_7000);
    let rows = [
        listening(ANY, 7000, 0, 31),
        listening(ANY, 7010, 0, 32),
        viewer(7000),
        viewer(7010),
    ];
    m.rows(&rows);
    // One port a poll. The first greets as VNC, and its viewer is reported
    // in that same poll, with who runs it.
    let found = m.peers(0);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].protocol, found[0].local), ("VNC", 7000));
    assert_eq!(found[0].owner.clone().unwrap().account, "root");
    assert_eq!((asked(7000), asked(7010)), (1, 0));
    // The asking itself was on this machine, at the port's own number.
    assert!(ASKED
        .lock()
        .unwrap()
        .iter()
        .any(|at| at.port() == 7000 && at.ip().is_loopback()));
    // The second says something else: its viewer is nobody's business.
    assert!(m.peers(1).is_empty());
    assert_eq!((asked(7000), asked(7010)), (1, 1));
    // Neither is asked again, however long they listen.
    for secs in 2..40 {
        assert!(m.peers(secs).is_empty());
    }
    assert_eq!((asked(7000), asked(7010)), (1, 1));
    // The connection the asking made shows in the tables from both ends,
    // and is nobody's viewer.
    let own = [
        "   2: 0100007F:1B58 0100007F:9C40 08 00000000:00000000 00:00000000 00000000     0 0 9 1 0000000000000000 20 4 30 10 -1".to_string(),
        "   3: 0100007F:9C40 0100007F:1B58 06 00000000:00000000 00:00000000 00000000     0 0 0 1 0000000000000000 20 4 30 10 -1".to_string(),
    ];
    let mut with_own = rows.to_vec();
    with_own.extend(own.clone());
    m.rows(&with_own);
    assert!(m.peers(41).is_empty());
    m.watch.ended.push(ended::Ended {
        local_ip: [127, 0, 0, 1].into(),
        local: 7000,
        ip: [127, 0, 0, 1].into(),
        remote: 40000,
    });
    assert!(m.peers(42).is_empty());
    // Long after, the same numbers are someone's connection like any other.
    assert_eq!(m.poll(400), [("VNC", 7000)]);
    // The server restarts on the same port: another socket, asked again.
    let mut again = rows.to_vec();
    again[0] = listening(ANY, 7000, 0, 77);
    m.rows(&again);
    assert!(m.peers(401).is_empty());
    assert_eq!(asked(7000), 2);
    // It stops listening: its port is nobody's, but the viewer keeps its
    // name to the end.
    m.rows(&[viewer(7000), viewer_from("2B0200C0", 7000)]);
    assert!(m.peers(402).is_empty());
    assert!(m.watch.closed.is_empty());
}

#[test]
fn unit_leaves_alone_the_ports_it_has_no_business_asking() {
    let mut m = Machine::new("vnc_ask_not");
    m.watch.asker = Some(greets_on_7000);
    m.cfg.custom_ports.insert(7107, "mine".into());
    fs::create_dir_all(m.proc().join("self/fd")).unwrap();
    std::os::unix::fs::symlink("socket:[58]", m.proc().join("self/fd/3")).unwrap();
    m.rows(&[
        // Reachable from this machine only.
        listening(LOOPBACK, 7101, 0, 51),
        // Already VNC by its number, or another service's, or a custom port.
        listening(ANY, 5903, 0, 52),
        listening(ANY, 22, 0, 53),
        listening(ANY, 4000, 0, 54),
        listening(ANY, 7107, 0, 57),
        // Sauron's own socket.
        listening(ANY, 7108, own_uid(), 58),
    ]);
    m.rows6(&[listening("00000000000000000000000001000000", 7102, 0, 55)]);
    for secs in 0..10 {
        assert!(m.peers(secs).is_empty());
    }
    for port in [7101, 7102, 5903, 22, 4000, 7107, 7108] {
        assert_eq!(asked(port), 0, "{port}");
    }

    // A server whose own command line names the port is known already.
    let mut m = Machine::new("vnc_ask_known");
    m.watch.asker = Some(greets_on_7000);
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-rfbport\x007103\0", None);
    m.rows(&[listening(ANY, 7103, 0, 31)]);
    for secs in 0..10 {
        m.peers(secs);
    }
    assert_eq!(asked(7103), 0);

    // With the asking off, or VNC not watched, nothing is asked.
    let mut m = Machine::new("vnc_ask_off");
    m.rows(&[listening(ANY, 7104, 0, 31), viewer(7104)]);
    assert!(m.peers(0).is_empty());
    m.watch.asker = Some(greets_on_7000);
    m.cfg.watch_vnc = false;
    assert!(m.peers(1).is_empty());
    assert_eq!(asked(7104), 0);

    // A port bound to one address is asked there; IPv6's every address, at
    // this machine's IPv6 one.
    let mut m = Machine::new("vnc_ask_where");
    m.watch.asker = Some(greets_on_7000);
    m.rows(&[listening("0500000A", 7105, 0, 31)]);
    m.rows6(&[listening("00000000000000000000000000000000", 7106, 0, 32)]);
    m.peers(0);
    m.peers(1);
    let at = ASKED.lock().unwrap().clone();
    assert!(
        at.contains(&SocketAddr::from(([10, 0, 0, 5], 7105))),
        "{at:?}"
    );
    assert!(
        at.contains(&SocketAddr::from((Ipv6Addr::LOCALHOST, 7106))),
        "{at:?}"
    );
}

#[test]
fn unit_asking_is_on_for_every_preset_until_switched_off() {
    use crate::config::SecurityPreset;
    let mut cfg = Config::default();
    assert!(cfg.asks_ports(), "on from the start, Relaxed included");
    let presets = [
        SecurityPreset::Normal,
        SecurityPreset::Relaxed,
        SecurityPreset::Strict,
    ];
    for preset in presets {
        cfg.apply_preset(preset);
        assert!(cfg.asks_ports(), "{preset:?}");
    }
    // Its own switch: flipping it leaves the preset as it is, and choosing
    // a preset leaves it as it is.
    cfg.vnc_ask_ports = false;
    cfg.sync_preset_from_toggles();
    assert_eq!(cfg.preset, SecurityPreset::Strict);
    for preset in presets {
        cfg.apply_preset(preset);
        assert!(!cfg.asks_ports(), "{preset:?}");
    }
    cfg.vnc_ask_ports = true;
    cfg.watch_vnc = false;
    assert!(
        !cfg.asks_ports(),
        "nothing to ask about with VNC not watched"
    );
}

#[test]
fn unit_hands_the_app_a_port_to_ask_outside_the_poll() {
    // With the setting on and no asker of its own, the poll only says which
    // port to ask; the answer comes back later.
    let mut m = Machine::new("vnc_ask_app");
    m.cfg.vnc_ask_ports = true;
    m.rows(&[listening(ANY, 7200, 0, 31), viewer(7200)]);
    assert!(m.peers(0).is_empty());
    let ask = m.watch.take_ask().expect("a port to ask");
    assert_eq!(ask.at, SocketAddr::from(([127, 0, 0, 1], 7200)));
    assert!(m.watch.take_ask().is_none(), "handed out once");
    // While its answer is awaited it isn't offered to anyone else.
    assert!(m.peers(1).is_empty());
    assert!(m.watch.take_ask().is_none());
    m.watch.answered(Answered {
        ask,
        asked: ask::Asked {
            answer: ask::Answer::Vnc,
            from: Some(SocketAddr::from(([127, 0, 0, 1], 40001))),
            to: None,
        },
    });
    assert_eq!(m.poll(2), [("VNC", 7200)]);
    for secs in 3..60 {
        assert!(m.peers(secs).is_empty());
        assert!(m.watch.take_ask().is_none(), "answered: never asked again");
    }

    // A socket on every IPv6 address is asked at this machine's IPv6
    // address, or failing that its IPv4 one; the connection that got
    // through is the one that isn't anyone's viewer.
    let mut m = Machine::new("vnc_ask_app_v6");
    m.cfg.vnc_ask_ports = true;
    m.rows6(&[listening("00000000000000000000000000000000", 7202, 0, 31)]);
    assert!(m.peers(0).is_empty());
    let ask = m.watch.take_ask().unwrap();
    let v4 = SocketAddr::from(([127, 0, 0, 1], 7202));
    assert_eq!(
        (ask.at, ask.or_at),
        (SocketAddr::from((Ipv6Addr::LOCALHOST, 7202)), Some(v4))
    );
    m.watch.answered(Answered {
        ask,
        asked: ask::Asked {
            answer: ask::Answer::Vnc,
            from: Some(SocketAddr::from(([127, 0, 0, 1], 40002))),
            to: Some(v4),
        },
    });
    m.rows(&[
        "   2: 0100007F:1C22 0100007F:9C42 08 00000000:00000000 00:00000000 00000000     0 0 9 1 0000000000000000 20 4 30 10 -1".to_string(),
    ]);
    assert!(m.peers(1).is_empty());
    // A socket bound to one kind of address has nowhere else to be asked.
    let mut m = Machine::new("vnc_ask_app_v4");
    m.cfg.vnc_ask_ports = true;
    m.rows(&[listening(ANY, 7203, 0, 31)]);
    m.peers(0);
    assert!(m.watch.take_ask().unwrap().or_at.is_none());

    // With the setting off there is nothing to hand out.
    let mut m = Machine::new("vnc_ask_app_off");
    m.cfg.vnc_ask_ports = false;
    m.rows(&[listening(ANY, 7201, 0, 31)]);
    assert!(m.peers(0).is_empty());
    assert!(m.watch.take_ask().is_none());
}

#[test]
fn unit_asks_a_port_that_said_nothing_twice_more_and_no_more() {
    // A server started on demand says its first word late: no word is no
    // answer, and it is asked again after 5 s and after 30 more.
    let mut m = Machine::new("vnc_ask_late");
    m.watch.asker = Some(greets_late);
    m.rows(&[listening(ANY, 7300, 0, 31), viewer(7300)]);
    for secs in 0..5 {
        assert!(m.peers(secs).is_empty());
    }
    assert_eq!(asked(7300), 1);
    for secs in 5..35 {
        assert!(m.peers(secs).is_empty());
    }
    assert_eq!(asked(7300), 2);
    assert_eq!(m.poll(35), [("VNC", 7300)]);
    for secs in 36..200 {
        assert!(m.peers(secs).is_empty());
    }
    assert_eq!(asked(7300), 3);

    // One that never says anything is left alone after the third time.
    let mut m = Machine::new("vnc_ask_never");
    m.watch.asker = Some(greets_late);
    m.rows(&[listening(ANY, 7301, 0, 31), viewer(7301)]);
    for secs in 0..600 {
        assert!(m.peers(secs).is_empty());
    }
    assert_eq!(asked(7301), 3);
}

#[test]
fn unit_takes_the_servers_log_lines_about_its_own_asking_for_no_viewer() {
    let mut m = Machine::new("vnc_ask_log");
    m.watch.asker = Some(greets_on_7000);
    m.rows(&[listening(ANY, 7001, 0, 31)]);
    m.log("");
    assert!(m.peers(0).is_empty());
    assert_eq!(asked(7001), 1);
    // The server writes that someone came from this machine, and left.
    let own = "17/12/2026 09:05:00 Got connection from client 127.0.0.1\n\
               17/12/2026 09:05:00 Client 127.0.0.1 gone\n";
    m.log(own);
    assert!(m.peers(1).is_empty());
    assert!(m.watch.vnc_events.is_empty(), "{:?}", m.watch.vnc_events);
    // Two lines, no more: the next from this machine is a viewer.
    m.log(&format!(
        "{own}17/12/2026 09:05:02 Got connection from client 127.0.0.1\n"
    ));
    let found = m.peers(2);
    assert_eq!(found.len(), 1);
    assert!(found[0].from_log() && found[0].ip.is_loopback());
    assert_eq!(m.watch.vnc_events.len(), 1);
    // And lines about anyone else were never Sauron's.
    assert_eq!(
        log_viewer("17/12/2026 09:05:00 Client 10.0.0.9 gone\n"),
        Some(IpAddr::from([10, 0, 0, 9]))
    );
    assert_eq!(log_viewer("17/12/2026 09:05:00 Client gone\n"), None);
    assert_eq!(log_viewer("17/12/2026 09:05:00 other words\n"), None);
}
