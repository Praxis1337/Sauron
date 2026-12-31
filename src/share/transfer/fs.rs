//! Safe filesystem helpers for Cluster Share: symlink-free directory walking,
//! path validation, `.beaucold-part-*` staging & locking, `gocryptfs` mount
//! checks, and atomic `RENAME_NOREPLACE` finalization.

use super::{
    protocol::{StagedFile, MAX_EMPTY_FOLDERS, MAX_FOLDERS},
    CHUNK_SIZE, MAX_FILES_PER_TRANSFER, MAX_PATH_BYTES, MAX_PATH_DEPTH, STAGING_LOCK_FILE,
    STALE_PART_AGE,
};
use crate::share::crypto::is_unsafe_display_char;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::{AsRawFd, FromRawFd},
    },
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

/// Linux `openat2(2)` request structure. Kept local so the project does not need
/// another crate just for this syscall.
#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_NO_SYMLINKS: u64 = 0x04;
const RESOLVE_BENEATH: u64 = 0x08;

/// Open a path relative to a pinned directory, refusing symlinks, magic links,
/// absolute paths, and any resolution that escapes the selected directory.
///
/// This intentionally fails closed on kernels without `openat2` support.
fn open_beneath(root: &File, relative: &Path, directory: bool) -> std::io::Result<File> {
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "unsafe relative source path",
        ));
    }

    let path = CString::new(relative.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in source path"))?;
    let flags = if directory {
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW
    } else {
        // O_NONBLOCK prevents a raced replacement with a FIFO from blocking
        // the worker before fstat can reject the non-regular file.
        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK
    };
    let how = OpenHow {
        flags: flags as u64,
        mode: 0,
        resolve: RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
    };

    // SAFETY: `root` is a live directory fd; `path` is NUL-terminated; `how`
    // matches the kernel's open_how layout and remains valid for the syscall.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            path.as_ptr(),
            &how as *const OpenHow,
            std::mem::size_of::<OpenHow>(),
        )
    };
    if fd < 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ENOSYS) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "safe file transfer requires Linux openat2 support (kernel 5.6+)",
            ));
        }
        return Err(error);
    }

    // SAFETY: successful openat2 returned a new owned file descriptor.
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}

/// Reopen a staged source using its pinned directory and verify it is still
/// the same regular file observed during collection.
pub(super) fn open_staged_file(staged: &StagedFile) -> std::io::Result<File> {
    let file = open_beneath(&staged.source_root, &staged.source_rel_path, false)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.dev() != staged.source_dev
        || meta.ino() != staged.source_ino
        || meta.len() != staged.size
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "selected file changed after collection",
        ));
    }
    Ok(file)
}

/// What was chosen to send, ready to be read.
#[derive(Debug)]
pub struct Collected {
    pub display_name: String,
    pub is_dir: bool,
    pub files: Vec<StagedFile>,
    pub total_bytes: u64,
    /// Chosen but not sent: what can't be read in a folder, links, and names
    /// that aren't text or that the other post would refuse.
    pub left_out: Vec<String>,
    /// Folders inside a chosen one with nothing in them.
    pub empty_folders: Vec<String>,
}

