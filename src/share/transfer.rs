//! Encrypted streaming file, folder, and text snippet transfer over TCP.
//!
//! - Disk reads (sender) and disk writes + SHA-256 verification (receiver) run
//!   on `tokio::task::spawn_blocking` workers pipelined through bounded channels
//!   so multi-GB transfers never stall Tokio async tasks or UI responsiveness.
//! - Interrupted transfers keep verified partial staging files under
//!   `.beaucold-part-<resume_id>` so retrying resumes from the exact verified
//!   byte offset without re-sending already-transferred data.
//! - Text snippets stream over the same SPAKE2 + AES-256-GCM channel with zero
//!   temporary files touched on disk.

use super::{
    crypto::{
        is_unsafe_display_char, sanitize_peer_text, EncryptedChannel, HandshakeError,
        MAX_FRAME_PLAIN,
    },
    ShareEvent, TransferDirection, TransferState,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ffi::CString,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::{IpAddr, SocketAddr},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
};

const FRAME_OFFER: u8 = 0x01;
const FRAME_ACCEPT: u8 = 0x02;
const FRAME_REJECT: u8 = 0x03;
const FRAME_FILE_HEADER: u8 = 0x04;
const FRAME_FILE_CHUNK: u8 = 0x05;
const FRAME_DONE: u8 = 0x06;
const FRAME_ACK: u8 = 0x07;
const FRAME_CANCEL: u8 = 0x08;
const FRAME_TEXT_BODY: u8 = 0x09;

const OFFER_FLAG_FILE: u8 = 0;
const OFFER_FLAG_DIR: u8 = 1;
const OFFER_FLAG_TEXT: u8 = 2;

const CHUNK_SIZE: usize = 256 * 1024;
/// Maximum UTF-8 bytes allowed in a quick text snippet transfer.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
const IO_QUEUE_DEPTH: usize = 8;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);
const MAX_FILES_PER_TRANSFER: u64 = 50_000;
const MAX_PATH_BYTES: usize = 1024;
const MAX_PATH_DEPTH: usize = 32;
/// Reserve at least 32 MiB free on the destination filesystem when accepting.
const FREE_SPACE_HEADROOM: u64 = 32 * 1024 * 1024;
/// Prune leftover interrupted `.beaucold-part-*` folders older than 24 hours.
const STALE_PART_AGE: Duration = Duration::from_secs(24 * 3600);
/// Maximum time an incoming/outgoing offer waits for user Accept/Decline before expiring.
const OFFER_DECISION_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Maximum idle gap between encrypted data frames during an active transfer.
const FRAME_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const STAGING_LOCK_FILE: &str = ".lock";

/// A single regular file ready to stream.
#[derive(Clone, Debug)]
pub struct StagedFile {
    pub abs_path: PathBuf,
    /// Relative path sent on the wire (forward-slash separated).
    pub rel_path: String,
    pub size: u64,
    pub executable: bool,
}

/// Summary of a transfer offer sent inside `FRAME_OFFER`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub sender_host: String,
    pub display_name: String,
    pub is_dir: bool,
    pub is_text: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    /// Deterministic 16-byte token identifying this file/folder batch for resume.
    pub resume_id: Option<[u8; 16]>,
}

/// Walk one or more user-selected files/folders into a flat, validated list of
/// regular files (never following symlinks).
pub fn collect_entries(paths: &[PathBuf]) -> Result<(String, bool, Vec<StagedFile>, u64), String> {
    if paths.is_empty() {
        return Err("Choose at least one file or folder first.".into());
    }
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    let mut used_roots = HashSet::new();

    for root in paths {
        let meta = fs::symlink_metadata(root)
            .map_err(|e| format!("Could not read {}: {e}", root.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("Symlinks can't be sent ({}).", root.display()));
        }
        let base_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("Invalid filename: {}", root.display()))?;
        let unique_root = dedup_name(base_name, &mut used_roots);

        if meta.is_file() {
            let size = meta.len();
            let executable = (meta.permissions().mode() & 0o111) != 0;
            validate_rel_path(&unique_root)?;
            total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| "Selection is too large.".to_string())?;
            files.push(StagedFile {
                abs_path: root.clone(),
                rel_path: unique_root,
                size,
                executable,
            });
        } else if meta.is_dir() {
            walk_dir(root, &unique_root, 0, &mut files, &mut total_bytes)?;
        } else {
            return Err(format!("Unsupported file type: {}", root.display()));
        }
        if files.len() as u64 > MAX_FILES_PER_TRANSFER {
            return Err(format!(
                "Too many files (limit is {MAX_FILES_PER_TRANSFER})."
            ));
        }
    }

    if files.is_empty() {
        return Err("The selected folder has no regular files to send.".into());
    }

    let (display_name, is_dir) = if paths.len() == 1 {
        let meta = fs::symlink_metadata(&paths[0]).ok();
        let name = paths[0]
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("transfer");
        if meta.is_some_and(|m| m.is_dir()) {
            (format!("{name}/"), true)
        } else {
            (name.to_owned(), false)
        }
    } else {
        (format!("{} items", paths.len()), true)
    };

    Ok((display_name, is_dir, files, total_bytes))
}

fn dedup_name(base: &str, seen: &mut HashSet<String>) -> String {
    if seen.insert(base.to_owned()) {
        return base.to_owned();
    }
    for n in 2..10_000 {
        let candidate = format!("{base} ({n})");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    base.to_owned()
}

fn walk_dir(
    dir: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<StagedFile>,
    total_bytes: &mut u64,
) -> Result<(), String> {
    if depth >= MAX_PATH_DEPTH {
        return Err("Folder nesting is too deep to send.".into());
    }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("Could not read folder {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // Skip symlinks rather than leaking targets outside the folder.
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let rel = format!("{prefix}/{name}");
        if meta.is_dir() {
            walk_dir(&path, &rel, depth + 1, out, total_bytes)?;
        } else if meta.is_file() {
            validate_rel_path(&rel)?;
            let size = meta.len();
            let executable = (meta.permissions().mode() & 0o111) != 0;
            *total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| "Selection is too large.".to_string())?;
            out.push(StagedFile {
                abs_path: path,
                rel_path: rel,
                size,
                executable,
            });
            if out.len() as u64 > MAX_FILES_PER_TRANSFER {
                return Err(format!(
                    "Too many files (limit is {MAX_FILES_PER_TRANSFER})."
                ));
            }
        }
    }
    Ok(())
}

/// Strictly validate a wire relative path so a sender can never escape the
/// destination folder (`..`, leading `/`, backslashes, NUL/control/bidi chars,
/// or reserved `.beaucold-part-*` names).
pub fn validate_rel_path(rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty()
        || rel.len() > MAX_PATH_BYTES
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.chars().any(is_unsafe_display_char)
    {
        return Err("Rejected unsafe path from peer.".into());
    }
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .ok_or_else(|| "Rejected non-UTF-8 path from peer.".to_string())?;
                if s.is_empty()
                    || s == "."
                    || s == ".."
                    || s == STAGING_LOCK_FILE
                    || s.starts_with(".beaucold-part-")
                    || s.len() > 255
                {
                    return Err("Rejected unsafe path component from peer.".into());
                }
                depth += 1;
                if depth > MAX_PATH_DEPTH {
                    return Err("Rejected overly nested path from peer.".into());
                }
                out.push(s);
            }
            _ => return Err("Rejected unsafe path from peer.".into()),
        }
    }
    if out.as_os_str().is_empty() {
        return Err("Rejected empty path from peer.".into());
    }
    Ok(out)
}

