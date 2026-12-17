//! The Python/WebKit helper (profile.py) and its private folder: running
//! it, reading what it prints, and the saved summary it leaves behind.
use super::{
    days,
    report::{Report, SUMMARY_LIMIT},
    status::{Command, Failure, Status},
    Reply,
};
use chrono::Local;
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

/// The helper's private folder, under the data folder: WebKit's sign-in
/// data, its cache and the saved summary.
pub(super) const WEBKIT_DIR: &str = "attendo-webkit";
/// The saved summary's file name, inside `WEBKIT_DIR`.
pub(super) const SUMMARY: &str = "summary-v1";
/// Inside `WEBKIT_DIR` while a first sign-in runs: should Sauron stop
/// before it finishes, the next start knows the sign-in data there belongs
/// to no linked account, and removes it. Without it, the data is kept,
/// even when the settings say Attendo isn't linked: they may only have
/// failed to load.
const FIRST_SIGN_IN: &str = "sauron-first-sign-in";
/// WebKit's cache is cleared once it grows past this.
const CACHE_BUDGET: u64 = 2 * 1024 * 1024;

// The helper is killed a little after profile.py's own timeouts (600 s when
// interactive, 30 s otherwise), so it can report "timeout" itself first.
/// Sign-in and review: the person is at the window.
const INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(610);
/// A background refresh.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(35);
/// How long the helper's output is waited for once it has exited.
const OUTPUT_GRACE: Duration = Duration::from_secs(5);
/// How often the running helper is checked on.
const POLL: Duration = Duration::from_millis(150);

// Includes daily hours for the month and at most 14 days of meal details.
// Replace a single private snapshot only after Report::parse has accepted it.
pub(super) fn save_summary(folder: &Path, text: &str) -> std::io::Result<()> {
    let temp = folder.join(format!("{SUMMARY}.tmp"));
    let _ = fs::remove_file(&temp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|_| fs::rename(&temp, folder.join(SUMMARY)));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(super) fn load_summary(folder: &Path) -> Option<Report> {
    let dir = folder.symlink_metadata().ok()?;
    if !dir.is_dir()
        || dir.mode() & 0o077 != 0
        || dir.uid() != folder.parent()?.metadata().ok()?.uid()
    {
        return None;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(folder.join(SUMMARY))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.uid() != dir.uid()
        || meta.mode() & 0o077 != 0
        || meta.len() > SUMMARY_LIMIT
    {
        return None;
    }
    let mut text = String::new();
    file.take(SUMMARY_LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    let updated = chrono::DateTime::<Local>::from(meta.modified().ok()?);
    // Older summaries only recorded the time of the last write.
    let (today_at, body) = if let Some(data) = text.strip_prefix("reading ") {
        let (at, body) = data.split_once('\n')?;
        (at.parse::<i64>().ok()?, body)
    } else {
        (updated.timestamp(), text.as_str())
    };
    let mut report = Report::parse(body)?;
    report.updated = updated.time();
    report.today_at = today_at;
    Some(report)
}

pub(super) fn accept_summary(folder: &Path, text: &str, previous: Option<&Report>) -> Reply {
    let mut report =
        Report::parse(text).ok_or_else(|| Failure::with_detail(Status::Format, "parse"))?;
    // Repeated readings must preserve the point where local tracking took
    // over, even across restarts. A new sign-in starts a fresh baseline.
    if let Some(old) = previous.filter(|r| {
        r.as_of == report.as_of && r.today == report.today && r.estimate == report.estimate
    }) {
        report.today_at = old.today_at;
    }
    let saved = format!("reading {}\n{text}", report.today_at);
    // A full home directory doesn't stop the live result from showing; the
    // last saved snapshot stays as it was, and the status says so.
    report.stored = saved.len() as u64 <= SUMMARY_LIMIT && save_summary(folder, &saved).is_ok();
    Ok(Some(Arc::new(report)))
}

pub(super) fn fetch(root: &Path, command: Command, previous: Option<&Report>) -> Reply {
    fetch_as(root, command, previous, false)
}

/// The first sign-in, with no account linked yet: marked as such until it
/// succeeds (see [`FIRST_SIGN_IN`]).
pub(super) fn first_sign_in(root: &Path) -> Reply {
    fetch_as(root, Command::SignIn, None, true)
}

/// Whether a first sign-in was left unfinished in `root`: Sauron stopped
/// during it, or couldn't remove what it left.
pub(super) fn first_sign_in_left(root: &Path) -> bool {
    fs::symlink_metadata(root.join(WEBKIT_DIR).join(FIRST_SIGN_IN)).is_ok()
}

/// Mark the sign-in data in `folder` as a first sign-in's.
pub(super) fn mark_first_sign_in(folder: &Path) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(folder.join(FIRST_SIGN_IN))
        .map(drop)
}

fn fetch_as(root: &Path, command: Command, previous: Option<&Report>, first: bool) -> Reply {
    let folder = root.join(WEBKIT_DIR);
    // Isolate the web view from every installed browser, including other WebKit apps.
    if command != Command::Disconnect {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&folder)
            .map_err(|_| Failure::new(Status::Storage))?;
    }
    match fs::symlink_metadata(&folder) {
        Ok(meta)
            if meta.is_dir()
                && meta.uid()
                    == fs::metadata(root)
                        .map_err(|_| Failure::new(Status::Storage))?
                        .uid()
                && meta.permissions().mode() & 0o077 == 0 => {}
        Err(e) if command == Command::Disconnect && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None)
        }
        _ => return Err(Failure::new(Status::Storage)),
    }
    if command == Command::Disconnect {
        fs::remove_dir_all(folder).map_err(|_| Failure::new(Status::Storage))?;
        return Ok(None);
    }
    if first {
        mark_first_sign_in(&folder).map_err(|_| Failure::new(Status::Storage))?;
    }
    let mut result = run_helper(&folder, command, previous);
    // Signed in: the data is the linked account's now. Otherwise the mark
    // stays until the sign-in data goes (see `attendo_result`).
    if first && matches!(result, Ok(Some(_))) {
        let _ = fs::remove_file(folder.join(FIRST_SIGN_IN));
    }
    if let Ok(Some(report)) = &mut result {
        if days::store(root, report).is_err() {
            if let Some(report) = Arc::get_mut(report) {
                report.stored = false;
            }
        }
    }
    // An expired session keeps the saved report: the hours stay on screen
    // until you sign in again. Only Disconnect removes them.
    trim_cache(&folder);
    result
}

