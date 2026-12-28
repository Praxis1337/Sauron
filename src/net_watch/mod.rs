mod ask;
mod ended;
mod github;
#[cfg(test)]
mod tests;
mod vnc_ports;

pub use github::is_github_git_ip;
pub use vnc_ports::POSSIBLE as POSSIBLE_VNC;

use crate::config::Config;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{Read, Seek, SeekFrom},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};

const PAIRING_WINDOW: Duration = Duration::from_secs(1);
const MAX_LOG_CHUNK: u64 = 65_536;
const MAX_PARTIAL_LEN: usize = 65_536;
/// How long a connection Sauron made itself, to ask a port what it is, may
/// still show in the tables (the kernel keeps a closed one for a minute).
const ASKING_SHOWS: Duration = Duration::from_secs(120);
/// How long a reported connection that left the tables is remembered: the
/// kernel can announce its end well after, once the server lets go of it.
const END_FOLLOWS: Duration = Duration::from_secs(3600);
/// How long after Sauron asked a port the server's own log lines about
/// that visit are taken for it.
const OWN_LINES: Duration = Duration::from_secs(10);
/// The most such connections remembered.
const MOST_GONE: usize = 2048;

/// How long after the last poll the kernel's notices are still news: after
/// a pause in the watching, what ended meanwhile is nobody's business.
const NOTICES_KEEP: Duration = Duration::from_secs(5);

/// A listening port to ask what it is (see [`Watch::take_ask`]).
pub struct Ask {
    listener: vnc_ports::Listener,
    at: SocketAddr,
    /// Where else to try: a socket on every IPv6 address serves IPv4 too,
    /// and IPv6 may be switched off on this machine.
    or_at: Option<SocketAddr>,
}

/// A connection Sauron made itself, to ask a port what it is.
struct Asking {
    ends: Ends,
    at: Instant,
    /// How many of the server's log lines about it are still to come: it
    /// came, and it left.
    lines: u8,
}

impl Ask {
    /// Connects, reads the greeting and hangs up: up to two thirds of a
    /// second, so not while the watch is locked.
    pub fn run(self) -> Answered {
        Answered {
            asked: ask::ask(self.at, self.or_at),
            ask: self,
        }
    }
}

/// What a port said, for [`Watch::answered`].
pub struct Answered {
    ask: Ask,
    asked: ask::Asked,
}

/// Both ends of a connection: this machine's, then the other. `remote` is 0
/// when the kernel had already forgotten it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Ends {
    local_ip: IpAddr,
    local: u16,
    ip: IpAddr,
    remote: u16,
}

impl Ends {
    /// The same connection, as its other end sees it.
    fn reversed(self) -> Self {
        Self {
            local_ip: self.ip,
            local: self.remote,
            ip: self.local_ip,
            remote: self.local,
        }
    }

    /// Whether they differ at most by the other end's port.
    fn same_but_remote_port(&self, other: &Self) -> bool {
        (self.local_ip, self.local, self.ip) == (other.local_ip, other.local, other.ip)
    }
}

/// Whether `protocol` is a name viewers of this machine's screen are
/// reported under: a VNC server's, or what may be one.
fn is_vnc_name(protocol: &str) -> bool {
    matches!(protocol, "VNC" | POSSIBLE_VNC)
}

/// Who runs the server a viewer connected to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    /// `root`, `you`, or the account's name.
    pub account: String,
    /// The server program, when it could be told.
    pub program: Option<String>,
}

impl Owner {
    /// "x11vnc, run by root", or "run by root" with no program known.
    pub fn text(&self) -> String {
        match &self.program {
            Some(program) => format!("{program}, run by {}", self.account),
            None => format!("run by {}", self.account),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub protocol: &'static str,
    pub ip: IpAddr,
    pub remote: u16,
    pub local_ip: IpAddr,
    pub local: u16,
    /// True when this machine opened the connection (reverse VNC, outbound SSH, remote-support tools).
    pub outbound: bool,
    /// Kernel TCP socket state (`"ESTAB"`, `"SYN-SENT"`, `"TIME-WAIT"`, etc.), `"LOG"` for x11vnc log
    /// events, or `"ENDED"` for a connection that came and went between two looks at the tables.
    pub state: &'static str,
    /// Who runs the VNC server on this machine's end, when that is known.
    /// It says more about the connection and isn't part of which one it is.
    pub owner: Option<Box<Owner>>,
}

impl Peer {
    fn identity(&self) -> (&'static str, IpAddr, u16, IpAddr, u16, bool) {
        (
            self.protocol,
            self.ip,
            self.remote,
            self.local_ip,
            self.local,
            self.outbound,
        )
    }

    fn ends(&self) -> Ends {
        Ends {
            local_ip: self.local_ip,
            local: self.local,
            ip: self.ip,
            remote: self.remote,
        }
    }

    /// Known from a line of the x11vnc log alone, with no connection seen.
    pub fn from_log(&self) -> bool {
        self.state == "LOG"
    }

    pub fn direction(&self) -> &'static str {
        if self.outbound {
            "OUTBOUND"
        } else {
            "INBOUND"
        }
    }

    pub fn transport(&self) -> &'static str {
        if self.from_log() {
            "x11vnc"
        } else {
            "TCP"
        }
    }

