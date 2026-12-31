//! One Sauron per account.
//!
//! The first copy holds a lock in the account's private runtime folder
//! (`$XDG_RUNTIME_DIR`, only this account can enter it) for as long as it
//! runs, and listens on a socket beside it. A second copy finds the lock
//! taken, asks the first to show its window, and exits. The lock is released
//! by the kernel when the first copy exits, however it exits.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

/// What a second copy sends: show your window.
const SHOW: &[u8] = b"show\n";
const SETTINGS: &[u8] = b"settings\n";

/// Set once this copy is closing: it takes no more requests.
static CLOSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This copy's lock and socket, kept for the whole run.
static HELD: OnceLock<(File, UnixListener)> = OnceLock::new();

pub enum Start {
    /// This is the only copy.
    First,
    /// Another copy is running; it was asked to show its window (`true`) or
    /// left alone (`false`).
    Running { asked_to_show: bool },
}

/// The private folder for the lock and socket (and other short-lived
/// files): inside `$XDG_RUNTIME_DIR`
/// when it is this account's own (mode 0700), else a per-account folder in
/// the system temporary folder, which must be ours and private too.
pub fn folder() -> Result<PathBuf, String> {
    let uid = unsafe { libc::geteuid() };
    let private = |dir: &Path| {
        fs::symlink_metadata(dir)
            .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
    };
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && private(dir));
    let dir = match base {
        Some(base) => base.join("sauron"),
        None => std::env::temp_dir().join(format!("sauron-{uid}")),
    };
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(format!("Can't create {}: {e}", dir.display())),
    }
    if !private(&dir) {
        return Err(format!("{} isn't private to this account", dir.display()));
    }
    Ok(dir)
}

fn try_lock(file: &File) -> bool {
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// Ask the running copy to show its window.
fn ask_to_show(socket: &Path, message: &[u8]) -> bool {
    UnixStream::connect(socket)
        .and_then(|mut s| {
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            s.write_all(message)
        })
        .is_ok()
}

/// Become the only running copy, or find the one that is.
///
/// `wait` is how long to wait for a copy that is closing, as after an
/// update restarts Sauron. `show` asks a running copy to show its window
/// (not wanted at login, where Sauron starts in the background).
///
/// If the lock can't be set up at all, Sauron runs anyway: being able to
/// run matters more than being the only copy.
pub fn claim(wait: Duration, show: bool) -> Result<Start, String> {
    // Started for a browser: whichever copy runs next opens it.
    let browser = std::env::var("SAURON_OPEN_BROWSER").ok();
    let browser = browser.map(|line| format!("browser\t{line}\n").into_bytes());
    let message = browser.as_deref().unwrap_or(SHOW);
    claim_in(&folder()?, wait, show.then_some(message))
}

/// Ask an existing instance to open Settings instead of just raising its window.
pub fn claim_settings(wait: Duration) -> Result<Start, String> {
    claim_in(&folder()?, wait, Some(SETTINGS))
}

fn claim_in(dir: &Path, wait: Duration, show: Option<&[u8]>) -> Result<Start, String> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("instance.lock"))
        .map_err(|e| format!("Can't open the instance lock: {e}"))?;
    let socket = dir.join("instance.sock");
    let deadline = Instant::now() + wait;
    // A copy that doesn't listen is closing (or only starting).
    let closed_by = Instant::now() + crate::shutdown::RESTART_WAIT;
    let mut waited = false;
    loop {
        if try_lock(&lock) {
            if !waited || !wait.is_zero() {
                break;
            }
            // The copy that ended may be restarting for an update, and its
            // new one brings what it was doing: that one goes first.
            // SAFETY: the file is open.
            unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) };
            std::thread::sleep(Duration::from_millis(300));
            waited = false;
            continue;
        }
        waited = true;
        if Instant::now() >= deadline {
            let asked_to_show = show.is_some_and(|msg| ask_to_show(&socket, msg));
            if asked_to_show || show.is_none() || Instant::now() >= closed_by {
                return Ok(Start::Running { asked_to_show });
            }
        }
        // The one restarting looks often, to be the first to find it free.
        let nap = if wait.is_zero() { 100 } else { 10 };
        std::thread::sleep(Duration::from_millis(nap));
    }
    // We hold the lock, so any socket left here is from a copy that ended.
    let _ = fs::remove_file(&socket);
    let listener =
        UnixListener::bind(&socket).map_err(|e| format!("Can't listen for other copies: {e}"))?;
    let _ = HELD.set((lock, listener));
    Ok(Start::First)
}

