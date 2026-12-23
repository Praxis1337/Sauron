//! A text file with what a bug report needs: the Sauron version, its
//! program file and login entries, the CPU and memory it uses (per thread),
//! the system and desktop, which detectors work, the settings, and app-level
//! diagnostics (excluding routine monitoring audits, which live in `audit.log`).
//! Stored directly inside Sauron's data folder (`bug-report.txt`), never
//! passwords, face data, keyring secrets or other files in the data folder.
use crate::config::AppPaths;
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// File name inside `AppPaths::data_dir` (`~/.local/share/sauron/bug-report.txt`).
pub const FILE: &str = "bug-report.txt";
/// Crashes, one entry each, beside the report (`crash.log`).
pub const CRASH_FILE: &str = "crash.log";
/// The crash log starts over once it grows past this.
const CRASH_LOG_MAX: u64 = 256 * 1024;
/// The most of a crash's backtrace kept.
const BACKTRACE_LINES: usize = 60;
/// The most of the crash log shown in the report (the latest crashes).
const CRASH_LINES: usize = 150;
/// Names this program has run under.
const PROGRAM_NAMES: &[&str] = &["sauron", "beaucold", "screenguard"];

/// The most of the activity log inspected when extracting diagnostics.
const ACTIVITY_BYTES: u64 = 8 << 20;
/// The most diagnostic lines kept (the latest ones).
const DIAGNOSTIC_LINES: usize = 400;
/// The busiest threads listed.
const THREADS_SHOWN: usize = 15;
/// Login entries that start Sauron, under this and its earlier names.
const LOGIN_ENTRIES: &[&str] = &[
    "sauron.desktop",
    "beaucold.desktop",
    "screenguard.desktop",
    "screenguard-rust.desktop",
];

/// Stable path of the bug report inside Sauron's data directory.
pub fn path(p: &AppPaths) -> PathBuf {
    p.data_dir.join(FILE)
}

/// Monitoring audit event prefixes that belong in `audit.log`, not bug reports.
/// Every event starting `ignored_` (activity of an ignored host or other
/// account, with its commands) is left out as well, see [`IGNORED_EVENTS`].
const MONITORING_AUDIT_EVENTS: &[&str] = &[
    "remote_connection:",
    "connection_closed:",
    "foreign_activity:",
    "remote_login:",
    "local_login:",
    "remote_session:",
    "screenshot:",
    "screen_recording:",
    "device_on:",
    "device_off:",
    "sharing_program:",
    "sharing_program_stopped:",
    "x11vnc:",
];

/// What was seen but ignored (`ignored_connections`, the hourly count of
/// ignored connections, `ignored_foreign_activity`, `ignored_remote_login`,
/// and the per-connection lines of earlier versions): never in a bug
/// report, whatever its name.
const IGNORED_EVENTS: &str = "ignored_";

/// Returns `true` for app-level diagnostics (errors, vault/face issues,
/// migrations, warnings) and `false` for monitoring audit events already in `audit.log`.
fn is_diagnostic_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Strip leading `[YYYY-MM-DDTHH:MM:SSZ] ` timestamp when present.
    let body = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .map_or(trimmed, |(_, after)| after);
    !body.starts_with(IGNORED_EVENTS)
        && !MONITORING_AUDIT_EVENTS
            .iter()
            .any(|prefix| body.starts_with(prefix))
}

/// The last `lines` lines of a file, reading at most its last `bytes`.
fn tail(path: &Path, lines: usize, bytes: u64) -> String {
    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return "(none)\n".into();
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return "(not a regular file)\n".into();
    }
    let len = file.metadata().map_or(0, |m| m.len());
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(bytes)));
    let mut text = String::new();
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_ok() {
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].iter().map(|l| format!("{l}\n")).collect()
}

fn os_release() -> String {
    fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| "unknown".into())
}

