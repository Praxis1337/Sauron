//! Wire protocol constants, offer/file/resume framing, and manifest hashing.

use super::{MAX_FILES_PER_TRANSFER, MAX_PATH_BYTES, MAX_TEXT_BYTES};
use crate::share::crypto::{is_unsafe_display_char, sanitize_peer_text, MAX_FRAME_PLAIN};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs::File, path::PathBuf, sync::Arc};

pub(super) const FRAME_OFFER: u8 = 0x01;
pub(super) const FRAME_ACCEPT: u8 = 0x02;
pub(super) const FRAME_REJECT: u8 = 0x03;
pub(super) const FRAME_FILE_HEADER: u8 = 0x04;
pub(super) const FRAME_FILE_CHUNK: u8 = 0x05;
pub(super) const FRAME_DONE: u8 = 0x06;
pub(super) const FRAME_ACK: u8 = 0x07;
pub(super) const FRAME_CANCEL: u8 = 0x08;
pub(super) const FRAME_TEXT_BODY: u8 = 0x09;

const OFFER_FLAG_FILE: u8 = 0;
const OFFER_FLAG_DIR: u8 = 1;
const OFFER_FLAG_TEXT: u8 = 2;

/// A single regular file ready to stream.
#[derive(Clone, Debug)]
pub struct StagedFile {
    /// Original path retained for diagnostics only; it is never reopened.
    pub abs_path: PathBuf,
    /// Pinned directory containing the selected root (or selected folder).
    pub(crate) source_root: Arc<File>,
    /// Path relative to `source_root`, resolved with openat2 at read time.
    pub(crate) source_rel_path: PathBuf,
    /// File identity captured during collection; prevents in-root replacement.
    pub(crate) source_dev: u64,
    pub(crate) source_ino: u64,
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

/// Deterministic 16-byte identifier for a file/folder batch so an interrupted
/// transfer can locate and verify its `.sauron-part-*` staging folder on retry.
pub fn compute_resume_id(
    sender_host: &str,
    display_name: &str,
    files: &[StagedFile],
    total_bytes: u64,
) -> [u8; 16] {
    let mut h = Sha256::new();
    h.update(b"sauron-share-resume-v1");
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

pub(super) fn hex_resume_id(id: &[u8; 16]) -> String {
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

pub(super) fn encode_offer(o: &Offer) -> Vec<u8> {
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

pub(super) fn decode_offer(mut data: &[u8]) -> Result<Offer, String> {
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

pub(super) fn encode_file_header(
    rel_path: &str,
    size: u64,
    executable: bool,
    resume_offset: u64,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(rel_path.len() + 20);
    put_str(&mut out, rel_path);
    out.extend_from_slice(&size.to_be_bytes());
    out.push(u8::from(executable));
    if resume_offset > 0 {
        out.extend_from_slice(&resume_offset.to_be_bytes());
    }
    out
}

pub(super) fn decode_file_header(mut data: &[u8]) -> Result<(String, u64, bool, u64), String> {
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
pub(super) fn encode_resume_entries(entries: &[(String, u64, [u8; 32])]) -> Vec<u8> {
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

pub(super) fn decode_resume_entries(mut data: &[u8]) -> HashMap<String, (u64, [u8; 32])> {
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

pub(super) fn manifest_update_header(hasher: &mut Sha256, rel_path: &str, size: u64) {
    hasher.update(b"F");
    hasher.update((rel_path.len() as u32).to_be_bytes());
    hasher.update(rel_path.as_bytes());
    hasher.update(size.to_be_bytes());
}