/// Walk one or more user-selected files/folders into a flat, validated list of
/// regular files. Every traversal and later read is anchored to a pinned dirfd.
pub fn collect_entries(paths: &[PathBuf]) -> Result<Collected, String> {
    if paths.is_empty() {
        return Err("Choose at least one file or folder first.".into());
    }
    let mut files = Vec::new();
    let mut left_out = Vec::new();
    let mut empty_folders = Vec::new();
    let mut total_bytes = 0u64;
    let mut used_roots = HashSet::new();
    // Files chosen in one folder share it, open once.
    let mut parents: HashMap<PathBuf, Arc<File>> = HashMap::new();
    let mut single_is_dir = false;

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
        let unique_root = dedup_name(base_name, meta.is_dir(), &mut used_roots);
        if paths.len() == 1 {
            single_is_dir = meta.is_dir();
        }

        if meta.is_file() {
            if validate_rel_path(&unique_root).is_err() {
                let shown = shown_name("", &unique_root);
                if paths.len() == 1 {
                    return Err(format!(
                        "{shown} can't be sent with this name. Rename it, then try again."
                    ));
                }
                left_out.push(shown);
                continue;
            }
            let parent = root
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            // Resolve the selected file's parent once and keep that directory
            // object pinned, even if its pathname is later renamed or replaced.
            let source_root = match parents.get(parent) {
                Some(open) => Arc::clone(open),
                None => {
                    let open = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
                        .open(parent)
                        .map_err(|e| {
                            format!("Could not open parent folder {}: {e}", parent.display())
                        })?;
                    let open = Arc::new(open);
                    parents.insert(parent.to_owned(), Arc::clone(&open));
                    open
                }
            };
            let source_rel_path = PathBuf::from(root.file_name().expect("validated filename"));
            let source_file = open_beneath(&source_root, &source_rel_path, false)
                .map_err(|e| format!("Could not safely open {}: {e}", root.display()))?;
            let source_meta = source_file
                .metadata()
                .map_err(|e| format!("Could not inspect {}: {e}", root.display()))?;
            if !source_meta.is_file()
                || source_meta.dev() != meta.dev()
                || source_meta.ino() != meta.ino()
            {
                return Err(format!(
                    "Selection changed while preparing {}.",
                    root.display()
                ));
            }
            let size = source_meta.len();
            let executable = (source_meta.permissions().mode() & 0o111) != 0;
            total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| "Selection is too large.".to_string())?;
            files.push(StagedFile {
                abs_path: root.clone(),
                source_root,
                source_rel_path,
                source_dev: source_meta.dev(),
                source_ino: source_meta.ino(),
                rel_path: unique_root,
                size,
                executable,
            });
        } else if meta.is_dir() {
            // O_NOFOLLOW rejects a selected root that became a symlink between
            // symlink_metadata and open; dev+ino confirms the same directory.
            let source_root = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(root)
                .map_err(|e| format!("Could not safely open folder {}: {e}", root.display()))?;
            let source_meta = source_root
                .metadata()
                .map_err(|e| format!("Could not inspect folder {}: {e}", root.display()))?;
            if !source_meta.is_dir()
                || source_meta.dev() != meta.dev()
                || source_meta.ino() != meta.ino()
            {
                return Err(format!(
                    "Folder changed while preparing {}.",
                    root.display()
                ));
            }
            let source_root = Arc::new(source_root);
            let walk_root = WalkRoot {
                display: root,
                fd: &source_root,
            };
            let before = files.len() + left_out.len() + empty_folders.len();
            walk_dir(
                walk_root,
                source_root.as_ref(),
                Path::new(""),
                &unique_root,
                0,
                &mut files,
                &mut left_out,
                &mut empty_folders,
                &mut total_bytes,
            )?;
            // A chosen folder with nothing in it can't be sent.
            if paths.len() > 1 && files.len() + left_out.len() + empty_folders.len() == before {
                left_out.push(shown_name("", &unique_root));
            }
        } else {
            return Err(format!("Unsupported file type: {}", root.display()));
        }
        if files.len() as u64 > MAX_FILES_PER_TRANSFER {
            return Err(format!(
                "Too many files (limit is {MAX_FILES_PER_TRANSFER})."
            ));
        }
    }

    let mut folders = HashSet::new();
    for file in &files {
        for over in Path::new(&file.rel_path).ancestors().skip(1) {
            if !folders.insert(over) {
                break;
            }
        }
    }
    if folders.len() > MAX_FOLDERS {
        return Err(format!("Too many folders (limit is {MAX_FOLDERS})."));
    }

    // Of too many empty folders, the rest is left out.
    let mut levels = std::collections::HashSet::new();
    let fitting = empty_folders.iter().take_while(|folder| {
        let over = Path::new(folder).ancestors();
        levels.extend(over.map(Path::to_path_buf));
        levels.len() <= MAX_EMPTY_FOLDERS
    });
    let fitting = fitting.count();
    left_out.extend(empty_folders.split_off(fitting));

    if files.is_empty() {
        return Err(match crate::share::left_out_text(&left_out) {
            Some(left_out) => format!("Nothing in this folder can be sent. {left_out}"),
            None => "The selected folder has no regular files to send.".into(),
        });
    }

    let (display_name, is_dir) = if paths.len() == 1 {
        let name = paths[0]
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("transfer");
        if single_is_dir {
            (format!("{name}/"), true)
        } else {
            (name.to_owned(), false)
        }
    } else {
        (format!("{} items", paths.len()), true)
    };

    Ok(Collected {
        display_name,
        is_dir,
        files,
        total_bytes,
        left_out,
        empty_folders,
    })
}

