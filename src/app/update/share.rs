use super::super::{notify, off_runtime_result, App, Modal, Msg};
use beaucold::{
    config::Config,
    share::{
        crypto::normalize_pin,
        transfer::{
            default_save_dir, free_space_bytes, snippet_preview, vault_share_dir, MAX_TEXT_BYTES,
        },
        PeerInfo, ShareCmd, ShareEvent, TransferDirection, TransferState,
    },
    vault::{self, Mode},
};
use iced::Task;
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub(in crate::app) struct RecentShareDone {
    pub direction: TransferDirection,
    pub peer_host: String,
    pub name: String,
    pub total_bytes: u64,
    pub is_text: bool,
    pub saved_in_vault: bool,
    pub at: Instant,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct StagedEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
}

#[derive(Clone, Debug)]
pub(in crate::app) enum SendPayload {
    Files(Vec<PathBuf>),
    Text(String),
}

#[derive(Clone, Debug)]
pub(in crate::app) struct ShareTransfer {
    pub id: u64,
    pub direction: TransferDirection,
    pub peer_host: String,
    pub name: String,
    pub is_dir: bool,
    pub is_text: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub state: TransferState,
}

pub(in crate::app) struct ShareState {
    pub cmd: Option<std::sync::Arc<tokio::sync::mpsc::UnboundedSender<ShareCmd>>>,
    pub local_host: String,
    pub local_user: String,
    pub receiving: bool,
    pub pin: String,
    pub pin_copied_at: Option<Instant>,
    pub save_dir: PathBuf,
    pub staged: Vec<StagedEntry>,
    pub text_mode: bool,
    pub text_input: String,
    pub copied_text: Option<(u64, Instant)>,
    pub drag_hover: bool,
    pub peers: Vec<PeerInfo>,
    pub selected_peers: BTreeSet<String>,
    pub last_refresh: Option<Instant>,
    pub add_host: String,
    pub pin_target: Option<PeerInfo>,
    pub pin_input: String,
    pub pin_error: Option<String>,
    /// Payload tied to the currently open PIN prompt (single send, retry, or batch).
    pending_payload: Option<SendPayload>,
    /// Remaining unpaired peers in a multi-post send.
    batch_queue: VecDeque<(PeerInfo, SendPayload)>,
    /// Verified 6-digit PINs per peer host for the current session: once a
    /// handshake succeeds, subsequent sends skip the PIN prompt until the
    /// peer stops receiving or rotates their code.
    pub verified_pins: HashMap<String, String>,
    /// PIN used for each in-flight outgoing transfer until verified.
    pending_pins: HashMap<u64, String>,
    pub transfers: Vec<ShareTransfer>,
    pub choosing: bool,
    pub banner: Option<(String, bool)>,
    /// Odd IDs (1, 3, 5, ...) for instant optimistic outgoing transfer rows.
    next_send_id: u64,
    /// Outgoing transfer specs retained until done/cleared for 1-click Retry / Resume.
    retry_specs: HashMap<u64, (PeerInfo, SendPayload)>,
    /// Outgoing transfers that made byte progress before failing (eligible for Resume label).
    had_progress: HashSet<u64>,
    /// Incoming offer waiting for the user to unlock their Vault before accepting.
    pub pending_vault_accept: Option<u64>,
    /// Most recently finished transfer, shown briefly on Home with a smooth ✓ animation.
    pub last_done: Option<RecentShareDone>,
}

impl ShareState {
    pub fn new(home: &Path, cfg: &Config) -> Self {
        let save_dir = if cfg.share_encrypt_vault {
            vault_share_dir(home)
        } else {
            cfg.share_save_dir
                .clone()
                .unwrap_or_else(|| default_save_dir(home))
        };
        Self {
            cmd: None,
            local_host: beaucold::share::discovery::local_hostname(),
            local_user: beaucold::logins::own_user(),
            receiving: false,
            pin: String::new(),
            pin_copied_at: None,
            save_dir,
            staged: Vec::new(),
            text_mode: false,
            text_input: String::new(),
            copied_text: None,
            drag_hover: false,
            peers: Vec::new(),
            selected_peers: BTreeSet::new(),
            last_refresh: None,
            add_host: String::new(),
            pin_target: None,
            pin_input: String::new(),
            pin_error: None,
            pending_payload: None,
            batch_queue: VecDeque::new(),
            verified_pins: HashMap::new(),
            pending_pins: HashMap::new(),
            transfers: Vec::new(),
            choosing: false,
            banner: None,
            next_send_id: 1,
            retry_specs: HashMap::new(),
            had_progress: HashSet::new(),
            pending_vault_accept: None,
            last_done: None,
        }
    }

    pub fn send_cmd(&self, cmd: ShareCmd) -> bool {
        if let Some(tx) = &self.cmd {
            tx.send(cmd).is_ok()
        } else {
            false
        }
    }

