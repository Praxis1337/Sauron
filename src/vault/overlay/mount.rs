use super::*;

pub(in crate::vault) fn mounted(path: &Path, tag: &str) -> Result<bool> {
    let table = fs::read_to_string("/proc/self/mountinfo").map_err(err)?;
    let actual = match path.canonicalize() {
        // A deleted folder cannot be mounted.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        // A crashed gocryptfs leaves its mount unreadable ("not connected"):
        // look the folder up as it is (registered folders are already
        // resolved), so it still counts as open and can be unmounted.
        Err(e) if e.raw_os_error() == Some(libc::ENOTCONN) => path.to_path_buf(),
        other => other.map_err(err)?,
    };
    mounted_in(&table, path, &actual, tag)
}

pub(super) fn mounted_in(table: &str, path: &Path, actual: &Path, tag: &str) -> Result<bool> {
    let encoded = actual
        .to_str()
        .ok_or("Invalid path")?
        // Escaped the way the kernel writes mountinfo.
        .replace('\\', "\\134")
        .replace(' ', "\\040")
        .replace('\t', "\\011")
        .replace('\n', "\\012");
    for line in table.lines().rev() {
        if line.split_ascii_whitespace().nth(4) != Some(&encoded) {
            continue;
        }
        let mut tail = line
            .split_once(" - ")
            .ok_or("Invalid mount record")?
            .1
            .split_ascii_whitespace();
        if tail.next() == Some("fuse.gocryptfs") && tail.next() == Some(tag) {
            return Ok(true);
        }
        return Err(format!("Another filesystem occupies {}", path.display()));
    }
    Ok(false)
}
pub(in crate::vault) fn crypt(
    p: &AppPaths,
    cipher: &Path,
    target: Option<&Path>,
    tag: &str,
    pass: &str,
) -> Result<()> {
    let program = gocryptfs_path(p)?;
    let mut cmd = crate::tools::hardened(&program);
    cmd.args(["-q", "-passfile", "/dev/stdin"]);
    if let Some(view) = target {
        if fs::read_dir(view).map_err(err)?.next().is_some() {
            return Err(occupied_error(view));
        }
        // The folder you use keeps what it read in memory (twice as fast
        // to open and read again); Sauron's own views for copying don't, as
        // one may sit beside the folder on the same files. gocryptfs 1.8
        // doesn't know the option, so it opens without it.
        if !view.starts_with(&p.vault_dir)
            && crate::vault::installer::supports_kernel_cache(&program)
        {
            cmd.arg("-kernel_cache");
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
        return Err(match (status.code(), target) {
            (Some(10), Some(view)) => occupied_error(view),
            (code, _) => gocryptfs_error(code),
        });
    }
    write.map_err(err)?;
    if let Some(view) = target {
        if !mounted(view, tag)? {
            return Err("Mount could not be verified".into());
        }
    }
    Ok(())
}
/// Starts the error for a locked folder that has files in it; the folder's
/// path follows it, so the app can offer to clear it.
pub const OCCUPIED: &str =
    "Files appeared in this folder while it was locked, so it can't be unlocked: ";

pub(in crate::vault) fn occupied_error(path: &Path) -> String {
    format!("{OCCUPIED}{}", path.display())
}

/// The folder an [`OCCUPIED`] error is about.
pub fn occupied_path(error: &str) -> Option<PathBuf> {
    error
        .find(OCCUPIED)
        .map(|i| PathBuf::from(&error[i + OCCUPIED.len()..]))
}

/// What a gocryptfs exit code means, in words (its exit codes are fixed).
pub(in crate::vault) fn gocryptfs_error(code: Option<i32>) -> String {
    match code {
        Some(12) => "Wrong password. Check it and try again.".into(),
        Some(22) => "Enter your password.".into(),
        Some(10) => "The folder isn't empty, so it can't be unlocked.".into(),
        Some(6) => "The encrypted files are missing or damaged.".into(),
        Some(8) | Some(23) => {
            "The encrypted folder's settings (gocryptfs.conf) can't be read.".into()
        }
        Some(19) => {
            "FUSE isn't available, so the folder can't be opened. Is fuse installed?".into()
        }
        Some(15) => "Unlocking was interrupted.".into(),
        // A usage error: an option this copy of gocryptfs doesn't have.
        Some(1) => "This gocryptfs is too old for Sauron. Update it in Settings → Encrypted directories, then try again.".into(),
        Some(code) => format!("gocryptfs couldn't open the folder (error {code})."),
        None => "gocryptfs stopped unexpectedly.".into(),
    }
}

/// How many files and folders are inside a locked folder's mount point.
pub fn occupied_entries(path: &Path) -> usize {
    fs::read_dir(path).map(|d| d.count()).unwrap_or(0)
}

/// Delete everything inside an encrypted folder that is locked, so it can be
/// unlocked again. Refuses unless it is sure: the folder is one of the
/// vault's, a real folder owned by this account, not mounted, its import is
/// complete (not unimported and not mid-restore), the folder password matches,
/// and there are no submounts or special files inside. Only the folder's
/// contents go; the encrypted files are never touched. Returns how many
/// entries were deleted.
pub fn clear_locked_folder(p: &AppPaths, path: &Path, pass: &str) -> Result<usize> {
    if !password_shape_ok(pass) {
        return Err("Enter your current folder password.".into());
    }
    let _lock = operation_lock(p)?;
    clear_locked_folder_checked(p, path, |p, path| {
        let work = Temp::new(&p.vault_dir)?;
        rewrap_copy(p, path, &gocryptfs_path(p)?, &work.0, pass, pass)?;
        Ok(())
    })
}

pub(super) fn clear_locked_folder_checked<F>(
    p: &AppPaths,
    path: &Path,
    verify_pass: F,
) -> Result<usize>
where
    F: FnOnce(&AppPaths, &Path) -> Result<()>,
{
    if !registered(p)?.iter().any(|known| known == path) {
        return Err("This isn't one of your encrypted folders.".into());
    }
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.is_dir() || meta.file_type().is_symlink() || meta.uid() != unsafe { libc::geteuid() } {
        return Err("This isn't a folder of yours, so it was left alone.".into());
    }
    if mounted(path, &id(path))? {
        return Err("This folder is unlocked, so nothing was deleted.".into());
    }
    let root = store(p, path);
    if !root.join("cipher").join("gocryptfs.conf").is_file() {
        return Err("The encrypted copy of this folder is missing, so nothing was deleted.".into());
    }
    if !root.join(sync::IMPORTED).is_file() {
        return Err(
            "This folder hasn't finished encrypting yet, so its files were left alone.".into(),
        );
    }
    if root.join("restore-record").try_exists().map_err(err)? {
        return Err(
            "Encryption removal is in progress for this folder, so nothing was deleted.".into(),
        );
    }
    verify_pass(p, path)?;
    // It may be closed (mode 000): opened to look inside and clear it, then
    // closed again once it's empty.
    guard(path, false)?;
    let cleared = (|| -> Result<usize> {
        removable_tree(path)?;
        let mut removed = 0;
        for entry in fs::read_dir(path).map_err(err)? {
            let entry = entry.map_err(err)?;
            // The entry's own type: links are removed, never followed.
            let kind = entry.file_type().map_err(err)?;
            if kind.is_dir() {
                remove_staged_tree(&entry.path()).map_err(err)?;
            } else {
                fs::remove_file(entry.path()).map_err(err)?;
            }
            removed += 1;
        }
        Ok(removed)
    })();
    match cleared {
        Ok(removed) => {
            guard(path, true)?;
            Ok(removed)
        }
        Err(e) => {
            reguard_locked(p);
            Err(e)
        }
    }
}

/// While a folder is locked its empty mount point is closed to everyone
/// (mode 000), so a program started then (a browser, say) can't fill it
/// with new files that would later stop it from unlocking. Opened again
/// (0700) just before unlocking. A mounted folder is left alone.
pub(in crate::vault) fn guard(path: &Path, closed: bool) -> Result<()> {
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

/// Whether a folder is closed to everyone, as a locked one is.
pub(super) fn closed(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.mode() & 0o777 == 0)
}

/// Atomically seal an unmounted vault folder (`0o000`) while verifying it is
/// empty: opens a directory fd (never following symlinks), verifies ownership,
/// immediately `fchmod(fd, 0o000)` to close the post-unmount write window,
/// then reads directory entries from that already-open fd. One with files in
/// it is opened again (`0o700`), so they can still be reached.
pub(in crate::vault) fn seal_and_verify_empty(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!("Unsafe mount point: {}", path.display()));
    }
    // Already guarded (0o000): briefly open permissions so we can obtain the fd.
    if meta.mode() & 0o777 == 0 {
        guard(path, false)?;
    }
    let cpath = CString::new(path.as_os_str().as_bytes()).map_err(err)?;
    // SAFETY: valid NUL-terminated path and constant flags.
    let fd = unsafe {
        libc::open(
            cpath.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(err(io::Error::last_os_error()));
    }
    // Immediately seal to 0o000 before reading entries, closing the race window
    // where a lingering browser helper could drop plaintext files after unmount.
    // SAFETY: `fd` is an open directory descriptor we own.
    if unsafe { libc::fchmod(fd, 0o000) } != 0 {
        let e = io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(err(e));
    }
    // `fdopendir` takes ownership of `fd` on success.
    // SAFETY: `fd` is a valid open directory fd.
    let dir = unsafe { libc::fdopendir(fd) };
    if dir.is_null() {
        let e = io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(err(e));
    }
    // SAFETY: `dir` is a valid DIR*, open until it's closed below.
    let reopen = || unsafe { libc::fchmod(libc::dirfd(dir), 0o700) };
    let mut non_empty = false;
    loop {
        // SAFETY: `dir` is a valid DIR*; clear errno before each readdir call.
        unsafe { *libc::__errno_location() = 0 };
        let entry = unsafe { libc::readdir(dir) };
        if entry.is_null() {
            let e = io::Error::last_os_error();
            let failed = e.raw_os_error().unwrap_or(0) != 0;
            if failed {
                reopen();
            }
            unsafe { libc::closedir(dir) };
            if failed {
                return Err(err(e));
            }
            break;
        }
        // SAFETY: `d_name` is a NUL-terminated C string inside `dirent`.
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            non_empty = true;
            reopen();
            unsafe { libc::closedir(dir) };
            break;
        }
    }
    if non_empty {
        return Err(format!("Plaintext files remain at {}", path.display()));
    }
    Ok(())
}

