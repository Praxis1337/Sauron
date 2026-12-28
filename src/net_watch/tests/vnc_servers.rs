//! Finding a VNC server wherever it listens, and saying who runs it.

use super::*;

const STARTED: &str = "17/12/2026 09:00:01 x11vnc version: 0.9.16 lastmod: 2019-01-05  pid: 900\n\
     17/12/2026 09:00:02 Listening for VNC connections on TCP port 6100\n\
     17/12/2026 09:00:02 Listening for VNC connections on TCP6 port 6100\n";

#[test]
fn unit_reads_listening_rows_with_their_owner_and_inode() {
    let row = listening(ANY, 6001, 1000, 777);
    let l = listener(&row).unwrap();
    assert_eq!((l.port, l.uid, l.inode), (6001, Some(1000), Some(777)));
    // A table cut at the state column still gives the port.
    let l = listener("4: 00000000:0016 00000000:0000 0A").unwrap();
    assert_eq!((l.port, l.uid, l.inode), (22, None, None));
    assert_eq!(listener(&viewer(6001)), None, "a connection isn't one");
}

#[test]
fn unit_reads_the_port_a_vnc_server_is_started_with() {
    use vnc_ports::named_ports;
    let ports = |program: &str, cmdline: &str| -> Vec<u16> {
        named_ports(program, cmdline.as_bytes())
            .into_iter()
            .collect()
    };
    assert_eq!(
        ports(
            "x11vnc",
            "/usr/bin/x11vnc\0-display\0:0\0-rfbport\x006001\0-forever\0"
        ),
        [6001]
    );
    assert_eq!(ports("x11vnc", "x11vnc\0--rfbport=6002\0"), [6002]);
    assert_eq!(
        ports("x11vnc", "x11vnc\0-rfbport\x006001\0-rfbportv6\x006003\0"),
        [6001, 6003]
    );
    assert_eq!(ports("x0vncserver", "x0vncserver\0RfbPort=7000\0"), [7000]);
    // An Xvnc's display is its port, unless a port is given outright.
    assert_eq!(
        ports("Xtigervnc", "Xtigervnc\0:105\0-geometry\x001x1\0"),
        [6005]
    );
    assert_eq!(ports("Xtightvnc", "Xtightvnc\0:105\0"), [6005]);
    assert_eq!(
        ports("Xtigervnc", "Xtigervnc\0:105\0-rfbport\x006200\0"),
        [6200]
    );
    // x11vnc's display is the screen it shows; -N makes it the port too.
    assert!(ports("x11vnc", "x11vnc\0-display\0:105\0").is_empty());
    assert_eq!(
        ports("x11vnc", "x11vnc\0-N\0-display\0host:105.0\0"),
        [6005]
    );
    assert_eq!(
        ports("x11vnc", "x11vnc\0-N\0-display\0:105\0-rfbport\x006200\0"),
        [6200]
    );
    assert_eq!(ports("kmsvnc", "kmsvnc\0-p\x008000\0"), [8000]);
    assert_eq!(
        ports("kmsvnc", "kmsvnc\0-p8000\0-d\0/dev/dri/card0\0"),
        [8000]
    );
    assert!(ports("x11vnc", "x11vnc\0-p\x008000\0").is_empty());
    assert_eq!(
        ports("wayvnc", "wayvnc\0-o\0DP-1\x000.0.0.0\x006001\0"),
        [6001]
    );
    assert!(ports("wayvnc", "wayvnc\0-f\x0030\0").is_empty());
    assert!(ports("wayvnc", "wayvnc\x000.0.0.0\0").is_empty());
    // Nothing usable: no port, a prompt, zero (no listening), out of range,
    // or only where a search for a free port starts.
    for cmdline in [
        "x11vnc\0",
        "x11vnc\0-rfbport\0PROMPT\0",
        "x11vnc\0-rfbport\x000\0",
        "x11vnc\0-rfbport\x0070000\0",
        "x11vnc\0-rfbport\0",
        "x11vnc\0-autoport\x006001\0",
    ] {
        assert!(ports("x11vnc", cmdline).is_empty(), "{cmdline:?}");
    }
}

