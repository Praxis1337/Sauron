use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sauron::config::AppPaths;
use sauron::vault::{self, Mode};
use zeroize::Zeroizing;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sg_vault_test_{}_{}_{}_{}",
            name,
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create isolated test temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn vault_path_validation_and_add_path_boundaries() {
    let tmp = TestDir::new("paths");
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());

    let priv_dir = home.join("Private");
    let sub_dir = priv_dir.join("Nested");
    let other_dir = home.join("Docs");
    fs::create_dir_all(&sub_dir).unwrap();
    fs::create_dir_all(&other_dir).unwrap();

    // Valid ~/Private/ normalized without trailing slash
    let added = vault::add_path(&paths, "~/Private/", &[]).unwrap();
    assert_eq!(added, priv_dir);

    // Reject overlap (parent/child and duplicate)
    assert!(vault::add_path(
        &paths,
        &sub_dir.to_string_lossy(),
        std::slice::from_ref(&added)
    )
    .is_err());
    assert!(vault::add_path(
        &paths,
        &priv_dir.to_string_lossy(),
        std::slice::from_ref(&added)
    )
    .is_err());
    assert!(vault::add_path(
        &paths,
        &home.to_string_lossy(),
        std::slice::from_ref(&other_dir)
    )
    .is_err());

    // Reject $HOME, $HOME/., ./.., outside $HOME, missing, file, control chars
    let reg_file = home.join("file.txt");
    fs::write(&reg_file, b"x").unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();

    for bad in [
        home.to_string_lossy().into_owned(),
        format!("{}/", home.display()),
        format!("{}/.", home.display()),
        format!("{}/Private/.", home.display()),
        format!("{}/Private/..", home.display()),
        "~/".to_string(),
        "~".to_string(),
        outside.to_string_lossy().into_owned(),
        home.join("Missing").to_string_lossy().into_owned(),
        reg_file.to_string_lossy().into_owned(),
        format!("{}\rFAKE", priv_dir.display()),
        format!("{}\nFAKE", priv_dir.display()),
        format!("{}\0FAKE", priv_dir.display()),
    ] {
        assert!(
            vault::add_path(&paths, &bad, &[]).is_err(),
            "expected error for {bad:?}"
        );
    }

    // Reject leaf symlink and intermediate symlink inside $HOME
    let target = tmp.path().join("real_target");
    fs::create_dir_all(&target).unwrap();
    let leaf_sym = home.join("LeafSym");
    symlink(&target, &leaf_sym).unwrap();
    assert!(vault::add_path(&paths, &leaf_sym.to_string_lossy(), &[]).is_err());

    let inter_sym = home.join("InterSym");
    symlink(&target, &inter_sym).unwrap();
    fs::create_dir_all(target.join("Inner")).unwrap();
    assert!(vault::add_path(&paths, &inter_sym.join("Inner").to_string_lossy(), &[]).is_err());

    // Reject ~/.config, ~/.config/sauron, ~/.local, ~/.local/share, ~/.local/share/sauron, vault
    for reserved in [
        home.join(".config"),
        paths.config_dir.clone(),
        paths.config_dir.join("sub"),
        home.join(".local"),
        home.join(".local/share"),
        paths.data_dir.clone(),
        paths.vault_dir.clone(),
    ] {
        fs::create_dir_all(&reserved).unwrap();
        assert!(
            vault::add_path(&paths, &reserved.to_string_lossy(), &[]).is_err(),
            "expected reserved rejection for {}",
            reserved.display()
        );
    }

    // Allow goinfre-style symlink ancestor ABOVE $HOME
    let real_mount = tmp.path().join("real_mount");
    let goinfre = tmp.path().join("goinfre");
    fs::create_dir_all(&real_mount).unwrap();
    symlink(&real_mount, &goinfre).unwrap();
    let goinfre_home = goinfre.join("user_home");
    let goinfre_priv = goinfre_home.join("VaultTarget");
    fs::create_dir_all(&goinfre_priv).unwrap();
    let goinfre_paths = AppPaths::from_home(goinfre_home);
    assert_eq!(
        vault::add_path(&goinfre_paths, "~/VaultTarget", &[]).unwrap(),
        goinfre_priv
    );

    // Reject FIFO inside dir on encrypt
    let fifo_dir = home.join("FifoDir");
    fs::create_dir_all(&fifo_dir).unwrap();
    let status = Command::new("/usr/bin/mkfifo")
        .arg(fifo_dir.join("pipe"))
        .status()
        .unwrap();
    assert!(status.success());
    assert!(vault::execute(
        &paths,
        Mode::Encrypt,
        &[fifo_dir],
        Zeroizing::new("pw123".into()),
        None,
    )
    .is_err());
}

