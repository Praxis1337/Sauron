//! Notes and folders: loading them, checking names and paths, and making,
//! renaming or removing them.
use super::{
    files::{inside, read_text, several_at_once},
    join_path, Revision, FORBIDDEN, MAX_DEPTH, MAX_NAME_CHARS, TASKS_NOTE,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// One note: a `.md` file in the Focus folder, or in a folder inside it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note {
    /// The file's name without `.md`.
    pub name: String,
    /// The folder it's in, from the Focus folder (`School/C`); empty at the
    /// top.
    pub folder: String,
    pub text: String,
    pub modified: Option<SystemTime>,
    pub revision: Revision,
    /// Set when the file couldn't be read as UTF-8; kept listed so links
    /// won't create a new note over it, and refused by the editor and saver.
    pub read_only: bool,
}

impl Note {
    /// Where it is, from the Focus folder, without `.md`: `School/Exam plan`.
    pub fn path(&self) -> String {
        join_path(&self.folder, &self.name)
    }

    pub fn file(&self) -> String {
        format!("{}.md", self.path())
    }
}

/// Splits what's typed in the name field, `School/Exam plan`, into the
/// folder and the name. A trailing `/` leaves the name empty so validation
/// refuses it instead of silently dropping the slash.
pub fn split_path(typed: &str) -> (String, String) {
    let trimmed = typed.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(dir) = trimmed.strip_suffix('/') {
        let folders: Vec<&str> = dir
            .split('/')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        return (folders.join("/"), String::new());
    }
    let parts: Vec<&str> = trimmed
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    match parts.split_last() {
        Some((name, folders)) => (folders.join("/"), (*name).to_string()),
        None => (String::new(), String::new()),
    }
}

/// Why `folder` can't hold notes (`None`: it can).
pub fn folder_problem(folder: &str) -> Option<&'static str> {
    if folder.is_empty() {
        return None;
    }
    let bad = folder.split('/').any(|part| {
        part.is_empty()
            || part.starts_with('.')
            || part.chars().count() > MAX_NAME_CHARS
            || part
                .chars()
                .any(|c| c.is_control() || FORBIDDEN.contains(&c))
    });
    if bad {
        return Some(
            "Folder names can't be empty, start with a dot, or have \\ : * ? \" < > | # ^ [ ]",
        );
    }
    if folder.split('/').count() > MAX_DEPTH {
        return Some("That's too many folders deep.");
    }
    None
}

/// The note a `[[link]]` points at: by name, or by its path for
/// `[[School/Exam plan]]`.
pub fn find_note(notes: &[Note], target: &str) -> Option<usize> {
    let target = target.trim().trim_end_matches(".md");
    notes
        .iter()
        .position(|n| same_name(&n.path(), target))
        .or_else(|| notes.iter().position(|n| same_name(&n.name, target)))
}

/// Whether two names are one, whatever the case of their letters, accented
/// ones too.
pub fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || !(a.is_ascii() && b.is_ascii()) && a.to_lowercase() == b.to_lowercase()
}

/// Every folder notes are in (including parent folders that only hold
/// subfolders), sorted in tree order, each once.
pub fn folders(notes: &[Note]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in notes {
        if n.folder.is_empty() {
            continue;
        }
        push_with_parents(&mut out, &n.folder);
    }
    sort_tree(&mut out);
    out
}

/// Adds `folder` and each of its parent folders to `out`.
fn push_with_parents(out: &mut Vec<String>, folder: &str) {
    let mut cur = folder;
    loop {
        out.push(cur.to_string());
        match cur.rsplit_once('/') {
            Some((parent, _)) => cur = parent,
            None => break,
        }
    }
}

/// Sorts folders in tree order (case aside) and drops repeats.
fn sort_tree(out: &mut Vec<String>) {
    out.sort_by_key(|f| f.split('/').map(str::to_lowercase).collect::<Vec<String>>());
    out.dedup();
}

/// Whether `note` sits directly inside `folder` or inside one of its
/// subfolders.
pub fn note_in_folder(note: &Note, folder: &str) -> bool {
    folder_in_folder(&note.folder, folder)
}

