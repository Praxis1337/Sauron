// One persistent cipher directory per original path. A successful import commits
// by atomically exchanging the original with a known empty mount-point inode.
use super::*;

fn id(path: &Path) -> String {
    format!("sg-{:x}", Sha256::digest(path.as_os_str().as_bytes()))
}
pub(super) fn store(p: &AppPaths, path: &Path) -> PathBuf {
    p.vault_dir.join(id(path))
}
pub fn managed(p: &AppPaths, path: &Path) -> bool {
    store(p, path).exists()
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
/// An interrupted move must use the original verified copy, including when
/// the source was partly emptied or the user retries on another workstation.
pub(super) fn pending_backup(p: &AppPaths, path: &Path) -> Result<Option<PathBuf>> {
    let journal = move_journal(p, path);
    match fs::symlink_metadata(&journal) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
        Ok(m) if m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0 => {
            backup::recorded(p, &journal).map(Some).ok_or_else(|| format!(
                "An interrupted import of {} needs its original backup. Retry on the computer holding the backup recorded in {}.",
                path.display(), journal.display()
            ))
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
    (identity(&saved).ok()? == source_id).then_some(saved)
}
/// Delete the unencrypted copy of a folder kept from setup. Needs the folder
/// password, so someone at your unlocked desk can't throw it away, and only
/// ever removes that exact recorded copy.
pub fn delete_backup(p: &AppPaths, selected: &Path, pass: &str) -> Result<String> {
    if pass.is_empty() || pass.len() > 1023 || pass.bytes().any(|b| matches!(b, 0 | 10 | 13)) {
        return Err("Enter your current folder password.".into());
    }
    let _lock = operation_lock(p)?;
    let path = validate(p, selected, false)?;
    let root = store(p, &path);
    if fs::read(root.join("path")).map_err(err)? != path.as_os_str().as_bytes() {
        return Err("Vault registration does not match the selected folder.".into());
    }
    let missing = || "The original backup is no longer at the recorded path.".to_string();
    let saved = retained_backup(p, &path).ok_or_else(missing)?;
    {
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
    removable_tree(&holder)?;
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
        let _ = remove_staged_tree(&journal);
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
pub(super) fn registered(p: &AppPaths) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(&p.vault_dir).map_err(err)? {
        let e = entry.map_err(err)?;
        if !e.file_name().to_string_lossy().starts_with("sg-") {
            continue;
        }
        if !e.file_type().map_err(err)?.is_dir() {
            return Err("Invalid vault registry".into());
        }
        // The folder itself may have been deleted; its encrypted data is still here.
        let path = validate(
            p,
            Path::new(&fs::read_to_string(e.path().join("path")).map_err(err)?),
            false,
        )?;
        if store(p, &path) != e.path() {
            return Err("Vault path mismatch".into());
        }
        out.push(path);
    }
    Ok(out)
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

/// Put back every enrolled folder that was deleted while locked, so its
/// encrypted files keep a place to open. Returns the folders it recreated.
pub fn heal_missing(p: &AppPaths) -> Result<Vec<PathBuf>> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(Vec::new());
    }
    let gone = |path: &PathBuf| {
        matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
            && !store(p, path).join("restore-record").exists()
    };
    let missing: Vec<PathBuf> = registered(p)?.into_iter().filter(gone).collect();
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

fn mounted(path: &Path, tag: &str) -> Result<bool> {
    let table = fs::read_to_string("/proc/self/mountinfo").map_err(err)?;
    let actual = match path.canonicalize() {
        // A deleted folder cannot be mounted.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other.map_err(err)?,
    };
    let encoded = actual
        .to_str()
        .ok_or("Invalid path")?
        .replace('\\', "\\134")
        .replace(' ', "\\040");
    for line in table.lines().rev() {
        if line.split_whitespace().nth(4) != Some(&encoded) {
            continue;
        }
        let mut tail = line
            .split_once(" - ")
            .ok_or("Invalid mount record")?
            .1
            .split_whitespace();
        if tail.next() == Some("fuse.gocryptfs") && tail.next() == Some(tag) {
            return Ok(true);
        }
        return Err(format!("Another filesystem occupies {}", path.display()));
    }
    Ok(false)
}
fn crypt(p: &AppPaths, cipher: &Path, target: Option<&Path>, tag: &str, pass: &str) -> Result<()> {
    let mut cmd = crate::tools::hardened(gocryptfs_path(p)?);
    cmd.args(["-q", "-passfile", "/dev/stdin"]);
    if let Some(view) = target {
        if fs::read_dir(view).map_err(err)?.next().is_some() {
            return Err(format!("Mount point is occupied: {}", view.display()));
        }
        cmd.args(["-fsname", tag]).arg(cipher).arg(view);
    } else {
        cmd.arg("-init").arg(cipher);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot start gocryptfs: {e}"))?;
    let mut pipe = child.stdin.take().unwrap();
    let write = pipe
        .write_all(pass.as_bytes())
        .and_then(|_| pipe.write_all(b"\n"));
    drop(pipe);
    let status = child.wait().map_err(err)?;
    if !status.success() {
        return Err(format!(
            "gocryptfs exited with {status}. Check the passphrase, FUSE access and mount point."
        ));
    }
    write.map_err(err)?;
    if let Some(view) = target {
        if !mounted(view, tag)? {
            return Err("Mount could not be verified".into());
        }
    }
    Ok(())
}
/// While a folder is locked its empty mount point is closed to everyone
/// (mode 000), so a program started then (a browser, say) can't fill it
/// with new files that would later stop it from unlocking. Opened again
/// (0700) just before unlocking. A mounted folder is left alone.
pub(super) fn guard(path: &Path, closed: bool) -> Result<()> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
    };
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || mounted(path, &id(path))? {
        return Ok(());
    }
    let mode = if closed { 0o000 } else { 0o700 };
    if m.mode() & 0o777 != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(err)?;
    }
    Ok(())
}

/// Close every encrypted folder that's locked (not mounted) and empty
/// again, after something failed part way with its mount point open.
pub(super) fn reguard_locked(p: &AppPaths) {
    for path in registered(p).unwrap_or_default() {
        let locked = !mounted(&path, &id(&path)).unwrap_or(true);
        let empty = fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none());
        if locked && empty {
            let _ = guard(&path, true);
        }
    }
}