fn kernel() -> String {
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: uname fills the given struct.
    if unsafe { libc::uname(&mut u) } != 0 {
        return "unknown".into();
    }
    let field = |f: &[libc::c_char]| {
        // SAFETY: uname's fields are NUL-terminated strings.
        unsafe { std::ffi::CStr::from_ptr(f.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    format!(
        "{} {} {}",
        field(&u.sysname),
        field(&u.release),
        field(&u.machine)
    )
}

/// The fields of a `/proc/…/stat` line after the program name, so that
/// field `n` of proc(5) is at index `n - 3`.
fn stat_fields(stat: &str) -> Vec<&str> {
    stat.rsplit_once(") ")
        .map(|(_, rest)| rest.split_whitespace().collect())
        .unwrap_or_default()
}

fn field_u64(fields: &[&str], n: usize) -> u64 {
    fields.get(n - 3).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn duration(secs: f64) -> String {
    let secs = secs.max(0.0) as u64;
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

fn bytes(n: u64) -> String {
    match n {
        0..1_048_576 => format!("{} KB", n / 1024),
        1_048_576..1_073_741_824 => format!("{} MB", n / 1_048_576),
        _ => format!("{:.1} GB", n as f64 / 1_073_741_824.0),
    }
}

/// How long this Sauron has run, the CPU and memory it uses, and its
/// busiest threads (each long-running watcher has its own name), read from
/// `proc` (`/proc/self`). `uptime` is the system's, `hz` its clock ticks
/// per second and `page` its page size.
fn process_section(proc: &Path, uptime: f64, hz: f64, page: u64) -> String {
    let Ok(stat) = fs::read_to_string(proc.join("stat")) else {
        return "(unreadable)\n".into();
    };
    let f = stat_fields(&stat);
    let cpu = (field_u64(&f, 14) + field_u64(&f, 15)) as f64 / hz;
    let ran = (uptime - field_u64(&f, 22) as f64 / hz).max(1.0);
    let mut out = format!("Running for: {}\n", duration(ran));
    out.push_str(&format!(
        "CPU used: {} ({:.1}% of one core on average)\n",
        duration(cpu),
        cpu / ran * 100.0
    ));
    out.push_str(&format!("Memory: {}\n", bytes(field_u64(&f, 24) * page)));
    let mut threads: Vec<(f64, String)> = fs::read_dir(proc.join("task"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|task| {
            let stat = fs::read_to_string(task.path().join("stat")).ok()?;
            let f = stat_fields(&stat);
            let name = fs::read_to_string(task.path().join("comm")).unwrap_or_default();
            let secs = (field_u64(&f, 14) + field_u64(&f, 15)) as f64 / hz;
            Some((secs, name.trim().to_owned()))
        })
        .collect();
    out.push_str(&format!("Threads: {}\n", threads.len()));
    threads.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (secs, name) in threads.iter().take(THREADS_SHOWN) {
        out.push_str(&format!(
            "  {name:<16} {:>9}  {:.1}%\n",
            duration(*secs),
            secs / ran * 100.0
        ));
    }
    out
}

fn this_process() -> String {
    let uptime = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse().ok())
        .unwrap_or(0.0);
    // SAFETY: sysconf only reads system constants.
    let (hz, page) = unsafe {
        (
            libc::sysconf(libc::_SC_CLK_TCK),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    process_section(
        Path::new("/proc/self"),
        uptime,
        if hz > 0 { hz as f64 } else { 100.0 },
        if page > 0 { page as u64 } else { 4096 },
    )
}

/// Free and total space on the disk holding `path`.
// The field types differ between platforms.
#[allow(clippy::unnecessary_cast)]
fn space(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return "unknown".into();
    };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: valid NUL-terminated path and a struct for statvfs to fill.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return "unknown".into();
    }
    let block = s.f_frsize as u64;
    format!(
        "{} free of {}",
        bytes(s.f_bavail as u64 * block),
        bytes(s.f_blocks as u64 * block)
    )
}

fn meminfo(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|v| v.trim().trim_end_matches(" kB").parse::<u64>().ok())
        .map(|kb| kb * 1024)
}

fn machine(p: &AppPaths) -> String {
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name")?.split_once(':'))
        .map_or("unknown".into(), |(_, v)| v.trim().to_owned());
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let ram = match (meminfo(&mem, "MemAvailable"), meminfo(&mem, "MemTotal")) {
        (Some(free), Some(total)) => format!("{} available of {}", bytes(free), bytes(total)),
        _ => "unknown".into(),
    };
    let load = fs::read_to_string("/proc/loadavg")
        .map(|t| t.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "unknown".into());
    format!(
        "CPU: {model} ({cores} threads)\nLoad (1, 5, 15 min): {load}\nMemory: {ram}\n\
         Home disk: {}\nSauron's folder disk: {}\n",
        space(&p.home_dir),
        space(&p.data_dir)
    )
}

/// Which program file runs, whether it is a released build, and the login
/// entries that start it (several, under older names, start extra copies).
fn program(p: &AppPaths) -> String {
    let exe = std::env::current_exe()
        .map(|e| e.display().to_string())
        .unwrap_or_else(|e| format!("unknown ({e})"));
    let build = if crate::updates::is_released() {
        "released"
    } else {
        "local (never updates itself)"
    };
    let mut out = format!("Program file: {exe}\nBuild: {build}\n");
    let autostart = crate::desktop::autostart_path(&p.home_dir);
    let dir = autostart.parent().unwrap_or(&autostart);
    let mut any = false;
    for name in LOGIN_ENTRIES {
        let Ok(entry) = fs::read_to_string(dir.join(name)) else {
            continue;
        };
        any = true;
        let exec = entry
            .lines()
            .find_map(|l| l.strip_prefix("Exec="))
            .unwrap_or("(no Exec line)");
        out.push_str(&format!("Login entry {name}: {exec}\n"));
    }
    if !any {
        out.push_str("Login entry: none\n");
    }
    out
}

/// Write every crash (panic) of this process to `crash.log` in `data_dir`,
/// then report it as before. Never panics itself.
pub fn record_crashes(data_dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = append_crash(&data_dir, info);
        previous(info);
    }));
}

fn append_crash(data_dir: &Path, info: &std::panic::PanicHookInfo<'_>) -> std::io::Result<()> {
    let payload = info.payload();
    let what = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".into());
    let place = info.location().map_or("an unknown place".into(), |l| {
        format!("{}:{}", l.file(), l.line())
    });
    let thread = std::thread::current();
    let args = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let backtrace: String = backtrace
        .lines()
        .take(BACKTRACE_LINES)
        .map(|l| format!("    {l}\n"))
        .collect();
    let entry = format!(
        "[{}] {} [{args}] thread '{}' crashed at {place}: {what}\n{backtrace}\n",
        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
        crate::cli::version_text(),
        thread.name().unwrap_or("unnamed"),
    );
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data_dir)?;
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(data_dir.join(CRASH_FILE))?;
    if file.metadata()?.len() > CRASH_LOG_MAX {
        file.set_len(0)?;
    }
    file.write_all(entry.as_bytes())
}

