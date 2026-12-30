//! Detector results to alerts: sessions, logins, programs, network,
//! screenshots, devices; and the periodic Tick.

use super::super::{halo, told::Told, App, Detector, Modal, Msg, Switch};
use iced::Task;
use sauron::{
    cli::Tab,
    config::Config,
    net_watch::{viewer_connecting, Peer},
    procs::Sharer,
    vault,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

mod filters;
mod ignored;

use filters::{ignored_remote_label, ignored_viewer_left, is_routine_bocal_ssh};
pub(in crate::app) use ignored::IgnoredTally;
#[cfg(test)]
pub(in crate::app) use ignored::{SUMMARY_EVENT, SUMMARY_EVERY};

/// How long a screenshot alert stands in for the sharing-program alert of
/// the same program, and is kept to check that.
const SHOT_MEMORY: Duration = Duration::from_secs(60);
/// When an alert was detected, as its window shows it (two spaces apart).
const ALERT_TIME_FMT: &str = "%F  %T";
/// The island's "since" times.
const CLOCK_FMT: &str = "%H:%M";
/// Clock ticks between readings of the vault's state while the window
/// shows, and while it's hidden. Each reading looks at the mounts and the
/// encrypted folders on disk; folders opened or locked by Sauron itself are
/// read again at once either way.
const VAULT_READ_TICKS: u32 = 2;
const VAULT_READ_TICKS_HIDDEN: u32 = 10;

/// After an alert window failed, alerts stay in Sauron's own for this long.
const ALERT_WINDOW_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

impl App {
    /// Whether what an area watches for, seen or not, is still going on:
    /// someone connected, or a program that can share the screen.
    pub(in crate::app) fn still_there(&self, area: usize) -> bool {
        match area {
            0 => {
                self.sessions
                    .iter()
                    .any(|id| ignored_remote_label(&self.c, id).is_none())
                    || (self.tcp_enabled() && self.someone_connected)
            }
            1 => !self.sharers.is_empty(),
            _ => false,
        }
    }
}

impl App {
    pub(super) fn handle_monitoring(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Sessions(generation, result) => {
                if generation != self.session_generation
                    || !self.c.monitoring
                    || !self.c.watch_sessions
                {
                    return Task::none();
                }
                if self.sessions_unavailable != result.is_err() {
                    self.sessions_unavailable = result.is_err();
                    let status = if self.sessions_unavailable {
                        "Remote login monitoring unavailable"
                    } else {
                        "Remote login monitoring restored"
                    };
                    self.status_note(status);
                }
                if let Ok(current) = result {
                    let previous = std::mem::replace(&mut self.sessions, current);
                    let fresh: Vec<_> = self.sessions.difference(&previous).cloned().collect();
                    let mut windows = Vec::new();
                    for id in fresh {
                        if let Some(reason) = ignored_remote_label(&self.c, &id) {
                            self.log(
                                "ignored_remote_session",
                                &format!("[ignored: {reason}] {id}"),
                            );
                            continue;
                        }
                        if self.already_reported(&id) {
                            continue;
                        }
                        let detail =
                            format!("Someone is signed in to this computer remotely: {id}.");
                        let told = Told::session(&id);
                        self.alert(detail.clone(), Detector::Sessions, &told);
                        self.log("remote_session", &detail);
                        if self.c.auto_alert_modal {
                            windows.push(self.raise(Modal::Session(told)));
                        }
                    }
                    return Task::batch(windows);
                }
            }
            Msg::Foreign(activity) => {
                if !self.c.monitoring || !self.c.watch_sessions {
                    return Task::none();
                }
                // Keep the full command in audit.log (0600); the alert gets the readable summary.
                let record = activity.record();
                if self.c.allow_bocal && is_routine_bocal_ssh(&activity) {
                    self.log(
                        "ignored_foreign_activity",
                        &format!("[ignored: {}] {record}", Config::bocal_label()),
                    );
                    return Task::none();
                }
                self.log("foreign_activity", &record);
                // Console (tty) activity, and sudo or passwd in the person's
                // own terminal, go to the audit log only, with no alert or
                // activity line.
                let console = activity.reason == sauron::foreign::Reason::Terminal
                    && activity.tty.starts_with("tty");
                let own = activity.maybe_normal == Some(sauron::foreign::OWN_TERMINAL);
                if console || own {
                    return Task::none();
                }
                let detail = activity.summary();
                let told = Told::foreign(&activity);
                self.alert(detail, Detector::Sessions, &told);
                if self.c.auto_alert_modal {
                    return self.raise(Modal::Foreign(told));
                }
            }
            Msg::Login(login) => {
                if !self.c.monitoring || !self.c.watch_sessions {
                    return Task::none();
                }
                let words = login.describe(&self.user_name);
                if let Some(reason) = ignored_remote_label(&self.c, &words) {
                    self.log(
                        "ignored_remote_login",
                        &format!("[ignored: {reason}] {words}"),
                    );
                    return Task::none();
                }
                self.log(
                    if login.here || login.own_tmux {
                        "local_login"
                    } else {
                        "remote_login"
                    },
                    &words,
                );
                if login.own_tmux || self.already_reported(&words) {
                    return Task::none();
                }
                let detail = format!(
                    "{words}. It's in the computer's login records, even if it already ended."
                );
                let told = Told::login(&login, &self.user_name);
                self.alert(detail, Detector::Sessions, &told);
                if self.c.auto_alert_modal {
                    return self.raise(Modal::Session(told));
                }
            }
            Msg::Processes(generation, result) => {
                if generation != self.process_generation
                    || !self.c.monitoring
                    || !self.c.watch_processes
                {
                    return Task::none();
                }
                if self.processes_unavailable != result.is_err() {
                    self.processes_unavailable = result.is_err();
                    let status = if self.processes_unavailable {
                        "Program monitoring unavailable"
                    } else {
                        "Program monitoring restored"
                    };
                    self.status_note(status);
                }
                let Ok(scan) = result else {
                    return Task::none();
                };
                if self.processes_hidden != scan.hidden {
                    self.processes_hidden = scan.hidden;
                    let status = if scan.hidden {
                        "Other users' programs are hidden from your account (hidepid). Program monitoring only sees your own."
                    } else {
                        "Other users' programs are visible again"
                    };
                    self.status_note(status);
                }
                self.last_check = Some(Instant::now());
                let current: BTreeSet<Sharer> = scan.found.into_iter().collect();
                let previous = std::mem::replace(&mut self.sharers, current.clone());
                // Since when the screen is shared, for the island.
                if current.is_empty() {
                    self.desktop_clock.screen_since = None;
                } else if previous.is_empty() || self.desktop_clock.screen_since.is_none() {
                    self.desktop_clock.screen_since =
                        Some(chrono::Local::now().format(CLOCK_FMT).to_string());
                }
                for gone in previous.difference(&current) {
                    let detail =
                        format!("{} stopped ({}, pid {})", gone.tool, gone.program, gone.pid);
                    self.entry(detail.clone());
                    let _ = self.audit.log_event("sharing_program_stopped", &detail);
                }
                let fresh: Vec<_> = self.sharers.difference(&previous).cloned().collect();
                let mut windows = Vec::new();
                for sharer in fresh {
                    let detail = sharer.detail();
                    let told = Told::sharer(&sharer);
                    self.alert(detail.clone(), Detector::Programs, &told);
                    self.log("sharing_program", &detail);
                    // Its screenshot alert already put up a window.
                    let shown = self
                        .recent_shots
                        .get(&sharer.pid)
                        .is_some_and(|t| t.elapsed() < SHOT_MEMORY);
                    if self.c.auto_alert_modal && !shown {
                        windows.push(self.raise(Modal::Program(told)));
                    }
                }
                return Task::batch(windows);
            }
            Msg::Tick => {
                self.ticks = self.ticks.wrapping_add(1);
                // Frames stop while the window has no focus, so the tick
                // also takes the faded welcome away: left up, its invisible
                // layer would swallow every click.
                self.drop_left_welcome();
                // A locked screen: a near miss from before can't be learned.
                // Otherwise one goes once stale, or after a suspend.
                if self.logtime.snap.currently_locked {
                    vault::face::forget_look();
                } else {
                    vault::face::expire_looks();
                }
                let face = Task::batch([self.tick_face_changed(), self.tick_face_check()]);
                self.tick_learn_look();
                // A face check in progress may be waiting for a hidden camera.
                self.camera_hidden = self.busy
                    && Self::uses_camera(self.modal.as_ref())
                    && vault::face::camera_hidden();
                if let Some((halo::Kind::Looking | halo::Kind::Hidden, _, purpose)) = self.halo {
                    if self.busy {
                        let kind = if self.camera_hidden {
                            halo::Kind::Hidden
                        } else {
                            halo::Kind::Looking
                        };
                        self.set_halo(kind, purpose);
                    }
                }
                self.poll_recognised();
                let mut vault = Task::none();
                if self.ticks.is_multiple_of(self.vault_read_ticks()) {
                    vault = self.refresh_vault_in_background();
                }
                // Notice the camera being switched on or off while a face
                // sheet is open (never while the camera is in use).
                if self.ticks.is_multiple_of(2)
                    && !self.busy
                    && Self::uses_camera(self.modal.as_ref())
                {
                    self.camera_on = vault::face::camera_on();
                }
                self.expire_pass_grace();
                if self.ignored.due() {
                    self.write_ignored();
                }
                if self
                    .ui_dirty_at
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(1))
                {
                    self.ui_dirty_at = None;
                    self.save();
                }
                if self
                    .flash
                    .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3))
                {
                    self.flash = None;
                }
                if self.c.monitoring && self.tcp_enabled() {
                    // Watched continuously in the background.
                    self.last_check = Some(Instant::now());
                }
                let focus_cmd = self.focus_tick();
                // An island that stopped drawing: its asks go to windows.
                let island = self.island_tick();
                return Task::batch([
                    focus_cmd,
                    self.tick_eye_break(),
                    self.attendo_tick(),
                    vault,
                    island,
                    face,
                ]);
            }
            Msg::VaultRead(read, state) => self.vault_read(read, state),
            Msg::Network {
                previous,
                peers,
                closed,
                ignored,
                vnc_events,
            } => {
                if !self.c.monitoring || !self.tcp_enabled() {
                    return Task::none();
                }
                self.last_check = Some(Instant::now());
                let (now, connected) = {
                    let watch = self.watch.lock().unwrap_or_else(|e| e.into_inner());
                    (watch.unavailable, watch.someone_connected())
                };
                self.someone_connected = connected;
                for (i, family) in ["IPv4", "IPv6"].iter().enumerate() {
                    if previous[i] != now[i] {
                        let state = if now[i] { "unavailable" } else { "restored" };
                        let detail = format!("{family} TCP monitoring {state}");
                        self.status_note(&detail);
                    }
                }
                let mut windows = Vec::new();
                self.log_waits();
                // Counted, and written once an hour (see `ignored`).
                for (_, reason) in ignored {
                    self.ignored.count(&reason, &self.audit);
                }
                for peer in closed {
                    self.log("connection_closed", &peer.closed_detail());
                }
                for line in vnc_events {
                    // A viewer connecting is already reported with its
                    // connection; failed passwords and departures are new.
                    // From an ignored address, only the passwords are.
                    if viewer_connecting(&line) || ignored_viewer_left(&self.c, &line) {
                        self.log("x11vnc", &line);
                        continue;
                    }
                    let detail = format!("x11vnc screen sharing activity: {line}");
                    let told = Told::viewer(&line);
                    self.alert(detail, Detector::Vnc, &told);
                    self.log("x11vnc", &line);
                    if self.c.auto_alert_modal {
                        windows.push(self.raise(Modal::Program(told)));
                    }
                }
                for peer in peers {
                    let time = chrono::Local::now().format(ALERT_TIME_FMT).to_string();
                    let mut detail = peer.detail();
                    if !peer.from_log() && !peer.outbound {
                        if let Some(label) = self.c.custom_ports.get(&peer.local) {
                            detail = format!("{detail} · {label}");
                        }
                    }
                    let detector = Detector::for_protocol(peer.protocol);
                    let threat = Modal::Threat(peer, time);
                    let told = self.alert_told(&threat).unwrap_or_default();
                    self.alert(detail.clone(), detector, &told);
                    self.log("remote_connection", &detail);
                    if self.c.auto_alert_modal {
                        windows.push(self.raise(threat));
                    }
                }
                self.log_together();
                return Task::batch(windows);
            }
            Msg::Simulate => {
                let peer = Peer {
                    protocol: "VNC",
                    ip: [192, 0, 2, 42].into(),
                    remote: 51920,
                    local_ip: [127, 0, 0, 1].into(),
                    local: 5900,
                    outbound: false,
                    state: "ESTAB",
                    owner: None,
                };
                let detail = format!("Test alert · {}", peer.detail());
                let time = chrono::Local::now().format(ALERT_TIME_FMT).to_string();
                let threat = Modal::Threat(peer, time);
                let told = self.alert_told(&threat).unwrap_or_default();
                self.alert(detail, Detector::Vnc, &told);
                return self.raise(threat);
            }
            Msg::Ack => self.all_seen(),
            Msg::AckArea(area) => {
                self.area_seen(area.min(2));
                if matches!(self.modal, Some(Modal::Status(_))) {
                    self.ask.worked = Some("All seen");
                    self.next();
                }
            }
            Msg::ShowActivity => {
                // Gone to look: it stays marked there until it's seen.
                let area = self.modal.as_ref().and_then(Self::alert_area);
                self.modal = None;
                let go = self.update(Msg::Tab(Tab::Monitor));
                self.next();
                return Task::batch([go, self.show_area(area)]);
            }
            Msg::DismissAlerts => {
                self.pending.clear();
                self.all_seen();
                return self.update(Msg::Close);
            }
            Msg::ResumeChecks => {
                return self.update(Msg::Toggle(Switch::Monitoring, true));
            }
            Msg::WatchArea(area) => {
                let switches: &[Switch] = match area {
                    0 => &[Switch::Vnc, Switch::Ssh, Switch::Tools, Switch::Sessions],
                    1 => &[Switch::Processes],
                    _ => &[Switch::Devices, Switch::Screenshots],
                };
                let on = switches.iter().map(|s| Msg::Toggle(*s, true));
                let tasks: Vec<_> = on.map(|msg| self.update(msg)).collect();
                return Task::batch(tasks);
            }
            Msg::Screenshot(event) => {
                use sauron::screenshots::Event;
                if !self.c.monitoring || !self.c.screenshot_alerts {
                    return Task::none();
                }
                match event {
                    Event::Watching => self.screenshots_unavailable = false,
                    Event::Notice(note) => {
                        self.status_note(&note);
                    }
                    Event::Saved(saved) => {
                        let detail = saved.detail();
                        let told = Told::saved(&saved);
                        self.alert(detail.clone(), Detector::Screenshots, &told);
                        self.log(
                            if saved.recording {
                                "screen_recording"
                            } else {
                                "screenshot"
                            },
                            &detail,
                        );
                        if self.c.auto_alert_modal {
                            let alert = if saved.recording {
                                Modal::Recording(told)
                            } else {
                                Modal::Screenshot(told)
                            };
                            return self.raise(alert);
                        }
                    }
                    Event::RecordingAsked(shot) => {
                        let detail = shot.recording_detail();
                        let told = Told::recorder(&shot);
                        self.alert(detail.clone(), Detector::Screenshots, &told);
                        self.log("screen_recording", &detail);
                        if self.c.auto_alert_modal {
                            return self.raise(Modal::Recording(told));
                        }
                    }
                    Event::Unavailable(why) => {
                        if !self.screenshots_unavailable {
                            self.screenshots_unavailable = true;
                            self.status_note(&why);
                        }
                    }
                    Event::Shot(shot) => {
                        // A program already reported as sharing the screen
                        // needs no second alert for the same capture.
                        if shot
                            .pid
                            .is_some_and(|pid| self.sharers.iter().any(|s| s.pid == pid))
                        {
                            return Task::none();
                        }
                        let now = Instant::now();
                        self.recent_shots
                            .retain(|_, t| now.duration_since(*t) < SHOT_MEMORY);
                        if let Some(pid) = shot.pid {
                            self.recent_shots.insert(pid, now);
                        }
                        let detail = shot.detail();
                        let told = Told::shot(&shot);
                        self.alert(detail.clone(), Detector::Screenshots, &told);
                        self.log("screenshot", &detail);
                        if self.c.auto_alert_modal {
                            return self.raise(Modal::Screenshot(told));
                        }
                    }
                }
            }
            Msg::Devices(event) => {
                use sauron::devices::{Device, Event, User};
                if !self.c.monitoring || !self.c.device_alerts {
                    return Task::none();
                }
                let own = std::process::id();
                match event {
                    Event::On {
                        device,
                        users,
                        stopped,
                    } => {
                        match device {
                            Device::Camera => self.camera_in_use = !stopped,
                            Device::Microphone => self.microphone_in_use = !stopped,
                        }
                        let others: Vec<&User> = users.iter().filter(|u| u.pid != own).collect();
                        // Sauron's own face check is not news.
                        if device == Device::Camera && others.is_empty() && !users.is_empty() {
                            self.own_camera_use = true;
                            return Task::none();
                        }
                        // Who has the camera, and since when, for the island.
                        if device == Device::Camera {
                            if stopped {
                                self.desktop_clock.camera = None;
                            } else {
                                let mut names: Vec<&str> =
                                    others.iter().map(|u| u.program.as_str()).collect();
                                names.dedup();
                                let who = if names.is_empty() {
                                    "an app".to_owned()
                                } else {
                                    names.join(", ")
                                };
                                let since = self
                                    .desktop_clock
                                    .camera
                                    .take()
                                    .map(|(_, at)| at)
                                    .unwrap_or_else(|| {
                                        chrono::Local::now().format(CLOCK_FMT).to_string()
                                    });
                                self.desktop_clock.camera = Some((who, since));
                            }
                        }
                        let what = device.name();
                        let who = match (others.is_empty(), stopped) {
                            (true, true) => format!(
                                "A program used your {what} for a moment and stopped before Sauron could name it."
                            ),
                            (true, false) => format!(
                                "A program you can't see (perhaps run as root) is using your {what}."
                            ),
                            (false, _) => {
                                let names: Vec<String> = others
                                    .iter()
                                    .map(|u| match u.uid {
                                        _ if u.pid == 0 => format!("{} (no process ID)", u.program),
                                        Some(uid) => {
                                            format!("{} (pid {}, uid {uid})", u.program, u.pid)
                                        }
                                        None => format!("{} (pid {})", u.program, u.pid),
                                    })
                                    .collect();
                                format!("{} is using your {what}.", names.join(", "))
                            }
                        };
                        let using: Vec<_> = others
                            .iter()
                            .map(|u| (u.program.clone(), u.pid, u.uid))
                            .collect();
                        let told = Told::device(what, &using, stopped);
                        self.alert(who.clone(), Detector::Devices, &told);
                        self.log("device_on", &who);
                        if self.c.auto_alert_modal {
                            return self.raise(Modal::Device(device, told));
                        }
                    }
                    Event::Off(device) => {
                        match device {
                            Device::Camera => {
                                self.camera_in_use = false;
                                self.desktop_clock.camera = None;
                            }
                            Device::Microphone => self.microphone_in_use = false,
                        }
                        if device == Device::Camera && std::mem::take(&mut self.own_camera_use) {
                            return Task::none();
                        }
                        let note = format!("Your {} turned off.", device.name());
                        self.entry(note.clone());
                        self.log("device_off", &note);
                    }
                }
            }
            Msg::AlertClosed(result) => {
                // The alert on show, then those sent to wait behind it.
                let held: Vec<Modal> = self
                    .alert
                    .take()
                    .into_iter()
                    .chain(self.alert_sent.drain(..))
                    .collect();
                let mut commands = Vec::new();
                // The window names the alert that was on show last.
                let looked = match &result {
                    Ok((_, Some(done))) => done.last().copied().unwrap_or(0),
                    _ => 0,
                };
                let area = held.get(looked).and_then(Self::alert_area);
                match result {
                    Ok((choice, done)) => {
                        // Gone to look at one instead: Monitor still shows
                        // that one, but not those answered before it.
                        let look = choice == crate::popup::Choice::Activity;
                        if choice != crate::popup::Choice::DismissAll {
                            let dealt = |i: usize| match &done {
                                Some(done) => done.contains(&i) && !(look && i == looked),
                                None => !look,
                            };
                            for (i, m) in held.iter().enumerate() {
                                if dealt(i) {
                                    self.answered(self.alert_seen(m));
                                }
                            }
                        }
                        // Any the window closed without dealing with wait
                        // their turn again, in the order they came.
                        if let Some(done) = done {
                            let open: Vec<Modal> = held
                                .into_iter()
                                .enumerate()
                                .filter(|(i, _)| !done.contains(i))
                                .map(|(_, m)| m)
                                .collect();
                            for m in open.into_iter().rev() {
                                self.pending.push_front(m);
                            }
                        }
                        if choice == crate::popup::Choice::DismissAll {
                            self.pending.clear();
                            self.all_seen();
                        }
                        if self.pending.is_empty() {
                            self.unseen = 0;
                        }
                        if choice == crate::popup::Choice::Activity {
                            self.end_news();
                            commands.push(self.update(Msg::Tab(Tab::Monitor)));
                            self.focused = true;
                            commands.push(self.show_area(area));
                            commands.push(crate::app::show_window());
                        }
                    }
                    Err(error) => {
                        // No separate window here (for example no display
                        // access): show this and later alerts inside Sauron.
                        self.alert_window_failed = true;
                        self.alert_window_retry = Some(Instant::now() + ALERT_WINDOW_RETRY);
                        self.log("alert_window_failed", &error);
                        for m in held.into_iter().rev() {
                            self.pending.push_front(m);
                        }
                    }
                }
                if self.c.auto_alert_modal {
                    if let Some(m) = self.pending.pop_front() {
                        commands.push(self.raise(m));
                    }
                }
                return Task::batch(commands);
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// How many clock ticks (seconds) apart the vault's state is read
    /// again: often while the window shows it, less while it's hidden
    /// (showing the window reads it at once).
    pub(in crate::app) fn vault_read_ticks(&self) -> u32 {
        if self.hidden {
            VAULT_READ_TICKS_HIDDEN
        } else {
            VAULT_READ_TICKS
        }
    }

    /// Write the ignored connections counted so far to the audit log.
    pub(in crate::app) fn write_ignored(&mut self) {
        if let Err(e) = self.ignored.write(&self.audit) {
            self.notice = format!("The activity log can't be saved: {e}");
        }
    }

    /// A change in what the detectors can see: an activity line and an
    /// audit log entry.
    fn status_note(&mut self, text: &str) {
        self.entry(text.to_owned());
        self.log("monitor_status", text);
    }
}
