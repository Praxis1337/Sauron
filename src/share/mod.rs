//! Encrypted peer-to-peer file, folder, and text sharing across 42/1337 cluster posts.
//!
//! - Same-cluster posts are discovered automatically via UDP broadcast beacons
//!   (optional login username can be hidden via settings).
//! - Cross-cluster posts (on separate `/16` subnets) are added by hostname via
//!   campus DNS and probed directly over UDP unicast.
//! - Every transfer runs a zero-knowledge SPAKE2 handshake authenticated with
//!   the receiver's one-time 6-digit PIN before any offer metadata (filename or
//!   size) is transmitted, followed by chunked AES-256-GCM encryption.
//! - Per-IP exponential backoff prevents any single post from spamming wrong
//!   codes to force-rotate the receiver's PIN.

pub mod crypto;
pub mod discovery;
pub mod transfer;

#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
};
use zeroize::Zeroizing;

/// Default UDP discovery and TCP transfer port (well outside `net_watch` ports).
pub const DEFAULT_PORT: u16 = 41337;

const MAX_BAD_CODES_BEFORE_ROTATE: u32 = 5;
const MAX_BAD_CONTRIBUTION_PER_IP: u32 = 2;
const MAX_IP_BACKOFF_SECS: u64 = 60;
const MAX_PENDING_OFFERS: usize = 6;
const MAX_ACTIVE_RECEIVES: usize = 8;
const MAX_INFLIGHT_PER_IP: usize = 3;
/// Automatically turn Receive OFF after 15 minutes with no active/pending transfers.
pub const RECEIVE_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    pub host: String,
    pub user: String,
    pub ip: IpAddr,
    pub tcp_port: u16,
    /// `"same row"`, `"cluster 1"`, `"cluster 2"`, or `"local network"`.
    pub relation: String,
    pub receiving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    Send,
    Receive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferState {
    Connecting,
    WaitingAccept,
    PendingAccept,
    Active {
        done_bytes: u64,
        bytes_per_sec: u64,
    },
    Done {
        saved_to: Option<PathBuf>,
        received_text: Option<String>,
    },
    Failed(String),
    Cancelled,
}

/// What a send left out, in a few words: "2 left out: a.txt, b.txt".
pub fn left_out_text(names: &[String]) -> Option<String> {
    const SHOWN: usize = 3;
    let shown = names.get(..SHOWN).unwrap_or(names).join(", ");
    match names.len() {
        0 => None,
        n if n <= SHOWN => Some(format!("{n} left out: {shown}")),
        n => Some(format!("{n} left out: {shown} and {} more", n - SHOWN)),
    }
}

/// Commands sent from the UI into the background Share service.
#[derive(Debug)]
pub enum ShareCmd {
    /// Whether the Share page is on screen, its window not hidden (drives
    /// discovery beaconing even while Receive is OFF so you can see nearby
    /// posts).
    SetVisible(bool),
    /// Turn receiving ON/OFF. Turning ON binds the TCP listener and generates a
    /// fresh 6-digit PIN; turning OFF refuses all incoming connections.
    SetReceiving(bool),
    /// Hide this student's login username from discovery beacons/probes.
    SetHideUser(bool),
    /// Rotate the 6-digit receive PIN on demand.
    RotatePin,
    /// Resolve a post hostname (e.g. `"c1r6p2"`) via campus DNS and probe it.
    AddPeerHost(String),
    /// Actively re-scan network interfaces and broadcast a discovery probe so
    /// nearby and manual cross-cluster posts reply immediately.
    RefreshPeers,
    /// Start an encrypted file/folder send to `peer` using `pin`, with a UI-assigned `id`
    /// so the UI can display immediate feedback on the same frame Send is clicked.
    Send {
        id: u64,
        peer: PeerInfo,
        pin: String,
        paths: Vec<PathBuf>,
    },
    /// Send a UTF-8 text snippet over the encrypted channel (no temp files on disk).
    SendText {
        id: u64,
        peer: PeerInfo,
        pin: String,
        text: String,
    },
    /// Accept a pending incoming offer, saving files into `save_dir`.
    /// When `require_gocryptfs` is true, the receiver verifies `save_dir` is on an
    /// active `fuse.gocryptfs` mount before writing any bytes.
    Accept {
        id: u64,
        save_dir: PathBuf,
        require_gocryptfs: bool,
    },
    /// Decline a pending incoming offer.
    Decline { id: u64 },
    /// Cancel an active or pending transfer.
    Cancel { id: u64 },
}

