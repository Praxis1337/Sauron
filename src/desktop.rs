//! Sauron on the desktop: its icon in GNOME's Files app and, for released
//! builds, its entry in the app list, its pin in the favourites and its
//! start at login.
//!
//! Sauron's icon in GNOME's Files app.
//!
//! A Linux program file carries no icon, so Files shows a generic one for
//! it. GNOME accepts a per-file icon instead: a note in this account's file
//! metadata saying which picture to show for a path. It is only a display
//! hint, kept for this account alone, and a new program file (after an
//! update, a rebuild or a copy) starts without it. So Sauron sets it on its
//! own program file each time it starts, pointing at its icon, which it puts
//! in this account's icon folder from the copy built into the program.
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_temp_id() -> u64 {
    TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// The 512 px icon, built into the program.
const ICON: &[u8] = include_bytes!("../assets/sauron.png");

/// Where the icon goes: this account's icon theme, where launchers find it too.
pub fn icon_path(home: &Path) -> PathBuf {
    home.join(".local/share/icons/hicolor/512x512/apps/sauron.png")
}

/// Put the icon in place, unless the same picture is already there.
fn place_icon(path: &Path) -> std::io::Result<()> {
    if fs::read(path).is_ok_and(|current| current == ICON) {
        return Ok(());
    }
    let folder = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(
        ".sauron-{}-{}.png",
        std::process::id(),
        next_temp_id()
    ));
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&temporary)
        .and_then(|mut f| f.write_all(ICON).and_then(|_| f.sync_all()));
    match written.and_then(|_| fs::rename(&temporary, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&temporary);
            Err(e)
        }
    }
}

/// A `file://` address for `path`, with anything but plain characters escaped.
pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Show Sauron's icon for its own program file in Files. Best effort: a
/// desktop without `gio` (not GNOME) is simply left as it is.
pub fn show_icon_in_files(home: &Path) {
    let gio = crate::tools::path("gio");
    if !gio.is_file() {
        return;
    }
    // The program file as it is now; none if it was replaced or deleted.
    let Ok(program) = fs::read_link("/proc/self/exe") else {
        return;
    };
    if !program.is_file() {
        return;
    }
    let icon = icon_path(home);
    if place_icon(&icon).is_err() {
        return;
    }
    let _ = crate::tools::command("gio")
        .arg("set")
        .arg("--")
        .arg(&program)
        .arg("metadata::custom-icon")
        .arg(file_uri(&icon))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Where desktop entries live: `$XDG_DATA_HOME` or `~/.local/share`.
fn data_home(home: &Path) -> PathBuf {
    xdg(home, "XDG_DATA_HOME", ".local/share")
}

/// Where per-account settings live: `$XDG_CONFIG_HOME` or `~/.config`.
fn config_home(home: &Path) -> PathBuf {
    xdg(home, "XDG_CONFIG_HOME", ".config")
}

fn xdg(home: &Path, var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(fallback))
}

/// Whether this is a Wayland session, where X11 programs can't draw over the
/// desktop nor change the screen's colours.
pub fn on_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// The entry in GNOME's app list.
pub fn launcher_path(home: &Path) -> PathBuf {
    data_home(home).join("applications/sauron.desktop")
}

/// The entry that starts Sauron when this account logs in.
pub fn autostart_path(home: &Path) -> PathBuf {
    config_home(home).join("autostart/sauron.desktop")
}

/// `path` as one `Exec=` argument: quoted, with what desktop entries treat
/// specially escaped (string escapes first, then argument quoting).
fn exec_argument(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    let mut quoted = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    Some(format!(
        "\"{}\"",
        quoted.replace('\\', "\\\\").replace('%', "%%")
    ))
}

const ENTRY_HEAD: &str = "[Desktop Entry]\nType=Application\nName=Sauron\nIcon=sauron\nStartupWMClass=sauron\nTerminal=false\n";

/// The app list entry for the program at `program`.
fn launcher_entry(program: &Path) -> Option<String> {
    Some(format!(
        "{ENTRY_HEAD}Comment=Log time, Cluster Share, Monitor and Vault for your post\nCategories=Utility;Security;\nExec={} --gui\n",
        exec_argument(program)?
    ))
}

/// The login entry: starts Sauron in the background (its window hidden).
fn autostart_entry(program: &Path) -> Option<String> {
    Some(format!(
        "{ENTRY_HEAD}Exec=/usr/bin/env SAURON_LOGIN=1 {} --gui\nX-GNOME-Autostart-enabled=true\n",
        exec_argument(program)?
    ))
}

