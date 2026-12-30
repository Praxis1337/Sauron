//! The notes of interrupted moves. Encrypting a folder whose files don't fit
//! twice in the home moves them to the local disk first; until its encrypted
//! copy is set up, a note in the vault says where they are, so whatever stops
//! it half way, they can still be found.
//!
//! Here: writing, reading and dropping a note, and what it tells the person.
//! `mod.rs` keeps [`orphaned`](super::orphaned), `retained_backup` and
//! `delete_backup`, which look at a note too.
use super::*;

// A note is a folder, `.move-<the folder's id>`, holding these and
// `backup::RECORD`, where the files are. Older versions wrote only that one.
// The names are on people's disks: never change them.
/// Whose files they are.
const PATH: &str = "path";
/// The computer they're on.
const COMPUTER: &str = "computer";
/// How many bytes there are.
const SIZE: &str = "size";

/// Nothing was deleted from the folder yet: it has everything, whatever is
/// changed in it since, and the backup is a copy nobody needs. Older versions
/// didn't write this, so a note without it says nothing about that.
const UNTOUCHED: &str = "untouched";

/// Where an original moved to the local disk is noted before the folder is
/// emptied, until its encrypted copy is set up: if anything stops it half
/// way, the copy can still be found.
pub(super) fn move_journal(p: &AppPaths, path: &Path) -> PathBuf {
    p.vault_dir.join(format!(".move-{}", id(path)))
}
/// Note, before `path` is emptied, that its files are in the backup `kept`:
/// whose they are, on which computer, and how much there is.
#[cfg(test)]
pub(super) fn note_move(p: &AppPaths, path: &Path, kept: &Path) -> Result<()> {
    let stage = note(p, path, kept, kept)?;
    move_new(&stage.0, &move_journal(p, path))
}
/// The same for a copy that was just made. The note is ready before the
/// copy gets its name, and in its place right after: never one without the
/// other for longer than that.
pub(super) fn keep_noted(p: &AppPaths, path: &Path, copied: backup::Copied) -> Result<PathBuf> {
    let noted = note(p, path, copied.dir(), &copied.whole).and_then(|stage| {
        put(&stage.0.join(UNTOUCHED), b"1\n")?;
        sync_dir(&stage.0)?;
        Ok(stage)
    });
    let stage = match noted {
        Ok(stage) => stage,
        Err(e) => {
            copied.discard();
            return Err(e);
        }
    };
    let kept = copied.keep()?;
    if let Err(e) = move_new(&stage.0, &move_journal(p, path)) {
        backup::delete_unneeded(&kept);
        return Err(e);
    }
    Ok(kept)
}
/// Whether the folder of a noted move surely still has everything.
pub(super) fn untouched(p: &AppPaths, path: &Path) -> bool {
    move_journal(p, path).join(UNTOUCHED).is_file()
}
/// Before anything of the original is deleted.
pub(super) fn no_longer_untouched(p: &AppPaths, path: &Path) -> Result<()> {
    let journal = move_journal(p, path);
    match fs::remove_file(journal.join(UNTOUCHED)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(err(e)),
        Ok(()) => sync_dir(&journal),
    }
}
/// Drop a note whose backup can't be reached and isn't needed (see
/// [`pending_backup`]). Returns where that copy is, if it may still exist.
pub(super) fn forget_unreachable(p: &AppPaths, path: &Path) -> Result<Option<String>> {
    let journal = move_journal(p, path);
    if !journal.try_exists().map_err(err)? {
        return Ok(None);
    }
    let left = unfinished(p, &journal, Some(path.to_path_buf()));
    forget_move(p, path)?;
    let here = crate::share::discovery::local_hostname();
    Ok(left.and_then(|left| {
        let computer = left.computer.filter(|name| *name != here)?;
        Some(format!(
            "An unencrypted copy of {} is still at {} on the computer {computer}: delete it there.",
            path.display(),
            left.backup.display()
        ))
    }))
}
/// A note, not yet in its place, of files that are at `now` and will be at
/// `kept`.
fn note(p: &AppPaths, path: &Path, now: &Path, kept: &Path) -> Result<Temp> {
    let stage = Temp::new(&p.vault_dir)?;
    let computer = crate::share::discovery::local_hostname();
    let size = space::sizes(now, &p.vault_dir)?.plain.to_string();
    put(&stage.0.join(PATH), path.as_os_str().as_bytes())?;
    put(&stage.0.join(COMPUTER), computer.as_bytes())?;
    put(&stage.0.join(SIZE), size.as_bytes())?;
    backup::record(&stage.0, kept)?;
    Ok(stage)
}
/// Drop the note of a move, its files being surely in the folder. At once,
/// so half a note is never left.
pub(super) fn forget_move(p: &AppPaths, path: &Path) -> Result<()> {
    let aside = p
        .vault_dir
        .join(format!(".removed-{}-{}", id(path), unique()));
    move_new(&move_journal(p, path), &aside)?;
    sync_dir(&p.vault_dir)?;
    let _ = remove_staged_tree(&aside);
    Ok(())
}
/// Whether the backup `kept` is as complete as when it was noted.
fn whole(p: &AppPaths, path: &Path, kept: &Path) -> bool {
    let noted = fs::read_to_string(move_journal(p, path).join(SIZE));
    space::sizes(kept, &p.vault_dir)
        .is_ok_and(|now| noted.is_ok_and(|size| size == now.plain.to_string()))
}

