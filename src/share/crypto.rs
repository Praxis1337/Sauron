//! Zero-knowledge PAKE + AES-256-GCM encrypted transport for LAN Share.
//!
//! Protocol:
//! 1. Sender (`A`) and Receiver (`B`) run `Spake2<Ed25519Group>` authenticated
//!    with the Receiver's one-time 6-digit code.
//! 2. Both sides derive directional AES-256-GCM keys, directional 12-byte IV
//!    salts, and directional HMAC-SHA256 confirmation keys via HKDF-SHA256.
//! 3. Receiver sends its confirmation tag over the handshake transcript first;
//!    Sender verifies it before sending its own confirmation tag or any offer
//!    metadata (so a wrong code or active MITM never learns even a filename).
//! 4. Every subsequent frame is authenticated and encrypted with AES-256-GCM
//!    using a monotonic `u64` counter XORed into the directional IV salt and
//!    bound as AAD alongside the frame type byte.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

pub const MAGIC: &[u8; 4] = b"BCSH";
pub const PROTO_VERSION: u8 = 1;
const ID_SENDER: &[u8] = b"beaucold-share-sender-v1";
const ID_RECEIVER: &[u8] = b"beaucold-share-receiver-v1";
const SPAKE_MSG_LEN: usize = 33;
const CONFIRM_LEN: usize = 32;

/// Maximum plaintext bytes inside a single encrypted frame (256 KiB chunk + overhead).
pub const MAX_FRAME_PLAIN: usize = 256 * 1024 + 4096;
/// AES-256-GCM tag overhead (16 bytes) + 1-byte frame type.
const FRAME_OVERHEAD: usize = 16 + 1;

type HmacSha256 = Hmac<Sha256>;

/// What a sender is told when the code it typed isn't the receiver's.
const WRONG_CODES: [&str; 2] = [
    "Wrong code or interrupted handshake.",
    "Wrong 6-digit code (or connection was tampered with).",
];
/// Whether a transfer failed for that, and nothing else: other errors can
/// have a file's name in them.
pub fn is_wrong_code(error: &str) -> bool {
    WRONG_CODES.contains(&error)
}

/// Generate a fresh random 6-digit numeric pairing code (e.g. `"482917"`).
pub fn generate_pin() -> String {
    // Rejection-sample to avoid modulo bias over 0..1_000_000.
    const RANGE: u32 = 1_000_000;
    const LIMIT: u32 = u32::MAX - (u32::MAX % RANGE);
    loop {
        let n = OsRng.next_u32();
        if n < LIMIT {
            return format!("{:06}", n % RANGE);
        }
    }
}

/// Normalize a user-typed PIN (strips spaces and hyphens) and check it has 6 digits.
pub fn normalize_pin(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(digits)
    } else {
        None
    }
}

/// Format a 6-digit PIN for display (`"482917"` -> `"482 917"`).
pub fn format_pin(pin: &str) -> String {
    if pin.len() == 6 {
        format!("{} {}", &pin[..3], &pin[3..])
    } else {
        pin.to_owned()
    }
}

/// True if `c` is a control character or a Unicode bidirectional formatting
/// character (used in right-to-left filename spoofing attacks like `U+202E`).
pub fn is_unsafe_display_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

/// Sanitize untrusted peer-supplied display text (error reasons, labels) before
/// showing it in the UI.
pub fn sanitize_peer_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&c| !is_unsafe_display_char(c))
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

struct SessionKeys {
    tx_key: Zeroizing<[u8; 32]>,
    rx_key: Zeroizing<[u8; 32]>,
    tx_iv: Zeroizing<[u8; 12]>,
    rx_iv: Zeroizing<[u8; 12]>,
    confirm_a: Zeroizing<[u8; 32]>,
    confirm_b: Zeroizing<[u8; 32]>,
}