/// Write `contents` to `path` unless it already holds exactly that.
fn place_text(path: &Path, contents: &str) -> std::io::Result<()> {
    if fs::read(path).is_ok_and(|current| current == contents.as_bytes()) {
        return Ok(());
    }
    let folder = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(
        ".sauron-{}-{}.desktop.tmp",
        std::process::id(),
        next_temp_id()
    ));
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&temporary)
        .and_then(|mut f| f.write_all(contents.as_bytes()).and_then(|_| f.sync_all()));
    match written.and_then(|_| fs::rename(&temporary, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&temporary);
            Err(e)
        }
    }
}

/// The program file as it is now, if it still exists.
fn this_program() -> Option<PathBuf> {
    fs::read_link("/proc/self/exe").ok().filter(|p| p.is_file())
}

/// Start Sauron at login, or stop doing so. Points at this program file.
pub fn set_autostart(home: &Path, on: bool) -> std::io::Result<()> {
    let path = autostart_path(home);
    if !on {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let program = this_program().ok_or(std::io::ErrorKind::NotFound)?;
    let entry = autostart_entry(&program).ok_or(std::io::ErrorKind::InvalidInput)?;
    place_text(&path, &entry)
}

/// `favorite-apps` (GVariant text, e.g. `['a.desktop', 'b.desktop']` or
/// `@as []`) with `sauron.desktop` added at the end, or `None` if it is
/// already there or the text isn't a list.
fn with_sauron_pinned(current: &str) -> Option<String> {
    let current = current.trim();
    if current.contains("'sauron.desktop'") {
        return None;
    }
    let list = current.strip_prefix("@as ").unwrap_or(current).trim();
    let inner = list.strip_prefix('[')?.strip_suffix(']')?.trim();
    Some(if inner.is_empty() {
        "['sauron.desktop']".into()
    } else {
        format!("[{inner}, 'sauron.desktop']")
    })
}

/// Pin Sauron to GNOME's dock favourites. Returns `Ok(true)` if newly added,
/// `Ok(false)` if already present, or `Err` if GNOME's `gsettings` isn't
/// available or failed.
fn pin_favorite_checked() -> Result<bool, String> {
    let gsettings = crate::tools::path("gsettings");
    if !gsettings.is_file() {
        return Err("gsettings not found".into());
    }
    let out = crate::tools::command("gsettings")
        .args(["get", "org.gnome.shell", "favorite-apps"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("could not read GNOME favourites".into());
    }
    let current = String::from_utf8_lossy(&out.stdout);
    if current.trim().contains("'sauron.desktop'") {
        return Ok(false);
    }
    let Some(list) = with_sauron_pinned(&current) else {
        return Err("unexpected GNOME favourites format".into());
    };
    let status = crate::tools::command("gsettings")
        .args(["set", "org.gnome.shell", "favorite-apps", &list])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(true)
    } else {
        Err("could not update GNOME favourites".into())
    }
}

/// Pin Sauron to GNOME's dock favourites. Best effort: without GNOME's
/// `gsettings` nothing happens.
fn pin_favorite() {
    let _ = pin_favorite_checked();
}

/// Remove pre-rename desktop entries so BeauCold / ScreenGuard don't linger
/// in the app list or launch a second copy at login.
fn remove_legacy_entries(home: &Path) {
    let apps = data_home(home).join("applications");
    let auto = config_home(home).join("autostart");
    for path in [
        apps.join("beaucold.desktop"),
        apps.join("screenguard.desktop"),
        apps.join("screenguard-rust.desktop"),
        auto.join("beaucold.desktop"),
        auto.join("screenguard.desktop"),
        auto.join("screenguard-rust.desktop"),
    ] {
        let _ = fs::remove_file(path);
    }
}

/// Whether the login entry was turned off in the desktop's own settings
/// (GNOME's Startup Applications).
pub fn turned_off(home: &Path) -> bool {
    fs::read_to_string(autostart_path(home)).is_ok_and(|entry| says_off(&entry))
}

fn says_off(entry: &str) -> bool {
    entry
        .lines()
        .any(|l| matches!(l.trim(), "X-GNOME-Autostart-enabled=false" | "Hidden=true"))
}

/// Make a released Sauron part of the desktop: listed in GNOME's apps
/// (pointing at this program file, refreshed each start in case it moved),
/// started at login if `start_at_login`, and pinned to the favourites when
/// `pin` (done once; the caller remembers). Local builds never call this.
pub fn integrate(home: &Path, start_at_login: bool, pin: bool) {
    let Some(program) = this_program() else {
        return;
    };
    let _ = place_icon(&icon_path(home));
    let listed = launcher_entry(&program)
        .is_some_and(|entry| place_text(&launcher_path(home), &entry).is_ok());
    let _ = set_autostart(home, start_at_login);
    remove_legacy_entries(home);
    // GNOME only keeps favourites it can find in the app list.
    if pin && listed {
        pin_favorite();
    }
}

/// Re-register Sauron's desktop launcher, enable Start at login, and pin it to
/// GNOME's dock favourites on explicit user request from Settings.
pub fn pin_and_enable_startup(home: &Path) -> Result<String, String> {
    let program =
        this_program().ok_or_else(|| "Could not locate the Sauron binary.".to_string())?;
    let _ = place_icon(&icon_path(home));
    let entry = launcher_entry(&program)
        .ok_or_else(|| "Could not build the app-list entry.".to_string())?;
    place_text(&launcher_path(home), &entry)
        .map_err(|e| format!("Could not write app-list entry: {e}"))?;
    set_autostart(home, true).map_err(|e| format!("Could not enable Start at login: {e}"))?;
    remove_legacy_entries(home);
    match pin_favorite_checked() {
        Ok(true) => Ok("Pinned Sauron to GNOME favourites and enabled Start at login.".into()),
        Ok(false) => {
            Ok("Sauron is already in GNOME favourites; startup and app entry refreshed.".into())
        }
        Err(_) => {
            Ok("Start at login is on. This desktop has no GNOME favourites to pin to.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sauron_is_added_to_favourites_once() {
        assert_eq!(
            with_sauron_pinned("['org.gnome.Nautilus.desktop', 'firefox.desktop']\n").as_deref(),
            Some("['org.gnome.Nautilus.desktop', 'firefox.desktop', 'sauron.desktop']")
        );
        assert_eq!(
            with_sauron_pinned("@as []").as_deref(),
            Some("['sauron.desktop']")
        );
        assert_eq!(with_sauron_pinned("['a.desktop', 'sauron.desktop']"), None);
        assert_eq!(with_sauron_pinned("not a list"), None);
    }

    #[test]
    fn entries_quote_the_program_path() {
        let entry = launcher_entry(Path::new("/home/me/Sauron app/sauron")).unwrap();
        assert!(entry.contains("Exec=\"/home/me/Sauron app/sauron\" --gui\n"));
        assert!(exec_argument(Path::new("/tmp/50%/sauron"))
            .unwrap()
            .contains("50%%"));
        let login = autostart_entry(Path::new("/opt/sauron")).unwrap();
        assert!(login.contains("Exec=/usr/bin/env SAURON_LOGIN=1 \"/opt/sauron\" --gui"));
    }

    #[test]
    fn addresses_escape_everything_but_plain_characters() {
        assert_eq!(
            file_uri(Path::new("/home/me/.local/share/icons/sauron.png")),
            "file:///home/me/.local/share/icons/sauron.png"
        );
        assert_eq!(
            file_uri(Path::new("/home/my files/é#?.png")),
            "file:///home/my%20files/%C3%A9%23%3F.png"
        );
    }

    #[test]
    fn the_icon_is_placed_once_and_kept_up_to_date() {
        let home = std::env::temp_dir().join(format!("bc-desktop-{}", std::process::id()));
        let icon = icon_path(&home);
        place_icon(&icon).unwrap();
        assert_eq!(fs::read(&icon).unwrap(), ICON);
        // An old picture is replaced; leftovers aren't.
        fs::write(&icon, b"old").unwrap();
        place_icon(&icon).unwrap();
        assert_eq!(fs::read(&icon).unwrap(), ICON);
        assert_eq!(fs::read_dir(icon.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn concurrent_place_text_never_collides_on_temp_filename() {
        let dir = std::env::temp_dir().join(format!("bc-desktop-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("sauron.desktop");
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let p = target.clone();
                std::thread::spawn(move || {
                    for j in 0..10 {
                        place_text(&p, &format!("entry-{i}-{j}\n")).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert!(target.is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn turned_off_in_gnomes_startup_applications_is_noticed() {
        let on = autostart_entry(Path::new("/opt/sauron")).unwrap();
        assert!(!says_off(&on));
        assert!(says_off(&on.replace("enabled=true", "enabled=false")));
        assert!(says_off(&format!("{on}Hidden=true\n")));
    }
}
