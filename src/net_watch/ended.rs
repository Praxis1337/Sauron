//! Connections that have just ended, as the kernel announces them.
//!
//! The connection tables are read twice a second, so a viewer that connects
//! and leaves between two reads is in neither. The kernel tells anyone who
//! asks about every TCP socket it tears down (the `SOCK_DIAG` destroy
//! groups, open to ordinary accounts and covering every account's sockets),
//! with both ends' addresses. Those notices are collected here and looked at
//! with the next read.
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

/// `NETLINK_SOCK_DIAG`, and the groups that announce IPv4 and IPv6 TCP
/// sockets being destroyed (`SKNLGRP_INET_TCP_DESTROY` = 1,
/// `SKNLGRP_INET6_TCP_DESTROY` = 3; a group's bit is its number less one).
const SOCK_DIAG: libc::c_int = 4;
const GROUPS: u32 = (1 << 0) | (1 << 2);
/// `SOCK_DIAG_BY_FAMILY` and `SOCK_DESTROY`: the two types a notice comes as.
const TYPES: [u16; 2] = [20, 21];
/// A netlink header, then `struct inet_diag_msg`.
const HEADER: usize = 16;
const BODY: usize = 72;
/// `TCP_LISTEN`: a listening socket closing is no connection.
const LISTEN: u8 = 10;
/// The most notices kept between two reads; a busy machine ends thousands.
const MOST: usize = 4096;
/// The most datagrams read in one go.
const READS: usize = 256;

/// A connection the kernel has torn down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Ended {
    pub local_ip: IpAddr,
    pub local: u16,
    pub ip: IpAddr,
    pub remote: u16,
}

/// The kernel's notices, while this is kept.
pub(super) struct Notices {
    socket: OwnedFd,
}

impl Notices {
    /// `None` where the kernel doesn't offer them.
    pub(super) fn open() -> Option<Self> {
        // SAFETY: plain system calls; the address is zeroed and filled in
        // before use, and the descriptor is owned from the moment it exists.
        unsafe {
            let fd = libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                SOCK_DIAG,
            );
            if fd < 0 {
                return None;
            }
            let socket = OwnedFd::from_raw_fd(fd);
            let mut address: libc::sockaddr_nl = std::mem::zeroed();
            address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            address.nl_groups = GROUPS;
            let bound = libc::bind(
                socket.as_raw_fd(),
                (&raw const address).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            );
            // As much room as the system allows (it caps this at rmem_max):
            // notices that don't fit before the next read are lost.
            let room: libc::c_int = 4 * 1024 * 1024;
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&raw const room).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            (bound == 0).then_some(Self { socket })
        }
    }

    /// What has ended since the last call. Never waits. Notices the kernel
    /// dropped because nobody read them in time are simply missing.
    pub(super) fn take(&mut self, into: &mut Vec<Ended>) {
        let mut buffer = [0u8; 16 * 1024];
        for _ in 0..READS {
            // SAFETY: the buffer is ours and its length is given.
            let got = unsafe {
                libc::recv(
                    self.socket.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    0,
                )
            };
            if got < 0 {
                // Nothing waiting ends the reading; an overflow (ENOBUFS)
                // only says some were lost, and the rest still come.
                let error = std::io::Error::last_os_error().raw_os_error();
                if error == Some(libc::ENOBUFS) || error == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if got == 0 {
                break;
            }
            let room = MOST.saturating_sub(into.len());
            into.extend(parse(&buffer[..got as usize]).into_iter().take(room));
        }
    }
}

/// The connections one datagram of notices tells of.
pub(super) fn parse(datagram: &[u8]) -> Vec<Ended> {
    let mut ended = Vec::new();
    let mut rest = datagram;
    while rest.len() >= HEADER {
        let length = u32::from_ne_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        let kind = u16::from_ne_bytes([rest[4], rest[5]]);
        if length < HEADER || length > rest.len() {
            break;
        }
        if TYPES.contains(&kind) && length >= HEADER + BODY {
            ended.extend(connection(&rest[HEADER..HEADER + BODY]));
        }
        // Messages are padded to four bytes.
        let step = (length + 3) & !3;
        rest = rest.get(step..).unwrap_or(&[]);
    }
    ended
}

/// family, state, timer, retrans; sport, dport (network order); source and
/// destination, sixteen bytes each; the rest isn't needed.
fn connection(body: &[u8]) -> Option<Ended> {
    let (family, state) = (i32::from(body[0]), body[1]);
    if state == LISTEN {
        return None;
    }
    let local = u16::from_be_bytes([body[4], body[5]]);
    let remote = u16::from_be_bytes([body[6], body[7]]);
    let address = |bytes: &[u8]| -> Option<IpAddr> {
        match family {
            libc::AF_INET => Some(IpAddr::V4(Ipv4Addr::new(
                bytes[0], bytes[1], bytes[2], bytes[3],
            ))),
            libc::AF_INET6 => {
                let all: [u8; 16] = bytes.try_into().ok()?;
                Some(super::normalize_ip(IpAddr::V6(Ipv6Addr::from(all))))
            }
            _ => None,
        }
    };
    let local_ip = address(&body[8..24])?;
    let ip = address(&body[24..40])?;
    // The other end's port reads 0 when this end was closed abruptly (the
    // kernel forgets it first): still a connection, from that address.
    (!ip.is_unspecified()).then_some(Ended {
        local_ip,
        local,
        ip,
        remote,
    })
}