/// What another launch of Sauron asks of this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Show the window.
    Show,
    Settings,
    /// Open this browser (by id) with these arguments, unlocking its
    /// profile first if it's locked.
    Browser(String, Vec<String>),
}

/// Wait for the next request from another launch of Sauron. `None` when
/// this copy isn't listening (the lock couldn't be set up).
pub fn wait_for_request() -> Option<Request> {
    let (_, listener) = HELD.get()?;
    loop {
        let accepted = listener.accept();
        if CLOSING.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let Ok((stream, _)) = accepted else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut text = String::new();
        if stream.take(64 * 1024).read_to_string(&mut text).is_err() {
            continue;
        }
        if let Some(request) = parse_request(&text) {
            return Some(request);
        }
    }
}

/// This copy is closing: a start from here on waits for it to end, instead
/// of leaving its request with a copy that won't answer.
pub fn stop_listening() {
    CLOSING.store(true, std::sync::atomic::Ordering::Relaxed);
    if let (Some((_, listener)), Ok(dir)) = (HELD.get(), folder()) {
        close_socket(listener, &dir.join("instance.sock"));
    }
}

fn close_socket(listener: &UnixListener, socket: &Path) {
    let _ = fs::remove_file(socket);
    // SAFETY: the listener is open for as long as it's borrowed.
    unsafe { libc::shutdown(listener.as_raw_fd(), libc::SHUT_RDWR) };
}

fn parse_request(text: &str) -> Option<Request> {
    if text.as_bytes() == SHOW {
        return Some(Request::Show);
    }
    if text.as_bytes() == SETTINGS {
        return Some(Request::Settings);
    }
    let line = text.strip_suffix('\n')?;
    let rest = line.strip_prefix("browser\t")?;
    let (id, args) = decode_browser(rest)?;
    Some(Request::Browser(id, args))
}

/// A browser and its arguments as one line: tab-separated, with `%`, tabs
/// and line breaks inside an argument escaped, so a file name holding a
/// tab stays one argument.
pub fn encode_browser(id: &str, args: &[String]) -> String {
    let mut line = escape(id);
    for arg in args {
        line.push('\t');
        line.push_str(&escape(arg));
    }
    line
}

/// [`encode_browser`] read back.
pub fn decode_browser(line: &str) -> Option<(String, Vec<String>)> {
    let mut fields = line.split('\t').map(unescape);
    let id = fields.next()??;
    let args: Option<Vec<String>> = fields.collect();
    Some((id, args?))
}

fn escape(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    for c in field.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(field: &str) -> Option<String> {
    let mut out = Vec::with_capacity(field.len());
    let bytes = field.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = field.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The process that holds the one-copy lock: the copy listening for others.
/// `None` when none is.
pub fn holder() -> Option<i32> {
    holder_in(&folder().ok()?)
}

fn holder_in(dir: &Path) -> Option<i32> {
    // Closed again at once: the copy hears an empty request, and lets it be.
    let stream = UnixStream::connect(dir.join("instance.sock")).ok()?;
    // SAFETY: `ucred` is plain numbers, for which zero is valid.
    let mut who: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the socket is open, and `who` has room for `len` bytes.
    let asked = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut who).cast(),
            &mut len,
        )
    };
    (asked == 0 && who.pid > 0).then_some(who.pid)
}

