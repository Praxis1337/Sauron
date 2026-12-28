use super::*;

#[test]
fn knows_profiles_and_cache_patterns() {
    let home = Path::new("/home/u");
    let chrome = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
    assert_eq!(chrome.profile_dir(home), home.join(".config/google-chrome"));
    assert_eq!(
        for_profile(home, &home.join(".config/mozilla")).unwrap().id,
        "firefox"
    );
    assert!(for_profile(home, &home.join("Documents")).is_none());
    // Zen, and a part of a profile encrypted by hand, are recognised too.
    assert_eq!(for_profile(home, &home.join(".zen")).unwrap().id, "zen");
    assert_eq!(
        for_profile(home, &home.join(".config/mozilla/firefox"))
            .unwrap()
            .id,
        "firefox"
    );
    // A folder merely holding a profile (all of ~/.config) isn't a browser's.
    assert!(for_profile(home, &home.join(".config")).is_none());
    let patterns = chrome.excludes();
    // Folders and the links to them alike, and Chromium's lock.
    assert!(patterns.contains(&"Code Cache".to_string()));
    assert!(patterns.contains(&"BrowserMetrics".to_string()));
    assert!(patterns.contains(&"DeferredBrowserMetrics".to_string()));
    assert!(patterns.contains(&"Crashpad".to_string()));
    assert!(patterns.contains(&"**/Service Worker/ScriptCache".to_string()));
    assert!(patterns.contains(&"/SingletonLock".to_string()));
    assert!(!patterns.iter().any(|p| p.contains("CacheStorage")));
    let firefox = BROWSERS.iter().find(|b| b.id == "firefox").unwrap();
    assert!(!firefox.chromium());
    assert!(!firefox.excludes().iter().any(|p| p.contains("Singleton")));
    // What moves outside is all among the caches it already leaves out.
    for name in CHROMIUM_TOP_CACHES.iter().chain(CHROMIUM_PROFILE_CACHES) {
        assert!(CHROMIUM_CACHES.contains(name), "{name}");
    }
}

#[test]
fn tells_a_lock_of_this_computer_from_another_ones() {
    let alive = |pid: u32| pid == 42;
    // Left on another computer: the home folder followed you here, and
    // whether it's still open there can't be told.
    assert_eq!(
        lock_holder("c3r6p5.1337.ma-1356290", "c2r4p12", alive),
        Holder::Elsewhere("c3r6p5.1337.ma".into())
    );
    assert_eq!(
        lock_holder("c3r6p5.1337.ma-42", "laptop.home", alive),
        Holder::Elsewhere("c3r6p5.1337.ma".into())
    );
    // Both on the cluster: nobody is logged in on two, so it's stale, even
    // when a program here happens to have the same number.
    for pid in [42, 7] {
        assert_eq!(
            lock_holder(&format!("C3R6P5.1337.ma-{pid}"), "c2r4p12.1337.MA", alive),
            Holder::LeftOnCluster
        );
    }
    for other in [
        "c3r6p5.not1337.ma",
        "c3r6p5.1337.ma.example",
        "laptop",
        ".1337.ma",
    ] {
        assert_eq!(
            lock_holder(&format!("{other}-42"), "c2r4p12.1337.ma", alive),
            Holder::Elsewhere(other.into())
        );
    }
    // This computer, short or full name alike.
    assert_eq!(
        lock_holder("c2r4p12.1337.ma-42", "c2r4p12", alive),
        Holder::Here { alive: true }
    );
    assert_eq!(
        lock_holder("c2r4p12.1337.ma-7", "c2r4p12", alive),
        Holder::Here { alive: false }
    );
    assert_eq!(
        lock_holder("C2R4P12-7", "c2r4p12", alive),
        Holder::Here { alive: false }
    );
    // Unreadable: never guessed at.
    assert_eq!(lock_holder("nonsense", "c2r4p12", alive), Holder::Unknown);
    assert_eq!(lock_holder("-42", "c2r4p12", alive), Holder::Unknown);
    assert_eq!(lock_holder("c3r6p5-1", "", alive), Holder::Unknown);
}

