//! Moves to the local disk that were interrupted, and their notes.
use super::*;
use crate::vault::overlay::moves::{no_longer_untouched, set_aside};

/// Notes are on people's disks, and other versions read them: their names
/// and what they hold never change. Written out here on purpose.
#[test]
fn a_move_is_noted_as_every_version_reads_it() {
    let p = plain_home("noted");
    let project = new_project(&p);
    let kept = backup::to_local_disk(&p, &project, &project).unwrap();
    note_move(&p, &project, &kept).unwrap();
    let note = p.vault_dir.join(format!(".move-{}", id(&project)));
    let mut names: Vec<String> = fs::read_dir(&note)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["backup-path", "computer", "path", "size"]);
    let read = |name: &str| fs::read_to_string(note.join(name)).unwrap();
    assert_eq!(read("backup-path"), kept.to_str().unwrap());
    assert_eq!(read("path"), project.to_str().unwrap());
    let here = crate::share::discovery::local_hostname();
    assert_eq!(read("computer"), here);
    let size = space::sizes(&kept, &p.vault_dir).unwrap().plain;
    assert_eq!(read("size"), size.to_string());
    fs::remove_dir_all(&p.home_dir).unwrap();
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

/// gocryptfs that can't open anything, and does `also` first.
fn break_gocryptfs(p: &AppPaths, also: &str) -> impl FnOnce() {
    let bin = p.data_dir.join("bin/gocryptfs");
    let real = p.data_dir.join("bin/real");
    fs::rename(&bin, &real).unwrap();
    let init = format!(
        "case \"$*\" in *-init*) exec '{}' \"$@\";; esac",
        real.display()
    );
    fs::write(&bin, format!("#!/bin/sh\n{init}\n{also}\nexit 19\n")).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    move || fs::rename(real, bin).unwrap()
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_files_put_back_after_a_failed_move_can_be_used_then_encrypted() {
    let (p, ..) = live_pair("put-back");
    let project = new_project(&p);
    let mend = break_gocryptfs(&p, "");
    let error = import(&p, &project, "test", backup::Plan::MoveFirst).unwrap_err();
    mend();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    assert!(!move_journal(&p, &project).exists());
    // The backup stays, and the message says where.
    let mut backups = fs::read_dir(p.local_disk.join("sauron-backups")).unwrap();
    let kept = backups.find_map(|e| {
        let path = e.unwrap().path();
        error.contains(path.to_str().unwrap()).then_some(path)
    });
    assert_eq!(fs::read(kept.unwrap().join("work")).unwrap(), b"work");
    fs::write(project.join("work"), b"more work").unwrap();
    fs::remove_file(project.join("draft")).unwrap();
    let one = std::slice::from_ref(&project);
    crate::vault::add_folders(&p, one, test_pass(), None, false).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"more work");
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

/// The files of a noted move back in their folder, `work` changed since.
fn put_back_and_used(p: &AppPaths, project: &Path) -> PathBuf {
    let kept = backup::to_local_disk(p, project, project).unwrap();
    note_move(p, project, &kept).unwrap();
    fs::write(project.join("work"), b"more work").unwrap();
    let later = SystemTime::now() + std::time::Duration::from_secs(60);
    let work = File::options().write(true).open(project.join("work"));
    work.unwrap().set_modified(later).unwrap();
    kept
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_an_old_note_starts_over_when_the_folder_has_everything() {
    let (p, ..) = live_pair("old-note");
    let project = new_project(&p);
    let kept = put_back_and_used(&p, &project);
    let one = std::slice::from_ref(&project);
    let done = crate::vault::add_folders(&p, one, test_pass(), None, false).unwrap();
    assert!(done
        .warnings
        .iter()
        .any(|w| w.contains(kept.to_str().unwrap())));
    assert_eq!(fs::read(project.join("work")).unwrap(), b"more work");
    assert_eq!(fs::read(kept.join("work")).unwrap(), b"work");
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

fn plain_home(label: &str) -> AppPaths {
    let home = std::env::temp_dir().join(format!("bc-{label}-{}", unique()));
    fs::create_dir_all(home.join("goinfre")).unwrap();
    let mut p = AppPaths::from_home(home.clone());
    p.local_disk = home.join("goinfre");
    private_tree(&p).unwrap();
    p
}

#[test]
fn a_noted_backup_is_deleted_only_when_the_folder_has_all_of_it() {
    let p = plain_home("noted");
    let project = new_project(&p);
    let kept = put_back_and_used(&p, &project);
    fs::rename(project.join("draft"), p.home_dir.join("draft")).unwrap();
    let error = delete_backup(&p, &project, "").unwrap_err();
    assert!(error.contains(kept.to_str().unwrap()), "{error}");
    assert_eq!(fs::read(kept.join("draft")).unwrap(), b"draft");
    assert!(move_journal(&p, &project).exists());
    fs::rename(p.home_dir.join("draft"), project.join("draft")).unwrap();
    delete_backup(&p, &project, "").unwrap();
    assert!(!kept.exists() && !move_journal(&p, &project).exists());
    assert_eq!(fs::read(project.join("work")).unwrap(), b"more work");
    // With neither an encrypted copy nor a note.
    let error = delete_backup(&p, &project, "").unwrap_err();
    assert!(error.contains("no longer at the recorded path"), "{error}");
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn a_half_made_copy_goes_only_while_the_backup_is_whole() {
    let p = plain_home("half-made");
    let project = new_project(&p);
    let kept = backup::to_local_disk(&p, &project, &project).unwrap();
    note_move(&p, &project, &kept).unwrap();
    for (name, tag) in [
        (".import-1", id(&project)),
        (".import-2", "sg-other".into()),
    ] {
        let stage = p.vault_dir.join(name);
        mkdir(&stage).unwrap();
        fs::write(stage.join("tag"), tag).unwrap();
    }
    let found = || leftover_copies(&p, &project, &kept);
    assert_eq!(found(), [p.vault_dir.join(".import-1")]);
    // Part of the backup was cleared: the copy could have what's missing.
    fs::remove_file(kept.join("draft")).unwrap();
    assert!(found().is_empty());
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_move_cut_short_says_where_the_files_are_until_its_finished() {
    let (mut p, ..) = live_pair("cut-short");
    let project = new_project(&p);
    // Something written into the emptied folder keeps the files from being
    // put back, as a session that ends there does.
    let (dir, x) = (project.display(), project.join("x"));
    let write = format!("chmod 700 '{dir}'; touch '{}'", x.display());
    let mend = break_gocryptfs(&p, &write);
    import(&p, &project, "test", backup::Plan::MoveFirst).unwrap_err();
    mend();
    fs::remove_file(project.join("x")).unwrap();
    let half = p.vault_dir.join(".import-half");
    mkdir(&half).unwrap();
    fs::write(half.join("tag"), id(&project)).unwrap();

    let found = unfinished_moves(&p, &[]);
    let [left] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!(left.folder.as_ref(), Some(&project));
    assert!(left.here && left.emptied);
    assert_eq!(fs::read(left.backup.join("work")).unwrap(), b"work");
    assert!(left.says().contains(left.backup.to_str().unwrap()));
    // On another computer, which has a local disk of its own.
    let local = std::mem::replace(&mut p.local_disk, p.home_dir.join("other-disk"));
    fs::create_dir(&p.local_disk).unwrap();
    fs::write(move_journal(&p, &project).join("computer"), "c1r2p3").unwrap();
    let there = unfinished_moves(&p, &[]).remove(0).says();
    assert!(there.contains("on the computer c1r2p3"), "{there}");
    let one = std::slice::from_ref(&project);
    let add = || crate::vault::add_folders(&p, one, test_pass(), None, false).map(|_| ());
    assert_eq!(add(), Err(there));
    // An older version's note says neither the folder nor the computer.
    fs::remove_file(move_journal(&p, &project).join("computer")).unwrap();
    fs::remove_file(move_journal(&p, &project).join("path")).unwrap();
    assert_eq!(unfinished_moves(&p, &[])[0].folder, None);
    assert_eq!(unfinished_moves(&p, one)[0].folder.as_ref(), Some(&project));

    p.local_disk = local;
    crate::vault::add_folders(&p, one, test_pass(), None, false).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    assert!(unfinished_moves(&p, one).is_empty());
    assert!(!half.exists());
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_removing_encryption_drops_the_note_of_a_move_stopped_at_its_very_end() {
    let (p, ..) = live_pair("late-note");
    let project = new_project(&p);
    let kept = backup::to_local_disk(&p, &project, &project).unwrap();
    note_move(&p, &project, &kept).unwrap();
    backup::empty(&project).unwrap();
    sync::enroll(&p, &project, "test", &kept, true).unwrap();
    assert!(unfinished_moves(&p, &[]).is_empty(), "it's encrypted");
    let said = remove_encryption(&p, &project, "test").unwrap();
    assert!(said.contains(kept.to_str().unwrap()), "{said}");
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    assert_eq!(fs::read(kept.join("work")).unwrap(), b"work");
    assert_eq!(unfinished_moves(&p, &[]), []);
    remove_home(&p);
}

/// Another program at work: `then` is done right after this thread's `nth`
/// comparison, until what this returns is dropped.
pub(super) fn after_comparison(nth: usize, then: impl FnOnce() + 'static) -> impl Drop {
    struct Over;
    impl Drop for Over {
        fn drop(&mut self) {
            sync::AFTER_COMPARING.set(None);
        }
    }
    let (mut count, mut then) = (0, Some(then));
    sync::AFTER_COMPARING.set(Some(Box::new(move || {
        count += 1;
        if count == nth {
            then.take().unwrap()();
        }
    })));
    Over
}

fn backups(p: &AppPaths) -> usize {
    fs::read_dir(p.local_disk.join("sauron-backups")).map_or(0, |d| d.count())
}

/// Its files are in it, and nothing of the move is left anywhere.
fn untouched(p: &AppPaths, project: &Path) {
    assert_eq!(fs::read(project.join("draft")).unwrap(), b"draft");
    assert_eq!(mode(project), 0o755);
    assert!(!move_journal(p, project).exists() && !backup(project).exists());
    assert_eq!(backups(p), 0);
}

#[test]
fn what_is_saved_while_a_move_is_checked_stops_it() {
    let p = plain_home("late");
    let project = new_project(&p);
    let (new, old) = (project.join("late"), project.join("work"));
    let over = after_comparison(1, move || {
        fs::write(new, b"late").unwrap();
        fs::write(old, b"newer").unwrap();
    });
    let error = import(&p, &project, "test", backup::Plan::MoveFirst).unwrap_err();
    drop(over);
    assert!(error.contains("isn't encrypted yet"), "{error}");
    assert_eq!(fs::read(project.join("late")).unwrap(), b"late");
    assert_eq!(fs::read(project.join("work")).unwrap(), b"newer");
    untouched(&p, &project);
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn a_program_that_opened_the_folder_meanwhile_stops_a_move() {
    let p = plain_home("inside");
    let project = new_project(&p);
    let inside = project.clone();
    let (tell, told) = std::sync::mpsc::channel();
    let over = after_comparison(1, move || {
        let mut sleep = std::process::Command::new("sleep");
        tell.send(sleep.arg("60").current_dir(inside).spawn().unwrap())
            .unwrap();
    });
    let error = import(&p, &project, "test", backup::Plan::MoveFirst).unwrap_err();
    drop(over);
    let mut sleep = told.recv().unwrap();
    sleep.kill().unwrap();
    sleep.wait().unwrap();
    assert!(error.contains("Close the programs"), "{error}");
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    untouched(&p, &project);
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_nothing_can_be_saved_into_a_folder_once_its_last_check_began() {
    let (p, ..) = live_pair("shut");
    let project = new_project(&p);
    let new = project.join("late");
    let (tell, told) = std::sync::mpsc::channel();
    let over = after_comparison(2, move || {
        tell.send(fs::write(new, b"late").map_err(|e| e.kind()))
            .unwrap()
    });
    import(&p, &project, "test", backup::Plan::MoveFirst).unwrap();
    drop(over);
    assert_eq!(told.recv(), Ok(Err(io::ErrorKind::PermissionDenied)));
    assert!(!backup(&project).exists() && !move_journal(&p, &project).exists());
    let one = [project.clone()];
    crate::vault::unlock_only(&p, &one, test_pass(), None).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    lock_everything(&p).unwrap();
    let _ = guard(&project, false);
    remove_home(&p);
}

/// A noted move of ~/Project, as it's left when it stops with the original
/// set aside.
fn stopped_aside(p: &AppPaths) -> (PathBuf, PathBuf, PathBuf) {
    let project = new_project(p);
    let kept = backup::to_local_disk(p, &project, &project).unwrap();
    note_move(p, &project, &kept).unwrap();
    let aside = set_aside(&project).unwrap().unwrap();
    assert!(closed(&project));
    assert_eq!(mode(&aside), 0o755);
    (project, kept, aside)
}

#[test]
fn an_original_left_aside_is_back_the_next_time_sauron_starts() {
    let p = plain_home("aside");
    let (project, _, aside) = stopped_aside(&p);
    // A change its backup doesn't have.
    fs::write(aside.join("work"), b"newer").unwrap();
    seal_left_open(&p);
    assert_eq!(fs::read(project.join("work")).unwrap(), b"newer");
    assert_eq!(mode(&project), 0o755);
    assert!(!backup(&project).exists());
    assert!(!unfinished_moves(&p, &[])[0].emptied);
    // Not while another job has the vault: it's aside on purpose.
    set_aside(&project).unwrap();
    let lock = operation_lock(&p).unwrap();
    seal_left_open(&p);
    assert!(closed(&project));
    drop(lock);
    // Nor over files that are there: both are kept.
    guard(&project, false).unwrap();
    fs::write(project.join("mine"), b"mine").unwrap();
    let error = tidy_move(&p, &project).unwrap_err();
    assert!(error.contains(aside.to_str().unwrap()), "{error}");
    assert_eq!(fs::read(project.join("mine")).unwrap(), b"mine");
    assert_eq!(fs::read(aside.join("work")).unwrap(), b"newer");
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
fn a_checked_original_half_deleted_goes_only_while_its_backup_is_whole() {
    for whole in [true, false] {
        let p = plain_home("half-gone");
        let (project, kept, aside) = stopped_aside(&p);
        fs::rename(&aside, backup(&project).join("checked")).unwrap();
        fs::remove_file(backup(&project).join("checked/draft")).unwrap();
        if !whole {
            fs::remove_file(kept.join("work")).unwrap();
        }
        tidy_move(&p, &project).unwrap();
        assert_eq!(project.join("work").exists(), !whole);
        assert!(!closed(&project) && !backup(&project).exists());
        assert!(move_journal(&p, &project).exists());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }
}

#[test]
fn erasing_the_vault_puts_back_an_original_left_aside() {
    let p = plain_home("erase-aside");
    let (project, ..) = stopped_aside(&p);
    undo_moves(&p).unwrap();
    assert_eq!(fs::read(project.join("work")).unwrap(), b"work");
    assert!(!backup(&project).exists());
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_move_stopped_with_the_original_aside_finishes_with_its_last_changes() {
    for half_deleted in [false, true] {
        let (p, ..) = live_pair("aside");
        let (project, _, aside) = stopped_aside(&p);
        if half_deleted {
            fs::rename(&aside, backup(&project).join("checked")).unwrap();
            fs::remove_file(backup(&project).join("checked/work")).unwrap();
        } else {
            fs::write(aside.join("work"), b"newer").unwrap();
            let later = SystemTime::now() + std::time::Duration::from_secs(60);
            let work = File::options().write(true).open(aside.join("work"));
            work.unwrap().set_modified(later).unwrap();
        }
        let one = std::slice::from_ref(&project);
        crate::vault::add_folders(&p, one, test_pass(), None, false).unwrap();
        let expected: &[u8] = if half_deleted { b"work" } else { b"newer" };
        assert_eq!(fs::read(project.join("work")).unwrap(), expected);
        assert_eq!(fs::read(project.join("draft")).unwrap(), b"draft");
        assert!(!move_journal(&p, &project).exists());
        lock_everything(&p).unwrap();
        let _ = guard(&project, false);
        remove_home(&p);
    }
}

/// A move of ~/Project stopped during its comparison, and the folder used
/// since: one file has another name, one other words.
fn stopped_then_used(p: &AppPaths) -> (PathBuf, PathBuf) {
    let project = new_project(p);
    let copied = backup::copy_to_local_disk(p, &project, &project).unwrap();
    let kept = keep_noted(p, &project, copied).unwrap();
    set_aside(&project).unwrap();
    seal_left_open(p);
    fs::rename(project.join("draft"), project.join("final")).unwrap();
    fs::write(project.join("work"), b"newer").unwrap();
    (project, kept)
}

#[test]
fn a_copy_nobody_needs_can_be_deleted_whatever_changed_since() {
    let p = plain_home("unneeded");
    let (project, kept) = stopped_then_used(&p);
    delete_backup(&p, &project, "").unwrap();
    assert!(!kept.exists() && !move_journal(&p, &project).exists());
    assert_eq!(fs::read(project.join("final")).unwrap(), b"draft");
    fs::remove_dir_all(&p.home_dir).unwrap();
}

#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_a_folder_used_after_a_stopped_comparison_is_encrypted_as_it_is_now() {
    for copy_gone in [false, true] {
        let (p, ..) = live_pair("used-since");
        let (project, kept) = stopped_then_used(&p);
        if copy_gone {
            fs::remove_dir_all(&kept).unwrap();
        }
        let one = [project.clone()];
        crate::vault::add_folders(&p, &one, test_pass(), None, false).unwrap();
        assert_eq!(kept.exists(), !copy_gone);
        assert!(!move_journal(&p, &project).exists());
        assert_eq!(fs::read(project.join("work")).unwrap(), b"newer");
        assert_eq!(fs::read(project.join("final")).unwrap(), b"draft");
        assert!(!project.join("draft").exists());
        lock_everything(&p).unwrap();
        let _ = guard(&project, false);
        remove_home(&p);
    }
}

#[test]
fn once_anything_was_deleted_the_backup_is_needed_again() {
    let p = plain_home("needed");
    let (project, kept) = stopped_then_used(&p);
    no_longer_untouched(&p, &project).unwrap();
    assert!(delete_backup(&p, &project, "").is_err());
    fs::remove_dir_all(&kept).unwrap();
    assert!(pending_backup(&p, &project).is_err());
    fs::remove_dir_all(&p.home_dir).unwrap();
}

/// Files put in the folder while its original was still aside: neither the
/// backup nor the original goes until they're out of the way.
#[test]
fn an_original_still_aside_keeps_its_backup() {
    let p = plain_home("still-aside");
    let project = new_project(&p);
    let copied = backup::copy_to_local_disk(&p, &project, &project).unwrap();
    let kept = keep_noted(&p, &project, copied).unwrap();
    let aside = set_aside(&project).unwrap().unwrap();
    fs::remove_dir(&project).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(project.join("new"), b"new").unwrap();
    seal_left_open(&p);
    let error = delete_backup(&p, &project, "").unwrap_err();
    assert!(error.contains("Files appeared"), "{error}");
    assert!(kept.join("work").is_file());
    // Nor is it deleted by encrypting, with its note gone.
    fs::remove_dir_all(move_journal(&p, &project)).unwrap();
    for plan in [backup::Plan::NoBackup, backup::Plan::BackupAfter] {
        let error = sync::import(&p, &project, "test", plan).unwrap_err();
        assert!(error.contains("Files appeared"), "{error}");
    }
    assert!(aside.join("work").is_file());
    fs::remove_file(project.join("new")).unwrap();
    super::super::moves::put_back(&project).unwrap();
    assert!(project.join("work").is_file());
    fs::remove_dir_all(&p.home_dir).unwrap();
}
