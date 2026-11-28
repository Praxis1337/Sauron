use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sauron::config::Config;
use sauron::net_watch::Watch;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sg_nw_test_{}_{}_{}_{}",
            name,
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create isolated test temp dir");
        Self { path }
    }

    fn fixtures(&self) -> (PathBuf, PathBuf, PathBuf) {
        let tcp = self.path.join("tcp");
        let tcp6 = self.path.join("tcp6");
        let log = self.path.join("x11vnc.log");
        write_proc(&tcp, &[]);
        write_proc(&tcp6, &[]);
        fs::write(&log, "").unwrap();
        (tcp, tcp6, log)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn hex_v4(ip: Ipv4Addr, port: u16) -> String {
    let word = u32::from_ne_bytes(ip.octets());
    format!("{word:08X}:{port:04X}")
}

fn hex_v6(ip: Ipv6Addr, port: u16) -> String {
    let o = ip.octets();
    let mut out = String::with_capacity(37);
    for &c in o.as_chunks::<4>().0 {
        let word = u32::from_ne_bytes(c);
        out.push_str(&format!("{word:08X}"));
    }
    out.push(':');
    out.push_str(&format!("{port:04X}"));
    out
}

fn proc_row(slot: usize, local: &str, remote: &str, state: &str) -> String {
    format!(
        "  {slot}: {local} {remote} {state} 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 20 4 30 10 -1"
    )
}

fn write_proc(path: &Path, rows: &[String]) {
    let mut content = String::from(
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n",
    );
    for row in rows {
        content.push_str(row);
        content.push('\n');
    }
    fs::write(path, content).unwrap();
}

#[test]
fn net_watch_reports_every_state_but_listening() {
    let tmp = TestDir::new("states");
    let (tcp, tcp6, log) = tmp.fixtures();
    let cfg = Config::default();
    let mut watch = Watch::default();
    let t0 = Instant::now();

    let lip = Ipv4Addr::new(127, 0, 0, 1);
    let rip1 = Ipv4Addr::new(192, 0, 2, 10);
    let rip2 = Ipv4Addr::new(192, 0, 2, 11);

    write_proc(
        &tcp,
        &[
            proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip1, 41001), "01"), // ESTABLISHED
            proc_row(1, &hex_v4(lip, 5911), &hex_v4(rip2, 41002), "03"), // SYN_RECV
            proc_row(
                2,
                &hex_v4(lip, 5900),
                &hex_v4(Ipv4Addr::UNSPECIFIED, 0),
                "0A",
            ), // LISTEN
            proc_row(3, &hex_v4(lip, 5901), &hex_v4(rip1, 41003), "06"), // TIME_WAIT
            proc_row(4, &hex_v4(lip, 5902), &hex_v4(rip1, 41004), "02"), // SYN_SENT
            proc_row(5, &hex_v4(lip, 5903), &hex_v4(rip1, 41005), "07"), // CLOSE
        ],
    );

    // Like the shell monitor (ss -tn): every state but listening, so a
    // connection that is opening or has just ended is still reported.
    let ev = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0);
    let mut found: Vec<(u16, u16)> = ev.iter().map(|p| (p.local, p.remote)).collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            (5900, 41001),
            (5901, 41003),
            (5902, 41004),
            (5903, 41005),
            (5911, 41002)
        ]
    );

    // A connection moving from SYN_RECV (03) to ESTABLISHED (01) was
    // already reported: no second alert.
    write_proc(
        &tcp,
        &[
            proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip1, 41001), "01"),
            proc_row(1, &hex_v4(lip, 5911), &hex_v4(rip2, 41002), "01"),
        ],
    );
    let ev2 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(500));
    assert!(ev2.is_empty());
    // The others ended.
    assert_eq!(watch.closed.len(), 3);
}

