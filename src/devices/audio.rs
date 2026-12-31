use super::{program, User};
use std::{collections::HashSet, fs, path::Path, process::Stdio};

pub fn capture_owner(status: &str) -> Option<u32> {
    let mut lines = status.lines();
    let state = lines.next()?.strip_prefix("state:")?.trim();
    if !matches!(
        state,
        "RUNNING" | "PREPARED" | "DRAINING" | "PAUSED" | "XRUN"
    ) {
        return None;
    }
    status
        .lines()
        .find_map(|l| l.strip_prefix("owner_pid"))
        .and_then(|v| v.trim_start_matches([' ', ':', '\t']).trim().parse().ok())
}

/// The process a thread belongs to. The kernel names the thread that opened
/// a capture stream (inside PulseAudio, a thread called "alsa-source-…").
pub(super) fn process_of(thread: u32) -> u32 {
    fs::read_to_string(format!("/proc/{thread}/status"))
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Tgid:"))
                .and_then(|v| v.trim().parse().ok())
        })
        .unwrap_or(thread)
}

/// Owners of every open capture stream.
pub fn capture_owners(asound: &Path) -> Vec<u32> {
    let mut owners = Vec::new();
    for card in fs::read_dir(asound).into_iter().flatten().flatten() {
        for pcm in fs::read_dir(card.path()).into_iter().flatten().flatten() {
            let name = pcm.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with("pcm") && name.ends_with('c')) {
                continue;
            }
            for sub in fs::read_dir(pcm.path()).into_iter().flatten().flatten() {
                if let Some(owner) = fs::read_to_string(sub.path().join("status"))
                    .ok()
                    .and_then(|s| capture_owner(&s))
                {
                    owners.push(owner);
                }
            }
        }
    }
    owners.sort_unstable();
    owners.dedup();
    owners
}

/// Indexes of the audio server's "monitor" sources, which record what is
/// played rather than the microphone (`pactl list sources short`).
pub fn monitor_sources(short: &str) -> HashSet<u32> {
    short
        .lines()
        .filter_map(|l| {
            let mut fields = l.split('\t');
            let index = fields.next()?.trim().parse().ok()?;
            fields.next()?.ends_with(".monitor").then_some(index)
        })
        .collect()
}

/// Sound servers own the capture stream on behalf of the apps recording.
/// The sound servers, by the program file they run. A process name can be
/// set to anything, so a recorder calling itself `pulseaudio` is still named.
const SOUND_SERVERS: &[&str] = &["pulseaudio", "pipewire", "pipewire-pulse", "jackd"];
const SYSTEM_BIN: &[&str] = &["/usr/bin/", "/bin/", "/usr/local/bin/"];

/// Whether `pid` (under `proc`) runs an installed sound server: its program
/// file is one of [`SOUND_SERVERS`] in a system folder. A process whose
/// program file can't be read (another account's) is not trusted.
pub(super) fn sound_server(proc: &Path, pid: u32) -> bool {
    let Ok(exe) = fs::read_link(proc.join(pid.to_string()).join("exe")) else {
        return false;
    };
    let Some(exe) = exe.to_str() else {
        return false;
    };
    SYSTEM_BIN.iter().any(|dir| {
        exe.strip_prefix(dir)
            .is_some_and(|name| SOUND_SERVERS.contains(&name))
    })
}

pub(super) fn pactl(args: &[&str]) -> Option<String> {
    let out = crate::tools::command("pactl")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// One recording stream from the audio server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    pub index: u32,
    pub source: u32,
    pub pid: Option<u32>,
    pub binary: Option<String>,
}

/// Every recording stream (`pactl list source-outputs`).
pub fn recordings(outputs: &str) -> Vec<Recording> {
    let mut found = Vec::new();
    let mut current: Option<Recording> = None;
    for line in outputs.lines() {
        let line = line.trim();
        if let Some(index) = line.strip_prefix("Source Output #") {
            found.extend(current.take());
            current = index.trim().parse().ok().map(|index| Recording {
                index,
                source: u32::MAX,
                pid: None,
                binary: None,
            });
        } else if let Some(r) = current.as_mut() {
            // The whole key must match: a program can add its own keys,
            // such as `application.process.id_x`, to hide its process ID.
            let value = |key: &str| {
                let (name, v) = line.split_once('=')?;
                (name.trim() == key).then(|| v.trim().trim_matches('"').to_owned())
            };
            if let Some(v) = line.strip_prefix("Source:") {
                r.source = v.trim().parse().unwrap_or(u32::MAX);
            } else if let Some(v) = value("application.process.id") {
                r.pid = v.parse().ok();
            } else if let Some(v) = value("application.process.binary") {
                r.binary = Some(v);
            }
        }
    }
    found.extend(current);
    found
}

