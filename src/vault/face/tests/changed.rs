//! A saved face something other than Sauron changed, and what only looks
//! like one. Finding a change also drops the question "Was this you?", of
//! which there is one for the whole program: these tests take turns.
use super::*;
use std::os::unix::fs::PermissionsExt;

const NEVER: Eyes = Eyes {
    enroll: |_| panic!("the camera was used to enroll"),
    verify: |_, _| panic!("the camera was used"),
};

fn record(profile: Profile) -> Vec<u8> {
    let learned = Some(0);
    Record { profile, learned }.encode()
}

fn vault(p: &AppPaths) -> &str {
    vault_key(p).unwrap()
}

fn put_face(p: &AppPaths, bytes: &[u8]) {
    keyring::store_profile(vault(p), bytes).unwrap();
}

fn put_password(p: &AppPaths, value: &str) {
    keyring::store(vault(p), value.as_bytes()).unwrap();
}

fn password_kept(p: &AppPaths) -> bool {
    keyring::saved_quietly(vault(p)).is_ok()
}

/// The value turning face unlock on saves, for these faces.
fn value_for(p: &AppPaths, faces: &[&[u8]]) -> Zeroizing<String> {
    let prints: Vec<String> = faces.iter().map(|f| print(f)).collect();
    let prints: Vec<&str> = prints.iter().map(String::as_str).collect();
    let folders = folders_print(p, &directories(p).unwrap()).unwrap();
    tied(&prints, &folders, "secret")
}

/// Face unlock on, for `arc(0)`, and Sauron just started.
fn ready(label: &str) -> (AppPaths, Vec<u8>) {
    let face = record(arc(0));
    let p = learner(label, &face);
    put_password(&p, &value_for(&p, &[&face]));
    guard::restart(&p);
    (p, face)
}

fn done(p: AppPaths) {
    fs::remove_dir_all(p.home_dir).unwrap();
}

#[test]
fn a_swapped_face_turns_face_unlock_off_before_any_camera() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-live");
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(trusted(&p) && change(&p).is_none());

    put_face(&p, &record(arc(5)));
    let log = AuditLogger::new(p.home_dir.join("audit.log"));
    assert_eq!(check_now(&p, Some(&log)), FaceCheckup::Changed);
    assert!(!password_kept(&p) && !trusted(&p));
    let told = |seen| Change {
        seen,
        cleared: true,
        logged: true,
    };
    assert_eq!(change(&p), Some(told(false)));
    // Logged once, however often it's looked at.
    assert_eq!(check_now(&p, Some(&log)), FaceCheckup::Changed);
    let logged = fs::read_to_string(p.home_dir.join("audit.log")).unwrap();
    assert_eq!(logged.matches("FACE_CHANGED").count(), 1, "{logged}");

    // Nothing uses that face any more, and the camera stays off.
    put_password(&p, &value_for(&p, &[&record(arc(5))]));
    for _ in 0..2 {
        assert_eq!(
            unlock_with(&p, None, &NEVER, None).unwrap_err(),
            FACE_CHANGED
        );
        assert!(!password_kept(&p), "a password put back is deleted again");
        put_password(&p, &value_for(&p, &[&record(arc(5))]));
        assert_eq!(
            confirm_owner_with(&p, None, &NEVER).unwrap_err(),
            FACE_CHANGED
        );
        assert!(!rebind_if_saved(&p, "secret").unwrap());
        assert_eq!(own_face(&p, None).err().unwrap(), FACE_CHANGED);
        // Nor after Sauron restarts.
        guard::restart(&p);
        assert_eq!(change(&p), Some(told(false)));
        put_password(&p, &value_for(&p, &[&record(arc(5))]));
    }
    change_seen(&p);
    assert_eq!(change(&p), Some(told(true)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    assert_eq!(change(&p), Some(told(true)), "not told again");

    // Forgetting it starts over, and the new face is nobody's doing.
    forget_face_unchecked(&p).unwrap();
    assert!(change(&p).is_none() && !enrolled(&p));
    save_profile(&p, &arc(1)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(trusted(&p));
    done(p);
}

#[test]
fn face_unlock_notices_a_swap_by_itself() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-unlock");
    put_face(&p, &record(arc(5)));
    assert_eq!(
        unlock_with(&p, None, &NEVER, None).unwrap_err(),
        FACE_CHANGED
    );
    assert!(change(&p).is_some() && !password_kept(&p));
    assert_eq!(failures(&p), 0, "not a failed try");
    done(p);
}

/// Changed while the camera was looking.
#[test]
fn a_face_swapped_during_the_check_opens_nothing() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-midway");
    let swaps = Eyes {
        enroll: |_| panic!("unused"),
        verify: |p, _| {
            put_face(p, &record(arc(5)));
            Ok(())
        },
    };
    assert_eq!(
        confirm_owner_with(&p, None, &swaps).unwrap_err(),
        FACE_CHANGED
    );
    done(p);
}

