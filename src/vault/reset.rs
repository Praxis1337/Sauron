//! Reset the vault: restore every folder with the password, or erase all
//! encrypted storage when the password is lost.
use super::*;

/// Every gocryptfs view Sauron mounted for this account (source tagged
/// `sg-…`): (mount point, tag).
pub(super) fn our_mounts() -> Result<Vec<(PathBuf, String)>> {
    let table = fs::read_to_string("/proc/self/mountinfo").map_err(err)?;
    Ok(parse_mounts(&table, unsafe { libc::geteuid() }))
}

/// Mounts are shared by every account on the computer, so only FUSE mounts
/// made by `uid` (`user_id=` in their options) count: another person's
/// folders neither block erasing nor have their paths shown here.
fn parse_mounts(table: &str, uid: u32) -> Vec<(PathBuf, String)> {
    let owner = format!("user_id={uid}");
    table
        .lines()
        .filter_map(|line| {
            let point = line.split_ascii_whitespace().nth(4)?;
            let mut tail = line.split_once(" - ")?.1.split_ascii_whitespace();
            let (kind, source, options) = (tail.next()?, tail.next()?, tail.next()?);
            let ours = options.split(',').any(|o| o == owner);
            (kind == "fuse.gocryptfs" && source.starts_with("sg-") && ours).then(|| {
                let point = point
                    .replace("\\040", " ")
                    .replace("\\011", "\t")
                    .replace("\\012", "\n")
                    .replace("\\134", "\\");
                (PathBuf::from(point), source.to_owned())
            })
        })
        .collect()
}

fn forget_folders(p: &AppPaths) -> Result<()> {
    let mut config = crate::config::Config::load(p).map_err(err)?;
    // Closed folders whose encrypted data was already deleted by hand: open
    // them again, or nothing would once they're off the list.
    for dir in &config.encrypt_dirs {
        overlay::reopen_orphan(p, dir)?;
    }
    config.encrypt_dirs.clear();
    config.save_atomic(p).map_err(err)
}

/// Restore every encrypted folder as ordinary files, then forget the folder list.
/// The password is checked on the first folder before anything changes.
/// Callers may confirm skipping unreadable damaged files (identified by a prior
/// `RemoveError::damaged`) for specific folders.
pub fn remove_all_with_skip(
    p: &AppPaths,
    pass: &str,
    skip_damaged: &[(PathBuf, Vec<String>)],
) -> std::result::Result<String, overlay::RemoveError> {
    if legacy_count(p)? > 0 {
        return Err(
            "Unlock your folders once to recover the older vault format, then try again.".into(),
        );
    }
    let folders = if p.vault_dir.try_exists().map_err(err)? {
        overlay::registered(p)?
    } else {
        Vec::new()
    };
    let total = folders.len();
    let mut skipped_notes: Vec<String> = Vec::new();
    for (done, path) in folders.iter().enumerate() {
        let folder_skips: &[String] = skip_damaged
            .iter()
            .find(|(f, _)| f == path)
            .map(|(_, files)| files.as_slice())
            .unwrap_or(&[]);
        match overlay::remove_encryption_skipping(p, path, pass, folder_skips) {
            Ok(msg) => {
                if !folder_skips.is_empty() {
                    skipped_notes.push(msg);
                }
            }
            Err(mut e) => {
                if done > 0 {
                    e.message = format!(
                        "{} {done} of {total} folders were already restored.",
                        e.message
                    );
                }
                return Err(e);
            }
        }
    }
    forget_folders(p)?;
    if !skipped_notes.is_empty() {
        let mut summary = skipped_notes.join(" ");
        if total > skipped_notes.len() {
            summary.push_str(&format!(" All {total} folders are back as normal files."));
        }
        return Ok(summary);
    }
    Ok(match total {
        0 => "No encrypted folders were set up. Your folder list is cleared.".into(),
        1 => "Encryption removed. Your folder is back as normal files.".into(),
        n => format!("Encryption removed from {n} folders. Your files are back as normal files."),
    })
}

/// Permanently delete all encrypted storage, for when the password is lost.
///
/// Refuses while any folder is unlocked: its files are readable right now and
/// erasing would destroy them. Original backups from setup are left alone.
pub fn erase(p: &AppPaths) -> Result<String> {
    erase_and_say(p, our_mounts)
}

