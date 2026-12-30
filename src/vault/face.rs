//! Face matching gates this app's use of the desktop keyring. Other processes
//! with access to the user's unlocked keyring are outside that boundary.
//!
//! Everything runs in-process in Rust: IR camera capture, YuNet or SCRFD
//! detection, SFace or ArcFace fingerprints (crate::face) and the Secret
//! Service keyring.
use super::*;
use crate::face::{
    keyring, memory::GiveBack, models, npy, preview::Preview, session, valid_profile, Engine,
    Profile, Record, Reference,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard,
    },
    time::Duration,
};

mod guard;
pub use guard::{
    change, change_seen, check_now, trusted, worth_checking, Change, FaceCheckup, Watch,
    FACE_CHANGED, NOT_SURE,
};
use guard::{examine, folders_print, print, tied, Face, Standing};

/// What the camera does during setup and unlock. The app always uses
/// [`CAMERA`]; tests substitute their own to exercise the vault logic.
pub struct Eyes {
    /// Look at the person and return a new profile.
    pub enroll: fn(&AppPaths) -> Result<Profile>,
    /// Look at the person and succeed only for the given profile.
    pub verify: fn(&AppPaths, &Reference) -> std::result::Result<(), session::Refused>,
}

/// The infrared camera.
pub const CAMERA: Eyes = Eyes {
    enroll: camera_enroll,
    verify: camera_verify,
};

fn models_dir(p: &AppPaths) -> PathBuf {
    p.face_dir.join("models")
}

/// New profiles use the newest models. Every job that loads models gives
/// their memory back once they are dropped (see [`GiveBack`]): `_trim` is
/// declared first so it is dropped last.
fn camera_enroll(p: &AppPaths) -> Result<Profile> {
    let _trim = GiveBack;
    let models = models::load(&models_dir(p), Engine::NEWEST)?;
    session::enroll(&models)
}

/// A profile is checked with the models that made it. This is the face
/// check of unlocking, turning face unlock on and confirming it's you.
fn camera_verify(p: &AppPaths, reference: &Reference) -> std::result::Result<(), session::Refused> {
    let _trim = GiveBack;
    let models = models::load(&models_dir(p), reference.profile.engine)
        .map_err(session::Refused::before_looking)?;
    session::verify(&models, reference)
}

/// End the running camera job early; it fails with [`STOPPED`].
pub fn stop_looking() {
    session::stop();
}

/// Call before starting a camera job (see [`session::allow`]).
pub fn allow_looking() {
    session::allow();
}

/// What a job ended by [`stop_looking`] fails with.
pub const STOPPED: &str = session::STOPPED;

/// What a face that didn't match fails with.
pub const NO_MATCH: &str = session::NO_MATCH;

/// Whether the running unlock has recognised the person and is opening
/// their folders. Only for what the app shows: nothing is decided by it.
pub fn recognised() -> bool {
    RECOGNISED.load(Ordering::Relaxed)
}

static RECOGNISED: AtomicBool = AtomicBool::new(false);

/// Clears [`RECOGNISED`] however the unlock ends.
struct UnlockWhile;
impl Drop for UnlockWhile {
    fn drop(&mut self) {
        RECOGNISED.store(false, Ordering::Relaxed);
    }
}

/// Whether the infrared camera is there and switched on.
pub fn camera_on() -> bool {
    session::camera_present()
}

/// What to tell someone whose camera is switched off.
pub const CAMERA_OFF: &str = session::CAMERA_OFF;

/// Whether the running face check is waiting for a hidden camera.
pub fn camera_hidden() -> bool {
    session::camera_hidden()
}

/// What to tell someone whose camera is hidden.
pub const CAMERA_HIDDEN: &str = session::CAMERA_HIDDEN;

/// What the camera did in the last face check, for the bug report.
pub fn camera_trace() -> Option<String> {
    session::camera_trace()
}

/// Bytes of `engine`'s models downloaded so far, and in all.
pub fn download_progress(p: &AppPaths, engine: Engine) -> (u64, u64) {
    models::progress(&models_dir(p), engine)
}

/// Download and check the face models now, so later steps start at once.
pub fn prepare_models(p: &AppPaths, engine: Engine) -> Result<()> {
    // Checking means reading and hashing about 90 MB of model files.
    let _trim = GiveBack;
    models::load(&models_dir(p), engine)?;
    Ok(())
}

/// Stop a face model download running now; it says
/// [`models::CANCELLED`]. What arrived is kept for the next try.
pub fn cancel_download() {
    models::cancel();
}

/// Megabytes of `engine`'s models still to download (0 when ready).
pub fn download_mb(p: &AppPaths, engine: Engine) -> u64 {
    models::missing_mb(&models_dir(p), engine)
}

/// Where face profiles used to be saved, unencrypted. Only read to move an
/// existing profile into the keyring.
fn legacy_profile(p: &AppPaths) -> PathBuf {
    p.face_dir.join("face.npy")
}

/// A file saying a face is enrolled, so the interface can tell without
/// opening the keyring: empty for an SFace profile (and from earlier
/// versions), else the engine's tag. The profile itself is in the keyring.
fn marker(p: &AppPaths) -> PathBuf {
    p.face_dir.join("enrolled")
}

/// Where earlier versions kept how many of the profile's rows were learned
/// after near misses (the last ones). Now the count is in the keyring record
/// with the profile; this file is only read for a record from before, and
/// removed once a new record replaces it. Missing: none learned.
fn learned_file(p: &AppPaths) -> PathBuf {
    p.face_dir.join("learned")
}

/// Shown when enrolling over a face already enrolled.
const ALREADY_ENROLLED: &str =
    "A face is already enrolled. Choose Forget face before enrolling again.";

/// Shown when the learned count doesn't fit the profile.
const INCONSISTENT: &str = "Face unlock can't tell which looks you enrolled and which it learned, so it won't learn new ones. Forget face and enroll again to fix this.";

/// How many of the record's rows were learned. An error when that can't be
/// told or doesn't fit the profile: learning then stays off, rather than
/// treat learned looks as enrolled ones.
fn learned_of(p: &AppPaths, record: &Record) -> Result<usize> {
    let n = match record.learned {
        Some(n) => n,
        None => match fs::read_to_string(learned_file(p)) {
            Ok(text) => text
                .trim()
                .parse::<usize>()
                .map_err(|_| INCONSISTENT.to_string())?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(err(e)),
        },
    };
    let rows = record.profile.data.len() / record.profile.engine.width();
    if n > crate::face::MAX_LEARNED || n >= rows {
        return Err(INCONSISTENT.into());
    }
    Ok(n)
}

/// Failed face checks in a row before face unlock pauses. There is no
/// liveness test, so this is what limits someone trying photos at your desk.
pub const MAX_FAILURES: u32 = 5;
// Its "5" must match MAX_FAILURES.
pub const PAUSED: &str = "Face unlock is paused after 5 failed tries. Unlock with your folder password once to turn it back on.";

/// The count of failed face checks in a row, kept on disk so quitting and
/// restarting Sauron doesn't reset it.
fn failures_file(p: &AppPaths) -> PathBuf {
    p.face_dir.join("failures")
}

/// The count when it couldn't be written (a full home folder), by face
/// folder: it holds until Sauron ends.
static UNWRITTEN: Mutex<Vec<(PathBuf, u32)>> = Mutex::new(Vec::new());

fn unwritten() -> MutexGuard<'static, Vec<(PathBuf, u32)>> {
    UNWRITTEN.lock().unwrap_or_else(|e| e.into_inner())
}

fn failures(p: &AppPaths) -> u32 {
    let kept = unwritten();
    let kept = kept.iter().find(|(dir, _)| *dir == p.face_dir);
    failures_on_disk(p).max(kept.map_or(0, |(_, n)| *n))
}

fn count_failure(p: &AppPaths, n: u32) {
    let written = set_failures(p, n);
    let mut unwritten = unwritten();
    unwritten.retain(|(dir, _)| *dir != p.face_dir);
    if written.is_err() {
        unwritten.push((p.face_dir.clone(), n));
    }
}

fn failures_on_disk(p: &AppPaths) -> u32 {
    match fs::read_to_string(failures_file(p)) {
        Ok(text) => text.trim().parse().unwrap_or(MAX_FAILURES),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        // Can't tell: stay paused rather than allow unlimited tries.
        Err(_) => MAX_FAILURES,
    }
}

fn set_failures(p: &AppPaths, n: u32) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p.face_dir)
        .map_err(err)?;
    let temporary = p.face_dir.join(format!(".failures-{}", unique()));
    let mut file = private_file(&temporary)?;
    let written = file
        .write_all(n.to_string().as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&temporary, failures_file(p)));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.map_err(err)
}

/// Your folder password was used: face unlock may be tried again.
pub fn reset_failures(p: &AppPaths) {
    unwritten().retain(|(dir, _)| *dir != p.face_dir);
    let _ = fs::remove_file(failures_file(p));
}

pub fn enrolled(p: &AppPaths) -> bool {
    marker(p).is_file() || legacy_profile(p).is_file()
}

/// The enrolled profile was made with older models than new enrollments
/// use: enrolling again recognises the person better.
pub fn enrolled_with_old_models(p: &AppPaths) -> bool {
    if legacy_profile(p).is_file() {
        return true;
    }
    match fs::read_to_string(marker(p)) {
        Ok(tag) => Engine::from_tag(&tag) != Some(Engine::NEWEST),
        Err(_) => false,
    }
}

/// The models the enrolled face is checked with; the newest, which a new
/// face gets, when none is enrolled.
pub fn engine(p: &AppPaths) -> Engine {
    if legacy_profile(p).is_file() {
        return Engine::SFace;
    }
    fs::read_to_string(marker(p))
        .ok()
        .and_then(|tag| Engine::from_tag(&tag))
        .unwrap_or(Engine::NEWEST)
}

fn invalid() -> String {
    "Invalid face profile. Run forget and enroll again.".into()
}

/// Overwrite a file in place, first with random data and then zeros, each
/// pass flushed to the disk, before deleting it, so its contents don't linger
/// in the freed space. XFS and ext4 rewrite file data in place, so this
/// replaces it at the file system level. The disk underneath (an SSD, or a
/// disk image on a server) may still keep older copies; no program running
/// as you can reach those.
fn wipe(path: &Path) -> Result<()> {
    // Opened once, never through a link, and checked to be a plain file:
    // both passes then write to that same file.
    let mut file = match OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
    };
    let m = file.metadata().map_err(err)?;
    if !m.is_file() {
        return Err(format!("Not a regular file: {}", path.display()));
    }
    // Written in small blocks, so a big file doesn't need its size in memory.
    const BLOCK: usize = 64 * 1024;
    let len = m.len();
    let mut urandom = File::open("/dev/urandom").map_err(err)?;
    let mut block = vec![0u8; BLOCK];
    for random in [true, false] {
        io::Seek::seek(&mut file, io::SeekFrom::Start(0)).map_err(err)?;
        let mut left = len;
        while left > 0 {
            let n = usize::try_from(left).map_or(BLOCK, |l| l.min(BLOCK));
            if random {
                io::Read::read_exact(&mut urandom, &mut block[..n]).map_err(err)?;
            } else {
                block[..n].fill(0);
            }
            file.write_all(&block[..n]).map_err(err)?;
            left -= n as u64;
        }
        file.sync_all().map_err(err)?;
    }
    fs::remove_file(path).map_err(err)
}

