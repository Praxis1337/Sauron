//! The vault's encrypted folders. `moves` has the tests of interrupted
//! moves.
use super::*;

mod moves;

/// The gocryptfs the live tests copy into their homes: the one named by
/// `SAURON_TEST_GOCRYPTFS`, or this account's own.
fn real_gocryptfs() -> PathBuf {
    let own = || {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        home.join(".local/share/sauron/bin/gocryptfs")
    };
    std::env::var_os("SAURON_TEST_GOCRYPTFS").map_or_else(own, PathBuf::from)
}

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
fn a_password_is_one_line_of_up_to_1023_bytes() {
    let long = "a".repeat(1023);
    for good in ["x", " ", "pässwörd \t", &long] {
        assert!(password_shape_ok(good), "{good:?}");
    }
    // Bytes, not letters: "é" is two.
    let accents = "é".repeat(512);
    let longer = "a".repeat(1024);
    for bad in ["", "a\nb", "a\r", "\0", &accents, &longer] {
        assert!(!password_shape_ok(bad), "{bad:?}");
    }
}

#[test]
fn an_impossible_password_is_refused_before_anything_is_touched() {
    let (p, folder) = enrolled_but_deleted("shape");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("stray"), b"x").unwrap();
    let bad = "right\nwrong";
    let directory = "Enter your current directory password.";
    let current = "Enter your current folder password.";
    let new = "Enter single-line passwords of up to 1023 bytes.";
    assert_eq!(remove_encryption(&p, &folder, bad).unwrap_err(), directory);
    assert_eq!(clear_locked_folder(&p, &folder, bad).unwrap_err(), current);
    assert_eq!(delete_backup(&p, &folder, bad).unwrap_err(), current);
    // Either one.
    assert_eq!(change_password(&p, bad, "fine").unwrap_err(), new);
    assert_eq!(change_password(&p, "fine", bad).unwrap_err(), new);
    // One that could be right gets further, to another refusal.
    assert_ne!(change_password(&p, "fine", "fine").unwrap_err(), new);
    assert_eq!(occupied_entries(&folder), 1);
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn gocryptfs_exit_codes_become_plain_words() {
    assert_eq!(
        gocryptfs_error(Some(12)),
        "Wrong password. Check it and try again."
    );
    assert_eq!(gocryptfs_error(Some(22)), "Enter your password.");
    assert!(gocryptfs_error(Some(99)).contains("error 99"));
    assert!(gocryptfs_error(Some(1)).contains("Update it in Settings"));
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
    // Empty password is refused immediately.
    assert!(clear_locked_folder(&p, &folder, "").is_err());
    // Not sure yet: the encrypted copy's settings are missing.
    assert!(clear_locked_folder_checked(&p, &folder, |_, _| Ok(())).is_err());
    assert_eq!(occupied_entries(&folder), 2, "nothing was deleted");
    // A folder that isn't one of the vault's is refused.
    let other = p.home_dir.join("Other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("keep.txt"), b"x").unwrap();
    assert!(clear_locked_folder_checked(&p, &other, |_, _| Ok(())).is_err());
    assert!(other.join("keep.txt").exists());
    // With its encrypted copy and import marker in place, wrong password still refuses.
    let root = store(&p, &folder);
    let cipher = root.join("cipher");
    fs::write(cipher.join("gocryptfs.conf"), b"{}").unwrap();
    fs::write(cipher.join("encrypted-file"), b"secret").unwrap();
    sync::mark_imported(&root).unwrap();
    assert!(
        clear_locked_folder_checked(&p, &folder, |_, _| Err("Wrong password.".into())).is_err()
    );
    assert_eq!(occupied_entries(&folder), 2, "nothing was deleted");
    // Once password verifies, stray files are cleared and the folder is closed again.
    assert_eq!(
        clear_locked_folder_checked(&p, &folder, |_, _| Ok(())).unwrap(),
        2
    );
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
fn a_read_only_folder_is_swapped_and_stays_read_only() {
    let work = Temp::new(&std::env::temp_dir()).unwrap();
    let original = work.0.join("Private");
    let saved = work.0.join("holder/saved");
    fs::create_dir_all(&saved).unwrap();
    mkdir(&original).unwrap();
    fs::write(original.join("note"), b"original").unwrap();
    fs::set_permissions(&original, fs::Permissions::from_mode(0o555)).unwrap();
    exchange(&original, &saved).unwrap();
    assert_eq!(fs::read(saved.join("note")).unwrap(), b"original");
    assert_eq!(mode(&saved), 0o555);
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
    // Every folder asked for must be encrypted, not just one of them.
    assert_eq!(
        unlock(&p, "pass", Some(&[folder.clone(), other])).unwrap_err(),
        "That folder isn't encrypted."
    );
    assert_eq!(
        unlock(&p, "pass", Some(&[])).unwrap_err(),
        "That folder isn't encrypted."
    );
    assert!(!folder.exists(), "the encrypted folder was left alone");
    fs::remove_dir_all(&p.home_dir).unwrap();
}

/// A locked folder whose encrypted data was deleted by hand can be encrypted
/// again, as the first folder or beside others, instead of failing with
/// "Permission denied" on the closed folder left behind.
#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_folder_whose_encrypted_data_was_deleted_encrypts_again() {
    let home = std::env::temp_dir().join(format!("bc-orphan-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let mut p = AppPaths::from_home(home.clone());
    p.local_disk = home.join("goinfre");
    fs::create_dir(&p.local_disk).unwrap();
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
    fs::copy(real_gocryptfs(), bin.join("gocryptfs")).unwrap();
    fs::set_permissions(bin.join("gocryptfs"), fs::Permissions::from_mode(0o700)).unwrap();
    private_tree(&p).unwrap();
    let pw = || Zeroizing::new("test".to_string());

    let (chrome, docs) = (home.join(".config/google-chrome"), home.join("Docs"));
    for dir in [&chrome, &docs] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("old"), b"old").unwrap();
    }
    let both = [chrome.clone(), docs.clone()];
    crate::vault::execute(&p, Mode::Encrypt, &both, pw(), None).unwrap();
    let closed = |dir: &Path| fs::symlink_metadata(dir).unwrap().mode() & 0o777 == 0;
    assert!(closed(&chrome) && closed(&docs));

    // One deleted: added again beside the other.
    fs::remove_dir_all(store(&p, &chrome)).unwrap();
    assert!(orphaned(&p, &chrome) && !orphaned(&p, &docs));
    crate::vault::add_folders(&p, std::slice::from_ref(&chrome), pw(), None, false).unwrap();
    fs::write(chrome.join("new"), b"new").unwrap();
    crate::vault::execute(&p, Mode::Encrypt, &[], Zeroizing::default(), None).unwrap();
    assert!(closed(&chrome) && managed(&p, &chrome));

    // Every one deleted: encrypted again from the start.
    for dir in &both {
        fs::remove_dir_all(store(&p, dir)).unwrap();
        assert!(orphaned(&p, dir));
    }
    crate::vault::execute(&p, Mode::Encrypt, &both, pw(), None).unwrap();
    for dir in &both {
        assert!(closed(dir) && managed(&p, dir));
        crate::vault::remove_encryption(&p, dir, "test").unwrap();
        fs::write(dir.join("works"), b"").unwrap();
    }
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn finish_import_refuses_when_placeholder_is_missing_but_original_is_still_at_path() {
    let (p, folder) = enrolled_but_deleted("missing-placeholder");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("important.txt"), b"user data").unwrap();
    let root = store(&p, &folder);
    fs::write(root.join("cipher/gocryptfs.conf"), b"{}").unwrap();
    // Simulate a pre-swap store: mount-id is the placeholder's inode (which is
    // now missing), while source-id is still `folder`'s own inode.
    fs::write(root.join("mount-id"), b"999999:999999").unwrap();
    fs::write(
        root.join("source-id"),
        identity(&folder).unwrap().as_bytes(),
    )
    .unwrap();

    let err = finish_import(&p, &folder, "pw")
        .expect_err("finish_import must refuse when original files are still at path");
    assert!(
        err.contains(&folder.display().to_string()),
        "error should say where the files are: {err}"
    );
    assert!(
        !root.join(sync::IMPORTED).exists(),
        "unswapped folder must not be marked imported"
    );
    assert_eq!(
        fs::read(folder.join("important.txt")).unwrap(),
        b"user data"
    );
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn clear_locked_folder_refuses_unimported_mid_restore_and_removes_readonly_dirs() {
    let (p, folder) = enrolled_but_deleted("clear-safety");
    ensure_mount_point(&p, &folder).unwrap();
    let root = store(&p, &folder);
    fs::write(root.join("cipher/gocryptfs.conf"), b"{}").unwrap();

    // 1. Missing `imported` marker (unimported folder): must refuse and keep files.
    fs::write(folder.join("precious.txt"), b"original").unwrap();
    assert!(
        clear_locked_folder_checked(&p, &folder, |_, _| Ok(())).is_err(),
        "must refuse to clear a folder that was never marked imported"
    );
    assert_eq!(
        fs::read(folder.join("precious.txt")).unwrap(),
        b"original",
        "unimported folder contents must remain untouched"
    );

    // 2. Mid-restore (`restore-record` exists): must refuse even if `imported` exists.
    sync::mark_imported(&root).unwrap();
    fs::write(root.join("restore-record"), b"2:2").unwrap();
    assert!(
        clear_locked_folder_checked(&p, &folder, |_, _| Ok(())).is_err(),
        "must refuse to clear a folder while restore-record exists"
    );
    assert_eq!(
        fs::read(folder.join("precious.txt")).unwrap(),
        b"original",
        "mid-restore folder contents must remain untouched"
    );

    // 3. Imported, not mid-restore, with a read-only (0o500) subdirectory:
    // remove_staged_tree must clear it cleanly instead of failing with EACCES.
    fs::remove_file(root.join("restore-record")).unwrap();
    fs::remove_file(folder.join("precious.txt")).unwrap();
    let ro = folder.join("readonly-dir");
    fs::create_dir(&ro).unwrap();
    fs::write(ro.join("inside.txt"), b"stray").unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o500)).unwrap();

    let cleared = clear_locked_folder_checked(&p, &folder, |_, _| Ok(()));
    if cleared.is_err() {
        let _ = fs::set_permissions(&ro, fs::Permissions::from_mode(0o700));
    }
    assert_eq!(cleared.unwrap(), 1);
    assert_eq!(occupied_entries(&folder), 0);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn mounted_in_matches_unicode_nonbreaking_space_path() {
    let nbsp = PathBuf::from("/home/u/My\u{00A0}Folder");
    let tag = "sg-aabbcc";
    let table = format!(
        "36 25 0:31 / /home/u/My\u{00A0}Folder rw - fuse.gocryptfs {tag} rw,user_id=1000\n"
    );
    assert!(mount::mounted_in(&table, &nbsp, &nbsp, tag).unwrap());
    assert!(!mount::mounted_in(
        &table,
        Path::new("/home/u/Other"),
        Path::new("/home/u/Other"),
        tag
    )
    .unwrap());

    let other_fs = "36 25 0:31 / /home/u/My\u{00A0}Folder rw - ext4 /dev/sda1 rw\n";
    assert!(mount::mounted_in(other_fs, &nbsp, &nbsp, tag).is_err());
}

#[test]
fn ensure_view_dir_creates_0700_and_rejects_symlinks() {
    let base = std::env::temp_dir().join(format!("bc-view-{}", unique()));
    fs::create_dir_all(&base).unwrap();

    // Missing view dir is created with mode 0700.
    let view = base.join("view");
    sync::ensure_view_dir(&view).unwrap();
    let meta = fs::symlink_metadata(&view).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    // Idempotent when it already exists.
    sync::ensure_view_dir(&view).unwrap();

    // Symlink view dir is rejected.
    let target = base.join("real");
    fs::create_dir(&target).unwrap();
    let link_view = base.join("link-view");
    std::os::unix::fs::symlink(&target, &link_view).unwrap();
    let err = sync::ensure_view_dir(&link_view).unwrap_err();
    assert!(err.contains("symbolic link"), "{err}");

    // Regular file as view is rejected.
    let file_view = base.join("file-view");
    fs::write(&file_view, b"x").unwrap();
    let err = sync::ensure_view_dir(&file_view).unwrap_err();
    assert!(err.contains("not a directory"), "{err}");

    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn plan_resume_handles_stale_record_and_protects_non_empty_mount() {
    let base = std::env::temp_dir().join(format!("bc-resume-{}", unique()));
    let root = base.join("store");
    let path = base.join("Private");
    let stage = base.join(".screenguard-restore-sg-test");
    let files = stage.join("files");
    let record = root.join("restore-record");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&path).unwrap();

    let mount_id = identity(&path).unwrap();

    // 1. Stale restore-record (files gone, path matches mount_id and is empty) ->
    // removes restore-record and empty stage dir, returns StartFresh.
    fs::create_dir_all(&stage).unwrap();
    fs::write(&record, "999:999").unwrap();
    let action =
        sync::plan_resume(&root, &path, &stage, &files, &record, &mount_id, &mount_id).unwrap();
    assert_eq!(action, sync::ResumeAction::StartFresh);
    assert!(!record.exists(), "stale restore-record should be removed");
    assert!(
        !stage.exists(),
        "empty leftover stage dir should be removed"
    );

    // 2. If path is NOT empty when files is gone, refuse and keep restore-record.
    fs::write(&record, "999:999").unwrap();
    fs::write(path.join("stray"), b"keep").unwrap();
    let err =
        sync::plan_resume(&root, &path, &stage, &files, &record, &mount_id, &mount_id).unwrap_err();
    assert!(err.contains("empty and unchanged"), "{err}");
    assert!(record.exists(), "restore-record must be kept on refusal");
    fs::remove_file(path.join("stray")).unwrap();

    // 3. If current == restored, swap already happened -> AlreadySwapped.
    fs::write(&record, &mount_id).unwrap();
    let action =
        sync::plan_resume(&root, &path, &stage, &files, &record, "0:0", &mount_id).unwrap();
    assert_eq!(action, sync::ResumeAction::AlreadySwapped(mount_id.clone()));

    // 4. If files exists with matching restored inode -> VerifyStaged.
    fs::create_dir_all(&files).unwrap();
    let files_id = identity(&files).unwrap();
    fs::write(&record, &files_id).unwrap();
    let action =
        sync::plan_resume(&root, &path, &stage, &files, &record, &mount_id, &mount_id).unwrap();
    assert_eq!(action, sync::ResumeAction::VerifyStaged(files_id));

    // 5. If current matches neither restored nor mount_id -> refuse.
    let err = sync::plan_resume(&root, &path, &stage, &files, &record, "0:0", "1:1").unwrap_err();
    assert!(err.contains("identity changed"), "{err}");

    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn resuming_missing_path_and_contextual_errors() {
    let base = std::env::temp_dir().join(format!("bc-r03-r04-{}", unique()));
    fs::create_dir_all(&base).unwrap();

    // R-03: missing path while resuming returns the clear mid-removal message.
    let missing = base.join("DeletedFolder");
    let err = sync::check_resuming_path(&missing).unwrap_err();
    assert!(
        err.contains("was deleted while its encryption was being removed")
            && err.contains(".screenguard-restore-"),
        "{err}"
    );

    // R-04: missing mount-id includes the path instead of a bare os error 2.
    let err = sync::read_mount_id(&base).unwrap_err();
    assert!(err.contains("mount-id"), "{err}");

    // R-04: missing rsync binary maps to a clear install message.
    let msg = sync::map_rsync_spawn_err(io::Error::from(io::ErrorKind::NotFound));
    assert!(msg.contains("rsync isn't installed"), "{msg}");

    fs::remove_dir_all(&base).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_remove_encryption_recovers_missing_view_and_stale_restore_record() {
    let home = std::env::temp_dir().join(format!("bc-live-rm-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let p = AppPaths::from_home(home.clone());
    fs::create_dir_all(p.data_dir.join("bin")).unwrap();
    fs::copy(real_gocryptfs(), p.data_dir.join("bin/gocryptfs")).unwrap();

    let folder = p.home_dir.join("Secret");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("doc.txt"), b"hello-remove").unwrap();

    private_tree(&p).unwrap();
    lock(&p, std::slice::from_ref(&folder), "test-pass", true).unwrap();
    let root = store(&p, &folder);
    // Simulate R-01 (missing view/) and R-02 (stale restore-record with no staged files).
    let view = root.join("view");
    if view.exists() {
        fs::remove_dir_all(&view).unwrap();
    }
    fs::write(root.join("restore-record"), "999:999").unwrap();

    remove_encryption(&p, &folder, "test-pass").unwrap();
    assert_eq!(fs::read(folder.join("doc.txt")).unwrap(), b"hello-remove");
    assert!(!root.exists());

    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn remove_encryption_excludes_per_mount_trash_and_browser_caches() {
    let work = Temp::new(&std::env::temp_dir()).unwrap();
    let p = AppPaths::from_home(work.0.clone());
    let chrome = p.home_dir.join(".config/google-chrome");
    let regular = p.home_dir.join("Notes");

    let chrome_skip = sync::remove_excludes_for(&p, &chrome);
    assert!(chrome_skip.iter().any(|pat| pat == "/.Trash-*/"));
    assert!(chrome_skip.iter().any(|pat| pat == "BrowserMetrics"));
    assert!(chrome_skip.iter().any(|pat| pat == "/SingletonLock"));
    let regular_skip = sync::remove_excludes_for(&p, &regular);
    assert_eq!(regular_skip, vec!["/.Trash-*/".to_string()]);

    let src = work.0.join("view");
    let dst = work.0.join("restored");
    mkdir(&src).unwrap();
    mkdir(&dst).unwrap();
    fs::create_dir_all(src.join(".Trash-101700/files/BrowserMetrics")).unwrap();
    fs::write(
        src.join(".Trash-101700/files/BrowserMetrics/broken.pma"),
        b"trash",
    )
    .unwrap();
    fs::create_dir_all(src.join("BrowserMetrics")).unwrap();
    fs::write(src.join("BrowserMetrics/live.pma"), b"cache").unwrap();
    fs::create_dir_all(src.join("sub/.Trash-101700")).unwrap();
    fs::write(src.join("sub/.Trash-101700/keep.txt"), b"nested").unwrap();
    fs::write(src.join("Local State"), b"ok").unwrap();
    // A cache moved outside while open, and Chromium's lock: links that
    // would point at nothing once restored.
    std::os::unix::fs::symlink("/nonexistent/GPUCache", src.join("GPUCache")).unwrap();
    std::os::unix::fs::symlink("c3r6p5.1337.ma-1356290", src.join("SingletonLock")).unwrap();

    sync_files(&src, &dst, &chrome_skip, SyncMode::CopyPlain).unwrap();
    sync_files(&src, &dst, &chrome_skip, SyncMode::Verify).unwrap();

    assert_eq!(fs::read(dst.join("Local State")).unwrap(), b"ok");
    assert!(!dst.join(".Trash-101700").exists());
    assert!(!dst.join("BrowserMetrics").exists());
    assert!(fs::symlink_metadata(dst.join("GPUCache")).is_err());
    assert!(fs::symlink_metadata(dst.join("SingletonLock")).is_err());
    assert_eq!(
        fs::read(dst.join("sub/.Trash-101700/keep.txt")).unwrap(),
        b"nested"
    );
}

#[test]
fn parses_rsync_eio_paths_escapes_literals_and_formats_real_paths() {
    let view = Path::new("/home/student/.local/share/sauron/vault/sg-969efd/view");
    let stderr = r#"rsync: [sender] read errors mapping "/home/student/.local/share/sauron/vault/sg-969efd/view/Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log": Input/output error (5)
rsync: [sender] read errors mapping "/home/student/.local/share/sauron/vault/sg-969efd/view/Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log": Input/output error (5)
rsync: [sender] read errors mapping "/home/student/.local/share/sauron/vault/sg-969efd/view/Default/Draft [1].log": Input/output error (5)
rsync: [sender] opendir "/home/student/.local/share/sauron/vault/sg-969efd/view/BadDir" failed: Input/output error (5)
rsync: [sender] readlink_stat("/home/student/.local/share/sauron/vault/sg-969efd/view/BadStat") failed: Input/output error (5)
ERROR: Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log failed verification -- update discarded.
rsync error: some files/attrs were not transferred (see previous errors) (code 23) at main.c(1381) [sender=3.2.8]"#;

    let parsed = sync::parse_rsync_eio_paths(stderr, view);
    assert_eq!(
        parsed,
        vec![
            "BadDir".to_string(),
            "BadStat".to_string(),
            "Default/Draft [1].log".to_string(),
            "Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log".to_string(),
        ]
    );
    assert!(!sync::is_safe_rel_path("../escape"));
    assert!(!sync::is_safe_rel_path("/abs/path"));
    assert_eq!(
        sync::escape_rsync_literal("Default/Draft [1]*?.log"),
        "/Default/Draft \\[1]\\*\\?.log"
    );
    // Without wildcards, rsync treats `\` literally — escaping it would match `\\` instead.
    assert_eq!(
        sync::escape_rsync_literal("notes\\draft.log"),
        "/notes\\draft.log"
    );
    // With a wildcard present, rsync enables `\` escaping so both `\` and `[` are escaped.
    assert_eq!(
        sync::escape_rsync_literal("notes\\[1].log"),
        "/notes\\\\\\[1].log"
    );

    let real_folder = Path::new("/home/student/.config/BraveSoftware/Brave-Browser");
    let msg = sync::format_damaged_error(real_folder, &parsed, &[]);
    assert!(msg.contains("4 encrypted files failed"), "{msg}");
    assert!(
        msg.contains("/home/student/.config/BraveSoftware/Brave-Browser/Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log"),
        "{msg}"
    );
    assert!(
        !msg.contains("/view/"),
        "must not expose internal view path: {msg}"
    );

    // Real rsync skips only the exact literal paths (including backslashes,
    // brackets, and non-ASCII names) without omitting healthy siblings.
    let work = Temp::new(&std::env::temp_dir()).unwrap();
    let src = work.0.join("src");
    let dst = work.0.join("dst");
    fs::create_dir_all(src.join("Default")).unwrap();
    mkdir(&dst).unwrap();
    fs::write(src.join("Default/Draft [1].log"), b"bad").unwrap();
    fs::write(src.join("Default/Draft 1.log"), b"good-neighbour").unwrap();
    fs::write(src.join("Default/Bookmarks"), b"keep").unwrap();
    fs::write(src.join("notes\\draft.log"), b"bad-single-slash").unwrap();
    fs::write(src.join("notes\\\\draft.log"), b"healthy-double-slash").unwrap();
    fs::write(src.join("notes\\[1].log"), b"bad-slash-bracket").unwrap();
    fs::write(src.join("notes\\\\[1].log"), b"healthy-double-bracket").unwrap();
    fs::write(src.join("Default/café résumé [1].log"), b"bad-utf8").unwrap();
    fs::write(src.join("Default/café résumé 1.log"), b"good-utf8").unwrap();
    let skips = vec![
        sync::escape_rsync_literal("Default/Draft [1].log"),
        sync::escape_rsync_literal("notes\\draft.log"),
        sync::escape_rsync_literal("notes\\[1].log"),
        sync::escape_rsync_literal("Default/café résumé [1].log"),
    ];
    sync_files(&src, &dst, &skips, SyncMode::CopyPlain).unwrap();
    sync_files(&src, &dst, &skips, SyncMode::Verify).unwrap();
    assert!(!dst.join("Default/Draft [1].log").exists());
    assert!(!dst.join("notes\\draft.log").exists());
    assert!(!dst.join("notes\\[1].log").exists());
    assert!(!dst.join("Default/café résumé [1].log").exists());
    assert_eq!(
        fs::read(dst.join("Default/Draft 1.log")).unwrap(),
        b"good-neighbour"
    );
    assert_eq!(fs::read(dst.join("Default/Bookmarks")).unwrap(), b"keep");
    assert_eq!(
        fs::read(dst.join("notes\\\\draft.log")).unwrap(),
        b"healthy-double-slash"
    );
    assert_eq!(
        fs::read(dst.join("notes\\\\[1].log")).unwrap(),
        b"healthy-double-bracket"
    );
    assert_eq!(
        fs::read(dst.join("Default/café résumé 1.log")).unwrap(),
        b"good-utf8"
    );
}

#[test]
fn mount_id_refresh_and_plan_resume_tolerate_workstation_st_dev_changes() {
    let base = std::env::temp_dir().join(format!("bc-stdev-{}", unique()));
    let root = base.join("store");
    let path = base.join("Brave");
    let stage = base.join(".screenguard-restore-sg-test");
    let files = stage.join("files");
    let record = root.join("restore-record");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&path).unwrap();

    let current = identity(&path).unwrap();
    let (_, ino) = current.split_once(':').unwrap();
    let other_dev_same_ino = format!("999999:{ino}");

    assert!(sync::same_inode(&current, &other_dev_same_ino));
    assert!(!sync::same_inode(&current, "999999:0"));

    // 1. Same inode with different st_dev refreshes mount-id cleanly on an empty dir.
    let mut mount_id = other_dev_same_ino.clone();
    sync::refresh_mount_id_if_safe(&root, &path, &mut mount_id, &current).unwrap();
    assert_eq!(mount_id, current);
    assert_eq!(fs::read_to_string(root.join("mount-id")).unwrap(), current);

    // 2. Different inode WITHOUT IMPORTED marker is still refused.
    let mut foreign = "12345:67890".to_string();
    assert!(sync::refresh_mount_id_if_safe(&root, &path, &mut foreign, &current).is_err());

    // 3. Different inode WITH IMPORTED marker on an empty owned dir refreshes cleanly.
    fs::write(root.join(sync::IMPORTED), b"1\n").unwrap();
    sync::refresh_mount_id_if_safe(&root, &path, &mut foreign, &current).unwrap();
    assert_eq!(foreign, current);

    // 4. Non-empty dir is ALWAYS refused even with IMPORTED and matching inode.
    fs::write(path.join("stray"), b"nope").unwrap();
    assert!(sync::refresh_mount_id_if_safe(&root, &path, &mut mount_id, &current).is_err());
    fs::remove_file(path.join("stray")).unwrap();

    // 5. plan_resume handles st_dev changes on AlreadySwapped and VerifyStaged.
    fs::write(&record, &other_dev_same_ino).unwrap();
    assert_eq!(
        sync::plan_resume(&root, &path, &stage, &files, &record, "0:0", &current).unwrap(),
        sync::ResumeAction::AlreadySwapped(current.clone())
    );
    fs::create_dir_all(&files).unwrap();
    let files_id = identity(&files).unwrap();
    let (_, files_ino) = files_id.split_once(':').unwrap();
    fs::write(&record, format!("888888:{files_ino}")).unwrap();
    assert_eq!(
        sync::plan_resume(
            &root,
            &path,
            &stage,
            &files,
            &record,
            &other_dev_same_ino,
            &current
        )
        .unwrap(),
        sync::ResumeAction::VerifyStaged(files_id)
    );

    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn seal_and_verify_empty_locks_permissions_and_catches_stray_files() {
    let base = std::env::temp_dir().join(format!("bc-seal-{}", unique()));
    let empty_dir = base.join("empty");
    let occupied_dir = base.join("occupied");
    let link_path = base.join("link");
    fs::create_dir_all(&empty_dir).unwrap();
    fs::create_dir_all(&occupied_dir).unwrap();
    fs::write(occupied_dir.join("stray.txt"), b"leftover").unwrap();
    std::os::unix::fs::symlink(&empty_dir, &link_path).unwrap();

    // Empty 0700 dir seals directly to 0000 and succeeds.
    seal_and_verify_empty(&empty_dir).unwrap();
    assert_eq!(
        fs::symlink_metadata(&empty_dir).unwrap().mode() & 0o777,
        0o000
    );

    // Already-0000 empty dir still verifies cleanly and stays 0000.
    seal_and_verify_empty(&empty_dir).unwrap();
    assert_eq!(
        fs::symlink_metadata(&empty_dir).unwrap().mode() & 0o777,
        0o000
    );

    // Non-empty dir is reported, and opened again so its files can be reached.
    let err = seal_and_verify_empty(&occupied_dir).unwrap_err();
    assert!(err.contains("Plaintext files remain"), "{err}");
    assert_eq!(
        fs::symlink_metadata(&occupied_dir).unwrap().mode() & 0o777,
        0o700
    );

    // Symlink is refused.
    assert!(seal_and_verify_empty(&link_path).is_err());

    // Restore perms before cleanup.
    guard(&empty_dir, false).unwrap();
    fs::remove_dir_all(&base).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_remove_encryption_detects_corrupt_gocryptfs_block_and_skips_on_confirm() {
    let home = std::env::temp_dir().join(format!("bc-live-eio-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let p = AppPaths::from_home(home.clone());
    fs::create_dir_all(p.data_dir.join("bin")).unwrap();
    fs::copy(real_gocryptfs(), p.data_dir.join("bin/gocryptfs")).unwrap();

    let folder = p.home_dir.join(".config/BraveSoftware/Brave-Browser");
    fs::create_dir_all(folder.join("Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb"))
        .unwrap();
    fs::write(folder.join("Default/Bookmarks"), b"my-bookmarks-ok").unwrap();
    // Give the disposable LevelDB log a distinct size so we can flip a byte in
    // its encrypted backing file inside `cipher/`.
    let marker_len = 8192usize;
    fs::write(
        folder.join("Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log"),
        vec![0x5au8; marker_len],
    )
    .unwrap();

    private_tree(&p).unwrap();
    lock(&p, std::slice::from_ref(&folder), "test-pass", true).unwrap();
    let root = store(&p, &folder);

    // Corrupt a ciphertext block in the backing encrypted file for 000016.log.
    let mut stack = vec![root.join("cipher")];
    let mut corrupted = false;
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let ep = entry.path();
            let name = entry.file_name();
            if name == "gocryptfs.conf" || name == "gocryptfs.diriv" {
                continue;
            }
            if ep.is_dir() {
                stack.push(ep);
            } else if ep.is_file() && fs::metadata(&ep).unwrap().len() > 4096 {
                let mut bytes = fs::read(&ep).unwrap();
                let last = bytes.len() - 1;
                bytes[last] ^= 0xff;
                fs::write(&ep, &bytes).unwrap();
                corrupted = true;
            }
        }
    }
    assert!(corrupted, "failed to locate ciphertext file to corrupt");

    // Also simulate a cross-workstation st_dev change in mount-id.
    let cur = identity(&folder).unwrap();
    let (_, ino) = cur.split_once(':').unwrap();
    fs::write(root.join("mount-id"), format!("777777:{ino}")).unwrap();

    // Step 1: strict Remove encryption fails with structured DamagedFiles and
    // real unlocked path (never exposing the internal `view/` directory).
    let err =
        crate::vault::remove_items_with_skip(&p, std::slice::from_ref(&folder), "test-pass", &[])
            .unwrap_err();
    let damaged = err.damaged.unwrap_or_else(|| {
        panic!(
            "expected structured DamagedFiles error, got: {}",
            err.message
        )
    });
    assert_eq!(damaged.folder, folder);
    assert_eq!(
        damaged.files,
        vec!["Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log".to_string()]
    );
    assert!(
        err.message.contains("Brave-Browser/Default/IndexedDB"),
        "{}",
        err.message
    );
    assert!(!err.message.contains("/view/"), "{}", err.message);
    assert!(root.exists(), "encrypted store must stay intact on refusal");

    // Step 2: retrying with the confirmed damaged file list succeeds, restores
    // every healthy file, verifies by checksum, and deletes encrypted storage.
    let msg = crate::vault::remove_items_with_skip(
        &p,
        std::slice::from_ref(&folder),
        "test-pass",
        &[(damaged.folder, damaged.files)],
    )
    .unwrap();
    assert!(msg.contains("Skipped 1 damaged unreadable file"), "{msg}");
    assert_eq!(
        fs::read(folder.join("Default/Bookmarks")).unwrap(),
        b"my-bookmarks-ok"
    );
    assert!(!folder
        .join("Default/IndexedDB/https_claude.ai_0.indexeddb.leveldb/000016.log")
        .exists());
    assert!(!root.exists());

    fs::remove_dir_all(&home).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_remove_all_handles_corrupt_diriv_non_ascii_and_backslash_siblings() {
    let home = std::env::temp_dir().join(format!("bc-live-all-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let p = AppPaths::from_home(home.clone());
    fs::create_dir_all(p.data_dir.join("bin")).unwrap();
    fs::copy(real_gocryptfs(), p.data_dir.join("bin/gocryptfs")).unwrap();

    let folder = p.home_dir.join("VaultFolder");
    fs::create_dir_all(folder.join("Default")).unwrap();
    fs::create_dir_all(folder.join("BadDir")).unwrap();
    fs::write(folder.join("Default/Bookmarks"), b"healthy-bookmarks").unwrap();
    // Corruptible files have distinct sizes (> 8 KiB) so we can locate their
    // ciphertext files reliably, while healthy siblings are tiny.
    fs::write(
        folder.join("Default/café résumé [1].log"),
        vec![0x33u8; 12288],
    )
    .unwrap();
    fs::write(folder.join("notes\\draft.log"), vec![0x44u8; 16384]).unwrap();
    fs::write(folder.join("notes\\\\draft.log"), b"healthy-double-slash").unwrap();
    fs::write(folder.join("BadDir/inside.txt"), b"inside-bad-dir").unwrap();

    private_tree(&p).unwrap();
    lock(&p, std::slice::from_ref(&folder), "test-pass", true).unwrap();
    let root = store(&p, &folder);

    // 1. Corrupt ciphertext blocks for the two large files (`café résumé [1].log` and `notes\draft.log`).
    // 2. Corrupt `gocryptfs.diriv` inside the subdirectory that holds `BadDir/inside.txt`
    //    (the dir with only 1 small file, distinct from `Default` which has 2 files).
    let mut corrupted_files = 0usize;
    let mut corrupted_diriv = false;
    let mut stack = vec![root.join("cipher")];
    while let Some(dir) = stack.pop() {
        let entries: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
        let non_meta: Vec<_> = entries
            .iter()
            .filter(|e| e.file_name() != "gocryptfs.conf" && e.file_name() != "gocryptfs.diriv")
            .collect();
        if dir != root.join("cipher")
            && non_meta.len() == 1
            && non_meta[0].path().is_file()
            && fs::metadata(non_meta[0].path()).unwrap().len() < 1024
        {
            let diriv = dir.join("gocryptfs.diriv");
            fs::set_permissions(&diriv, fs::Permissions::from_mode(0o600)).unwrap();
            fs::write(&diriv, b"short").unwrap();
            corrupted_diriv = true;
            continue;
        }
        for entry in non_meta {
            let ep = entry.path();
            if ep.is_dir() {
                stack.push(ep);
            } else if ep.is_file() && fs::metadata(&ep).unwrap().len() > 8192 {
                let mut bytes = fs::read(&ep).unwrap();
                let last = bytes.len() - 1;
                bytes[last] ^= 0xff;
                fs::write(&ep, &bytes).unwrap();
                corrupted_files += 1;
            }
        }
    }
    assert_eq!(corrupted_files, 2, "expected 2 corrupted ciphertext files");
    assert!(
        corrupted_diriv,
        "expected to corrupt BadDir/gocryptfs.diriv"
    );

    // Step 1: `remove_all_with_skip` surfaces all 3 damaged entries cleanly with
    // ungarbled UTF-8 (no `#303` octal escapes) and without aborting in space check.
    let err = crate::vault::remove_all_with_skip(&p, "test-pass", &[]).unwrap_err();
    let damaged = err.damaged.unwrap_or_else(|| {
        panic!("expected structured DamagedFiles, got: {}", err.message);
    });
    assert_eq!(damaged.folder, folder);
    assert_eq!(
        damaged.files,
        vec![
            "BadDir".to_string(),
            "Default/café résumé [1].log".to_string(),
            "notes\\draft.log".to_string(),
        ]
    );
    assert!(!err.message.contains("#303"), "{}", err.message);

    // Step 2: Confirming the skip restores every healthy file — crucially
    // including `notes\\draft.log` (two backslashes) — while omitting the 3 damaged paths.
    let msg =
        crate::vault::remove_all_with_skip(&p, "test-pass", &[(damaged.folder, damaged.files)])
            .unwrap();
    assert!(msg.contains("Skipped 3 damaged unreadable items"), "{msg}");
    assert_eq!(
        fs::read(folder.join("Default/Bookmarks")).unwrap(),
        b"healthy-bookmarks"
    );
    assert_eq!(
        fs::read(folder.join("notes\\\\draft.log")).unwrap(),
        b"healthy-double-slash"
    );
    assert!(!folder.join("notes\\draft.log").exists());
    assert!(!folder.join("Default/café résumé [1].log").exists());
    assert!(!folder.join("BadDir").exists());
    assert!(!root.exists());

    fs::remove_dir_all(&home).unwrap();
}

/// Delete a test's home: its locked folders are closed, so open them first.
fn remove_home(p: &AppPaths) {
    for folder in usable(p) {
        let _ = guard(&folder, false);
    }
    let _ = guard(&p.home_dir.join("moved/Private"), false);
    let _ = guard(&p.home_dir.join("moved/very_secret_files_pls"), false);
    let _ = guard(&p.home_dir.join("Notes"), false);
    let _ = guard(&p.home_dir.join("Docs/Private"), false);
    let _ = guard(&p.home_dir.join("Documents/very_secret_files_pls"), false);
    fs::remove_dir_all(&p.home_dir).unwrap();
}

/// Two locked folders, their import done, without gocryptfs.
fn enrolled_pair(label: &str) -> (AppPaths, [PathBuf; 2]) {
    let (p, first) = enrolled_but_deleted(label);
    let second = p.home_dir.join("Notes");
    let root = store(&p, &second);
    fs::create_dir_all(root.join("cipher")).unwrap();
    fs::write(root.join("path"), second.as_os_str().as_bytes()).unwrap();
    fs::write(root.join("mount-id"), b"1:1").unwrap();
    for folder in [&first, &second] {
        let root = store(&p, folder);
        fs::write(root.join("cipher/gocryptfs.conf"), b"{}").unwrap();
        sync::mark_imported(&root).unwrap();
        ensure_mount_point(&p, folder).unwrap();
        guard(folder, true).unwrap();
    }
    (p, [first, second])
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o777
}

/// The folder it's in moved away, with a link left in its place.
fn link_parent(p: &AppPaths, folder: &Path) {
    let parent = folder.parent().unwrap();
    let real = p.home_dir.join("moved");
    fs::rename(parent, &real).unwrap();
    std::os::unix::fs::symlink(&real, parent).unwrap();
}

#[test]
fn a_folder_behind_a_link_does_not_hide_the_others() {
    let (p, [moved, other]) = enrolled_pair("linked");
    link_parent(&p, &moved);
    assert!(unlocked_dirs(&p).unwrap().is_empty());
    assert_eq!(locked_count(&p), Ok(2));
    assert!(in_use(&p).unwrap().is_empty());
    assert_eq!(usable(&p), std::slice::from_ref(&other));
    // The one that's fine is still looked after.
    fs::remove_dir(&other).unwrap();
    assert_eq!(heal_missing(&p).unwrap(), [other]);
    // Changing the vault itself still needs all of it in order.
    assert!(registered(&p).is_err());
    remove_home(&p);
}

#[test]
fn a_record_that_cannot_be_read_never_reads_as_nothing_encrypted() {
    let (p, [first, second]) = enrolled_pair("record");
    fs::remove_file(store(&p, &first).join("path")).unwrap();
    assert_eq!(usable(&p), [second]);
    assert!(unlocked_dirs(&p).unwrap().is_empty());
    assert!(locked_count(&p).is_err());
    assert!(folders(&p).is_err());
    assert!(mount::lock_all(&p, &[], "", false).is_err(), "it says so");
    remove_home(&p);
}

#[test]
fn locking_everything_goes_past_a_folder_with_a_problem() {
    // Either one first: they're read in no order.
    for bad in [0, 1] {
        let (p, folders) = enrolled_pair("past");
        for folder in &folders {
            guard(folder, false).unwrap();
        }
        fs::write(folders[bad].join("stray"), b"x").unwrap();
        let error = mount::lock_all(&p, &[], "", false).unwrap_err();
        assert!(error.contains(folders[bad].to_str().unwrap()), "{error}");
        assert_eq!(mode(&folders[1 - bad]), 0, "the other one is closed");
        guard(&folders[bad], false).unwrap();
        remove_home(&p);
    }
}

#[test]
fn a_folder_left_open_is_closed_again() {
    let (p, [empty, used]) = enrolled_pair("left-open");
    guard(&empty, false).unwrap();
    guard(&used, false).unwrap();
    fs::write(used.join("mine"), b"x").unwrap();
    // Not while something works on the vault: it may be opening it.
    let working = operation_lock(&p).unwrap();
    seal_left_open(&p);
    assert_eq!(mode(&empty), 0o700);
    drop(working);
    // A program another test is starting holds a copy of the lock for a moment.
    let sealed = (0..50).any(|_| {
        seal_left_open(&p);
        mode(&empty) == 0 || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            false
        }
    });
    assert!(sealed);
    assert!(fs::write(empty.join("plain"), b"x").is_err() || unsafe { libc::geteuid() } == 0);
    assert_eq!(fs::read(used.join("mine")).unwrap(), b"x", "still in reach");
    // Its encrypted data is gone: it's an ordinary folder now.
    guard(&empty, false).unwrap();
    fs::remove_file(store(&p, &empty).join("cipher/gocryptfs.conf")).unwrap();
    seal_left_open(&p);
    assert_eq!(mode(&empty), 0o700);
    remove_home(&p);
}

/// Two folders really encrypted, in a home of their own, both locked.
fn live_pair(label: &str) -> (AppPaths, PathBuf, PathBuf) {
    let home = std::env::temp_dir().join(format!("bc-{label}-{}", unique()));
    fs::create_dir_all(&home).unwrap();
    let mut p = AppPaths::from_home(fs::canonicalize(&home).unwrap());
    p.local_disk = p.home_dir.join("goinfre");
    fs::create_dir(&p.local_disk).unwrap();
    let bin = p.data_dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for dir in [&p.home_dir.join(".local/share"), &p.data_dir, &bin] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::copy(real_gocryptfs(), bin.join("gocryptfs")).unwrap();
    fs::set_permissions(bin.join("gocryptfs"), fs::Permissions::from_mode(0o700)).unwrap();
    private_tree(&p).unwrap();
    let (a, b) = (p.home_dir.join("Docs/Private"), p.home_dir.join("Notes"));
    for dir in [&a, &b] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("old"), b"old").unwrap();
    }
    let new = [a.clone(), b.clone()];
    crate::vault::execute(&p, Mode::Encrypt, &new, test_pass(), None).unwrap();
    (p, a, b)
}

fn test_pass() -> Zeroizing<String> {
    Zeroizing::new("test".to_string())
}

fn open_one(p: &AppPaths, dir: &Path) {
    crate::vault::unlock_only(p, &[dir.to_path_buf()], test_pass(), None).unwrap();
    assert_eq!(fs::read(dir.join("old")).unwrap(), b"old");
}

fn lock_everything(p: &AppPaths) -> Result<()> {
    crate::vault::execute(p, Mode::Encrypt, &[], Zeroizing::default(), None).map(|_| ())
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_an_open_folder_beside_a_broken_one_is_seen_and_locked() {
    let (p, a, b) = live_pair("broken");
    open_one(&p, &b);
    link_parent(&p, &a);
    assert_eq!(unlocked_dirs(&p).unwrap(), [b.clone()].into());
    lock_everything(&p).unwrap();
    assert!(surely_locked(&b));
    // Unlocking everything opens what can be, and says what can't.
    let done = crate::vault::execute(&p, Mode::Decrypt, &[], test_pass(), None).unwrap();
    assert!(done.warnings[0].contains("Docs/Private stays locked"));
    assert_eq!(unlocked_dirs(&p).unwrap(), [b.clone()].into());
    // So does logging out.
    crate::vault::flush_on_logout(&p);
    assert!(surely_locked(&b));
    // The broken one while open: seen, and closed for good.
    let docs = p.home_dir.join("Docs");
    let moved = p.home_dir.join("moved");
    fs::remove_file(&docs).unwrap();
    fs::rename(&moved, &docs).unwrap();
    open_one(&p, &a);
    link_parent(&p, &a);
    assert_eq!(unlocked_dirs(&p).unwrap(), [a.clone()].into());
    // As on another computer, where the disk has another number.
    let mount_id = store(&p, &a).join("mount-id");
    let inode = fs::read_to_string(&mount_id).unwrap();
    let inode = inode.split_once(':').unwrap().1;
    fs::write(&mount_id, format!("1:{inode}")).unwrap();
    // A program working in it is seen behind the link too.
    let mut program = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(moved.join("Private"))
        .spawn()
        .unwrap();
    assert_eq!(in_use(&p).unwrap()[0].0, a);
    assert_eq!(lock_folder(&p, &a), Err(STILL_OPEN.into()));
    program.kill().unwrap();
    program.wait().unwrap();
    lock_everything(&p).unwrap();
    assert!(!still_mounted(&a));
    assert_eq!(mode(&moved.join("Private")), 0);
    remove_home(&p);
}

fn still_mounted(folder: &Path) -> bool {
    let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap();
    mounts.contains(&id(folder))
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_copy_put_where_an_open_folder_was_is_left_alone() {
    for all in [true, false] {
        let (p, a, _) = live_pair("copied");
        open_one(&p, &a);
        fs::rename(p.home_dir.join("Docs"), p.home_dir.join("moved")).unwrap();
        fs::create_dir_all(&a).unwrap();
        fs::write(a.join("copy"), b"mine").unwrap();
        if all {
            lock_everything(&p).unwrap();
        } else {
            lock_folder(&p, &a).unwrap();
        }
        assert!(!still_mounted(&a));
        assert_eq!(fs::read(a.join("copy")).unwrap(), b"mine");
        // Asked for again with the others, it isn't opened over the copy.
        open_one_fails(&p, &a);
        remove_home(&p);
    }
}

fn open_one_fails(p: &AppPaths, dir: &Path) {
    let dirs = [dir.to_path_buf()];
    assert!(crate::vault::unlock_only(p, &dirs, test_pass(), None).is_err());
    assert!(!still_mounted(dir));
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_folder_moved_away_while_open_is_still_locked() {
    let (p, a, _) = live_pair("moved");
    let (docs, moved) = (p.home_dir.join("Docs"), p.home_dir.join("moved"));
    for turn in 0..5 {
        open_one(&p, &a);
        fs::rename(&docs, &moved).unwrap();
        // Something else in its place, or nothing.
        if turn == 1 {
            fs::write(&docs, b"a file").unwrap();
        }
        // It isn't open where programs look for it, but it's open.
        assert!(unlocked_dirs(&p).unwrap().is_empty());
        // Sauron's next look at the vault doesn't take it for deleted.
        assert!(heal_missing(&p).unwrap().is_empty());
        assert_eq!(open_elsewhere(&p), [(a.clone(), moved.join("Private"))]);
        assert!(remove_encryption(&p, &a, "test").is_err());
        assert_eq!(locked_count(&p), Ok(1));
        match turn {
            0 | 1 => lock_everything(&p).unwrap(),
            2 => lock_folder(&p, &a).unwrap(),
            // Unlocked again, it's only open at its own path.
            3 => {
                let mut program = std::process::Command::new("sleep")
                    .arg("30")
                    .current_dir(moved.join("Private"))
                    .spawn()
                    .unwrap();
                let again =
                    || crate::vault::unlock_only(&p, std::slice::from_ref(&a), test_pass(), None);
                assert!(again().unwrap_err().contains("a program is using it"));
                program.kill().unwrap();
                program.wait().unwrap();
                again().unwrap();
                assert!(open_elsewhere(&p).is_empty());
                assert_eq!(unlocked_dirs(&p).unwrap(), [a.clone()].into());
                lock_everything(&p).unwrap();
            }
            _ => crate::vault::flush_on_logout(&p),
        }
        assert!(!still_mounted(&a), "turn {turn}");
        assert_eq!(mode(&moved.join("Private")), 0, "turn {turn}");
        // Put back, it opens as before.
        if turn == 1 {
            fs::remove_file(&docs).unwrap();
        } else if docs.exists() {
            let _ = guard(&a, false);
            fs::remove_dir_all(&docs).unwrap();
        }
        fs::rename(&moved, &docs).unwrap();
        let now = identity(&a).unwrap();
        fs::write(store(&p, &a).join("mount-id"), now).unwrap();
    }
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_lock_all_closes_the_open_folder_past_an_unreadable_record() {
    let (p, a, b) = live_pair("unreadable");
    open_one(&p, &b);
    fs::remove_file(store(&p, &a).join("path")).unwrap();
    // As the app asks: with every folder it lists.
    let listed = [a.clone(), b.clone()];
    let done = crate::vault::execute(&p, Mode::Encrypt, &listed, Zeroizing::default(), None);
    assert!(done.is_err(), "it says so");
    assert!(surely_locked(&b));
    assert_eq!(mode(&b), 0);
    let _ = guard(&a, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_lock_all_closes_the_open_folder_past_a_stray_file() {
    for turn in [0, 1] {
        let (p, a, b) = live_pair("stray");
        let (bad, open) = if turn == 0 { (a, b) } else { (b, a) };
        guard(&bad, false).unwrap();
        fs::write(bad.join("stray"), b"x").unwrap();
        guard(&bad, true).unwrap();
        open_one(&p, &open);
        let error = lock_everything(&p).unwrap_err();
        assert!(error.contains(bad.to_str().unwrap()), "{error}");
        assert!(surely_locked(&open));
        guard(&bad, false).unwrap();
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_folder_left_open_by_a_crash_takes_no_plain_files() {
    let (p, _, b) = live_pair("crash");
    open_one(&p, &b);
    // The session ends without Sauron: only the mount goes.
    unmount(&b, &id(&b)).unwrap();
    seal_left_open(&p);
    assert!(fs::write(b.join("plain"), b"x").is_err());
    open_one(&p, &b);
    // Open, it's left alone.
    seal_left_open(&p);
    assert_eq!(fs::read(b.join("old")).unwrap(), b"old");
    lock_everything(&p).unwrap();
    remove_home(&p);
}

/// Everything in the vault, unlocked together.
fn open_everything(p: &AppPaths) -> Result<Vec<String>> {
    crate::vault::execute(p, Mode::Decrypt, &[], test_pass(), None).map(|done| done.warnings)
}

fn new_project(p: &AppPaths) -> PathBuf {
    let project = p.home_dir.join("Project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("work"), b"work").unwrap();
    fs::write(project.join("draft"), b"draft").unwrap();
    fs::set_permissions(&project, fs::Permissions::from_mode(0o755)).unwrap();
    project
}

/// ~/Project as it's left when its import stops just before the swap.
fn stopped_before_the_swap(p: &AppPaths) -> PathBuf {
    let project = new_project(p);
    sync::enroll(p, &project, "test", &project, false).unwrap();
    exchange(&project, &backup(&project).join("original")).unwrap();
    fs::remove_file(store(p, &project).join(sync::IMPORTED)).unwrap();
    project
}

/// The same folder seen from a computer where the disk has another number.
fn other_device(file: &Path) {
    let was = fs::read_to_string(file).unwrap();
    fs::write(file, format!("1:{}", was.split_once(':').unwrap().1)).unwrap();
}

fn fifo(at: &Path) {
    let at = CString::new(at.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(at.as_ptr(), 0o600) }, 0);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_an_import_stopped_before_its_swap_takes_in_what_changed_since() {
    for elsewhere in [false, true] {
        let (p, ..) = live_pair("behind");
        let project = stopped_before_the_swap(&p);
        let root = store(&p, &project);
        if elsewhere {
            other_device(&root.join("mount-id"));
            other_device(&root.join("source-id"));
        }
        // Same size and date: only its contents tell.
        let made = fs::metadata(project.join("work")).unwrap().modified();
        fs::write(project.join("work"), b"more").unwrap();
        let work = File::options().write(true).open(project.join("work"));
        work.unwrap().set_modified(made.unwrap()).unwrap();
        fs::write(project.join("new"), b"new").unwrap();
        fs::remove_file(project.join("draft")).unwrap();
        // Locking needs no password, so it can't finish it, nor close it.
        assert!(lock_everything(&p).unwrap_err().contains("Unlock it"));
        assert!(lock_folder(&p, &project).is_err());
        assert_eq!(mode(&project), 0o755);

        let one = [project.clone()];
        crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
        let original = retained_backup(&p, &project).unwrap();
        for dir in [&project, &original] {
            assert_eq!(fs::read(dir.join("work")).unwrap(), b"more");
            assert_eq!(fs::read(dir.join("new")).unwrap(), b"new");
            assert!(!dir.join("draft").exists());
            assert_eq!(mode(dir), 0o755);
        }
        lock_everything(&p).unwrap();
        let _ = guard(&project, false);
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_an_original_emptied_before_the_swap_leaves_its_encrypted_copy_alone() {
    let (p, ..) = live_pair("emptied");
    let project = stopped_before_the_swap(&p);
    backup::empty(&project).unwrap();
    reguard_locked(&p);
    open_everything(&p).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_folder_that_cant_finish_encrypting_keeps_only_itself_closed() {
    let (p, a, b) = live_pair("cant-finish");
    let project = stopped_before_the_swap(&p);
    // Changed since, with something in it that can't be encrypted.
    fifo(&project.join("pipe"));
    let notes = open_everything(&p).unwrap();
    assert!(notes[0].contains("Project wasn't opened"), "{notes:?}");
    assert_eq!(unlocked_dirs(&p).unwrap(), [a, b].into());
    let one = [project.clone()];
    let error = crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap_err();
    assert!(error.contains("isn't encrypted yet"), "{error}");
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    assert_eq!(mode(&project), 0o755);
    lock_everything(&p).unwrap_err();
    assert!(unlocked_dirs(&p).unwrap().is_empty(), "the others close");
    // A wrong password is never only a note.
    let wrong = Zeroizing::new("wrong".to_string());
    assert!(crate::vault::execute(&p, Mode::Decrypt, &[], wrong, None).is_err());
    fs::remove_file(project.join("pipe")).unwrap();
    assert_eq!(open_everything(&p), Ok(Vec::new()));
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_another_folder_in_the_originals_place_is_never_copied_over_it() {
    let (p, ..) = live_pair("replaced");
    let project = stopped_before_the_swap(&p);
    let away = p.home_dir.join("Away");
    fs::rename(&project, &away).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(project.join("other"), b"other").unwrap();
    let one = [project.clone()];
    let error = crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap_err();
    assert!(error.contains("identity changed"), "{error}");
    assert_eq!(fs::read(project.join("other")).unwrap(), b"other");
    // Out of the way, the encrypted copy is as it was.
    fs::remove_dir_all(&project).unwrap();
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    assert!(!project.join("other").exists());
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
fn a_folder_known_by_its_inode_alone_is_a_mount_point_only_when_empty() {
    let (p, folder) = enrolled_but_deleted("inode");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("mine"), b"x").unwrap();
    let root = store(&p, &folder);
    fs::write(root.join("mount-id"), identity(&folder).unwrap()).unwrap();
    other_device(&root.join("mount-id"));
    fs::write(root.join("source-id"), b"1:1").unwrap();
    fs::create_dir_all(backup(&folder).join("original")).unwrap();
    assert!(finish_import(&p, &folder, "pw").is_err());
    assert!(!root.join(sync::IMPORTED).exists());
    fs::remove_file(folder.join("mine")).unwrap();
    finish_import(&p, &folder, "pw").unwrap();
    assert!(root.join(sync::IMPORTED).exists());
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_backup_beside_the_folder_is_known_where_the_disk_has_another_number() {
    let (p, ..) = live_pair("beside");
    let project = new_project(&p);
    sync::enroll(&p, &project, "test", &project, false).unwrap();
    let root = store(&p, &project);
    other_device(&root.join("source-id"));
    let saved = retained_backup(&p, &project).unwrap();
    assert_eq!(fs::read(saved.join("work")).unwrap(), b"work");
    // Never deleted before the encrypted copy is known to be complete.
    fs::remove_file(root.join(sync::IMPORTED)).unwrap();
    assert!(delete_backup(&p, &project, "test").is_err());
    assert!(saved.exists());
    sync::mark_imported(&root).unwrap();
    delete_backup(&p, &project, "test").unwrap();
    assert!(!saved.exists());
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_removal_stopped_after_its_swap_finishes_with_a_pipe_and_a_socket_inside() {
    for elsewhere in [false, true] {
        let (p, a, _) = live_pair("swapped");
        open_one(&p, &a);
        fifo(&a.join("pipe"));
        // Socket addresses are short: through the open folder.
        let dir = File::open(&a).unwrap();
        let short = format!("/proc/self/fd/{}/socket", dir.as_raw_fd());
        drop(std::os::unix::net::UnixListener::bind(short).unwrap());
        drop(dir);
        // The folder it's in can't be read: it stops right after the swap.
        let docs = a.parent().unwrap();
        fs::set_permissions(docs, fs::Permissions::from_mode(0o300)).unwrap();
        let stopped = remove_encryption(&p, &a, "test");
        fs::set_permissions(docs, fs::Permissions::from_mode(0o755)).unwrap();
        stopped.unwrap_err();
        assert_eq!(removal_paths(&p).unwrap(), std::slice::from_ref(&a));
        assert_eq!(fs::read(a.join("old")).unwrap(), b"old", "swapped");
        if elsewhere {
            for name in ["mount-id", "restore-record", "source-id"] {
                other_device(&store(&p, &a).join(name));
            }
        }
        remove_encryption(&p, &a, "test").unwrap();
        assert!(!managed(&p, &a));
        assert_eq!(fs::read(a.join("old")).unwrap(), b"old");
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_files_saved_into_a_locked_folder_stay_in_reach() {
    let (p, _, b) = live_pair("saved");
    // The session ends without Sauron, and a file is saved into the folder.
    open_one(&p, &b);
    unmount(&b, &id(&b)).unwrap();
    fs::write(b.join("thesis"), b"today").unwrap();
    let one = std::slice::from_ref(&b);
    let tries: [(&str, &dyn Fn() -> Result<()>); 5] = [
        ("unlock it", &|| {
            crate::vault::unlock_only(&p, one, test_pass(), None).map(|_| ())
        }),
        ("unlock all", &|| open_everything(&p).map(|_| ())),
        ("add it", &|| {
            crate::vault::add_folders(&p, one, test_pass(), None, false).map(|_| ())
        }),
        ("lock it", &|| lock_folder(&p, &b)),
        ("lock all", &|| lock_everything(&p)),
    ];
    for (what, refused) in tries {
        // Open, or closed by an earlier version.
        for closed in [false, true] {
            guard(&b, closed).unwrap();
            assert!(refused().is_err(), "{what}");
            assert_eq!(mode(&b), 0o700, "{what}");
            assert_eq!(fs::read(b.join("thesis")).unwrap(), b"today");
            assert_eq!(occupied_entries(&b), 1);
        }
    }
    assert_eq!(clear_locked_folder(&p, &b, "test"), Ok(1));
    open_one(&p, &b);
    lock_everything(&p).unwrap();
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_files_in_plain_sight_are_known_until_the_job_is_finished() {
    let (p, a, _) = live_pair("plain");
    assert!(in_plain_sight(&p).is_empty());
    let project = stopped_before_the_swap(&p);
    assert_eq!(
        in_plain_sight(&p),
        [(project.clone(), Plain::NotYet)].into()
    );
    // Finished as "Finish encrypting" does.
    let one = [project.clone()];
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    assert!(in_plain_sight(&p).is_empty());
    lock_everything(&p).unwrap();
    // Its parent can't be written to disk: it stops right after its files
    // came back.
    let docs = a.parent().unwrap();
    fs::set_permissions(docs, fs::Permissions::from_mode(0o300)).unwrap();
    let stopped = remove_encryption(&p, &a, "test");
    fs::set_permissions(docs, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(stopped.is_err());
    assert_eq!(fs::read(a.join("old")).unwrap(), b"old");
    assert_eq!(in_plain_sight(&p), [(a.clone(), Plain::Back)].into());
    remove_encryption(&p, &a, "test").unwrap();
    assert!(in_plain_sight(&p).is_empty() && !managed(&p, &a));
    let _ = guard(&project, false);
    remove_home(&p);
}

/// Comparisons while a folder is encrypted in place: its new copy, then once
/// more before the swap. What's saved right after that one was never compared.
#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_what_is_saved_during_the_last_check_is_in_the_encrypted_folder() {
    for backed_up in [true, false] {
        let (p, ..) = live_pair("last-check");
        if !backed_up {
            // No room for a backup: DELETE was typed.
            fs::remove_dir_all(&p.local_disk).unwrap();
        }
        let project = new_project(&p);
        let (new, old) = (project.join("late"), project.join("work"));
        // As long as before, and within the same second.
        let made = fs::metadata(&old).unwrap().modified().unwrap();
        let since = made.duration_since(std::time::UNIX_EPOCH).unwrap();
        let nudge = if since.subsec_nanos() < 500_000_000 {
            1
        } else {
            -1
        };
        let over = moves::after_comparison(2, move || {
            fs::write(new, b"late").unwrap();
            fs::write(&old, b"more").unwrap();
            let step = std::time::Duration::from_nanos(1000);
            let dated = if nudge > 0 { made + step } else { made - step };
            let work = File::options().write(true).open(&old).unwrap();
            work.set_modified(dated).unwrap();
        });
        let one = std::slice::from_ref(&project);
        crate::vault::add_folders(&p, one, test_pass(), None, !backed_up).unwrap();
        drop(over);
        assert_eq!(fs::read(project.join("late")).unwrap(), b"late");
        assert_eq!(fs::read(project.join("work")).unwrap(), b"more");
        assert_eq!(retained_backup(&p, &project).is_some(), backed_up);
        lock_everything(&p).unwrap();
        let _ = guard(&project, false);
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_swap_stopped_before_its_last_look_takes_it_at_the_next_unlock() {
    let (p, ..) = live_pair("swapped");
    let project = stopped_before_the_swap(&p);
    let saved = backup(&project).join("original");
    fs::write(store(&p, &project).join(sync::SWAPPING), b"1").unwrap();
    exchange(&project, &saved).unwrap();
    fs::write(saved.join("late"), b"late").unwrap();
    // Locking asks for no password: it stays closed, and unfinished.
    lock_everything(&p).unwrap();
    assert!(closed(&project) && !store(&p, &project).join(sync::IMPORTED).exists());
    let error = delete_backup(&p, &project, "test").unwrap_err();
    assert!(error.contains("hasn't finished encrypting"), "{error}");
    // A wrong password leaves it closed.
    let one = [project.clone()];
    let wrong = Zeroizing::new("wrong".to_string());
    crate::vault::unlock_only(&p, &one, wrong, None).unwrap_err();
    assert!(closed(&project) && in_plain_sight(&p).is_empty());
    // Also with all of them asked for, this one alone in the vault or not.
    let wrong = Zeroizing::new("wrong".to_string());
    crate::vault::execute(&p, Mode::Decrypt, &[], wrong, None).unwrap_err();
    assert!(closed(&project));
    // A program inside the original could still change it: that goes back.
    let mut sleep = std::process::Command::new("sleep");
    let mut sleep = sleep.arg("60").current_dir(&saved).spawn().unwrap();
    let error = crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap_err();
    sleep.kill().unwrap();
    sleep.wait().unwrap();
    assert!(error.contains("isn't encrypted yet"), "{error}");
    assert_eq!(fs::read(project.join("late")).unwrap(), b"late");
    assert_eq!(
        in_plain_sight(&p),
        [(project.clone(), Plain::NotYet)].into()
    );
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    assert_eq!(fs::read(project.join("late")).unwrap(), b"late");
    assert_eq!(fs::read(saved.join("late")).unwrap(), b"late");
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_copy_on_the_local_disk_is_no_backup_until_its_whole() {
    let names = |p: &AppPaths| -> Vec<String> {
        let dir = fs::read_dir(p.local_disk.join("sauron-backups")).unwrap();
        dir.map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains("Project"))
            .collect()
    };
    // Its last comparison there: the first of all when it's moved first.
    for (plan, last) in [(backup::Plan::BackupAfter, 4), (backup::Plan::MoveFirst, 1)] {
        let (p, ..) = live_pair("cut");
        let project = new_project(&p);
        // Not new: rsync leaves a time that's right to the second.
        let before = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        File::open(&project).unwrap().set_modified(before).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let seen = p.clone();
        let over = moves::after_comparison(last, move || tell.send(names(&seen)).unwrap());
        import(&p, &project, "test", plan).unwrap();
        drop(over);
        let during = told.recv().unwrap();
        assert!(
            during.len() == 1 && during[0].starts_with(".copying-"),
            "{during:?}"
        );
        let kept = retained_backup(&p, &project).unwrap();
        assert_eq!(names(&p), [kept.file_name().unwrap().to_str().unwrap()]);
        // One a power cut left: nothing mentions it, so it goes. Not while a
        // vault job runs, as it could be that job's.
        let left = kept.with_file_name(".copying-Project-1");
        mkdir(&left).unwrap();
        fs::write(left.join("work"), b"work").unwrap();
        let lock = operation_lock(&p).unwrap();
        backup::clear_cut_short(&p);
        assert!(left.exists());
        drop(lock);
        backup::clear_cut_short(&p);
        assert_eq!(names(&p).len(), 1);
        assert_eq!(fs::read(kept.join("work")).unwrap(), b"work");
        let _ = guard(&project, false);
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_folder_is_encrypted_again_beside_its_older_original() {
    let (p, ..) = live_pair("again");
    // Stopped part way, then finished by Unlock: the original stays beside.
    let project = stopped_before_the_swap(&p);
    let one = [project.clone()];
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    crate::vault::remove_items(&p, &one, "test").unwrap();
    fs::write(project.join("work"), b"newer").unwrap();
    let done = crate::vault::add_folders(&p, &one, test_pass(), None, false).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"newer");
    let start = format!(".screenguard-original-{}-", id(&project));
    let older = fs::read_dir(&p.home_dir).unwrap().find_map(|e| {
        let name = e.unwrap().file_name().into_string().unwrap();
        name.starts_with(&start)
            .then(|| p.home_dir.join(name).join("original"))
    });
    let older = older.unwrap();
    assert_eq!(fs::read(older.join("work")).unwrap(), b"work");
    let said = |w: &String| w.contains(older.to_str().unwrap());
    assert!(done.warnings.iter().any(said), "{:?}", done.warnings);
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_damaged_folder_is_called_one_and_its_encrypted_files_stay() {
    // The small file that names its files, missing or damaged.
    for missing in [true, false] {
        let (p, a, _) = live_pair("damaged-dir");
        open_one(&p, &a);
        fs::create_dir(a.join("photos")).unwrap();
        for n in 1..=3 {
            fs::write(a.join(format!("photos/{n}.jpg")), b"picture").unwrap();
        }
        lock_everything(&p).unwrap();
        let entries = fs::read_dir(store(&p, &a).join("cipher")).unwrap();
        let mut dirs = entries.map(|e| e.unwrap().path()).filter(|e| e.is_dir());
        let photos = dirs.next().unwrap();
        let names = photos.join("gocryptfs.diriv");
        fs::set_permissions(&names, fs::Permissions::from_mode(0o600)).unwrap();
        if missing {
            fs::remove_file(&names).unwrap();
        } else {
            fs::write(&names, b"short").unwrap();
        }
        let one = [a.clone()];
        let error = crate::vault::remove_items_with_skip(&p, &one, "test", &[]).unwrap_err();
        assert!(
            error.message.starts_with("1 folder cannot be read"),
            "{}",
            error.message
        );
        let damaged = error.damaged.unwrap();
        assert_eq!(damaged.files, ["photos"]);
        assert_eq!(damaged.folders, ["photos"]);
        let skip = [(damaged.folder, damaged.files)];
        let said = crate::vault::remove_items_with_skip(&p, &one, "test", &skip).unwrap();
        assert_eq!(fs::read(a.join("old")).unwrap(), b"old");
        let kept = fs::read_dir(&p.vault_dir).unwrap().find_map(|e| {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with(".kept-").then_some(path)
        });
        let kept = kept.expect("its encrypted files are kept");
        assert!(said.contains(kept.to_str().unwrap()), "{said}");
        let photos = kept.join("cipher").join(photos.file_name().unwrap());
        assert!(fs::read_dir(photos).unwrap().count() >= 3);
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_wrong_password_is_refused_with_everything_open() {
    let (p, a, _) = live_pair("any");
    open_everything(&p).unwrap();
    let wrong = || Zeroizing::new("wrong".to_string());
    crate::vault::execute(&p, Mode::Decrypt, &[], wrong(), None).unwrap_err();
    crate::vault::unlock_only(&p, std::slice::from_ref(&a), wrong(), None).unwrap_err();
    crate::vault::execute(&p, Mode::Decrypt, &[], test_pass(), None).unwrap();
    assert_eq!(unlocked_dirs(&p).unwrap().len(), 2);
    lock_everything(&p).unwrap();
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_removing_encryption_never_asks_for_the_desktops_keyring() {
    use crate::face::keyring::fake::LOCKED;
    for all in [true, false] {
        let (p, a, b) = live_pair("ring");
        LOCKED.set(true);
        let done = if all {
            crate::vault::remove_all(&p, "test")
        } else {
            crate::vault::remove_items(&p, &[a, b], "test")
        };
        let still_locked = LOCKED.replace(false);
        done.unwrap();
        assert!(still_locked, "it asked to unlock it");
        remove_home(&p);
    }
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_an_old_original_never_undoes_what_was_written_since() {
    // As versions before 0.6.1 left it: no word that the import is complete,
    // and the original still beside the folder.
    let (p, ..) = live_pair("very-old");
    let project = new_project(&p);
    sync::enroll(&p, &project, "test", &project, false).unwrap();
    let one = [project.clone()];
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    fs::write(project.join("work"), b"edited since").unwrap();
    fs::write(project.join("new"), b"new").unwrap();
    lock_everything(&p).unwrap();
    fs::remove_file(store(&p, &project).join(sync::IMPORTED)).unwrap();
    let saved = backup(&project).join("original");
    assert_eq!(fs::read(saved.join("work")).unwrap(), b"work");
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"edited since");
    assert_eq!(fs::read(project.join("new")).unwrap(), b"new");
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_an_import_stopped_once_its_placeholder_was_closed_still_finishes() {
    for mode in [0o000, 0o200] {
        let (p, ..) = live_pair("shut-placeholder");
        let project = stopped_before_the_swap(&p);
        fs::write(store(&p, &project).join(sync::SWAPPING), b"1").unwrap();
        let saved = backup(&project).join("original");
        fs::set_permissions(&saved, fs::Permissions::from_mode(mode)).unwrap();
        let one = [project.clone()];
        crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
        assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
        let root = store(&p, &project);
        assert!(root.join(sync::IMPORTED).exists() && !root.join(sync::SWAPPING).exists());
        lock_everything(&p).unwrap();
        let _ = guard(&project, false);
        remove_home(&p);
    }
}