/// Close every encrypted folder that's locked (not mounted) and empty
/// again, after something failed part way with its mount point open.
pub(in crate::vault) fn reguard_locked(p: &AppPaths) {
    for path in usable(p) {
        let locked = !mounted(&path, &id(&path)).unwrap_or(true);
        let empty = fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none());
        if locked && empty {
            let _ = guard(&path, true);
        }
    }
}

pub(in crate::vault) fn unmount_once(path: &Path, lazy: bool) -> Result<()> {
    let mut cmd = crate::tools::hardened(crate::tools::first(&["fusermount3", "fusermount"]));
    cmd.arg("-u");
    if lazy {
        cmd.arg("-z");
    }
    run(cmd.arg("--").arg(path))
}

pub(in crate::vault) fn is_busy(error: &str) -> bool {
    crate::vault::is_busy_error(error)
}

/// Unmount a user-facing vault folder. Retries briefly for a program that just
/// exited and is still releasing its final descriptors, but never lazy-unmounts
/// a folder a user program is still actively using.
pub(in crate::vault) fn unmount(path: &Path, tag: &str) -> Result<()> {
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

/// Unmount Sauron's own private staging view inside `vault_dir`. Desktop
/// volume monitors (gvfs, tracker) briefly probe every new FUSE mount, so we
/// retry with backoff and fall back to a lazy detach (`-z`) if a desktop
/// daemon still holds a reference after all files were flushed.
pub(in crate::vault) fn unmount_view(path: &Path, tag: &str) -> Result<()> {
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

pub fn unlocked_dirs(p: &AppPaths) -> Result<std::collections::BTreeSet<PathBuf>> {
    let mut open = std::collections::BTreeSet::new();
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(open);
    }
    // One folder that can't be checked or used doesn't hide the others.
    for folder in recorded(p)?.0 {
        if is_open(&folder.path) {
            open.insert(folder.path);
        }
    }
    Ok(open)
}

fn is_open(path: &Path) -> bool {
    matches!(mounted(path, &id(path)), Ok(true))
}

/// Where a folder is open besides its own path: a folder it's in was moved
/// while it was open, and its files are still readable there.
pub(super) fn moved_to(p: &AppPaths, path: &Path) -> Result<Option<PathBuf>> {
    Ok(moved_in(p, &crate::vault::reset::our_mounts()?, path))
}

fn moved_in(p: &AppPaths, mounts: &[(PathBuf, String)], path: &Path) -> Option<PathBuf> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let tag = id(path);
    let mut tagged = mounts
        .iter()
        .filter(|(_, source)| *source == tag)
        .peekable();
    tagged.peek()?;
    // Not Sauron's own views for copying: they have the same tag.
    let (here, vault) = (real(path), real(&p.vault_dir));
    let (point, _) = tagged.find(|(point, _)| *point != here && !point.starts_with(&vault))?;
    Some(point.clone())
}

