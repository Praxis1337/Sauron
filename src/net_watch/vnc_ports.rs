//! Where the VNC server on this machine really listens.
//!
//! VNC is expected on ports 5900-5999, but whoever starts the server can pick
//! any port. So the port is also learned from the running server, in three
//! ways that make up for one another failing:
//!
//! 1. its command line (`-rfbport 6001`, or a display such as `:105`), which
//!    every account can read unless /proc hides other users' processes;
//! 2. the "Listening for VNC connections on TCP port ..." lines x11vnc writes
//!    to its log when it starts;
//! 3. its open sockets, matched against the listening sockets of
//!    /proc/net/tcp. Those can be read only for our own processes.
//!
//! When a server runs and none of that names a port (set in a settings file,
//! no log, started by root), every port its account listens on is watched as
//! [`POSSIBLE`]. With no server in sight the usual ports are all there is.
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{BufRead, Read, Seek, SeekFrom},
    net::IpAddr,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

/// What a connection is called when its port is only a guess.
pub const POSSIBLE: &str = "Possible VNC";

/// The ports VNC uses when nothing says otherwise.
const USUAL: std::ops::RangeInclusive<u16> = 5900..=5999;
/// How often the running servers are looked up.
const EVERY: Duration = Duration::from_secs(2);
/// How often every process is read again, not just new ones and the servers
/// already found: a running process can start a different program.
const FULL: Duration = Duration::from_secs(10);
/// How long a server gets to open its port before its port is guessed at.
const GRACE: Duration = Duration::from_secs(4);
/// How much of the log's end is read for the server's start-up lines.
const HISTORY: u64 = 16 * 1024 * 1024;

/// Programs that serve this machine's screen over VNC, as
/// [`crate::procs::identify`] names them.
const SERVERS: &[&str] = &[
    "x11vnc",
    "Xvnc",
    "Xtigervnc",
    "Xtightvnc",
    "Xvnc-core",
    "x0vncserver",
    "x0tigervncserver",
    "vncserver-x11-core",
    "vncserver-x11-c",
    "wayvnc",
    "kmsvnc",
    "framebuffer-vncserver",
    "framebuffer-vnc",
    "vino-server",
    "krfb",
];

/// A listening socket of /proc/net/tcp{,6}. The owner and inode are missing
/// from tables that stop at the state column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Listener {
    pub ip: IpAddr,
    pub port: u16,
    pub uid: Option<u32>,
    pub inode: Option<u64>,
}

/// The ports VNC connections arrive on, besides the usual ones.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Ports {
    /// Named by the server itself.
    pub found: BTreeSet<u16>,
    /// Listened on by the account of a server whose port nothing names.
    pub possible: BTreeSet<u16>,
}

/// A running VNC server.
#[derive(Debug)]
struct Server {
    pid: u32,
    uid: u32,
    /// Ports on its command line.
    named: BTreeSet<u16>,
    /// Inodes of its open sockets; `None` when they can't be read.
    sockets: Option<BTreeSet<u64>>,
}

#[derive(Default)]
pub(super) struct Finder {
    /// Whether each process seen so far is a VNC server.
    known: HashMap<u32, bool>,
    servers: Vec<Server>,
    /// When each running server was first seen.
    since: HashMap<u32, Instant>,
    /// Every account's processes could be listed at the last look. Until
    /// then a missing server proves nothing.
    sighted: bool,
    next: Option<Instant>,
    next_full: Option<Instant>,
    /// Ports the server's log says it listens on.
    logged: BTreeSet<u16>,
    /// The log as it stood has been read (see [`Finder::log_history`]), up
    /// to this many bytes.
    pub(super) history_read: bool,
    pub(super) history_end: u64,
    /// Ports of a command line that were seen listening. They stay the
    /// server's while it runs, even if it stops taking new viewers.
    proven: BTreeSet<u16>,
}

