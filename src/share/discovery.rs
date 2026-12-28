//! Cluster peer discovery over UDP broadcast (same `/16` cluster) plus direct
//! unicast probes for posts in other clusters (resolved via campus DNS).

use super::{cluster_relation, PeerInfo};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;

const BEACON_PREFIX: &str = "BCSH1";
const PROBE_PREFIX: &str = "BCSH1Q";
pub const PEER_TTL: Duration = Duration::from_secs(7);
const MAX_PEERS: usize = 128;
const MAX_MANUAL_PEERS: usize = 32;

/// Parsed beacon or probe packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub is_probe: bool,
    pub host: String,
    pub user: String,
    pub tcp_port: u16,
    pub receiving: bool,
}

pub fn encode_beacon(host: &str, user: &str, tcp_port: u16, receiving: bool) -> Vec<u8> {
    let user = sanitize_user(user);
    if user.is_empty() {
        format!(
            "{BEACON_PREFIX} {} {tcp_port} {}",
            sanitize_host(host),
            u8::from(receiving)
        )
        .into_bytes()
    } else {
        format!(
            "{BEACON_PREFIX} {} {tcp_port} {} {user}",
            sanitize_host(host),
            u8::from(receiving)
        )
        .into_bytes()
    }
}

pub fn encode_probe(host: &str, user: &str, tcp_port: u16, receiving: bool) -> Vec<u8> {
    let user = sanitize_user(user);
    if user.is_empty() {
        format!(
            "{PROBE_PREFIX} {} {tcp_port} {}",
            sanitize_host(host),
            u8::from(receiving)
        )
        .into_bytes()
    } else {
        format!(
            "{PROBE_PREFIX} {} {tcp_port} {} {user}",
            sanitize_host(host),
            u8::from(receiving)
        )
        .into_bytes()
    }
}

pub fn parse_packet(bytes: &[u8]) -> Option<Packet> {
    if bytes.len() > 200 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?.trim();
    let mut parts = text.split_ascii_whitespace();
    let tag = parts.next()?;
    let is_probe = match tag {
        BEACON_PREFIX => false,
        PROBE_PREFIX => true,
        _ => return None,
    };
    let host = parts.next()?;
    if host.is_empty()
        || host.len() > 64
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return None;
    }
    let tcp_port: u16 = parts.next()?.parse().ok()?;
    if tcp_port == 0 {
        return None;
    }
    let receiving = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    let user = match parts.next() {
        Some(u) => sanitize_user(u),
        None => String::new(),
    };
    if parts.next().is_some() {
        return None;
    }
    Some(Packet {
        is_probe,
        host: short_host(host).to_owned(),
        user,
        tcp_port,
        receiving,
    })
}

fn sanitize_user(user: &str) -> String {
    user.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(32)
        .collect()
}

fn sanitize_host(host: &str) -> String {
    short_host(host)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.')
        .take(64)
        .collect()
}

/// Strip domain suffix (`c2r9p4.1337.ma` -> `c2r9p4`).
pub fn short_host(host: &str) -> &str {
    host.split('.').next().unwrap_or(host)
}

/// Validate a manually entered cross-cluster target (short hostname, FQDN, or IPv4).
/// Returns `(dns_or_ip_query, short_display_name)` without truncating IPv4 literals
/// or FQDNs before resolution, and rejects bare integers or malformed labels.
pub fn normalize_manual_target(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return None;
    }
    if let Ok(ip) = trimmed.parse::<Ipv4Addr>() {
        let s = ip.to_string();
        return Some((s.clone(), s));
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if trimmed.split('.').any(|label| {
        label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let display = short_host(&lower).to_owned();
    if display.is_empty() {
        return None;
    }
    Some((lower, display))
}

/// Whether a datagram's source can be a real post. Broadcast, multicast and
/// unspecified addresses (or port 0) can only be forged, and replying to them
/// would bounce our answer to the whole network.
pub fn is_plausible_peer_source(src: SocketAddr) -> bool {
    if src.port() == 0 {
        return false;
    }
    match src.ip() {
        IpAddr::V4(ip) => !(ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast()),
        IpAddr::V6(ip) => !(ip.is_unspecified() || ip.is_multicast()),
    }
}

/// Read this machine's short hostname (e.g. `"c2r9p4"`).
pub fn local_hostname() -> String {
    if let Ok(raw) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let h = sanitize_host(raw.trim());
        if !h.is_empty() {
            return h;
        }
    }
    "this-post".into()
}

/// Discover IPv4 subnet broadcast addresses for all active, non-loopback NICs
/// (e.g. `10.12.255.255` on `10.12.9.4/16`), plus local IPv4s so we ignore our
/// own bounced broadcast packets.
pub fn local_ipv4_and_broadcasts() -> (Vec<Ipv4Addr>, Vec<Ipv4Addr>) {
    let mut locals = Vec::new();
    let mut bcasts = Vec::new();
    // SAFETY: standard POSIX `getifaddrs` / `freeifaddrs` with null checks.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) == 0 && !list.is_null() {
            let mut cur = list;
            while !cur.is_null() {
                let ifa = &*cur;
                let flags = ifa.ifa_flags as i32;
                let up = (flags & libc::IFF_UP) != 0 && (flags & libc::IFF_RUNNING) != 0;
                let loopback = (flags & libc::IFF_LOOPBACK) != 0;
                if up
                    && !loopback
                    && !ifa.ifa_addr.is_null()
                    && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET
                {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    if !ip.is_loopback() && !ip.is_unspecified() && !locals.contains(&ip) {
                        locals.push(ip);
                    }
                    if !ifa.ifa_netmask.is_null()
                        && i32::from((*ifa.ifa_netmask).sa_family) == libc::AF_INET
                    {
                        let mask_sin = &*(ifa.ifa_netmask as *const libc::sockaddr_in);
                        let mask = u32::from_be(mask_sin.sin_addr.s_addr);
                        let bcast = Ipv4Addr::from(u32::from(ip) | !mask);
                        if !bcast.is_loopback() && !bcasts.contains(&bcast) {
                            bcasts.push(bcast);
                        }
                    }
                }
                cur = ifa.ifa_next;
            }
            libc::freeifaddrs(list);
        }
    }
    if bcasts.is_empty() {
        bcasts.push(Ipv4Addr::BROADCAST);
    }
    (locals, bcasts)
}