/// Write the enrolled marker for a profile made by `engine`, refusing if
/// one is already there.
fn mark_enrolled(p: &AppPaths, engine: Engine) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p.face_dir)
        .map_err(err)?;
    private_file(&marker(p))
        .and_then(|mut f| {
            f.write_all(engine.tag().as_bytes())
                .and_then(|_| f.sync_all())
                .map_err(err)
        })
        .map_err(|e| {
            if marker(p).is_file() {
                ALREADY_ENROLLED.into()
            } else {
                e
            }
        })
}

/// Save a new profile record in the keyring where there was none, and
/// check it reads back the same (else none is left).
fn store_profile(p: &AppPaths, bytes: &[u8]) -> Result<()> {
    keyring::Access::Interactive.save_verified_profile(vault_key(p)?, bytes, None)
}

/// Shown when an old unencrypted profile file turns up while the keyring
/// holds a different face profile: the file is left as it is.
pub const LEGACY_CONFLICT: &str = "An old unencrypted face profile file was found, but a different face profile is already in the keyring, so the old file was left as it is. Forget face removes it.";

/// Say an SFace profile is enrolled, replacing a marker that says otherwise.
fn mark_sface(p: &AppPaths) -> Result<()> {
    if fs::read_to_string(marker(p)).is_ok_and(|tag| Engine::from_tag(&tag) == Some(Engine::SFace))
    {
        return Ok(());
    }
    if mark_enrolled(p, Engine::SFace).is_ok() {
        return Ok(());
    }
    let temporary = p.face_dir.join(format!(".enrolled-{}", unique()));
    let written = private_file(&temporary).and_then(|f| f.sync_all().map_err(err));
    match written.and_then(|_| fs::rename(&temporary, marker(p)).map_err(err)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&temporary);
            Err(e)
        }
    }
}

/// Move a profile saved by an earlier version from its unencrypted file into
/// the keyring, then wipe the file. Returns whether there was one.
///
/// Moved only when the keyring surely has no face profile (under any vault
/// key): an old file that came back (from a backup, say) never replaces
/// one. The same profile already there: the file is just wiped. A
/// different one: the file stays and [`LEGACY_CONFLICT`] is returned. A
/// keyring that can't say: nothing changes this time.
fn move_legacy_profile(p: &AppPaths, access: keyring::Access) -> Result<bool> {
    let path = legacy_profile(p);
    // Not through a link, and small: an old profile is a few hundred bytes.
    const LEGACY_MAX: u64 = 16 * 1024;
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(err(e)),
    };
    if !file.metadata().map_err(err)?.is_file() {
        return Err(invalid());
    }
    let mut raw = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(&file, LEGACY_MAX + 1), &mut raw).map_err(err)?;
    if raw.len() as u64 > LEGACY_MAX {
        return Err(invalid());
    }
    let bytes = Zeroizing::new(raw);
    if !npy::read_vector(&bytes).is_ok_and(|v| valid_profile(&v)) {
        return Err(invalid());
    }
    let vault = vault_key(p)?;
    let mut saved = Vec::new();
    for key in std::iter::once(vault.to_owned()).chain(legacy_vault_keys(p)) {
        match access.read_profile(&key) {
            Ok(found) => saved.push(found),
            Err(e) if e == keyring::NO_PROFILE => (),
            Err(e) => return Err(e),
        }
    }
    if saved.is_empty() {
        access.save_verified_profile(vault, &bytes, None)?;
    } else if saved.iter().any(|found| **found != **bytes) {
        return Err(LEGACY_CONFLICT.into());
    }
    mark_sface(p)?;
    wipe(&path)?;
    Ok(true)
}

/// Secure a face profile left unencrypted by an earlier version. Run at
/// start; returns whether a profile was moved.
pub fn secure_legacy_profile(p: &AppPaths) -> Result<bool> {
    if !legacy_profile(p).is_file() {
        return Ok(false);
    }
    let _lock = operation_lock(p)?;
    move_legacy_profile(p, keyring::Access::Background)
}

/// The enrolled profile's bytes, from the keyring (migrating a profile saved
/// under a pre-rename vault key like `~/.local/share/beaucold/vault` or
/// `~/.local/share/screenguard/vault` to the current key).
fn profile_bytes(p: &AppPaths) -> Result<Zeroizing<Vec<u8>>> {
    match move_legacy_profile(p, keyring::Access::Interactive) {
        // The keyring's own profile stays the one used.
        Err(e) if e == LEGACY_CONFLICT => (),
        other => {
            other?;
        }
    }
    if !marker(p).is_file() {
        return Err(keyring::NO_PROFILE.into());
    }
    let vault = vault_key(p)?;
    match keyring::read_profile(vault) {
        Err(e) if e == keyring::NO_PROFILE => {
            for old in legacy_vault_keys(p) {
                if let Ok(found) = keyring::read_profile(&old) {
                    store_profile(p, &found)?;
                    let _ = keyring::forget_profile(&old);
                    return Ok(found);
                }
            }
            Err(e)
        }
        other => other,
    }
}

/// The saved profile, checked the way the Python version checked it, as a
/// face check uses it: learned looks that no longer meet the anchor floor
/// left out, and when the learned count can't be told, as many rows as
/// could have been learned treated as learned (see [`Reference::from_record`]).
fn reference_of(p: &AppPaths, profile: &[u8]) -> Result<Reference> {
    let record = Record::decode(profile).ok_or_else(invalid)?;
    let learned = learned_of(p, &record).ok();
    Ok(Reference::from_record(&record, learned))
}

#[cfg(test)]
fn reference(p: &AppPaths) -> Result<Reference> {
    reference_of(p, &profile_bytes(p)?)
}

/// Save a new profile in the keyring, never replacing an enrolled one.
fn save_profile(p: &AppPaths, profile: &Profile) -> Result<()> {
    if enrolled(p) {
        return Err(ALREADY_ENROLLED.into());
    }
    if !profile.valid() {
        return Err(invalid());
    }
    let record = Record {
        profile: profile.clone(),
        learned: Some(0),
    };
    let bytes = Zeroizing::new(record.encode());
    // This run's own: from here on it's the face to expect.
    guard::trust(p, &[&print(&bytes)]);
    let saved = store_profile(p, &bytes).and_then(|_| {
        mark_enrolled(p, profile.engine).inspect_err(|_| {
            let _ = vault_key(p).map(keyring::forget_profile);
        })
    });
    if let Err(e) = saved {
        guard::trust(p, &[]);
        return Err(e);
    }
    drop_unused_models(p);
    Ok(())
}

/// Remove the old YuNet and SFace models (39 MB) once the enrolled profile
/// is an ArcFace one: nothing else uses them, and they download again if
/// ever needed. Run after enrolling and at start, so a profile enrolled by
/// an earlier version frees them too. Nothing goes while an old unencrypted
/// profile file is still there (it is an SFace profile, still to be moved
/// into the keyring), or when the marker can't be read. Downloads in
/// progress (`.download-*-partial`) stay, so they carry on where they were.
pub fn drop_unused_models(p: &AppPaths) {
    if legacy_profile(p).exists() {
        return;
    }
    let Ok(tag) = fs::read_to_string(marker(p)) else {
        return;
    };
    if Engine::from_tag(&tag) != Some(Engine::ArcFace) {
        return;
    }
    for file in models::files(Engine::SFace) {
        let _ = fs::remove_file(models_dir(p).join(file));
    }
}

pub fn enroll(p: &AppPaths) -> Result<()> {
    enroll_with(p, &CAMERA)
}

pub fn enroll_with(p: &AppPaths, eyes: &Eyes) -> Result<()> {
    let _lock = operation_lock(p)?;
    if enrolled(p) {
        return Err(ALREADY_ENROLLED.into());
    }
    clear_leftovers(p)?;
    let profile = (eyes.enroll)(p)?;
    save_profile(p, &profile)
}

/// Nothing says a face is enrolled, but the keyring may still hold one with
/// a password: the note in Sauron's face folder was deleted. A new face is
/// never saved beside a password tied to another one. The person's own face
/// is simply enrolled again; anything else loses its password first.
fn clear_leftovers(p: &AppPaths) -> Result<()> {
    if change(p).is_some() {
        return Err(FACE_CHANGED.into());
    }
    // Saving the new face needs the keyring open anyway.
    keyring::unlock_login()?;
    match examine(p, None) {
        Ok(Standing::Changed) => Err(FACE_CHANGED.into()),
        Ok(Standing::Theirs(face)) if face.value.is_some() && guard::restore_marker(p, &face) => {
            Err(ALREADY_ENROLLED.into())
        }
        Ok(Standing::Nothing) => Ok(()),
        Ok(Standing::Theirs(_) | Standing::Unsure) => keyring_forget(p),
        // There is no login keyring yet, so nothing in it.
        Err(e) if e == keyring::LOCKED && !keyring::login_locked() => Ok(()),
        Err(e) => Err(e),
    }
}

/// The keyring value for face unlock: the binding, a line break, then the
/// folder password.
fn saved_value(bound: String, pass: &str) -> Zeroizing<String> {
    let mut value = Zeroizing::new(bound);
    value.push('\n');
    value.push_str(pass);
    value
}

/// A missing saved password, said as "face unlock isn't on yet".
fn password_not_saved(e: String) -> String {
    if e == keyring::NOT_SET_UP {
        PASSWORD_NOT_SAVED.to_string()
    } else {
        e
    }
}

/// Check a folder password against every encrypted folder, without
/// changing them: each folder's key is re-wrapped in a throwaway copy, which
/// only works with the right password. This even checks unlocked folders.
pub(super) fn check_password(p: &AppPaths, dirs: &[PathBuf], pass: &str) -> Result<()> {
    if !password_shape_ok(pass) {
        return Err("Enter your current directory password.".into());
    }
    let program = gocryptfs_path(p)?;
    for path in dirs {
        let work = Temp::new(&p.vault_dir)?;
        overlay::rewrap_copy(p, path, &program, &work.0, pass, pass)?;
    }
    Ok(())
}

/// Removing face unlock needs the folder password, so someone at your
/// unlocked desk can't remove your face (and later get theirs accepted).
/// With no encrypted folders there is nothing to protect yet.
pub(super) fn authorize(p: &AppPaths, pass: &str) -> Result<()> {
    let folders = if p.vault_dir.try_exists().map_err(err)? {
        overlay::folders(p)?
    } else {
        Vec::new()
    };
    if folders.is_empty() {
        return Ok(());
    }
    check_password(p, &directories(p)?, pass).map_err(|e| {
        if e.contains("password") || e.contains("Password") {
            e
        } else {
            format!("Your folder password is needed to change face unlock. {e}")
        }
    })
}

