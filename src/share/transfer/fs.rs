//! Safe filesystem helpers for Cluster Share: symlink-free directory walking,
//! path validation, `.beaucold-part-*` staging & locking, `gocryptfs` mount
//! checks, and atomic `RENAME_NOREPLACE` finalization.

use super::{
    protocol::StagedFile, CHUNK_SIZE, MAX_FILES_PER_TRANSFER, MAX_PATH_BYTES, MAX_PATH_DEPTH,
    STAGING_LOCK_FILE, STALE_PART_AGE,
};
use crate::share::crypto::is_unsafe_display_char;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    ffi::CString,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

/// Walk one or more user-selected files/folders into a flat, validated list of
/// regular files (never following symlinks).
pub fn collect_entries(paths: &[PathBuf]) -> Result<(String, bool, Vec<StagedFile>, u64), String> {
    if paths.is_empty() {
        return Err("Choose at least one file or folder first.".into());
    }
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    let mut used_roots = HashSet::new();

    for root in paths {
        let meta = fs::symlink_metadata(root)
            .map_err(|e| format!("Could not read {}: {e}", root.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("Symlinks can't be sent ({}).", root.display()));
        }
        let base_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("Invalid filename: {}", root.display()))?;
        let unique_root = dedup_name(base_name, &mut used_roots);

        if meta.is_file() {
            let size = meta.len();
            let executable = (meta.permissions().mode() & 0o111) != 0;
            validate_rel_path(&unique_root)?;
            total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| "Selection is too large.".to_string())?;
            files.push(StagedFile {
                abs_path: root.clone(),
                rel_path: unique_root,
                size,
                executable,
            });
        } else if meta.is_dir() {
            walk_dir(root, &unique_root, 0, &mut files, &mut total_bytes)?;
        } else {
            return Err(format!("Unsupported file type: {}", root.display()));
        }
        if files.len() as u64 > MAX_FILES_PER_TRANSFER {
            return Err(format!(
                "Too many files (limit is {MAX_FILES_PER_TRANSFER})."
            ));
        }
    }

    if files.is_empty() {
        return Err("The selected folder has no regular files to send.".into());
    }

    let (display_name, is_dir) = if paths.len() == 1 {
        let meta = fs::symlink_metadata(&paths[0]).ok();
        let name = paths[0]
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("transfer");
        if meta.is_some_and(|m| m.is_dir()) {
            (format!("{name}/"), true)
        } else {
            (name.to_owned(), false)
        }
    } else {
        (format!("{} items", paths.len()), true)
    };

    Ok((display_name, is_dir, files, total_bytes))
}

fn dedup_name(base: &str, seen: &mut HashSet<String>) -> String {
    if seen.insert(base.to_owned()) {
        return base.to_owned();
    }
    for n in 2..10_000 {
        let candidate = format!("{base} ({n})");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    base.to_owned()
}

fn walk_dir(
    dir: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<StagedFile>,
    total_bytes: &mut u64,
) -> Result<(), String> {
    if depth >= MAX_PATH_DEPTH {
        return Err("Folder nesting is too deep to send.".into());
    }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("Could not read folder {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // Skip symlinks rather than leaking targets outside the folder.
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let rel = format!("{prefix}/{name}");
        if meta.is_dir() {
            walk_dir(&path, &rel, depth + 1, out, total_bytes)?;
        } else if meta.is_file() {
            validate_rel_path(&rel)?;
            let size = meta.len();
            let executable = (meta.permissions().mode() & 0o111) != 0;
            *total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| "Selection is too large.".to_string())?;
            out.push(StagedFile {
                abs_path: path,
                rel_path: rel,
                size,
                executable,
            });
            if out.len() as u64 > MAX_FILES_PER_TRANSFER {
                return Err(format!(
                    "Too many files (limit is {MAX_FILES_PER_TRANSFER})."
                ));
            }
        }
    }
    Ok(())
}