/// Every folder open somewhere else than at its own path, with where.
pub fn open_elsewhere(p: &AppPaths) -> Vec<(PathBuf, PathBuf)> {
    if !p.vault_dir.is_dir() {
        return Vec::new();
    }
    let (Ok((folders, _)), Ok(mounts)) = (recorded(p), crate::vault::reset::our_mounts()) else {
        return Vec::new();
    };
    let moved = |path: PathBuf| moved_in(p, &mounts, &path).map(|point| (path, point));
    folders.into_iter().filter_map(|f| moved(f.path)).collect()
}

/// Close a folder where it was moved to, so it never opens twice. Returns
/// whether it was open there.
fn close_moved(p: &AppPaths, path: &Path) -> Result<bool> {
    let mut closed = false;
    while let Some(point) = moved_to(p, path)? {
        let used = !crate::browsers::users_of(Path::new("/proc"), &point).is_empty();
        if used {
            return Err(format!(
                "{} was moved while it was open, and a program is using it at {}. Close that program, then try again.",
                path.display(),
                point.display()
            ));
        }
        clear_browser_caches(p, path);
        unmount(&point, &id(path))?;
        let _ = sync::flush_filesystem(&store(p, path).join("cipher"));
        seal_and_verify_empty(&point)?;
        closed = true;
    }
    Ok(closed)
}

