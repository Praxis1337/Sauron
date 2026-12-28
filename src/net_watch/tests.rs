use super::*;
use std::path::Path;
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

/// One process of a made-up /proc. `sockets` are the inodes of its open
/// sockets; `None` leaves them unreadable, as another account's are.
fn fake_process(root: &Path, pid: u32, cmdline: &str, sockets: Option<&[u64]>) {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("cmdline"), cmdline).unwrap();
    let program = cmdline.split('\0').next().unwrap();
    let program = program.rsplit('/').next().unwrap();
    fs::write(dir.join("comm"), format!("{program}\n")).unwrap();
    if let Some(sockets) = sockets {
        fs::create_dir_all(dir.join("fd")).unwrap();
        for (n, inode) in sockets.iter().enumerate() {
            std::os::unix::fs::symlink(
                format!("socket:[{inode}]"),
                dir.join("fd").join(n.to_string()),
            )
            .unwrap();
        }
    }
}

const FULL_HEADER: &str =
    "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
/// 0.0.0.0, 127.0.0.1 and 192.0.2.42 as the kernel writes them.
const ANY: &str = "00000000";
const LOOPBACK: &str = "0100007F";
const OUTSIDE: &str = "2A0200C0";

/// This machine listening on `port` at `ip`.
fn listening(ip: &str, port: u16, uid: u32, inode: u64) -> String {
    format!(
        "   0: {ip}:{port:04X} 00000000:0000 0A 00000000:00000000 00:00000000 00000000 {uid:5} 0 {inode} 1 0000000000000000 100 0 0 10 0"
    )
}

/// `from` connected to this machine (10.0.0.5) on `port`.
fn viewer_from(from: &str, port: u16) -> String {
    format!(
        "   1: 0500000A:{port:04X} {from}:C738 01 00000000:00000000 00:00000000 00000000     0 0 9 1 0000000000000000 20 4 30 10 -1"
    )
}

fn viewer(port: u16) -> String {
    viewer_from(OUTSIDE, port)
}

/// A made-up machine: its connection tables, x11vnc log and /proc.
struct Machine {
    tmp: UnitTempDir,
    watch: Watch,
    cfg: Config,
    t0: Instant,
}

impl Machine {
    fn new(label: &str) -> Self {
        let tmp = UnitTempDir::new(label);
        fs::create_dir_all(tmp.path.join("proc")).unwrap();
        fs::write(tmp.path.join("tcp6"), FULL_HEADER).unwrap();
        let machine = Self {
            tmp,
            watch: Watch::default(),
            cfg: Config::default(),
            t0: Instant::now(),
        };
        machine.rows(&[]);
        machine
    }
    fn proc(&self) -> std::path::PathBuf {
        self.tmp.path.join("proc")
    }
    fn rows(&self, rows: &[String]) {
        let text = format!("{FULL_HEADER}{}\n", rows.join("\n"));
        fs::write(self.tmp.path.join("tcp"), text).unwrap();
    }
    fn rows6(&self, rows: &[String]) {
        let text = format!("{FULL_HEADER}{}\n", rows.join("\n"));
        fs::write(self.tmp.path.join("tcp6"), text).unwrap();
    }
    fn log(&self, text: &str) {
        fs::write(self.tmp.path.join("log"), text).unwrap();
    }
    /// What a poll `secs` after the start reports, as (protocol, local port).
    fn poll(&mut self, secs: u64) -> Vec<(&'static str, u16)> {
        let dir = &self.tmp.path;
        self.watch
            .poll_inner(
                &self.cfg,
                &dir.join("tcp"),
                &dir.join("tcp6"),
                &dir.join("log"),
                Some(&dir.join("proc")),
                self.t0 + Duration::from_secs(secs),
            )
            .iter()
            .map(|p| (p.protocol, p.local))
            .collect()
    }
}

/// A server whose port nothing but its log or its account can tell.
fn unnamed_server(machine: &Machine) {
    fake_process(&machine.proc(), 42, "/usr/bin/x11vnc\0-forever\0", None);
}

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

