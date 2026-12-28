// One persistent cipher directory per original path. A successful import commits
// by atomically exchanging the original with a known empty mount-point inode.
mod mount;
mod password;
mod sync;
#[cfg(test)]
mod tests;

pub use mount::{
    clear_locked_folder, in_use, in_use_in, lock_folder, occupied_entries, occupied_path,
    open_elsewhere, surely_locked, unlocked_dirs, OCCUPIED, STILL_OPEN,
};
pub(super) use mount::{
    enroll_and_unlock, guard, is_mounted, lock, locked_count, reguard_locked,
    seal_and_verify_empty, unlock, unmount, unmount_once,
};
pub use password::change_password;
pub(super) use password::{finish_password_change, rewrap_copy};
pub(super) use sync::{flush_filesystem, remove_encryption_locked_skipping, sync_contents};
pub use sync::{
    removal_paths, remove_encryption, remove_encryption_skipping, DamagedFiles, RemoveError,
};

use super::*;
#[cfg(test)]
use mount::{clear_locked_folder_checked, gocryptfs_error, occupied_error};
use mount::{closed, crypt, mounted, unmount_view};
#[cfg(test)]
use sync::{exchange, sync_files, SyncMode};
use sync::{finish_import, import};

fn id(path: &Path) -> String {
    format!("sg-{:x}", Sha256::digest(path.as_os_str().as_bytes()))
}
pub(super) fn store(p: &AppPaths, path: &Path) -> PathBuf {
    p.vault_dir.join(id(path))
}
pub fn managed(p: &AppPaths, path: &Path) -> bool {
    store(p, path).exists()
}
/// A locked folder whose encrypted data is gone: closed (mode 000) as every
/// locked folder is, but with nothing in the vault to open it with, because
/// someone deleted that by hand. Only when the data surely isn't there; an
/// interrupted import, whose files are in its backup, isn't this.
pub fn orphaned(p: &AppPaths, path: &Path) -> bool {
    let gone = |place: PathBuf| {
        fs::symlink_metadata(place).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    };
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o777 == 0)
        && gone(store(p, path))
        && gone(move_journal(p, path))
}
/// Open an [`orphaned`] folder again (0700), so programs can use it as a new
/// one. Deletes nothing. Returns whether it was one.
pub(super) fn reopen_orphan(p: &AppPaths, path: &Path) -> Result<bool> {
    if !orphaned(p, path) {
        return Ok(false);
    }
    guard(path, false)?;
    Ok(true)
}
fn backup(path: &Path) -> PathBuf {
    path.parent()
        .unwrap()
        .join(format!(".screenguard-original-{}", id(path)))
}
/// Where an original moved to the local disk is noted before the folder is
/// emptied, until its encrypted copy is set up: if anything stops it half
/// way, the copy can still be found.
fn move_journal(p: &AppPaths, path: &Path) -> PathBuf {
    p.vault_dir.join(format!(".move-{}", id(path)))
}
/// Note, before `path` is emptied, that its files are in the backup `kept`:
/// whose they are, on which computer, and how much there is.
fn note_move(p: &AppPaths, path: &Path, kept: &Path) -> Result<()> {
    let stage = Temp::new(&p.vault_dir)?;
    let computer = crate::share::discovery::local_hostname();
    let size = space::sizes(kept, &p.vault_dir)?.plain.to_string();
    put(&stage.0.join("path"), path.as_os_str().as_bytes())?;
    put(&stage.0.join("computer"), computer.as_bytes())?;
    put(&stage.0.join("size"), size.as_bytes())?;
    backup::record(&stage.0, kept)?;
    move_new(&stage.0, &move_journal(p, path))
}
/// Drop the note of a move, its files being surely in the folder. At once,
/// so half a note is never left.
fn forget_move(p: &AppPaths, path: &Path) -> Result<()> {
    let aside = p
        .vault_dir
        .join(format!(".removed-{}-{}", id(path), unique()));
    move_new(&move_journal(p, path), &aside)?;
    sync_dir(&p.vault_dir)?;
    let _ = remove_staged_tree(&aside);
    Ok(())
}
/// The encrypted copies of `path` that interrupted imports left half made.
/// None unless its backup is as complete as when it was noted: one of them
/// could have the only copy of a file.
pub(super) fn leftover_copies(p: &AppPaths, path: &Path, kept: &Path) -> Vec<PathBuf> {
    let noted = fs::read_to_string(move_journal(p, path).join("size"));
    let whole = space::sizes(kept, &p.vault_dir)
        .is_ok_and(|now| noted.is_ok_and(|size| size == now.plain.to_string()));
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
    pub(super) fn place(&self) -> String {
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
        computer: fs::read_to_string(journal.join("computer")).ok(),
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
        let noted = fs::read_to_string(e.path().join("path")).ok();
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
pub(super) fn pending_backup(p: &AppPaths, path: &Path) -> Result<Option<PathBuf>> {
    let journal = move_journal(p, path);
    match fs::symlink_metadata(&journal) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
        Ok(m) if m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0 => {
            backup::recorded(p, &journal).map(Some).ok_or_else(|| {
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
pub fn retained_backup(p: &AppPaths, path: &Path) -> Option<PathBuf> {
    let root = store(p, path);
    if let Some(kept) = backup::recorded(p, &root) {
        return Some(kept);
    }
    if let Some(kept) = backup::recorded(p, &move_journal(p, path)) {
        return Some(kept);
    }
    let source_id = fs::read_to_string(root.join("source-id")).ok()?;
    let saved = backup(path).join("original");
    sync::same_inode(&identity(&saved).ok()?, &source_id).then_some(saved)
}
/// Delete the unencrypted copy of a folder kept from setup. Needs the folder
/// password, so someone at your unlocked desk can't throw it away, and only
/// ever removes that exact recorded copy.
pub fn delete_backup(p: &AppPaths, selected: &Path, pass: &str) -> Result<String> {
    // With nothing encrypted yet there's no password to ask for.
    let none = registered_folders(p).is_ok_and(|folders| folders.is_empty());
    let bad =
        pass.is_empty() || pass.len() > 1023 || pass.bytes().any(|b| matches!(b, 0 | 10 | 13));
    if bad && !none {
        return Err("Enter your current folder password.".into());
    }
    let _lock = operation_lock(p)?;
    let path = validate(p, selected, false)?;
    let root = store(p, &path);
    let missing = || "The original backup is no longer at the recorded path.".to_string();
    let saved = retained_backup(p, &path).ok_or_else(missing)?;
    if !root.try_exists().map_err(err)? {
        // Never encrypted: this could be the only copy of a file.
        if !sync::has_all_of(&path, &saved) {
            return Err(format!(
                "Not deleted: {} doesn't have everything that's in this backup. The files are at {}.",
                path.display(),
                saved.display()
            ));
        }
        let others = registered(p)?;
        if !others.is_empty() {
            face::check_password(p, &others, pass)?;
        }
    } else {
        if fs::read(root.join("path")).map_err(err)? != path.as_os_str().as_bytes() {
            return Err("Vault registration does not match the selected folder.".into());
        }
        let work = Temp::new(&p.vault_dir)?;
        rewrap_copy(p, &path, &gocryptfs_path(p)?, &work.0, pass, pass)?;
    }
    // A backup on the local disk is its own folder; one kept at home sits
    // inside the hidden folder next to the encrypted one.
    let journal = move_journal(p, &path);
    let on_disk = backup::recorded(p, &root).is_some() || backup::recorded(p, &journal).is_some();
    let holder = if on_disk {
        saved.clone()
    } else {
        // Told by its inode alone where the disk has another number: only
        // once the encrypted copy is known to be complete.
        if !root.join(sync::IMPORTED).is_file() {
            return Err(format!(
                "{} hasn't finished encrypting. Unlock it first, then delete the backup.",
                path.display()
            ));
        }
        backup(&path)
    };
    let m = fs::symlink_metadata(&holder).map_err(err)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } {
        return Err(format!("Unsafe backup directory: {}", holder.display()));
    }
    // The copy must still be the one recorded at setup, with nothing mounted inside.
    if retained_backup(p, &path).as_deref() != Some(saved.as_path()) {
        return Err(missing());
    }
    nothing_mounted_in(&holder)?;
    remove_staged_tree(&holder).map_err(|e| {
        format!(
            "Part of the original backup could not be deleted ({e}). Retry, or delete {} yourself.",
            holder.display()
        )
    })?;
    if on_disk {
        if root.join(backup::RECORD).try_exists().map_err(err)? {
            fs::remove_file(root.join(backup::RECORD)).map_err(err)?;
            sync_dir(&root)?;
        }
        let _ = forget_move(p, &path);
    } else {
        sync_dir(path.parent().ok_or("Invalid folder")?)?;
    }
    Ok(format!(
        "Original backup of {} deleted. Copies made before encryption may still exist in your school's server backups.",
        path.display()
    ))
}
fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path).map_err(err)
}
fn put(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = private_file(path)?;
    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(err)
}
fn identity(path: &Path) -> Result<String> {
    let m = fs::symlink_metadata(path).map_err(err)?;
    if !m.is_dir() {
        return Err(format!("Expected directory: {}", path.display()));
    }
    Ok(format!("{}:{}", m.dev(), m.ino()))
}
/// Whether anything is in `dir`.
fn has_entries(dir: &Path) -> Result<bool> {
    Ok(fs::read_dir(dir).map_err(err)?.next().is_some())
}
/// An encrypted folder on record, and why it can't be used where it is now
/// (it, or a folder it's in, became a link or a file), if it can't.
pub(super) struct Recorded {
    pub(super) path: PathBuf,
    pub(super) problem: Option<String>,
}
/// Every encrypted folder on record, and what's wrong with the records that
/// can't be read. One bad folder or record never hides the others: what's
/// open must always be seen, and closed.
pub(super) fn recorded(p: &AppPaths) -> Result<(Vec<Recorded>, Vec<String>)> {
    let (mut folders, mut unreadable) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(&p.vault_dir).map_err(err)? {
        let e = entry.map_err(err)?;
        if !e.file_name().to_string_lossy().starts_with("sg-") {
            continue;
        }
        let read = || -> Result<PathBuf> {
            if !e.file_type().map_err(err)?.is_dir() {
                return Err("Invalid vault registry".into());
            }
            let path = PathBuf::from(fs::read_to_string(e.path().join("path")).map_err(err)?);
            // Its id is made from its path, so the record is this folder's.
            if store(p, &path) != e.path() {
                return Err("Vault path mismatch".into());
            }
            Ok(path)
        };
        match read() {
            // The folder itself may have been deleted; its encrypted data is
            // still here.
            Ok(path) => folders.push(Recorded {
                problem: validate(p, &path, false).err(),
                path,
            }),
            Err(why) => unreadable.push(why),
        }
    }
    Ok((folders, unreadable))
}
/// Every encrypted folder, wherever something keeps it from being used. An
/// error when a record can't be read: the list can't be trusted then.
pub(super) fn folders(p: &AppPaths) -> Result<Vec<PathBuf>> {
    let (folders, unreadable) = recorded(p)?;
    match unreadable.into_iter().next() {
        Some(why) => Err(why),
        None => Ok(folders.into_iter().map(|f| f.path).collect()),
    }
}
/// The encrypted folders nothing is wrong with.
pub(super) fn usable(p: &AppPaths) -> Vec<PathBuf> {
    recorded(p).map_or(Vec::new(), |(folders, _)| {
        folders
            .into_iter()
            .filter(|f| f.problem.is_none())
            .map(|f| f.path)
            .collect()
    })
}
/// Every encrypted folder, for changing the vault itself: an error when
/// anything is wrong with any of them.
pub(super) fn registered(p: &AppPaths) -> Result<Vec<PathBuf>> {
    let (folders, unreadable) = recorded(p)?;
    if let Some(why) = unreadable.into_iter().next() {
        return Err(why);
    }
    folders
        .into_iter()
        .map(|f| f.problem.map_or(Ok(f.path), Err))
        .collect()
}
/// Recreate an enrolled folder that was deleted, so its encrypted data can be
/// opened or restored there again. The folder is only ever an empty mount
/// point, so a fresh empty directory replaces it; its identity record follows.
fn ensure_mount_point(p: &AppPaths, path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(err(e)),
    }
    let root = store(p, path);
    if root.join("restore-record").try_exists().map_err(err)? {
        return Err(format!(
            "{} was deleted while its encryption was being removed. Look for its restored files in the hidden .screenguard-restore- folder next to it.",
            path.display()
        ));
    }
    let parent = path.parent().ok_or("Invalid folder")?;
    // Parents such as ~/Documents may have been deleted along with it.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(parent)
        .map_err(err)?;
    mkdir(path)?;
    let temporary = root.join(format!(".mount-id-{}", unique()));
    put(&temporary, identity(path)?.as_bytes())?;
    fs::rename(&temporary, root.join("mount-id")).map_err(err)?;
    sync_dir(&root)?;
    sync_dir(parent)
}

/// Close again (mode 000) every locked folder left open to programs: when
/// the session ended without Sauron locking it (a power cut, a crash, a
/// program still using it at logout), its empty mount point would take files
/// unencrypted, and then couldn't be unlocked. One that has files already is
/// left as it is, so they can still be reached.
pub fn seal_left_open(p: &AppPaths) {
    let left = |path: &PathBuf| {
        let root = store(p, path);
        fs::symlink_metadata(path).is_ok_and(|m| {
            m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o777 != 0
        }) && root.join(sync::IMPORTED).is_file()
            && root.join("cipher/gocryptfs.conf").is_file()
            && !root.join("restore-record").exists()
            && matches!(mounted(path, &id(path)), Ok(false))
            && fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
    };
    if !p.vault_dir.is_dir() {
        return;
    }
    let open: Vec<PathBuf> = usable(p).into_iter().filter(left).collect();
    if open.is_empty() {
        return;
    }
    // One being unlocked right now is open too, on purpose: only when no
    // vault operation runs, here or on another computer. Else next time.
    let Some(_lock) = operation_lock_now(p) else {
        return;
    };
    for path in open.iter().filter(|path| left(path)) {
        let _ = guard(path, true);
    }
}

/// Put back every enrolled folder that was deleted while locked, so its
/// encrypted files keep a place to open. Returns the folders it recreated.
pub fn heal_missing(p: &AppPaths) -> Result<Vec<PathBuf>> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(Vec::new());
    }
    let gone = |path: &PathBuf| {
        matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
            && !store(p, path).join("restore-record").exists()
            // Moved while open: it isn't missing.
            && matches!(mount::moved_to(p, path), Ok(None))
    };
    let missing: Vec<PathBuf> = usable(p).into_iter().filter(gone).collect();
    if missing.is_empty() {
        return Ok(missing);
    }
    // Only take the vault lock when there is something to repair.
    let _lock = operation_lock(p)?;
    let mut healed = Vec::new();
    for path in missing {
        if gone(&path) {
            ensure_mount_point(p, &path)?;
            guard(&path, true)?;
            healed.push(path);
        }
    }
    Ok(healed)
}