#[test]
fn vault_manifest_hardening_rejects_traversal_and_symlinks() {
    let tmp = TestDir::new("manifest_hardening");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.vault_dir).unwrap();
    fs::set_permissions(&paths.vault_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let valid_sha = "a".repeat(64);
    let valid_dir = paths.home_dir.join("Priv");

    for bad_archive in [
        ".enc",
        ".hidden.enc",
        "..enc",
        "a..b.tar.enc",
        "../../etc/x",
    ] {
        let m = format!(
            "count=1\n[entry_0]\noriginal_path={}\narchive_name={}\nsha256={}\n",
            valid_dir.display(),
            bad_archive,
            valid_sha
        );
        fs::write(&paths.manifest_file, m).unwrap();
        assert!(
            vault::read_manifest(&paths).is_err(),
            "expected rejection for archive_name={bad_archive:?}"
        );
    }

    // Outside $HOME original_path rejected
    fs::write(
        &paths.manifest_file,
        format!("count=1\n[entry_0]\noriginal_path=/etc\narchive_name=vault_0.tar.enc\nsha256={valid_sha}\n"),
    )
    .unwrap();
    assert!(vault::read_manifest(&paths).is_err());

    // count=0 rejected
    fs::write(&paths.manifest_file, "count=0\n").unwrap();
    assert!(vault::read_manifest(&paths).is_err());
    fs::remove_file(&paths.manifest_file).unwrap();

    // Symlinked manifest.ini rejected
    let victim = tmp.path().join("victim.ini");
    fs::write(&victim, "count=1\n").unwrap();
    symlink(&victim, &paths.manifest_file).unwrap();
    assert!(vault::count(&paths).is_err());
    fs::remove_file(&paths.manifest_file).unwrap();

    // Symlinked vault_0.tar.enc rejected during decrypt
    fs::write(
        &paths.manifest_file,
        format!(
            "count=1\n[entry_0]\noriginal_path={}\narchive_name=vault_0.tar.enc\nsha256={valid_sha}\n",
            valid_dir.display()
        ),
    )
    .unwrap();
    let victim_enc = tmp.path().join("victim.enc");
    fs::write(&victim_enc, b"anything").unwrap();
    symlink(&victim_enc, paths.vault_dir.join("vault_0.tar.enc")).unwrap();
    assert!(vault::execute(
        &paths,
        Mode::Decrypt,
        &[],
        Zeroizing::new("pw".into()),
        None,
    )
    .is_err());
}

#[test]
fn failed_import_keeps_source_and_does_not_create_archives() {
    let tmp = TestDir::new("failed-import");
    let p = AppPaths::from_home(tmp.path.clone());
    let dir = p.home_dir.join("Private");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("note"), b"original").unwrap();
    let result = vault::execute(
        &p,
        Mode::Encrypt,
        std::slice::from_ref(&dir),
        Zeroizing::new(String::new()),
        None,
    );
    assert!(result.is_err());
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"original");
    assert_eq!(vault::count(&p), Ok(0));
    assert!(!p.manifest_file.exists());
}

#[test]
fn insufficient_space_stops_the_entire_import_before_registration() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let tmp = TestDir::new("low-space");
    let p = AppPaths::from_home(tmp.path.clone());
    let first = p.home_dir.join("Small");
    let second = p.home_dir.join("Large");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let source = second.join("sparse");
    let name = CString::new(p.home_dir.as_os_str().as_bytes()).unwrap();
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    assert_eq!(
        unsafe { libc::statvfs(name.as_ptr(), stat.as_mut_ptr()) },
        0
    );
    let stat = unsafe { stat.assume_init() };
    let size = stat.f_bavail * stat.f_frsize + (1 << 20);
    fs::File::create(&source).unwrap().set_len(size).unwrap();
    let error = vault::execute(
        &p,
        Mode::Encrypt,
        &[first.clone(), second.clone()],
        Zeroizing::new("test".into()),
        None,
    )
    .unwrap_err();
    // Neither the home folder nor the local disk has room: nothing starts.
    assert_eq!(error, vault::NO_SPACE);
    assert!(!vault::managed(&p, &first) && !vault::managed(&p, &second));
    assert_eq!(fs::metadata(source).unwrap().len(), size);
}