#[test]
fn a_face_removed_beside_its_password_was_changed_but_an_empty_keyring_says_nothing() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-gone");
    keyring::forget_profile(vault(&p)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    assert!(!password_kept(&p));
    done(p);

    let (p, face) = ready("changed-both-gone");
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    keyring::forget_profile(vault(&p)).unwrap();
    keyring::forget(vault(&p)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(change(&p).is_none());
    // An item a power loss left empty is no one's doing either.
    put_password(&p, &value_for(&p, &[&face]));
    put_face(&p, b"");
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(change(&p).is_none() && password_kept(&p));
    done(p);
}

#[test]
fn what_cant_be_looked_at_is_never_called_changed() {
    let _turn = one_at_a_time();
    let (p, face) = ready("changed-later");
    put_face(&p, &record(arc(5)));
    for broken in [&keyring::fake::LOCKED, &keyring::fake::ORPHANED] {
        broken.set(true);
        assert_eq!(check_now(&p, None), FaceCheckup::Later);
        broken.set(false);
    }
    assert!(change(&p).is_none() && password_kept(&p));
    // Something else is at work on the vault: later, without waiting.
    let lock = operation_lock(&p).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Later);
    assert!(change(&p).is_none() && password_kept(&p));
    drop(lock);
    // It was put back meanwhile.
    put_face(&p, &face);
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(password_kept(&p));
    done(p);
}

/// While Sauron runs, even a face and a password that agree with each other
/// are noticed when Sauron didn't write them.
#[test]
fn this_runs_memory_catches_a_face_and_password_swapped_together() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-forged");
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    let theirs = record(arc(5));
    put_face(&p, &theirs);
    put_password(&p, &value_for(&p, &[&theirs]));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    done(p);
}