fn unmount_once(path: &Path, lazy: bool) -> Result<()> {
    let mut cmd = crate::tools::hardened(crate::tools::first(&["fusermount3", "fusermount"]));
    cmd.arg("-u");
    if lazy {
        cmd.arg("-z");
    }
    run(cmd.arg("--").arg(path))
}

fn is_busy(error: &str) -> bool {
    error.contains("Device or resource busy") || error.contains("busy")
}

/// Unmount a user-facing vault folder. Retries briefly for a program that just
/// exited and is still releasing its final descriptors, but never lazy-unmounts
/// a folder a user program is still actively using.
pub(super) fn unmount(path: &Path, tag: &str) -> Result<()> {
    if !mounted(path, tag)? {
        return Ok(());
    }
    let mut last_err = String::new();
    for attempt in 0..5 {
        match unmount_once(path, false) {
            Ok(()) => {
                if !mounted(path, tag)? {
                    return Ok(());
                }
                last_err = "Vault is still mounted".into();
            }
            Err(e) if is_busy(&e) => last_err = e,
            Err(e) => return Err(e),
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    Err(last_err)
}

/// Unmount BeauCold's own private staging view inside `vault_dir`. Desktop
/// volume monitors (gvfs, tracker) briefly probe every new FUSE mount, so we
/// retry with backoff and fall back to a lazy detach (`-z`) if a desktop
/// daemon still holds a reference after all files were flushed.
fn unmount_view(path: &Path, tag: &str) -> Result<()> {
    if !mounted(path, tag)? {
        return Ok(());
    }
    let mut last_err = String::new();
    for attempt in 0..12 {
        match unmount_once(path, false) {
            Ok(()) => {
                if !mounted(path, tag)? {
                    return Ok(());
                }
                last_err = "Vault is still mounted".into();
            }
            Err(e) if is_busy(&e) => last_err = e,
            Err(e) => return Err(e),
        }
        if attempt < 11 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    unmount_once(path, true).map_err(|_| last_err)?;
    if mounted(path, tag)? {
        return Err("Vault staging view is still mounted".into());
    }
    Ok(())
}
pub(super) fn sync_contents(from: &Path, to: &Path, verify: bool) -> Result<()> {
    let mode = if verify {
        SyncMode::Verify
    } else {
        SyncMode::CopyPlain
    };
    sync_files(from, to, &[], mode)
}

/// What a browser profile leaves out when encrypted: its cache folders,
/// which the browser rebuilds by itself.
fn excludes_for(p: &AppPaths, path: &Path) -> Vec<String> {
    crate::browsers::for_profile(&p.home_dir, path)
        .map(|b| b.excludes())
        .unwrap_or_default()
}

/// [`sync_contents`], leaving out what matches `excludes` (rsync patterns)
/// on both sides.
pub(super) fn sync_excluding(
    from: &Path,
    to: &Path,
    verify: bool,
    excludes: &[String],
) -> Result<()> {
    let mode = if verify {
        SyncMode::Verify
    } else {
        SyncMode::CopyEncrypted
    };
    sync_files(from, to, excludes, mode)
}

#[derive(Clone, Copy)]
enum SyncMode {
    CopyPlain,
    CopyEncrypted,
    Verify,
    VerifyRemaining,
}

fn sync_files(from: &Path, to: &Path, excludes: &[String], mode: SyncMode) -> Result<()> {
    let mut cmd = crate::tools::command("rsync");
    for pattern in excludes {
        cmd.arg(format!("--exclude={pattern}"));
    }
    cmd.arg("-aHAX").arg("--numeric-ids");
    let verify = matches!(mode, SyncMode::Verify | SyncMode::VerifyRemaining);
    if matches!(mode, SyncMode::CopyPlain) {
        cmd.arg("--sparse");
    }
    if verify {
        cmd.args(["--dry-run", "--checksum", "--itemize-changes"]);
        if matches!(mode, SyncMode::VerifyRemaining) {
            // Deleting some entries changes directory timestamps. Every
            // surviving file must still match its counterpart in the backup.
            cmd.arg("--omit-dir-times");
        } else {
            cmd.arg("--delete");
        }
    }
    let out = cmd
        .arg("--")
        .arg(from.join(""))
        .arg(to.join(""))
        .output()
        .map_err(err)?;
    if !out.status.success() {
        return Err(format!(
            "rsync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    if verify && !out.stdout.is_empty() {
        return Err("Imported files differ from the originals. Close writers and retry.".into());
    }
    Ok(())
}
fn exchange(a: &Path, b: &Path) -> Result<()> {
    let a = CString::new(a.as_os_str().as_bytes()).map_err(err)?;
    let b = CString::new(b.as_os_str().as_bytes()).map_err(err)?;
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    } != 0
    {
        return Err(err(io::Error::last_os_error()));
    }
    Ok(())
}
/// Encrypt `path` into a new store. The files come from `source`: `path`
/// itself, or (`relocated`) a copy elsewhere, `path` then being empty.
fn enroll(p: &AppPaths, path: &Path, pass: &str, source: &Path, relocated: bool) -> Result<()> {
    removable_tree(source)?;
    gocryptfs_path(p)?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/fuse")
        .map_err(|e| format!("FUSE access is required: {e}"))?;
    let tag = id(path);
    let root = store(p, path);
    let original = backup(path);
    let saved = original.join("original");
    let skip = excludes_for(p, path);
    let stage = p.vault_dir.join(format!(".import-{}", unique()));
    mkdir(&stage)?;
    // Until the registry is published, a failure removes the private staging
    // copy so it does not keep a full encrypted duplicate on disk.
    let staged = (|| -> Result<()> {
        put(&stage.join("tag"), tag.as_bytes())?;
        let cipher = stage.join("cipher");
        let view = stage.join("view");
        mkdir(&cipher)?;
        mkdir(&view)?;
        crypt(p, &cipher, None, &tag, pass)?;
        crypt(p, &cipher, Some(&view), &tag, pass)?;
        let copied =
            sync_excluding(source, &view, false, &skip).and_then(|_| flush_filesystem(&view));
        unmount_view(&view, &tag)?;
        copied?;
        crypt(p, &cipher, Some(&view), &tag, pass)?;
        let verified = sync_excluding(source, &view, true, &skip);
        unmount_view(&view, &tag)?;
        verified?;
        // Flush the backing filesystem too, before publishing the registry.
        let backing = File::open(&cipher).map_err(err)?;
        if unsafe { libc::syncfs(backing.as_raw_fd()) } != 0 {
            return Err(err(io::Error::last_os_error()));
        }
        let source_id = identity(path)?;
        if relocated {
            // `path` is already the empty mount point: nothing to swap.
            if fs::read_dir(path).map_err(err)?.next().is_some() {
                return Err(format!(
                    "{} changed while it was being encrypted.",
                    path.display()
                ));
            }
            put(&stage.join("mount-id"), source_id.as_bytes())?;
            put(&stage.join("source-id"), source_id.as_bytes())?;
            put(&stage.join("path"), path.as_os_str().as_bytes())?;
            return sync_dir(&stage);
        }
        // Recover an empty, private placeholder from a pre-commit interruption.
        if original.try_exists().map_err(err)? {
            let m = fs::symlink_metadata(&original).map_err(err)?;
            if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
                return Err(format!("Unsafe backup directory: {}", original.display()));
            }
        } else {
            mkdir(&original)?;
        }
        if saved.try_exists().map_err(err)? {
            identity(&saved)?;
            if fs::read_dir(&saved).map_err(err)?.next().is_some() {
                return Err(format!("Backup already contains data: {}", saved.display()));
            }
        } else {
            mkdir(&saved)?;
        }
        put(&stage.join("mount-id"), identity(&saved)?.as_bytes())?;
        put(&stage.join("source-id"), source_id.as_bytes())?;
        put(&stage.join("path"), path.as_os_str().as_bytes())?;
        sync_dir(&original)?;
        sync_dir(&stage)?;
        Ok(())
    })();
    if let Err(error) = staged {
        let _ = unmount_view(&stage.join("view"), &tag);
        if removable_tree(&stage).is_ok() {
            let _ = remove_staged_tree(&stage);
        }
        return Err(error);
    }
    move_new(&stage, &root)?;
    sync_dir(&p.vault_dir)?;
    finish_import(p, path, pass)
}
// A crash after publishing the registry but before exchange can be resumed.
// Never rotate a plaintext directory that has changed since verification.
fn finish_import(p: &AppPaths, path: &Path, pass: &str) -> Result<()> {
    let root = store(p, path);
    let tag = id(path);
    if root.join("restore-record").try_exists().map_err(err)? {
        return Err(format!(
            "Finish removing encryption from {} in Encrypted Directories.",
            path.display()
        ));
    }
    let expected = fs::read_to_string(root.join("mount-id")).map_err(err)?;
    let done = root.join(IMPORTED);
    if mounted(path, &tag)? || done.try_exists().map_err(err)? || identity(path)? == expected {
        return mark_imported(&root);
    }
    let backup_dir = backup(path);
    let saved = backup_dir.join("original");
    // The empty placeholder exists until the swap, so without it the import
    // finished (on another disk the folder's numbers differ: a home copied
    // or restored elsewhere).
    if !saved.try_exists().map_err(err)? {
        return mark_imported(&root);
    }
    if identity(&saved)? != expected
        || identity(path)? != fs::read_to_string(root.join("source-id")).map_err(err)?
    {
        return Err("Mount point identity changed. Original and encrypted data retained.".into());
    }
    let view = root.join("view");
    if !mounted(&view, &tag)? {
        crypt(p, &root.join("cipher"), Some(&view), &tag, pass)?;
    }
    let verified = sync_excluding(path, &view, true, &excludes_for(p, path));
    unmount_view(&view, &tag)?;
    verified?;
    if fs::read_dir(&saved).map_err(err)?.next().is_some() {
        return Err("Import placeholder is occupied.".into());
    }
    exchange(path, &saved)?;
    sync_dir(&backup_dir)?;
    sync_dir(path.parent().unwrap())?;
    mark_imported(&root)
}
/// Noted in a folder's store once its import is complete.
const IMPORTED: &str = "imported";
fn mark_imported(root: &Path) -> Result<()> {
    let done = root.join(IMPORTED);
    if done.try_exists().map_err(err)? {
        return Ok(());
    }
    put(&done, b"1\n")?;
    sync_dir(root)
}
/// Enrolled folders whose plaintext view is mounted right now.
pub fn unlocked_dirs(p: &AppPaths) -> Result<std::collections::BTreeSet<PathBuf>> {
    let mut open = std::collections::BTreeSet::new();
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(open);
    }
    for path in registered(p)? {
        if mounted(&path, &id(&path))? {
            open.insert(path);
        }
    }
    Ok(open)
}

pub(super) fn locked_count(p: &AppPaths) -> Result<usize> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(0);
    }
    private_tree(p)?;
    let mut n = 0;
    for path in registered(p)? {
        if !mounted(&path, &id(&path))? {
            n += 1
        }
    }
    Ok(n)
}
pub(super) fn unlock(p: &AppPaths, pass: &str) -> Result<()> {
    let mut opened = Vec::<PathBuf>::new();
    for path in registered(p)? {
        let tag = id(&path);
        let result = ensure_mount_point(p, &path)
            .and_then(|_| guard(&path, false))
            .and_then(|_| finish_import(p, &path, pass))
            .and_then(|_| {
                if !mounted(&path, &tag)? {
                    if let Err(e) =
                        crypt(p, &store(p, &path).join("cipher"), Some(&path), &tag, pass)
                    {
                        let _ = guard(&path, true);
                        return Err(e);
                    }
                    opened.push(path.clone());
                }
                Ok(())
            });
        if let Err(mut reason) = result {
            for mounted_path in opened.iter().rev() {
                if let Err(e) = unmount(mounted_path, &id(mounted_path)) {
                    reason.push_str(&format!("; {} remains open: {e}", mounted_path.display()));
                }
            }
            reguard_locked(p);
            return Err(reason);
        }
    }
    Ok(())
}
/// Encrypt a new folder, putting its original where `plan` says. Returns
/// what the person should know.
fn import(p: &AppPaths, path: &Path, pass: &str, plan: backup::Plan) -> Result<Vec<String>> {
    let pending = pending_backup(p, path)?;
    let plan = if pending.is_some() {
        backup::Plan::MoveFirst
    } else {
        plan
    };
    match plan {
        backup::Plan::MoveFirst => {
            // Not enough room at home for both: the original moves to the
            // local disk first (checked), and is encrypted from there.
            if !crate::browsers::users_of(Path::new("/proc"), path).is_empty() {
                return Err(format!(
                    "Close the programs using {} first: its files are moved while it's encrypted.",
                    path.display()
                ));
            }
            let journal = move_journal(p, path);
            let kept = if let Some(kept) = pending {
                removable_tree(&kept)?;
                sync_files(path, &kept, &[], SyncMode::VerifyRemaining).map_err(|e| format!(
                    "Recovery paused. Compare {} with its original backup at {} before retrying. {e}",
                    path.display(), kept.display()
                ))?;
                kept
            } else {
                let kept = backup::to_local_disk(p, path, path)?;
                let noted = (|| -> Result<()> {
                    sync_contents(path, &kept, true)?;
                    let stage = Temp::new(&p.vault_dir)?;
                    backup::record(&stage.0, &kept)?;
                    move_new(&stage.0, &journal)
                })();
                if let Err(e) = noted {
                    let _ = remove_staged_tree(&kept);
                    return Err(e);
                }
                kept
            };
            sync_dir(&p.vault_dir)?;
            backup::empty(path)?;
            if let Err(e) = enroll(p, path, pass, &kept, true) {
                // A published registration is resumed by finish_import. Keep
                // newer files written into the mount point during the import.
                if store(p, path).try_exists().map_err(err)?
                    || fs::read_dir(path).map_err(err)?.next().is_some()
                {
                    return Err(format!(
                        "{e} Your original backup is at {}.",
                        kept.display()
                    ));
                }
                let restored = backup::copy_checked(&kept, path);
                return Err(match restored {
                    Ok(()) => format!(
                        "{e} Your files are back in {}. The backup at {} is retained for retry.",
                        path.display(),
                        kept.display()
                    ),
                    Err(r) => format!(
                        "{e} Putting the files back failed too ({r}); they are safe in {}.",
                        kept.display()
                    ),
                });
            }
            backup::record(&store(p, path), &kept)?;
            let _ = remove_staged_tree(&journal);
            Ok(vec![backup::reminder(path, &kept)])
        }
        backup::Plan::BackupAfter => {
            enroll(p, path, pass, path, false)?;
            finish_import(p, path, pass)?;
            let holder = backup(path);
            let saved = holder.join("original");
            match backup::to_local_disk(p, &saved, path) {
                Ok(kept) => {
                    backup::record(&store(p, path), &kept)?;
                    remove_staged_tree(&holder).map_err(err)?;
                    sync_dir(path.parent().ok_or("Invalid folder")?)?;
                    Ok(vec![backup::reminder(path, &kept)])
                }
                // It stays next to the folder, as before.
                Err(e) => Ok(vec![format!(
                    "The original couldn't be moved to the local disk ({e}); it's still at {}.",
                    saved.display()
                )]),
            }
        }
        backup::Plan::NoBackup => {
            enroll(p, path, pass, path, false)?;
            finish_import(p, path, pass)?;
            remove_staged_tree(&backup(path)).map_err(err)?;
            sync_dir(path.parent().ok_or("Invalid folder")?)?;
            Ok(vec![format!(
                "{} is encrypted. As you chose, its original was deleted: there's no backup.",
                path.display()
            )])
        }
    }
}

