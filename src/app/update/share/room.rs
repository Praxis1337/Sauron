//! The room on the Share page: who is picked, what's asked under your light,
//! the menus, and what everybody is up to.

use super::{SendPayload, ShareState, ShareTransfer};
use crate::app::{
    room::{Below, Card, Form, Menu, Now, Pull, FRESH},
    App, Modal, Msg,
};
use iced::{widget::operation, Task};
use sauron::{
    cli::Tab,
    share::{crypto::normalize_pin, PeerInfo, TransferDirection, TransferState},
};
use std::{
    collections::{BTreeSet, HashSet},
    net::IpAddr,
    time::Instant,
};

/// The field of a code, of a text to send, and of Everyone.
pub(in crate::app) const CODE_FIELD: &str = "share-code";
pub(in crate::app) const TEXT_FIELD: &str = "share-text";
pub(in crate::app) const FIND_FIELD: &str = "share-find";

/// The widest the page gets.
pub(in crate::app) const WIDEST: f32 = 792.;

/// What goes on between you and somebody.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Says {
    /// They want to send you this.
    Offers(u64),
    /// On its way: how far, once it moves, and whether it comes to you.
    Going {
        id: u64,
        part: Option<f32>,
        here: bool,
    },
    /// It didn't work, and nobody read why yet.
    Failed(u64),
    /// It just arrived there, but for this many things.
    Sent { id: u64, left: usize },
    /// It arrived, not all of it, and nobody read what yet.
    LeftOut(u64),
}

impl ShareTransfer {
    fn is_with(&self, peer: &PeerInfo) -> bool {
        self.peer_ip
            .map_or(self.peer_host == peer.host, |ip| ip == peer.ip)
    }

    /// It came here, all of it.
    fn arrived(&self) -> bool {
        self.direction == TransferDirection::Receive
            && matches!(self.state, TransferState::Done { .. })
    }
}

impl ShareState {
    pub fn transfer(&self, id: u64) -> Option<&ShareTransfer> {
        self.transfers.iter().find(|t| t.id == id)
    }

    /// What there is to say about `peer`, the newest first.
    pub fn says(&self, peer: &PeerInfo) -> Option<Says> {
        let theirs = || self.transfers.iter().filter(|t| t.is_with(peer));
        let going = theirs().find_map(|t| {
            let part = match t.state {
                TransferState::Connecting | TransferState::WaitingAccept => None,
                TransferState::Active { done_bytes, .. } => Some(if t.total_bytes == 0 {
                    0.
                } else {
                    (done_bytes as f32 / t.total_bytes as f32).clamp(0., 1.)
                }),
                _ => return None,
            };
            Some(Says::Going {
                id: t.id,
                part,
                here: t.direction == TransferDirection::Receive,
            })
        });
        let offers = || {
            let mut asks = theirs().filter(|t| t.state == TransferState::PendingAccept);
            asks.next_back().map(|t| Says::Offers(t.id))
        };
        let ended = || {
            let last = theirs().find(|t| {
                matches!(
                    t.state,
                    TransferState::Done { .. } | TransferState::Failed(_)
                )
            })?;
            let (id, left) = (last.id, last.left_out.len());
            if self.room.seen.contains(&id) {
                return None;
            }
            if matches!(last.state, TransferState::Failed(_)) {
                return Some(Says::Failed(id));
            }
            if last.direction == TransferDirection::Receive {
                return None;
            }
            let ended = self.room.ended.get(&id);
            if ended.is_some_and(|at| at.elapsed() < FRESH) {
                return Some(Says::Sent { id, left });
            }
            (left > 0).then_some(Says::LeftOut(id))
        };
        going.or_else(offers).or_else(ended)
    }

    /// Everybody who gets something: picked, asked for a code, or next.
    pub fn picks(&self) -> BTreeSet<IpAddr> {
        let asked = self
            .pin_target
            .iter()
            .chain(self.batch_queue.iter().map(|(p, _)| p));
        self.selected_peers
            .iter()
            .copied()
            .chain(asked.map(|p| p.ip))
            .collect()
    }

    /// Whether the code asked for sends something of its own: a retry, or
    /// one of several posts.
    pub fn sends_its_own(&self) -> bool {
        self.pending_payload.is_some()
    }