/// Forget the enrolled face and the saved password. Needs the folder
/// password when encrypted folders exist.
pub fn forget_face(p: &AppPaths, pass: &str) -> Result<()> {
    let _lock = operation_lock(p)?;
    authorize(p, pass)?;
    forget_face_unchecked(p)
}

/// Set the locked login keyring aside, for someone who no longer knows its
/// password, and start face unlock over ([`reset_face`]), whose secrets it
/// guarded. GNOME makes a new one at the next login, with the login password.
/// The old one is only renamed, never deleted or changed: other programs'
/// saved passwords are in it, and its old password still opens it. Returns
/// where it is. Needs the folder password when encrypted folders exist.
pub fn reset_login_keyring(p: &AppPaths, pass: &str) -> Result<PathBuf> {
    {
        let _lock = operation_lock(p)?;
        authorize(p, pass)?;
    }
    if !keyring::login_locked() {
        return Err("Your login keyring isn't locked, so it doesn't need a reset.".into());
    }
    let aside = set_login_keyring_aside(p, keyring::login_locked)?;
    reset_face(p, pass).map_err(|e| {
        format!("Your login keyring was reset (the old one is {}), but face unlock wasn't: {e} Log out and back in, then choose Reset face unlock in the face unlock settings.", aside.display())
    })?;
    Ok(aside)
}

/// Rename the login keyring's file, and check with `locked` that the keyring
/// service noticed. If it didn't, that file isn't the locked keyring: it goes
/// back.
fn set_login_keyring_aside(p: &AppPaths, locked: impl Fn() -> bool) -> Result<PathBuf> {
    let dir = p.home_dir.join(".local/share/keyrings");
    let file = dir.join("login.keyring");
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return Err(format!(
            "Couldn't find your login keyring at {}. Nothing was changed.",
            file.display()
        ));
    }
    // Not ending in ".keyring", or GNOME would list it as one more keyring.
    let aside = dir.join(format!("login.keyring.sauron-backup-{}", local_time()));
    move_new(&file, &aside)
        .map_err(|e| format!("Couldn't set your login keyring aside: {e}. Nothing was changed."))?;
    for wait in [0, 100, 300, 600, 1000] {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        if !locked() {
            return Ok(aside);
        }
    }
    move_new(&aside, &file).map_err(|e| {
        format!(
            "The keyring didn't reset, and its file couldn't be put back ({e}). It's at {}.",
            aside.display()
        )
    })?;
    Err("Your desktop still uses the old keyring, so it was left as it is.".into())
}

/// Now, as `20261222-201530` in local time, for a file name.
fn local_time() -> String {
    // SAFETY: plain calls filling a zeroed struct this function owns.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        t
    };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}

/// Start face unlock over without opening the keyring, for when it can't be
/// opened: after the login keyring was reset, [`forget_face`] fails and
/// enrolling again is refused. Deletes Sauron's own keyring and what says a
/// face is enrolled. Needs the folder password when encrypted folders exist.
pub fn reset_face(p: &AppPaths, pass: &str) -> Result<()> {
    let _lock = operation_lock(p)?;
    authorize(p, pass)?;
    // The keyring first: if that fails, face unlock still says it's set up
    // and this can be tried again.
    let mut vaults = vec![vault_key(p)?.to_owned()];
    vaults.extend(legacy_vault_keys(p));
    keyring::reset(&vaults)?;
    wipe(&legacy_profile(p)).map_err(|e| format!("Could not remove the face profile: {e}"))?;
    let _ = fs::remove_file(learned_file(p));
    guard::clear_change(p)?;
    match fs::remove_file(marker(p)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(format!("Could not remove the face profile: {e}"))
        }
        _ => {
            forget_look();
            Ok(())
        }
    }
}

/// The password goes first: stopped in between, a password without its face
/// would look like someone took the face. What says a face is enrolled goes
/// last, so a try that failed can be made again.
fn forget_face_unchecked(p: &AppPaths) -> Result<()> {
    keyring_forget(p).map_err(|e| {
        format!("Your face is still saved, because its saved password couldn't be removed. Try again. {e}")
    })?;
    wipe(&legacy_profile(p)).map_err(|e| format!("Could not remove the face profile: {e}"))?;
    keyring::forget_profile(vault_key(p)?)
        .map_err(|e| format!("Could not remove the face profile from the keyring: {e}"))?;
    for old in legacy_vault_keys(p) {
        keyring::forget_profile(&old)
            .map_err(|e| format!("Could not remove the face profile from the keyring: {e}"))?;
    }
    let _ = fs::remove_file(learned_file(p));
    guard::clear_change(p)?;
    match fs::remove_file(marker(p)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(format!("Could not remove the face profile: {e}"))
        }
        _ => Ok(()),
    }
}

/// The face as the keyring holds it, once it's surely the person's. Moves
/// one saved by an earlier version first.
fn own_face(p: &AppPaths, audit: Option<&AuditLogger>) -> Result<Option<Face>> {
    profile_bytes(p).map_err(|e| {
        if e == keyring::NO_PROFILE {
            "Set up your face profile in Settings first.".to_string()
        } else {
            e
        }
    })?;
    match examine(p, audit)? {
        Standing::Theirs(face) => Ok(Some(face)),
        Standing::Changed => Err(FACE_CHANGED.into()),
        Standing::Unsure | Standing::Nothing => Ok(None),
    }
}

/// What earlier versions tied the saved password to.
#[cfg(test)]
fn binding(p: &AppPaths, dirs: &[PathBuf]) -> Result<String> {
    guard::both_print(p, &profile_bytes(p)?, dirs)
}

pub(super) fn directories(p: &AppPaths) -> Result<Vec<PathBuf>> {
    let mut dirs = overlay::folders(p)?;
    if dirs.is_empty() || legacy_count(p)? != 0 {
        return Err("Set up gocryptfs directory encryption first.".into());
    }
    dirs.sort();
    Ok(dirs)
}

/// Keyring items are looked up by the vault folder, as before.
pub(super) fn vault_key(p: &AppPaths) -> Result<&str> {
    p.vault_dir
        .to_str()
        .ok_or_else(|| "The vault folder name is not valid text.".to_string())
}

/// Shown when the face is enrolled but setup stopped before the folder
/// password was saved, so there is nothing for face unlock to hand over.
pub const PASSWORD_NOT_SAVED: &str = "Your face is enrolled, but face unlock isn't on yet: your folder password hasn't been saved. Choose Finish setup and enter it once.";

/// Shown when the login keyring is locked: face unlock needs it, and using it
/// would open the desktop's own password dialog. Typically the login password
/// changed and the keyring still has the old one.
pub const KEYRING_LOCKED: &str = "Face unlock isn't available because your login keyring is locked. This can happen after an intra password change. Enter your folder password instead.";

/// Open the login keyring for face unlock, in the desktop's own dialog. Only
/// when the person asked for that. [`KEYRING_LOCKED`] when they cancel.
pub fn unlock_keyring() -> Result<()> {
    keyring::unlock_login().map_err(|e| {
        if e == keyring::LOCKED {
            KEYRING_LOCKED.into()
        } else {
            e
        }
    })
}

/// Keyring keys used before the Sauron rename (newest first: BeauCold, then
/// ScreenGuard), skipping any that match the current `p.vault_dir`.
fn legacy_vault_keys(p: &AppPaths) -> Vec<String> {
    [
        p.home_dir.join(".local/share/beaucold/vault"),
        p.home_dir.join(".local/share/screenguard/vault"),
    ]
    .into_iter()
    .filter(|old| *old != p.vault_dir)
    .filter_map(|old| old.to_str().map(str::to_owned))
    .collect()
}

/// The saved password, moving one saved before the rename to the current key.
fn keyring_read(p: &AppPaths) -> Result<Zeroizing<String>> {
    let vault = vault_key(p)?;
    let mut bytes = match keyring::read(vault) {
        Err(e) if e == keyring::NOT_SET_UP => {
            let mut migrated = None;
            for old in legacy_vault_keys(p) {
                if let Ok(found) = keyring::read(&old) {
                    // The old copy goes only once the new one reads back.
                    keyring::store_verified(vault, &found, None)?;
                    let _ = keyring::forget(&old);
                    migrated = Some(found);
                    break;
                }
            }
            migrated.ok_or(e)?
        }
        other => other?,
    };
    String::from_utf8(std::mem::take(&mut *bytes))
        .map(Zeroizing::new)
        .map_err(|e| {
            Zeroizing::new(e.into_bytes());
            "Invalid keyring entry.".to_string()
        })
}

