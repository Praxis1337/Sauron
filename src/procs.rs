//! Find screen-sharing and classroom-monitoring programs running on this machine.
//!
//! Any account can normally list every process in /proc, including ones started
//! by root or an administrator. When /proc is mounted with `hidepid`, other
//! users' processes are invisible and the scan reports limited coverage.
//!
//! Programs that grab the screen themselves on X11 (Discord, Zoom, OBS, browsers,
//! ffmpeg, x11vnc…) are found by what they do rather than their name: they hand
//! the X server a shared-memory buffer exactly one screen or monitor in size and
//! have it copy the screen into it. Those buffers are listed in
//! /proc/sysvipc/shm, which every account can read, even with `hidepid`.
use std::{fs, os::unix::fs::MetadataExt, path::Path};

/// A running program known to share or watch the screen.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sharer {
    pub pid: u32,
    pub uid: u32,
    pub program: String,
    pub tool: &'static str,
}

impl Sharer {
    pub fn detail(&self) -> String {
        format!(
            "{} is running ({}, pid {}, uid {})",
            self.tool, self.program, self.pid, self.uid
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub found: Vec<Sharer>,
    /// Other users' processes are hidden from this account.
    pub hidden: bool,
}

/// Executable names, matched exactly against the program's base name.
const KNOWN: &[(&str, &str)] = &[
    ("x11vnc", "x11vnc VNC server"),
    ("Xvnc", "VNC server"),
    ("Xtigervnc", "VNC server"),
    ("Xtightvnc", "VNC server"),
    ("Xvnc-core", "RealVNC server"),
    ("vncserver-x11-core", "RealVNC server"),
    ("vncserver-x11-c", "RealVNC server"), // the kernel's 15-byte command name
    ("x0vncserver", "VNC server"),
    ("x0tigervncserver", "VNC server"),
    ("vncserver", "VNC server"),
    ("wayvnc", "wayvnc VNC server"),
    ("vino-server", "GNOME screen sharing (Vino)"),
    ("gnome-remote-desktop-daemon", "GNOME Remote Desktop"),
    ("krfb", "KDE desktop sharing"),
    ("krdp", "KDE remote desktop"),
    ("xrdp", "xrdp"),
    ("xrdp-sesman", "xrdp"),
    ("veyon-server", "Veyon"),
    ("veyon-worker", "Veyon"),
    ("epoptes-client", "Epoptes"),
    ("italc", "iTALC"),
    ("teamviewerd", "TeamViewer"),
    ("TeamViewer", "TeamViewer"),
    ("anydesk", "AnyDesk"),
    ("rustdesk", "RustDesk"),
    ("nxserver.bin", "NoMachine"),
    ("nxnode.bin", "NoMachine"),
    ("nxd", "NoMachine"),
    ("chrome-remote-desktop-host", "Chrome Remote Desktop"),
    ("remoting_me2me_host", "Chrome Remote Desktop"),
    // These read the screen straight from the graphics hardware or the
    // framebuffer, bypassing the X server (usually as root), so the
    // screenshot watcher can't see them.
    ("fbgrab", DIRECT),
    ("fbcat", DIRECT),
    ("fbdump", DIRECT),
    ("fbshot", DIRECT),
    ("kmsvnc", DIRECT),
    ("gpu-screen-recorder", DIRECT),
    ("gpu-screen-reco", DIRECT), // the kernel's 15-byte command name
    ("gsr-kms-server", DIRECT),
    ("framebuffer-vncserver", DIRECT),
    ("framebuffer-vnc", DIRECT),
];

const DIRECT: &str = "Direct screen capture";

/// Whether a command line asks for the screen straight from the hardware:
/// ffmpeg's `kmsgrab` or `fbdev` input, GStreamer's `kmssrc`, or a
/// framebuffer device such as `/dev/fb0` (`cat /dev/fb0`).
fn reads_screen_directly(args: &[&[u8]]) -> bool {
    args.iter().any(|arg| {
        let device = arg
            .strip_prefix(b"/dev/fb")
            .is_some_and(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit));
        device || *arg == b"kmsgrab" || *arg == b"fbdev" || arg.starts_with(b"kmssrc")
    })
}

/// Interpreters whose first argument names the real program (e.g. `sh epoptes-client`).
const INTERPRETERS: &[&str] = &["sh", "bash", "dash", "python", "python3", "perl"];

fn base(arg: &[u8]) -> &str {
    let name = arg.rsplit(|&b| b == b'/').next().unwrap_or(arg);
    std::str::from_utf8(name).unwrap_or("")
}

fn known(name: &str) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|(program, _)| *program == name)
        .map(|(_, tool)| *tool)
}