    /// Who gets what the code asked for sends, when that's something of its
    /// own: the one asked, and who is next for the same.
    pub fn gets_the_same(&self) -> Vec<IpAddr> {
        let asked = self.pin_target.iter().map(|p| p.ip);
        let queue = self.batch_queue.iter();
        let next = queue.filter(|(_, p)| self.pending_payload.as_ref() == Some(p));
        asked.chain(next.map(|(p, _)| p.ip)).collect()
    }

    /// Who a transfer is with, by name when they're near.
    fn name_of<'a>(&'a self, t: &'a ShareTransfer) -> &'a str {
        let near = self.peers.iter().find(|p| t.is_with(p));
        let user = near.map(|p| p.user.trim()).filter(|user| !user.is_empty());
        user.unwrap_or(&t.peer_host)
    }

    /// That a transfer was cancelled over there, or an offer ran out.
    pub(super) fn cancelled_text(&self, id: u64) -> Option<String> {
        let t = self.transfer(id)?;
        let way = match t.direction {
            TransferDirection::Send => "to",
            TransferDirection::Receive => "from",
        };
        Some(format!(
            "{} {way} {} was cancelled.",
            t.name,
            self.name_of(t)
        ))
    }

    /// Receive goes off: the offers waiting end, and nobody else did that.
    pub(super) fn offers_end_here(&mut self) {
        let waiting = self.transfers.iter();
        let waiting = waiting.filter(|t| t.state == TransferState::PendingAccept);
        let ids: Vec<u64> = waiting.map(|t| t.id).collect();
        self.room.seen.extend(ids);
    }

    /// The red line over the room, with whose transfer it is about.
    pub fn failure_said(&self, why: &str) -> Option<String> {
        let t = self.transfers.iter().find(|t| match &t.state {
            TransferState::Failed(said) => said == why,
            _ => false,
        })?;
        Some(match t.direction {
            TransferDirection::Send => format!("Not sent to {}. {why}", self.name_of(t)),
            TransferDirection::Receive => format!("From {}: {why}", self.name_of(t)),
        })
    }

    /// Whether the line over the room says exactly this.
    pub fn banner_is(&self, said: &str) -> bool {
        self.banner.as_ref().is_some_and(|(text, _)| text == said)
    }

    /// The line that says a send waits for the other post.
    pub fn waiting_text(&self) -> Option<&str> {
        self.waiting_banner.as_ref().map(|(_, said)| said.as_str())
    }

    /// What the card under your light is about, if there's one.
    pub fn card(&self) -> Option<Card> {
        if self.room.menu == Some(Menu::Text) {
            return None;
        }
        if let Some(peer) = &self.pin_target {
            return Some(Card::Code(peer.ip));
        }
        if self.has_ready_payload() && !self.selected_peers.is_empty() {
            return Some(Card::Send);
        }
        let ip = self.room.looking?;
        let peer = self.peers.iter().find(|p| p.ip == ip)?;
        match self.says(peer) {
            Some(Says::Going { id, .. }) => Some(Card::Going(id)),
            Some(Says::Failed(id)) => Some(Card::Failed(id)),
            Some(Says::Sent { id, left }) if left > 0 => Some(Card::LeftOut(id)),
            Some(Says::LeftOut(id)) => Some(Card::LeftOut(id)),
            _ => (!peer.receiving).then_some(Card::Off(ip)),
        }
    }

    /// What's under your light, or under that card.
    pub fn below(&self) -> Below {
        if self.drag_hover {
            return Below::Drop;
        }
        if self.room.pull.is_some() {
            return Below::Pull;
        }
        if self.card().is_some() {
            return Below::Asked;
        }
        if let Some(offer) = self.pending_offer() {
            return Below::Offer(offer.id);
        }
        let ready = self.has_ready_payload();
        // The newest: what has just come is what one looks for.
        let mut arrived = self.transfers.iter().filter(|t| t.arrived());
        let note = arrived.find(|t| !self.room.seen.contains(&t.id));
        match note.filter(|_| !ready && self.selected_peers.is_empty()) {
            Some(note) => Below::Note(note.id),
            None if ready => Below::Held,
            None => Below::Choose,
        }
    }

