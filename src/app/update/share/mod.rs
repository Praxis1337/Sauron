//! Cluster Share UI message dispatch, staging, multi-post send, and PIN flows.
//!
//! - [`state`]: `ShareState`, `ShareTransfer`, and query helpers.
//! - [`events`]: background `ShareEvent` handlers.
//! - [`vault_link`]: Vault (`gocryptfs`) destination and enrollment integration.

mod events;
mod state;
mod vault_link;

#[cfg(test)]
pub(in crate::app) use events::ended_text;
pub(in crate::app) use state::{RecentShareDone, SendPayload, ShareState, ShareTransfer};

use crate::app::{off_runtime_result, App, Msg};
use iced::{
    widget::text_editor::{Action, Motion},
    Task,
};
use sauron::share::{
    crypto::normalize_pin,
    transfer::{free_space_bytes, MAX_TEXT_BYTES},
    PeerInfo, ShareCmd, TransferDirection, TransferState,
};
use std::{path::PathBuf, time::Instant};

impl App {
    pub(super) fn handle_share(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::ShareService(tx) => {
                self.share.cmd = Some(tx);
                self.sync_share_save_dir();
                // A new service counts the page as hidden until it's told.
                self.share.told_visible = None;
                self.share
                    .send_cmd(ShareCmd::SetHideUser(self.c.share_hide_user));
                if self.share.receiving {
                    self.share.send_cmd(ShareCmd::SetReceiving(true));
                }
            }
            Msg::ShareEvent(ev) => return self.handle_share_event(ev),
            Msg::ShareToggleReceive(on) => {
                self.share.receiving = on;
                self.share.auto_accepted = (0, 0);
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
                    self.share.texts_copied.insert(id);
                    return iced::clipboard::write(text);
                }
            }
            Msg::ShareToggleTextMode(on) => {
                self.share.text_mode = on;
                self.share.banner = None;
            }
            Msg::ShareTextEdit(action) => {
                let edited = action.is_edit();
                self.share.text_editor.perform(action);
                if edited {
                    let s = self.share.text_editor.text();
                    if s.len() <= MAX_TEXT_BYTES {
                        self.share.text_input = s;
                    } else {
                        // Truncate cleanly on a UTF-8 char boundary.
                        let mut end = MAX_TEXT_BYTES;
                        while !s.is_char_boundary(end) {
                            end -= 1;
                        }
                        self.share.set_text(s[..end].to_owned());
                        self.share
                            .text_editor
                            .perform(Action::Move(Motion::DocumentEnd));
                    }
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
                        self.advance_batch_pin_prompt();
                    }
                }
            }
            Msg::ShareClearStaged => {
                self.share.staged.clear();
                self.share.set_text(String::new());
                self.share.pin_target = None;
                self.share.pending_payload = None;
                self.share.batch_queue.clear();
                self.share.pin_input.clear();
                self.share.pin_error = None;
            }
            Msg::ShareFileHovered(on) => {
                let target = self.tab == sauron::cli::Tab::Share
                    || (self.tab == sauron::cli::Tab::Home && self.home_drop_target());
                if target && self.modal.is_none() {
                    self.share.drag_hover = on;
                } else if !on {
                    self.share.drag_hover = false;
                }
            }
            Msg::ShareFileDropped(path) => {
                self.share.drag_hover = false;
                // On Home, the large Share widget is a drop zone too: the
                // file goes to the Share tab, ready to send.
                let on_home = self.tab == sauron::cli::Tab::Home && self.home_drop_target();
                if (self.tab == sauron::cli::Tab::Share || on_home) && self.modal.is_none() {
                    if on_home {
                        let task = self.update(Msg::Tab(sauron::cli::Tab::Share));
                        self.share.banner = None;
                        self.share.add_paths(vec![path]);
                        return task;
                    }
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
                    self.share.looking_ip = None;
                    if self.share.send_cmd(ShareCmd::AddPeerHost(host.clone())) {
                        self.share.looking_host = Some(host.clone());
                        self.share.banner = Some((format!("Looking for Sauron on {host}…"), false));
                    } else {
                        self.share.looking_host = None;
                        self.share.banner = Some((
                            "Share service is still starting — try again in a second.".into(),
                            true,
                        ));
                    }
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
            Msg::ShareTogglePeerSelect(ip) => {
                if !self.share.selected_peers.remove(&ip) {
                    self.share.selected_peers.insert(ip);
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
                let mut targets: Vec<PeerInfo> = self
                    .share
                    .peers
                    .iter()
                    .filter(|p| p.receiving && self.share.selected_peers.contains(&p.ip))
                    .cloned()
                    .collect();
                if targets.is_empty() {
                    self.share.selected_peers.clear();
                    return Task::none();
                }

                // A code box open for the same files: its post is one of them.
                if self.share.pending_payload.is_none() {
                    if let Some(asked) = self.share.pin_target.take() {
                        targets.retain(|p| p.ip != asked.ip);
                        targets.insert(0, asked);
                    }
                }

                // Reset staged drop zone / text composer once the multi-send starts.
                self.share.staged.clear();
                self.share.set_text(String::new());
                self.share.selected_peers.clear();

                let mut started = 0usize;
                for peer in targets {
                    if let Some(pin) = self.share.verified_pins.get(&peer.ip).cloned() {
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
                if let Some(pin) = self.share.verified_pins.get(&peer.ip).cloned() {
                    self.share.staged.clear();
                    self.share.set_text(String::new());
                    self.start_share_payload(peer, pin, payload);
                    return Task::none();
                }
                self.put_batch_prompt_back();
                self.share.pin_input.clear();
                self.share.pin_error = None;
                self.share.pin_target = Some(peer);
                // Single sends follow the editable composer until the code is submitted.
                self.share.pending_payload = None;
                self.share.banner = None;
            }
            Msg::ShareRetry(id) => {
                let Some((saved_peer, payload)) = self.share.retry_specs.remove(&id) else {
                    return Task::none();
                };
                self.share.had_progress.remove(&id);
                // Prefer the freshest discovered PeerInfo for this post (updated
                // port). Match the address too: another machine could announce
                // the same name.
                let peer = self
                    .share
                    .peers
                    .iter()
                    .find(|p| p.host == saved_peer.host && p.ip == saved_peer.ip)
                    .cloned()
                    .unwrap_or(saved_peer);
                self.share.transfers.retain(|t| t.id != id);
                if let Some(pin) = self.share.verified_pins.get(&peer.ip).cloned() {
                    self.start_share_payload(peer, pin, payload);
                } else {
                    self.put_batch_prompt_back();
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
                self.share.set_text(String::new());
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
                        return self.unlock_share_vault();
                    }
                    if let Some(t) = self.share.transfers.iter().find(|t| t.id == id) {
                        if let Some(avail) = free_space_bytes(&save_dir) {
                            if avail < t.total_bytes.saturating_add(32 * 1024 * 1024) {
                                self.share.banner = Some((
                                    format!(
                                        "Only {} free in {} — pick a folder with more space first.",
                                        sauron::share::format_bytes(avail),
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
                self.share.accept_offer(id, save_dir, require_gocryptfs);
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
            Msg::ShareSaveDirChosen(res) => self.handle_share_save_dir_chosen(res),
            Msg::ShareToggleVaultEncrypt(on) => {
                return self.handle_share_toggle_vault_encrypt(on);
            }
            Msg::ShareVaultEnrolled(path, result) => {
                return self.handle_share_vault_enrolled(path, result);
            }
            Msg::ShareUnlockVault if !self.busy => {
                return self.unlock_share_vault();
            }
            _ => (),
        }
        Task::none()
    }

    /// Another code box is about to open: the one open now, with files of its
    /// own, comes back after it.
    fn put_batch_prompt_back(&mut self) {
        if let Some(payload) = self.share.pending_payload.take() {
            if let Some(peer) = self.share.pin_target.take() {
                self.share.batch_queue.push_front((peer, payload));
            }
        }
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
        self.share.pending_pins.insert(id, (peer.ip, pin));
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
                left_out: Vec::new(),
                state: TransferState::Connecting,
            },
        );
    }
}
