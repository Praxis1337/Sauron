use crate::{audit::AuditLogger, config::AppPaths};
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Seek, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
        net::UnixStream,
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

mod installer;
mod logout;
pub use installer::{
    check_gocryptfs, executable as gocryptfs_path, install_gocryptfs, GocryptfsStatus,
    GocryptfsVersion, MIN_VERSION as MIN_GOCRYPTFS_VERSION,
};
pub use logout::flush_on_logout;
mod backup;
pub mod face;
mod old_log;
pub use old_log::remove_old_log;
mod overlay;
pub mod phone;
mod reset;
mod space;
mod stale_temps;
pub use overlay::{
    change_password, clear_locked_folder, delete_backup, folders_and_files, heal_missing,
    in_plain_sight, in_use, in_use_in, lock_folder, managed, occupied_entries, occupied_path,
    open_elsewhere, orphaned, removal_paths, remove_encryption, retained_backup, seal_left_open,
    surely_locked, unfinished_moves, unlocked_dirs, DamagedFiles, Plain, RemoveError, Unfinished,
    OCCUPIED, STILL_OPEN,
};
pub use stale_temps::remove_stale_data_temps;

/// Whether `pass` could be a folder password at all: not empty, at most
/// 1023 bytes, and without NUL or line breaks, as it's sent to gocryptfs as
/// one line.
fn password_shape_ok(pass: &str) -> bool {
    !(pass.is_empty() || pass.len() > 1023 || pass.bytes().any(|c| matches!(c, 0 | 10 | 13)))
}

type Result<T> = std::result::Result<T, String>;

static UNIQUE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultOutcome {
    pub encrypted: bool,
    pub decrypted: bool,
    pub warnings: Vec<String>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// System and desktop directories inside `$HOME` that must never be encrypted
/// because locking them breaks Sauron, GNOME app launchers, or session services.
const RESERVED_HOME_DIRS: &[(&str, &str)] = &[
    (".local/bin", "user binaries and installed tools"),
    (".local/share/applications", "GNOME desktop app launchers"),
    (".local/share/icons", "desktop and application icons"),
    (
        ".local/share/gnome-shell",
        "GNOME Shell extensions and state",
    ),
    (
        ".local/share/keyrings",
        "the GNOME Keyring (used for Face ID and passwords)",
    ),
    (".config/autostart", "login autostart apps"),
    (".config/dconf", "desktop settings"),
    (".config/systemd", "user background services"),
    (".dbus", "desktop session bus files"),
    (".cache", "system and application caches"),
    (".config/beaucold", "legacy Sauron configuration"),
    (".local/share/beaucold", "legacy Sauron data"),
    (".local/share/beaucold-face", "legacy Sauron Face ID data"),
    (".config/screenguard", "legacy Sauron configuration"),
    (".local/share/screenguard", "legacy Sauron data"),
    (
        ".local/share/screenguard-face",
        "legacy Sauron Face ID data",
    ),
];

/// Folders inside `$HOME` that commonly hold apps, launchers, or dev toolchains
/// and should trigger a warning before being added to the Vault.
const RISKY_APP_DIRS: &[&str] = &[
    "Applications",
    "bin",
    "Desktop",
    ".local/share/flatpak",
    ".cargo",
    ".rustup",
    ".nvm",
    ".pyenv",
    ".npm",
];

fn unescape_mountinfo(raw: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    // In bytes: a letter with an accent is more than one.
    let mut out = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let oct = std::str::from_utf8(&bytes[i + 1..i + 4]).unwrap_or_default();
            if let Ok(val) = u8::from_str_radix(oct, 8) {
                out.push(val);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    std::ffi::OsString::from_vec(out).into()
}

/// Returns the first active mount point inside `home` that overlaps `path`
/// (equal to, inside, or a child of `path`).
pub(crate) fn overlaps_active_mount(home: &Path, path: &Path, mountinfo: &str) -> Option<PathBuf> {
    for line in mountinfo.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(target_raw) = fields.nth(4) else {
            continue;
        };
        let target = unescape_mountinfo(target_raw);
        // Ignore mounts outside `$HOME` (such as `/` or `$HOME` itself on NFS).
        if !target.starts_with(home) || target == home {
            continue;
        }
        if path.starts_with(&target) || target.starts_with(path) {
            return Some(target);
        }
    }
    None
}

/// Inspects a validated folder and returns user-facing warnings if encrypting
/// it could hide apps from GNOME or break CLI/system tools while locked.
pub fn path_warnings(p: &AppPaths, path: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    let Ok(rel) = path.strip_prefix(&p.home_dir) else {
        return warnings;
    };
    let rel_str = rel.to_string_lossy();

    // Known browser profiles managed by Sauron don't need generic dotfile warnings.
    if crate::browsers::for_profile(&p.home_dir, path).is_some() {
        return warnings;
    }

    let is_known_app_dir = RISKY_APP_DIRS.iter().any(|&dir| {
        let candidate = Path::new(dir);
        rel.starts_with(candidate) || candidate.starts_with(rel)
    });
    let has_launchers = is_known_app_dir || contains_app_launchers(path);
    if has_launchers {
        warnings.push(
            "This folder contains apps or desktop shortcuts. While locked, those apps may disappear from GNOME or stop launching until you unlock it."
                .into(),
        );
    }

    let is_hidden = rel_str.starts_with('.');
    if is_hidden && !is_known_app_dir {
        warnings.push(
            "This is a hidden configuration folder. Tools or apps that read from it (such as ssh, git, or gpg) will fail while it is locked."
                .into(),
        );
    }

    warnings
}

/// Quick bounded scan (up to 2 directory levels, 256 entries) for `.desktop`
/// launchers or `.AppImage` bundles.
fn contains_app_launchers(root: &Path) -> bool {
    let mut stack: Vec<(PathBuf, u8)> = vec![(root.to_path_buf(), 0)];
    let mut seen = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > 256 {
                return false;
            }
            let path = entry.path();
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if ext.eq_ignore_ascii_case("desktop") || ext.eq_ignore_ascii_case("appimage") {
                    return true;
                }
            }
            if depth < 2 && entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                stack.push((path, depth + 1));
            }
        }
    }
    false
}

