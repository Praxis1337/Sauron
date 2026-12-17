//! For tests: a copy of the running test program, started to be stopped
//! for real (a signal, `exit`, a quit, a panic), so a test can see which
//! hooks ran. The copy runs one test of its own, which does nothing unless
//! it was started this way. Shared by the library's tests and the app's
//! (which include this file), so both stop Sauron the same way.
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How the copy is to be stopped.
const MODE: &str = "SAURON_SHUTDOWN_CHILD";
/// The file each hook that ran writes a line to.
const OUT: &str = "SAURON_SHUTDOWN_OUT";
/// A display no X server answers on, for a copy that must find its display
/// gone; never the desktop's own.
pub const NO_DISPLAY: &str = "unix/:65535";

/// In the copy: how it's to be stopped, and the file to note hooks in.
/// None in a normal test run.
pub fn child_mode() -> Option<(String, PathBuf)> {
    let mode = std::env::var(MODE).ok()?;
    Some((mode, PathBuf::from(std::env::var_os(OUT)?)))
}

/// A hook that notes `line` in `out`.
pub fn note(out: &Path, line: &'static str) -> impl FnOnce() + Send + 'static {
    let out = out.to_owned();
    move || {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&out)
            .unwrap();
        f.write_all(format!("{line}\n").as_bytes()).unwrap();
    }
}

/// In the copy: say it's ready.
pub fn ready(out: &Path) {
    std::fs::write(out.with_extension("ready"), "").unwrap();
}

/// In the copy: say it's ready, then wait to be stopped.
pub fn ready_then_wait(out: &Path) {
    ready(out);
    std::thread::sleep(Duration::from_secs(30));
}

/// The folder for the copy in `mode`.
fn dir(mode: &str) -> PathBuf {
    std::env::temp_dir().join(format!("sauron-shutdown-{}-{mode}", std::process::id()))
}

/// Start a copy running only `test` (its full path) in `mode`, its display
/// gone; `stop` gets its pid once it started. Its exit code, and the hooks
/// it ran, sorted.
pub fn stop_child(test: &str, mode: &str, stop: impl FnOnce(u32)) -> (Option<i32>, Vec<String>) {
    stop_child_on(test, mode, NO_DISPLAY, stop)
}

/// [`stop_child`], the copy's `DISPLAY` being `display`.
pub fn stop_child_on(
    test: &str,
    mode: &str,
    display: &str,
    stop: impl FnOnce(u32),
) -> (Option<i32>, Vec<String>) {
    stop_child_with(test, mode, display, &[], stop)
}

/// [`stop_child_on`], with these variables added to the copy's
/// environment.
pub fn stop_child_with(
    test: &str,
    mode: &str,
    display: &str,
    env: &[(&str, &Path)],
    stop: impl FnOnce(u32),
) -> (Option<i32>, Vec<String>) {
    let dir = dir(mode);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("ran");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--test-threads=1"])
        .env(MODE, mode)
        .env(OUT, &out)
        // Never the desktop's display, nor its key to it.
        .env("DISPLAY", display)
        .env("XAUTHORITY", "/dev/null")
        .envs(env.iter().copied())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    stop(child.id());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        // Room for a copy whose exit hooks run to their whole limit.
        if start.elapsed() > Duration::from_secs(45) {
            let _ = child.kill();
            panic!("the child never stopped");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut ran: Vec<String> = std::fs::read_to_string(&out)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    ran.sort_unstable();
    let _ = std::fs::remove_dir_all(&dir);
    (status.code(), ran)
}

/// Wait until the copy in `mode` is ready.
pub fn wait_until_ready(mode: &str) {
    let file = dir(mode).join("ran.ready");
    let start = Instant::now();
    while !file.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "child never ready"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Wait until the copy in `mode` is ready, then send it `sig`.
pub fn send_when_ready(mode: &'static str, sig: libc::c_int) -> impl FnOnce(u32) {
    move |pid: u32| {
        wait_until_ready(mode);
        // SAFETY: plain kill on our own child.
        unsafe { libc::kill(pid as libc::pid_t, sig) };
    }
}
