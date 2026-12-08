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
}

/// Adding a folder whose move to the local disk was cut short (it's empty,
/// its files are in the backup) finishes that move: it never becomes a new,
/// empty encrypted folder with the files left behind.
#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_adding_a_folder_resumes_its_interrupted_move() {
    let home = std::env::temp_dir().join(format!("bc-resume-{}", unique()));
    fs::create_dir_all(&home).unwrap();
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
    let pw = || Zeroizing::new("test".to_string());

    // One folder already encrypted.
    let alpha = home.join("Alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("note"), b"alpha").unwrap();
    crate::vault::execute(&p, Mode::Encrypt, std::slice::from_ref(&alpha), pw(), None).unwrap();

    // Project's move was cut short right after it was emptied: the files
    // are only in the backup, and the move is noted.
    let project = home.join("Project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("thesis"), b"two years of work").unwrap();
    let kept = backup::to_local_disk(&p, &project, &project).unwrap();
    sync_contents(&project, &kept, true).unwrap();
    let stage = Temp::new(&p.vault_dir).unwrap();
    backup::record(&stage.0, &kept).unwrap();
    move_new(&stage.0, &move_journal(&p, &project)).unwrap();
    backup::empty(&project).unwrap();
    assert!(fs::read_dir(&project).unwrap().next().is_none());

    // Adding it again finishes the move: the files are in its encrypted copy.
    crate::vault::add_folders(&p, std::slice::from_ref(&project), pw(), None, false).unwrap();
    assert_eq!(
        fs::read(project.join("thesis")).unwrap(),
        b"two years of work"
    );
    assert!(!move_journal(&p, &project).exists(), "the move is done");
    assert_eq!(retained_backup(&p, &project), Some(kept));

    crate::vault::execute(&p, Mode::Encrypt, &[], Zeroizing::default(), None).unwrap();
    for dir in [&alpha, &project] {
        crate::vault::remove_encryption(&p, dir, "test").unwrap();
    }
    assert_eq!(
        fs::read(project.join("thesis")).unwrap(),
        b"two years of work"
    );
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
    let src =
        PathBuf::from(std::env::var_os("HOME").unwrap()).join(".local/share/sauron/bin/gocryptfs");
    fs::create_dir_all(p.data_dir.join("bin")).unwrap();
    fs::copy(&src, p.data_dir.join("bin/gocryptfs")).unwrap();

    let folder = p.home_dir.join("Secret");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("doc.txt"), b"hello-remove").unwrap();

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
    assert!(chrome_skip.iter().any(|pat| pat == "BrowserMetrics/"));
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

    sync_files(&src, &dst, &chrome_skip, SyncMode::CopyPlain).unwrap();
    sync_files(&src, &dst, &chrome_skip, SyncMode::Verify).unwrap();

    assert_eq!(fs::read(dst.join("Local State")).unwrap(), b"ok");
    assert!(!dst.join(".Trash-101700").exists());
    assert!(!dst.join("BrowserMetrics").exists());
    assert_eq!(
        fs::read(dst.join("sub/.Trash-101700/keep.txt")).unwrap(),
        b"nested"
    );
}
