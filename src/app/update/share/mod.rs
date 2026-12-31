//! Cluster Share UI message dispatch, staging, multi-post send, and PIN flows.
//!
//! - [`room`]: the room on the page: who is picked, and its menus.
//! - [`state`]: `ShareState`, `ShareTransfer`, and query helpers.
//! - [`events`]: background `ShareEvent` handlers.
//! - [`vault_link`]: Vault (`gocryptfs`) destination and enrollment integration.

mod events;
pub(in crate::app) mod room;
mod state;
pub(in crate::app) mod vault_link;

#[cfg(test)]
pub(in crate::app) use events::ended_text;
pub(in crate::app) use state::{RecentShareDone, SendPayload, ShareState, ShareTransfer};

use crate::app::{off_runtime_result, App, Modal, Msg};
use iced::{
    widget::text_editor::{Action, Motion},
    Task,
};
use sauron::share::{
    crypto::normalize_pin, transfer::MAX_TEXT_BYTES, PeerInfo, ShareCmd, TransferDirection,
    TransferState,
};
use std::{path::PathBuf, time::Instant};

impl App {
    pub(super) fn handle_share(&mut self, msg: Msg) -> Task<Msg> {
        let task = self.share_message(msg);
        self.ask_picked();
        task
    }

    fn share_message(&mut self, msg: Msg) -> Task<Msg> {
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
                if !on {
                    self.share.offers_end_here();
                }
                self.flipped = Some(("share_receive".into(), Instant::now()));
                self.share.banner = None;
                self.sync_share_save_dir();
                self.share.send_cmd(ShareCmd::SetReceiving(on));
                if on {
                    self.share.room.send_ripple();
                }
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
                        self.share.close_menu();
                        self.share.add_paths(paths);
                    }
                    Ok(None) => (),
                    Err(e) => self.share.banner = Some((e, true)),
                }
            }
            Msg::ShareRemoveStaged(i) => {
                if i < self.share.staged.len() {
                    self.share.staged.remove(i);
                    if self.share.staged.is_empty() {
                        self.share.text_mode = !self.share.text_input.trim().is_empty();
                    }
                    if !self.share.has_ready_payload() && self.share.pending_payload.is_none() {
                        self.share.close_code_box();
                        self.advance_batch_pin_prompt();
                    }
                }
            }
            // Only what's in your hand: a text written before the files, or
            // the files before it, is held again.
            Msg::ShareClearStaged => {
                if self.share.text_mode {
                    self.share.set_text(String::new());
                    self.share.text_mode = false;
                } else {
                    self.share.staged.clear();
                    self.share.text_mode = !self.share.text_input.trim().is_empty();
                }
                self.share.close_menu();
                self.share.close_code_box();
                self.share.batch_queue.clear();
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
                    self.share.close_menu();
                    self.share.add_paths(vec![path]);
                }
            }
            Msg::ShareAddHostChanged(s) => {
                self.share.add_host = s;
                self.share.look_error = None;
            }
            Msg::ShareAddHostSubmit => {
                let host = self.share.add_host.trim().to_owned();
                if !host.is_empty() {
                    self.share.add_host.clear();
                    self.share.looking_ip = None;
                    self.share.look_error = None;
                    if self.share.send_cmd(ShareCmd::AddPeerHost(host.clone())) {
                        self.share.looking_host = Some(host.clone());
                        self.share.banner = Some((format!("Looking for Sauron on {host}…"), false));
                    } else {
                        let said = "Share service is still starting — try again in a second.";
                        self.share.looking_host = None;
                        self.share.look_error = Some(said.into());
                        self.share.banner = Some((said.into(), true));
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
                    self.share.room.send_ripple();
                    self.share.send_cmd(ShareCmd::RefreshPeers);
                }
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
                self.share.clear_draft(&payload);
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
                self.share.close_menu();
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
                self.share.selected_peers.remove(&peer.ip);
                if let Some(pin) = self.share.verified_pins.get(&peer.ip).cloned() {
                    self.share.clear_draft(&payload);
                    self.start_share_payload(peer, pin, payload);
                    return Task::none();
                }
                self.put_batch_prompt_back();
                // Single sends follow the editable composer until the code is submitted.
                self.share.ask_code(peer, None);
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
                    self.share.ask_code(peer, Some(payload));
                    self.share.banner = None;
                    // The code is asked for on the page, behind the list.
                    if matches!(self.modal, Some(Modal::ShareTransfers)) {
                        self.next();
                    }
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
            Msg::ShareConfirmSend => {
                let Some(peer) = self.share.pin_target.clone() else {
                    return Task::none();
                };
                let Some(pin) = normalize_pin(&self.share.pin_input) else {
                    self.share.pin_error =
                        Some(format!("Enter the 6-digit code shown on {}.", peer.host));
                    return Task::none();
                };
                // A retry, or one of several posts, brings its own: what's in
                // the composer is something else.
                let own = self.share.pending_payload.take();
                let drafted = own.is_none();
                let payload = match own.or_else(|| self.share.current_payload()) {
                    Some(p) => p,
                    None => {
                        self.share.pin_error =
                            Some("Add at least one file, folder, or text snippet first.".into());
                        return Task::none();
                    }
                };
                self.share.selected_peers.remove(&peer.ip);
                if drafted {
                    self.share.clear_draft(&payload);
                    // The others picked get the same, each with their code.
                    let picked = std::mem::take(&mut self.share.selected_peers);
                    let peers = self.share.peers.iter();
                    for p in peers.filter(|p| p.receiving && picked.contains(&p.ip)) {
                        let next = (p.clone(), payload.clone());
                        self.share.batch_queue.push_back(next);
                    }
                }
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
                    if let Err(free) = self.share.room_for(id, &save_dir, 32 * 1024 * 1024) {
                        self.share.banner = Some((
                            format!(
                                "Only {} free in {} — pick a folder with more space first.",
                                sauron::share::format_bytes(free),
                                save_dir.display()
                            ),
                            true,
                        ));
                        return Task::none();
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
                self.share.room.seen.insert(id);
                self.share.send_cmd(ShareCmd::Decline { id });
            }
            Msg::ShareCancel(id) => {
                if self.share.pending_vault_accept == Some(id) {
                    self.share.pending_vault_accept = None;
                }
                self.share.room.seen.insert(id);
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
            msg => return self.handle_room(msg),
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

    /// The next of several posts: sent to when its code is known, else
    /// asked for it.
    fn advance_batch_pin_prompt(&mut self) {
        while self.share.pin_target.is_none() {
            let Some((peer, payload)) = self.share.batch_queue.pop_front() else {
                return;
            };
            match self.share.verified_pins.get(&peer.ip).cloned() {
                Some(pin) => self.start_share_payload(peer, pin, payload),
                None => self.share.ask_code(peer, Some(payload)),
            }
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
            let said = "Share service is still starting — try again in a second.";
            self.share.pin_error = Some(said.into());
            self.share.banner = Some((said.into(), true));
            return;
        }

        self.share.retry_specs.insert(id, (peer.clone(), payload));
        self.share.pending_pins.insert(id, (peer.ip, pin));
        let said = format!("Connecting to {} and verifying code…", peer.host);
        self.share.waiting_banner = Some((id, said.clone()));
        self.share.banner = Some((said, false));
        self.share.transfers.insert(
            0,
            ShareTransfer {
                id,
                direction: TransferDirection::Send,
                peer_host: peer.host,
                peer_ip: Some(peer.ip),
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