    pub fn pending_offers(&self) -> usize {
        self.transfers
            .iter()
            .filter(|t| matches!(t.state, TransferState::PendingAccept))
            .count()
    }

    /// Most relevant in-flight transfer for the Home card (prefers actively
    /// streaming bytes over connecting/waiting states).
    pub fn active_transfer(&self) -> Option<&ShareTransfer> {
        self.transfers
            .iter()
            .find(|t| matches!(t.state, TransferState::Active { .. }))
            .or_else(|| {
                self.transfers.iter().find(|t| {
                    matches!(
                        t.state,
                        TransferState::Connecting | TransferState::WaitingAccept
                    )
                })
            })
    }

    /// Newest incoming offer waiting for Accept / Decline.
    pub fn pending_offer(&self) -> Option<&ShareTransfer> {
        self.transfers
            .iter()
            .find(|t| matches!(t.state, TransferState::PendingAccept))
    }

    /// Briefly retains the most recent finished transfer so Home can draw its
    /// completion checkmark and settled green rail without shifting layout.
    pub fn recent_done(&self) -> Option<&RecentShareDone> {
        self.last_done
            .as_ref()
            .filter(|d| d.at.elapsed() < Duration::from_secs(4))
    }

    /// Whether the Home Share card currently has a live animation running.
    pub fn home_animating(&self) -> bool {
        self.active_transfer().is_some()
            || self.pending_offer().is_some()
            || self.receiving
            || !self.peers.is_empty()
            || self
                .last_done
                .as_ref()
                .is_some_and(|d| d.at.elapsed() < Duration::from_millis(4200))
    }

    pub fn has_active_receive(&self) -> bool {
        self.transfers.iter().any(|t| {
            t.direction == TransferDirection::Receive
                && matches!(
                    t.state,
                    TransferState::Connecting | TransferState::Active { .. }
                )
        })
    }

    pub fn has_done(&self) -> bool {
        self.transfers.iter().any(|t| {
            matches!(
                t.state,
                TransferState::Done { .. } | TransferState::Failed(_) | TransferState::Cancelled
            )
        })
    }

    pub fn can_retry(&self, id: u64) -> bool {
        self.retry_specs.contains_key(&id)
    }

    pub fn is_resumable(&self, id: u64) -> bool {
        self.had_progress.contains(&id)
    }

    pub fn is_text_copied(&self, id: u64) -> bool {
        self.copied_text
            .is_some_and(|(copied_id, at)| copied_id == id && at.elapsed().as_secs_f32() < 1.8)
    }

    pub fn has_ready_payload(&self) -> bool {
        if self.text_mode {
            !self.text_input.trim().is_empty()
        } else {
            !self.staged.is_empty()
        }
    }

    /// Short live status label for a peer if an outgoing transfer to it is in flight.
    pub fn peer_sending_label(&self, peer_host: &str) -> Option<&'static str> {
        self.transfers
            .iter()
            .find(|t| t.direction == TransferDirection::Send && t.peer_host == peer_host)
            .and_then(|t| match t.state {
                TransferState::Connecting => Some("Verifying…"),
                TransferState::WaitingAccept => Some("Waiting…"),
                TransferState::Active { .. } => Some("Sending…"),
                _ => None,
            })
    }

    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        self.text_mode = false;
        for path in paths {
            if self.staged.iter().any(|s| s.path == path) {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                self.banner = Some((format!("Skipped symlink: {}", path.display()), true));
                continue;
            }
            let is_dir = meta.is_dir();
            if !is_dir && !meta.is_file() {
                continue;
            }
            let raw_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("item")
                .to_owned();
            let name = if is_dir {
                format!("{raw_name}/")
            } else {
                raw_name
            };
            let size = (!is_dir).then_some(meta.len());
            self.staged.push(StagedEntry {
                path,
                name,
                is_dir,
                size,
            });
        }
    }

    fn current_payload(&self) -> Option<SendPayload> {
        if self.text_mode {
            let trimmed = self.text_input.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(SendPayload::Text(self.text_input.clone()))
            }
        } else if self.staged.is_empty() {
            None
        } else {
            Some(SendPayload::Files(
                self.staged.iter().map(|s| s.path.clone()).collect(),
            ))
        }
    }

    fn summarize_payload(payload: &SendPayload) -> (String, bool, bool, u64, u64) {
        match payload {
            SendPayload::Text(text) => (snippet_preview(text), false, true, 1, text.len() as u64),
            SendPayload::Files(paths) => {
                if paths.len() == 1 {
                    let meta = std::fs::symlink_metadata(&paths[0]).ok();
                    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
                    let raw = paths[0]
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("item");
                    let name = if is_dir {
                        format!("{raw}/")
                    } else {
                        raw.to_owned()
                    };
                    let bytes = if is_dir {
                        0
                    } else {
                        meta.map_or(0, |m| m.len())
                    };
                    (name, is_dir, false, 1, bytes)
                } else {
                    let known: u64 = paths
                        .iter()
                        .filter_map(|p| std::fs::symlink_metadata(p).ok())
                        .filter(|m| m.is_file())
                        .map(|m| m.len())
                        .sum();
                    (
                        format!("{} items", paths.len()),
                        true,
                        false,
                        paths.len() as u64,
                        known,
                    )
                }
            }
        }
    }
}

