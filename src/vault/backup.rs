//! Where the unencrypted original of a newly encrypted folder goes.
//!
//! The home folder on a 42 post is small, so the original isn't kept there:
//!
//! | home has room | local disk has room | what happens |
//! |---|---|---|
//! | yes | yes | encrypt, then move the original to the local disk as a backup |
//! | yes | no  | encrypt, then delete the original (only once confirmed) |
//! | no  | yes | move the original to the local disk first, encrypt from there |
//! | no  | no  | refuse: there's no space |
//!
//! The local disk (`/goinfre/<user>`) belongs to this computer only, the
//! school may clear it, and administrators can read it: the backup is there
//! to be uploaded somewhere or deleted, which Sauron keeps reminding about.
use super::*;

/// The folder backups go in, inside the local disk folder.
const BACKUPS: &str = "sauron-backups";
/// The record, in a folder's vault store, of where its backup is.
pub(super) const RECORD: &str = "backup-path";

/// Asked of the person before encrypting with no backup at all.
pub const NO_BACKUP: &str = "There's no room on this computer's local disk (/goinfre) for a backup of the original files. To encrypt anyway, type DELETE: the originals are deleted once the encrypted copy is checked, and can't be brought back.";
pub const NO_SPACE: &str = "There's no space to do this: neither your home folder nor this computer's local disk (/goinfre) has room for the encrypted copy.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Encrypt in place, then move the original to the local disk.
    BackupAfter,
    /// Encrypt in place, then delete the original.
    NoBackup,
    /// Move the original to the local disk first, then encrypt from there.
    MoveFirst,
}

/// The local disk folder, if it's really this account's own folder.
fn local_disk(p: &AppPaths) -> Option<&Path> {
    let m = fs::symlink_metadata(&p.local_disk).ok()?;
    // Nobody else may add, remove or rename things in it.
    let private = m.mode() & 0o022 == 0;
    (m.is_dir() && m.uid() == unsafe { libc::geteuid() } && private)
        .then_some(p.local_disk.as_path())
}

/// The private backups folder on the local disk, made if needed.
fn backups_dir(p: &AppPaths) -> Result<PathBuf> {
    let disk = local_disk(p).ok_or("This computer has no local disk folder for backups.")?;
    let dir = disk.join(BACKUPS);
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(err(e)),
    }
    let m = fs::symlink_metadata(&dir).map_err(err)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(format!("Unsafe backup folder: {}", dir.display()));
    }
    Ok(dir)
}

/// A new, empty backup folder for `path`.
fn new_backup_dir(p: &AppPaths, path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "folder".into());
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let parent = backups_dir(p)?;
    // A readable name; a number only if it's taken.
    for n in 1..1000 {
        let name = if n == 1 {
            format!("{name}-{stamp}")
        } else {
            format!("{name}-{stamp}-{n}")
        };
        if parent.join(&name).try_exists().map_err(err)? {
            continue;
        }
        let dir = parent.join(format!("{COPYING}{name}"));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err(e)),
        }
    }
    Err("Too many backups with the same name.".into())
}

/// Decide what to do with the originals of `dirs` before encrypting them.
pub(super) fn plan(p: &AppPaths, dirs: &[&Path], allow_no_backup: bool) -> Result<Plan> {
    let home_free = space::free_bytes(&p.vault_dir)?;
    let mut encrypted = 0u64;
    let mut plain = 0u64;
    let mut reclaimed = 0u64;
    let mut move_fits = true;
    let mut new_backup = false;
    for &dir in dirs {
        let original = space::sizes(dir, &p.vault_dir)?;
        let needed = if let Some(kept) = overlay::pending_backup(p, dir)? {
            // Deleted when the import is taken up again.
            for copy in overlay::leftover_copies(p, dir, &kept) {
                let left = space::sizes(&copy.join("cipher"), &p.vault_dir);
                reclaimed = reclaimed.saturating_add(left.map_or(0, |left| left.reclaimable));
            }
            space::sizes(&kept, &p.vault_dir)?.bytes
        } else {
            new_backup = true;
            plain = plain.saturating_add(original.plain);
            original.bytes
        };
        encrypted = encrypted.saturating_add(needed);
        reclaimed = reclaimed.saturating_add(original.reclaimable);
        // A later folder has not freed any blocks when this import runs.
        move_fits &= encrypted <= home_free.saturating_add(reclaimed);
    }
    let disk_free = local_disk(p).and_then(|d| space::free_bytes(d).ok());
    let disk_fits = !new_backup
        || disk_free.is_some_and(|free| plain.saturating_add(plain / 20 + (1 << 20)) <= free);
    if encrypted <= home_free {
        return if disk_fits {
            Ok(Plan::BackupAfter)
        } else if allow_no_backup {
            Ok(Plan::NoBackup)
        } else {
            Err(NO_BACKUP.into())
        };
    }
    // Moving the originals off the home folder frees their space.
    if disk_fits && move_fits {
        return Ok(Plan::MoveFirst);
    }
    Err(NO_SPACE.into())
}