#[test]
fn a_face_nothing_vouches_for_never_gets_a_password() {
    let _turn = one_at_a_time();
    // No password saved, and Sauron restarted: someone may have added their
    // own face beside the owner's, and the camera would still say yes.
    let (p, _) = ready("changed-unsure");
    keyring::forget(vault(&p)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(!trusted(&p) && own_face(&p, None).unwrap().is_none());
    // Enrolled in this run: fine, as long as it's still that one.
    forget_face_unchecked(&p).unwrap();
    save_profile(&p, &arc(0)).unwrap();
    assert!(own_face(&p, None).unwrap().is_some());
    let mut both = arc(0);
    both.data.extend(arc(5).data);
    put_face(&p, &record(both));
    assert_eq!(own_face(&p, None).err().unwrap(), FACE_CHANGED);
    done(p);
}

/// Deleting the note that a face is enrolled must not let another face in
/// beside the saved password, whichever form it's saved in.
#[test]
fn deleting_the_marker_doesnt_let_a_stranger_enroll() {
    let _turn = one_at_a_time();
    let stranger = Eyes {
        enroll: |_| Ok(arc(5)),
        verify: |_, _| Ok(()),
    };
    for older in [false, true] {
        let (p, face) = ready(if older { "marker-old" } else { "marker-new" });
        if older {
            tie(&p, "secret");
        }
        fs::remove_file(marker(&p)).unwrap();
        assert!(!enrolled(&p));
        assert_eq!(enroll_with(&p, &NEVER).unwrap_err(), ALREADY_ENROLLED);
        assert!(enrolled(&p), "the owner's face is enrolled again");
        assert_eq!(*keyring::read_profile(vault(&p)).unwrap(), face);
        // The live check brings it back too.
        fs::remove_file(marker(&p)).unwrap();
        guard::restart(&p);
        assert_eq!(check_now(&p, None), FaceCheckup::Fine);
        assert!(enrolled(&p));
        confirm_owner_with(&p, None, &SEEN).unwrap();
        done(p);
    }
    // A password Sauron can't match to the face goes before a new face comes.
    let (p, _) = ready("marker-unsure");
    put_password(&p, &format!("{}\nsecret", "a".repeat(64)));
    fs::remove_file(marker(&p)).unwrap();
    enroll_with(&p, &stranger).unwrap();
    assert!(!password_kept(&p));
    assert!(!rebind_if_saved(&p, "secret").unwrap());
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    done(p);
}

#[test]
fn folders_changing_never_ties_the_password_to_a_swapped_face() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-rebind");
    put_face(&p, &record(arc(5)));
    assert!(!rebind_if_saved(&p, "secret").unwrap());
    assert!(change(&p).is_some() && !password_kept(&p));
    done(p);

    // The older form can't tell which changed, and this run doesn't know:
    // it's left as it was, and said.
    let (p, _) = ready("changed-rebind-old");
    tie(&p, "secret");
    let conf = overlay::store(&p, &p.home_dir.join("Alpha")).join("cipher/gocryptfs.conf");
    fs::write(conf, b"another").unwrap();
    assert!(rebind_if_saved(&p, "secret").is_err());
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(change(&p).is_none() && password_kept(&p));
    done(p);
}

