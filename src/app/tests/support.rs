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