#[test]
fn recover_old_archive_then_offer_import() {
    use sha2::{Digest, Sha256};
    let tmp = TestDir::new("legacy");
    let p = AppPaths::from_home(tmp.path.clone());
    let dir = p.home_dir.join("Private");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("note"), b"original").unwrap();
    fs::create_dir_all(&p.vault_dir).unwrap();
    fs::set_permissions(&p.vault_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let tar = p.home_dir.join("fixture.tar");
    assert!(Command::new("/bin/tar")
        .arg("-cf")
        .arg(&tar)
        .arg("-C")
        .arg(&p.home_dir)
        .arg("Private")
        .status()
        .unwrap()
        .success());
    let archive = p.vault_dir.join("vault_0.tar.enc");
    assert!(Command::new("/usr/bin/openssl")
        .args([
            "enc",
            "-aes-256-cbc",
            "-pbkdf2",
            "-iter",
            "200000",
            "-salt",
            "-pass",
            "pass:test-fixture",
            "-in"
        ])
        .arg(tar)
        .arg("-out")
        .arg(&archive)
        .status()
        .unwrap()
        .success());
    let sha = format!("{:x}", Sha256::digest(fs::read(&archive).unwrap()));
    fs::write(
        &p.manifest_file,
        format!(
            "count=1\n[entry_0]\noriginal_path={}\narchive_name=vault_0.tar.enc\nsha256={sha}\n",
            dir.display()
        ),
    )
    .unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let recover =
        |pw: &str| vault::execute(&p, Mode::Startup, &[], Zeroizing::new(pw.into()), None);
    assert!(recover("wrong").is_err());
    assert!(archive.exists());
    assert!(recover("test-fixture").unwrap().decrypted);
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"original");
}

#[test]
#[ignore = "requires installed gocryptfs and a usable /dev/fuse"]
fn real_mount_same_path_roundtrip() {
    roundtrip(false);
}

#[test]
#[ignore = "downloads the pinned gocryptfs release and requires a usable /dev/fuse"]
fn user_install_and_mount_roundtrip() {
    roundtrip(true);
}

