//! Safe file access inside the Focus folder: reading text, replacing a file
//! whole, saving with conflict copies, and paths that never leave the folder.
use super::{join_path, notes::fit_restore_name, MAX_DEPTH};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Contents seen at load or after our last successful write. An unreadable
/// file must never be treated as a new one, even after a failed reload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Revision {
    #[default]
    Missing,
    Unreadable,
    Saved([u8; 32]),
}

impl Revision {
    pub fn of(text: &str) -> Self {
        use sha2::{Digest, Sha256};
        Self::Saved(Sha256::digest(text.as_bytes()).into())
    }

    /// Check the original contents before replacing a Markdown file. Comparing
    /// bytes also catches two edits within one filesystem timestamp. A file
    /// changed elsewhere is left as it is and `text` goes to a conflict copy
    /// beside it; the caller then loads the file again. A file that couldn't
    /// be read when loaded is never written over: what it holds now is
    /// unknown, so `text` always goes to a conflict copy.
    pub fn save(&mut self, dir: &Path, file: &str, text: &str) -> io::Result<Saved> {
        match self.save_in_place(dir, file, text)? {
            Some(stamp) => Ok(Saved::Written(stamp)),
            None => {
                let copy = save_conflict_copy(dir, file, text)?;
                Ok(Saved::Conflict { copy })
            }
        }
    }

    /// [`save`](Self::save), but `None` and nothing written when it needs a
    /// conflict copy. Several files can be saved at once this way; their
    /// copies can't, as two could pick the same name.
    pub fn save_in_place(
        &mut self,
        dir: &Path,
        file: &str,
        text: &str,
    ) -> io::Result<Option<Option<SystemTime>>> {
        let path = inside(dir, file)?;
        // It couldn't be read back.
        if text.len() as u64 > MAX_FILE {
            return Err(too_big());
        }
        let on_disk = match read_text(&path) {
            Ok(s) => Self::of(&s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::Missing,
            // No longer text, no longer a plain file, or no longer readable
            // (say, no permission): what it holds is unknown, so the copy
            // keeps the text, and the reload that follows pauses.
            Err(_) => Self::Unreadable,
        };
        let next = Self::of(text);
        if on_disk == next {
            *self = next;
            return Ok(Some(modified(dir, file)));
        }
        if on_disk != *self || *self == Self::Unreadable {
            return Ok(None);
        }
        let stamp = write(dir, file, text)?;
        *self = next;
        Ok(Some(stamp))
    }
}

/// How many files are read or written at once.
const AT_ONCE: usize = 8;

/// `each` done to every one of `files`, several at once when there are more
/// than a few: the home folder is a network disk on the campus computers,
/// where each file waits for an answer. The results come in the same order.
pub fn several_at_once<T: Send, R: Send>(files: Vec<T>, each: impl Fn(T) -> R + Sync) -> Vec<R> {
    use std::sync::{Mutex, PoisonError};
    if files.len() < 3 {
        return files.into_iter().map(each).collect();
    }
    let helpers = files.len().min(AT_ONCE) - 1;
    let left = Mutex::new(files.into_iter().enumerate());
    let done = Mutex::new(Vec::new());
    let work = || loop {
        let next = left.lock().unwrap_or_else(PoisonError::into_inner).next();
        let Some((i, file)) = next else { return };
        let result = (i, each(file));
        done.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(result);
    };
    std::thread::scope(|s| {
        for _ in 0..helpers {
            // One that can't start leaves its share to the others.
            let _ = std::thread::Builder::new().spawn_scoped(s, work);
        }
        work();
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// What saving a file did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// Written (or already so on disk): its new modification time.
    Written(Option<SystemTime>),
    /// It changed elsewhere since it was read, so it was left as it is and
    /// the text went to `copy` (a path from the Focus folder) instead.
    Conflict { copy: String },
}

/// Saves `text` beside `file` as `Name (Sauron conflict).md` (then
/// `Name (Sauron conflict 2).md`, …), never over an existing file. Returns
/// the copy's path from the Focus folder.
fn save_conflict_copy(dir: &Path, file: &str, text: &str) -> io::Result<String> {
    let (folder, name) = match file.rsplit_once('/') {
        Some((folder, name)) => (folder, name),
        None => ("", file),
    };
    let stem = name.strip_suffix(".md").unwrap_or(name);
    for i in 1..=100 {
        let suffix = if i == 1 {
            " (Sauron conflict)".to_string()
        } else {
            format!(" (Sauron conflict {i})")
        };
        let copy_name = format!("{}.md", fit_restore_name(stem, &suffix));
        let copy = join_path(folder, &copy_name);
        if fs::symlink_metadata(inside(dir, &copy)?).is_ok() {
            continue;
        }
        write(dir, &copy, text)?;
        return Ok(copy);
    }
    Err(io::Error::other("no free name for a conflict copy"))
}

/// The most Sauron reads from one Focus file.
pub const MAX_FILE: u64 = 4 * 1024 * 1024;

fn too_big() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "file is over 4 MiB")
}

/// Reads a regular file as text: never through a link, never waiting on a
/// pipe or device, and nothing over 4 MiB.
pub fn read_text(path: &Path) -> io::Result<String> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if meta.len() > MAX_FILE {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(too_big());
    }
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Replaces `path` whole through a temporary file beside it, so a crash
/// never leaves half a file. A stale temp (even a planted link) is removed
/// first, and the new one is never opened through a link. The file keeps its
/// permissions; a new one is private (0600).
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::{
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let (Some(parent), Some(base)) = (path.parent(), path.file_name()) else {
        return Err(outside());
    };
    let tmp = parent.join(format!(".{}.sauron-tmp", base.to_string_lossy()));
    let mode = fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map_or(0o600, |m| m.permissions().mode() & 0o777);
    // Removing a link removes the link, never what it points at.
    match fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&tmp)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(fs::Permissions::from_mode(mode)))
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    // The rename itself survives a crash once the folder is synced too.
    if let Ok(folder) = fs::File::open(parent) {
        let _ = folder.sync_all();
    }
    Ok(())
}