fn derive_keys(
    shared_secret: &[u8],
    msg_a: &[u8],
    msg_b: &[u8],
    is_sender: bool,
) -> Result<SessionKeys, String> {
    let mut transcript = Sha256::new();
    transcript.update(b"beaucold-share-transcript-v1");
    transcript.update(msg_a);
    transcript.update(msg_b);
    let salt = transcript.finalize();

    let hk = Hkdf::<Sha256>::new(Some(&salt), shared_secret);
    let mut okm = Zeroizing::new([0u8; 32 + 32 + 12 + 12 + 32 + 32]);
    hk.expand(b"beaucold-share-session-keys-v1", okm.as_mut())
        .map_err(|_| "Key derivation failed.".to_string())?;

    let mut a_to_b_key = Zeroizing::new([0u8; 32]);
    let mut b_to_a_key = Zeroizing::new([0u8; 32]);
    let mut a_to_b_iv = Zeroizing::new([0u8; 12]);
    let mut b_to_a_iv = Zeroizing::new([0u8; 12]);
    let mut confirm_a = Zeroizing::new([0u8; 32]);
    let mut confirm_b = Zeroizing::new([0u8; 32]);

    a_to_b_key.copy_from_slice(&okm[0..32]);
    b_to_a_key.copy_from_slice(&okm[32..64]);
    a_to_b_iv.copy_from_slice(&okm[64..76]);
    b_to_a_iv.copy_from_slice(&okm[76..88]);
    confirm_a.copy_from_slice(&okm[88..120]);
    confirm_b.copy_from_slice(&okm[120..152]);

    let (tx_key, rx_key, tx_iv, rx_iv) = if is_sender {
        (a_to_b_key, b_to_a_key, a_to_b_iv, b_to_a_iv)
    } else {
        (b_to_a_key, a_to_b_key, b_to_a_iv, a_to_b_iv)
    };
    Ok(SessionKeys {
        tx_key,
        rx_key,
        tx_iv,
        rx_iv,
        confirm_a,
        confirm_b,
    })
}

fn confirm_tag(key: &[u8; 32], label: &[u8], msg_a: &[u8], msg_b: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("32-byte HMAC key");
    mac.update(label);
    mac.update(msg_a);
    mac.update(msg_b);
    let out = mac.finalize().into_bytes();
    let mut tag = [0u8; 32];
    tag.copy_from_slice(&out);
    tag
}

/// Authenticated, encrypted bidirectional channel over a TCP stream.
pub struct EncryptedChannel<S> {
    stream: S,
    tx: Aes256Gcm,
    rx: Aes256Gcm,
    tx_iv: Zeroizing<[u8; 12]>,
    rx_iv: Zeroizing<[u8; 12]>,
    tx_seq: u64,
    rx_seq: u64,
}