    /// What Esc closes on the page, one thing at a time.
    pub fn next_to_close(&self) -> Option<Msg> {
        match self.room.menu {
            Some(Menu::Text) => Some(Msg::ShareToggleTextMode(false)),
            Some(_) => Some(Msg::ShareMenu(None)),
            None if self.pin_target.is_none() && self.room.looking.is_some() => {
                Some(Msg::ShareMenu(None))
            }
            None => (!self.picks().is_empty()).then_some(Msg::ShareClearPeerSelection),
        }
    }

    /// Whether somebody can be picked: not in the middle of something.
    pub fn can_pick(&self, peer: &PeerInfo) -> bool {
        peer.receiving && !matches!(self.says(peer), Some(Says::Going { .. }))
    }

    /// The text's menu closes, and what was written is held.
    fn text_done(&mut self) {
        self.room.text_was = None;
        self.room.open(None);
        self.text_mode = !self.text_input.trim().is_empty();
    }

    pub(super) fn close_menu(&mut self) {
        if self.room.menu == Some(Menu::Text) {
            self.text_done();
        }
        self.room.open(None);
    }

    /// Somebody looked for by their post answered: they stay in sight.
    pub(super) fn found(&mut self, ip: IpAddr) {
        self.room.found.insert(ip);
        // Looked for in Everyone, to send them something.
        let can = self.peers.iter().any(|p| p.ip == ip && p.receiving);
        if can && self.room.list_ready && !self.picks().contains(&ip) {
            self.selected_peers.insert(ip);
        }
    }
}

impl App {
    /// The room's size in this window, under the title and over Receive.
    pub(in crate::app) fn share_form(&self) -> Form {
        let width = self.content_width().min(WIDEST);
        let window = self.window_size.height;
        // The title bar, the page's title, the status bar, and Receive.
        let around = if window < 600. {
            36. + 64. + 12. + 24. + 9. + 52. + 4.
        } else {
            36. + 72. + 18. + 24. + 12. + 62. + 10.
        };
        Form::new(width, (window - around).clamp(300., 520.))
    }