/// Other running copies of Sauron for account `uid` (under any of its
/// names), and the alert and eye-break windows it opens, from `proc`.
fn other_copies(proc: &Path, own: u32, uid: u32) -> String {
    use std::os::unix::fs::MetadataExt;
    let mut out = String::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == own || !entry.metadata().is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        if !PROGRAM_NAMES.contains(&comm.trim()) {
            continue;
        }
        let cmdline = fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let args: Vec<String> = cmdline
            .split(|&b| b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let kind = if args.iter().any(|a| a == "--alert") {
            "alert window"
        } else if args.iter().any(|a| a == "--eye-break") {
            "eye-break window"
        } else {
            "another copy"
        };
        let mut command = args.join(" ");
        if command.chars().count() > 200 {
            command = command.chars().take(200).collect::<String>() + "…";
        }
        out.push_str(&format!("pid {pid} ({kind}): {command}\n"));
    }
    if out.is_empty() {
        out.push_str("none\n");
    }
    out
}

/// The report with the home folder written `~` and the account name
/// `<user>`, so it can be shared as it is.
fn anonymize(text: &str, home: &Path) -> String {
    let mut text = text.to_owned();
    let home = home.to_string_lossy();
    if home.len() > 1 {
        text = text.replace(home.trim_end_matches('/'), "~");
    }
    // The real account name, plus `$USER` when it says something else.
    let mut names = vec![crate::logins::own_user()];
    if let Ok(env_user) = std::env::var("USER") {
        names.push(env_user);
    }
    for user in names
        .iter()
        .filter(|u| !u.is_empty() && u.as_str() != "<user>")
    {
        text = if user.len() >= 3 {
            text.replace(user.as_str(), "<user>")
        } else {
            // Short names match only as a whole word, so "al" doesn't turn
            // every "local" into "loc<user>".
            replace_word(&text, user, "<user>")
        };
    }
    text
}