/// With `exists` false, trailing folders may be missing (a deleted protected folder,
/// or its deleted parents); every folder that does exist must be a real directory.
fn validate(p: &AppPaths, path: &Path, exists: bool) -> Result<PathBuf> {
    let rel = path
        .strip_prefix(&p.home_dir)
        .map_err(|_| "Choose a directory inside your home folder.")?;
    let s = path.to_str().ok_or("Vault paths must be valid UTF-8.")?;
    if s.trim() != s || s.chars().any(char::is_control) {
        return Err("The directory name cannot be stored in the manifest.".into());
    }
    if s.split('/').any(|seg| seg == "." || seg == "..")
        || rel.as_os_str().is_empty()
        || rel
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("Choose a subdirectory of your home folder.".into());
    }
    let mut base = p.home_dir.clone();
    for part in rel.components() {
        if [
            b".screenguard-original-".as_slice(),
            b".screenguard-restore-",
        ]
        .iter()
        .any(|prefix| part.as_os_str().as_bytes().starts_with(prefix))
        {
            return Err("Sauron backup and restore directories are reserved.".into());
        }
        base.push(part);
        match fs::symlink_metadata(&base) {
            Ok(m) if m.is_dir() => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !exists => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(format!("This folder doesn't exist: {}", base.display()))
            }
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!(
                    "Choose a folder without symbolic links: {}",
                    base.display()
                ))
            }
            _ => return Err(format!("Not a folder: {}", base.display())),
        }
    }
    for reserved in [&p.config_dir, &p.data_dir, &p.vault_dir, &p.face_dir] {
        if base.starts_with(reserved) || reserved.starts_with(&base) {
            return Err("Sauron storage and its parent directories are reserved.".into());
        }
    }
    for (rel_reserved, why) in RESERVED_HOME_DIRS {
        let reserved = p.home_dir.join(rel_reserved);
        if base.starts_with(&reserved) || reserved.starts_with(&base) {
            return Err(format!(
                "Cannot encrypt {}: this folder holds {why}.",
                base.display()
            ));
        }
    }
    #[cfg(not(test))]
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.starts_with(&p.home_dir)
                && exe_dir != p.home_dir
                && (base.starts_with(exe_dir) || exe_dir.starts_with(&base))
            {
                return Err(
                    "Cannot encrypt the folder containing the running Sauron application.".into(),
                );
            }
        }
    }
    Ok(base)
}

/// A lock failed because something still had the folder open
/// ("Device or resource busy" from the unmount).
///
/// Matched on the system's own wording only: a bare "busy" would also match
/// a folder named `busy-notes` in an unrelated error.
pub fn is_busy_error(error: &str) -> bool {
    error.contains("Device or resource busy") || error.contains("target is busy")
}

/// An old-style vault is present: it has to be unlocked (and so moved
/// over) before folders can be added.
pub fn legacy_vault(p: &AppPaths) -> bool {
    legacy_count(p).is_ok_and(|n| n > 0)
}

pub fn add_path(p: &AppPaths, input: &str, others: &[PathBuf]) -> Result<PathBuf> {
    // Locked folders don't stop a new one being added beside them; only an
    // old-style vault, which has to be unlocked to be moved over, does.
    if legacy_count(p)? > 0 {
        return Err("Unlock the vault before modifying directories.".into());
    }
    let expand = |s: &str| match s.strip_prefix("~/") {
        Some(rest) => p.home_dir.join(rest),
        None => PathBuf::from(s),
    };
    // A folder whose name really ends (or starts) with a space is taken as
    // it is; only a path that doesn't exist that way is trimmed, so `Notes `
    // never quietly becomes its neighbour `Notes`.
    let exact = expand(input);
    let trimmed = expand(input.trim());
    if exact != trimmed && fs::symlink_metadata(&exact).is_ok() {
        return Err(
            "This folder's name starts or ends with a space, which Sauron can't keep track of. Rename it, then add it again."
                .into(),
        );
    }
    let raw = trimmed;
    let normalized = validate(p, &raw, true)?;
    if let Ok(mountinfo) = fs::read_to_string("/proc/self/mountinfo") {
        if let Some(mount) = overlaps_active_mount(&p.home_dir, &normalized, &mountinfo) {
            return Err(format!(
                "Cannot encrypt {}: overlaps active mount {}.",
                normalized.display(),
                mount.display()
            ));
        }
    }
    if others
        .iter()
        .any(|x| normalized.starts_with(x) || x.starts_with(&normalized))
    {
        return Err("This directory overlaps an existing selection.".into());
    }
    Ok(normalized)
}

fn private_tree(p: &AppPaths) -> Result<()> {
    let mut base = p.home_dir.clone();
    for part in p
        .vault_dir
        .strip_prefix(&p.home_dir)
        .map_err(err)?
        .components()
    {
        base.push(part);
        match fs::DirBuilder::new().mode(0o700).create(&base) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(err(e)),
        }
        if !fs::symlink_metadata(&base).map_err(err)?.is_dir() {
            return Err(format!("Unsafe storage path: {}", base.display()));
        }
    }
    let m = fs::metadata(&p.vault_dir).map_err(err)?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err("Vault storage must be owned by you with permissions 0700.".into());
    }
    Ok(())
}

fn private_file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(err)
}

fn unique() -> String {
    let seq = UNIQUE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        seq
    )
}

struct Temp(PathBuf);
impl Temp {
    fn new(parent: &Path) -> Result<Self> {
        let path = parent.join(format!(".screenguard-{}", unique()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(err)?;
        Ok(Self(path))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = remove_staged_tree(&self.0);
        }
    }
}

// Tar has already recorded the original modes. Change only staged directories;
// anchor traversal and chmod to open directory descriptors, never symlink targets.
fn prepare_cleanup(path: &Path) -> io::Result<()> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let mode = dir.metadata()?.mode();
    if mode & 0o700 != 0o700 {
        dir.set_permissions(fs::Permissions::from_mode(mode | 0o700))?;
    }
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            prepare_cleanup(&entry.path())?;
        }
    }
    Ok(())
}

fn remove_staged_tree(path: &Path) -> io::Result<()> {
    prepare_cleanup(path)?;
    fs::remove_dir_all(path)
}