#[test]
fn unit_finds_a_vnc_server_moved_to_another_port_by_its_command_line() {
    let mut m = Machine::new("vnc_cmdline");
    fake_process(&m.proc(), 7, "/usr/bin/bash\0", None);
    let open = [listening(ANY, 6001, 0, 31), viewer(6001)];
    m.rows(&open);
    assert!(m.poll(0).is_empty(), "6001 is nobody's port yet");
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-rfbport\x006001\0", None);
    assert!(m.poll(1).is_empty(), "servers are looked up every 2 s");
    assert_eq!(m.poll(2), [("VNC", 6001)]);
    // It stops taking new viewers: the one connected is still its viewer,
    // and so is the next to get in.
    m.rows(&[viewer(6001), viewer_from("2B0200C0", 6001)]);
    assert_eq!(m.poll(4), [("VNC", 6001)]);
    assert!(m.watch.closed.is_empty());
    // The server gone, its port is nobody's again, but a connection keeps
    // its name to the end.
    fs::remove_dir_all(m.proc().join("42")).unwrap();
    m.rows(&[viewer(6001), viewer_from("2C0200C0", 6001)]);
    assert!(m.poll(6).is_empty());
    assert_eq!(m.watch.closed.len(), 1);
    m.rows(&[]);
    assert!(m.poll(8).is_empty());
    assert_eq!(m.watch.closed.len(), 1);

    // A process only called x11vnc: a port nothing ever listened on isn't
    // its port, whatever uses that number (here a connection going out).
    let mut m = Machine::new("vnc_cmdline_unproven");
    fake_process(&m.proc(), 42, "/tmp/x11vnc\0-rfbport\x0040000\0", None);
    m.rows(&[viewer(40000)]);
    assert!(m.poll(0).is_empty());
    assert!(m.poll(10).is_empty());

    // A process that becomes a server is found on a full pass.
    let mut m = Machine::new("vnc_cmdline_exec");
    fake_process(&m.proc(), 42, "/usr/bin/sh\0", None);
    m.rows(&open);
    assert!(m.poll(0).is_empty());
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-rfbport\x006001\0", None);
    assert!(m.poll(4).is_empty(), "not read again yet");
    assert_eq!(m.poll(10), [("VNC", 6001)]);

    // Without the process list there is nothing to learn from.
    let mut m = Machine::new("vnc_cmdline_off");
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-rfbport\x006001\0", None);
    m.rows(&open);
    let dir = m.tmp.path.clone();
    let (tcp, tcp6, log) = (dir.join("tcp"), dir.join("tcp6"), dir.join("log"));
    assert!(Watch::default()
        .poll_paths(&m.cfg, &tcp, &tcp6, &log, m.t0)
        .is_empty());
    // With VNC not watched, its port isn't looked for.
    m.cfg.watch_vnc = false;
    assert!(m.poll(0).is_empty());
}

#[test]
fn unit_finds_a_vnc_port_by_the_servers_log() {
    let rows = [listening(ANY, 6100, 0, 31), viewer(6100)];
    let mut m = Machine::new("vnc_log");
    unnamed_server(&m);
    m.rows(&rows);
    m.log(STARTED);
    assert_eq!(m.poll(0), [("VNC", 6100)]);

    // Nothing listens there any more: the log is only history.
    let mut m = Machine::new("vnc_log_closed");
    unnamed_server(&m);
    m.rows(&[viewer(6100)]);
    m.log(STARTED);
    assert!(m.poll(0).is_empty());

    // No server runs: whatever listens there now isn't one.
    let mut m = Machine::new("vnc_log_stale");
    m.rows(&rows);
    m.log(STARTED);
    assert!(m.poll(0).is_empty());

    // A later start on the usual port replaces the earlier one's.
    let mut m = Machine::new("vnc_log_restarted");
    unnamed_server(&m);
    m.rows(&rows);
    m.log(&format!(
        "{STARTED}17/12/2026 10:00:01 x11vnc version: 0.9.16 lastmod: 2019-01-05  pid: 950\n\
         17/12/2026 10:00:02 Listening for VNC connections on TCP port 5900\n"
    ));
    assert!(m.poll(0).is_empty());

    // A viewer's words in the log aren't the server's: after the server's
    // own, or on a line of their own with no time on it.
    for forged in [
        "17/12/2026 09:00:02 client said: Listening for VNC connections on TCP port 6100\n",
        "17/12/2026 09:00:02 not a valid RFB client: \nPORT=6100\n",
        "Listening for VNC connections on TCP port 6100\n",
    ] {
        let mut m = Machine::new("vnc_log_forged");
        unnamed_server(&m);
        m.rows(&rows);
        m.log(forged);
        assert!(m.poll(0).is_empty(), "{forged:?}");
    }

    // The other ways x11vnc says where it listens.
    for line in [
        "17/12/2026 09:00:02 Listening only on IPv6 port 6100 (socket 9)\n",
        "17/12/2026 09:00:02 Autoprobing selected TCP port 6100\n",
        "17/12/2026 09:30:00 reset_rfbport: setting rfbport 5900 -> 6100.\n",
    ] {
        let mut m = Machine::new("vnc_log_lines");
        unnamed_server(&m);
        m.rows(&rows);
        m.log(line);
        assert_eq!(m.poll(0), [("VNC", 6100)], "{line:?}");
    }
}