/// The names a process is identified by: its program, a script run by an
/// interpreter, and the kernel's (15-byte) command name.
pub(crate) fn identify(cmdline: &[u8], comm: &str) -> Option<(String, &'static str)> {
    let all: Vec<&[u8]> = cmdline
        .split(|&b| b == 0)
        .filter(|a| !a.is_empty())
        .collect();
    let mut args = all.iter().copied();
    let first = args.next().map(base).unwrap_or("");
    let mut names = vec![first];
    if INTERPRETERS.contains(&first) {
        if let Some(script) = args.find(|a| !a.starts_with(b"-")) {
            names.push(base(script));
        }
    }
    let comm = comm.trim_end();
    names.push(comm);
    names
        .into_iter()
        .find_map(|name| known(name).map(|tool| (name.to_owned(), tool)))
        .or_else(|| {
            let name = if first.is_empty() { comm } else { first };
            (all.len() > 1 && reads_screen_directly(&all[1..])).then(|| (name.to_owned(), DIRECT))
        })
}

/// True when the /proc mount hides other users' processes.
pub(crate) fn hides_pids(mountinfo: &str) -> bool {
    mountinfo.lines().any(|line| {
        let mount_point = line.split_ascii_whitespace().nth(4);
        let Some((_, tail)) = line.split_once(" - ") else {
            return false;
        };
        let mut fields = tail.split_ascii_whitespace();
        mount_point == Some("/proc")
            && fields.next() == Some("proc")
            && fields.nth(1).is_some_and(|options| {
                options.split(',').any(|o| {
                    matches!(
                        o,
                        "hidepid=1" | "hidepid=2" | "hidepid=invisible" | "hidepid=noaccess"
                    )
                })
            })
    })
}

// The only failure is /proc being unreadable; callers only need to know that.
#[allow(clippy::result_unit_err)]
pub fn scan() -> Result<Scan, ()> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut scan = scan_root(Path::new("/proc"), &mountinfo)?;
    let table = fs::read_to_string("/proc/sysvipc/shm").unwrap_or_default();
    let frames = frame_sizes(&screen_sizes());
    scan.found
        .extend(captures(&table, &frames, std::process::id(), |pid| {
            fs::read_to_string(format!("/proc/{pid}/comm"))
                .ok()
                .map(|c| c.trim_end().to_owned())
        }));
    scan.found.sort();
    scan.found.dedup();
    Ok(scan)
}

/// The kernel's mark on its own threads (`PF_KTHREAD`), in the flags of
/// /proc/<pid>/stat. No program can set it on itself.
const KERNEL_THREAD: u64 = 0x0020_0000;

/// Whether a /proc/<pid>/stat is one of the kernel's own threads. Such a
/// thread never becomes a program, whatever its name.
pub(crate) fn kernel_thread(stat: &str) -> bool {
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(6))
        .and_then(|flags| flags.parse::<u64>().ok())
        .is_some_and(|flags| flags & KERNEL_THREAD != 0)
}

/// The kernel's own threads, about half of what /proc lists: the scans that
/// run each second read them once instead of every time.
#[derive(Default)]
pub(crate) struct KernelThreads {
    seen: std::collections::HashSet<u32>,
    /// When they're all looked at again: a program could get the number of
    /// one that ended between two scans.
    again: Option<std::time::Instant>,
}

impl KernelThreads {
    const AGAIN: std::time::Duration = std::time::Duration::from_secs(30);