/// Available bytes on the filesystem containing `dir` (walking up until an
/// existing ancestor is found).
pub fn free_space_bytes(dir: &Path) -> Option<u64> {
    let mut cur = dir;
    while !cur.exists() {
        cur = cur.parent()?;
    }
    let cpath = std::ffi::CString::new(cur.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: valid NUL-terminated path and zeroed statvfs struct.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(cpath.as_ptr(), &mut st) == 0 {
            Some(st.f_bavail.saturating_mul(st.f_frsize))
        } else {
            None
        }
    }
}

/// Pick the best default folder for received transfers on 42/1337 posts:
/// `/goinfre/$USER/BeauCold-Share` if `/goinfre/$USER` exists (typically 30+ GB free),
/// otherwise `~/Downloads`.
pub fn default_save_dir(home: &Path) -> PathBuf {
    if let Ok(user) = std::env::var("USER") {
        if !user.is_empty() && !user.contains('/') && !user.contains("..") {
            let goinfre_user = PathBuf::from("/goinfre").join(&user);
            if goinfre_user.is_dir() {
                return goinfre_user.join("BeauCold-Share");
            }
        }
    }
    home.join("Downloads")
}

/// Default Vault-encrypted folder inside `$HOME` for saving received Share files
/// under `gocryptfs` when the user enables Vault encryption for Share.
pub fn vault_share_dir(home: &Path) -> PathBuf {
    home.join("BeauCold-Share")
}

/// Deterministic 16-byte identifier for a file/folder batch so an interrupted
/// transfer can locate and verify its `.beaucold-part-*` staging folder on retry.
pub fn compute_resume_id(
    sender_host: &str,
    display_name: &str,
    files: &[StagedFile],
    total_bytes: u64,
) -> [u8; 16] {
    let mut h = Sha256::new();
    h.update(b"beaucold-share-resume-v1");
    h.update((sender_host.len() as u32).to_be_bytes());
    h.update(sender_host.as_bytes());
    h.update((display_name.len() as u32).to_be_bytes());
    h.update(display_name.as_bytes());
    h.update((files.len() as u64).to_be_bytes());
    h.update(total_bytes.to_be_bytes());
    for f in files {
        h.update((f.rel_path.len() as u32).to_be_bytes());
        h.update(f.rel_path.as_bytes());
        h.update(f.size.to_be_bytes());
    }
    let digest = h.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

fn hex_resume_id(id: &[u8; 16]) -> String {
    let mut s = String::with_capacity(32);
    for b in id {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Build a concise single-line preview label for a text snippet offer.
pub fn snippet_preview(text: &str) -> String {
    let first = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let clean = sanitize_peer_text(first, 45);
    if clean.is_empty() {
        return "Text snippet".into();
    }
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= 44 {
        clean
    } else {
        let head: String = chars[..43].iter().collect();
        format!("{head}…")
    }
}

fn encode_offer(o: &Offer) -> Vec<u8> {
    let mut out = Vec::new();
    put_str(&mut out, &o.sender_host);
    put_str(&mut out, &o.display_name);
    let flag = if o.is_text {
        OFFER_FLAG_TEXT
    } else if o.is_dir {
        OFFER_FLAG_DIR
    } else {
        OFFER_FLAG_FILE
    };
    out.push(flag);
    out.extend_from_slice(&o.file_count.to_be_bytes());
    out.extend_from_slice(&o.total_bytes.to_be_bytes());
    if let Some(rid) = o.resume_id {
        out.extend_from_slice(&rid);
    }
    out
}

fn decode_offer(mut data: &[u8]) -> Result<Offer, String> {
    let sender_host = take_str(&mut data, 64)?;
    let display_name = take_str(&mut data, 256)?;
    if sender_host.is_empty()
        || display_name.is_empty()
        || sender_host.chars().any(is_unsafe_display_char)
        || display_name.chars().any(is_unsafe_display_char)
    {
        return Err("Rejected unsafe metadata in offer.".into());
    }
    if data.len() != 17 && data.len() != 33 {
        return Err("Malformed transfer offer.".into());
    }
    let (is_dir, is_text) = match data[0] {
        OFFER_FLAG_FILE => (false, false),
        OFFER_FLAG_DIR => (true, false),
        OFFER_FLAG_TEXT => (false, true),
        _ => return Err("Malformed transfer offer.".into()),
    };
    let file_count = u64::from_be_bytes(data[1..9].try_into().unwrap());
    let total_bytes = u64::from_be_bytes(data[9..17].try_into().unwrap());
    let resume_id = if data.len() == 33 {
        let mut id = [0u8; 16];
        id.copy_from_slice(&data[17..33]);
        Some(id)
    } else {
        None
    };
    if is_text {
        if total_bytes == 0 || total_bytes as usize > MAX_TEXT_BYTES {
            return Err("Invalid text snippet size in offer.".into());
        }
    } else if file_count == 0 || file_count > MAX_FILES_PER_TRANSFER {
        return Err("Invalid file count in offer.".into());
    }
    Ok(Offer {
        sender_host,
        display_name,
        is_dir,
        is_text,
        file_count,
        total_bytes,
        resume_id,
    })
}

fn encode_file_header(rel_path: &str, size: u64, executable: bool, resume_offset: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(rel_path.len() + 20);
    put_str(&mut out, rel_path);
    out.extend_from_slice(&size.to_be_bytes());
    out.push(u8::from(executable));
    if resume_offset > 0 {
        out.extend_from_slice(&resume_offset.to_be_bytes());
    }
    out
}

fn decode_file_header(mut data: &[u8]) -> Result<(String, u64, bool, u64), String> {
    let rel_path = take_str(&mut data, MAX_PATH_BYTES)?;
    if data.len() != 9 && data.len() != 17 {
        return Err("Malformed file header.".into());
    }
    let size = u64::from_be_bytes(data[0..8].try_into().unwrap());
    let executable = data[8] != 0;
    let resume_offset = if data.len() == 17 {
        u64::from_be_bytes(data[9..17].try_into().unwrap())
    } else {
        0
    };
    if resume_offset > size {
        return Err("Invalid resume offset in file header.".into());
    }
    Ok((rel_path, size, executable, resume_offset))
}

/// Encode partial staged files `(rel_path, existing_len, sha256_of_existing_bytes)`
/// into the `FRAME_ACCEPT` payload, capping below `MAX_FRAME_PLAIN`.
fn encode_resume_entries(entries: &[(String, u64, [u8; 32])]) -> Vec<u8> {
    if entries.is_empty() {
        return Vec::new();
    }
    let limit = MAX_FRAME_PLAIN.saturating_sub(256);
    let mut body = Vec::new();
    let mut count = 0u32;
    for (rel, len, sha) in entries {
        let needed = 2 + rel.len() + 8 + 32;
        if 4 + body.len() + needed > limit {
            break;
        }
        put_str(&mut body, rel);
        body.extend_from_slice(&len.to_be_bytes());
        body.extend_from_slice(sha);
        count += 1;
    }
    if count == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn decode_resume_entries(mut data: &[u8]) -> HashMap<String, (u64, [u8; 32])> {
    let mut map = HashMap::new();
    if data.len() < 4 {
        return map;
    }
    let count = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    data = &data[4..];
    for _ in 0..count.min(4096) {
        let Ok(rel) = take_str(&mut data, MAX_PATH_BYTES) else {
            break;
        };
        if data.len() < 8 + 32 {
            break;
        }
        let len = u64::from_be_bytes(data[0..8].try_into().unwrap());
        let mut sha = [0u8; 32];
        sha.copy_from_slice(&data[8..40]);
        data = &data[40..];
        if len > 0 {
            map.insert(rel, (len, sha));
        }
    }
    map
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn take_str(data: &mut &[u8], max_len: usize) -> Result<String, String> {
    if data.len() < 2 {
        return Err("Truncated string in frame.".into());
    }
    let len = u16::from_be_bytes([data[0], data[1]]) as usize;
    *data = &data[2..];
    if len > max_len || data.len() < len {
        return Err("Invalid string length in frame.".into());
    }
    let s = std::str::from_utf8(&data[..len])
        .map_err(|_| "Invalid UTF-8 in frame.".to_string())?
        .to_owned();
    *data = &data[len..];
    Ok(s)
}

fn manifest_update_header(hasher: &mut Sha256, rel_path: &str, size: u64) {
    hasher.update(b"F");
    hasher.update((rel_path.len() as u32).to_be_bytes());
    hasher.update(rel_path.as_bytes());
    hasher.update(size.to_be_bytes());
}

enum SenderItem {
    Header {
        rel_path: String,
        size: u64,
        executable: bool,
        resume_offset: u64,
    },
    Chunk(Vec<u8>),
    Done([u8; 32]),
    Cancelled,
    Error(String),
}

/// Sender task: connects to `addr`, runs SPAKE2 with `pin`, sends the encrypted
/// offer, waits for receiver Accept/Decline (with optional resume map), and
/// streams all staged files via a pipelined blocking disk reader.
#[allow(clippy::too_many_arguments)]
pub async fn run_sender(
    id: u64,
    local_host: String,
    peer_host: String,
    addr: SocketAddr,
    pin: String,
    paths: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
    tx_events: mpsc::UnboundedSender<ShareEvent>,
) {
    let (display_name, is_dir, files, total_bytes) =
        match tokio::task::spawn_blocking(move || collect_entries(&paths)).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
                return;
            }
            Err(e) => {
                let _ = tx_events.send(ShareEvent::TransferFailed {
                    id,
                    error: format!("Could not read files: {e}"),
                });
                return;
            }
        };

    let _ = tx_events.send(ShareEvent::TransferStarted {
        id,
        direction: TransferDirection::Send,
        peer_host: peer_host.clone(),
        name: display_name.clone(),
        is_dir,
        is_text: false,
        file_count: files.len() as u64,
        total_bytes,
    });

    let Some(mut ch) = connect_and_handshake(id, &peer_host, addr, &pin, &tx_events).await else {
        return;
    };

    let resume_id = compute_resume_id(&local_host, &display_name, &files, total_bytes);
    let offer = Offer {
        sender_host: local_host,
        display_name,
        is_dir,
        is_text: false,
        file_count: files.len() as u64,
        total_bytes,
        resume_id: Some(resume_id),
    };
    if let Err(e) = ch.send_frame(FRAME_OFFER, &encode_offer(&offer)).await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    let _ = tx_events.send(ShareEvent::TransferState {
        id,
        state: TransferState::WaitingAccept,
    });

    let accept_payload = match wait_for_accept(id, &peer_host, &mut ch, &cancel, &tx_events).await {
        Some(p) => p,
        None => return,
    };
    let resume_map = decode_resume_entries(&accept_payload);

    // Offload all disk reads + SHA-256 hashing onto a blocking worker piped
    // through a bounded channel so Tokio async workers stay completely unblocked.
    let (io_tx, mut io_rx) = mpsc::channel::<SenderItem>(IO_QUEUE_DEPTH);
    let cancel_io = Arc::clone(&cancel);
    let reader_task = tokio::task::spawn_blocking(move || {
        sender_read_loop(files, resume_map, cancel_io, io_tx);
    });

    let started = Instant::now();
    let mut last_tick = Instant::now();
    let mut done_bytes = 0u64;
    let mut wire_bytes = 0u64;

    let _ = tx_events.send(ShareEvent::TransferProgress {
        id,
        done_bytes: 0,
        bytes_per_sec: 0,
    });

    let mut final_digest: Option<[u8; 32]> = None;
    while let Some(item) = io_rx.recv().await {
        match item {
            SenderItem::Header {
                rel_path,
                size,
                executable,
                resume_offset,
            } => {
                let hdr = encode_file_header(&rel_path, size, executable, resume_offset);
                if let Err(e) = ch.send_frame(FRAME_FILE_HEADER, &hdr).await {
                    cancel.store(true, Ordering::Relaxed);
                    let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
                    return;
                }
                if resume_offset > 0 {
                    done_bytes = done_bytes.saturating_add(resume_offset);
                    let _ = tx_events.send(ShareEvent::TransferProgress {
                        id,
                        done_bytes,
                        bytes_per_sec: 0,
                    });
                }
            }
            SenderItem::Chunk(bytes) => {
                let n = bytes.len() as u64;
                if let Err(e) = ch.send_frame(FRAME_FILE_CHUNK, &bytes).await {
                    cancel.store(true, Ordering::Relaxed);
                    let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
                    return;
                }
                done_bytes = done_bytes.saturating_add(n);
                wire_bytes = wire_bytes.saturating_add(n);
                if last_tick.elapsed() >= PROGRESS_INTERVAL {
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let _ = tx_events.send(ShareEvent::TransferProgress {
                        id,
                        done_bytes,
                        bytes_per_sec: (wire_bytes as f64 / elapsed) as u64,
                    });
                    last_tick = Instant::now();
                }
            }
            SenderItem::Done(digest) => {
                final_digest = Some(digest);
                break;
            }
            SenderItem::Cancelled => {
                let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
                let _ = ch.flush().await;
                let _ = tx_events.send(ShareEvent::TransferCancelled { id });
                return;
            }
            SenderItem::Error(error) => {
                let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
                let _ = ch.flush().await;
                let _ = tx_events.send(ShareEvent::TransferFailed { id, error });
                return;
            }
        }
    }

    let _ = reader_task.await;
    let Some(digest) = final_digest else {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
        } else {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: "File reader stopped unexpectedly.".into(),
            });
        }
        return;
    };

    if let Err(e) = ch.send_frame(FRAME_DONE, &digest).await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    wait_for_final_ack(id, &mut ch, &tx_events).await;
}