fn erase_and_say(
    p: &AppPaths,
    mounts: impl FnOnce() -> Result<Vec<(PathBuf, String)>>,
) -> Result<String> {
    // The notes of where their files are go with the vault.
    let unfinished = overlay::unfinished_moves(p, &[]);
    erase_with(p, mounts)?;
    let mut said = "Vault erased. Folders that were encrypted are now empty; any original backups from setup are still in place.".to_string();
    for left in unfinished {
        said.push(' ');
        said.push_str(&left.place());
    }
    Ok(said)
}

/// `mounts` is asked only once the vault lock is held, so a folder unlocked
/// at the same moment can't slip past the check.
fn erase_with(p: &AppPaths, mounts: impl FnOnce() -> Result<Vec<(PathBuf, String)>>) -> Result<()> {
    let vault = &p.vault_dir;
    let m = match fs::symlink_metadata(vault) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return forget_folders(p),
        Err(e) => return Err(err(e)),
    };
    // Never recursively delete through a link or someone else's directory.
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } {
        return Err(format!("Unsafe vault storage at {}.", vault.display()));
    }
    let real = vault.canonicalize().map_err(err)?;
    let lock = File::open(vault).map_err(err)?;
    exclusive(&lock)?;
    let mounts = mounts()?;
    let (internal, open): (Vec<_>, Vec<_>) = mounts
        .iter()
        .partition(|(point, _)| point.starts_with(&real));
    if !open.is_empty() {
        let names: Vec<String> = open.iter().map(|(p, _)| p.display().to_string()).collect();
        return Err(format!(
            "Lock your folders first: {} {} unlocked. Erasing would delete files you can open right now, so copy them elsewhere or use Remove all encryption.",
            names.join(", "),
            if names.len() == 1 { "is" } else { "are" }
        ));
    }
    for (point, tag) in internal {
        overlay::unmount(point, tag)?;
    }
    nothing_mounted_in(vault)?;
    let doomed = p.data_dir.join(format!(".vault-erased-{}", unique()));
    let aside = || -> Result<()> {
        // The locked folders' empty mount points are closed (mode 000): open
        // them again, so the folders (a browser's profile, say) work as new.
        for path in overlay::usable(p) {
            if fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none())
                || fs::symlink_metadata(&path).is_ok_and(|m| m.mode() & 0o777 == 0)
            {
                overlay::guard(&path, false)?;
            }
        }
        overlay::undo_moves(p)?;
        // Move the whole store aside first, so an interruption never leaves a half-deleted vault.
        move_new(vault, &doomed)
    };
    if let Err(e) = aside() {
        // Nothing was erased: the folders are locked as before.
        overlay::reguard_locked(p);
        return Err(e);
    }
    sync_dir(&p.data_dir)?;
    forget_folders(p)?;
    drop(lock);
    remove_staged_tree(&doomed).map_err(|e| {
        format!(
            "Vault erased, but {} could not be fully deleted: {e}",
            doomed.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(label: &str) -> AppPaths {
        let home = std::env::temp_dir().join(format!("bc-reset-{label}-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        AppPaths::from_home(home)
    }

    #[test]
    fn finds_only_sauron_gocryptfs_mounts() {
        let table = "\
36 25 0:31 / /home/u/Private rw - fuse.gocryptfs sg-ab12 rw,user_id=1000,group_id=1000
37 25 0:32 / /home/u/My\\040Files rw - fuse.gocryptfs sg-cd34 rw,user_id=1000,group_id=1000
38 25 0:33 / /home/u/My\u{00A0}Vault rw - fuse.gocryptfs sg-9999 rw,user_id=1000,group_id=1000
39 25 0:34 / /home/u/Other rw - fuse.gocryptfs someone-else rw,user_id=1000,group_id=1000
40 25 0:35 / /home/v/Theirs rw - fuse.gocryptfs sg-ef56 rw,user_id=1001,group_id=1001
41 25 0:36 / /mnt rw - ext4 /dev/sda1 rw";
        assert_eq!(
            parse_mounts(table, 1000),
            vec![
                (PathBuf::from("/home/u/Private"), "sg-ab12".into()),
                (PathBuf::from("/home/u/My Files"), "sg-cd34".into()),
                (PathBuf::from("/home/u/My\u{00A0}Vault"), "sg-9999".into()),
            ]
        );
    }

    #[test]
    fn erase_deletes_storage_and_folder_list_but_keeps_folders() {
        let p = home("erase");
        let folder = p.home_dir.join("Private");
        fs::create_dir(&folder).unwrap();
        private_tree(&p).unwrap();
        let store = p.vault_dir.join("sg-1234");
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("cipher/gocryptfs.conf"), b"conf").unwrap();
        fs::create_dir_all(p.vault_dir.join(".import-1")).unwrap();
        let config = crate::config::Config {
            encrypt_dirs: vec![folder.clone()],
            ..crate::config::Config::default()
        };
        config.save_atomic(&p).unwrap();

        erase_with(&p, || Ok(Vec::new())).unwrap();

        assert!(!p.vault_dir.exists());
        assert!(folder.is_dir(), "the folder itself stays");
        assert!(crate::config::Config::load(&p)
            .unwrap()
            .encrypt_dirs
            .is_empty());
        let leftovers: Vec<_> = fs::read_dir(&p.data_dir).unwrap().collect();
        assert!(leftovers.iter().all(|e| !e
            .as_ref()
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".vault-erased")));
        // Erasing again, with nothing left, only clears the folder list, and
        // opens a listed folder left closed without its encrypted data.
        config.save_atomic(&p).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
        erase_with(&p, || Ok(Vec::new())).unwrap();
        assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);
        assert!(crate::config::Config::load(&p)
            .unwrap()
            .encrypt_dirs
            .is_empty());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn erase_refuses_while_a_folder_is_unlocked() {
        let p = home("open");
        private_tree(&p).unwrap();
        fs::write(p.vault_dir.join("keep"), b"x").unwrap();
        let open = vec![(p.home_dir.join("Private"), "sg-1".to_string())];
        let e = erase_with(&p, || Ok(open)).unwrap_err();
        assert!(e.contains("Lock your folders first"), "{e}");
        assert!(p.vault_dir.join("keep").exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn erase_takes_a_vault_with_a_pipe_and_locks_the_folders_again_when_it_cant() {
        let p = home("pipe");
        let folder = p.home_dir.join("Private");
        fs::create_dir(&folder).unwrap();
        private_tree(&p).unwrap();
        let store = overlay::store(&p, &folder);
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("path"), folder.as_os_str().as_bytes()).unwrap();
        let pipe = CString::new(store.join("cipher/pipe").as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let mode = |dir: &Path| fs::metadata(dir).unwrap().mode() & 0o777;
        overlay::guard(&folder, true).unwrap();
        // The vault can't be moved aside.
        fs::set_permissions(&p.data_dir, fs::Permissions::from_mode(0o500)).unwrap();
        let refused = erase_with(&p, || Ok(Vec::new()));
        fs::set_permissions(&p.data_dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(refused.is_err() && store.exists());
        assert_eq!(mode(&folder), 0);
        erase_with(&p, || Ok(Vec::new())).unwrap();
        assert!(!p.vault_dir.exists());
        assert_eq!(mode(&folder), 0o700);
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn erase_says_where_the_files_of_an_unfinished_folder_are() {
        let p = home("unfinished");
        private_tree(&p).unwrap();
        let note = p.vault_dir.join(".move-sg-1234");
        fs::create_dir(&note).unwrap();
        fs::write(note.join(backup::RECORD), b"/goinfre/me/Notes-1").unwrap();
        fs::write(note.join("computer"), b"c1r2p3").unwrap();
        let said = erase_and_say(&p, || Ok(Vec::new())).unwrap();
        assert!(
            said.contains("/goinfre/me/Notes-1 on the computer c1r2p3"),
            "{said}"
        );
        assert!(!p.vault_dir.exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn erase_refuses_a_linked_vault() {
        let p = home("link");
        let elsewhere = p.home_dir.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("precious"), b"x").unwrap();
        fs::create_dir_all(&p.data_dir).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &p.vault_dir).unwrap();
        assert!(erase_with(&p, || Ok(Vec::new())).is_err());
        assert!(elsewhere.join("precious").exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }
}