/// Give the test home this account's gocryptfs (`SAURON_TEST_GOCRYPTFS`,
/// else Sauron's own copy), where Sauron looks for it.
fn use_installed_gocryptfs(p: &AppPaths) {
    let source = std::env::var_os("SAURON_TEST_GOCRYPTFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join(".local/share/sauron/bin/gocryptfs")
        });
    let bin = p.data_dir.join("bin");
    for dir in [
        p.home_dir.join(".local"),
        p.home_dir.join(".local/share"),
        p.data_dir.clone(),
        bin.clone(),
    ] {
        let _ = fs::create_dir(&dir);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::copy(&source, bin.join("gocryptfs")).expect("copy gocryptfs for the test");
    fs::set_permissions(bin.join("gocryptfs"), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(vault::gocryptfs_path(&p).unwrap(), bin.join("gocryptfs"));
}

fn roundtrip(install: bool) {
    // Keep the fixture for recovery if a live mount fails.
    let tmp = std::mem::ManuallyDrop::new(TestDir::new("live-fuse"));
    let mut p = AppPaths::from_home(tmp.path.clone());
    // This computer's local disk, for backups of the originals.
    p.local_disk = tmp.path.join("goinfre");
    fs::create_dir(&p.local_disk).unwrap();
    eprintln!("gocryptfs test home: {}", p.home_dir.display());
    if !install {
        use_installed_gocryptfs(&p);
    }
    if install {
        vault::install_gocryptfs(&p).unwrap();
        assert_eq!(
            vault::gocryptfs_path(&p).unwrap(),
            p.data_dir.join("bin/gocryptfs")
        );
    }
    let dir = p.home_dir.join("Private");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("note"), b"first").unwrap();
    let run = |mode, pw: &str| {
        vault::execute(
            &p,
            mode,
            std::slice::from_ref(&dir),
            Zeroizing::new(pw.into()),
            None,
        )
    };
    let result = run(Mode::Encrypt, "test").unwrap();
    assert!(!result.warnings.is_empty());
    assert!(dir.is_dir() && !dir.join("note").exists());
    // Locked, the folder is closed: a program started now (a browser making
    // a fresh profile, say) can't write into it and block unlocking later.
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0);
    assert!(fs::write(dir.join("new-profile"), b"x").is_err());
    assert_eq!(vault::count(&p), Ok(1));
    assert!(run(Mode::Decrypt, "wrong").is_err());
    run(Mode::Decrypt, "test").unwrap();
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"first");
    fs::write(dir.join("note"), b"second").unwrap();
    let held = fs::File::open(dir.join("note")).unwrap();
    assert!(run(Mode::Encrypt, "").is_err());
    drop(held);
    run(Mode::Encrypt, "").unwrap();
    run(Mode::Decrypt, "test").unwrap();
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"second");
    run(Mode::Encrypt, "").unwrap();
    let second = p.home_dir.join("Second");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("note"), b"another directory").unwrap();
    vault::execute(
        &p,
        Mode::Encrypt,
        std::slice::from_ref(&second),
        Zeroizing::new("test".into()),
        None,
    )
    .unwrap();
    assert!(vault::change_password(&p, "incorrect", "updated").is_err());
    // Phone unlock checks the password against every encrypted folder, and
    // refuses once the folder password changes.
    let phone_salt = vault::phone::new_salt().unwrap();
    let phone_secret = [11u8; 32];
    assert!(vault::phone::set_up(&p, "wrong", b"cred", phone_salt, &phone_secret).is_err());
    vault::phone::set_up(&p, "test", b"cred", phone_salt, &phone_secret).unwrap();
    assert!(vault::phone::enrolled(&p));
    assert_eq!(&*vault::phone::password(&p, &phone_secret).unwrap(), "test");
    assert!(vault::phone::password(&p, &[12u8; 32]).is_err());
    vault::change_password(&p, "test", "updated").unwrap();
    assert_eq!(
        vault::phone::password(&p, &phone_secret).unwrap_err(),
        vault::phone::STALE
    );
    vault::phone::set_up(&p, "updated", b"cred", phone_salt, &phone_secret).unwrap();
    assert!(vault::phone::forget(&p, "wrong").is_err());
    vault::phone::forget(&p, "updated").unwrap();
    assert!(!vault::phone::enrolled(&p));
    assert!(run(Mode::Decrypt, "test").is_err());
    run(Mode::Decrypt, "updated").unwrap();
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"second");
    assert_eq!(fs::read(second.join("note")).unwrap(), b"another directory");
    run(Mode::Encrypt, "").unwrap();
    let config = sauron::config::Config {
        encrypt_dirs: vec![dir.clone(), second.clone()],
        ..Default::default()
    };
    config.save_atomic(&p).unwrap();
    let backup = vault::retained_backup(&p, &dir).unwrap();
    assert!(vault::remove_encryption(&p, &dir, "wrong").is_err());
    // A wrong password leaves the locked folder closed, as it was.
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0);
    assert!(fs::write(dir.join("written-while-locked"), b"keep").is_err());
    // Something that gets in anyway is never overwritten.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join("written-while-locked"), b"keep").unwrap();
    assert!(vault::remove_encryption(&p, &dir, "updated").is_err());
    assert_eq!(fs::read(dir.join("written-while-locked")).unwrap(), b"keep");
    fs::remove_file(dir.join("written-while-locked")).unwrap();
    run(Mode::Decrypt, "updated").unwrap();
    let held = fs::File::open(dir.join("note")).unwrap();
    assert!(vault::remove_encryption(&p, &dir, "updated").is_err());
    drop(held);
    // Simulate a settings failure after the verified plaintext is in place.
    fs::rename(&p.settings_file, p.config_dir.join("saved")).unwrap();
    fs::create_dir(&p.settings_file).unwrap();
    assert!(vault::remove_encryption(&p, &dir, "updated").is_err());
    assert!(vault::managed(&p, &dir));
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"second");
    assert_eq!(vault::removal_paths(&p).unwrap(), vec![dir.clone()]);
    fs::remove_dir(&p.settings_file).unwrap();
    fs::rename(p.config_dir.join("saved"), &p.settings_file).unwrap();
    vault::remove_encryption(&p, &dir, "updated").unwrap();
    assert_eq!(fs::read(dir.join("note")).unwrap(), b"second");
    assert_eq!(fs::read(backup.join("note")).unwrap(), b"first");
    assert!(!vault::managed(&p, &dir));
    assert!(vault::managed(&p, &second));
    assert_eq!(
        sauron::config::Config::load(&p).unwrap().encrypt_dirs,
        vec![second.clone()]
    );
    // The setup backup is deleted only with the right password, and only once.
    let second_backup = vault::retained_backup(&p, &second).unwrap();
    assert!(vault::delete_backup(&p, &second, "wrong").is_err());
    assert_eq!(
        fs::read(second_backup.join("note")).unwrap(),
        b"another directory"
    );
    vault::delete_backup(&p, &second, "updated").unwrap();
    assert!(!second_backup.exists());
    // It was on the local disk, not next to the folder.
    assert!(second_backup.starts_with(&p.local_disk));
    assert!(vault::retained_backup(&p, &second).is_none());
    assert!(vault::delete_backup(&p, &second, "updated").is_err());
    vault::remove_encryption(&p, &second, "updated").unwrap();
    assert_eq!(vault::count(&p), Ok(0));
    assert_eq!(fs::read(second.join("note")).unwrap(), b"another directory");
    drop(std::mem::ManuallyDrop::into_inner(tmp));
}