/// Blocking disk reader for `run_sender`. Verifies resume prefixes in a single
/// read pass and streams remaining chunks through `tx`.
fn sender_read_loop(
    files: Vec<StagedFile>,
    resume_map: HashMap<String, (u64, [u8; 32])>,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<SenderItem>,
) {
    let mut manifest = Sha256::new();
    let mut buf = vec![0u8; CHUNK_SIZE];

    for file in &files {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.blocking_send(SenderItem::Cancelled);
            return;
        }
        manifest_update_header(&mut manifest, &file.rel_path, file.size);

        let mut f = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&file.abs_path)
        {
            Ok(f) => f,
            Err(e) => {
                let _ = tx.blocking_send(SenderItem::Error(format!(
                    "Could not read {}: {e}",
                    file.rel_path
                )));
                return;
            }
        };

        // Check if the receiver already has a verified prefix of this file.
        let mut resume_offset = 0u64;
        if let Some(&(have_len, have_sha)) = resume_map.get(&file.rel_path) {
            if have_len > 0 && have_len <= file.size {
                let mut prefix_hash = Sha256::new();
                let mut tentative_manifest = manifest.clone();
                let mut left = have_len;
                let mut ok = true;
                while left > 0 {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = tx.blocking_send(SenderItem::Cancelled);
                        return;
                    }
                    let want = (left as usize).min(CHUNK_SIZE);
                    match f.read(&mut buf[..want]) {
                        Ok(0) | Err(_) => {
                            ok = false;
                            break;
                        }
                        Ok(n) => {
                            prefix_hash.update(&buf[..n]);
                            tentative_manifest.update(&buf[..n]);
                            left -= n as u64;
                        }
                    }
                }
                if ok && prefix_hash.finalize().as_slice() == have_sha.as_slice() {
                    manifest = tentative_manifest;
                    resume_offset = have_len;
                } else if let Err(e) = f.seek(SeekFrom::Start(0)) {
                    let _ = tx.blocking_send(SenderItem::Error(format!(
                        "Could not seek {}: {e}",
                        file.rel_path
                    )));
                    return;
                }
            }
        }

        if tx
            .blocking_send(SenderItem::Header {
                rel_path: file.rel_path.clone(),
                size: file.size,
                executable: file.executable,
                resume_offset,
            })
            .is_err()
        {
            return;
        }

        let mut remaining = file.size.saturating_sub(resume_offset);
        while remaining > 0 {
            if cancel.load(Ordering::Relaxed) {
                let _ = tx.blocking_send(SenderItem::Cancelled);
                return;
            }
            let want = (remaining as usize).min(CHUNK_SIZE);
            let n = match f.read(&mut buf[..want]) {
                Ok(0) => {
                    let _ = tx.blocking_send(SenderItem::Error(format!(
                        "{} changed size while sending.",
                        file.rel_path
                    )));
                    return;
                }
                Ok(n) => n,
                Err(e) => {
                    let _ = tx.blocking_send(SenderItem::Error(format!(
                        "Read error on {}: {e}",
                        file.rel_path
                    )));
                    return;
                }
            };
            manifest.update(&buf[..n]);
            if tx
                .blocking_send(SenderItem::Chunk(buf[..n].to_vec()))
                .is_err()
            {
                return;
            }
            remaining -= n as u64;
        }
    }

    let digest: [u8; 32] = manifest.finalize().into();
    let _ = tx.blocking_send(SenderItem::Done(digest));
}

