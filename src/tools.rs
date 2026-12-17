//! Locate the system programs Sauron runs.
//!
//! Only fixed, administrator-owned directories are searched. The user's PATH is
//! never used, so a program planted in a writable directory cannot receive
//! passwords or vault data.
use std::path::{Path, PathBuf};

const SYSTEM_DIRS: &[&str] = &[
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
    "/run/current-system/sw/bin",
];

/// The search path given to every program Sauron starts. Programs such
/// as tar (which runs gzip), gocryptfs (fusermount) and xdg-open start other
/// programs by name, so they must not look in the person's own folders either.
const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin:/run/current-system/sw/bin";

/// Settings that would change what those programs do or load: tar and gzip
/// options, other APT/dpkg/OpenSSL configuration, rsync's remote shell,
/// curl's certificate files, preloaded libraries and shell start-up files.
const UNSAFE_ENV: &[&str] = &[
    "GZIP",
    "TAR_OPTIONS",
    "APT_CONFIG",
    "DPKG_ADMINDIR",
    "DPKG_ROOT",
    "OPENSSL_CONF",
    "OPENSSL_MODULES",
    "OPENSSL_ENGINES",
    "RSYNC_RSH",
    "RSYNC_CONNECT_PROG",
    "CURL_HOME",
    "CURL_CA_BUNDLE",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "BASH_ENV",
    "ENV",
];

/// The system program `name`, ready to start with a fixed search path.
pub fn command(name: &str) -> std::process::Command {
    hardened(path(name))
}

/// `program` (a full path), ready to start with a fixed search path.
pub fn hardened(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.env("PATH", SYSTEM_PATH);
    for name in UNSAFE_ENV {
        cmd.env_remove(name);
    }
    cmd
}

/// The first system copy of `name`, or `/usr/bin/<name>` so errors name a real location.
pub fn path(name: &str) -> PathBuf {
    find_in(SYSTEM_DIRS, name).unwrap_or_else(|| Path::new("/usr/bin").join(name))
}

/// The first of several alternative programs that is installed.
pub fn first(names: &[&str]) -> PathBuf {
    names
        .iter()
        .find_map(|name| find_in(SYSTEM_DIRS, name))
        .unwrap_or_else(|| path(names[0]))
}

/// Run a download command, copying at most `limit` bytes of what it prints
/// into `output`. Past the limit it is stopped and the download fails: curl's
/// own `--max-filesize` can't stop a server that doesn't say how big the file
/// is. On failure, returns what the command said.
pub fn download_capped(
    cmd: &mut std::process::Command,
    output: &mut std::fs::File,
    limit: u64,
) -> Result<(), String> {
    download_capped_until(cmd, output, limit, &|| false)
}

/// What [`download_capped_until`] says when `stop` ended the download.
pub const DOWNLOAD_STOPPED: &str = "The download was cancelled.";

/// [`download_capped`], also stopped as soon as `stop` says so (checked ten
/// times a second): the person cancelled. The download is killed even while
/// it waits on a stalled server.
pub fn download_capped_until(
    cmd: &mut std::process::Command,
    output: &mut std::fs::File,
    limit: u64,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<(), String> {
    use std::{
        io::Read,
        process::Stdio,
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };
    if stop() {
        return Err(DOWNLOAD_STOPPED.into());
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("No download output")?;
    let pid = child.id() as libc::pid_t;
    let copying = AtomicBool::new(true);
    let (copied, stopped) = std::thread::scope(|scope| {
        let watch = scope.spawn(|| {
            while copying.load(Ordering::Acquire) {
                if stop() {
                    // SAFETY: plain kill(2). The child is only waited for
                    // after this thread ends, so the pid is still its own.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                    return true;
                }
                std::thread::park_timeout(Duration::from_millis(100));
            }
            false
        });
        let copied = std::io::copy(&mut stdout.take(limit + 1), output);
        copying.store(false, Ordering::Release);
        watch.thread().unpark();
        (copied, watch.join().unwrap_or(false))
    });
    let too_big = matches!(copied, Ok(n) if n > limit);
    if too_big || copied.is_err() {
        let _ = child.kill();
    }
    let result = child.wait_with_output().map_err(|e| e.to_string())?;
    if stopped {
        return Err(DOWNLOAD_STOPPED.into());
    }
    if too_big {
        return Err(format!("The download is larger than {limit} bytes."));
    }
    copied.map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_string());
    }
    Ok(())
}

fn find_in(dirs: &[&str], name: &str) -> Option<PathBuf> {
    dirs.iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_programs_get_a_fixed_path_and_no_tool_settings() {
        std::env::set_var("BC_TOOLS_PROBE", "1");
        std::env::set_var("TAR_OPTIONS", "--to-command=evil");
        let out = command("env").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.lines().any(|l| l == format!("PATH={SYSTEM_PATH}")),
            "{text}"
        );
        assert!(text.lines().any(|l| l == "BC_TOOLS_PROBE=1"));
        for name in UNSAFE_ENV {
            assert!(!text.lines().any(|l| l.starts_with(&format!("{name}="))));
        }
    }

    #[test]
    fn downloads_stop_at_their_limit() {
        let path = std::env::temp_dir().join(format!("bc-capped-{}", std::process::id()));
        let mut out = std::fs::File::create(&path).unwrap();
        // 1 MiB of output against a 1000-byte limit, from a never-ending source.
        let mut endless = std::process::Command::new(path_of("yes"));
        let e = download_capped(&mut endless, &mut out, 1000).unwrap_err();
        assert!(e.contains("larger than 1000"), "{e}");
        assert!(std::fs::metadata(&path).unwrap().len() <= 1001);
        let mut small = std::process::Command::new(path_of("echo"));
        small.arg("hi");
        let mut out = std::fs::File::create(&path).unwrap();
        download_capped(&mut small, &mut out, 1000).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hi\n");
        let mut failing = std::process::Command::new(path_of("false"));
        assert!(download_capped(&mut failing, &mut out, 1000).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_download_stops_at_once_when_asked() {
        let path = std::env::temp_dir().join(format!("bc-stopped-{}", std::process::id()));
        let mut out = std::fs::File::create(&path).unwrap();
        // A download that never sends anything, like a stalled server.
        let mut stalled = std::process::Command::new(path_of("sleep"));
        stalled.arg("30");
        let asked = std::time::Instant::now() + std::time::Duration::from_millis(300);
        let started = std::time::Instant::now();
        let e = download_capped_until(&mut stalled, &mut out, 1000, &|| {
            std::time::Instant::now() >= asked
        })
        .unwrap_err();
        assert_eq!(e, DOWNLOAD_STOPPED);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        // Already stopped: nothing starts.
        let mut never = std::process::Command::new(path_of("sauron-no-such-tool"));
        let e = download_capped_until(&mut never, &mut out, 1000, &|| true).unwrap_err();
        assert_eq!(e, DOWNLOAD_STOPPED);
        std::fs::remove_file(path).unwrap();
    }

    fn path_of(name: &str) -> PathBuf {
        path(name)
    }

    #[test]
    fn finds_system_programs_and_falls_back_to_usr_bin() {
        assert!(path("sh").is_file());
        assert_eq!(
            path("sauron-no-such-tool"),
            PathBuf::from("/usr/bin/sauron-no-such-tool")
        );
        assert!(first(&["sauron-no-such-tool", "sh"]).ends_with("sh"));
    }
}
