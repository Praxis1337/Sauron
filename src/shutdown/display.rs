//! Whether the X display Sauron draws on still answers. Losing it means the
//! desktop session is ending (a logout), not that Sauron was quit: at a
//! logout the display can go before any stop signal arrives, or instead of
//! one.
use std::{sync::mpsc, time::Duration};
use x11rb::{errors::ConnectError, rust_connection::RustConnection};

/// What asking the X display found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    /// The X server answered, if only to turn the connection down.
    Answers,
    /// No X server there, or one that hung up or never answered.
    Gone,
    /// No display to ask (`DISPLAY` unset or unreadable).
    Unknown,
}

/// How long the X server may take to answer. One that is shutting down
/// still takes new connections for a moment but never answers them; a live
/// one answers in milliseconds, even on a busy computer.
pub const WAIT: Duration = Duration::from_secs(3);

/// Ask the display in `DISPLAY`, [`WAIT`] at most.
pub fn state() -> Display {
    match std::env::var("DISPLAY") {
        Ok(display) if !display.is_empty() => state_of(display, WAIT),
        _ => Display::Unknown,
    }
}

/// Ask `display` (as in `DISPLAY`), `wait` at most. A connection that
/// can't be made, or never answers, counts as gone.
pub fn state_of(display: String, wait: Duration) -> Display {
    let (tell, told) = mpsc::channel();
    // Its own thread: connecting has no time limit of its own. Left behind
    // if it never finishes; the process is ending anyway.
    let asked = std::thread::Builder::new()
        .name("sauron-display".into())
        .spawn(move || {
            let connected = RustConnection::connect(Some(&display)).map(drop);
            let _ = tell.send(found(connected));
        });
    if asked.is_err() {
        return Display::Unknown;
    }
    told.recv_timeout(wait).unwrap_or(Display::Gone)
}

/// What a connection attempt says about the display.
fn found(connected: Result<(), ConnectError>) -> Display {
    match connected {
        Ok(()) => Display::Answers,
        // Nothing listening, or the server hung up before answering.
        Err(ConnectError::IoError(_) | ConnectError::Incomplete { .. }) => Display::Gone,
        Err(ConnectError::DisplayParsingError(_) | ConnectError::UnknownError) => Display::Unknown,
        // Refused (no permission), or an answer it couldn't use: a server
        // was there to give it.
        Err(_) => Display::Answers,
    }
}

/// A stand-in X server for tests, on an abstract socket (nothing on disk;
/// it goes with the process).
#[cfg(test)]
pub(crate) mod fake {
    use std::{
        io::{Read, Write},
        os::{
            linux::net::SocketAddrExt,
            unix::net::{SocketAddr, UnixListener},
        },
        sync::{
            atomic::{AtomicBool, AtomicU16, Ordering},
            Arc,
        },
        thread::JoinHandle,
        time::{Duration, Instant},
    };

    /// How the stand-in treats a connection.
    #[derive(Clone, Copy)]
    pub enum Serve {
        /// Turns it down, as a real server does a client with no right
        /// to connect: that's an answer.
        Refuse,
        /// Hangs up without a word, as a server shutting down.
        HangUp,
        /// Takes it and never answers.
        Silent,
    }

    /// A running stand-in; stops when dropped.
    pub struct FakeX {
        /// Its `DISPLAY` value.
        pub display: String,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    /// A display number no real X server uses, different for every
    /// stand-in of this process and of other test runs.
    fn number() -> u16 {
        static NEXT: AtomicU16 = AtomicU16::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst) % 50;
        30_000 + (std::process::id() % 400) as u16 * 50 + n
    }

    /// A display no X server answers on.
    pub fn gone() -> String {
        format!("unix/:{}", number())
    }

    impl FakeX {
        pub fn start(serve: Serve) -> Self {
            let n = number();
            let name = format!("/tmp/.X11-unix/X{n}");
            let addr = SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
            let listener = UnixListener::bind_addr(&addr).unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                while !stopped.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((conn, _)) => answer(conn, serve, &stopped),
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            });
            Self {
                // "unix/": a local socket only, so no client ever tries TCP for it.
                display: format!("unix/:{n}"),
                stop,
                thread: Some(thread),
            }
        }
    }

    fn answer(mut conn: std::os::unix::net::UnixStream, serve: Serve, stop: &AtomicBool) {
        let _ = conn.set_nonblocking(false);
        let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
        // The client's setup request: 12 bytes, then its authorization.
        let mut request = [0u8; 12];
        let _ = conn.read_exact(&mut request);
        match serve {
            // Failed, protocol 11.0, then the reason Xorg gives, padded
            // to six 4-byte units.
            Serve::Refuse => {
                let mut reply = vec![0, 22, 11, 0, 0, 0, 6, 0];
                reply.extend_from_slice(b"No protocol specified\n\0\0");
                let _ = conn.write_all(&reply);
            }
            Serve::HangUp => (),
            Serve::Silent => {
                let until = Instant::now() + Duration::from_secs(5);
                while !stop.load(Ordering::SeqCst) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    impl Drop for FakeX {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fake::{gone, FakeX, Serve},
        *,
    };

    #[test]
    fn a_server_that_answers_even_with_a_refusal_is_there() {
        let x = FakeX::start(Serve::Refuse);
        assert_eq!(state_of(x.display.clone(), WAIT), Display::Answers);
    }

    #[test]
    fn no_server_or_one_that_hangs_up_or_never_answers_is_gone() {
        assert_eq!(state_of(gone(), WAIT), Display::Gone);
        let x = FakeX::start(Serve::HangUp);
        assert_eq!(state_of(x.display.clone(), WAIT), Display::Gone);
        let x = FakeX::start(Serve::Silent);
        let start = std::time::Instant::now();
        assert_eq!(
            state_of(x.display.clone(), Duration::from_millis(200)),
            Display::Gone
        );
        assert!(start.elapsed() < Duration::from_secs(2), "never waits long");
    }

    #[test]
    fn no_display_to_ask_tells_nothing() {
        assert_eq!(state_of(String::new(), WAIT), Display::Unknown);
        assert_eq!(state_of("not a display".into(), WAIT), Display::Unknown);
    }
}