impl Finder {
    /// Looks the running servers up again, at most every [`EVERY`]. An
    /// unreadable /proc leaves no server, and so the other ways.
    pub(super) fn refresh(&mut self, root: &Path, now: Instant) {
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + EVERY);
        let full = self.next_full.is_none_or(|at| now >= at);
        self.servers.clear();
        let Ok(pids) = crate::procs::pids(root) else {
            self.known.clear();
            self.since.clear();
            self.sighted = false;
            self.next_full = None;
            return;
        };
        if full {
            self.next_full = Some(now + FULL);
            let mounts = fs::read_to_string(root.join("self/mountinfo")).unwrap_or_default();
            self.sighted = !crate::procs::hides_pids(&mounts);
        }
        let alive: HashSet<u32> = pids.iter().copied().collect();
        self.known.retain(|pid, _| alive.contains(pid));
        for pid in pids {
            if full || self.known.get(&pid).copied().unwrap_or(true) {
                let server = server_at(root, pid);
                self.known.insert(pid, server.is_some());
                self.servers.extend(server);
            }
        }
        let servers = &self.servers;
        self.since
            .retain(|pid, _| servers.iter().any(|s| s.pid == *pid));
        for server in servers {
            self.since.entry(server.pid).or_insert(now);
        }
    }

    /// One line of the server's log.
    pub(super) fn log_line(&mut self, line: &str) {
        if after(line, "x11vnc version:").is_some() {
            // A server starting: what an earlier one listened on is history.
            self.logged.clear();
        } else if let Some(port) = logged_port(line) {
            self.logged.insert(port);
        }
    }

    /// The log is gone or was replaced: what it said went with it.
    pub(super) fn forget_log(&mut self) {
        self.logged.clear();
        self.history_read = false;
        self.history_end = 0;
    }

    /// The log as it stands: the server wrote where it listens when it
    /// started, long before anyone reads the lines it adds.
    pub(super) fn log_history(&mut self, file: &mut fs::File) {
        self.history_read = true;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.history_end = len;
        if file
            .seek(SeekFrom::Start(len.saturating_sub(HISTORY)))
            .is_err()
        {
            return;
        }
        let mut lines = std::io::BufReader::new(file.by_ref().take(HISTORY));
        let mut line = Vec::new();
        loop {
            line.clear();
            match lines.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => self.log_line(&String::from_utf8_lossy(&line)),
            }
        }
    }

    /// The ports to watch, given what this machine listens on right now.
    pub(super) fn ports(&mut self, listeners: &[Listener], now: Instant) -> Ports {
        let listening = |port: u16| listeners.iter().any(|l| l.port == port);
        // A port on a command line counts once something listened there:
        // anyone can start a program called x11vnc with any number after it.
        let named: BTreeSet<u16> = self
            .servers
            .iter()
            .flat_map(|s| &s.named)
            .copied()
            .collect();
        self.proven.retain(|port| named.contains(port));
        self.proven
            .extend(named.iter().filter(|port| listening(**port)));
        let mut found = self.proven.clone();
        for server in &self.servers {
            if let Some(sockets) = &server.sockets {
                found.extend(
                    listeners
                        .iter()
                        .filter(|l| l.inode.is_some_and(|i| i != 0 && sockets.contains(&i)))
                        .map(|l| l.port),
                );
            }
        }
        // The log outlives the server that wrote it: its word counts only
        // while a server runs (or can't be looked for) and something listens
        // there.
        if !self.sighted || !self.servers.is_empty() {
            found.extend(self.logged.iter().filter(|port| listening(**port)));
        }
        let mut possible = BTreeSet::new();
        for server in &self.servers {
            // One whose sockets were read and aren't listening takes no
            // connections at all; one just started hasn't opened its port.
            if server.sockets.is_some()
                || server.named.iter().any(|port| found.contains(port))
                || self
                    .since
                    .get(&server.pid)
                    .is_none_or(|at| now.saturating_duration_since(*at) < GRACE)
            {
                continue;
            }
            let own = || listeners.iter().filter(|l| l.uid == Some(server.uid));
            // On a usual port, or one found above, there is nothing to guess.
            if own().any(|l| USUAL.contains(&l.port) || found.contains(&l.port)) {
                continue;
            }
            // Listeners on this machine alone (printing, name lookups)
            // aren't how a viewer comes in.
            possible.extend(own().filter(|l| !l.ip.is_loopback()).map(|l| l.port));
        }
        Ports { found, possible }
    }
}

/// The VNC server the process `pid` is, if it is one. Processes can exit
/// between listing and reading; those are skipped quietly.
fn server_at(root: &Path, pid: u32) -> Option<Server> {
    let dir = root.join(pid.to_string());
    let cmdline = fs::read(dir.join("cmdline")).unwrap_or_default();
    let comm = fs::read_to_string(dir.join("comm")).unwrap_or_default();
    let (program, _) = crate::procs::identify(&cmdline, &comm)?;
    if !SERVERS.contains(&program.as_str()) {
        return None;
    }
    let uid = fs::metadata(&dir).ok()?.uid();
    let sockets = fs::read_dir(dir.join("fd")).ok().map(|fds| {
        fds.flatten()
            .filter_map(|fd| socket_inode(&fs::read_link(fd.path()).ok()?))
            .collect()
    });
    Some(Server {
        pid,
        uid,
        named: named_ports(&program, &cmdline),
        sockets,
    })
}