/// Copy `from` into `to` (an empty folder) and check every byte arrived.
pub(super) fn copy_checked(from: &Path, to: &Path) -> Result<()> {
    overlay::sync_contents(from, to, false)?;
    flush_filesystem(to)?;
    overlay::sync_contents(from, to, true)
}

fn flush_filesystem(path: &Path) -> Result<()> {
    let file = File::open(path).map_err(err)?;
    if unsafe { libc::syncfs(file.as_raw_fd()) } != 0 {
        return Err(err(io::Error::last_os_error()));
    }
    Ok(())
}

/// Starts the name of a copy that isn't whole yet: the original is still
/// where it was, so one a crash or a power cut left can go.
const COPYING: &str = ".copying-";
/// The same, being deleted.
const DELETING: &str = ".deleting-";

fn left_with(p: &AppPaths, start: &str) -> Vec<PathBuf> {
    let dir = local_disk(p).map(|disk| disk.join(BACKUPS));
    let entries = dir.and_then(|dir| fs::read_dir(dir).ok());
    let entries = entries.into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_name().to_string_lossy().starts_with(start))
        .map(|e| e.path())
        .collect()
}

/// Delete the unencrypted copies that were cut short: nothing mentions
/// them. For a big one this takes a while.
pub fn clear_cut_short(p: &AppPaths) {
    if !left_with(p, COPYING).is_empty() {
        // Nothing is copying while this has the vault's lock, held only for
        // as long as giving them another name takes.
        let Some(_lock) = operation_lock_now(p) else {
            return;
        };
        set_cut_short_aside(p);
    }
    for copy in left_with(p, DELETING) {
        let _ = remove_staged_tree(&copy);
    }
}

fn set_cut_short_aside(p: &AppPaths) {
    for copy in left_with(p, COPYING) {
        let _ = move_new(
            &copy,
            &copy.with_file_name(format!("{DELETING}{}", unique())),
        );
    }
}

/// Delete a backup nothing mentions any more. Its new name says so first:
/// stopped half way, the rest of it goes with the next [`clear_cut_short`].
pub(super) fn delete_unneeded(kept: &Path) {
    let going = kept.with_file_name(format!("{DELETING}{}", unique()));
    let going = match move_new(kept, &going) {
        Ok(()) => going,
        Err(_) => kept.to_path_buf(),
    };
    let _ = remove_staged_tree(&going);
}

/// A copy on the local disk, checked, that has still to get its own name.
pub(super) struct Copied {
    dir: PathBuf,
    /// Where it's going to be.
    pub(super) whole: PathBuf,
}
impl Copied {
    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }
    /// From now on it's a backup: only once something says where it is.
    pub(super) fn keep(self) -> Result<PathBuf> {
        move_new(&self.dir, &self.whole)?;
        if let Some(parent) = self.whole.parent() {
            sync_dir(parent)?;
        }
        Ok(self.whole)
    }
    pub(super) fn discard(self) {
        let _ = remove_staged_tree(&self.dir);
    }
}

#[cfg(test)]
pub(super) fn to_local_disk(p: &AppPaths, original: &Path, folder: &Path) -> Result<PathBuf> {
    copy_to_local_disk(p, original, folder)?.keep()
}

/// Copy the original to a new backup folder on the local disk, checked.
pub(super) fn copy_to_local_disk(p: &AppPaths, original: &Path, folder: &Path) -> Result<Copied> {
    set_cut_short_aside(p);
    for copy in left_with(p, DELETING) {
        let _ = remove_staged_tree(&copy);
    }
    let dir = new_backup_dir(p, folder)?;
    if let Err(e) = copy_checked(original, &dir) {
        let _ = remove_staged_tree(&dir);
        return Err(format!(
            "Copying the original to this computer's local disk failed, so nothing was changed: {e}"
        ));
    }
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let whole = dir.with_file_name(name.trim_start_matches(COPYING));
    Ok(Copied { dir, whole })
}

