//! Network rules in the settings: port labels, ignored hosts and subnets,
//! and the campus Bocal subnet.

use super::Config;

impl Config {
    pub fn valid_port_label(label: &str) -> bool {
        !label.trim().is_empty() && label.len() <= 128 && !label.chars().any(char::is_control)
    }

    /// Parse an IP address (`10.23.1.3`) or CIDR subnet (`10.23.1.0/24`).
    pub fn parse_ip_or_cidr(s: &str) -> Option<(std::net::IpAddr, u8)> {
        let s = s.trim();
        if s.is_empty() || s.len() > 64 || s.chars().any(char::is_control) {
            return None;
        }
        if let Some((addr_str, prefix_str)) = s.split_once('/') {
            let ip: std::net::IpAddr = addr_str.trim().parse().ok()?;
            let prefix: u8 = prefix_str.trim().parse().ok()?;
            let max = match ip {
                std::net::IpAddr::V4(_) => 32,
                std::net::IpAddr::V6(_) => 128,
            };
            (prefix <= max).then_some((ip, prefix))
        } else {
            let ip: std::net::IpAddr = s.parse().ok()?;
            let prefix = match ip {
                std::net::IpAddr::V4(_) => 32,
                std::net::IpAddr::V6(_) => 128,
            };
            Some((ip, prefix))
        }
    }

    /// Normalize a valid IP or CIDR target into its canonical string form.
    pub fn normalize_ignore_target(s: &str) -> Option<String> {
        let (ip, prefix) = Self::parse_ip_or_cidr(s)?;
        match ip {
            std::net::IpAddr::V4(v4) if prefix == 32 => Some(v4.to_string()),
            std::net::IpAddr::V4(v4) => Some(format!("{v4}/{prefix}")),
            std::net::IpAddr::V6(v6) if prefix == 128 => Some(v6.to_string()),
            std::net::IpAddr::V6(v6) => Some(format!("{v6}/{prefix}")),
        }
    }

    /// True if `ip` matches an IP or CIDR target string (handles IPv4-mapped IPv6).
    pub fn ip_matches_target(ip: std::net::IpAddr, target: &str) -> bool {
        let Some((net, prefix)) = Self::parse_ip_or_cidr(target) else {
            return false;
        };
        let norm = |addr: std::net::IpAddr| match addr {
            std::net::IpAddr::V4(v4) => std::net::IpAddr::V4(v4),
            std::net::IpAddr::V6(v6) => v6
                .to_ipv4_mapped()
                .map(std::net::IpAddr::V4)
                .unwrap_or(std::net::IpAddr::V6(v6)),
        };
        // An IPv4-mapped rule (`::ffff:10.0.0.0/104`) counts its prefix over
        // 128 bits; once compared as IPv4 only the last 32 of them apply.
        let (net_v4, prefix) = match net {
            std::net::IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some() => {
                if prefix < 96 {
                    // Wider than the whole mapped range: compare as IPv6.
                    let to_v6 = |a: std::net::IpAddr| match a {
                        std::net::IpAddr::V4(v4) => v4.to_ipv6_mapped(),
                        std::net::IpAddr::V6(v6) => v6,
                    };
                    let mask = if prefix == 0 {
                        0
                    } else {
                        u128::MAX << (128 - u32::from(prefix))
                    };
                    return (u128::from(to_v6(ip)) & mask) == (u128::from(v6) & mask);
                }
                (norm(net), prefix - 96)
            }
            _ => (norm(net), prefix),
        };
        match (norm(ip), net_v4) {
            (std::net::IpAddr::V4(_), std::net::IpAddr::V4(_)) if prefix > 32 => false,
            (std::net::IpAddr::V4(a), std::net::IpAddr::V4(b)) => {
                if prefix == 0 {
                    true
                } else {
                    let mask = u32::MAX << (32 - prefix);
                    (u32::from(a) & mask) == (u32::from(b) & mask)
                }
            }
            (std::net::IpAddr::V6(a), std::net::IpAddr::V6(b)) => {
                if prefix == 0 {
                    true
                } else {
                    let mask = u128::MAX << (128 - prefix);
                    (u128::from(a) & mask) == (u128::from(b) & mask)
                }
            }
            _ => false,
        }
    }

    /// Campus Bocal management subnet (`10.23.0.0/16`).
    pub const BOCAL_SUBNET: &'static str = "10.23.0.0/16";

    /// True if `ip` belongs to the campus Bocal subnet (`10.23.0.0/16`).
    pub fn is_bocal_ip(ip: std::net::IpAddr) -> bool {
        Self::ip_matches_target(ip, Self::BOCAL_SUBNET)
    }

    /// How ignored Bocal activity is labelled in the audit log.
    pub fn bocal_label() -> String {
        format!("Bocal ({})", Self::BOCAL_SUBNET)
    }

    /// Why `ip` is left alone, if it is: Bocal's while `allow_bocal` is on,
    /// or one of `ignored_hosts`.
    pub fn ignored_label(&self, ip: std::net::IpAddr) -> Option<String> {
        if self.allow_bocal && Self::is_bocal_ip(ip) {
            return Some(Self::bocal_label());
        }
        self.matching_ignore_label(ip)
    }

    /// Return the ignore rule label if `ip` matches any entry in `ignored_hosts`.
    pub fn matching_ignore_label(&self, ip: std::net::IpAddr) -> Option<String> {
        self.ignored_hosts.iter().find_map(|(target, label)| {
            Self::ip_matches_target(ip, target).then(|| {
                if label.trim().is_empty() {
                    target.clone()
                } else {
                    label.clone()
                }
            })
        })
    }

    /// Every setting the network watcher (`net_watch::Watch::poll`) reads:
    /// it restarts when one of these changes. One it reads that is missing
    /// here keeps its old value until something else restarts the watcher.
    pub fn net_watch_key(&self) -> impl std::hash::Hash + PartialEq + std::fmt::Debug {
        (
            self.watch_vnc,
            self.vnc_ask_ports,
            self.watch_ssh,
            self.allow_github_ssh,
            self.allow_crc_telemetry,
            self.allow_bocal,
            self.ignored_hosts.clone(),
            self.watch_tools,
            self.custom_ports.clone(),
            self.vnc_log.clone(),
        )
    }
}