    pub fn detail(&self) -> String {
        let server = self
            .owner
            .as_ref()
            .map(|owner| format!(" · server: {}", owner.text()))
            .unwrap_or_default();
        self.plain_detail() + &server
    }

    fn plain_detail(&self) -> String {
        if self.from_log() {
            format!(
                "{} {} ({}) · remote={} state={}",
                self.protocol,
                self.direction(),
                self.transport(),
                self.ip,
                self.state
            )
        } else {
            let local = std::net::SocketAddr::new(self.local_ip, self.local);
            let remote = std::net::SocketAddr::new(self.ip, self.remote);
            format!(
                "{} {} ({}) · local={local} remote={remote} state={}",
                self.protocol,
                self.direction(),
                self.transport(),
                self.state
            )
        }
    }

    pub fn closed_detail(&self) -> String {
        if self.from_log() {
            format!(
                "CLOSED {} {} ({}) · remote={}",
                self.protocol,
                self.direction(),
                self.transport(),
                self.ip
            )
        } else {
            let local = std::net::SocketAddr::new(self.local_ip, self.local);
            let remote = std::net::SocketAddr::new(self.ip, self.remote);
            format!(
                "CLOSED {} {} ({}) · local={local} remote={remote}",
                self.protocol,
                self.direction(),
                self.transport()
            )
        }
    }
}

impl PartialEq for Peer {
    fn eq(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

impl Eq for Peer {}

impl PartialOrd for Peer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Peer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.identity().cmp(&other.identity())
    }
}

/// Decode Linux `/proc/net/tcp{,6}` hex socket state into a human-readable name.
pub fn tcp_state_name(hex: &str) -> &'static str {
    match hex {
        "01" => "ESTAB",
        "02" => "SYN-SENT",
        "03" => "SYN-RECV",
        "04" => "FIN-WAIT-1",
        "05" => "FIN-WAIT-2",
        "06" => "TIME-WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE-WAIT",
        "09" => "LAST-ACK",
        "0A" => "LISTEN",
        "0B" => "CLOSING",
        _ => "UNKNOWN",
    }
}

/// The 42 network's own telemetry: routine connections from it to port 1337
/// (CRC) aren't reported; anyone else's are.
pub const CRC_TELEMETRY: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 23, 1, 31));

/// Remote-access ports, watched in both directions: a connection counts
/// whether this computer's end or the other end uses the port.
fn service(c: &Config, port: u16) -> Option<&'static str> {
    Some(match port {
        22 if c.watch_ssh => "SSH",
        5900..=5909 if c.watch_vnc => "VNC",
        4242 if c.watch_tools => "42-ftpkg",
        1337 if c.watch_tools => "42-CRC",
        7070 | 6568 if c.watch_tools => "AnyDesk",
        21115..=21119 if c.watch_tools => "RustDesk",
        _ => return None,
    })
}

/// Ports [`service`] and [`inbound`] name whatever is being watched: never
/// guessed to be a VNC server's.
fn other_service(port: u16) -> bool {
    matches!(port, 22 | 4242 | 1337 | 7070 | 6568 | 21115..=21119 | 4000)
}

/// Lines of the x11vnc log worth an alert: viewers connecting or leaving,
/// and wrong passwords.
pub fn vnc_event(line: &str) -> bool {
    line.contains("Got connection from client")
        || line.contains("authentication failed")
        || line
            .find("Client ")
            .is_some_and(|at| line[at..].contains("gone"))
}