/// The inode in an open socket's link, `socket:[12345]`.
fn socket_inode(target: &Path) -> Option<u64> {
    target
        .to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// The ports a VNC server's command line names: `-rfbport 6001`,
/// `-rfbport=6001` or `rfbport=6001` (also `-rfbportv6`); failing those the
/// display of an Xvnc (`:105` is port 6005) or of an x11vnc started with
/// `-N`; `-p`/`--port` of the framebuffer servers; and wayvnc's
/// `address port` at the end. x11vnc's `-autoport` is only where its search
/// starts, so it names nothing.
pub(super) fn named_ports(program: &str, cmdline: &[u8]) -> BTreeSet<u16> {
    let takes_display = matches!(program, "Xvnc" | "Xtigervnc" | "Xtightvnc" | "Xvnc-core");
    let short = matches!(
        program,
        "kmsvnc" | "framebuffer-vncserver" | "framebuffer-vnc"
    );
    let port = |text: &str| text.parse::<u16>().ok().filter(|port| *port != 0);
    let by_display = |number: &str| number.parse::<u16>().ok()?.checked_add(5900);
    let args: Vec<&str> = cmdline
        .split(|&b| b == 0)
        .filter(|a| !a.is_empty())
        .skip(1)
        .map(|a| std::str::from_utf8(a).unwrap_or(""))
        .collect();
    let mut ports = BTreeSet::new();
    // The port the display number stands for, unless one is given outright.
    let mut display = None;
    // x11vnc: the X display it shows, and whether -N ties its port to it.
    let (mut shown, mut tied) = (None, false);
    for (at, arg) in args.iter().copied().enumerate() {
        let next = args.get(at + 1).copied();
        if takes_display {
            if let Some(number) = arg.strip_prefix(':') {
                display = by_display(number).or(display);
                continue;
            }
        }
        if short {
            // -p6001, as one word.
            if let Some(port) = arg.strip_prefix("-p").and_then(port) {
                ports.insert(port);
                continue;
            }
        }
        let (key, value) = match arg.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (arg, None),
        };
        // A bare name takes the next word.
        let value = value.or(next.filter(|_| key.starts_with('-')));
        if program == "x11vnc" {
            match key.trim_start_matches('-') {
                "N" => tied = true,
                "display" => {
                    // host:105.0
                    shown = value
                        .and_then(|d| d.rsplit_once(':'))
                        .map(|(_, number)| number.split('.').next().unwrap_or(number))
                        .and_then(by_display);
                }
                _ => (),
            }
        }
        let name = key.trim_start_matches('-').to_ascii_lowercase();
        let wanted = matches!(name.as_str(), "rfbport" | "rfbportv6")
            || (short && key.starts_with('-') && matches!(name.as_str(), "p" | "port"));
        if let Some(port) = value.filter(|_| wanted).and_then(port) {
            ports.insert(port);
        }
    }
    if ports.is_empty() {
        ports.extend(display);
        ports.extend(shown.filter(|_| tied));
    }
    if program == "wayvnc" {
        // wayvnc [options] [address [port]], options before or after: an
        // address followed by a number, or the last two words.
        let address = |word: &str| {
            let bare = word.trim_start_matches('[').trim_end_matches(']');
            word == "localhost" || bare.parse::<IpAddr>().is_ok()
        };
        let pair = args.windows(2).find(|pair| address(pair[0]));
        let last = args.len().checked_sub(2).map(|at| &args[at..]);
        let named = pair
            .or(last.filter(|pair| !pair[0].starts_with('-')))
            .and_then(|pair| port(pair[1]));
        ports.extend(named);
    }
    ports
}

/// What follows `key` on a log line, right after the server's time stamp
/// (`17/12/2026 09:00:02 `). Text a viewer got into the log sits further in,
/// after the server's own words, or on a line with no stamp.
fn after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let stamp = line.as_bytes().get(..20)?;
    let stamped = stamp.iter().enumerate().all(|(at, byte)| match at {
        2 | 5 => *byte == b'/',
        10 | 19 => *byte == b' ',
        13 | 16 => *byte == b':',
        _ => byte.is_ascii_digit(),
    });
    // Twenty bytes of digits and punctuation: the cut is between characters.
    stamped.then(|| line[20..].strip_prefix(key)).flatten()
}

/// The port a line of x11vnc's log says the server listens on.
fn logged_port(line: &str) -> Option<u16> {
    const KEYS: &[&str] = &[
        "Listening for VNC connections on TCP port ",
        "Listening for VNC connections on TCP6 port ",
        "Autoprobing selected TCP port ",
        "Autoprobing selected TCP6 port ",
        "Listening only on IPv6 port ",
        "Listening also on IPv6 port ",
    ];
    let rest = KEYS.iter().find_map(|key| after(line, key)).or_else(|| {
        // Moved while running (`x11vnc -R rfbport:6200`): "6001 -> 6200."
        let (_, to) = after(line, "reset_rfbport: setting rfbport ")?.split_once("-> ")?;
        Some(to)
    })?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok().filter(|port| *port != 0)
}
