//! Sauron's tools in the island: Monitor alerts, the note before an eye
//! break, Share offers, the Focus timer, and the camera and screen in use.
//! What the island shows of each, and what its buttons do.
use super::{
    model,
    moment::{Hours, Kind, Moment, Reached},
    x11,
};
use crate::app::update::share::ShareTransfer;
use crate::app::{App, Msg};
use iced::Task;
use sauron::{
    cli::Tab,
    share::{TransferDirection, TransferState},
};
use std::time::{Duration, Instant};

/// Ask ids by kind: the high bits say which, the rest which one.
const ASK_ALERT: u64 = 1 << 60;
const ASK_BREAK: u64 = 2 << 60;
const ASK_SHARE: u64 = 3 << 60;
const ASK_ATTENDO: u64 = 4 << 60;
const ASK_SPACE: u64 = 5 << 60;
const ASK_KIND: u64 = 0xf << 60;

/// How long the note before an eye break shows: the break starts then.
const BREAK_NOTE: Duration = Duration::from_secs(sauron::eye_comfort::WARNING_SECS as u64);

/// How long after the pill couldn't say that it can be slid it tries again.
const TEACHES_AGAIN: Duration = Duration::from_secs(5 * 60);

/// How long an alert that hides by itself shows, once it's on screen.
const ALERT_NOTE: Duration = Duration::from_secs(10);

/// Whether an alert hides by itself: a screenshot is over once it's taken.
/// The others tell of someone in, or of something still going on, so they
/// wait for an answer.
fn alert_hides(m: &crate::app::Modal) -> bool {
    matches!(m, crate::app::Modal::Screenshot(_))
}

/// The ask id of the Share offer with this transfer id.
fn share_ask_id(id: u64) -> u64 {
    ASK_SHARE | (id & !ASK_KIND)
}

/// The island's note before an eye break, which starts at `until`.
fn break_ask(id: u64, until: Instant) -> model::Ask {
    model::Ask {
        id,
        kind: model::AskKind::Break,
        title: "Eye break".into(),
        body: "Look at something 6 m away for 20 seconds.".into(),
        buttons: vec!["Start now".into(), "Snooze 10 min".into()],
        meta: String::new(),
        until: Some((until, BREAK_NOTE)),
    }
}

/// The island asking about a Share offer: who sends what (a post's name,
/// "a file"), its name and size, and how many `more` offers wait.
fn share_ask(
    id: u64,
    (who, what): (&str, &str),
    (name, bytes): (&str, u64),
    more: usize,
) -> model::Ask {
    model::Ask {
        id,
        kind: model::AskKind::Share,
        title: format!("{who} wants to send you {what}"),
        body: format!("{name} · {}", sauron::share::format_bytes(bytes)),
        buttons: vec!["Accept".into(), "Decline".into()],
        meta: match more {
            0 => String::new(),
            n => format!("{n} more"),
        },
        until: None,
    }
}

/// What the pill says of a transfer: `sending` or `receiving`, then what and
/// to or from whom.
fn transfer_words(
    t: &ShareTransfer,
    sending: &'static str,
    receiving: &'static str,
) -> (&'static str, String) {
    let what = if t.is_text {
        "Text".to_owned()
    } else {
        short_name(&t.name)
    };
    let who = short_name(&t.peer_host);
    if t.direction == TransferDirection::Send {
        (sending, format!("{what} to {who}"))
    } else {
        (receiving, format!("{what} from {who}"))
    }
}

/// Whether a transfer is on its way, with a size to go by.
fn moving(t: &ShareTransfer) -> bool {
    matches!(t.state, TransferState::Active { .. }) && t.total_bytes > 0
}

/// A file's name for the pill: its start and its end, on one line, nothing
/// in it that turns the words around (it's another post's to choose).
fn short_name(name: &str) -> String {
    let plain: Vec<char> = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    if plain.len() <= 22 {
        return plain.into_iter().collect();
    }
    let (start, end) = (&plain[..12], &plain[plain.len() - 9..]);
    let start: String = start.iter().collect();
    format!("{}…{}", start.trim_end(), end.iter().collect::<String>())
}