#[test]
fn unit_follows_the_servers_log_as_it_changes() {
    // A server starting while Sauron runs is read from the new lines.
    let mut m = Machine::new("vnc_log_tail");
    unnamed_server(&m);
    m.rows(&[listening(ANY, 6100, 0, 31), viewer(6100)]);
    m.log("");
    assert!(m.poll(0).is_empty());
    m.log(STARTED);
    assert!(m.poll(1).is_empty(), "read after this poll's connections");
    assert_eq!(m.poll(2), [("VNC", 6100)]);
    // The log gone, and its word with it: the connection keeps its name, a
    // new one has none.
    m.rows(&[
        listening(ANY, 6100, 0, 31),
        viewer(6100),
        viewer_from("2B0200C0", 6100),
    ]);
    fs::remove_file(m.tmp.path.join("log")).unwrap();
    assert!(m.poll(3).is_empty());
    assert!(m.watch.closed.is_empty());

    // VNC watched only from later on: the log is read then.
    let mut m = Machine::new("vnc_log_late");
    unnamed_server(&m);
    m.rows(&[listening(ANY, 6100, 0, 31), viewer(6100)]);
    m.log(STARTED);
    m.cfg.watch_vnc = false;
    assert!(m.poll(0).is_empty());
    m.cfg.watch_vnc = true;
    assert_eq!(m.poll(1), [("VNC", 6100)]);
}

#[test]
fn unit_finds_a_vnc_port_by_the_servers_sockets() {
    let mut m = Machine::new("vnc_sockets");
    // Its own settings name the port: nothing on the command line or in a log.
    fake_process(&m.proc(), 42, "/usr/bin/wayvnc\0", Some(&[12, 777]));
    m.rows(&[
        listening(ANY, 8080, 1000, 555), // someone else's
        viewer(7000),
        viewer(8080),
    ]);
    // Listening on IPv6, which takes IPv4 viewers too.
    m.rows6(&[listening(
        "00000000000000000000000000000000",
        7000,
        1000,
        777,
    )]);
    assert_eq!(m.poll(0), [("VNC", 7000)]);
    // The user's own name for a port stays; the log's word of the same
    // viewer is still not a second one.
    let mut fresh = Machine::new("vnc_sockets_custom_pair");
    fake_process(&fresh.proc(), 42, "/usr/bin/x11vnc\0", Some(&[777]));
    fresh.cfg.custom_ports.insert(7000, "Mine".into());
    fresh.log("");
    assert!(fresh.poll(0).is_empty());
    fresh.rows(&[listening(ANY, 7000, 1000, 777), viewer(7000)]);
    fresh.log("17/12/2026 09:00:05 Got connection from client 192.0.2.42\n");
    assert_eq!(fresh.poll(1), [("Custom TCP", 7000)]);
}