// While its backup is checked, the original waits in the hidden folder next
// to its own, an empty closed folder being in its place: nothing can be saved
// into it any more, so what's compared is exactly what's then deleted.
/// The original, being compared with its backup.
const CHECKING: &str = "checking";
/// The original, found the same as its backup: what's left of it can go.
const CHECKED: &str = "checked";

/// Take the original of `path` out of everyone's reach, in one step. None
/// when nothing is in the folder.
pub(super) fn set_aside(path: &Path) -> Result<Option<PathBuf>> {
    if !has_entries(path)? {
        return Ok(None);
    }
    let holder = backup(path);
    if holder.try_exists().map_err(err)? {
        let m = fs::symlink_metadata(&holder).map_err(err)?;
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
            return Err(format!("Unsafe backup directory: {}", holder.display()));
        }
    } else {
        mkdir(&holder)?;
    }
    let aside = holder.join(CHECKING);
    if fs::symlink_metadata(&aside).is_ok() {
        // Only ever an empty one: `put_back` has been here first.
        guard(&aside, false)?;
        fs::remove_dir(&aside).map_err(err)?;
    }
    mkdir(&aside)?;
    guard(&aside, true)?;
    sync::exchange(path, &aside)?;
    sync_dir(&holder)?;
    sync_dir(path.parent().ok_or("Invalid folder")?)?;
    Ok(Some(aside))
}
/// Delete the original set `aside`, found the same as its backup. Its new
/// name says so first: stopped half way, the rest of it needs no comparing.
pub(super) fn delete_checked(path: &Path, aside: &Path) -> Result<()> {
    let checked = backup(path).join(CHECKED);
    move_new(aside, &checked)?;
    sync_dir(&backup(path))?;
    remove_staged_tree(&checked).map_err(err)?;
    drop_holder(path)
}
/// The hidden folder goes once nothing is in it.
fn drop_holder(path: &Path) -> Result<()> {
    let _ = fs::remove_dir(backup(path));
    sync_dir(path.parent().ok_or("Invalid folder")?)
}
/// Open an empty folder that stands in for another. Closed, or stopped in
/// the middle of [`sync::exchange`], its owner can't look in it.
pub(super) fn reopen(path: &Path) -> Result<()> {
    let shut = fs::symlink_metadata(path).is_ok_and(|m| m.mode() & 0o500 != 0o500);
    if shut {
        guard(path, false)?;
    }
    Ok(())
}
/// Put an original that was set aside back in its place.
pub(super) fn put_back(path: &Path) -> Result<()> {
    put_back_from(path, &backup(path).join(CHECKING))
}
fn put_back_from(path: &Path, aside: &Path) -> Result<()> {
    if fs::symlink_metadata(aside).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Ok(());
    }
    // Stopped before it took the folder's place: it's only the empty one.
    reopen(aside)?;
    if has_entries(aside)? {
        if fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
            move_new(aside, path)?;
            return drop_holder(path);
        }
        reopen(path)?;
        if has_entries(path)? {
            return Err(format!(
                "Files appeared in {} while its own were set aside in {}. Move one of them somewhere else, then try again.",
                path.display(),
                aside.display()
            ));
        }
        sync::exchange(path, aside)?;
        sync_dir(&backup(path))?;
    }
    fs::remove_dir(aside).map_err(err)?;
    drop_holder(path)
}
/// Before a folder is encrypted: whatever an interrupted move left of its
/// original is back in it, or gone if its backup was found the same.
pub(in crate::vault) fn tidy_move(p: &AppPaths, path: &Path) -> Result<()> {
    if fs::symlink_metadata(move_journal(p, path)).is_err() {
        return Ok(());
    }
    put_back(path)?;
    let checked = backup(path).join(CHECKED);
    if checked.try_exists().map_err(err)? {
        let kept = pending_backup(p, path)?;
        if kept.is_some_and(|kept| whole(p, path, &kept)) {
            nothing_mounted_in(&checked)?;
            remove_staged_tree(&checked).map_err(err)?;
            drop_holder(path)?;
        } else {
            // The backup lost something since: this may be all that's left.
            put_back_from(path, &checked)?;
        }
    }
    if closed(path) {
        guard(path, false)?;
    }
    Ok(())
}
/// The folders of every noted move that can be used where they are.
fn noted(p: &AppPaths) -> Vec<PathBuf> {
    let notes = fs::read_dir(&p.vault_dir).into_iter().flatten().flatten();
    notes
        .filter(|e| e.file_name().to_string_lossy().starts_with(".move-"))
        .filter_map(|e| fs::read(e.path().join(PATH)).ok())
        .map(|path| PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
        .filter(|path| validate(p, path, false).is_ok())
        .collect()
}
/// Originals still aside after Sauron was stopped go back in their folders,
/// so nobody finds theirs empty.
pub(super) fn put_back_stopped(p: &AppPaths) {
    let stopped = || {
        let mut folders = noted(p);
        folders.retain(|path| backup(path).join(CHECKING).exists());
        folders
    };
    if stopped().is_empty() {
        return;
    }
    // Aside on purpose while a folder is being encrypted, here or elsewhere.
    let Some(_lock) = operation_lock_now(p) else {
        return;
    };
    for path in stopped() {
        let _ = put_back(&path);
    }
}
/// Before the notes go with the whole vault: every folder has back what was
/// aside, and is open.
pub(in crate::vault) fn undo_moves(p: &AppPaths) -> Result<()> {
    for path in noted(p) {
        // Encrypted since: it's one of the vault's.
        if store(p, &path).exists() {
            continue;
        }
        put_back(&path)?;
        put_back_from(&path, &backup(&path).join(CHECKED))?;
        if closed(&path) {
            guard(&path, false)?;
        }
    }
    Ok(())
}

/// The encrypted copies of `path` that interrupted imports left half made.
/// None unless its backup is as complete as when it was noted: one of them
/// could have the only copy of a file.
pub(in crate::vault) fn leftover_copies(p: &AppPaths, path: &Path, kept: &Path) -> Vec<PathBuf> {
    let whole = whole(p, path, kept);
    let stages = fs::read_dir(&p.vault_dir).into_iter().flatten().flatten();
    stages
        .filter(|e| whole && e.file_name().to_string_lossy().starts_with(".import-"))
        .map(|e| e.path())
        .filter(|stage| fs::read_to_string(stage.join("tag")).is_ok_and(|tag| tag == id(path)))
        .collect()
}
/// A folder moved to the local disk whose encryption stopped before it was
/// done: its files are in that backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfinished {
    /// Unknown when an older version noted it and nothing else tells.
    pub folder: Option<PathBuf>,
    /// Nothing is in the folder now.
    pub emptied: bool,
    pub backup: PathBuf,
    /// The backup is on this computer.
    pub here: bool,
    /// The computer it's on, when that was noted.
    computer: Option<String>,
}
impl Unfinished {
    /// Where its files are, and what to do.
    pub fn advice(&self) -> String {
        let files = if self.emptied {
            "Its files are"
        } else {
            "A copy of its files is"
        };
        let it = if self.folder.is_some() {
            "it"
        } else {
            "that folder"
        };
        let backup = self.backup.display();
        let here = crate::share::discovery::local_hostname();
        match &self.computer {
            _ if self.here => format!("{files} at {backup}, on this computer only. Encrypt {it} again before you use it: that finishes the job."),
            Some(name) if *name == here => format!("{files} not at {backup} any more, where Sauron put them on this computer."),
            Some(name) => format!("{files} at {backup} on the computer {name}. Log in there and encrypt {it} again."),
            None => format!("{files} at {backup} on the computer where it started. Log in there and encrypt {it} again."),
        }
    }
    /// Only where its files are, once its note is gone.
    pub(in crate::vault) fn place(&self) -> String {
        format!(
            "{} never finished encrypting: its files are at {}{}.",
            self.folder
                .as_ref()
                .map_or("A folder".into(), |f| f.display().to_string()),
            self.backup.display(),
            match &self.computer {
                _ if self.here => ", on this computer only".into(),
                Some(name) => format!(" on the computer {name}"),
                None => " on the computer where it started".into(),
            }
        )
    }
    /// The whole of it, in a line.
    pub fn says(&self) -> String {
        let folder = self.folder.as_ref();
        format!(
            "Encrypting {} didn't finish. {}",
            folder.map_or("a folder".into(), |f| f.display().to_string()),
            self.advice()
        )
    }
}
fn unfinished(p: &AppPaths, journal: &Path, folder: Option<PathBuf>) -> Option<Unfinished> {
    let noted = fs::read(journal.join(backup::RECORD)).ok()?;
    let files = |dir: &PathBuf| fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some());
    Some(Unfinished {
        emptied: !folder.as_ref().is_some_and(files),
        folder,
        backup: PathBuf::from(std::ffi::OsStr::from_bytes(&noted)),
        here: backup::recorded(p, journal).is_some(),
        computer: fs::read_to_string(journal.join(COMPUTER)).ok(),
    })
}
/// Every move noted and not finished. `known`: folders one may be about, for
/// the notes of older versions, which don't say.
pub fn unfinished_moves(p: &AppPaths, known: &[PathBuf]) -> Vec<Unfinished> {
    let mut found = Vec::new();
    for e in fs::read_dir(&p.vault_dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // Registered since: its files are in its encrypted copy.
        let Some(tag) = name
            .strip_prefix(".move-")
            .filter(|tag| !p.vault_dir.join(tag).exists())
        else {
            continue;
        };
        let noted = fs::read_to_string(e.path().join(PATH)).ok();
        let browsers = crate::browsers::BROWSERS.iter();
        let folder = noted
            .map(PathBuf::from)
            .into_iter()
            .chain(known.iter().cloned())
            .chain(browsers.map(|b| b.profile_dir(&p.home_dir)))
            .find(|folder| id(folder) == tag);
        found.extend(unfinished(p, &e.path(), folder));
    }
    found
}
/// An interrupted move must use the original verified copy, including when
/// the source was partly emptied or the user retries on another workstation.
/// None too when that copy can't be reached but the folder has everything.
pub(in crate::vault) fn pending_backup(p: &AppPaths, path: &Path) -> Result<Option<PathBuf>> {
    let journal = move_journal(p, path);
    match fs::symlink_metadata(&journal) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
        Ok(m) if m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0 => {
            let kept = backup::recorded(p, &journal);
            if kept.is_none() && untouched(p, path) && has_entries(path).unwrap_or(false) {
                return Ok(None);
            }
            kept.map(Some).ok_or_else(|| {
                match unfinished(p, &journal, Some(path.to_path_buf())) {
                    Some(left) => left.says(),
                    None => format!(
                        "An interrupted import of {} needs its original backup. Retry on the computer holding the backup recorded in {}.",
                        path.display(), journal.display()
                    ),
                }
            })
        }
        Ok(_) => Err(format!("Unsafe recovery directory: {}", journal.display())),
    }
}
