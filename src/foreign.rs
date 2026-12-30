//! Other accounts active on this computer: anyone else's process on a
//! terminal (an administrator's SSH shell, or a text console), and anyone else running a
//! tool that watches the screen, the keyboard, programs or the network.
//! Each is reported once, with its account, process ID, terminal and full
//! command line.
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

/// Tools that take screenshots, inject input, trace programs or capture
/// network traffic.
const TOOLS: &[&str] = &[
    "scrot",
    "import",
    "xwd",
    "xdotool",
    "xspy",
    "strace",
    "ltrace",
    "gdb",
    "tcpdump",
    "wireshark",
    "tshark",
    "gnome-screenshot",
];

/// Programs that run another one, named somewhere on their command line.
const THROUGH: &[&str] = &[
    "sh", "bash", "dash", "zsh", "sudo", "su", "doas", "pkexec", "env", "nohup", "timeout", "nice",
    "ionice", "setsid", "stdbuf", "xargs", "watch", "busybox", "ssh", "xvfb-run",
    // Their `import` is a word after them, never a process of its own.
    "gm", "magick",
];

/// Why a process is reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Another account's process on one of this computer's terminals.
    Terminal,
    /// Another account's non-interactive process spawned by `sshd` (no PTY).
    Ssh,
    /// Another account running this watching tool.
    Tool(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub user: String,
    pub uid: u32,
    pub pid: u32,
    /// `pts/3`, or `?` when the process has no terminal.
    pub tty: String,
    /// The full command line, as run.
    pub command: String,
    pub reason: Reason,
    /// Set when this is probably normal (the desktop's own console, the
    /// login screen): still reported, marked as a possible false positive.
    pub maybe_normal: Option<&'static str>,
    /// Accounts owning the processes it runs under, nearest first, each
    /// once: `root` running `sudo` from bocal's shell has `["bocal"]`.
    pub parents: Vec<String>,
}

impl Activity {
    /// For the alert: the command shortened so long hashes and tokens don't
    /// drown it.
    pub fn summary(&self) -> String {
        let command = readable(&self.command);
        let text = match &self.reason {
            Reason::Terminal => format!(
                "{} is active on terminal {} of this computer (pid {}): {command}",
                self.user, self.tty, self.pid
            ),
            Reason::Ssh => format!(
                "{} ran a command over SSH (pid {}): {command}",
                self.user, self.pid
            ),
            Reason::Tool(tool) => format!(
                "{} is running {tool} (pid {}, terminal {}): {command}",
                self.user, self.pid, self.tty
            ),
        };
        match self.maybe_normal {
            Some(why) => format!("{text}\nCould be a false positive: {why}."),
            None => text,
        }
    }

    /// Short summary without the full command line.
    pub fn audit(&self) -> String {
        let why = match &self.reason {
            Reason::Terminal => "process on a terminal".to_string(),
            Reason::Ssh => "SSH command".to_string(),
            Reason::Tool(tool) => format!("watching tool: {tool}"),
        };
        format!(
            "{why}; user={} uid={} pid={} tty={}",
            self.user, self.uid, self.pid, self.tty
        )
    }

    /// Full log line including the executed command (`cmd='...'`).
    pub fn record(&self) -> String {
        let why = match &self.reason {
            Reason::Terminal => "process on a terminal".to_string(),
            Reason::Ssh => "SSH command".to_string(),
            Reason::Tool(tool) => format!("watching tool: {tool}"),
        };
        let note = self
            .maybe_normal
            .map(|why| format!("; could be a false positive: {why}"))
            .unwrap_or_default();
        format!(
            "{why}; user={} uid={} pid={} tty={} cmd='{}'{note}",
            self.user, self.uid, self.pid, self.tty, self.command
        )
    }
}

/// A command line made readable: words over 40 characters (hashes, tokens,
/// encoded data) shortened to their start, and the whole kept under 400.
pub fn readable(command: &str) -> String {
    let mut out = String::new();
    for word in command.split(' ') {
        if !out.is_empty() {
            out.push(' ');
        }
        if word.chars().count() > 40 {
            out.extend(word.chars().take(16));
            out.push('…');
        } else {
            out.push_str(word);
        }
    }
    if out.chars().count() > 400 {
        out = out.chars().take(399).collect();
        out.push('…');
    }
    out
}