/// Lifecycle updates for a manual cross-cluster post lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerLookupStatus {
    /// DNS/IP resolved and a unicast discovery probe was sent.
    Probing { host: String, ip: IpAddr },
    /// Peer replied (or was already known) for the lookup.
    Found { host: String, ip: IpAddr },
    /// Lookup failed (invalid target, DNS failure/timeout, self-post, or no reply).
    Failed(String),
}

/// Events emitted from the Share service back to the UI.
#[derive(Clone, Debug)]
pub enum ShareEvent {
    Ready {
        local_host: String,
        local_user: String,
        tcp_port: u16,
        pin: String,
    },
    PinChanged {
        pin: String,
        rotated_on_failed_attempts: bool,
    },
    /// Receive mode was turned off automatically after 15 minutes of inactivity.
    ReceiveAutoOff,
    PeersUpdated(Vec<PeerInfo>),
    PeerLookup(PeerLookupStatus),
    TransferStarted {
        id: u64,
        direction: TransferDirection,
        peer_host: String,
        name: String,
        is_dir: bool,
        is_text: bool,
        file_count: u64,
        total_bytes: u64,
        /// What a chosen folder has that isn't sent: files that can't be
        /// read, and links.
        left_out: Vec<String>,
    },
    /// More that isn't sent, known only once the other post answered.
    TransferLeftOut {
        id: u64,
        names: Vec<String>,
    },
    IncomingOffer {
        id: u64,
        peer_host: String,
        peer_ip: IpAddr,
        name: String,
        is_dir: bool,
        is_text: bool,
        file_count: u64,
        total_bytes: u64,
        /// Names the folder an interrupted try of it left (`received_before`).
        resume_id: Option<[u8; 16]>,
        /// True when this peer IP already had an offer accepted under the active PIN.
        paired: bool,
    },
    TransferState {
        id: u64,
        state: TransferState,
    },
    TransferProgress {
        id: u64,
        done_bytes: u64,
        bytes_per_sec: u64,
    },
    TransferDone {
        id: u64,
        saved_to: Option<PathBuf>,
        received_text: Option<String>,
    },
    TransferFailed {
        id: u64,
        error: String,
    },
    TransferCancelled {
        id: u64,
    },
}

/// Parse a 42/1337 post hostname like `c2r9p4` or `e1r4p7` into `(cluster, row, post)`.
pub fn parse_post_coords(host: &str) -> Option<(u32, u32, u32)> {
    let short = discovery::short_host(host).to_ascii_lowercase();
    let rest = short.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let (cluster_s, rest) = rest.split_once('r')?;
    let (row_s, post_s) = rest.split_once('p')?;
    Some((
        cluster_s.parse().ok()?,
        row_s.parse().ok()?,
        post_s.parse().ok()?,
    ))
}

/// Compute the friendly proximity label shown next to a peer hostname:
/// `"same row"` when cluster and row match, `"cluster N"` otherwise.
pub fn cluster_relation(local_host: &str, peer_host: &str) -> String {
    match (parse_post_coords(local_host), parse_post_coords(peer_host)) {
        (Some((lc, lr, _)), Some((pc, pr, _))) if lc == pc && lr == pr => "same row".into(),
        (_, Some((pc, _, _))) => format!("cluster {pc}"),
        _ => "local network".into(),
    }
}

/// Format a byte count cleanly (`14 MB`, `2.9 GB`, `840 KB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        if b >= 100.0 * MB {
            format!("{:.0} MB", b / MB)
        } else {
            format!("{:.1} MB", b / MB)
        }
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Format remaining transfer time (`about 20 s left`, `about 2 min left`).
pub fn format_eta(remaining_bytes: u64, bytes_per_sec: u64) -> String {
    if bytes_per_sec == 0 || remaining_bytes == 0 {
        return String::new();
    }
    let secs = (remaining_bytes / bytes_per_sec).max(1);
    if secs < 60 {
        format!("about {secs} s left")
    } else {
        let mins = secs.div_ceil(60);
        format!("about {mins} min left")
    }
}

