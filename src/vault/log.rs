//! The detailed log and its key in Sauron's keyring.
use super::*;
use crate::{face::keyring, manik};
use zeroize::Zeroize;

/// The private folder the log lives in (`~/.local/share/sauron`, mode 0700).
fn folder(p: &AppPaths) -> Result<&Path> {
    let dir = p.data_dir.as_path();
    match fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
    {
        Ok(()) => (),
        Err(e) => return Err(err(e)),
    }
    let m = fs::symlink_metadata(dir).map_err(err)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(format!(
            "{} must be private to you (mode 0700).",
            dir.display()
        ));
    }
    Ok(dir)
}

fn key_from(bytes: &[u8]) -> Result<manik::Key> {
    let array: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "The detailed log's key in the keyring is damaged.".to_string())?;
    Ok(Zeroizing::new(array))
}

/// Start this run's part of the log. The key comes from the keyring; the
/// first time, a new one is made and saved there. A log found without its
/// key can't be read any more: it is kept aside under another name, and the
/// note returned says so.
///
/// When the keyring can't be reached (locked, not running) this fails
/// instead of making a new key, which would orphan the existing log.
pub fn open(p: &AppPaths) -> Result<(manik::Writer, Option<String>)> {
    open_with_access(p, keyring::Access::Background)
}

/// Interactive access is reserved for the explicit Settings action.
pub fn open_with_access(
    p: &AppPaths,
    access: keyring::Access,
) -> Result<(manik::Writer, Option<String>)> {
    let dir = folder(p)?;
    let vault = face::vault_key(p)?;
    let (key, note) = match access.read_log_key(vault) {
        // The key is there, so a log was started: with no files left, it
        // was deleted while Sauron wasn't running. Say so in the new one.
        Ok(bytes) if !manik::exists(dir) => (
            key_from(&bytes)?,
            Some("The detailed log was deleted while Sauron wasn't running: everything recorded before is gone. A new log was started.".to_string()),
        ),
        Ok(bytes) => (key_from(&bytes)?, None),
        Err(e) if e == keyring::NO_LOG_KEY => {
            // The new key first, saved and read back; only then is the old
            // log set aside, so a keyring failure on the way leaves it as it
            // was (and says nothing untrue the next time).
            let key = manik::new_key().map_err(err)?;
            access.store_log_key(vault, key.as_ref())?;
            if *access.read_log_key(vault)? != key[..] {
                let _ = keyring::forget_log_key(vault);
                return Err("The keyring didn't keep the detailed log's key.".into());
            }
            let note = if manik::exists(dir) {
                let kept = match manik::set_aside(dir) {
                    Ok(kept) => kept,
                    Err(e) => {
                        // Without the old log moved, the new key would meet
                        // it next time: take the key back.
                        let _ = keyring::forget_log_key(vault);
                        return Err(err(e));
                    }
                };
                Some(format!(
                    "The detailed log's key was missing from the keyring, so the old log can't be read. It was kept as {kept} and a new log was started."
                ))
            } else {
                None
            };
            (key, note)
        }
        Err(e) => return Err(e),
    };
    let writer = manik::Writer::open(dir, &key).map_err(err)?;
    Ok((writer, note))
}

/// Read and check the whole log. Needs the folder password when encrypted
/// folders exist, so someone at your unlocked desk can't read it.
pub fn show(p: &AppPaths, pass: &str) -> Result<manik::Report> {
    {
        let _lock = operation_lock(p)?;
        require_vault(p)?;
        face::authorize(p, pass)?;
    }
    report(p)
}

/// Shown when there's no folder password to check yet.
pub const NEEDS_VAULT: &str = "Set up encrypted folders with a password to view the detailed log. It keeps recording meanwhile.";

/// Viewing needs a folder password, so encrypted folders must exist.
fn require_vault(p: &AppPaths) -> Result<()> {
    let set_up = p.vault_dir.try_exists().map_err(err)? && !overlay::registered(p)?.is_empty();
    if set_up {
        Ok(())
    } else {
        Err(NEEDS_VAULT.into())
    }
}

/// Read and check the whole log after a face check instead of the folder
/// password.
pub fn show_with_face(p: &AppPaths, audit: Option<&AuditLogger>) -> Result<manik::Report> {
    {
        let _lock = operation_lock(p)?;
        require_vault(p)?;
    }
    face::confirm_owner(p, audit)?;
    report(p)
}

/// Write the log as plain text, for reading in a text editor, into the
/// private folder in memory (`$XDG_RUNTIME_DIR/sauron`, mode 0700), and
/// return where. [`remove_exports`] deletes it when Sauron quits.
pub fn export_for_reading(report: &manik::Report) -> Result<PathBuf> {
    let dir = crate::instance::folder()?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("view-{stamp}.txt"));
    let _ = fs::remove_file(&path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(err)?;
    let mut text = Zeroizing::new(manik::render_text(report));
    let written = file.write_all(text.as_bytes()).map_err(err);
    text.zeroize();
    written?;
    Ok(path)
}