/// Strictly validate a wire relative path so a sender can never escape the
/// destination folder (`..`, leading `/`, backslashes, NUL/control/bidi chars,
/// or reserved `.beaucold-part-*` names).
pub fn validate_rel_path(rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty()
        || rel.len() > MAX_PATH_BYTES
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.chars().any(is_unsafe_display_char)
    {
        return Err("Rejected unsafe path from peer.".into());
    }
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .ok_or_else(|| "Rejected non-UTF-8 path from peer.".to_string())?;
                if s.is_empty()
                    || s == "."
                    || s == ".."
                    || s == STAGING_LOCK_FILE
                    || s.starts_with(".sauron-part-")
                    || s.starts_with(".beaucold-part-")
                    || s.len() > 255
                {
                    return Err("Rejected unsafe path component from peer.".into());
                }
                depth += 1;
                if depth > MAX_PATH_DEPTH {
                    return Err("Rejected overly nested path from peer.".into());
                }
                out.push(s);
            }
            _ => return Err("Rejected unsafe path from peer.".into()),
        }
    }
    if out.as_os_str().is_empty() {
        return Err("Rejected empty path from peer.".into());
    }
    Ok(out)
}

/// Available bytes on the filesystem containing `dir` (walking up until an
/// existing ancestor is found).
pub fn free_space_bytes(dir: &Path) -> Option<u64> {
    let mut cur = dir;
    while !cur.exists() {
        cur = cur.parent()?;
    }
    let cpath = CString::new(cur.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: valid NUL-terminated path and zeroed statvfs struct.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(cpath.as_ptr(), &mut st) == 0 {
            Some(st.f_bavail.saturating_mul(st.f_frsize))
        } else {
            None
        }
    }
}

/// Pick the best default folder for received transfers on 42/1337 posts:
/// `/goinfre/$USER/Sauron-Share` if `/goinfre/$USER` exists (typically 30+ GB free),
/// otherwise `~/Downloads`.
pub fn default_save_dir(home: &Path) -> PathBuf {
    // The account's real name, not `$USER`, and only a folder that is really
    // ours: a `/goinfre/<name>` someone else made must not receive our files.
    let user = crate::logins::own_user();
    if !user.is_empty() && !user.contains('/') && !user.contains("..") {
        let goinfre_user = PathBuf::from("/goinfre").join(&user);
        let ours = fs::symlink_metadata(&goinfre_user).is_ok_and(|m| {
            m.is_dir() && m.uid() == unsafe { libc::getuid() } && m.mode() & 0o022 == 0
        });
        if ours {
            return goinfre_user.join("Sauron-Share");
        }
    }
    home.join("Downloads")
}

/// Default Vault-encrypted folder inside `$HOME` for saving received Share files
/// under `gocryptfs` when the user enables Vault encryption for Share.
/// Keeps an existing pre-rename `~/BeauCold-Share` folder if present.
pub fn vault_share_dir(home: &Path) -> PathBuf {
    let legacy = home.join("BeauCold-Share");
    if legacy.exists() {
        legacy
    } else {
        home.join("Sauron-Share")
    }
}

/// Scan a `.beaucold-part-<resume_id>` staging directory for existing partial or
/// complete regular files, returning `(rel_path, size, sha256)` entries and the
/// total bytes already on disk.
pub(super) fn scan_staging_for_resume(staging: &Path) -> (Vec<(String, u64, [u8; 32])>, u64) {
    let mut entries = Vec::new();
    let mut total = 0u64;
    let mut buf = vec![0u8; CHUNK_SIZE];
    scan_staging_walk(staging, staging, 0, &mut buf, &mut entries, &mut total);
    (entries, total)
}