/// Whether `command` runs one of the watching tools: the tool's name as a
/// whole word, at the start or after `/` or a space, and followed by a space
/// or the end. ffmpeg counts when it reads the display (`:0`, `x11grab`).
pub fn watching_tool(command: &str) -> Option<&'static str> {
    let bytes = command.as_bytes();
    let starts_word = |at: usize| at == 0 || matches!(bytes[at - 1], b'/' | b' ');
    let ends_word = |at: usize| at == bytes.len() || bytes[at] == b' ';
    let words = |name: &str| {
        command
            .match_indices(name)
            .any(|(at, _)| starts_word(at) && ends_word(at + name.len()))
    };
    // Through another program (`sudo tcpdump`, `sh -c "…"`) any word can be
    // it; else only the program itself.
    let mut line = command.split(' ');
    let base = |word: &'_ str| word.rsplit('/').next().unwrap_or("").to_owned();
    let program = base(line.next().unwrap_or(""));
    let through = THROUGH.contains(&program.trim_start_matches('-'));
    // `python3 /usr/bin/tool`: the script is the program.
    let script = ["python", "perl", "ruby"]
        .iter()
        .any(|name| program.starts_with(name))
        .then(|| base(line.next().unwrap_or("")));
    let runs =
        |name: &str| program == name || script.as_deref() == Some(name) || (through && words(name));
    if let Some(tool) = TOOLS.iter().find(|name| runs(name)) {
        return Some(tool);
    }
    let ffmpeg = command
        .match_indices("ffmpeg")
        .find(|(at, _)| starts_word(*at))
        .map(|(at, _)| &command[at..]);
    if let Some(rest) = ffmpeg {
        let display = rest.match_indices(":0").any(|(at, _)| {
            let after = at + 2;
            after == rest.len() || rest.as_bytes()[after] == b' '
        });
        if display || rest.contains("x11grab") {
            return Some("ffmpeg");
        }
    }
    None
}

/// A terminal's name from its device number, as `ps` shows it.
pub fn tty_name(tty_nr: i64) -> String {
    let major = (tty_nr >> 8) & 0xfff;
    let minor = (tty_nr & 0xff) | ((tty_nr >> 12) & 0xfff00);
    match major {
        0 => "?".into(),
        136..=143 => format!("pts/{}", (major - 136) * 256 + minor),
        4 if minor < 64 => format!("tty{minor}"),
        _ => format!("{major}:{minor}"),
    }
}

/// Account names by uid, looked up once each.
#[derive(Default)]
pub struct Names(HashMap<u32, String>);

impl Names {
    pub fn get(&mut self, uid: u32) -> String {
        self.0
            .entry(uid)
            .or_insert_with(|| {
                let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
                let mut buf = vec![0 as libc::c_char; 4096];
                let mut found: *mut libc::passwd = std::ptr::null_mut();
                // SAFETY: getpwuid_r writes only into the given struct and buffer.
                let rc = unsafe {
                    libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut found)
                };
                if rc == 0 && !found.is_null() {
                    // SAFETY: pw_name points into `buf`, NUL-terminated.
                    unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }
                        .to_string_lossy()
                        .into_owned()
                } else {
                    uid.to_string()
                }
            })
            .clone()
    }
}

/// Every reportable process under `proc` now: other accounts' processes on
/// a terminal, and other accounts' watching tools.
/// Display servers: the console they run on is a desktop's own (`tty7`),
/// not a text login.
const DISPLAY_SERVERS: &[&str] = &["Xorg", "X", "Xwayland"];
const DESKTOP_CONSOLE: &str =
    "this console runs the desktop's display server (normally Xorg as root), not a text login";
const LOGIN_SCREEN: &str = "this account runs the login screen";
/// `sudo`, `su` or `passwd` typed by the person: logged, not alerted.
pub const OWN_TERMINAL: &str = "it was started in your own terminal";

/// Accounts that run the login screen.
const DISPLAY_MANAGERS: &[&str] = &["lightdm", "gdm", "gdm3", "Debian-gdm", "sddm"];

/// Process names of the OpenSSH server / per-session worker.
const SSH_DAEMONS: &[&str] = &["sshd", "sshd-session"];

/// One process in the tree: its parent, whether it is `sshd` or on a
/// terminal (pts), and its owner when known.
#[derive(Clone, Copy)]
struct Node {
    ppid: u32,
    sshd: bool,
    pts: bool,
    uid: Option<u32>,
}