/// Bind a broadcast-capable UDP discovery socket on `0.0.0.0:port`.
/// Falls back to an ephemeral port if `port` is already in use so sending and
/// manual cross-cluster probes still work.
pub fn bind_udp(port: u16) -> std::io::Result<UdpSocket> {
    let try_bind = |p: u16| -> std::io::Result<UdpSocket> {
        let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        let _ = sock.set_reuse_address(true);
        sock.set_broadcast(true)?;
        sock.set_nonblocking(true)?;
        let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, p);
        sock.bind(&addr.into())?;
        UdpSocket::from_std(sock.into())
    };
    try_bind(port).or_else(|_| try_bind(0))
}

/// Tracks active discovered peers and manual cross-cluster targets.
pub struct PeerTable {
    local_host: String,
    local_ips: Vec<Ipv4Addr>,
    entries: HashMap<IpAddr, (PeerInfo, Instant)>,
    manual_hosts: HashMap<String, IpAddr>,
}

impl PeerTable {
    pub fn new(local_host: String, local_ips: Vec<Ipv4Addr>) -> Self {
        Self {
            local_host,
            local_ips,
            entries: HashMap::new(),
            manual_hosts: HashMap::new(),
        }
    }

    pub fn is_self(&self, ip: IpAddr, host: &str) -> bool {
        if let IpAddr::V4(v4) = ip {
            if v4.is_loopback() || self.local_ips.contains(&v4) {
                return true;
            }
        }
        short_host(host).eq_ignore_ascii_case(&self.local_host)
    }

    pub fn record(&mut self, ip: IpAddr, packet: Packet, now: Instant) -> bool {
        if self.is_self(ip, &packet.host) {
            return false;
        }
        if !self.entries.contains_key(&ip) && self.entries.len() >= MAX_PEERS {
            self.expire(now);
            // Still full of live peers: ignore the newcomer instead of pushing
            // one out, so a flood of forged beacons can't evict real posts
            // (they refresh every few seconds and keep their place). Posts
            // added by hand always get in, at the cost of an unpinned one.
            if self.entries.len() >= MAX_PEERS {
                if !self.is_manual_ip(ip) {
                    return false;
                }
                let manual: Vec<IpAddr> = self.manual_hosts.values().copied().collect();
                let oldest = self
                    .entries
                    .iter()
                    .filter(|(k, _)| !manual.contains(k))
                    .min_by_key(|(_, (_, seen))| *seen)
                    .map(|(&k, _)| k);
                match oldest {
                    Some(k) => {
                        self.entries.remove(&k);
                    }
                    None => return false,
                }
            }
        }
        let relation = cluster_relation(&self.local_host, &packet.host);
        let peer = PeerInfo {
            host: packet.host,
            user: packet.user,
            ip,
            tcp_port: packet.tcp_port,
            relation,
            receiving: packet.receiving,
        };
        let changed = self
            .entries
            .get(&ip)
            .map(|(old, _)| old != &peer)
            .unwrap_or(true);
        self.entries.insert(ip, (peer, now));
        changed
    }

    pub fn add_manual(&mut self, host: String, ip: IpAddr) {
        let key = if host.parse::<Ipv4Addr>().is_ok() {
            host
        } else {
            short_host(&host).to_owned()
        };
        if !self.manual_hosts.contains_key(&key) && self.manual_hosts.len() >= MAX_MANUAL_PEERS {
            if let Some(any_key) = self.manual_hosts.keys().next().cloned() {
                self.manual_hosts.remove(&any_key);
            }
        }
        self.manual_hosts.insert(key, ip);
    }

    fn is_manual_ip(&self, ip: IpAddr) -> bool {
        self.manual_hosts.values().any(|&v| v == ip)
    }

    pub fn remove_manual_by_ip(&mut self, ip: IpAddr) {
        self.manual_hosts.retain(|_, v| *v != ip);
    }

    pub fn update_local_ips(&mut self, local_ips: Vec<Ipv4Addr>) {
        self.local_ips = local_ips;
    }

    pub fn has_peer_ip(&self, ip: IpAddr) -> bool {
        self.entries.contains_key(&ip)
    }

    pub fn manual_targets(&self, port: u16) -> Vec<SocketAddr> {
        self.manual_hosts
            .values()
            .map(|&ip| SocketAddr::new(ip, port))
            .collect()
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|_, (_, seen)| now.duration_since(*seen) <= PEER_TTL);
        self.entries.len() != before
    }

    /// Peers sorted: receiving same-row first, then same-cluster, then other clusters,
    /// then not-receiving peers, alphabetically within each group.
    pub fn sorted(&self) -> Vec<PeerInfo> {
        let mut peers: Vec<PeerInfo> = self.entries.values().map(|(p, _)| p.clone()).collect();
        peers.sort_by(|a, b| {
            let rank = |p: &PeerInfo| -> u8 {
                if !p.receiving {
                    3
                } else if p.relation == "same row" {
                    0
                } else if p.relation.starts_with("cluster ") {
                    1
                } else {
                    2
                }
            };
            rank(a).cmp(&rank(b)).then_with(|| a.host.cmp(&b.host))
        });
        peers
    }
}
