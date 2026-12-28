//! The log x11vnc writes: opening it safely, reading what was added to it,
//! and what its lines say.
//!
//! What a line changes (the server's port, an alert, a viewer paired with its
//! connection) is decided by [`super::Watch`] and [`super::vnc_ports`].

use super::normalize_ip;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    net::IpAddr,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

/// The most read from the log in one poll.
const MAX_LOG_CHUNK: u64 = 65_536;
/// The longest unfinished line kept.
const MAX_PARTIAL_LEN: usize = 65_536;

/// Opens the log. Never block on a pipe or device given as the log: a plain
/// file only, not reached through a link, written by us or by root. Anyone
/// else's file could feed made-up viewer lines.
pub(super) fn open(path: &Path, own_uid: u32) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.is_file() && (meta.uid() == own_uid || meta.uid() == 0) {
        Ok(file)
    } else {
        Err(io::Error::other("not a regular file we own"))
    }
}

/// How far a file was read.
#[derive(Clone, Copy)]
pub(super) struct Position {
    dev: u64,
    ino: u64,
    offset: u64,
}

impl Position {
    /// Whether `meta` is still that file, and no shorter than what was read.
    fn is_in(&self, meta: &fs::Metadata) -> bool {
        self.dev == meta.dev() && self.ino == meta.ino() && self.offset <= meta.len()
    }
}

/// Reads what is added to the log, from one poll to the next.
#[derive(Default)]
pub(super) struct LogTail {
    /// `None` until a log is read, and again once it is gone.
    pub(super) at: Option<Position>,
    /// A last line whose end isn't written yet.
    pub(super) partial: String,
}

/// What [`LogTail::new_lines`] read.
pub(super) struct NewLines {
    /// Whole lines, each with its line break.
    pub(super) lines: Vec<String>,
    /// How far into the file they were read.
    pub(super) end: u64,
}

impl LogTail {
    /// Whether this is another file under the same name, or the same one cut
    /// short.
    pub(super) fn replaced(&self, meta: &fs::Metadata) -> bool {
        self.at.is_some_and(|at| !at.is_in(meta))
    }

    /// The lines added since the last time, or `None` when the file can't be
    /// read. A replaced file is read from its start; so is one never read
    /// before, unless the watch is only starting (`started` is false): what
    /// that one holds already is history.
    pub(super) fn new_lines(&mut self, file: &mut fs::File, started: bool) -> Option<NewLines> {
        // Looked at again here: the file may have grown since the poll began.
        let meta = file.metadata().ok()?;
        let offset = match self.at {
            Some(at) if at.is_in(&meta) => at.offset,
            _ if !started => meta.len(),
            _ => {
                self.partial.clear();
                0
            }
        };
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut data = Vec::new();
        let n = file.take(MAX_LOG_CHUNK).read_to_end(&mut data).ok()?;
        let end = offset + n as u64;
        self.at = Some(Position {
            dev: meta.dev(),
            ino: meta.ino(),
            offset: end,
        });
        self.partial.push_str(&String::from_utf8_lossy(&data));
        let mut lines = Vec::new();
        while let Some(end) = self.partial.find('\n') {
            lines.push(self.partial.drain(..=end).collect());
        }
        if self.partial.len() > MAX_PARTIAL_LEN {
            self.partial.clear();
        }
        Some(NewLines { lines, end })
    }
}

/// Whether a line of the log says that a viewer is connecting.
pub fn viewer_connecting(line: &str) -> bool {
    line.contains("Got connection from client")
}

/// Lines of the x11vnc log worth an alert: viewers connecting or leaving,
/// and wrong passwords.
pub(super) fn vnc_event(line: &str) -> bool {
    viewer_connecting(line)
        || line.contains("authentication failed")
        || line
            .find("Client ")
            .is_some_and(|at| line[at..].contains("gone"))
}

/// The viewer a "Got connection from client 10.0.0.9" line names.
pub(super) fn parse_log_ip(line: &str) -> Option<IpAddr> {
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
///
/// Lenient, unlike [`viewer_left`]: it only tells Sauron's own visits apart.
pub(super) fn log_viewer(line: &str) -> Option<IpAddr> {
    parse_log_ip(line).or_else(|| {
        let (_, rest) = line.split_once("Client ")?;
        let (ip, _) = rest.trim_end().rsplit_once(" gone")?;
        ip.trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .ok()
            .map(normalize_ip)
    })
}

/// The viewer a line says has left, when it says nothing else: a time stamp,
/// then "Client 10.23.1.3 gone".
///
/// Strict, unlike [`log_viewer`]: it can keep an alert quiet, so text a
/// viewer got into the log must not pass for such a line.
pub fn viewer_left(line: &str) -> Option<IpAddr> {
    let (stamp, rest) = line.split_once("Client ")?;
    let stamped = stamp
        .bytes()
        .all(|b| b.is_ascii_digit() || b"/: ".contains(&b));
    if !stamped {
        return None;
    }
    let ip: IpAddr = rest.strip_suffix(" gone")?.parse().ok()?;
    Some(ip.to_canonical())
}

/// What follows `key` on a log line, right after the server's time stamp
/// (`17/12/2026 09:00:02 `). Text a viewer got into the log sits further in,
/// after the server's own words, or on a line with no stamp.
pub(super) fn after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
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
pub(super) fn logged_port(line: &str) -> Option<u16> {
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