#[test]
#[ignore = "requires gocryptfs, FUSE and a disposable Secret Service session"]
fn face_unlock_keyring_roundtrip() {
    // Refuse to create credentials in the developer's normal desktop session.
    let test_home =
        std::env::var_os("SCREENGUARD_TEST_KEYRING_HOME").expect("use disposable session");
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&test_home));
    let mut p = AppPaths::from_home(test_home.into());
    // This computer's local disk, for the backup of the original.
    p.local_disk = p.home_dir.join("goinfre");
    fs::create_dir_all(&p.local_disk).unwrap();
    let face = p.face_dir.clone();
    // Simulate only the camera. The keyring and gocryptfs are real.
    fn profile() -> Vec<f32> {
        let mut v = vec![0f32; 128];
        v[0] = 1.;
        v
    }
    fn enroll(_: &AppPaths) -> Result<Vec<f32>, String> {
        Ok(profile())
    }
    fn matches(_: &AppPaths, _: &[f32]) -> Result<(), String> {
        Ok(())
    }
    fn refuses(_: &AppPaths, _: &[f32]) -> Result<(), String> {
        Err("Face did not match across three usable exposures.".into())
    }
    let seen = vault::face::Eyes {
        enroll,
        verify: matches,
    };
    let stranger = vault::face::Eyes {
        enroll,
        verify: refuses,
    };
    vault::face::enroll_with(&p, &seen).unwrap();
    assert!(vault::face::enrolled(&p));
    assert!(vault::face::enroll_with(&p, &seen).is_err());
    // The profile is in the keyring; only an empty marker is on disk.
    assert!(!face.join("face.npy").exists());
    assert_eq!(fs::metadata(face.join("enrolled")).unwrap().len(), 0);
    let vault_key = p.vault_dir.to_str().unwrap();
    let enrolled = sauron::face::keyring::read_profile(vault_key)
        .unwrap()
        .to_vec();

    vault::install_gocryptfs(&p).unwrap();
    let dir = p.home_dir.join("face-roundtrip");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("document"), b"latest").unwrap();
    let dirs = vec![dir.clone()];
    let lock = |pw: &str| {
        vault::execute(&p, Mode::Encrypt, &dirs, Zeroizing::new(pw.into()), None).unwrap()
    };
    lock("test password");

    // Enrolled but the password step not done yet: say so, without the camera.
    let e = vault::face::unlock_with(&p, None, &stranger, None).unwrap_err();
    assert_eq!(e, vault::face::PASSWORD_NOT_SAVED);

    assert!(vault::face::enable_with(&p, "incorrect", &seen).is_err());
    vault::face::enable_with(&p, "test password", &seen).unwrap();

    // A password saved before the rename (under the old vault path) is found,
    // moved to the current key, and works.
    let current = p.vault_dir.to_str().unwrap().to_owned();
    let old = p.home_dir.join(".local/share/screenguard/vault");
    let old = old.to_str().unwrap();
    let saved = sauron::face::keyring::read(&current).unwrap();
    sauron::face::keyring::forget(&current).unwrap();
    sauron::face::keyring::store(old, &saved).unwrap();
    assert!(
        vault::face::unlock_with(&p, None, &seen, None)
            .unwrap()
            .decrypted
    );
    assert_eq!(*sauron::face::keyring::read(&current).unwrap(), *saved);
    assert!(
        sauron::face::keyring::read(old).is_err(),
        "old entry removed"
    );
    lock("");
    assert!(vault::face::unlock_with(&p, None, &stranger, None).is_err());
    assert_eq!(vault::count(&p), Ok(1));
    // A different (valid) profile no longer matches the saved binding.
    let mut other = profile();
    other.swap(0, 1);
    sauron::face::keyring::store_profile(vault_key, &sauron::face::npy::encode_vector(&other))
        .unwrap();
    assert!(vault::face::unlock_with(&p, None, &seen, None).is_err());
    sauron::face::keyring::store_profile(vault_key, &enrolled).unwrap();
    assert!(
        vault::face::unlock_with(&p, None, &seen, None)
            .unwrap()
            .decrypted
    );
    assert_eq!(fs::read(dir.join("document")).unwrap(), b"latest");
    lock("");
    // Someone at the unlocked desk without the folder password can't turn
    // face unlock off, or remove the face to enroll their own.
    for guess in ["", "wrong password"] {
        assert!(vault::face::forget(&p, guess).is_err());
        assert!(vault::face::forget_face(&p, guess).is_err());
    }
    assert!(vault::face::enrolled(&p));
    assert!(
        vault::face::unlock_with(&p, None, &seen, None)
            .unwrap()
            .decrypted
    );
    lock("");
    vault::face::forget(&p, "test password").unwrap();
    assert!(vault::face::unlock_with(&p, None, &seen, None).is_err());
    vault::face::enable_with(&p, "test password", &seen).unwrap();
    vault::face::forget_face(&p, "test password").unwrap();
    assert!(!vault::face::enrolled(&p));
    assert!(vault::face::unlock_with(&p, None, &seen, None).is_err());
    vault::face::enroll_with(&p, &seen).unwrap();
    // Even an identical new profile needs fresh keyring authorization.
    assert!(vault::face::unlock_with(&p, None, &seen, None).is_err());
    vault::face::enable_with(&p, "test password", &seen).unwrap();
    assert!(
        vault::face::unlock_with(&p, None, &seen, None)
            .unwrap()
            .decrypted
    );
    lock("");
    // Five failed face checks in a row pause face unlock, even for the right
    // face, until the folder password is used once.
    for _ in 0..vault::face::MAX_FAILURES {
        assert!(vault::face::unlock_with(&p, None, &stranger, None).is_err());
    }
    assert_eq!(
        vault::face::unlock_with(&p, None, &seen, None).unwrap_err(),
        vault::face::PAUSED
    );
    vault::execute(
        &p,
        Mode::Decrypt,
        &[],
        Zeroizing::new("test password".into()),
        None,
    )
    .unwrap();
    lock("");
    assert!(
        vault::face::unlock_with(&p, None, &seen, None)
            .unwrap()
            .decrypted
    );
    lock("");
    assert_eq!(vault::count(&p), Ok(1));
}