/// Ask the running Sauron to open a browser. False when none is running.
pub fn ask_to_open_browser(id: &str, args: &[String]) -> bool {
    let Ok(dir) = folder() else {
        return false;
    };
    let mut line = format!("browser\t{}", encode_browser(id, args));
    line.push('\n');
    UnixStream::connect(dir.join("instance.sock"))
        .and_then(|mut s| {
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            s.write_all(line.as_bytes())
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_show_and_browser_requests() {
        assert_eq!(parse_request("show\n"), Some(Request::Show));
        assert_eq!(
            parse_request("browser\tchrome\t--incognito\thttps://intra.42.fr\n"),
            Some(Request::Browser(
                "chrome".into(),
                vec!["--incognito".into(), "https://intra.42.fr".into()]
            ))
        );
        assert_eq!(
            parse_request("browser\tfirefox\n"),
            Some(Request::Browser("firefox".into(), vec![]))
        );
        assert_eq!(parse_request("something else\n"), None);
        // A file name with a tab (or %) in it stays one argument.
        let args = vec!["/tmp/a\t--gpu-launcher=x%41.html".to_string(), "b".into()];
        let line = format!("browser\t{}\n", encode_browser("chrome", &args));
        assert_eq!(
            parse_request(&line),
            Some(Request::Browser("chrome".into(), args))
        );
    }

    #[test]
    fn a_second_copy_finds_the_first_and_asks_it_to_show() {
        let dir = std::env::temp_dir().join(format!("bc-instance-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        // The first copy: hold the lock and listen, as claim_in does.
        let lock = File::create(dir.join("instance.lock")).unwrap();
        assert!(try_lock(&lock));
        let listener = UnixListener::bind(dir.join("instance.sock")).unwrap();
        // A second copy, giving up at once, asks it to show its window.
        let second = std::thread::spawn({
            let dir = dir.clone();
            move || claim_in(&dir, Duration::ZERO, Some(SHOW))
        });
        let (mut stream, _) = listener.accept().unwrap();
        let mut message = Vec::new();
        stream.read_to_end(&mut message).unwrap();
        assert_eq!(message, SHOW);
        assert!(matches!(
            second.join().unwrap(),
            Ok(Start::Running {
                asked_to_show: true
            })
        ));
        let result = claim_in(&dir, Duration::ZERO, Some(SETTINGS));
        assert!(matches!(
            result,
            Ok(Start::Running {
                asked_to_show: true
            })
        ));
        let (mut stream, _) = listener.accept().unwrap();
        let mut message = String::new();
        stream.read_to_string(&mut message).unwrap();
        assert_eq!(parse_request(&message), Some(Request::Settings));
        // Who holds it can be asked, without asking anything of it.
        assert_eq!(holder_in(&dir), Some(std::process::id() as i32));
        let (mut stream, _) = listener.accept().unwrap();
        let mut message = String::new();
        stream.read_to_string(&mut message).unwrap();
        assert_eq!(parse_request(&message), None);
        // At login it leaves the running copy alone.
        assert!(matches!(
            claim_in(&dir, Duration::ZERO, None),
            Ok(Start::Running {
                asked_to_show: false
            })
        ));
        // A copy that is closing: the new one waits for it, then takes over.
        let waiting = std::thread::spawn({
            let dir = dir.clone();
            move || claim_in(&dir, Duration::from_secs(5), Some(SHOW))
        });
        std::thread::sleep(Duration::from_millis(300));
        drop(listener);
        drop(lock);
        assert!(matches!(waiting.join().unwrap(), Ok(Start::First)));
        assert_eq!(holder_in(&dir.join("nowhere")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_start_while_the_old_copy_closes_isnt_lost() {
        let dir = std::env::temp_dir().join(format!("instance-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let lock = File::create(dir.join("instance.lock")).unwrap();
        assert!(try_lock(&lock));
        let listener = UnixListener::bind(dir.join("instance.sock")).unwrap();
        close_socket(&listener, &dir.join("instance.sock"));
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            drop(listener);
            drop(lock);
        });
        let got = claim_in(&dir, Duration::ZERO, Some(SHOW));
        let said = match &got {
            Ok(Start::First) => "it is the only copy now".to_string(),
            Ok(Start::Running { asked_to_show }) => format!("running, asked {asked_to_show}"),
            Err(e) => e.clone(),
        };
        ending.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(matches!(got, Ok(Start::First)), "{said}");
    }

    /// The old copy closes for an update, whose new copy takes over.
    #[test]
    fn a_browser_asked_for_during_an_updates_restart_reaches_the_new_copy() {
        let dir = std::env::temp_dir().join(format!("restart-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let socket = dir.join("instance.sock");
        let lock = File::create(dir.join("instance.lock")).unwrap();
        assert!(try_lock(&lock));
        let listener = UnixListener::bind(&socket).unwrap();
        close_socket(&listener, &socket);
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(listener);
            drop(lock);
        });
        let new = std::thread::spawn({
            let dir = dir.clone();
            move || {
                let lock = File::create(dir.join("instance.lock")).unwrap();
                while !try_lock(&lock) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = fs::remove_file(dir.join("instance.sock"));
                let listener = UnixListener::bind(dir.join("instance.sock")).unwrap();
                listener.set_nonblocking(true).unwrap();
                let until = Instant::now() + Duration::from_secs(3);
                while Instant::now() < until {
                    if let Ok((mut stream, _)) = listener.accept() {
                        let mut text = String::new();
                        stream.set_nonblocking(false).unwrap();
                        stream.read_to_string(&mut text).unwrap();
                        return Some(text);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                None
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        let got = claim_in(&dir, Duration::ZERO, Some(b"browser\tzen\n"));
        assert!(matches!(
            got,
            Ok(Start::Running {
                asked_to_show: true
            })
        ));
        ending.join().unwrap();
        let heard = new.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(heard.as_deref(), Some("browser\tzen\n"));
    }
}