impl App {
    /// A transfer moved on: the pill follows the first one until it ends,
    /// and says what it is as it starts.
    pub(in crate::app) fn follow_transfer(&mut self) {
        let followed = self.desktop_clock.transfer;
        let mut all = self.share.transfers.iter();
        if all.any(|t| Some(t.id) == followed && moving(t)) {
            return;
        }
        let next = self.share.transfers.iter().find(|t| moving(t));
        self.desktop_clock.transfer = next.map(|t| t.id);
        if let Some(t) = next.filter(|_| self.c.desktop_clock.tools.share) {
            let (title, detail) = transfer_words(t, "Sending", "Receiving");
            self.tell(Kind::Starts, title, detail, Instant::now());
        }
    }

    /// A transfer is done, all of it: the pill says so. The moment's id.
    pub(in crate::app) fn transfer_moment(&mut self, id: u64) -> Option<u64> {
        if !self.c.desktop_clock.tools.share {
            return None;
        }
        let t = self.share.transfers.iter().find(|t| t.id == id)?;
        if !matches!(t.state, TransferState::Done { .. }) || !t.left_out.is_empty() {
            return None;
        }
        let sent = t.direction == TransferDirection::Send;
        let (title, detail) = transfer_words(t, "Sent", "Received");
        self.tell(Kind::Arrived { sent }, title, detail, Instant::now())
    }

    /// The Focus timer as the island shows it: while it runs, or is paused
    /// part way; not once it's done or reset.
    pub(super) fn focus_for_island(&self) -> Option<model::FocusNow> {
        use crate::app::focus::{Mode, ROUNDS};
        let f = &self.focus;
        let t = &f.timer;
        if !(t.running || t.elapsed != 0. && !t.finished) {
            return None;
        }
        let label = match t.mode {
            Mode::Flow => "Flow".to_owned(),
            Mode::Sprint => "Sprint".to_owned(),
            Mode::Pomodoro if t.work => format!("Pomodoro · round {} of {ROUNDS}", t.round),
            Mode::Pomodoro => "Pomodoro · break".to_owned(),
        };
        Some(model::FocusNow {
            elapsed_ms: (t.elapsed * 1000.) as i64,
            length_secs: t.length().map(|l| l as u64),
            running: t.running,
            // Paused, it doesn't move: no tick to count on from.
            at: f.last_tick.filter(|_| t.running),
            label,
            rest: t.mode == Mode::Pomodoro && !t.work,
            task: f.attached_task().map(|t| t.title.clone()),
        })
    }

    /// The pill is to say this for a moment: its id. None while the island
    /// is off.
    fn tell(&mut self, kind: Kind, title: &str, detail: String, now: Instant) -> Option<u64> {
        self.desktop_clock.link.as_ref()?;
        let all = &mut self.desktop_clock.moments;
        all.retain(|m| now < m.until);
        let m = Moment::new(kind, title, detail, now);
        let id = m.id;
        all.push(m);
        Some(id)
    }

    /// An eye break begins (`now`), or was put off, from the island's note:
    /// the pill says which.
    pub(in crate::app) fn break_moment(&mut self, now: bool) {
        let (title, detail) = if now {
            ("Eye break", "20 seconds")
        } else {
            ("Snoozed", "10 minutes")
        };
        self.tell(Kind::Eyes, title, detail.into(), Instant::now());
    }

    /// A tour just closed: the pill lights up once, where it sits.
    pub(in crate::app) fn island_here(&mut self) {
        self.tell(Kind::Here, "", String::new(), Instant::now());
    }

    /// Whether the pill can be slid to dim the screen: on the top bar, and
    /// there to be seen.
    pub(in crate::app) fn pill_slides(&self) -> bool {
        let placed = matches!(x11::last_placed(), Some(x11::Placed::TopBar));
        // (Tests draw no island.)
        self.c.desktop_clock.docked && (placed || cfg!(test)) && self.island_shows(true)
    }

    /// Whether the pill could say so now: it asks nothing, and nothing
    /// keeps it quiet.
    pub(in crate::app) fn pill_can_teach(&self) -> bool {
        self.pill_slides() && self.island_hidden().is_none() && self.island_ask().is_none()
    }

    /// The pill says that it dims the screen, and how; then it shows it.
    pub(in crate::app) fn teach_slider(&mut self) {
        let now = Instant::now();
        self.eyes.taught = Some(now);
        // One is enough.
        self.desktop_clock
            .moments
            .retain(|m| m.kind != Kind::Slides);
        self.tell(Kind::Slides, "Point at the time", "to dim".into(), now);
    }