#[test]
#[ignore = "requires a disposable Secret Service session"]
fn an_old_face_profile_moves_into_the_real_keyring() {
    let test_home =
        std::env::var_os("SCREENGUARD_TEST_KEYRING_HOME").expect("use disposable session");
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&test_home));
    // Its own folder (and keyring item) so it can run beside the round trip.
    let home = std::path::PathBuf::from(test_home).join("legacy-move");
    fs::create_dir_all(&home).unwrap();
    let p = AppPaths::from_home(home);
    let mut v = vec![0f32; 128];
    v[5] = 1.;
    let old = sauron::face::npy::encode_vector(&v);
    fs::create_dir_all(&p.face_dir).unwrap();
    fs::write(p.face_dir.join("face.npy"), &old).unwrap();
    assert!(vault::face::secure_legacy_profile(&p).unwrap());
    assert!(!p.face_dir.join("face.npy").exists());
    let key = p.vault_dir.to_str().unwrap();
    assert_eq!(*sauron::face::keyring::read_profile(key).unwrap(), old);
    // No encrypted folders in this home: nothing to protect, no password.
    vault::face::forget_face(&p, "").unwrap();
    assert!(!vault::face::enrolled(&p));
    assert!(sauron::face::keyring::read_profile(key).is_err());
}

/// Inspect a keyring the way any other program could, with secret-service.
fn keyring_state(vault: &str) -> (bool, bool, usize, usize) {
    use secret_service::{EncryptionType, SecretService};
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let ss = SecretService::connect(EncryptionType::Dh).await.unwrap();
            let login = ss.get_default_collection().await.unwrap();
            let mut own = None;
            for c in ss.get_all_collections().await.unwrap() {
                if c.get_label().await.unwrap() == "Sauron" {
                    own = Some(c);
                }
            }
            let own = own.expect("Sauron keyring exists");
            let in_login = login
                .search_items(std::collections::HashMap::from([("vault", vault)]))
                .await
                .unwrap()
                .len();
            let key_in_login = login
                .search_items(std::collections::HashMap::from([(
                    "purpose",
                    "keyring-password",
                )]))
                .await
                .unwrap()
                .len();
            (
                own.is_locked().await.unwrap(),
                login.is_locked().await.unwrap(),
                in_login,
                key_in_login,
            )
        })
}