/// This computer's name, as Chromium writes it in its lock.
fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap()
        .trim()
        .to_owned()
}

/// A process id that can't be running (above Linux's highest).
const GONE: u32 = 999_999_999;

#[test]
fn a_lock_naming_another_computer_is_only_removed_when_asked() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("lock-elsewhere-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let chrome = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
    let profile = chrome.profile_dir(&home);
    fs::create_dir_all(&profile).unwrap();
    let elsewhere = format!("not-{}.example", hostname());
    symlink(
        format!("{elsewhere}-1356290"),
        profile.join("SingletonLock"),
    )
    .unwrap();
    symlink("1234", profile.join("SingletonCookie")).unwrap();
    assert_eq!(chrome.locked_elsewhere(&home), Some(elsewhere));
    // Not by the background check, nor when locking.
    assert!(!chrome.clear_stale_lock(&home));
    chrome.clear_caches(&home);
    assert!(fs::symlink_metadata(profile.join("SingletonLock")).is_ok());
    assert!(fs::symlink_metadata(profile.join("SingletonCookie")).is_ok());
    // "Open anyway".
    assert!(chrome.remove_lock_elsewhere(&home));
    assert!(fs::symlink_metadata(profile.join("SingletonLock")).is_err());
    assert!(fs::symlink_metadata(profile.join("SingletonCookie")).is_err());
    assert_eq!(chrome.locked_elsewhere(&home), None);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_lock_left_on_another_cluster_computer_is_removed_without_asking() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("lock-cluster-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let brave = BROWSERS.iter().find(|b| b.id == "brave").unwrap();
    let profile = brave.profile_dir(&home);
    fs::create_dir_all(&profile).unwrap();
    fs::write(profile.join("Preferences"), "{}").unwrap();
    let lock = profile.join("SingletonLock");
    let lock_from = |host: &str| {
        for (name, to) in [
            ("SingletonLock", format!("{host}-42")),
            ("SingletonCookie", "1".into()),
        ] {
            let _ = fs::remove_file(profile.join(name));
            symlink(to, profile.join(name)).unwrap();
        }
    };
    let clear = |here: &str| brave.clear_if_stale(&home, brave.lock_and_holder_on(&home, here));
    // Away from the cluster, on either side: kept, for the person to decide.
    lock_from("c3r6p5.1337.ma");
    assert!(!clear("laptop"));
    lock_from("laptop");
    assert!(!clear("c2r4p12.1337.ma"));
    assert!(fs::symlink_metadata(&lock).is_ok());
    // Between two cluster computers: gone, and only the lock.
    lock_from("c3r6p5.1337.ma");
    assert!(clear("c2r4p12.1337.ma"));
    for name in ["SingletonLock", "SingletonCookie"] {
        assert!(fs::symlink_metadata(profile.join(name)).is_err(), "{name}");
    }
    assert!(profile.join("Preferences").is_file());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_lock_left_here_by_a_gone_browser_is_still_removed() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("lock-here-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let chrome = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
    let profile = chrome.profile_dir(&home);
    fs::create_dir_all(&profile).unwrap();
    let lock = profile.join("SingletonLock");
    // Still running: left alone.
    symlink(format!("{}-{}", hostname(), std::process::id()), &lock).unwrap();
    assert!(!chrome.clear_stale_lock(&home));
    assert_eq!(chrome.locked_elsewhere(&home), None);
    assert!(
        !chrome.remove_lock_elsewhere(&home),
        "not another computer's"
    );
    fs::remove_file(&lock).unwrap();
    // Gone: removed by the background check.
    symlink(format!("{}-{GONE}", hostname()), &lock).unwrap();
    assert!(chrome.clear_stale_lock(&home));
    assert!(fs::symlink_metadata(&lock).is_err());
    // And at lock, when nothing here has the profile open.
    symlink(format!("{}-{GONE}", hostname()), &lock).unwrap();
    chrome.clear_caches(&home);
    assert!(fs::symlink_metadata(&lock).is_err());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn chromium_caches_go_outside_an_open_profile_and_come_back_at_lock() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("caches-out-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    let home = fs::canonicalize(home).unwrap();
    let brave = BROWSERS.iter().find(|b| b.id == "brave").unwrap();
    let profile = brave.profile_dir(&home);
    fs::create_dir_all(profile.join("Default/Code Cache/js")).unwrap();
    fs::write(profile.join("Default/Preferences"), "{}").unwrap();
    fs::write(profile.join("Default/Code Cache/js/old"), "x").unwrap();
    fs::create_dir_all(profile.join("Default/Local Storage")).unwrap();
    // A file of a cache's name is someone's: left alone.
    fs::write(profile.join("ShaderCache"), "mine").unwrap();
    symlink(
        format!("{}-{GONE}", hostname()),
        profile.join("SingletonLock"),
    )
    .unwrap();
    symlink("1234", profile.join("SingletonCookie")).unwrap();

    brave.link_caches(&home);
    let outside = home.join(".cache/BraveSoftware/sauron");
    let code = profile.join("Default/Code Cache");
    assert_eq!(
        fs::read_link(&code).unwrap(),
        outside.join("Default/Code Cache")
    );
    assert!(outside.join("Default/Code Cache").is_dir(), "made fresh");
    assert!(
        !outside.join("Default/Code Cache/js").exists(),
        "the old one thrown away"
    );
    assert_eq!(
        fs::read_link(profile.join("GrShaderCache")).unwrap(),
        outside.join("GrShaderCache")
    );
    assert_eq!(
        fs::read_to_string(profile.join("ShaderCache")).unwrap(),
        "mine"
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
        0o700
    );
    // Twice is the same.
    brave.link_caches(&home);
    assert_eq!(
        fs::read_link(&code).unwrap(),
        outside.join("Default/Code Cache")
    );
    // Nothing else of the profile moves.
    assert!(!fs::symlink_metadata(profile.join("Default/Local Storage"))
        .unwrap()
        .file_type()
        .is_symlink());

    // Locking: links, lock and the outside copies all go; data stays.
    brave.clear_caches(&home);
    assert!(fs::symlink_metadata(&code).is_err());
    assert!(fs::symlink_metadata(profile.join("GrShaderCache")).is_err());
    assert!(fs::symlink_metadata(profile.join("SingletonLock")).is_err());
    assert!(fs::symlink_metadata(profile.join("SingletonCookie")).is_err());
    assert!(!outside.exists());
    assert!(profile.join("Default/Local Storage").is_dir());
    assert!(profile.join("Default/Preferences").is_file());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn launchers_go_through_sauron_and_keep_their_arguments() {
    let system = "[Desktop Entry]\nName=Firefox\nExec=firefox %u\nDBusActivatable=true\n\n[Desktop Action new-window]\nExec=firefox --new-window %u\n";
    let text = launcher_through(system, Path::new("/home/u/bin/beau cold"), "firefox");
    assert!(
        text.contains("Exec=\"/home/u/bin/beau cold\" --browser firefox --program firefox %u\n"),
        "{text}"
    );
    assert!(text.contains("--browser firefox --program firefox --new-window %u"));
    assert!(!text.contains("DBusActivatable"));
    assert!(text.starts_with("[Desktop Entry]\nX-Sauron-Launcher=true\n"));
}

#[test]
fn protected_browsers_get_entries_and_lose_them_again() {
    let Some(browser) = BROWSERS.iter().find(|b| b.system_launcher().is_some()) else {
        return; // no browser installed here
    };
    let home = std::env::temp_dir().join(format!("bc-launchers-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let apps = home.join(".local/share/applications");
    let program = Path::new("/opt/sauron");
    sync_launchers(&home, program, |b| b.id == browser.id);
    let name = browser
        .launchers
        .iter()
        .find(|n| apps.join(n).exists())
        .expect("an entry for the installed browser");
    let text = fs::read_to_string(apps.join(name)).unwrap();
    assert!(text.contains(&format!("--browser {}", browser.id)) && text.contains(OURS));
    // The person's own entry is never touched.
    fs::write(apps.join("mine.desktop"), "[Desktop Entry]\n").unwrap();
    // No longer protected: Sauron's entry goes.
    sync_launchers(&home, program, |_| false);
    assert!(!apps.join(name).exists());
    assert!(apps.join("mine.desktop").exists());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn programs_are_split_from_their_arguments() {
    assert_eq!(split_exec("firefox %u"), ("firefox", "%u"));
    assert_eq!(split_exec("/home/u/run_zen.sh"), ("/home/u/run_zen.sh", ""));
    assert_eq!(
        split_exec("\"/home/u/zen/zen\" \"-taskbar-tab\" \"1b4b\""),
        ("\"/home/u/zen/zen\"", "\"-taskbar-tab\" \"1b4b\"")
    );
}

#[test]
fn a_browser_installed_at_home_is_wrapped_in_place_and_put_back_exactly() {
    let home = std::env::temp_dir().join(format!("bc-zen-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let apps = home.join(".local/share/applications");
    fs::create_dir_all(&apps).unwrap();
    // Zen installed in the home folder, with a web app on its profile.
    let main = format!(
        "[Desktop Entry]\nName=Zen Browser\nExec={}/run_zen.sh %u\nIcon=zen-browser\n\n[Desktop Action new-window]\nName=New Window\nExec={}/run_zen.sh --new-window %u\n",
        home.display(),
        home.display()
    );
    let webapp = format!(
        "[Desktop Entry]\nName=Google AI Studio\nExec=\"{}/zen/zen\" \"-new-window\" \"https://aistudio.google.com\" \"-profile\" \"{}/.zen/abc.Default (release)\"\n",
        home.display(),
        home.display()
    );
    let other = "[Desktop Entry]\nName=Notes\nExec=gedit\n";
    // A hidden "open with" entry, which links from other apps use.
    let open_with = format!(
        "[Desktop Entry]\nNoDisplay=true\nExec={}/zen/zen %u\nName=Zen\n",
        home.display()
    );
    fs::write(apps.join("userapp-Zen-X.desktop"), &open_with).unwrap();
    fs::write(apps.join("zen-browser.desktop"), &main).unwrap();
    fs::write(apps.join("zen.webapp-1.desktop"), &webapp).unwrap();
    fs::write(apps.join("notes.desktop"), other).unwrap();
    let zen = BROWSERS.iter().find(|b| b.id == "zen").unwrap();
    assert!(zen.installed(&home), "found from the person's own entry");
    assert_eq!(
        zen.program(&home).unwrap(),
        format!("{}/run_zen.sh", home.display())
    );

    let program = Path::new("/opt/sauron");
    sync_launchers(&home, program, |b| b.id == "zen");
    let wrapped = fs::read_to_string(apps.join("zen-browser.desktop")).unwrap();
    assert!(
        wrapped.contains(&format!(
            "Exec=/opt/sauron --browser zen --program {}/run_zen.sh --new-window %u",
            home.display()
        )),
        "{wrapped}"
    );
    let app = fs::read_to_string(apps.join("zen.webapp-1.desktop")).unwrap();
    assert!(app.contains("--browser zen --program \""), "{app}");
    assert_eq!(
        fs::read_to_string(apps.join("notes.desktop")).unwrap(),
        other
    );
    let link = fs::read_to_string(apps.join("userapp-Zen-X.desktop")).unwrap();
    assert!(link.contains("--browser zen --program"), "{link}");
    // Only the programs its own entries start may be launched for it.
    let programs = zen.programs(&home);
    assert!(programs.contains(&format!("{}/run_zen.sh", home.display())));
    assert!(programs.contains(&format!("{}/zen/zen", home.display())));
    let refused = zen.launch(&home, &["--program".into(), "/bin/sh".into()]);
    assert!(refused.unwrap_err().contains("isn't one of its programs"));
    // Still the browser's own program, not Sauron.
    assert_eq!(
        zen.program(&home).unwrap(),
        format!("{}/run_zen.sh", home.display())
    );
    // Syncing again changes nothing.
    sync_launchers(&home, program, |b| b.id == "zen");
    assert_eq!(
        fs::read_to_string(apps.join("zen-browser.desktop")).unwrap(),
        wrapped
    );
    // No longer protected: every entry is exactly as it was.
    sync_launchers(&home, program, |_| false);
    assert_eq!(
        fs::read_to_string(apps.join("zen-browser.desktop")).unwrap(),
        main
    );
    assert_eq!(
        fs::read_to_string(apps.join("zen.webapp-1.desktop")).unwrap(),
        webapp
    );
    assert_eq!(
        fs::read_to_string(apps.join("userapp-Zen-X.desktop")).unwrap(),
        open_with
    );
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn only_the_browsers_entries_are_wrapped_not_others_starting_with_env() {
    let home = std::env::temp_dir().join(format!("bc-env-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let apps = home.join(".local/share/applications");
    fs::create_dir_all(&apps).unwrap();
    let zen = "[Desktop Entry]\nName=Zen\nExec=env MOZ_X=1 /opt/zen/zen %u\n";
    let tool = "[Desktop Entry]\nName=Tool\nExec=env GTK_THEME=dark tool\n";
    // The marker merely mentioned in a comment doesn't make it Sauron's.
    let notes = format!("[Desktop Entry]\nName=Notes\n# {OURS}\nExec=gedit\n");
    fs::write(apps.join("zen-browser.desktop"), zen).unwrap();
    fs::write(apps.join("tool.desktop"), tool).unwrap();
    fs::write(apps.join("notes.desktop"), &notes).unwrap();
    sync_launchers(&home, Path::new("/opt/sauron"), |b| b.id == "zen");
    let wrapped = fs::read_to_string(apps.join("zen-browser.desktop")).unwrap();
    assert!(wrapped.contains("--browser zen"), "{wrapped}");
    assert_eq!(fs::read_to_string(apps.join("tool.desktop")).unwrap(), tool);
    assert_eq!(
        fs::read_to_string(apps.join("notes.desktop")).unwrap(),
        notes
    );
    sync_launchers(&home, Path::new("/opt/sauron"), |_| false);
    assert_eq!(
        fs::read_to_string(apps.join("zen-browser.desktop")).unwrap(),
        zen
    );
    assert!(apps.join("notes.desktop").exists(), "never deleted");
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn clears_caches_inside_and_outside_the_profile_only() {
    let home = std::env::temp_dir().join(format!("bc-browsers-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let chrome = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
    let profile = chrome.profile_dir(&home);
    fs::create_dir_all(profile.join("Default/Code Cache/js")).unwrap();
    fs::write(profile.join("Default/Code Cache/js/a"), vec![0u8; 1000]).unwrap();
    fs::create_dir_all(profile.join("BrowserMetrics")).unwrap();
    fs::write(
        profile.join("BrowserMetrics/BrowserMetrics-6B16E3AA.pma"),
        vec![0u8; 400],
    )
    .unwrap();
    fs::create_dir_all(profile.join("Default/Service Worker/CacheStorage")).unwrap();
    fs::write(profile.join("Default/History"), b"keep me").unwrap();
    fs::create_dir_all(home.join(".cache/google-chrome/Default")).unwrap();
    fs::write(home.join(".cache/google-chrome/Default/x"), vec![0u8; 500]).unwrap();
    assert_eq!(chrome.clear_caches(&home), 1900);
    assert!(!profile.join("Default/Code Cache").exists());
    assert!(!profile.join("BrowserMetrics").exists());
    // Web apps' offline data stays.
    assert!(profile.join("Default/Service Worker/CacheStorage").exists());
    assert!(!home.join(".cache/google-chrome").exists());
    assert_eq!(
        fs::read(profile.join("Default/History")).unwrap(),
        b"keep me"
    );
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn finds_who_has_files_open_in_a_folder() {
    let dir = std::env::temp_dir().join(format!("bc-users-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("exec sleep 5")
        .current_dir(&dir)
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(users_of(Path::new("/proc"), &dir).contains(&child.id()));
    close(&[child.id()]);
    let _ = child.wait();
    assert!(users_of(Path::new("/proc"), &dir).is_empty());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_linked_cache_folder_is_cleared_where_it_really_is() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("caches-linked-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let base = fs::canonicalize(base).unwrap();
    let home = base.join("home");
    // `~/.cache` on another disk, as on school computers.
    let real = base.join("disk/.cache");
    fs::create_dir_all(&real).unwrap();
    fs::create_dir_all(&home).unwrap();
    symlink(&real, home.join(".cache")).unwrap();
    // Something elsewhere a link below it points at: never followed.
    let others = base.join("others");
    fs::create_dir_all(&others).unwrap();
    fs::write(others.join("keep"), "theirs").unwrap();

    let brave = BROWSERS.iter().find(|b| b.id == "brave").unwrap();
    let profile = brave.profile_dir(&home);
    fs::create_dir_all(profile.join("Default")).unwrap();
    fs::write(profile.join("Default/Preferences"), "{}").unwrap();
    brave.link_caches(&home);
    let outside = real.join("BraveSoftware/sauron");
    assert_eq!(
        fs::read_link(profile.join("Default/Code Cache")).unwrap(),
        outside.join("Default/Code Cache")
    );
    fs::write(outside.join("Default/Code Cache/page"), "plaintext").unwrap();
    fs::create_dir_all(real.join("BraveSoftware/Default/Cache")).unwrap();
    fs::write(real.join("BraveSoftware/Default/Cache/x"), "plaintext").unwrap();
    symlink(&others, real.join("BraveSoftware/elsewhere")).unwrap();

    brave.clear_caches(&home);
    assert!(!real.join("BraveSoftware").exists(), "cleared");
    assert!(fs::symlink_metadata(profile.join("Default/Code Cache")).is_err());
    assert!(fs::symlink_metadata(home.join(".cache"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_to_string(others.join("keep")).unwrap(), "theirs");
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn caches_moved_outside_go_into_private_empty_folders_only() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let home = std::env::temp_dir().join(format!("caches-private-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    let home = fs::canonicalize(home).unwrap();
    let brave = BROWSERS.iter().find(|b| b.id == "brave").unwrap();
    let profile = brave.profile_dir(&home);
    fs::create_dir_all(&profile).unwrap();
    let outside = home.join(".cache/BraveSoftware/sauron");
    // Left from before, open to others and not empty.
    fs::create_dir_all(outside.join("GrShaderCache/old")).unwrap();
    fs::write(outside.join("GrShaderCache/left"), "x").unwrap();
    for dir in [&outside, &outside.join("GrShaderCache")] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    // A link where a cache folder should be: refused, the cache stays inside.
    let others = home.join("others");
    fs::create_dir_all(&others).unwrap();
    symlink(&others, outside.join("ShaderCache")).unwrap();
    // A crash report folder, and a link to outside earlier versions made.
    fs::create_dir_all(outside.join("Crashpad")).unwrap();
    symlink(outside.join("Crashpad"), profile.join("Crashpad")).unwrap();

    brave.link_caches(&home);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&outside), 0o700);
    assert_eq!(mode(&outside.join("GrShaderCache")), 0o700);
    assert_eq!(
        fs::read_dir(outside.join("GrShaderCache")).unwrap().count(),
        0
    );
    assert_eq!(
        fs::read_link(profile.join("GrShaderCache")).unwrap(),
        outside.join("GrShaderCache")
    );
    assert!(fs::symlink_metadata(profile.join("ShaderCache")).is_err());
    assert!(others.is_dir());
    // Crash reports stay inside the encrypted profile.
    assert!(fs::symlink_metadata(profile.join("Crashpad")).is_err());
    assert!(!CHROMIUM_TOP_CACHES.contains(&"Crashpad"));
    assert!(brave
        .cache_places(&home)
        .iter()
        .all(|(inside, _)| !inside.ends_with("Crashpad")));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn links_to_moved_caches_another_computer_kept_elsewhere_go() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("caches-gone-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let base = fs::canonicalize(base).unwrap();
    let home = base.join("home");
    // `~/.cache` points at a disk this computer doesn't have.
    fs::create_dir_all(&home).unwrap();
    symlink(base.join("other-disk/.cache"), home.join(".cache")).unwrap();
    let brave = BROWSERS.iter().find(|b| b.id == "brave").unwrap();
    let profile = brave.profile_dir(&home);
    fs::create_dir_all(profile.join("Default")).unwrap();
    fs::write(profile.join("Default/Preferences"), "{}").unwrap();
    let gone = base.join("other-disk/.cache/BraveSoftware/sauron");
    let place = |profile: &Path| {
        symlink(
            gone.join("Default/Code Cache"),
            profile.join("Default/Code Cache"),
        )
        .unwrap();
        symlink(gone.join("GrShaderCache"), profile.join("GrShaderCache")).unwrap();
    };
    // A link of someone's own to a missing folder stays.
    symlink(base.join("missing/notes"), profile.join("Default/Notes")).unwrap();
    let is_link = |path: &Path| fs::symlink_metadata(path).is_ok();

    // Unlocked here: no cache folder to move them to, so the browser keeps
    // them inside.
    place(&profile);
    brave.link_caches(&home);
    assert!(!is_link(&profile.join("Default/Code Cache")));
    assert!(!is_link(&profile.join("GrShaderCache")));
    // Locked: likewise.
    place(&profile);
    brave.clear_caches(&home);
    assert!(!is_link(&profile.join("Default/Code Cache")));
    assert!(!is_link(&profile.join("GrShaderCache")));
    assert!(is_link(&profile.join("Default/Notes")));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn a_lock_taken_over_by_a_starting_browser_is_never_removed() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("lock-race-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let profile = home.join("profile");
    fs::create_dir_all(&profile).unwrap();
    let stale = PathBuf::from(format!("{}-{GONE}", hostname()));
    let started = PathBuf::from(format!("{}-{}", hostname(), std::process::id()));
    let is_link = |name: &str| fs::symlink_metadata(profile.join(name)).is_ok();
    // Found stale, then a browser started and took it over before the
    // removal: its lock, socket and cookie all stay.
    symlink(&started, profile.join("SingletonLock")).unwrap();
    symlink(
        "/tmp/.org.chromium.new/SingletonSocket",
        profile.join("SingletonSocket"),
    )
    .unwrap();
    symlink("new-cookie", profile.join("SingletonCookie")).unwrap();
    assert!(!remove_stale_lock(&profile, &stale));
    assert!(is_link("SingletonLock") && is_link("SingletonSocket") && is_link("SingletonCookie"));
    // Still the stale one: all of it goes.
    fs::remove_file(profile.join("SingletonLock")).unwrap();
    symlink(&stale, profile.join("SingletonLock")).unwrap();
    assert!(remove_stale_lock(&profile, &stale));
    assert!(
        !is_link("SingletonLock") && !is_link("SingletonSocket") && !is_link("SingletonCookie")
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn firefox_is_protected_where_it_really_keeps_its_profile() {
    use sha2::Digest;
    let home = std::env::temp_dir().join(format!("sg-old-firefox-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let firefox = BROWSERS.iter().find(|b| b.id == "firefox").unwrap();
    let (old, new) = (home.join(".mozilla"), home.join(".config/mozilla"));
    // A new account, and one where something else made ~/.mozilla.
    assert_eq!(firefox.profile_dir(&home), new);
    fs::create_dir_all(old.join("extensions")).unwrap();
    assert_eq!(firefox.profile_dir(&home), new);
    // A profile from before Firefox moved: it stays in use, even with the
    // new folder there too.
    fs::create_dir_all(old.join("firefox")).unwrap();
    fs::write(old.join("firefox/profiles.ini"), "[Profile0]\n").unwrap();
    fs::create_dir_all(&new).unwrap();
    assert_eq!(firefox.profile_dir(&home), old);
    // Either is Firefox's, to lock it when it closes and clear its caches.
    for place in [&old, &new, &old.join("firefox")] {
        assert_eq!(for_profile(&home, place).unwrap().id, "firefox");
    }
    // Encrypting all of ~/.config doesn't protect a profile outside it.
    let config = [home.join(".config")];
    assert!(crate::vault::browser_folders_in(&config, &home, firefox).is_empty());
    assert!(!crate::vault::covers_profile(&config, &home, firefox));

    // The one Sauron encrypted counts first.
    let vault = AppPaths::from_home(home.clone()).vault_dir;
    fs::create_dir_all(&vault).unwrap();
    fs::set_permissions(&vault, fs::Permissions::from_mode(0o700)).unwrap();
    let encrypt = |folder: &Path| {
        let path = folder.as_os_str().as_encoded_bytes();
        let store = vault.join(format!("sg-{:x}", sha2::Sha256::digest(path)));
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("path"), path).unwrap();
        fs::write(store.join("mount-id"), "1:1").unwrap();
        fs::write(store.join("cipher/gocryptfs.conf"), "{}").unwrap();
        store
    };
    let store = encrypt(&new);
    assert_eq!(firefox.profile_dir(&home), new);
    let registered = [new.clone()];
    assert_eq!(
        crate::vault::browser_folders_in(&registered, &home, firefox),
        registered
    );
    assert!(crate::vault::covers_profile(&registered, &home, firefox));
    fs::remove_dir_all(store).unwrap();
    // Locked, its profile can't be looked at: still the same folder.
    encrypt(&old);
    fs::set_permissions(&old, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(firefox.profile_dir(&home), old);
    fs::remove_dir_all(&vault).unwrap();
    assert_eq!(firefox.profile_dir(&home), old, "closed, its data deleted");
    fs::set_permissions(&old, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_web_app_naming_the_browser_by_its_real_path_is_wrapped_too() {
    let home = std::env::temp_dir().join(format!("sg-web-app-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let apps = home.join(".local/share/applications");
    fs::create_dir_all(&apps).unwrap();
    // As Chrome installs itself: the menu names a link, and Chrome writes
    // where that leads into its web apps' entries.
    let program = |name: &str| {
        let real = home.join(name);
        fs::write(&real, "").unwrap();
        real
    };
    let (chrome, other) = (program("google-chrome"), program("other"));
    let link = home.join("google-chrome-stable");
    std::os::unix::fs::symlink(&chrome, &link).unwrap();
    let entry = |name: &str, exec: String| {
        let path = apps.join(name);
        fs::write(&path, format!("[Desktop Entry]\nExec={exec}\n")).unwrap();
        path
    };
    entry("google-chrome.desktop", format!("{} %U", link.display()));
    let web = entry(
        "chrome-abc-Default.desktop",
        format!("{} --app-id=abc", chrome.display()),
    );
    let unrelated = entry("other.desktop", other.display().to_string());
    let read = |path: &Path| fs::read_to_string(path).unwrap();
    let (before, untouched) = (read(&web), read(&unrelated));

    sync_launchers(&home, Path::new("/opt/sauron"), |b| b.id == "chrome");
    assert!(read(&web).contains("Exec=/opt/sauron --browser chrome --program"));
    assert_eq!(read(&unrelated), untouched);
    // Its program may then be started for Chrome.
    let browser = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
    assert!(browser
        .programs(&home)
        .contains(&chrome.display().to_string()));
    sync_launchers(&home, Path::new("/opt/sauron"), |_| false);
    assert_eq!(read(&web), before);
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_browser_that_crashed_leaves_no_process_and_no_live_lock() {
    let home = std::env::temp_dir().join(format!("sg-crashed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let chrome = BROWSERS.iter().find(|b| b.id == "chrome").unwrap();
    let lock = chrome.profile_dir(&home).join("SingletonLock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let apps = home.join(".local/share/applications");
    fs::create_dir_all(&apps).unwrap();
    // Takes Chromium's lock as Chromium does, then crashes.
    let script = home.join("crashing-chrome");
    let text = format!(
        "#!/bin/sh\nln -s \"{}-$$\" '{}'\nkill -9 $$\n",
        hostname(),
        lock.display()
    );
    fs::write(&script, text).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let entry = format!("[Desktop Entry]\nExec={} %U\n", script.display());
    fs::write(apps.join("google-chrome.desktop"), entry).unwrap();
    chrome.launch(&home, &[]).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !chrome.clear_stale_lock(&home) {
        assert!(
            std::time::Instant::now() < until,
            "its lock looks as if it still ran"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    fs::remove_dir_all(&home).unwrap();
}