    /// The first time the screen is dimmed or breaks are on, the pill says
    /// so by itself, once. Something else had the pill all along: again
    /// later, until it's back to say it did ([`model::EyesCmd::Known`]).
    pub(in crate::app) fn teach_slider_once(&mut self) {
        let ec = &self.c.eye_comfort;
        let on = ec.dim_enabled || ec.reminder_enabled;
        let said = |t: Instant| t.elapsed() < TEACHES_AGAIN;
        if self.c.eye_slider_seen
            || !on
            || self.eyes.held
            || self.eyes.taught.is_some_and(said)
            || !self.pill_can_teach()
        {
            return;
        }
        self.teach_slider();
    }

    /// It's known from here on: no need to say it.
    pub(in crate::app) fn know_slider(&mut self) {
        if !std::mem::replace(&mut self.c.eye_slider_seen, true) {
            self.ui_dirty_at = Some(Instant::now());
        }
    }

    /// The Focus timer came to the end of something `planned` minutes long.
    pub(in crate::app) fn focus_moment(
        &mut self,
        event: crate::app::focus::TimerEvent,
        planned: u32,
    ) -> Option<u64> {
        use crate::app::focus::{TimerEvent, ROUNDS};
        if !self.c.desktop_clock.tools.focus {
            return None;
        }
        let minutes = |n: u32| format!("{n} minute{}", if n == 1 { "" } else { "s" });
        let (kind, title, detail) = match event {
            TimerEvent::SprintFinished => (Kind::Focus, "Focus done", minutes(planned)),
            TimerEvent::BreakStarted { break_min, .. } => {
                (Kind::Rest, "Focus done", format!("{break_min} min break"))
            }
            TimerEvent::BreakEnded { round } => (
                Kind::Focus,
                "Back to focus",
                format!("round {round} of {ROUNDS}"),
            ),
            TimerEvent::PomodoroFinished => {
                (Kind::Focus, "Focus done", format!("all {ROUNDS} rounds"))
            }
        };
        self.tell(kind, title, detail, Instant::now())
    }

    /// Each second: the pill says so when the time logged reaches today's
    /// target or the week's goal.
    pub(super) fn watch_goals(&mut self, now: Instant, wall: chrono::DateTime<chrono::Local>) {
        let goal = self.weekly_goal_secs();
        let p = self.c.desktop_clock;
        let Some(sample) = self.desktop_clock.sample else {
            return;
        };
        let Some(t) = sample.project(now, wall, goal) else {
            return;
        };
        let need = p
            .show_need
            .then(|| t.week.today_need(goal, p.need_weekdays));
        let reached = self.desktop_clock.goals.look(Hours {
            date: sample.date,
            active: t.active,
            before: t.week.total_secs.saturating_sub(t.active),
            need: need.flatten(),
            goal,
        });
        let hm = |secs| sauron::logtime::format_hm(secs, true);
        match reached {
            Some(Reached::Today) => {
                self.tell(Kind::Goal, "Today's target done", hm(t.active), now);
            }
            Some(Reached::Week) => {
                self.tell(
                    Kind::Goal,
                    "Weekly goal reached",
                    hm(t.week.total_secs),
                    now,
                );
            }
            None => {}
        }
    }

    /// Whether the island is on screen to stand in for a tool's own window
    /// (`on`: the tool's switch in Settings › Island).
    /// It counts only while its loop still runs: one that stopped drawing
    /// can't show anything.
    pub(in crate::app) fn island_shows(&self, on: bool) -> bool {
        on && self.c.desktop_clock.enabled
            && self.desktop_clock.shown
            && self
                .desktop_clock
                .link
                .as_ref()
                .is_some_and(|l| l.beat.fresh(Instant::now()))
    }

    /// Take an alert into the island, if it can show it: it asks there
    /// until it's answered, or hides by itself ([`alert_hides`]).
    /// Otherwise it goes back.
    pub(in crate::app) fn island_alert(
        &mut self,
        m: crate::app::Modal,
    ) -> Result<(), crate::app::Modal> {
        if !self.island_shows(self.c.desktop_clock.tools.alerts)
            || self.desktop_clock.alert.is_some()
            || self.alert_told(&m).is_none()
        {
            return Err(m);
        }
        self.desktop_clock.asks += 1;
        self.desktop_clock.alert = Some((ASK_ALERT | self.desktop_clock.asks, m));
        Ok(())
    }

