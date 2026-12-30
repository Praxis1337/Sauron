//! Alerts: the activity feed, remote-login dedupe, and raising an alert
//! in its own window, the island or the in-app sheet.

use super::{
    off_runtime_result, signs::Sign, told::Told, types::Happened, App, Detector, FeedItem, Modal,
    Msg,
};
use crate::theme::Colors;
use iced::Task;
use std::time::{Duration, Instant};

/// How long a remote login's place is remembered, so one login doesn't
/// alert twice.
const LOGIN_DEDUPE: Duration = Duration::from_secs(15);
/// Most alerts kept waiting for their turn; later ones are dropped.
const MAX_PENDING_ALERTS: usize = 128;
/// Most alerts Monitor lists the words of.
const LISTED: usize = 60;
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
            .map(|(who, rest)| {
                let who = who.split(' ').next().unwrap_or("");
                (who, rest.split([',', ' ']).next().unwrap_or(""))
            })
            .filter(|(_, place)| !place.is_empty())
            .map(|(who, place)| format!("{who} from {place}"))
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
    /// Record a sign of being watched: feed, status orb and the detector
    /// tile. `detail` is the raw line, `told` what it means in words.
    pub(super) fn alert(&mut self, detail: String, detector: Detector, told: &Told) {
        self.entry(detail.clone());
        self.unseen += 1;
        self.last_alert = Some(detail);
        self.flash = Some((detector, Instant::now()));
        let slot = detector.review_slot();
        self.review[slot] += 1;
        self.areas[slot].count(chrono::Local::now());
        self.happened.push(Happened {
            area: slot,
            sign: told.sign.unwrap_or(match detector {
                Detector::Sessions => Sign::Person,
                Detector::Programs => Sign::App,
                Detector::Devices => Sign::Camera,
                _ => Sign::Screen,
            }),
            title: told.title.clone(),
            says: told.says.clone(),
        });
        if self.happened.len() > LISTED {
            self.happened.remove(0);
        }
    }
    /// How many alerts there are to look at: the one number every page and
    /// the sidebar show.
    pub(super) fn to_review(&self) -> u32 {
        self.review.iter().sum()
    }
    /// The Monitor area an alert is counted in.
    pub(super) fn alert_area(m: &Modal) -> Option<usize> {
        match m {
            Modal::Threat(..) | Modal::Session(_) | Modal::Foreign(_) => Some(0),
            Modal::Program(told) => told.area.or(Some(1)),
            Modal::Screenshot(_) | Modal::Recording(_) | Modal::Device(..) => Some(2),
            _ => None,
        }
    }
    /// The alert `m`, to mark as seen once it's answered.
    pub(super) fn alert_seen(&self, m: &Modal) -> Option<(usize, Told)> {
        Some((Self::alert_area(m)?, self.alert_told(m)?))
    }
    /// One alert was answered: that one is seen. What hid by itself, or came
    /// while alerts don't open, still waits to be reviewed.
    pub(super) fn answered(&mut self, alert: Option<(usize, Told)>) {
        if let Some((area, told)) = alert {
            self.review[area] = self.review[area].saturating_sub(1);
            self.unseen = self.unseen.min(self.to_review() as usize);
            let this =
                |h: &Happened| h.area == area && h.title == told.title && h.says == told.says;
            if let Some(at) = self.happened.iter().rposition(this) {
                self.happened.remove(at);
            }
            // Never more of them than there are to review.
            let of = |h: &Happened| h.area == area;
            let listed = self.happened.iter().filter(|h| of(h)).count();
            for _ in self.review[area] as usize..listed {
                if let Some(at) = self.happened.iter().position(of) {
                    self.happened.remove(at);
                }
            }
        }
    }
    /// One of Monitor's areas was looked at.
    pub(super) fn area_seen(&mut self, area: usize) {
        self.review[area] = 0;
        self.happened.retain(|h| h.area != area);
        self.unseen = self.unseen.min(self.to_review() as usize);
    }
    /// All of them were marked as seen, or dismissed at once.
    pub(super) fn all_seen(&mut self) {
        self.unseen = 0;
        self.review = [0; 3];
        self.happened.clear();
    }
    /// "See activity": the area an alert is about, unless something else
    /// asks already.
    pub(super) fn show_area(&mut self, area: Option<usize>) -> Task<Msg> {
        if area.is_none() || self.modal.is_some() || self.welcome.is_some() {
            return Task::none();
        }
        self.update(Msg::Status(area))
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
    /// The alert window's sign: remote access, someone here, the screen, a
    /// camera or microphone, a program.
    pub(super) fn alert_kind(m: &Modal) -> &'static str {
        match m {
            Modal::Screenshot(..) | Modal::Recording(..) => "screen",
            Modal::Device(device, _) => device.name(),
            Modal::Program(..) => "program",
            Modal::Session(_) | Modal::Foreign(_) => "person",
            _ => "remote",
        }
    }
    /// What an alert says, wherever it shows.
    pub(super) fn alert_told(&self, m: &Modal) -> Option<Told> {
        let (told, title) = match m {
            Modal::Threat(peer, time) => {
                let label = (!peer.from_log() && !peer.outbound)
                    .then(|| self.c.custom_ports.get(&peer.local))
                    .flatten();
                return Some(Told::peer(peer, label.map(String::as_str), time));
            }
            Modal::Session(told) => (told, "Someone signed in remotely".to_owned()),
            Modal::Foreign(told) => (told, "Someone else is active on your computer".into()),
            Modal::Program(told) => (told, "Someone may be able to see your screen".into()),
            Modal::Screenshot(told) => (told, "A program took a picture of your screen".into()),
            Modal::Recording(told) => (told, "Your screen is being recorded".into()),
            Modal::Device(device, told) => (told, format!("Your {} turned on", device.name())),
            _ => return None,
        };
        let mut told = told.clone();
        if told.title.is_empty() {
            told.title = title;
        }
        Some(told)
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
        // It failed a while ago, and nothing waits in Sauron's own window.
        if self.modal.is_none()
            && self.pending.is_empty()
            && self
                .alert_window_retry
                .is_some_and(|at| at <= Instant::now())
        {
            self.alert_window_retry = None;
            self.alert_window_failed = false;
        }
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
                if let Some(told) = self.alert_told(&m) {
                    let alert = crate::popup::Alert {
                        title: &told.title,
                        says: &told.says,
                        facts: &told.facts,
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
            // Closed to the background, it would be seen by no one.
            return if self.hidden {
                super::show_window()
            } else {
                Task::none()
            };
        }
        let Some(told) = self.alert_told(&m) else {
            return Task::none();
        };
        let kind = Self::alert_kind(&m);
        self.alert = Some(m);
        let dark = Colors::new(self.appearance()).dark;
        let calm = self.calm();
        let feed = self.alert_feed.clone();
        Task::perform(
            off_runtime_result("alert window", move || {
                let program = std::path::PathBuf::from(super::SELF_EXE);
                let alert = crate::popup::Alert {
                    title: &told.title,
                    says: &told.says,
                    facts: &told.facts,
                    kind,
                };
                crate::popup::show(&program, dark, calm, &alert, &feed)
            }),
            Msg::AlertClosed,
        )
    }
}
