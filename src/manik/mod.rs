//! The detailed log (`index.dat`): every event BeauCold records, in full,
//! encrypted, with any removed or changed entry detectable.
//!
//! Each line is one record. Its text is public bookkeeping (a number, the
//! fingerprint of the line before it) plus the entry itself encrypted with
//! AES-256 in counter mode, and an HMAC-SHA-256 tag over all of it
//! (encrypt-then-MAC). The key is 32 random bytes kept in BeauCold's own
//! keyring, never on disk, so a copy of the file (a server backup of the
//! home folder, say) is unreadable and can't be edited without it showing.
//!
//! - Each line carries the SHA-256 of the line before it, and its number.
//!   Removing, reordering or editing a line breaks the chain or its tag.
//! - Each run starts with a header line with a fresh random salt; that run's
//!   keys come from the key and the salt, so no keystream is ever reused.
//! - `index.state` holds the number and fingerprint of the last line, with a
//!   tag, so cutting lines off the end shows too.
//!
//! What it can't do: someone who can read your keyring while you're signed
//! in (root, or a program running as you) has the key and could rewrite the
//! whole log; and deleting every file loses it. BeauCold says so when the
//! log it created is missing.

mod crypto;
mod reader;
#[cfg(test)]
mod tests;
mod writer;

pub use crypto::new_key;
pub use reader::{read, render_text, Entry, Report};
pub use writer::Writer;

use hmac::Hmac;
use sha2::Sha256;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub const FILE: &str = "index.dat";
pub(super) const OLD: &str = "index.old.dat";
pub(super) const HEAD: &str = "index.state";
/// Earlier names, renamed on first use.
pub(super) const LEGACY: [(&str, &str); 3] = [
    ("manik.txt", FILE),
    ("manik.old.txt", OLD),
    ("manik.head", HEAD),
];

/// Give files written under the earlier names their current names. A
/// current file is never replaced.
pub fn rename_legacy(dir: &Path) {
    for (old, new) in LEGACY {
        let (from, to) = (dir.join(old), dir.join(new));
        if from.exists() && !to.exists() {
            let _ = fs::rename(&from, &to);
        }
    }
}
/// Past this size the log moves to `index.old.dat` (replacing the one
/// before) and a new file continues the same chain.
pub(super) const ROTATE_AT: u64 = 4 << 20;
/// Longest entry kept, so one huge message can't fill the home folder.
pub(super) const MAX_ENTRY: usize = 16 * 1024;

pub type Key = Zeroizing<[u8; 32]>;
pub(super) type HmacSha256 = Hmac<Sha256>;

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Whether there's a log here at all.
pub fn exists(dir: &Path) -> bool {
    rename_legacy(dir);
    [FILE, OLD, HEAD].iter().any(|name| dir.join(name).exists())
}

/// Move a log whose key is lost aside, so a new one can start. Returns the
/// name it was given.
pub fn set_aside(dir: &Path) -> io::Result<String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let name = format!("index.unreadable-{stamp}.dat");
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(&name))?;
    for part in [OLD, FILE] {
        if let Ok(mut file) = File::open(dir.join(part)) {
            file.seek(SeekFrom::Start(0))?;
            io::copy(&mut file, &mut target)?;
        }
    }
    target.sync_all()?;
    for part in [OLD, FILE, HEAD] {
        let _ = fs::remove_file(dir.join(part));
    }
    Ok(name)
}
