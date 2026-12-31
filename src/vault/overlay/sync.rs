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
    /// Bring an earlier copy up to date: what's gone from the source goes
    /// from the copy too, but only once everything else has arrived.
    Update,
    Verify,
    /// The same by sizes and exact dates alone: quick, for a second look.
    VerifyDates,
    VerifyRemaining,
    /// Everything there is in the copy too, the same or written since.
    VerifyKept,
}

/// Encrypted files inside a folder that failed their cryptographic integrity
/// check (`EIO`) and could not be read during encryption removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DamagedFiles {
    pub folder: PathBuf,
    /// Clean paths relative to `folder` (no leading `/`, no `..`).
    pub files: Vec<String>,
    /// Which of them are folders: everything in one is out of reach.
    pub folders: Vec<String>,
}

/// Failure returned by encryption removal. When unreadable encrypted files
/// caused the failure, `damaged` carries their exact relative paths so the UI
/// can display real locations and offer an explicit skip-and-restore action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveError {
    pub message: String,
    pub damaged: Option<DamagedFiles>,
}

impl RemoveError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            damaged: None,
        }
    }
}

impl From<String> for RemoveError {
    fn from(message: String) -> Self {
        Self::plain(message)
    }
}

impl From<&str> for RemoveError {
    fn from(message: &str) -> Self {
        Self::plain(message)
    }
}

enum SyncErr {
    IoIntegrity(String),
    Other(String),
}