impl<S: AsyncRead + AsyncWrite + Unpin> EncryptedChannel<S> {
    /// Run the sender (client / Role A) SPAKE2 handshake + mutual key confirmation.
    ///
    /// Returns an error immediately if the PIN is wrong or an active MITM
    /// tampers with the exchange, before any filename or file byte is sent.
    pub async fn handshake_sender(mut stream: S, pin: &str) -> Result<Self, String> {
        let pin = Zeroizing::new(
            normalize_pin(pin).ok_or_else(|| "Enter the receiver's 6-digit code.".to_string())?,
        );
        let (state, msg_a) = Spake2::<Ed25519Group>::start_a(
            &Password::new(pin.as_bytes()),
            &Identity::new(ID_SENDER),
            &Identity::new(ID_RECEIVER),
        );
        if msg_a.len() != SPAKE_MSG_LEN {
            return Err("Unexpected PAKE message length.".into());
        }

        let mut hello_a = [0u8; 4 + 1 + SPAKE_MSG_LEN];
        hello_a[0..4].copy_from_slice(MAGIC);
        hello_a[4] = PROTO_VERSION;
        hello_a[5..].copy_from_slice(&msg_a);
        stream
            .write_all(&hello_a)
            .await
            .map_err(|e| format!("Could not reach the other post: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("Could not send handshake: {e}"))?;

        let mut hello_b = [0u8; SPAKE_MSG_LEN + CONFIRM_LEN];
        stream.read_exact(&mut hello_b).await.map_err(|_| {
            "The other post is not receiving right now (or rejected the connection).".to_string()
        })?;
        let msg_b = &hello_b[..SPAKE_MSG_LEN];
        let peer_confirm_b = &hello_b[SPAKE_MSG_LEN..];

        let shared = Zeroizing::new(
            state
                .finish(msg_b)
                .map_err(|_| WRONG_CODES[0].to_string())?,
        );
        let keys = derive_keys(&shared, &msg_a, msg_b, true)?;

        // Verify receiver's confirmation tag in constant time before revealing anything.
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&*keys.confirm_b).expect("32-byte HMAC key");
        mac.update(b"beaucold-confirm-b-v1");
        mac.update(&msg_a);
        mac.update(msg_b);
        mac.verify_slice(peer_confirm_b)
            .map_err(|_| WRONG_CODES[1].to_string())?;

        // Receiver proved the code; now send our confirmation tag.
        let tag_a = confirm_tag(&keys.confirm_a, b"beaucold-confirm-a-v1", &msg_a, msg_b);
        stream
            .write_all(&tag_a)
            .await
            .map_err(|e| format!("Connection closed during verification: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("Connection closed during verification: {e}"))?;

        let tx = Aes256Gcm::new_from_slice(&*keys.tx_key).expect("32-byte AES key");
        let rx = Aes256Gcm::new_from_slice(&*keys.rx_key).expect("32-byte AES key");
        Ok(Self {
            stream,
            tx,
            rx,
            tx_iv: keys.tx_iv,
            rx_iv: keys.rx_iv,
            tx_seq: 0,
            rx_seq: 0,
        })
    }

    /// Run the receiver (server / Role B) SPAKE2 handshake + mutual key confirmation.
    ///
    /// Returns `Err(AuthError::BadCode)` specifically when the sender failed key
    /// confirmation so the receiver can enforce brute-force rate limiting and
    /// rotate its PIN.
    pub async fn handshake_receiver(mut stream: S, pin: &str) -> Result<Self, HandshakeError> {
        let mut hello_a = [0u8; 4 + 1 + SPAKE_MSG_LEN];
        tokio::time::timeout(HANDSHAKE_STEP_WAIT, stream.read_exact(&mut hello_a))
            .await
            .map_err(|_| HandshakeError::Io("Timed out waiting for the sender.".into()))?
            .map_err(|e| HandshakeError::Io(e.to_string()))?;
        if &hello_a[0..4] != MAGIC || hello_a[4] != PROTO_VERSION {
            return Err(HandshakeError::Protocol(
                "Not a BeauCold Share connection.".into(),
            ));
        }
        let msg_a = &hello_a[5..];

        let (state, msg_b) = Spake2::<Ed25519Group>::start_b(
            &Password::new(pin.as_bytes()),
            &Identity::new(ID_SENDER),
            &Identity::new(ID_RECEIVER),
        );
        if msg_b.len() != SPAKE_MSG_LEN {
            return Err(HandshakeError::Protocol(
                "Unexpected PAKE message length.".into(),
            ));
        }

        let shared = Zeroizing::new(state.finish(msg_a).map_err(|_| HandshakeError::BadCode)?);
        let keys = derive_keys(&shared, msg_a, &msg_b, false).map_err(HandshakeError::Protocol)?;

        let tag_b = confirm_tag(&keys.confirm_b, b"beaucold-confirm-b-v1", msg_a, &msg_b);
        let mut hello_b = [0u8; SPAKE_MSG_LEN + CONFIRM_LEN];
        hello_b[..SPAKE_MSG_LEN].copy_from_slice(&msg_b);
        hello_b[SPAKE_MSG_LEN..].copy_from_slice(&tag_b);
        stream
            .write_all(&hello_b)
            .await
            .map_err(|e| HandshakeError::Io(e.to_string()))?;
        stream
            .flush()
            .await
            .map_err(|e| HandshakeError::Io(e.to_string()))?;

        // Our reply already lets the peer check its PIN guess, so from here any
        // failure, a hang-up or a peer that stays silent, counts as a wrong PIN.
        let mut peer_confirm_a = [0u8; CONFIRM_LEN];
        tokio::time::timeout(HANDSHAKE_STEP_WAIT, stream.read_exact(&mut peer_confirm_a))
            .await
            .map_err(|_| HandshakeError::BadCode)?
            .map_err(|_| HandshakeError::BadCode)?;

        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&*keys.confirm_a).expect("32-byte HMAC key");
        mac.update(b"beaucold-confirm-a-v1");
        mac.update(msg_a);
        mac.update(&msg_b);
        mac.verify_slice(&peer_confirm_a)
            .map_err(|_| HandshakeError::BadCode)?;

        let tx = Aes256Gcm::new_from_slice(&*keys.tx_key).expect("32-byte AES key");
        let rx = Aes256Gcm::new_from_slice(&*keys.rx_key).expect("32-byte AES key");
        Ok(Self {
            stream,
            tx,
            rx,
            tx_iv: keys.tx_iv,
            rx_iv: keys.rx_iv,
            tx_seq: 0,
            rx_seq: 0,
        })
    }

    fn make_nonce(iv: &[u8; 12], seq: u64) -> [u8; 12] {
        let mut nonce = *iv;
        let seq_bytes = seq.to_be_bytes();
        for i in 0..8 {
            nonce[4 + i] ^= seq_bytes[i];
        }
        nonce
    }

    /// Encrypt and write a single framed message `(kind, payload)`.
    pub async fn send_frame(&mut self, kind: u8, payload: &[u8]) -> Result<(), String> {
        if payload.len() > MAX_FRAME_PLAIN {
            return Err("Frame exceeds maximum size.".into());
        }
        let seq = self.tx_seq;
        self.tx_seq = self
            .tx_seq
            .checked_add(1)
            .ok_or_else(|| "Transfer counter overflow.".to_string())?;

        let nonce_bytes = Self::make_nonce(&self.tx_iv, seq);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let mut aad = [0u8; 9];
        aad[..8].copy_from_slice(&seq.to_be_bytes());
        aad[8] = kind;

        let ct = self
            .tx
            .encrypt(
                nonce,
                Payload {
                    msg: payload,
                    aad: &aad,
                },
            )
            .map_err(|_| "Encryption failed.".to_string())?;

        let wire_len = (1 + ct.len()) as u32;
        self.stream
            .write_all(&wire_len.to_be_bytes())
            .await
            .map_err(|e| format!("Send failed: {e}"))?;
        self.stream
            .write_all(&[kind])
            .await
            .map_err(|e| format!("Send failed: {e}"))?;
        self.stream
            .write_all(&ct)
            .await
            .map_err(|e| format!("Send failed: {e}"))?;
        Ok(())
    }

    pub async fn flush(&mut self) -> Result<(), String> {
        self.stream
            .flush()
            .await
            .map_err(|e| format!("Send flush failed: {e}"))
    }

    /// Read and authenticate/decrypt the next framed message `(kind, plaintext)`.
    pub async fn recv_frame(&mut self) -> Result<(u8, Vec<u8>), RecvError> {
        let mut len_buf = [0u8; 4];
        self.stream
            .read_exact(&mut len_buf)
            .await
            .map_err(|_| RecvError::Disconnected)?;
        let wire_len = u32::from_be_bytes(len_buf) as usize;
        if !(FRAME_OVERHEAD..=MAX_FRAME_PLAIN + FRAME_OVERHEAD).contains(&wire_len) {
            return Err(RecvError::Protocol("Invalid encrypted frame size.".into()));
        }
        let mut buf = vec![0u8; wire_len];
        self.stream
            .read_exact(&mut buf)
            .await
            .map_err(|_| RecvError::Disconnected)?;

        let kind = buf[0];
        let ct = &buf[1..];
        let seq = self.rx_seq;
        self.rx_seq = self
            .rx_seq
            .checked_add(1)
            .ok_or_else(|| RecvError::Protocol("Transfer counter overflow.".into()))?;

        let nonce_bytes = Self::make_nonce(&self.rx_iv, seq);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let mut aad = [0u8; 9];
        aad[..8].copy_from_slice(&seq.to_be_bytes());
        aad[8] = kind;

        let plain = self
            .rx
            .decrypt(nonce, Payload { msg: ct, aad: &aad })
            .map_err(|_| RecvError::Tampered)?;
        Ok((kind, plain))
    }
}

/// Classify low-level `io::Error` into a clear, user-facing failure.
#[derive(Debug, Clone)]
pub enum RecvError {
    Disconnected,
    Tampered,
    Protocol(String),
}

impl RecvError {
    pub fn into_message(self, peer: &str, phase: &str) -> String {
        match self {
            Self::Disconnected => format!("{peer} disconnected {phase}."),
            Self::Tampered => {
                "Transfer aborted: encrypted data failed integrity check (tampered or corrupted)."
                    .into()
            }
            Self::Protocol(msg) => msg,
        }
    }
}

/// How long the receiver waits for each step of the sender's handshake.
pub const HANDSHAKE_STEP_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug)]
pub enum HandshakeError {
    BadCode,
    Protocol(String),
    Io(String),
}