fn is_ssh_descendant(pid: u32, tree: &HashMap<u32, Node>) -> bool {
    let Some(&Node {
        ppid: mut cur,
        sshd: is_own_sshd,
        ..
    }) = tree.get(&pid)
    else {
        return false;
    };
    // Skip sshd / sshd-session workers themselves; report the commands they run.
    if is_own_sshd {
        return false;
    }
    for _ in 0..32 {
        if cur <= 1 {
            return false;
        }
        let Some(&Node {
            ppid,
            sshd: is_parent_sshd,
            ..
        }) = tree.get(&cur)
        else {
            return false;
        };
        if is_parent_sshd {
            return true;
        }
        if ppid == cur {
            return false;
        }
        cur = ppid;
    }
    false
}

/// Owners of `pid`'s parent processes, nearest first, each once.
fn parent_uids(pid: u32, tree: &HashMap<u32, Node>) -> Vec<u32> {
    let mut uids = Vec::new();
    let mut cur = tree.get(&pid).map_or(0, |n| n.ppid);
    for _ in 0..64 {
        if cur <= 1 {
            break;
        }
        let Some(node) = tree.get(&cur) else { break };
        if let Some(uid) = node.uid {
            if !uids.contains(&uid) {
                uids.push(uid);
            }
        }
        if node.ppid == cur {
            break;
        }
        cur = node.ppid;
    }
    uids
}

/// Whether root's process `pid` was started by `own` in a terminal here:
/// up to the first process that isn't root's, which must be `own`'s and on a
/// terminal, and with no SSH login or other account anywhere above. Anything
/// unsure counts as no.
fn from_own_terminal(pid: u32, own: u32, tree: &HashMap<u32, Node>) -> bool {
    let mut cur = tree.get(&pid).map_or(0, |n| n.ppid);
    let mut found = false;
    for _ in 0..64 {
        if cur <= 1 {
            return found;
        }
        let Some(node) = tree.get(&cur).filter(|n| !n.sshd) else {
            return false;
        };
        match node.uid {
            Some(uid) if uid == own => {
                if !found && !node.pts {
                    return false;
                }
                found = true;
            }
            Some(0) => {}
            _ => return false,
        }
        cur = node.ppid;
    }
    false
}

/// Cached benign process identity `(starttime, ppid, comm, uid)` so unchanged
/// long-lived daemons and kernel threads don't re-read `/proc/<pid>/cmdline`
/// on every 250 ms poll.
#[derive(Default)]
struct ScanCache {
    benign: HashMap<u32, (u64, u32, String, u32)>,
    kernel: crate::procs::KernelThreads,
}

pub fn scan(proc: &Path, own_uid: u32, names: &mut Names) -> Vec<Activity> {
    scan_with_cache(proc, own_uid, names, &mut ScanCache::default())
}