/// Sender task for quick encrypted UTF-8 text snippets (commands, URLs, notes).
#[allow(clippy::too_many_arguments)]
pub async fn run_sender_text(
    id: u64,
    local_host: String,
    peer_host: String,
    addr: SocketAddr,
    pin: String,
    text: String,
    cancel: Arc<AtomicBool>,
    tx_events: mpsc::UnboundedSender<ShareEvent>,
) {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        let _ = tx_events.send(ShareEvent::TransferFailed {
            id,
            error: "Enter some text to send first.".into(),
        });
        return;
    }
    if bytes.len() > MAX_TEXT_BYTES {
        let _ = tx_events.send(ShareEvent::TransferFailed {
            id,
            error: format!(
                "Text snippet is too long (limit is {}).",
                super::format_bytes(MAX_TEXT_BYTES as u64)
            ),
        });
        return;
    }

    let preview = snippet_preview(&text);
    let _ = tx_events.send(ShareEvent::TransferStarted {
        id,
        direction: TransferDirection::Send,
        peer_host: peer_host.clone(),
        name: preview.clone(),
        is_dir: false,
        is_text: true,
        file_count: 1,
        total_bytes: bytes.len() as u64,
    });

    let Some(mut ch) = connect_and_handshake(id, &peer_host, addr, &pin, &tx_events).await else {
        return;
    };

    let offer = Offer {
        sender_host: local_host,
        display_name: preview,
        is_dir: false,
        is_text: true,
        file_count: 1,
        total_bytes: bytes.len() as u64,
        resume_id: None,
    };
    if let Err(e) = ch.send_frame(FRAME_OFFER, &encode_offer(&offer)).await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    let _ = tx_events.send(ShareEvent::TransferState {
        id,
        state: TransferState::WaitingAccept,
    });

    if wait_for_accept(id, &peer_host, &mut ch, &cancel, &tx_events)
        .await
        .is_none()
    {
        return;
    }

    let digest = Sha256::digest(bytes);
    if let Err(e) = ch.send_frame(FRAME_TEXT_BODY, bytes).await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.send_frame(FRAME_DONE, &digest).await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    wait_for_final_ack(id, &mut ch, &tx_events).await;
}

async fn connect_and_handshake(
    id: u64,
    peer_host: &str,
    addr: SocketAddr,
    pin: &str,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) -> Option<EncryptedChannel<TcpStream>> {
    let stream = match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr)).await
    {
        Ok(Ok(s)) => s,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: format!(
                    "Could not reach {peer_host} — make sure BeauCold is open and Receive is on."
                ),
            });
            return None;
        }
        Ok(Err(e)) => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: format!("Could not connect to {peer_host}: {e}"),
            });
            return None;
        }
        Err(_) => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: format!(
                    "Timed out reaching {peer_host} — the network or firewall may be blocking transfers."
                ),
            });
            return None;
        }
    };
    let _ = stream.set_nodelay(true);

    match tokio::time::timeout(
        Duration::from_secs(10),
        EncryptedChannel::handshake_sender(stream, pin),
    )
    .await
    {
        Ok(Ok(c)) => Some(c),
        Ok(Err(e)) => {
            let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
            None
        }
        Err(_) => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: "Handshake timed out.".into(),
            });
            None
        }
    }
}

async fn wait_for_accept(
    id: u64,
    peer_host: &str,
    ch: &mut EncryptedChannel<TcpStream>,
    cancel: &Arc<AtomicBool>,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) -> Option<Vec<u8>> {
    let cancel_poll = async {
        while !cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    };
    tokio::select! {
        _ = cancel_poll => {
            let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
            None
        }
        _ = tokio::time::sleep(OFFER_DECISION_TIMEOUT) => {
            let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: format!("Timed out waiting for {peer_host} to accept."),
            });
            None
        }
        reply = ch.recv_frame() => {
            match reply {
                Ok((FRAME_ACCEPT, payload)) => Some(payload),
                Ok((FRAME_REJECT, reason)) => {
                    let msg = sanitize_peer_text(&String::from_utf8_lossy(&reason), 180);
                    let _ = tx_events.send(ShareEvent::TransferFailed {
                        id,
                        error: if msg.is_empty() || msg == "Declined." {
                            format!("{peer_host} declined the transfer.")
                        } else {
                            msg
                        },
                    });
                    None
                }
                Ok((FRAME_CANCEL, _)) => {
                    let _ = tx_events.send(ShareEvent::TransferCancelled { id });
                    None
                }
                Ok(_) => {
                    let _ = tx_events.send(ShareEvent::TransferFailed {
                        id,
                        error: format!("Unexpected reply from {peer_host}."),
                    });
                    None
                }
                Err(e) => {
                    let _ = tx_events.send(ShareEvent::TransferFailed {
                        id,
                        error: e.into_message(
                            peer_host,
                            "before accepting (Receive may have been turned off)",
                        ),
                    });
                    None
                }
            }
        }
    }
}

async fn wait_for_final_ack(
    id: u64,
    ch: &mut EncryptedChannel<TcpStream>,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) {
    match tokio::time::timeout(Duration::from_secs(30), ch.recv_frame()).await {
        Ok(Ok((FRAME_ACK, _))) => {
            let _ = tx_events.send(ShareEvent::TransferDone {
                id,
                saved_to: None,
                received_text: None,
            });
        }
        Ok(Ok((FRAME_REJECT, reason))) => {
            let clean = sanitize_peer_text(&String::from_utf8_lossy(&reason), 180);
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: if clean.is_empty() {
                    "Peer rejected the transfer.".into()
                } else {
                    clean
                },
            });
        }
        Ok(Ok((FRAME_CANCEL, _))) => {
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
        }
        Ok(Ok(_)) | Ok(Err(_)) | Err(_) => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: "Did not receive final confirmation from peer.".into(),
            });
        }
    }
}

/// Decision sent back by the UI for a pending incoming offer.
pub enum OfferDecision {
    Accept {
        save_dir: PathBuf,
        require_gocryptfs: bool,
    },
    Decline,
}

