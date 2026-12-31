//! Pipelined TCP receiver tasks, SHA-256 manifest verification, and staged disk writes.

use super::{
    cancelled,
    fs::{
        acquire_staging_dir, drop_the_rest, ensure_private_dir, ensure_safe_subdirs,
        free_space_bytes, move_staging_to_final, prune_stale_staging, scan_staging_for_resume,
        validate_rel_path, verify_on_gocryptfs_mount,
    },
    protocol::{
        decode_file_header, decode_folder, decode_offer, encode_accept, hex_resume_id,
        manifest_update_folder, manifest_update_header, Offer, FRAME_ACCEPT, FRAME_ACK,
        FRAME_CANCEL, FRAME_DONE, FRAME_FILE_CHUNK, FRAME_FILE_HEADER, FRAME_FOLDER, FRAME_OFFER,
        FRAME_REJECT, FRAME_TEXT_BODY, MAX_EMPTY_FOLDERS, MAX_FOLDERS,
    },
    resume_wait, CHUNK_SIZE, FRAME_IDLE_TIMEOUT, FREE_SPACE_HEADROOM, IO_QUEUE_DEPTH,
    MAX_TEXT_BYTES, OFFER_DECISION_TIMEOUT, PROGRESS_INTERVAL,
};
use crate::share::{
    crypto::{EncryptedChannel, HandshakeError, RecvError},
    ShareEvent,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::IpAddr,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
};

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
    // Returns false when the offer can't be shown (Receive was just turned off).
    register_pending: impl FnOnce(u64, oneshot::Sender<OfferDecision>) -> bool,
    tx_events: mpsc::UnboundedSender<ShareEvent>,
) {
    let _ = stream.set_nodelay(true);
    // Each handshake step has its own time limit (a silent peer after our
    // reply counts as a wrong PIN); this outer limit is only a safety net.
    let mut ch = match tokio::time::timeout(
        crate::share::crypto::HANDSHAKE_STEP_WAIT * 3,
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
    if !register_pending(id, dec_tx) {
        let _ = ch.send_frame(FRAME_REJECT, b"Not receiving.").await;
        let _ = ch.flush().await;
        return;
    }

    let _ = tx_events.send(ShareEvent::IncomingOffer {
        id,
        peer_host: offer.sender_host.clone(),
        peer_ip,
        name: offer.display_name.clone(),
        is_dir: offer.is_dir,
        is_text: offer.is_text,
        file_count: offer.file_count,
        total_bytes: offer.total_bytes,
        resume_id: offer.resume_id,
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
        Some(rid) => format!(".sauron-part-{}", hex_resume_id(&rid)),
        None => format!(".sauron-part-{id}"),
    };
    let fallback_part = format!(".sauron-part-{id}");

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
                    crate::share::format_bytes(avail)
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

    let accept_payload = encode_accept(&resume_entries);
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

    let resumable = resume_entries.iter().map(|(_, len, _)| *len).max();
    let resumable = resumable.unwrap_or(0);
    let result = receive_payload(
        id, &mut ch, &offer, &staging, resumable, &cancel, &tx_events,
    )
    .await;
    match result {
        Ok(arrived) => {
            let st = staging.clone();
            let sd = save_dir.clone();
            let moved = tokio::task::spawn_blocking(move || {
                if require_gocryptfs {
                    verify_on_gocryptfs_mount(&sd)?;
                }
                // An interrupted try may have left something else in there.
                for top in &arrived.top {
                    drop_the_rest(&st, Path::new(top), &arrived.files, &arrived.dirs)
                        .map_err(|e| format!("Could not tidy what was received: {e}"))?;
                }
                let dest = move_staging_to_final(&st, &sd, &arrived.top)?;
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
            // Keep `.sauron-part-<resume_id>` intact so retrying resumes from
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

    let text_bytes = tokio::select! {
        _ = cancelled(cancel) => {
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
    Folder(String, PathBuf),
    VerifyAndFinish([u8; 32]),
}

/// What one transfer brought, by the names it sent.
struct Arrived {
    top: Vec<String>,
    files: HashSet<String>,
    dirs: HashSet<String>,
}

async fn receive_payload(
    id: u64,
    ch: &mut EncryptedChannel<TcpStream>,
    offer: &Offer,
    staging: &Path,
    // The most already received of one file.
    resumable: u64,
    cancel: &Arc<AtomicBool>,
    tx_events: &mpsc::UnboundedSender<ShareEvent>,
) -> Result<Arrived, ReceiveAbort> {
    let (w_tx, w_rx) = mpsc::channel::<WriterCmd>(IO_QUEUE_DEPTH);
    let staging_owned = staging.to_path_buf();
    let writer_handle =
        tokio::task::spawn_blocking(move || receiver_write_loop(staging_owned, w_rx));

    let started = Instant::now();
    let mut last_tick = Instant::now();
    let mut recv_bytes = 0u64;
    let mut wire_bytes = 0u64;
    let mut files_seen = 0u64;
    let mut empty_folders = 0usize;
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
        // Before a file's header, the sender may be reading again what is
        // already here.
        let idle = match current_rem {
            Some(_) => FRAME_IDLE_TIMEOUT,
            None => resume_wait(FRAME_IDLE_TIMEOUT, resumable),
        };
        let (kind, data) = tokio::select! {
            _ = cancelled(cancel) => {
                drop(w_tx);
                let _ = writer_handle.await;
                return Err(ReceiveAbort::Cancelled);
            }
            _ = tokio::time::sleep(idle) => {
                drop(w_tx);
                let _ = writer_handle.await;
                return Err(ReceiveAbort::Interrupted(format!(
                    "{} stalled for over {} seconds during transfer.",
                    offer.sender_host,
                    idle.as_secs()
                )));
            }
            res = ch.recv_frame() => match res {
                Ok(f) => f,
                Err(e) => {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    let is_disconnect = matches!(e, RecvError::Disconnected);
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
                if seen_dirs.len() > MAX_FOLDERS {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal("Sender sent too many folders.".into()));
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
                if let Err(e) = path_fits_offer(offer, &canonical_rel, top_entries.len()) {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(e));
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
                        // A lone file never arrives runnable: the prompt showed a
                        // name, not that it would be a program. Folders keep the
                        // bit so shared projects and their scripts still work.
                        executable: executable && offer.is_dir,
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
            FRAME_FOLDER => {
                let mut fits = |rel_path: &Path| {
                    // Inside what was offered, and never where a file is.
                    if !offer.is_dir || rel_path.components().count() < 2 {
                        return false;
                    }
                    for over in rel_path.ancestors().filter(|a| !a.as_os_str().is_empty()) {
                        let over = over.to_string_lossy();
                        if seen_files.contains(&*over) {
                            return false;
                        }
                        empty_folders += usize::from(seen_dirs.insert(over.into_owned()));
                    }
                    if let Some(top) = rel_path.components().next() {
                        let top = top.as_os_str().to_string_lossy().into_owned();
                        if !top_entries.contains(&top) {
                            top_entries.push(top);
                        }
                    }
                    empty_folders <= MAX_EMPTY_FOLDERS
                        && path_fits_offer(offer, &rel_path.to_string_lossy(), top_entries.len())
                            .is_ok()
                };
                let folder = decode_folder(&data).and_then(|rel_str| {
                    let rel_path = validate_rel_path(&rel_str)?;
                    if current_rem.is_some() || !fits(&rel_path) {
                        return Err("Sender sent a folder that doesn't match the offer.".into());
                    }
                    Ok(WriterCmd::Folder(rel_str, rel_path))
                });
                let told = match folder {
                    Ok(folder) => w_tx.send(folder).await.map_err(|_| String::new()),
                    Err(e) => Err(e),
                };
                if let Err(mut e) = told {
                    drop(w_tx);
                    let written = writer_handle.await;
                    if e.is_empty() {
                        e = match written {
                            Ok(Err(e)) => e,
                            _ => "Disk writer stopped unexpectedly.".into(),
                        };
                    }
                    return Err(ReceiveAbort::Fatal(e));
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
                // The prompt the user accepted named a file count and a size:
                // deliver exactly that, not a part of it.
                if files_seen != offer.file_count || recv_bytes != offer.total_bytes {
                    drop(w_tx);
                    let _ = writer_handle.await;
                    return Err(ReceiveAbort::Fatal(
                        "Sender sent less than it offered.".into(),
                    ));
                }
                let mut expected = [0u8; 32];
                expected.copy_from_slice(&data);
                let _ = w_tx.send(WriterCmd::VerifyAndFinish(expected)).await;
                drop(w_tx);
                match writer_handle.await {
                    Ok(Ok(())) => {
                        return Ok(Arrived {
                            top: top_entries,
                            files: seen_files,
                            dirs: seen_dirs,
                        })
                    }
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

/// Checks that a file's path matches what the accepted offer showed: a single
/// file must carry the offered name, a folder's files must sit inside that
/// folder, and an "N items" offer can't bring more than N top-level entries.
pub(crate) fn path_fits_offer(offer: &Offer, rel: &str, top_count: usize) -> Result<(), String> {
    let mismatch = || Err("Sender sent files that don't match the offer.".to_string());
    if !offer.is_dir {
        return if rel == offer.display_name && offer.file_count == 1 {
            Ok(())
        } else {
            mismatch()
        };
    }
    if let Some(root) = offer.display_name.strip_suffix('/') {
        return match rel.strip_prefix(root) {
            Some(rest) if rest.starts_with('/') && rest.len() > 1 => Ok(()),
            _ => mismatch(),
        };
    }
    let items = offer
        .display_name
        .strip_suffix(" items")
        .and_then(|n| n.parse::<usize>().ok());
    match items {
        Some(n) if top_count <= n => Ok(()),
        _ => mismatch(),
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
            WriterCmd::Folder(rel_str, rel_path) => {
                manifest_update_folder(&mut manifest, &rel_str);
                // Makes every folder above a file: here, one never made.
                ensure_safe_subdirs(&staging, &rel_path.join("inside"))?;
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