impl Machine {
    /// What a poll `secs` after the start reports, in full.
    fn peers(&mut self, secs: u64) -> Vec<Peer> {
        let dir = &self.tmp.path;
        self.watch.poll_inner(
            &self.cfg,
            &dir.join("tcp"),
            &dir.join("tcp6"),
            &dir.join("log"),
            Some(&dir.join("proc")),
            self.t0 + Duration::from_secs(secs),
        )
    }
    /// The kernel announces that a connection from `from` to `port` ended.
    fn ends(&mut self, from: [u8; 4], port: u16) {
        self.watch.ended.push(ended::Ended {
            local_ip: [10, 0, 0, 5].into(),
            local: port,
            ip: from.into(),
            remote: 0xC738,
        });
    }
}

fn own_uid() -> u32 {
    unsafe { libc::getuid() }
}

/// What the account running the tests is called as a server's owner.
fn me() -> &'static str {
    if own_uid() == 0 {
        "root"
    } else {
        "you"
    }
}

/// `greets_on_7000`, but 7300 says nothing the first two times it is asked,
/// and 7301 never says anything.
fn greets_late(port: SocketAddr) -> ask::Asked {
    let mut asked = greets_on_7000(port);
    asked.answer = match port.port() {
        7300 if self::asked(7300) < 3 => ask::Answer::Silent,
        7300 => ask::Answer::Vnc,
        7301 => ask::Answer::Silent,
        _ => asked.answer,
    };
    asked
}

/// A connection over IPv6 to this machine's `port`, in the given state.
fn viewer6(port: u16, state: &str) -> String {
    format!(
        "   1: B80D0120000000000000000005000000:{port:04X} B80D0120000000000000000009000000:C738 {state} 00000000:00000000 00:00000000 00000000     0 0 9 1 0000000000000000 20 4 30 10 -1"
    )
}

