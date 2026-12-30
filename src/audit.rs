use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const DEFAULT_MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ROTATE_RETRIES: usize = 128;

#[derive(Debug)]
pub enum AuditError {
    InvalidPath(PathBuf),
    SymlinkDetected(PathBuf),
    NotRegularFile(PathBuf),
    NotDirectory(PathBuf),
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuditError::InvalidPath(path) => {
                write!(f, "Invalid audit log path: {}", path.display())
            }
            AuditError::SymlinkDetected(path) => {
                write!(f, "Refusing symlink at {}", path.display())
            }
            AuditError::NotRegularFile(path) => {
                write!(f, "Expected regular file at {}", path.display())
            }
            AuditError::NotDirectory(path) => {
                write!(f, "Expected directory at {}", path.display())
            }
            AuditError::Io { path, source } => {
                write!(f, "Audit log I/O error at {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for AuditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AuditError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuditLogger {
    log_path: PathBuf,
    max_bytes: u64,
    lock: Arc<Mutex<()>>,
}

impl AuditLogger {
    pub fn new(log_path: PathBuf) -> Self {
        Self::with_max_bytes(log_path, DEFAULT_MAX_BYTES)
    }

    pub fn with_max_bytes(log_path: PathBuf, max_bytes: u64) -> Self {
        Self {
            log_path,
            max_bytes,
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn log_event(&self, event: &str, detail: &str) -> Result<(), AuditError> {
        self.log_events(&[(event, detail)])
    }

    /// Several events at once, waiting for the disk only once.
    pub fn log_events<S: AsRef<str>>(&self, events: &[(S, S)]) -> Result<(), AuditError> {
        if events.is_empty() {
            return Ok(());
        }
        if self.log_path.as_os_str().is_empty() || self.log_path.file_name().is_none() {
            return Err(AuditError::InvalidPath(self.log_path.clone()));
        }
        let Some(parent) = self.log_path.parent() else {
            return Err(AuditError::InvalidPath(self.log_path.clone()));
        };
        if parent.as_os_str().is_empty() {
            return Err(AuditError::InvalidPath(self.log_path.clone()));
        }

        let ts = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
        let mut line = String::new();
        for (event, detail) in events {
            let (event, detail) = (
                sanitize_field(event.as_ref()),
                sanitize_field(detail.as_ref()),
            );
            line.push_str(&format!("[{ts}] {event}: {detail}\n"));
        }

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let dir_file = ensure_secure_parent_dir(parent)?;

        for _ in 0..MAX_ROTATE_RETRIES {
            let mut file = open_log_file(&self.log_path)?;
            let fd_meta = file.metadata().map_err(|err| AuditError::Io {
                path: self.log_path.clone(),
                source: err,
            })?;
            if !fd_meta.file_type().is_file() {
                return Err(AuditError::NotRegularFile(self.log_path.clone()));
            }
            if (fd_meta.mode() & 0o777) != 0o600 {
                file.set_permissions(Permissions::from_mode(0o600))
                    .map_err(|err| AuditError::Io {
                        path: self.log_path.clone(),
                        source: err,
                    })?;
            }

            flock_exclusive(file.as_raw_fd()).map_err(|err| AuditError::Io {
                path: self.log_path.clone(),
                source: err,
            })?;

            // Re-verify that our locked fd still points to the active path inode
            // (a concurrent process may have rotated it while we waited for flock).
            match fs::symlink_metadata(&self.log_path) {
                Ok(path_meta) => {
                    if path_meta.file_type().is_symlink() {
                        return Err(AuditError::SymlinkDetected(self.log_path.clone()));
                    }
                    if !path_meta.file_type().is_file() {
                        return Err(AuditError::NotRegularFile(self.log_path.clone()));
                    }
                    if (fd_meta.dev(), fd_meta.ino()) != (path_meta.dev(), path_meta.ino()) {
                        drop(file);
                        continue;
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    drop(file);
                    continue;
                }
                Err(err) => {
                    return Err(AuditError::Io {
                        path: self.log_path.clone(),
                        source: err,
                    });
                }
            }

            // Re-read length after acquiring flock so concurrent appends are reflected.
            let current_len = file
                .metadata()
                .map_err(|err| AuditError::Io {
                    path: self.log_path.clone(),
                    source: err,
                })?
                .len();

            if current_len > 0 && current_len.saturating_add(line.len() as u64) > self.max_bytes {
                let backup_path = rotated_path(&self.log_path);
                match fs::symlink_metadata(&backup_path) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(AuditError::SymlinkDetected(backup_path));
                        }
                        if !meta.file_type().is_file() {
                            return Err(AuditError::NotRegularFile(backup_path));
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => {
                        return Err(AuditError::Io {
                            path: backup_path,
                            source: err,
                        });
                    }
                }

                fs::rename(&self.log_path, &backup_path).map_err(|err| AuditError::Io {
                    path: self.log_path.clone(),
                    source: err,
                })?;

                let new_file = open_log_file(&self.log_path)?;
                let new_meta = new_file.metadata().map_err(|err| AuditError::Io {
                    path: self.log_path.clone(),
                    source: err,
                })?;
                if !new_meta.file_type().is_file() {
                    return Err(AuditError::NotRegularFile(self.log_path.clone()));
                }
                if (new_meta.mode() & 0o777) != 0o600 {
                    new_file
                        .set_permissions(Permissions::from_mode(0o600))
                        .map_err(|err| AuditError::Io {
                            path: self.log_path.clone(),
                            source: err,
                        })?;
                }

                // Lock new fd before dropping old fd.
                flock_exclusive(new_file.as_raw_fd()).map_err(|err| AuditError::Io {
                    path: self.log_path.clone(),
                    source: err,
                })?;

                let _ = dir_file.sync_all();

                // Verify new_file still matches the active path inode.
                match fs::symlink_metadata(&self.log_path) {
                    Ok(path_meta)
                        if !path_meta.file_type().is_symlink()
                            && path_meta.file_type().is_file()
                            && (new_meta.dev(), new_meta.ino())
                                == (path_meta.dev(), path_meta.ino()) =>
                    {
                        drop(file);
                        file = new_file;
                    }
                    Ok(path_meta) if path_meta.file_type().is_symlink() => {
                        return Err(AuditError::SymlinkDetected(self.log_path.clone()));
                    }
                    Ok(path_meta) if !path_meta.file_type().is_file() => {
                        return Err(AuditError::NotRegularFile(self.log_path.clone()));
                    }
                    _ => {
                        drop(new_file);
                        drop(file);
                        continue;
                    }
                }
            }

            file.write_all(line.as_bytes())
                .map_err(|err| AuditError::Io {
                    path: self.log_path.clone(),
                    source: err,
                })?;
            file.flush().map_err(|err| AuditError::Io {
                path: self.log_path.clone(),
                source: err,
            })?;
            file.sync_data().map_err(|err| AuditError::Io {
                path: self.log_path.clone(),
                source: err,
            })?;

            let _ = flock_unlock(file.as_raw_fd());
            return Ok(());
        }

        Err(AuditError::Io {
            path: self.log_path.clone(),
            source: io::Error::other("exceeded rotation retry limit while acquiring audit.log"),
        })
    }
}

/// One line of plain text: control characters (line breaks, terminal escape
/// codes) and text-direction overrides, which could hide or fake entries
/// when the log is read in a terminal, become spaces.
fn sanitize_field(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            let bidi = matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            if c.is_control() || bidi {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn rotated_path(log_path: &Path) -> PathBuf {
    let mut os = log_path.as_os_str().to_os_string();
    os.push(".1");
    PathBuf::from(os)
}

fn open_log_file(path: &Path) -> Result<File, AuditError> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|err| match err.raw_os_error() {
            Some(libc::ELOOP) => AuditError::SymlinkDetected(path.to_path_buf()),
            Some(libc::ENXIO) | Some(libc::EISDIR) => {
                AuditError::NotRegularFile(path.to_path_buf())
            }
            _ => AuditError::Io {
                path: path.to_path_buf(),
                source: err,
            },
        })
}

fn open_secure_dir(path: &Path) -> Result<File, AuditError> {
    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|err| match err.raw_os_error() {
            Some(libc::ELOOP) => AuditError::SymlinkDetected(path.to_path_buf()),
            Some(libc::ENOTDIR) => AuditError::NotDirectory(path.to_path_buf()),
            _ => AuditError::Io {
                path: path.to_path_buf(),
                source: err,
            },
        })?;

    let meta = dir_file.metadata().map_err(|err| AuditError::Io {
        path: path.to_path_buf(),
        source: err,
    })?;
    if !meta.is_dir() {
        return Err(AuditError::NotDirectory(path.to_path_buf()));
    }
    if (meta.mode() & 0o777) != 0o700 {
        dir_file
            .set_permissions(Permissions::from_mode(0o700))
            .map_err(|err| AuditError::Io {
                path: path.to_path_buf(),
                source: err,
            })?;
    }
    Ok(dir_file)
}

fn ensure_secure_parent_dir(parent: &Path) -> Result<File, AuditError> {
    match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(AuditError::SymlinkDetected(parent.to_path_buf()));
            }
            if !meta.is_dir() {
                return Err(AuditError::NotDirectory(parent.to_path_buf()));
            }
            return open_secure_dir(parent);
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => {
            return Err(AuditError::Io {
                path: parent.to_path_buf(),
                source: err,
            });
        }
    }

    // Walk up only until the deepest existing ancestor so pre-existing host symlinks
    // above the workspace/home root (e.g. /home/user/goinfre) are tolerated, while
    // symlinked directories inside or at the app subtree are refused.
    let mut base: Option<PathBuf> = None;
    for ancestor in parent.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(AuditError::SymlinkDetected(ancestor.to_path_buf()));
                }
                if !meta.is_dir() {
                    return Err(AuditError::NotDirectory(ancestor.to_path_buf()));
                }
                base = Some(ancestor.to_path_buf());
                break;
            }
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(AuditError::Io {
                    path: ancestor.to_path_buf(),
                    source: err,
                });
            }
        }
    }

    let base_dir = base.ok_or_else(|| AuditError::InvalidPath(parent.to_path_buf()))?;
    let rel = parent
        .strip_prefix(&base_dir)
        .map_err(|_| AuditError::InvalidPath(parent.to_path_buf()))?;

    let mut cur = base_dir;
    for comp in rel.components() {
        cur.push(comp);
        match DirBuilder::new().mode(0o700).create(&cur) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(&cur).map_err(|meta_err| AuditError::Io {
                    path: cur.clone(),
                    source: meta_err,
                })?;
                if meta.file_type().is_symlink() {
                    return Err(AuditError::SymlinkDetected(cur));
                }
                if !meta.is_dir() {
                    return Err(AuditError::NotDirectory(cur));
                }
            }
            Err(err) => {
                return Err(AuditError::Io {
                    path: cur,
                    source: err,
                });
            }
        }
        let _ = open_secure_dir(&cur)?;
    }

    open_secure_dir(parent)
}