/// Whether `path` is `folder` itself or a subfolder inside it.
pub fn folder_in_folder(path: &str, folder: &str) -> bool {
    !folder.is_empty()
        && (path == folder
            || path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/')))
}

/// Rewrites `path` when `old` is renamed or moved to `new` (`Some` only when
/// `path` is `old` or sits inside `old`).
pub fn rebase_folder_path(path: &str, old: &str, new: &str) -> Option<String> {
    if path == old {
        Some(new.to_string())
    } else {
        path.strip_prefix(old)
            .and_then(|rest| rest.strip_prefix('/'))
            .map(|rest| format!("{new}/{rest}"))
    }
}

/// Why moving or renaming folder `old` to `new` isn't allowed (`None`: it is).
pub fn folder_move_problem(
    old: &str,
    new: &str,
    existing_folders: &[String],
    dir: &Path,
) -> Option<&'static str> {
    if old.is_empty() || new.is_empty() {
        return Some("A folder needs a name.");
    }
    if let Some(why) = folder_problem(new) {
        return Some(why);
    }
    if new != old && folder_in_folder(new, old) {
        return Some("Can't move a folder into itself.");
    }
    for f in existing_folders {
        if let Some(rebased) = rebase_folder_path(f, old, new) {
            if let Some(why) = folder_problem(&rebased) {
                return Some(why);
            }
        }
    }
    let taken = existing_folders
        .iter()
        .any(|f| same_name(f, new) && !same_name(f, old));
    if taken {
        return Some("Another folder has that name.");
    }
    let from = dir.join(old);
    let to = dir.join(new);
    if to.exists() && !same_inode(&from, &to) {
        return Some("Another folder has that name.");
    }
    None
}

/// Every strict parent folder of `folder`, outermost first (`School/C/Labs`
/// gives `["School", "School/C"]`).
pub fn ancestor_folders(folder: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut cur = folder;
    while let Some((parent, _)) = cur.rsplit_once('/') {
        out.push(parent);
        cur = parent;
    }
    out.reverse();
    out
}

/// Every note in `dir` and the folders inside it (not dot-folders such as
/// `.obsidian` and `.trash`), the most recently changed first.
pub fn load_notes(dir: &Path) -> io::Result<Vec<Note>> {
    fs::create_dir_all(dir)?;
    let mut found = Vec::new();
    find_notes(dir, "", 0, &mut found)?;
    let mut notes = several_at_once(found, read_note);
    notes.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.name.cmp(&b.name)));
    Ok(notes)
}

/// A note's file, its folder and its name.
type Found = (PathBuf, String, String);

fn read_note((path, folder, name): Found) -> Note {
    let (text, read_only) = match read_text(&path) {
        Ok(text) => (text, false),
        Err(_) => (String::new(), true),
    };
    Note {
        revision: if read_only {
            Revision::Unreadable
        } else {
            Revision::of(&text)
        },
        name,
        folder,
        text,
        modified: fs::symlink_metadata(&path).and_then(|m| m.modified()).ok(),
        read_only,
    }
}

fn find_notes(dir: &Path, folder: &str, depth: usize, found: &mut Vec<Found>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file.starts_with('.') {
            continue;
        }
        // Real folders and files only: a link could lead out of the notes
        // folder, and saving would then write outside it; a pipe or device
        // would hang the read.
        let Ok(kind) = e.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                let inner = join_path(folder, file);
                // A folder that can't be read is left out, not an error.
                let _ = find_notes(&path, &inner, depth + 1, found);
            }
            continue;
        }
        let Some(name) = file.strip_suffix(".md") else {
            continue;
        };
        if !kind.is_file() || (folder.is_empty() && name == TASKS_NOTE) {
            continue;
        }
        let name = name.to_string();
        found.push((path, folder.to_string(), name));
    }
    Ok(())
}

/// Every folder under `dir` (not hidden ones like `.obsidian` or `.trash`),
/// as paths from it, empty ones included: a folder can exist before its
/// first note.
pub fn load_folders(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, folder: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // Not through links: a folder is a real directory here.
            let real_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if name.starts_with('.') || !real_dir || depth >= MAX_DEPTH {
                continue;
            }
            let inner = join_path(folder, name);
            walk(&path, &inner, depth + 1, out);
            out.push(inner);
        }
    }
    let mut out = Vec::new();
    walk(dir, "", 0, &mut out);
    out
}

/// Every folder to show: those holding notes and those made empty, each
/// once, parents included, in tree order.
pub fn all_folders(notes: &[Note], extra: &[String]) -> Vec<String> {
    let mut out = folders(notes);
    for f in extra {
        push_with_parents(&mut out, f);
    }
    sort_tree(&mut out);
    out
}