/// Receiver task for a single incoming TCP connection.
#[allow(clippy::too_many_arguments)]
pub async fn run_receiver(
    id: u64,
    peer_ip: IpAddr,
    paired: bool,
    stream: TcpStream,
    pin: String,
    cancel: Arc<AtomicBool>,
    on_bad_code: impl FnOnce(),
    on_verified: impl FnOnce(),
    register_pending: impl FnOnce(u64, oneshot::Sender<OfferDecision>),
    tx_events: mpsc::UnboundedSender<ShareEvent>,
) {
    let _ = stream.set_nodelay(true);
    let mut ch = match tokio::time::timeout(
        Duration::from_secs(10),
        EncryptedChannel::handshake_receiver(stream, &pin),
    )
    .await
    {
        Ok(Ok(c)) => {
            on_verified();
            c
        }
        Ok(Err(HandshakeError::BadCode)) => {
            on_bad_code();
            return;
        }
        Ok(Err(_)) | Err(_) => return,
    };

    let offer = match tokio::time::timeout(Duration::from_secs(10), ch.recv_frame()).await {
        Ok(Ok((FRAME_OFFER, data))) => match decode_offer(&data) {
            Ok(o) => o,
            Err(e) => {
                let _ = ch.send_frame(FRAME_REJECT, e.as_bytes()).await;
                let _ = ch.flush().await;
                return;
            }
        },
        _ => return,
    };

    let (dec_tx, mut dec_rx) = oneshot::channel();
    register_pending(id, dec_tx);

    let _ = tx_events.send(ShareEvent::IncomingOffer {
        id,
        peer_host: offer.sender_host.clone(),
        peer_ip,
        name: offer.display_name.clone(),
        is_dir: offer.is_dir,
        is_text: offer.is_text,
        file_count: offer.file_count,
        total_bytes: offer.total_bytes,
        paired,
    });

    // Wait for user decision while listening for sender cancel/disconnect or timeout.
    let (save_dir, require_gocryptfs) = tokio::select! {
        dec = &mut dec_rx => {
            match dec {
                Ok(OfferDecision::Accept { save_dir, require_gocryptfs }) => (save_dir, require_gocryptfs),
                Ok(OfferDecision::Decline) | Err(_) => {
                    let _ = ch.send_frame(FRAME_REJECT, b"Declined.").await;
                    let _ = ch.flush().await;
                    let _ = tx_events.send(ShareEvent::TransferCancelled { id });
                    return;
                }
            }
        }
        _ = tokio::time::sleep(OFFER_DECISION_TIMEOUT) => {
            let _ = ch.send_frame(FRAME_REJECT, b"Offer expired.").await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
            return;
        }
        frame = ch.recv_frame() => {
            match frame {
                Ok((FRAME_CANCEL, _)) | Err(_) => {
                    let _ = tx_events.send(ShareEvent::TransferCancelled { id });
                    return;
                }
                Ok(_) => {
                    let _ = ch.send_frame(FRAME_REJECT, b"Protocol error.").await;
                    let _ = tx_events.send(ShareEvent::TransferFailed {
                        id,
                        error: "Peer sent data before acceptance.".into(),
                    });
                    return;
                }
            }
        }
    };

    if offer.is_text {
        receive_text_snippet(id, &mut ch, &offer, &cancel, &tx_events).await;
        return;
    }

    let preferred_part = match offer.resume_id {
        Some(rid) => format!(".beaucold-part-{}", hex_resume_id(&rid)),
        None => format!(".beaucold-part-{id}"),
    };
    let fallback_part = format!(".beaucold-part-{id}");

    // Prepare destination folder, enforce gocryptfs mount if required, lock staging
    // exclusively, and scan any verified partial files off the async runtime.
    let save_dir_prep = save_dir.clone();
    let offer_total = offer.total_bytes;
    let prep = tokio::task::spawn_blocking(move || {
        if require_gocryptfs {
            verify_on_gocryptfs_mount(&save_dir_prep)?;
        }
        ensure_private_dir(&save_dir_prep)?;
        prune_stale_staging(&save_dir_prep);

        let (staging_dir, lock_guard, allow_resume) =
            acquire_staging_dir(&save_dir_prep, &preferred_part, &fallback_part)?;

        let (resume_entries, already_staged) = if allow_resume {
            scan_staging_for_resume(&staging_dir)
        } else {
            (Vec::new(), 0)
        };
        let needed = offer_total
            .saturating_sub(already_staged)
            .saturating_add(FREE_SPACE_HEADROOM);
        if let Some(avail) = free_space_bytes(&save_dir_prep) {
            if avail < needed {
                return Err(format!(
                    "Not enough free space in {} ({} available).",
                    save_dir_prep.display(),
                    super::format_bytes(avail)
                ));
            }
        }
        Ok::<(PathBuf, fs::File, Vec<(String, u64, [u8; 32])>), String>((
            staging_dir,
            lock_guard,
            resume_entries,
        ))
    })
    .await;

    let (staging, staging_lock, resume_entries) = match prep {
        Ok(Ok(v)) => v,
        Ok(Err(msg)) => {
            let _ = ch.send_frame(FRAME_REJECT, msg.as_bytes()).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferFailed { id, error: msg });
            return;
        }
        Err(e) => {
            let msg = format!("Could not prepare destination: {e}");
            let _ = ch.send_frame(FRAME_REJECT, msg.as_bytes()).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferFailed { id, error: msg });
            return;
        }
    };

    let accept_payload = encode_resume_entries(&resume_entries);
    if let Err(e) = ch.send_frame(FRAME_ACCEPT, &accept_payload).await {
        drop(staging_lock);
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.flush().await {
        drop(staging_lock);
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    let result = receive_payload(id, &mut ch, &offer, &staging, &cancel, &tx_events).await;
    match result {
        Ok(top_entries) => {
            let st = staging.clone();
            let sd = save_dir.clone();
            let moved = tokio::task::spawn_blocking(move || {
                if require_gocryptfs {
                    verify_on_gocryptfs_mount(&sd)?;
                }
                let dest = move_staging_to_final(&st, &sd, &top_entries)?;
                drop(staging_lock);
                let _ = fs::remove_dir_all(&st);
                Ok::<PathBuf, String>(dest)
            })
            .await;
            match moved {
                Ok(Ok(dest)) => {
                    let _ = ch.send_frame(FRAME_ACK, &[]).await;
                    let _ = ch.flush().await;
                    let _ = tx_events.send(ShareEvent::TransferDone {
                        id,
                        saved_to: Some(dest),
                        received_text: None,
                    });
                }
                Ok(Err(e)) => {
                    let _ = ch.send_frame(FRAME_REJECT, e.as_bytes()).await;
                    let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
                }
                Err(e) => {
                    let msg = format!("Could not finalize transfer: {e}");
                    let _ = ch.send_frame(FRAME_REJECT, msg.as_bytes()).await;
                    let _ = tx_events.send(ShareEvent::TransferFailed { id, error: msg });
                }
            }
        }
        Err(ReceiveAbort::Cancelled) => {
            drop(staging_lock);
            let st = staging.clone();
            let _ = tokio::task::spawn_blocking(move || fs::remove_dir_all(&st)).await;
            let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
        }
        Err(ReceiveAbort::Interrupted(e)) => {
            drop(staging_lock);
            // Keep `.beaucold-part-<resume_id>` intact so retrying resumes from
            // the verified partial files already written to disk!
            if offer.resume_id.is_none() {
                let st = staging.clone();
                let _ = tokio::task::spawn_blocking(move || fs::remove_dir_all(&st)).await;
            }
            let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        }
        Err(ReceiveAbort::Fatal(e)) => {
            drop(staging_lock);
            let st = staging.clone();
            let _ = tokio::task::spawn_blocking(move || fs::remove_dir_all(&st)).await;
            let _ = ch.send_frame(FRAME_REJECT, e.as_bytes()).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        }
    }
}

async fn receive_text_snippet(
    id: u64,
    ch: &mut EncryptedChannel<TcpStream>,
    offer: &Offer,
    cancel: &Arc<AtomicBool>,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) {
    if let Err(e) = ch.send_frame(FRAME_ACCEPT, &[]).await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    let cancel_poll = async {
        while !cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    };
    let text_bytes = tokio::select! {
        _ = cancel_poll => {
            let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
            return;
        }
        _ = tokio::time::sleep(FRAME_IDLE_TIMEOUT) => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: format!("Timed out waiting for text from {}.", offer.sender_host),
            });
            return;
        }
        res = ch.recv_frame() => match res {
            Ok((FRAME_TEXT_BODY, data)) => data,
            Ok((FRAME_CANCEL, _)) => {
                let _ = tx_events.send(ShareEvent::TransferCancelled { id });
                return;
            }
            Ok(_) => {
                let _ = tx_events.send(ShareEvent::TransferFailed {
                    id,
                    error: "Unexpected frame while receiving text.".into(),
                });
                return;
            }
            Err(e) => {
                let _ = tx_events.send(ShareEvent::TransferFailed {
                    id,
                    error: e.into_message(&offer.sender_host, "while sending text"),
                });
                return;
            }
        }
    };

    if text_bytes.len() > MAX_TEXT_BYTES || text_bytes.len() as u64 != offer.total_bytes {
        let msg = "Text snippet size did not match offer.";
        let _ = ch.send_frame(FRAME_REJECT, msg.as_bytes()).await;
        let _ = tx_events.send(ShareEvent::TransferFailed {
            id,
            error: msg.into(),
        });
        return;
    }

    let text = match String::from_utf8(text_bytes) {
        Ok(s) => s,
        Err(_) => {
            let msg = "Received text snippet was not valid UTF-8.";
            let _ = ch.send_frame(FRAME_REJECT, msg.as_bytes()).await;
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: msg.into(),
            });
            return;
        }
    };

    match tokio::time::timeout(Duration::from_secs(10), ch.recv_frame()).await {
        Ok(Ok((FRAME_DONE, digest))) => {
            let expected = Sha256::digest(text.as_bytes());
            if digest.as_slice() != expected.as_slice() {
                let msg = "Text checksum mismatch.";
                let _ = ch.send_frame(FRAME_REJECT, msg.as_bytes()).await;
                let _ = tx_events.send(ShareEvent::TransferFailed {
                    id,
                    error: msg.into(),
                });
                return;
            }
            let _ = ch.send_frame(FRAME_ACK, &[]).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferDone {
                id,
                saved_to: None,
                received_text: Some(text),
            });
        }
        Ok(Ok((FRAME_CANCEL, _))) => {
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
        }
        _ => {
            let _ = tx_events.send(ShareEvent::TransferFailed {
                id,
                error: format!("{} disconnected before finishing text.", offer.sender_host),
            });
        }
    }
}