    /// Whether an alert has the island: nothing else it asks can be seen
    /// until that one is answered.
    pub(in crate::app) fn island_alerting(&self) -> bool {
        self.desktop_clock.alert.is_some() && self.island_shows(self.c.desktop_clock.tools.alerts)
    }

    /// The note before an eye break, in the island if it can show it:
    /// the break starts in 30 seconds unless it's snoozed.
    pub(in crate::app) fn island_note(&mut self) -> bool {
        if !self.island_shows(self.c.desktop_clock.tools.breaks) || self.island_alerting() {
            return false;
        }
        self.desktop_clock.asks += 1;
        self.desktop_clock.note = Some((
            ASK_BREAK | self.desktop_clock.asks,
            Instant::now() + BREAK_NOTE,
        ));
        true
    }

    /// Whether Share's offers are answered in the island.
    pub(in crate::app) fn island_takes_offers(&self) -> bool {
        self.island_shows(self.c.desktop_clock.tools.share) && !self.island_alerting()
    }

    /// What the island asks: an alert first, then the eye break's note,
    /// then a Share offer, then hours that can't be saved, then Attendo's
    /// sign-in.
    pub(super) fn island_ask(&self) -> Option<model::Ask> {
        if let Some((id, m)) = &self.desktop_clock.alert {
            return self.alert_ask(*id, m, self.pending.len());
        }
        if let Some((id, until)) = self.desktop_clock.note {
            return Some(break_ask(id, until));
        }
        let offer = self
            .share
            .first_offer()
            .filter(|_| self.island_takes_offers());
        let Some(t) = offer else {
            return self.space_ask().or_else(|| self.sign_in_ask());
        };
        let what = if t.is_text {
            "a text snippet"
        } else if t.is_dir {
            "a folder"
        } else {
            "a file"
        };
        let more = self.share.pending_offers().saturating_sub(1);
        Some(share_ask(
            share_ask_id(t.id),
            (&t.peer_host, what),
            (&t.name, t.total_bytes),
            more,
        ))
    }

    /// What to say about saving the hours: a title, and why.
    pub(in crate::app) fn space_text(&self) -> Option<(&'static str, &'static str)> {
        use sauron::logtime::Saving;
        match self.logtime.snap.saving {
            Saving::Fine => None,
            Saving::Low => Some((
                "Your home folder is almost full",
                "Once it's full, your hours can't be saved.",
            )),
            Saving::Full => Some((
                "Your hours aren't being saved",
                "Your home folder is full. Free some space.",
            )),
            Saving::Failed => Some((
                "Your hours aren't being saved",
                "Sauron can't write to your home folder.",
            )),
        }
    }

    /// The island saying so, until it's answered or fine again.
    fn space_ask(&self) -> Option<model::Ask> {
        let id = self.desktop_clock.space?;
        let (title, body) = self.space_text()?;
        Some(model::Ask {
            id,
            kind: model::AskKind::Space,
            title: title.into(),
            body: body.into(),
            buttons: vec!["Open home folder".into(), "OK".into()],
            meta: String::new(),
            until: None,
        })
    }

    /// The hours can't be saved, or soon won't be: the island says so, or
    /// a notification does when there's no island.
    pub(in crate::app) fn island_space(&mut self) -> Task<Msg> {
        if self.island_can_tell() {
            self.desktop_clock.asks += 1;
            self.desktop_clock.space = Some(ASK_SPACE | self.desktop_clock.asks);
            return Task::none();
        }
        let said = self
            .space_text()
            .map(|(title, why)| format!("{title}. {why}"));
        crate::app::system::notify(said.into_iter().collect())
    }

    /// Whether what it's given to say will be seen before long: not while
    /// it waits for a display that can have it.
    fn island_can_tell(&self) -> bool {
        self.island_usable() && self.desktop_clock.waiting.is_none()
    }

    /// The island asking to sign in to Attendo again, until it's answered
    /// or done elsewhere.
    fn sign_in_ask(&self) -> Option<model::Ask> {
        let id = self
            .desktop_clock
            .sign_in
            .filter(|_| self.attendo.view.needs_sign_in())?;
        Some(model::Ask {
            id,
            kind: model::AskKind::Attendo,
            title: "Sign in to Attendo again".into(),
            body: "Your hours and target may be off until then.".into(),
            buttons: vec!["Sign in".into(), "Later".into()],
            meta: String::new(),
            until: None,
        })
    }