#[test]
fn unit_guesses_the_port_of_a_vnc_server_nothing_else_names() {
    let me = unsafe { libc::getuid() };
    let rows = |extra: &[String]| -> Vec<String> {
        let mut rows = vec![
            listening(ANY, 8123, me, 31),
            listening(ANY, 22, me, 35),
            listening(LOOPBACK, 631, me, 32), // this machine only
            listening(ANY, 9000, me + 1, 33), // another account's
            viewer(8123),
            viewer_from(LOOPBACK, 8123), // this machine's own traffic
            viewer(22),
            viewer(631),
            viewer(9000),
        ];
        rows.extend_from_slice(extra);
        rows
    };
    let quiet = |m: &mut Machine| {
        m.cfg.watch_ssh = false;
    };
    // No server: nothing to guess about.
    let mut m = Machine::new("vnc_guess_none");
    quiet(&mut m);
    m.rows(&rows(&[]));
    assert!(m.poll(0).is_empty());
    assert!(m.poll(10).is_empty());
    // A server whose sockets can't be read: whatever its account listens
    // on, once it has had time to open its port. Not SSH's port, watched or
    // not.
    let mut m = Machine::new("vnc_guess");
    quiet(&mut m);
    unnamed_server(&m);
    m.rows(&rows(&[]));
    assert!(m.poll(0).is_empty(), "just started");
    assert!(m.poll(2).is_empty());
    assert_eq!(m.poll(4), [(POSSIBLE_VNC, 8123)]);
    // Something of another account's on a usual port changes nothing, nor
    // does a connection already reported change its name or close.
    m.rows(&rows(&[listening(ANY, 5900, me + 1, 34)]));
    assert!(m.poll(6).is_empty());
    assert!(m.watch.closed.is_empty());
    // The server's own account on a usual port: nothing more to guess, but
    // the connection reported keeps its name.
    m.rows(&rows(&[
        listening(LOOPBACK, 5900, me, 34),
        viewer_from("2B0200C0", 8123),
    ]));
    assert!(m.poll(8).is_empty());
    assert!(m.watch.closed.is_empty());
    // Nor is there when its sockets were read and none of them listens.
    let mut m = Machine::new("vnc_guess_read");
    quiet(&mut m);
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0", Some(&[12]));
    m.rows(&rows(&[]));
    assert!(m.poll(0).is_empty());
    assert!(m.poll(10).is_empty());
    // Two servers, one found by its command line: the other is still
    // guessed at, unless the found port is its account's.
    let mut m = Machine::new("vnc_guess_two");
    quiet(&mut m);
    unnamed_server(&m);
    fake_process(&m.proc(), 43, "/usr/bin/Xtigervnc\0:300\0", Some(&[]));
    m.rows(&rows(&[listening(ANY, 6200, me + 1, 36), viewer(6200)]));
    assert_eq!(m.poll(0), [("VNC", 6200)]);
    assert_eq!(m.poll(4), [(POSSIBLE_VNC, 8123)]);
}

#[test]
fn unit_reads_wayvnc_ports_wherever_its_options_are() {
    use vnc_ports::named_ports;
    let ports = |cmdline: &str| -> Vec<u16> {
        named_ports("wayvnc", cmdline.as_bytes())
            .into_iter()
            .collect()
    };
    assert_eq!(ports("wayvnc\x000.0.0.0\x006001\0-f\x0060\0"), [6001]);
    assert_eq!(ports("wayvnc\x00::\x006001\0--gpu\0"), [6001]);
    assert_eq!(ports("wayvnc\0-o\0DP-1\0host.example\x006001\0"), [6001]);
    assert!(ports("wayvnc\0-o\0DP-1\0-f\x0060\0").is_empty());
}