/// Per-IP exponential backoff and bounded PIN-rotation limiter.
///
/// Prevents a single hostile post on the cluster from spamming wrong codes to
/// force-rotate the user's PIN continuously: each IP incurs progressive cooldown
/// (1s, 2s, 4s, ... up to 60s) and can contribute at most 2 failures toward the
/// 5-failure global PIN rotation threshold.
#[derive(Debug, Default)]
pub struct AuthLimiter {
    by_ip: HashMap<IpAddr, (u32, Instant)>,
    global_bad: u32,
}

impl AuthLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// True if `ip` is currently in backoff cooldown and should be dropped
    /// before spending CPU on SPAKE2.
    pub fn is_blocked(&mut self, ip: IpAddr, now: Instant) -> bool {
        // Prune stale entries so a long-lived session never leaks memory.
        if self.by_ip.len() > 128 {
            self.by_ip.retain(|_, (_, until)| *until > now);
        }
        self.by_ip.get(&ip).is_some_and(|(_, until)| now < *until)
    }

    /// Record a failed code attempt from `ip`. Returns `true` if the receiver
    /// should rotate its 6-digit PIN.
    pub fn record_bad_code(&mut self, ip: IpAddr, now: Instant) -> bool {
        let entry = self.by_ip.entry(ip).or_insert((0, now));
        entry.0 = entry.0.saturating_add(1);
        let shift = (entry.0 - 1).min(6);
        let backoff_secs = (1u64 << shift).min(MAX_IP_BACKOFF_SECS);
        entry.1 = now + Duration::from_secs(backoff_secs);

        if entry.0 <= MAX_BAD_CONTRIBUTION_PER_IP {
            self.global_bad = self.global_bad.saturating_add(1);
            if self.global_bad >= MAX_BAD_CODES_BEFORE_ROTATE {
                self.global_bad = 0;
                return true;
            }
        }
        false
    }

    /// Clear bad-attempt state for an IP after a successful handshake.
    pub fn record_success(&mut self, ip: IpAddr) {
        self.by_ip.remove(&ip);
        self.global_bad = 0;
    }

    /// Reset all counters (when Receive toggles or PIN rotates manually).
    pub fn reset(&mut self) {
        self.by_ip.clear();
        self.global_bad = 0;
    }
}

/// Shared state between the service loop and incoming connection handlers.
struct ReceiverGate {
    receiving: bool,
    pin: Zeroizing<String>,
    limiter: AuthLimiter,
    /// Sender IPs whose offer was explicitly accepted under the current Receive PIN.
    paired_senders: HashSet<IpAddr>,
    pending: HashMap<u64, (IpAddr, oneshot::Sender<transfer::OfferDecision>)>,
    cancels: HashMap<u64, Arc<AtomicBool>>,
    active_receives: usize,
    inflight_by_ip: HashMap<IpAddr, usize>,
    last_activity: Instant,
}

const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);
const PEER_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const BEACON_INTERVAL: Duration = Duration::from_secs(2);
/// The app hears about posts coming, going or changing this often at most,
/// however many announcements arrive.
const PEERS_EVERY: Duration = Duration::from_millis(250);

/// Start the background Share service (UDP discovery + TCP encrypted listener).
/// Returns a command channel and an event stream for the UI.
pub fn spawn_service(
    port: u16,
) -> (
    mpsc::UnboundedSender<ShareCmd>,
    mpsc::UnboundedReceiver<ShareEvent>,
) {
    spawn_service_with_timings(
        port,
        DNS_LOOKUP_TIMEOUT,
        PEER_PROBE_TIMEOUT,
        BEACON_INTERVAL,
    )
}

pub(crate) fn spawn_service_with_timings(
    port: u16,
    dns_timeout: Duration,
    probe_timeout: Duration,
    beacon_interval: Duration,
) -> (
    mpsc::UnboundedSender<ShareCmd>,
    mpsc::UnboundedReceiver<ShareEvent>,
) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    tokio::spawn(service_loop(
        port,
        dns_timeout,
        probe_timeout,
        beacon_interval,
        cmd_rx,
        ev_tx,
    ));
    (cmd_tx, ev_rx)
}