    /// Attendo's session ran out: the island asks to sign in again, or a
    /// notification says it when there's no island.
    pub(in crate::app) fn island_sign_in(&mut self) -> Task<Msg> {
        if self.island_can_tell() {
            self.desktop_clock.asks += 1;
            self.desktop_clock.sign_in = Some(ASK_ATTENDO | self.desktop_clock.asks);
            return Task::none();
        }
        crate::app::system::notify(vec![
            "Your Attendo session expired. Sign in again in Log time.".into(),
        ])
    }

    /// Attendo's sign-in window, asked for from the island.
    pub(super) fn attendo_sign_in(&mut self) -> Task<Msg> {
        if !self.attendo.view.needs_sign_in() {
            return Task::none();
        }
        self.update(Msg::Attendo(crate::app::attendo::Command::SignIn))
    }

    /// Attendo's own window on the days it left out, asked for from the
    /// island.
    pub(super) fn attendo_count_day(&mut self) -> Task<Msg> {
        if self.attendo.view.needs_sign_in() {
            return Task::none();
        }
        self.update(Msg::Attendo(crate::app::attendo::Command::Profile))
    }

    /// The island asking about the alert `m`, with `waiting` more behind it.
    fn alert_ask(&self, id: u64, m: &crate::app::Modal, waiting: usize) -> Option<model::Ask> {
        let told = self.alert_told(m)?;
        let mut buttons = vec!["OK".to_owned(), "See activity".to_owned()];
        if waiting > 0 {
            buttons.push("Dismiss all".to_owned());
        }
        Some(model::Ask {
            id,
            kind: model::AskKind::Alert,
            title: told.title,
            body: told.says,
            buttons,
            meta: if waiting > 0 {
                format!("1 of {}", waiting + 1)
            } else {
                String::new()
            },
            until: self
                .desktop_clock
                .alert_until
                .filter(|(of, _)| *of == id)
                .map(|(_, until)| (until, ALERT_NOTE)),
        })
    }

    /// The ask `id` came on show with the pointer off it: an alert that
    /// hides by itself starts its countdown, from the top. None: it's
    /// covered, gone or pointed at, and the countdown stops.
    pub(super) fn island_unheld(&mut self, id: Option<u64>, now: Instant) {
        self.desktop_clock.alert_until = self
            .desktop_clock
            .alert
            .as_ref()
            .filter(|(a, m)| id == Some(*a) && alert_hides(m))
            .map(|(a, _)| (*a, now + ALERT_NOTE));
    }

    /// An alert whose countdown is over hides, and the next one waiting
    /// shows. It wasn't answered, so it still counts as unseen; Monitor
    /// keeps it in its activity.
    pub(super) fn hide_timed_alert(&mut self, now: Instant) -> Task<Msg> {
        let over = match (&self.desktop_clock.alert, self.desktop_clock.alert_until) {
            (Some((id, _)), Some((of, until))) => *id == of && now >= until,
            _ => false,
        };
        if !over {
            return Task::none();
        }
        self.desktop_clock.alert = None;
        self.desktop_clock.alert_until = None;
        match self.pending.pop_front() {
            Some(next) => self.raise(next),
            None => Task::none(),
        }
    }

    /// What Settings › Island's preview shows the island asking, and the
    /// timed thing in its pill with it: made-up ones, worded by the same
    /// code as the real ones.
    pub(in crate::app) fn island_example(
        &self,
        of: model::AskKind,
        now: Instant,
    ) -> (Option<model::Ask>, Option<model::Live>) {
        use model::{AskKind, Live};
        match of {
            AskKind::Alert => {
                let m = crate::app::Modal::Session("From 10.23.1.3, at 14:05.".into());
                let live = Live::Alert(Self::alert_short(&m));
                (self.alert_ask(ASK_ALERT, &m, 0), Some(live))
            }
            AskKind::Break => {
                // Always this far from the break: the picture stays still.
                let until = now + BREAK_NOTE.mul_f32(0.8);
                (Some(break_ask(ASK_BREAK, until)), Some(Live::Break(until)))
            }
            AskKind::Share => {
                let offer = share_ask(
                    ASK_SHARE,
                    ("c2r3p4", "a file"),
                    ("report.pdf", 2_400_000),
                    0,
                );
                (Some(offer), None)
            }
            // Not in the preview: they have no switch of their own.
            AskKind::Attendo | AskKind::Space => (None, None),
        }
    }

