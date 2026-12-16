//! The Focus folder's `.trash`: trashing notes, listing, restoring and
//! deleting them, and the index that remembers where each came from.
use super::{
    files::{inside, outside},
    folder_problem, join_path,
    notes::fit_restore_name,
    path_problem, read_text, write, Note, FORBIDDEN,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// The trash folder, which must be a real folder (or not there yet).
fn trash_dir(dir: &Path) -> io::Result<PathBuf> {
    let bin = dir.join(".trash");
    match fs::symlink_metadata(&bin) {
        Ok(m) if !m.is_dir() || m.file_type().is_symlink() => Err(outside()),
        _ => Ok(bin),
    }
}

/// Moves a note to the Focus folder's `.trash` (where Obsidian keeps its
/// own trash), so a deleted note can still be got back. Returns where it
/// went (`None`: it was never saved).
pub fn trash(dir: &Path, path: &str) -> io::Result<Option<PathBuf>> {
    let from = inside(dir, &format!("{path}.md"))?;
    if !fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let bin = trash_dir(dir)?;
    fs::create_dir_all(&bin)?;
    let mut to = bin.join(format!("{name}.md"));
    let mut i = 2;
    while to.exists() {
        to = bin.join(format!("{name} {i}.md"));
        i += 1;
    }
    // Remember where it came from and its original name, so Restore can put it
    // back under the right name even if another folder trashed a same-named note.
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    let file = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let when = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let index_path = bin.join(TRASH_INDEX);
    let had_index = index_path.exists();
    // An index that exists but can't be read is never overwritten.
    let prev_index = read_trash_index(dir)?;
    let mut index = prev_index.clone();
    index.retain(|e| e.file != file);
    index.push(TrashEntry {
        file,
        folder: folder.to_string(),
        when,
        name: Some(name.to_string()),
    });
    // Record the trash metadata before moving the note so an unwritable index
    // fails cleanly without stranding the note in `.trash` without its folder.
    write_trash_index(dir, &index)?;
    if let Err(e) = fs::rename(&from, &to) {
        if had_index {
            let _ = write_trash_index(dir, &prev_index);
        } else {
            let _ = fs::remove_file(&index_path);
        }
        return Err(e);
    }
    Ok(Some(to))
}

/// Where Sauron notes each trashed note's folder and original name (a hidden
/// file in the trash, which Obsidian ignores):
/// `file\tfolder\tunix time[\toriginal name]` lines.
pub(super) const TRASH_INDEX: &str = ".sauron-trash";

#[derive(Clone)]
struct TrashEntry {
    file: String,
    folder: String,
    when: u64,
    name: Option<String>,
}

fn read_trash_index(dir: &Path) -> io::Result<Vec<TrashEntry>> {
    let text = match read_text(&trash_dir(dir)?.join(TRASH_INDEX)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let file = p.next()?.to_string();
            let folder = p.next()?.to_string();
            let when = p.next()?.parse().ok()?;
            let name = p
                .next()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string);
            (!file.is_empty() && !file.contains('/') && folder_problem_or_top(&folder)).then_some(
                TrashEntry {
                    file,
                    folder,
                    when,
                    name,
                },
            )
        })
        .collect())
}

fn folder_problem_or_top(folder: &str) -> bool {
    folder.is_empty() || folder_problem(folder).is_none()
}

fn write_trash_index(dir: &Path, index: &[TrashEntry]) -> io::Result<()> {
    // A tab or a line break inside a field would break the rows, or forge one.
    let clean = |s: &str| !s.contains(['\t', '\r', '\n']);
    let text: String = index
        .iter()
        .filter(|e| clean(&e.file) && clean(&e.folder))
        .map(|e| match e.name.as_deref() {
            Some(name) if !name.contains(['\t', '\r', '\n']) => {
                format!("{}\t{}\t{}\t{name}\n", e.file, e.folder, e.when)
            }
            _ => format!("{}\t{}\t{}\n", e.file, e.folder, e.when),
        })
        .collect();
    write(&trash_dir(dir)?, TRASH_INDEX, &text).map(|_| ())
}