fn scratch(stage: &Path) -> Result<File> {
    let path = stage.join(unique());
    let f = private_file(&path)?;
    fs::remove_file(path).map_err(err)?;
    Ok(f)
}

fn run(cmd: &mut Command) -> Result<()> {
    let result = cmd.output().map_err(err)?;
    if result.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} failed. {}",
            cmd.get_program().to_string_lossy(),
            String::from_utf8_lossy(&result.stderr).trim()
        ))
    }
}

fn tar() -> Command {
    let mut cmd = crate::tools::command("tar");
    cmd.env_remove("TAR_OPTIONS");
    cmd
}

fn make_tar(dir: &Path, out: &File) -> Result<()> {
    run(tar()
        .args([
            "--sort=name",
            "--format=posix",
            "--pax-option=delete=atime,delete=ctime,exthdr.name=%d/PaxHeaders/%f",
            "--acls",
            "--xattrs",
            "--sparse",
            "-C",
        ])
        .arg(dir.parent().ok_or("Invalid parent")?)
        .args(["-cpf", "-", "--"])
        .arg(dir.file_name().ok_or("Invalid directory")?)
        .stdout(Stdio::from(out.try_clone().map_err(err)?)))
}

fn digest(file: &mut File) -> Result<String> {
    file.rewind().map_err(err)?;
    let mut h = Sha256::new();
    io::copy(file, &mut h).map_err(err)?;
    file.rewind().map_err(err)?;
    Ok(format!("{:x}", h.finalize()))
}

fn cipher(input: &mut File, output: &mut File, pass: &str) -> Result<()> {
    input.rewind().map_err(err)?;
    output.set_len(0).map_err(err)?;
    output.rewind().map_err(err)?;
    let (reader, mut writer) = UnixStream::pair().map_err(err)?;
    writer
        .write_all(pass.as_bytes())
        .and_then(|_| writer.write_all(b"\n"))
        .map_err(err)?;
    drop(writer);
    let fd = reader.as_raw_fd();
    let mut cmd = crate::tools::command("openssl");
    cmd.args([
        "enc",
        "-aes-256-cbc",
        "-pbkdf2",
        "-iter",
        "200000",
        "-salt",
        "-md",
        "sha256",
        "-pass",
        &format!("fd:{fd}"),
        "-d",
    ])
    .stdin(Stdio::from(input.try_clone().map_err(err)?))
    .stdout(Stdio::from(output.try_clone().map_err(err)?));
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    run(&mut cmd)
        .map_err(|_| "Legacy recovery failed. Check the archive and passphrase.".to_owned())?;
    output.rewind().map_err(err)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub archive: String,
    pub sha: String,
}

pub fn read_manifest(p: &AppPaths) -> Result<Vec<Entry>> {
    let meta = fs::symlink_metadata(&p.manifest_file).map_err(err)?;
    if !meta.is_file() || meta.len() > 1_048_576 {
        return Err("Invalid vault manifest.".into());
    }
    let data = fs::read_to_string(&p.manifest_file).map_err(err)?;
    let mut lines = data.lines();
    let count: usize = lines
        .next()
        .and_then(|x| x.strip_prefix("count="))
        .and_then(|n| n.parse().ok())
        .ok_or("Invalid vault manifest count.")?;
    if count == 0 || count > 4096 {
        return Err("Invalid vault manifest count.".into());
    }
    let mut entries = Vec::new();
    for i in 0..count {
        if lines.next() != Some(format!("[entry_{i}]").as_str()) {
            return Err("Invalid manifest section.".into());
        }
        let path = PathBuf::from(
            lines
                .next()
                .and_then(|s| s.strip_prefix("original_path="))
                .ok_or("Missing directory.")?,
        );
        let path = validate(p, &path, false)?;
        let archive = lines
            .next()
            .and_then(|s| s.strip_prefix("archive_name="))
            .ok_or("Missing archive name.")?
            .to_owned();
        if archive.starts_with('.')
            || archive.contains("..")
            || !archive.ends_with(".enc")
            || !archive
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err("Invalid archive name.".into());
        }
        let sha = lines
            .next()
            .and_then(|s| s.strip_prefix("sha256="))
            .ok_or("Missing SHA-256 digest.")?
            .to_owned();
        if sha.len() != 64
            || !sha.bytes().all(|c| c.is_ascii_hexdigit())
            || entries.iter().any(|e: &Entry| {
                e.archive == archive || path.starts_with(&e.path) || e.path.starts_with(&path)
            })
        {
            return Err("Invalid vault manifest entry.".into());
        }
        entries.push(Entry { path, archive, sha });
    }
    if lines.any(|s| !s.is_empty()) {
        return Err("Unexpected manifest data.".into());
    }
    Ok(entries)
}

fn legacy_count(p: &AppPaths) -> Result<usize> {
    match fs::symlink_metadata(&p.manifest_file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(err(e)),
        Ok(_) => Ok(read_manifest(p)?.len()),
    }
}

pub fn count(p: &AppPaths) -> Result<usize> {
    Ok(legacy_count(p)? + overlay::locked_count(p)?)
}

fn sync_dir(dir: &Path) -> Result<()> {
    File::open(dir).and_then(|f| f.sync_all()).map_err(err)
}

fn move_new(from: &Path, to: &Path) -> Result<()> {
    let a = CString::new(from.as_os_str().as_bytes()).map_err(err)?;
    let b = CString::new(to.as_os_str().as_bytes()).map_err(err)?;
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(err(io::Error::last_os_error()));
    }
    Ok(())
}

/// Nothing else is mounted inside `root`: deleting it would delete that too.
fn nothing_mounted_in(root: &Path) -> Result<()> {
    let mount_root = root.canonicalize().map_err(err)?;
    let mounts = fs::read_to_string("/proc/self/mountinfo").map_err(err)?;
    for mount in mounts
        .lines()
        .filter_map(|line| line.split_ascii_whitespace().nth(4))
    {
        let mount = mount
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        if Path::new(&mount).starts_with(&mount_root) {
            return Err("A selected directory contains a mount point.".into());
        }
    }
    Ok(())
}

