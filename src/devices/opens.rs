use super::{
    audio::{capture_owners, process_of, sound_server},
    program, User,
};
use std::{fs, path::Path};

/// Watches device files for opens and closes (inotify).
pub(super) struct Opens {
    pub(super) fd: i32,
    watched: std::collections::HashMap<i32, std::path::PathBuf>,
}

impl Opens {
    pub(super) fn new() -> Result<Self, String> {
        // SAFETY: plain system call; the descriptor is closed in Drop.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Self {
            fd,
            watched: Default::default(),
        })
    }

    /// Watch every camera and capture device there is now (new ones appear
    /// when a camera is switched back on).
    pub(super) fn refresh(&mut self) {
        let mut paths: Vec<std::path::PathBuf> = Vec::new();
        for (dir, keep) in [
            (
                "/dev",
                &(|n: &str| is_camera_node(n)) as &dyn Fn(&str) -> bool,
            ),
            (
                "/dev/snd",
                &(|n: &str| is_capture_node(n)) as &dyn Fn(&str) -> bool,
            ),
        ] {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                if keep(&e.file_name().to_string_lossy()) {
                    paths.push(e.path());
                }
            }
        }
        for path in paths {
            if self.watched.values().any(|p| *p == path) {
                continue;
            }
            let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
                continue;
            };
            let mask = libc::IN_OPEN | libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE;
            // SAFETY: valid descriptor and NUL-terminated path.
            let wd = unsafe { libc::inotify_add_watch(self.fd, c.as_ptr(), mask) };
            if wd >= 0 {
                self.watched.insert(wd, path);
            }
        }
    }

    /// Every open (+1) and close (-1) since the last call.
    pub(super) fn read(&mut self) -> Vec<(std::path::PathBuf, i32)> {
        let mut changes = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            // SAFETY: reads into a buffer of the given length.
            let n = unsafe { libc::read(self.fd, buffer.as_mut_ptr().cast(), buffer.len()) };
            if n <= 0 {
                break;
            }
            let mut at = 0;
            while at + 16 <= n as usize {
                let word = |i: usize| {
                    u32::from_ne_bytes(buffer[at + i..at + i + 4].try_into().expect("4 bytes"))
                };
                let (wd, mask, len) = (word(0) as i32, word(4), word(12) as usize);
                if mask & libc::IN_IGNORED != 0 {
                    self.watched.remove(&wd);
                } else if let Some(path) = self.watched.get(&wd) {
                    if mask & libc::IN_OPEN != 0 {
                        changes.push((path.clone(), 1));
                    }
                    if mask & (libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE) != 0 {
                        changes.push((path.clone(), -1));
                    }
                }
                at += 16 + len;
            }
        }
        changes
    }
}

impl Drop for Opens {
    fn drop(&mut self) {
        // SAFETY: closing the descriptor this owns.
        unsafe { libc::close(self.fd) };
    }
}

pub(super) fn is_camera_node(name: &str) -> bool {
    name.strip_prefix("video")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Capture devices are named `pcmC<card>D<device>c`.
pub(super) fn is_capture_node(name: &str) -> bool {
    name.starts_with("pcmC") && name.ends_with('c')
}

/// Processes this account can see with a capture device open, other than
/// the sound server.
pub(super) fn direct_recorders(proc: &Path) -> Vec<User> {
    let mut users = Vec::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let holds = fs::read_dir(entry.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .any(|t| {
                t.to_str()
                    .and_then(|t| t.strip_prefix("/dev/snd/"))
                    .is_some_and(is_capture_node)
            });
        if holds && !sound_server(proc, pid) {
            users.push(program(pid));
        }
    }
    for user in hidden_recorders() {
        if !users.iter().any(|u| u.pid == user.pid) {
            users.push(user);
        }
    }
    users
}

/// Programs recording straight from the sound card, found by the kernel's
/// own record of each capture stream's owner (`/proc/asound`), so even ones
/// hidden from this account (run as root, say) are named. Reading a few
/// small status files, it is cheap enough to do every second, unlike
/// [`direct_recorders`], which looks through every program's open files.
pub(super) fn hidden_recorders() -> Vec<User> {
    let mut users: Vec<User> = Vec::new();
    for owner in capture_owners(Path::new("/proc/asound")) {
        let pid = process_of(owner);
        if !sound_server(Path::new("/proc"), pid) && !users.iter().any(|u| u.pid == pid) {
            users.push(program(pid));
        }
    }
    users
}