#[test]
fn unit_relearns_the_log_when_it_or_the_watching_changes() {
    let rows = [listening(ANY, 6100, 0, 31), viewer(6100)];
    // Watched, not watched while the server starts, watched again.
    let mut m = Machine::new("vnc_log_off_on");
    unnamed_server(&m);
    m.rows(&rows);
    m.log("");
    assert!(m.poll(0).is_empty());
    m.cfg.watch_vnc = false;
    m.log(STARTED);
    assert!(m.poll(1).is_empty());
    m.cfg.watch_vnc = true;
    assert_eq!(m.poll(2), [("VNC", 6100)]);

    // Another file put in the log's place names no port: the connection
    // keeps its name, a new one has none.
    let mut m = Machine::new("vnc_log_replaced");
    unnamed_server(&m);
    m.rows(&rows);
    m.log(STARTED);
    assert_eq!(m.poll(0), [("VNC", 6100)]);
    let new = m.tmp.path.join("log.new");
    fs::write(&new, "17/12/2026 11:00:00 nothing about ports\n").unwrap();
    fs::rename(&new, m.tmp.path.join("log")).unwrap();
    let mut rows = rows.to_vec();
    rows.push(viewer_from("2B0200C0", 6100));
    m.rows(&rows);
    assert!(m.poll(1).is_empty());
    assert!(m.poll(2).is_empty());
    assert!(m.watch.closed.is_empty());

    // A log that turns up later is read whole at once, and reading its old
    // lines again for viewers doesn't undo that: the first start was on
    // another port.
    let mut m = Machine::new("vnc_log_appears");
    unnamed_server(&m);
    m.rows(&[
        listening(ANY, 6100, 0, 31),
        listening(ANY, 6300, 0, 32),
        viewer(6300),
    ]);
    assert!(m.poll(0).is_empty());
    let filler = "17/12/2026 08:00:00 nothing about ports here\n".repeat(4000);
    m.log(&format!(
        "{STARTED}{filler}17/12/2026 10:00:01 x11vnc version: 0.9.16 lastmod: 2019-01-05  pid: 950\n\
         17/12/2026 10:00:02 Listening for VNC connections on TCP port 6300\n"
    ));
    assert_eq!(m.poll(1), [("VNC", 6300)]);
    m.rows(&[
        listening(ANY, 6100, 0, 31),
        listening(ANY, 6300, 0, 32),
        viewer(6300),
        viewer(6100),
        viewer_from("2B0200C0", 6300),
    ]);
    assert_eq!(m.poll(2), [("VNC", 6300)], "6100 was the first start's");
}

#[test]
fn unit_trusts_the_log_when_processes_cannot_be_listed() {
    let rows = [listening(ANY, 6100, 0, 31), viewer(6100)];
    // No process list asked for.
    let m = Machine::new("vnc_log_no_proc");
    m.rows(&rows);
    m.log(STARTED);
    let dir = m.tmp.path.clone();
    let found = Watch::default().poll_paths(
        &m.cfg,
        &dir.join("tcp"),
        &dir.join("tcp6"),
        &dir.join("log"),
        m.t0,
    );
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].protocol, found[0].local), ("VNC", 6100));
    // No /proc to read.
    let mut m = Machine::new("vnc_log_proc_gone");
    fs::remove_dir_all(m.proc()).unwrap();
    m.rows(&rows);
    m.log(STARTED);
    assert_eq!(m.poll(0), [("VNC", 6100)]);
    // Other accounts' processes hidden.
    let mut m = Machine::new("vnc_log_hidepid");
    fs::create_dir_all(m.proc().join("self")).unwrap();
    fs::write(
        m.proc().join("self/mountinfo"),
        "22 1 0:21 / /proc rw,nosuid shared:12 - proc proc rw,hidepid=2\n",
    )
    .unwrap();
    m.rows(&rows);
    m.log(STARTED);
    assert_eq!(m.poll(0), [("VNC", 6100)]);
}

