use super::{
    halo, off_runtime, off_runtime_result, running_browsers, App, BrowserInfo, Detector, FaceCheck,
    FeedItem, Guide, Modal, Msg, PhoneFill, PhoneRun, Setup, VaultPick,
};
use crate::theme::Colors;
use iced::Task;
use sauron::{
    cli::Tab,
    config::ThemeMode,
    net_watch::Watch,
    vault::{self, Mode},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

pub(super) fn system_theme() -> ThemeMode {
    let setting = |key: &str| {
        sauron::tools::command("gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .trim_matches('\'')
                    .to_lowercase()
            })
            .unwrap_or_default()
    };
    let dark = match setting("color-scheme").as_str() {
        "prefer-dark" => true,
        "prefer-light" => false,
        _ => std::env::var("GTK_THEME")
            .unwrap_or_else(|_| setting("gtk-theme"))
            .to_lowercase()
            .contains("dark"),
    };
    if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

pub(super) fn notify(notifications: Vec<String>) -> Task<Msg> {
    if notifications.is_empty() {
        return Task::none();
    }
    // GNOME reads notification text as markup: show names as written.
    let body = notifications
        .join("\n")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Task::perform(
        off_runtime("notification", move || {
            sauron::tools::command("notify-send")
                .args(["--", "Sauron", &body])
                .status()
                .map(|status| !status.success())
                .unwrap_or(true)
        }),
        |result| Msg::NotificationFailed(result.unwrap_or(true)),
    )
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
            .retain(|(_, at)| now.duration_since(*at) < Duration::from_secs(15));
        if self.recent_logins.iter().any(|(p, _)| *p == place) {
            return true;
        }
        self.recent_logins.push((place, now));
        false
    }

    pub(super) fn appearance(&self) -> ThemeMode {
        if self.c.theme == ThemeMode::System {
            self.system_theme
        } else {
            self.c.theme
        }
    }
    pub(super) fn log(&mut self, event: &str, detail: &str) {
        self.log_split(event, detail, detail);
    }
    /// Log an ignored/routine event to both `audit.log` and the detailed log
    /// without incrementing `log_unread` or surfacing any alert/indicator.
    pub(super) fn log_silent(&mut self, event: &str, detail: &str) {
        if let Err(e) = self.audit.log_event(event, detail) {
            self.notice = format!("Audit log: {e}");
        }
        self.record_at_inner(event, detail, chrono::Local::now(), false);
    }
    /// Log with a shorter text for the plain audit log (`audit`) than for
    /// the encrypted detailed log (`detail`), for details such as other
    /// people's commands that must stay out of plain files.
    pub(super) fn log_split(&mut self, event: &str, audit: &str, detail: &str) {
        if let Err(e) = self.audit.log_event(event, audit) {
            self.notice = format!("Audit log: {e}");
        }
        self.record(event, detail);
    }
    /// Add an entry to the detailed log, or keep it until the log opens.
    pub(super) fn record(&mut self, kind: &str, detail: &str) {
        self.record_at(kind, detail, chrono::Local::now());
    }
    pub(super) fn record_at(
        &mut self,
        kind: &str,
        detail: &str,
        when: chrono::DateTime<chrono::Local>,
    ) {
        self.record_at_inner(kind, detail, when, true);
    }
    /// Writes an entry kept while the log was closed, without counting it
    /// as unread a second time.
    pub(super) fn record_queued(
        &mut self,
        kind: &str,
        detail: &str,
        when: chrono::DateTime<chrono::Local>,
    ) {
        self.record_at_inner(kind, detail, when, false);
    }
    fn record_at_inner(
        &mut self,
        kind: &str,
        detail: &str,
        when: chrono::DateTime<chrono::Local>,
        mark_unread: bool,
    ) {
        if mark_unread {
            self.log_unread = self.log_unread.saturating_add(1);
        }
        let Some(writer) = &self.detailed_log else {
            if self.log_queue.len() < 1000 {
                self.log_queue
                    .push((kind.to_owned(), detail.to_owned(), when));
            } else {
                let (count, first, _) = self.log_dropped.unwrap_or((0, when, when));
                self.log_dropped = Some((count + 1, first, when));
            }
            return;
        };
        let written = writer
            .lock()
            .map_err(|_| "busy".to_string())
            .and_then(|mut w| w.write_at(kind, detail, when).map_err(|e| e.to_string()));
        if let Err(e) = written {
            self.log_status = format!("Couldn't write the last entry: {e}");
        }
    }
    /// Protected browsers open through Sauron from the app menu (so a
    /// locked profile is unlocked first); the others open as installed.
    pub(super) fn sync_launchers(&self) {
        let Ok(program) = std::fs::read_link("/proc/self/exe") else {
            return;
        };
        // Replaced on disk while running ("… (deleted)"): entries would
        // point at nothing.
        if !program.is_file() {
            return;
        }
        let home = &self.p.home_dir;
        // Unreadable: leave every entry as it is rather than unwrap one
        // whose browser is protected.
        let Ok(registered) = vault::registered_folders(&self.p) else {
            return;
        };
        sauron::browsers::sync_launchers(home, &program, |b| {
            !vault::browser_folders_in(&registered, home, b).is_empty()
        });
    }
    /// The chosen browsers' profile folders.
    pub(super) fn guide_profiles(&self) -> Vec<PathBuf> {
        self.guide_browsers()
            .map(|b| b.profile_dir(&self.p.home_dir))
            .collect()
    }
    /// Everything the setup will protect: the browsers' profiles and the
    /// folders chosen by hand.
    pub(super) fn guide_targets(&self) -> Vec<PathBuf> {
        let mut all = self.guide_profiles();
        all.extend(self.guide_folders.iter().cloned());
        all
    }
    pub(super) fn guide_browsers(
        &self,
    ) -> impl Iterator<Item = &'static sauron::browsers::Browser> + '_ {
        sauron::browsers::BROWSERS
            .iter()
            .filter(|b| self.guide_picked.contains(b.id))
    }
    pub(super) fn guide_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.guide_browsers().map(|b| b.name.to_string()).collect();
        names.extend(self.guide_folders.iter().map(|f| {
            f.file_name().map_or_else(
                || f.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        }));
        names
    }
    /// Look for the chosen browsers running, in the background.
    pub(super) fn guide_recheck(&self) -> Task<Msg> {
        let home = self.p.home_dir.clone();
        let picked: Vec<_> = self.guide_browsers().collect();
        Task::perform(
            off_runtime("running browsers", move || running_browsers(&home, &picked)),
            |found| Msg::GuideRunning(found.unwrap_or_default()),
        )
    }
    /// Time left in the 3-minute in-memory password grace window, if active.
    pub(in crate::app) fn pass_grace_remaining(&self) -> Option<Duration> {
        let (_, at) = self.pass_grace.as_ref()?;
        super::PASS_GRACE.checked_sub(at.elapsed())
    }

    /// Return a copy of the cached folder password if the 3-minute grace window
    /// is still active; otherwise zeroize and clear any expired entry.
    pub(super) fn cached_pass(&mut self) -> Option<Zeroizing<String>> {
        if let Some((pass, at)) = &self.pass_grace {
            if at.elapsed() < super::PASS_GRACE && !pass.is_empty() {
                return Some(Zeroizing::new((**pass).clone()));
            }
        }
        self.expire_pass_grace();
        None
    }

    /// Proactively wipe an expired cached password from RAM.
    pub(super) fn expire_pass_grace(&mut self) {
        if let Some((_, at)) = &self.pass_grace {
            if at.elapsed() >= super::PASS_GRACE {
                if let Some((mut pw, _)) = self.pass_grace.take() {
                    pw.zeroize();
                }
            }
        }
    }

    /// Arm (or refresh) the 3-minute in-memory password grace window.
    pub(super) fn arm_pass_grace(&mut self, pass: Zeroizing<String>) {
        if let Some((mut old, _)) = self.pass_grace.take() {
            old.zeroize();
        }
        if !pass.is_empty() {
            self.pass_grace = Some((pass, Instant::now()));
        }
    }

    /// Immediately zeroize and drop both active and pending cached passwords.
    pub(super) fn clear_pass_grace(&mut self) {
        if let Some((mut pw, _)) = self.pass_grace.take() {
            pw.zeroize();
        }
        self.clear_pending_grace();
    }

    pub(super) fn clear_pending_grace(&mut self) {
        if let Some(mut pw) = self.pending_grace_pass.take() {
            pw.zeroize();
        }
    }

    pub(super) fn commit_pending_grace(&mut self) {
        if let Some(pw) = self.pending_grace_pass.take() {
            self.arm_pass_grace(pw);
        }
    }

    /// Encrypt the chosen browsers (with any folders already set up), then
    /// open everything again with the same password, so the browsers work
    /// straight away.
    pub(super) fn guide_run(&mut self) -> Task<Msg> {
        let first_time = !self.has_encrypted_folders();
        if self.pass.is_empty() {
            self.error = "Enter your folder password.".into();
            return Task::none();
        }
        if first_time && self.pass != self.again {
            self.error = "The passwords don't match.".into();
            return Task::none();
        }
        let pass = std::mem::take(&mut self.pass);
        self.again.zeroize();
        self.guide_run_with_pass(pass)
    }

    pub(super) fn guide_run_with_pass(&mut self, pass: Zeroizing<String>) -> Task<Msg> {
        // Checked here, but added to the saved folder list only once they're
        // really encrypted (in GuideDone): a failed or cancelled setup leaves
        // nothing behind for a later Lock to encrypt.
        let mut targets: Vec<PathBuf> = Vec::new();
        for profile in self.guide_targets() {
            if self.c.encrypt_dirs.contains(&profile) {
                targets.push(profile);
                continue;
            }
            let mut taken = self.c.encrypt_dirs.clone();
            taken.extend(targets.iter().cloned());
            match vault::add_path(&self.p, &profile.to_string_lossy(), &taken) {
                Ok(path) => targets.push(path),
                Err(e) => {
                    self.error = e;
                    return Task::none();
                }
            }
        }
        let allow_no_backup = matches!(&self.guide_plan, Some(Err(e)) if e == vault::NO_BACKUP)
            && self.erase_confirm.trim() == "DELETE";
        // Only what the setup showed (and sized, and asked DELETE for), with
        // the folders already encrypted; never other folders waiting in the
        // list.
        let mut dirs = match vault::registered_folders(&self.p) {
            Ok(dirs) => dirs,
            Err(e) => {
                self.error = e;
                return Task::none();
            }
        };
        // Folders already encrypted: add the new ones beside them and open
        // only those, leaving the others as they are. Locking everything to
        // add one would fail on a folder in use, like an open browser's.
        let adding = !dirs.is_empty();
        let chosen = targets.clone();
        for target in targets {
            if !dirs.contains(&target) {
                dirs.push(target);
            }
        }
        let (p, audit) = (self.p.clone(), self.audit.clone());
        self.pending_grace_pass = Some(Zeroizing::new((*pass).clone()));
        self.busy = true;
        self.modal = Some(Modal::BrowserSetup(Guide::Working));
        Task::perform(
            off_runtime_result("browser setup", move || {
                if adding {
                    return vault::add_folders(&p, &chosen, pass, Some(&audit), allow_no_backup);
                }
                let again = Zeroizing::new(pass.to_string());
                let mut outcome = vault::execute_with(
                    &p,
                    Mode::Encrypt,
                    &dirs,
                    pass,
                    Some(&audit),
                    allow_no_backup,
                )?;
                let opened = vault::execute(&p, Mode::Decrypt, &[], again, Some(&audit))?;
                outcome.warnings.extend(opened.warnings);
                Ok(outcome)
            }),
            Msg::GuideDone,
        )
    }
    /// Which browsers are installed, and how big their profiles are.
    /// Work out the installed browsers in the background; the screen keeps
    /// showing the last result meanwhile.
    pub(super) fn refresh_browsers(&mut self) -> Task<Msg> {
        let p = self.p.clone();
        Task::perform(
            off_runtime("browsers", move || {
                let home = &p.home_dir;
                let registered = vault::registered_folders(&p)?;
                Ok::<Vec<BrowserInfo>, String>(
                    sauron::browsers::BROWSERS
                        .iter()
                        .filter(|b| b.installed(home))
                        .map(|browser| {
                            let profile = browser.profile_dir(home);
                            let folders = vault::browser_folders_in(&registered, home, browser);
                            BrowserInfo {
                                browser,
                                size: profile.is_dir().then(|| sauron::browsers::size(&profile)),
                                whole: vault::covers_profile(&folders, home, browser),
                                folders,
                                icon: browser.icon_file(home),
                            }
                        })
                        .collect(),
                )
            }),
            // The encrypted folder list unreadable: keep what's shown.
            |found| match found {
                Ok(Ok(list)) => Msg::BrowsersMeasured(list),
                _ => Msg::Frame,
            },
        )
    }
    pub(super) fn secure_profile(&self) -> Task<Msg> {
        let paths = self.p.clone();
        Task::perform(
            off_runtime_result("face profile", move || {
                vault::face::secure_legacy_profile(&paths)
            }),
            Msg::ProfileSecured,
        )
    }

    pub(super) fn open_log(&mut self, access: sauron::face::keyring::Access) -> Task<Msg> {
        if self.detailed_log.is_some() || self.log_opening {
            return Task::none();
        }
        self.log_opening = true;
        let paths = self.p.clone();
        Task::perform(
            off_runtime_result("detailed log", move || {
                vault::log::open_with_access(&paths, access).map(|(writer, note)| {
                    (std::sync::Arc::new(std::sync::Mutex::new(writer)), note)
                })
            }),
            Msg::LogOpened,
        )
    }
    pub(super) fn entry(&mut self, msg: String) {
        self.push_feed(msg);
    }
    pub(super) fn push_feed(&mut self, text: String) {
        self.feed.push_front(FeedItem {
            text,
            born: Instant::now(),
        });
        self.feed.truncate(500);
    }
    /// Record a sign of being watched: feed, status orb and the detector tile.
    pub(super) fn alert(&mut self, detail: String, detector: Detector) {
        self.record("alert", &detail);
        self.push_feed(detail.clone());
        self.unseen += 1;
        self.last_alert = Some(detail);
        self.flash = Some((detector, Instant::now()));
        let slot = detector.review_slot();
        self.review[slot] += 1;
        self.areas[slot].count(chrono::Local::now());
    }
    /// What to show while the camera runs; the first time, the face models
    /// download before the camera starts.
    pub(super) fn camera_prompt(&self, look: &str) -> String {
        match vault::face::download_mb(&self.p) {
            0 => look.to_string(),
            mb => format!("Downloading the face models ({mb} MB, once), then: {look}"),
        }
    }
    pub(super) fn refresh_vault(&mut self) {
        if !self.busy {
            self.heal();
        }
        self.count = vault::count(&self.p);
        self.legacy_vault = vault::legacy_vault(&self.p);
        self.phone_enrolled = vault::phone::enrolled(&self.p);
        self.open_dirs = vault::unlocked_dirs(&self.p).unwrap_or_default();
        self.backups = self
            .c
            .encrypt_dirs
            .iter()
            .filter_map(|dir| vault::retained_backup(&self.p, dir).map(|b| (dir.clone(), b)))
            .collect();
    }
    /// True when at least one encrypted folder exists (locked or unlocked),
    /// or when the vault state could not be read.
    /// Start talking to the phone; the subscription runs it.
    pub(super) fn start_phone(
        &mut self,
        job: sauron::phone::Job,
        fill: Option<PhoneFill>,
        salt: [u8; 32],
    ) {
        self.phone_runs += 1;
        self.phone = Some(PhoneRun {
            id: self.phone_runs,
            job,
            fill,
            salt,
            qr: None,
            stage: sauron::phone::Stage::Preparing,
            status: "Getting ready…".into(),
        });
    }
    pub(crate) fn has_encrypted_folders(&self) -> bool {
        self.count != Ok(0)
            || !self.open_dirs.is_empty()
            || self
                .c
                .encrypt_dirs
                .iter()
                .any(|d| vault::managed(&self.p, d))
    }
    /// Recreate protected folders that were deleted while locked, and say so.
    pub(super) fn heal(&mut self) {
        let Ok(healed) = vault::heal_missing(&self.p) else {
            return;
        };
        for path in healed {
            let detail = format!(
                "{} was deleted while locked, so Sauron put it back. Your encrypted files are safe; unlock to open them.",
                path.display()
            );
            self.entry(detail.clone());
            self.log("folder_restored", &detail);
            self.notice = detail;
        }
    }
    /// Show the Halo ring in a new state; the clock restarts only on a change.
    pub(super) fn set_halo(&mut self, kind: halo::Kind, purpose: FaceCheck) {
        if self.halo.map(|(k, _, p)| (k, p)) != Some((kind, purpose)) {
            self.halo = Some((kind, Instant::now(), purpose));
        }
    }
    /// The running face check ended badly: the ring turns red.
    pub(super) fn halo_failed(&mut self) {
        if let Some((_, _, purpose)) = self.halo {
            self.set_halo(halo::Kind::Failed, purpose);
        }
    }
    /// Sheets that offer the face check, where a switched-off camera matters.
    pub(super) fn uses_camera(m: Option<&Modal>) -> bool {
        matches!(
            m,
            Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Enroll | Setup::Password))
        ) || matches!(m, Some(Modal::Pass(mode)) if mode.decrypting())
            || matches!(m, Some(Modal::DetailedLog))
    }
    /// The setup step after `step`, skipping what is already done.
    pub(super) fn setup_after(&self, step: Setup) -> Setup {
        match step {
            Setup::Intro if vault::face::download_mb(&self.p) > 0 => Setup::Download,
            Setup::Intro | Setup::Download if !self.face_enrolled => Setup::Enroll,
            Setup::Intro | Setup::Download | Setup::Enroll => Setup::Password,
            Setup::Password | Setup::Done => Setup::Done,
        }
    }
    /// Show a setup step; the download step starts downloading at once.
    pub(super) fn setup_step(&mut self, step: Setup) -> Task<Msg> {
        self.open(Modal::FaceSetup(step));
        if step != Setup::Download {
            return Task::none();
        }
        self.busy = true;
        let paths = self.p.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || vault::face::prepare_models(&paths))
                    .await
                    .map_err(|e| e.to_string())?
            },
            Msg::ModelsReady,
        )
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
    /// The alert window's colour: remote access, the screen, a device, a program.
    pub(super) fn alert_kind(m: &Modal) -> &'static str {
        match m {
            Modal::Screenshot(..) | Modal::Recording(..) => "screen",
            Modal::Device(..) => "device",
            Modal::Program(..) => "program",
            _ => "remote",
        }
    }
    /// Title and details of an alert, for its window or the in-app sheet.
    pub(super) fn alert_text(&self, m: &Modal) -> Option<(String, String)> {
        Some(match m {
            Modal::Threat(peer, time) => {
                let title = if peer.remote == 0 {
                    format!("{} viewer connected", peer.protocol)
                } else if peer.outbound {
                    format!("Outbound {} connection", peer.protocol)
                } else {
                    format!("Inbound {} connection", peer.protocol)
                };
                let rule = if peer.remote != 0 && !peer.outbound {
                    self.c.custom_ports.get(&peer.local).cloned()
                } else {
                    None
                }
                .unwrap_or_else(|| peer.protocol.into());
                let endpoints = if peer.remote == 0 {
                    format!("remote={} (x11vnc log)", peer.ip)
                } else {
                    let local = std::net::SocketAddr::new(peer.local_ip, peer.local);
                    let remote = std::net::SocketAddr::new(peer.ip, peer.remote);
                    format!("local={local}\nremote={remote} · state={}", peer.state)
                };
                (
                    title,
                    format!(
                        "{rule} · {} ({})\n{endpoints}\nDetected {time}",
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
        let busy = if self.alert_window_failed {
            self.modal.is_some()
        } else {
            self.alert.is_some()
        };
        if busy {
            let repeat = matches!(&m, Modal::Threat(peer, _)
                if self.pending.iter().chain(&self.alert_sent)
                    .any(|q| matches!(q, Modal::Threat(p, _) if p == peer)));
            if repeat {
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
            if self.pending.len() < 128 {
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
        let feed = self.alert_feed.clone();
        Task::perform(
            off_runtime_result("alert window", move || {
                // The running program file, even after an update or reinstall
                // replaced it on disk (its path then no longer leads to it).
                let program = std::path::PathBuf::from("/proc/self/exe");
                let alert = crate::popup::Alert {
                    title: &title,
                    detail: &detail,
                    button,
                    kind,
                };
                crate::popup::show(&program, dark, &alert, &feed)
            }),
            Msg::AlertClosed,
        )
    }
    /// Whether anything on screen is moving. Animations only run while the
    /// window has focus, so a backgrounded Sauron costs no redraws.
    pub(super) fn animating(&self) -> bool {
        if !self.focused {
            return false;
        }
        let quick = self.tab_changed.elapsed() < Duration::from_millis(280)
            || self.palette.as_ref().is_some_and(|p| {
                p.at.elapsed() < Duration::from_millis(280)
                    || p.moved_at.elapsed().as_secs_f32() < super::update::palette::MOVE_SECS
            })
            || self
                .palette_closing
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < super::update::palette::CLOSE_SECS)
            || self.section_changed.elapsed() < Duration::from_millis(280)
            || self
                .flipped
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(260))
            || self
                .preset_changed
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(260))
            || self
                .segment_moved
                .is_some_and(|(_, _, at)| at.elapsed() < Duration::from_millis(280))
            || (self.modal.is_some() && self.opened.elapsed() < Duration::from_millis(300))
            // Log time: the week chart morphing to a new week start, and the
            // timeline sliding between Session and Full day.
            || (self.tab == Tab::LogTime && (self.tab_changed.elapsed() < Duration::from_millis(950)
                || self.logtime.week_changed_at.elapsed() < Duration::from_millis(660)))
            || self.logtime.view_changed_at.elapsed() < Duration::from_millis(360)
            || self.side.busy()
            || self
                .flash
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(180))
            || self
                .feed
                .front()
                .is_some_and(|f| f.born.elapsed() < Duration::from_millis(400));
        quick
            || (self.tab == Tab::Home && self.home_animating())
            || ((self.tab == Tab::Focus || self.tab == Tab::Notes) && self.focus_animating())
            || self.welcome.is_some()
            || self.busy
            || self.update_busy
            || self.update_checking
            || self.update_anim_at.elapsed() < Duration::from_millis(350)
            || (self.tab == Tab::Settings
                && self.settings_section == 0
                && self.update_release.is_some())
            || self.phone.is_some()
            || matches!(self.modal, Some(Modal::PhoneSetup(_)))
            || self
                .halo
                .is_some_and(|(_, since, _)| since.elapsed() < Duration::from_secs(1))
            || (matches!(self.modal, Some(Modal::FaceSetup(Setup::Done)))
                && self.opened.elapsed() < Duration::from_secs(1))
            // The setup's little stories move the whole time it's open.
            || matches!(
                self.modal,
                Some(Modal::BrowserSetup(_) | Modal::LogTimeSetup(_))
            )
            || self
                .flash
                .is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(3))
            || self
                .share
                .last_refresh
                .is_some_and(|at| at.elapsed() < Duration::from_millis(1300))
            || self
                .share
                .pin_copied_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(1900))
            || self
                .share
                .copied_text
                .is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(1900))
            || self
                .discord_copied_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(1900))
            || (self.tab == Tab::Home && self.share.home_animating())
            || !self.locking.is_empty()
    }
    pub(super) fn open(&mut self, m: Modal) {
        if matches!(
            m,
            Modal::FaceSettings | Modal::FaceSetup(_) | Modal::DetailedLog
        ) {
            self.face_enrolled = vault::face::enrolled(&self.p);
        }
        self.phone_enrolled = vault::phone::enrolled(&self.p);
        if Self::uses_camera(Some(&m)) {
            self.camera_on = vault::face::camera_on();
        }
        self.current_password.zeroize();
        self.pass.zeroize();
        self.again.zeroize();
        self.error.clear();
        self.opened = Instant::now();
        self.palette = None;
        self.palette_closing = None;
        self.phone = None;
        self.halo = None;
        self.log_confirm_clear = false;
        self.no_backup_asked = false;
        self.erase_confirm.clear();
        self.close_pids.clear();
        self.remove_damaged = None;
        self.discord_copied_at = None;
        // Another sheet over an item's unlock: it's no longer that item's.
        if !self.unlock_item_starting {
            self.unlock_only = None;
        }
        self.modal = Some(m);
    }
    /// Start an unlock scoped only to `folders`, reusing the 3-minute password
    /// session or opening the password sheet titled "Unlock <name>".
    /// Show the Vault page's banner: a success (fades) or a failure (stays,
    /// with "Try again" when `retry` is given).
    pub(super) fn say(
        &mut self,
        ok: bool,
        title: impl Into<String>,
        text: impl Into<String>,
        retry: Option<Msg>,
    ) {
        self.banner = Some(super::Banner {
            ok,
            title: title.into(),
            text: text.into(),
            retry,
            at: Instant::now(),
        });
    }
    /// The programs using any of `folders` (pid, name), each once.
    pub(super) fn users_in(&self, folders: &[PathBuf]) -> Vec<(u32, String)> {
        let mut users: Vec<(u32, String)> = vault::in_use_in(&self.p, folders)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|(_, users)| users)
            .collect();
        users.sort();
        users.dedup_by_key(|(pid, _)| *pid);
        users
    }
    /// The "in use" sheet for an item that can't be locked yet. It looks
    /// again every moment, and locks the item as soon as nothing uses it.
    pub(super) fn open_lock_busy(
        &mut self,
        name: String,
        folders: Vec<PathBuf>,
        users: Vec<(u32, String)>,
    ) -> Task<Msg> {
        self.open(Modal::LockBusy(name, folders));
        self.lock_busy_users = users;
        self.lock_busy_closing = None;
        self.lock_busy_gen = self.lock_busy_gen.wrapping_add(1);
        let generation = self.lock_busy_gen;
        Task::perform(tokio::time::sleep(Duration::from_millis(700)), move |_| {
            Msg::LockBusyCheck(generation)
        })
    }
    pub(super) fn unlock_scoped(
        &mut self,
        name: String,
        folders: Vec<PathBuf>,
        next: Msg,
    ) -> Task<Msg> {
        // Set first: the 3-minute password session unlocks at once.
        self.unlock_only = Some((name, folders));
        self.unlock_item_starting = true;
        let task = self.update(next);
        self.unlock_item_starting = false;
        // Nothing started (phone or face not set up yet): forget it.
        if !self.busy && !matches!(self.modal, Some(Modal::Pass(m)) if m.decrypting()) {
            self.unlock_only = None;
        }
        task
    }
    /// Short human label for an encrypted folder (its browser name when it is
    /// a browser profile, otherwise its directory name).
    pub(super) fn folder_display_name(&self, path: &Path) -> String {
        sauron::browsers::for_profile(&self.p.home_dir, path)
            .map(|b| if b.id == "zen" { "Zen" } else { b.name }.to_string())
            .unwrap_or_else(|| {
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            })
    }
    #[cfg(not(test))]
    pub(super) fn forget_face_after_password_change(&self) -> Result<(), String> {
        vault::face::forget_after_password_change(&self.p)
    }
    #[cfg(test)]
    pub(super) fn forget_face_after_password_change(&self) -> Result<(), String> {
        self.face_forget_override.clone().unwrap_or(Ok(()))
    }
    /// True when an active Share receive or outgoing send is using any folder in `folders`.
    pub(super) fn share_transfer_uses(&self, folders: &[PathBuf]) -> bool {
        if self.share.has_active_receive() && self.share_uses_vault() {
            let save_dir = self.share_effective_save_dir();
            if folders.iter().any(|f| save_dir.starts_with(f)) {
                return true;
            }
        }
        self.share.has_active_send_in(folders)
    }
    /// Compact "X of N open" label for Home and Monitor when any vault folder is open.
    pub(super) fn vault_open_label(&self) -> Option<String> {
        let open = self.open_dirs.len();
        if open == 0 {
            return None;
        }
        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .filter(|d| vault::managed(&self.p, d))
            .count();
        let total = self
            .count
            .as_ref()
            .ok()
            .map_or(managed, |locked| open + locked)
            .max(managed)
            .max(open);
        Some(format!("{open} of {total} open"))
    }
    pub(super) fn next(&mut self) {
        self.logtime.blur = None;
        self.logtime.selected_days_ago = None;
        self.unlock_only = None;
        self.close_pids.clear();
        self.remove_damaged = None;
        self.current_password.zeroize();
        self.pass.zeroize();
        self.again.zeroize();
        self.phone = None;
        self.halo = None;
        self.modal = None;
        self.error.clear();
        if std::mem::take(&mut self.setup_pending) {
            self.directory_setup();
            if self.modal.is_some() {
                return;
            }
        }
        if self.c.auto_alert_modal && self.alert_window_failed {
            if let Some(warning) = self.pending.pop_front() {
                self.open(warning);
            }
        }
        if self.modal.is_none()
            && std::mem::take(&mut self.update_prompt)
            && self.update_release.is_some()
        {
            self.open(Modal::Update);
        }
    }
    pub(super) fn directory_setup(&mut self) {
        self.tab = Tab::Vault;
        if self.legacy_vault {
            self.open(Modal::Pass(Mode::Decrypt));
        } else if self.vault_setup_needed() {
            self.open_guide(None);
        } else {
            self.notice = "Your encrypted directories are already set up.".into();
        }
    }
    /// Unmanaged folders in `encrypt_dirs` that should be enrolled via
    /// `vault::add_folders` when the vault already has encrypted folders
    /// (so existing open folders are never relocked).
    pub(super) fn folders_to_add(&self) -> Vec<PathBuf> {
        if self.legacy_vault
            || vault::registered_folders(&self.p)
                .unwrap_or_default()
                .is_empty()
        {
            return Vec::new();
        }
        self.c
            .encrypt_dirs
            .iter()
            .filter(|d| !vault::managed(&self.p, d))
            .cloned()
            .collect()
    }
    pub(super) fn paths_in_use(folders: &[PathBuf]) -> Vec<(PathBuf, Vec<(u32, String)>)> {
        folders
            .iter()
            .filter_map(|folder| {
                let users: Vec<(u32, String)> =
                    sauron::browsers::users_of(Path::new("/proc"), folder)
                        .into_iter()
                        .map(|pid| {
                            let name = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                                .map(|n| n.trim().to_owned())
                                .unwrap_or_else(|_| "a program".into());
                            (pid, name)
                        })
                        .collect();
                (!users.is_empty()).then(|| (folder.clone(), users))
            })
            .collect()
    }
    pub(super) fn set_in_use_error(&mut self, busy: &[(PathBuf, Vec<(u32, String)>)]) {
        let names: Vec<String> = busy
            .iter()
            .map(
                |(folder, users)| match sauron::browsers::for_profile(&self.p.home_dir, folder) {
                    Some(b) => b.name.to_string(),
                    None => {
                        let mut programs: Vec<&str> =
                            users.iter().map(|(_, n)| n.as_str()).collect();
                        programs.dedup();
                        format!("{} (in {})", programs.join(", "), folder.display())
                    }
                },
            )
            .collect();
        self.close_pids = busy
            .iter()
            .flat_map(|(_, users)| users.iter().map(|(pid, _)| *pid))
            .collect();
        self.error = format!(
            "Close {} first: it still has files open.",
            names.join(" and ")
        );
    }
    pub(super) fn save(&mut self) {
        self.notice = match self.c.save_atomic(&self.p) {
            Ok(()) => "Settings saved".into(),
            Err(e) => e.to_string(),
        };
    }
    pub(super) fn active(&self) -> bool {
        self.c.monitoring
            && (self.c.watch_sessions
                || self.c.watch_processes
                || self.tcp_enabled()
                || self.c.device_alerts
                || self.c.screenshot_alerts)
    }
    /// Start the connection watcher afresh (every connection counts as new).
    /// Everything that waits to be written, written now: settings, Focus
    /// tasks and notes, and the Log time checkpoint. Run before Sauron exits.
    pub(super) fn flush_before_exit(&mut self) {
        if self.ui_dirty_at.take().is_some() {
            self.save();
        }
        self.focus_flush_now();
        sauron::vault::flush_open_mounts(&self.p);
        if let Some(h) = &self.logtime.shutdown {
            h.flush_checkpoint();
        }
    }
    pub(super) fn reset_watch(&mut self) {
        *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Watch::default();
    }
    /// A connection table can't be read right now.
    pub(super) fn tcp_unavailable(&self) -> bool {
        self.watch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unavailable
            .contains(&true)
    }
    pub(super) fn tcp_enabled(&self) -> bool {
        self.c.watch_vnc
            || self.c.watch_ssh
            || self.c.watch_tools
            || !self.c.custom_ports.is_empty()
    }
    pub(super) fn limited_coverage(&self) -> bool {
        (self.tcp_enabled() && self.tcp_unavailable())
            || self.sessions_unavailable
            || (self.c.watch_processes && (self.processes_unavailable || self.processes_hidden))
            || (self.c.screenshot_alerts && self.screenshots_unavailable)
    }
    pub(super) fn needs_passphrase(&self, mode: Mode) -> bool {
        mode.decrypting()
            || (mode == Mode::Encrypt
                && self
                    .c
                    .encrypt_dirs
                    .iter()
                    .any(|dir| !vault::managed(&self.p, dir)))
    }

    /// Protected browsers and standalone encrypted folders that can have their
    /// encryption removed independently.
    pub(super) fn protected_items(&self) -> Vec<(VaultPick, String, Vec<PathBuf>)> {
        let mut items = Vec::new();
        let mut covered = Vec::<PathBuf>::new();
        for b in sauron::browsers::BROWSERS {
            let measured = self.browsers.iter().find(|info| info.browser.id == b.id);
            let folders: Vec<PathBuf> = match measured {
                Some(info) if !info.folders.is_empty() => info.folders.clone(),
                _ => vault::browser_folders_in(&self.c.encrypt_dirs, &self.p.home_dir, b),
            }
            .into_iter()
            .filter(|d| vault::managed(&self.p, d))
            .collect();
            if !folders.is_empty() {
                let name = if b.id == "zen" { "Zen" } else { b.name }.to_string();
                covered.extend(folders.iter().cloned());
                items.push((VaultPick::Browser(b.id), name, folders));
            }
        }
        for dir in &self.c.encrypt_dirs {
            if !vault::managed(&self.p, dir)
                || covered.contains(dir)
                || sauron::browsers::for_profile(&self.p.home_dir, dir).is_some()
            {
                continue;
            }
            let name = dir.file_name().map_or_else(
                || dir.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            items.push((VaultPick::Folder(dir.clone()), name, vec![dir.clone()]));
        }
        items
    }

    /// Stable animation key for switches in the selective encryption-removal picker.
    pub(super) fn remove_flip_key(pick: &VaultPick) -> String {
        match pick {
            VaultPick::Browser(id) => format!("rm-b-{id}"),
            VaultPick::Folder(path) => format!("rm-f-{}", path.display()),
        }
    }
}
/// Act on Sauron's window (its only one).
pub(super) fn on_window(f: impl Fn(iced::window::Id) -> Task<Msg> + Send + 'static) -> Task<Msg> {
    iced::window::oldest().and_then(f)
}

/// Put Sauron's window away completely, off the taskbar and dock. Sauron
/// keeps running in the background: monitoring, Log time, Share and the
/// vault carry on, and alerts still pop up in their own windows.
pub(super) fn hide_window() -> Task<Msg> {
    on_window(|id| iced::window::set_mode(id, iced::window::Mode::Hidden))
}

/// Bring Sauron's window back, hidden or minimized, and give it focus.
pub(super) fn show_window() -> Task<Msg> {
    Task::batch([
        on_window(|id| iced::window::set_mode(id, iced::window::Mode::Windowed)),
        on_window(|id| iced::window::minimize(id, false)),
        on_window(iced::window::gain_focus),
    ])
}
