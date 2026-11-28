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
};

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
    let temporary = folder.join(format!(".sauron-{}.png", std::process::id()));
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