#[test]
#[ignore = "requires a disposable GNOME Keyring session"]
fn secrets_live_in_saurons_own_keyring_locked_between_uses() {
    use sauron::face::keyring;
    let test_home =
        std::env::var_os("SCREENGUARD_TEST_KEYRING_HOME").expect("use disposable session");
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&test_home));
    let vault = "/disposable/own-keyring/vault";
    // An earlier version left the password in the login keyring.
    {
        use secret_service::{EncryptionType, SecretService};
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let ss = SecretService::connect(EncryptionType::Dh).await.unwrap();
                ss.get_default_collection()
                    .await
                    .unwrap()
                    .create_item(
                        "Sauron directory password",
                        std::collections::HashMap::from([
                            ("application", "ScreenGuard"),
                            ("purpose", "face-unlock"),
                            ("vault", vault),
                        ]),
                        b"binding\nold password",
                        true,
                        "text/plain",
                    )
                    .await
                    .unwrap();
            });
    }
    // Reading moves it into Sauron's keyring and locks that again.
    assert_eq!(&*keyring::read(vault).unwrap(), b"binding\nold password");
    let (own_locked, login_locked, in_login, key_in_login) = keyring_state(vault);
    assert!(own_locked, "Sauron's keyring is locked after reading");
    assert!(!login_locked);
    assert_eq!(
        in_login, 0,
        "nothing of the vault left in the login keyring"
    );
    assert_eq!(
        key_in_login, 1,
        "the keyring's own password is in the login keyring"
    );
    // It still reads (unlocking and locking again silently), and saves.
    assert_eq!(&*keyring::read(vault).unwrap(), b"binding\nold password");
    keyring::store_profile(vault, b"profile bytes").unwrap();
    assert!(keyring_state(vault).0, "locked after saving");
    assert_eq!(&*keyring::read_profile(vault).unwrap(), b"profile bytes");
    assert!(keyring_state(vault).0, "locked after reading the profile");
    keyring::forget(vault).unwrap();
    keyring::forget_profile(vault).unwrap();
    assert!(keyring::read(vault).is_err());
    assert!(keyring::read_profile(vault).is_err());
    let (own_locked, _, in_login, _) = keyring_state(vault);
    assert!(own_locked && in_login == 0);
}

#[test]
#[ignore = "requires a disposable GNOME Keyring session"]
fn the_detailed_log_key_lives_in_the_real_keyring() {
    let test_home =
        std::env::var_os("SCREENGUARD_TEST_KEYRING_HOME").expect("use disposable session");
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&test_home));
    let home = std::path::PathBuf::from(test_home).join("manik");
    fs::create_dir_all(&home).unwrap();
    let p = AppPaths::from_home(home);
    let (mut writer, note) = vault::log::open(&p).unwrap();
    assert!(note.is_none());
    writer
        .write("remote_login", "bocal signed in from 10.23.1.3")
        .unwrap();
    drop(writer);
    // The next run finds the same key in the keyring.
    let (mut writer, note) = vault::log::open(&p).unwrap();
    assert!(note.is_none());
    writer.write("screenshot", "xwd took a picture").unwrap();
    drop(writer);
    // No encrypted folders here: the viewer stays shut.
    assert_eq!(
        vault::log::show(&p, "").unwrap_err(),
        vault::log::NEEDS_VAULT
    );
    let key = sauron::face::keyring::read_log_key(p.vault_dir.to_str().unwrap()).unwrap();
    let key: [u8; 32] = key[..].try_into().unwrap();
    let report = sauron::manik::read(&p.data_dir, &key);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.entries.len(), 2);
    // Edited on disk: the viewer says so.
    let file = p.data_dir.join(sauron::manik::FILE);
    let text = fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let kept: String = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 1)
        .map(|(_, l)| format!("{l}\n"))
        .collect();
    fs::write(&file, kept).unwrap();
    let report = sauron::manik::read(&p.data_dir, &key);
    assert!(!report.problems.is_empty());
}

#[test]
fn adding_folders_checks_the_choice_before_touching_anything() {
    let tmp = TestDir::new("add_folders");
    let home = tmp.path().join("home");
    let outer = home.join("Private");
    let inner = outer.join("Nested");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("note"), b"keep").unwrap();
    let paths = AppPaths::from_home(home.clone());
    let pass = || Zeroizing::new("correct horse".to_string());

    let e = vault::add_folders(&paths, &[outer.clone(), inner.clone()], pass(), None, false)
        .unwrap_err();
    assert_eq!(e, "Overlapping directory selections.");
    let e = vault::add_folders(&paths, &[inner.clone()], Zeroizing::default(), None, false)
        .unwrap_err();
    assert_eq!(e, "Enter your folder password.");
    // Nothing was encrypted or moved.
    assert!(vault::registered_folders(&paths).unwrap().is_empty());
    assert_eq!(fs::read(inner.join("note")).unwrap(), b"keep");
}

