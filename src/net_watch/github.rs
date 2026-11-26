use super::normalize_ip;
use std::{
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs},
    time::{Duration, Instant},
};

const GITHUB_DNS_TTL: Duration = Duration::from_secs(60);

/// Official GitHub `git` SSH IPv4 ranges (`https://api.github.com/meta`).
/// Only used to skip outbound connections to remote port 22 when
/// `Config::allow_github_ssh` is enabled; inbound port 22 is always alerted.
const GITHUB_GIT_V4: &[([u8; 4], u8)] = &[
    ([192, 30, 252, 0], 22),
    ([185, 199, 108, 0], 22),
    ([140, 82, 112, 0], 20),
    ([143, 55, 64, 0], 20),
    ([20, 205, 243, 166], 32),
    ([20, 205, 243, 161], 32),
    ([20, 205, 243, 160], 32),
    ([20, 247, 166, 64], 28),
    ([20, 6, 7, 16], 28),
    ([57, 155, 223, 240], 28),
    ([20, 87, 245, 0], 32),
    ([20, 87, 245, 2], 32),
    ([20, 87, 245, 4], 32),
    ([4, 237, 22, 38], 32),
    ([4, 237, 22, 36], 32),
    ([4, 237, 22, 40], 32),
    ([4, 196, 32, 112], 28),
    ([4, 195, 217, 80], 28),
    ([4, 228, 31, 150], 32),
    ([4, 228, 31, 144], 32),
    ([4, 228, 31, 145], 32),
    ([20, 207, 73, 82], 32),
    ([20, 207, 73, 81], 32),
    ([20, 207, 73, 83], 32),
    ([4, 187, 247, 160], 28),
    ([4, 186, 157, 192], 28),
    ([135, 235, 149, 144], 28),
    ([20, 27, 177, 113], 32),
    ([20, 27, 177, 119], 32),
    ([20, 27, 177, 118], 32),
    ([20, 27, 163, 208], 28),
    ([20, 200, 245, 247], 32),
    ([20, 200, 245, 244], 32),
    ([20, 200, 245, 248], 32),
    ([20, 175, 192, 147], 32),
    ([20, 175, 192, 146], 32),
    ([20, 233, 83, 145], 32),
    ([20, 233, 83, 148], 32),
    ([20, 233, 83, 149], 32),
    ([20, 29, 134, 23], 32),
    ([20, 29, 134, 22], 32),
    ([20, 29, 134, 19], 32),
    ([4, 149, 173, 80], 28),
    ([172, 194, 155, 208], 28),
    ([48, 200, 82, 112], 28),
    ([48, 202, 10, 80], 28),
    ([172, 194, 218, 192], 28),
    ([172, 139, 64, 112], 28),
    ([48, 202, 91, 176], 28),
    ([57, 166, 80, 144], 28),
    ([20, 64, 190, 224], 28),
    ([20, 199, 39, 232], 32),
    ([20, 199, 39, 227], 32),
    ([20, 217, 135, 5], 32),
    ([20, 217, 135, 1], 32),
    ([20, 217, 135, 4], 32),
    ([4, 225, 11, 194], 32),
    ([4, 225, 11, 199], 32),
    ([4, 225, 11, 200], 32),
    ([172, 130, 201, 80], 28),
    ([4, 225, 187, 240], 28),
    ([172, 130, 153, 16], 28),
    ([172, 130, 45, 112], 28),
    ([4, 225, 189, 240], 28),
    ([172, 130, 18, 192], 28),
    ([172, 130, 99, 48], 28),
    ([20, 250, 119, 67], 32),
    ([20, 250, 119, 68], 32),
    ([74, 161, 79, 192], 28),
    ([4, 163, 8, 144], 28),
    ([20, 208, 89, 80], 28),
    ([4, 208, 26, 197], 32),
    ([4, 208, 26, 193], 32),
    ([4, 208, 26, 198], 32),
    ([4, 207, 215, 240], 28),
    ([4, 209, 112, 0], 28),
    ([4, 209, 111, 112], 28),
    ([74, 158, 248, 0], 28),
    ([20, 26, 156, 215], 32),
    ([20, 26, 156, 213], 32),
    ([20, 26, 156, 214], 32),
    ([20, 26, 58, 32], 28),
    ([20, 26, 68, 64], 28),
    ([4, 159, 108, 160], 28),
    ([4, 234, 31, 32], 28),
    ([4, 159, 197, 192], 28),
    ([4, 234, 31, 128], 28),
    ([4, 158, 254, 48], 28),
    ([4, 234, 47, 112], 28),
    ([20, 254, 76, 112], 28),
    ([172, 182, 252, 133], 32),
    ([172, 182, 252, 130], 32),
    ([172, 182, 252, 135], 32),
    ([4, 236, 95, 112], 28),
    ([20, 169, 109, 160], 28),
    ([20, 172, 24, 160], 28),
    ([4, 249, 131, 164], 32),
    ([4, 249, 131, 163], 32),
    ([48, 202, 248, 40], 32),
    ([48, 202, 248, 38], 32),
    ([40, 121, 125, 208], 28),
    ([40, 121, 125, 32], 28),
    ([40, 121, 125, 192], 28),
    ([40, 121, 125, 176], 28),
    ([40, 121, 125, 144], 28),
    ([40, 121, 125, 160], 28),
    ([40, 121, 125, 128], 28),
    ([48, 204, 201, 5], 32),
    ([48, 204, 201, 6], 32),
];

