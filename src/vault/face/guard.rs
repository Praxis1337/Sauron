//! Whether the saved face is still the one Sauron saved.
//!
//! The keyring holds the face profile and, beside it, the folder password
//! with the profile's SHA-256 in front ([`tied`]). While Sauron runs it also
//! remembers that hash itself. A profile that doesn't match was changed by
//! something else: face unlock goes off, the saved password is deleted, and
//! the app warns ([`change`]).
//!
//! Only a face with proof counts as the person's: enrolled in this run, or
//! matching what was saved with the password. Anything else is
//! [`Standing::Unsure`], and is never given the password nor accused.
//!
//! This doesn't stop a program that already reads the open keyring: the
//! password itself is in there.
use super::*;
use crate::inotify;
use std::collections::BTreeMap;

/// Shown when the saved face was changed by something other than Sauron.
pub const FACE_CHANGED: &str = "Your saved face was changed, and not by Sauron, so face unlock is off. Use your folder password.";

/// Shown when nothing says the saved face is still the one enrolled.
pub const NOT_SURE: &str = "Sauron can't be sure the saved face is still yours. Enroll your face again to turn face unlock on.";

/// How long a look at the keyring may take. It answers in milliseconds.
const PATIENCE: Duration = Duration::from_secs(5);
/// All of a background check's keyring work while it holds the vault's
/// lock, which others wait 2 s for.
const HOLDING: Duration = Duration::from_millis(1500);

/// A SHA-256 in hex.
type Print = String;

pub(super) fn print(bytes: &[u8]) -> Print {
    format!("{:x}", Sha256::digest(bytes))
}

/// What a saved face's change needs the app to know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// The person was told and answered.
    pub seen: bool,
    /// The password saved for face unlock is deleted.
    pub cleared: bool,
    /// It's in the audit log.
    pub logged: bool,
}

/// What this run knows of a vault's face.
struct Known {
    /// The profiles that are surely the person's; none: nothing says so.
    faces: Vec<Print>,
    change: Option<Change>,
    /// Saving the password in the current form failed: not tried again in
    /// this run, as each try writes the file the watch is on.
    kept_older: bool,
}

/// By vault folder.
static KNOWN: Mutex<BTreeMap<PathBuf, Known>> = Mutex::new(BTreeMap::new());

fn known<T>(p: &AppPaths, with: impl FnOnce(&mut Known) -> T) -> T {
    let mut all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    with(all.entry(p.vault_dir.clone()).or_insert(Known {
        faces: Vec::new(),
        change: None,
        kept_older: false,
    }))
}

/// These profiles, and no others, are the person's.
pub(super) fn trust(p: &AppPaths, faces: &[&str]) {
    known(p, |k| {
        k.faces = faces.iter().map(|f| f.to_string()).collect();
    });
}

/// Whether Sauron can vouch for the saved face: without that, turning face
/// unlock on takes enrolling again.
pub fn trusted(p: &AppPaths) -> bool {
    known(p, |k| !k.faces.is_empty())
}

/// Forget everything this run knows, as Sauron restarting does.
#[cfg(test)]
pub(super) fn restart(p: &AppPaths) {
    KNOWN.lock().unwrap().remove(&p.vault_dir);
}

/// Says that the saved face was changed, across restarts: `new` or `seen`,
/// `cleared` once the saved password is deleted, `logged` once that's in
/// the audit log.
fn change_file(p: &AppPaths) -> PathBuf {
    p.face_dir.join("changed")
}