pub(super) fn lock(
    p: &AppPaths,
    dirs: &[PathBuf],
    pass: &str,
    allow_no_backup: bool,
) -> Result<Vec<String>> {
    let locked = lock_all(p, dirs, pass, allow_no_backup);
    if locked.is_err() {
        reguard_locked(p);
    }
    locked
}

fn lock_all(
    p: &AppPaths,
    dirs: &[PathBuf],
    pass: &str,
    allow_no_backup: bool,
) -> Result<Vec<String>> {
    // Do not declare the vault locked while an interrupted import has a
    // decrypted staging mount. Only unmount our specifically tagged views.
    for e in fs::read_dir(&p.vault_dir).map_err(err)? {
        let e = e.map_err(err)?;
        if e.file_name().to_string_lossy().starts_with(".import-") {
            let view = e.path().join("view");
            if view.try_exists().map_err(err)? {
                let tag = fs::read_to_string(e.path().join("tag")).map_err(err)?;
                unmount_view(&view, &tag)?;
            }
        }
    }
    let mut all = registered(p)?;
    let new_dirs: Vec<_> = dirs.iter().filter(|dir| !all.contains(dir)).collect();
    let mut plan = backup::Plan::BackupAfter;
    let mut warnings = Vec::new();
    if !new_dirs.is_empty() {
        for path in &new_dirs {
            removable_tree(path)?;
        }
        // Where the originals go decides how much room is needed where.
        let sources: Vec<&Path> = new_dirs.iter().map(|p| p.as_path()).collect();
        plan = backup::plan(p, &sources, allow_no_backup)?;
        // A single unlock prompt covers every folder. Authenticate the existing
        // volumes against their key files without mounting live FUSE views
        // (mounting `.../view` just to check a password wakes desktop volume
        // monitors and can fail immediately with EBUSY on unmount).
        if !all.is_empty() {
            for path in &all {
                unmount_view(&store(p, path).join("view"), &id(path))?;
            }
            face::check_password(p, &all, pass)?;
        }
    }
    for dir in dirs {
        let path = validate(p, dir, true)?;
        if !all.contains(&path) {
            if all
                .iter()
                .any(|v| v.starts_with(&path) || path.starts_with(v))
            {
                return Err("Overlapping vaults".into());
            }
            warnings.extend(import(p, &path, pass, plan)?);
            all.push(path);
        }
    }
    for path in &all {
        ensure_mount_point(p, path)?;
        guard(path, false)?;
        finish_import(p, path, pass)?;
        unmount_view(&store(p, path).join("view"), &id(path))?;
        // Its caches outside the profile too, the first time included.
        if let Some(browser) = crate::browsers::for_profile(&p.home_dir, path) {
            browser.clear_caches(&p.home_dir);
        }
        unmount(path, &id(path))?;
        if fs::read_dir(path).map_err(err)?.next().is_some() {
            return Err(format!("Plaintext files remain at {}", path.display()));
        }
        guard(path, true)?;
        if let Some(kept) = retained_backup(p, path) {
            let note = backup::reminder(path, &kept);
            if !warnings.contains(&note) {
                warnings.push(note);
            }
        }
    }
    Ok(warnings)
}