/// `name` for the `n`th of its kind: "photo (2).jpg". A folder's name has no
/// extension.
fn numbered(name: &str, n: u32, is_dir: bool) -> String {
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    match p.extension().and_then(|s| s.to_str()) {
        Some(ext) if !is_dir && !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

fn dedup_name(base: &str, is_dir: bool, seen: &mut HashSet<String>) -> String {
    if seen.insert(base.to_owned()) {
        return base.to_owned();
    }
    for n in 2..10_000 {
        let candidate = numbered(base, n, is_dir);
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    base.to_owned()
}

#[derive(Clone, Copy)]
struct WalkRoot<'a> {
    display: &'a Path,
    fd: &'a Arc<File>,
}

/// Enumerate a pinned directory and resolve each child relative to the pinned
/// selection root. The `/proc/self/fd` path refers to `dir_fd`, not its old name.
#[allow(clippy::too_many_arguments)]
fn walk_dir(
    root: WalkRoot<'_>,
    dir_fd: &File,
    source_prefix: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<StagedFile>,
    left_out: &mut Vec<String>,
    empty_folders: &mut Vec<String>,
    total_bytes: &mut u64,
) -> Result<(), String> {
    if depth >= MAX_PATH_DEPTH {
        return Err("Folder nesting is too deep to send.".into());
    }
    let proc_dir = PathBuf::from(format!("/proc/self/fd/{}", dir_fd.as_raw_fd()));
    let unreadable = |e: std::io::Error| {
        format!(
            "Could not read folder {}: {e}",
            root.display.join(source_prefix).display()
        )
    };
    let mut entries = fs::read_dir(&proc_dir)
        .map_err(unreadable)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(unreadable)?;
    entries.sort();

    for entry_name in entries {
        let Some(name) = entry_name.to_str().map(str::to_owned) else {
            left_out.push(shown_name(prefix, &entry_name.to_string_lossy()));
            continue;
        };
        let rel = format!("{prefix}/{name}");
        let source_rel_path = source_prefix.join(&entry_name);
        let abs_path = root.display.join(&source_rel_path);

        // Try a real directory first. openat2 refuses any symlink component,
        // including a parent swapped after the directory was enumerated.
        match open_beneath(root.fd, &source_rel_path, true) {
            Ok(child_dir) => {
                let before = out.len() + left_out.len() + empty_folders.len();
                walk_dir(
                    root,
                    &child_dir,
                    &source_rel_path,
                    &rel,
                    depth + 1,
                    out,
                    left_out,
                    empty_folders,
                    total_bytes,
                )?;
                if out.len() + left_out.len() + empty_folders.len() == before {
                    if validate_rel_path(&rel).is_ok() {
                        empty_folders.push(rel);
                    } else {
                        left_out.push(shown_name(prefix, &name));
                    }
                }
                if (out.len() + empty_folders.len()) as u64 > MAX_FILES_PER_TRANSFER {
                    return Err(format!(
                        "Too many files (limit is {MAX_FILES_PER_TRANSFER})."
                    ));
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => return Err(e.to_string()),
            Err(_) => {}
        }

        let file = match open_beneath(root.fd, &source_rel_path, false) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => return Err(e.to_string()),
            Err(_) => {
                left_out.push(shown_name(prefix, &name));
                continue;
            }
        };
        let meta = file
            .metadata()
            .map_err(|e| format!("Could not inspect {}: {e}", abs_path.display()))?;
        if !meta.is_file() {
            left_out.push(shown_name(prefix, &name));
            continue;
        }
        // The other post would refuse this name, and the whole folder with it.
        if validate_rel_path(&rel).is_err() {
            left_out.push(shown_name(prefix, &name));
            continue;
        }
        let size = meta.len();
        let executable = (meta.permissions().mode() & 0o111) != 0;
        *total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| "Selection is too large.".to_string())?;
        out.push(StagedFile {
            abs_path,
            source_root: Arc::clone(root.fd),
            source_rel_path,
            source_dev: meta.dev(),
            source_ino: meta.ino(),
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
    Ok(())
}

/// A path to show: nothing in a file's name can disguise it.
fn shown_name(prefix: &str, name: &str) -> String {
    let path = if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    };
    path.replace(is_unsafe_display_char, "\u{fffd}")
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

/// Bytes an interrupted try of the offer `resume_id` left in `save_dir`.
pub fn received_before(save_dir: &Path, resume_id: &[u8; 16]) -> u64 {
    fn in_folder(dir: &Path, depth: usize) -> u64 {
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        entries
            .filter_map(|e| Some(e.ok()?.path()))
            .map(|path| match fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() && depth < MAX_PATH_DEPTH => in_folder(&path, depth + 1),
                Ok(m) if m.is_file() => m.len(),
                _ => 0,
            })
            .sum()
    }
    let hex = super::protocol::hex_resume_id(resume_id);
    in_folder(&save_dir.join(format!(".sauron-part-{hex}")), 0)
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
/// Delete what's at `at` in the staging folder and in no list of what this
/// transfer brought: only that was offered, and checked.
pub(super) fn drop_the_rest(
    staging: &Path,
    at: &Path,
    files: &HashSet<String>,
    dirs: &HashSet<String>,
) -> std::io::Result<()> {
    let full = staging.join(at);
    let is_dir = fs::symlink_metadata(&full)?.is_dir();
    let known = |list: &HashSet<String>| at.to_str().is_some_and(|name| list.contains(name));
    if !is_dir {
        return match known(files) {
            true => Ok(()),
            false => fs::remove_file(&full),
        };
    }
    if !known(dirs) {
        return fs::remove_dir_all(&full);
    }
    for entry in fs::read_dir(&full)? {
        drop_the_rest(staging, &at.join(entry?.file_name()), files, dirs)?;
    }
    Ok(())
}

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
    let is_dir = fs::symlink_metadata(src).is_ok_and(|m| m.is_dir());
    for n in 1..10_000u32 {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            numbered(name, n, is_dir)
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
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        // Drives that can't do that in one step: NTFS sticks, NFS.
        Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => place(from, to),
        _ => Err(error),
    }
}

/// [`rename_noreplace`] in steps, none of which replaces what's there.
pub(crate) fn place(from: &Path, to: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        fs::create_dir(to)?;
        // Over the empty folder just made.
        return fs::rename(from, to).inspect_err(|_| {
            let _ = fs::remove_dir(to);
        });
    }
    match fs::hard_link(from, to) {
        Ok(()) => {
            let _ = fs::remove_file(from);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        // No hard links there: over the empty file just made.
        Err(_) => {
            OpenOptions::new().write(true).create_new(true).open(to)?;
            fs::rename(from, to).inspect_err(|_| {
                let _ = fs::remove_file(to);
            })
        }
    }
}
