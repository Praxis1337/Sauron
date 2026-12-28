//! Shared fixtures: apps set up in a temporary home.

use super::*;

pub(super) fn home_app(name: &str) -> (App, PathBuf) {
    let home = std::env::temp_dir().join(format!("sg-home-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (app, _) = App::new((paths, Config::default(), Tab::Home));
    (app, home)
}

/// An app with Reduce motion on, nothing over its page.
pub(super) fn calm_app(name: &str) -> (App, PathBuf) {
    let (mut app, home) = home_app(name);
    app.welcome = None;
    app.modal = None;
    app.c.reduce_motion = Some(true);
    (app, home)
}

/// A home with really encrypted folders (gocryptfs and FUSE), all open, with
/// the password "right".
pub(super) struct RealVault {
    pub p: AppPaths,
    pub home: PathBuf,
    dirs: Vec<PathBuf>,
}

impl RealVault {
    pub(super) fn new(name: &str, dirs: &[&str]) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("sg-real-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let mut p = AppPaths::from_home(home.clone());
        p.local_disk = home.join("goinfre");
        std::fs::create_dir(&p.local_disk).unwrap();
        let bin = p.data_dir.join("bin");
        for dir in [
            home.join(".local"),
            home.join(".local/share"),
            p.data_dir.clone(),
            bin.clone(),
        ] {
            let _ = std::fs::create_dir(&dir);
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let source = std::env::var_os("SAURON_TEST_GOCRYPTFS").expect("set SAURON_TEST_GOCRYPTFS");
        std::fs::copy(source, bin.join("gocryptfs")).unwrap();
        std::fs::set_permissions(
            bin.join("gocryptfs"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let dirs: Vec<PathBuf> = dirs.iter().map(|d| home.join(d)).collect();
        for dir in &dirs {
            std::fs::create_dir_all(dir.join("p")).unwrap();
            std::fs::write(dir.join("p/file"), "x").unwrap();
        }
        vault::add_folders(&p, &dirs, Zeroizing::new("right".into()), None, false).unwrap();
        assert_eq!(vault::unlocked_dirs(&p).unwrap().len(), dirs.len());
        Self { p, home, dirs }
    }

    pub(super) fn app(&self) -> App {
        let cfg = Config {
            encrypt_dirs: self.dirs.clone(),
            reduce_motion: Some(true),
            ..Config::default()
        };
        cfg.save_atomic(&self.p).unwrap();
        let (mut app, _) = App::new((self.p.clone(), cfg, Tab::Vault));
        app.welcome = None;
        app.modal = None;
        app
    }

    /// The person's own menu entry for a made-up Zen that runs `body` (sh).
    pub(super) fn fake_zen(&self, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let script = self.home.join("fake-zen");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let apps = self.home.join(".local/share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("zen.desktop"),
            format!("[Desktop Entry]\nName=Zen\nExec={} %u\n", script.display()),
        )
        .unwrap();
    }
}

impl Drop for RealVault {
    fn drop(&mut self) {
        for dir in &self.dirs {
            for _ in 0..20 {
                if vault::lock_folder(&self.p, dir).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        if vault::unlocked_dirs(&self.p).is_ok_and(|d| d.is_empty()) {
            use std::os::unix::fs::PermissionsExt;
            for dir in &self.dirs {
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }
}
