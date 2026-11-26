mod github;
#[cfg(test)]
mod tests;

pub use github::is_github_git_ip;
use github::GitHubCache;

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

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Peer {
    pub protocol: &'static str,
    pub ip: IpAddr,
    pub remote: u16,
    pub local_ip: IpAddr,
    pub local: u16,
    /// True when this machine opened the connection (reverse VNC, remote-support tools).
    pub outbound: bool,
}

impl Peer {
    pub fn detail(&self) -> String {
        let remote = std::net::SocketAddr::new(self.ip, self.remote);
        if self.remote == 0 {
            format!("{}  {}  (x11vnc log)", self.protocol, self.ip)
        } else if self.outbound {
            format!("{} :{} -> {} (outgoing)", self.protocol, self.local, remote)
        } else {
            format!("{} {} -> :{}", self.protocol, remote, self.local)
        }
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
        3389 if c.watch_rdp => "RDP",
        4242 if c.watch_tools => "42-ftpkg",
        1337 if c.watch_tools => "42-CRC",
        7070 | 6568 if c.watch_tools => "AnyDesk",
        21115..=21119 if c.watch_tools => "RustDesk",
        _ => return None,
    })
}

/// Lines of the x11vnc log worth an alert: viewers connecting or leaving,
/// and wrong passwords.
pub fn vnc_event(line: &str) -> bool {
    line.contains("Got connection from client")
        || line.contains("authentication failed")
        || line.contains("viewer")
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
        11100 if c.watch_tools => "Veyon",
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
        789 if c.watch_tools => "Epoptes",
        5938 if c.watch_tools => "TeamViewer",
        _ => return None,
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
    pub unavailable: [bool; 2],
    github: GitHubCache,
    unpaired_sockets: BTreeMap<IpAddr, VecDeque<Instant>>,
    unpaired_logs: BTreeMap<IpAddr, VecDeque<Instant>>,
    log: Option<(u64, u64, u64)>,
    started: bool,
    partial: String,
    /// Connections seen before and gone since the last poll.
    pub closed: Vec<Peer>,
    /// New x11vnc log lines about viewers and passwords since the last poll.
    pub vnc_events: Vec<String>,
}

impl Watch {
    pub fn poll(&mut self, c: &Config) -> Vec<Peer> {
        self.poll_inner(
            c,
            Path::new("/proc/net/tcp"),
            Path::new("/proc/net/tcp6"),
            &c.vnc_log,
            Instant::now(),
            true,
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
        self.poll_inner(c, tcp, tcp6, log, now, false)
    }

    fn poll_inner(
        &mut self,
        c: &Config,
        tcp: &Path,
        tcp6: &Path,
        log: &Path,
        now: Instant,
        resolve_dns: bool,
    ) -> Vec<Peer> {
        let mut current_sockets = BTreeSet::new();
        for (index, path) in [tcp, tcp6].into_iter().enumerate() {
            let table = &mut self.tables[index];
            if let Ok(data) = fs::read_to_string(path) {
                self.unavailable[index] = false;
                table.clear();
                for line in data.lines().skip(1) {
                    let mut f = line.split_whitespace().skip(1);
                    // Every state but listening (0A): a connection that has
                    // just ended (TIME_WAIT) still shows who it was with.
                    let (Some((local_ip, local)), Some((ip, remote)), Some(state)) = (
                        f.next().and_then(endpoint),
                        f.next().and_then(endpoint),
                        f.next(),
                    ) else {
                        continue;
                    };
                    if state == "0A" || ip.is_unspecified() {
                        continue;
                    }
                    let (protocol, outbound) = match (inbound(c, local), outbound(c, remote)) {
                        (Some(name), _) => (name, false),
                        (None, Some(name)) => (name, true),
                        (None, None) => continue,
                    };
                    if protocol == "42-CRC" && ip == CRC_TELEMETRY {
                        continue;
                    }
                    if c.allow_github_ssh
                        && protocol == "SSH"
                        && outbound
                        && self.github.matches(ip, now, resolve_dns)
                    {
                        continue;
                    }
                    table.insert(Peer {
                        protocol,
                        ip,
                        remote,
                        local_ip,
                        local,
                        outbound,
                    });
                }
            } else {
                self.unavailable[index] = true;
            }
            current_sockets.extend(table.iter().cloned());
        }

        let new_sockets: Vec<Peer> = current_sockets.difference(&self.seen).cloned().collect();
        self.closed = self.seen.difference(&current_sockets).cloned().collect();
        self.vnc_events.clear();
        let mut log_ips = Vec::new();

        // Never block on a pipe or device given as the log: a plain file only.
        let opened = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(log)
            .and_then(|file| {
                if file.metadata()?.is_file() {
                    Ok(file)
                } else {
                    Err(std::io::Error::other("not a regular file"))
                }
            });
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
                            self.partial.push_str(&String::from_utf8_lossy(&data));
                            while let Some(end) = self.partial.find('\n') {
                                let line: String = self.partial.drain(..=end).collect();
                                if !c.watch_vnc {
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

        let mut events = Vec::new();
        for peer in new_sockets {
            if peer.protocol == "VNC" {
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
            };
            self.unpaired_logs.entry(ip).or_default().push_back(now);
            events.push(peer);
        }

        self.started = true;
        self.seen = current_sockets;
        events
    }
}
