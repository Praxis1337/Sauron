//! The cards Sauron opens itself (alerts, eye breaks, updates).
//!
//! Each is a process of its own that reads what's behind it for its live
//! glass, which looks like a screenshot. They're told apart by the process
//! Sauron started, never by name: any program can call itself "sauron".

use std::sync::{Mutex, MutexGuard};

/// What an update's restart passes to the new copy, as the update card stays
/// open meanwhile.
pub const HANDOVER: &str = "SAURON_CARDS";

/// A process, by its id and when it started: ids are used again.
type Process = (u32, u64);

static CARDS: Mutex<Vec<Process>> = Mutex::new(Vec::new());

fn cards() -> MutexGuard<'static, Vec<Process>> {
    CARDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// When `pid` started, in clock ticks since boot.
fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name, in brackets, may hold anything: count from its end.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// A card that's open; forgotten when dropped.
#[must_use]
pub struct OwnCard(Option<Process>);

impl Drop for OwnCard {
    fn drop(&mut self) {
        if let Some(card) = self.0 {
            cards().retain(|c| *c != card);
        }
    }
}

/// Sauron just started `child` to show a card.
pub fn own_card(child: &std::process::Child) -> OwnCard {
    let card = started(child.id()).map(|at| (child.id(), at));
    cards().extend(card);
    OwnCard(card)
}

/// Whether `pid` is a card Sauron opened, and still the same process.
pub(super) fn is_own_card(pid: u32) -> bool {
    let known = cards().iter().find(|c| c.0 == pid).copied();
    known.is_some_and(|(_, at)| started(pid) == Some(at))
}

/// The open cards, for the copy an update starts ([`HANDOVER`]).
pub fn hand_over() -> String {
    let open: Vec<_> = cards().iter().map(|(p, at)| format!("{p}:{at}")).collect();
    open.join(",")
}

/// Take the cards the copy before an update left open.
pub fn take_over(open: &str) {
    let left = open.split(',').filter_map(|card| {
        let (pid, at) = card.split_once(':')?;
        Some((pid.parse().ok()?, at.parse().ok()?))
    });
    cards().extend(left);
}
