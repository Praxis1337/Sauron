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
fn a_lock_from_another_computer_or_a_gone_process_is_stale() {
    let alive = |pid: u32| pid == 42;
    // Left on another computer: the home folder followed you here.
    assert!(stale_lock("c3r6p5.1337.ma-1356290", "c2r4p12", alive));
    assert!(stale_lock("c3r6p5.1337.ma-42", "c2r4p12.1337.ma", alive));
    // This computer, short or full name alike.
    assert!(
        !stale_lock("c2r4p12.1337.ma-42", "c2r4p12", alive),
        "still running"
    );
    assert!(stale_lock("c2r4p12.1337.ma-7", "c2r4p12", alive), "gone");
    assert!(stale_lock("C2R4P12-7", "c2r4p12", alive));
    // Unreadable: never guessed at.
    assert!(!stale_lock("nonsense", "c2r4p12", alive));
    assert!(!stale_lock("-42", "c2r4p12", alive));
    assert!(!stale_lock("c3r6p5-1", "", alive));
}

#[test]
fn chromium_caches_go_outside_an_open_profile_and_come_back_at_lock() {
    use std::os::unix::fs::symlink;
    let home = std::env::temp_dir().join(format!("caches-out-{}", std::process::id()));
    let brave = BROWSERS.iter().find(|b| b.id == "brave").unwrap();
    let profile = brave.profile_dir(&home);
    fs::create_dir_all(profile.join("Default/Code Cache/js")).unwrap();
    fs::write(profile.join("Default/Preferences"), "{}").unwrap();
    fs::write(profile.join("Default/Code Cache/js/old"), "x").unwrap();
    fs::create_dir_all(profile.join("Default/Local Storage")).unwrap();
    // A file of a cache's name is someone's: left alone.
    fs::write(profile.join("Crashpad"), "mine").unwrap();
    symlink("c3r6p5.1337.ma-1356290", profile.join("SingletonLock")).unwrap();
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
        fs::read_to_string(profile.join("Crashpad")).unwrap(),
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