/// Unlocking one item and adding folders, on real gocryptfs mounts: only
/// what was asked for opens, a wrong password opens nothing, and adding a
/// folder never closes one in use.
#[test]
#[ignore = "requires gocryptfs and a usable /dev/fuse"]
fn live_unlock_one_item_and_add_folders_beside_open_ones() {
    let tmp = std::mem::ManuallyDrop::new(TestDir::new("live-one"));
    let mut p = AppPaths::from_home(tmp.path.clone());
    p.local_disk = tmp.path.join("goinfre");
    fs::create_dir(&p.local_disk).unwrap();
    eprintln!("gocryptfs test home: {}", p.home_dir.display());
    use_installed_gocryptfs(&p);

    let pw = |s: &str| Zeroizing::new(s.to_string());
    let (a, b, c) = (
        p.home_dir.join("Alpha"),
        p.home_dir.join("Beta"),
        p.home_dir.join("Gamma"),
    );
    for (dir, text) in [(&a, "alpha"), (&b, "beta"), (&c, "gamma")] {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("note"), text).unwrap();
    }
    let open = |p: &AppPaths| vault::unlocked_dirs(p).unwrap();
    let set = |dirs: &[&PathBuf]| {
        dirs.iter()
            .map(|d| (*d).clone())
            .collect::<std::collections::BTreeSet<_>>()
    };

    // Two folders, both locked.
    vault::execute(&p, Mode::Encrypt, &[a.clone(), b.clone()], pw("test"), None).unwrap();
    assert_eq!(vault::count(&p), Ok(2));
    assert!(open(&p).is_empty());

    // A wrong password opens nothing.
    assert!(vault::unlock_only(&p, std::slice::from_ref(&a), pw("wrong"), None).is_err());
    assert!(open(&p).is_empty());
    assert!(fs::read(a.join("note")).is_err());

    // A folder that isn't encrypted is refused, and nothing opens.
    assert_eq!(
        vault::unlock_only(&p, std::slice::from_ref(&c), pw("test"), None).unwrap_err(),
        "That folder isn't encrypted."
    );
    assert!(open(&p).is_empty());

    // The right password opens only Alpha; Beta stays locked.
    let outcome = vault::unlock_only(&p, std::slice::from_ref(&a), pw("test"), None).unwrap();
    assert!(outcome.decrypted);
    assert_eq!(open(&p), set(&[&a]));
    assert_eq!(fs::read(a.join("note")).unwrap(), b"alpha");
    assert!(fs::read(b.join("note")).is_err(), "Beta is still locked");
    assert_eq!(vault::count(&p), Ok(1));
    // Asking again for an open folder is fine and changes nothing.
    vault::unlock_only(&p, std::slice::from_ref(&a), pw("test"), None).unwrap();
    assert_eq!(open(&p), set(&[&a]));

    // Alpha is in use (a browser, say) while Gamma is added.
    let held = fs::File::open(a.join("note")).unwrap();
    // A wrong password adds nothing and leaves Gamma's files where they are.
    assert!(vault::add_folders(&p, std::slice::from_ref(&c), pw("wrong"), None, false).is_err());
    assert_eq!(fs::read(c.join("note")).unwrap(), b"gamma");
    assert_eq!(vault::registered_folders(&p).unwrap().len(), 2);
    assert_eq!(open(&p), set(&[&a]));
    // The right one encrypts Gamma and opens it; Alpha stays open, Beta locked.
    let outcome =
        vault::add_folders(&p, std::slice::from_ref(&c), pw("test"), None, false).unwrap();
    assert!(outcome.encrypted && outcome.decrypted);
    assert_eq!(open(&p), set(&[&a, &c]));
    assert_eq!(fs::read(c.join("note")).unwrap(), b"gamma");
    assert_eq!(fs::read(a.join("note")).unwrap(), b"alpha");
    assert!(fs::read(b.join("note")).is_err(), "Beta is still locked");
    assert!(
        vault::retained_backup(&p, &c).is_some(),
        "Gamma's original is backed up"
    );
    // Adding an already encrypted folder just opens it.
    vault::add_folders(&p, std::slice::from_ref(&b), pw("test"), None, false).unwrap();
    assert_eq!(open(&p), set(&[&a, &b, &c]));
    assert_eq!(fs::read(b.join("note")).unwrap(), b"beta");

    // Locking everything waits for Alpha to be closed, then works.
    assert!(vault::execute(&p, Mode::Encrypt, &[], pw(""), None).is_err());
    drop(held);
    vault::execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();
    assert!(open(&p).is_empty());
    assert_eq!(vault::count(&p), Ok(3));
    // Everything opens again with the same password, every file intact.
    vault::execute(&p, Mode::Decrypt, &[], pw("test"), None).unwrap();
    for (dir, text) in [(&a, "alpha"), (&b, "beta"), (&c, "gamma")] {
        assert_eq!(fs::read(dir.join("note")).unwrap(), text.as_bytes());
    }
    vault::execute(&p, Mode::Encrypt, &[], pw(""), None).unwrap();
    assert!(open(&p).is_empty());
    // Taking the encryption off gives every folder back as it was.
    for (dir, text) in [(&a, "alpha"), (&b, "beta"), (&c, "gamma")] {
        vault::remove_encryption(&p, dir, "test").unwrap();
        assert_eq!(fs::read(dir.join("note")).unwrap(), text.as_bytes());
    }
    assert_eq!(vault::count(&p), Ok(0));
    assert!(vault::registered_folders(&p).unwrap().is_empty());
    drop(std::mem::ManuallyDrop::into_inner(tmp));
}