/// Lock one open folder (a browser's, when the browser closes), leaving
/// the others as they are. Its caches are cleared first if it's a browser.
pub fn lock_folder(p: &AppPaths, path: &Path) -> Result<()> {
    let _lock = operation_lock(p)?;
    if !registered(p)?.iter().any(|r| r == path) {
        return Err(format!("{} isn't an encrypted folder.", path.display()));
    }
    let tag = id(path);
    if mounted(path, &tag)? {
        // Opened again since it closed: leave it open.
        if !crate::browsers::users_of(Path::new("/proc"), path).is_empty() {
            return Err(STILL_OPEN.into());
        }
        if let Some(browser) = crate::browsers::for_profile(&p.home_dir, path) {
            browser.clear_caches(&p.home_dir);
        }
        unmount(path, &tag)?;
    }
    if fs::read_dir(path).map_err(err)?.next().is_some() {
        return Err(format!("Plaintext files remain at {}", path.display()));
    }
    guard(path, true)
}

/// [`lock_folder`] found the folder in use again.
pub const STILL_OPEN: &str = "It's open again.";

/// An open folder and the programs (pid, name) with files open in it.
pub type InUse = (PathBuf, Vec<(u32, String)>);

/// Open encrypted folders that programs still have files open in, with
/// those programs: (folder, [(pid, name)]). Locking would fail until they
/// close.
pub fn in_use(p: &AppPaths) -> Result<Vec<InUse>> {
    let mut busy = Vec::new();
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(busy);
    }
    for path in registered(p)? {
        if !mounted(&path, &id(&path))? {
            continue;
        }
        let users: Vec<(u32, String)> = crate::browsers::users_of(Path::new("/proc"), &path)
            .into_iter()
            .map(|pid| {
                let name = fs::read_to_string(format!("/proc/{pid}/comm"))
                    .map(|n| n.trim().to_owned())
                    .unwrap_or_else(|_| "a program".into());
                (pid, name)
            })
            .collect();
        if !users.is_empty() {
            busy.push((path, users));
        }
    }
    Ok(busy)
}

