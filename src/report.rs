//! A text file with what a bug report needs: the Sauron version, the
//! system and desktop, which detectors work, the settings, and recent app
//! activity. Never passwords, face data, keyring secrets or the detailed log.
use crate::config::AppPaths;
use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// The most of the activity log included: all of it, up to its rotation size.
const ACTIVITY_BYTES: u64 = 8 << 20;

/// The Downloads folder, from `user-dirs.dirs`, or the home folder.
fn downloads(home: &Path) -> PathBuf {
    let dirs = fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    dirs.lines()
        .find_map(|l| {
            l.strip_prefix("XDG_DOWNLOAD_DIR=")?
                .trim()
                .strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_owned)
        })
        .map(|v| PathBuf::from(v.replace("$HOME", &home.to_string_lossy())))
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| home.to_owned())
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
    out.push_str("Check this file before you share it: the activity section lists\n");
    out.push_str("events from your post (program names, addresses, folder paths).\n\n");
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
    out.push_str("== Activity (everything Sauron recorded, oldest first)\n");
    for older in [p.audit_log.with_extension("log.1"), p.audit_log.clone()] {
        if older.exists() {
            out.push_str(&tail(&older, usize::MAX, ACTIVITY_BYTES));
        }
    }
    out
}

/// Save the report in the Downloads folder (private to you) and return
/// where it is.
pub fn save(p: &AppPaths, status: &[String]) -> Result<PathBuf, String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = downloads(&p.home_dir).join(format!("sauron-bug-report-{stamp}.txt"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|e| format!("Couldn't save the bug report in {}: {e}", path.display()))?;
    file.write_all(text(p, status).as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("Couldn't save the bug report: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn the_report_has_what_a_bug_needs_and_no_secrets() {
        let home = std::env::temp_dir().join(format!("bc-report-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let p = AppPaths::from_home(home.clone());
        fs::create_dir_all(home.join("Downloads")).unwrap();
        fs::create_dir_all(home.join(".config")).unwrap();
        fs::write(
            home.join(".config/user-dirs.dirs"),
            "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
        )
        .unwrap();
        fs::create_dir_all(&p.data_dir).unwrap();
        let activity: String = (0..400).map(|i| format!("event {i}\n")).collect();
        // Everything, not just recent lines.
        fs::write(&p.audit_log, activity).unwrap();
        fs::write(p.data_dir.join(crate::manik::FILE), "E 0 secret\n").unwrap();
        let path = save(&p, &["Screenshots: watching".into()]).unwrap();
        assert!(path.starts_with(home.join("Downloads")));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(&crate::cli::version_text()));
        assert!(text.contains("Screenshots: watching"));
        assert!(text.contains("event 0\n") && text.contains("event 399"));
        assert!(!text.contains("secret"), "the detailed log stays out");
        fs::remove_dir_all(home).unwrap();
    }
}
