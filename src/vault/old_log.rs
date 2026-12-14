//! The encrypted detailed log of earlier versions, removed: audit.log keeps
//! the same entries. What it left behind is deleted once.
use super::*;
use crate::face::keyring;

/// Its files in Sauron's data folder, under their current and first names.
const FILES: [&str; 6] = [
    "index.dat",
    "index.old.dat",
    "index.state",
    "manik.txt",
    "manik.old.txt",
    "manik.head",
];

/// Left in the data folder once the files are gone but the key isn't yet,
/// so the next start still deletes the key.
const KEY_LEFT: &str = "manik.key-left";

/// A log whose key was lost, set aside as `index.unreadable-<time>.dat`.
fn set_aside(name: &str) -> bool {
    name.starts_with("index.unreadable-") && name.ends_with(".dat")
}

/// Delete the old detailed log: its files and the plain-text copies made
/// for reading it (in `runtime`, Sauron's runtime folder) first, then its
/// key in the keyring, only once every file is gone. A file that won't go,
/// or a locked keyring, keeps the key for the next start to try again.
/// Returns whether there was anything to delete.
pub fn remove_old_log(p: &AppPaths, runtime: Option<&Path>) -> Result<bool> {
    let dir = &p.data_dir;
    let mut found: Vec<PathBuf> = FILES
        .iter()
        .map(|name| dir.join(name))
        .filter(|path| path.symlink_metadata().is_ok())
        .collect();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if set_aside(&entry.file_name().to_string_lossy()) {
            found.push(entry.path());
        }
    }
    if let Some(runtime) = runtime {
        for entry in fs::read_dir(runtime).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("view-") && name.ends_with(".txt") {
                found.push(entry.path());
            }
        }
    }
    let key_left = dir.join(KEY_LEFT);
    if found.is_empty() && key_left.symlink_metadata().is_err() {
        return Ok(false);
    }
    if !found.is_empty() {
        fs::write(&key_left, "").map_err(err)?;
    }
    let mut failed = None;
    for path in found {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                failed.get_or_insert(format!("{}: {e}", path.display()));
            }
            _ => (),
        }
    }
    if let Some(e) = failed {
        return Err(e);
    }
    keyring::forget_log_key(face::vault_key(p)?)?;
    match fs::remove_file(&key_left) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(err(e)),
        _ => Ok(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 3] = [
        "index.dat",
        "index.state",
        "index.unreadable-20260101-000000.dat",
    ];

    /// A data folder and a runtime folder of its own, never the real ones.
    fn setup(tag: &str) -> (PathBuf, AppPaths, PathBuf, String) {
        let home = std::env::temp_dir().join(format!("old-log-{tag}-{}", unique()));
        let p = AppPaths::from_home(home.clone());
        fs::create_dir_all(&p.data_dir).unwrap();
        let runtime = home.join("runtime");
        fs::create_dir_all(&runtime).unwrap();
        let vault = face::vault_key(&p).unwrap().to_owned();
        (home, p, runtime, vault)
    }

    #[test]
    fn the_files_go_first_and_the_key_last_even_while_the_keyring_is_locked() {
        let (home, p, runtime, vault) = setup("order");
        assert!(
            !remove_old_log(&p, Some(&runtime)).unwrap(),
            "nothing there, nothing done"
        );
        keyring::store_log_key(&vault, &[7; 32]).unwrap();
        for name in NAMES {
            fs::write(p.data_dir.join(name), "E 0 secret\n").unwrap();
        }
        fs::write(p.data_dir.join("audit.log"), "kept\n").unwrap();
        fs::write(runtime.join("view-1.txt"), "secret\n").unwrap();
        fs::write(runtime.join("other.txt"), "kept\n").unwrap();
        keyring::fake::LOCKED.set(true);
        assert_eq!(
            remove_old_log(&p, Some(&runtime)).unwrap_err(),
            keyring::LOCKED,
            "never asks to unlock"
        );
        for name in NAMES {
            assert!(!p.data_dir.join(name).exists(), "{name}");
        }
        assert!(!runtime.join("view-1.txt").exists());
        keyring::fake::LOCKED.set(false);
        assert!(keyring::has_log_key(&vault), "kept for the next start");
        assert!(
            remove_old_log(&p, Some(&runtime)).unwrap(),
            "the key goes then"
        );
        assert!(!keyring::has_log_key(&vault));
        assert!(!remove_old_log(&p, Some(&runtime)).unwrap(), "only once");
        assert!(p.data_dir.join("audit.log").exists());
        assert!(runtime.join("other.txt").exists());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_file_that_wont_go_keeps_the_key() {
        let (home, p, runtime, vault) = setup("partial");
        keyring::store_log_key(&vault, &[7; 32]).unwrap();
        // A folder by a file's name: removing it as a file fails.
        fs::create_dir_all(p.data_dir.join("index.dat/stuck")).unwrap();
        fs::write(p.data_dir.join("index.state"), "E 0 secret\n").unwrap();
        assert!(remove_old_log(&p, Some(&runtime)).is_err());
        assert!(keyring::has_log_key(&vault), "kept while a file is left");
        assert!(!p.data_dir.join("index.state").exists(), "the others go");
        fs::remove_dir_all(p.data_dir.join("index.dat")).unwrap();
        assert!(remove_old_log(&p, Some(&runtime)).unwrap());
        assert!(!keyring::has_log_key(&vault));
        fs::remove_dir_all(home).unwrap();
    }
}
