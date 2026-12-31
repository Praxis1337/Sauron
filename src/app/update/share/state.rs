//! In-memory UI state for Cluster Share (discovery peers, staged items,
//! verified PIN cache, active transfers, and Home card status helpers).

use crate::app::room::Room;
use iced::widget::text_editor;
use sauron::{
    config::Config,
    share::{
        transfer::{default_save_dir, snippet_preview, vault_share_dir},
        PeerInfo, ShareCmd, TransferDirection, TransferState,
    },
};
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
    /// How many files of the folder weren't sent.
    pub left_out: usize,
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

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum SendPayload {
    Files(Vec<PathBuf>),
    Text(String),
}

#[derive(Clone, Debug)]
pub(in crate::app) struct ShareTransfer {
    pub id: u64,
    pub direction: TransferDirection,
    pub peer_host: String,
    /// Its address, when it's known: two posts can claim the same name.
    pub peer_ip: Option<std::net::IpAddr>,
    pub name: String,
    pub is_dir: bool,
    pub is_text: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    /// In the folder sent, but not sent.
    pub left_out: Vec<String>,
    pub state: TransferState,
}

pub(in crate::app) struct ShareState {
    pub cmd: Option<std::sync::Arc<tokio::sync::mpsc::UnboundedSender<ShareCmd>>>,
    /// Since when the service knows that the Share page is on screen, if it is.
    pub told_visible: Option<Instant>,
    pub local_host: String,
    pub local_user: String,
    pub receiving: bool,
    pub pin: String,
    pub pin_copied_at: Option<Instant>,
    pub save_dir: PathBuf,
    pub staged: Vec<StagedEntry>,
    pub text_mode: bool,
    /// The snippet typed, as sent. Change it with `set_text`.
    pub text_input: String,
    /// The same text in its field on the page.
    pub text_editor: text_editor::Content,
    pub copied_text: Option<(u64, Instant)>,
    /// The received texts copied so far, by transfer.
    pub texts_copied: HashSet<u64>,
    pub drag_hover: bool,
    pub peers: Vec<PeerInfo>,
    /// Picked posts, by address: two posts can claim the same name.
    pub selected_peers: BTreeSet<std::net::IpAddr>,
    pub last_refresh: Option<Instant>,
    pub add_host: String,
    /// Hostname or IP currently being probed via "Other cluster post".
    pub looking_host: Option<String>,
    /// Resolved IPv4/IPv6 address for `looking_host`, once DNS finishes.
    pub looking_ip: Option<std::net::IpAddr>,
    /// Why the last post looked for wasn't found.
    pub look_error: Option<String>,
    pub pin_target: Option<PeerInfo>,
    pub pin_input: String,
    pub pin_error: Option<String>,
    /// What the open code box sends, when that's fixed: a retry, or one of
    /// several posts. `None` for a single send, which sends what's in the
    /// composer when the code is entered.
    pub(super) pending_payload: Option<SendPayload>,
    /// Remaining unpaired peers in a multi-post send.
    pub(super) batch_queue: VecDeque<(PeerInfo, SendPayload)>,
    /// Verified 6-digit PINs per peer address for the current session: once a
    /// handshake succeeds, subsequent sends skip the PIN prompt until the
    /// peer stops receiving or rotates their code. Keyed by address, not by
    /// the announced name, so another machine claiming the same name can't
    /// pick up a saved code.
    pub verified_pins: HashMap<std::net::IpAddr, String>,
    /// Bytes and files auto-accepted since Receive was last turned on, so a
    /// paired post can't fill the disk with many offers just under the limit.
    pub(super) auto_accepted: (u64, u64),
    /// Address and PIN used for each in-flight outgoing transfer until verified.
    pub(super) pending_pins: HashMap<u64, (std::net::IpAddr, String)>,
    pub transfers: Vec<ShareTransfer>,
    pub choosing: bool,
    pub banner: Option<(String, bool)>,
    /// The banner that says a send waits for the other post, and which send.
    pub(super) waiting_banner: Option<(u64, String)>,
    /// Odd IDs (1, 3, 5, ...) for instant optimistic outgoing transfer rows.
    pub(super) next_send_id: u64,
    /// Outgoing transfer specs retained until done/cleared for 1-click Retry / Resume.
    pub(in crate::app) retry_specs: HashMap<u64, (PeerInfo, SendPayload)>,
    /// Where each offer taken goes, whatever is chosen meanwhile.
    pub(in crate::app) receiving_into: HashMap<u64, PathBuf>,
    /// What names an interrupted try of an offer.
    pub(super) resume_ids: HashMap<u64, [u8; 16]>,
    /// Outgoing transfers that made byte progress before failing (eligible for Resume label).
    pub(super) had_progress: HashSet<u64>,
    /// Incoming offer waiting for the user to unlock their Vault before accepting.
    pub pending_vault_accept: Option<u64>,
    /// Most recently finished transfer, shown briefly on Home with a smooth ✓ animation.
    pub last_done: Option<RecentShareDone>,
    /// The room on the page.
    pub room: Room,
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
            told_visible: None,
            local_host: sauron::share::discovery::local_hostname(),
            local_user: sauron::logins::own_user(),
            receiving: false,
            pin: String::new(),
            pin_copied_at: None,
            save_dir,
            staged: Vec::new(),
            text_mode: false,
            text_input: String::new(),
            text_editor: text_editor::Content::new(),
            copied_text: None,
            texts_copied: HashSet::new(),
            drag_hover: false,
            peers: Vec::new(),
            selected_peers: BTreeSet::new(),
            last_refresh: None,
            add_host: String::new(),
            looking_host: None,
            looking_ip: None,
            look_error: None,
            pin_target: None,
            pin_input: String::new(),
            pin_error: None,
            pending_payload: None,
            batch_queue: VecDeque::new(),
            verified_pins: HashMap::new(),
            pending_pins: HashMap::new(),
            auto_accepted: (0, 0),
            transfers: Vec::new(),
            choosing: false,
            banner: None,
            waiting_banner: None,
            next_send_id: 1,
            retry_specs: HashMap::new(),
            receiving_into: HashMap::new(),
            resume_ids: HashMap::new(),
            had_progress: HashSet::new(),
            pending_vault_accept: None,
            last_done: None,
            room: Room::new(),
        }
    }

    pub fn send_cmd(&self, cmd: ShareCmd) -> bool {
        if let Some(tx) = &self.cmd {
            tx.send(cmd).is_ok()
        } else {
            false
        }
    }

    pub fn set_text(&mut self, text: String) {
        self.text_editor = text_editor::Content::with_text(&text);
        self.text_input = text;
    }

    /// Takes an offer. Its row moves on once the service was told, unless the
    /// offer ended meanwhile (while the Vault was being unlocked, say).
    pub(super) fn accept_offer(&mut self, id: u64, save_dir: PathBuf, require_gocryptfs: bool) {
        self.receiving_into.insert(id, save_dir.clone());
        let told = self.send_cmd(ShareCmd::Accept {
            id,
            save_dir,
            require_gocryptfs,
        });
        let offer = self.transfers.iter_mut().find(|t| t.id == id);
        if let Some(t) = offer.filter(|t| told && t.state == TransferState::PendingAccept) {
            t.state = TransferState::Connecting;
        }
    }

    /// Whether `save_dir` has room for offer `id`, `spare` bytes over: less
    /// what's here of it already, and what others arriving there still need.
    /// The free bytes when it hasn't.
    pub(super) fn room_for(&self, id: u64, save_dir: &Path, spare: u64) -> Result<(), u64> {
        let Some(free) = sauron::share::transfer::free_space_bytes(save_dir) else {
            return Ok(());
        };
        let arriving = |t: &ShareTransfer| {
            let into = self.receiving_into.get(&t.id);
            !t.is_text
                && into.is_some_and(|d| d == save_dir)
                && matches!(
                    t.state,
                    TransferState::Connecting | TransferState::Active { .. }
                )
        };
        // What an interrupted one left here: counted until it says itself.
        // Of the same files sent twice, only the first goes on from it.
        let here = |id: u64| {
            let resumed = self.resume_ids.get(&id);
            let first = |t: &ShareTransfer| t.id < id && self.resume_ids.get(&t.id) == resumed;
            let taken = self.transfers.iter().any(|t| arriving(t) && first(t));
            let resumed = resumed.filter(|_| !taken);
            resumed.map_or(0, |rid| {
                sauron::share::transfer::received_before(save_dir, rid)
            })
        };
        let still = |t: &ShareTransfer| {
            let done = match t.state {
                TransferState::Active { done_bytes, .. } => done_bytes,
                _ => 0,
            };
            t.total_bytes.saturating_sub(done.max(here(t.id)))
        };
        let others: u64 = self
            .transfers
            .iter()
            .filter(|t| t.id != id && arriving(t))
            .map(still)
            .fold(0, u64::saturating_add);
        let free = free.saturating_sub(others);
        let had = here(id);
        let total = self.transfers.iter().find(|t| t.id == id);
        let needs = total.map_or(0, |t| t.total_bytes).saturating_sub(had);
        if free < needs.saturating_add(spare) {
            return Err(free);
        }
        Ok(())
    }

    /// Takes out of the composer what was just sent, and only that.
    pub(super) fn clear_draft(&mut self, sent: &SendPayload) {
        match sent {
            SendPayload::Files(_) => {
                self.staged.clear();
                // The text written before them, if any, is held again.
                self.text_mode = !self.text_input.trim().is_empty();
            }
            SendPayload::Text(_) => {
                self.set_text(String::new());
                // The files chosen before it, if any, are held again.
                self.text_mode = false;
            }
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

    /// The incoming offer waiting longest, for the island: a new one waits
    /// behind it, never takes its place under the pointer. One waiting for
    /// the Vault is asked about in Sauron's window already.
    pub fn first_offer(&self) -> Option<&ShareTransfer> {
        self.transfers.iter().rev().find(|t| {
            matches!(t.state, TransferState::PendingAccept)
                && self.pending_vault_accept != Some(t.id)
        })
    }

    /// The offer waiting longest for Accept / Decline: a new one never takes
    /// its place. Home and the page both show this one.
    pub fn pending_offer(&self) -> Option<&ShareTransfer> {
        self.transfers
            .iter()
            .rev()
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
    /// Others nearby only show a still badge, and Receive a still dot: either
    /// can be there all day, and would keep Home redrawing for good.
    pub fn home_animating(&self) -> bool {
        self.active_transfer().is_some()
            || self.pending_offer().is_some()
            || self
                .last_done
                .as_ref()
                .is_some_and(|d| d.at.elapsed() < Duration::from_millis(4200))
    }

    /// What still needs frames on the Home Share card with Reduce motion:
    /// the bars that can't tell how far along they are, and the time the
    /// Done label stays.
    pub fn home_waiting(&self) -> bool {
        self.active_transfer().is_some_and(|t| match t.state {
            TransferState::Active { .. } => t.total_bytes == 0,
            _ => true,
        }) || self
            .last_done
            .as_ref()
            .is_some_and(|d| d.at.elapsed() < Duration::from_millis(4200))
    }

    /// True while anything is being sent or received, or waits for an answer.
    pub fn is_transferring(&self) -> bool {
        self.transfers.iter().any(|t| {
            !matches!(
                t.state,
                TransferState::Done { .. } | TransferState::Failed(_) | TransferState::Cancelled
            )
        })
    }

    /// A text received and not copied yet: it's kept nowhere else.
    fn text_to_copy(&self, t: &ShareTransfer) -> bool {
        matches!(
            t.state,
            TransferState::Done {
                received_text: Some(_),
                ..
            }
        ) && !self.texts_copied.contains(&t.id)
    }

    /// Whether a restart would lose what can't be had again: a transfer
    /// cut off, or a text received and not copied.
    pub fn would_lose(&self) -> bool {
        self.is_transferring() || self.transfers.iter().any(|t| self.text_to_copy(t))
    }

    /// Whether a restart would take something away: a transfer, waiting to
    /// receive (with the code just given out), a chooser open, what's typed
    /// or staged to send, or a text received and not copied.
    pub fn in_use(&self) -> bool {
        self.is_transferring()
            || self.receiving
            || self.choosing
            || !self.staged.is_empty()
            || self.pin_target.is_some()
            || self.transfers.iter().any(|t| self.text_to_copy(t))
            || !self.text_input.trim().is_empty()
            || !self.add_host.trim().is_empty()
    }

    /// True when an outgoing Share send is reading from any folder in `folders`
    /// (or from a parent directory containing one of them).
    pub fn has_active_send_in(&self, folders: &[PathBuf]) -> bool {
        if folders.is_empty() {
            return false;
        }
        self.transfers.iter().any(|t| {
            t.direction == TransferDirection::Send
                && matches!(
                    t.state,
                    TransferState::Connecting
                        | TransferState::WaitingAccept
                        | TransferState::Active { .. }
                )
                && matches!(
                    self.retry_specs.get(&t.id),
                    Some((_, SendPayload::Files(paths)))
                        if paths.iter().any(|p| {
                            folders.iter().any(|f| p.starts_with(f) || f.starts_with(p))
                        })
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

    pub(super) fn current_payload(&self) -> Option<SendPayload> {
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

    /// Opens the code box for `peer`, empty, over any open now. `own` is
    /// what it sends, unless that's what's in the composer.
    pub(super) fn ask_code(&mut self, peer: PeerInfo, own: Option<SendPayload>) {
        self.pin_target = Some(peer);
        self.pending_payload = own;
        self.pin_input.clear();
        self.pin_error = None;
    }

    pub(super) fn close_code_box(&mut self) {
        self.pin_target = None;
        self.pending_payload = None;
        self.pin_input.clear();
        self.pin_error = None;
    }

    /// What the open code box sends, by name.
    pub fn asked_payload_name(&self) -> Option<String> {
        let payload = self.pending_payload.clone();
        Some(match payload.or_else(|| self.current_payload())? {
            SendPayload::Text(text) => snippet_preview(&text),
            SendPayload::Files(paths) if paths.len() == 1 => {
                paths[0].file_name()?.to_string_lossy().into_owned()
            }
            SendPayload::Files(paths) => format!("{} items", paths.len()),
        })
    }

    pub(super) fn summarize_payload(payload: &SendPayload) -> (String, bool, bool, u64, u64) {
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