/// Delete the plain-text copies made for reading.
pub fn remove_exports() {
    let Ok(dir) = crate::instance::folder() else {
        return;
    };
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("view-") && name.ends_with(".txt") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn report(p: &AppPaths) -> Result<manik::Report> {
    let dir = folder(p)?;
    let key = key_from(&keyring::read_log_key(face::vault_key(p)?)?)?;
    let mut report = manik::read(dir, &key);
    if report.entries.is_empty() && report.problems.is_empty() && !manik::exists(dir) {
        report
            .problems
            .push("The detailed log is missing, although its key exists: it was deleted.".into());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_unlock_prompt_keeps_the_log_and_makes_no_key() {
        let home = std::env::temp_dir().join(format!("cancel-log-{}", unique()));
        let p = AppPaths::from_home(home.clone());
        fs::create_dir_all(&home).unwrap();
        let (mut writer, _) = open_with_access(&p, keyring::Access::Interactive).unwrap();
        writer.write("test", "kept").unwrap();
        drop(writer);
        let path = p.data_dir.join(manik::FILE);
        let before = fs::read(&path).unwrap();
        keyring::fake::LOCKED.set(true);
        keyring::fake::CANCEL.set(true);
        assert_eq!(
            open_with_access(&p, keyring::Access::Interactive)
                .err()
                .as_deref(),
            Some(keyring::LOCKED)
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "nothing set aside or rewritten"
        );
        keyring::fake::CANCEL.set(false);
        let (_, note) = open_with_access(&p, keyring::Access::Interactive).unwrap();
        assert!(note.is_none(), "the same key, the same log");
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn locked_startup_and_retries_preserve_the_log_until_explicit_unlock() {
        let home = std::env::temp_dir().join(format!("locked-log-{}", unique()));
        let p = AppPaths::from_home(home.clone());
        fs::create_dir_all(&home).unwrap();
        keyring::fake::LOCKED.set(true);
        assert_eq!(open(&p).err().as_deref(), Some(keyring::LOCKED));
        assert!(!manik::exists(&p.data_dir));
        let (mut writer, _) = open_with_access(&p, keyring::Access::Interactive).unwrap();
        writer.write("test", "before lock").unwrap();
        drop(writer);
        let path = p.data_dir.join(manik::FILE);
        let before = fs::read(&path).unwrap();
        keyring::fake::LOCKED.set(true);
        for _ in 0..2 {
            assert_eq!(open(&p).err().as_deref(), Some(keyring::LOCKED));
            assert!(keyring::fake::LOCKED.get());
            assert_eq!(fs::read(&path).unwrap(), before);
        }
        let (mut writer, note) = open_with_access(&p, keyring::Access::Interactive).unwrap();
        assert!(note.is_none());
        writer.write("test", "after unlock").unwrap();
        drop(writer);
        let entries = super::report(&p).unwrap();
        assert!(entries.problems.is_empty());
        assert_eq!(entries.entries.len(), 2);
        assert_eq!(entries.entries[0].detail, "before lock");
        assert_eq!(entries.entries[1].detail, "after unlock");
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_key_is_made_once_and_the_log_reads_back() {
        let home = std::env::temp_dir().join(format!("bc-log-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let p = AppPaths::from_home(home.clone());
        let (mut writer, note) = open(&p).unwrap();
        assert!(note.is_none());
        writer.write("test", "first run").unwrap();
        drop(writer);
        let (mut writer, note) = open(&p).unwrap();
        assert!(note.is_none(), "the same key is used again");
        writer.write("test", "second run").unwrap();
        // No encrypted folders: there's no password to check, so it stays shut.
        assert_eq!(show(&p, "").unwrap_err(), NEEDS_VAULT);
        let report = super::report(&p).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        let details: Vec<&str> = report.entries.iter().map(|e| e.detail.as_str()).collect();
        assert_eq!(details, ["first run", "second run"]);
        let raw = fs::read_to_string(p.data_dir.join(manik::FILE)).unwrap();
        assert!(!raw.contains("run"));
        assert_eq!(
            fs::metadata(p.data_dir.join(manik::FILE)).unwrap().mode() & 0o777,
            0o600
        );
        // A log whose key is lost is set aside, and a new one starts.
        keyring::forget_log_key(face::vault_key(&p).unwrap()).unwrap();
        let (_, note) = open(&p).unwrap();
        assert!(note.unwrap().contains("index.unreadable-"));
        fs::remove_dir_all(home).unwrap();
    }
}
