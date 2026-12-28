//! Logins recorded in `/var/log/wtmp`, including ones already over.
//!
//! logind's list of sessions only shows logins that are still open, so an
//! automated SSH login that runs one command and leaves within a second can
//! be gone before anyone looks. The login system also appends every login to
//! `/var/log/wtmp`, which stays readable after the session ends. Sauron
//! watches that file grow and reports each new remote login, however short.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub const WTMP: &str = "/var/log/wtmp";

/// One `struct utmp` record on Linux x86_64.
const RECORD: usize = 384;
/// `ut_type` of a login.
const USER_PROCESS: i16 = 7;

/// A login, as the login system recorded it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    /// The terminal: `pts/0` for SSH, `tty7` for the desktop.
    pub line: String,
    /// Where it came from: an address or name for remote logins, `:0` for
    /// the local display, empty for a local console.
    pub host: String,
    /// Seconds since 1970.
    pub time: i64,
    /// `host` is another display of this computer (a nested or second
    /// desktop), as far as [`shown_here`] can tell, not somewhere else.
    pub here: bool,
    /// A pane of this account's own tmux, which tmux records as a login
    /// though nobody signed in: logged, not alerted.
    pub own_tmux: bool,
}

/// The display number of a display name (`:0` → 0, `:1.0` → 1), as
/// opposed to an IPv6 address such as `::1`, which also starts with a colon.
fn display_number(host: &str) -> Option<u32> {
    let rest = host.strip_prefix(':')?;
    let (display, screen) = rest.split_once('.').unwrap_or((rest, "0"));
    (digits(display) && digits(screen))
        .then(|| display.parse().ok())
        .flatten()
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The process ID in the host tmux gives a pane: `tmux(1234).%0`.
fn tmux_pid(host: &str) -> Option<u32> {
    let (pid, pane) = host.strip_prefix("tmux(")?.split_once(").%")?;
    (digits(pid) && digits(pane))
        .then(|| pid.parse().ok())
        .flatten()
}

/// Whether `pid` is a tmux this account is running now. A host name could be
/// made up, so one that is gone, or can't be checked, counts as no.
fn runs_tmux(pid: u32) -> bool {
    let dir = format!("/proc/{pid}");
    // SAFETY: only reads this process's user.
    let own = std::fs::metadata(&dir).is_ok_and(|m| m.uid() == unsafe { libc::getuid() });
    // "(deleted)" once an update has replaced the file.
    own && std::fs::read_link(format!("{dir}/exe")).is_ok_and(|exe| {
        exe.file_name()
            .is_some_and(|name| name == "tmux" || name == "tmux (deleted)")
    })
}

/// This computer's own screen, the one Sauron runs on (`$DISPLAY`).
fn local_display() -> u32 {
    std::env::var("DISPLAY")
        .ok()
        .and_then(|d| d.rsplit_once(':').map(|(_, n)| format!(":{n}")))
        .and_then(|d| display_number(&d))
        .unwrap_or(0)
}

/// The programs that show a display on this computer. Others, such as Xvnc,
/// give theirs to whoever connects, so a login there stays a remote one.
const SHOWS_HERE: [&str; 5] = ["Xorg", "Xwayland", "Xephyr", "gnome-shell", "kwin_wayland"];

/// Whether display `n` is run by this account or by root, with a program
/// that shows it on this computer. Anything unsure counts as no.
fn shown_here(n: u32) -> bool {
    let Some(who) = display_owner(n) else {
        return false;
    };
    // SAFETY: only reads this process's user.
    if who.uid != 0 && who.uid != unsafe { libc::getuid() } {
        return false;
    }
    let read = |what: &str| std::fs::read(format!("/proc/{}/{what}", who.pid)).unwrap_or_default();
    server_shows_here(
        String::from_utf8_lossy(&read("comm")).trim(),
        &String::from_utf8_lossy(&read("cmdline")),
    )
}

/// The same, by the program's name and command line. An xrdp session runs a
/// plain Xorg, but for someone at another computer.
fn server_shows_here(comm: &str, cmdline: &str) -> bool {
    SHOWS_HERE.contains(&comm) && !cmdline.contains("xrdp")
}

/// Who listens for display `n`. Never waits: a display that doesn't take
/// the call at once must not hold up the next login.
fn display_owner(n: u32) -> Option<libc::ucred> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let path = format!("/tmp/.X11-unix/X{n}");
    // SAFETY: plain numbers, for which zero is valid.
    let mut to: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    to.sun_family = libc::AF_UNIX as libc::sa_family_t;
    // The longest display number leaves room for the ending zero.
    for (to, from) in to.sun_path.iter_mut().zip(path.bytes()) {
        *to = from as libc::c_char;
    }
    let kind = libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    // SAFETY: a plain system call.
    let fd = unsafe { libc::socket(libc::AF_UNIX, kind, 0) };
    if fd < 0 {
        return None;
    }
    // SAFETY: the descriptor was just made, and is owned here only.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let size = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
    // SAFETY: `to` is a whole address of `size` bytes.
    if unsafe { libc::connect(fd.as_raw_fd(), std::ptr::from_ref(&to).cast(), size) } != 0 {
        return None;
    }
    // SAFETY: plain numbers, for which zero is valid.
    let mut who: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the socket is open, and `who` has room for `len` bytes.
    let asked = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut who).cast(),
            &mut len,
        )
    };
    (asked == 0 && who.pid > 0).then_some(who)
}