// Only touch WebKit's disposable cache after the helper exits. The sign-in
// database and other persistent site data live outside this subdirectory.
pub(super) fn trim_cache(folder: &Path) {
    let cache = folder.join("cache");
    if sauron::browsers::size(&cache) > CACHE_BUDGET {
        // Cleanup is best effort. Retry on the next sync if files are busy.
        let _ = fs::remove_dir_all(cache);
    }
}

/// Reads the format documented at the top of profile.py; change both
/// together.
fn parse_helper_output(folder: &Path, text: &str, previous: Option<&Report>) -> Reply {
    if let Some(missing) = text.strip_prefix("missing:") {
        return Err(Failure::with_detail(Status::Unavailable, missing));
    }
    if let Some(host) = text.strip_prefix("blocked:") {
        return Err(Failure::with_detail(Status::Blocked, host));
    }
    if let Some(reason) = text.strip_prefix("renderer:") {
        return Err(Failure::with_detail(Status::Renderer, reason));
    }
    if let Some(reason) = text.strip_prefix("format:") {
        return Err(Failure::with_detail(Status::Format, reason));
    }
    match text {
        "offline" => Err(Failure::new(Status::Offline)),
        "cancel" => Err(Failure::new(Status::Off)),
        "login" => Err(Failure::new(Status::Login)),
        "tls" => Err(Failure::new(Status::Tls)),
        "renderer" => Err(Failure::new(Status::Renderer)),
        "timeout" => Err(Failure::new(Status::Timeout)),
        "display" => Err(Failure::with_detail(Status::Unavailable, "display")),
        "format" => Err(Failure::new(Status::Format)),
        _ => accept_summary(folder, text, previous),
    }
}