impl App {
    /// True when BeauCold's Vault (`gocryptfs`) is set up and turned on, gating
    /// the Vault encryption setting for Cluster Share.
    pub(in crate::app) fn share_vault_enabled(&self) -> bool {
        self.has_encrypted_folders() && self.helper_ready
    }

    /// Return the Vault-managed mountpoint containing `dir`, if any.
    pub(in crate::app) fn vault_mount_for(&self, dir: &Path) -> Option<PathBuf> {
        self.c
            .encrypt_dirs
            .iter()
            .find(|m| dir.starts_with(m) && vault::managed(&self.p, m))
            .cloned()
    }

    /// Folder used when Vault encryption for Share is enabled: reuses a
    /// user-chosen Vault folder if set, otherwise `~/BeauCold-Share`.
    pub(in crate::app) fn share_vault_dir(&self) -> PathBuf {
        if let Some(custom) = &self.c.share_save_dir {
            if self.vault_mount_for(custom).is_some() {
                return custom.clone();
            }
        }
        vault_share_dir(&self.p.home_dir)
    }

    /// Active destination directory for received Share files.
    pub(in crate::app) fn share_effective_save_dir(&self) -> PathBuf {
        if self.c.share_encrypt_vault && self.share_vault_enabled() {
            self.share_vault_dir()
        } else {
            self.c
                .share_save_dir
                .clone()
                .unwrap_or_else(|| default_save_dir(&self.p.home_dir))
        }
    }

    /// True when the active Share save folder requires an unlocked Vault mount
    /// that is currently locked (or not yet mounted).
    pub(in crate::app) fn share_vault_locked(&self) -> bool {
        let dir = self.share_effective_save_dir();
        if self.c.share_encrypt_vault && self.share_vault_enabled() {
            let Some(mount) = self.vault_mount_for(&dir) else {
                return true;
            };
            !self.open_dirs.contains(&mount)
        } else if let Some(mount) = self.vault_mount_for(&dir) {
            !self.open_dirs.contains(&mount)
        } else {
            false
        }
    }

    /// True when received Share files are currently saving inside a Vault-managed
    /// `gocryptfs` folder.
    pub(in crate::app) fn share_uses_vault(&self) -> bool {
        let dir = self.share_effective_save_dir();
        (self.c.share_encrypt_vault && self.share_vault_enabled())
            || self.vault_mount_for(&dir).is_some()
    }

    pub(in crate::app) fn sync_share_save_dir(&mut self) {
        self.share.save_dir = self.share_effective_save_dir();
    }