/// Whether face unlock is on: a folder password is saved for it. Never
/// opens a window; [`KEYRING_LOCKED`] when the login keyring is locked.
pub fn password_saved(p: &AppPaths) -> Result<bool> {
    let mut keys = vec![vault_key(p)?.to_string()];
    keys.extend(legacy_vault_keys(p));
    for key in keys {
        match keyring::saved_quietly(&key) {
            Ok(()) => return Ok(true),
            Err(e) if e == keyring::NOT_SET_UP => (),
            Err(e) if e == keyring::LOCKED => return Err(KEYRING_LOCKED.into()),
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// Whether a password is saved, under the current or a pre-rename key.
fn keyring_saved(p: &AppPaths) -> Result<()> {
    match keyring::saved(vault_key(p)?) {
        Err(e) if e == keyring::NOT_SET_UP => {
            if legacy_vault_keys(p)
                .iter()
                .any(|old| keyring::saved(old).is_ok())
            {
                Ok(())
            } else {
                Err(e)
            }
        }
        other => other,
    }
}

/// [`keyring_forget`], without ever opening the desktop's own dialog.
fn keyring_forget_quietly(p: &AppPaths) -> Result<()> {
    keyring::forget_quietly(vault_key(p)?)?;
    for old in legacy_vault_keys(p) {
        keyring::forget_quietly(&old)?;
    }
    Ok(())
}

fn keyring_forget(p: &AppPaths) -> Result<()> {
    keyring::forget(vault_key(p)?)?;
    for old in legacy_vault_keys(p) {
        keyring::forget(&old)?;
    }
    Ok(())
}

pub fn enable(p: &AppPaths, pass: &str) -> Result<()> {
    enable_with(p, pass, &CAMERA)
}

pub fn enable_with(p: &AppPaths, pass: &str, eyes: &Eyes) -> Result<()> {
    let _lock = operation_lock(p)?;
    let dirs = directories(p)?;
    if !password_shape_ok(pass) {
        return Err("Enter your current directory password.".into());
    }
    check_password(p, &dirs, pass)?;
    let folders = folders_print(p, &dirs)?;
    // The password is only ever tied to a face Sauron can vouch for: the
    // camera alone would also accept you with someone else's face added.
    let face = own_face(p, None)?.ok_or(NOT_SURE)?;
    (eyes.verify)(p, &reference_of(p, &face.profile)?).map_err(|refused| refused.message)?;
    let after = own_face(p, None)?.ok_or(NOT_SURE)?;
    if after.print != face.print || folders_print(p, &dirs)? != folders {
        return Err("The face profile or directories changed. Retry setup.".into());
    }
    let value = tied(&[&face.print], &folders, pass);
    keyring::store(vault_key(p)?, value.as_bytes())?;
    // The password was just checked, as a pause after failed tries asks:
    // the new setup starts afresh.
    reset_failures(p);
    Ok(())
}

/// Forget the saved password (face unlock stops working). Needs the folder
/// password when encrypted folders exist.
pub fn forget(p: &AppPaths, pass: &str) -> Result<()> {
    let _lock = operation_lock(p)?;
    authorize(p, pass)?;
    keyring_forget(p)
}

/// Clear face unlock's saved password without asking: for erasing or
/// removing the vault, where the folders it opens are gone anyway. Nobody
/// asked for the keyring, so it never opens the desktop's dialog.
pub(crate) fn forget_unchecked(p: &AppPaths) -> Result<()> {
    let _lock = operation_lock(p)?;
    keyring_forget_quietly(p)
}

/// After the folder password changed, the saved keyring entry holds the old
/// one: remove it so face unlock asks to be enabled again with the new password.
pub fn forget_after_password_change(p: &AppPaths) -> Result<()> {
    forget_unchecked(p)
}

/// How long after a failed face check typing the folder password still
/// counts as "that might have been me".
const LEARN_WITHIN: Duration = Duration::from_secs(120);

/// How long "Was this you?" waits for an answer, from the near miss.
const ANSWER_WITHIN: Duration = Duration::from_secs(300);

/// A near miss the folder password made worth asking about, waiting for
/// the person to say it was them. Kept in memory only; the fingerprint is
/// wiped when it goes.
struct Asking {
    miss: session::Miss,
    /// SHA-256 of the saved keyring value the typed password matched:
    /// learning goes ahead only while that same value is saved.
    saved: Zeroizing<[u8; 32]>,
}

static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

fn asking() -> MutexGuard<'static, Option<Asking>> {
    ASKING.lock().unwrap_or_else(|e| e.into_inner())
}

fn digest(value: &str) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(Sha256::digest(value.as_bytes()).into())
}

/// What learning a near miss's look would change.
struct Lesson {
    /// The face as it is saved now, with the password tied to it.
    face: Face,
    /// The record with the look added.
    next: Record,
}

/// The lesson in a near miss, if it may be learned now: face unlock is on
/// and tied to the saved profile and folders, the miss was made by the
/// profile's models, the learned count fits, and the look is close enough
/// to the faces you enrolled (see [`Profile::learn_anchored`]).
fn lesson(p: &AppPaths, miss: &session::Miss) -> Result<Option<Lesson>> {
    if !enrolled(p) || change(p).is_some() {
        return Ok(None);
    }
    let Standing::Theirs(face) = examine(p, None)? else {
        return Ok(None);
    };
    if face.value.is_none() || !face.same_folders {
        return Ok(None);
    }
    let record = Record::decode(&face.profile).ok_or_else(invalid)?;
    if record.profile.engine != miss.engine {
        return Ok(None);
    }
    let learned = learned_of(p, &record)?;
    let mut profile = record.profile;
    let width = profile.engine.width();
    let enrolled_rows = profile.data.len() / width - learned;
    // Close enough to the faces you enrolled, never just to a look learned
    // before; and only a few learned looks, the oldest replaced.
    if !profile.learn_anchored(&miss.fingerprint, enrolled_rows) || !profile.valid() {
        return Ok(None);
    }
    let learned = Some(profile.data.len() / width - enrolled_rows);
    Ok(Some(Lesson {
        face,
        next: Record { profile, learned },
    }))
}

/// The folder password just opened the folders. If a face check failed
/// shortly before and was probably the owner looking different (several
/// pictures as close to the enrolled face as [`Engine::anchor_floor`]), and the password is the one face unlock has
/// saved, keep that near miss to ask "Was this you?". Nothing is learned
/// until the answer is yes ([`learn_look`]). Returns whether to ask.
#[cfg(test)]
pub(super) fn ask_after_password(p: &AppPaths, pass: &str) -> Result<bool> {
    let _lock = operation_lock(p)?;
    ask_after_password_locked(p, pass)
}

/// [`ask_after_password`] for a caller already holding the vault's
/// operation lock (unlocking holds it; taking it again would wait on itself).
pub(super) fn ask_after_password_locked(p: &AppPaths, pass: &str) -> Result<bool> {
    *asking() = None;
    let Some(miss) = session::take_miss(LEARN_WITHIN) else {
        return Ok(false);
    };
    let Some(lesson) = lesson(p, &miss)? else {
        return Ok(false);
    };
    // Only when face unlock is on with this very password.
    let (Some(value), Some(saved)) = (&lesson.face.value, lesson.face.pass()) else {
        return Ok(false);
    };
    if saved != pass {
        return Ok(false);
    }
    *asking() = Some(Asking {
        miss,
        saved: digest(value),
    });
    Ok(true)
}

/// Whether "Was this you?" is waiting for an answer.
pub fn look_to_confirm() -> bool {
    asking()
        .as_ref()
        .is_some_and(|a| a.miss.fresh(ANSWER_WITHIN))
}

/// The picture the camera took of the look "Was this you?" asks about, if
/// that question is waiting. Only ever in memory.
pub fn look_picture() -> Option<Preview> {
    asking()
        .as_ref()
        .filter(|a| a.miss.fresh(ANSWER_WITHIN))
        .and_then(|a| a.miss.picture.clone())
}

/// Forget the near miss and any question about it, wiping the face data:
/// the answer was no, the screen locked, the unlock was cancelled, or
/// Sauron is quitting.
pub fn forget_look() {
    session::forget_miss();
    *asking() = None;
}

/// Drop a near miss, or a question, gone stale: too old, or the computer
/// slept since. Run on the app's regular tick.
pub fn expire_looks() {
    session::expire_miss(LEARN_WITHIN);
    let mut asking = asking();
    if asking
        .as_ref()
        .is_some_and(|a| !a.miss.fresh(ANSWER_WITHIN))
    {
        *asking = None;
    }
}

/// The answer to "Was this you?" was yes: add that look to the profile, so
/// face unlock keeps up with glasses, beards and lighting. The saved
/// password is tied to the profile, so it is re-tied; that only happens
/// while it is still the one the typed password matched. On any failure
/// the profile and saved password are put back as they were. Returns
/// whether a look was learned.
///
/// The password first says that both the old and the new profile are the
/// person's, so stopping anywhere in between (a crash, a logout) never looks
/// like someone changed the face.
pub fn learn_look(p: &AppPaths) -> Result<bool> {
    // Loads no models, but ends a face job like the others do.
    let _trim = GiveBack;
    let _lock = operation_lock(p)?;
    let Some(asked) = asking().take() else {
        return Ok(false);
    };
    if !asked.miss.fresh(ANSWER_WITHIN) {
        return Ok(false);
    }
    // Moves what an earlier version saved under another key.
    profile_bytes(p)?;
    if let Err(e) = keyring_read(p) {
        return if e == keyring::NOT_SET_UP {
            Ok(false)
        } else {
            Err(e)
        };
    }
    let Some(Lesson { face, next }) = lesson(p, &asked.miss)? else {
        return Ok(false);
    };
    let (Some(value), Some(pass)) = (&face.value, face.pass()) else {
        return Ok(false);
    };
    if digest(value) != asked.saved {
        return Ok(false);
    }
    let vault = vault_key(p)?;
    let next = Zeroizing::new(next.encode());
    let new = print(&next);
    let folders = folders_print(p, &directories(p)?)?;
    let either = tied(&[&face.print, &new], &folders, pass);
    keyring::store_verified(vault, either.as_bytes(), Some(value.as_bytes()))?;
    guard::trust(p, &[&face.print, &new]);
    if let Err(e) =
        keyring::Access::Interactive.save_verified_profile(vault, &next, Some(&face.profile))
    {
        // Both stay the person's unless the old one is surely back.
        if keyring::read_profile(vault).is_ok_and(|now| *now == *face.profile) {
            guard::trust(p, &[&face.print]);
            let _ = keyring::store_verified(vault, value.as_bytes(), Some(either.as_bytes()));
        }
        return Err(e);
    }
    guard::trust(p, &[&new]);
    // Failing here leaves the face from before accepted too: also theirs.
    let only = tied(&[&new], &folders, pass);
    let _ = keyring::store_verified(vault, only.as_bytes(), Some(either.as_bytes()));
    // The count is in the record now: a count file from before is stale.
    let _ = fs::remove_file(learned_file(p));
    Ok(true)
}

/// Update the saved face-unlock keyring binding after the encrypted folder set
/// changes using a verified `pass`, so face unlock keeps working without
/// re-enabling. Does nothing when no face is enrolled or no password is saved,
/// nor for a face something else changed: the app says that itself.
pub(super) fn rebind_if_saved(p: &AppPaths, pass: &str) -> Result<bool> {
    if !enrolled(p) || change(p).is_some() {
        return Ok(false);
    }
    // Nobody asked for the keyring: no dialog of the desktop's.
    if keyring::login_locked() {
        return Err(KEYRING_LOCKED.into());
    }
    let _lock = operation_lock(p)?;
    let dirs = directories(p)?;
    match keyring_saved(p) {
        Ok(()) => (),
        Err(e) if e == keyring::NOT_SET_UP => return Ok(false),
        Err(e) => return Err(e),
    }
    let existing = match keyring_read(p) {
        Ok(v) => v,
        Err(e) if e == keyring::NOT_SET_UP => return Ok(false),
        Err(e) => return Err(e),
    };
    let Some((_, saved_pass)) = existing.split_once('\n') else {
        return Ok(false);
    };
    if saved_pass != pass {
        return Ok(false);
    }
    let face = match own_face(p, None) {
        Err(e) if e == FACE_CHANGED => return Ok(false),
        face => face?.ok_or("it isn't certain that the saved face is still yours")?,
    };
    let value = tied(&[&face.print], &folders_print(p, &dirs)?, pass);
    keyring::store(vault_key(p)?, value.as_bytes())?;
    Ok(true)
}

/// Look for the enrolled face, counting failed checks: after
/// [`MAX_FAILURES`] in a row, face checks pause until the folder password is
/// used. Only a check that compared a face counts: a camera that is off,
/// hidden or busy, or models that can't be downloaded or loaded, say what
/// went wrong instead.
fn check_face(p: &AppPaths, audit: Option<&AuditLogger>, eyes: &Eyes, face: &Face) -> Result<()> {
    if failures(p) >= MAX_FAILURES {
        return Err(PAUSED.into());
    }
    if let Err(refused) = (eyes.verify)(p, &reference_of(p, &face.profile)?) {
        let e = refused.message;
        if !refused.compared {
            return Err(e);
        }
        let n = failures(p).saturating_add(1);
        count_failure(p, n);
        if let Some(logger) = audit {
            let _ = logger.log_event(
                "FACE_UNLOCK_FAILED",
                &format!("Face check failed ({n} in a row): {e}"),
            );
        }
        return Err(if n >= MAX_FAILURES {
            format!("{e} {PAUSED}")
        } else {
            e
        });
    }
    reset_failures(p);
    Ok(())
}

/// Confirm it's you with your face instead of the folder password, for
/// things that only need to know who is at the computer (opening the
/// detailed log). Shares face unlock's limit on failed tries.
pub fn confirm_owner(p: &AppPaths, audit: Option<&AuditLogger>) -> Result<()> {
    confirm_owner_with(p, audit, &CAMERA)
}

pub fn confirm_owner_with(p: &AppPaths, audit: Option<&AuditLogger>, eyes: &Eyes) -> Result<()> {
    let _lock = operation_lock(p)?;
    if !enrolled(p) {
        return Err(keyring::NO_PROFILE.into());
    }
    // Only a face set up with the folder password counts: enrolling alone
    // needs no password, so anyone at the unlocked desktop could do it.
    keyring_saved(p).map_err(password_not_saved)?;
    let face = own_face(p, audit)?.ok_or(PASSWORD_NOT_SAVED)?;
    if !face.same_folders {
        return Err(PASSWORD_NOT_SAVED.into());
    }
    let checked = check_face(p, audit, eyes, &face);
    // This check only opens the detailed log: it must never teach face
    // unlock a look, even if the folder password comes next.
    session::forget_miss();
    checked?;
    // The same face as before the camera looked.
    match own_face(p, audit)? {
        Some(after) if after.print == face.print && after.same_folders => Ok(()),
        _ => Err(PASSWORD_NOT_SAVED.into()),
    }
}

/// Unlock every encrypted folder, or only those in `only`, once the face
/// matches.
pub fn unlock(
    p: &AppPaths,
    audit: Option<&AuditLogger>,
    only: Option<&[PathBuf]>,
) -> Result<VaultOutcome> {
    unlock_with(p, audit, &CAMERA, only)
}

pub fn unlock_with(
    p: &AppPaths,
    audit: Option<&AuditLogger>,
    eyes: &Eyes,
    only: Option<&[PathBuf]>,
) -> Result<VaultOutcome> {
    let _lock = operation_lock(p)?;
    let _clear = UnlockWhile;
    if failures(p) >= MAX_FAILURES {
        return Err(PAUSED.into());
    }
    // Everything below reads the keyring. Locked, that would open the
    // desktop's password dialog, which doesn't take the folder password.
    if keyring::login_locked() {
        return Err(KEYRING_LOCKED.into());
    }
    directories(p)?;
    // Before the camera: whether the face is still the person's, and a
    // password is saved for it and these folders.
    const AGAIN: &str = "The face profile, directory set or password changed. Set up face unlock again in Settings.";
    let face = own_face(p, audit)?;
    keyring_saved(p).map_err(password_not_saved)?;
    let face = face.filter(|f| f.same_folders).ok_or(AGAIN)?;
    check_face(p, audit, eyes, &face)?;
    RECOGNISED.store(true, Ordering::Relaxed);
    // Moves a password an earlier version saved elsewhere, now that the
    // person is here.
    keyring_read(p).map_err(password_not_saved)?;
    // And after it, for the very same face.
    let after = own_face(p, audit)?
        .filter(|after| after.print == face.print && after.same_folders)
        .ok_or(AGAIN)?;
    let pass = after.pass().ok_or(PASSWORD_NOT_SAVED)?;
    let warnings = overlay::unlock(p, pass, only)?;
    let mut outcome = VaultOutcome {
        decrypted: true,
        warnings,
        ..Default::default()
    };
    audit_best_effort(
        audit,
        &mut outcome,
        "VAULT_UNLOCKED",
        &super::opened_note(only, " using face unlock"),
    );
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    mod changed;

    type Checked = std::result::Result<(), session::Refused>;

    fn paths(label: &str) -> AppPaths {
        let home = std::env::temp_dir().join(format!("bc-face-{label}-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        AppPaths::from_home(home)
    }

    fn unit(i: usize) -> Profile {
        let mut data = vec![0f32; 128];
        data[i] = 1.;
        Profile {
            engine: Engine::SFace,
            data,
        }
    }

    #[test]
    fn a_face_check_confirms_the_owner_and_shares_the_failure_limit() {
        // Confirming forgets the near miss other tests remember.
        let _turn = one_at_a_time();
        fn matches(_: &AppPaths, _: &Reference) -> Checked {
            Ok(())
        }
        fn refuses(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused {
                message: session::NO_MATCH.into(),
                compared: true,
            })
        }
        fn hidden(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused::before_looking(session::CAMERA_HIDDEN))
        }
        let seen = Eyes {
            enroll: |_| Ok(unit(1)),
            verify: matches,
        };
        let stranger = Eyes {
            enroll: |_| Ok(unit(2)),
            verify: refuses,
        };
        let covered = Eyes {
            enroll: |_| Ok(unit(2)),
            verify: hidden,
        };
        // Problems met before any face was compared: the camera busy in
        // another app, or the models can't be downloaded or loaded.
        fn busy(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused::before_looking(session::CAMERA_SILENT))
        }
        fn offline(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused::before_looking(
                "Could not download w600k_r50.onnx: Could not resolve host",
            ))
        }
        // Covered after faces were compared: that try counts.
        fn covered_late(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused {
                message: session::CAMERA_STILL_HIDDEN.into(),
                compared: true,
            })
        }
        let p = paths("confirm");
        // No face enrolled: nothing to confirm with.
        assert!(confirm_owner_with(&p, None, &seen).is_err());
        save_profile(&p, &unit(1)).unwrap();
        // Enrolled, but never confirmed with the folder password: refused.
        assert_eq!(
            confirm_owner_with(&p, None, &seen).unwrap_err(),
            PASSWORD_NOT_SAVED
        );
        let mut value = binding(&p, &[]).unwrap();
        value.push_str("\nsecret");
        keyring::store(vault_key(&p).unwrap(), value.as_bytes()).unwrap();
        confirm_owner_with(&p, None, &seen).unwrap();
        // A hidden or busy camera, or missing models, isn't a failed try,
        // and says what went wrong.
        for _ in 0..MAX_FAILURES {
            assert!(confirm_owner_with(&p, None, &covered).is_err());
            let e = confirm_owner_with(
                &p,
                None,
                &Eyes {
                    verify: busy,
                    ..seen
                },
            )
            .unwrap_err();
            assert_eq!(e, session::CAMERA_SILENT);
            let e = confirm_owner_with(
                &p,
                None,
                &Eyes {
                    verify: offline,
                    ..seen
                },
            )
            .unwrap_err();
            assert!(e.starts_with("Could not download"), "{e}");
        }
        assert_eq!(failures(&p), 0);
        confirm_owner_with(&p, None, &seen).unwrap();
        // Hiding the camera once faces were compared still uses up a try.
        assert!(confirm_owner_with(
            &p,
            None,
            &Eyes {
                verify: covered_late,
                ..seen
            }
        )
        .is_err());
        assert_eq!(failures(&p), 1);
        reset_failures(&p);
        // Strangers use up the same tries as face unlock; then even the
        // right face waits for the folder password.
        for _ in 0..MAX_FAILURES {
            assert!(confirm_owner_with(&p, None, &stranger).is_err());
        }
        assert_eq!(confirm_owner_with(&p, None, &seen).unwrap_err(), PAUSED);
        reset_failures(&p);
        confirm_owner_with(&p, None, &seen).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn a_strange_face_is_counted_when_the_count_cannot_be_written() {
        use std::os::unix::fs::PermissionsExt;
        fn stranger(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused {
                message: session::NO_MATCH.into(),
                compared: true,
            })
        }
        let p = paths("full-home");
        save_profile(&p, &unit(1)).unwrap();
        let mut value = binding(&p, &[]).unwrap();
        value.push_str("\nsecret");
        keyring::store(vault_key(&p).unwrap(), value.as_bytes()).unwrap();
        let eyes = |verify| Eyes {
            enroll: |_| Ok(unit(1)),
            verify,
        };
        let allow = |mode| {
            fs::set_permissions(&p.face_dir, fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(0o500);
        for n in 1..=MAX_FAILURES {
            let e = confirm_owner_with(&p, None, &eyes(stranger)).unwrap_err();
            assert!(e.starts_with(session::NO_MATCH), "{e}");
            assert_eq!(e.ends_with(PAUSED), n == MAX_FAILURES, "{e}");
        }
        let right = eyes(|_, _| Ok(()));
        assert_eq!(confirm_owner_with(&p, None, &right).unwrap_err(), PAUSED);
        allow(0o700);
        assert_eq!(confirm_owner_with(&p, None, &right).unwrap_err(), PAUSED);
        reset_failures(&p);
        confirm_owner_with(&p, None, &right).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn a_password_or_folder_change_never_asks_for_the_desktops_keyring() {
        let p = paths("quiet-forget");
        save_profile(&p, &unit(1)).unwrap();
        keyring::store(vault_key(&p).unwrap(), b"bound\nsecret").unwrap();
        keyring::fake::LOCKED.set(true);
        let forgot = forget_after_password_change(&p);
        let still_locked = keyring::fake::LOCKED.get();
        let rebound = rebind_if_saved(&p, "secret");
        let still_locked = keyring::fake::LOCKED.replace(false) && still_locked;
        assert!(still_locked, "it asked to unlock it");
        assert!(forgot.is_err());
        assert_eq!(rebound.unwrap_err(), KEYRING_LOCKED);
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn a_locked_login_keyring_stops_face_unlock_before_any_dialog_or_camera() {
        fn never(_: &AppPaths, _: &Reference) -> Checked {
            panic!("the camera was used")
        }
        let eyes = Eyes {
            enroll: |_| Ok(unit(1)),
            verify: never,
        };
        let p = paths("keyring-locked");
        save_profile(&p, &unit(1)).unwrap();
        keyring::store(vault_key(&p).unwrap(), b"bound\nsecret").unwrap();
        keyring::fake::LOCKED.set(true);
        let e = unlock_with(&p, None, &eyes, None).unwrap_err();
        assert_eq!(e, KEYRING_LOCKED);
        // An unlock dialog would have opened the test keyring.
        assert!(
            keyring::fake::LOCKED.get(),
            "it asked to unlock the keyring"
        );
        assert_eq!(failures(&p), 0, "not a failed face check");
        // Asked for on purpose: cancelled, it stays locked and says so.
        keyring::fake::CANCEL.set(true);
        assert_eq!(unlock_keyring().unwrap_err(), KEYRING_LOCKED);
        keyring::fake::CANCEL.set(false);
        unlock_keyring().unwrap();
        // Open: face unlock gets past the check (no folder is set up here).
        let e = unlock_with(&p, None, &eyes, None).unwrap_err();
        assert!(e.contains("Set up gocryptfs"), "{e}");
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn a_keyring_that_lost_its_password_is_a_dead_end_only_a_reset_clears() {
        let _turn = one_at_a_time();
        let p = paths("orphaned");
        let eyes = Eyes {
            enroll: |_| Ok(unit(2)),
            verify: |_, _| Ok(()),
        };
        save_profile(&p, &unit(1)).unwrap();
        keyring::fake::ORPHANED.set(true);
        // The dead end: neither forgetting nor enrolling again works.
        assert!(forget_face(&p, "").is_err());
        assert_eq!(enroll_with(&p, &eyes).unwrap_err(), ALREADY_ENROLLED);
        assert!(enrolled(&p));
        // The way out, without opening anything.
        keyring::fake::LOCKED.set(true);
        reset_face(&p, "").unwrap();
        assert!(
            keyring::fake::LOCKED.get(),
            "it asked to unlock the keyring"
        );
        assert!(!enrolled(&p));
        keyring::fake::LOCKED.set(false);
        assert!(keyring::read_profile(vault_key(&p).unwrap()).is_err());
        enroll_with(&p, &eyes).unwrap();
        assert_eq!(reference(&p).unwrap().profile, unit(2));
        // Nothing to reset is fine.
        reset_face(&p, "").unwrap();
        reset_face(&p, "").unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn resetting_face_unlock_needs_the_folder_password() {
        let p = paths("reset-password");
        save_profile(&p, &unit(1)).unwrap();
        // An encrypted folder, whose password can't be checked here.
        let folder = p.home_dir.join("Private");
        fs::create_dir(&folder).unwrap();
        let store = overlay::store(&p, &folder);
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("path"), folder.to_str().unwrap()).unwrap();
        for wrong in ["", "wrong"] {
            assert!(reset_face(&p, wrong).is_err());
            assert!(enrolled(&p), "still set up");
            assert!(keyring::read_profile(vault_key(&p).unwrap()).is_ok());
        }
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn profiles_live_in_the_keyring_never_on_disk_and_are_never_replaced() {
        let p = paths("save");
        save_profile(&p, &unit(3)).unwrap();
        // An SFace profile: older models than new enrollments use.
        assert!(enrolled_with_old_models(&p));
        assert!(enrolled(&p));
        assert_eq!(reference(&p).unwrap().profile, unit(3));
        // Only the empty, private marker is on disk; no face data.
        let files: Vec<_> = fs::read_dir(&p.face_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(files, ["enrolled"]);
        assert_eq!(fs::metadata(marker(&p)).unwrap().len(), 0);
        assert_eq!(fs::metadata(marker(&p)).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&p.face_dir).unwrap().mode() & 0o777, 0o700);
        let e = save_profile(&p, &unit(4)).unwrap_err();
        assert!(e.contains("already enrolled"), "{e}");
        assert_eq!(reference(&p).unwrap().profile, unit(3));
        forget_face(&p, "").unwrap(); // no encrypted folders: nothing to protect
        assert!(!enrolled(&p));
        assert!(reference(&p).is_err());
        assert!(keyring::read_profile(vault_key(&p).unwrap()).is_err());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn an_old_unencrypted_profile_moves_into_the_keyring_and_is_wiped() {
        let p = paths("legacy");
        fs::create_dir_all(&p.face_dir).unwrap();
        let old = unit(7).encode();
        fs::write(legacy_profile(&p), &old).unwrap();
        assert!(enrolled(&p));
        keyring::fake::LOCKED.set(true);
        assert_eq!(secure_legacy_profile(&p).unwrap_err(), keyring::LOCKED);
        assert!(keyring::fake::LOCKED.get());
        assert_eq!(fs::read(legacy_profile(&p)).unwrap(), old);
        keyring::fake::LOCKED.set(false);
        assert!(secure_legacy_profile(&p).unwrap());
        assert!(!legacy_profile(&p).exists(), "the old file is gone");
        assert!(marker(&p).is_file() && enrolled(&p));
        // The same bytes, so a password saved against the old file still binds.
        assert_eq!(*keyring::read_profile(vault_key(&p).unwrap()).unwrap(), old);
        assert_eq!(reference(&p).unwrap().profile, unit(7));
        assert!(!secure_legacy_profile(&p).unwrap(), "nothing left to move");
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn wiping_overwrites_before_deleting() {
        let p = paths("wipe");
        fs::create_dir_all(&p.face_dir).unwrap();
        let path = p.face_dir.join("secret");
        fs::write(&path, b"face data").unwrap();
        // Keep a second name for the same file to see its contents afterwards.
        let witness = p.face_dir.join("witness");
        fs::hard_link(&path, &witness).unwrap();
        wipe(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read(&witness).unwrap(), [0; 9]);
        wipe(&path).unwrap(); // already gone: fine
                              // A symlink is never followed: refusing beats wiping something else.
        std::os::unix::fs::symlink(&witness, &path).unwrap();
        assert!(wipe(&path).is_err());
        assert_eq!(fs::read(&witness).unwrap(), [0; 9]);
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn invalid_profiles_are_refused() {
        let p = paths("invalid");
        fs::create_dir_all(&p.face_dir).unwrap();
        fs::write(legacy_profile(&p), npy::encode_vector(&[0.5; 128])).unwrap();
        let e = reference(&p).unwrap_err();
        assert!(e.contains("Invalid face profile"), "{e}");
        // An invalid old file is left alone rather than half-moved.
        assert!(legacy_profile(&p).exists() && !marker(&p).exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn swapping_the_profile_breaks_the_password_binding() {
        let p = paths("binding");
        save_profile(&p, &unit(1)).unwrap();
        let before = binding(&p, &[]).unwrap();
        // Someone with keyring access replaces the profile with another face.
        keyring::store_profile(vault_key(&p).unwrap(), &unit(2).encode()).unwrap();
        assert_ne!(binding(&p, &[]).unwrap(), before);
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn enrolling_uses_the_eyes_and_refuses_a_second_face() {
        fn fixed(_: &AppPaths) -> Result<Profile> {
            let mut data = vec![0f32; 512 * 2];
            data[0] = 1.;
            data[513] = 1.;
            Ok(Profile {
                engine: Engine::ArcFace,
                data,
            })
        }
        fn never(_: &AppPaths, _: &Reference) -> Checked {
            Err(session::Refused::before_looking("unused"))
        }
        let eyes = Eyes {
            enroll: fixed,
            verify: never,
        };
        let p = paths("enroll");
        assert!(!enrolled_with_old_models(&p));
        // The old models, left from before.
        fs::create_dir_all(models_dir(&p)).unwrap();
        for file in models::files(Engine::SFace) {
            fs::write(models_dir(&p).join(file), b"old").unwrap();
        }
        enroll_with(&p, &eyes).unwrap();
        for file in models::files(Engine::SFace) {
            assert!(!models_dir(&p).join(file).exists(), "{file} kept");
        }
        let saved = reference(&p).unwrap().profile;
        assert_eq!((saved.engine, saved.data.len()), (Engine::ArcFace, 1024));
        // The marker says which models made it; nothing else is on disk.
        assert_eq!(fs::read_to_string(marker(&p)).unwrap(), "arcface-r50");
        assert!(!enrolled_with_old_models(&p));
        assert!(enroll_with(&p, &eyes)
            .unwrap_err()
            .contains("already enrolled"));
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    /// The login keyring's file is only renamed, and goes back when the
    /// keyring service doesn't let go of it.
    #[test]
    fn the_login_keyring_is_set_aside_never_deleted() {
        let p = paths("keyring-aside");
        let dir = p.home_dir.join(".local/share/keyrings");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("login.keyring");
        let e = set_login_keyring_aside(&p, || false).unwrap_err();
        assert!(e.contains("Nothing was changed"), "{e}");
        fs::write(&file, b"old").unwrap();
        // Still locked after the rename: put back.
        assert!(set_login_keyring_aside(&p, || true).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let aside = set_login_keyring_aside(&p, || file.exists()).unwrap();
        assert_eq!(fs::read(&aside).unwrap(), b"old");
        assert!(!file.exists());
        assert_ne!(aside.extension().unwrap(), "keyring");
        // An open keyring is never touched.
        fs::write(&file, b"open").unwrap();
        assert!(reset_login_keyring(&p, "")
            .unwrap_err()
            .contains("isn't locked"));
        assert_eq!(fs::read(&file).unwrap(), b"open");
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn migrates_beaucold_keyring_profile_and_password_after_rename() {
        let p = paths("beaucold-rename");
        fs::create_dir_all(&p.face_dir).unwrap();
        mark_enrolled(&p, Engine::SFace).unwrap();

        let old_vault = p
            .home_dir
            .join(".local/share/beaucold/vault")
            .to_str()
            .unwrap()
            .to_owned();
        let vec_bytes = unit(3).encode();
        keyring::store_profile(&old_vault, &vec_bytes).unwrap();
        keyring::store(&old_vault, b"bound\nsecret-pass").unwrap();

        // Reading the profile & saved password seamlessly migrates from beaucold -> sauron.
        assert_eq!(reference(&p).unwrap().profile, unit(3));
        assert!(keyring::read_profile(vault_key(&p).unwrap()).is_ok());
        assert!(keyring::read_profile(&old_vault).is_err());

        assert!(keyring_saved(&p).is_ok());
        assert_eq!(&*keyring_read(&p).unwrap(), "bound\nsecret-pass");
        assert!(keyring::read(vault_key(&p).unwrap()).is_ok());
        assert!(keyring::read(&old_vault).is_err());

        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    /// Tests touching the remembered near miss and the question about it
    /// (both global) take turns.
    static LOOKS: Mutex<()> = Mutex::new(());

    fn one_at_a_time() -> MutexGuard<'static, ()> {
        LOOKS.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn arc(at: usize) -> Profile {
        let mut data = vec![0f32; 512];
        data[at] = 1.;
        Profile {
            engine: Engine::ArcFace,
            data,
        }
    }

    /// A different look of the face `arc(0)` (0.6 from it).
    fn near() -> Vec<f32> {
        let mut v = vec![0f32; 512];
        v[0] = 0.6;
        v[1] = 0.8;
        v
    }

    fn miss_now(engine: Engine, look: Vec<f32>) {
        session::remember_miss(session::Miss::new(engine, 0.35, Zeroizing::new(look)));
    }

    /// A near miss `ago`, with the computer asleep for `slept` of it.
    fn miss_back(ago: Duration, slept: Duration) -> session::Miss {
        session::Miss {
            at: std::time::Instant::now() - (ago - slept),
            // Clamped: a runner just started may have been up for less.
            booted: session::since_boot().saturating_sub(ago),
            engine: Engine::ArcFace,
            score: 0.35,
            fingerprint: Zeroizing::new(near()),
            picture: None,
        }
    }

    fn matches(_: &AppPaths, _: &Reference) -> Checked {
        Ok(())
    }

    const SEEN: Eyes = Eyes {
        enroll: |_| Ok(unit(1)),
        verify: matches,
    };

    /// An enrolled ArcFace profile record, saved as `record`, and one
    /// encrypted folder. Face unlock isn't turned on yet (see [`tie`]).
    fn learner(label: &str, record: &[u8]) -> AppPaths {
        let p = paths(label);
        private_tree(&p).unwrap();
        store_profile(&p, record).unwrap();
        mark_enrolled(&p, Engine::ArcFace).unwrap();
        let alpha = p.home_dir.join("Alpha");
        fs::create_dir_all(&alpha).unwrap();
        let store = overlay::store(&p, &alpha);
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("path"), alpha.as_os_str().as_bytes()).unwrap();
        fs::write(store.join("mount-id"), b"1:1").unwrap();
        fs::write(store.join("cipher/gocryptfs.conf"), b"conf").unwrap();
        p
    }

    /// Turn face unlock on with `pass`.
    fn tie(p: &AppPaths, pass: &str) {
        let value = saved_value(binding(p, &directories(p).unwrap()).unwrap(), pass);
        keyring::store(vault_key(p).unwrap(), value.as_bytes()).unwrap();
    }

    fn rows(p: &AppPaths) -> usize {
        saved_record(p).profile.data.len() / 512
    }

    fn saved_record(p: &AppPaths) -> Record {
        Record::decode(&keyring::read_profile(vault_key(p).unwrap()).unwrap()).unwrap()
    }

    #[test]
    fn a_near_miss_is_learned_only_once_you_say_it_was_you() {
        let _turn = one_at_a_time();
        let fresh = Record {
            profile: arc(0),
            learned: Some(0),
        };
        let p = learner("learn", &fresh.encode());

        // Face unlock not turned on yet: nothing to learn for.
        miss_now(Engine::ArcFace, near());
        assert!(!ask_after_password(&p, "secret").unwrap());
        tie(&p, "secret");
        // No failed check just before: nothing to ask about.
        assert!(!ask_after_password(&p, "secret").unwrap());
        // Too long ago, a suspend since, another password, or the old
        // models: nothing to ask about.
        session::remember_miss(miss_back(Duration::from_secs(300), Duration::ZERO));
        assert!(!ask_after_password(&p, "secret").unwrap());
        session::remember_miss(miss_back(Duration::from_secs(61), Duration::from_secs(60)));
        assert!(!ask_after_password(&p, "secret").unwrap());
        miss_now(Engine::ArcFace, near());
        assert!(!ask_after_password(&p, "other").unwrap());
        miss_now(Engine::SFace, near());
        assert!(!ask_after_password(&p, "secret").unwrap());
        assert!(!look_to_confirm());

        // Right after a near miss, with the saved password: asked, showing
        // the picture the camera took, but nothing learned before the answer.
        let picture = Preview {
            size: 1,
            rgba: vec![9, 9, 9, 255],
        };
        session::remember_miss(
            session::Miss::new(Engine::ArcFace, 0.6, Zeroizing::new(near()))
                .with_picture(Some(picture.clone())),
        );
        assert!(ask_after_password(&p, "secret").unwrap());
        assert!(look_to_confirm());
        assert_eq!(look_picture(), Some(picture));
        assert!(!session::has_miss());
        assert_eq!(rows(&p), 1);
        // No: forgotten with its picture, nothing learned.
        forget_look();
        assert!(!look_to_confirm());
        assert_eq!(look_picture(), None);
        assert!(!learn_look(&p).unwrap());
        assert_eq!(rows(&p), 1);

        // Yes: learned, with the count in the same record, and the saved
        // password tied to the new profile, so face unlock works.
        miss_now(Engine::ArcFace, near());
        assert!(ask_after_password(&p, "secret").unwrap());
        assert!(learn_look(&p).unwrap());
        assert_eq!(rows(&p), 2);
        assert_eq!(saved_record(&p).learned, Some(1));
        confirm_owner_with(&p, None, &SEEN).unwrap();
        // The question is used up.
        assert!(!look_to_confirm());
        assert!(!learn_look(&p).unwrap());

        // A question left waiting goes when the computer slept, or on the
        // tick once stale; a near miss too.
        *asking() = Some(Asking {
            miss: miss_back(Duration::from_secs(61), Duration::from_secs(60)),
            saved: digest("x"),
        });
        assert!(!look_to_confirm());
        expire_looks();
        assert!(asking().is_none());
        session::remember_miss(miss_back(Duration::from_secs(300), Duration::ZERO));
        expire_looks();
        assert!(!session::has_miss());
        miss_now(Engine::ArcFace, near());
        expire_looks();
        assert!(session::has_miss(), "a fresh one stays");
        forget_look();
        assert!(!session::has_miss());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn learning_leaves_everything_as_it_was_when_a_write_fails() {
        let _turn = one_at_a_time();
        let fresh = Record {
            profile: arc(0),
            learned: Some(0),
        };
        let p = learner("learn-fail", &fresh.encode());
        tie(&p, "secret");
        let vault = vault_key(&p).unwrap();
        let profile = keyring::read_profile(vault).unwrap();
        let value = keyring::read(vault).unwrap();
        // The writes in order: the new profile record, then the password
        // tied to it. Each fails once, with an error or silently.
        for (after, silently) in [(0, false), (0, true), (1, false), (1, true)] {
            miss_now(Engine::ArcFace, near());
            assert!(ask_after_password(&p, "secret").unwrap());
            keyring::fake::FAIL_SILENTLY.set(silently);
            keyring::fake::FAIL_AFTER.set(Some(after));
            assert!(
                learn_look(&p).is_err(),
                "write {after}, silently {silently}"
            );
            keyring::fake::FAIL_AFTER.set(None);
            keyring::fake::FAIL_SILENTLY.set(false);
            assert_eq!(*keyring::read_profile(vault).unwrap(), *profile);
            assert_eq!(*keyring::read(vault).unwrap(), *value);
            confirm_owner_with(&p, None, &SEEN).unwrap();
        }
        miss_now(Engine::ArcFace, near());
        assert!(ask_after_password(&p, "secret").unwrap());
        assert!(learn_look(&p).unwrap());
        assert_eq!(rows(&p), 2);
        confirm_owner_with(&p, None, &SEEN).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn the_old_models_go_once_the_profile_is_arcface() {
        let p = paths("old-models");
        let dir = models_dir(&p);
        fs::create_dir_all(&dir).unwrap();
        let old = models::files(Engine::SFace);
        let new = models::files(Engine::ArcFace);
        // A cut-off download of an old model: it carries on next time.
        let partial = dir.join(format!(".download-{}-partial", old[1]));
        for file in old.iter().chain(&new) {
            fs::write(dir.join(file), b"model").unwrap();
        }
        fs::write(&partial, b"part").unwrap();
        let old_kept = || old.iter().all(|f| dir.join(f).exists());
        // Nothing enrolled, an SFace profile, or a marker this version
        // can't read: nothing goes.
        drop_unused_models(&p);
        assert!(old_kept());
        for tag in [&b""[..], b"other-engine"] {
            fs::write(marker(&p), tag).unwrap();
            drop_unused_models(&p);
            assert!(old_kept());
        }
        // An ArcFace profile, but an old unencrypted SFace profile file is
        // still waiting to move into the keyring: it needs them.
        fs::write(marker(&p), b"arcface-r50\n").unwrap();
        fs::write(legacy_profile(&p), b"old profile").unwrap();
        drop_unused_models(&p);
        assert!(old_kept());
        // Once it's gone, so are the old models; the rest stays.
        fs::remove_file(legacy_profile(&p)).unwrap();
        drop_unused_models(&p);
        for file in old {
            assert!(!dir.join(file).exists(), "{file} kept");
        }
        for file in new {
            assert!(dir.join(file).exists(), "{file} removed");
        }
        assert!(partial.exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn an_old_learned_count_is_honoured_then_moved_into_the_record() {
        let _turn = one_at_a_time();
        // Saved by an earlier version: a bare profile, one enrolled row and
        // one learned, the count in its own file.
        let old = Profile {
            engine: Engine::ArcFace,
            data: [arc(0).data, arc(1).data].concat(),
        };
        let p = learner("learn-old", &old.encode());
        tie(&p, "secret");
        fs::write(learned_file(&p), b"1").unwrap();
        // A look close only to the learned row: that row is no anchor.
        let mut drift = vec![0f32; 512];
        drift[1] = 0.6;
        drift[2] = 0.8;
        miss_now(Engine::ArcFace, drift);
        assert!(!ask_after_password(&p, "secret").unwrap());
        // Close to the enrolled row: learned, the count now in the record.
        miss_now(Engine::ArcFace, near());
        assert!(ask_after_password(&p, "secret").unwrap());
        assert!(learn_look(&p).unwrap());
        assert_eq!(saved_record(&p).learned, Some(2));
        assert_eq!(rows(&p), 3);
        assert!(!learned_file(&p).exists());
        confirm_owner_with(&p, None, &SEEN).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();

        // A count that doesn't fit the profile, or can't be read: learning
        // refuses rather than guess.
        let q = learner("learn-bad", &old.encode());
        tie(&q, "secret");
        for count in [&b"2"[..], b"many"] {
            fs::write(learned_file(&q), count).unwrap();
            miss_now(Engine::ArcFace, near());
            assert_eq!(ask_after_password(&q, "secret").unwrap_err(), INCONSISTENT);
            assert!(!look_to_confirm());
        }
        assert_eq!(rows(&q), 2);
        fs::remove_dir_all(&q.home_dir).unwrap();
    }

    #[test]
    fn an_old_unencrypted_profile_never_replaces_one_in_the_keyring() {
        let old = unit(7).encode();
        let with_file = |label: &str| {
            let p = paths(label);
            fs::create_dir_all(&p.face_dir).unwrap();
            fs::write(legacy_profile(&p), &old).unwrap();
            p
        };
        // The same profile already in the keyring: the file is just wiped.
        let p = with_file("legacy-same");
        keyring::store_profile(vault_key(&p).unwrap(), &old).unwrap();
        assert!(secure_legacy_profile(&p).unwrap());
        assert!(!legacy_profile(&p).exists());
        assert_eq!(*keyring::read_profile(vault_key(&p).unwrap()).unwrap(), old);
        assert_eq!(reference(&p).unwrap().profile, unit(7));
        fs::remove_dir_all(&p.home_dir).unwrap();

        // A different one: the file stays, and the keyring's profile is the
        // one used.
        let p = paths("legacy-other");
        save_profile(&p, &unit(8)).unwrap();
        fs::write(legacy_profile(&p), &old).unwrap();
        assert_eq!(secure_legacy_profile(&p).unwrap_err(), LEGACY_CONFLICT);
        assert_eq!(fs::read(legacy_profile(&p)).unwrap(), old);
        assert_eq!(reference(&p).unwrap().profile, unit(8));
        fs::remove_dir_all(&p.home_dir).unwrap();

        // A profile under a pre-rename key counts too.
        let p = with_file("legacy-renamed");
        let renamed = legacy_vault_keys(&p).remove(0);
        keyring::store_profile(&renamed, &unit(9).encode()).unwrap();
        assert_eq!(secure_legacy_profile(&p).unwrap_err(), LEGACY_CONFLICT);
        assert!(legacy_profile(&p).exists());
        assert_eq!(*keyring::read_profile(&renamed).unwrap(), unit(9).encode());
        keyring::forget_profile(&renamed).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();

        // The keyring can't say (locked): nothing changes this time.
        let p = with_file("legacy-unclear");
        keyring::fake::LOCKED.set(true);
        assert_eq!(secure_legacy_profile(&p).unwrap_err(), keyring::LOCKED);
        keyring::fake::LOCKED.set(false);
        assert_eq!(fs::read(legacy_profile(&p)).unwrap(), old);
        assert!(!marker(&p).exists());

        // None anywhere, whatever the marker says: moved, and the marker
        // now says which models made it.
        mark_enrolled(&p, Engine::ArcFace).unwrap();
        assert!(secure_legacy_profile(&p).unwrap());
        assert!(!legacy_profile(&p).exists());
        assert_eq!(*keyring::read_profile(vault_key(&p).unwrap()).unwrap(), old);
        assert_eq!(
            Engine::from_tag(&fs::read_to_string(marker(&p)).unwrap()),
            Some(Engine::SFace)
        );
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn rebind_if_saved_updates_binding_and_forget_after_password_change_clears_secret() {
        // Confirming forgets the near miss other tests remember.
        let _turn = one_at_a_time();
        fn matches(_: &AppPaths, _: &Reference) -> Checked {
            Ok(())
        }
        let seen = Eyes {
            enroll: |_| Ok(unit(1)),
            verify: matches,
        };
        let p = paths("rebind");
        private_tree(&p).unwrap();
        save_profile(&p, &unit(1)).unwrap();

        let register = |dir: &Path, conf: &[u8]| {
            fs::create_dir_all(dir).unwrap();
            let s = overlay::store(&p, dir);
            fs::create_dir_all(s.join("cipher")).unwrap();
            fs::write(s.join("path"), dir.as_os_str().as_bytes()).unwrap();
            fs::write(s.join("mount-id"), b"1:1").unwrap();
            fs::write(s.join("cipher/gocryptfs.conf"), conf).unwrap();
            s
        };

        let alpha = p.home_dir.join("Alpha");
        let beta = p.home_dir.join("Beta");
        register(&alpha, b"conf-a");

        // No password saved yet: rebind is a safe no-op.
        assert!(!rebind_if_saved(&p, "secret").unwrap());

        // Save binding for [Alpha].
        let mut value = binding(&p, &directories(&p).unwrap()).unwrap();
        value.push_str("\nsecret");
        keyring::store(vault_key(&p).unwrap(), value.as_bytes()).unwrap();
        confirm_owner_with(&p, None, &seen).unwrap();

        // Adding Beta changes the folder set, breaking the old binding until re-bound.
        let beta_store = register(&beta, b"conf-b");
        assert_eq!(
            confirm_owner_with(&p, None, &seen).unwrap_err(),
            PASSWORD_NOT_SAVED
        );
        // A mismatched password never overwrites the keyring entry.
        assert!(!rebind_if_saved(&p, "wrong").unwrap());
        assert_eq!(
            confirm_owner_with(&p, None, &seen).unwrap_err(),
            PASSWORD_NOT_SAVED
        );
        // With the verified password, rebind updates the binding so face check succeeds again.
        assert!(rebind_if_saved(&p, "secret").unwrap());
        confirm_owner_with(&p, None, &seen).unwrap();

        // Removing Beta and re-binding keeps face check working for [Alpha].
        fs::remove_dir_all(&beta_store).unwrap();
        assert_eq!(
            confirm_owner_with(&p, None, &seen).unwrap_err(),
            PASSWORD_NOT_SAVED
        );
        assert!(rebind_if_saved(&p, "secret").unwrap());
        confirm_owner_with(&p, None, &seen).unwrap();

        // Password change forgets the saved face password while keeping the face profile enrolled.
        forget_after_password_change(&p).unwrap();
        assert!(enrolled(&p));
        assert_eq!(
            confirm_owner_with(&p, None, &seen).unwrap_err(),
            PASSWORD_NOT_SAVED
        );

        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    #[ignore = "requires gocryptfs and a usable /dev/fuse"]
    fn live_face_and_phone_follow_folder_set_changes() {
        struct LiveCleanup(PathBuf);
        impl Drop for LiveCleanup {
            fn drop(&mut self) {
                if let Ok(mounts) = fs::read_to_string("/proc/self/mountinfo") {
                    let mut ours: Vec<PathBuf> = mounts
                        .lines()
                        .filter_map(|line| line.split_ascii_whitespace().nth(4))
                        .map(|m| {
                            PathBuf::from(
                                m.replace("\\040", " ")
                                    .replace("\\011", "\t")
                                    .replace("\\012", "\n")
                                    .replace("\\134", "\\"),
                            )
                        })
                        .filter(|m| m.starts_with(&self.0))
                        .collect();
                    ours.sort_by_key(|m| std::cmp::Reverse(m.components().count()));
                    for m in ours {
                        let ok = Command::new("fusermount3")
                            .args(["-u", "--"])
                            .arg(&m)
                            .status()
                            .is_ok_and(|s| s.success());
                        if !ok {
                            let _ = Command::new("fusermount3")
                                .args(["-uz", "--"])
                                .arg(&m)
                                .status();
                        }
                    }
                }
                fn chmod_tree(dir: &Path) {
                    if let Ok(meta) = fs::symlink_metadata(dir) {
                        if meta.is_dir() {
                            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
                            if let Ok(rd) = fs::read_dir(dir) {
                                for e in rd.flatten() {
                                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                                        chmod_tree(&e.path());
                                    }
                                }
                            }
                        }
                    }
                }
                chmod_tree(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        fn matches(_: &AppPaths, _: &Reference) -> Checked {
            Ok(())
        }
        let seen = Eyes {
            enroll: |_| Ok(unit(4)),
            verify: matches,
        };

        let home = PathBuf::from("/tmp").join(format!("sg_live_face_phone_{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let _cleanup = LiveCleanup(home.clone());
        let mut p = AppPaths::from_home(home.clone());
        p.local_disk = home.join("goinfre");
        fs::create_dir(&p.local_disk).unwrap();

        let source = std::env::var_os("SAURON_TEST_GOCRYPTFS")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap())
                    .join(".local/share/sauron/bin/gocryptfs")
            });
        let bin = p.data_dir.join("bin");
        for dir in [
            home.join(".local"),
            home.join(".local/share"),
            p.data_dir.clone(),
            bin.clone(),
        ] {
            let _ = fs::create_dir(&dir);
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::copy(&source, bin.join("gocryptfs")).unwrap();
        fs::set_permissions(bin.join("gocryptfs"), fs::Permissions::from_mode(0o700)).unwrap();
        private_tree(&p).unwrap();

        let pw = |s: &str| Zeroizing::new(s.to_string());
        let (alpha, beta, gamma, share_dir) = (
            home.join("Alpha"),
            home.join("Beta"),
            home.join("Gamma"),
            home.join("Sauron-Share"),
        );
        for (d, txt) in [(&alpha, "a"), (&beta, "b"), (&gamma, "g")] {
            fs::create_dir(d).unwrap();
            fs::write(d.join("note"), txt).unwrap();
        }
        execute(
            &p,
            Mode::Encrypt,
            &[alpha.clone(), beta.clone()],
            pw("test"),
            None,
        )
        .unwrap();

        // Enable both face unlock (in-memory keyring) and phone unlock.
        enroll_with(&p, &seen).unwrap();
        enable_with(&p, "test", &seen).unwrap();
        let pair_phone = |pass: &str| {
            let salt = phone::new_salt().unwrap();
            phone::set_up(&p, pass, b"cred-1", salt, &[7u8; 32]).unwrap();
            assert!(phone::enrolled(&p));
        };
        pair_phone("test");
        assert!(
            unlock_with(&p, None, &seen, Some(std::slice::from_ref(&alpha)))
                .unwrap()
                .decrypted
        );
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();

        // 1. add_folders(Gamma): face re-binds and keeps working; phone record is deleted with notice.
        let out = add_folders(&p, std::slice::from_ref(&gamma), pw("test"), None, false).unwrap();
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("Folder set changed: pair your phone again in Settings")),
            "{:?}",
            out.warnings
        );
        assert!(!phone::enrolled(&p));
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();
        assert!(
            unlock_with(&p, None, &seen, Some(std::slice::from_ref(&gamma)))
                .unwrap()
                .decrypted
        );
        assert_eq!(fs::read(gamma.join("note")).unwrap(), b"g");
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();

        // 2. enroll_and_unlock_folder (Share): face re-binds; phone record deleted with notice.
        pair_phone("test");
        let out = enroll_and_unlock_folder(&p, &share_dir, pw("test"), None).unwrap();
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("Folder set changed: pair your phone again in Settings")),
            "{:?}",
            out.warnings
        );
        assert!(!phone::enrolled(&p));
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();
        assert!(
            unlock_with(&p, None, &seen, Some(std::slice::from_ref(&share_dir)))
                .unwrap()
                .decrypted
        );
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();

        // 3. remove_items(Gamma): face re-binds for remaining folders; phone record deleted with notice.
        pair_phone("test");
        let msg = remove_items(&p, std::slice::from_ref(&gamma), "test").unwrap();
        assert!(
            msg.contains("Folder set changed: pair your phone again in Settings"),
            "{msg}"
        );
        assert!(!phone::enrolled(&p));
        assert!(
            unlock_with(&p, None, &seen, Some(std::slice::from_ref(&alpha)))
                .unwrap()
                .decrypted
        );
        assert_eq!(fs::read(alpha.join("note")).unwrap(), b"a");
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();

        // 4. Remove all, stopped by a damaged file after the first folder:
        // the same for the one left.
        remove_items(&p, std::slice::from_ref(&share_dir), "test").unwrap();
        pair_phone("test");
        let order = overlay::registered(&p).unwrap();
        for e in fs::read_dir(overlay::store(&p, &order[1]).join("cipher")).unwrap() {
            let file = e.unwrap().path();
            if !file
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("gocryptfs.")
            {
                let mut bytes = fs::read(&file).unwrap();
                *bytes.last_mut().unwrap() ^= 0xff;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
                fs::write(&file, bytes).unwrap();
            }
        }
        let msg = remove_all(&p, "test").unwrap_err();
        assert!(
            msg.contains("1 of 2 folders were already restored"),
            "{msg}"
        );
        assert!(msg.contains("pair your phone again in Settings"), "{msg}");
        assert_eq!(overlay::registered(&p).unwrap(), order[1..]);
        assert!(!phone::enrolled(&p));
        assert!(unlock_with(&p, None, &seen, None).unwrap().decrypted);
        execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();

        // 5. Password change + forget_after_password_change clears face password.
        change_password(&p, "test", "newpass").unwrap();
        forget_after_password_change(&p).unwrap();
        assert!(enrolled(&p));
        assert_eq!(
            unlock_with(&p, None, &seen, None).unwrap_err(),
            PASSWORD_NOT_SAVED
        );
    }
}