// Include interrupted removals in the manager even if settings were saved just
// before a crash. The registry remains authoritative until retirement.
pub fn removal_paths(p: &AppPaths) -> Result<Vec<PathBuf>> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(Vec::new());
    }
    Ok(registered(p)?
        .into_iter()
        .filter(|path| store(p, path).join("restore-record").is_file())
        .collect())
}

fn flush_filesystem(path: &Path) -> Result<()> {
    let file = File::open(path).map_err(err)?;
    if unsafe { libc::syncfs(file.as_raw_fd()) } != 0 {
        return Err(err(io::Error::last_os_error()));
    }
    Ok(())
}

pub fn remove_encryption(p: &AppPaths, selected: &Path, pass: &str) -> Result<String> {
    let removed = remove_encryption_inner(p, selected, pass);
    if removed.is_err() {
        reguard_locked(p);
    }
    removed
}

fn remove_encryption_inner(p: &AppPaths, selected: &Path, pass: &str) -> Result<String> {
    if pass.is_empty() || pass.len() > 1023 || pass.bytes().any(|b| matches!(b, 0 | 10 | 13)) {
        return Err("Enter your current directory password.".into());
    }
    let _lock = operation_lock(p)?;
    let path = validate(p, selected, false)?;
    let root = store(p, &path);
    if fs::read(root.join("path")).map_err(err)? != path.as_os_str().as_bytes() {
        return Err("Vault registration does not match the selected folder.".into());
    }
    let tag = id(&path);
    let parent = path.parent().unwrap();
    let view = root.join("view");
    let record = root.join("restore-record");
    let resuming = record.try_exists().map_err(err)?;
    if !resuming {
        ensure_mount_point(p, &path)?;
    }
    guard(&path, false)?;
    let mount_id = fs::read_to_string(root.join("mount-id")).map_err(err)?;
    if !resuming {
        finish_import(p, &path, pass)?;
    }

    // Require a real password check even if the normal view was already open.
    unmount(&path, &tag)?;
    unmount_view(&view, &tag)?;
    crypt(p, &root.join("cipher"), Some(&view), &tag, pass)?;
    let stage = parent.join(format!(".screenguard-restore-{tag}"));
    let files = stage.join("files");
    let prepared = (|| {
        let current = identity(&path)?;
        if resuming {
            let restored = fs::read_to_string(&record).map_err(err)?;
            if current == restored {
                return Ok(restored);
            }
            if current != mount_id || identity(&files)? != restored {
                return Err(
                    "Restore directory identity changed. The encrypted data has been kept.".into(),
                );
            }
            sync_contents(&view, &files, true)?;
            return Ok(restored);
        }
        if current != mount_id || fs::read_dir(&path).map_err(err)?.next().is_some() {
            return Err(format!(
                "The original mount point must be empty and unchanged: {}",
                path.display()
            ));
        }
        space::check_copy(std::iter::once(view.as_path()), parent)?;
        mkdir(&stage).map_err(|e| format!("Cannot create private restore folder {}: {e}. If it is left over from an interrupted copy, move it somewhere private and retry", stage.display()))?;
        let copy = (|| {
            mkdir(&files)?;
            sync_contents(&view, &files, false)?;
            sync_contents(&view, &files, true)?;
            flush_filesystem(&files)?;
            let restored = identity(&files)?;
            let temporary = root.join(format!(".restore-record-{}", unique()));
            put(&temporary, restored.as_bytes())?;
            move_new(&temporary, &record)?;
            sync_dir(&root)?;
            Ok(restored)
        })();
        if copy.is_err() && !record.try_exists().map_err(err)? {
            removable_tree(&stage)?;
            remove_staged_tree(&stage).map_err(err)?;
        }
        copy
    })();
    unmount_view(&view, &tag)?;
    let restored = prepared?;
    if identity(&path)? != restored {
        if identity(&path)? != mount_id
            || identity(&files)? != restored
            || fs::read_dir(&path).map_err(err)?.next().is_some()
        {
            return Err(
                "The mount point changed during restoration. Both copies have been kept.".into(),
            );
        }
        exchange(&path, &files)?;
    }
    sync_dir(parent)?;
    if stage.try_exists().map_err(err)? {
        sync_dir(&stage)?;
        if files.try_exists().map_err(err)? {
            if identity(&files)? != mount_id {
                return Err("Unexpected restore placeholder.".into());
            }
            fs::remove_dir(&files).map_err(err)?;
        }
        fs::remove_dir(&stage).map_err(err)?;
        sync_dir(parent)?;
    }
    // Settings must reach disk before detaching the registry. A restart between
    // these operations exposes the pending record through removal_paths().
    let mut config = crate::config::Config::load(p).map_err(err)?;
    config.encrypt_dirs.retain(|dir| dir != &path);
    config.save_atomic(p).map_err(err)?;
    let backup = retained_backup(p, &path);
    removable_tree(&root)?;
    let retired = p.vault_dir.join(format!(".removed-{tag}-{}", unique()));
    move_new(&root, &retired)?;
    let mut message = format!(
        "Encryption removed. Your current files are in {}.",
        path.display()
    );
    if let Err(error) =
        sync_dir(&p.vault_dir).and_then(|_| remove_staged_tree(&retired).map_err(err))
    {
        message.push_str(&format!(
            " Encrypted storage cleanup at {} needs attention: {error}.",
            retired.display()
        ));
    }
    if let Some(backup) = backup {
        message.push_str(&format!(
            " The separate, unencrypted setup backup is still at {}.",
            backup.display()
        ));
    }
    Ok(message)
}