fn replace_word(text: &str, word: &str, with: &str) -> String {
    let is_name_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(word) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + word.len()..].chars().next();
        let whole = !before.is_some_and(is_name_char) && !after.is_some_and(is_name_char);
        out.push_str(&rest[..at]);
        out.push_str(if whole { with } else { word });
        rest = &rest[at + word.len()..];
    }
    out.push_str(rest);
    out
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| "(not set)".into())
}

/// The report's text. `status` is the app's own view of each detector and
/// helper, one line each.
pub fn text(p: &AppPaths, status: &[String]) -> String {
    let mut out = String::new();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S %z");
    out.push_str(&format!("Sauron bug report, {now}\n\n"));
    out.push_str("Check this file before you share it: it contains your settings and\n");
    out.push_str("app diagnostics (monitoring audits stay separate in audit.log).\n");
    out.push_str("Your home folder is written ~ and your login <user>.\n\n");
    out.push_str("== Version\n");
    out.push_str(&format!("{}\n\n", crate::cli::version_text()));
    out.push_str("== Program\n");
    out.push_str(&program(p));
    out.push('\n');
    out.push_str("== This Sauron\n");
    out.push_str(&this_process());
    out.push('\n');
    out.push_str("== Other Sauron processes\n");
    // SAFETY: getuid has no failure mode.
    let uid = unsafe { libc::getuid() };
    out.push_str(&other_copies(Path::new("/proc"), std::process::id(), uid));
    out.push('\n');
    out.push_str("== Crashes (latest)\n");
    let crashes = p.data_dir.join(CRASH_FILE);
    if crashes.exists() {
        out.push_str(&tail(&crashes, CRASH_LINES, CRASH_LOG_MAX * 2));
    } else {
        out.push_str("(none)\n");
    }
    out.push('\n');
    out.push_str("== System\n");
    out.push_str(&format!("OS: {}\n", os_release()));
    out.push_str(&format!("Kernel: {}\n", kernel()));
    for name in [
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "LANG",
    ] {
        out.push_str(&format!("{name}: {}\n", env(name)));
    }
    out.push_str(&machine(p));
    out.push('\n');
    out.push_str("== Detectors and helpers\n");
    for line in status {
        out.push_str(&format!("{line}\n"));
    }
    out.push('\n');
    out.push_str("== Settings\n");
    out.push_str(&tail(&p.settings_file, usize::MAX, 256 * 1024));
    out.push('\n');
    out.push_str(
        "== Diagnostics (errors, vault & migration events — monitoring audits are in audit.log)\n",
    );
    let mut diagnostics = Vec::new();
    for older in [p.audit_log.with_extension("log.1"), p.audit_log.clone()] {
        if older.exists() {
            let text = tail(&older, usize::MAX, ACTIVITY_BYTES);
            diagnostics.extend(
                text.lines()
                    .filter(|l| is_diagnostic_line(l))
                    .map(str::to_owned),
            );
        }
    }
    let skipped = diagnostics.len().saturating_sub(DIAGNOSTIC_LINES);
    if skipped > 0 {
        out.push_str(&format!("({skipped} older lines left out)\n"));
    }
    for line in &diagnostics[skipped..] {
        out.push_str(line);
        out.push('\n');
    }
    if diagnostics.is_empty() {
        out.push_str("(none)\n");
    }
    anonymize(&out, &p.home_dir)
}