fn scan_staging_walk(
    root: &Path,
    dir: &Path,
    depth: usize,
    buf: &mut [u8],
    out: &mut Vec<(String, u64, [u8; 32])>,
    total: &mut u64,
) {
    if depth >= MAX_PATH_DEPTH || out.len() >= 1024 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.filter_map(Result::ok) {
        if entry.file_name() == STAGING_LOCK_FILE {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || meta.uid() != unsafe { libc::geteuid() } {
            continue;
        }
        if meta.is_dir() {
            scan_staging_walk(root, &path, depth + 1, buf, out, total);
        } else if meta.is_file() {
            let len = meta.len();
            if len == 0 {
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Some(rel_str) = rel.to_str() else {
                continue;
            };
            let Ok(mut f) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            else {
                continue;
            };
            let mut h = Sha256::new();
            let mut hashed = 0u64;
            let mut ok = true;
            loop {
                match f.read(buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        h.update(&buf[..n]);
                        hashed += n as u64;
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && hashed > 0 {
                let sha: [u8; 32] = h.finalize().into();
                *total = total.saturating_add(hashed);
                out.push((rel_str.to_owned(), hashed, sha));
            }
        }
    }
}

/// Ensure `dir` exists as a real directory owned by the current user (never a
/// symlink), creating missing components with mode `0o700`.
pub(super) fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("Could not inspect {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "Refusing symlink or non-directory at {}.",
            dir.display()
        ));
    }
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{} is not owned by your account.", dir.display()));
    }
    Ok(())
}

/// Create and verify every intermediate parent directory under `staging` with
/// mode `0o700`, refusing symlinks or foreign-owned directories at every hop.
pub(super) fn ensure_safe_subdirs(staging: &Path, rel_path: &Path) -> Result<(), String> {
    let comps: Vec<_> = rel_path.components().collect();
    let mut cur = staging.to_path_buf();
    for comp in comps.iter().take(comps.len().saturating_sub(1)) {
        cur.push(comp.as_os_str());
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("Unsafe symlink inside staging directory.".into());
                }
                if meta.uid() != unsafe { libc::geteuid() } {
                    return Err("Staging subdirectory has unexpected owner.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&cur)
                    .map_err(|e| format!("Write failed: {e}"))?;
            }
            Err(e) => return Err(format!("Write failed: {e}")),
        }
    }
    Ok(())
}

/// Acquire exclusive `flock` ownership of a `.beaucold-part-*` staging folder.
/// If `preferred` is already locked by another concurrent transfer, falls back
/// to a fresh per-connection `fallback` folder so two transfers never collide.
pub(super) fn acquire_staging_dir(
    save_dir: &Path,
    preferred: &str,
    fallback: &str,
) -> Result<(PathBuf, fs::File, bool), String> {
    let try_one = |name: &str| -> Result<Option<(PathBuf, fs::File, bool)>, String> {
        let dir = save_dir.join(name);
        let existed = match fs::symlink_metadata(&dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("Refusing unsafe staging entry.".into());
                }
                if meta.uid() != unsafe { libc::geteuid() } {
                    return Err("Refusing staging directory owned by another user.".into());
                }
                let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&dir)
                    .map_err(|e| format!("Could not prepare staging folder: {e}"))?;
                false
            }
            Err(e) => return Err(format!("Could not inspect staging folder: {e}")),
        };
        let lock_path = dir.join(STAGING_LOCK_FILE);
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| format!("Could not lock staging folder: {e}"))?;
        let locked =
            unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 };
        if locked {
            Ok(Some((dir, lock_file, existed)))
        } else {
            Ok(None)
        }
    };

    if let Some(res) = try_one(preferred)? {
        return Ok(res);
    }
    if preferred != fallback {
        if let Some((dir, lock, _)) = try_one(fallback)? {
            return Ok((dir, lock, false));
        }
    }
    Err("Staging directory is busy — wait for the other transfer to finish.".into())
}