    /// A new scan, of the processes in `alive`.
    pub(crate) fn scan(&mut self, alive: &std::collections::HashSet<u32>) {
        let now = std::time::Instant::now();
        if self.again.is_none_or(|at| now >= at) {
            self.seen.clear();
            self.again = Some(now + Self::AGAIN);
        }
        self.seen.retain(|pid| alive.contains(pid));
    }

    pub(crate) fn has(&self, pid: u32) -> bool {
        self.seen.contains(&pid)
    }

    /// Remembers `pid` when its `stat` says it's one.
    pub(crate) fn note(&mut self, pid: u32, stat: &str) -> bool {
        let is = kernel_thread(stat);
        if is {
            self.seen.insert(pid);
        }
        is
    }

    /// The same for one whose command line is empty, as theirs always is.
    pub(crate) fn look(&mut self, root: &Path, pid: u32) {
        if let Ok(stat) = fs::read_to_string(root.join(pid.to_string()).join("stat")) {
            self.note(pid, &stat);
        }
    }
}

/// How often [`Scanner`] re-reads every process, not just new ones: a
/// running process can start a different program.
const FULL: std::time::Duration = std::time::Duration::from_secs(2);
/// How long [`Scanner`] keeps the screen sizes before asking X again.
const SCREENS: std::time::Duration = std::time::Duration::from_secs(5);

/// Scans again and again, cheaply enough to run every fraction of a second:
/// each pass lists the process numbers and reads only processes it hasn't
/// seen; every [`FULL`] it re-reads them all. The screen sizes are asked of
/// the X server only every [`SCREENS`].
pub struct Scanner {
    known: std::collections::HashMap<u32, Option<Sharer>>,
    kernel: KernelThreads,
    next_full: std::time::Instant,
    frames: Vec<u64>,
    next_screens: std::time::Instant,
    hidden: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        let now = std::time::Instant::now();
        Self {
            known: Default::default(),
            kernel: Default::default(),
            next_full: now,
            frames: Vec::new(),
            next_screens: now,
            hidden: false,
        }
    }
}

impl Scanner {
    // The only failure is /proc being unreadable; callers only need to know that.
    #[allow(clippy::result_unit_err)]
    pub fn scan(&mut self) -> Result<Scan, ()> {
        self.scan_root(
            Path::new("/proc"),
            "/proc/self/mountinfo",
            "/proc/sysvipc/shm",
        )
    }

    fn scan_root(&mut self, root: &Path, mountinfo: &str, shm: &str) -> Result<Scan, ()> {
        let now = std::time::Instant::now();
        let full = now >= self.next_full;
        if full {
            self.next_full = now + FULL;
            self.hidden = hides_pids(&fs::read_to_string(mountinfo).unwrap_or_default());
        }
        let current = pids(root)?;
        let alive: std::collections::HashSet<u32> = current.iter().copied().collect();
        self.known.retain(|pid, _| alive.contains(pid));
        self.kernel.scan(&alive);
        for pid in current {
            if self.kernel.has(pid) {
                continue;
            }
            if full || !self.known.contains_key(&pid) {
                let (sharer, no_words) = look_at(root, pid);
                if no_words {
                    self.kernel.look(root, pid);
                }
                self.known.insert(pid, sharer);
            }
        }
        if now >= self.next_screens {
            self.next_screens = now + SCREENS;
            self.frames = frame_sizes(&screen_sizes());
        }
        let table = fs::read_to_string(shm).unwrap_or_default();
        let mut found: Vec<Sharer> = self.known.values().flatten().cloned().collect();
        found.extend(captures(&table, &self.frames, std::process::id(), |pid| {
            fs::read_to_string(root.join(pid.to_string()).join("comm"))
                .ok()
                .map(|c| c.trim_end().to_owned())
        }));
        found.sort();
        found.dedup();
        Ok(Scan {
            found,
            hidden: self.hidden,
        })
    }
}

const CAPTURE: &str = "Screen capture";

/// X servers that attach to a capturing program's buffer.
const X_SERVERS: &[&str] = &["Xorg", "X", "Xwayland", "Xvfb", "Xtigervnc", "Xvnc"];