/// The saved face was changed by something other than Sauron, until it's
/// forgotten. Reads one small file.
pub fn change(p: &AppPaths) -> Option<Change> {
    let remembered = known(p, |k| k.change);
    match fs::read_to_string(change_file(p)) {
        // What couldn't be written down (a full disk) holds for this run.
        Ok(text) => {
            let now = remembered.unwrap_or_default();
            Some(Change {
                seen: now.seen || text.contains("seen"),
                cleared: now.cleared || text.contains("cleared"),
                logged: now.logged || text.contains("logged"),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => remembered,
        // Something is there, but it can't be read: never "unchanged".
        Err(_) => Some(remembered.unwrap_or_default()),
    }
}

/// Keep `change` in memory and on disk. It holds for this run even when it
/// can't be written.
pub(super) fn note_change(p: &AppPaths, change: Change) {
    known(p, |k| k.change = Some(change));
    let text = format!(
        "{}{}{}",
        if change.seen { "seen" } else { "new" },
        if change.cleared { " cleared" } else { "" },
        if change.logged { " logged" } else { "" }
    );
    let temporary = p.face_dir.join(format!(".changed-{}", unique()));
    let written = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p.face_dir)
        .map_err(err)
        .and_then(|_| private_file(&temporary))
        .and_then(|mut file| {
            file.write_all(text.as_bytes())
                .and_then(|_| file.sync_all())
                .map_err(err)
        })
        .and_then(|_| fs::rename(&temporary, change_file(p)).map_err(err));
    if let Err(e) = written {
        let _ = fs::remove_file(&temporary);
        eprintln!("Warning: couldn't write down that the saved face was changed ({e}).");
    }
}

/// The person answered the warning: it isn't shown again.
pub fn change_seen(p: &AppPaths) {
    if let Some(change) = change(p).filter(|c| !c.seen) {
        note_change(
            p,
            Change {
                seen: true,
                ..change
            },
        );
    }
}

/// The changed face is gone: face unlock may be set up again.
pub(super) fn clear_change(p: &AppPaths) -> Result<()> {
    let file = change_file(p);
    if file.is_dir() {
        // Not Sauron's: out of the way, and gone if there's nothing in it.
        let aside = p.face_dir.join(format!("changed-{}", unique()));
        fs::rename(&file, &aside)
            .map_err(|e| format!("Could not remove the note about your face: {e}"))?;
        let _ = fs::remove_dir(aside);
    }
    match fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            return Err(format!("Could not remove the note about your face: {e}"))
        }
        _ => (),
    }
    known(p, |k| {
        k.change = None;
        k.faces.clear();
    });
    Ok(())
}

/// The keyring value for face unlock: the profiles it may be used with and
/// the folders it opens, a line break, then the folder password.
pub(super) fn tied(faces: &[&str], folders: &str, pass: &str) -> Zeroizing<String> {
    saved_value(format!("v2 {} {folders}", faces.join(",")), pass)
}

/// What a saved password is tied to.
enum Tie {
    /// One hash over the profile and the folders, as before `v2`.
    Both(Print),
    Each {
        faces: Vec<Print>,
        folders: Print,
    },
}