/// Empty `folder`, keeping the folder itself.
#[cfg(test)]
pub(super) fn empty(folder: &Path) -> Result<()> {
    for entry in fs::read_dir(folder).map_err(err)? {
        let path = entry.map_err(err)?.path();
        let m = fs::symlink_metadata(&path).map_err(err)?;
        if m.is_dir() {
            remove_staged_tree(&path).map_err(err)?;
        } else {
            fs::remove_file(&path).map_err(err)?;
        }
    }
    sync_dir(folder)
}

/// Note where `folder`'s backup is, in its vault store.
pub(super) fn record(root: &Path, backup: &Path) -> Result<()> {
    let temporary = root.join(format!(".{RECORD}-{}", unique()));
    let mut f = private_file(&temporary)?;
    f.write_all(backup.as_os_str().as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(err)?;
    fs::rename(&temporary, root.join(RECORD)).map_err(err)?;
    sync_dir(root)
}

/// The backup recorded in `root`, if it's still there inside the backups
/// folder.
pub(super) fn recorded(p: &AppPaths, root: &Path) -> Option<PathBuf> {
    let text = fs::read(root.join(RECORD)).ok()?;
    let dir = PathBuf::from(std::ffi::OsStr::from_bytes(&text));
    // One plain name inside the backups folder (not "..", which would
    // point at the folder above it).
    let plain = matches!(
        dir.components().next_back(),
        Some(std::path::Component::Normal(_))
    );
    let parent = local_disk(p)?.join(BACKUPS);
    let pm = fs::symlink_metadata(&parent).ok()?;
    let inside = plain
        && dir.parent() == Some(parent.as_path())
        && pm.is_dir()
        && pm.uid() == unsafe { libc::geteuid() }
        && pm.mode() & 0o077 == 0;
    let m = fs::symlink_metadata(&dir).ok()?;
    (inside && m.is_dir() && m.uid() == unsafe { libc::geteuid() }).then_some(dir)
}

/// The message shown while a backup exists.
pub fn reminder(folder: &Path, backup: &Path) -> String {
    format!(
        "An unencrypted backup of {} is at {}. It's only on this computer, the school may clear it, and administrators can read it: upload it somewhere safe, then delete it.",
        folder.display(),
        backup.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(label: &str) -> AppPaths {
        let home = std::env::temp_dir().join(format!("bc-backup-{label}-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let mut p = AppPaths::from_home(home.clone());
        p.local_disk = home.join("goinfre");
        p
    }

    #[test]
    fn plans_follow_the_space_rules() {
        let p = home("plan");
        private_tree(&p).unwrap();
        let folder = p.home_dir.join("Browser");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("data"), vec![1u8; 4096]).unwrap();
        // No local disk folder: a backup needs it, so confirming is required.
        assert_eq!(plan(&p, &[&folder], false).unwrap_err(), NO_BACKUP);
        assert_eq!(plan(&p, &[&folder], true).unwrap(), Plan::NoBackup);
        // With one, the original goes there after encrypting.
        fs::create_dir_all(&p.local_disk).unwrap();
        assert_eq!(plan(&p, &[&folder], false).unwrap(), Plan::BackupAfter);
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn backups_are_checked_copies_and_their_record_is_kept() {
        let p = home("copy");
        private_tree(&p).unwrap();
        fs::create_dir_all(&p.local_disk).unwrap();
        let folder = p.home_dir.join("Browser");
        fs::create_dir_all(folder.join("Default")).unwrap();
        fs::write(folder.join("Default/History"), b"visited pages").unwrap();
        let backup = to_local_disk(&p, &folder, &folder).unwrap();
        assert_eq!(
            fs::read(backup.join("Default/History")).unwrap(),
            b"visited pages"
        );
        assert_eq!(
            fs::metadata(backup.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        let root = p.vault_dir.join("sg-test");
        fs::create_dir_all(&root).unwrap();
        record(&root, &backup).unwrap();
        assert_eq!(recorded(&p, &root), Some(backup.clone()));
        empty(&folder).unwrap();
        assert!(fs::read_dir(&folder).unwrap().next().is_none());
        // A record pointing outside the backups folder isn't trusted.
        record(&root, &p.home_dir).unwrap();
        assert_eq!(recorded(&p, &root), None);
        record(&root, &p.local_disk.join(BACKUPS).join("..")).unwrap();
        assert_eq!(recorded(&p, &root), None, "not the folder above");
        fs::remove_dir_all(&p.home_dir).unwrap();
    }
}
