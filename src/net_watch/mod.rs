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
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};

const PAIRING_WINDOW: Duration = Duration::from_secs(1);
const MAX_LOG_CHUNK: u64 = 65_536;
const MAX_PARTIAL_LEN: usize = 65_536;

#[derive(Clone, Debug)]
pub struct Peer {
    pub protocol: &'static str,
    pub ip: IpAddr,
    pub remote: u16,
    pub local_ip: IpAddr,
    pub local: u16,
    /// True when this machine opened the connection (reverse VNC, outbound SSH, remote-support tools).
    pub outbound: bool,
    /// Kernel TCP socket state (`"ESTAB"`, `"SYN-SENT"`, `"TIME-WAIT"`, etc.) or `"LOG"` for x11vnc log events.
    pub state: &'static str,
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

    pub fn direction(&self) -> &'static str {
        if self.outbound {
            "OUTBOUND"
        } else {
            "INBOUND"
        }
    }

    pub fn transport(&self) -> &'static str {
        if self.remote == 0 {
            "x11vnc"
        } else {
            "TCP"
        }
    }

    pub fn detail(&self) -> String {
        if self.remote == 0 {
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
        if self.remote == 0 {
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

fn parse_log_ip(line: &str) -> Option<IpAddr> {
    let (_, rest) = line.split_once("Got connection from client ")?;
    let token = rest.split_whitespace().next()?;
    let stripped = token
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(token);
    stripped.parse::<IpAddr>().ok().map(normalize_ip)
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
}

impl Watch {
    pub fn poll(&mut self, c: &Config) -> Vec<Peer> {
        self.poll_inner(
            c,
            Path::new("/proc/net/tcp"),
            Path::new("/proc/net/tcp6"),
            &c.vnc_log,
            Some(Path::new("/proc")),
            Instant::now(),
        )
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
        let vnc = if c.watch_vnc {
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
            let listeners: Vec<vnc_ports::Listener> = texts
                .iter()
                .flatten()
                .flat_map(|data| data.lines().skip(1).filter_map(listener))
                .collect();
            self.vnc.ports(&listeners, now)
        } else {
            // Watched again later, everything is learned afresh.
            self.vnc = Default::default();
            vnc_ports::Ports::default()
        };
        // A connection keeps the name it was first reported under while it
        // lasts: what is known about the server's port changes, and a new
        // name would read as one connection closing and another opening.
        let held: BTreeMap<(IpAddr, u16, IpAddr, u16), &'static str> = self
            .seen
            .iter()
            .chain(self.ignored_seen.keys())
            .filter(|p| c.watch_vnc && !p.outbound && matches!(p.protocol, "VNC" | POSSIBLE_VNC))
            .map(|p| ((p.ip, p.remote, p.local_ip, p.local), p.protocol))
            .collect();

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
                    let (protocol, outbound) = match (inbound(c, local), outbound(c, remote)) {
                        (Some(name), _) => (name, false),
                        (None, _) if held.contains_key(&(ip, remote, local_ip, local)) => {
                            (held[&(ip, remote, local_ip, local)], false)
                        }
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
                        (None, None) => continue,
                    };
                    let peer = Peer {
                        protocol,
                        ip,
                        remote,
                        local_ip,
                        local,
                        outbound,
                        state: tcp_state_name(state_hex),
                    };
                    let ignore_reason =
                        if c.allow_crc_telemetry && protocol == "42-CRC" && ip == CRC_TELEMETRY {
                            Some("42-CRC telemetry".to_string())
                        } else if c.allow_bocal && Config::is_bocal_ip(ip) {
                            Some("Bocal (10.23.0.0/16)".to_string())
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
                            c.matching_ignore_label(ip)
                        };
                    if let Some(reason) = ignore_reason {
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

        let new_sockets: Vec<Peer> = current_sockets.difference(&self.seen).cloned().collect();
        self.closed = self.seen.difference(&current_sockets).cloned().collect();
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
            matches!(peer.protocol, "VNC" | POSSIBLE_VNC)
                || (!peer.outbound && vnc.found.contains(&peer.local))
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
            let peer = Peer {
                protocol: "VNC",
                ip,
                remote: 0,
                local_ip: unspecified_for(ip),
                local: 5900,
                outbound: false,
                state: "LOG",
            };
            // The same rules as for the connections themselves.
            let reason = if c.allow_bocal && Config::is_bocal_ip(ip) {
                Some("Bocal (10.23.0.0/16)".to_string())
            } else {
                c.matching_ignore_label(ip)
            };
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