/// A recording-stream event from `pactl subscribe`: (new, index) or
/// (removed, index).
pub fn stream_event(line: &str) -> Option<(bool, u32)> {
    let rest = line.trim().strip_prefix("Event '")?;
    let (kind, rest) = rest.split_once("' on source-output #")?;
    let index = rest.trim().parse().ok()?;
    match kind {
        "new" => Some((true, index)),
        "remove" => Some((false, index)),
        _ => None,
    }
}

/// Recording streams from the microphone (not from a speaker "monitor"),
/// as users. `None` when the audio server can't be asked.
pub(super) fn microphone_recordings() -> Option<(Vec<Recording>, HashSet<u32>)> {
    let short = pactl(&["list", "sources", "short"])?;
    let outputs = pactl(&["list", "source-outputs"])?;
    Some((recordings(&outputs), monitor_sources(&short)))
}

/// Whether process `pid` runs the program `binary`, by its name (which the
/// kernel cuts at 15 bytes) or its file.
fn runs(pid: u32, binary: &str) -> bool {
    let named = fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|comm| {
        let comm = comm.trim_end_matches('\n');
        comm == binary || (comm.len() == 15 && binary.starts_with(comm))
    });
    named
        || fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| {
            exe.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.strip_suffix(" (deleted)").unwrap_or(&name) == binary
            })
        })
}

/// Who is recording. A stream that gives no process ID still records, so
/// it is reported (as pid 0) rather than dropped.
pub(super) fn recording_user(r: &Recording) -> User {
    // A sandboxed app gives its number inside the sandbox, which is some
    // other process out here.
    let theirs = |pid: &u32| r.binary.as_deref().is_none_or(|name| runs(*pid, name));
    let Some(pid) = r.pid.filter(|pid| *pid != 0).filter(theirs) else {
        return User {
            pid: 0,
            uid: None,
            program: r.binary.clone().map_or_else(
                || "A program that didn't say who it is".into(),
                |binary| format!("{binary} (unverified name)"),
            ),
        };
    };
    let mut user = program(pid);
    if user.program == "A hidden program" {
        if let Some(binary) = &r.binary {
            user.program = binary.clone();
        }
    }
    user
}

/// `pactl subscribe`, read without blocking.
pub(super) struct Announcements {
    child: std::process::Child,
    pending: String,
    /// `pactl subscribe` exited (the audio server restarted, say).
    pub(super) ended: bool,
}

impl Announcements {
    pub(super) fn start() -> Option<Self> {
        let child = crate::tools::command("pactl")
            .arg("subscribe")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let fd = std::os::fd::AsRawFd::as_raw_fd(child.stdout.as_ref()?);
        // SAFETY: setting O_NONBLOCK on a pipe this owns.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        Some(Self {
            child,
            pending: String::new(),
            ended: false,
        })
    }

    pub(super) fn fd(&self) -> Option<i32> {
        self.child
            .stdout
            .as_ref()
            .map(std::os::fd::AsRawFd::as_raw_fd)
    }

    /// Recording-stream events since the last call.
    pub(super) fn read(&mut self) -> Vec<(bool, u32)> {
        use std::io::Read;
        let mut chunk = [0u8; 4096];
        if let Some(out) = self.child.stdout.as_mut() {
            while let Ok(n) = out.read(&mut chunk) {
                if n == 0 {
                    // End of output: a pipe at its end is always "ready",
                    // so it must leave the poll set or the loop would spin.
                    self.ended = true;
                    break;
                }
                self.pending.push_str(&String::from_utf8_lossy(&chunk[..n]));
            }
        }
        let mut events = Vec::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            events.extend(stream_event(&line));
        }
        events
    }
}

impl Drop for Announcements {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