enum ReceiveAbort {
    Cancelled,
    /// Network interruption: safe to keep staging files for resume.
    Interrupted(String),
    /// Protocol/integrity/disk error: remove staging files.
    Fatal(String),
}

enum WriterCmd {
    OpenFile {
        rel_str: String,
        rel_path: PathBuf,
        size: u64,
        executable: bool,
        resume_offset: u64,
    },
    Chunk(Vec<u8>),
    VerifyAndFinish([u8; 32]),
}

async fn receive_payload(
    id: u64,
    ch: &mut EncryptedChannel<TcpStream>,
    offer: &Offer,
    staging: &Path,
    cancel: &Arc<AtomicBool>,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) -> Result<Vec<String>, ReceiveAbort> {
    let (w_tx, w_rx) = mpsc::channel::<WriterCmd>(IO_QUEUE_DEPTH);
    let staging_owned = staging.to_path_buf();
    let writer_handle =
        tokio::task::spawn_blocking(move || receiver_write_loop(staging_owned, w_rx));

    let started = Instant::now();
    let mut last_tick = Instant::now();
    let mut recv_bytes = 0u64;
    let mut wire_bytes = 0u64;
    let mut files_seen = 0u64;
    let mut current_rem: Option<u64> = None;
    let mut top_entries = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();

    let _ = tx_events.send(ShareEvent::TransferProgress {
        id,
        done_bytes: 0,
        bytes_per_sec: 0,
    });

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(w_tx);
            let _ = writer_handle.await;
            return Err(ReceiveAbort::Cancelled);
        }
        let cancel_poll = async {
            while !cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
        };
        let (kind, data) = tokio::select! {
            _ = cancel_poll => {
                drop(w_tx);
                let _ = writer_handle.await;
                return Err(ReceiveAbort::Cancelled);
            }
            _ = tokio::time::sleep(FRAME_IDLE_TIMEOUT) => {
                drop(w_tx);
                let _ = writer_handle.await;
                return Err(ReceiveAbort::Interrupted(format!(
                    "{} stalled for over 60 seconds during transfer.",
                    offer.sender_host
                )));
            }
            res = ch.recv_frame() => match res {
                Ok(f) => f,
                Err(e) => {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    let is_disconnect = matches!(e, super::crypto::RecvError::Disconnected);
                    let msg = e.into_message(&offer.sender_host, "during transfer");
                    return Err(if is_disconnect {
                        ReceiveAbort::Interrupted(msg)
                    } else {
                        ReceiveAbort::Fatal(msg)
                    });
                }
            },
        };
        match kind {
            FRAME_CANCEL => {
                drop(w_tx);
                let _ = writer_handle.await;
                return Err(ReceiveAbort::Cancelled);
            }
            FRAME_FILE_HEADER => {
                if let Some(rem) = current_rem.take() {
                    if rem != 0 {
                        drop(w_tx);
                        let _ = writer_handle.await;
                        return Err(ReceiveAbort::Fatal("Previous file was truncated.".into()));
                    }
                }
                files_seen += 1;
                if files_seen > offer.file_count {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(
                        "Sender sent more files than offered.".into(),
                    ));
                }
                let (rel_str, size, executable, resume_offset) =
                    decode_file_header(&data).map_err(ReceiveAbort::Fatal)?;
                let rel_path = validate_rel_path(&rel_str).map_err(ReceiveAbort::Fatal)?;
                let canonical_rel = rel_path.to_string_lossy().into_owned();
                if seen_dirs.contains(&canonical_rel) || !seen_files.insert(canonical_rel.clone()) {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(
                        "Duplicate or conflicting file path in transfer.".into(),
                    ));
                }
                let mut prefix = String::new();
                let comps: Vec<_> = rel_path.components().collect();
                for comp in comps.iter().take(comps.len().saturating_sub(1)) {
                    if !prefix.is_empty() {
                        prefix.push('/');
                    }
                    prefix.push_str(&comp.as_os_str().to_string_lossy());
                    if seen_files.contains(&prefix) {
                        drop(w_tx);
                        let _ = writer_handle.await;
                        return Err(ReceiveAbort::Fatal(
                            "Conflicting file and folder path in transfer.".into(),
                        ));
                    }
                    seen_dirs.insert(prefix.clone());
                }
                if recv_bytes.saturating_add(size) > offer.total_bytes {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(
                        "Sender exceeded offered total size.".into(),
                    ));
                }
                if let Some(first) = rel_path.components().next() {
                    let top = first.as_os_str().to_string_lossy().into_owned();
                    if !top_entries.contains(&top) {
                        top_entries.push(top);
                    }
                }
                let remaining_after_resume = size.saturating_sub(resume_offset);
                recv_bytes = recv_bytes.saturating_add(resume_offset);
                if resume_offset > 0 {
                    let _ = tx_events.send(ShareEvent::TransferProgress {
                        id,
                        done_bytes: recv_bytes,
                        bytes_per_sec: 0,
                    });
                }
                if w_tx
                    .send(WriterCmd::OpenFile {
                        rel_str,
                        rel_path,
                        size,
                        executable,
                        resume_offset,
                    })
                    .await
                    .is_err()
                {
                    let err = match writer_handle.await {
                        Ok(Err(e)) => e,
                        _ => "Disk writer stopped unexpectedly.".into(),
                    };
                    return Err(ReceiveAbort::Fatal(err));
                }
                if remaining_after_resume > 0 {
                    current_rem = Some(remaining_after_resume);
                }
            }
            FRAME_FILE_CHUNK => {
                let Some(ref mut rem) = current_rem else {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(
                        "Received data chunk without file header.".into(),
                    ));
                };
                let n = data.len() as u64;
                if n > *rem {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(
                        "File chunk exceeded declared size.".into(),
                    ));
                }
                if w_tx.send(WriterCmd::Chunk(data)).await.is_err() {
                    let err = match writer_handle.await {
                        Ok(Err(e)) => e,
                        _ => "Disk writer stopped unexpectedly.".into(),
                    };
                    return Err(ReceiveAbort::Fatal(err));
                }
                *rem -= n;
                recv_bytes = recv_bytes.saturating_add(n);
                wire_bytes = wire_bytes.saturating_add(n);
                if *rem == 0 {
                    current_rem = None;
                }
                if last_tick.elapsed() >= PROGRESS_INTERVAL {
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let _ = tx_events.send(ShareEvent::TransferProgress {
                        id,
                        done_bytes: recv_bytes,
                        bytes_per_sec: (wire_bytes as f64 / elapsed) as u64,
                    });
                    last_tick = Instant::now();
                }
            }
            FRAME_DONE => {
                if current_rem.is_some() {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal("Transfer ended mid-file.".into()));
                }
                if data.len() != 32 {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal("Invalid completion digest.".into()));
                }
                let mut expected = [0u8; 32];
                expected.copy_from_slice(&data);
                let _ = w_tx.send(WriterCmd::VerifyAndFinish(expected)).await;
                drop(w_tx);
                match writer_handle.await {
                    Ok(Ok(())) => return Ok(top_entries),
                    Ok(Err(e)) => return Err(ReceiveAbort::Fatal(e)),
                    Err(e) => return Err(ReceiveAbort::Fatal(format!("Writer failed: {e}"))),
                }
            }
            _ => {
                drop(w_tx);
                let _ = writer_handle.await;
                return Err(ReceiveAbort::Fatal("Unexpected protocol frame.".into()));
            }
        }
    }
}