fn run_helper(folder: &Path, command: Command, previous: Option<&Report>) -> Reply {
    use std::os::unix::process::CommandExt;
    let mut child = sauron::tools::command("python3")
        .args(["-I", "-c", include_str!("profile.py")])
        .arg(folder)
        .arg(command.helper_mode())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        // Its own process group, so a timeout ends WebKit's helper processes
        // with it, not just Python.
        .process_group(0)
        .spawn()
        .map_err(|err| {
            let detail = if err.kind() == std::io::ErrorKind::NotFound {
                "python3"
            } else {
                "spawn"
            };
            Failure::with_detail(Status::Unavailable, detail)
        })?;
    let group = child.id() as libc::pid_t;
    let stop = |child: &mut std::process::Child| {
        // SAFETY: a negative pid signals the helper's own process group.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    // Read its output as it comes, up to the summary's size: a full pipe
    // would otherwise stall it until the timeout.
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| Failure::new(Status::Unavailable))?;
    let (sent, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = (&mut stdout).take(SUMMARY_LIMIT + 1).read_to_end(&mut out);
        let _ = sent.send(out);
        // Drain (and drop) anything past the limit so the helper can finish.
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    });
    // A process the helper started that left its group can hold the pipe
    // open: its output is never waited on for long.
    let reader = move || {
        output
            .recv_timeout(OUTPUT_GRACE)
            .map_err(|_| Failure::new(Status::Timeout))
    };
    // A broken web process must not permanently disable the account controls.
    // See profile.py's own timeouts near its end.
    let timeout = if command.interactive() {
        INTERACTIVE_TIMEOUT
    } else {
        REFRESH_TIMEOUT
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() >= timeout => {
                stop(&mut child);
                return Err(Failure::new(Status::Timeout));
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(_) => {
                stop(&mut child);
                return Err(Failure::new(Status::Unavailable));
            }
        }
    };
    // Python is done; anything it started goes with it.
    // SAFETY: a negative pid signals the helper's own process group.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
    let stdout = reader()?;
    if !status.success() {
        let detail = status
            .code()
            .map(|c| format!("exit-{c}"))
            .unwrap_or_else(|| "signal".to_owned());
        return Err(Failure::with_detail(Status::Unavailable, &detail));
    }
    if stdout.len() as u64 > SUMMARY_LIMIT {
        return Err(Failure::with_detail(Status::Format, "size"));
    }
    let text = std::str::from_utf8(&stdout)
        .map_err(|_| Failure::with_detail(Status::Format, "decode"))?
        .trim();
    parse_helper_output(folder, text, previous)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::attendo::View;

    #[test]
    fn cache_cleanup_preserves_session_and_never_follows_links() {
        let folder = std::env::temp_dir().join(format!("sauron-attendo-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let session = folder.join("session.db");
        fs::write(&session, b"session").unwrap();
        let cache = folder.join("cache");
        fs::create_dir_all(cache.join("nested")).unwrap();
        let file = fs::File::create(cache.join("nested/asset")).unwrap();
        file.set_len(CACHE_BUDGET).unwrap();
        trim_cache(&folder);
        assert!(cache.exists());
        file.set_len(CACHE_BUDGET + 1).unwrap();
        drop(file);
        std::os::unix::fs::symlink(&session, cache.join("link")).unwrap();
        trim_cache(&folder);
        assert!(!cache.exists());
        assert_eq!(fs::read(&session).unwrap(), b"session");
        trim_cache(&folder);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn diagnostic_tokens_map_safely_and_reject_untrusted_text() {
        let dir = std::env::temp_dir().join(format!("sauron-diag-{}", std::process::id()));
        for (token, expected_status, expected_msg) in [
            (
                "missing:gi",
                Status::Unavailable,
                "Missing Python GI bindings (python3-gi).",
            ),
            (
                "missing:gtk",
                Status::Unavailable,
                "Missing GTK 3 typelib for Python.",
            ),
            (
                "missing:webkit",
                Status::Unavailable,
                "Missing WebKit2GTK (4.1 or 4.0) for Python.",
            ),
            (
                "display",
                Status::Unavailable,
                "No graphical display available for Attendo.",
            ),
            (
                "renderer:crashed",
                Status::Renderer,
                "WebKit crashed (check GPU or sandbox). Try again.",
            ),
            (
                "renderer:memory",
                Status::Renderer,
                "WebKit ran out of memory. Try again.",
            ),
            (
                "blocked:captive.portal",
                Status::Blocked,
                "Blocked unexpected redirect (captive.portal).",
            ),
            (
                "format:empty",
                Status::Format,
                "No attendance periods found on profile.",
            ),
            (
                "format:counted",
                Status::Format,
                "Profile reported over 7 counted days.",
            ),
            (
                "format:size",
                Status::Format,
                "Profile response exceeded size limit.",
            ),
            (
                "format:decode",
                Status::Format,
                "Profile response was not valid UTF-8.",
            ),
        ] {
            let err = parse_helper_output(&dir, token, None).unwrap_err();
            assert_eq!(err.status, expected_status);
            let v = View {
                status: err.status,
                detail: err.detail,
                ..Default::default()
            };
            assert_eq!(v.message(), expected_msg);
        }
        // Hostile or overly long detail tokens are dropped instead of echoed.
        for bad in [
            "blocked:https://evil.example/path?cookie=secret",
            "blocked:host with spaces",
            "blocked:evil\nline",
            &format!("blocked:{}", "a".repeat(65)),
        ] {
            let err = parse_helper_output(&dir, bad, None).unwrap_err();
            assert_eq!(err.status, Status::Blocked);
            assert!(err.detail.is_none());
            let v = View {
                status: err.status,
                detail: err.detail,
                ..Default::default()
            };
            assert_eq!(v.message(), "Blocked unexpected redirect. Try again.");
        }
    }
}
