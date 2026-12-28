//! Alerts: the activity feed, remote-login dedupe, and raising an alert
//! in its own window, the island or the in-app sheet.

use super::{off_runtime_result, App, Detector, FeedItem, Modal, Msg};
use crate::theme::Colors;
use iced::Task;
use std::time::{Duration, Instant};

/// How long a remote login's place is remembered, so one login doesn't
/// alert twice.
const LOGIN_DEDUPE: Duration = Duration::from_secs(15);
/// Most alerts kept waiting for their turn; later ones are dropped.
const MAX_PENDING_ALERTS: usize = 128;
/// Most lines kept in the in-memory activity feed.
const FEED_LIMIT: usize = 500;

/// Whether `m` is a connection alert for a peer already in `queue`.
fn repeats_threat<'a>(m: &Modal, mut queue: impl Iterator<Item = &'a Modal>) -> bool {
    matches!(m, Modal::Threat(peer, _)
        if queue.any(|q| matches!(q, Modal::Threat(p, _) if p == peer)))
}

impl App {
    /// Whether a remote login from the same place was alerted in the last
    /// 15 seconds (by the session list or the login record); records it if
    /// not. `words` is either description; both name the place as "from X".
    pub(super) fn already_reported(&mut self, words: &str) -> bool {
        let Some(place) = words
            .split_once(" from ")
            .map(|(_, rest)| rest.split([',', ' ']).next().unwrap_or("").to_owned())
            .filter(|p| !p.is_empty())
        else {
            return false;
        };
        let now = Instant::now();
        self.recent_logins
            .retain(|(_, at)| now.duration_since(*at) < LOGIN_DEDUPE);
        if self.recent_logins.iter().any(|(p, _)| *p == place) {
            return true;
        }
        self.recent_logins.push((place, now));
        false
    }
    /// One line in the in-memory activity feed (newest first, capped).
    pub(super) fn entry(&mut self, text: String) {
        self.feed.push_front(FeedItem {
            text,
            born: Instant::now(),
        });
        self.feed.truncate(FEED_LIMIT);
    }
    /// Record a sign of being watched: feed, status orb and the detector tile.
    pub(super) fn alert(&mut self, detail: String, detector: Detector) {
        self.entry(detail.clone());
        self.unseen += 1;
        self.last_alert = Some(detail);
        self.flash = Some((detector, Instant::now()));
        let slot = detector.review_slot();
        self.review[slot] += 1;
        self.areas[slot].count(chrono::Local::now());
    }
    pub(super) fn is_alert(m: Option<&Modal>) -> bool {
        matches!(
            m,
            Some(
                Modal::Threat(..)
                    | Modal::Session(_)
                    | Modal::Foreign(_)
                    | Modal::Program(_)
                    | Modal::Screenshot(_)
                    | Modal::Device(..)
                    | Modal::Recording(_)
            )
        )
    }
    /// The alert's main button: a device that turned on can be left running.
    pub(super) fn alert_button(m: &Modal) -> &'static str {
        match m {
            Modal::Device(..) => "Leave it running",
            _ => "OK",
        }
    }
    /// The alert window's sign: remote access, the screen, a camera or
    /// microphone, a program.
    pub(super) fn alert_kind(m: &Modal) -> &'static str {
        match m {
            Modal::Screenshot(..) | Modal::Recording(..) => "screen",
            Modal::Device(device, _) => device.name(),
            Modal::Program(..) => "program",
            _ => "remote",
        }
    }
    /// Title and details of an alert, for its window or the in-app sheet.
    pub(super) fn alert_text(&self, m: &Modal) -> Option<(String, String)> {
        Some(match m {
            Modal::Threat(peer, time) => {
                let title = if peer.from_log() {
                    format!("{} viewer connected", peer.protocol)
                } else if peer.outbound {
                    format!("Outbound {} connection", peer.protocol)
                } else {
                    format!("Inbound {} connection", peer.protocol)
                };
                let rule = if !peer.from_log() && !peer.outbound {
                    self.c.custom_ports.get(&peer.local).cloned()
                } else {
                    None
                }
                .unwrap_or_else(|| peer.protocol.into());
                let endpoints = if peer.from_log() {
                    format!("remote={} (x11vnc log)", peer.ip)
                } else {
                    let local = std::net::SocketAddr::new(peer.local_ip, peer.local);
                    let remote = std::net::SocketAddr::new(peer.ip, peer.remote);
                    format!("local={local}\nremote={remote} · state={}", peer.state)
                };
                let server = peer
                    .owner
                    .as_ref()
                    .map(|owner| format!("\nServer: {}", owner.text()))
                    .unwrap_or_default();
                (
                    title,
                    format!(
                        "{rule} · {} ({})\n{endpoints}{server}\nDetected {time}",
                        peer.direction(),
                        peer.transport(),
                    ),
                )
            }
            Modal::Session(detail) => ("Someone signed in remotely".into(), detail.clone()),
            Modal::Foreign(detail) => (
                "Someone else is active on your computer".into(),
                detail.clone(),
            ),
            Modal::Program(detail) => (
                "Someone may be able to see your screen".into(),
                detail.clone(),
            ),
            Modal::Screenshot(detail) => (
                "A program took a picture of your screen".into(),
                detail.clone(),
            ),
            Modal::Recording(detail) => ("Your screen is being recorded".into(), detail.clone()),
            Modal::Device(device, detail) => (
                format!("Your {} turned on", device.name()),
                format!(
                    "{detail}\nYou can leave it running. Sauron will tell you when it turns off."
                ),
            ),
            _ => return None,
        })
    }
    /// Show an alert in front of everything, in its own window. One window at
    /// a time; later alerts wait their turn.
    pub(super) fn raise(&mut self, m: Modal) -> Task<Msg> {
        // The island asks about it while it can be seen (and no alert window
        // is up): one at a time, the rest wait their turn behind it.
        let m = if self.alert.is_some() {
            m
        } else if self.desktop_clock.alert.is_some()
            && self.island_shows(self.c.desktop_clock.tools.alerts)
        {
            let repeat = repeats_threat(
                &m,
                self.pending
                    .iter()
                    .chain(self.desktop_clock.alert.as_ref().map(|(_, a)| a)),
            );
            if !repeat && self.pending.len() < MAX_PENDING_ALERTS {
                self.pending.push_back(m);
            }
            return Task::none();
        } else {
            match self.island_alert(m) {
                Ok(()) => return Task::none(),
                Err(m) => m,
            }
        };
        let busy = if self.alert_window_failed {
            self.modal.is_some()
        } else {
            self.alert.is_some()
        };
        if busy {
            if repeats_threat(&m, self.pending.iter().chain(&self.alert_sent)) {
                return Task::none();
            }
            // Straight into the open window, to wait behind the card on show
            // ("1 of N"); Next slides it in without closing the window.
            if self.alert.is_some() && !self.alert_window_failed && self.pending.is_empty() {
                if let Some((title, detail)) = self.alert_text(&m) {
                    let alert = crate::popup::Alert {
                        title: &title,
                        detail: &detail,
                        button: Self::alert_button(&m),
                        kind: Self::alert_kind(&m),
                    };
                    if crate::popup::send(&self.alert_feed, &alert) {
                        self.alert_sent.push_back(m);
                        return Task::none();
                    }
                }
            }
            if self.pending.len() < MAX_PENDING_ALERTS {
                self.pending.push_back(m);
            }
            return Task::none();
        }
        if self.alert_window_failed {
            self.open(m);
            return Task::none();
        }
        let Some((title, detail)) = self.alert_text(&m) else {
            return Task::none();
        };
        let button = Self::alert_button(&m);
        let kind = Self::alert_kind(&m);
        self.alert = Some(m);
        let dark = Colors::new(self.appearance()).dark;
        let calm = self.calm();
        let feed = self.alert_feed.clone();
        Task::perform(
            off_runtime_result("alert window", move || {
                let program = std::path::PathBuf::from(super::SELF_EXE);
                let alert = crate::popup::Alert {
                    title: &title,
                    detail: &detail,
                    button,
                    kind,
                };
                crate::popup::show(&program, dark, calm, &alert, &feed)
            }),
            Msg::AlertClosed,
        )
    }
}