#[test]
fn net_watch_port_boundaries_and_detector_toggles() {
    let tmp = TestDir::new("ports");
    let (tcp, tcp6, log) = tmp.fixtures();
    let lip = Ipv4Addr::new(127, 0, 0, 1);
    let rip = Ipv4Addr::new(198, 51, 100, 7);

    write_proc(
        &tcp,
        &[
            proc_row(0, &hex_v4(lip, 5899), &hex_v4(rip, 40000), "01"),
            proc_row(1, &hex_v4(lip, 5900), &hex_v4(rip, 40001), "01"),
            proc_row(2, &hex_v4(lip, 5999), &hex_v4(rip, 55555), "01"),
            proc_row(3, &hex_v4(lip, 6000), &hex_v4(rip, 40002), "01"),
            proc_row(4, &hex_v4(lip, 22), &hex_v4(rip, 40003), "01"),
            proc_row(5, &hex_v4(lip, 3389), &hex_v4(rip, 40004), "01"),
        ],
    );

    let t0 = Instant::now();

    // VNC only
    let mut watch_vnc_only = Watch::default();
    let cfg_default = Config {
        watch_ssh: false,
        watch_rdp: false,
        ..Config::default()
    };
    let ev = watch_vnc_only.poll_paths(&cfg_default, &tcp, &tcp6, &log, t0);
    assert_eq!(ev.len(), 2);
    assert_eq!(ev[0].local, 5900);
    assert_eq!(ev[1].local, 5999);
    assert_eq!(ev[1].remote, 55555);

    // The default: VNC + SSH + RDP
    let mut watch_strict = Watch::default();
    let cfg_strict = Config::default();
    let ev_all = watch_strict.poll_paths(&cfg_strict, &tcp, &tcp6, &log, t0);
    let protos: Vec<(&str, u16)> = ev_all.iter().map(|p| (p.protocol, p.local)).collect();
    assert_eq!(
        protos,
        vec![("RDP", 3389), ("SSH", 22), ("VNC", 5900), ("VNC", 5999)]
    );

    // All detectors OFF -> nothing emitted for sockets or log lines
    let mut watch_paused = Watch::default();
    let cfg_paused = Config {
        watch_vnc: false,
        watch_ssh: false,
        watch_rdp: false,
        ..Config::default()
    };
    assert!(watch_paused
        .poll_paths(&cfg_paused, &tcp, &tcp6, &log, t0)
        .is_empty());
    fs::write(&log, "Got connection from client 198.51.100.7\n").unwrap();
    assert!(watch_paused
        .poll_paths(
            &cfg_paused,
            &tcp,
            &tcp6,
            &log,
            t0 + Duration::from_millis(500)
        )
        .is_empty());
}

#[test]
fn net_watch_ipv6_and_ipv4_mapped_normalization() {
    let tmp = TestDir::new("ipv6");
    let (tcp, tcp6, log) = tmp.fixtures();
    let cfg = Config {
        watch_vnc: true,
        ..Config::default()
    };
    let mut watch = Watch::default();
    let t0 = Instant::now();

    // Literal Linux x86_64 /proc/net/tcp6 hex for ::1:5902 and ::ffff:127.0.0.1:5903
    let v6_loop = "00000000000000000000000001000000";
    let v4_mapped = "0000000000000000FFFF00000100007F";
    write_proc(
        &tcp6,
        &[
            proc_row(
                0,
                &format!("{v6_loop}:170E"),
                &format!("{v6_loop}:B352"),
                "01",
            ),
            proc_row(
                1,
                &format!("{v4_mapped}:170F"),
                &format!("{v4_mapped}:B352"),
                "01",
            ),
        ],
    );

    let ev = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0);
    assert_eq!(ev.len(), 2);
    // BTreeSet orders IpAddr::V4 before IpAddr::V6
    assert_eq!(ev[0].ip, IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    assert_eq!(ev[0].local_ip, IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    assert_eq!(ev[0].local, 5903);
    assert_eq!(ev[0].remote, 45906);

    assert_eq!(ev[1].ip, IpAddr::V6(Ipv6Addr::LOCALHOST));
    assert_eq!(ev[1].local_ip, IpAddr::V6(Ipv6Addr::LOCALHOST));
    assert_eq!(ev[1].local, 5902);
    assert_eq!(ev[1].remote, 45906);

    // Also test programmatic hex_v6 helper
    let mapped = Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0xc000, 0x022a);
    write_proc(
        &tcp6,
        &[proc_row(
            0,
            &hex_v6(mapped, 5904),
            &hex_v6(mapped, 50000),
            "01",
        )],
    );
    let ev2 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(500));
    assert_eq!(ev2.len(), 1);
    assert_eq!(ev2[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 42)));
}

#[test]
fn net_watch_dedup_close_reconnect_and_multi_port() {
    let tmp = TestDir::new("dedup");
    let (tcp, tcp6, log) = tmp.fixtures();
    let cfg = Config {
        watch_ssh: true,
        ..Config::default()
    };
    let mut watch = Watch::default();
    let t0 = Instant::now();
    let lip = Ipv4Addr::new(127, 0, 0, 1);
    let rip = Ipv4Addr::new(192, 0, 2, 88);

    write_proc(
        &tcp,
        &[
            proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip, 40001), "01"),
            proc_row(1, &hex_v4(lip, 22), &hex_v4(rip, 40002), "01"),
        ],
    );
    assert_eq!(watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0).len(), 2);
    // Still open on next tick -> no duplicate alert
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(500))
        .is_empty());

    // Close VNC socket, keep SSH
    write_proc(
        &tcp,
        &[proc_row(1, &hex_v4(lip, 22), &hex_v4(rip, 40002), "01")],
    );
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(1000))
        .is_empty());

    // Reconnect VNC socket -> re-alerts
    write_proc(
        &tcp,
        &[
            proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip, 40001), "01"),
            proc_row(1, &hex_v4(lip, 22), &hex_v4(rip, 40002), "01"),
        ],
    );
    let ev = watch.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(1500));
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].protocol, "VNC");
}