fn scan_with_cache(
    proc: &Path,
    own_uid: u32,
    names: &mut Names,
    cache: &mut ScanCache,
) -> Vec<Activity> {
    struct ProcEntry {
        pid: u32,
        uid: u32,
        ppid: u32,
        starttime: u64,
        tty: String,
        name: String,
    }

    let mut entries = Vec::new();
    let mut tree: HashMap<u32, Node> = HashMap::new();
    let mut alive: HashSet<u32> = HashSet::new();
    // Consoles a desktop runs on, from wherever its display server runs.
    let mut desktops = HashSet::new();

    let mut listed = Vec::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) {
            alive.insert(pid);
            listed.push((pid, entry.path()));
        }
    }
    cache.kernel.scan(&alive);
    for (pid, dir) in listed {
        if cache.kernel.has(pid) {
            continue;
        }
        let Ok(stat) = fs::read_to_string(dir.join("stat")) else {
            continue;
        };
        if cache.kernel.note(pid, &stat) {
            continue;
        }
        // The name sits in parentheses and may hold spaces: read after it.
        // Fields after `)`: 0=state, 1=ppid, 2=pgrp, 3=session, 4=tty_nr, 19=starttime.
        let mut after = stat
            .rsplit_once(')')
            .map(|(_, rest)| rest.split_whitespace());
        let ppid = after
            .as_mut()
            .and_then(|it| it.nth(1))
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(0);
        let tty_nr = after
            .as_mut()
            .and_then(|it| it.nth(2))
            .and_then(|t| t.parse::<i64>().ok())
            .unwrap_or(0);
        let starttime = after
            .as_mut()
            .and_then(|it| it.nth(14))
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        let name = stat
            .split_once('(')
            .and_then(|(_, rest)| rest.rsplit_once(')'))
            .map_or("", |(name, _)| name);
        let is_sshd = SSH_DAEMONS.contains(&name);
        tree.insert(
            pid,
            Node {
                ppid,
                sshd: is_sshd,
                pts: tty_name(tty_nr).starts_with("pts/"),
                uid: None,
            },
        );

        if tty_nr != 0 && DISPLAY_SERVERS.contains(&name) {
            let tty = tty_name(tty_nr);
            if tty.starts_with("tty") {
                desktops.insert(tty);
            }
        }

        // Kernel threads (pid 2 / kthreadd children) have no cmdline or TTY.
        if pid == 2 || ppid == 2 {
            continue;
        }
        // Unchanged benign daemon with no TTY: skip metadata + cmdline reads.
        if tty_nr == 0 {
            if let Some((c_start, c_ppid, c_name, c_uid)) = cache.benign.get(&pid) {
                if *c_start == starttime && *c_ppid == ppid && c_name == name {
                    if let Some(node) = tree.get_mut(&pid) {
                        node.uid = Some(*c_uid);
                    }
                    continue;
                }
            }
        }

        let Ok(meta) = fs::metadata(&dir) else {
            continue;
        };
        if let Some(node) = tree.get_mut(&pid) {
            node.uid = Some(meta.uid());
        }
        if meta.uid() == own_uid {
            if tty_nr == 0 {
                cache
                    .benign
                    .insert(pid, (starttime, ppid, name.to_string(), own_uid));
            }
            continue;
        }
        let tty = if tty_nr == 0 {
            "?".to_string()
        } else {
            tty_name(tty_nr)
        };
        entries.push(ProcEntry {
            pid,
            uid: meta.uid(),
            ppid,
            starttime,
            tty,
            name: name.to_string(),
        });
    }

    let mut found = Vec::new();
    for entry in entries {
        let dir = proc.join(entry.pid.to_string());
        let command = fs::read(dir.join("cmdline"))
            .map(|raw| {
                String::from_utf8_lossy(&raw)
                    .trim_end_matches('\0')
                    .replace('\0', " ")
                    .chars()
                    // Tabs and other control characters separate words too.
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
            })
            .unwrap_or_default();
        // Any terminal: SSH and terminal windows (pts) and the text
        // consoles (Ctrl+Alt+F1…F6, tty), plus non-interactive SSH children
        // spawned by `sshd` without a PTY (`tty == "?"`).
        let login_screen = DISPLAY_MANAGERS.contains(&names.get(entry.uid).as_str());
        // A watching tool first, on any terminal or none: on a console it
        // would otherwise count as quiet console activity. Its process name
        // too, for a command line made to look like something else.
        let reason =
            if let Some(tool) = watching_tool(&command).or_else(|| watching_tool(&entry.name)) {
                Reason::Tool(tool)
            } else if entry.tty.starts_with("pts/") || entry.tty.starts_with("tty") {
                Reason::Terminal
            } else if is_ssh_descendant(entry.pid, &tree) {
                Reason::Ssh
            } else {
                // Benign non-TTY background process: cache so we skip re-reading
                // its cmdline on subsequent 250 ms ticks unless its identity changes.
                if entry.tty == "?" {
                    cache.benign.insert(
                        entry.pid,
                        (entry.starttime, entry.ppid, entry.name, entry.uid),
                    );
                }
                continue;
            };
        let command = if command.is_empty() {
            // Like ps, show the name of a process without a command line.
            format!("[{}]", entry.name)
        } else {
            command
        };
        let parents = parent_uids(entry.pid, &tree)
            .into_iter()
            .map(|uid| names.get(uid))
            .collect();
        let own_terminal = reason == Reason::Terminal
            && entry.uid == 0
            && entry.tty.starts_with("pts/")
            && from_own_terminal(entry.pid, own_uid, &tree);
        found.push(Activity {
            user: names.get(entry.uid),
            uid: entry.uid,
            pid: entry.pid,
            tty: entry.tty,
            command,
            reason,
            maybe_normal: login_screen
                .then_some(LOGIN_SCREEN)
                .or(own_terminal.then_some(OWN_TERMINAL)),
            parents,
        });
    }
    cache.benign.retain(|pid, _| alive.contains(pid));
    // A desktop's console holds its display server and login screen, not a
    // text login: still reported, marked as probably normal.
    for a in &mut found {
        if a.reason == Reason::Terminal && desktops.contains(&a.tty) && a.maybe_normal.is_none() {
            a.maybe_normal = Some(DESKTOP_CONSOLE);
        }
    }
    found.sort_by_key(|a| a.pid);
    found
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