#[test]
fn a_password_in_the_older_form_is_saved_anew_by_the_check() {
    let _turn = one_at_a_time();
    let (p, face) = ready("changed-older");
    tie(&p, "secret");
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    let value = keyring::read(vault(&p)).unwrap();
    assert_eq!(*value, value_for(&p, &[&face]).as_bytes());
    // Which now tells a swap for what it is.
    guard::restart(&p);
    put_face(&p, &record(arc(5)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    done(p);
}

#[test]
fn learning_a_look_never_looks_like_a_change() {
    let _turn = one_at_a_time();
    let (p, face) = ready("changed-learn");
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    miss_now(Engine::ArcFace, near());
    assert!(ask_after_password(&p, "secret").unwrap());
    assert!(learn_look(&p).unwrap());
    let learned = keyring::read_profile(vault(&p)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    // Only the new one from here on.
    let value = keyring::read(vault(&p)).unwrap();
    assert_eq!(*value, value_for(&p, &[&learned]).as_bytes());
    // Stopped halfway: the old face or the new one, and nothing else.
    put_password(&p, &value_for(&p, &[&face, &learned]));
    for now in [&face, &*learned] {
        guard::restart(&p);
        put_face(&p, now);
        assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    }
    guard::restart(&p);
    put_face(&p, &record(arc(5)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    done(p);
}

#[test]
fn an_old_profile_file_doesnt_blind_the_check() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-npy");
    fs::write(legacy_profile(&p), unit(7).encode()).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    put_face(&p, &record(arc(5)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    done(p);
}

#[test]
fn deleting_the_vaults_folder_hides_nothing() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-no-vault");
    fs::remove_dir_all(&p.vault_dir).unwrap();
    put_face(&p, &record(arc(5)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    assert!(!password_kept(&p));
    done(p);
    // Nor opening it to everyone, which Sauron refuses to work in.
    let (p, _) = ready("changed-loose-vault");
    fs::set_permissions(&p.vault_dir, fs::Permissions::from_mode(0o755)).unwrap();
    put_face(&p, &record(arc(5)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    assert!(!password_kept(&p));
    done(p);
}

/// A folder where the note should be: it can't be read, so it's not "fine".
#[test]
fn a_note_that_cant_be_read_still_counts() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-note");
    fs::create_dir(p.face_dir.join("changed")).unwrap();
    assert_eq!(change(&p), Some(Change::default()));
    assert_eq!(
        unlock_with(&p, None, &NEVER, None).unwrap_err(),
        FACE_CHANGED
    );
    // With something in it, too: forgetting the face still gets out of it.
    fs::write(p.face_dir.join("changed/x"), b"x").unwrap();
    forget_face_unchecked(&p).unwrap();
    assert!(change(&p).is_none() && !enrolled(&p));
    save_profile(&p, &arc(1)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    done(p);
}

/// A full disk: what can't be written down holds until Sauron restarts, so
/// an answered warning doesn't come back every second.
#[test]
fn an_answer_that_cant_be_written_still_holds() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-full");
    guard::note_change(&p, Change::default());
    fs::set_permissions(&p.face_dir, fs::Permissions::from_mode(0o500)).unwrap();
    change_seen(&p);
    assert!(change(&p).unwrap().seen);
    guard::restart(&p);
    assert!(!change(&p).unwrap().seen, "really not written");
    fs::set_permissions(&p.face_dir, fs::Permissions::from_mode(0o700)).unwrap();
    done(p);
}

/// Found first by something that keeps no log: the next check logs it.
#[test]
fn a_change_is_logged_whoever_finds_it() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-logged");
    put_face(&p, &record(arc(5)));
    assert!(!rebind_if_saved(&p, "secret").unwrap());
    assert!(!change(&p).unwrap().logged);
    let log = AuditLogger::new(p.home_dir.join("audit.log"));
    for _ in 0..3 {
        assert_eq!(check_now(&p, Some(&log)), FaceCheckup::Changed);
    }
    let logged = fs::read_to_string(p.home_dir.join("audit.log")).unwrap();
    assert_eq!(logged.matches("FACE_CHANGED").count(), 1, "{logged}");
    assert!(change(&p).unwrap().logged);
    done(p);
}

/// Spoiling the password beside it doesn't hide a face this run doesn't know.
#[test]
fn an_odd_password_hides_no_swap() {
    let _turn = one_at_a_time();
    for odd in ["", "nonsense", "v2 x y\nsecret"] {
        let (p, _) = ready("changed-odd");
        assert_eq!(check_now(&p, None), FaceCheckup::Fine);
        put_password(&p, odd);
        assert_eq!(check_now(&p, None), FaceCheckup::Fine, "{odd}");
        put_face(&p, &record(arc(5)));
        assert_eq!(check_now(&p, None), FaceCheckup::Changed, "{odd}");
        done(p);
    }
}

/// A password saved before the rename moves with a face unlock, as it did,
/// and is then saved in the current form.
#[test]
fn unlocking_moves_a_password_from_before_the_rename() {
    let _turn = one_at_a_time();
    let (p, face) = ready("changed-renamed");
    let old = legacy_vault_keys(&p).remove(0);
    let bound = binding(&p, &directories(&p).unwrap()).unwrap();
    keyring::store(&old, saved_value(bound, "secret").as_bytes()).unwrap();
    keyring::forget(vault(&p)).unwrap();
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert!(!password_kept(&p), "the background moves nothing");
    // The folder here can't really be opened; the password has moved by then.
    let _ = unlock_with(&p, None, &SEEN, None);
    assert!(password_kept(&p) && keyring::saved_quietly(&old).is_err());
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    let value = keyring::read(vault(&p)).unwrap();
    assert_eq!(*value, value_for(&p, &[&face]).as_bytes());
    // That folder is closed again, not left open to new files.
    let folder = directories(&p).unwrap().remove(0);
    let mode = |m| fs::set_permissions(&folder, PermissionsExt::from_mode(m)).unwrap();
    let left = fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
    mode(0o700);
    assert_eq!(left, 0);
    done(p);
}

/// Starting over ends the warning, and is one job for all of the vault's
/// paths: a second one would find no keyring left to delete, and might fail
/// with the first already done.
#[test]
fn starting_over_ends_the_warning_in_one_go() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-reset");
    let old = legacy_vault_keys(&p);
    assert!(!old.is_empty());
    for key in &old {
        keyring::store(key, b"older").unwrap();
    }
    put_face(&p, &record(arc(5)));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    // Nothing encrypted is left here, so it needs no password.
    fs::remove_dir_all(&p.vault_dir).unwrap();
    let before = keyring::fake::RESETS.get();
    reset_face(&p, "").unwrap();
    assert_eq!(keyring::fake::RESETS.get(), before + 1);
    assert!(change(&p).is_none() && !enrolled(&p));
    assert!(old.iter().all(|key| keyring::saved_quietly(key).is_err()));
    done(p);
}

/// Each try writes the file the watch is on, so a failed one must not be
/// repeated with every check.
#[test]
fn saving_it_anew_is_tried_once() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-once");
    tie(&p, "secret");
    let older = keyring::read(vault(&p)).unwrap();
    keyring::fake::FAIL_AFTER.set(Some(0));
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    assert_eq!(keyring::fake::FAIL_AFTER.get(), None, "it was tried");
    for _ in 0..3 {
        assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    }
    assert_eq!(*keyring::read(vault(&p)).unwrap(), *older);
    // In the next run it's tried again.
    guard::restart(&p);
    check_now(&p, None);
    assert!(keyring::read(vault(&p)).unwrap().starts_with(b"v2 "));
    done(p);
}

/// Too many watches on this computer, or a folder that can't be read:
/// looked at once in a while instead.
#[test]
fn a_folder_that_cant_be_watched_is_looked_at_anyway() {
    let _turn = one_at_a_time();
    let p = paths("changed-unwatched");
    let dir = p.home_dir.join(".local/share/keyrings");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o300)).unwrap();
    let mut watch = Watch::new(&p);
    let begun = std::time::Instant::now();
    assert!(watch.wait(Duration::from_millis(80)) && !watch.fd_open());
    assert!(
        begun.elapsed() >= Duration::from_millis(80),
        "never in a hurry"
    );
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(watch.wait(Duration::from_millis(80)) && watch.fd_open());
    done(p);
}

#[test]
fn only_a_write_to_saurons_own_keyring_wakes_the_watch() {
    let _turn = one_at_a_time();
    let p = paths("changed-watch");
    let soon = Duration::from_millis(50);
    let mut watch = Watch::new(&p);
    assert!(!watch.wait(soon), "no keyrings folder yet");
    let dir = p.home_dir.join(".local/share/keyrings");
    fs::create_dir_all(&dir).unwrap();
    assert!(watch.wait(soon), "what happened before isn't known");
    assert!(!watch.wait(soon));
    fs::write(dir.join("login.keyring"), b"x").unwrap();
    fs::write(dir.join(".temp-ABC"), b"x").unwrap();
    assert!(!watch.wait(soon));
    // As GNOME Keyring does it.
    fs::rename(dir.join(".temp-ABC"), dir.join("BeauCold.keyring")).unwrap();
    assert!(watch.wait(soon));
    fs::write(dir.join("Sauron_1.keyring"), b"x").unwrap();
    assert!(watch.wait(soon));
    fs::remove_file(dir.join("Sauron_1.keyring")).unwrap();
    assert!(watch.wait(soon));
    // The folder itself goes and comes back.
    fs::remove_dir_all(&dir).unwrap();
    while watch.fd_open() {
        watch.wait(soon);
    }
    assert!(!watch.wait(soon));
    fs::create_dir(&dir).unwrap();
    assert!(watch.wait(soon));
    done(p);
}

/// Runs `job` with Sauron killed at its `n`th keyring write; false once it
/// has fewer writes than that.
fn killed_at(n: u32, p: &AppPaths, job: impl FnOnce(&AppPaths)) -> bool {
    keyring::fake::KILL_AFTER.set(Some(n));
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(p)));
    keyring::fake::KILL_AFTER.set(None);
    guard::restart(p);
    ended.is_err()
}

/// Sauron killed (or the computer switched off) between any two writes of
/// anything it does with the saved face: at the next start that's never
/// called a change, and the password is only ever beside the person's face.
#[test]
fn being_killed_between_any_two_writes_never_looks_like_a_change() {
    let _turn = one_at_a_time();
    type Job = fn(&AppPaths);
    let jobs: [(&str, Job); 6] = [
        ("learn", |p| {
            miss_now(Engine::ArcFace, near());
            assert!(ask_after_password(p, "secret").unwrap());
            let _ = learn_look(p);
        }),
        ("rebind", |p| {
            let _ = rebind_if_saved(p, "secret");
        }),
        ("password", |p| {
            let _ = forget_after_password_change(p);
        }),
        ("forget", |p| {
            let _ = forget_face_unchecked(p);
        }),
        ("again", |p| {
            let _ = forget_face_unchecked(p);
            let _ = save_profile(p, &arc(1));
        }),
        ("older", |p| {
            tie(p, "secret");
            check_now(p, None);
        }),
    ];
    for (name, job) in jobs {
        let mut n = 0;
        loop {
            let (p, _) = ready(&format!("killed-{name}-{n}"));
            let killed = killed_at(n, &p, job);
            for _ in 0..2 {
                assert_eq!(check_now(&p, None), FaceCheckup::Fine, "{name}, write {n}");
                guard::restart(&p);
            }
            assert!(change(&p).is_none(), "{name}, write {n}");
            // Whatever is left can be started over, and then works.
            forget_face_unchecked(&p).unwrap();
            save_profile(&p, &arc(2)).unwrap();
            assert_eq!(check_now(&p, None), FaceCheckup::Fine);
            assert!(own_face(&p, None).unwrap().is_some() && !password_kept(&p));
            done(p);
            if !killed {
                break;
            }
            n += 1;
        }
        assert!(n > 0, "{name} writes nothing");
    }
}

/// The same while the face is being found changed: the warning is never
/// lost, and the password goes at the latest with the next check.
#[test]
fn being_killed_while_turning_it_off_never_loses_the_warning() {
    let _turn = one_at_a_time();
    for n in 0..4 {
        let (p, _) = ready(&format!("killed-off-{n}"));
        put_face(&p, &record(arc(5)));
        killed_at(n, &p, |p| {
            check_now(p, None);
        });
        assert!(change(&p).is_some(), "write {n}");
        assert_eq!(check_now(&p, None), FaceCheckup::Changed);
        assert!(
            !password_kept(&p) && change(&p).unwrap().cleared,
            "write {n}"
        );
        done(p);
    }
}

/// The saved password couldn't be deleted at first: said so, tried again.
#[test]
fn a_password_that_stays_is_deleted_by_a_later_check() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-stays");
    put_face(&p, &record(arc(5)));
    guard::note_change(&p, Change::default());
    assert!(password_kept(&p));
    assert_eq!(check_now(&p, None), FaceCheckup::Changed);
    assert!(!password_kept(&p) && change(&p).unwrap().cleared);
    done(p);
}

