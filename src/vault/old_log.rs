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

/// A log whose key was lost, set aside as `index.unreadable-<time>.dat`.
fn set_aside(name: &str) -> bool {
    name.starts_with("index.unreadable-") && name.ends_with(".dat")
}

/// Delete the old detailed log: its key in the keyring first, then its
/// files, and the plain-text copies made for reading it. While the keyring
/// is locked the files stay, so the next start tries again. Returns whether
/// there was anything to delete.
pub fn remove_old_log(p: &AppPaths) -> Result<bool> {
    if let Ok(dir) = crate::instance::folder() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("view-") && name.ends_with(".txt") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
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
    if found.is_empty() {
        return Ok(false);
    }
    keyring::forget_log_key(face::vault_key(p)?)?;
    for path in found {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(err(e)),
            _ => (),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_log_and_its_key_go_but_only_once_the_keyring_is_open() {
        let home = std::env::temp_dir().join(format!("old-log-{}", unique()));
        let p = AppPaths::from_home(home.clone());
        fs::create_dir_all(&p.data_dir).unwrap();
        let vault = face::vault_key(&p).unwrap().to_owned();
        assert!(!remove_old_log(&p).unwrap(), "nothing there, nothing done");
        keyring::store_log_key(&vault, &[7; 32]).unwrap();
        for name in [
            "index.dat",
            "index.state",
            "index.unreadable-20260101-000000.dat",
        ] {
            fs::write(p.data_dir.join(name), "E 0 secret\n").unwrap();
        }
        fs::write(p.data_dir.join("audit.log"), "kept\n").unwrap();
        keyring::fake::LOCKED.set(true);
        assert_eq!(
            remove_old_log(&p).unwrap_err(),
            keyring::LOCKED,
            "never asks to unlock"
        );
        assert!(p.data_dir.join("index.dat").exists(), "kept for next time");
        keyring::fake::LOCKED.set(false);
        assert!(remove_old_log(&p).unwrap());
        assert!(!keyring::has_log_key(&vault));
        for name in [
            "index.dat",
            "index.state",
            "index.unreadable-20260101-000000.dat",
        ] {
            assert!(!p.data_dir.join(name).exists(), "{name}");
        }
        assert!(p.data_dir.join("audit.log").exists());
        fs::remove_dir_all(home).unwrap();
    }
}