/// [`viewer`], in another state.
fn viewer_in(port: u16, state: &str) -> String {
    viewer(port).replacen(" 01 ", &format!(" {state} "), 1)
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

#[test]
fn unit_reports_a_viewer_that_came_and_went_between_two_polls() {
    let mut m = Machine::new("vnc_brief");
    m.rows(&[listening(ANY, 5900, 0, 31)]);
    assert!(m.peers(0).is_empty());
    // Never in the tables: only the kernel's word that it ended.
    m.ends([192, 0, 2, 42], 5900);
    let found = m.peers(1);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (
            found[0].protocol,
            found[0].state,
            found[0].local,
            found[0].remote
        ),
        ("VNC", "ENDED", 5900, 0xC738)
    );
    assert_eq!(found[0].owner.clone().unwrap().account, "root");
    assert!(found[0].detail().contains("state=ENDED"));
    // It was never open as far as the tables go: nothing closes later.
    assert!(m.peers(2).is_empty());
    assert!(m.watch.closed.is_empty());

    // Told twice in one go, reported once.
    m.ends([192, 0, 2, 43], 5900);
    m.ends([192, 0, 2, 43], 5900);
    assert_eq!(m.peers(3).len(), 1);

    // One the tables showed is reported from them, and its end is no news:
    // while it shows, in the poll it leaves, and well after.
    let open = [listening(ANY, 5900, 0, 31), viewer(5900)];
    m.rows(&open);
    assert_eq!(m.poll(4), [("VNC", 5900)]);
    m.ends([192, 0, 2, 42], 5900);
    assert!(m.peers(5).is_empty());
    m.rows(&open[..1]);
    m.ends([192, 0, 2, 42], 5900);
    assert!(m.peers(6).is_empty());
    assert_eq!(m.watch.closed.len(), 1);
    m.rows(&open);
    assert_eq!(m.poll(7), [("VNC", 5900)]);
    m.rows(&open[..1]);
    assert!(m.peers(8).is_empty());
    m.ends([192, 0, 2, 42], 5900);
    assert!(m.peers(60).is_empty(), "announced a minute after it left");
    // That end was used up: the same ends again are a new connection.
    m.ends([192, 0, 2, 42], 5900);
    assert_eq!(m.peers(61).len(), 1);

    // A server that keeps a dead connection open is heard of late. One that
    // closed its side first lingers in the tables (TIME-WAIT) and leaves
    // with no notice yet; one whose notice came while it still showed
    // (closed here, the other end silent) has none to come.
    let mut m2 = Machine::new("vnc_late");
    let listen = listening(ANY, 5900, 0, 31);
    m2.rows(&[listen.clone(), viewer_in(5900, "06")]);
    assert_eq!(m2.poll(0), [("VNC", 5900)]);
    m2.rows(std::slice::from_ref(&listen));
    assert!(m2.peers(60).is_empty());
    m2.ends([192, 0, 2, 42], 5900);
    assert!(
        m2.peers(1000).is_empty(),
        "its end, a quarter of an hour on"
    );
    m2.rows(&[listen.clone(), viewer_in(5900, "05")]);
    assert_eq!(m2.poll(1001), [("VNC", 5900)]);
    m2.ends([192, 0, 2, 42], 5900);
    assert!(m2.peers(1002).is_empty());
    m2.rows(std::slice::from_ref(&listen));
    assert!(m2.peers(1060).is_empty());
    // So the same ends again are a new viewer, and not that one's end.
    m2.ends([192, 0, 2, 42], 5900);
    assert_eq!(m2.peers(1061).len(), 1);

    // Closed abruptly, the kernel's notice has lost the viewer's port: it
    // is still reported, once, and reads as a connection, not a log line.
    let mut m3 = Machine::new("vnc_abrupt");
    m3.rows(std::slice::from_ref(&listen));
    let abrupt = |m: &mut Machine| {
        m.watch.ended.push(ended::Ended {
            local_ip: [10, 0, 0, 5].into(),
            local: 5900,
            ip: [192, 0, 2, 42].into(),
            remote: 0,
        })
    };
    abrupt(&mut m3);
    let found = m3.peers(0);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].state, found[0].remote), ("ENDED", 0));
    assert!(!found[0].from_log());
    let line = found[0].detail();
    assert!(
        line.contains("(TCP)") && line.contains("remote=192.0.2.42:0"),
        "{line}"
    );
    // One the tables showed is that one: while it shows, and after.
    m3.rows(&[listen.clone(), viewer(5900)]);
    assert_eq!(m3.poll(1), [("VNC", 5900)]);
    abrupt(&mut m3);
    assert!(m3.peers(2).is_empty());
    m3.rows(&[listen.clone(), viewer(5900)]);
    assert!(m3.peers(3).is_empty());
    m3.rows(std::slice::from_ref(&listen));
    assert!(m3.peers(4).is_empty());
    abrupt(&mut m3);
    assert!(m3.peers(5).is_empty());
    abrupt(&mut m3);
    assert_eq!(m3.peers(6).len(), 1, "and the next is someone new");

    // Ports nobody watches, and addresses that are left alone, stay quiet.
    m.ends([192, 0, 2, 42], 8080);
    assert!(m.peers(62).is_empty());
    m.cfg.allow_bocal = true;
    m.ends([10, 23, 1, 3], 5900);
    assert!(m.peers(63).is_empty());
    assert_eq!(m.watch.ignored.len(), 1);
    assert_eq!(m.watch.ignored[0].0.state, "ENDED");

    // Other services are caught the same way; with their watching off, not.
    let mut m = Machine::new("ssh_brief");
    m.ends([192, 0, 2, 42], 22);
    assert_eq!(m.poll(0), [("SSH", 22)]);
    m.cfg.watch_ssh = false;
    m.ends([192, 0, 2, 44], 22);
    assert!(m.poll(1).is_empty());

    // The log's line for the same brief viewer pairs with it: one report.
    let mut m = Machine::new("vnc_brief_log");
    m.rows(&[listening(ANY, 5900, 0, 31)]);
    m.log("");
    assert!(m.peers(0).is_empty());
    m.log("17/12/2026 09:05:00 Got connection from client 192.0.2.42\n");
    m.ends([192, 0, 2, 42], 5900);
    assert_eq!(m.peers(1).len(), 1);
    assert!(m.peers(2).is_empty());
}