/// Width and height of the whole X screen and of each monitor, when an X
/// display is reachable. Empty otherwise (for example on a pure Wayland session).
fn screen_sizes() -> Vec<(u32, u32)> {
    use x11rb::{
        connection::Connection, protocol::randr::ConnectionExt as _,
        rust_connection::RustConnection,
    };
    let Ok((conn, screen)) = RustConnection::connect(None) else {
        return Vec::new();
    };
    let Some(root) = conn.setup().roots.get(screen) else {
        return Vec::new();
    };
    let mut sizes = vec![(
        u32::from(root.width_in_pixels),
        u32::from(root.height_in_pixels),
    )];
    if let Ok(Ok(reply)) = conn.randr_get_monitors(root.root, true).map(|c| c.reply()) {
        sizes.extend(
            reply
                .monitors
                .iter()
                .map(|m| (u32::from(m.width), u32::from(m.height))),
        );
    }
    sizes
}

/// Byte sizes of one 32-bit frame of each screen size.
fn frame_sizes(screens: &[(u32, u32)]) -> Vec<u64> {
    let mut sizes: Vec<u64> = screens
        .iter()
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| u64::from(*w) * u64::from(*h) * 4)
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    sizes
}

/// Programs holding a screen-sized buffer that the X server is attached to.
/// `comm` names a process, or returns `None` when it is hidden or gone.
fn captures(
    table: &str,
    frames: &[u64],
    own_pid: u32,
    comm: impl Fn(u32) -> Option<String>,
) -> Vec<Sharer> {
    if frames.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for line in table.lines().skip(1) {
        // key shmid perms size cpid lpid nattch uid gid cuid ...
        let fields: Vec<&str> = line.split_whitespace().collect();
        let number = |i: usize| fields.get(i).and_then(|f| f.parse::<u64>().ok());
        let (Some(size), Some(cpid), Some(lpid), Some(nattch), Some(cuid)) =
            (number(3), number(4), number(5), number(6), number(9))
        else {
            continue;
        };
        let (Ok(cpid), Ok(lpid), Ok(cuid)) = (
            u32::try_from(cpid),
            u32::try_from(lpid),
            u32::try_from(cuid),
        ) else {
            continue;
        };
        if !frames.contains(&size) || nattch < 2 || cpid == lpid || cpid == own_pid {
            continue;
        }
        let creator = comm(cpid);
        // The X server never captures into its own buffer.
        if creator.as_deref().is_some_and(|c| X_SERVERS.contains(&c)) {
            continue;
        }
        // The last process to attach must be the X server. If it is hidden
        // from this account (hidepid), a second attachment is still telling.
        match comm(lpid) {
            Some(last) if !X_SERVERS.contains(&last.as_str()) => continue,
            _ => (),
        }
        found.push(Sharer {
            pid: cpid,
            uid: cuid,
            program: creator.unwrap_or_else(|| "a hidden program".into()),
            tool: CAPTURE,
        });
    }
    found.sort();
    found.dedup();
    found
}

/// The process numbers in a /proc tree.
pub(crate) fn pids(root: &Path) -> Result<Vec<u32>, ()> {
    Ok(fs::read_dir(root)
        .map_err(|_| ())?
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.parse().ok()))
        .collect())
}

/// What the process `pid` is, if it shares or watches the screen. Processes
/// can exit between listing and reading; those are skipped quietly.
fn sharer_at(root: &Path, pid: u32) -> Option<Sharer> {
    look_at(root, pid).0
}

/// The same, and whether its command line is empty.
fn look_at(root: &Path, pid: u32) -> (Option<Sharer>, bool) {
    let dir = root.join(pid.to_string());
    let cmdline = fs::read(dir.join("cmdline")).unwrap_or_default();
    let comm = fs::read_to_string(dir.join("comm")).unwrap_or_default();
    let sharer = identify(&cmdline, &comm).and_then(|(program, tool)| {
        Some(Sharer {
            pid,
            uid: fs::metadata(&dir).ok()?.uid(),
            program,
            tool,
        })
    });
    (sharer, cmdline.is_empty())
}

