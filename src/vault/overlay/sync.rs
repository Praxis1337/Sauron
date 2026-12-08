use super::*;

pub(in crate::vault) fn sync_contents(from: &Path, to: &Path, verify: bool) -> Result<()> {
    let mode = if verify {
        SyncMode::Verify
    } else {
        SyncMode::CopyPlain
    };
    sync_files(from, to, &[], mode)
}

/// What a browser profile leaves out when encrypted: its cache folders,
/// which the browser rebuilds by itself.
pub(in crate::vault) fn excludes_for(p: &AppPaths, path: &Path) -> Vec<String> {
    crate::browsers::for_profile(&p.home_dir, path)
        .map(|b| b.excludes())
        .unwrap_or_default()
}

/// What `remove_encryption_locked` leaves out when restoring plaintext:
/// browser caches plus any per-mount FreeDesktop trash folder (`/.Trash-<uid>/`)
/// left behind when files were deleted from the unlocked mount in a file manager.
pub(in crate::vault) fn remove_excludes_for(p: &AppPaths, path: &Path) -> Vec<String> {
    let mut skip = excludes_for(p, path);
    skip.push("/.Trash-*/".into());
    skip
}

/// [`sync_contents`], leaving out what matches `excludes` (rsync patterns)
/// on both sides.
pub(in crate::vault) fn sync_excluding(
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
pub(in crate::vault) enum SyncMode {
    CopyPlain,
    CopyEncrypted,
    Verify,
    VerifyRemaining,
}

pub(super) fn map_rsync_spawn_err(e: io::Error) -> String {
    if e.kind() == io::ErrorKind::NotFound {
        "rsync isn't installed or couldn't be found. Install rsync and try again.".into()
    } else {
        format!("Could not run rsync: {e}")
    }
}

pub(in crate::vault) fn sync_files(
    from: &Path,
    to: &Path,
    excludes: &[String],
    mode: SyncMode,
) -> Result<()> {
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
        .map_err(map_rsync_spawn_err)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("Input/output error (5)") {
            return Err(format!(
                "An encrypted file failed its integrity check (Input/output error). \
                 If it is a disposable browser file, unlock the folder and permanently delete that file (Shift+Delete), then retry.\n{stderr}"
            ));
        }
        return Err(format!("rsync failed: {stderr}"));
    }
    if verify && !out.stdout.is_empty() {
        return Err("Imported files differ from the originals. Close writers and retry.".into());
    }
    Ok(())
}
pub(in crate::vault) fn exchange(a: &Path, b: &Path) -> Result<()> {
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
pub(in crate::vault) fn enroll(
    p: &AppPaths,
    path: &Path,
    pass: &str,
    source: &Path,
    relocated: bool,
) -> Result<()> {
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
pub(in crate::vault) fn finish_import(p: &AppPaths, path: &Path, pass: &str) -> Result<()> {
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
    // or restored elsewhere). Never mark imported when the original folder is
    // still sitting at `path` with files inside.
    if !saved.try_exists().map_err(err)? {
        let source_id = fs::read_to_string(root.join("source-id")).map_err(err)?;
        if identity(path)? == source_id && fs::read_dir(path).map_err(err)?.next().is_some() {
            return Err(format!(
                "Import of {} didn't finish and its swap placeholder is missing. Your original files are still at {} — back them up or move them before continuing.",
                path.display(),
                path.display()
            ));
        }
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
pub(in crate::vault) const IMPORTED: &str = "imported";
pub(in crate::vault) fn mark_imported(root: &Path) -> Result<()> {
    let done = root.join(IMPORTED);
    if done.try_exists().map_err(err)? {
        return Ok(());
    }
    put(&done, b"1\n")?;
    sync_dir(root)
}

pub(in crate::vault) fn import(
    p: &AppPaths,
    path: &Path,
    pass: &str,
    plan: backup::Plan,
) -> Result<Vec<String>> {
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
            in_use_error(path)?;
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
            in_use_error(path)?;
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

/// The folder is swapped for its encrypted copy and the original removed
/// once copied: a program still writing into it would lose what it writes
/// after the copy. Refuse while any program has files open in it.
fn in_use_error(path: &Path) -> Result<()> {
    if crate::browsers::users_of(Path::new("/proc"), path).is_empty() {
        return Ok(());
    }
    Err(format!(
        "Close the programs using {} first: it's swapped for its encrypted copy.",
        path.display()
    ))
}

pub fn removal_paths(p: &AppPaths) -> Result<Vec<PathBuf>> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(Vec::new());
    }
    Ok(registered(p)?
        .into_iter()
        .filter(|path| store(p, path).join("restore-record").is_file())
        .collect())
}

pub(in crate::vault) fn flush_filesystem(path: &Path) -> Result<()> {
    let file = File::open(path).map_err(err)?;
    if unsafe { libc::syncfs(file.as_raw_fd()) } != 0 {
        return Err(err(io::Error::last_os_error()));
    }
    Ok(())
}

pub fn remove_encryption(p: &AppPaths, selected: &Path, pass: &str) -> Result<String> {
    if pass.is_empty() || pass.len() > 1023 || pass.bytes().any(|b| matches!(b, 0 | 10 | 13)) {
        return Err("Enter your current directory password.".into());
    }
    let _lock = operation_lock(p)?;
    let removed = remove_encryption_locked(p, selected, pass);
    if removed.is_err() {
        reguard_locked(p);
    }
    removed
}

pub(super) fn ensure_view_dir(view: &Path) -> Result<()> {
    let uid = unsafe { libc::geteuid() };
    match fs::symlink_metadata(view) {
        Ok(m) if m.file_type().is_symlink() => Err(format!(
            "Refusing to use symbolic link as mount view: {}",
            view.display()
        )),
        Ok(m) if !m.is_dir() => Err(format!("Mount view is not a directory: {}", view.display())),
        Ok(m) if m.uid() != uid => Err(format!(
            "Mount view is not owned by you: {}",
            view.display()
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(view)
                .map_err(|e| format!("Could not create mount view {}: {e}", view.display()))?;
            let m = fs::symlink_metadata(view)
                .map_err(|e| format!("Could not inspect mount view {}: {e}", view.display()))?;
            if m.file_type().is_symlink() || !m.is_dir() || m.uid() != uid {
                return Err(format!("Invalid mount view directory: {}", view.display()));
            }
            Ok(())
        }
        Err(e) => Err(format!(
            "Could not inspect mount view {}: {e}",
            view.display()
        )),
    }
}

pub(super) fn check_resuming_path(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(format!(
            "{} was deleted while its encryption was being removed. Look for its restored files in the hidden .screenguard-restore- folder next to it.",
            path.display()
        )),
        Err(e) => Err(format!("Could not inspect {}: {e}", path.display())),
    }
}

pub(super) fn read_mount_id(root: &Path) -> Result<String> {
    let mount_id_path = root.join("mount-id");
    fs::read_to_string(&mount_id_path)
        .map_err(|e| format!("Could not read {}: {e}", mount_id_path.display()))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ResumeAction {
    AlreadySwapped(String),
    VerifyStaged(String),
    StartFresh,
}

/// Decide how to resume an interrupted encryption removal when `restore-record`
/// already exists.
///
/// `restore-record` records the inode of `.screenguard-restore-<tag>/files`
/// after copying from the encrypted view and before exchanging it with `path`.
/// - If `path` already has that inode, the swap already completed.
/// - If `path` still has `mount_id` and `files` exists with that inode, verify
///   and finish the swap.
/// - If `path` still has `mount_id`, is empty, and `files` is gone, the swap
///   never happened and the encrypted cipher is still intact: remove the stale
///   `restore-record` (and any empty `stage` dir) and start a fresh restore.
pub(super) fn plan_resume(
    root: &Path,
    path: &Path,
    stage: &Path,
    files: &Path,
    record: &Path,
    mount_id: &str,
    current: &str,
) -> Result<ResumeAction> {
    let restored = fs::read_to_string(record)
        .map_err(|e| format!("Could not read {}: {e}", record.display()))?;
    if current == restored {
        return Ok(ResumeAction::AlreadySwapped(restored));
    }
    if current != mount_id {
        return Err("Restore directory identity changed. The encrypted data has been kept.".into());
    }
    let files_exist = files
        .try_exists()
        .map_err(|e| format!("Could not check {}: {e}", files.display()))?;
    if !files_exist {
        if fs::read_dir(path)
            .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?
            .next()
            .is_some()
        {
            return Err(format!(
                "The original mount point must be empty and unchanged: {}",
                path.display()
            ));
        }
        if stage
            .try_exists()
            .map_err(|e| format!("Could not check {}: {e}", stage.display()))?
        {
            fs::remove_dir(stage).map_err(|e| {
                format!(
                    "Could not remove leftover restore folder {}: {e}",
                    stage.display()
                )
            })?;
        }
        fs::remove_file(record)
            .map_err(|e| format!("Could not remove stale {}: {e}", record.display()))?;
        sync_dir(root)?;
        return Ok(ResumeAction::StartFresh);
    }
    let staged_id =
        identity(files).map_err(|e| format!("Could not inspect {}: {e}", files.display()))?;
    if staged_id != restored {
        return Err("Restore directory identity changed. The encrypted data has been kept.".into());
    }
    Ok(ResumeAction::VerifyStaged(restored))
}

pub(in crate::vault) fn remove_encryption_locked(
    p: &AppPaths,
    selected: &Path,
    pass: &str,
) -> Result<String> {
    if pass.is_empty() || pass.len() > 1023 || pass.bytes().any(|b| matches!(b, 0 | 10 | 13)) {
        return Err("Enter your current directory password.".into());
    }
    let path = validate(p, selected, false)?;
    let root = store(p, &path);
    let path_file = root.join("path");
    if fs::read(&path_file).map_err(|e| format!("Could not read {}: {e}", path_file.display()))?
        != path.as_os_str().as_bytes()
    {
        return Err("Vault registration does not match the selected folder.".into());
    }
    // Check the password before touching the mount or folder permissions, so a
    // wrong password leaves an open folder open and a locked folder closed.
    face::check_password(p, std::slice::from_ref(&path), pass)?;
    let tag = id(&path);
    let parent = path.parent().unwrap();
    let view = root.join("view");
    let record = root.join("restore-record");
    let resuming = record
        .try_exists()
        .map_err(|e| format!("Could not check {}: {e}", record.display()))?;
    if mounted(&path, &tag)? && !crate::browsers::users_of(Path::new("/proc"), &path).is_empty() {
        return Err(format!(
            "Close the programs using {} first before removing its encryption.",
            path.display()
        ));
    }
    if !resuming {
        ensure_mount_point(p, &path)?;
    } else {
        check_resuming_path(&path)?;
    }
    guard(&path, false)?;
    let mount_id = read_mount_id(&root)?;
    if !resuming {
        finish_import(p, &path, pass)?;
    }

    // Require a real password check even if the normal view was already open.
    unmount(&path, &tag)?;
    ensure_view_dir(&view)?;
    unmount_view(&view, &tag)?;
    crypt(p, &root.join("cipher"), Some(&view), &tag, pass)?;
    let stage = parent.join(format!(".screenguard-restore-{tag}"));
    let files = stage.join("files");
    let skip = remove_excludes_for(p, &path);
    let prepared = (|| {
        let current =
            identity(&path).map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
        if resuming {
            match plan_resume(&root, &path, &stage, &files, &record, &mount_id, &current)? {
                ResumeAction::AlreadySwapped(restored) => return Ok(restored),
                ResumeAction::VerifyStaged(restored) => {
                    sync_files(&view, &files, &skip, SyncMode::Verify)?;
                    return Ok(restored);
                }
                ResumeAction::StartFresh => {}
            }
        }
        if current != mount_id
            || fs::read_dir(&path)
                .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?
                .next()
                .is_some()
        {
            return Err(format!(
                "The original mount point must be empty and unchanged: {}",
                path.display()
            ));
        }
        space::check_copy(std::iter::once(view.as_path()), parent)?;
        mkdir(&stage).map_err(|e| format!("Cannot create private restore folder {}: {e}. If it is left over from an interrupted copy, move it somewhere private and retry", stage.display()))?;
        let copy = (|| {
            mkdir(&files)?;
            sync_files(&view, &files, &skip, SyncMode::CopyPlain)?;
            sync_files(&view, &files, &skip, SyncMode::Verify)?;
            flush_filesystem(&files)?;
            let restored = identity(&files)
                .map_err(|e| format!("Could not inspect {}: {e}", files.display()))?;
            let temporary = root.join(format!(".restore-record-{}", unique()));
            put(&temporary, restored.as_bytes())?;
            move_new(&temporary, &record)?;
            sync_dir(&root)?;
            Ok(restored)
        })();
        if copy.is_err()
            && !record
                .try_exists()
                .map_err(|e| format!("Could not check {}: {e}", record.display()))?
        {
            removable_tree(&stage)?;
            remove_staged_tree(&stage)
                .map_err(|e| format!("Could not clean up {}: {e}", stage.display()))?;
        }
        copy
    })();
    unmount_view(&view, &tag)?;
    let restored = prepared?;
    let current =
        identity(&path).map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
    if current != restored {
        let staged_id =
            identity(&files).map_err(|e| format!("Could not inspect {}: {e}", files.display()))?;
        if current != mount_id
            || staged_id != restored
            || fs::read_dir(&path)
                .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?
                .next()
                .is_some()
        {
            return Err(
                "The mount point changed during restoration. Both copies have been kept.".into(),
            );
        }
        exchange(&path, &files)?;
    }
    sync_dir(parent)?;
    if stage
        .try_exists()
        .map_err(|e| format!("Could not check {}: {e}", stage.display()))?
    {
        sync_dir(&stage)?;
        if files
            .try_exists()
            .map_err(|e| format!("Could not check {}: {e}", files.display()))?
        {
            let files_id = identity(&files)
                .map_err(|e| format!("Could not inspect {}: {e}", files.display()))?;
            if files_id != mount_id {
                return Err("Unexpected restore placeholder.".into());
            }
            fs::remove_dir(&files)
                .map_err(|e| format!("Could not remove {}: {e}", files.display()))?;
        }
        fs::remove_dir(&stage).map_err(|e| format!("Could not remove {}: {e}", stage.display()))?;
        sync_dir(parent)?;
    }
    // Settings must reach disk before detaching the registry. A restart between
    // these operations exposes the pending record through removal_paths().
    let mut config =
        crate::config::Config::load(p).map_err(|e| format!("Could not load settings: {e}"))?;
    config.encrypt_dirs.retain(|dir| dir != &path);
    config
        .save_atomic(p)
        .map_err(|e| format!("Could not save settings: {e}"))?;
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