/// Inbound services are matched on this machine's port.
fn inbound(c: &Config, local: u16) -> Option<&'static str> {
    if let Some(name) = service(c, local) {
        return Some(name);
    }
    Some(match local {
        5910..=5999 if c.watch_vnc => "VNC",
        4000 if c.watch_tools => "NoMachine",
        _ if c.custom_ports.contains_key(&local) => "Custom TCP",
        _ => return None,
    })
}

/// Tools that push the screen out from this machine are matched on the remote port.
fn outbound(c: &Config, remote: u16) -> Option<&'static str> {
    if let Some(name) = service(c, remote) {
        return Some(name);
    }
    Some(match remote {
        5500 if c.watch_vnc => "Reverse VNC",
        5938 if c.watch_tools => "TeamViewer",
        _ => return None,
    })
}

/// A listening row of /proc/net/tcp{,6}, with its owner and inode when the
/// table has those columns.
fn listener(line: &str) -> Option<vnc_ports::Listener> {
    let mut f = line.split_whitespace().skip(1);
    let (ip, port) = f.next().and_then(endpoint)?;
    f.next()?;
    if f.next()? != "0A" {
        return None;
    }
    // st tx:rx tr:when retrnsmt uid timeout inode
    let uid = f.nth(3).and_then(|uid| uid.parse().ok());
    let inode = f.nth(1).and_then(|inode| inode.parse().ok());
    Some(vnc_ports::Listener {
        ip,
        port,
        uid,
        inode,
    })
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
    }
}

fn unspecified_for(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    }
}

fn endpoint(s: &str) -> Option<(IpAddr, u16)> {
    let (ip, port) = s.split_once(':')?;
    if !(ip.len() == 8 || ip.len() == 32) || !ip.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if port.is_empty() || port.len() > 4 || !port.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut words = Vec::with_capacity(ip.len() / 2);
    for chunk in ip.as_bytes().as_chunks::<8>().0 {
        let hex = std::str::from_utf8(chunk).ok()?;
        let val = u32::from_str_radix(hex, 16).ok()?;
        words.extend_from_slice(&val.to_ne_bytes());
    }
    let addr = match words.len() {
        4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(words).ok()?)),
        16 => normalize_ip(IpAddr::V6(Ipv6Addr::from(
            <[u8; 16]>::try_from(words).ok()?,
        ))),
        _ => return None,
    };
    let port_num = u16::from_str_radix(port, 16).ok()?;
    Some((addr, port_num))
}

/// The address a port is asked at: itself, or this machine when it listens
/// on every address.
fn asked_at(listener: &vnc_ports::Listener) -> SocketAddr {
    let ip = match listener.ip {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, listener.port)
}

/// The inodes of Sauron's own sockets.
fn own_sockets(proc: &Path) -> BTreeSet<u64> {
    fs::read_dir(proc.join("self/fd"))
        .map(|fds| {
            fds.flatten()
                .filter_map(|fd| vnc_ports::socket_inode(&fs::read_link(fd.path()).ok()?))
                .collect()
        })
        .unwrap_or_default()
}

/// Who runs what listens on `local`: the socket bound to the very address
/// the viewer reached, else the one bound to every address.
fn server_owner(
    listeners: &[vnc_ports::Listener],
    finder: &vnc_ports::Finder,
    names: &mut crate::foreign::Names,
    own_uid: u32,
    (local_ip, local): (IpAddr, u16),
) -> Option<Box<Owner>> {
    let on_port = || listeners.iter().filter(|l| l.port == local);
    // Bound to the very address; else to every address of the same kind;
    // else, for IPv4, to every IPv6 address, which usually serves it too.
    let every = |v6: bool| on_port().find(move |l| l.ip.is_unspecified() && l.ip.is_ipv6() == v6);
    let listener = on_port()
        .find(|l| l.ip == local_ip)
        .or_else(|| every(local_ip.is_ipv6()))
        .or_else(|| every(true).filter(|_| local_ip.is_ipv4()))?;
    let uid = listener.uid?;
    let account = match uid {
        0 => "root".to_owned(),
        uid if uid == own_uid => "you".to_owned(),
        uid => names.get(uid),
    };
    // A renamed copy is called whatever its owner likes: plain letters only,
    // and not much of them.
    let program = finder.program(listener).map(|program| {
        program
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "-_.+".contains(*c))
            .take(32)
            .collect::<String>()
    });
    Some(Box::new(Owner {
        account,
        program: program.filter(|program| !program.is_empty()),
    }))
}