// Once the staged set is published, finish it before any further vault operation.
pub(super) fn finish_password_change(p: &AppPaths) -> Result<()> {
    let pending = p.vault_dir.join(".password-change");
    if !pending.try_exists().map_err(err)? {
        return Ok(());
    }
    for entry in fs::read_dir(&pending).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry.file_name();
        let id = name.to_str().ok_or("Invalid password change record")?;
        if !id
            .strip_prefix("sg-")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            || !entry.file_type().map_err(err)?.is_file()
        {
            return Err("Invalid password change record".into());
        }
        let cipher = p.vault_dir.join(id).join("cipher");
        fs::rename(entry.path(), cipher.join("gocryptfs.conf")).map_err(err)?;
        sync_dir(&cipher)?;
        sync_dir(&pending)?;
    }
    fs::remove_dir(pending).map_err(err)?;
    sync_dir(&p.vault_dir)
}

pub(super) fn rewrap_copy(
    p: &AppPaths,
    path: &Path,
    program: &Path,
    work: &Path,
    old: &str,
    new: &str,
) -> Result<PathBuf> {
    let config = work.join("gocryptfs.conf");
    fs::copy(store(p, path).join("cipher/gocryptfs.conf"), &config).map_err(err)?;
    let mut child = crate::tools::hardened(program)
        .args(["-q", "-passwd"])
        .arg(work)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(err)?;
    let write = {
        let mut pipe = child.stdin.take().unwrap();
        writeln!(pipe, "{old}").and_then(|_| writeln!(pipe, "{new}"))
    };
    if !child.wait().map_err(err)?.success() {
        return Err(format!(
            "Could not verify the password for {}. Check the current password.",
            path.display()
        ));
    }
    write.map_err(err)?;
    Ok(config)
}