    /// The timed thing in the pill's Now zone, over the Focus timer.
    pub(super) fn island_live(&self) -> Option<model::Live> {
        use model::Live;
        if let Some((_, m)) = &self.desktop_clock.alert {
            return Some(Live::Alert(Self::alert_short(m)));
        }
        if let Some((_, until)) = self.desktop_clock.note {
            return Some(Live::Break(until));
        }
        if !self.c.desktop_clock.tools.share {
            return None;
        }
        // The one it shows until that one ends, then another.
        let followed = self.desktop_clock.transfer;
        let mut all = self.share.transfers.iter();
        let t = all
            .find(|t| Some(t.id) == followed && moving(t))
            .or_else(|| self.share.transfers.iter().find(|t| moving(t)))?;
        match t.state {
            sauron::share::TransferState::Active { done_bytes, .. } if t.total_bytes > 0 => {
                let percent = done_bytes.saturating_mul(100) / t.total_bytes;
                Some(Live::Transfer {
                    id: t.id,
                    sent: t.direction == TransferDirection::Send,
                    percent: percent.min(100) as u8,
                })
            }
            _ => None,
        }
    }

    /// An alert in a word or two, for the pill.
    fn alert_short(m: &crate::app::Modal) -> String {
        use crate::app::Modal;
        match m {
            Modal::Threat(..) => "Remote access".into(),
            Modal::Session(_) => "Remote login".into(),
            Modal::Foreign(_) => "Someone else".into(),
            Modal::Program(_) => "Screen shared".into(),
            Modal::Screenshot(_) => "Screenshot".into(),
            Modal::Recording(_) => "Recording".into(),
            Modal::Device(sauron::devices::Device::Camera, _) => "Camera on".into(),
            Modal::Device(sauron::devices::Device::Microphone, _) => "Microphone on".into(),
            _ => "Alert".into(),
        }
    }

    /// The camera and the screen, while something uses them.
    pub(in crate::app) fn island_privacy(&self) -> model::Privacy {
        let screen = (!self.sharers.is_empty()).then(|| {
            let mut tools: Vec<&str> = self.sharers.iter().map(|s| s.tool).collect();
            tools.dedup();
            (
                tools.join(", "),
                self.desktop_clock.screen_since.clone().unwrap_or_default(),
            )
        });
        model::Privacy {
            camera: self
                .desktop_clock
                .camera
                .clone()
                .filter(|_| self.camera_in_use && !self.own_camera_use),
            screen,
        }
    }

    /// What waited to be said in an island that failed, or was turned off:
    /// notifications say it.
    fn say_without_island(&mut self) -> Task<Msg> {
        if self.island_can_tell() {
            return Task::none();
        }
        let space = match self.desktop_clock.space.take() {
            Some(_) => self.island_space(),
            None => Task::none(),
        };
        match self.desktop_clock.sign_in.take() {
            Some(_) if self.attendo.view.needs_sign_in() => {
                Task::batch([space, self.island_sign_in()])
            }
            _ => space,
        }
    }

    /// The island came on screen or went: what it was asking goes to
    /// Sauron's own windows while it can't be seen, or its tool's switch
    /// is off.
    pub(in crate::app) fn settle_island(&mut self) -> Task<Msg> {
        let said = self.say_without_island();
        // The note before an eye break: its own window, also once an alert
        // has the island, unless the screen is locked (the break then waits
        // anyway).
        let note = if self.desktop_clock.note.is_some()
            && (!self.island_shows(self.c.desktop_clock.tools.breaks) || self.island_alerting())
            && !self.logtime.snap.currently_locked
        {
            self.desktop_clock.note = None;
            self.launch_eye_warning()
        } else {
            Task::none()
        };
        let note = Task::batch([said, note]);
        if self.island_shows(self.c.desktop_clock.tools.alerts) {
            return note;
        }
        match self.desktop_clock.alert.take() {
            Some((_, m)) => Task::batch([note, self.raise(m)]),
            None => note,
        }
    }