fn parse_log_ip(line: &str) -> Option<IpAddr> {
    let (_, rest) = line.split_once("Got connection from client ")?;
    let token = rest.split_whitespace().next()?;
    let stripped = token
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(token);
    stripped.parse::<IpAddr>().ok().map(normalize_ip)
}

/// The viewer a line of the x11vnc log is about: one connecting
/// ("Got connection from client 10.0.0.9") or gone ("Client 10.0.0.9 gone").
fn log_viewer(line: &str) -> Option<IpAddr> {
    parse_log_ip(line).or_else(|| {
        let (_, rest) = line.split_once("Client ")?;
        let (ip, _) = rest.trim_end().rsplit_once(" gone")?;
        ip.trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .ok()
            .map(normalize_ip)
    })
}

fn prune_expired(map: &mut BTreeMap<IpAddr, VecDeque<Instant>>, now: Instant) {
    for queue in map.values_mut() {
        while let Some(&ts) = queue.front() {
            if now.saturating_duration_since(ts) > PAIRING_WINDOW {
                queue.pop_front();
            } else {
                break;
            }
        }
    }
    map.retain(|_, queue| !queue.is_empty());
}

fn pop_valid(map: &mut BTreeMap<IpAddr, VecDeque<Instant>>, ip: IpAddr, now: Instant) -> bool {
    let Some(queue) = map.get_mut(&ip) else {
        return false;
    };
    while let Some(&ts) = queue.front() {
        queue.pop_front();
        if now.saturating_duration_since(ts) <= PAIRING_WINDOW {
            if queue.is_empty() {
                map.remove(&ip);
            }
            return true;
        }
    }
    map.remove(&ip);
    false
}

#[derive(Default)]
pub struct Watch {
    seen: BTreeSet<Peer>,
    tables: [BTreeSet<Peer>; 2],
    ignored_seen: BTreeMap<Peer, String>,
    ignored_tables: [BTreeMap<Peer, String>; 2],
    pub unavailable: [bool; 2],
    unpaired_sockets: BTreeMap<IpAddr, VecDeque<Instant>>,
    unpaired_logs: BTreeMap<IpAddr, VecDeque<Instant>>,
    log: Option<(u64, u64, u64)>,
    started: bool,
    partial: String,
    /// Connections seen before and gone since the last poll.
    pub closed: Vec<Peer>,
    /// Newly seen ignored connections (`(peer, reason)`), logged silently with no alerts.
    pub ignored: Vec<(Peer, String)>,
    /// Ignored connections that closed since the last poll, logged silently.
    pub ignored_closed: Vec<(Peer, String)>,
    /// New x11vnc log lines about viewers and passwords since the last poll.
    pub vnc_events: Vec<String>,
    /// Finds the port of a VNC server that isn't on the usual ones.
    vnc: vnc_ports::Finder,
    /// The kernel's word on connections ending; the outer `None` until it
    /// was asked for, the inner one where the kernel doesn't give it.
    notices: Option<Option<ended::Notices>>,
    /// Connections that ended since the last poll.
    ended: Vec<Ends>,
    /// Reported connections that left the tables, and when: their end may
    /// be announced later, and is no news.
    gone: BTreeMap<Ends, Instant>,
    /// Asks a listening port what it is, there and then: the tests'. The
    /// app asks outside the poll (see [`Watch::take_ask`]).
    asker: Option<ask::Asker>,
    /// The port to ask next, when the settings want ports asked.
    to_ask: Option<Ask>,
    /// When the real tables were last polled.
    polled: Option<Instant>,
    /// The connections that asking made, which are nobody's viewer.
    asking: Vec<Asking>,
    /// Connections the tables still show whose end the kernel has already
    /// announced: nothing more will be heard of them.
    announced: BTreeSet<Ends>,
    /// Account names, for who runs a server.
    names: crate::foreign::Names,
}