/// Check `/proc/self/mountinfo` to confirm `dir` (or its deepest existing
/// ancestor inside the Vault folder) resides on an active `fuse.gocryptfs`
/// filesystem owned by the current user.
pub fn verify_on_gocryptfs_mount(dir: &Path) -> Result<(), String> {
    let mut cur = dir;
    while !cur.exists() {
        cur = cur
            .parent()
            .ok_or_else(|| "Invalid Vault save path.".to_string())?;
    }
    let meta = fs::symlink_metadata(cur)
        .map_err(|e| format!("Could not check Vault folder {}: {e}", cur.display()))?;
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err("Vault Share folder is not owned by your account.".into());
    }
    let canonical = cur
        .canonicalize()
        .map_err(|e| format!("Could not resolve Vault Share folder: {e}"))?;
    let table = fs::read_to_string("/proc/self/mountinfo")
        .map_err(|e| format!("Could not verify Vault mount: {e}"))?;
    if !is_on_gocryptfs_mount_in(&table, &canonical) {
        return Err(
            "Vault folder is locked (not mounted with gocryptfs) — refusing to save unencrypted files."
                .into(),
        );
    }
    Ok(())
}

/// Pure parser helper over `/proc/self/mountinfo` checking whether the deepest
/// mount covering `canonical_target` has filesystem type `fuse.gocryptfs`.
pub fn is_on_gocryptfs_mount_in(mountinfo: &str, canonical_target: &Path) -> bool {
    let mut best_len = 0usize;
    let mut best_is_gocryptfs = false;
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let Some(raw_mp) = left.split_ascii_whitespace().nth(4) else {
            continue;
        };
        let mp_unescaped = raw_mp
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        let mp_path = Path::new(&mp_unescaped);
        if canonical_target.starts_with(mp_path) {
            let depth = mp_path.as_os_str().len();
            if depth >= best_len {
                best_len = depth;
                let fstype = right.split_ascii_whitespace().next().unwrap_or("");
                best_is_gocryptfs = fstype == "fuse.gocryptfs";
            }
        }
    }
    best_is_gocryptfs
}

/// Remove orphaned `.beaucold-part-*` staging directories older than 24 hours,
/// never following symlinks and skipping any folder locked by an active transfer.
pub(super) fn prune_stale_staging(save_dir: &Path) {
    let Ok(rd) = fs::read_dir(save_dir) else {
        return;
    };
    let now = SystemTime::now();
    let uid = unsafe { libc::geteuid() };
    for entry in rd.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.starts_with(".sauron-part-") && !s.starts_with(".beaucold-part-") {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if !now
            .duration_since(modified)
            .is_ok_and(|age| age > STALE_PART_AGE)
        {
            continue;
        }
        // Skip if an active transfer holds `.lock`.
        let lock_path = path.join(STAGING_LOCK_FILE);
        if let Ok(lf) = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&lock_path)
        {
            let free = unsafe { libc::flock(lf.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 };
            if !free {
                continue;
            }
        }
        let _ = fs::remove_dir_all(&path);
    }
}

/// Atomically move verified top-level items from `.beaucold-part-*` into
/// `save_dir` using `RENAME_NOREPLACE` so existing files or symlinks are never
/// overwritten even under concurrent filesystem activity.
pub(super) fn move_staging_to_final(
    staging: &Path,
    save_dir: &Path,
    top_entries: &[String],
) -> Result<PathBuf, String> {
    let mut last_dest = save_dir.to_path_buf();
    for top in top_entries {
        let src = staging.join(top);
        let Ok(src_meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if src_meta.file_type().is_symlink() {
            return Err("Refusing unexpected symlink in staging folder.".into());
        }
        let dest = move_noreplace_unique(&src, save_dir, top)?;
        last_dest = dest;
    }
    Ok(if top_entries.len() == 1 {
        last_dest
    } else {
        save_dir.to_path_buf()
    })
}

fn move_noreplace_unique(src: &Path, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = p.extension().and_then(|s| s.to_str());

    for n in 1..10_000u32 {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            match ext {
                Some(ext) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
                _ => format!("{name} ({n})"),
            }
        };
        let dest = dir.join(candidate);
        match rename_noreplace(src, &dest) {
            Ok(()) => return Ok(dest),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "Could not move received item into {}: {e}",
                    dir.display()
                ))
            }
        }
    }
    Err(format!(
        "Too many identically named items in {}.",
        dir.display()
    ))
}

fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    let a = CString::new(from.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    let b = CString::new(to.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
