//! Encrypted streaming file, folder, and text snippet transfer over TCP.
//!
//! - [`protocol`]: encrypted frame types, offer/header/resume wire codecs, and
//!   manifest hashing helpers.
//! - [`fs`]: safe directory walking, path validation, `.sauron-part-*`
//!   staging with `flock`, `gocryptfs` mount verification, and atomic
//!   `RENAME_NOREPLACE` finalization.
//! - [`sender`]: pipelined blocking disk reader and TCP sender tasks.
//! - [`receiver`]: pipelined blocking disk writer, SHA-256 verification, and
//!   TCP receiver tasks.

mod fs;
mod protocol;
mod receiver;
mod sender;

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const MAX_TEXT_BYTES: usize = 64 * 1024;

pub(super) const CHUNK_SIZE: usize = 256 * 1024;
pub(super) const IO_QUEUE_DEPTH: usize = 8;
pub(super) const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);
pub(super) const MAX_FILES_PER_TRANSFER: u64 = 50_000;
pub(super) const MAX_PATH_BYTES: usize = 1024;
pub(super) const MAX_PATH_DEPTH: usize = 32;
/// Reserve at least 32 MiB free on the destination filesystem when accepting.
pub(super) const FREE_SPACE_HEADROOM: u64 = 32 * 1024 * 1024;
/// Prune leftover interrupted `.sauron-part-*` folders older than 24 hours.
pub(super) const STALE_PART_AGE: Duration = Duration::from_secs(24 * 3600);
/// Maximum time an incoming/outgoing offer waits for user Accept/Decline before expiring.
pub(super) const OFFER_DECISION_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Maximum idle gap between encrypted data frames during an active transfer.
pub(super) const FRAME_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest extra wait for a resumed transfer, whatever its size.
pub(super) const RESUME_WAIT_MOST: Duration = Duration::from_secs(30 * 60);
pub(super) const STAGING_LOCK_FILE: &str = ".lock";

/// `limit`, and more when `already` bytes were received before: both posts
/// read those again first, without a word, at 25 MB/s or more.
pub(super) fn resume_wait(limit: Duration, already: u64) -> Duration {
    limit + Duration::from_secs(already / 25_000_000).min(RESUME_WAIT_MOST)
}

/// Waits until Cancel is pressed, looking often enough to feel at once.
async fn cancelled(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
}

#[cfg(test)]
pub(crate) use fs::place;
pub use fs::{
    collect_entries, default_save_dir, free_space_bytes, is_on_gocryptfs_mount_in, received_before,
    validate_rel_path, vault_share_dir, verify_on_gocryptfs_mount, Collected,
};
#[cfg(test)]
pub(crate) use protocol::MAX_EMPTY_FOLDERS;
pub use protocol::{compute_resume_id, snippet_preview, Offer, StagedFile};
#[cfg(test)]
pub(crate) use receiver::path_fits_offer;
pub use receiver::{run_receiver, OfferDecision};
pub use sender::{run_sender, run_sender_text};