impl Watch {
    /// A setting read from `c` here or below belongs in
    /// [`Config::net_watch_key`] too, or changing it does nothing until
    /// something else restarts the watcher.
    pub fn poll(&mut self, c: &Config) -> Vec<Peer> {
        let now = Instant::now();
        let recent = self
            .polled
            .is_some_and(|at| now.saturating_duration_since(at) < NOTICES_KEEP);
        self.polled = Some(now);
        if let Some(notices) = self.notices.get_or_insert_with(ended::Notices::open) {
            notices.take(&mut self.ended);
        }
        if !recent {
            self.ended.clear();
        }
        self.poll_inner(
            c,
            Path::new("/proc/net/tcp"),
            Path::new("/proc/net/tcp6"),
            &c.vnc_log,
            Some(Path::new("/proc")),
            now,
        )
    }

    /// The listening port the last poll found worth asking, if the settings
    /// want ports asked. Run it with the watch unlocked, then hand the
    /// answer to [`Watch::answered`].
    pub fn take_ask(&mut self) -> Option<Ask> {
        self.to_ask.take()
    }

    /// What an [`Ask`] came back with: a port that greeted as VNC is watched
    /// from the next poll on.
    pub fn answered(&mut self, answered: Answered) {
        self.record(answered, Instant::now());
    }

    /// Whether the port turned out to be VNC.
    fn record(&mut self, answered: Answered, now: Instant) -> bool {
        let Answered { ask, asked } = answered;
        let is_vnc = asked.answer == ask::Answer::Vnc;
        self.vnc.answered(
            &ask.listener,
            match asked.answer {
                ask::Answer::Vnc => Some(true),
                ask::Answer::Other => Some(false),
                ask::Answer::Silent => None,
            },
        );
        if let Some(from) = asked.from {
            let to = asked.to.unwrap_or(ask.at);
            let ends = Ends {
                local_ip: normalize_ip(from.ip()),
                local: from.port(),
                ip: normalize_ip(to.ip()),
                remote: to.port(),
            };
            self.asking.push(Asking {
                ends,
                at: now,
                lines: 2,
            });
        }
        is_vnc
    }

    pub fn poll_paths(
        &mut self,
        c: &Config,
        tcp: &Path,
        tcp6: &Path,
        log: &Path,
        now: Instant,
    ) -> Vec<Peer> {
        self.poll_inner(c, tcp, tcp6, log, None, now)
    }

