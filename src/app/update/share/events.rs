//! Handlers for asynchronous `ShareEvent` notifications coming from the
//! background Cluster Share service.

use super::{RecentShareDone, ShareTransfer};
use crate::app::{notify, notify_told, notify_urgent, App, Msg};
use iced::Task;
use sauron::share::{
    crypto::is_wrong_code, discovery::PEER_TTL, left_out_text, PeerLookupStatus, ShareEvent,
    TransferDirection, TransferState,
};
use std::time::Instant;

impl App {
    pub(super) fn handle_share_event(&mut self, ev: ShareEvent) -> Task<Msg> {
        let ended = match &ev {
            ShareEvent::TransferDone { id, .. } | ShareEvent::TransferFailed { id, .. } => {
                Some(*id)
            }
            _ => None,
        };
        if let Some(t) = ended.and_then(|id| self.share.transfer(id)) {
            let arrived = t.direction == TransferDirection::Receive
                && matches!(ev, ShareEvent::TransferDone { .. });
            self.share.room.ended.insert(t.id, Instant::now());
            if arrived {
                self.share.room.flash();
            }
        }
        match ev {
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
                self.share.offers_end_here();
                self.share.auto_accepted = (0, 0);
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
                        self.share.verified_pins.remove(&p.ip);
                        self.share.selected_peers.remove(&p.ip);
                    }
                }
                self.share
                    .selected_peers
                    .retain(|ip| peers.iter().any(|p| p.ip == *ip && p.receiving));
                // Posts asked for a code, or next in line, that turned
                // Receive off or left: their send is dropped, and said so.
                let mut skipped = Vec::new();
                let mut unsent = Vec::new();
                // Posts in other clusters answer only while the page is on
                // screen: one missing after a look elsewhere may still come.
                let looked = self.share.told_visible;
                let looked = looked.is_some_and(|since| since.elapsed() > PEER_TTL);
                let now = |ip| peers.iter().find(|p| p.ip == ip);
                let stopped = |ip| now(ip).map_or(looked, |p| !p.receiving);
                if let Some(target) = &self.share.pin_target {
                    if !stopped(target.ip) {
                        if let Some(updated) = now(target.ip) {
                            self.share.pin_target = Some(updated.clone());
                        }
                    } else {
                        skipped.push(target.host.clone());
                        unsent.extend(self.share.pending_payload.take());
                        self.share.close_code_box();
                    }
                }
                self.share.batch_queue.retain(|(p, payload)| {
                    let stopped = stopped(p.ip);
                    if stopped {
                        skipped.push(p.host.clone());
                        unsent.push(payload.clone());
                    }
                    !stopped
                });
                self.share.peers = peers;
                if !unsent.is_empty() {
                    // Who's picked by now is for something else.
                    self.share.selected_peers.clear();
                }
                for payload in unsent {
                    self.share.give_back(payload);
                }
                if !skipped.is_empty() {
                    let posts = skipped.join(", ");
                    self.share.banner =
                        Some((format!("Not sent to {posts}: no longer receiving."), true));
                    self.advance_batch_pin_prompt();
                }
                if let Some(target) = self.share.looking_host.as_deref() {
                    let target_short = sauron::share::discovery::short_host(target);
                    let looking_ip = self.share.looking_ip;
                    let found = self.share.peers.iter().find(|p| {
                        p.host.eq_ignore_ascii_case(target_short)
                            || p.ip.to_string() == target
                            || looking_ip == Some(p.ip)
                    });
                    if let Some(ip) = found.map(|p| p.ip) {
                        self.share.found(ip);
                        self.share.looking_host = None;
                        self.share.looking_ip = None;
                        if self
                            .share
                            .banner
                            .as_ref()
                            .is_some_and(|(msg, is_err)| !is_err && msg.starts_with("Looking for "))
                        {
                            self.share.banner = None;
                        }
                    }
                }
            }
            ShareEvent::PeerLookup(status) => {
                match status {
                    PeerLookupStatus::Probing { host, ip } => {
                        let target_short = sauron::share::discovery::short_host(&host);
                        let already_found = self.share.peers.iter().any(|p| {
                            p.ip == ip
                                || p.host.eq_ignore_ascii_case(target_short)
                                || p.ip.to_string() == host
                        });
                        if already_found {
                            self.share.found(ip);
                            self.share.looking_host = None;
                            self.share.looking_ip = None;
                            if self.share.banner.as_ref().is_some_and(|(msg, is_err)| {
                                !is_err && msg.starts_with("Looking for ")
                            }) {
                                self.share.banner = None;
                            }
                        } else {
                            self.share.looking_host = Some(host.clone());
                            self.share.looking_ip = Some(ip);
                            self.share.banner =
                                Some((format!("Looking for Sauron on {host}…"), false));
                        }
                    }
                    PeerLookupStatus::Found { ip, .. } => {
                        self.share.found(ip);
                        self.share.looking_host = None;
                        self.share.looking_ip = None;
                        if self
                            .share
                            .banner
                            .as_ref()
                            .is_some_and(|(msg, is_err)| !is_err && msg.starts_with("Looking for "))
                        {
                            self.share.banner = None;
                        }
                    }
                    PeerLookupStatus::Failed(e) => {
                        self.share.looking_host = None;
                        self.share.looking_ip = None;
                        self.share.look_error = Some(e.clone());
                        self.share.banner = Some((e, true));
                    }
                }
            }
            ShareEvent::TransferStarted {
                id,
                direction,
                peer_host,
                name,
                is_dir,
                is_text,
                file_count,
                total_bytes,
                left_out,
            } => {
                if let Some(existing) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                    existing.name = name;
                    existing.is_dir = is_dir;
                    existing.is_text = is_text;
                    existing.file_count = file_count;
                    existing.total_bytes = total_bytes;
                    existing.left_out = left_out;
                } else {
                    self.share.transfers.insert(
                        0,
                        ShareTransfer {
                            id,
                            direction,
                            peer_host,
                            peer_ip: None,
                            name,
                            is_dir,
                            is_text,
                            file_count,
                            total_bytes,
                            left_out,
                            state: TransferState::Connecting,
                        },
                    );
                }
            }
            ShareEvent::IncomingOffer {
                id,
                peer_host,
                peer_ip,
                name,
                is_dir,
                is_text,
                file_count,
                total_bytes,
                resume_id,
                paired,
            } => {
                if let Some(resume_id) = resume_id {
                    self.share.resume_ids.insert(id, resume_id);
                }
                let kind = if is_text {
                    "a text snippet"
                } else if is_dir {
                    "a folder"
                } else {
                    "a file"
                };
                let summary = format!(
                    "{peer_host} wants to send you {kind}: {name} ({})",
                    sauron::share::format_bytes(total_bytes)
                );
                self.share.transfers.insert(
                    0,
                    ShareTransfer {
                        id,
                        direction: TransferDirection::Receive,
                        peer_host,
                        peer_ip: Some(peer_ip),
                        name,
                        is_dir,
                        is_text,
                        file_count,
                        total_bytes,
                        left_out: Vec::new(),
                        state: TransferState::PendingAccept,
                    },
                );
                // Optional auto-accept for peers already accepted in this Receive session.
                // Unattended auto-accept is bounded (<= 512 MiB and <= 500 files per
                // offer, 2 GiB and 2000 files per Receive session) so a paired post
                // cannot silently exhaust your $HOME or /goinfre quota.
                const MAX_AUTO_ACCEPT_BYTES: u64 = 512 * 1024 * 1024;
                const MAX_AUTO_ACCEPT_FILES: u64 = 500;
                const MAX_AUTO_ACCEPT_SESSION_BYTES: u64 = 2 * 1024 * 1024 * 1024;
                const MAX_AUTO_ACCEPT_SESSION_FILES: u64 = 2000;
                let (taken_bytes, taken_files) = self.share.auto_accepted;
                let within_session = taken_bytes.saturating_add(total_bytes)
                    <= MAX_AUTO_ACCEPT_SESSION_BYTES
                    && taken_files.saturating_add(file_count) <= MAX_AUTO_ACCEPT_SESSION_FILES;
                if self.c.share_auto_accept && paired {
                    if is_text {
                        let save_dir = self.share_effective_save_dir();
                        self.share.accept_offer(id, save_dir, false);
                        return Task::none();
                    }
                    self.sync_share_save_dir();
                    if self.share_vault_locked() {
                        self.share.banner = Some((self.share_vault_blocked_message().into(), true));
                    } else if total_bytes <= MAX_AUTO_ACCEPT_BYTES
                        && file_count <= MAX_AUTO_ACCEPT_FILES
                        && within_session
                    {
                        let save_dir = self.share.save_dir.clone();
                        let require_gocryptfs = self.share_uses_vault();
                        let headroom = if save_dir.starts_with(&self.p.home_dir) {
                            256 * 1024 * 1024
                        } else {
                            32 * 1024 * 1024
                        };
                        let enough_space = self.share.room_for(id, &save_dir, headroom).is_ok();
                        if enough_space {
                            self.share.auto_accepted = (
                                taken_bytes.saturating_add(total_bytes),
                                taken_files.saturating_add(file_count),
                            );
                            self.share.accept_offer(id, save_dir, require_gocryptfs);
                            return Task::none();
                        }
                    }
                }
                // The island asks while it can be seen; else a notification.
                if !self.focused && !self.island_takes_offers() {
                    // Behind an alert the island holds its banners back too.
                    if self.island_alerting() && self.c.desktop_clock.notifications {
                        return notify_urgent(vec![summary]);
                    }
                    return notify(vec![summary]);
                }
            }
            ShareEvent::TransferState { id, state } => {
                if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                    if matches!(state, TransferState::WaitingAccept) {
                        if let Some((ip, pin)) = self.share.pending_pins.remove(&id) {
                            self.share.verified_pins.insert(ip, pin);
                        }
                        let said = format!(
                            "Code verified — waiting for {} to accept {}.",
                            t.peer_host, t.name
                        );
                        self.share.waiting_banner = Some((id, said.clone()));
                        self.share.banner = Some((said, false));
                    }
                    t.state = state;
                    self.follow_transfer();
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
                    if let Some((ip, pin)) = self.share.pending_pins.remove(&id) {
                        self.share.verified_pins.insert(ip, pin);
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
                    self.follow_transfer();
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
                if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                    if let Some((ip, pin)) = self.share.pending_pins.remove(&id) {
                        self.share.verified_pins.insert(ip, pin);
                    }
                    self.share.last_done = Some(RecentShareDone {
                        direction: t.direction,
                        peer_host: t.peer_host.clone(),
                        name: t.name.clone(),
                        total_bytes: t.total_bytes,
                        is_text: t.is_text,
                        left_out: t.left_out.len(),
                        saved_in_vault: saved_path_in_vault,
                        at: Instant::now(),
                    });
                    t.state = TransferState::Done {
                        saved_to,
                        received_text,
                    };
                    self.share.banner = None;
                }
                return self.share_ended(id);
            }
            ShareEvent::TransferFailed { id, error } => {
                let retry_spec = self.share.retry_specs.get(&id).cloned();
                self.share.pending_pins.remove(&id);
                let failed = self.share.transfers.iter_mut().find(|t| t.id == id);
                if let Some(t) = failed {
                    t.state = TransferState::Failed(error.clone());
                    let wrong_code = is_wrong_code(&error);
                    if wrong_code {
                        let peer_ip = retry_spec.as_ref().map(|(p, _)| p.ip);
                        let was_verified = peer_ip
                            .is_some_and(|ip| self.share.verified_pins.remove(&ip).is_some());
                        // What's held or asked for now is left alone.
                        if self.share.pin_target.is_some() || self.share.has_ready_payload() {
                            self.share.banner = Some((error, true));
                            return self.share_ended(id);
                        }
                        if let Some((_, payload)) = retry_spec {
                            let peers = self.share.peers.iter();
                            let near = peers
                                .filter(|p| p.receiving)
                                .find(|p| Some(p.ip) == peer_ip)
                                .cloned();
                            if let Some(peer) = near {
                                // Asked again under your light, for them alone:
                                // whoever else is picked by now gets nothing.
                                // The card says why.
                                self.share.room.seen.insert(id);
                                self.share.ask_code(peer, Some(payload));
                                let said = if was_verified {
                                    "They have a new code. Ask for it."
                                } else {
                                    "That is not the code. Try again."
                                };
                                self.share.pin_error = Some(said.into());
                                self.share.banner = None;
                                return self.share_ended(id);
                            }
                            self.share.hold(payload);
                        }
                    }
                }
                self.share.banner = Some((error, true));
                return self.share_ended(id);
            }
            ShareEvent::TransferLeftOut { id, names } => {
                if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                    t.left_out.extend(names);
                }
            }
            ShareEvent::TransferCancelled { id } => {
                self.share.pending_pins.remove(&id);
                if let Some(t) = self.share.transfers.iter_mut().find(|t| t.id == id) {
                    // Nothing is on its way there any more.
                    let waited = matches!(
                        t.state,
                        TransferState::Connecting | TransferState::WaitingAccept
                    );
                    let own = self.share.waiting_banner.take_if(|(of, _)| *of == id);
                    if let Some((_, own)) = own.filter(|_| waited) {
                        self.share.banner.take_if(|(said, _)| *said == own);
                    }
                    let ended = matches!(
                        t.state,
                        TransferState::Done { .. }
                            | TransferState::Failed(_)
                            | TransferState::Cancelled
                    );
                    t.state = TransferState::Cancelled;
                    // Not from here: it doesn't just go.
                    let bad = self.share.banner.as_ref().is_some_and(|(_, bad)| *bad);
                    if !ended && !bad && !self.share.room.seen.contains(&id) {
                        self.share.banner = self.share.cancelled_text(id).map(|s| (s, false));
                    }
                }
            }
        }
        Task::none()
    }

    /// A transfer ended while Sauron's window wasn't in front: a
    /// notification says how. The island says it too when all went well, and
    /// then keeps this on its list only.
    fn share_ended(&mut self, id: u64) -> Task<Msg> {
        let told = self.transfer_moment(id);
        let said = self
            .share
            .transfers
            .iter()
            .find(|t| t.id == id)
            .filter(|_| !self.focused)
            .and_then(ended_text);
        notify_told(said.into_iter().collect(), told)
    }
}

/// How a transfer ended, in a line. None while it hasn't, or when someone
/// cancelled it.
pub(in crate::app) fn ended_text(t: &ShareTransfer) -> Option<String> {
    let (what, who) = (if t.is_text { "Text" } else { &t.name }, &t.peer_host);
    let sent = t.direction == TransferDirection::Send;
    match &t.state {
        TransferState::Done { .. } if sent => Some(match left_out_text(&t.left_out) {
            Some(left_out) => format!("{what} sent to {who}, but {left_out}."),
            None => format!("{what} sent to {who}."),
        }),
        TransferState::Done { .. } => Some(format!("{what} received from {who}.")),
        TransferState::Failed(e) if sent => Some(format!("{what} wasn't sent to {who}: {e}")),
        TransferState::Failed(e) => Some(format!("{what} from {who} wasn't received: {e}")),
        _ => None,
    }
}