#[test]
fn net_watch_x11vnc_log_tail_partial_rotation_truncation_and_not_found() {
    let tmp = TestDir::new("log_tail");
    let (tcp, tcp6, log) = tmp.fixtures();
    let cfg = Config::default();
    let mut watch = Watch::default();
    let mut now = Instant::now();

    // Pre-existing lines before first poll must be ignored
    fs::write(&log, "Got connection from client 192.0.2.1\n").unwrap();
    assert!(watch.poll_paths(&cfg, &tcp, &tcp6, &log, now).is_empty());

    // Live append + partial line buffered until newline
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.2").unwrap();
        write!(f, "Got connection from cl").unwrap();
    }
    now += Duration::from_millis(500);
    let ev1 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, now);
    assert_eq!(ev1.len(), 1);
    assert_eq!(ev1[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)));
    assert_eq!(ev1[0].remote, 0);

    // Complete partial line + malformed IP + ::ffff:127.0.0.1 + [::1]
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "ient 192.0.2.3").unwrap();
        writeln!(f, "Got connection from client not_an_ip").unwrap();
        writeln!(f, "Got connection from client ::ffff:127.0.0.1").unwrap();
        writeln!(f, "Got connection from client [::1]").unwrap();
    }
    now += Duration::from_millis(500);
    let ev2 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, now);
    assert_eq!(
        ev2.iter().map(|p| p.ip).collect::<Vec<_>>(),
        vec![
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 3)),
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ]
    );

    // Inode rotation: rename + recreate
    let rotated = tmp.path.join("x11vnc.log.1");
    fs::rename(&log, &rotated).unwrap();
    fs::write(&log, "Got connection from client 192.0.2.4\n").unwrap();
    now += Duration::from_millis(500);
    let ev3 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, now);
    assert_eq!(ev3.len(), 1);
    assert_eq!(ev3[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 4)));

    // copytruncate: truncate to 0 then write shorter content (pos > len resets to 0)
    fs::write(&log, "").unwrap();
    now += Duration::from_millis(500);
    assert!(watch.poll_paths(&cfg, &tcp, &tcp6, &log, now).is_empty());
    fs::write(&log, "Got connection from client 192.0.2.5\n").unwrap();
    now += Duration::from_millis(500);
    let ev4 = watch.poll_paths(&cfg, &tcp, &tcp6, &log, now);
    assert_eq!(ev4.len(), 1);
    assert_eq!(ev4[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 5)));

    // Missing at startup -> created later -> reads from offset 0
    let mut watch_missing = Watch::default();
    let missing_log = tmp.path.join("missing.log");
    assert!(watch_missing
        .poll_paths(&cfg, &tcp, &tcp6, &missing_log, now)
        .is_empty());
    fs::write(&missing_log, "Got connection from client 192.0.2.6\n").unwrap();
    now += Duration::from_millis(500);
    let ev5 = watch_missing.poll_paths(&cfg, &tcp, &tcp6, &missing_log, now);
    assert_eq!(ev5.len(), 1);
    assert_eq!(ev5[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 6)));

    // Deleted mid-partial-line then recreated -> partial buffer reset
    fs::write(&missing_log, "Got connection from client ").unwrap();
    now += Duration::from_millis(500);
    assert!(watch_missing
        .poll_paths(&cfg, &tcp, &tcp6, &missing_log, now)
        .is_empty());
    fs::remove_file(&missing_log).unwrap();
    now += Duration::from_millis(500);
    assert!(watch_missing
        .poll_paths(&cfg, &tcp, &tcp6, &missing_log, now)
        .is_empty());
    fs::write(&missing_log, "192.0.2.7\n").unwrap();
    now += Duration::from_millis(500);
    assert!(watch_missing
        .poll_paths(&cfg, &tcp, &tcp6, &missing_log, now)
        .is_empty());
}