/// Write/refresh `bug-report.txt` directly inside Sauron's data folder (`0600`,
/// just like `audit.log`) without downloading extra copies, and return its path.
pub fn save(p: &AppPaths, status: &[String]) -> Result<PathBuf, String> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p.data_dir)
        .map_err(|e| format!("Couldn't prepare {}: {e}", p.data_dir.display()))?;
    let report_path = path(p);
    let tmp = p
        .data_dir
        .join(format!(".{FILE}.tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| format!("Couldn't save the bug report in {}: {e}", tmp.display()))?;
    file.write_all(text(p, status).as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Couldn't save the bug report: {e}")
        })?;
    drop(file);
    fs::rename(&tmp, &report_path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!(
            "Couldn't save the bug report at {}: {e}",
            report_path.display()
        )
    })?;
    Ok(report_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn the_report_has_diagnostics_in_data_dir_and_excludes_monitoring_audits() {
        let home = std::env::temp_dir().join(format!("bc-report-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let p = AppPaths::from_home(home.clone());
        fs::create_dir_all(&p.data_dir).unwrap();
        let audit = "\
[2026-12-01T11:39:11Z] FOLDER_MIGRATION: Moved beaucold to sauron\n\
[2026-12-01T11:39:19Z] vault_error: Set up your face profile in Settings first.\n\
[2026-12-01T11:40:02Z] ignored_connection: [ignored: 42-CRC telemetry] 42-CRC INBOUND (TCP)\n\
[2026-12-01T11:41:00Z] foreign_activity: process on a terminal; user=root pid=1 tty=tty7\n\
[2026-12-01T11:42:00Z] remote_connection: SSH INBOUND (TCP) local=10.0.0.1:22\n";
        fs::write(&p.audit_log, audit).unwrap();
        fs::write(p.data_dir.join("index.dat"), "E 0 secret\n").unwrap();

        let report_path = save(&p, &["Screenshots: watching".into()]).unwrap();
        assert_eq!(report_path, p.data_dir.join(FILE));
        assert_eq!(fs::metadata(&report_path).unwrap().mode() & 0o777, 0o600);

        let text = fs::read_to_string(&report_path).unwrap();
        assert!(text.contains(&crate::cli::version_text()));
        assert!(text.contains("Screenshots: watching"));
        assert!(text.contains("FOLDER_MIGRATION"));
        assert!(text.contains("vault_error: Set up your face profile"));
        assert!(
            !text.contains("ignored_connection:"),
            "monitoring audits stay in audit.log"
        );
        assert!(
            !text.contains("foreign_activity:"),
            "monitoring audits stay in audit.log"
        );
        assert!(
            !text.contains("remote_connection:"),
            "monitoring audits stay in audit.log"
        );
        assert!(
            !text.contains("secret"),
            "other files in the data folder stay out"
        );

        assert!(text.contains("== Program\nProgram file: "));
        assert!(text.contains("== This Sauron\nRunning for: "));
        assert!(text.contains("Home disk: "));
        assert!(text.contains("== Other Sauron processes\n"));
        assert!(text.contains("== Crashes (latest)\n(none)\n"));
        assert!(
            !text.contains(&home.display().to_string()),
            "home is written ~"
        );

        // Re-saving refreshes the same file in place (no duplicate files).
        let second = save(&p, &["Screenshots: watching".into()]).unwrap();
        assert_eq!(second, report_path);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn ignored_events_of_any_name_stay_out_of_reports() {
        for line in [
            "[2026-12-01T11:40:02Z] ignored_connection: [ignored: x] SSH INBOUND (TCP)",
            "[2026-12-01T11:40:03Z] ignored_connection_closed: [ignored: x] CLOSED SSH",
            // The hourly count that replaced the two above.
            "[2026-12-01T12:40:03Z] ignored_connections: [ignored: 42-CRC telemetry] 37 connections in the last 60 min",
            "[2026-12-01T11:40:04Z] ignored_foreign_activity: [ignored: Bocal] user=bob cmd=cat ~/secret",
            "[2026-12-01T11:40:05Z] ignored_remote_login: [ignored: Bocal] bob pts/1 10.23.0.4",
            "[2026-12-01T11:40:06Z] ignored_remote_session: [ignored: Bocal] bob ssh",
            "ignored_something_new: user=bob cmd=vim notes",
        ] {
            assert!(!is_diagnostic_line(line), "{line}");
        }
        assert!(is_diagnostic_line(
            "[2026-12-01T11:39:19Z] vault_error: Set up your face profile in Settings first."
        ));
    }

    #[test]
    fn lists_the_busiest_threads_by_name() {
        let proc = std::env::temp_dir().join(format!("bc-report-proc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&proc);
        let stat = |utime: u64, stime: u64| {
            // pid (comm) state, then fields 4..=24; 14 utime, 15 stime,
            // 22 starttime, 24 rss.
            let mut f = vec!["0".to_string(); 21];
            f[14 - 4] = utime.to_string();
            f[15 - 4] = stime.to_string();
            f[22 - 4] = "1000".into();
            f[24 - 4] = "2560".into();
            format!("7 (sauron worker) S {}\n", f.join(" "))
        };
        fs::create_dir_all(&proc).unwrap();
        fs::write(proc.join("stat"), stat(500, 100)).unwrap();
        for (tid, name, utime) in [
            (7, "sauron", 50),
            (8, "sauron-devices", 400),
            (9, "worker", 150),
        ] {
            let task = proc.join("task").join(tid.to_string());
            fs::create_dir_all(&task).unwrap();
            fs::write(task.join("stat"), stat(utime, 0)).unwrap();
            fs::write(task.join("comm"), format!("{name}\n")).unwrap();
        }
        // Started at 10 s of uptime, now 110 s: 100 s running, 6 s of CPU.
        let text = process_section(&proc, 110.0, 100.0, 4096);
        assert!(text.contains("Running for: 1m 40s"), "{text}");
        assert!(
            text.contains("CPU used: 6s (6.0% of one core on average)"),
            "{text}"
        );
        assert!(text.contains("Memory: 10 MB"), "{text}");
        assert!(text.contains("Threads: 3"), "{text}");
        let devices = text.find("sauron-devices").unwrap();
        let worker = text.find("worker").unwrap();
        assert!(devices < worker, "busiest first: {text}");
        assert!(text.contains("4.0%"), "{text}");
        fs::remove_dir_all(proc).unwrap();
    }

    #[test]
    fn finds_other_copies_and_names_their_windows() {
        let proc = std::env::temp_dir().join(format!("bc-report-copies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&proc);
        for (pid, comm, cmdline) in [
            (10, "sauron", "/opt/sauron\0"),
            (11, "beaucold", "/home/a/beaucold\0--gui\0"),
            (12, "sauron", "/opt/sauron\0--alert\0dark\0"),
            (13, "bash", "bash\0"),
            (14, "sauron", "/opt/sauron\0--eye-break\0light\0"),
        ] {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
            fs::write(dir.join("cmdline"), cmdline).unwrap();
        }
        let uid = unsafe { libc::getuid() };
        let text = other_copies(&proc, 10, uid);
        assert!(!text.contains("pid 10"), "this process is left out: {text}");
        assert!(
            text.contains("pid 11 (another copy): /home/a/beaucold --gui"),
            "{text}"
        );
        assert!(text.contains("pid 12 (alert window)"), "{text}");
        assert!(text.contains("pid 14 (eye-break window)"), "{text}");
        assert!(!text.contains("pid 13"), "{text}");
        assert_eq!(other_copies(&proc, 10, uid + 1), "none\n");
        fs::remove_dir_all(proc).unwrap();
    }

    #[test]
    fn crashes_are_written_beside_the_report() {
        let dir = std::env::temp_dir().join(format!("bc-report-crash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.clone();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = append_crash(&path, info);
        }));
        let result = std::thread::Builder::new()
            .name("sauron-test".into())
            .spawn(|| panic!("the test crash"))
            .unwrap()
            .join();
        std::panic::set_hook(previous);
        assert!(result.is_err());
        let log = fs::read_to_string(dir.join(CRASH_FILE)).unwrap();
        assert!(
            log.contains("thread 'sauron-test' crashed at src/report.rs:"),
            "{log}"
        );
        assert!(log.contains("the test crash"), "{log}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_home_folder_and_login_are_hidden() {
        let text = anonymize(
            "Program file: /home/someone/bin/sauron\n",
            Path::new("/home/someone/"),
        );
        assert_eq!(text, "Program file: ~/bin/sauron\n");
    }

    #[test]
    fn short_login_names_are_hidden_only_as_whole_words() {
        assert_eq!(
            replace_word("al /goinfre/al/x local al-b (al)", "al", "<user>"),
            "<user> /goinfre/<user>/x local al-b (<user>)"
        );
    }
}
