//! Pipelined TCP sender tasks for encrypted file/folder and text transfers.

use super::{
    cancelled,
    fs::{collect_entries, open_staged_file, Collected},
    protocol::{
        compute_resume_id, decode_resume_entries, encode_file_header, encode_folder, encode_offer,
        manifest_update_folder, manifest_update_header, snippet_preview, takes_folders, Offer,
        StagedFile, FRAME_ACCEPT, FRAME_ACK, FRAME_CANCEL, FRAME_DONE, FRAME_FILE_CHUNK,
        FRAME_FILE_HEADER, FRAME_FOLDER, FRAME_OFFER, FRAME_REJECT, FRAME_TEXT_BODY,
    },
    resume_wait, CHUNK_SIZE, FRAME_IDLE_TIMEOUT, IO_QUEUE_DEPTH, MAX_TEXT_BYTES,
    OFFER_DECISION_TIMEOUT, PROGRESS_INTERVAL,
};
use crate::share::{
    crypto::{sanitize_peer_text, EncryptedChannel},
    ShareEvent, TransferDirection, TransferState,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{net::TcpStream, sync::mpsc};

/// How long a cancelled send may take to finish the frame it is on.
const CANCEL_GRACE: Duration = Duration::from_secs(2);

/// Why a frame wasn't sent. Part of it may have gone, so nothing more can be
/// written on that connection.
enum Unsent {
    Cancelled,
    Failed(String),
}

impl Unsent {
    fn report(self, id: u64, tx_events: &mpsc::UnboundedSender<ShareEvent>) {
        let _ = tx_events.send(match self {
            Self::Cancelled => ShareEvent::TransferCancelled { id },
            Self::Failed(error) => ShareEvent::TransferFailed { id, error },
        });
    }
}

enum SenderItem {
    Header {
        rel_path: String,
        size: u64,
        executable: bool,
        resume_offset: u64,
    },
    Chunk(Vec<u8>),
    Folder(String),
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
    let Collected {
        display_name,
        is_dir,
        files,
        total_bytes,
        left_out,
        mut empty_folders,
    } = match tokio::task::spawn_blocking(move || collect_entries(&paths)).await {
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
        left_out,
    });

    let Some(mut ch) =
        connect_unless_cancelled(id, &peer_host, addr, &pin, &cancel, &tx_events).await
    else {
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

    let accept_payload =
        match wait_for_accept(id, &peer_host, total_bytes, &mut ch, &cancel, &tx_events).await {
            Some(p) => p,
            None => return,
        };
    let resume_map = decode_resume_entries(&accept_payload);
    // An older Sauron there doesn't take empty folders: said, but for Git's
    // own, which it makes again.
    if !takes_folders(&accept_payload) {
        let mut names = std::mem::take(&mut empty_folders);
        names.retain(|name| !name.contains("/.git/"));
        if !names.is_empty() {
            let _ = tx_events.send(ShareEvent::TransferLeftOut { id, names });
        }
    }

    // Offload all disk reads + SHA-256 hashing onto a blocking worker piped
    // through a bounded channel so Tokio async workers stay completely unblocked.
    let (io_tx, mut io_rx) = mpsc::channel::<SenderItem>(IO_QUEUE_DEPTH);
    let cancel_io = Arc::clone(&cancel);
    let reader_task = tokio::task::spawn_blocking(move || {
        sender_read_loop(files, empty_folders, resume_map, cancel_io, io_tx);
    });

    let started = Instant::now();
    let mut last_tick = Instant::now();
    let mut done_bytes = 0u64;
    let mut wire_bytes = 0u64;
    let mut resumed_bytes = 0u64;

    let _ = tx_events.send(ShareEvent::TransferProgress {
        id,
        done_bytes: 0,
        bytes_per_sec: 0,
    });

    let mut final_digest: Option<[u8; 32]> = None;
    while let Some(item) = io_rx.recv().await {
        // What was read before Cancel isn't sent any more.
        let item = if cancel.load(Ordering::Relaxed) {
            SenderItem::Cancelled
        } else {
            item
        };
        match item {
            SenderItem::Header {
                rel_path,
                size,
                executable,
                resume_offset,
            } => {
                let hdr = encode_file_header(&rel_path, size, executable, resume_offset);
                resumed_bytes = resumed_bytes.saturating_add(resume_offset);
                let idle = resume_wait(FRAME_IDLE_TIMEOUT, resumed_bytes);
                let frame = (FRAME_FILE_HEADER, hdr.as_slice());
                if let Err(e) = send_or_stop(&mut ch, frame, idle, &peer_host, &cancel).await {
                    cancel.store(true, Ordering::Relaxed);
                    e.report(id, &tx_events);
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
                // The other post may still be reading what it already had.
                let idle = resume_wait(FRAME_IDLE_TIMEOUT, resumed_bytes);
                let frame = (FRAME_FILE_CHUNK, bytes.as_slice());
                if let Err(e) = send_or_stop(&mut ch, frame, idle, &peer_host, &cancel).await {
                    cancel.store(true, Ordering::Relaxed);
                    e.report(id, &tx_events);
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
            SenderItem::Folder(rel_path) => {
                let folder = encode_folder(&rel_path);
                let idle = resume_wait(FRAME_IDLE_TIMEOUT, resumed_bytes);
                let frame = (FRAME_FOLDER, folder.as_slice());
                if let Err(e) = send_or_stop(&mut ch, frame, idle, &peer_host, &cancel).await {
                    cancel.store(true, Ordering::Relaxed);
                    e.report(id, &tx_events);
                    return;
                }
            }
            SenderItem::Done(digest) => {
                final_digest = Some(digest);
                break;
            }
            SenderItem::Cancelled => {
                say_cancel(&mut ch).await;
                let _ = tx_events.send(ShareEvent::TransferCancelled { id });
                return;
            }
            SenderItem::Error(error) => {
                say_cancel(&mut ch).await;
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

    let idle = resume_wait(FRAME_IDLE_TIMEOUT, resumed_bytes);
    let frame = (FRAME_DONE, digest.as_slice());
    if let Err(e) = send_or_stop(&mut ch, frame, idle, &peer_host, &cancel).await {
        e.report(id, &tx_events);
        return;
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    wait_for_final_ack(id, &mut ch, resumed_bytes, &cancel, &tx_events).await;
}

/// Sends one frame, unless the peer takes nothing for `idle` or Cancel is
/// pressed (a frame already moving may still finish).
async fn send_or_stop(
    ch: &mut EncryptedChannel<TcpStream>,
    (kind, payload): (u8, &[u8]),
    idle: Duration,
    peer_host: &str,
    cancel: &AtomicBool,
) -> Result<(), Unsent> {
    let given_up = async {
        cancelled(cancel).await;
        tokio::time::sleep(CANCEL_GRACE).await;
    };
    tokio::select! {
        biased;
        sent = ch.send_frame(kind, payload) => match sent {
            Ok(()) => Ok(()),
            Err(error) => Err(last_word(ch).await.unwrap_or(Unsent::Failed(error))),
        },
        _ = given_up => Err(Unsent::Cancelled),
        _ = tokio::time::sleep(idle) => Err(Unsent::Failed(format!(
            "{peer_host} stalled for over {} seconds during transfer.",
            idle.as_secs()
        ))),
    }
}

/// What the peer said before it closed the connection: its own Cancel, or
/// what went wrong there. None when it just went away.
async fn last_word(ch: &mut EncryptedChannel<TcpStream>) -> Option<Unsent> {
    match tokio::time::timeout(CANCEL_GRACE, ch.recv_frame()).await {
        Ok(Ok((FRAME_CANCEL, _))) => Some(Unsent::Cancelled),
        Ok(Ok((FRAME_REJECT, reason))) => {
            let said = sanitize_peer_text(&String::from_utf8_lossy(&reason), 180);
            (!said.is_empty()).then_some(Unsent::Failed(said))
        }
        _ => None,
    }
}

/// Tells the peer the send is over, unless it no longer takes anything.
async fn say_cancel(ch: &mut EncryptedChannel<TcpStream>) {
    let _ = tokio::time::timeout(CANCEL_GRACE, async {
        let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
        let _ = ch.flush().await;
    })
    .await;
}

/// Blocking disk reader for `run_sender`. Verifies resume prefixes in a single
/// read pass and streams remaining chunks through `tx`.
fn sender_read_loop(
    files: Vec<StagedFile>,
    empty_folders: Vec<String>,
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

        let mut f = match open_staged_file(file) {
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

    for folder in empty_folders {
        manifest_update_folder(&mut manifest, &folder);
        if tx.blocking_send(SenderItem::Folder(folder)).is_err() {
            return;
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
                crate::share::format_bytes(MAX_TEXT_BYTES as u64)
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
        left_out: Vec::new(),
    });

    let Some(mut ch) =
        connect_unless_cancelled(id, &peer_host, addr, &pin, &cancel, &tx_events).await
    else {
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

    if wait_for_accept(id, &peer_host, 0, &mut ch, &cancel, &tx_events)
        .await
        .is_none()
    {
        return;
    }

    let digest = Sha256::digest(bytes);
    for frame in [(FRAME_TEXT_BODY, bytes), (FRAME_DONE, digest.as_slice())] {
        let sent = send_or_stop(&mut ch, frame, FRAME_IDLE_TIMEOUT, &peer_host, &cancel).await;
        if let Err(e) = sent {
            e.report(id, &tx_events);
            return;
        }
    }
    if let Err(e) = ch.flush().await {
        let _ = tx_events.send(ShareEvent::TransferFailed { id, error: e });
        return;
    }

    wait_for_final_ack(id, &mut ch, 0, &cancel, &tx_events).await;
}

/// [`connect_and_handshake`], given up as soon as Cancel is pressed.
async fn connect_unless_cancelled(
    id: u64,
    peer_host: &str,
    addr: SocketAddr,
    pin: &str,
    cancel: &AtomicBool,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) -> Option<EncryptedChannel<TcpStream>> {
    let ch = tokio::select! {
        biased;
        _ = cancelled(cancel) => None,
        ch = connect_and_handshake(id, peer_host, addr, pin, tx_events) => Some(ch?),
    };
    // Nothing is offered once it's cancelled.
    let ch = ch.filter(|_| !cancel.load(Ordering::Relaxed));
    if ch.is_none() {
        let _ = tx_events.send(ShareEvent::TransferCancelled { id });
    }
    ch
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
                    "Could not reach {peer_host} — make sure Sauron is open and Receive is on."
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
    // Once accepted, the peer first reads again what it already had.
    total_bytes: u64,
    ch: &mut EncryptedChannel<TcpStream>,
    cancel: &Arc<AtomicBool>,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) -> Option<Vec<u8>> {
    tokio::select! {
        _ = cancelled(cancel) => {
            let _ = ch.send_frame(FRAME_CANCEL, &[]).await;
            let _ = ch.flush().await;
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
            None
        }
        _ = tokio::time::sleep(resume_wait(OFFER_DECISION_TIMEOUT, total_bytes)) => {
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
    resumed_bytes: u64,
    cancel: &AtomicBool,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) {
    let limit = resume_wait(Duration::from_secs(30), resumed_bytes);
    let reply = tokio::select! {
        biased;
        reply = tokio::time::timeout(limit, ch.recv_frame()) => reply,
        _ = cancelled(cancel) => {
            let _ = tx_events.send(ShareEvent::TransferCancelled { id });
            return;
        }
    };
    match reply {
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