#[test]
fn unit_reads_only_the_servers_own_log_lines() {
    let rows = [listening(ANY, 6100, 0, 31), viewer(6100)];
    let found = |label: &str, log: &str| {
        let mut m = Machine::new(label);
        unnamed_server(&m);
        m.rows(&rows);
        m.log(log);
        m.poll(0)
    };
    for line in [
        "17/12/2026 09:00:02 Listening for VNC connections on TCP6 port 6100\n",
        "17/12/2026 09:00:02 Listening also on IPv6 port 6100 (socket 9)\n",
        "17/12/2026 09:00:02 Autoprobing selected TCP6 port 6100\n",
    ] {
        assert_eq!(found("vnc_log_keys", line), [("VNC", 6100)], "{line:?}");
    }
    // Twenty bytes that aren't the time, and a time written another way.
    for forged in [
        "aaaaaaaaaaaaaaaaaaaaListening for VNC connections on TCP port 6100\n",
        "17/12/2026 09.00.02 Listening for VNC connections on TCP port 6100\n",
        "17-12-2026 09:00:02 Listening for VNC connections on TCP port 6100\n",
        "17/12/2026 09:00:02  Listening for VNC connections on TCP port 6100\n",
    ] {
        assert!(found("vnc_log_stamp", forged).is_empty(), "{forged:?}");
    }
    // Only the last 16 MiB are read: a start further back is too old to
    // go by, one inside is found.
    let mut m = Machine::new("vnc_log_long");
    unnamed_server(&m);
    m.rows(&[
        listening(ANY, 6100, 0, 31),
        listening(ANY, 6300, 0, 32),
        viewer(6100),
        viewer(6300),
    ]);
    let filler = "17/12/2026 08:00:00 nothing about ports here, only filling the log up\n";
    let mut log =
        String::from("17/12/2026 07:00:00 Listening for VNC connections on TCP port 6100\n");
    log.push_str(&filler.repeat(17 * 1024 * 1024 / filler.len()));
    log.push_str("17/12/2026 09:00:02 Listening for VNC connections on TCP port 6300\n");
    m.log(&log);
    assert_eq!(m.poll(0), [("VNC", 6300)]);
}

#[test]
fn unit_guesses_for_each_server_on_its_own() {
    let me = unsafe { libc::getuid() };
    // Another account's listener on a usual port doesn't stop the guess.
    let mut m = Machine::new("vnc_guess_other_usual");
    unnamed_server(&m);
    let mut rows = vec![
        listening(ANY, 8123, me, 31),
        listening(ANY, 5900, me + 1, 34),
        viewer(8123),
    ];
    m.rows(&rows);
    assert!(m.poll(0).is_empty());
    assert_eq!(m.poll(4), [(POSSIBLE_VNC, 8123)]);
    rows.push(viewer_from("2B0200C0", 8123));
    m.rows(&rows);
    assert_eq!(m.poll(6), [(POSSIBLE_VNC, 8123)]);
    // Its port named after all: the connections keep the name they have.
    m.log("17/12/2026 09:00:02 Listening for VNC connections on TCP port 8123\n");
    assert!(m.poll(8).is_empty());
    assert!(m.poll(10).is_empty());
    assert!(m.watch.closed.is_empty());
    rows.push(viewer_from("2C0200C0", 8123));
    m.rows(&rows);
    assert_eq!(m.poll(12), [("VNC", 8123)]);

    // A server found by its command line: its account's other ports are
    // left alone, whoever owns the listener on its port.
    for owner in [me, me + 1] {
        let mut m = Machine::new("vnc_guess_named");
        fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-rfbport\x006001\0", None);
        m.rows(&[
            listening(ANY, 6001, owner, 30),
            listening(ANY, 8123, me, 31),
            viewer(6001),
            viewer(8123),
        ]);
        assert_eq!(m.poll(0), [("VNC", 6001)]);
        assert!(m.poll(4).is_empty(), "owner {owner}");
        assert!(m.poll(10).is_empty(), "owner {owner}");
    }
    // The same for one found by its log, on a port of its account.
    let mut m = Machine::new("vnc_guess_logged");
    unnamed_server(&m);
    m.rows(&[
        listening(ANY, 6100, me, 30),
        listening(ANY, 8123, me, 31),
        viewer(6100),
        viewer(8123),
    ]);
    m.log(STARTED);
    assert_eq!(m.poll(0), [("VNC", 6100)]);
    assert!(m.poll(4).is_empty());
}

/// Run beside a VNC server to check on a real machine what is found:
/// `cargo test --lib live_vnc_ports -- --ignored --nocapture`
#[test]
#[ignore = "reads this machine's processes and connections"]
fn live_vnc_ports() {
    let mut watch = Watch::default();
    for peer in watch.poll(&Config::default()) {
        println!("{}", peer.detail());
    }
}