/// Whether `root` can be encrypted, then deleted: no mounts, and nothing but
/// files, folders and links.
fn removable_tree(root: &Path) -> Result<()> {
    nothing_mounted_in(root)?;
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let t = entry.file_type().map_err(err)?;
            if t.is_dir() {
                dirs.push(entry.path())
            } else if !t.is_file() && !t.is_symlink() {
                return Err("The selected directory contains a special file.".into());
            }
        }
    }
    Ok(())
}

fn ensure_restore_parent(p: &AppPaths, target: &Path) -> Result<PathBuf> {
    let parent = target.parent().ok_or("Invalid restore destination.")?;
    let rel = parent
        .strip_prefix(&p.home_dir)
        .map_err(|_| "Restore destination is outside your home folder.")?;
    if !fs::metadata(&p.home_dir).map_err(err)?.is_dir() {
        return Err("Home folder is unavailable.".into());
    }
    let uid = unsafe { libc::geteuid() };
    let mut cur = p.home_dir.clone();
    for part in rel.components() {
        if !matches!(part, Component::Normal(_)) {
            return Err("Restore destination is outside your home folder.".into());
        }
        let prev = cur.clone();
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!(
                    "Refusing to restore through symbolic link: {}",
                    cur.display()
                ));
            }
            Ok(m) if !m.is_dir() => {
                return Err(format!("Restore parent is not a folder: {}", cur.display()));
            }
            Ok(m) if m.uid() != uid => {
                return Err(format!(
                    "Restore parent is not owned by you: {}",
                    cur.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&cur)
                    .map_err(err)?;
                let m = fs::symlink_metadata(&cur).map_err(err)?;
                if m.file_type().is_symlink() || !m.is_dir() || m.uid() != uid {
                    return Err(format!("Invalid restore parent: {}", cur.display()));
                }
                sync_dir(&prev)?;
            }
            Err(e) => return Err(err(e)),
        }
    }
    Ok(cur)
}