#[allow(clippy::result_unit_err)]
pub fn scan_root(root: &Path, mountinfo: &str) -> Result<Scan, ()> {
    let mut found: Vec<Sharer> = pids(root)?
        .into_iter()
        .filter_map(|pid| sharer_at(root, pid))
        .collect();
    found.sort();
    Ok(Scan {
        found,
        hidden: hides_pids(mountinfo),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_programs_scripts_and_truncated_names() {
        assert_eq!(
            identify(b"/usr/bin/x11vnc\0-display\0:0\0", "x11vnc\n"),
            Some(("x11vnc".into(), "x11vnc VNC server"))
        );
        assert_eq!(
            identify(
                b"/bin/sh\0-e\0/usr/sbin/epoptes-client\0",
                "epoptes-client\n"
            ),
            Some(("epoptes-client".into(), "Epoptes"))
        );
        assert_eq!(
            identify(
                b"/usr/libexec/gnome-remote-desktop-daemon\0",
                "gnome-remote-de\n"
            ),
            Some(("gnome-remote-desktop-daemon".into(), "GNOME Remote Desktop"))
        );
        // Kernel threads have no command line; only the command name is checked.
        assert_eq!(
            identify(b"", "anydesk\n"),
            Some(("anydesk".into(), "AnyDesk"))
        );
    }

    #[test]
    fn finds_programs_reading_the_screen_directly() {
        let direct = |cmd: &[u8], comm: &str| identify(cmd, comm);
        assert_eq!(
            direct(
                b"/usr/bin/ffmpeg\0-f\0kmsgrab\0-i\0-\0out.mp4\0",
                "ffmpeg\n"
            ),
            Some(("ffmpeg".into(), DIRECT))
        );
        assert_eq!(
            direct(b"ffmpeg\0-f\0fbdev\0-i\0/dev/fb0\0shot.png\0", "ffmpeg\n"),
            Some(("ffmpeg".into(), DIRECT))
        );
        assert_eq!(
            direct(b"/bin/cat\0/dev/fb0\0", "cat\n"),
            Some(("cat".into(), DIRECT))
        );
        assert_eq!(
            direct(
                b"gst-launch-1.0\0kmssrc\0!\0videoconvert\0",
                "gst-launch-1.0\n"
            ),
            Some(("gst-launch-1.0".into(), DIRECT))
        );
        assert_eq!(
            direct(
                b"/usr/bin/gpu-screen-recorder\0-w\0screen\0",
                "gpu-screen-reco\n"
            ),
            Some(("gpu-screen-recorder".into(), DIRECT))
        );
        // Only the kernel name is known (no command line): still found.
        assert_eq!(direct(b"", "fbgrab\n"), Some(("fbgrab".into(), DIRECT)));
        // Mentions that aren't capture are left alone.
        assert_eq!(direct(b"/usr/bin/vim\0kmsgrab.txt\0", "vim\n"), None);
        assert_eq!(direct(b"/usr/bin/less\0/dev/fbcon\0", "less\n"), None);
        assert_eq!(direct(b"kmsgrab\0", "kmsgrab\n"), None);
        // ffmpeg grabbing through X is the screenshot watcher's job.
        assert_eq!(direct(b"ffmpeg\0-f\0x11grab\0-i\0:0\0", "ffmpeg\n"), None);
    }

    #[test]
    fn ignores_editors_and_viewers_that_only_mention_a_tool() {
        assert_eq!(identify(b"/usr/bin/vim\0x11vnc.conf\0", "vim\n"), None);
        assert_eq!(
            identify(b"/usr/bin/vncviewer\0host:1\0", "vncviewer\n"),
            None
        );
        assert_eq!(
            identify(b"/usr/bin/python3\0-m\0http.server\0", "python3\n"),
            None
        );
    }

    const SHM_HEADER: &str = "       key      shmid perms                  size  cpid  lpid nattch   uid   gid  cuid  cgid      atime      dtime      ctime                   rss                  swap\n";

    fn shm(size: u64, cpid: u32, lpid: u32, nattch: u32) -> String {
        format!("0 7 1600 {size} {cpid} {lpid} {nattch} 1000 1000 1000 1000 0 0 0 4096 0\n")
    }

    fn names(pid: u32) -> Option<String> {
        match pid {
            10 => Some("Xorg".into()),
            20 => Some("Discord".into()),
            30 => Some("claude-desktop".into()),
            _ => None,
        }
    }

    #[test]
    fn finds_screen_sized_buffers_shared_with_the_x_server() {
        let frames = frame_sizes(&[(1920, 1080), (1920, 1080), (1280, 1024)]);
        assert_eq!(frames, vec![1280 * 1024 * 4, 8_294_400]);
        // Discord sharing a 1920x1080 screen: what the live system showed.
        let table = format!("{SHM_HEADER}{}", shm(8_294_400, 20, 10, 2));
        let found = captures(&table, &frames, 99, names);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].detail(),
            "Screen capture is running (Discord, pid 20, uid 1000)"
        );
        // A second monitor's size counts too.
        assert_eq!(
            captures(
                &format!("{SHM_HEADER}{}", shm(1280 * 1024 * 4, 20, 10, 2)),
                &frames,
                99,
                names
            )
            .len(),
            1
        );
        // An admin's capture hidden by hidepid is still reported.
        let hidden = captures(
            &format!("{SHM_HEADER}{}", shm(8_294_400, 77, 78, 2)),
            &frames,
            99,
            names,
        );
        assert_eq!(hidden[0].program, "a hidden program");
    }

    #[test]
    fn ignores_ordinary_shared_memory() {
        let frames = frame_sizes(&[(1920, 1080)]);
        for row in [
            shm(524_288, 30, 10, 2),    // a window-sized drawing buffer
            shm(33_554_432, 30, 10, 2), // not a frame of this screen
            shm(8_294_400, 20, 20, 1),  // not shared with anyone yet
            shm(8_294_400, 20, 30, 2),  // shared with another app, not X
            shm(8_294_400, 10, 20, 2),  // created by the X server itself
            shm(8_294_400, 99, 10, 2),  // Sauron's own window
        ] {
            assert!(
                captures(&format!("{SHM_HEADER}{row}"), &frames, 99, names).is_empty(),
                "{row}"
            );
        }
        // Without a reachable X display nothing is guessed.
        assert!(captures(
            &format!("{SHM_HEADER}{}", shm(8_294_400, 20, 10, 2)),
            &[],
            99,
            names
        )
        .is_empty());
    }

    /// How long one full scan takes on this machine:
    /// `cargo test --release --lib scan_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "measures this machine"]
    fn scan_cost() {
        let start = std::time::Instant::now();
        for _ in 0..50 {
            scan().unwrap();
        }
        println!(
            "one scan: {:.1} ms",
            start.elapsed().as_secs_f64() * 1000. / 50.
        );
        let start = std::time::Instant::now();
        for _ in 0..50 {
            scan_root(Path::new("/proc"), "").unwrap();
        }
        println!(
            "process part: {:.1} ms",
            start.elapsed().as_secs_f64() * 1000. / 50.
        );
        println!("processes: {}", fs::read_dir("/proc").unwrap().count());
        let mut scanner = Scanner::default();
        scanner.scan().unwrap();
        let start = std::time::Instant::now();
        for _ in 0..200 {
            scanner.scan().unwrap();
        }
        println!(
            "fast pass (mostly quick, a full one every 2 s): {:.2} ms",
            start.elapsed().as_secs_f64() * 1000. / 200.
        );
    }

    /// Run while sharing the screen to check detection on real hardware:
    /// `cargo test live_capture_scan -- --ignored --nocapture`
    #[test]
    #[ignore = "reads this machine's processes and X display"]
    fn live_capture_scan() {
        println!("screens: {:?}", screen_sizes());
        for sharer in scan().unwrap().found {
            println!("{}", sharer.detail());
        }
    }

    #[test]
    fn the_fast_scanner_sees_new_programs_and_programs_that_change() {
        let root = std::env::temp_dir().join(format!("bc-scanner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let write = |pid: &str, cmd: &str, comm: &str| {
            fs::create_dir_all(root.join(pid)).unwrap();
            fs::write(root.join(pid).join("cmdline"), cmd).unwrap();
            fs::write(root.join(pid).join("comm"), comm).unwrap();
        };
        write("41", "/usr/bin/bash\0", "bash\n");
        let mut scanner = Scanner::default();
        let scan = |s: &mut Scanner| s.scan_root(&root, "/nonexistent", "/nonexistent").unwrap();
        assert!(scan(&mut scanner).found.is_empty());
        // A new process is read straight away.
        write("42", "/usr/bin/x11vnc\0", "x11vnc\n");
        assert_eq!(scan(&mut scanner).found[0].pid, 42);
        // One that turns into a screen sharer is found on the next full pass.
        write("41", "/usr/bin/anydesk\0", "anydesk\n");
        assert_eq!(scan(&mut scanner).found.len(), 1, "not re-read yet");
        scanner.next_full = std::time::Instant::now();
        assert_eq!(scan(&mut scanner).found.len(), 2);
        // Gone processes are dropped.
        fs::remove_dir_all(root.join("42")).unwrap();
        assert_eq!(scan(&mut scanner).found[0].pid, 41);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn detects_hidden_processes() {
        let open = "22 1 0:21 / /proc rw,nosuid shared:12 - proc proc rw\n";
        let hidden = "22 1 0:21 / /proc rw,nosuid shared:12 - proc proc rw,hidepid=invisible\n";
        let other = "30 1 0:40 / /mnt rw - proc proc rw,hidepid=2\n";
        assert!(!hides_pids(open));
        assert!(hides_pids(hidden));
        assert!(!hides_pids(other));
    }

    #[test]
    fn scans_a_proc_tree() {
        let root = std::env::temp_dir().join(format!(
            "bc-procs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        for (pid, cmd, comm) in [
            ("41", "/usr/bin/veyon-server\0", "veyon-server\n"),
            ("42", "/usr/bin/bash\0", "bash\n"),
        ] {
            fs::create_dir_all(root.join(pid)).unwrap();
            fs::write(root.join(pid).join("cmdline"), cmd).unwrap();
            fs::write(root.join(pid).join("comm"), comm).unwrap();
        }
        fs::create_dir_all(root.join("self")).unwrap();
        let scan = scan_root(&root, "").unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(scan.found.len(), 1);
        assert_eq!((scan.found[0].pid, scan.found[0].tool), (41, "Veyon"));
        assert!(!scan.hidden);
    }

    #[test]
    fn only_the_kernels_own_threads_are_skipped() {
        let root = crate::test_dir::TestDir::new("kernel_threads");
        let put = |pid: u32, comm: &str, cmdline: &str, flags: u64| {
            let dir = root.path.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
            fs::write(dir.join("cmdline"), cmdline).unwrap();
            fs::write(
                dir.join("stat"),
                format!("{pid} ({comm}) S 2 0 0 0 -1 {flags} 0"),
            )
            .unwrap();
        };
        put(10, "kworker/0:1", "", KERNEL_THREAD | 0x40);
        // Dressed up as one, name and empty command line, but not one.
        put(11, "kworker/0:2) S", "", 0x40_0000);
        let mut s = Scanner::default();
        let found = |s: &mut Scanner| {
            s.next_full = std::time::Instant::now();
            s.scan_root(&root.path, "/nonexistent", "/nonexistent")
                .unwrap()
                .found
                .len()
        };
        assert_eq!(found(&mut s), 0);
        assert!(s.kernel.has(10) && !s.kernel.has(11));
        put(11, "x11vnc", "x11vnc\0", 0x40_0000);
        assert_eq!(found(&mut s), 1);
        // One that ended, its number a program's at the next scan but one.
        fs::rename(root.path.join("10"), root.path.join("gone")).unwrap();
        assert_eq!(found(&mut s), 1);
        put(10, "x11vnc", "x11vnc\0", 0x40_0000);
        assert_eq!(found(&mut s), 2);
        // Even between two scans, it's found when all are looked at again.
        s.kernel.seen.insert(10);
        s.kernel.again = Some(std::time::Instant::now());
        assert_eq!(found(&mut s), 2);
        assert!(!s.kernel.has(10));
    }
}
