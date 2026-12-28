//! Asking a port whether it is VNC.
//!
//! A VNC server greets whoever connects with twelve bytes, `RFB 003.008\n`,
//! before anything is sent to it: whatever the program is called and
//! whichever port it took. So a listening port nothing else explains is
//! connected to once, its greeting read, and the connection closed with
//! nothing sent.
use std::{
    io::Read,
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

/// How long the port gets to take the connection, and then to greet.
const CONNECT: Duration = Duration::from_millis(250);
const GREET: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Vnc,
    /// Something else.
    Other,
    /// Nothing: it couldn't be reached, or said no word in time. A slow
    /// server looks the same, so this is no answer yet.
    Silent,
}

/// What a port said, and this end of the connection that asked: it shows in
/// the connection tables for a while and isn't anyone's viewer.
pub(super) struct Asked {
    pub answer: Answer,
    pub from: Option<SocketAddr>,
    /// The address that took the connection, when it isn't the one asked
    /// for first.
    pub to: Option<SocketAddr>,
}

/// How a port is asked; the tests answer for made-up ports.
pub(super) type Asker = fn(SocketAddr) -> Asked;

/// Connects to `port` (or, if that can't be reached, to `or`), reads its
/// greeting and hangs up.
pub(super) fn ask(port: SocketAddr, or: Option<SocketAddr>) -> Asked {
    let asked = ask_within(port, CONNECT, GREET);
    match or {
        Some(other) if asked.from.is_none() => Asked {
            to: Some(other),
            ..ask_within(other, CONNECT, GREET)
        },
        _ => asked,
    }
}

pub(super) fn ask_within(port: SocketAddr, connect: Duration, greet: Duration) -> Asked {
    let Ok(mut stream) = TcpStream::connect_timeout(&port, connect) else {
        return Asked {
            answer: Answer::Silent,
            from: None,
            to: None,
        };
    };
    let from = stream.local_addr().ok();
    let until = Instant::now() + greet;
    let mut greeting = [0u8; 12];
    let mut have = 0;
    while have < greeting.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match stream.read(&mut greeting[have..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => have += n,
        }
    }
    let answer = if is_greeting(&greeting[..have]) {
        Answer::Vnc
    } else if have == 0 {
        Answer::Silent
    } else {
        Answer::Other
    };
    Asked {
        answer,
        from,
        to: None,
    }
}

/// `RFB xxx.yyy\n`, digits for the version.
pub(super) fn is_greeting(bytes: &[u8]) -> bool {
    bytes.len() == 12
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            0..=3 => *byte == b"RFB "[at],
            7 => *byte == b'.',
            11 => *byte == b'\n',
            _ => byte.is_ascii_digit(),
        })
}