    pub(super) fn handle_room(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::SharePress(ip) => {
                self.share.close_menu();
                // The press took the cursor out of the code's field.
                self.share.room.asked = None;
                let Some(peer) = self.share.peers.iter().find(|p| p.ip == ip) else {
                    return Task::none();
                };
                let to_read = matches!(
                    self.share.says(peer),
                    Some(Says::Failed(_) | Says::LeftOut(_) | Says::Sent { left: 1.., .. })
                );
                let ready = self.share.has_ready_payload() || self.share.pin_target.is_some();
                if !self.share.can_pick(peer) || (to_read && !ready) {
                    let looking = self.share.room.looking;
                    self.share.room.looking = (looking != Some(ip)).then_some(ip);
                } else {
                    self.share.room.looking = None;
                    self.pick_peer(ip);
                }
            }
            Msg::ShareTogglePeerSelect(ip) => self.pick_peer(ip),
            Msg::SharePull(Some(at)) => {
                self.share.close_menu();
                let share = &self.share;
                let to = share.room.nearest(at, |p| share.can_pick(p));
                self.share.room.pull = Some(Pull { at, to });
            }
            Msg::SharePull(None) => {
                let to = self.share.room.pull.take().and_then(|pull| pull.to);
                if let Some(ip) = to.filter(|ip| !self.share.picks().contains(ip)) {
                    self.share.room.looking = None;
                    self.pick_peer(ip);
                }
            }
            Msg::ShareMenu(menu) => {
                let was = self.share.room.menu;
                self.share.close_menu();
                self.share.room.asked = None;
                self.share.room.looking = None;
                self.share.room.open(menu.filter(|_| was != menu));
            }
            Msg::ShareToggleTextMode(true) => {
                let share = &mut self.share;
                let held = share.text_mode && !share.text_input.trim().is_empty();
                if share.room.menu != Some(Menu::Text) {
                    share.room.text_was = held.then(|| share.text_input.clone());
                }
                share.text_mode = true;
                share.banner = None;
                share.room.looking = None;
                share.room.open(Some(Menu::Text));
                return operation::focus(TEXT_FIELD);
            }
            // Cancel: what was held before is held again.
            Msg::ShareToggleTextMode(false) => {
                let share = &mut self.share;
                share.banner = None;
                // Nothing of it stays behind, unseen.
                let was = share.room.text_was.take();
                share.text_mode = was.is_some();
                share.set_text(was.unwrap_or_default());
                share.room.open(None);
            }
            Msg::ShareTextDone => self.share.text_done(),
            Msg::ShareCodeTyped(code) => {
                let had = normalize_pin(&self.share.pin_input).is_some();
                let task = self.handle_share(Msg::SharePinChanged(code));
                if !had && normalize_pin(&self.share.pin_input).is_some() {
                    return self.handle_share(Msg::ShareConfirmSend);
                }
                return task;
            }
            Msg::ShareAnswer(id, yes) => {
                // It has just come under the pointer: not meant for it.
                if self.share.room.settled() {
                    let answer = if yes {
                        Msg::ShareAccept(id)
                    } else {
                        Msg::ShareDecline(id)
                    };
                    return self.handle_share(answer);
                }
            }
            Msg::ShareSeen(id) => {
                let share = &mut self.share;
                share.room.seen.insert(id);
                share.room.looking = None;
                // The files that came before it are put away with it: they're
                // in their folder. A text not copied is kept nowhere else.
                if share.transfer(id).is_some_and(ShareTransfer::arrived) {
                    let older = share.transfers.iter().skip_while(|t| t.id != id);
                    let older = older.filter(|t| t.arrived() && !t.is_text);
                    share.room.seen.extend(older.map(|t| t.id));
                }
                // The line over the room said the same.
                let read = share.transfer(id).is_some_and(|t| match &t.state {
                    TransferState::Failed(why) => share.banner_is(why),
                    _ => false,
                });
                if read {
                    share.banner = None;
                }
            }
            Msg::ShareHush => self.share.banner = None,
            Msg::ShareEveryone => {
                self.share.close_menu();
                self.share.add_host.clear();
                self.share.look_error = None;
                self.open(Modal::ShareEveryone);
            }
            Msg::ShareTransfers => {
                self.share.close_menu();
                self.open(Modal::ShareTransfers);
            }
            // Cancel: nobody is picked any more, and what was to be sent is
            // in your hand again.
            Msg::ShareClearPeerSelection => {
                let own = self.share.pending_payload.take();
                let queued = self.share.batch_queue.pop_front().map(|(_, p)| p);
                self.share.batch_queue.clear();
                self.share.selected_peers.clear();
                self.share.close_code_box();
                if let Some(payload) = own.or(queued) {
                    self.share.give_back(payload);
                }
            }
            _ => (),
        }
        Task::none()
    }

    /// Picks somebody, or not any more.
    fn pick_peer(&mut self, ip: IpAddr) {
        let share = &mut self.share;
        let asked = share.pin_target.as_ref().is_some_and(|p| p.ip == ip);
        let own = share.pending_payload.is_some();
        let next = share.batch_queue.iter().position(|(p, _)| p.ip == ip);
        if share.selected_peers.remove(&ip) {
            if asked && !own {
                share.close_code_box();
            }
        } else if asked {
            let own = share.pending_payload.take();
            share.close_code_box();
            if let Some(payload) = own {
                share.give_back(payload);
            }
            self.advance_batch_pin_prompt();
        } else if let Some(next) = next {
            if let Some((_, payload)) = share.batch_queue.remove(next) {
                share.give_back(payload);
            }
        } else if let Some(peer) = share.peers.iter().find(|p| p.ip == ip && p.receiving) {
            match share.pending_payload.clone() {
                // The rest gets the same.
                Some(payload) if !share.has_ready_payload() => {
                    share.batch_queue.push_back((peer.clone(), payload));
                }
                _ => {
                    share.selected_peers.insert(ip);
                    self.put_batch_prompt_back();
                }
            }
        }
    }

    /// Something is held, and somebody picked whose code isn't known: it's
    /// asked for, the nearest's first. Nothing is held any more: nor asked.
    pub(super) fn ask_picked(&mut self) {
        if self.share.room.menu == Some(Menu::Text) {
            return;
        }
        let ready = self.share.has_ready_payload();
        if self.share.pin_target.is_some() {
            if !ready && self.share.pending_payload.is_none() {
                self.share.close_code_box();
                self.advance_batch_pin_prompt();
            }
            return;
        }
        if !ready || self.share.selected_peers.is_empty() {
            // Those who waited for another send to go first.
            self.advance_batch_pin_prompt();
            return;
        }
        let share = &self.share;
        let own = &share.local_host;
        let next = share
            .peers
            .iter()
            .filter(|p| {
                p.receiving
                    && share.selected_peers.contains(&p.ip)
                    && !share.verified_pins.contains_key(&p.ip)
            })
            .min_by_key(|p| crate::app::room::nearness(own, &p.host).1)
            .cloned();
        if let Some(peer) = next {
            self.share.ask_code(peer, None);
        }
    }

    /// Brings the room up to what's true now. The field to type in, when
    /// one just came, gets the cursor.
    pub(in crate::app::update) fn follow_share(&mut self, now: Instant) -> Option<Task<Msg>> {
        let finding = matches!(self.modal, Some(Modal::ShareEveryone));
        let on_page = self.tab == Tab::Share && !self.hidden;
        let form = self.share_form();
        let still = self.calm() || !self.focused;
        let alone = self.modal.is_none();
        let share = &mut self.share;
        let mut field = None;
        if !alone {
            // Let go of over there: the page behind doesn't hear it.
            share.room.pull = None;
        }
        if finding != share.room.list_ready {
            share.room.list_ready = finding;
            if finding {
                field = Some(FIND_FIELD);
            } else {
                // Left there, it would hold back updates.
                share.add_host.clear();
                share.look_error = None;
            }
        }
        let ids: HashSet<u64> = share.transfers.iter().map(|t| t.id).collect();
        share.room.keep_only(&ids);
        if !on_page {
            if share.room.is(form) || share.room.menu.is_some() {
                share.close_menu();
                share.room.leave();
            }
            return field.map(operation::focus);
        }
        // A code or a send is asked about: it never waits behind that.
        if matches!(share.card(), Some(Card::Code(_) | Card::Send)) {
            share.room.looking = None;
        }
        let near = |ip: &IpAddr| share.peers.iter().any(|p| p.ip == *ip);
        if !share.room.looking.as_ref().is_none_or(near) {
            share.room.looking = None;
        }
        let picks = share.picks();
        let looking = share.room.looking;
        let must: HashSet<IpAddr> = share
            .peers
            .iter()
            .filter(|p| picks.contains(&p.ip) || looking == Some(p.ip) || share.says(p).is_some())
            .map(|p| p.ip)
            .collect();
        let (card, below) = (share.card(), share.below());
        let to = Now {
            form,
            own: &share.local_host,
            peers: &share.peers,
            must: &|p| must.contains(&p.ip),
            receiving: share.receiving,
            card,
            below,
            still,
        };
        share.room.follow(&to, now);
        // Gone meanwhile (a file held over the room, a popup), it comes back
        // without the cursor.
        let asked = match card {
            Some(Card::Code(ip)) if below == Below::Asked && alone => Some(ip),
            _ => None,
        };
        if share.room.asked != asked {
            share.room.asked = asked;
            field = asked.map(|_| CODE_FIELD).or(field);
        }
        field.map(operation::focus)
    }
}

impl ShareState {
    /// `payload` was for somebody who doesn't get it after all: it's in your
    /// hand again, unless others still get it or you hold something else.
    pub(super) fn give_back(&mut self, payload: SendPayload) {
        let queue = self.batch_queue.iter().map(|(_, p)| p);
        let wanted = queue.chain(&self.pending_payload).any(|p| *p == payload);
        if !wanted && !self.has_ready_payload() {
            self.hold(payload);
        }
    }

    /// Takes `payload` in the hand again.
    pub(super) fn hold(&mut self, payload: SendPayload) {
        match payload {
            SendPayload::Files(paths) => self.add_paths(paths),
            SendPayload::Text(text) => {
                self.text_mode = true;
                self.set_text(text);
            }
        }
    }
}