/// After [`close_moved`] closed it: whether that's all there was to lock.
/// What's at its own path now, if anything, can be an ordinary folder put
/// there since (a copy, say): that one is never closed off.
fn replaced(p: &AppPaths, path: &Path) -> bool {
    let expected = fs::read_to_string(store(p, path).join("mount-id")).unwrap_or_default();
    !is_open(path) && !identity(path).is_ok_and(|now| sync::same_inode(&now, &expected))
}

/// Whether this folder is locked, and not just unreadable for a moment.
pub fn surely_locked(path: &Path) -> bool {
    matches!(mounted(path, &id(path)), Ok(false))
}

pub(in crate::vault) fn locked_count(p: &AppPaths) -> Result<usize> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(0);
    }
    private_tree(p)?;
    let (on_record, unreadable) = recorded(p)?;
    if let Some(why) = unreadable.into_iter().next() {
        return Err(why);
    }
    let mut n = 0;
    for folder in on_record {
        // Not sure isn't locked.
        let open = match folder.problem {
            _ if moved_to(p, &folder.path)?.is_some() => true,
            Some(_) => is_open(&folder.path),
            None => mounted(&folder.path, &id(&folder.path))?,
        };
        n += usize::from(!open);
    }
    Ok(n)
}
/// Open the encrypted folders, or only those in `only` when given (the
/// others stay as they are). Every folder opened here is closed again if
/// one fails. One that can't be used where it is now, or whose import can't
/// be finished, keeps only itself closed; returns what to say about those.
pub(in crate::vault) fn unlock(
    p: &AppPaths,
    pass: &str,
    only: Option<&[PathBuf]>,
) -> Result<Vec<String>> {
    let mut opened = Vec::<PathBuf>::new();
    let (mut wanted, mut notes) = recorded(p)?;
    if let Some(only) = only {
        let known = |dir: &PathBuf| wanted.iter().any(|f| f.path == *dir);
        if only.is_empty() || !only.iter().all(known) {
            return Err("That folder isn't encrypted.".into());
        }
        wanted.retain(|f| only.contains(&f.path));
        notes.clear();
    }
    let mut usable = Vec::new();
    for folder in wanted {
        match folder.problem {
            Some(why) if only.is_some() => return Err(why),
            Some(why) => notes.push(stays_locked(&folder.path, &why)),
            None => usable.push(folder.path),
        }
    }
    if usable.is_empty() {
        if let Some(why) = notes.into_iter().next() {
            return Err(why);
        }
        return Ok(Vec::new());
    }
    let mut unfinished = None;
    let first = usable[..1].to_vec();
    for path in usable {
        let tag = id(&path);
        let ready = close_moved(p, &path)
            .and_then(|_| ensure_mount_point(p, &path))
            .map(|_| finish_import(p, &path, pass));
        if let (Ok(Err(why)), None) = (&ready, only) {
            notes.push(format!("{} wasn't opened. {why}", path.display()));
            unfinished.get_or_insert(why.clone());
            continue;
        }
        let result = ready.and_then(|finished| finished).and_then(|_| {
            if !mounted(&path, &tag)? {
                crypt(p, &store(p, &path).join("cipher"), Some(&path), &tag, pass)?;
                caches_outside(p, &path);
                opened.push(path.clone());
            }
            Ok(())
        });
        if let Err(mut reason) = result {
            for mounted_path in opened.iter().rev() {
                // Caches moved outside go as at every lock.
                clear_browser_caches(p, mounted_path);
                if let Err(e) = unmount(mounted_path, &id(mounted_path)) {
                    reason.push_str(&format!("; {} remains open: {e}", mounted_path.display()));
                }
            }
            reguard_locked(p);
            return Err(reason);
        }
    }
    if unfinished.is_some() {
        reguard_locked(p);
    }
    match unfinished {
        // Nothing opened: a wrong password can be all it was.
        Some(why) if opened.is_empty() => Err(why),
        // All open already: nothing has looked at the password yet.
        None if opened.is_empty() => face::check_password(p, &first, pass).map(|()| notes),
        _ => Ok(notes),
    }
}