    fn poll_inner(
        &mut self,
        c: &Config,
        tcp: &Path,
        tcp6: &Path,
        log: &Path,
        // The process list VNC servers are looked up in; `None` skips that.
        proc: Option<&Path>,
        now: Instant,
    ) -> Vec<Peer> {
        // Never block on a pipe or device given as the log: a plain file only,
        // not reached through a link, written by us or by root. Anyone else's
        // file could feed made-up viewer lines.
        let own_uid = unsafe { libc::getuid() };
        let mut opened = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(log)
            .and_then(|file| {
                let meta = file.metadata()?;
                if meta.is_file() && (meta.uid() == own_uid || meta.uid() == 0) {
                    Ok(file)
                } else {
                    Err(std::io::Error::other("not a regular file we own"))
                }
            });

        let texts = [tcp, tcp6].map(|path| fs::read_to_string(path).ok());
        // A VNC server moved off its usual ports is still found: by its
        // command line, its log, its sockets, or failing all three its account.
        let listeners: Vec<vnc_ports::Listener> = if c.watch_vnc {
            texts
                .iter()
                .flatten()
                .flat_map(|data| data.lines().skip(1).filter_map(listener))
                .collect()
        } else {
            Vec::new()
        };
        let mut vnc = if c.watch_vnc {
            if let Some(proc) = proc {
                self.vnc.refresh(proc, now);
            }
            match &mut opened {
                Ok(file) => {
                    // Another file under the same name, or the same one cut
                    // short: what the old one said went with it.
                    let replaced = file.metadata().is_ok_and(|meta| {
                        self.log.is_some_and(|(dev, ino, pos)| {
                            dev != meta.dev() || ino != meta.ino() || pos > meta.len()
                        })
                    });
                    if replaced {
                        self.vnc.forget_log();
                    }
                    if !self.vnc.history_read {
                        self.vnc.log_history(file);
                    }
                }
                // The log is gone, and its word with it.
                Err(_) => self.vnc.forget_log(),
            }
            self.vnc.ports(&listeners, now)
        } else {
            // Watched again later, everything is learned afresh.
            self.vnc = Default::default();
            vnc_ports::Ports::default()
        };
        // A listening port nothing explains is asked what it is, one a poll
        // and each only once.
        self.asking
            .retain(|asking| now.saturating_duration_since(asking.at) < ASKING_SHOWS);
        self.to_ask = None;
        if c.watch_vnc && (self.asker.is_some() || c.vnc_ask_ports) {
            let named = |port: u16| other_service(port) || c.custom_ports.contains_key(&port);
            let own = || own_sockets(proc.unwrap_or(Path::new("/proc")));
            if let Some(listener) = self.vnc.next_to_ask(&listeners, &vnc, named, own, now) {
                let at = asked_at(&listener);
                let every_v6 = listener.ip == IpAddr::V6(Ipv6Addr::UNSPECIFIED);
                let ask = Ask {
                    at,
                    or_at: every_v6
                        .then(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), at.port())),
                    listener,
                };
                match self.asker {
                    Some(asker) => {
                        let asked = asker(ask.at);
                        if self.record(Answered { ask, asked }, now) {
                            vnc = self.vnc.ports(&listeners, now);
                        }
                    }
                    None => self.to_ask = Some(ask),
                }
            }
        }
        // Sauron's own asking is nobody's viewer, from either end.
        let asking: BTreeSet<Ends> = self
            .asking
            .iter()
            .map(|asking| asking.ends)
            .flat_map(|ends| [ends, ends.reversed()])
            .collect();
        // A connection keeps the name it was first reported under while it
        // lasts: what is known about the server's port changes, and a new
        // name would read as one connection closing and another opening.
        let held: BTreeMap<Ends, &'static str> = self
            .seen
            .iter()
            .chain(self.ignored_seen.keys())
            .filter(|p| c.watch_vnc && !p.outbound && is_vnc_name(p.protocol))
            .map(|p| (p.ends(), p.protocol))
            .collect();

        // What a connection is, by its ends, and whether this machine made it.
        let classify = |ends: Ends| -> Option<(&'static str, bool)> {
            if asking.contains(&ends) {
                return None;
            }
            let Ends {
                local, ip, remote, ..
            } = ends;
            Some(match (inbound(c, local), outbound(c, remote)) {
                (Some(name), _) => (name, false),
                (None, _) if held.contains_key(&ends) => (held[&ends], false),
                (None, _) if vnc.found.contains(&local) => ("VNC", false),
                (None, Some(name)) => (name, true),
                // A guess: not for this machine's own traffic, nor
                // for a port that has a name with its watching off.
                (None, None)
                    if vnc.possible.contains(&local)
                        && !ip.is_loopback()
                        && !other_service(local) =>
                {
                    (POSSIBLE_VNC, false)
                }
                (None, None) => return None,
            })
        };
        // Why a connection is left alone, if it is.
        let ignore_reason = |protocol: &str, ip: IpAddr, outbound: bool| -> Option<String> {
            if c.allow_crc_telemetry && protocol == "42-CRC" && ip == CRC_TELEMETRY {
                Some("42-CRC telemetry".to_string())
            } else if c.allow_github_ssh
                && protocol == "SSH"
                && outbound
                // Only GitHub's published ranges: a DNS answer is
                // not proof, since whoever controls the resolver
                // could make any address look like GitHub.
                && is_github_git_ip(ip)
            {
                Some("GitHub SSH".to_string())
            } else {
                c.ignored_label(ip)
            }
        };
        let finder = &self.vnc;
        let names = &mut self.names;
        // Who runs the server a viewer reached.
        let mut owner = |protocol: &str, outbound: bool, at: (IpAddr, u16)| -> Option<Box<Owner>> {
            (!outbound && is_vnc_name(protocol))
                .then(|| server_owner(&listeners, finder, names, own_uid, at))
                .flatten()
        };

        let mut current_sockets = BTreeSet::new();
        let mut current_ignored = BTreeMap::new();
        for (index, data) in texts.iter().enumerate() {
            let table = &mut self.tables[index];
            let ignored_table = &mut self.ignored_tables[index];
            if let Some(data) = data {
                self.unavailable[index] = false;
                table.clear();
                ignored_table.clear();
                for line in data.lines().skip(1) {
                    let mut f = line.split_whitespace().skip(1);
                    // Every state but listening (0A): a connection that has
                    // just ended (TIME_WAIT) still shows who it was with.
                    let (Some((local_ip, local)), Some((ip, remote)), Some(state_hex)) = (
                        f.next().and_then(endpoint),
                        f.next().and_then(endpoint),
                        f.next(),
                    ) else {
                        continue;
                    };
                    if state_hex == "0A" || ip.is_unspecified() {
                        continue;
                    }
                    let Some((protocol, outbound)) = classify(Ends {
                        local_ip,
                        local,
                        ip,
                        remote,
                    }) else {
                        continue;
                    };
                    let peer = Peer {
                        protocol,
                        ip,
                        remote,
                        local_ip,
                        local,
                        outbound,
                        state: tcp_state_name(state_hex),
                        owner: owner(protocol, outbound, (local_ip, local)),
                    };
                    if let Some(reason) = ignore_reason(protocol, ip, outbound) {
                        ignored_table.insert(peer, reason);
                    } else {
                        table.insert(peer);
                    }
                }
            } else {
                self.unavailable[index] = true;
            }
            current_sockets.extend(table.iter().cloned());
            current_ignored.extend(ignored_table.iter().map(|(p, r)| (p.clone(), r.clone())));
        }

        let mut new_sockets: Vec<Peer> = current_sockets.difference(&self.seen).cloned().collect();
        self.closed = self.seen.difference(&current_sockets).cloned().collect();
        // A connection the kernel says has ended, that no look at the tables
        // ever showed: it came and went in between, and is reported once.
        let mut brief: BTreeMap<Peer, Option<String>> = BTreeMap::new();
        for ends in std::mem::take(&mut self.ended) {
            if ends.remote == 0 {
                // Closed abruptly, the kernel no longer knows the other
                // end's port: any connection between the same addresses on
                // this port may be the one. Sauron's own asking, one that
                // was reported and has left the tables, or one still shown.
                let same = |e: &Ends| e.same_but_remote_port(&ends);
                let shown = |p: &Peer| same(&p.ends());
                if asking.iter().any(same) {
                    continue;
                }
                if let Some(known) = self.gone.keys().find(|e| same(e)).copied() {
                    self.gone.remove(&known);
                    continue;
                }
                if self.seen.iter().any(shown)
                    || current_sockets.iter().any(shown)
                    || self.ignored_seen.keys().any(shown)
                    || current_ignored.keys().any(shown)
                {
                    continue;
                }
            } else if self.gone.remove(&ends).is_some() {
                // One that was reported and has left the tables is no news.
                continue;
            }
            let Some((protocol, outbound)) = classify(ends) else {
                continue;
            };
            let peer = Peer {
                protocol,
                ip: ends.ip,
                remote: ends.remote,
                local_ip: ends.local_ip,
                local: ends.local,
                outbound,
                state: "ENDED",
                owner: owner(protocol, outbound, (ends.local_ip, ends.local)),
            };
            if self.seen.contains(&peer)
                || current_sockets.contains(&peer)
                || self.ignored_seen.contains_key(&peer)
                || current_ignored.contains_key(&peer)
            {
                self.announced.insert(ends);
                continue;
            }
            let reason = ignore_reason(protocol, ends.ip, outbound);
            brief.insert(peer, reason);
        }
        self.ignored = current_ignored
            .iter()
            .filter(|(p, _)| !self.ignored_seen.contains_key(*p))
            .map(|(p, r)| (p.clone(), r.clone()))
            .collect();
        self.ignored_closed = self
            .ignored_seen
            .iter()
            .filter(|(p, _)| !current_ignored.contains_key(*p))
            .map(|(p, r)| (p.clone(), r.clone()))
            .collect();
        for (peer, reason) in brief {
            match reason {
                Some(reason) => self.ignored.push((peer, reason)),
                None => new_sockets.push(peer),
            }
        }
        // Their end, if the kernel announces it later, was seen coming.
        self.gone
            .retain(|_, at| now.saturating_duration_since(*at) < END_FOLLOWS);
        for peer in self
            .closed
            .iter()
            .chain(self.ignored_closed.iter().map(|(p, _)| p))
        {
            let ends = peer.ends();
            // Not one whose end was announced while the tables still
            // showed it: nothing more will be heard of that one.
            if self.announced.contains(&ends) {
                continue;
            }
            if self.gone.len() >= MOST_GONE {
                let oldest = self.gone.iter().min_by_key(|(_, at)| **at).map(|(e, _)| *e);
                if let Some(oldest) = oldest {
                    self.gone.remove(&oldest);
                }
            }
            self.gone.insert(ends, now);
        }
        self.announced.retain(|ends| {
            let shown = |p: &Peer| p.ends() == *ends;
            current_sockets.iter().any(shown) || current_ignored.keys().any(shown)
        });
        self.vnc_events.clear();
        let mut log_ips = Vec::new();

        match opened {
            Ok(mut file) => {
                if let Ok(meta) = file.metadata() {
                    let offset = match self.log {
                        Some((dev, ino, pos))
                            if dev == meta.dev() && ino == meta.ino() && pos <= meta.len() =>
                        {
                            pos
                        }
                        _ if !self.started => meta.len(),
                        _ => {
                            self.partial.clear();
                            0
                        }
                    };
                    if file.seek(SeekFrom::Start(offset)).is_ok() {
                        let mut data = Vec::new();
                        if let Ok(n) = file.take(MAX_LOG_CHUNK).read_to_end(&mut data) {
                            self.log = Some((meta.dev(), meta.ino(), offset + n as u64));
                            let fresh = offset + n as u64 > self.vnc.history_end;
                            self.partial.push_str(&String::from_utf8_lossy(&data));
                            while let Some(end) = self.partial.find('\n') {
                                let line: String = self.partial.drain(..=end).collect();
                                if !c.watch_vnc {
                                    continue;
                                }
                                // Lines the history read has seen are old
                                // news: on their own they'd undo it.
                                if fresh {
                                    self.vnc.log_line(&line);
                                }
                                // What the server wrote about Sauron's own
                                // asking is nobody's viewer.
                                if let Some(own) = log_viewer(&line).and_then(|ip| {
                                    self.asking.iter_mut().find(|asking| {
                                        asking.lines > 0
                                            && asking.ends.local_ip == ip
                                            && now.saturating_duration_since(asking.at) < OWN_LINES
                                    })
                                }) {
                                    own.lines -= 1;
                                    continue;
                                }
                                if vnc_event(&line) {
                                    let text: String = line
                                        .trim_end()
                                        .chars()
                                        .filter(|c| !c.is_control())
                                        .collect();
                                    self.vnc_events.push(text);
                                }
                                if let Some(ip) = parse_log_ip(&line) {
                                    log_ips.push(ip);
                                }
                            }
                            if self.partial.len() > MAX_PARTIAL_LEN {
                                self.partial.clear();
                            }
                        }
                    }
                }
            }
            Err(_) => {
                self.log = None;
                self.partial.clear();
            }
        }

        prune_expired(&mut self.unpaired_sockets, now);
        prune_expired(&mut self.unpaired_logs, now);

        // On a custom port that turned out to be the server's, too.
        let is_vnc = |peer: &Peer| {
            is_vnc_name(peer.protocol) || (!peer.outbound && vnc.found.contains(&peer.local))
        };
        // Ignored ones pair with their log line as well, to count once.
        for (peer, reason) in std::mem::take(&mut self.ignored) {
            if is_vnc(&peer) {
                if pop_valid(&mut self.unpaired_logs, peer.ip, now) {
                    continue;
                }
                self.unpaired_sockets
                    .entry(peer.ip)
                    .or_default()
                    .push_back(now);
            }
            self.ignored.push((peer, reason));
        }

        let mut events = Vec::new();
        for peer in new_sockets {
            if is_vnc(&peer) {
                if pop_valid(&mut self.unpaired_logs, peer.ip, now) {
                    continue;
                }
                self.unpaired_sockets
                    .entry(peer.ip)
                    .or_default()
                    .push_back(now);
            }
            events.push(peer);
        }

        for ip in log_ips {
            if pop_valid(&mut self.unpaired_sockets, ip, now) {
                continue;
            }
            // The port the log itself names, when it names one.
            let local_ip = unspecified_for(ip);
            let local = self.vnc.log_port().unwrap_or(5900);
            let peer = Peer {
                protocol: "VNC",
                ip,
                remote: 0,
                local_ip,
                local,
                outbound: false,
                state: "LOG",
                owner: server_owner(
                    &listeners,
                    &self.vnc,
                    &mut self.names,
                    own_uid,
                    (local_ip, local),
                ),
            };
            // The same rules as for the connections themselves.
            let reason = c.ignored_label(ip);
            self.unpaired_logs.entry(ip).or_default().push_back(now);
            if let Some(reason) = reason {
                self.ignored.push((peer, reason));
                continue;
            }
            events.push(peer);
        }

        self.started = true;
        self.seen = current_sockets;
        self.ignored_seen = current_ignored;
        events
    }
}