/// How many `.md` files are under `dir` (its dot-folders left out).
pub fn count_md(dir: &Path) -> usize {
    fn walk(dir: &Path, depth: usize) -> usize {
        let Ok(rd) = fs::read_dir(dir) else { return 0 };
        rd.filter_map(Result::ok)
            .map(|e| {
                let path = e.path();
                // Names that aren't UTF-8 are left out, as `load_notes` does.
                let name = e.file_name();
                let skip = name.to_str().is_none_or(|n| n.starts_with('.'));
                // Never through a link: it could lead out of the notes folder.
                let kind = e.file_type().ok();
                if skip {
                    0
                } else if kind.is_some_and(|t| t.is_dir()) && depth < MAX_DEPTH {
                    walk(&path, depth + 1)
                } else {
                    usize::from(
                        kind.is_some_and(|t| t.is_file())
                            && path.extension().is_some_and(|x| x == "md"),
                    )
                }
            })
            .sum()
    }
    walk(dir, 0)
}

/// The error for a path that would leave the notes folder.
pub(super) fn outside() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "not a path inside the notes folder",
    )
}

/// `rel` under `dir`, only through real folders: no absolute path, no `..`
/// or empty part, and no link anywhere along it (the last part may not
/// exist yet). Everything that writes, moves or deletes a note uses this.
pub(super) fn inside(dir: &Path, rel: &str) -> io::Result<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\0') {
        return Err(outside());
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let mut cur = dir.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || *part == "." || *part == ".." {
            return Err(outside());
        }
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => return Err(outside()),
            Ok(m) if i + 1 < parts.len() && !m.is_dir() => return Err(outside()),
            _ => {}
        }
    }
    Ok(cur)
}

/// Writes a file whole, through a temporary file, so a crash never leaves
/// half a note. Returns the new modification time.
pub fn write(dir: &Path, file: &str, text: &str) -> io::Result<Option<SystemTime>> {
    let path = inside(dir, file)?;
    fs::create_dir_all(path.parent().unwrap_or(dir))?;
    replace_file(&path, text.as_bytes())?;
    Ok(modified(dir, file))
}

/// When a file last changed (`None` when it doesn't exist). A link's own
/// time, never what it points at.
pub fn modified(dir: &Path, file: &str) -> Option<SystemTime> {
    fs::symlink_metadata(dir.join(file))
        .and_then(|m| m.modified())
        .ok()
}

/// Copies the `.md` files of `from` that `to` doesn't have yet (connecting a
/// vault): nothing is overwritten and the originals stay. Returns how many.
pub fn copy_missing(from: &Path, to: &Path) -> io::Result<usize> {
    if !from.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(to)?;
    let mut n = 0;
    for e in fs::read_dir(from)? {
        let path = e?.path();
        let Some(name) = path.file_name() else {
            continue;
        };
        if path.extension().is_some_and(|x| x == "md") && !to.join(name).exists() {
            fs::copy(&path, to.join(name))?;
            n += 1;
        }
    }
    Ok(n)
}
