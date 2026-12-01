//! A text file with what a bug report needs: the Sauron version, the
//! system and desktop, which detectors work, the settings, and app-level
//! diagnostics (excluding routine monitoring audits, which live in `audit.log`).
//! Stored directly inside Sauron's data folder (`bug-report.txt`), never
//! passwords, face data, keyring secrets or the detailed log.
use crate::config::AppPaths;
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// File name inside `AppPaths::data_dir` (`~/.local/share/sauron/bug-report.txt`).
pub const FILE: &str = "bug-report.txt";

/// The most of the activity log inspected when extracting diagnostics.
const ACTIVITY_BYTES: u64 = 8 << 20;

/// Stable path of the bug report inside Sauron's data directory.
pub fn path(p: &AppPaths) -> PathBuf {
    p.data_dir.join(FILE)
}

/// Monitoring audit event prefixes that belong in `audit.log`, not bug reports.
const MONITORING_AUDIT_EVENTS: &[&str] = &[
    "remote_connection:",
    "connection_closed:",
    "ignored_connection:",
    "ignored_connection_closed:",
    "foreign_activity:",
    "remote_login:",
    "remote_session:",
    "screenshot:",
    "screen_recording:",
    "device_on:",
    "device_off:",
    "sharing_program:",
    "sharing_program_stopped:",
    "x11vnc:",
];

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
    !MONITORING_AUDIT_EVENTS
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
    out.push_str("app diagnostics (monitoring audits stay separate in audit.log).\n\n");
    out.push_str("== Version\n");
    out.push_str(&format!("{}\n\n", crate::cli::version_text()));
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
    let mut had_diag = false;
    for older in [p.audit_log.with_extension("log.1"), p.audit_log.clone()] {
        if older.exists() {
            for line in tail(&older, usize::MAX, ACTIVITY_BYTES).lines() {
                if is_diagnostic_line(line) {
                    out.push_str(line);
                    out.push('\n');
                    had_diag = true;
                }
            }
        }
    }
    if !had_diag {
        out.push_str("(none)\n");
    }
    out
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
        fs::write(p.data_dir.join(crate::manik::FILE), "E 0 secret\n").unwrap();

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
        assert!(!text.contains("secret"), "the detailed log stays out");

        // Re-saving refreshes the same file in place (no duplicate files).
        let second = save(&p, &["Screenshots: watching".into()]).unwrap();
        assert_eq!(second, report_path);
        fs::remove_dir_all(home).unwrap();
    }
}
