//! Shared fixtures: apps set up in a temporary home, a real vault, and what
//! a person does on the Focus and Notes pages.

use super::*;
use crate::app::update::focus::FocusMsg as F;
use iced::widget::text_editor::{Action, Edit};
use std::fs;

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
    app.system_calm = true;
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
            ..Config::default()
        };
        cfg.save_atomic(&self.p).unwrap();
        let (mut app, _) = App::new((self.p.clone(), cfg, Tab::Vault));
        app.system_calm = true;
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

/// A signed release found on the update server.
pub(super) fn release(build: u64) -> sauron::updates::Release {
    sauron::updates::Release {
        channel: sauron::updates::Channel::Dev,
        build,
        commit: "c".repeat(40),
        version: "0.9.0".into(),
        notes: vec![],
        banner: None,
    }
}

/// One Focus message, handled as the app does.
pub(super) fn flow(app: &mut App, msg: F) {
    let _ = app.update(Msg::Flow(msg));
}

/// Pastes `text` in the open note.
pub(super) fn paste(app: &mut App, text: &str) {
    flow(
        app,
        F::Edit(Action::Edit(Edit::Paste(text.to_string().into()))),
    );
}

/// Writes `file` in the notes folder `dir`, with the folders it's in.
pub(super) fn write_note(dir: &std::path::Path, file: &str, text: &str) {
    let p = dir.join(file);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// Another app writes `file`, at a time of its own.
pub(super) fn write_outside(dir: &std::path::Path, file: &str, text: &str) {
    write_note(dir, file, text);
    let later = std::time::SystemTime::now() + Duration::from_secs(2);
    let f = fs::File::options().write(true).open(dir.join(file));
    f.unwrap().set_modified(later).unwrap();
}

/// Where the note at `path` is in the list.
pub(super) fn note_at(app: &App, path: &str) -> usize {
    app.focus
        .notes
        .iter()
        .position(|n| n.path() == path)
        .unwrap_or_else(|| panic!("no note {path}"))
}

/// The path of the open note.
pub(super) fn open_path(app: &App) -> String {
    app.focus.notes[app.focus.note].path()
}

/// A click on a note's row: press, then let go.
pub(super) fn click_note(app: &mut App, path: &str) {
    let i = note_at(app, path);
    flow(app, F::NotePress(i));
    flow(app, F::NoteRelease);
}

/// A click in the open note's text.
pub(super) fn click_text(app: &mut App) {
    flow(app, F::Edit(Action::Click(iced::Point::new(5., 5.))));
}

/// New note in the list, `name` typed for it but not entered.
pub(super) fn name_a_note(app: &mut App, name: &str) {
    flow(app, F::NewNoteIn(String::new()));
    flow(app, F::NamingDraft(name.into()));
}

/// The once-a-second tick, a second after the last edit.
pub(super) fn second_later(app: &mut App) {
    let ago = Instant::now() - Duration::from_secs(1);
    if app.focus.tasks_dirty.is_some() {
        app.focus.tasks_dirty = Some(ago);
    }
    if app.focus.notes_dirty.is_some() {
        app.focus.notes_dirty = Some(ago);
    }
    app.ticks = 3;
    let _ = app.focus_tick();
}

/// Someone who had Sauron before a big update, looking at its window.
pub(super) fn updated_app(name: &str) -> (App, std::path::PathBuf) {
    let (mut app, home) = home_app(name);
    app.welcome = None;
    app.modal = None;
    app.focused = true;
    app.system_calm = true;
    app.c.welcome_seen = true;
    app.c.notice_accepted = true;
    app.c.beta_intro_revision = sauron::config::BETA_INTRO_REVISION;
    (app, home)
}

/// Long enough ago for a second press to count (see `focus::again`).
pub(super) fn a_moment_ago() -> std::time::Instant {
    std::time::Instant::now() - std::time::Duration::from_millis(600)
}