impl Login {
    /// Whether this login should be reported: every login except your own
    /// at this computer's screen (`:0`). That includes anyone signing in from
    /// another computer, another account's terminal, and a login on a text
    /// console (Ctrl+Alt+F3, `tty3`) by anyone, you included.
    pub fn reportable(&self, own_user: &str) -> bool {
        self.reportable_on(own_user, local_display())
    }

    /// [`Self::reportable`] with this computer's display number given: a
    /// login on another display (an Xvnc or xrdp session, `:10`) is remote.
    fn reportable_on(&self, own_user: &str, local: u32) -> bool {
        let own_desktop = self.user == own_user && display_number(&self.host) == Some(local);
        !own_desktop
    }

    /// Whether this is a pane of the tmux this account runs: its own user,
    /// on a terminal window, from a tmux that is really there.
    fn is_own_tmux(&self, own_user: &str) -> bool {
        self.user == own_user
            && self.line.strip_prefix("pts/").is_some_and(digits)
            && tmux_pid(&self.host).is_some_and(runs_tmux)
    }

    /// In words, for the alert.
    pub fn describe(&self, own_user: &str) -> String {
        let who = if self.user == own_user {
            "your account".to_string()
        } else {
            self.user.clone()
        };
        let from = if self.host.is_empty() {
            String::new()
        } else if self.here {
            format!(" on another display of this computer ({}),", self.host)
        } else {
            format!(" from {}", self.host)
        };
        let when = clock(self.time);
        format!("{who} signed in{from} on {} at {when}", self.line)
    }
}

/// Local time of day, `HH:MM:SS`.
fn clock(time: i64) -> String {
    let t = time as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r fills the given struct from a valid time value.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return "an unknown time".into();
    }
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// Text in a fixed-size record field: up to the first zero byte, without
/// control characters, which a remote name could otherwise smuggle in.
fn field(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end])
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

/// The logins among whole records in `data`.
pub fn parse(data: &[u8]) -> Vec<Login> {
    data.as_chunks::<RECORD>()
        .0
        .iter()
        .filter(|r| i16::from_le_bytes([r[0], r[1]]) == USER_PROCESS)
        .map(|r| Login {
            line: field(&r[8..40]),
            user: field(&r[44..76]),
            host: field(&r[76..332]),
            time: i64::from(i32::from_le_bytes([r[340], r[341], r[342], r[343]])),
            here: false,
            own_tmux: false,
        })
        .filter(|l| !l.user.is_empty())
        .collect()
}

/// Follows the end of a wtmp file: each read returns the logins appended
/// since the last one. It starts at the end, so logins from before Sauron
/// started aren't reported again.
pub struct Follower {
    path: std::path::PathBuf,
    /// (device, inode) of the file being followed, to notice rotation.
    id: Option<(u64, u64)>,
    offset: u64,
}

impl Follower {
    pub fn new(path: &Path) -> Self {
        let meta = std::fs::metadata(path).ok();
        Self {
            path: path.to_owned(),
            id: meta.as_ref().map(|m| (m.dev(), m.ino())),
            // Only whole records count.
            offset: meta.map_or(0, |m| m.len() - m.len() % RECORD as u64),
        }
    }

    pub fn read(&mut self) -> Vec<Login> {
        let Ok(mut file) = File::open(&self.path) else {
            return Vec::new();
        };
        let Ok(meta) = file.metadata() else {
            return Vec::new();
        };
        // A new file (rotated) or a shorter one (cleared): start at its top.
        let id = Some((meta.dev(), meta.ino()));
        if id != self.id || meta.len() < self.offset {
            self.id = id;
            self.offset = 0;
        }
        let whole = meta.len() - meta.len() % RECORD as u64;
        if whole <= self.offset || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut data = Vec::new();
        // At most 1 MiB at a time; the rest is read next time.
        let wanted = (whole - self.offset).min(1 << 20);
        let wanted = wanted - wanted % RECORD as u64;
        if file.take(wanted).read_to_end(&mut data).is_err() {
            return Vec::new();
        }
        let whole_read = data.len() - data.len() % RECORD;
        self.offset += whole_read as u64;
        parse(&data[..whole_read])
    }
}