pub fn change_password(p: &AppPaths, old: &str, new: &str) -> Result<()> {
    for password in [old, new] {
        if password.is_empty()
            || password.len() > 1023
            || password.bytes().any(|b| matches!(b, 0 | 10 | 13))
        {
            return Err("Enter single-line passwords of up to 1023 bytes.".into());
        }
    }
    let _lock = operation_lock(p)?;
    let paths = registered(p)?;
    if paths.is_empty() || legacy_count(p)? > 0 {
        return Err("Complete directory encryption setup and any legacy recovery first.".into());
    }
    let program = gocryptfs_path(p)?;
    let stage = Temp::new(&p.vault_dir)?;
    let prepared = stage.0.join("prepared");
    mkdir(&prepared)?;
    for path in paths {
        let work = Temp::new(&stage.0)?;
        let config = rewrap_copy(p, &path, &program, &work.0, old, new)?;
        File::open(&config)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
        fs::rename(config, prepared.join(id(&path))).map_err(err)?;
    }
    sync_dir(&prepared)?;
    move_new(&prepared, &p.vault_dir.join(".password-change"))?;
    sync_dir(&p.vault_dir)?;
    finish_password_change(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enrolled_but_deleted(label: &str) -> (AppPaths, PathBuf) {
        let home = std::env::temp_dir().join(format!("bc-missing-{label}-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let p = AppPaths::from_home(home.clone());
        private_tree(&p).unwrap();
        let folder = home.join("Documents").join("very_secret_files_pls");
        fs::create_dir_all(folder.parent().unwrap()).unwrap();
        let root = store(&p, &folder);
        fs::create_dir_all(root.join("cipher")).unwrap();
        fs::write(root.join("path"), folder.as_os_str().as_bytes()).unwrap();
        fs::write(root.join("mount-id"), b"1:1").unwrap();
        (p, folder)
    }

    #[test]
    fn a_deleted_folder_stays_registered_and_is_recreated_for_its_data() {
        let (p, folder) = enrolled_but_deleted("recreate");
        assert_eq!(registered(&p).unwrap(), vec![folder.clone()]);
        assert!(!mounted(&folder, &id(&folder)).unwrap());
        assert_eq!(locked_count(&p).unwrap(), 1);

        ensure_mount_point(&p, &folder).unwrap();
        assert!(folder.is_dir());
        assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);
        let recorded = fs::read_to_string(store(&p, &folder).join("mount-id")).unwrap();
        assert_eq!(recorded, identity(&folder).unwrap());
        // An existing folder is left exactly as it is.
        ensure_mount_point(&p, &folder).unwrap();
        assert_eq!(
            fs::read_to_string(store(&p, &folder).join("mount-id")).unwrap(),
            recorded
        );
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn heal_restores_a_folder_and_its_deleted_parents_once() {
        let (p, folder) = enrolled_but_deleted("heal");
        fs::remove_dir(folder.parent().unwrap()).unwrap();
        assert_eq!(heal_missing(&p).unwrap(), vec![folder.clone()]);
        assert!(folder.is_dir());
        assert_eq!(locked_count(&p).unwrap(), 1, "it stays locked");
        // Locked, so closed to everyone until it's unlocked.
        assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0);
        assert!(
            heal_missing(&p).unwrap().is_empty(),
            "nothing left to repair"
        );
        guard(&folder, false).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn a_folder_deleted_mid_removal_is_not_recreated() {
        let (p, folder) = enrolled_but_deleted("midway");
        fs::write(store(&p, &folder).join("restore-record"), b"2:2").unwrap();
        let e = ensure_mount_point(&p, &folder).unwrap_err();
        assert!(e.contains(".screenguard-restore-"), "{e}");
        assert!(!folder.exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn path_errors_name_the_real_problem() {
        let (p, folder) = enrolled_but_deleted("messages");
        let e = validate(&p, &folder, true).unwrap_err();
        assert!(e.contains("doesn't exist"), "{e}");
        let link = p.home_dir.join("Link");
        std::os::unix::fs::symlink(folder.parent().unwrap(), &link).unwrap();
        let e = validate(&p, &link.join("x"), false).unwrap_err();
        assert!(e.contains("symbolic links"), "{e}");
        fs::remove_dir_all(&p.home_dir).unwrap();
    }
    /// `cargo test --lib live_space_plans -- --ignored` (downloads the pinned
    /// gocryptfs release; needs FUSE).
    #[test]
    #[ignore = "downloads the pinned gocryptfs release and requires a usable /dev/fuse"]
    fn live_space_plans() {
        let home = std::env::temp_dir().join(format!("bc-plans-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let mut p = AppPaths::from_home(home.clone());
        p.local_disk = home.join("goinfre");
        fs::create_dir(&p.local_disk).unwrap();
        private_tree(&p).unwrap();
        crate::vault::install_gocryptfs(&p).unwrap();
        // Not enough room at home: the original moves to the local disk
        // first, and the folder is encrypted from there.
        let first = home.join("Browser");
        fs::create_dir_all(first.join("Default")).unwrap();
        fs::write(first.join("Default/History"), b"visited").unwrap();
        let notes = import(&p, &first, "pw", backup::Plan::MoveFirst).unwrap();
        let kept = retained_backup(&p, &first).unwrap();
        assert!(kept.starts_with(&p.local_disk), "{}", kept.display());
        assert_eq!(fs::read(kept.join("Default/History")).unwrap(), b"visited");
        assert!(notes[0].contains("only on this computer"));
        assert!(
            fs::read_dir(&first).unwrap().next().is_none(),
            "the folder is the empty mount point"
        );
        unlock(&p, "pw").unwrap();
        assert_eq!(fs::read(first.join("Default/History")).unwrap(), b"visited");
        unmount(&first, &id(&first)).unwrap();
        // No room for a backup, confirmed: the original is deleted.
        let second = home.join("Other");
        fs::create_dir_all(&second).unwrap();
        fs::write(second.join("note"), b"only copy").unwrap();
        import(&p, &second, "pw", backup::Plan::NoBackup).unwrap();
        assert!(retained_backup(&p, &second).is_none());
        assert!(!backup(&second).exists());
        unlock(&p, "pw").unwrap();
        assert_eq!(fs::read(second.join("note")).unwrap(), b"only copy");
        for folder in [&first, &second] {
            unmount(folder, &id(folder)).unwrap();
        }
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn interrupted_move_reuses_its_backup_and_preserves_new_writes() {
        let work = Temp::new(&std::env::temp_dir()).unwrap();
        let mut p = AppPaths::from_home(work.0.clone());
        p.local_disk = work.0.join("goinfre");
        mkdir(&p.local_disk).unwrap();
        private_tree(&p).unwrap();
        let src = work.0.join("Notes");
        mkdir(&src).unwrap();
        fs::write(src.join("one"), b"original").unwrap();
        fs::write(src.join("two"), b"also original").unwrap();
        let kept = backup::to_local_disk(&p, &src, &src).unwrap();
        let journal = move_journal(&p, &src);
        mkdir(&journal).unwrap();
        backup::record(&journal, &kept).unwrap();
        fs::remove_file(src.join("two")).unwrap();
        sync_files(&src, &kept, &[], SyncMode::VerifyRemaining).unwrap();
        fs::write(src.join("one"), b"edited later").unwrap();
        let error = import(&p, &src, "pw", backup::Plan::NoBackup).unwrap_err();
        assert!(error.contains("Recovery paused"), "{error}");
        assert_eq!(retained_backup(&p, &src).as_ref(), Some(&kept));
        assert_eq!(fs::read(src.join("one")).unwrap(), b"edited later");
        assert_eq!(fs::read(kept.join("two")).unwrap(), b"also original");
    }

    #[test]
    fn import_verifier_reads_file_contents_and_extra_entries() {
        let work = Temp::new(&std::env::temp_dir()).unwrap();
        let src = work.0.join("source");
        let dst = work.0.join("mounted-view");
        mkdir(&src).unwrap();
        mkdir(&dst).unwrap();
        fs::write(src.join("note"), b"first").unwrap();
        std::os::unix::fs::symlink("note", src.join("link")).unwrap();
        sync_contents(&src, &dst, false).unwrap();
        sync_contents(&src, &dst, true).unwrap();
        fs::write(dst.join("note"), b"other").unwrap();
        assert!(sync_contents(&src, &dst, true).is_err());
        fs::write(dst.join("extra"), b"keep").unwrap();
        assert!(sync_contents(&src, &dst, true).is_err());
        assert!(dst.join("extra").exists());
        assert_eq!(fs::read(src.join("note")).unwrap(), b"first");
    }
    #[test]
    fn exchange_keeps_original_inode_and_bytes() {
        let work = Temp::new(&std::env::temp_dir()).unwrap();
        let original = work.0.join("Private");
        let saved = work.0.join("saved");
        mkdir(&original).unwrap();
        mkdir(&saved).unwrap();
        fs::write(original.join("note"), b"original").unwrap();
        let before = identity(&original).unwrap();
        exchange(&original, &saved).unwrap();
        assert_eq!(identity(&saved).unwrap(), before);
        assert_eq!(fs::read(saved.join("note")).unwrap(), b"original");
        assert!(fs::read_dir(&original).unwrap().next().is_none());
    }
}