/// Blocking disk writer + SHA-256 manifest verifier for `receive_payload`.
fn receiver_write_loop(staging: PathBuf, mut rx: mpsc::Receiver<WriterCmd>) -> Result<(), String> {
    let mut manifest = Sha256::new();
    let mut current: Option<(fs::File, u64)> = None;
    let mut read_buf = vec![0u8; CHUNK_SIZE];

    while let Some(cmd) = rx.blocking_recv() {
        match cmd {
            WriterCmd::OpenFile {
                rel_str,
                rel_path,
                size,
                executable,
                resume_offset,
            } => {
                if let Some((mut prev, rem)) = current.take() {
                    let _ = prev.flush();
                    if rem != 0 {
                        return Err("Previous file was truncated.".into());
                    }
                }
                manifest_update_header(&mut manifest, &rel_str, size);
                ensure_safe_subdirs(&staging, &rel_path)?;
                let target = staging.join(&rel_path);
                let remaining = size.saturating_sub(resume_offset);
                let file = if resume_offset > 0 {
                    let mut f = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .custom_flags(libc::O_NOFOLLOW)
                        .open(&target)
                        .map_err(|e| format!("Could not reopen staged file for resume: {e}"))?;
                    let meta = f
                        .metadata()
                        .map_err(|e| format!("Could not stat staged file: {e}"))?;
                    if !meta.is_file() || meta.len() < resume_offset {
                        return Err("Staged resume file did not match expected offset.".into());
                    }
                    if meta.len() > resume_offset {
                        f.set_len(resume_offset)
                            .map_err(|e| format!("Could not truncate staged file: {e}"))?;
                    }
                    f.seek(SeekFrom::Start(0))
                        .map_err(|e| format!("Could not seek staged file: {e}"))?;
                    let mut left = resume_offset;
                    while left > 0 {
                        let want = (left as usize).min(CHUNK_SIZE);
                        let n = f
                            .read(&mut read_buf[..want])
                            .map_err(|e| format!("Could not hash resumed bytes: {e}"))?;
                        if n == 0 {
                            return Err("Staged resume file ended early.".into());
                        }
                        manifest.update(&read_buf[..n]);
                        left -= n as u64;
                    }
                    f.seek(SeekFrom::Start(resume_offset))
                        .map_err(|e| format!("Could not position staged file for resume: {e}"))?;
                    let _ = f.set_permissions(fs::Permissions::from_mode(if executable {
                        0o700
                    } else {
                        0o600
                    }));
                    f
                } else {
                    OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .custom_flags(libc::O_NOFOLLOW)
                        .mode(if executable { 0o700 } else { 0o600 })
                        .open(&target)
                        .map_err(|e| format!("Could not create file: {e}"))?
                };
                if remaining > 0 {
                    current = Some((file, remaining));
                }
            }
            WriterCmd::Chunk(bytes) => {
                let Some((ref mut file, ref mut rem)) = current else {
                    return Err("Received data chunk without open file.".into());
                };
                file.write_all(&bytes)
                    .map_err(|e| format!("Disk write error: {e}"))?;
                manifest.update(&bytes);
                *rem = rem.saturating_sub(bytes.len() as u64);
                if *rem == 0 {
                    let _ = file.flush();
                    current = None;
                }
            }
            WriterCmd::VerifyAndFinish(expected) => {
                if let Some((mut prev, rem)) = current.take() {
                    let _ = prev.flush();
                    if rem != 0 {
                        return Err("Transfer ended mid-file.".into());
                    }
                }
                let actual = manifest.finalize();
                if actual.as_slice() != expected.as_slice() {
                    return Err("Transfer checksum mismatch (corrupted).".into());
                }
                return Ok(());
            }
        }
    }

    if let Some((mut prev, _)) = current.take() {
        let _ = prev.flush();
    }
    Ok(())
}

/// Scan a `.beaucold-part-<resume_id>` staging directory for existing partial or
/// complete regular files, returning `(rel_path, size, sha256)` entries and the
/// total bytes already on disk.
fn scan_staging_for_resume(staging: &Path) -> (Vec<(String, u64, [u8; 32])>, u64) {
    let mut entries = Vec::new();
    let mut total = 0u64;
    let mut buf = vec![0u8; CHUNK_SIZE];
    scan_staging_walk(staging, staging, 0, &mut buf, &mut entries, &mut total);
    (entries, total)
}