fn flock_exclusive(fd: RawFd) -> io::Result<()> {
    loop {
        let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(err);
    }
}

fn flock_unlock(fd: RawFd) -> io::Result<()> {
    loop {
        let rc = unsafe { libc::flock(fd, libc::LOCK_UN) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(err);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn unit_invalid_empty_and_root_paths_rejected() {
        let empty = AuditLogger::new(PathBuf::from(""));
        assert!(matches!(
            empty.log_event("EV", "det"),
            Err(AuditError::InvalidPath(_))
        ));

        let no_parent = AuditLogger::new(PathBuf::from("audit.log"));
        assert!(matches!(
            no_parent.log_event("EV", "det"),
            Err(AuditError::InvalidPath(_))
        ));

        let root = AuditLogger::new(PathBuf::from("/"));
        assert!(matches!(
            root.log_event("EV", "det"),
            Err(AuditError::InvalidPath(_))
        ));
    }

    #[test]
    fn unit_sanitize_field_replaces_cr_lf_nul() {
        assert_eq!(sanitize_field("a\r\nb\0c"), "a  b c");
        assert_eq!(sanitize_field("x\x1b[2Jy\u{202e}z\u{9b}"), "x [2Jy z ");
    }

    #[test]
    fn unit_default_max_bytes_is_4_mib() {
        assert_eq!(DEFAULT_MAX_BYTES, 4 * 1024 * 1024);
        let logger = AuditLogger::new(PathBuf::from("/tmp/x/audit.log"));
        assert_eq!(logger.max_bytes(), 4 * 1024 * 1024);
    }

    #[test]
    fn unit_allows_existing_symlink_above_home_like_goinfre() {
        let tmp = TestDir::new("goinfre_anc");
        let real_mount = tmp.path.join("real_mount");
        let symlink_goinfre = tmp.path.join("goinfre");
        fs::create_dir_all(&real_mount).unwrap();
        std::os::unix::fs::symlink(&real_mount, &symlink_goinfre).unwrap();

        let existing_home = symlink_goinfre.join("test_home");
        fs::create_dir_all(&existing_home).unwrap();

        let log_path = existing_home
            .join(".local")
            .join("share")
            .join("screenguard")
            .join("audit.log");
        let logger = AuditLogger::new(log_path.clone());
        logger.log_event("TEST", "under symlinked mount").unwrap();
        assert!(log_path.exists());
    }

    #[test]
    fn several_events_at_once_are_logged_as_one_by_one() {
        let tmp = TestDir::new("audit_together");
        let read = |name: &str, log: &dyn Fn(&AuditLogger)| {
            let path = tmp.path.join("logs").join(name);
            log(&AuditLogger::new(path.clone()));
            let text = fs::read_to_string(path).unwrap_or_default();
            // Without their times.
            let lines = text
                .lines()
                .map(|l| l.split_once("] ").unwrap().1.to_owned());
            lines.collect::<Vec<_>>()
        };
        let events = [("a", "one"), ("b", "two\nlines"), ("a", "three")];
        let alone = read("alone.log", &|l| {
            events.iter().for_each(|(e, d)| l.log_event(e, d).unwrap())
        });
        let together = read("together.log", &|l| l.log_events(&events).unwrap());
        assert_eq!(alone.len(), 3);
        assert_eq!(together, alone);
        assert!(read("none.log", &|l| l.log_events::<&str>(&[]).unwrap()).is_empty());
    }
}