pub(super) fn is_safe_rel_path(rel: &str) -> bool {
    use std::path::Component;
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.bytes().any(|b| matches!(b, 0 | b'\n' | b'\r'))
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Escape an exact relative path for `rsync --exclude` anchored at the transfer
/// root (`/`), so metacharacters like `[1]` or `*` match only that literal path.
///
/// In rsync's pattern matcher, `\` is only treated as an escape character when
/// the pattern contains at least one wildcard (`*`, `?`, or `[`). Without any
/// wildcard, `\` is matched literally — escaping `\` in that case would match
/// `\\` instead of `\` and skip the wrong sibling file.
pub(super) fn escape_rsync_literal(rel: &str) -> String {
    let has_wild = rel.contains(['*', '?', '[']);
    let mut out = String::with_capacity(rel.len() + 4);
    out.push('/');
    for ch in rel.chars() {
        if has_wild && matches!(ch, '\\' | '*' | '?' | '[') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Extract relative paths inside `view_root` that failed with `Input/output error (5)`
/// from rsync's stderr.
pub(super) fn parse_rsync_eio_paths(stderr: &str, view_root: &Path) -> Vec<String> {
    let prefix = format!("{}/", view_root.to_string_lossy().trim_end_matches('/'));
    let mut found = Vec::new();
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(end_quote) = trimmed
            .rfind("\": Input/output error (5)")
            .or_else(|| trimmed.rfind("\" failed: Input/output error (5)"))
            .or_else(|| trimmed.rfind("\") failed: Input/output error (5)"))
        {
            if let Some(start_quote) = trimmed[..end_quote].find('"') {
                let raw = &trimmed[start_quote + 1..end_quote];
                let rel = raw
                    .strip_prefix(&prefix)
                    .unwrap_or(raw)
                    .trim_start_matches('/');
                if is_safe_rel_path(rel) {
                    found.push(rel.to_string());
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("ERROR: ") {
            if let Some(rel) = rest.strip_suffix(" failed verification -- update discarded.") {
                let rel = rel.trim_start_matches('/');
                if is_safe_rel_path(rel) {
                    found.push(rel.to_string());
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn dir_excluded_from_scan(rel: &str, name: &str, depth: usize, excludes: &[String]) -> bool {
    if depth == 0 && name.starts_with(".Trash-") {
        return true;
    }
    excludes.iter().any(|pat| {
        let pat = pat.trim_end_matches('/');
        if let Some(sub) = pat.strip_prefix("**/") {
            rel == sub || rel.ends_with(&format!("/{sub}"))
        } else if let Some(anchored) = pat.strip_prefix('/') {
            rel == anchored
        } else {
            !pat.contains('*') && name == pat
        }
    })
}

/// Fallback scan of `view_root` to find every file or directory returning `EIO`
/// (never follows symlinks, respects the same exclude patterns).
pub(super) fn scan_eio_paths(view_root: &Path, excludes: &[String]) -> Vec<String> {
    use std::io::Read;
    let mut found = Vec::new();
    let mut stack: Vec<(PathBuf, String, usize)> =
        vec![(view_root.to_path_buf(), String::new(), 0)];
    let mut buf = [0u8; 64 * 1024];
    while let Some((dir, rel_dir, depth)) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.raw_os_error() == Some(libc::EIO) => {
                if is_safe_rel_path(&rel_dir) {
                    found.push(rel_dir);
                }
                continue;
            }
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            let rel = if rel_dir.is_empty() {
                name_str.to_string()
            } else {
                format!("{rel_dir}/{name_str}")
            };
            let path = entry.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) if e.raw_os_error() == Some(libc::EIO) => {
                    if is_safe_rel_path(&rel) {
                        found.push(rel);
                    }
                    continue;
                }
                Err(_) => continue,
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if !dir_excluded_from_scan(&rel, name_str, depth, excludes) {
                    stack.push((path, rel, depth + 1));
                }
            } else if meta.is_file() {
                let mut eio = false;
                match File::open(&path) {
                    Ok(mut f) => loop {
                        match f.read(&mut buf) {
                            Ok(0) => break,
                            Ok(_) => (),
                            Err(e) if e.raw_os_error() == Some(libc::EIO) => {
                                eio = true;
                                break;
                            }
                            Err(_) => break,
                        }
                    },
                    Err(e) if e.raw_os_error() == Some(libc::EIO) => eio = true,
                    Err(_) => (),
                }
                if eio && is_safe_rel_path(&rel) {
                    found.push(rel);
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// "2 folders and 1 file".
pub fn folders_and_files(folders: usize, files: usize) -> String {
    let some = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let both: Vec<String> = [some(folders, "folder"), some(files, "file")]
        .into_iter()
        .flatten()
        .collect();
    both.join(" and ")
}

pub(super) fn format_damaged_error(
    folder: &Path,
    rel_paths: &[String],
    folders: &[String],
) -> String {
    let n = rel_paths.len();
    let mut out = if !folders.is_empty() {
        let what = folders_and_files(folders.len(), n - folders.len());
        format!("{what} cannot be read, nor anything in a folder that can't:\n")
    } else if n == 1 {
        "1 encrypted file failed its integrity check and cannot be read:\n".to_string()
    } else {
        format!("{n} encrypted files failed their integrity check and cannot be read:\n")
    };
    for rel in rel_paths.iter().take(6) {
        out.push_str(&format!("• {}\n", folder.join(rel).display()));
    }
    if n > 6 {
        out.push_str(&format!("• … and {} more\n", n - 6));
    }
    out.push_str(
        "\nYour other files are intact. You can unlock the folder and permanently delete \
         these files yourself, or skip them below to restore every healthy file.",
    );
    out
}

pub(super) fn map_rsync_spawn_err(e: io::Error) -> String {
    if e.kind() == io::ErrorKind::NotFound {
        "rsync isn't installed or couldn't be found. Install rsync and try again.".into()
    } else {
        format!("Could not run rsync: {e}")
    }
}

#[cfg(test)]
thread_local! {
    /// What another program does right after each comparison, in tests: the
    /// worst moment, as what it saves then has been compared already.
    pub(super) static AFTER_COMPARING: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

fn sync_files_checked(
    from: &Path,
    to: &Path,
    excludes: &[String],
    mode: SyncMode,
) -> std::result::Result<(), SyncErr> {
    let mut cmd = crate::tools::command("rsync");
    for pattern in excludes {
        cmd.arg(format!("--exclude={pattern}"));
    }
    cmd.arg("-aHAX").arg("-8").arg("--numeric-ids");
    let verify = matches!(
        mode,
        SyncMode::Verify | SyncMode::VerifyDates | SyncMode::VerifyRemaining | SyncMode::VerifyKept
    );
    if matches!(mode, SyncMode::Update) {
        cmd.args(["--checksum", "--delete-after"]);
    }
    if matches!(mode, SyncMode::CopyPlain) {
        cmd.arg("--sparse");
    }
    if verify {
        cmd.args(["--dry-run", "--itemize-changes"]);
        // To the nanosecond: a file can be saved twice within a second.
        cmd.arg(match mode {
            SyncMode::VerifyDates => "--modify-window=-1",
            _ => "--checksum",
        });
        if matches!(mode, SyncMode::VerifyRemaining) {
            // Deleting some entries changes directory timestamps. Every
            // surviving file must still match its counterpart in the backup.
            cmd.arg("--omit-dir-times");
        } else if matches!(mode, SyncMode::VerifyKept) {
            cmd.args(["--omit-dir-times", "--update"]);
        } else {
            cmd.arg("--delete");
        }
    }
    let out = cmd
        .arg("--")
        .arg(from.join(""))
        .arg(to.join(""))
        .output()
        .map_err(|e| SyncErr::Other(map_rsync_spawn_err(e)))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if stderr.contains("Input/output error (5)") {
            return Err(SyncErr::IoIntegrity(stderr));
        }
        return Err(SyncErr::Other(format!("rsync failed: {stderr}")));
    }
    #[cfg(test)]
    if verify {
        AFTER_COMPARING.with_borrow_mut(|then| then.iter_mut().for_each(|then| then()));
    }
    if verify && !out.stdout.is_empty() {
        return Err(SyncErr::Other(
            "Imported files differ from the originals. Close writers and retry.".into(),
        ));
    }
    Ok(())
}

pub(in crate::vault) fn sync_files(
    from: &Path,
    to: &Path,
    excludes: &[String],
    mode: SyncMode,
) -> Result<()> {
    sync_files_checked(from, to, excludes, mode).map_err(|e| match e {
        SyncErr::IoIntegrity(stderr) => format!(
            "An encrypted file failed its integrity check (Input/output error). \
             If it is a disposable browser file, unlock the folder and permanently delete that file (Shift+Delete), then retry.\n{stderr}"
        ),
        SyncErr::Other(msg) => msg,
    })
}
/// Swap two folders in one step.
pub(in crate::vault) fn exchange(a: &Path, b: &Path) -> Result<()> {
    // One that can't be written to can't be moved: it can, just for this.
    let mut read_only = Vec::new();
    for (dir, to) in [(a, b), (b, a)] {
        let was = fs::symlink_metadata(dir).map_err(err)?.permissions();
        if was.mode() & 0o200 == 0 {
            let writable = fs::Permissions::from_mode(was.mode() | 0o200);
            fs::set_permissions(dir, writable).map_err(err)?;
            read_only.push((dir, to, was));
        }
    }
    let swapped = swap(a, b);
    for (dir, to, was) in read_only {
        let _ = fs::set_permissions(if swapped.is_ok() { to } else { dir }, was);
    }
    swapped
}
fn swap(a: &Path, b: &Path) -> Result<()> {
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
            if closed(path) {
                guard(path, false)?;
            }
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
        if nothing_mounted_in(&stage).is_ok() {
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
    if mounted(path, &tag)? {
        return mark_imported(&root);
    }
    if root.join(IMPORTED).try_exists().map_err(err)? {
        return guard(path, false);
    }
    let current = identity(path)?;
    let swapped = same_inode(&current, &expected);
    // While the original is still here it keeps its own mode, which the
    // comparison below looks at too.
    if swapped || closed(path) {
        guard(path, false)?;
    }
    let backup_dir = backup(path);
    let saved = backup_dir.join("original");
    // By its inode alone (the disk has another number here), only when empty.
    if current == expected || swapped && !has_entries(path)? {
        // Stopped between the swap and the last look at the original.
        let source_id = fs::read_to_string(root.join("source-id")).unwrap_or_default();
        let unchecked = root.join(SWAPPING).is_file()
            && !same_inode(&source_id, &expected)
            && identity(&saved).is_ok_and(|now| same_inode(&now, &source_id))
            && has_entries(&saved)?;
        if !unchecked {
            return mark_imported(&root);
        }
        // Locked all the same: the next unlock takes that look.
        if pass.is_empty() {
            return Ok(());
        }
        // A wrong password must not put the original back in reach.
        let one = [path.to_path_buf()];
        if let Err(e) = face::check_password(p, &one, pass) {
            // Nor leave the empty folder open to new files.
            if !has_entries(path)? {
                guard(path, true)?;
            }
            return Err(e);
        }
        return check_swapped(p, path, &saved, pass);
    }
    // The empty placeholder exists until the swap, so without it the import
    // finished (on another disk the folder's numbers differ: a home copied
    // or restored elsewhere). Never mark imported when the original folder is
    // still sitting at `path` with files inside.
    if !saved.try_exists().map_err(err)? {
        let source_id = fs::read_to_string(root.join("source-id")).map_err(err)?;
        if same_inode(&current, &source_id) && has_entries(path)? {
            return Err(format!(
                "Import of {} didn't finish and its swap placeholder is missing. Your original files are still at {} — back them up or move them before continuing.",
                path.display(),
                path.display()
            ));
        }
        return mark_imported(&root);
    }
    let source_id = fs::read_to_string(root.join("source-id")).map_err(err)?;
    if !same_inode(&identity(&saved)?, &expected) || !same_inode(&current, &source_id) {
        return Err("Mount point identity changed. Original and encrypted data retained.".into());
    }
    // Closed already if it stopped just before the swap.
    moves::reopen(&saved)?;
    if has_entries(&saved)? {
        return Err("Import placeholder is occupied.".into());
    }
    if pass.is_empty() {
        return Err(format!(
            "{} isn't encrypted yet: that stopped part way. Unlock it to finish.",
            path.display()
        ));
    }
    // Emptied since: the encrypted copy may be all that's left, so it stays
    // as it is.
    if has_entries(path)? {
        match_copy(p, path, path, pass).map_err(|e| {
            format!(
                "{e} {} isn't encrypted yet: its files are still there, unchanged.",
                path.display()
            )
        })?;
    }
    in_use_error(path)?;
    // Closed, so nothing is saved in the folder until it's really open.
    guard(&saved, true)?;
    if !root.join(SWAPPING).try_exists().map_err(err)? {
        put(&root.join(SWAPPING), b"1\n")?;
        sync_dir(&root)?;
    }
    exchange(path, &saved)?;
    sync_dir(&backup_dir)?;
    sync_dir(path.parent().unwrap())?;
    check_swapped(p, path, &saved, pass)
}
/// The last look at an original just swapped for its encrypted copy: what was
/// saved into it after it was compared goes into the copy too. Nothing
/// reaches it by its path any more, so nothing comes after this. If it can't
/// be done, the original goes back in its place.
fn check_swapped(p: &AppPaths, path: &Path, saved: &Path, pass: &str) -> Result<()> {
    let checked = (|| {
        if !crate::browsers::users_of(Path::new("/proc"), saved).is_empty() {
            return Err(format!(
                "Close the programs using {} first: it's swapped for its encrypted copy.",
                path.display()
            ));
        }
        if has_entries(saved)? && !same_dates(p, path, saved, pass) {
            match_copy(p, path, saved, pass)?;
        }
        Ok(())
    })();
    if closed(path) {
        guard(path, false)?;
    }
    let Err(e) = checked else {
        return mark_imported(&store(p, path));
    };
    let back = match has_entries(path) {
        Ok(false) => exchange(path, saved),
        Ok(true) => Err("files appeared in the folder meanwhile".into()),
        Err(e) => Err(e),
    };
    if back.is_ok() {
        let _ = fs::remove_file(store(p, path).join(SWAPPING));
    }
    Err(match back {
        Ok(()) => format!(
            "{e} {} isn't encrypted yet: its files are still there, unchanged.",
            path.display()
        ),
        Err(why) => format!(
            "{e} The files of {} are in {}: {why}.",
            path.display(),
            saved.display()
        ),
    })
}
/// Whether the encrypted copy of `path` surely has everything in `source`, by
/// sizes and exact dates.
fn same_dates(p: &AppPaths, path: &Path, source: &Path, pass: &str) -> bool {
    let root = store(p, path);
    let (view, tag) = (root.join("view"), id(path));
    let skip = excludes_for(p, path);
    let open = match mounted(&view, &tag) {
        Ok(true) => Ok(()),
        _ => crypt(p, &root.join("cipher"), Some(&view), &tag, pass),
    };
    let same = open.and_then(|_| sync_files(source, &view, &skip, SyncMode::VerifyDates));
    unmount_view(&view, &tag).is_ok() && same.is_ok()
}
/// Check the encrypted copy of `path` against its original, now at `source`.
/// If that was written to since it was copied, the copy is brought up to date
/// and checked again. The original is only read, so this can stop anywhere.
fn match_copy(p: &AppPaths, path: &Path, source: &Path, pass: &str) -> Result<()> {
    let root = store(p, path);
    let (cipher, view, tag) = (root.join("cipher"), root.join("view"), id(path));
    let skip = excludes_for(p, path);
    let open = || match mounted(&view, &tag)? {
        true => Ok(()),
        false => crypt(p, &cipher, Some(&view), &tag, pass),
    };
    let mut not_copied = None;
    for tries_left in (0..=3).rev() {
        open()?;
        let same = sync_excluding(source, &view, true, &skip);
        unmount_view(&view, &tag)?;
        let Err(e) = same else {
            return Ok(());
        };
        if tries_left == 0 {
            return Err(not_copied.unwrap_or(e));
        }
        removable_tree(source)?;
        open()?;
        let copied = sync_files(source, &view, &skip, SyncMode::Update)
            .and_then(|_| flush_filesystem(&view));
        unmount_view(&view, &tag)?;
        flush_filesystem(&cipher)?;
        not_copied = copied.err();
    }
    unreachable!()
}
/// Whether `path` is still the original itself: its import stopped before
/// the swap.
pub(super) fn original_in_place(p: &AppPaths, path: &Path) -> bool {
    let root = store(p, path);
    let is = |name: &str| {
        let recorded = fs::read_to_string(root.join(name)).unwrap_or_default();
        identity(path).is_ok_and(|now| same_inode(&now, &recorded))
    };
    !root.join(IMPORTED).exists() && is("source-id") && !is("mount-id")
}
/// Whether the files of `path` are back in it, and only the end of removing
/// its encryption is missing.
fn back_in_place(p: &AppPaths, path: &Path) -> bool {
    let restored = fs::read_to_string(store(p, path).join("restore-record"));
    restored.is_ok_and(|was| identity(path).is_ok_and(|now| same_inode(&now, &was)))
}
/// Why a folder of the vault has its files in plain sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plain {
    /// Encrypting it stopped before its files were swapped for the encrypted
    /// ones.
    NotYet,
    /// Its files are back, but removing its encryption stopped after that.
    Back,
}
/// The vault's folders that anyone who gets into the home can read now,
/// though they aren't open: never to be called locked.
pub fn in_plain_sight(p: &AppPaths) -> std::collections::BTreeMap<PathBuf, Plain> {
    if !p.vault_dir.is_dir() {
        return Default::default();
    }
    let why = |path: PathBuf| {
        let why = if original_in_place(p, &path) && has_entries(&path).unwrap_or(false) {
            Plain::NotYet
        } else if back_in_place(p, &path) {
            Plain::Back
        } else {
            return None;
        };
        Some((path, why))
    };
    usable(p).into_iter().filter_map(why).collect()
}
/// Whether `folder` has everything its backup `kept` has, each file the same
/// or written since.
pub(super) fn has_all_of(folder: &Path, kept: &Path) -> bool {
    has_entries(folder).unwrap_or(false)
        && sync_files(kept, folder, &[], SyncMode::VerifyKept).is_ok()
}
/// In a folder's store: it isn't deleted when the encryption is removed.
const KEEP: &str = "keep-encrypted";
/// Noted in a folder's store once its import is complete.
pub(in crate::vault) const IMPORTED: &str = "imported";
/// Noted there from just before the swap until `IMPORTED`: the original is
/// still to get its last look. Only this says so. Versions before 0.6.1
/// never wrote `IMPORTED`, and the original they left beside a folder is
/// older than what's in it: comparing the two would undo everything since.
pub(super) const SWAPPING: &str = "swapping";
pub(in crate::vault) fn mark_imported(root: &Path) -> Result<()> {
    let done = root.join(IMPORTED);
    if !done.try_exists().map_err(err)? {
        put(&done, b"1\n")?;
        sync_dir(root)?;
    }
    let _ = fs::remove_file(root.join(SWAPPING));
    Ok(())
}

/// An original left beside the folder by an earlier encryption, since
/// removed, would be in the way: it gets a name of its own. Returns what to
/// say about it.
fn move_older_original(path: &Path) -> Result<Option<String>> {
    let holder = backup(path);
    let saved = holder.join("original");
    if !saved.try_exists().map_err(err)? || !has_entries(&saved)? {
        return Ok(None);
    }
    let mut name = holder.clone().into_os_string();
    name.push(chrono::Local::now().format("-%Y%m%d-%H%M%S").to_string());
    let older = PathBuf::from(name);
    move_new(&holder, &older)?;
    Ok(Some(format!(
        "An older unencrypted copy of {} is at {}: delete it once you've checked it.",
        path.display(),
        older.join("original").display()
    )))
}

pub(in crate::vault) fn import(
    p: &AppPaths,
    path: &Path,
    pass: &str,
    plan: backup::Plan,
) -> Result<Vec<String>> {
    // The hidden folder may be deleted whole at the end: an original that a
    // stopped move left in it goes back first, also with its note gone.
    moves::put_back(path)?;
    let older = move_older_original(path)?;
    match (import_new(p, path, pass, plan), older) {
        (Ok(mut notes), Some(older)) => {
            notes.push(older);
            Ok(notes)
        }
        (Err(e), Some(older)) => Err(format!("{e} {older}")),
        (done, None) => done,
    }
}

fn import_new(p: &AppPaths, path: &Path, pass: &str, plan: backup::Plan) -> Result<Vec<String>> {
    let pending = pending_backup(p, path)?;
    // Its copy can't be reached, and isn't needed.
    let left = match &pending {
        None => moves::forget_unreachable(p, path)?,
        Some(_) => None,
    };
    let mut done = import_from(p, path, pass, plan, pending).map_err(|e| match &left {
        Some(left) => format!("{e} {left}"),
        None => e,
    })?;
    done.extend(left);
    Ok(done)
}

fn import_from(
    p: &AppPaths,
    path: &Path,
    pass: &str,
    plan: backup::Plan,
    pending: Option<PathBuf>,
) -> Result<Vec<String>> {
    let how = if pending.is_some() {
        backup::Plan::MoveFirst
    } else {
        plan
    };
    match how {
        backup::Plan::MoveFirst => {
            // Not enough room at home for both: the original moves to the
            // local disk first (checked), and is encrypted from there.
            if !crate::browsers::users_of(Path::new("/proc"), path).is_empty() {
                return Err(format!(
                    "Close the programs using {} first: its files are moved while it's encrypted.",
                    path.display()
                ));
            }
            let resumed = pending.is_some();
            let kept = match pending {
                Some(kept) => kept,
                None => keep_noted(p, path, backup::copy_to_local_disk(p, path, path)?)?,
            };
            sync_dir(&p.vault_dir)?;
            removable_tree(&kept)?;
            let aside = moves::set_aside(path)?;
            if let Some(aside) = &aside {
                // Nothing was deleted from it before: it has everything.
                let complete = !resumed || moves::untouched(p, path);
                // Nobody can open anything in it by now. Who already had can
                // still write, unseen by the comparison.
                let used = !crate::browsers::users_of(Path::new("/proc"), aside).is_empty();
                let same = if used {
                    Err("Close the programs using it first.".to_string())
                } else if !complete {
                    sync_files(aside, &kept, &[], SyncMode::VerifyRemaining)
                } else {
                    sync_files(aside, &kept, &[], SyncMode::Verify)
                };
                if let Err(e) = same {
                    moves::put_back(path).map_err(|why| {
                        format!(
                            "{e} The files of {} are in {}: {why}",
                            path.display(),
                            aside.display()
                        )
                    })?;
                    if !resumed {
                        // Nothing was deleted: the folder has everything.
                        forget_move(p, path)?;
                        backup::delete_unneeded(&kept);
                    }
                    if !resumed || used {
                        return Err(format!(
                            "{} isn't encrypted yet: its files are all still there. {e}",
                            path.display()
                        ));
                    }
                    if !complete && !has_all_of(path, &kept) {
                        return Err(format!(
                            "Recovery paused. Compare {} with its original backup at {} before retrying. {e}",
                            path.display(), kept.display()
                        ));
                    }
                    // Its files were put back by an earlier try, and used
                    // since: this starts over, and the backup stays.
                    forget_move(p, path)?;
                    let still = backup::reminder(path, &kept);
                    return match import(p, path, pass, plan) {
                        Ok(mut notes) => {
                            notes.push(still);
                            Ok(notes)
                        }
                        Err(e) => Err(format!("{e} {still}")),
                    };
                }
            }
            // From here on, the backup is the one that has everything.
            moves::no_longer_untouched(p, path)?;
            if let Some(aside) = aside {
                moves::delete_checked(path, &aside).map_err(|e| {
                    format!(
                        "{e} The files of {} are safe in {}.",
                        path.display(),
                        kept.display()
                    )
                })?;
            }
            for copy in leftover_copies(p, path, &kept) {
                unmount_view(&copy.join("view"), &id(path))?;
                nothing_mounted_in(&copy)?;
                remove_staged_tree(&copy).map_err(err)?;
            }
            if let Err(e) = enroll(p, path, pass, &kept, true) {
                // Closed since the original left it.
                if closed(path) {
                    guard(path, false)?;
                }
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
                    Ok(()) => {
                        // Proven back: the next try starts over, whatever
                        // changes in the folder by then.
                        let _ = forget_move(p, path);
                        format!(
                            "{e} Your files are back in {}. Their unencrypted backup is still at {}: delete it once you've checked them.",
                            path.display(),
                            kept.display()
                        )
                    }
                    Err(r) => format!(
                        "{e} Putting the files back failed too ({r}); they are safe in {}.",
                        kept.display()
                    ),
                });
            }
            backup::record(&store(p, path), &kept)?;
            let _ = forget_move(p, path);
            Ok(vec![backup::reminder(path, &kept)])
        }
        backup::Plan::BackupAfter => {
            in_use_error(path)?;
            enroll(p, path, pass, path, false)?;
            finish_import(p, path, pass)?;
            let holder = backup(path);
            let saved = holder.join("original");
            // Recorded before it gets its name: until then it isn't there,
            // and the original beside the folder counts.
            let kept = backup::copy_to_local_disk(p, &saved, path).and_then(|copied| {
                backup::record(&store(p, path), &copied.whole)?;
                copied.keep()
            });
            match kept {
                Ok(kept) => {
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
    Ok(folders(p)?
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

pub fn remove_encryption_skipping(
    p: &AppPaths,
    selected: &Path,
    pass: &str,
    skip_damaged: &[String],
) -> std::result::Result<String, RemoveError> {
    if !password_shape_ok(pass) {
        return Err("Enter your current directory password.".into());
    }
    let _lock = operation_lock(p)?;
    let removed = remove_encryption_locked_skipping(p, selected, pass, skip_damaged);
    if removed.is_err() {
        reguard_locked(p);
    }
    removed
}

pub fn remove_encryption(p: &AppPaths, selected: &Path, pass: &str) -> Result<String> {
    remove_encryption_skipping(p, selected, pass, &[]).map_err(|e| e.message)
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

pub(super) fn same_inode(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (a.split_once(':'), b.split_once(':')) {
        (Some((_, ino_a)), Some((_, ino_b))) => !ino_a.is_empty() && ino_a == ino_b,
        _ => false,
    }
}

/// Update `mount-id` for the current machine when `path` is confirmed to be an
/// empty, user-owned, non-symlink directory and either its inode matches (only
/// `st_dev` changed across cluster workstations/reboots) or the vault's import
/// is already complete (`IMPORTED`).
pub(super) fn refresh_mount_id_if_safe(
    root: &Path,
    path: &Path,
    mount_id: &mut String,
    current: &str,
) -> Result<()> {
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
    if current == mount_id.as_str() {
        return Ok(());
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
    let owned_dir =
        meta.is_dir() && !meta.file_type().is_symlink() && meta.uid() == unsafe { libc::geteuid() };
    let imported = root.join(IMPORTED).is_file();
    if owned_dir && (same_inode(current, mount_id) || imported) {
        let temporary = root.join(format!(".mount-id-{}", unique()));
        put(&temporary, current.as_bytes())?;
        fs::rename(&temporary, root.join("mount-id")).map_err(err)?;
        sync_dir(root)?;
        *mount_id = current.to_string();
        return Ok(());
    }
    Err(format!(
        "The original mount point must be empty and unchanged: {}",
        path.display()
    ))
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
/// - If `path` still has `mount_id`'s inode and `files` exists with the
///   recorded inode, verify and finish the swap.
/// - If `path` still has `mount_id`'s inode, is empty, and `files` is gone, the
///   swap never happened and the encrypted cipher is still intact: remove the
///   stale `restore-record` (and any empty `stage` dir) and start a fresh restore.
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
    if same_inode(current, &restored) {
        return Ok(ResumeAction::AlreadySwapped(current.to_string()));
    }
    if !same_inode(current, mount_id) {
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
    if !same_inode(&staged_id, &restored) {
        return Err("Restore directory identity changed. The encrypted data has been kept.".into());
    }
    Ok(ResumeAction::VerifyStaged(staged_id))
}

pub(in crate::vault) fn remove_encryption_locked_skipping(
    p: &AppPaths,
    selected: &Path,
    pass: &str,
    skip_damaged: &[String],
) -> std::result::Result<String, RemoveError> {
    if !password_shape_ok(pass) {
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
    // Validate caller-confirmed skip paths before touching anything.
    let mut confirmed_skip: Vec<String> = Vec::new();
    for rel in skip_damaged {
        if !is_safe_rel_path(rel) {
            return Err(format!("Invalid skipped file path: {rel}").into());
        }
        confirmed_skip.push(rel.clone());
    }
    confirmed_skip.sort();
    confirmed_skip.dedup();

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
        )
        .into());
    }
    if let Some(point) = super::mount::moved_to(p, &path)? {
        return Err(format!(
            "{} was moved while it was open: it's at {} now. Lock it first, then try again.",
            path.display(),
            point.display()
        )
        .into());
    }
    if !resuming {
        ensure_mount_point(p, &path)?;
    } else {
        check_resuming_path(&path)?;
    }
    let mut mount_id = read_mount_id(&root)?;
    if resuming {
        guard(&path, false)?;
    } else {
        finish_import(p, &path, pass)?;
    }

    // Require a real password check even if the normal view was already open.
    unmount(&path, &tag)?;
    ensure_view_dir(&view)?;
    unmount_view(&view, &tag)?;
    crypt(p, &root.join("cipher"), Some(&view), &tag, pass)?;
    // What's in a folder left out can still be got back from the encrypted
    // files, so they stay. Noted, as this can stop and be taken up again.
    let keep = root.join(KEEP);
    let is_folder = |rel: &String| fs::symlink_metadata(view.join(rel)).is_ok_and(|m| m.is_dir());
    if confirmed_skip.iter().any(is_folder) && !keep.try_exists().map_err(err)? {
        put(&keep, b"1\n")?;
    }
    let stage = parent.join(format!(".screenguard-restore-{tag}"));
    let files = stage.join("files");
    let mut skip = remove_excludes_for(p, &path);
    for rel in &confirmed_skip {
        skip.push(escape_rsync_literal(rel));
    }
    let map_sync = |res: std::result::Result<(), SyncErr>,
                    view: &Path,
                    path: &Path,
                    skip: &[String],
                    confirmed_skip: &[String]|
     -> std::result::Result<(), RemoveError> {
        match res {
            Ok(()) => Ok(()),
            Err(SyncErr::Other(msg)) => Err(RemoveError::plain(msg)),
            Err(SyncErr::IoIntegrity(stderr)) => {
                let mut damaged = parse_rsync_eio_paths(&stderr, view);
                if damaged.is_empty() {
                    damaged = scan_eio_paths(view, skip);
                }
                if damaged.is_empty() {
                    return Err(RemoveError::plain(format!(
                        "An encrypted file in {} failed its integrity check (Input/output error).\n{stderr}",
                        path.display()
                    )));
                }
                for prev in confirmed_skip {
                    if !damaged.contains(prev) {
                        damaged.push(prev.clone());
                    }
                }
                damaged.sort();
                damaged.dedup();
                let folders: Vec<String> = damaged
                    .iter()
                    .filter(|rel| fs::symlink_metadata(view.join(rel)).is_ok_and(|m| m.is_dir()))
                    .cloned()
                    .collect();
                let message = format_damaged_error(path, &damaged, &folders);
                Err(RemoveError {
                    message,
                    damaged: Some(DamagedFiles {
                        folder: path.to_path_buf(),
                        files: damaged,
                        folders,
                    }),
                })
            }
        }
    };
    let prepared: std::result::Result<String, RemoveError> = (|| {
        let current =
            identity(&path).map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
        if resuming {
            match plan_resume(&root, &path, &stage, &files, &record, &mount_id, &current)? {
                ResumeAction::AlreadySwapped(restored) => return Ok(restored),
                ResumeAction::VerifyStaged(restored) => {
                    if current != mount_id && same_inode(&current, &mount_id) {
                        mount_id = current.clone();
                    }
                    map_sync(
                        sync_files_checked(&view, &files, &skip, SyncMode::Verify),
                        &view,
                        &path,
                        &skip,
                        &confirmed_skip,
                    )?;
                    return Ok(restored);
                }
                ResumeAction::StartFresh => {}
            }
        }
        refresh_mount_id_if_safe(&root, &path, &mut mount_id, &current)?;
        space::check_copy_ignoring_eio(std::iter::once(view.as_path()), parent)?;
        mkdir(&stage).map_err(|e| format!("Cannot create private restore folder {}: {e}. If it is left over from an interrupted copy, move it somewhere private and retry", stage.display()))?;
        let copy: std::result::Result<String, RemoveError> = (|| {
            mkdir(&files)?;
            map_sync(
                sync_files_checked(&view, &files, &skip, SyncMode::CopyPlain),
                &view,
                &path,
                &skip,
                &confirmed_skip,
            )?;
            map_sync(
                sync_files_checked(&view, &files, &skip, SyncMode::Verify),
                &view,
                &path,
                &skip,
                &confirmed_skip,
            )?;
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
            nothing_mounted_in(&stage)?;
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
            // Only ever deleted when it's empty, just below.
            if !same_inode(&files_id, &mount_id) {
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
    // Left by an import stopped at its very end: the files are back, so it
    // would only say they're missing.
    if move_journal(p, &path).try_exists().map_err(err)? {
        forget_move(p, &path)?;
    }
    nothing_mounted_in(&root)?;
    let kept = keep.try_exists().map_err(err)?;
    let start = if kept { ".kept" } else { ".removed" };
    let retired = p.vault_dir.join(format!("{start}-{tag}-{}", unique()));
    move_new(&root, &retired)?;
    let mut message = format!(
        "Encryption removed. Your current files are in {}.",
        path.display()
    );
    if !confirmed_skip.is_empty() {
        let n = confirmed_skip.len();
        let preview: Vec<&str> = confirmed_skip.iter().take(3).map(String::as_str).collect();
        let extra = if n > 3 {
            format!(" (+{} more)", n - 3)
        } else {
            String::new()
        };
        message.push_str(&format!(
            " Skipped {n} damaged unreadable {}{}: {}{extra}.",
            if kept { "item" } else { "file" },
            if n == 1 { "" } else { "s" },
            preview.join(", ")
        ));
    }
    if kept {
        sync_dir(&p.vault_dir)?;
        message.push_str(&format!(
            " A whole folder was left out, so its encrypted files are kept in {}, with the password they have now. Delete that when you don't need it.",
            retired.display()
        ));
    } else if let Err(error) =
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