/// Official GitHub `git` SSH IPv6 ranges (`https://api.github.com/meta`).
const GITHUB_GIT_V6: &[([u16; 8], u8)] = &[
    ([0x2a0a, 0xa440, 0, 0, 0, 0, 0, 0], 29),
    ([0x2606, 0x50c0, 0, 0, 0, 0, 0, 0], 32),
];

fn in_v4_cidr(ip: Ipv4Addr, net: [u8; 4], prefix: u8) -> bool {
    let shift = 32u32.saturating_sub(u32::from(prefix));
    let mask = u32::MAX.checked_shl(shift).unwrap_or(0);
    (u32::from(ip) & mask) == (u32::from(Ipv4Addr::from(net)) & mask)
}

fn in_v6_cidr(ip: Ipv6Addr, net: [u16; 8], prefix: u8) -> bool {
    let shift = 128u32.saturating_sub(u32::from(prefix));
    let mask = u128::MAX.checked_shl(shift).unwrap_or(0);
    (u128::from(ip) & mask) == (u128::from(Ipv6Addr::from(net)) & mask)
}

/// True when `ip` belongs to GitHub's published `git` SSH IP ranges.
pub fn is_github_git_ip(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => GITHUB_GIT_V4
            .iter()
            .any(|&(net, prefix)| in_v4_cidr(v4, net, prefix)),
        IpAddr::V6(v6) => GITHUB_GIT_V6
            .iter()
            .any(|&(net, prefix)| in_v6_cidr(v6, net, prefix)),
    }
}

/// True only for globally routable unicast addresses, so spoofed local DNS or
/// `/etc/hosts` entries can never exempt private/LAN/loopback SSH tunnels.
pub(super) fn is_public_unicast(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_broadcast()
                && !v4.is_documentation()
                && !v4.is_multicast()
                && !v4.is_unspecified()
                && a != 0
                && a < 240
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 192 && b == 0 && c == 0)
                && !(a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(v6) => {
            let [s0, s1, ..] = v6.segments();
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && (s0 & 0xfe00) != 0xfc00
                && (s0 & 0xffc0) != 0xfe80
                && !(s0 == 0x2001 && s1 == 0x0db8)
        }
    }
}

fn resolve_github_ips() -> BTreeSet<IpAddr> {
    let mut found = BTreeSet::new();
    for host in ["github.com", "ssh.github.com"] {
        if let Ok(addrs) = (host, 22).to_socket_addrs() {
            for addr in addrs {
                let ip = normalize_ip(addr.ip());
                if is_public_unicast(ip) {
                    found.insert(ip);
                }
            }
        }
    }
    found
}

#[derive(Default)]
pub(super) struct GitHubCache {
    pub(super) ips: BTreeSet<IpAddr>,
    checked_at: Option<Instant>,
}

impl GitHubCache {
    pub(super) fn matches(&mut self, ip: IpAddr, now: Instant, resolve_dns: bool) -> bool {
        let ip = normalize_ip(ip);
        if is_github_git_ip(ip) {
            return true;
        }
        if !resolve_dns || !is_public_unicast(ip) {
            return false;
        }
        self.matches_with(ip, now, resolve_github_ips)
    }

    pub(super) fn matches_with(
        &mut self,
        ip: IpAddr,
        now: Instant,
        lookup: impl FnOnce() -> BTreeSet<IpAddr>,
    ) -> bool {
        let ip = normalize_ip(ip);
        if !is_public_unicast(ip) {
            return false;
        }
        let fresh = self
            .checked_at
            .is_some_and(|at| now.saturating_duration_since(at) < GITHUB_DNS_TTL);
        if !fresh {
            self.ips = lookup()
                .into_iter()
                .map(normalize_ip)
                .filter(|&addr| is_public_unicast(addr))
                .collect();
            self.checked_at = Some(now);
        }
        self.ips.contains(&ip)
    }
}