/// Look once a second, from a background thread, and report each new
/// activity once through `send`, until the returned [`Watcher`] is dropped.
/// What is already running when watching starts is reported too.
pub fn watch(send: impl Fn(Activity) + Send + 'static) -> Result<Watcher, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let own = unsafe { libc::getuid() };
    std::thread::Builder::new()
        .name("sauron-foreign".into())
        .spawn(move || {
            let mut names = Names::default();
            let mut cache = ScanCache::default();
            let mut seen: HashSet<(u32, u32, String)> = HashSet::new();
            while !stopped.load(Ordering::Acquire) {
                let now = scan_with_cache(Path::new("/proc"), own, &mut names, &mut cache);
                let current: HashSet<_> = now
                    .iter()
                    .map(|a| (a.uid, a.pid, a.command.clone()))
                    .collect();
                for activity in now {
                    if seen.insert((activity.uid, activity.pid, activity.command.clone())) {
                        send(activity);
                    }
                }
                seen.retain(|key| current.contains(key));
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Watcher { stop })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_watching_tools_like_the_shell_monitor() {
        for command in [
            "strace -p 4242",
            "/usr/bin/gdb -p 99",
            "sudo tcpdump -i any port 22",
            "xdotool type hello",
            "import -window root shot.png",
            "gm import -window root shot.png",
            "magick import -window root shot.png",
            "ffmpeg -f x11grab -i :0 out.mp4",
            "ffmpeg -video_size 1920x1080 -i :0",
            "gnome-screenshot",
        ] {
            assert!(watching_tool(command).is_some(), "{command}");
        }
        for command in [
            "python3 -m importlib",
            "/usr/bin/gdbus monitor",
            "vim notes-about-strace.txt",
            "ffmpeg -i song.mp3 out.ogg",
            "bash",
        ] {
            assert_eq!(watching_tool(command), None, "{command}");
        }
        assert_eq!(watching_tool("strace ls"), Some("strace"));
    }

    #[test]
    fn names_terminals_like_ps() {
        assert_eq!(tty_name(0), "?");
        assert_eq!(tty_name(136 << 8), "pts/0");
        assert_eq!(tty_name((136 << 8) | 7), "pts/7");
        assert_eq!(tty_name((137 << 8) | 1), "pts/257");
        assert_eq!(tty_name((4 << 8) | 2), "tty2");
    }

    #[test]
    fn long_commands_stay_readable_but_the_log_keeps_everything() {
        let hash = "a".repeat(64);
        let activity = Activity {
            user: "bocal".into(),
            uid: 1500,
            pid: 77,
            tty: "pts/0".into(),
            command: format!("bash -c echo {hash}"),
            reason: Reason::Terminal,
            maybe_normal: None,
            parents: Vec::new(),
        };
        let summary = activity.summary();
        assert!(summary.contains("bocal is active on terminal pts/0"));
        assert!(summary.contains("aaaaaaaaaaaaaaaa…") && !summary.contains(&hash));
        assert!(activity.record().contains(&hash), "the log has it all");
        assert!(readable(&"word ".repeat(200)).chars().count() <= 400);
    }

    #[test]
    fn reports_other_accounts_on_terminals_and_their_tools_only() {
        let proc = std::env::temp_dir().join(format!("bc-foreign-{}", std::process::id()));
        let _ = fs::remove_dir_all(&proc);
        let make = |pid: u32, tty_nr: i64, cmd: &str| {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("stat"),
                format!("{pid} (some name) S 1 1 1 {tty_nr} 0 0"),
            )
            .unwrap();
            fs::write(dir.join("cmdline"), cmd.replace(' ', "\0")).unwrap();
        };
        make(10, 136 << 8, "-bash");
        make(11, 0, "strace -p 1");
        make(12, 0, "sleep 100");
        make(13, (4 << 8) | 3, "-bash"); // root at a text console (tty3)
                                         // The X server on the desktop's console (tty7) is the desktop itself.
        let xorg = proc.join("14");
        fs::create_dir_all(&xorg).unwrap();
        fs::write(
            xorg.join("stat"),
            format!("14 (Xorg) S 1 1 1 {} 0 0", (4 << 8) | 7),
        )
        .unwrap();
        fs::write(xorg.join("cmdline"), "/usr/lib/xorg/Xorg\0-core\0:0\0vt7").unwrap();
        make(15, (4 << 8) | 7, "/usr/sbin/lightdm --session-child 12 21");
        // Everything here belongs to this test's account: as someone else's
        // they'd be reported, as our own none are.
        let mut names = Names::default();
        let me = unsafe { libc::getuid() };
        assert!(scan(&proc, me, &mut names).is_empty());
        let other = scan(&proc, me + 1, &mut names);
        let pids: Vec<u32> = other.iter().map(|a| a.pid).collect();
        assert_eq!(pids, [10, 11, 13, 14, 15]);
        // The desktop's console is shown, marked as maybe normal; the rest aren't.
        let marked: Vec<u32> = other
            .iter()
            .filter(|a| a.maybe_normal.is_some())
            .map(|a| a.pid)
            .collect();
        assert_eq!(marked, [14, 15]);
        assert!(other[3].summary().contains("Could be a false positive"));
        assert!(other[3].record().contains("could be a false positive"));
        assert_eq!(other[0].reason, Reason::Terminal);
        assert_eq!(other[0].tty, "pts/0");
        assert_eq!(other[1].reason, Reason::Tool("strace"));
        assert_eq!(other[1].command, "strace -p 1");
        assert_eq!(
            (other[2].reason.clone(), other[2].tty.as_str()),
            (Reason::Terminal, "tty3")
        );
        fs::remove_dir_all(&proc).unwrap();
    }

    #[test]
    fn catches_non_interactive_ssh_commands_without_pty() {
        let proc = std::env::temp_dir().join(format!("bc-foreign-ssh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&proc);
        let make = |pid: u32, ppid: u32, comm: &str, cmd: &str| {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("stat"),
                format!("{pid} ({comm}) S {ppid} 1 1 0 0 0"),
            )
            .unwrap();
            fs::write(dir.join("cmdline"), cmd.replace(' ', "\0")).unwrap();
        };
        make(100, 1, "sshd", "/usr/sbin/sshd -D");
        make(101, 100, "sshd", "sshd: bocal@notty");
        make(102, 101, "bash", "bash -c whoami");
        make(103, 102, "whoami", "whoami");
        make(200, 1, "cron", "/usr/sbin/cron -f");

        let mut names = Names::default();
        let me = unsafe { libc::getuid() };
        let other = scan(&proc, me + 1, &mut names);
        let pids: Vec<u32> = other.iter().map(|a| a.pid).collect();
        assert_eq!(pids, [102, 103]);
        assert_eq!(other[0].reason, Reason::Ssh);
        assert_eq!(other[0].tty, "?");
        assert_eq!(other[0].command, "bash -c whoami");
        assert!(other[0].record().contains("SSH command"));
        assert!(other[0].record().contains("cmd='bash -c whoami'"));
        fs::remove_dir_all(&proc).unwrap();
    }

    #[test]
    fn names_the_accounts_a_process_runs_under() {
        let proc = std::env::temp_dir().join(format!("bc-foreign-up-{}", std::process::id()));
        let _ = fs::remove_dir_all(&proc);
        let make = |pid: u32, ppid: u32, comm: &str| {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("stat"),
                format!("{pid} ({comm}) S {ppid} 1 1 {} 0", 136 << 8),
            )
            .unwrap();
            fs::write(dir.join("cmdline"), comm).unwrap();
        };
        make(300, 1, "bash");
        make(301, 300, "sudo");
        make(302, 301, "journalctl");
        let tree: HashMap<u32, Node> = [(300, 1, 1500), (301, 300, 0), (302, 301, 0)]
            .into_iter()
            .map(|(pid, ppid, uid)| {
                (
                    pid,
                    Node {
                        ppid,
                        sshd: false,
                        pts: true,
                        uid: Some(uid),
                    },
                )
            })
            .collect();
        assert_eq!(parent_uids(302, &tree), [0, 1500]);
        assert_eq!(parent_uids(300, &tree), Vec::<u32>::new());
        // Scanning the files works the same way (all owned by this test's
        // account, so every one is someone else's when seen as `me + 1`).
        let me = unsafe { libc::getuid() };
        let mut names = Names::default();
        let found = scan(&proc, me + 1, &mut names);
        let sudo = found.iter().find(|a| a.pid == 302).unwrap();
        assert_eq!(sudo.parents, [names.get(me)]);
        fs::remove_dir_all(&proc).unwrap();
    }

    #[test]
    fn only_a_command_from_your_own_terminal_here_counts_as_yours() {
        const ME: u32 = 1500;
        let node = |pid, ppid, uid, pts, sshd| {
            let node = Node {
                ppid,
                sshd,
                pts,
                uid,
            };
            (pid, node)
        };
        let from = |shell: (u32, Node), above: (u32, Node)| {
            let tree = HashMap::from([
                node(1, 0, Some(0), false, false),
                above,
                shell,
                node(301, 300, Some(0), true, false), // sudo
                node(302, 301, Some(0), true, false), // what it runs
            ]);
            let sudo = from_own_terminal(301, ME, &tree);
            assert_eq!(sudo, from_own_terminal(302, ME, &tree));
            sudo
        };
        let shell = node(300, 200, Some(ME), true, false);
        let terminal = node(200, 1, Some(ME), false, false);
        assert!(from(shell, terminal));
        // Over SSH, even into your own account.
        assert!(!from(shell, node(200, 1, Some(ME), false, true)));
        // From another account's shell, or below one (`su` to yours).
        assert!(!from(node(300, 200, Some(1600), true, false), terminal));
        assert!(!from(shell, node(200, 1, Some(1600), true, false)));
        // From a program of yours that isn't on a terminal, or from root.
        assert!(!from(node(300, 200, Some(ME), false, false), terminal));
        let root = node(200, 1, Some(0), false, false);
        assert!(!from(node(300, 200, Some(0), true, false), root));
        // Owner unknown, or a parent that is gone.
        assert!(!from(node(300, 200, None, true, false), terminal));
        assert!(!from(shell, node(999, 1, Some(ME), false, false)));
    }

    #[test]
    fn a_script_that_only_names_a_tool_is_not_the_tool() {
        let proc = std::env::temp_dir().join(format!("sauron-words-{}", std::process::id()));
        let _ = fs::remove_dir_all(&proc);
        let run = |pid: u32, comm: &str, args: &[&str]| {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("stat"), format!("{pid} ({comm}) S 1 1 1 0 0 0")).unwrap();
            fs::write(dir.join("cmdline"), args.join("\0") + "\0").unwrap();
        };
        // unattended-upgrades' own setup script, a package being installed,
        // and what a daemon reads.
        run(
            10,
            "python3",
            &[
                "python3",
                "-c",
                "import apt; import apt_pkg; import sys; sys.exit(0)",
            ],
        );
        run(11, "apt-get", &["apt-get", "install", "gdb"]);
        run(12, "dpkg", &["/usr/bin/dpkg", "--configure", "strace"]);
        // The tools themselves, plain and through another program.
        run(20, "import", &["import", "-window", "root", "shot.png"]);
        run(21, "sudo", &["sudo", "tcpdump", "-i", "any", "port", "22"]);
        run(22, "strace", &["/usr/bin/strace", "-p", "1"]);
        run(23, "sh", &["sh", "-c", "tcpdump -i any -w /tmp/x"]);
        run(24, "kworker", &["kworker/0:1", "-p", "1"]);
        fs::write(proc.join("24/stat"), "24 (strace) S 1 1 1 0 0 0").unwrap();
        run(25, "timeout", &["timeout", "60", "gdb", "-p", "99"]);
        let me = unsafe { libc::getuid() };
        // Seen as another account's: this test owns every file.
        let found = scan(&proc, me + 1, &mut Names::default());
        let _ = fs::remove_dir_all(&proc);
        let pids: Vec<u32> = found.iter().map(|a| a.pid).collect();
        assert_eq!(pids, [20, 21, 22, 23, 24, 25]);
    }
}
