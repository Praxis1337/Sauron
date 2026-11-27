use super::{HmacSha256, Key, ROTATE_AT};
use aes::cipher::{BlockEncrypt, KeyInit};
use hmac::Mac;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use zeroize::Zeroizing;

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

pub(super) fn unhex32(text: &str) -> Option<[u8; 32]> {
    unhex(text)?.try_into().ok()
}

pub(super) fn fingerprint(line: &str) -> [u8; 32] {
    Sha256::digest(line.as_bytes()).into()
}

/// A key for one purpose, from the log key and a salt.
pub(super) fn derive(key: &[u8; 32], salt: &[u8], purpose: &str) -> Key {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(salt), key)
        .expand(purpose.as_bytes(), out.as_mut())
        .expect("32 bytes is a valid HKDF-SHA256 length");
    out
}

pub(super) fn tag(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("any key length");
    for part in parts {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

pub(super) fn tag_ok(key: &[u8; 32], parts: &[&[u8]], expected: &[u8; 32]) -> bool {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("any key length");
    for part in parts {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac.verify_slice(expected).is_ok()
}

/// AES-256 in counter mode: the line number fills the top half of the
/// counter block, the block index the bottom half. Encrypting and
/// decrypting are the same.
pub(super) fn ctr(key: &[u8; 32], seq: u64, data: &mut [u8]) {
    let cipher = aes::Aes256::new(key.into());
    for (i, chunk) in data.chunks_mut(16).enumerate() {
        let mut block = [0u8; 16];
        block[..8].copy_from_slice(&seq.to_be_bytes());
        block[8..].copy_from_slice(&(i as u64).to_be_bytes());
        let mut block = aes::Block::from(block);
        cipher.encrypt_block(&mut block);
        for (byte, k) in chunk.iter_mut().zip(block.iter()) {
            *byte ^= k;
        }
    }
}

pub(super) fn random32() -> io::Result<[u8; 32]> {
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// A new log key.
pub fn new_key() -> io::Result<Key> {
    Ok(Zeroizing::new(random32()?))
}

pub(super) fn private_append(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

pub(super) fn read_private(path: &Path) -> io::Result<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut text = String::new();
    Read::by_ref(&mut file)
        .take(ROTATE_AT * 2)
        .read_to_string(&mut text)?;
    Ok(text)
}

/// The number and fingerprint of the last line of `text`.
pub(super) fn last_line(text: &str) -> Option<(u64, [u8; 32])> {
    let line = text.lines().rev().find(|l| !l.is_empty())?;
    let seq = line.split(' ').nth(1)?.parse().ok()?;
    Some((seq, fingerprint(line)))
}
