//! Reading a file a notification (or a player) names. Any app on the bus
//! may name any path: a FIFO, a terminal or a device would block the
//! thread that reads it forever, and with it every notification, and just
//! opening some devices does something (a serial port resets the board on
//! it). So the path is looked at first and only a plain file of a sane
//! size is opened, without waiting, and read.
//!
//! Links are followed: icons, desktop entries and covers are often links
//! (hicolor's, Flatpak's exports, Nix profiles), and refusing them would
//! add nothing, since the sender could name the target itself.
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

/// The bytes of the plain file at `path`, at most `most` of them: None for
/// anything else (a folder, a FIFO, a device, a socket), a larger file, or
/// one that can't be read.
pub(in crate::app::desktop_clock) fn read_plain(path: &Path, most: u64) -> Option<Vec<u8>> {
    // Looked at before it's opened: a FIFO or a device is never opened.
    let before = std::fs::metadata(path).ok()?;
    if !before.is_file() || before.len() > most {
        return None;
    }
    // Should the path be swapped for a FIFO or a terminal in between, the
    // open still never waits and never takes the terminal as ours.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    // Asked again of the file just opened (fstat): it must be the plain
    // file looked at, not something swapped in after the first look.
    let meta = file.metadata().ok()?;
    let same = (meta.dev(), meta.ino()) == (before.dev(), before.ino());
    if !same || !meta.is_file() || meta.len() > most {
        return None;
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    // The file may grow while it's read: never past `most`.
    file.take(most.saturating_add(1))
        .read_to_end(&mut data)
        .ok()?;
    (data.len() as u64 <= most).then_some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sauron-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mkfifo(path: &Path) {
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    #[test]
    fn only_plain_files_are_read_and_nothing_waits() {
        let dir = temp_dir("plain");
        let file = dir.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();
        assert_eq!(read_plain(&file, 5).as_deref(), Some(&b"hello"[..]));
        assert_eq!(read_plain(&file, 4), None, "too large");
        assert_eq!(read_plain(&dir, 100), None, "a folder");
        assert_eq!(read_plain(&dir.join("none"), 100), None);
        // Links are followed, as icons and desktop entries often are.
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(read_plain(&link, 100).as_deref(), Some(&b"hello"[..]));
        // A FIFO nobody writes to: refused at once, not waited on, named
        // directly or through a link.
        let fifo = dir.join("x.desktop");
        mkfifo(&fifo);
        let fifo_link = dir.join("fifo-link");
        std::os::unix::fs::symlink(&fifo, &fifo_link).unwrap();
        // Read on a thread of its own: were it to wait, the test fails
        // instead of hanging.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send((read_plain(&fifo, 100), read_plain(&fifo_link, 100)));
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("never waits"),
            (None, None)
        );
        // Devices aren't files.
        assert_eq!(read_plain(Path::new("/dev/zero"), 100), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_fifo_is_never_even_opened() {
        // A writer opening a FIFO waits until someone opens it to read:
        // were read_plain to open it, the writer would be let go.
        let dir = temp_dir("plain-unopened");
        let fifo = dir.join("cover.png");
        mkfifo(&fifo);
        let (opened_tx, opened) = mpsc::channel();
        let writer = {
            let fifo = fifo.clone();
            std::thread::spawn(move || {
                let w = std::fs::OpenOptions::new().write(true).open(&fifo);
                let _ = opened_tx.send(w.is_ok());
            })
        };
        // Give the writer time to start waiting in its open.
        std::thread::sleep(Duration::from_millis(200));
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        assert_eq!(read_plain(&fifo, 100), None);
        assert_eq!(read_plain(&link, 100), None);
        assert!(
            opened.recv_timeout(Duration::from_millis(300)).is_err(),
            "read_plain opened the FIFO"
        );
        // Let the writer go: open the read end ourselves, without waiting.
        let _reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        assert_eq!(opened.recv_timeout(Duration::from_secs(5)), Ok(true));
        writer.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