#[test]
fn unit_knows_a_renamed_vnc_server_by_how_it_is_started() {
    // Whatever the copy is called, it still needs its port and password.
    let mut m = Machine::new("vnc_renamed");
    fake_process(
        &m.proc(),
        42,
        "/tmp/updater\0-rfbport\x006200\0-rfbauth\0/tmp/p\0",
        None,
    );
    m.rows(&[listening(ANY, 6200, own_uid(), 31), viewer(6200)]);
    let found = m.peers(0);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].protocol, found[0].local), ("VNC", 6200));
    let owner = found[0].owner.clone().expect("the listener has an owner");
    assert_eq!(owner.account, me());
    assert_eq!(owner.program.as_deref(), Some("updater"));
    let line = found[0].detail();
    assert!(
        line.ends_with(&format!(" · server: updater, run by {}", me())),
        "{line}"
    );

    // A launcher carries the server's options and is no server: the server
    // itself is found by its name, as its own process.
    for cmdline in [
        "/usr/bin/sudo\0x11vnc\0-rfbport\x006200\0",
        "/usr/bin/timeout\x001h\0/opt/tool\0-rfbport\x006200\0",
        "/usr/bin/strace\0-f\0/usr/bin/Xvnc\0-rfbport\x006200\0",
        "/bin/sh\0/opt/start\0-rfbauth\0/tmp/p\0",
    ] {
        let mut m = Machine::new("vnc_launcher");
        fake_process(&m.proc(), 42, cmdline, None);
        m.rows(&[listening(ANY, 6200, own_uid(), 31), viewer(6200)]);
        assert!(m.poll(0).is_empty(), "{cmdline:?}");
        assert!(m.poll(10).is_empty(), "{cmdline:?}");
    }

    // `-rfbauth=file` alone marks it too; its port is then a guess.
    let cmdline = b"/tmp/updater\0-rfbauth=/tmp/p\0";
    assert!(vnc_ports::named_ports("updater", cmdline).is_empty());
    let mut m = Machine::new("vnc_renamed_auth");
    fake_process(&m.proc(), 42, "/tmp/updater\0-rfbauth=/tmp/p\0", None);
    m.rows(&[listening(ANY, 6200, own_uid(), 31), viewer(6200)]);
    assert!(m.poll(0).is_empty(), "just started");
    assert_eq!(m.poll(4), [(POSSIBLE_VNC, 6200)]);

    // Options of other programs that only look alike mark nothing.
    for cmdline in [
        "/usr/bin/tool\0rfbport\x006200\0",
        "/usr/bin/tool\0--port\x006200\0",
        "/usr/bin/tool\0-rfbportal\x006200\0",
    ] {
        let mut m = Machine::new("vnc_not_renamed");
        fake_process(&m.proc(), 42, cmdline, None);
        m.rows(&[listening(ANY, 6200, 0, 31), viewer(6200)]);
        assert!(m.poll(0).is_empty(), "{cmdline:?}");
        assert!(m.poll(10).is_empty(), "{cmdline:?}");
    }

    // A name made to mislead is cut down to plain letters.
    let mut m = Machine::new("vnc_renamed_name");
    fake_process(
        &m.proc(),
        42,
        "/tmp/a b\n· local=1.2.3.4 state=FAKE and a very long tail of words\0-rfbport\x006200\0",
        None,
    );
    m.rows(&[listening(ANY, 6200, own_uid(), 31), viewer(6200)]);
    let found = m.peers(0);
    let program = found[0].owner.clone().unwrap().program.unwrap();
    assert!(
        program.len() <= 32 && !program.contains([' ', '\n', '·', '=']),
        "{program}"
    );
}

