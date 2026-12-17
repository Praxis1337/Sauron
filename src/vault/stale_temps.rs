//! Temporary files an interrupted write left in Sauron's data folder.
//!
//! A file there is replaced by writing a hidden copy named after it and
//! the writing process (`.<name>.<pid>`, or `.<name>.tmp.<pid>`: the bug
//! report's), then renaming the copy over it. A copy left by a write cut
//! short (a crash, a power cut) is never used again: it's deleted at the
//! next start, once its writer is surely gone. Earlier versions' detailed
//! log wrote its state like this (`.index.state.<pid>`).
use super::*;
use std::time::Duration;

/// A copy younger than this may still be being written by another copy of
/// Sauron (one closing for an update, say): left for the next start.
const SETTLED: Duration = Duration::from_secs(5 * 60);

/// The process id in a temporary copy's name, if the name is one's.
fn writer(name: &str) -> Option<u32> {
    let rest = name.strip_prefix('.')?;
    let (stem, pid) = rest.rsplit_once('.')?;
    let stem = stem.strip_suffix(".tmp").unwrap_or(stem);
    if stem.is_empty() || pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok()
}

/// Delete the temporary copies in `dir` (Sauron's data folder; not the
/// folders in it) whose writer isn't running (`alive`) and that weren't
/// changed for a few minutes before `now`. Only ever plain files: never a
/// folder or a link, nor anything not named like a copy. Returns how many
/// went.
pub fn remove_stale_temps(dir: &Path, now: SystemTime, alive: impl Fn(u32) -> bool) -> usize {
    let mut removed = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(writer) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let settled = meta
            .modified()
            .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age >= SETTLED));
        if !meta.is_file() || !settled || alive(pid) {
            continue;
        }
        if fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// [`remove_stale_temps`] on Sauron's data folder, now, with the processes
/// running on this computer.
pub fn remove_stale_data_temps(p: &AppPaths) -> usize {
    remove_stale_temps(&p.data_dir, SystemTime::now(), |pid| {
        Path::new("/proc").join(pid.to_string()).exists()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Far above any process id Linux hands out.
    const GONE: u32 = 999_999_999;

    #[test]
    fn copies_are_told_by_their_names() {
        assert_eq!(writer(".index.state.3002767"), Some(3002767));
        assert_eq!(writer(".bug-report.txt.tmp.42"), Some(42));
        assert_eq!(writer(".manik.head.7"), Some(7));
        for name in [
            "manifest.db",
            "index.state",
            "audit.log",
            ".index.state",
            ".index.state.",
            ".index.state.12a",
            ".12",
            "..12",
            "attendo-days.tmp",
            ".manik.key-left",
        ] {
            assert_eq!(writer(name), None, "{name}");
        }
    }

    #[test]
    fn only_settled_copies_of_gone_writers_go() {
        let dir = std::env::temp_dir().join(format!("sauron-stale-temps-{}", unique()));
        fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let old = now - Duration::from_secs(3 * 24 * 3600);
        let write = |name: &str, at: SystemTime| {
            let file = File::create(dir.join(name)).unwrap();
            file.set_modified(at).unwrap();
        };
        let left = format!(".index.state.{GONE}");
        write(&left, old);
        write(&format!(".bug-report.txt.tmp.{GONE}"), old);
        // Its writer still running, or just written: kept.
        let running = format!(".index.state.{}", std::process::id());
        write(&running, old);
        let fresh = format!(".audit.log.{GONE}");
        write(&fresh, now);
        // Sauron's own files and anything not named like a copy: kept.
        for name in ["manifest.db", "index.state", "audit.log", ".manik.key-left"] {
            write(name, old);
        }
        // Never a folder or a link.
        let folder = format!(".focus.{GONE}");
        fs::create_dir(dir.join(&folder)).unwrap();
        let link = format!(".link.{GONE}");
        std::os::unix::fs::symlink(dir.join("manifest.db"), dir.join(&link)).unwrap();
        let alive = |pid| pid == std::process::id();

        assert_eq!(remove_stale_temps(&dir, now, alive), 2);
        assert!(!dir.join(&left).exists());
        assert!(!dir.join(format!(".bug-report.txt.tmp.{GONE}")).exists());
        for kept in [&running, &fresh, &folder, &link] {
            assert!(fs::symlink_metadata(dir.join(kept)).is_ok(), "{kept}");
        }
        for name in ["manifest.db", "index.state", "audit.log", ".manik.key-left"] {
            assert!(dir.join(name).is_file(), "{name}");
        }
        // Once they're settled too.
        assert_eq!(
            remove_stale_temps(&dir, now + SETTLED, |_| false),
            2,
            "the running one's and the fresh one"
        );
        assert!(dir.join("manifest.db").is_file());
        fs::remove_dir_all(dir).unwrap();
    }
}
