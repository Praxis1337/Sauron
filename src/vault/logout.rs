//! When the desktop session ends: the open encrypted folders are flushed
//! and closed while there's still time, and what a browser kept outside
//! them in plain files goes.
use super::*;

/// Best-effort clean flush and unmount of open Vault mounts when the desktop
/// session is ending (`SIGTERM`/`SIGHUP`), preventing torn ciphertext blocks
/// if systemd kills `gocryptfs` while browsers still have dirty buffers.
pub fn flush_on_logout(p: &AppPaths) {
    let Ok(mut open) = overlay::unlocked_dirs(p) else {
        return;
    };
    let moved = overlay::open_elsewhere(p);
    open.extend(moved.iter().map(|(_, point)| point.clone()));
    if open.is_empty() {
        return;
    }
    close_at_logout(p, open, |dir| {
        overlay::unmount_once(dir, false).is_ok() && !overlay::is_mounted(dir).unwrap_or(true)
    });
    // A browser's caches outside are found by its own path.
    for (dir, _) in &moved {
        clear_caches_at_logout(p, dir);
    }
}

/// The work of [`flush_on_logout`] on the open folders `open`; `unmount`
/// closes one and says whether it's closed.
fn close_at_logout(
    p: &AppPaths,
    open: std::collections::BTreeSet<PathBuf>,
    unmount: impl Fn(&Path) -> bool,
) {
    // 1. Flush FUSE page cache immediately and nudge processes using open mounts
    //    with SIGTERM so browsers flush SQLite/LevelDB before SIGKILL arrives.
    for dir in &open {
        let _ = overlay::flush_filesystem(dir);
        let pids = crate::browsers::users_of(Path::new("/proc"), dir);
        if !pids.is_empty() {
            crate::browsers::close(&pids);
        }
    }
    // 2. Unmount each folder as soon as its users exit (bounded to ~1.5 s total).
    let mut pending: Vec<PathBuf> = open.into_iter().collect();
    for attempt in 0..16 {
        pending.retain(|dir| {
            if !crate::browsers::users_of(Path::new("/proc"), dir).is_empty() {
                return true;
            }
            let _ = overlay::flush_filesystem(dir);
            // A browser's caches moved outside go first, as at every lock:
            // they're plain files, and its links to them are taken away
            // while the profile is still open.
            clear_caches_at_logout(p, dir);
            if unmount(dir) {
                let _ = overlay::seal_and_verify_empty(dir);
                false
            } else {
                true
            }
        });
        if pending.is_empty() || attempt == 15 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // 3. Final flush on any remaining open mounts and the backing cipher disk.
    //    A browser still running is killed with the session: its caches
    //    outside go now all the same, never left behind in plain files.
    for dir in &pending {
        clear_caches_at_logout(p, dir);
        let _ = overlay::flush_filesystem(dir);
    }
    if p.vault_dir.is_dir() {
        let _ = overlay::flush_filesystem(&p.vault_dir);
    }
}

/// Clear the caches outside the encrypted profile of the browser whose
/// folder `dir` is, if it's one's.
fn clear_caches_at_logout(p: &AppPaths, dir: &Path) {
    if let Some(browser) = crate::browsers::for_profile(&p.home_dir, dir) {
        browser.clear_caches_at_logout(&p.home_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A home folder of its own with Brave's profile open (its caches
    /// moved outside), never the real one.
    fn open_brave(tag: &str) -> (AppPaths, &'static crate::browsers::Browser, PathBuf) {
        let home = std::env::temp_dir().join(format!("sauron-logout-{tag}-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let p = AppPaths::from_home(fs::canonicalize(home).unwrap());
        let brave = crate::browsers::BROWSERS
            .iter()
            .find(|b| b.id == "brave")
            .unwrap();
        let profile = brave.profile_dir(&p.home_dir);
        fs::create_dir_all(profile.join("Default/Cache")).unwrap();
        fs::write(profile.join("Default/Preferences"), "{}").unwrap();
        fs::write(profile.join("Default/Cache/page"), "encrypted").unwrap();
        brave.link_caches(&p.home_dir);
        let outside = p.home_dir.join(".cache/BraveSoftware");
        fs::write(outside.join("sauron/Default/Code Cache/page"), "plaintext").unwrap();
        fs::create_dir_all(outside.join("Default/Cache")).unwrap();
        fs::write(outside.join("Default/Cache/page"), "plaintext").unwrap();
        (p, brave, profile)
    }

    /// Whether anything of the browser's is left in plain files outside
    /// the profile, or a link to there inside it.
    fn caches_left(p: &AppPaths, profile: &Path) -> bool {
        p.home_dir.join(".cache/BraveSoftware").exists()
            || fs::symlink_metadata(profile.join("Default/Code Cache")).is_ok()
            || fs::symlink_metadata(profile.join("GrShaderCache")).is_ok()
    }

    #[test]
    fn logging_out_clears_a_browsers_caches_outside_before_it_closes() {
        let (p, _, profile) = open_brave("closed");
        assert!(caches_left(&p, &profile));
        let unmounted = Cell::new(0);
        let unmount = |dir: &Path| {
            // Gone already while the profile is still open.
            assert!(!caches_left(&p, dir));
            // Closing hides what's inside, as unmounting would.
            fs::rename(dir, p.home_dir.join("cipher")).unwrap();
            fs::create_dir(dir).unwrap();
            unmounted.set(unmounted.get() + 1);
            true
        };
        close_at_logout(&p, [profile.clone()].into(), unmount);
        assert_eq!(unmounted.get(), 1);
        // The caches inside stay encrypted, for the next lock to clear.
        let inside = p.home_dir.join("cipher");
        assert!(inside.join("Default/Cache/page").is_file());
        assert!(inside.join("Default/Preferences").is_file());
        fs::set_permissions(&profile, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&p.home_dir).unwrap();
    }

    #[test]
    fn a_browser_still_running_at_logout_loses_its_caches_outside_too() {
        let (p, _, profile) = open_brave("running");
        // A browser that doesn't close when asked, stopped however the
        // test ends.
        struct Stubborn(std::process::Child);
        impl Drop for Stubborn {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let browser = Stubborn(
            Command::new("/bin/sh")
                .arg("-c")
                .arg("trap '' TERM; exec sleep 30")
                .current_dir(&profile)
                .spawn()
                .unwrap(),
        );
        // Asked to close before the shell ignores TERM, it would close:
        // wait until it has become `sleep`, which keeps ignoring it. A
        // fixed pause was too short on a busy machine.
        let cmdline = format!("/proc/{}/cmdline", browser.0.id());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !fs::read(&cmdline).is_ok_and(|c| c.starts_with(b"sleep\0")) {
            assert!(
                std::time::Instant::now() < until,
                "the browser never started"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        close_at_logout(&p, [profile.clone()].into(), |_| {
            panic!("never closed under a running browser")
        });
        drop(browser);
        assert!(!caches_left(&p, &profile));
        assert!(profile.join("Default/Cache/page").is_file());
        fs::remove_dir_all(&p.home_dir).unwrap();
    }
}