#[test]
fn unit_reads_the_kernels_notice_of_an_ended_connection() {
    // A netlink header, then family, state, timer, retrans, ports, addresses.
    fn notice(
        kind: u16,
        family: u8,
        state: u8,
        local: u16,
        remote: u16,
        a: &[u8],
        b: &[u8],
    ) -> Vec<u8> {
        let mut body = vec![family, state, 0, 0];
        body.extend(local.to_be_bytes());
        body.extend(remote.to_be_bytes());
        for ip in [a, b] {
            let mut bytes = ip.to_vec();
            bytes.resize(16, 0);
            body.extend(bytes);
        }
        body.resize(72 + 9, 0); // and attributes after, to an odd length
        let mut all = ((16 + body.len()) as u32).to_ne_bytes().to_vec();
        all.extend(kind.to_ne_bytes());
        all.extend([0u8; 10]);
        all.extend(body);
        all.resize((all.len() + 3) & !3, 0);
        all
    }
    let v4 = notice(20, 2, 7, 5900, 51000, &[10, 0, 0, 5], &[192, 0, 2, 42]);
    let mapped = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 0, 2, 43];
    let v6 = notice(21, 10, 1, 6001, 51001, &mapped, &mapped);
    let listening = notice(20, 2, 10, 5900, 0, &[0; 4], &[0; 4]);
    let unbound = notice(20, 2, 7, 5900, 0, &[10, 0, 0, 5], &[0; 4]);
    let other = notice(3, 2, 7, 5900, 51000, &[10, 0, 0, 5], &[192, 0, 2, 42]);
    let all = [v4.clone(), other, listening, v6, unbound].concat();
    let found = ended::parse(&all);
    assert_eq!(found.len(), 2, "{found:?}");
    let ip = |a: [u8; 4]| IpAddr::from(a);
    assert_eq!(
        (
            found[0].local_ip,
            found[0].local,
            found[0].ip,
            found[0].remote
        ),
        (ip([10, 0, 0, 5]), 5900, ip([192, 0, 2, 42]), 51000)
    );
    // IPv4 carried over IPv6 reads as IPv4, as in the tables.
    assert_eq!((found[1].ip, found[1].local), (ip([192, 0, 2, 43]), 6001));
    // Cut short, or with a length that lies: what is whole, and no panic.
    for cut in 0..v4.len() - 3 {
        assert!(ended::parse(&v4[..cut]).is_empty());
    }
    let mut lies = v4.clone();
    lies[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
    assert!(ended::parse(&lies).is_empty());
    lies[..4].copy_from_slice(&3u32.to_ne_bytes());
    assert!(ended::parse(&lies).is_empty());
}

/// `cargo test --lib hears_the_kernel -- --ignored`
#[test]
#[ignore = "needs a kernel that announces connections ending"]
fn live_hears_the_kernel_about_a_real_connection_ending() {
    // Where the kernel offers no notices there is nothing to check.
    let Some(mut notices) = ended::Notices::open() else {
        return;
    };
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let port = listener.local_addr().unwrap().port();
    let client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (served, _) = listener.accept().unwrap();
    drop((client, served));
    let mut found = Vec::new();
    for _ in 0..200 {
        notices.take(&mut found);
        if found.iter().any(|end: &ended::Ended| end.local == port) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no notice for port {port}: {found:?}");
}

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

/// Ports 7000 and 7001 greet as VNC; asking comes from 127.0.0.1:40000.
fn greets_on_7000(port: SocketAddr) -> ask::Asked {
    ASKED.lock().unwrap().push(port);
    ask::Asked {
        answer: if matches!(port.port(), 7000 | 7001) {
            ask::Answer::Vnc
        } else {
            ask::Answer::Other
        },
        from: Some(SocketAddr::from(([127, 0, 0, 1], 40000))),
        to: None,
    }
}
/// What [`greets_on_7000`] was asked, by every test that uses it.
static ASKED: std::sync::Mutex<Vec<SocketAddr>> = std::sync::Mutex::new(Vec::new());

/// How often `port` was asked.
fn asked(port: u16) -> usize {
    ASKED
        .lock()
        .unwrap()
        .iter()
        .filter(|at| at.port() == port)
        .count()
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