    pub(super) fn handle_share(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::ShareService(tx) => {
                self.share.cmd = Some(tx);
                self.sync_share_save_dir();
                self.share
                    .send_cmd(ShareCmd::SetVisible(self.tab == beaucold::cli::Tab::Share));
                self.share
                    .send_cmd(ShareCmd::SetHideUser(self.c.share_hide_user));
                if self.share.receiving {
                    self.share.send_cmd(ShareCmd::SetReceiving(true));
                }
            }
            Msg::ShareEvent(ev) => match ev {
                ShareEvent::Ready {
                    local_host,
                    local_user,
                    pin,
                    ..
                } => {
                    self.share.local_host = local_host;
                    self.share.local_user = local_user;
                    self.share.pin = pin;
                }
                ShareEvent::PinChanged {
                    pin,
                    rotated_on_failed_attempts,
                } => {
                    self.share.pin = pin;
                    if rotated_on_failed_attempts {
                        self.share.banner = Some((
                            "Receive code rotated automatically after repeated wrong code attempts."
                                .into(),
                            true,
                        ));
                    }
                }
                ShareEvent::ReceiveAutoOff => {
                    self.share.receiving = false;
                    self.share.banner = Some((
                        "Receive turned off automatically after 15 minutes of inactivity.".into(),
                        false,
                    ));
                }
                ShareEvent::PeersUpdated(peers) => {
                    // Turning Receive OFF invalidates the peer's session PIN because
                    // turning Receive back ON generates a fresh code.
                    for p in &peers {
                        if !p.receiving {
                            self.share.verified_pins.remove(&p.host);
                            self.share.selected_peers.remove(&p.host);
                        }
                    }
                    self.share
                        .selected_peers
                        .retain(|host| peers.iter().any(|p| p.host == *host && p.receiving));
                    if let Some(target) = &self.share.pin_target {
                        if let Some(updated) = peers.iter().find(|p| p.ip == target.ip) {
                            if !updated.receiving {
                                self.share.pin_target = None;
                                self.share.pin_input.clear();
                                self.share.pin_error = None;
                                self.share.pending_payload = None;
                            } else {
                                self.share.pin_target = Some(updated.clone());
                            }
                        }
                    }
                    self.share.peers = peers;
                }
                ShareEvent::PeerLookupResult(res) => match res {
                    Ok(host) => {
                        self.share.banner =
                            Some((format!("Looking for BeauCold on {host}…"), false));
                    }
                    Err(e) => {
                        self.share.banner = Some((e, true));
                    }
                },
                ShareEvent::TransferStarted {
                    id,
                    direction,
                    peer_host,
                    name,
                    is_dir,
                    is_text,
                    file_count,
                    total_bytes,
                } => {
                    if let Some(existing) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                        existing.name = name;
                        existing.is_dir = is_dir;
                        existing.is_text = is_text;
                        existing.file_count = file_count;
                        existing.total_bytes = total_bytes;
                    } else {
                        self.share.transfers.insert(
                            0,
                            ShareTransfer {
                                id,
                                direction,
                                peer_host,
                                name,
                                is_dir,
                                is_text,
                                file_count,
                                total_bytes,
                                state: TransferState::Connecting,
                            },
                        );
                    }
                }
                ShareEvent::IncomingOffer {
                    id,
                    peer_host,
                    peer_ip: _,
                    name,
                    is_dir,
                    is_text,
                    file_count,
                    total_bytes,
                    paired,
                } => {
                    let kind = if is_text {
                        "a text snippet"
                    } else if is_dir {
                        "a folder"
                    } else {
                        "a file"
                    };
                    let summary = format!(
                        "{peer_host} wants to send you {kind}: {name} ({})",
                        beaucold::share::format_bytes(total_bytes)
                    );
                    self.share.transfers.insert(
                        0,
                        ShareTransfer {
                            id,
                            direction: TransferDirection::Receive,
                            peer_host,
                            name,
                            is_dir,
                            is_text,
                            file_count,
                            total_bytes,
                            state: TransferState::PendingAccept,
                        },
                    );
                    // Optional auto-accept for peers already accepted in this Receive session.
                    // Unattended auto-accept is bounded (<= 512 MiB and <= 500 files) so a
                    // paired post cannot silently exhaust your $HOME or /goinfre quota.
                    const MAX_AUTO_ACCEPT_BYTES: u64 = 512 * 1024 * 1024;
                    const MAX_AUTO_ACCEPT_FILES: u64 = 500;
                    if self.c.share_auto_accept && paired {
                        if is_text {
                            self.share.send_cmd(ShareCmd::Accept {
                                id,
                                save_dir: self.share_effective_save_dir(),
                                require_gocryptfs: false,
                            });
                            return Task::none();
                        }
                        self.sync_share_save_dir();
                        if self.share_vault_locked() {
                            self.share.banner = Some((
                                "Vault is locked — unlock your Vault to save incoming encrypted files."
                                    .into(),
                                true,
                            ));
                        } else if total_bytes <= MAX_AUTO_ACCEPT_BYTES
                            && file_count <= MAX_AUTO_ACCEPT_FILES
                        {
                            let save_dir = self.share.save_dir.clone();
                            let require_gocryptfs = self.share_uses_vault();
                            let headroom = if save_dir.starts_with(&self.p.home_dir) {
                                256 * 1024 * 1024
                            } else {
                                32 * 1024 * 1024
                            };
                            let enough_space = free_space_bytes(&save_dir)
                                .is_none_or(|avail| avail >= total_bytes.saturating_add(headroom));
                            if enough_space {
                                self.share.send_cmd(ShareCmd::Accept {
                                    id,
                                    save_dir,
                                    require_gocryptfs,
                                });
                                return Task::none();
                            }
                        }
                    }
                    if !self.focused {
                        return notify(vec![summary]);
                    }
                }
                ShareEvent::TransferState { id, state } => {
                    if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                        if matches!(state, TransferState::WaitingAccept) {
                            if let Some(pin) = self.share.pending_pins.remove(&id) {
                                self.share.verified_pins.insert(t.peer_host.clone(), pin);
                            }
                            self.share.banner = Some((
                                format!(
                                    "Code verified — waiting for {} to accept {}.",
                                    t.peer_host, t.name
                                ),
                                false,
                            ));
                        }
                        t.state = state;
                    }
                }
                ShareEvent::TransferProgress {
                    id,
                    done_bytes,
                    bytes_per_sec,
                } => {
                    if done_bytes > 0 {
                        self.share.had_progress.insert(id);
                    }
                    if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                        if let Some(pin) = self.share.pending_pins.remove(&id) {
                            self.share.verified_pins.insert(t.peer_host.clone(), pin);
                        }
                        if matches!(
                            t.state,
                            TransferState::Connecting | TransferState::WaitingAccept
                        ) {
                            self.share.banner = None;
                        }
                        t.state = TransferState::Active {
                            done_bytes,
                            bytes_per_sec,
                        };
                    }
                }
                ShareEvent::TransferDone {
                    id,
                    saved_to,
                    received_text,
                } => {
                    self.share.retry_specs.remove(&id);
                    self.share.had_progress.remove(&id);
                    let saved_path_in_vault = saved_to
                        .as_deref()
                        .is_some_and(|p| self.vault_mount_for(p).is_some());
                    let uses_vault = self.share_uses_vault();
                    if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                        if let Some(pin) = self.share.pending_pins.remove(&id) {
                            self.share.verified_pins.insert(t.peer_host.clone(), pin);
                        }
                        self.share.last_done = Some(RecentShareDone {
                            direction: t.direction,
                            peer_host: t.peer_host.clone(),
                            name: t.name.clone(),
                            total_bytes: t.total_bytes,
                            is_text: t.is_text,
                            saved_in_vault: saved_path_in_vault
                                || (t.direction == TransferDirection::Receive
                                    && !t.is_text
                                    && uses_vault),
                            at: Instant::now(),
                        });
                        t.state = TransferState::Done {
                            saved_to,
                            received_text,
                        };
                        self.share.banner = None;
                    }
                }
                ShareEvent::TransferFailed { id, error } => {
                    let retry_spec = self.share.retry_specs.get(&id).cloned();
                    self.share.pending_pins.remove(&id);
                    let peer_host = self
                        .share
                        .transfers
                        .iter_mut()
                        .find(|t| t.id == id)
                        .map(|t| {
                            t.state = TransferState::Failed(error.clone());
                            t.peer_host.clone()
                        });
                    if let Some(peer_host) = peer_host {
                        let wrong_code = error.contains("Wrong") || error.contains("code");
                        if wrong_code {
                            let was_verified =
                                self.share.verified_pins.remove(&peer_host).is_some();
                            if let Some((_, payload)) = retry_spec.clone() {
                                match payload {
                                    SendPayload::Files(paths) if self.share.staged.is_empty() => {
                                        self.share.add_paths(paths);
                                    }
                                    SendPayload::Text(text) if self.share.text_input.is_empty() => {
                                        self.share.text_mode = true;
                                        self.share.text_input = text;
                                    }
                                    _ => (),
                                }
                            }
                            if let Some(peer) = self
                                .share
                                .peers
                                .iter()
                                .find(|p| p.host == peer_host && p.receiving)
                                .cloned()
                            {
                                let prompt_msg = if was_verified {
                                    format!(
                                        "{peer_host} changed their code — enter the new 6-digit code."
                                    )
                                } else {
                                    error.clone()
                                };
                                self.share.pin_target = Some(peer);
                                self.share.pending_payload = retry_spec.map(|(_, p)| p);
                                self.share.pin_input.clear();
                                self.share.pin_error = Some(prompt_msg);
                            }
                        }
                    }
                    self.share.banner = Some((error, true));
                }
                ShareEvent::TransferCancelled { id } => {
                    self.share.pending_pins.remove(&id);
                    if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                        t.state = TransferState::Cancelled;
                    }
                }
            },
            Msg::ShareToggleReceive(on) => {
                self.share.receiving = on;
                self.flipped = Some(("share_receive".into(), Instant::now()));
                self.share.banner = None;
                self.sync_share_save_dir();
                self.share.send_cmd(ShareCmd::SetReceiving(on));
            }
            Msg::ShareRotatePin => {
                self.share.pin_copied_at = None;
                self.share.banner = None;
                self.share.send_cmd(ShareCmd::RotatePin);
            }
            Msg::ShareCopyPin => {
                if !self.share.pin.is_empty() {
                    self.share.pin_copied_at = Some(Instant::now());
                    return iced::clipboard::write(self.share.pin.clone());
                }
            }
            Msg::ShareCopyText(id) => {
                if let Some(text) = self.share.transfers.iter().find_map(|t| {
                    if t.id == id {
                        if let TransferState::Done {
                            received_text: Some(s),
                            ..
                        } = &t.state
                        {
                            return Some(s.clone());
                        }
                    }
                    None
                }) {
                    self.share.copied_text = Some((id, Instant::now()));
                    return iced::clipboard::write(text);
                }
            }
            Msg::ShareToggleTextMode(on) => {
                self.share.text_mode = on;
                self.share.banner = None;
            }
            Msg::ShareTextChanged(s) => {
                if s.len() <= MAX_TEXT_BYTES {
                    self.share.text_input = s;
                } else {
                    // Truncate cleanly on a UTF-8 char boundary.
                    let mut end = MAX_TEXT_BYTES;
                    while !s.is_char_boundary(end) {
                        end -= 1;
                    }
                    self.share.text_input = s[..end].to_owned();
                }
            }
            Msg::ShareChooseFiles => {
                if !self.share.choosing {
                    self.share.choosing = true;
                    let start = self.p.home_dir.clone();
                    return Task::perform(
                        off_runtime_result("choose share files", move || {
                            crate::picker::choose_files(&start)
                        }),
                        Msg::ShareFilesChosen,
                    );
                }
            }
            Msg::ShareChooseFolder => {
                if !self.share.choosing {
                    self.share.choosing = true;
                    let start = self.p.home_dir.clone();
                    return Task::perform(
                        off_runtime_result("choose share folder", move || {
                            crate::picker::choose_folder_titled(&start, "Choose a folder to send")
                                .map(|opt| opt.map(|p| vec![PathBuf::from(p)]))
                        }),
                        Msg::ShareFilesChosen,
                    );
                }
            }
            Msg::ShareFilesChosen(res) => {
                self.share.choosing = false;
                match res {
                    Ok(Some(paths)) => {
                        self.share.banner = None;
                        self.share.add_paths(paths);
                    }
                    Ok(None) => (),
                    Err(e) => self.share.banner = Some((e, true)),
                }
            }
            Msg::ShareRemoveStaged(i) => {
                if i < self.share.staged.len() {
                    self.share.staged.remove(i);
                    if self.share.staged.is_empty() && self.share.pending_payload.is_none() {
                        self.share.pin_target = None;
                        self.share.pin_input.clear();
                        self.share.pin_error = None;
                    }
                }
            }
            Msg::ShareClearStaged => {
                self.share.staged.clear();
                self.share.text_input.clear();
                self.share.pin_target = None;
                self.share.pending_payload = None;
                self.share.batch_queue.clear();
                self.share.pin_input.clear();
                self.share.pin_error = None;
            }
            Msg::ShareFileHovered(on) => {
                if self.tab == beaucold::cli::Tab::Share && self.modal.is_none() {
                    self.share.drag_hover = on;
                } else if !on {
                    self.share.drag_hover = false;
                }
            }
            Msg::ShareFileDropped(path) => {
                self.share.drag_hover = false;
                if self.tab == beaucold::cli::Tab::Share && self.modal.is_none() {
                    self.share.banner = None;
                    self.share.add_paths(vec![path]);
                }
            }
            Msg::ShareAddHostChanged(s) => {
                self.share.add_host = s;
            }
            Msg::ShareAddHostSubmit => {
                let host = self.share.add_host.trim().to_owned();
                if !host.is_empty() {
                    self.share.add_host.clear();
                    self.share.banner = None;
                    self.share.send_cmd(ShareCmd::AddPeerHost(host));
                }
            }
            Msg::ShareRefreshPeers => {
                let throttled = self
                    .share
                    .last_refresh
                    .is_some_and(|at| at.elapsed().as_millis() < 500);
                if !throttled {
                    self.share.last_refresh = Some(Instant::now());
                    self.share.send_cmd(ShareCmd::RefreshPeers);
                }
            }
            Msg::ShareTogglePeerSelect(host) => {
                if !self.share.selected_peers.remove(&host) {
                    self.share.selected_peers.insert(host);
                }
            }
            Msg::ShareClearPeerSelection => {
                self.share.selected_peers.clear();
            }
            Msg::ShareSendSelected => {
                let Some(payload) = self.share.current_payload() else {
                    self.share.banner = Some((
                        if self.share.text_mode {
                            "Type or paste text first, then send to the selected posts.".into()
                        } else {
                            "Drop or choose files or folders first, then send to the selected posts."
                                .into()
                        },
                        false,
                    ));
                    return Task::none();
                };
                let targets: Vec<PeerInfo> = self
                    .share
                    .peers
                    .iter()
                    .filter(|p| p.receiving && self.share.selected_peers.contains(&p.host))
                    .cloned()
                    .collect();
                if targets.is_empty() {
                    self.share.selected_peers.clear();
                    return Task::none();
                }

                // Reset staged drop zone / text composer once the multi-send starts.
                self.share.staged.clear();
                self.share.text_input.clear();
                self.share.selected_peers.clear();
                self.share.batch_queue.clear();

                let mut started = 0usize;
                for peer in targets {
                    if let Some(pin) = self.share.verified_pins.get(&peer.host).cloned() {
                        self.start_share_payload(peer, pin, payload.clone());
                        started += 1;
                    } else {
                        self.share.batch_queue.push_back((peer, payload.clone()));
                    }
                }
                self.advance_batch_pin_prompt();
                if started > 0 && self.share.pin_target.is_none() {
                    self.share.banner = Some((
                        format!(
                            "Sending to {started} paired post{}…",
                            if started == 1 { "" } else { "s" }
                        ),
                        false,
                    ));
                }
            }
            Msg::ShareAskSend(peer) => {
                let Some(payload) = self.share.current_payload() else {
                    self.share.banner = Some((
                        if self.share.text_mode {
                            "Type or paste text first, then click Send.".into()
                        } else {
                            "Drop or choose files or folders first, then click Send.".into()
                        },
                        false,
                    ));
                    return Task::none();
                };
                if let Some(pin) = self.share.verified_pins.get(&peer.host).cloned() {
                    self.share.staged.clear();
                    self.share.text_input.clear();
                    self.start_share_payload(peer, pin, payload);
                    return Task::none();
                }
                self.share.pin_input.clear();
                self.share.pin_error = None;
                self.share.pin_target = Some(peer);
                self.share.pending_payload = Some(payload);
                self.share.banner = None;
            }
            Msg::ShareRetry(id) => {
                let Some((saved_peer, payload)) = self.share.retry_specs.remove(&id) else {
                    return Task::none();
                };
                self.share.had_progress.remove(&id);
                // Prefer the freshest discovered PeerInfo for this host (updated IP/port).
                let peer = self
                    .share
                    .peers
                    .iter()
                    .find(|p| p.host == saved_peer.host)
                    .cloned()
                    .unwrap_or(saved_peer);
                self.share.transfers.retain(|t| t.id != id);
                if let Some(pin) = self.share.verified_pins.get(&peer.host).cloned() {
                    self.start_share_payload(peer, pin, payload);
                } else {
                    self.share.pin_target = Some(peer);
                    self.share.pending_payload = Some(payload);
                    self.share.pin_input.clear();
                    self.share.pin_error = None;
                    self.share.banner = None;
                }
            }
            Msg::SharePinChanged(s) => {
                self.share.pin_input = s
                    .chars()
                    .filter(|c| c.is_ascii_digit() || *c == ' ' || *c == '-')
                    .take(8)
                    .collect();
                self.share.pin_error = None;
            }
            Msg::SharePinCancel => {
                self.share.pin_target = None;
                self.share.pending_payload = None;
                self.share.pin_input.clear();
                self.share.pin_error = None;
                self.advance_batch_pin_prompt();
            }
            Msg::ShareConfirmSend => {
                let Some(peer) = self.share.pin_target.clone() else {
                    return Task::none();
                };
                let Some(pin) = normalize_pin(&self.share.pin_input) else {
                    self.share.pin_error =
                        Some(format!("Enter the 6-digit code shown on {}.", peer.host));
                    return Task::none();
                };
                let payload = match self
                    .share
                    .pending_payload
                    .take()
                    .or_else(|| self.share.current_payload())
                {
                    Some(p) => p,
                    None => {
                        self.share.pin_error =
                            Some("Add at least one file, folder, or text snippet first.".into());
                        return Task::none();
                    }
                };
                self.share.staged.clear();
                self.share.text_input.clear();
                self.share.pin_target = None;
                self.share.pin_input.clear();
                self.share.pin_error = None;
                self.start_share_payload(peer, pin, payload);
                self.advance_batch_pin_prompt();
            }
            Msg::ShareAccept(id) => {
                let is_text = self
                    .share
                    .transfers
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.is_text);
                self.sync_share_save_dir();
                let save_dir = self.share.save_dir.clone();
                if !is_text {
                    if self.share_vault_locked() {
                        self.share.pending_vault_accept = Some(id);
                        self.share.banner = Some((
                            "Unlock your Vault first so received files are saved encrypted.".into(),
                            true,
                        ));
                        self.open(Modal::Pass(Mode::Decrypt));
                        return Task::none();
                    }
                    if let Some(t) = self.share.transfers.iter().find(|t| t.id == id) {
                        if let Some(avail) = free_space_bytes(&save_dir) {
                            if avail < t.total_bytes.saturating_add(32 * 1024 * 1024) {
                                self.share.banner = Some((
                                    format!(
                                        "Only {} free in {} — pick a folder with more space first.",
                                        beaucold::share::format_bytes(avail),
                                        save_dir.display()
                                    ),
                                    true,
                                ));
                                return Task::none();
                            }
                        }
                    }
                }
                let require_gocryptfs = !is_text && self.share_uses_vault();
                self.share.banner = None;
                self.share.send_cmd(ShareCmd::Accept {
                    id,
                    save_dir,
                    require_gocryptfs,
                });
            }
            Msg::ShareDecline(id) => {
                if self.share.pending_vault_accept == Some(id) {
                    self.share.pending_vault_accept = None;
                }
                self.share.send_cmd(ShareCmd::Decline { id });
            }
            Msg::ShareCancel(id) => {
                if self.share.pending_vault_accept == Some(id) {
                    self.share.pending_vault_accept = None;
                }
                self.share.send_cmd(ShareCmd::Cancel { id });
            }
            Msg::ShareClearDone => {
                let mut cleared = Vec::new();
                self.share.transfers.retain(|t| {
                    let done = matches!(
                        t.state,
                        TransferState::Done { .. }
                            | TransferState::Failed(_)
                            | TransferState::Cancelled
                    );
                    if done {
                        cleared.push(t.id);
                    }
                    !done
                });
                for id in cleared {
                    self.share.retry_specs.remove(&id);
                    self.share.had_progress.remove(&id);
                }
                self.share.last_done = None;
            }
            Msg::ShareChooseSaveDir => {
                if !self.share.choosing {
                    self.share.choosing = true;
                    let start = self.share_effective_save_dir();
                    return Task::perform(
                        off_runtime_result("choose share save folder", move || {
                            crate::picker::choose_folder_titled(
                                &start,
                                "Choose where to save received files",
                            )
                        }),
                        Msg::ShareSaveDirChosen,
                    );
                }
            }
            Msg::ShareSaveDirChosen(res) => {
                self.share.choosing = false;
                match res {
                    Ok(Some(path)) => {
                        let chosen = PathBuf::from(path);
                        let inside_vault = self.vault_mount_for(&chosen).is_some();
                        self.c.share_save_dir = Some(chosen);
                        if self.share_vault_enabled() {
                            self.c.share_encrypt_vault = inside_vault;
                        }
                        self.sync_share_save_dir();
                        self.save();
                        self.share.banner = None;
                    }
                    Ok(None) => (),
                    Err(e) => self.share.banner = Some((e, true)),
                }
            }
            Msg::ShareToggleVaultEncrypt(on) => {
                if !self.share_vault_enabled() {
                    return Task::none();
                }
                self.flipped = Some(("share_vault_encrypt".into(), Instant::now()));
                if !on {
                    self.c.share_encrypt_vault = false;
                    self.sync_share_save_dir();
                    self.save();
                    return Task::none();
                }
                let target = self.share_vault_dir();
                if self.vault_mount_for(&target).is_some() {
                    self.c.share_encrypt_vault = true;
                    self.sync_share_save_dir();
                    self.save();
                    if self.share_vault_locked() {
                        self.notice =
                            "Vault encryption on for Share. Unlock your Vault to receive files."
                                .into();
                    }
                } else {
                    self.open(Modal::ShareVaultEnroll(target));
                }
            }
            Msg::ShareVaultEnrolled(path, result) => {
                self.busy = false;
                self.refresh_vault();
                let measure = self.refresh_browsers();
                match result {
                    Ok(outcome) => {
                        if !self.c.encrypt_dirs.contains(&path) {
                            self.c.encrypt_dirs.push(path);
                        }
                        self.c.share_encrypt_vault = true;
                        self.sync_share_save_dir();
                        self.save();
                        self.notice = if outcome.warnings.is_empty() {
                            "Received Share files will now be encrypted with Vault (gocryptfs)."
                                .into()
                        } else {
                            outcome.warnings.join(" | ")
                        };
                        self.next();
                    }
                    Err(e) => {
                        self.log("vault_error", &e);
                        self.error = e;
                    }
                }
                return measure;
            }
            Msg::ShareUnlockVault if !self.busy => {
                self.open(Modal::Pass(Mode::Decrypt));
            }
            _ => (),
        }
        Task::none()
    }

    fn advance_batch_pin_prompt(&mut self) {
        if self.share.pin_target.is_some() {
            return;
        }
        if let Some((peer, payload)) = self.share.batch_queue.pop_front() {
            self.share.pin_target = Some(peer);
            self.share.pending_payload = Some(payload);
            self.share.pin_input.clear();
            self.share.pin_error = None;
        }
    }

    fn start_share_payload(&mut self, peer: PeerInfo, pin: String, payload: SendPayload) {
        let id = self.share.next_send_id;
        self.share.next_send_id = self.share.next_send_id.wrapping_add(2);
        let (name, is_dir, is_text, file_count, total_bytes) =
            ShareState::summarize_payload(&payload);

        let sent_ok = match &payload {
            SendPayload::Files(paths) => self.share.send_cmd(ShareCmd::Send {
                id,
                peer: peer.clone(),
                pin: pin.clone(),
                paths: paths.clone(),
            }),
            SendPayload::Text(text) => self.share.send_cmd(ShareCmd::SendText {
                id,
                peer: peer.clone(),
                pin: pin.clone(),
                text: text.clone(),
            }),
        };

        if !sent_ok {
            self.share.pin_error =
                Some("Share service is still starting — try again in a second.".into());
            return;
        }

        self.share.retry_specs.insert(id, (peer.clone(), payload));
        self.share.pending_pins.insert(id, pin);
        self.share.banner = Some((
            format!("Connecting to {} and verifying code…", peer.host),
            false,
        ));
        self.share.transfers.insert(
            0,
            ShareTransfer {
                id,
                direction: TransferDirection::Send,
                peer_host: peer.host,
                name,
                is_dir,
                is_text,
                file_count,
                total_bytes,
                state: TransferState::Connecting,
            },
        );
    }
}
