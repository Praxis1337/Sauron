use super::*;

fn enrolled_but_deleted(label: &str) -> (AppPaths, PathBuf) {
    let home = std::env::temp_dir().join(format!("bc-missing-{label}-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let p = AppPaths::from_home(home.clone());
    private_tree(&p).unwrap();
    let folder = home.join("Documents").join("very_secret_files_pls");
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    let root = store(&p, &folder);
    fs::create_dir_all(root.join("cipher")).unwrap();
    fs::write(root.join("path"), folder.as_os_str().as_bytes()).unwrap();
    fs::write(root.join("mount-id"), b"1:1").unwrap();
    (p, folder)
}

#[test]
fn gocryptfs_exit_codes_become_plain_words() {
    assert_eq!(
        gocryptfs_error(Some(12)),
        "Wrong password. Check it and try again."
    );
    assert_eq!(gocryptfs_error(Some(22)), "Enter your password.");
    assert!(gocryptfs_error(Some(99)).contains("error 99"));
    let error = occupied_error(Path::new("/home/me/.zen"));
    assert_eq!(occupied_path(&error), Some(PathBuf::from("/home/me/.zen")));
    assert_eq!(occupied_path("Wrong password."), None);
}

#[test]
fn a_locked_folder_with_stray_files_is_cleared_but_only_when_sure() {
    let (p, folder) = enrolled_but_deleted("clear");
    ensure_mount_point(&p, &folder).unwrap();
    fs::create_dir_all(folder.join("cache/deep")).unwrap();
    fs::write(folder.join("cache/deep/file"), b"x").unwrap();
    fs::write(folder.join("stray.txt"), b"x").unwrap();
    // Not sure yet: the encrypted copy's settings are missing.
    assert!(clear_locked_folder(&p, &folder).is_err());
    assert_eq!(occupied_entries(&folder), 2, "nothing was deleted");
    // A folder that isn't one of the vault's is refused.
    let other = p.home_dir.join("Other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("keep.txt"), b"x").unwrap();
    assert!(clear_locked_folder(&p, &other).is_err());
    assert!(other.join("keep.txt").exists());
    // With its encrypted copy in place, it's cleared and closed again.
    let cipher = store(&p, &folder).join("cipher");
    fs::write(cipher.join("gocryptfs.conf"), b"{}").unwrap();
    fs::write(cipher.join("encrypted-file"), b"secret").unwrap();
    assert_eq!(clear_locked_folder(&p, &folder).unwrap(), 2);
    assert_eq!(occupied_entries(&folder), 0);
    assert!(
        cipher.join("encrypted-file").exists(),
        "the vault is untouched"
    );
    assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn a_deleted_folder_stays_registered_and_is_recreated_for_its_data() {
    let (p, folder) = enrolled_but_deleted("recreate");
    assert_eq!(registered(&p).unwrap(), vec![folder.clone()]);
    assert!(!mounted(&folder, &id(&folder)).unwrap());
    assert_eq!(locked_count(&p).unwrap(), 1);

    ensure_mount_point(&p, &folder).unwrap();
    assert!(folder.is_dir());
    assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);
    let recorded = fs::read_to_string(store(&p, &folder).join("mount-id")).unwrap();
    assert_eq!(recorded, identity(&folder).unwrap());
    // An existing folder is left exactly as it is.
    ensure_mount_point(&p, &folder).unwrap();
    assert_eq!(
        fs::read_to_string(store(&p, &folder).join("mount-id")).unwrap(),
        recorded
    );
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn heal_restores_a_folder_and_its_deleted_parents_once() {
    let (p, folder) = enrolled_but_deleted("heal");
    fs::remove_dir(folder.parent().unwrap()).unwrap();
    assert_eq!(heal_missing(&p).unwrap(), vec![folder.clone()]);
    assert!(folder.is_dir());
    assert_eq!(locked_count(&p).unwrap(), 1, "it stays locked");
    // Locked, so closed to everyone until it's unlocked.
    assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0);
    assert!(
        heal_missing(&p).unwrap().is_empty(),
        "nothing left to repair"
    );
    guard(&folder, false).unwrap();
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn a_folder_deleted_mid_removal_is_not_recreated() {
    let (p, folder) = enrolled_but_deleted("midway");
    fs::write(store(&p, &folder).join("restore-record"), b"2:2").unwrap();
    let e = ensure_mount_point(&p, &folder).unwrap_err();
    assert!(e.contains(".screenguard-restore-"), "{e}");
    assert!(!folder.exists());
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn path_errors_name_the_real_problem() {
    let (p, folder) = enrolled_but_deleted("messages");
    let e = validate(&p, &folder, true).unwrap_err();
    assert!(e.contains("doesn't exist"), "{e}");
    let link = p.home_dir.join("Link");
    std::os::unix::fs::symlink(folder.parent().unwrap(), &link).unwrap();
    let e = validate(&p, &link.join("x"), false).unwrap_err();
    assert!(e.contains("symbolic links"), "{e}");
    fs::remove_dir_all(&p.home_dir).unwrap();
}
/// `cargo test --lib live_space_plans -- --ignored` (downloads the pinned
/// gocryptfs release; needs FUSE).
#[test]
#[ignore = "downloads the pinned gocryptfs release and requires a usable /dev/fuse"]
fn live_space_plans() {
    let home = std::env::temp_dir().join(format!("bc-plans-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let mut p = AppPaths::from_home(home.clone());
    p.local_disk = home.join("goinfre");
    fs::create_dir(&p.local_disk).unwrap();
    private_tree(&p).unwrap();
    crate::vault::install_gocryptfs(&p).unwrap();
    // Not enough room at home: the original moves to the local disk
    // first, and the folder is encrypted from there.
    let first = home.join("Browser");
    fs::create_dir_all(first.join("Default")).unwrap();
    fs::write(first.join("Default/History"), b"visited").unwrap();
    let notes = import(&p, &first, "pw", backup::Plan::MoveFirst).unwrap();
    let kept = retained_backup(&p, &first).unwrap();
    assert!(kept.starts_with(&p.local_disk), "{}", kept.display());
    assert_eq!(fs::read(kept.join("Default/History")).unwrap(), b"visited");
    assert!(notes[0].contains("only on this computer"));
    assert!(
        fs::read_dir(&first).unwrap().next().is_none(),
        "the folder is the empty mount point"
    );
    unlock(&p, "pw", None).unwrap();
    assert_eq!(fs::read(first.join("Default/History")).unwrap(), b"visited");
    unmount(&first, &id(&first)).unwrap();
    // No room for a backup, confirmed: the original is deleted.
    let second = home.join("Other");
    fs::create_dir_all(&second).unwrap();
    fs::write(second.join("note"), b"only copy").unwrap();
    import(&p, &second, "pw", backup::Plan::NoBackup).unwrap();
    assert!(retained_backup(&p, &second).is_none());
    assert!(!backup(&second).exists());
    unlock(&p, "pw", None).unwrap();
    assert_eq!(fs::read(second.join("note")).unwrap(), b"only copy");
    for folder in [&first, &second] {
        unmount(folder, &id(folder)).unwrap();
    }
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn interrupted_move_reuses_its_backup_and_preserves_new_writes() {
    let work = Temp::new(&std::env::temp_dir()).unwrap();
    let mut p = AppPaths::from_home(work.0.clone());
    p.local_disk = work.0.join("goinfre");
    mkdir(&p.local_disk).unwrap();
    private_tree(&p).unwrap();
    let src = work.0.join("Notes");
    mkdir(&src).unwrap();
    fs::write(src.join("one"), b"original").unwrap();
    fs::write(src.join("two"), b"also original").unwrap();
    let kept = backup::to_local_disk(&p, &src, &src).unwrap();
    let journal = move_journal(&p, &src);
    mkdir(&journal).unwrap();
    backup::record(&journal, &kept).unwrap();
    fs::remove_file(src.join("two")).unwrap();
    sync_files(&src, &kept, &[], SyncMode::VerifyRemaining).unwrap();
    fs::write(src.join("one"), b"edited later").unwrap();
    let error = import(&p, &src, "pw", backup::Plan::NoBackup).unwrap_err();
    assert!(error.contains("Recovery paused"), "{error}");
    assert_eq!(retained_backup(&p, &src).as_ref(), Some(&kept));
    assert_eq!(fs::read(src.join("one")).unwrap(), b"edited later");
    assert_eq!(fs::read(kept.join("two")).unwrap(), b"also original");
}

#[test]
fn import_verifier_reads_file_contents_and_extra_entries() {
    let work = Temp::new(&std::env::temp_dir()).unwrap();
    let src = work.0.join("source");
    let dst = work.0.join("mounted-view");
    mkdir(&src).unwrap();
    mkdir(&dst).unwrap();
    fs::write(src.join("note"), b"first").unwrap();
    std::os::unix::fs::symlink("note", src.join("link")).unwrap();
    sync_contents(&src, &dst, false).unwrap();
    sync_contents(&src, &dst, true).unwrap();
    fs::write(dst.join("note"), b"other").unwrap();
    assert!(sync_contents(&src, &dst, true).is_err());
    fs::write(dst.join("extra"), b"keep").unwrap();
    assert!(sync_contents(&src, &dst, true).is_err());
    assert!(dst.join("extra").exists());
    assert_eq!(fs::read(src.join("note")).unwrap(), b"first");
}
#[test]
fn exchange_keeps_original_inode_and_bytes() {
    let work = Temp::new(&std::env::temp_dir()).unwrap();
    let original = work.0.join("Private");
    let saved = work.0.join("saved");
    mkdir(&original).unwrap();
    mkdir(&saved).unwrap();
    fs::write(original.join("note"), b"original").unwrap();
    let before = identity(&original).unwrap();
    exchange(&original, &saved).unwrap();
    assert_eq!(identity(&saved).unwrap(), before);
    assert_eq!(fs::read(saved.join("note")).unwrap(), b"original");
    assert!(fs::read_dir(&original).unwrap().next().is_none());
}

#[test]
fn unlocking_one_item_refuses_a_folder_that_isnt_encrypted() {
    let (p, folder) = enrolled_but_deleted("only");
    let other = folder.with_file_name("not_in_the_vault");
    // Asked for a folder the vault doesn't hold: nothing is tried at all.
    assert_eq!(
        unlock(&p, "pass", Some(std::slice::from_ref(&other))).unwrap_err(),
        "That folder isn't encrypted."
    );
    assert!(!folder.exists(), "the encrypted folder was left alone");
}
