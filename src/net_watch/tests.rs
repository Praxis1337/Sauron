//! Network watcher tests, one file per subject; the made-up post, its
//! servers and its viewers are here.

use super::*;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

mod asked_ports;
mod connections;
mod ended_connections;
mod server_log;
mod vnc_servers;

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
        self.watch.ended.push(Ends {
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