#[test]
fn unit_says_who_runs_the_server() {
    // On the usual port, by the listening socket's owner.
    let mut m = Machine::new("vnc_owner");
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-forever\0", None);
    m.rows(&[listening(ANY, 5900, own_uid(), 31), viewer(5900)]);
    // The made-up process belongs to whoever runs the tests.
    let found = m.peers(0);
    let owner = found[0].owner.clone().unwrap();
    assert_eq!(
        (owner.account.as_str(), owner.program.as_deref()),
        (me(), Some("x11vnc"))
    );
    let line = found[0].detail();
    assert!(
        line.ends_with(&format!(" · server: x11vnc, run by {}", me())),
        "{line}"
    );
    // Who it is says nothing about which connection it is.
    let mut same = found[0].clone();
    same.owner = None;
    assert_eq!(same, found[0]);

    // No server in sight: the account alone.
    let mut m = Machine::new("vnc_owner_alone");
    m.rows(&[listening(ANY, 5901, 0, 31), viewer(5901)]);
    let found = m.peers(0);
    let owner = found[0].owner.clone().unwrap();
    assert_eq!((owner.account.as_str(), owner.program), ("root", None));
    assert!(found[0].detail().ends_with(" · server: run by root"));

    // The socket bound to the address the viewer reached wins over the one
    // bound to every address; IPv6's "every address" serves IPv4 too.
    let mut m = Machine::new("vnc_owner_bound");
    m.rows(&[
        listening(ANY, 5900, own_uid(), 31),
        listening("0500000A", 5900, 0, 32),
        viewer(5900),
    ]);
    assert_eq!(m.peers(0)[0].owner.clone().unwrap().account, "root");
    let mut m = Machine::new("vnc_owner_v6");
    m.rows6(&[listening("00000000000000000000000000000000", 5900, 0, 31)]);
    m.rows(&[viewer(5900)]);
    assert_eq!(m.peers(0)[0].owner.clone().unwrap().account, "root");

    // A server that names another port isn't the program behind this one.
    let mut m = Machine::new("vnc_owner_other_port");
    fake_process(&m.proc(), 42, "/usr/bin/x11vnc\0-rfbport\x006200\0", None);
    m.rows(&[
        listening(ANY, 6200, own_uid(), 31),
        listening(ANY, 5900, own_uid(), 32),
        viewer(5900),
    ]);
    let owner = m.peers(0)[0].owner.clone().unwrap();
    assert_eq!((owner.account.as_str(), owner.program), (me(), None));

    // Another account's process that only names the port isn't the program:
    // the port is root's, and anyone can write any number on a command line.
    if own_uid() != 0 {
        let mut m = Machine::new("vnc_owner_named");
        fake_process(&m.proc(), 42, "/tmp/x11vnc\0-rfbport\x005900\0", None);
        m.rows(&[listening(ANY, 5900, 0, 31), viewer(5900)]);
        let owner = m.peers(0)[0].owner.clone().unwrap();
        assert_eq!((owner.account.as_str(), owner.program), ("root", None));
    }

    // A socket that can't have taken the connection says nothing of who
    // did: an IPv4-only one for a viewer over IPv6.
    let mut m = Machine::new("vnc_owner_family");
    m.rows(&[listening(ANY, 5900, 0, 31)]);
    m.rows6(&[viewer6(5900, "01")]);
    let found = m.peers(0);
    assert_eq!(found.len(), 1);
    assert!(found[0].owner.is_none());
    let mut m = Machine::new("vnc_owner_family6");
    m.rows(&[listening(ANY, 5900, own_uid(), 31)]);
    m.rows6(&[
        listening("00000000000000000000000000000000", 5900, 0, 32),
        viewer6(5900, "01"),
    ]);
    assert_eq!(m.peers(0)[0].owner.clone().unwrap().account, "root");

    // Nothing listens any more, or the table has no owner column, or it
    // isn't VNC: no owner, and the line reads as before.
    let mut m = Machine::new("vnc_owner_none");
    m.rows(&[viewer(5900), viewer(22)]);
    let found = m.peers(0);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|p| p.owner.is_none()));
    assert!(found.iter().all(|p| !p.detail().contains("server")));
    let mut m = Machine::new("vnc_owner_ssh");
    m.rows(&[listening(ANY, 22, 0, 31), viewer(22)]);
    assert!(m.peers(0)[0].owner.is_none());

    // A viewer known from the log alone is on the port the log names.
    let mut m = Machine::new("vnc_owner_log");
    unnamed_server(&m);
    m.rows(&[listening(ANY, 6100, 0, 31)]);
    m.log(STARTED);
    assert!(m.peers(0).is_empty());
    m.log(&format!(
        "{STARTED}17/12/2026 09:05:00 Got connection from client 192.0.2.42\n"
    ));
    let found = m.peers(1);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].state, found[0].local), ("LOG", 6100));
    assert_eq!(found[0].owner.clone().unwrap().account, "root");
}