/// This account's user name, as wtmp records it.
pub fn own_user() -> String {
    let uid = unsafe { libc::getuid() };
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes into the given struct and buffer only.
    let rc = unsafe { libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut found) };
    if rc == 0 && !found.is_null() {
        // SAFETY: pw_name points into `buf`, a NUL-terminated string.
        let name = unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) };
        return name.to_string_lossy().into_owned();
    }
    std::env::var("USER").unwrap_or_default()
}

/// Stops [`watch`] when dropped.
pub struct Watcher {
    stop: Arc<AtomicBool>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Report each new reportable login through `send`, from a background
/// thread, until the returned [`Watcher`] is dropped. The file is watched
/// with inotify, so a login is seen the moment it's recorded; a check every
/// two seconds covers rotation and anything inotify misses.
pub fn watch(own_user: String, send: impl Fn(Login) + Send + 'static) -> Result<Watcher, String> {
    let path = Path::new(WTMP);
    File::open(path).map_err(|e| format!("Can't read {WTMP}: {e}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    std::thread::Builder::new()
        .name("sauron-logins".into())
        .spawn(move || {
            let mut follower = Follower::new(path);
            // SAFETY: plain system calls; the descriptor is closed below.
            let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
            let c_path = std::ffi::CString::new(WTMP).expect("no zero byte");
            if fd >= 0 {
                unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), libc::IN_MODIFY) };
            }
            let mut buffer = [0u8; 4096];
            while !stopped.load(Ordering::Acquire) {
                for mut login in follower.read() {
                    if login.reportable(&own_user) {
                        // Asked now: the display or tmux may be gone in a moment.
                        login.here = display_number(&login.host).is_some_and(shown_here);
                        login.own_tmux = login.is_own_tmux(&own_user);
                        send(login);
                    }
                }
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one valid pollfd (or none when fd < 0: just waits).
                unsafe { libc::poll(&mut pfd, u64::from(fd >= 0), 2000) };
                if fd >= 0 {
                    // Drain the events; their content doesn't matter.
                    unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                    // After rotation, watch the new file.
                    unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), libc::IN_MODIFY) };
                }
            }
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Watcher { stop })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: i16, line: &str, user: &str, host: &str, time: i32) -> Vec<u8> {
        let mut r = vec![0u8; RECORD];
        r[0..2].copy_from_slice(&kind.to_le_bytes());
        r[8..8 + line.len()].copy_from_slice(line.as_bytes());
        r[44..44 + user.len()].copy_from_slice(user.as_bytes());
        r[76..76 + host.len()].copy_from_slice(host.as_bytes());
        r[340..344].copy_from_slice(&time.to_le_bytes());
        r
    }

    #[test]
    fn reads_logins_and_skips_other_records() {
        let mut data = record(2, "~", "reboot", "6.8.0", 1);
        data.extend(record(
            USER_PROCESS,
            "pts/0",
            "bocal",
            "10.23.1.3",
            1_795_000_000,
        ));
        data.extend(record(8, "pts/0", "", "", 1_795_000_001)); // logout
        data.extend(record(USER_PROCESS, "tty7", "me", ":0", 1_795_000_002));
        data.extend(vec![1; 100]); // a record still being written
        let logins = parse(&data);
        assert_eq!(logins.len(), 2);
        assert_eq!(logins[0].user, "bocal");
        assert_eq!(logins[0].host, "10.23.1.3");
        assert_eq!(logins[0].line, "pts/0");
    }

    #[test]
    fn remote_and_foreign_terminal_logins_are_reported() {
        let login = |user: &str, line: &str, host: &str| Login {
            user: user.into(),
            line: line.into(),
            host: host.into(),
            time: 0,
            here: false,
            own_tmux: false,
        };
        // An administrator's SSH login, however short.
        assert!(login("bocal", "pts/0", "10.23.1.3").reportable_on("me", 0));
        // Your own account from elsewhere.
        assert!(login("me", "pts/1", "10.1.2.3").reportable_on("me", 0));
        // Another account on a terminal of this computer.
        assert!(login("root", "pts/2", "").reportable_on("me", 0));
        // A text console login (Ctrl+Alt+F3), by anyone.
        assert!(login("root", "tty3", "").reportable_on("me", 0));
        assert!(login("me", "tty3", "").reportable_on("me", 0));
        // Another account at the screen.
        assert!(login("other", "tty7", ":0").reportable_on("me", 0));
        // Only your own login at this computer's screen isn't reported.
        assert!(!login("me", "tty7", ":0").reportable_on("me", 0));
        assert!(!login("me", "tty7", ":0.0").reportable_on("me", 0));
        assert!(!login("me", "tty2", ":1").reportable_on("me", 1));
        // Another display (Xvnc, xrdp) is a remote session.
        assert!(login("me", "", ":10").reportable_on("me", 0));
        // An IPv6 address starts with a colon too, but is another computer
        // (or this one, over SSH).
        assert!(login("me", "pts/3", "::1").reportable_on("me", 0));
        assert!(login("me", "pts/3", "::ffff:10.1.2.3").reportable_on("me", 0));
        let text = login("bocal", "pts/0", "10.23.1.3").describe("me");
        assert!(
            text.starts_with("bocal signed in from 10.23.1.3 on pts/0 at "),
            "{text}"
        );
        // A second desktop on this computer isn't somewhere else.
        let mut second = login("me", "pts/5", ":3");
        assert!(second.reportable_on("me", 0));
        assert!(second.describe("me").contains("signed in from :3 on pts/5"));
        second.here = true;
        let text = second.describe("me");
        assert!(
            text.starts_with(
                "your account signed in on another display of this computer (:3), on pts/5 at "
            ),
            "{text}"
        );
        // Control characters in a remote name are dropped.
        assert_eq!(field(b"evil\x1b[2J\0junk"), "evil[2J");
    }

    #[test]
    fn only_a_display_shown_on_this_computer_is_local() {
        assert!(server_shows_here("Xwayland", "/usr/bin/Xwayland\0:3"));
        assert!(server_shows_here("gnome-shell", "gnome-shell\0--wayland"));
        assert!(!server_shows_here("Xvnc", "Xvnc\0:3"));
        assert!(!server_shows_here("Xtigervnc", "/usr/bin/Xtigervnc\0:3"));
        let xrdp = "/usr/lib/xorg/Xorg\0:10\0-config\0xrdp/xorg.conf";
        assert!(!server_shows_here("Xorg", xrdp));
        // Nobody there: unsure, so not local.
        assert!(!shown_here(u32::MAX));
    }

    #[test]
    fn a_pane_counts_as_your_own_only_from_a_tmux_you_run_now() {
        use std::os::unix::process::CommandExt;
        assert_eq!(tmux_pid("tmux(1234).%0"), Some(1234));
        for host in [
            "tmux(1234).%",
            "tmux(1234)",
            "tmux().%0",
            "tmux(+12).%0",
            "tmux(1234).%0.example.org",
            "xtmux(1234).%0",
            "10.1.2.3",
            "",
        ] {
            assert_eq!(tmux_pid(host), None, "{host}");
        }
        // Stands in for tmux: only the program's file name counts.
        let dir = std::env::temp_dir().join(format!("sauron-tmux-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy("/usr/bin/sleep", dir.join("tmux")).unwrap();
        let start = || {
            std::process::Command::new(dir.join("tmux"))
                .arg0("sleep")
                .arg("60")
                .spawn()
        };
        let mut tries = 0;
        let mut tmux = loop {
            match start() {
                // Another test starting a program still holds the copy open.
                Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                other => break other.unwrap(),
            }
        };
        let pane = |user: &str, line: &str, pid: u32| {
            Login {
                user: user.into(),
                line: line.into(),
                host: format!("tmux({pid}).%0"),
                time: 0,
                here: false,
                own_tmux: false,
            }
            .is_own_tmux("me")
        };
        // Just started, on a busy PC, it may not show as this account's yet.
        let own = (0..50).any(|_| {
            pane("me", "pts/3", tmux.id()) || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                false
            }
        });
        let other_user = pane("other", "pts/3", tmux.id());
        let console = pane("me", "tty3", tmux.id());
        let other_program = pane("me", "pts/3", std::process::id());
        tmux.kill().unwrap();
        tmux.wait().unwrap();
        let gone = pane("me", "pts/3", tmux.id());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(own);
        assert!(!other_user && !console && !other_program && !gone);
    }

    #[test]
    fn follows_new_logins_only_and_notices_rotation() {
        let dir = std::env::temp_dir().join(format!("bc-wtmp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wtmp");
        std::fs::write(&path, record(USER_PROCESS, "pts/0", "old", "1.1.1.1", 1)).unwrap();
        let mut follower = Follower::new(&path);
        assert!(follower.read().is_empty(), "history isn't reported");
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        use std::io::Write;
        f.write_all(&record(USER_PROCESS, "pts/1", "bocal", "10.23.1.3", 2))
            .unwrap();
        // Half of the next record: not read until it's whole.
        let next = record(USER_PROCESS, "pts/2", "root", "10.0.0.9", 3);
        f.write_all(&next[..100]).unwrap();
        let found = follower.read();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].user, "bocal");
        f.write_all(&next[100..]).unwrap();
        assert_eq!(follower.read()[0].user, "root");
        assert!(follower.read().is_empty());
        // Rotated: a new file is read from its start.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, record(USER_PROCESS, "pts/3", "new", "10.9.9.9", 4)).unwrap();
        assert_eq!(follower.read()[0].user, "new");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