#[test]
fn net_watch_one_second_pairing_cache() {
    let tmp = TestDir::new("pairing");
    let (tcp, tcp6, log) = tmp.fixtures();
    let cfg = Config::default();
    let lip = Ipv4Addr::new(127, 0, 0, 1);
    let rip = Ipv4Addr::new(192, 0, 2, 20);
    let t0 = Instant::now();

    // 1. Same tick socket + log -> 1 socket peer
    let mut w1 = Watch::default();
    assert!(w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0).is_empty());
    write_proc(
        &tcp,
        &[proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip, 45001), "01")],
    );
    fs::write(&log, "Got connection from client 192.0.2.20\n").unwrap();
    let ev = w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(100));
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].remote, 45001);

    // 2. Socket at t+500ms, log at t+1500ms (exactly 1000ms delta -> paired!)
    write_proc(
        &tcp,
        &[proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip, 45002), "01")],
    );
    let ev_s = w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(500));
    assert_eq!(ev_s.len(), 1);
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.20").unwrap();
    }
    assert!(w1
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(1500))
        .is_empty());

    // 3. Socket at t+2000ms, log at t+3001ms (1001ms delta -> expired, emits log peer)
    write_proc(
        &tcp,
        &[proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip, 45003), "01")],
    );
    assert_eq!(
        w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(2000))
            .len(),
        1
    );
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.20").unwrap();
    }
    let ev_exp = w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(3001));
    assert_eq!(ev_exp.len(), 1);
    assert_eq!(ev_exp[0].remote, 0);

    // 4. Log first, then socket at +500ms -> 1 log peer, socket suppressed
    let rip_b = Ipv4Addr::new(192, 0, 2, 21);
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.21").unwrap();
    }
    let ev_log_first = w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(4000));
    assert_eq!(ev_log_first.len(), 1);
    assert_eq!(ev_log_first[0].remote, 0);
    write_proc(
        &tcp,
        &[proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip_b, 45004), "01")],
    );
    assert!(w1
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(4500))
        .is_empty());

    // 5. Log first, then socket at +1500ms -> both emit
    let rip_c = Ipv4Addr::new(192, 0, 2, 22);
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.22").unwrap();
    }
    assert_eq!(
        w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(6000))
            .len(),
        1
    );
    write_proc(
        &tcp,
        &[proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip_c, 45005), "01")],
    );
    assert_eq!(
        w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(7500))
            .len(),
        1
    );

    // 6. Dual-stack ::ffff:127.0.0.1 socket + 127.0.0.1 log -> paired into 1 peer
    let v4_mapped = "0000000000000000FFFF00000100007F";
    write_proc(
        &tcp6,
        &[proc_row(
            0,
            &format!("{v4_mapped}:170C"),
            &format!("{v4_mapped}:B352"),
            "01",
        )],
    );
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 127.0.0.1").unwrap();
    }
    let ev_ds = w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(8000));
    assert_eq!(ev_ds.len(), 1);
    assert_eq!(ev_ds[0].ip, IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));

    // 7. Multi-connection FIFO queue: 2 sockets + 2 logs paired, 3rd log emits
    write_proc(&tcp6, &[]);
    let rip_m = Ipv4Addr::new(192, 0, 2, 23);
    write_proc(
        &tcp,
        &[
            proc_row(0, &hex_v4(lip, 5900), &hex_v4(rip_m, 45010), "01"),
            proc_row(1, &hex_v4(lip, 5900), &hex_v4(rip_m, 45011), "01"),
        ],
    );
    assert_eq!(
        w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(9000))
            .len(),
        2
    );
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.23").unwrap();
        writeln!(f, "Got connection from client 192.0.2.23").unwrap();
    }
    assert!(w1
        .poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(9200))
        .is_empty());
    {
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "Got connection from client 192.0.2.23").unwrap();
    }
    let ev_extra = w1.poll_paths(&cfg, &tcp, &tcp6, &log, t0 + Duration::from_millis(9300));
    assert_eq!(ev_extra.len(), 1);
    assert_eq!(ev_extra[0].remote, 0);
}

#[test]
fn custom_port_survives_tcp_table_outage_without_duplicate_warning() {
    let tmp = TestDir::new("coverage");
    let (tcp, tcp6, log) = tmp.fixtures();
    let mut cfg = Config::default();
    cfg.custom_ports.insert(2000, "Lab VNC".into());
    let row = proc_row(
        0,
        &hex_v4(Ipv4Addr::LOCALHOST, 2000),
        &hex_v4(Ipv4Addr::new(192, 0, 2, 1), 42000),
        "01",
    );
    let mut watch = Watch::default();
    write_proc(&tcp, std::slice::from_ref(&row));
    let events = watch.poll_paths(&cfg, &tcp, &tcp6, &log, Instant::now());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].local, 2000);
    fs::remove_file(&tcp).unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, Instant::now())
        .is_empty());
    assert_eq!(watch.unavailable, [true, false]);
    write_proc(&tcp, &[row]);
    fs::remove_file(&tcp6).unwrap();
    assert!(watch
        .poll_paths(&cfg, &tcp, &tcp6, &log, Instant::now())
        .is_empty());
    assert_eq!(watch.unavailable, [false, true]);
}