fn scan_staging_walk(
    root: &Path,
    dir: &Path,
    depth: usize,
    buf: &mut [u8],
    out: &mut Vec<(String, u64, [u8; 32])>,
    total: &mut u64,
) {
    if depth >= MAX_PATH_DEPTH || out.len() >= 1024 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.filter_map(Result::ok) {
        if entry.file_name() == STAGING_LOCK_FILE {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || meta.uid() != unsafe { libc::geteuid() } {
            continue;
        }
        if meta.is_dir() {
            scan_staging_walk(root, &path, depth + 1, buf, out, total);
        } else if meta.is_file() {
            let len = meta.len();
            if len == 0 {
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Some(rel_str) = rel.to_str() else {
                continue;
            };
            let Ok(mut f) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            else {
                continue;
            };
            let mut h = Sha256::new();
            let mut hashed = 0u64;
            let mut ok = true;
            loop {
                match f.read(buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        h.update(&buf[..n]);
                        hashed += n as u64;
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && hashed > 0 {
                let sha: [u8; 32] = h.finalize().into();
                *total = total.saturating_add(hashed);
                out.push((rel_str.to_owned(), hashed, sha));
            }
        }
    }
}

/// Ensure `dir` exists as a real directory owned by the current user (never a
/// symlink), creating missing components with mode `0o700`.
fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("Could not inspect {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "Refusing symlink or non-directory at {}.",
            dir.display()
        ));
    }
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{} is not owned by your account.", dir.display()));
    }
    Ok(())
}

/// Create and verify every intermediate parent directory under `staging` with
/// mode `0o700`, refusing symlinks or foreign-owned directories at every hop.
fn ensure_safe_subdirs(staging: &Path, rel_path: &Path) -> Result<(), String> {
    let comps: Vec<_> = rel_path.components().collect();
    let mut cur = staging.to_path_buf();
    for comp in comps.iter().take(comps.len().saturating_sub(1)) {
        cur.push(comp.as_os_str());
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("Unsafe symlink inside staging directory.".into());
                }
                if meta.uid() != unsafe { libc::geteuid() } {
                    return Err("Staging subdirectory has unexpected owner.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&cur)
                    .map_err(|e| format!("Write failed: {e}"))?;
            }
            Err(e) => return Err(format!("Write failed: {e}")),
        }
    }
    Ok(())
}

/// Acquire exclusive `flock` ownership of a `.beaucold-part-*` staging folder.
/// If `preferred` is already locked by another concurrent transfer, falls back
/// to a fresh per-connection `fallback` folder so two transfers never collide.
fn acquire_staging_dir(
    save_dir: &Path,
    preferred: &str,
    fallback: &str,
) -> Result<(PathBuf, fs::File, bool), String> {
    let try_one = |name: &str| -> Result<Option<(PathBuf, fs::File, bool)>, String> {
        let dir = save_dir.join(name);
        let existed = match fs::symlink_metadata(&dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("Refusing unsafe staging entry.".into());
                }
                if meta.uid() != unsafe { libc::geteuid() } {
                    return Err("Refusing staging directory owned by another user.".into());
                }
                let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&dir)
                    .map_err(|e| format!("Could not prepare staging folder: {e}"))?;
                false
            }
            Err(e) => return Err(format!("Could not inspect staging folder: {e}")),
        };
        let lock_path = dir.join(STAGING_LOCK_FILE);
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| format!("Could not lock staging folder: {e}"))?;
        let locked =
            unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 };
        if locked {
            Ok(Some((dir, lock_file, existed)))
        } else {
            Ok(None)
        }
    };

    if let Some(res) = try_one(preferred)? {
        return Ok(res);
    }
    if preferred != fallback {
        if let Some((dir, lock, _)) = try_one(fallback)? {
            return Ok((dir, lock, false));
        }
    }
    Err("Staging directory is busy — wait for the other transfer to finish.".into())
}

/// Check `/proc/self/mountinfo` to confirm `dir` (or its deepest existing
/// ancestor inside the Vault folder) resides on an active `fuse.gocryptfs`
/// filesystem owned by the current user.
pub fn verify_on_gocryptfs_mount(dir: &Path) -> Result<(), String> {
    let mut cur = dir;
    while !cur.exists() {
        cur = cur
            .parent()
            .ok_or_else(|| "Invalid Vault save path.".to_string())?;
    }
    let meta = fs::symlink_metadata(cur)
        .map_err(|e| format!("Could not check Vault folder {}: {e}", cur.display()))?;
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err("Vault Share folder is not owned by your account.".into());
    }
    let canonical = cur
        .canonicalize()
        .map_err(|e| format!("Could not resolve Vault Share folder: {e}"))?;
    let table = fs::read_to_string("/proc/self/mountinfo")
        .map_err(|e| format!("Could not verify Vault mount: {e}"))?;
    if !is_on_gocryptfs_mount_in(&table, &canonical) {
        return Err(
            "Vault folder is locked (not mounted with gocryptfs) — refusing to save unencrypted files."
                .into(),
        );
    }
    Ok(())
}

/// Pure parser helper over `/proc/self/mountinfo` checking whether the deepest
/// mount covering `canonical_target` has filesystem type `fuse.gocryptfs`.
pub fn is_on_gocryptfs_mount_in(mountinfo: &str, canonical_target: &Path) -> bool {
    let mut best_len = 0usize;
    let mut best_is_gocryptfs = false;
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let Some(raw_mp) = left.split_whitespace().nth(4) else {
            continue;
        };
        let mp_unescaped = raw_mp
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        let mp_path = Path::new(&mp_unescaped);
        if canonical_target.starts_with(mp_path) {
            let depth = mp_path.as_os_str().len();
            if depth >= best_len {
                best_len = depth;
                let fstype = right.split_whitespace().next().unwrap_or("");
                best_is_gocryptfs = fstype == "fuse.gocryptfs";
            }
        }
    }
    best_is_gocryptfs
}

/// Remove orphaned `.beaucold-part-*` staging directories older than 24 hours,
/// never following symlinks and skipping any folder locked by an active transfer.
fn prune_stale_staging(save_dir: &Path) {
    let Ok(rd) = fs::read_dir(save_dir) else {
        return;
    };
    let now = SystemTime::now();
    let uid = unsafe { libc::geteuid() };
    for entry in rd.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.starts_with(".beaucold-part-") {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if !now
            .duration_since(modified)
            .is_ok_and(|age| age > STALE_PART_AGE)
        {
            continue;
        }
        // Skip if an active transfer holds `.lock`.
        let lock_path = path.join(STAGING_LOCK_FILE);
        if let Ok(lf) = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&lock_path)
        {
            let free = unsafe { libc::flock(lf.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 };
            if !free {
                continue;
            }
        }
        let _ = fs::remove_dir_all(&path);
    }
}

/// Atomically move verified top-level items from `.beaucold-part-*` into
/// `save_dir` using `RENAME_NOREPLACE` so existing files or symlinks are never
/// overwritten even under concurrent filesystem activity.
fn move_staging_to_final(
    staging: &Path,
    save_dir: &Path,
    top_entries: &[String],
) -> Result<PathBuf, String> {
    let mut last_dest = save_dir.to_path_buf();
    for top in top_entries {
        let src = staging.join(top);
        let Ok(src_meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if src_meta.file_type().is_symlink() {
            return Err("Refusing unexpected symlink in staging folder.".into());
        }
        let dest = move_noreplace_unique(&src, save_dir, top)?;
        last_dest = dest;
    }
    Ok(if top_entries.len() == 1 {
        last_dest
    } else {
        save_dir.to_path_buf()
    })
}

fn move_noreplace_unique(src: &Path, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = p.extension().and_then(|s| s.to_str());

    for n in 1..10_000u32 {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            match ext {
                Some(ext) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
                _ => format!("{name} ({n})"),
            }
        };
        let dest = dir.join(candidate);
        match rename_noreplace(src, &dest) {
            Ok(()) => return Ok(dest),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "Could not move received item into {}: {e}",
                    dir.display()
                ))
            }
        }
    }
    Err(format!(
        "Too many identically named items in {}.",
        dir.display()
    ))
}

fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    let a = CString::new(from.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    let b = CString::new(to.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