fn decrypt(p: &AppPaths, pass: &str) -> Result<()> {
    let entries = read_manifest(p)?;
    let work = Temp::new(&p.vault_dir)?;
    let mut staged = Vec::new();
    for e in &entries {
        let mut encrypted = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(p.vault_dir.join(&e.archive))
            .map_err(err)?;
        if !encrypted.metadata().map_err(err)?.is_file()
            || !digest(&mut encrypted)?.eq_ignore_ascii_case(&e.sha)
        {
            return Err("SHA-256 verification failed. Archives retained.".into());
        }
        let mut plain = scratch(&work.0)?;
        cipher(&mut encrypted, &mut plain, pass)?;
        match fs::symlink_metadata(&e.path) {
            Ok(m) if m.is_dir() => {
                let mut existing = scratch(&work.0)?;
                make_tar(&e.path, &existing)?;
                if digest(&mut existing)? == digest(&mut plain)? {
                    continue;
                }
                return Err(format!(
                    "Move the existing directory before restoring {}.",
                    e.path.display()
                ));
            }
            Ok(_) => {
                return Err(format!(
                    "Move the existing path before restoring {}.",
                    e.path.display()
                ));
            }
            Err(meta_err) if meta_err.kind() == io::ErrorKind::NotFound => {}
            Err(meta_err) => return Err(err(meta_err)),
        }
        let parent = ensure_restore_parent(p, &e.path)?;
        let stage = Temp::new(&parent)?;
        run(tar()
            .args(["--acls", "--xattrs", "--no-same-owner", "-xpf", "-", "-C"])
            .arg(&stage.0)
            .stdin(Stdio::from(plain)))?;
        let expected = stage.0.join(e.path.file_name().unwrap());
        if !fs::symlink_metadata(&expected).map_err(err)?.is_dir()
            || fs::read_dir(&stage.0).map_err(err)?.count() != 1
        {
            return Err("Unexpected archive layout.".into());
        }
        staged.push((stage, expected, e.path.clone()));
    }
    for (_stage, src, dst) in staged {
        move_new(&src, &dst)?;
        sync_dir(dst.parent().unwrap())?;
    }
    // Flush restored file contents before releasing the encrypted recovery copies.
    unsafe { libc::sync() };
    fs::remove_file(&p.manifest_file).map_err(err)?;
    sync_dir(&p.vault_dir)?;
    for e in entries {
        fs::remove_file(p.vault_dir.join(e.archive)).map_err(err)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Startup,
    Decrypt,
    Encrypt,
}
impl Mode {
    pub fn decrypting(self) -> bool {
        matches!(self, Self::Startup | Self::Decrypt)
    }
}

fn audit_best_effort(
    audit: Option<&AuditLogger>,
    outcome: &mut VaultOutcome,
    event: &str,
    detail: &str,
) {
    if let Some(logger) = audit {
        if let Err(e) = logger.log_event(event, detail) {
            outcome
                .warnings
                .push(format!("Audit log warning ({event}): {e}"));
        }
    }
}

/// Restore only the encrypted folders in `dirs` as ordinary files and delete
/// their encrypted storage; every other encrypted folder stays as it is
/// (open ones stay open, locked ones stay locked).
pub fn remove_items(p: &AppPaths, dirs: &[PathBuf], pass: &str) -> Result<String> {
    remove_items_with_skip(p, dirs, pass, &[]).map_err(|e| e.message)
}

/// Like [`remove_items`], optionally skipping caller-confirmed unreadable
/// (`EIO`) files for specific folders and returning structured [`RemoveError`]
/// details when a damaged file blocks removal.
pub fn remove_items_with_skip(
    p: &AppPaths,
    dirs: &[PathBuf],
    pass: &str,
    skip_damaged: &[(PathBuf, Vec<String>)],
) -> std::result::Result<String, RemoveError> {
    if !password_shape_ok(pass) {
        return Err("Enter your current directory password.".into());
    }
    let mut targets = Vec::new();
    for dir in dirs {
        let path = validate(p, dir, false)?;
        if !targets.contains(&path) {
            targets.push(path);
        }
    }
    if targets.is_empty() {
        return Err("Choose at least one encrypted folder first.".into());
    }
    let res: std::result::Result<(String, usize), (RemoveError, bool, usize)> = (|| {
        let _lock = operation_lock(p).map_err(|e| (RemoveError::plain(e), false, 0))?;
        if legacy_count(p).map_err(|e| (RemoveError::plain(e), false, 0))? > 0 {
            return Err((
                RemoveError::plain(
                    "Unlock your folders once to recover the older vault format, then try again.",
                ),
                false,
                0,
            ));
        }
        let all = overlay::folders(p).map_err(|e| (RemoveError::plain(e), false, 0))?;
        if !targets.iter().all(|d| all.contains(d)) {
            return Err((
                RemoveError::plain("One of the selected folders isn't encrypted."),
                false,
                0,
            ));
        }
        // Check the password and open writers for every selected folder before
        // touching the first one.
        face::check_password(p, &targets, pass).map_err(|e| (RemoveError::plain(e), false, 0))?;
        for path in &targets {
            if overlay::is_mounted(path).map_err(|e| (RemoveError::plain(e), false, 0))?
                && !crate::browsers::users_of(Path::new("/proc"), path).is_empty()
            {
                return Err((
                    RemoveError::plain(format!(
                        "Close the programs using {} first before removing its encryption.",
                        path.display()
                    )),
                    false,
                    0,
                ));
            }
        }
        let total = targets.len();
        let mut single_message = String::new();
        let mut cleanup_notes = Vec::new();
        let mut had_backups = false;
        for (done, path) in targets.iter().enumerate() {
            let had_backup = retained_backup(p, path).is_some();
            let folder_skips: &[String] = skip_damaged
                .iter()
                .find(|(f, _)| f == path)
                .map_or(&[], |(_, files)| files.as_slice());
            match overlay::remove_encryption_locked_skipping(p, path, pass, folder_skips) {
                Ok(msg) => {
                    if total == 1 {
                        single_message = msg;
                    } else {
                        had_backups |= had_backup;
                        if let Some(i) = msg.find("Skipped ") {
                            cleanup_notes.push(msg[i..].to_string());
                        } else if let Some(i) = msg.find("Encrypted storage cleanup at ") {
                            cleanup_notes.push(msg[i..].to_string());
                        }
                    }
                }
                Err(mut e) => {
                    overlay::reguard_locked(p);
                    let remaining = overlay::folders(p).map(|v| v.len()).unwrap_or(1);
                    if done > 0 {
                        e.message = format!(
                            "{} {done} of {total} folders were already restored.",
                            e.message
                        );
                    }
                    return Err((e, done > 0, remaining));
                }
            }
        }
        let mut message = if total == 1 {
            single_message
        } else {
            let mut m = format!(
                "Encryption removed from {total} folders. Your files are back as normal files."
            );
            if had_backups {
                m.push_str(" Any separate, unencrypted setup backups were left in place.");
            }
            for note in cleanup_notes {
                m.push(' ');
                m.push_str(&note);
            }
            m
        };
        let remaining = overlay::folders(p)
            .map_err(|e| (RemoveError::plain(e), true, 1))?
            .len();
        if remaining > 0 {
            message.push_str(" Your other encrypted items stay protected.");
        }
        Ok((message, remaining))
    })();
    match res {
        Ok((mut message, remaining)) => {
            if remaining == 0 {
                message = clear_face_password(p, message);
            } else {
                for note in update_unlock_methods_after_folder_change(p, pass) {
                    message.push(' ');
                    message.push_str(&note);
                }
            }
            Ok(message)
        }
        Err((mut err_val, changed, remaining)) => {
            if changed {
                if remaining == 0 {
                    err_val.message = clear_face_password(p, err_val.message);
                } else {
                    for note in update_unlock_methods_after_folder_change(p, pass) {
                        err_val.message.push(' ');
                        err_val.message.push_str(&note);
                    }
                }
            }
            Err(err_val)
        }
    }
}

/// Best-effort flush of open Vault mounts and backing cipher storage without
/// closing apps or unmounting (used on manual Quit or update restart).
pub fn flush_open_mounts(p: &AppPaths) {
    let Ok(open) = overlay::unlocked_dirs(p) else {
        return;
    };
    if open.is_empty() {
        return;
    }
    for dir in &open {
        let _ = overlay::flush_filesystem(dir);
    }
    if p.vault_dir.is_dir() {
        let _ = overlay::flush_filesystem(&p.vault_dir);
    }
}

/// Restore every encrypted folder as ordinary files and reset the vault.
pub fn remove_all(p: &AppPaths, pass: &str) -> Result<String> {
    remove_all_with_skip(p, pass, &[]).map_err(|e| e.message)
}

/// Like `remove_all`, allowing confirmed skips of damaged unreadable files.
pub fn remove_all_with_skip(
    p: &AppPaths,
    pass: &str,
    skip_damaged: &[(PathBuf, Vec<String>)],
) -> std::result::Result<String, RemoveError> {
    let count = || registered_folders(p).map(|folders| folders.len());
    let before = count();
    match reset::remove_all_with_skip(p, pass, skip_damaged) {
        Ok(message) => Ok(clear_face_password(p, message)),
        Err(mut e) => {
            // Stopped part way: the folders already restored count as removed.
            match (before, count()) {
                (Ok(before), Ok(0)) if before > 0 => {
                    e.message = clear_face_password(p, e.message);
                }
                (Ok(before), Ok(left)) if left < before => {
                    for note in update_unlock_methods_after_folder_change(p, pass) {
                        e.message.push(' ');
                        e.message.push_str(&note);
                    }
                }
                _ => (),
            }
            Err(e)
        }
    }
}

/// Permanently delete all encrypted storage, for a forgotten password.
pub fn erase(p: &AppPaths) -> Result<String> {
    let message = reset::erase(p)?;
    Ok(clear_face_password(p, message))
}

/// A saved face-unlock password is useless once the vault is gone (and the
/// phone record went with the vault).
fn clear_face_password(p: &AppPaths, message: String) -> String {
    let _ = phone::forget_unchecked(p);
    match face::forget_unchecked(p) {
        Err(e) if face::enrolled(p) => {
            format!("{message} The saved face-unlock password could not be cleared: {e}")
        }
        _ => message,
    }
}

/// Keep face unlock working after the set of encrypted folders changes by
/// re-binding its saved keyring entry, and drop any phone pairing (which can't
/// be re-bound without the phone's secret).
fn update_unlock_methods_after_folder_change(p: &AppPaths, pass: &str) -> Vec<String> {
    let mut notes = Vec::new();
    if let Err(e) = face::rebind_if_saved(p, pass) {
        notes.push(format!(
            "Face unlock couldn't be updated for the new folder set ({e}): set it up again in Settings."
        ));
    }
    if phone::enrolled(p) {
        match phone::forget_unchecked(p) {
            Ok(()) => {
                notes.push("Folder set changed: pair your phone again in Settings.".into());
            }
            Err(e) => notes.push(format!(
                "Folder set changed: pair your phone again in Settings (couldn't remove old record: {e})."
            )),
        }
    }
    notes
}

/// Take the vault lock. A child process forked by another thread briefly
/// shares an open lock until it starts its own program, so a lock that is busy
/// only for that moment is retried for up to two seconds.
fn exclusive(lock: &File) -> Result<()> {
    for _ in 0..40 {
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err("Another vault operation is running.".into())
}

fn operation_lock(p: &AppPaths) -> Result<File> {
    private_tree(p)?;
    let lock = File::open(&p.vault_dir).map_err(err)?;
    exclusive(&lock)?;
    overlay::finish_password_change(p)?;
    Ok(lock)
}

/// [`operation_lock`] without waiting: None while another operation runs.
fn operation_lock_now(p: &AppPaths) -> Option<File> {
    let lock = File::open(&p.vault_dir).ok()?;
    let taken = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    taken.then_some(lock)
}

/// Whether an operation on the vault runs right now (locking a folder,
/// say), whichever program runs it.
pub fn at_work(p: &AppPaths) -> bool {
    p.vault_dir.is_dir() && operation_lock_now(p).is_none()
}

pub use backup::{
    clear_cut_short, reminder as backup_reminder, Plan as SpacePlan, NO_BACKUP, NO_SPACE,
};

/// Open folders again whose encrypted data was deleted ([`orphaned`]), so
/// they work as new ones. Nothing is deleted and nothing can be recovered:
/// the data was the only copy. Taking them off the list is the caller's.
pub fn start_fresh(p: &AppPaths, dirs: &[PathBuf]) -> Result<()> {
    let _lock = operation_lock(p)?;
    for dir in dirs {
        let path = validate(p, dir, false)?;
        if managed(p, &path) {
            return Err(format!(
                "{} has its encrypted files after all: unlock it instead.",
                path.display()
            ));
        }
        overlay::reopen_orphan(p, &path)?;
    }
    Ok(())
}

/// The encrypted folders holding `browser`'s data: its whole profile, or
/// parts of it that someone encrypted by hand.
pub fn browser_folders(p: &AppPaths, browser: &crate::browsers::Browser) -> Result<Vec<PathBuf>> {
    Ok(browser_folders_in(
        &registered_folders(p)?,
        &p.home_dir,
        browser,
    ))
}

/// Every encrypted folder; read once and passed to [`browser_folders_in`]
/// when several browsers are checked. An error means the list can't be
/// trusted: then nothing should be treated as unprotected.
pub fn registered_folders(p: &AppPaths) -> Result<Vec<PathBuf>> {
    match p.vault_dir.try_exists() {
        Ok(true) => overlay::folders(p),
        Ok(false) => Ok(Vec::new()),
        Err(e) => Err(err(e)),
    }
}

/// [`browser_folders`] out of an already-read list of encrypted folders:
/// the ones inside its profile, or holding it (all of `~/.config`, say).
pub fn browser_folders_in(
    registered: &[PathBuf],
    home: &Path,
    browser: &crate::browsers::Browser,
) -> Vec<PathBuf> {
    let profile = browser.profile_dir_in(home, registered);
    registered
        .iter()
        .filter(|folder| folder.starts_with(&profile) || profile.starts_with(folder))
        .cloned()
        .collect()
}

/// Whether `folders` (from [`browser_folders_in`]) cover the browser's
/// whole profile, rather than only part of it.
pub fn covers_profile(
    folders: &[PathBuf],
    home: &Path,
    browser: &crate::browsers::Browser,
) -> bool {
    let profile = browser.profile_dir_in(home, folders);
    folders.iter().any(|folder| profile.starts_with(folder))
}

/// What encrypting `dirs` would do with their originals, without doing it:
/// back them up on the local disk after, move them there first, or (only
/// with `allow_no_backup`) delete them. Errors with [`NO_BACKUP`] or
/// [`NO_SPACE`] like encrypting would.
pub fn space_plan(p: &AppPaths, dirs: &[PathBuf], allow_no_backup: bool) -> Result<SpacePlan> {
    private_tree(p)?;
    let new: Vec<&Path> = dirs
        .iter()
        .filter(|d| !managed(p, d))
        .map(PathBuf::as_path)
        .collect();
    backup::plan(p, &new, allow_no_backup)
}

/// Enroll a single folder (creating it inside `$HOME` if missing) into the
/// existing gocryptfs Vault using the Vault's password and mount it immediately
/// without disturbing any other open Vault folders or browsers.
pub fn enroll_and_unlock_folder(
    p: &AppPaths,
    dir: &Path,
    pass: Zeroizing<String>,
    audit: Option<&AuditLogger>,
) -> Result<VaultOutcome> {
    let (mut outcome, changed) = {
        let _lock = operation_lock(p)?;
        if legacy_count(p)? > 0 {
            return Err("Unlock the legacy vault before continuing.".into());
        }
        if !password_shape_ok(&pass) {
            return Err("Enter your folder password.".into());
        }
        let mut before = overlay::registered(p)?;
        before.sort();
        let warnings = overlay::enroll_and_unlock(p, dir, &pass, false)?;
        let mut after = overlay::registered(p)?;
        after.sort();
        let mut outcome = VaultOutcome {
            encrypted: true,
            decrypted: true,
            warnings,
        };
        audit_best_effort(
            audit,
            &mut outcome,
            "VAULT_FOLDER_ENROLLED",
            &format!("Encrypted Share folder enrolled at {}", dir.display()),
        );
        (outcome, after != before)
    };
    if changed {
        outcome
            .warnings
            .extend(update_unlock_methods_after_folder_change(p, &pass));
    }
    Ok(outcome)
}

/// Encrypt `dirs` (or open them, if they already are) with the existing
/// password and leave them open, without touching the other encrypted
/// folders: one in use, like an open browser's, stays as it is.
pub fn add_folders(
    p: &AppPaths,
    dirs: &[PathBuf],
    pass: Zeroizing<String>,
    audit: Option<&AuditLogger>,
    allow_no_backup: bool,
) -> Result<VaultOutcome> {
    let (mut outcome, changed, err_out) = {
        let _lock = operation_lock(p)?;
        if legacy_count(p)? > 0 {
            return Err("Unlock the legacy vault before continuing.".into());
        }
        if !password_shape_ok(&pass) {
            return Err("Enter your folder password.".into());
        }
        let mut validated = Vec::<PathBuf>::new();
        for dir in dirs {
            let path = validate(p, dir, false)?;
            if validated
                .iter()
                .any(|d| path.starts_with(d) || d.starts_with(&path))
            {
                return Err("Overlapping directory selections.".into());
            }
            validated.push(path);
        }
        // The password must open every folder already encrypted, the ones
        // asked for included, before anything is moved or opened.
        let mut existing = overlay::registered(p)?;
        existing.sort();
        if !existing.is_empty() {
            face::check_password(p, &existing, &pass)?;
        }
        let mut outcome = VaultOutcome {
            encrypted: true,
            decrypted: true,
            ..Default::default()
        };
        let mut err_out = None;
        for dir in &validated {
            match overlay::enroll_and_unlock(p, dir, &pass, allow_no_backup) {
                Ok(warnings) => outcome.warnings.extend(warnings),
                Err(e) => {
                    // A folder left closed half way is closed off again.
                    overlay::reguard_locked(p);
                    err_out = Some(e);
                    break;
                }
            }
        }
        let mut after = overlay::registered(p).unwrap_or_default();
        after.sort();
        let changed = after != existing;
        if err_out.is_none() {
            let names: Vec<String> = validated.iter().map(|d| d.display().to_string()).collect();
            audit_best_effort(
                audit,
                &mut outcome,
                "VAULT_FOLDER_ENROLLED",
                &format!("Encrypted and opened {}", names.join(", ")),
            );
        }
        (outcome, changed, err_out)
    };
    if changed {
        let notes = update_unlock_methods_after_folder_change(p, &pass);
        if let Some(mut e) = err_out {
            for note in notes {
                e.push(' ');
                e.push_str(&note);
            }
            return Err(e);
        }
        outcome.warnings.extend(notes);
    } else if let Some(e) = err_out {
        return Err(e);
    }
    Ok(outcome)
}

pub fn execute(
    p: &AppPaths,
    mode: Mode,
    dirs: &[PathBuf],
    pass: Zeroizing<String>,
    audit: Option<&AuditLogger>,
) -> Result<VaultOutcome> {
    execute_with(p, mode, dirs, pass, audit, false)
}

/// Like [`execute`]; `allow_no_backup` is the person's confirmation that new
/// folders may be encrypted without a backup when the local disk has no room
/// (otherwise that case returns [`NO_BACKUP`]).
pub fn execute_with(
    p: &AppPaths,
    mode: Mode,
    dirs: &[PathBuf],
    pass: Zeroizing<String>,
    audit: Option<&AuditLogger>,
    allow_no_backup: bool,
) -> Result<VaultOutcome> {
    execute_inner(p, mode, dirs, pass, audit, allow_no_backup, None)
}

/// Unlock only the encrypted folders in `only` (one item from the Vault
/// page); the others stay locked.
pub fn unlock_only(
    p: &AppPaths,
    only: &[PathBuf],
    pass: Zeroizing<String>,
    audit: Option<&AuditLogger>,
) -> Result<VaultOutcome> {
    execute_inner(p, Mode::Decrypt, &[], pass, audit, false, Some(only))
}

fn opened_note(only: Option<&[PathBuf]>, how: &str) -> String {
    match only {
        None => format!("Vault mounts opened{how}"),
        Some(dirs) => {
            let names: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
            format!("Vault mounts opened{how}: {}", names.join(", "))
        }
    }
}

fn execute_inner(
    p: &AppPaths,
    mode: Mode,
    dirs: &[PathBuf],
    pass: Zeroizing<String>,
    audit: Option<&AuditLogger>,
    allow_no_backup: bool,
    only: Option<&[PathBuf]>,
) -> Result<VaultOutcome> {
    let (mut outcome, rebind) = {
        let _lock = operation_lock(p)?;
        let legacy = legacy_count(p)? > 0;
        let planned = if mode == Mode::Encrypt { dirs } else { &[] };
        let mut validated = Vec::<PathBuf>::new();
        // One already encrypted is closed whatever happened to it since.
        for dir in planned.iter().filter(|dir| !managed(p, dir)) {
            let path = validate(p, dir, true)?;
            if validated
                .iter()
                .any(|d| path.starts_with(d) || d.starts_with(&path))
            {
                return Err("Overlapping directory selections.".into());
            }
            validated.push(path);
        }
        if (mode.decrypting() || planned.iter().any(|dir| !managed(p, dir)))
            && !password_shape_ok(&pass)
        {
            return Err("Enter a single-line passphrase of up to 1023 bytes.".into());
        }
        let mut outcome = VaultOutcome::default();
        if legacy {
            if !mode.decrypting() {
                return Err("Unlock the legacy vault before continuing.".into());
            }
            decrypt(p, &pass)?;
            outcome.warnings.push(
                "Legacy folders restored. Select Protect and lock to import them into gocryptfs."
                    .into(),
            );
            outcome.decrypted = true;
            audit_best_effort(
                audit,
                &mut outcome,
                "LEGACY_RECOVERED",
                "Legacy folders restored",
            );
            return Ok(outcome);
        }
        let mut rebind = false;
        if mode.decrypting() {
            outcome.warnings = overlay::unlock(p, &pass, only)?;
            // The password worked: face unlock may be tried again.
            face::reset_failures(p);
            outcome.decrypted = true;
            // A face check that just failed may have been you: the app asks
            // "Was this you?" before that look is learned.
            let _ = face::ask_after_password_locked(p, &pass);
            audit_best_effort(
                audit,
                &mut outcome,
                "VAULT_UNLOCKED",
                &opened_note(only, ""),
            );
        } else {
            // A record that can't be read keeps nothing else open: locking
            // says what's wrong with it, once the others are closed.
            let before = overlay::folders(p);
            outcome.warnings = overlay::lock(p, planned, &pass, allow_no_backup)?;
            let mut after = overlay::folders(p)?;
            after.sort();
            rebind = before.is_ok_and(|mut before| {
                before.sort();
                !before.is_empty() && after != before
            });
            outcome.encrypted = true;
            audit_best_effort(audit, &mut outcome, "VAULT_LOCKED", "Vault mounts closed");
        }
        (outcome, rebind)
    };
    if rebind {
        outcome
            .warnings
            .extend(update_unlock_methods_after_folder_change(p, &pass));
    }
    Ok(outcome)
}

#[cfg(test)]
mod safety_tests {
    use super::*;

    #[test]
    fn a_folder_whose_encrypted_data_was_deleted_can_be_used_again() {
        let p = temp_paths("orphan");
        private_tree(&p).unwrap();
        let profile = p.home_dir.join(".config/google-chrome");
        fs::create_dir_all(&profile).unwrap();
        let mode = || fs::symlink_metadata(&profile).unwrap().mode() & 0o777;
        let store = overlay::store(&p, &profile);
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("path"), profile.to_str().unwrap()).unwrap();
        fs::set_permissions(&profile, fs::Permissions::from_mode(0o000)).unwrap();
        let dirs = std::slice::from_ref(&profile);
        // Locked, its data in place: never touched.
        assert!(!orphaned(&p, &profile));
        assert!(start_fresh(&p, dirs).is_err());
        assert_eq!(mode(), 0);
        // Deleted by hand.
        fs::remove_dir_all(&store).unwrap();
        assert!(orphaned(&p, &profile));
        start_fresh(&p, dirs).unwrap();
        assert_eq!(mode(), 0o700);
        assert!(!orphaned(&p, &profile));
        fs::write(profile.join("Local State"), "{}").unwrap();
        // An ordinary folder is left as it is.
        fs::set_permissions(&profile, fs::Permissions::from_mode(0o750)).unwrap();
        start_fresh(&p, dirs).unwrap();
        assert_eq!(mode(), 0o750);
        // The whole vault deleted, not just this folder's part.
        fs::set_permissions(&profile, fs::Permissions::from_mode(0o000)).unwrap();
        fs::remove_dir_all(&p.vault_dir).unwrap();
        assert!(orphaned(&p, &profile));
        start_fresh(&p, dirs).unwrap();
        assert!(profile.join("Local State").is_file(), "nothing is deleted");
        let _ = fs::remove_dir_all(&p.home_dir);
    }

    fn temp_paths(tag: &str) -> AppPaths {
        let home = std::env::temp_dir().join(format!(
            "sauron-vault-safety-{tag}-{}-{}",
            std::process::id(),
            UNIQUE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        AppPaths::from_home(home)
    }

    #[test]
    fn hard_blocks_sauron_and_gnome_system_dirs() {
        let p = temp_paths("hard-block");
        for rel in [
            ".config/sauron",
            ".local/share/sauron",
            ".local/share/sauron/vault",
            ".local/share/applications",
            ".local/bin",
            ".local/share/keyrings",
            ".config/autostart",
            ".cache",
        ] {
            let dir = p.home_dir.join(rel);
            fs::create_dir_all(&dir).unwrap();
            let res = add_path(&p, &dir.to_string_lossy(), &[]);
            assert!(res.is_err(), "expected {rel} to be hard-blocked");
        }
        let _ = fs::remove_dir_all(&p.home_dir);
    }

    #[test]
    fn active_mount_overlap_is_detected() {
        let home = Path::new("/home/student");
        let mountinfo =
            "120 45 0:50 / /home/student/Apps/MountedApp rw,nosuid - fuse.appimage app rw\n\
                         121 45 0:51 / /home/student rw,relatime - nfs server:/home rw\n";
        assert_eq!(
            overlaps_active_mount(home, Path::new("/home/student/Apps"), mountinfo),
            Some(PathBuf::from("/home/student/Apps/MountedApp"))
        );
        assert_eq!(
            overlaps_active_mount(
                home,
                Path::new("/home/student/Apps/MountedApp/sub"),
                mountinfo
            ),
            Some(PathBuf::from("/home/student/Apps/MountedApp"))
        );
        assert_eq!(
            overlaps_active_mount(home, Path::new("/home/student/Notes"), mountinfo),
            None
        );
        // An accent, and a space as the kernel writes it.
        let far =
            "122 45 0:52 / /home/student/\u{c9}cole\\040\u{e0}\u{a0}moi rw - fuse.sshfs far rw\n";
        let point = Path::new("/home/student/\u{c9}cole \u{e0}\u{a0}moi");
        assert_eq!(
            overlaps_active_mount(home, &point.join("projet"), far),
            Some(point.to_owned())
        );
    }

    #[test]
    fn warnings_flag_app_launchers_and_dotfiles_but_not_normal_folders() {
        let p = temp_paths("warnings");
        let notes = p.home_dir.join("Documents/Notes");
        fs::create_dir_all(&notes).unwrap();
        assert!(path_warnings(&p, &notes).is_empty());

        let apps = p.home_dir.join("Applications");
        fs::create_dir_all(&apps).unwrap();
        assert!(!path_warnings(&p, &apps).is_empty());

        let custom = p.home_dir.join("Tools");
        fs::create_dir_all(&custom).unwrap();
        fs::write(custom.join("mytool.desktop"), "[Desktop Entry]\n").unwrap();
        assert!(!path_warnings(&p, &custom).is_empty());

        let ssh = p.home_dir.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        assert!(!path_warnings(&p, &ssh).is_empty());

        let _ = fs::remove_dir_all(&p.home_dir);
    }
}