async fn service_loop(
    port: u16,
    dns_timeout: Duration,
    probe_timeout: Duration,
    beacon_interval: Duration,
    mut cmd_rx: mpsc::UnboundedReceiver<ShareCmd>,
    ev_tx: mpsc::UnboundedSender<ShareEvent>,
) {
    let local_host = discovery::local_hostname();
    let local_user = crate::logins::own_user();
    let (local_ips, mut broadcasts) = discovery::local_ipv4_and_broadcasts();
    let udp = discovery::bind_udp(port).ok();

    let tcp = match TcpListener::bind(("0.0.0.0", port)).await {
        Ok(l) => Some(l),
        Err(_) => TcpListener::bind(("0.0.0.0", 0)).await.ok(),
    };
    let tcp_port = tcp
        .as_ref()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
        .unwrap_or(port);

    let initial_pin = crypto::generate_pin();
    let gate = Arc::new(Mutex::new(ReceiverGate {
        receiving: false,
        pin: Zeroizing::new(initial_pin.clone()),
        limiter: AuthLimiter::new(),
        paired_senders: HashSet::new(),
        pending: HashMap::new(),
        cancels: HashMap::new(),
        active_receives: 0,
        inflight_by_ip: HashMap::new(),
        last_activity: Instant::now(),
    }));
    // Incoming transfers use even IDs (2, 4, 6, ...); outgoing transfers created
    // synchronously by the UI use odd IDs (1, 3, 5, ...), so IDs never collide.
    let next_id = Arc::new(AtomicU64::new(2));

    let _ = ev_tx.send(ShareEvent::Ready {
        local_host: local_host.clone(),
        local_user: local_user.clone(),
        tcp_port,
        pin: initial_pin,
    });

    // Spawn incoming TCP accept task when listener bound cleanly.
    if let Some(listener) = tcp {
        let gate_acc = Arc::clone(&gate);
        let id_acc = Arc::clone(&next_id);
        let ev_acc = ev_tx.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer_addr)) = listener.accept().await else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let peer_ip = peer_addr.ip();
                let (allowed, pin, id, cancel, paired) = {
                    let mut g = gate_acc.lock().unwrap_or_else(|e| e.into_inner());
                    let now = Instant::now();
                    let ip_inflight = g.inflight_by_ip.get(&peer_ip).copied().unwrap_or(0);
                    if !g.receiving
                        || g.pending.len() >= MAX_PENDING_OFFERS
                        || g.active_receives >= MAX_ACTIVE_RECEIVES
                        || ip_inflight >= MAX_INFLIGHT_PER_IP
                        || g.limiter.is_blocked(peer_ip, now)
                    {
                        (
                            false,
                            Zeroizing::default(),
                            0,
                            Arc::new(AtomicBool::new(false)),
                            false,
                        )
                    } else {
                        let id = id_acc.fetch_add(2, Ordering::Relaxed);
                        let cancel = Arc::new(AtomicBool::new(false));
                        g.cancels.insert(id, Arc::clone(&cancel));
                        g.active_receives += 1;
                        *g.inflight_by_ip.entry(peer_ip).or_insert(0) += 1;
                        let paired = g.paired_senders.contains(&peer_ip);
                        (true, g.pin.clone(), id, cancel, paired)
                    }
                };
                if !allowed {
                    drop(stream);
                    continue;
                }
                let gate_conn = Arc::clone(&gate_acc);
                let ev_conn = ev_acc.clone();
                tokio::spawn(async move {
                    let gate_bad = Arc::clone(&gate_conn);
                    let ev_bad = ev_conn.clone();
                    let gate_ok = Arc::clone(&gate_conn);
                    let gate_reg = Arc::clone(&gate_conn);
                    // Only a peer that knew the PIN keeps Receive awake: failed
                    // or silent connections must not hold it open forever.
                    let verified = Arc::new(AtomicBool::new(false));
                    let verified_ok = Arc::clone(&verified);
                    transfer::run_receiver(
                        id,
                        peer_ip,
                        paired,
                        stream,
                        (*pin).clone(),
                        cancel,
                        move || {
                            let mut g = gate_bad.lock().unwrap_or_else(|e| e.into_inner());
                            if g.limiter.record_bad_code(peer_ip, Instant::now()) {
                                g.pin = Zeroizing::new(crypto::generate_pin());
                                g.paired_senders.clear();
                                let _ = ev_bad.send(ShareEvent::PinChanged {
                                    pin: (*g.pin).clone(),
                                    rotated_on_failed_attempts: true,
                                });
                            }
                        },
                        move || {
                            verified_ok.store(true, Ordering::Relaxed);
                            let mut g = gate_ok.lock().unwrap_or_else(|e| e.into_inner());
                            g.limiter.record_success(peer_ip);
                            g.last_activity = Instant::now();
                        },
                        move |offer_id, tx| {
                            let mut g = gate_reg.lock().unwrap_or_else(|e| e.into_inner());
                            // Receive may have been turned off during the handshake.
                            if !g.receiving {
                                return false;
                            }
                            g.last_activity = Instant::now();
                            g.pending.insert(offer_id, (peer_ip, tx));
                            true
                        },
                        ev_conn,
                    )
                    .await;
                    let mut g = gate_conn.lock().unwrap_or_else(|e| e.into_inner());
                    g.pending.remove(&id);
                    g.cancels.remove(&id);
                    g.active_receives = g.active_receives.saturating_sub(1);
                    if let Some(cnt) = g.inflight_by_ip.get_mut(&peer_ip) {
                        *cnt = cnt.saturating_sub(1);
                        if *cnt == 0 {
                            g.inflight_by_ip.remove(&peer_ip);
                        }
                    }
                    if verified.load(Ordering::Relaxed) {
                        g.last_activity = Instant::now();
                    }
                });
            }
        });
    }

    let mut peers = discovery::PeerTable::new(local_host.clone(), local_ips);
    let mut visible = false;
    let mut hide_user = false;
    let mut beacon_tick = tokio::time::interval(beacon_interval);
    let mut peers_changed = false;
    let mut peers_told = Instant::now()
        .checked_sub(PEERS_EVERY)
        .unwrap_or_else(Instant::now);
    let mut udp_buf = [0u8; 256];
    let (lookup_tx, mut lookup_rx) =
        mpsc::unbounded_channel::<(u64, String, Result<SocketAddr, String>)>();
    let mut lookup_seq: u64 = 0;
    let mut pending_lookups: HashMap<IpAddr, (u64, String, Instant)> = HashMap::new();

    loop {
        let announced_user = if hide_user { "" } else { local_user.as_str() };
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    ShareCmd::SetVisible(v) => {
                        visible = v;
                        if visible {
                            let receiving = gate.lock().unwrap_or_else(|e| e.into_inner()).receiving;
                            send_beacons(udp.as_ref(), &broadcasts, port, &local_host, announced_user, tcp_port, receiving, &peers).await;
                        }
                    }
                    ShareCmd::SetHideUser(hide) => {
                        hide_user = hide;
                        let user_now = if hide_user { "" } else { local_user.as_str() };
                        let receiving = gate.lock().unwrap_or_else(|e| e.into_inner()).receiving;
                        if visible || receiving {
                            send_beacons(udp.as_ref(), &broadcasts, port, &local_host, user_now, tcp_port, receiving, &peers).await;
                        }
                    }
                    ShareCmd::SetReceiving(on) => {
                        let new_pin = {
                            let mut g = gate.lock().unwrap_or_else(|e| e.into_inner());
                            g.receiving = on;
                            g.paired_senders.clear();
                            g.limiter.reset();
                            g.last_activity = Instant::now();
                            if on {
                                g.pin = Zeroizing::new(crypto::generate_pin());
                                Some((*g.pin).clone())
                            } else {
                                for (_, (_, tx)) in g.pending.drain() {
                                    let _ = tx.send(transfer::OfferDecision::Decline);
                                }
                                None
                            }
                        };
                        if let Some(pin) = new_pin {
                            let _ = ev_tx.send(ShareEvent::PinChanged {
                                pin,
                                rotated_on_failed_attempts: false,
                            });
                        }
                        send_beacons(udp.as_ref(), &broadcasts, port, &local_host, announced_user, tcp_port, on, &peers).await;
                    }
                    ShareCmd::RotatePin => {
                        let pin = {
                            let mut g = gate.lock().unwrap_or_else(|e| e.into_inner());
                            g.limiter.reset();
                            g.paired_senders.clear();
                            g.last_activity = Instant::now();
                            g.pin = Zeroizing::new(crypto::generate_pin());
                            (*g.pin).clone()
                        };
                        let _ = ev_tx.send(ShareEvent::PinChanged {
                            pin,
                            rotated_on_failed_attempts: false,
                        });
                    }
                    ShareCmd::RefreshPeers => {
                        let (fresh_locals, fresh_bcasts) = discovery::local_ipv4_and_broadcasts();
                        peers.update_local_ips(fresh_locals);
                        broadcasts = fresh_bcasts;
                        let receiving = gate.lock().unwrap_or_else(|e| e.into_inner()).receiving;
                        if let Some(sock) = udp.as_ref() {
                            let probe = discovery::encode_probe(
                                &local_host,
                                announced_user,
                                tcp_port,
                                receiving,
                            );
                            for &bcast in &broadcasts {
                                let _ = sock
                                    .send_to(&probe, SocketAddr::new(IpAddr::V4(bcast), port))
                                    .await;
                            }
                            for target in peers.manual_targets(port) {
                                let _ = sock.send_to(&probe, target).await;
                            }
                        }
                        if peers.expire(Instant::now()) {
                            let _ = ev_tx.send(ShareEvent::PeersUpdated(peers.sorted()));
                        }
                    }
                    ShareCmd::AddPeerHost(raw) => {
                        lookup_seq = lookup_seq.wrapping_add(1);
                        let seq = lookup_seq;
                        if udp.is_none() {
                            let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Failed(
                                "Network discovery is unavailable on this post.".into(),
                            )));
                            continue;
                        }
                        let Some((query_host, display_host)) =
                            discovery::normalize_manual_target(&raw)
                        else {
                            let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Failed(
                                format!(
                                    "Enter a valid post name or IPv4 address (got \"{}\").",
                                    raw.trim()
                                ),
                            )));
                            continue;
                        };
                        if display_host.eq_ignore_ascii_case(&local_host) {
                            let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Failed(
                                format!("That's this post ({local_host})."),
                            )));
                            continue;
                        }
                        let tx = lookup_tx.clone();
                        tokio::spawn(async move {
                            let resolved = if let Ok(v4) = query_host.parse::<std::net::Ipv4Addr>()
                            {
                                Ok(SocketAddr::new(IpAddr::V4(v4), port))
                            } else {
                                match tokio::time::timeout(
                                    dns_timeout,
                                    tokio::net::lookup_host((query_host.as_str(), port)),
                                )
                                .await
                                {
                                    Ok(Ok(mut addrs)) => addrs.find(|a| a.is_ipv4()).ok_or_else(|| {
                                        format!("Could not find IPv4 address for {display_host}.")
                                    }),
                                    Ok(Err(_)) => {
                                        Err(format!("Could not resolve post \"{display_host}\"."))
                                    }
                                    Err(_) => {
                                        Err(format!("Timed out resolving post \"{display_host}\"."))
                                    }
                                }
                            };
                            let _ = tx.send((seq, display_host, resolved));
                        });
                    }
                    ShareCmd::Send {
                        id,
                        peer,
                        pin,
                        paths,
                    } => {
                        let cancel = Arc::new(AtomicBool::new(false));
                        gate.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .cancels
                            .insert(id, Arc::clone(&cancel));
                        let addr = SocketAddr::new(peer.ip, peer.tcp_port);
                        let local = local_host.clone();
                        let ev_send = ev_tx.clone();
                        let gate_done = Arc::clone(&gate);
                        tokio::spawn(async move {
                            transfer::run_sender(
                                id, local, peer.host, addr, pin, paths, cancel, ev_send,
                            )
                            .await;
                            gate_done
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .cancels
                                .remove(&id);
                        });
                    }
                    ShareCmd::SendText {
                        id,
                        peer,
                        pin,
                        text,
                    } => {
                        let cancel = Arc::new(AtomicBool::new(false));
                        gate.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .cancels
                            .insert(id, Arc::clone(&cancel));
                        let addr = SocketAddr::new(peer.ip, peer.tcp_port);
                        let local = local_host.clone();
                        let ev_send = ev_tx.clone();
                        let gate_done = Arc::clone(&gate);
                        tokio::spawn(async move {
                            transfer::run_sender_text(
                                id, local, peer.host, addr, pin, text, cancel, ev_send,
                            )
                            .await;
                            gate_done
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .cancels
                                .remove(&id);
                        });
                    }
                    ShareCmd::Accept {
                        id,
                        save_dir,
                        require_gocryptfs,
                    } => {
                        let entry = {
                            let mut g = gate.lock().unwrap_or_else(|e| e.into_inner());
                            g.last_activity = Instant::now();
                            let removed = g.pending.remove(&id);
                            if let Some((ip, _)) = &removed {
                                g.paired_senders.insert(*ip);
                            }
                            removed
                        };
                        if let Some((_, tx)) = entry {
                            let _ = tx.send(transfer::OfferDecision::Accept {
                                save_dir,
                                require_gocryptfs,
                            });
                        }
                    }
                    ShareCmd::Decline { id } => {
                        let entry = {
                            let mut g = gate.lock().unwrap_or_else(|e| e.into_inner());
                            g.last_activity = Instant::now();
                            g.pending.remove(&id)
                        };
                        if let Some((_, tx)) = entry {
                            let _ = tx.send(transfer::OfferDecision::Decline);
                        }
                    }
                    ShareCmd::Cancel { id } => {
                        let (pending_tx, cancel) = {
                            let mut g = gate.lock().unwrap_or_else(|e| e.into_inner());
                            (
                                g.pending.remove(&id).map(|(_, tx)| tx),
                                g.cancels.get(&id).cloned(),
                            )
                        };
                        if let Some(tx) = pending_tx {
                            let _ = tx.send(transfer::OfferDecision::Decline);
                        }
                        if let Some(flag) = cancel {
                            flag.store(true, Ordering::Relaxed);
                        }
                    }
                }
            }
            Some((seq, host, res)) = lookup_rx.recv() => {
                if seq != lookup_seq {
                    continue;
                }
                match res {
                    Ok(addr) => {
                        if peers.is_self(addr.ip(), &host) {
                            let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Failed(
                                format!("That's this post ({local_host})."),
                            )));
                        } else {
                            peers.add_manual(host.clone(), addr.ip());
                            if let Some(sock) = udp.as_ref() {
                                let receiving =
                                    gate.lock().unwrap_or_else(|e| e.into_inner()).receiving;
                                let probe = discovery::encode_probe(
                                    &local_host,
                                    announced_user,
                                    tcp_port,
                                    receiving,
                                );
                                let _ = sock.send_to(&probe, addr).await;
                            }
                            if peers.has_peer_ip(addr.ip()) {
                                let _ = ev_tx.send(ShareEvent::PeersUpdated(peers.sorted()));
                                let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Found {
                                    host,
                                    ip: addr.ip(),
                                }));
                            } else {
                                pending_lookups.insert(addr.ip(), (seq, host.clone(), Instant::now()));
                                let _ = ev_tx.send(ShareEvent::PeerLookup(
                                    PeerLookupStatus::Probing {
                                        host,
                                        ip: addr.ip(),
                                    },
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Failed(e)));
                    }
                }
            }
            // What changed since the last list, told once it's due.
            _ = tokio::time::sleep(PEERS_EVERY.saturating_sub(peers_told.elapsed())), if peers_changed => {
                peers_changed = false;
                peers_told = Instant::now();
                let _ = ev_tx.send(ShareEvent::PeersUpdated(peers.sorted()));
            }
            _ = beacon_tick.tick() => {
                let (receiving, auto_turned_off) = {
                    let mut g = gate.lock().unwrap_or_else(|e| e.into_inner());
                    if g.receiving
                        && g.pending.is_empty()
                        && g.active_receives == 0
                        && g.last_activity.elapsed() >= RECEIVE_IDLE_TIMEOUT
                    {
                        g.receiving = false;
                        g.paired_senders.clear();
                        g.limiter.reset();
                        (false, true)
                    } else {
                        (g.receiving, false)
                    }
                };
                if auto_turned_off {
                    let _ = ev_tx.send(ShareEvent::ReceiveAutoOff);
                    send_beacons(udp.as_ref(), &broadcasts, port, &local_host, announced_user, tcp_port, false, &peers).await;
                } else if visible || receiving {
                    send_beacons(udp.as_ref(), &broadcasts, port, &local_host, announced_user, tcp_port, receiving, &peers).await;
                } else if !pending_lookups.is_empty() {
                    if let Some(sock) = udp.as_ref() {
                        let probe = discovery::encode_probe(
                            &local_host,
                            announced_user,
                            tcp_port,
                            receiving,
                        );
                        for &ip in pending_lookups.keys() {
                            let _ = sock.send_to(&probe, SocketAddr::new(ip, port)).await;
                        }
                    }
                }
                let now = Instant::now();
                let mut timed_out = Vec::new();
                pending_lookups.retain(|&ip, (seq, host, started)| {
                    if now.duration_since(*started) >= probe_timeout {
                        timed_out.push((ip, *seq, host.clone()));
                        false
                    } else {
                        true
                    }
                });
                for (ip, seq, host) in timed_out {
                    peers.remove_manual_by_ip(ip);
                    if seq == lookup_seq {
                        let _ = ev_tx.send(ShareEvent::PeerLookup(PeerLookupStatus::Failed(
                            format!(
                                "No response from {host} — make sure Sauron is open on that post."
                            ),
                        )));
                    }
                }
                if peers.expire(now) {
                    let _ = ev_tx.send(ShareEvent::PeersUpdated(peers.sorted()));
                }
            }
            recv = async {
                match udp.as_ref() {
                    Some(sock) => sock.recv_from(&mut udp_buf).await,
                    None => std::future::pending().await,
                }
            } => {
                if let Ok((n, src)) = recv {
                    if !discovery::is_plausible_peer_source(src) {
                        continue;
                    }
                    if let Some(pkt) = discovery::parse_packet(&udp_buf[..n]) {
                        let receiving = gate.lock().unwrap_or_else(|e| e.into_inner()).receiving;
                        // A hidden post answers nobody: replying to probes would
                        // tell anyone on the network that Sauron runs here.
                        if pkt.is_probe && (visible || receiving) && !peers.is_self(src.ip(), &pkt.host) {
                            if let Some(sock) = udp.as_ref() {
                                let reply = discovery::encode_beacon(&local_host, announced_user, tcp_port, receiving);
                                let _ = sock.send_to(&reply, src).await;
                            }
                        }
                        let matched_lookup = pending_lookups.remove(&src.ip());
                        peers_changed |= peers.record(src.ip(), pkt, Instant::now());
                        if matched_lookup.is_some() || peers_changed && peers_told.elapsed() >= PEERS_EVERY {
                            peers_changed = false;
                            peers_told = Instant::now();
                            let _ = ev_tx.send(ShareEvent::PeersUpdated(peers.sorted()));
                        }
                        if let Some((seq, host, _)) = matched_lookup {
                            if seq == lookup_seq {
                                let _ = ev_tx.send(ShareEvent::PeerLookup(
                                    PeerLookupStatus::Found {
                                        host,
                                        ip: src.ip(),
                                    },
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_beacons(
    udp: Option<&tokio::net::UdpSocket>,
    broadcasts: &[std::net::Ipv4Addr],
    port: u16,
    local_host: &str,
    local_user: &str,
    tcp_port: u16,
    receiving: bool,
    peers: &discovery::PeerTable,
) {
    let Some(sock) = udp else { return };
    let beacon = discovery::encode_beacon(local_host, local_user, tcp_port, receiving);
    for &bcast in broadcasts {
        let _ = sock
            .send_to(&beacon, SocketAddr::new(IpAddr::V4(bcast), port))
            .await;
    }
    let probe = discovery::encode_probe(local_host, local_user, tcp_port, receiving);
    for target in peers.manual_targets(port) {
        let _ = sock.send_to(&probe, target).await;
    }
}
