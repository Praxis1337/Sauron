//! Folders of the vault whose files are in plain sight, because encrypting
//! them or removing that stopped part way: nothing ever calls them locked.
use super::*;
use std::{fs, os::unix::fs::MetadataExt, path::Path};

/// `name` in the vault, its files still (or again) in it: `record` is what
/// names the folder that's there now.
fn stopped(app: &mut App, home: &Path, name: &str, record: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = home.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("work"), b"secret work").unwrap();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(dir.as_os_str().as_encoded_bytes());
    let store = app.p.vault_dir.join(format!("sg-{digest:x}"));
    fs::create_dir_all(store.join("cipher")).unwrap();
    let private = fs::Permissions::from_mode(0o700);
    fs::set_permissions(&app.p.vault_dir, private).unwrap();
    let m = fs::metadata(&dir).unwrap();
    fs::write(store.join("path"), dir.as_os_str().as_encoded_bytes()).unwrap();
    fs::write(store.join("mount-id"), "1:1").unwrap();
    fs::write(store.join(record), format!("{}:{}", m.dev(), m.ino())).unwrap();
    app.c.encrypt_dirs.push(dir.clone());
    app.refresh_vault();
    dir
}

#[test]
fn a_folder_in_plain_sight_is_never_called_locked() {
    for (record, side, button) in [
        ("source-id", "Not encrypted yet", "Finish encrypting"),
        ("restore-record", "back to normal", "Finish removing…"),
    ] {
        let (mut app, home) = calm_app(&format!("plain-{record}"));
        let dir = stopped(&mut app, &home, "Project", record);
        let _ = app.update(Msg::Tab(Tab::Vault));
        let _ = app.update(Msg::SelectVault(VaultPick::Folder(dir)));
        let texts = window_texts(&app, WINDOW);
        assert!(texts.join(" ").contains(side), "{texts:?}");
        assert!(texts.iter().any(|t| t == button), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Not encrypted"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("Locked")), "{texts:?}");
        // Nothing open to lock, but not "already locked" either.
        let _ = app.update(Msg::LockAll);
        assert!(
            app.notice.contains("Project can’t be locked"),
            "{}",
            app.notice
        );
        // The other pages say the same.
        for tab in [Tab::Home, Tab::Monitor] {
            let _ = app.update(Msg::Tab(tab));
            let texts = window_texts(&app, WINDOW);
            assert!(texts.iter().any(|t| t == "1 not encrypted"), "{texts:?}");
            assert!(!texts.iter().any(|t| t == "All locked"), "{texts:?}");
        }
        fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn a_folder_no_longer_encrypted_leaves_the_list_for_good() {
    let (mut app, home) = calm_app("unlisted");
    let (gone, kept) = (home.join("Gone"), home.join("Kept"));
    for dir in [&gone, &kept] {
        fs::create_dir_all(dir).unwrap();
    }
    // The window's size was saved meanwhile, with the old list.
    for all in [false, true] {
        app.c.encrypt_dirs = vec![gone.clone(), kept.clone()];
        app.c.save_atomic(&app.p).unwrap();
        let _ = if all {
            app.removing_all = vec![gone.clone()];
            app.update(Msg::Reset(Ok("Encryption removed.".into())))
        } else {
            app.update(Msg::EncryptionRemoved(
                vec![gone.clone()],
                Ok("Done.".into()),
            ))
        };
        assert_eq!(app.c.encrypt_dirs, std::slice::from_ref(&kept));
        let saved = sauron::config::Config::load(&app.p).unwrap();
        assert_eq!(saved.encrypt_dirs, std::slice::from_ref(&kept));
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_second_scan_says_the_first_one_worked() {
    let (scan, near) = sauron::phone::scan_words(true);
    let first = sauron::phone::scan_words(false);
    assert!(scan.contains("new code") && scan.contains("saved"));
    assert!(near.starts_with("Almost done") && first.1 != near && first.0 != scan);
}

#[test]
fn face_unlock_is_looked_at_again_after_a_password_change() {
    let (mut app, home) = calm_app("face-after-change");
    for changed_too in [false, true] {
        app.ask.face = Some(Ok(true));
        app.face_reading = true;
        app.face_changed = changed_too.then_some(sauron::vault::face::Change {
            seen: true,
            cleared: true,
            logged: true,
        });
        let _ = app.update(Msg::FacePasswordForgotten(Ok(())));
        assert!(!app.face_reading && app.ask.face.is_none(), "{changed_too}");
    }
    fs::remove_dir_all(home).unwrap();
}