    /// A button on what the island asked.
    pub(super) fn island_answer(&mut self, id: u64, button: usize) -> Task<Msg> {
        match id & ASK_KIND {
            ASK_ALERT
                if self
                    .desktop_clock
                    .alert
                    .as_ref()
                    .is_some_and(|(a, _)| *a == id) =>
            {
                let alert = self.desktop_clock.alert.take();
                let mut tasks = Vec::new();
                match button {
                    // OK: this one is done.
                    0 => {
                        if let Some((_, alert)) = alert {
                            self.answered(self.alert_seen(&alert));
                        }
                    }
                    // See activity: what it's about, in Sauron's window.
                    1 => {
                        self.focused = true;
                        tasks.push(self.bring_up(Tab::Monitor));
                        let area = alert.as_ref().and_then(|(_, m)| Self::alert_area(m));
                        tasks.push(self.show_area(area));
                    }
                    // Dismiss all.
                    _ => {
                        self.pending.clear();
                        self.all_seen();
                    }
                }
                if self.pending.is_empty() {
                    self.unseen = 0;
                }
                if let Some(next) = self.pending.pop_front() {
                    tasks.push(self.raise(next));
                }
                Task::batch(tasks)
            }
            ASK_BREAK if self.desktop_clock.note.is_some_and(|(n, _)| n == id) => {
                use crate::eye_popup::WarningChoice;
                self.desktop_clock.note = None;
                self.break_moment(button == 0);
                let choice = if button == 0 {
                    WarningChoice::Start
                } else {
                    WarningChoice::Snooze(10)
                };
                self.update(Msg::EyeWarningClosed(Ok(choice)))
            }
            ASK_SPACE if self.desktop_clock.space == Some(id) => {
                self.desktop_clock.space = None;
                if button == 0 {
                    self.update(Msg::OpenFolder(self.p.home_dir.clone()))
                } else {
                    Task::none()
                }
            }
            ASK_ATTENDO if self.desktop_clock.sign_in == Some(id) => {
                self.desktop_clock.sign_in = None;
                if button == 0 {
                    self.attendo_sign_in()
                } else {
                    Task::none()
                }
            }
            ASK_SHARE => {
                let Some(t) = self
                    .share
                    .first_offer()
                    .filter(|t| share_ask_id(t.id) == id)
                    .map(|t| t.id)
                else {
                    return Task::none();
                };
                if button != 0 {
                    return self.update(Msg::ShareDecline(t));
                }
                let accept = self.update(Msg::ShareAccept(t));
                // It couldn't be taken as it is (the Vault is locked, no
                // room): Share says why, in Sauron's window.
                let waiting = self.share.transfers.iter().any(|x| {
                    x.id == t && matches!(x.state, sauron::share::TransferState::PendingAccept)
                });
                if waiting {
                    let up = self.bring_up(Tab::Share);
                    return Task::batch([accept, up]);
                }
                accept
            }
            _ => Task::none(),
        }
    }

    /// Sauron's window, on `tab`.
    pub(super) fn bring_up(&mut self, tab: Tab) -> Task<Msg> {
        // Asked for a page: What's new, left open, makes way.
        self.end_news();
        let go = self.update(Msg::Tab(tab));
        Task::batch([go, crate::app::show_window()])
    }

    /// A button on the island's Focus card.
    pub(super) fn island_focus(&mut self, cmd: model::FocusCmd) -> Task<Msg> {
        use crate::app::update::focus::FocusMsg;
        match cmd {
            model::FocusCmd::Toggle => return self.update(Msg::Flow(FocusMsg::Toggle)),
            model::FocusCmd::Stop => {
                let minutes = (self.focus.timer.worked().max(0.) / 60.).round().max(1.) as u32;
                let detail = format!("{minutes} minute{}", if minutes == 1 { "" } else { "s" });
                self.tell(Kind::Stopped, "Focus stopped", detail, Instant::now());
                return self.update(Msg::Flow(FocusMsg::Reset));
            }
            model::FocusCmd::More => self.focus.timer.more(300.),
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::short_name;

    #[test]
    fn a_long_file_name_keeps_its_start_and_its_end() {
        assert_eq!(short_name("report.pdf"), "report.pdf");
        let short = short_name("minishell-final-version-really-final.tar.gz");
        assert_eq!(short, "minishell-fi…al.tar.gz");
        // Nothing that turns the words around, or a line of its own.
        assert_eq!(short_name("a\u{202e}fdp\n.exe"), "afdp.exe");
    }
}