fn is_print(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn tie_of(value: &str) -> Option<Tie> {
    let (first, _) = value.split_once('\n')?;
    let Some(rest) = first.strip_prefix("v2 ") else {
        return is_print(first).then(|| Tie::Both(first.into()));
    };
    let (faces, folders) = rest.split_once(' ')?;
    let faces: Vec<Print> = faces.split(',').map(str::to_owned).collect();
    (faces.iter().all(|f| is_print(f)) && is_print(folders)).then(|| Tie::Each {
        faces,
        folders: folders.into(),
    })
}

/// The encrypted folders in the order they're hashed in; there may be none.
fn sorted_folders(p: &AppPaths) -> Result<Vec<PathBuf>> {
    let mut dirs = overlay::folders(p)?;
    dirs.sort();
    Ok(dirs)
}

/// The hash of these folders' key files.
pub(super) fn folders_print(p: &AppPaths, dirs: &[PathBuf]) -> Result<Print> {
    let mut hash = Sha256::new();
    add_folders_to(&mut hash, p, dirs)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn add_folders_to(hash: &mut Sha256, p: &AppPaths, dirs: &[PathBuf]) -> Result<()> {
    for path in dirs {
        let config = overlay::store(p, path).join("cipher/gocryptfs.conf");
        hash.update(Sha256::digest(fs::read(config).map_err(err)?));
    }
    Ok(())
}

/// The one hash earlier versions tied the password to.
pub(super) fn both_print(p: &AppPaths, profile: &[u8], dirs: &[PathBuf]) -> Result<Print> {
    let mut hash = Sha256::new();
    hash.update(Sha256::digest(profile));
    add_folders_to(&mut hash, p, dirs)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// A face that is surely the person's.
pub(super) struct Face {
    pub profile: Zeroizing<Vec<u8>>,
    pub print: Print,
    /// The value saved with the folder password, if any.
    pub value: Option<Zeroizing<String>>,
    /// The folders are the ones the password was saved for.
    pub same_folders: bool,
    /// Saved in the older form ([`Tie::Both`]).
    older: bool,
}

impl Face {
    pub fn pass(&self) -> Option<&str> {
        Some(self.value.as_ref()?.split_once('\n')?.1)
    }
}

pub(super) enum Standing {
    /// The person's own.
    Theirs(Face),
    /// Nothing says it was changed, nor that it's theirs.
    Unsure,
    /// Something other than Sauron changed or removed it.
    Changed,
    /// Nothing is saved.
    Nothing,
}

/// Judge what the keyring holds. Changes nothing.
fn judge(p: &AppPaths, seen: &keyring::Seen) -> Standing {
    if change(p).is_some() {
        return Standing::Changed;
    }
    let ours = known(p, |k| k.faces.clone());
    // Before what may be odd about the password: this run knows the face.
    // An empty one is a write that was cut short.
    let mut whole = seen.profiles.iter().filter(|i| !i.is_empty());
    if !ours.is_empty() && !whole.all(|i| ours.contains(&print(i))) {
        return Standing::Changed;
    }
    // An empty item is a write that was cut short (a power loss), and two
    // different passwords can't be told apart: neither is anyone's doing.
    if seen
        .profiles
        .iter()
        .chain(&seen.passwords)
        .any(|i| i.is_empty())
        || seen.passwords.iter().any(|v| *v != seen.passwords[0])
    {
        return Standing::Unsure;
    }
    let value = match seen.passwords.first() {
        None => None,
        Some(bytes) => match std::str::from_utf8(bytes) {
            Ok(value) => Some(Zeroizing::new(value.to_owned())),
            Err(_) => return Standing::Unsure,
        },
    };
    let tie = match value.as_ref().map(|v| tie_of(v)) {
        None => None,
        Some(None) => return Standing::Unsure,
        Some(tie) => tie,
    };
    let Some(profile) = seen.profiles.first() else {
        return match tie {
            None => Standing::Nothing,
            // The password was found in the same look, so the keyring was
            // really open: the face was taken out of it.
            Some(Tie::Each { .. }) => Standing::Changed,
            // Earlier versions removed the face first.
            Some(Tie::Both(_)) => Standing::Unsure,
        };
    };
    let prints: Vec<Print> = seen.profiles.iter().map(|i| print(i)).collect();
    let all_in = |faces: &[Print]| prints.iter().all(|i| faces.contains(i));
    let dirs = sorted_folders(p);
    let dirs = dirs.as_deref().ok();
    let (same_folders, older) = match &tie {
        None if ours.is_empty() => return Standing::Unsure,
        None => (false, false),
        Some(Tie::Each { faces, .. }) if !all_in(faces) => return Standing::Changed,
        Some(Tie::Each { folders, .. }) => {
            let now = dirs.and_then(|dirs| folders_print(p, dirs).ok());
            (now.as_ref() == Some(folders), false)
        }
        Some(Tie::Both(both)) => {
            let now = dirs.and_then(|dirs| both_print(p, profile, dirs).ok());
            let same = now.as_ref() == Some(both);
            // The folders or the face: only this run's memory can tell.
            if !same && ours.is_empty() {
                return Standing::Unsure;
            }
            (same, true)
        }
    };
    Standing::Theirs(Face {
        profile: profile.clone(),
        print: prints[0].clone(),
        value,
        same_folders,
        older,
    })
}

/// Every key the vault's secrets may be under, the current one first.
fn keys(p: &AppPaths) -> Result<Vec<String>> {
    let mut keys = vec![vault_key(p)?.to_string()];
    keys.extend(legacy_vault_keys(p));
    Ok(keys)
}

/// Delete the saved password without ever opening a window.
fn clear_password(p: &AppPaths) -> Result<()> {
    keys(p)?
        .iter()
        .try_for_each(|key| keyring::forget_quietly(key))
}

/// The saved face was changed: face unlock goes off, once and for all until
/// the person enrolls again. The changed face stays in the keyring: nothing
/// uses it any more. A password that can't be deleted now is at the next check.
fn turn_off(p: &AppPaths, audit: Option<&AuditLogger>, password_left: bool) {
    let before = change(p);
    if before.is_none() {
        note_change(p, Change::default());
    }
    trust(p, &[]);
    forget_look();
    let was = before.unwrap_or_default();
    let mut now = Change {
        cleared: !password_left || clear_password(p).is_ok(),
        ..was
    };
    let cleared = now.cleared;
    if let (false, Some(logger)) = (was.logged, audit) {
        let written = logger.log_event(
            "FACE_CHANGED",
            if cleared {
                "The saved face was changed by something other than Sauron. Face unlock is off and its saved password was deleted."
            } else {
                "The saved face was changed by something other than Sauron. Face unlock is off; its saved password couldn't be deleted yet."
            },
        );
        now.logged = written.is_ok();
    }
    if now != was {
        note_change(p, now);
    }
}

/// Look at the saved face and act on what is found: one that was changed
/// turns face unlock off, one that is the person's is remembered. For
/// callers holding the vault's operation lock.
pub(super) fn examine(p: &AppPaths, audit: Option<&AuditLogger>) -> Result<Standing> {
    examine_within(p, audit, PATIENCE)
}

fn examine_within(
    p: &AppPaths,
    audit: Option<&AuditLogger>,
    patience: Duration,
) -> Result<Standing> {
    let seen = keyring::look(&keys(p)?, patience)?;
    let standing = judge(p, &seen);
    match &standing {
        Standing::Changed => turn_off(p, audit, !seen.passwords.is_empty()),
        Standing::Theirs(face) => {
            // Once the password lists several (see `learn_look`), only the
            // one there now.
            trust(p, &[&face.print]);
        }
        Standing::Unsure | Standing::Nothing => (),
    }
    Ok(standing)
}

/// What a check of the saved face found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceCheckup {
    /// Nothing to say: it's the person's, or nothing tells.
    Fine,
    /// See [`change`].
    Changed,
    /// It couldn't be looked at now: try again in a while.
    Later,
}

/// Check the saved face, whoever is or isn't at the computer. Never opens a
/// window. The keyring is read without the vault's lock, so a slow one never
/// keeps the folder password waiting; only what needs doing takes the lock,
/// after a second look.
pub fn check_now(p: &AppPaths, audit: Option<&AuditLogger>) -> FaceCheckup {
    let Ok(seen) = keys(p).and_then(|keys| keyring::look(&keys, PATIENCE)) else {
        return FaceCheckup::Later;
    };
    let marked = marker(p).is_file();
    match judge(p, &seen) {
        Standing::Nothing | Standing::Unsure => return FaceCheckup::Fine,
        Standing::Changed
            if seen.passwords.is_empty() && change(p).is_some_and(|c| c.cleared && c.logged) =>
        {
            return FaceCheckup::Changed
        }
        Standing::Theirs(face)
            if marked && !face.older && known(p, |k| k.faces == [face.print.as_str()]) =>
        {
            return FaceCheckup::Fine
        }
        Standing::Theirs(_) | Standing::Changed => (),
    }
    // Deleting the vault's folder, or opening it to others, must not keep
    // a swap from being noticed: made again if it can be, locked if it's there.
    let _ = private_tree(p);
    let Some(_lock) = operation_lock_now(p) else {
        return FaceCheckup::Later;
    };
    keyring::within(HOLDING, || check_holding(p, audit, seen.own))
}

/// The rest of [`check_now`], holding the vault's lock.
fn check_holding(p: &AppPaths, audit: Option<&AuditLogger>, own: bool) -> FaceCheckup {
    match examine_within(p, audit, HOLDING) {
        Err(_) => FaceCheckup::Later,
        Ok(Standing::Changed) => FaceCheckup::Changed,
        Ok(Standing::Theirs(face)) => {
            // Someone emptied Sauron's face folder, not the keyring.
            if face.value.is_some() {
                restore_marker(p, &face);
            }
            let anew = face.older && face.same_folders && own;
            if anew && !known(p, |k| k.kept_older) && tie_anew(p, &face).is_err() {
                known(p, |k| k.kept_older = true);
            }
            FaceCheckup::Fine
        }
        Ok(Standing::Unsure | Standing::Nothing) => FaceCheckup::Fine,
    }
}

/// Say again that a face is enrolled, when only that note is missing.
/// Returns whether it's there now.
pub(super) fn restore_marker(p: &AppPaths, face: &Face) -> bool {
    marker(p).is_file()
        || Record::decode(&face.profile)
            .is_some_and(|record| mark_enrolled(p, record.profile.engine).is_ok())
}

/// Save the password in the current form, which can tell a changed face
/// from changed folders. Quietly, and only where it's already saved.
fn tie_anew(p: &AppPaths, face: &Face) -> Result<()> {
    let (Some(value), Some(pass)) = (&face.value, face.pass()) else {
        return Ok(());
    };
    let vault = vault_key(p)?;
    // Not one still under a key from before the rename: unlocking moves it.
    if keyring::saved_quietly(vault).is_err() {
        return Ok(());
    }
    let folders = folders_print(p, &sorted_folders(p)?)?;
    let next = tied(&[&face.print], &folders, pass);
    keyring::store_quietly(vault, next.as_bytes(), Some(value.as_bytes()))
}

/// Whether there may be a saved face to check: one is enrolled, or Sauron's
/// own keyring is there.
pub fn worth_checking(p: &AppPaths) -> bool {
    use std::os::unix::ffi::OsStrExt;
    marker(p).is_file()
        || fs::read_dir(p.home_dir.join(KEYRINGS)).is_ok_and(|files| {
            files
                .flatten()
                .any(|file| is_own_file(file.file_name().as_bytes()))
        })
}

/// Where GNOME Keyring keeps its files, from the home folder.
const KEYRINGS: &str = ".local/share/keyrings";

/// Tells when Sauron's own keyring file is written, by anyone.
pub struct Watch {
    folder: PathBuf,
    fd: Option<std::os::fd::OwnedFd>,
}

impl Watch {
    pub fn new(p: &AppPaths) -> Self {
        Self {
            folder: p.home_dir.join(KEYRINGS),
            fd: None,
        }
    }

    #[cfg(test)]
    pub(super) fn fd_open(&self) -> bool {
        self.fd.is_some()
    }

    fn start(folder: &Path) -> Option<std::os::fd::OwnedFd> {
        use std::os::{fd::FromRawFd, unix::ffi::OsStrExt};
        let at = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
        // SAFETY: a new descriptor, owned from here on, and a valid C string.
        unsafe {
            let fd = libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK);
            if fd < 0 {
                return None;
            }
            let fd = std::os::fd::OwnedFd::from_raw_fd(fd);
            // GNOME Keyring writes a new file and renames it into place.
            let mask = libc::IN_MOVED_TO
                | libc::IN_CLOSE_WRITE
                | libc::IN_DELETE
                | libc::IN_ONLYDIR
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF;
            (libc::inotify_add_watch(fd.as_raw_fd(), at.as_ptr(), mask) >= 0).then_some(fd)
        }
    }

    /// Wait until the file was written, `limit` at most: true when it was.
    /// Also true once the folder can be watched (again), and after `limit`
    /// when it can't be (too many watches): what happened isn't known.
    pub fn wait(&mut self, limit: Duration) -> bool {
        let Some(fd) = &self.fd else {
            self.fd = Self::start(&self.folder);
            if self.fd.is_none() {
                std::thread::sleep(limit);
            }
            return self.fd.is_some() || self.folder.is_dir();
        };
        let mut ready = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let limit = libc::c_int::try_from(limit.as_millis()).unwrap_or(libc::c_int::MAX);
        // SAFETY: one valid pollfd, and a buffer of the length given.
        let read = unsafe {
            if libc::poll(&mut ready, 1, limit) <= 0 {
                return false;
            }
            let mut buffer = [0u8; 4096];
            let n = libc::read(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len());
            buffer[..usize::try_from(n).unwrap_or(0)].to_vec()
        };
        let mut written = false;
        let mut lost = false;
        for event in inotify::events(&read) {
            lost |= event.mask & (libc::IN_IGNORED | libc::IN_MOVE_SELF) != 0;
            written |= event.mask & libc::IN_Q_OVERFLOW != 0 || is_own_file(event.name);
        }
        if lost {
            self.fd = None;
        }
        written
    }
}

/// `Sauron.keyring`, or the name from before the rename; `_1` and so on
/// when there was one by that name already.
fn is_own_file(name: &[u8]) -> bool {
    name.ends_with(b".keyring") && (name.starts_with(b"Sauron") || name.starts_with(b"BeauCold"))
}