/// Makes a folder (and its parents) under `dir`, for notes to go in later.
pub fn make_folder(dir: &Path, folder: &str) -> io::Result<()> {
    if let Some(why) = folder_problem(folder) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    fs::create_dir_all(inside(dir, folder)?)
}

/// Removes an empty folder. One that still holds anything is refused.
pub fn remove_folder(dir: &Path, folder: &str) -> io::Result<()> {
    if folder.is_empty() || folder_problem(folder).is_some() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a folder"));
    }
    fs::remove_dir(inside(dir, folder)?)
}

/// Renames or moves a folder under `dir` (`old` and `new` are relative paths
/// such as `School/C` and `Archive/C`). Refuses collisions and moving a folder
/// into itself.
pub fn rename_folder(dir: &Path, old: &str, new: &str) -> io::Result<()> {
    if old.is_empty()
        || new.is_empty()
        || folder_problem(old).is_some()
        || folder_problem(new).is_some()
        || (new != old && folder_in_folder(new, old))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid folder rename",
        ));
    }
    let from = inside(dir, old)?;
    let to = inside(dir, new)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if to.exists() && !same_inode(&from, &to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "another folder has that name",
        ));
    }
    if !from.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "folder no longer exists",
        ));
    }
    fs::rename(from, to)?;
    Ok(())
}

/// A name for a new note that no note has yet ("Untitled", "Untitled 2"…).
pub fn new_note_name(notes: &[Note]) -> String {
    let taken = |n: &str| notes.iter().any(|x| same_name(&x.name, n));
    if !taken("Untitled") {
        return "Untitled".into();
    }
    (2..)
        .map(|i| format!("Untitled {i}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// Why `(folder, name)` can't be a note's path (`None`: it can).
/// `current_path` is the note being renamed or moved, if any.
pub fn path_problem(
    folder: &str,
    name: &str,
    notes: &[Note],
    current_path: Option<&str>,
) -> Option<&'static str> {
    if let Some(p) = folder_problem(folder) {
        return Some(p);
    }
    let n = name.trim();
    if n.is_empty() {
        return Some("A note needs a name.");
    }
    if n.chars()
        .any(|c| c.is_control() || c == '/' || FORBIDDEN.contains(&c))
        || n.starts_with('.')
    {
        return Some("Names can't have / \\ : * ? \" < > | # ^ [ ] or start with a dot.");
    }
    if folder.is_empty() && n.eq_ignore_ascii_case(TASKS_NOTE) {
        return Some("Tasks is taken by your task list.");
    }
    if n.chars().count() > MAX_NAME_CHARS {
        return Some("That name is too long.");
    }
    let candidate = join_path(folder, n);
    let taken = notes.iter().any(|x| {
        same_name(&x.path(), &candidate) && current_path.is_none_or(|c| !same_name(c, &x.path()))
    });
    if taken {
        return Some("Another note has that name.");
    }
    None
}

/// Why `name` can't be a top-level note's name (`None`: it can). `current` is
/// the note being renamed, if any.
pub fn name_problem(name: &str, notes: &[Note], current: Option<&str>) -> Option<&'static str> {
    path_problem("", name, notes, current)
}

fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!((fs::metadata(a), fs::metadata(b)), (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino())
}

/// Renames a note's file, or moves it to another folder: `old` and `new`
/// are paths from the Focus folder without `.md` (`School/Exam plan`). The
/// new place must be free.
pub fn rename(dir: &Path, old: &str, new: &str) -> io::Result<()> {
    let from = inside(dir, &format!("{old}.md"))?;
    let to = inside(dir, &format!("{new}.md"))?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    // Only a change of case on a case-insensitive disk may land on the same
    // file; anywhere else an existing file is another note.
    if to.exists() && !same_inode(&from, &to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a note has that name",
        ));
    }
    if from.exists() {
        fs::rename(from, to)?;
    }
    Ok(())
}

/// `base` cut short enough that, with `suffix`, it fits a note's name.
pub(super) fn fit_restore_name(base: &str, suffix: &str) -> String {
    let max_base = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
    let prefix: String = base.chars().take(max_base).collect();
    let prefix = prefix.trim_end();
    let prefix = if prefix.is_empty() { "Note" } else { prefix };
    format!("{prefix}{suffix}")
}