/// The background check runs against everything Sauron does with the face,
/// for a while: never a false alarm, never a lost password, no deadlock.
#[test]
fn the_check_never_trips_over_sauron_itself() {
    let _turn = one_at_a_time();
    let (p, _) = ready("changed-race");
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    assert_ne!(check_now(&p, None), FaceCheckup::Changed);
                }
            });
        }
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for i in 0..60 {
                miss_now(Engine::ArcFace, near());
                if ask_after_password(&p, "secret").is_ok_and(|asks| asks) {
                    let _ = learn_look(&p);
                }
                let _ = rebind_if_saved(&p, "secret");
                assert!(password_kept(&p), "round {i}");
                let _ = confirm_owner_with(&p, None, &SEEN);
                if i % 6 == 5 {
                    let _lock = operation_lock(&p).unwrap();
                    forget_face_unchecked(&p).unwrap();
                    save_profile(&p, &arc(i % 7)).unwrap();
                    let print = print(&profile_bytes(&p).unwrap());
                    let folders = folders_print(&p, &directories(&p).unwrap()).unwrap();
                    put_password(&p, &tied(&[&print], &folders, "secret"));
                }
            }
        }));
        stop.store(true, Ordering::Relaxed);
        ended.unwrap();
    });
    assert!(change(&p).is_none());
    assert_eq!(check_now(&p, None), FaceCheckup::Fine);
    done(p);
}
