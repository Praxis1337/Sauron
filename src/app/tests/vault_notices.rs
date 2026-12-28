//! The Vault page's notices, each with its words and its buttons.

use super::*;

/// The Vault page of `app`, as the texts it shows.
fn page(app: &mut App) -> Vec<String> {
    app.tab = Tab::Vault;
    window_texts(app, WINDOW)
}

/// Every one of `wanted` is on the page, and none of `unwanted`.
fn check(app: &mut App, wanted: &[&str], unwanted: &[&str]) {
    let texts = page(app);
    for text in wanted {
        assert!(texts.iter().any(|t| t == text), "no {text:?} in {texts:?}");
    }
    for text in unwanted {
        assert!(!texts.iter().any(|t| t == text), "{text:?} in {texts:?}");
    }
}

#[test]
fn a_gocryptfs_to_install_or_update_is_named_with_its_button() {
    let (mut app, home) = calm_app("notice-helper");
    const REFUSED: &str = "Sauron refused your gocryptfs copy";
    const MISSING: &str = "gocryptfs is not installed";
    app.helper_ready = false;
    app.helper_outdated = false;
    app.helper_can_install = true;
    app.helper_refused = Some("Others can write to it".into());
    check(&mut app, &[REFUSED, "Install"], &[MISSING]);
    app.helper_refused = None;
    check(&mut app, &[MISSING, "Install"], &[REFUSED]);
    // Nothing to install here: it only says so.
    app.helper_can_install = false;
    check(&mut app, &[MISSING], &["Install"]);
    // While it's being installed, nothing is wrong any more.
    app.installing_helper = true;
    check(&mut app, &[], &[MISSING, REFUSED]);

    app.installing_helper = false;
    app.helper_ready = true;
    app.helper_outdated = true;
    let version = |major| vault::GocryptfsVersion {
        major,
        minor: 0,
        patch: 0,
    };
    app.helper_version = Some(version(1));
    const OLD: &str = "gocryptfs 1.0.0 is outdated";
    app.helper_update = None;
    check(&mut app, &[OLD], &["Update"]);
    app.helper_update = Some(version(9));
    check(&mut app, &[OLD, "Update"], &["Updating…"]);
    app.installing_helper = true;
    check(&mut app, &[OLD, "Updating…"], &["Update"]);
    app.installing_helper = false;
    app.helper_outdated = false;
    check(&mut app, &[], &[OLD, "Update"]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_backup_left_from_setup_says_where_it_is_and_who_can_read_it() {
    let (mut app, home) = calm_app("notice-backup");
    app.helper_ready = true;
    app.p.local_disk = home.join("goinfre");
    let at_home = home.join("Docs.backup");
    let on_disk = app.p.local_disk.join("Work.backup");
    app.backups = vec![
        (home.join("Docs"), at_home.clone()),
        (home.join("Work"), on_disk.clone()),
    ];
    let texts = page(&mut app);
    let place = |text: &str| {
        let found = texts.iter().position(|t| t.contains(text));
        found.unwrap_or_else(|| panic!("no {text:?} in {texts:?}"))
    };
    // Each with its own words, then its own path, the second after the first.
    let order = [
        place("Unencrypted backup of ~/Docs"),
        place("anyone who can read your home folder"),
        place(&at_home.display().to_string()),
        place("Unencrypted backup of ~/Work"),
        place("the school may clear it"),
        place(&on_disk.display().to_string()),
    ];
    assert!(order.is_sorted(), "{order:?} in {texts:?}");
    for button in ["Show in Files", "Delete backup"] {
        assert_eq!(texts.iter().filter(|t| *t == button).count(), 2);
    }
    std::fs::remove_dir_all(home).unwrap();
}

/// `Notes` is moved to the local disk and nothing says it was encrypted: the
/// state a computer turned off meanwhile leaves.
fn cut_short(p: &AppPaths, notes: &std::path::Path) -> (PathBuf, PathBuf) {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::DirBuilderExt;
    let private = |dir: &std::path::Path| {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(dir).unwrap();
    };
    let kept = p.local_disk.join("sauron-backups/Notes-1");
    private(&kept);
    std::fs::write(kept.join("thesis"), b"two years of work").unwrap();
    let name = notes.as_os_str().as_encoded_bytes();
    let note = format!(".move-sg-{:x}", Sha256::digest(name));
    let note = p.vault_dir.join(note);
    private(&note);
    std::fs::write(note.join("path"), name).unwrap();
    std::fs::write(
        note.join("backup-path"),
        kept.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    (kept, note)
}

#[test]
fn an_unfinished_encryption_offers_to_finish_only_where_its_files_are() {
    const TITLE: &str = "Encrypting ~/Notes didn't finish";
    let (mut app, home) = calm_app("notice-unfinished");
    app.helper_ready = true;
    app.p.local_disk = home.join("goinfre");
    let notes = home.join("Notes");
    let (_, note) = cut_short(&app.p, &notes);
    app.unfinished = vault::unfinished_moves(&app.p, &[]);
    assert_eq!(app.unfinished.len(), 1);
    // Its only copy is that backup: no button to delete it.
    let here = [TITLE, "Finish encrypting…", "Show in Files"];
    check(&mut app, &here, &["Delete backup"]);
    app.unfinished[0].emptied = false;
    check(&mut app, &here, &[]);
    check(&mut app, &["Delete backup"], &[]);
    // On another computer: only words.
    std::fs::rename(&app.p.local_disk, home.join("elsewhere")).unwrap();
    std::fs::write(note.join("computer"), "c1r2p3").unwrap();
    app.unfinished = vault::unfinished_moves(&app.p, &[]);
    check(&mut app, &[TITLE], &here[1..]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_old_face_is_offered_again_until_put_off() {
    const TITLE: &str = "Enroll your face again";
    let (mut app, home) = calm_app("notice-face");
    app.helper_ready = true;
    check(&mut app, &[], &[TITLE]);
    app.face_old = true;
    check(&mut app, &[TITLE, "Not now", "Enroll"], &[]);
    app.c.face_again_dismissed = true;
    check(&mut app, &[], &[TITLE, "Not now", "Enroll"]);
    std::fs::remove_dir_all(home).unwrap();
}