/// A note in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// Its file's name in the trash (`Exam plan 2.md`).
    pub file: String,
    /// The name it had, and the folder it was in (`""`: the top level;
    /// also for notes trashed before Sauron kept track, or by Obsidian).
    pub name: String,
    pub folder: String,
    /// When it was trashed, as far as known.
    pub when: Option<SystemTime>,
}

/// The notes in the trash, the most recently trashed first.
pub fn list_trash(dir: &Path) -> Vec<Trashed> {
    let index = read_trash_index(dir).unwrap_or_default();
    let Ok(entries) = trash_dir(dir).and_then(fs::read_dir) else {
        return Vec::new();
    };
    let mut out: Vec<Trashed> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let file = e.file_name().to_str()?.to_string();
            let stem = file.strip_suffix(".md")?.to_string();
            if stem.starts_with('.') {
                return None;
            }
            let known = index.iter().find(|k| k.file == file);
            let when = known
                .map(|k| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(k.when))
                .or_else(|| e.metadata().and_then(|m| m.modified()).ok());
            let name = known.and_then(|k| k.name.clone()).unwrap_or(stem);
            Some(Trashed {
                file,
                name,
                folder: known.map(|k| k.folder.clone()).unwrap_or_default(),
                when,
            })
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when).then(a.name.cmp(&b.name)));
    out
}

fn sanitize_restore_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            c if c == '/' || FORBIDDEN.contains(&c) => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() {
        "Restored note".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The error for a file that isn't a note in the trash.
fn not_trashed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a trashed note")
}

/// Puts a trashed note back in its folder. A name already taken there gets
/// " (restored)". Returns the note's new path (`School/Exam plan`).
pub fn restore(dir: &Path, t: &Trashed, notes: &[Note]) -> io::Result<String> {
    if t.file.is_empty()
        || t.file.contains(['/', '\0'])
        || t.file.starts_with('.')
        || !t.file.ends_with(".md")
    {
        return Err(not_trashed());
    }
    if let Some(problem) = folder_problem(&t.folder) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, problem));
    }
    let from = trash_dir(dir)?.join(&t.file);
    // A real file in the trash: never a folder or a link.
    if !fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
        return Err(not_trashed());
    }
    let base = sanitize_restore_name(&t.name);
    let mut name = fit_restore_name(&base, "");
    let mut n = 1;
    let taken = |name: &str| {
        let p = join_path(&t.folder, name);
        path_problem(&t.folder, name, notes, None).is_some() || dir.join(format!("{p}.md")).exists()
    };
    while taken(&name) {
        let suffix = if n == 1 {
            " (restored)".to_string()
        } else {
            format!(" (restored {n})")
        };
        name = fit_restore_name(&base, &suffix);
        n += 1;
        if n > 50 {
            return Err(io::Error::other("no free name to restore it under"));
        }
    }
    let path = join_path(&t.folder, &name);
    let to = inside(dir, &format!("{path}.md"))?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&from, &to)?;
    if let Ok(mut index) = read_trash_index(dir) {
        index.retain(|e| e.file != t.file);
        let _ = write_trash_index(dir, &index);
    }
    Ok(path)
}

/// Deletes a trashed note for good.
pub fn delete_trashed(dir: &Path, file: &str) -> io::Result<()> {
    if file.contains('/') || file.starts_with('.') || !file.ends_with(".md") {
        return Err(not_trashed());
    }
    let target = trash_dir(dir)?.join(file);
    if !fs::symlink_metadata(&target).is_ok_and(|m| m.is_file()) {
        return Err(not_trashed());
    }
    fs::remove_file(target)?;
    if let Ok(mut index) = read_trash_index(dir) {
        index.retain(|e| e.file != file);
        let _ = write_trash_index(dir, &index);
    }
    Ok(())
}