fn stays_locked(path: &Path, why: &str) -> String {
    format!(
        "{} stays locked until this is put right. {why}",
        path.display()
    )
}

pub(in crate::vault) fn lock(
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

pub(in crate::vault) fn lock_all(
    p: &AppPaths,
    dirs: &[PathBuf],
    pass: &str,
    allow_no_backup: bool,
) -> Result<Vec<String>> {
    // Do not declare the vault locked while an interrupted import has a
    // decrypted staging mount. Only unmount our specifically tagged views.
    let mut failed = Vec::new();
    for e in fs::read_dir(&p.vault_dir).map_err(err)? {
        let e = e.map_err(err)?;
        if e.file_name().to_string_lossy().starts_with(".import-") {
            let close = || -> Result<()> {
                let view = e.path().join("view");
                if view.try_exists().map_err(err)? {
                    let tag = fs::read_to_string(e.path().join("tag")).map_err(err)?;
                    unmount_view(&view, &tag)?;
                }
                Ok(())
            };
            failed.extend(close().err());
        }
    }
    let (on_record, unreadable) = recorded(p)?;
    let mut all: Vec<PathBuf> = on_record.iter().map(|f| f.path.clone()).collect();
    // One already encrypted isn't new, even if its record can't be read.
    let new_dirs: Vec<_> = dirs
        .iter()
        .filter(|dir| !all.contains(dir) && !managed(p, dir))
        .collect();
    let mut plan = backup::Plan::BackupAfter;
    let mut warnings = Vec::new();
    if !new_dirs.is_empty() {
        // New folders only join a vault nothing is wrong with.
        registered(p)?;
        if let Some(why) = failed.into_iter().next() {
            return Err(why);
        }
        failed = Vec::new();
        for path in &new_dirs {
            // Closed since its encrypted data was deleted: it's new again.
            reopen_orphan(p, path)?;
            tidy_move(p, path)?;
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
    for dir in new_dirs.into_iter().cloned().collect::<Vec<_>>() {
        let path = validate(p, &dir, true)?;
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
    // Every folder is closed that can be, the open ones first, whatever is
    // wrong with another.
    let problem = |path: &PathBuf| {
        let folder = on_record.iter().find(|f| f.path == *path);
        folder.and_then(|f| f.problem.as_deref())
    };
    let (open, closed): (Vec<_>, Vec<_>) = all.iter().partition(|path| is_open(path));
    for path in open.into_iter().chain(closed) {
        let done = match problem(path) {
            None => close(p, path, pass),
            // Closing one that stopped answering can be all it needed.
            Some(_) => close_misplaced(p, path).map(|()| {
                if let Err(why) = validate(p, path, false) {
                    warnings.push(stays_locked(path, &why));
                }
            }),
        };
        if let Err(e) = done {
            failed.push(e);
            continue;
        }
        if let Some(kept) = retained_backup(p, path) {
            let note = backup::reminder(path, &kept);
            if !warnings.contains(&note) {
                warnings.push(note);
            }
        }
    }
    failed.extend(unreadable);
    if failed.is_empty() {
        return Ok(warnings);
    }
    let mut said = failed.join(". ");
    let left: Vec<String> = all
        .iter()
        .filter_map(|path| match moved_to(p, path) {
            Ok(Some(point)) => Some(point),
            _ => is_open(path).then(|| path.clone()),
        })
        .map(|path| path.display().to_string())
        .collect();
    if !left.is_empty() {
        said.push_str(&format!(". Still unlocked: {}", left.join(", ")));
    }
    Err(said)
}

/// Lock one folder, open or not.
fn close(p: &AppPaths, path: &Path, pass: &str) -> Result<()> {
    if close_moved(p, path)? && replaced(p, path) {
        return Ok(());
    }
    ensure_mount_point(p, path)?;
    finish_import(p, path, pass)?;
    unmount_view(&store(p, path).join("view"), &id(path))?;
    // Its caches outside the profile too, the first time included.
    clear_browser_caches(p, path);
    unmount(path, &id(path))?;
    seal_and_verify_empty(path)?;
    let _ = sync::flush_filesystem(&store(p, path).join("cipher"));
    Ok(())
}

/// Lock a folder that can't be used where it is now, wherever it's open.
/// What's at its path may not be its mount point any more.
fn close_misplaced(p: &AppPaths, path: &Path) -> Result<()> {
    close_moved(p, path)?;
    if !is_open(path) {
        return Ok(());
    }
    clear_browser_caches(p, path);
    unmount(path, &id(path))?;
    let _ = sync::flush_filesystem(&store(p, path).join("cipher"));
    let expected = fs::read_to_string(store(p, path).join("mount-id")).map_err(err)?;
    if identity(path).is_ok_and(|now| sync::same_inode(&now, &expected)) {
        seal_and_verify_empty(path)?;
    }
    Ok(())
}

/// Enroll a single folder into the gocryptfs Vault using the existing Vault
/// password and leave it unlocked (mounted) without disturbing other mounts.
/// `allow_no_backup`: the person confirmed it may be encrypted without a
/// backup when the local disk has no room.
pub(in crate::vault) fn enroll_and_unlock(
    p: &AppPaths,
    dir: &Path,
    pass: &str,
    allow_no_backup: bool,
) -> Result<Vec<String>> {
    // Validate target lies inside `$HOME` and outside reserved directories before creating it.
    let validated_pre = validate(p, dir, false)?;
    if !validated_pre.exists() {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&validated_pre)
            .map_err(err)?;
    }
    let path = validate(p, &validated_pre, true)?;
    let tag = id(&path);
    let all = registered(p)?;
    let mut warnings = Vec::new();

    if all.contains(&path) {
        close_moved(p, &path)?;
        ensure_mount_point(p, &path)?;
        finish_import(p, &path, pass)?;
        if !mounted(&path, &tag)? {
            crypt(p, &store(p, &path).join("cipher"), Some(&path), &tag, pass)?;
            caches_outside(p, &path);
        }
        return Ok(warnings);
    }

    if all
        .iter()
        .any(|v| v.starts_with(&path) || path.starts_with(v))
    {
        return Err("This folder overlaps an existing encrypted folder.".into());
    }
    if !all.is_empty() {
        for existing in &all {
            unmount_view(&store(p, existing).join("view"), &id(existing))?;
        }
        face::check_password(p, &all, pass)?;
    }

    // Closed since its encrypted data was deleted: it's new again.
    reopen_orphan(p, &path)?;
    tidy_move(p, &path)?;
    // An empty folder whose move to the local disk was interrupted isn't
    // new: its files are in that backup, and `import` picks the move up.
    let empty =
        fs::read_dir(&path).map_err(err)?.next().is_none() && pending_backup(p, &path)?.is_none();
    if empty {
        sync::enroll(p, &path, pass, &path, true)?;
    } else {
        removable_tree(&path)?;
        let plan = backup::plan(p, &[path.as_path()], allow_no_backup)?;
        warnings.extend(import(p, &path, pass, plan)?);
    }

    ensure_mount_point(p, &path)?;
    finish_import(p, &path, pass)?;
    unmount_view(&store(p, &path).join("view"), &tag)?;
    if !mounted(&path, &tag)? {
        crypt(p, &store(p, &path).join("cipher"), Some(&path), &tag, pass)?;
    }
    // A browser's caches go, as when it's locked for the first time.
    clear_browser_caches(p, &path);
    caches_outside(p, &path);
    Ok(warnings)
}

/// A folder is about to be locked, or just was for the first time: if a
/// browser's profile is in it, that browser's caches go, wherever they are.
fn clear_browser_caches(p: &AppPaths, path: &Path) {
    if let Some(browser) = crate::browsers::for_profile(&p.home_dir, path) {
        browser.clear_caches(&p.home_dir);
    }
}

/// A whole Chromium profile just unlocked: its busiest caches go outside
/// the encrypted folder while it's open, where they're fast.
fn caches_outside(p: &AppPaths, path: &Path) {
    let home = &p.home_dir;
    if let Some(browser) =
        crate::browsers::for_profile(home, path).filter(|b| b.profile_dir(home) == path)
    {
        browser.link_caches(home);
    }
}

/// Lock one open folder (a browser's, when the browser closes), leaving
/// the others as they are. Its caches are cleared first if it's a browser.
pub fn lock_folder(p: &AppPaths, path: &Path) -> Result<()> {
    let _lock = operation_lock(p)?;
    let (on_record, _) = recorded(p)?;
    let Some(folder) = on_record.into_iter().find(|f| f.path == path) else {
        return Err(format!("{} isn't an encrypted folder.", path.display()));
    };
    let tag = id(path);
    if let Some(point) = moved_to(p, path)? {
        if !crate::browsers::users_of(Path::new("/proc"), &point).is_empty() {
            return Err(STILL_OPEN.into());
        }
        if close_moved(p, path)? && replaced(p, path) {
            return Ok(());
        }
    }
    // Something that isn't a folder at its path: nothing is open there.
    let was_mounted = match folder.problem {
        Some(_) => is_open(path),
        None => mounted(path, &tag)?,
    };
    if was_mounted {
        // Opened again since it closed: leave it open.
        if !crate::browsers::users_of(Path::new("/proc"), path).is_empty() {
            return Err(STILL_OPEN.into());
        }
        if folder.problem.is_some() {
            return close_misplaced(p, path);
        }
        clear_browser_caches(p, path);
        unmount(path, &tag)?;
    } else if sync::original_in_place(p, path) {
        return Err(format!(
            "{} isn't encrypted yet: that stopped part way. Unlock it to finish.",
            path.display()
        ));
    } else if folder.problem.is_some() || !path.try_exists().map_err(err)? {
        // Deleted or replaced while locked: its files are safe in the vault.
        return Ok(());
    }
    // Seal to 0o000 immediately after unmount before verifying emptiness, then
    // flush the backing cipher directory to cluster storage.
    let checked = ensure_mount_point(p, path).and_then(|_| seal_and_verify_empty(path));
    if was_mounted {
        let _ = sync::flush_filesystem(&store(p, path).join("cipher"));
    }
    if let Err(e) = checked {
        reguard_locked(p);
        return Err(e);
    }
    Ok(())
}

/// [`lock_folder`] found the folder in use again.
pub const STILL_OPEN: &str = "It's open again.";

/// An open folder and the programs (pid, name) with files open in it.
pub type InUse = (PathBuf, Vec<(u32, String)>);

pub(in crate::vault) fn is_mounted(path: &Path) -> Result<bool> {
    mounted(path, &id(path))
}

/// Open encrypted folders that programs still have files open in, with
/// those programs: (folder, [(pid, name)]). Locking would fail until they
/// close.
pub fn in_use(p: &AppPaths) -> Result<Vec<InUse>> {
    if !p.vault_dir.try_exists().map_err(err)? {
        return Ok(Vec::new());
    }
    let folders: Vec<PathBuf> = recorded(p)?.0.into_iter().map(|f| f.path).collect();
    in_use_in(p, &folders)
}

/// Like [`in_use`], limited to the folders in `dirs`.
pub fn in_use_in(p: &AppPaths, dirs: &[PathBuf]) -> Result<Vec<InUse>> {
    let mut busy = Vec::new();
    if dirs.is_empty() || !p.vault_dir.try_exists().map_err(err)? {
        return Ok(busy);
    }
    for path in dirs {
        let mut points: Vec<PathBuf> = moved_to(p, path)?.into_iter().collect();
        if is_open(path) {
            points.push(path.clone());
        }
        let users: Vec<(u32, String)> = points
            .iter()
            .flat_map(|point| crate::browsers::users_of(Path::new("/proc"), point))
            .map(|pid| {
                let name = fs::read_to_string(format!("/proc/{pid}/comm"))
                    .map(|n| n.trim().to_owned())
                    .unwrap_or_else(|_| "a program".into());
                (pid, name)
            })
            .collect();
        if !users.is_empty() {
            busy.push((path.clone(), users));
        }
    }
    Ok(busy)
}

// Include interrupted removals in the manager even if settings were saved just
// before a crash. The registry remains authoritative until retirement.
