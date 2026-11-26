mod appicon;
mod banner;
mod glass;
mod halo;
mod qr;
mod story;
mod subscriptions;
#[cfg(test)]
mod tests;
mod types;
mod view;

use crate::theme::Colors;
use banner::{check_updates, prepare_banner};
#[cfg(test)]
use banner::{render_banner_rgba, BANNER_HEIGHT, BANNER_WIDTH};
use beaucold::{
    audit::AuditLogger,
    cli::Tab,
    config::{AppPaths, Config, SecurityPreset, ThemeMode},
    net_watch::{Peer, Watch},
    procs::Sharer,
    vault::{self, Mode, VaultOutcome},
};
use iced::{theme, Size, Subscription, Task, Theme};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::PathBuf,
    time::{Duration, Instant},
};
#[cfg(test)]
use subscriptions::browser_watch;
use subscriptions::running_browsers;
pub(crate) use types::{AreaStats, FeedItem};
pub use types::{BrowserInfo, LogWriter, Msg, PhoneFill, Switch, UnlockHow, VaultPick};
use types::{El, FaceCheck, Guide, Modal, PhoneRun, PhoneStep, Setup};
pub(crate) use view::Detector;
use zeroize::{Zeroize, Zeroizing};

pub struct App {
    p: AppPaths,
    c: Config,
    tab: Tab,
    /// The connection watcher's state, shared with its background task.
    watch: std::sync::Arc<std::sync::Mutex<Watch>>,
    sessions: BTreeSet<String>,
    session_generation: u64,
    sessions_unavailable: bool,
    /// Remote logins just alerted, by where they came from, so the session
    /// list and the login record don't both alert for one login.
    recent_logins: Vec<(String, Instant)>,
    /// This account's user name, as login records show it.
    user_name: String,
    /// The detailed log, once its key is out of the keyring.
    detailed_log: Option<LogWriter>,
    /// Entries waiting for the detailed log to open (at most 1000), with
    /// when they happened.
    log_queue: Vec<(String, String, chrono::DateTime<chrono::Local>)>,
    /// Entries that didn't fit in the queue: how many, first and last time.
    log_dropped: Option<(
        u64,
        chrono::DateTime<chrono::Local>,
        chrono::DateTime<chrono::Local>,
    )>,
    /// Opening the detailed log is under way.
    log_opening: bool,
    /// What Settings says about the detailed log.
    log_status: String,
    /// The detailed log, read back for the viewer.
    log_report: Option<beaucold::manik::Report>,
    /// Entries written since the detailed log was last viewed: the status
    /// dot turns red while there are any.
    log_unread: usize,
    /// The viewer is asking whether to clear the log.
    log_confirm_clear: bool,
    sharers: BTreeSet<Sharer>,
    process_generation: u64,
    processes_unavailable: bool,
    processes_hidden: bool,
    system_theme: ThemeMode,
    focused: bool,
    rule_port: String,
    rule_label: String,
    feed: VecDeque<FeedItem>,
    /// Alerts waiting for the alert window (or the in-app sheet).
    pending: VecDeque<Modal>,
    /// The alert shown in its own window right now.
    alert: Option<Modal>,
    /// The alert window can't open here, so alerts use the in-app sheet.
    alert_window_failed: bool,
    modal: Option<Modal>,
    opened: Instant,
    pass: Zeroizing<String>,
    again: Zeroizing<String>,
    installing_helper: bool,
    helper_updating: bool,
    helper_status: String,
    helper_version: Option<vault::GocryptfsVersion>,
    helper_outdated: bool,
    helper_update: Option<vault::GocryptfsVersion>,
    helper_can_install: bool,
    /// Why an existing gocryptfs copy was refused (unsafe owner or permissions).
    helper_refused: Option<String>,
    /// The latest gocryptfs check; answers from older checks are ignored.
    helper_check: u64,
    update_status: String,
    /// Installing an update: everything else waits.
    update_busy: bool,
    /// Checking for an update: only further checks and installs wait, so a
    /// slow network never holds up locking, unlocking or quitting.
    update_checking: bool,
    update_release: Option<beaucold::updates::Release>,
    /// Decoded hero banner image for `update_release`, cached with rounded top corners.
    update_banner: Option<iced::widget::image::Handle>,
    /// Show the update popup once nothing else is on screen.
    update_prompt: bool,
    /// Build the person chose "Later" for; background checks don't ask again.
    update_skipped: Option<u64>,
    helper_ready: bool,
    setup_pending: bool,
    face_enrolled: bool,
    /// Phone unlock is set up.
    phone_enrolled: bool,
    /// Talking to the phone right now.
    phone: Option<PhoneRun>,
    phone_runs: u64,
    /// The pictures behind the glass, light and dark, with their CPU copies.
    backdrops: [std::sync::Arc<glass::Backdrop>; 2],
    /// Which part of Settings is shown.
    settings_section: usize,
    /// The infrared camera is connected and switched on. Checked while a
    /// face sheet is open.
    camera_on: bool,
    /// A running face check is waiting for the camera to be shown.
    camera_hidden: bool,
    /// The screenshot watcher can't run here (no X11 or no RECORD).
    screenshots_unavailable: bool,
    /// The camera and microphone, on or off, settled over a few seconds.
    /// The camera or microphone is in use right now (by anyone).
    camera_in_use: bool,
    microphone_in_use: bool,
    /// The camera turned on only for BeauCold's own face check: no alert,
    /// and no "turned off" either.
    own_camera_use: bool,
    /// Programs that just set off a screenshot alert, so the running-program
    /// scan doesn't alert about the same capture again.
    recent_shots: HashMap<u32, Instant>,
    /// The Halo ring shown in a face sheet: what it shows, since when, and
    /// what the face check is for.
    halo: Option<(halo::Kind, Instant, FaceCheck)>,
    /// The folder chooser is open.
    choosing_folder: bool,
    current_password: Zeroizing<String>,
    busy: bool,
    dir: String,
    dir_error: String,
    notice: String,
    error: String,
    count: Result<usize, String>,
    audit: AuditLogger,
    /// Epoch for all looping animations.
    clock: Instant,
    /// Alerts not yet seen; the status orb stays red while this is above zero.
    unseen: usize,
    last_alert: Option<String>,
    /// Detector tile to flash, and when its alert arrived.
    flash: Option<(Detector, Instant)>,
    /// Unseen alerts per area: remote access, suspicious actions, camera
    /// and screen.
    review: [u32; 3],
    /// Alerts per area today, and when the last one was.
    areas: [AreaStats; 3],
    last_check: Option<Instant>,
    /// Enrolled folders that are unlocked, refreshed every couple of seconds.
    open_dirs: BTreeSet<PathBuf>,
    ticks: u32,
    tab_changed: Instant,
    /// When the Settings section last changed, for its slide-in.
    section_changed: Instant,
    /// The switch flipped last and when, so only it slides.
    flipped: Option<(String, Instant)>,
    /// The settings just before a security level changed, so the switches
    /// it changed can slide.
    preset_changed: Option<(Config, Instant)>,
    /// A segmented control that just changed: its name, the option it was
    /// on, and when.
    segment_moved: Option<(&'static str, usize, Instant)>,
    last_title_press: Option<Instant>,
    traffic_hover: bool,
    resizing: bool,
    window_size: Size,
    /// What the person typed to confirm erasing the vault.
    erase_confirm: String,
    /// There was no room for a backup: encrypting again needs a typed DELETE.
    no_backup_asked: bool,
    /// When the last reminder about unencrypted backups was shown.
    backup_reminded: Option<Instant>,
    /// Installed browsers and the size of their profile (None: no profile
    /// yet), for the Vault tab; refreshed when it's opened.
    browsers: Vec<BrowserInfo>,
    /// Selected browser or folder in the Vault split inspector.
    vault_selected: Option<VaultPick>,
    /// Unlock method currently running, and the last one that succeeded.
    unlock_pending_how: Option<UnlockHow>,
    last_opened_how: Option<UnlockHow>,
    /// Unencrypted backups still around, by folder; worked out with the
    /// vault state rather than on every redraw.
    backups: Vec<(PathBuf, PathBuf)>,
    /// Programs found keeping folders from locking, to close on request.
    close_pids: Vec<u32>,
    /// A browser to open once its profile is unlocked.
    pending_browser: Option<(String, Vec<String>)>,
    /// Browser setup: the chosen browsers, what encrypting them would do
    /// with the originals, and what to tell the person at the end.
    guide_picked: BTreeSet<&'static str>,
    guide_plan: Option<Result<vault::SpacePlan, String>>,
    /// The chosen browsers running now (id, processes), checked in the
    /// background while the setup shows its check step.
    guide_open: Vec<(&'static str, Vec<u32>)>,
    guide_notes: Vec<String>,
    /// Folders chosen by hand in the setup, protected with the browsers.
    guide_folders: Vec<PathBuf>,
}

fn system_theme() -> ThemeMode {
    let setting = |key: &str| {
        beaucold::tools::command("gsettings")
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

fn notify(notifications: Vec<String>) -> Task<Msg> {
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
            beaucold::tools::command("notify-send")
                .args(["--", "BeauCold", &body])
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
    fn already_reported(&mut self, words: &str) -> bool {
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

    fn appearance(&self) -> ThemeMode {
        if self.c.theme == ThemeMode::System {
            self.system_theme
        } else {
            self.c.theme
        }
    }
    fn log(&mut self, event: &str, detail: &str) {
        self.log_split(event, detail, detail);
    }
    /// Log with a shorter text for the plain audit log (`audit`) than for
    /// the encrypted detailed log (`detail`), for details such as other
    /// people's commands that must stay out of plain files.
    fn log_split(&mut self, event: &str, audit: &str, detail: &str) {
        if let Err(e) = self.audit.log_event(event, audit) {
            self.notice = format!("Audit log: {e}");
        }
        self.record(event, detail);
    }
    /// Add an entry to the detailed log, or keep it until the log opens.
    fn record(&mut self, kind: &str, detail: &str) {
        self.record_at(kind, detail, chrono::Local::now());
    }
    fn record_at(&mut self, kind: &str, detail: &str, when: chrono::DateTime<chrono::Local>) {
        self.log_unread = self.log_unread.saturating_add(1);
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
    /// Protected browsers open through BeauCold from the app menu (so a
    /// locked profile is unlocked first); the others open as installed.
    fn sync_launchers(&self) {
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
        beaucold::browsers::sync_launchers(home, &program, |b| {
            !vault::browser_folders_in(&registered, home, b).is_empty()
        });
    }
    /// The chosen browsers' profile folders.
    fn guide_profiles(&self) -> Vec<PathBuf> {
        self.guide_browsers()
            .map(|b| b.profile_dir(&self.p.home_dir))
            .collect()
    }
    /// Everything the setup will protect: the browsers' profiles and the
    /// folders chosen by hand.
    fn guide_targets(&self) -> Vec<PathBuf> {
        let mut all = self.guide_profiles();
        all.extend(self.guide_folders.iter().cloned());
        all
    }
    fn guide_browsers(&self) -> impl Iterator<Item = &'static beaucold::browsers::Browser> + '_ {
        beaucold::browsers::BROWSERS
            .iter()
            .filter(|b| self.guide_picked.contains(b.id))
    }
    fn guide_names(&self) -> Vec<String> {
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
    fn guide_recheck(&self) -> Task<Msg> {
        let home = self.p.home_dir.clone();
        let picked: Vec<_> = self.guide_browsers().collect();
        Task::perform(
            off_runtime("running browsers", move || running_browsers(&home, &picked)),
            |found| Msg::GuideRunning(found.unwrap_or_default()),
        )
    }
    /// Encrypt the chosen browsers (with any folders already set up), then
    /// open everything again with the same password, so the browsers work
    /// straight away.
    fn guide_run(&mut self) -> Task<Msg> {
        let first_time = !self.has_encrypted_folders();
        if self.pass.is_empty() {
            self.error = "Enter your folder password.".into();
            return Task::none();
        }
        if first_time && self.pass != self.again {
            self.error = "The passwords don't match.".into();
            return Task::none();
        }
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
        for target in targets {
            if !dirs.contains(&target) {
                dirs.push(target);
            }
        }
        let (p, audit) = (self.p.clone(), self.audit.clone());
        let pass = std::mem::take(&mut self.pass);
        self.again.zeroize();
        self.busy = true;
        self.modal = Some(Modal::BrowserSetup(Guide::Working));
        Task::perform(
            off_runtime_result("browser setup", move || {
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
    fn refresh_browsers(&mut self) -> Task<Msg> {
        let p = self.p.clone();
        Task::perform(
            off_runtime("browsers", move || {
                let home = &p.home_dir;
                let registered = vault::registered_folders(&p)?;
                Ok::<Vec<BrowserInfo>, String>(
                    beaucold::browsers::BROWSERS
                        .iter()
                        .filter(|b| b.installed(home))
                        .map(|browser| {
                            let profile = browser.profile_dir(home);
                            let folders = vault::browser_folders_in(&registered, home, browser);
                            BrowserInfo {
                                browser,
                                size: profile.is_dir().then(|| beaucold::browsers::size(&profile)),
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
    /// Open the detailed log in the background.
    fn open_log(&mut self) -> Task<Msg> {
        if self.detailed_log.is_some() || self.log_opening {
            return Task::none();
        }
        self.log_opening = true;
        let paths = self.p.clone();
        Task::perform(
            off_runtime_result("detailed log", move || {
                beaucold::vault::log::open(&paths).map(|(writer, note)| {
                    (std::sync::Arc::new(std::sync::Mutex::new(writer)), note)
                })
            }),
            Msg::LogOpened,
        )
    }
    fn entry(&mut self, msg: String) {
        self.push_feed(msg, false);
    }
    fn push_feed(&mut self, text: String, alert: bool) {
        self.feed.push_front(FeedItem {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            text,
            alert,
            born: Instant::now(),
        });
        self.feed.truncate(500);
    }
    /// Record a sign of being watched: feed, status orb and the detector tile.
    fn alert(&mut self, detail: String, detector: Detector) {
        self.record("alert", &detail);
        self.push_feed(detail.clone(), true);
        self.unseen += 1;
        self.last_alert = Some(detail);
        self.flash = Some((detector, Instant::now()));
        let slot = detector.review_slot();
        self.review[slot] += 1;
        self.areas[slot].count(chrono::Local::now());
    }
    /// What to show while the camera runs; the first time, the face models
    /// download before the camera starts.
    fn camera_prompt(&self, look: &str) -> String {
        match vault::face::download_mb(&self.p) {
            0 => look.to_string(),
            mb => format!("Downloading the face models ({mb} MB, once), then: {look}"),
        }
    }
    fn refresh_vault(&mut self) {
        if !self.busy {
            self.heal();
        }
        self.count = vault::count(&self.p);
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
    fn start_phone(&mut self, job: beaucold::phone::Job, fill: Option<PhoneFill>, salt: [u8; 32]) {
        self.phone_runs += 1;
        self.phone = Some(PhoneRun {
            id: self.phone_runs,
            job,
            fill,
            salt,
            qr: None,
            stage: beaucold::phone::Stage::Preparing,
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
    fn heal(&mut self) {
        let Ok(healed) = vault::heal_missing(&self.p) else {
            return;
        };
        for path in healed {
            let detail = format!(
                "{} was deleted while locked, so BeauCold put it back. Your encrypted files are safe; unlock to open them.",
                path.display()
            );
            self.entry(detail.clone());
            self.log("folder_restored", &detail);
            self.notice = detail;
        }
    }
    /// Show the Halo ring in a new state; the clock restarts only on a change.
    fn set_halo(&mut self, kind: halo::Kind, purpose: FaceCheck) {
        if self.halo.map(|(k, _, p)| (k, p)) != Some((kind, purpose)) {
            self.halo = Some((kind, Instant::now(), purpose));
        }
    }
    /// The running face check ended badly: the ring turns red.
    fn halo_failed(&mut self) {
        if let Some((_, _, purpose)) = self.halo {
            self.set_halo(halo::Kind::Failed, purpose);
        }
    }
    /// Sheets that offer the face check, where a switched-off camera matters.
    fn uses_camera(m: Option<&Modal>) -> bool {
        matches!(
            m,
            Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Enroll | Setup::Password))
        ) || matches!(m, Some(Modal::Pass(mode)) if mode.decrypting())
            || matches!(m, Some(Modal::DetailedLog))
    }
    /// The setup step after `step`, skipping what is already done.
    fn setup_after(&self, step: Setup) -> Setup {
        match step {
            Setup::Intro if vault::face::download_mb(&self.p) > 0 => Setup::Download,
            Setup::Intro | Setup::Download if !self.face_enrolled => Setup::Enroll,
            Setup::Intro | Setup::Download | Setup::Enroll => Setup::Password,
            Setup::Password | Setup::Done => Setup::Done,
        }
    }
    /// Show a setup step; the download step starts downloading at once.
    fn setup_step(&mut self, step: Setup) -> Task<Msg> {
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
    fn is_alert(m: Option<&Modal>) -> bool {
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
    fn alert_button(m: &Modal) -> &'static str {
        match m {
            Modal::Device(..) => "Leave it running",
            _ => "OK",
        }
    }
    /// Title and details of an alert, for its window or the in-app sheet.
    fn alert_text(&self, m: &Modal) -> Option<(String, String)> {
        Some(match m {
            Modal::Threat(peer, time) => {
                let endpoint = if peer.remote == 0 {
                    format!("{} (server log)", peer.ip)
                } else {
                    std::net::SocketAddr::new(peer.ip, peer.remote).to_string()
                };
                let title = if peer.remote == 0 {
                    "A VNC viewer connected"
                } else if peer.outbound {
                    "Your screen may be sent to someone"
                } else {
                    "Someone connected to your computer"
                };
                let rule = if peer.remote != 0 {
                    self.c.custom_ports.get(&peer.local).cloned()
                } else {
                    None
                }
                .unwrap_or_else(|| peer.protocol.into());
                let port = if peer.remote == 0 {
                    String::new()
                } else {
                    format!(" · local port {}", peer.local)
                };
                (
                    title.into(),
                    format!("{rule} · {endpoint}{port}\nDetected {time}"),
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
                    "{detail}\nYou can leave it running. BeauCold will tell you when it turns off."
                ),
            ),
            _ => return None,
        })
    }
    /// Show an alert in front of everything, in its own window. One window at
    /// a time; later alerts wait their turn.
    fn raise(&mut self, m: Modal) -> Task<Msg> {
        let busy = if self.alert_window_failed {
            self.modal.is_some()
        } else {
            self.alert.is_some()
        };
        if busy {
            let repeat = matches!(&m, Modal::Threat(peer, _)
                if self.pending.iter().any(|q| matches!(q, Modal::Threat(p, _) if p == peer)));
            if !repeat && self.pending.len() < 128 {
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
        self.alert = Some(m);
        let dark = Colors::new(self.appearance()).dark;
        Task::perform(
            off_runtime_result("alert window", move || {
                // The running program file, even after an update or reinstall
                // replaced it on disk (its path then no longer leads to it).
                let program = std::path::PathBuf::from("/proc/self/exe");
                crate::popup::show(&program, dark, &title, &detail, button)
            }),
            Msg::AlertClosed,
        )
    }
    /// Whether anything on screen is moving. Animations only run while the
    /// window has focus, so a backgrounded BeauCold costs no redraws.
    fn animating(&self) -> bool {
        if !self.focused {
            return false;
        }
        let quick = self.tab_changed.elapsed() < Duration::from_millis(280)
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
            || self
                .feed
                .front()
                .is_some_and(|f| f.born.elapsed() < Duration::from_millis(400));
        quick
            || self.busy
            || self.update_busy
            || self.update_checking
            || self.phone.is_some()
            || matches!(self.modal, Some(Modal::PhoneSetup(_)))
            || self
                .halo
                .is_some_and(|(_, since, _)| since.elapsed() < Duration::from_secs(1))
            || (matches!(self.modal, Some(Modal::FaceSetup(Setup::Done)))
                && self.opened.elapsed() < Duration::from_secs(1))
            // The setup's little stories move the whole time it's open.
            || matches!(self.modal, Some(Modal::BrowserSetup(_)))
            || self
                .flash
                .is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(3))
            || (self.tab == Tab::Monitor && self.active())
    }
    fn open(&mut self, m: Modal) {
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
        self.phone = None;
        self.halo = None;
        self.log_confirm_clear = false;
        self.no_backup_asked = false;
        self.erase_confirm.clear();
        self.modal = Some(m);
    }
    fn next(&mut self) {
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
    fn directory_setup(&mut self) {
        self.tab = Tab::Vault;
        if self.count != Ok(0) {
            self.open(Modal::Pass(Mode::Decrypt));
        } else if self.c.encrypt_dirs.is_empty()
            || self
                .c
                .encrypt_dirs
                .iter()
                .any(|d| !vault::managed(&self.p, d))
        {
            self.open(Modal::Pass(Mode::Encrypt));
        } else {
            self.notice = "Your encrypted directories are already set up.".into();
        }
    }
    fn save(&mut self) {
        self.notice = match self.c.save_atomic(&self.p) {
            Ok(()) => "Settings saved".into(),
            Err(e) => e.to_string(),
        };
    }
    fn active(&self) -> bool {
        self.c.monitoring && (self.c.watch_sessions || self.c.watch_processes || self.tcp_enabled())
    }
    /// Start the connection watcher afresh (every connection counts as new).
    fn reset_watch(&mut self) {
        *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Watch::default();
    }
    /// A connection table can't be read right now.
    fn tcp_unavailable(&self) -> bool {
        self.watch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unavailable
            .contains(&true)
    }
    fn tcp_enabled(&self) -> bool {
        self.c.watch_vnc
            || self.c.watch_ssh
            || self.c.watch_rdp
            || self.c.watch_tools
            || !self.c.custom_ports.is_empty()
    }
    fn limited_coverage(&self) -> bool {
        (self.tcp_enabled() && self.tcp_unavailable())
            || self.sessions_unavailable
            || (self.c.watch_processes && (self.processes_unavailable || self.processes_hidden))
            || (self.c.screenshot_alerts && self.screenshots_unavailable)
    }
    fn needs_passphrase(&self, mode: Mode) -> bool {
        mode.decrypting()
            || (mode == Mode::Encrypt
                && self
                    .c
                    .encrypt_dirs
                    .iter()
                    .any(|dir| !vault::managed(&self.p, dir)))
    }
}
/// Act on BeauCold's window (its only one).
fn on_window(f: impl Fn(iced::window::Id) -> Task<Msg> + Send + 'static) -> Task<Msg> {
    iced::window::oldest().and_then(f)
}

impl App {
    pub fn new((p, mut c, tab): (AppPaths, Config, Tab)) -> (Self, Task<Msg>) {
        crate::theme::set_accent(c.accent);
        for path in vault::removal_paths(&p).unwrap_or_default() {
            if !c.encrypt_dirs.contains(&path) {
                c.encrypt_dirs.push(path);
            }
        }
        let count = vault::count(&p);
        let modal = if count != Ok(0) {
            Some(Modal::Pass(Mode::Startup))
        } else {
            None
        };
        let audit = AuditLogger::new(p.audit_log.clone());
        let open_dirs = vault::unlocked_dirs(&p).unwrap_or_default();
        let face_enrolled = vault::face::enrolled(&p);
        let helper = vault::gocryptfs_path(&p);
        let helper_ready = helper.is_ok();
        let helper_status = helper
            .map(|path| format!("Using {}", path.display()))
            .unwrap_or_else(|e| e);
        let mut app = Self {
            update_status: String::new(),
            update_busy: false,
            update_checking: false,
            update_release: None,
            update_banner: None,
            update_prompt: false,
            update_skipped: None,
            helper_status,
            helper_ready,
            helper_updating: false,
            helper_version: None,
            helper_outdated: false,
            helper_update: None,
            helper_can_install: false,
            helper_refused: None,
            helper_check: 0,
            setup_pending: false,
            face_enrolled,
            phone_enrolled: vault::phone::enrolled(&p),
            phone: None,
            phone_runs: 0,
            backdrops: [false, true]
                .map(|dark| std::sync::Arc::new(glass::Backdrop::built_in(dark))),
            settings_section: 0,
            camera_on: true,
            choosing_folder: false,
            camera_hidden: false,
            screenshots_unavailable: false,
            camera_in_use: false,
            microphone_in_use: false,
            own_camera_use: false,
            recent_shots: HashMap::new(),
            halo: None,
            current_password: Zeroizing::default(),
            installing_helper: false,
            p,
            c,
            tab,
            modal,
            count,
            audit,
            watch: Default::default(),
            sessions: BTreeSet::new(),
            session_generation: 0,
            sessions_unavailable: false,
            recent_logins: Vec::new(),
            user_name: beaucold::logins::own_user(),
            detailed_log: None,
            log_queue: Vec::new(),
            log_dropped: None,
            log_opening: false,
            log_status: "Opening…".into(),
            log_report: None,
            log_unread: 0,
            log_confirm_clear: false,
            sharers: BTreeSet::new(),
            process_generation: 0,
            processes_unavailable: false,
            processes_hidden: false,
            system_theme: system_theme(),
            focused: true,
            rule_port: String::new(),
            rule_label: String::new(),
            feed: VecDeque::new(),
            pending: VecDeque::new(),
            alert: None,
            alert_window_failed: false,
            opened: Instant::now(),
            pass: Zeroizing::default(),
            again: Zeroizing::default(),
            busy: false,
            dir: String::new(),
            dir_error: String::new(),
            notice: String::new(),
            error: String::new(),
            clock: Instant::now(),
            unseen: 0,
            last_alert: None,
            flash: None,
            review: [0; 3],
            areas: Default::default(),
            last_check: None,
            open_dirs,
            ticks: 0,
            tab_changed: Instant::now(),
            section_changed: Instant::now(),
            flipped: None,
            preset_changed: None,
            segment_moved: None,
            last_title_press: None,
            traffic_hover: false,
            resizing: false,
            window_size: Size::new(980., 640.),
            erase_confirm: String::new(),
            no_backup_asked: false,
            backup_reminded: None,
            browsers: Vec::new(),
            vault_selected: None,
            unlock_pending_how: None,
            last_opened_how: None,
            backups: Vec::new(),
            close_pids: Vec::new(),
            pending_browser: None,
            guide_picked: BTreeSet::new(),
            guide_plan: None,
            guide_open: Vec::new(),
            guide_notes: Vec::new(),
            guide_folders: Vec::new(),
        };
        // Repair deleted folders before anything shows the vault state.
        app.refresh_vault();
        if let Err(e) = &app.count {
            app.error = e.clone();
            app.notice = e.clone();
        }
        let startup = if std::env::var_os("SCREENGUARD_LOGIN").as_deref()
            == Some(std::ffi::OsStr::new("1"))
            && app.modal.is_none()
        {
            app.focused = false;
            on_window(move |id| iced::window::minimize(id, true))
        } else {
            Task::none()
        };
        let check = Task::perform(async {}, |_| Msg::AutoCheckUpdates);
        let remind = Task::perform(async {}, |_| Msg::BackupReminder);
        app.sync_launchers();
        // Started by a browser's app menu entry with nothing running yet.
        let pending = match std::env::var("BEAUCOLD_OPEN_BROWSER") {
            Ok(request) => {
                std::env::remove_var("BEAUCOLD_OPEN_BROWSER");
                match beaucold::instance::decode_browser(&request) {
                    Some((id, args)) => Task::perform(async {}, move |_| {
                        Msg::OpenBrowser(id.clone(), args.clone())
                    }),
                    None => Task::none(),
                }
            }
            Err(_) => Task::none(),
        };
        let gocryptfs = app.check_gocryptfs();
        // Earlier versions saved the face profile unencrypted; move it into
        // the keyring and wipe the file.
        let paths = app.p.clone();
        let secure_job = move || vault::face::secure_legacy_profile(&paths);
        // Debug builds only: open the browser setup at a step, for recording
        // its animations (BEAUCOLD_PREVIEW=vault|browsers|choose|working|done).
        #[allow(unused_mut)]
        let mut preview = Task::none();
        #[cfg(debug_assertions)]
        if let Ok(step) = std::env::var("BEAUCOLD_PREVIEW") {
            let step = match step.as_str() {
                "browsers" => Guide::Browsers,
                "choose" => Guide::Choose,
                "working" => Guide::Working,
                "done" => Guide::Done,
                _ => Guide::Vault,
            };
            preview = app.refresh_browsers();
            app.guide_picked = ["firefox", "chrome"].into_iter().collect();
            app.modal = Some(Modal::BrowserSetup(step));
        }
        // Plain-text copies of the detailed log left by a crash.
        beaucold::vault::log::remove_exports();
        let secure = Task::perform(
            off_runtime_result("face profile", secure_job),
            Msg::ProfileSecured,
        );
        let browsers = app.refresh_browsers();
        (
            app,
            Task::batch([
                startup, check, remind, pending, gocryptfs, secure, preview, browsers,
            ]),
        )
    }
    pub fn title(&self) -> String {
        "BeauCold".into()
    }
    pub fn theme(&self) -> Theme {
        let k = Colors::new(self.appearance());
        Theme::custom(
            if k.dark {
                "BeauCold dark"
            } else {
                "BeauCold light"
            },
            theme::Palette {
                background: k.window,
                text: k.text,
                primary: k.accent,
                success: k.success,
                warning: k.warning,
                danger: k.danger,
            },
        )
    }
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Focus(true) => return iced::widget::operation::focus_previous(),
            Msg::Focus(false) => return iced::widget::operation::focus_next(),
            Msg::Frame => (),
            Msg::CheckUpdates => {
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_checking = true;
                self.update_release = None;
                self.update_banner = None;
                self.update_status = "Checking for updates…".into();
                return check_updates(false);
            }
            Msg::ShowUpdates => {
                self.open(Modal::Update);
                // Nothing known yet: look right away.
                if self.update_release.is_none() && self.update_status.is_empty() {
                    return self.update(Msg::CheckUpdates);
                }
            }
            Msg::AutoCheckUpdates => {
                // Never interrupt a manual check or an install in progress.
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_checking = true;
                return check_updates(true);
            }
            Msg::UpdatesChecked(auto, result) => {
                self.update_checking = false;
                match result {
                    Ok(Some(release)) => {
                        self.update_status = format!("Version {} is available", release.version);
                        let ask = !auto || self.update_skipped != Some(release.build);
                        self.update_banner = release.banner.as_deref().and_then(prepare_banner);
                        self.update_release = Some(release);
                        if ask {
                            if self.modal.is_none() {
                                self.open(Modal::Update);
                            } else if !matches!(self.modal, Some(Modal::Update)) {
                                self.update_prompt = true;
                            }
                        }
                    }
                    Ok(None) => {
                        self.update_release = None;
                        self.update_banner = None;
                        self.update_status = "Up to date".into();
                    }
                    // Background checks fail quietly (offline, local build…).
                    Err(error) if !auto => self.update_status = error,
                    Err(_) => {}
                }
            }
            Msg::UpdateLater => {
                if !self.update_busy {
                    self.update_skipped = self.update_release.as_ref().map(|r| r.build);
                    return self.update(Msg::Close);
                }
            }
            Msg::DownloadUpdate => {
                if self.busy || self.installing_helper || self.update_busy || self.update_checking {
                    return Task::none();
                }
                if let Some(release) = self.update_release.clone() {
                    self.update_busy = true;
                    self.update_status = "Downloading and checking the signature…".into();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                beaucold::updates::install_and_restart(&release)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::UpdateDownloaded,
                    );
                }
            }
            Msg::UpdateDownloaded(result) => {
                self.update_busy = false;
                self.update_status = match result {
                    Ok(()) => {
                        beaucold::vault::log::remove_exports();
                        return on_window(iced::window::close);
                    }
                    Err(error) => error,
                };
            }
            Msg::RulePort(v) => self.rule_port = v,
            Msg::RuleLabel(v) => self.rule_label = v,
            Msg::InstallGocryptfs => {
                if self.installing_helper || self.update_busy {
                    return Task::none();
                }
                if vault::gocryptfs_path(&self.p).is_ok() {
                    self.helper_ready = true;
                    self.directory_setup();
                    return Task::none();
                }
                self.installing_helper = true;
                self.helper_updating = false;
                // A check still running from before is out of date now.
                self.helper_check += 1;
                self.helper_status = "Downloading and checking gocryptfs…".into();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::install_gocryptfs(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::GocryptfsInstalled,
                );
            }
            Msg::UpdateGocryptfs => {
                if self.installing_helper || self.update_busy || self.busy {
                    return Task::none();
                }
                self.installing_helper = true;
                self.helper_updating = true;
                self.helper_check += 1;
                self.helper_status = "Updating gocryptfs…".into();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::install_gocryptfs(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::GocryptfsInstalled,
                );
            }
            Msg::GocryptfsInstalled(result) => {
                let updating = std::mem::take(&mut self.helper_updating);
                self.installing_helper = false;
                match result {
                    Ok(message) => {
                        self.helper_ready = true;
                        self.helper_status = message;
                        if !updating {
                            if self.modal.is_some() {
                                self.setup_pending = true;
                            } else {
                                self.directory_setup();
                            }
                        }
                        return self.check_gocryptfs();
                    }
                    Err(e) => {
                        self.helper_ready = vault::gocryptfs_path(&self.p).is_ok();
                        let verb = if updating { "Update" } else { "Installation" };
                        self.helper_status = format!("{verb} failed: {e}");
                    }
                }
            }
            Msg::GocryptfsChecked(check, status) => {
                if self.installing_helper || check != self.helper_check {
                    return Task::none();
                }
                let min = vault::MIN_GOCRYPTFS_VERSION;
                let min_str = format!("{}.{}.{}", min.0, min.1, min.2);
                self.helper_refused = None;
                match status {
                    vault::GocryptfsStatus::Ready {
                        path,
                        version,
                        update_available,
                    } => {
                        self.helper_ready = true;
                        self.helper_outdated = false;
                        self.helper_version = version;
                        self.helper_update = update_available;
                        self.helper_can_install = update_available.is_some();
                        self.helper_status = match (version, update_available) {
                            (Some(v), Some(next)) => {
                                format!("gocryptfs {v} · {next} available ({})", path.display())
                            }
                            (Some(v), None) => format!("gocryptfs {v} · {}", path.display()),
                            (None, _) => format!("Using {}", path.display()),
                        };
                    }
                    vault::GocryptfsStatus::Unreadable {
                        path,
                        error,
                        update_available,
                    } => {
                        self.helper_ready = true;
                        self.helper_outdated = false;
                        self.helper_version = None;
                        self.helper_update = update_available;
                        self.helper_can_install = update_available.is_some();
                        self.helper_status = match update_available {
                            Some(next) => format!(
                                "Couldn't read the gocryptfs version ({error}) · {next} available · {}",
                                path.display()
                            ),
                            None => format!(
                                "Couldn't read the gocryptfs version ({error}) · {}",
                                path.display()
                            ),
                        };
                    }
                    vault::GocryptfsStatus::Outdated {
                        path,
                        version,
                        update_available,
                    } => {
                        self.helper_ready = true;
                        self.helper_outdated = true;
                        self.helper_version = Some(version);
                        self.helper_update = update_available;
                        self.helper_can_install = update_available.is_some();
                        self.helper_status = match update_available {
                            Some(next) => format!(
                                "gocryptfs {version} is outdated ({min_str}+ recommended; {next} available)"
                            ),
                            None => format!(
                                "gocryptfs {version} is outdated ({min_str}+ recommended) · {}",
                                path.display()
                            ),
                        };
                    }
                    vault::GocryptfsStatus::Refused {
                        reason,
                        can_install,
                    } => {
                        self.helper_ready = false;
                        self.helper_outdated = false;
                        self.helper_version = None;
                        self.helper_update = None;
                        self.helper_can_install = can_install;
                        self.helper_status = reason.clone();
                        self.helper_refused = Some(reason.clone());
                        self.log("gocryptfs_refused", &reason);
                    }
                    vault::GocryptfsStatus::Missing {
                        reason,
                        can_install,
                    } => {
                        self.helper_ready = false;
                        self.helper_outdated = false;
                        self.helper_version = None;
                        self.helper_update = None;
                        self.helper_can_install = can_install;
                        self.helper_status = reason;
                    }
                }
            }
            Msg::SaveRule => {
                if let Some(port) = self
                    .rule_port
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p != 0)
                {
                    if Config::valid_port_label(&self.rule_label) {
                        self.c
                            .custom_ports
                            .insert(port, self.rule_label.trim().to_string());
                        self.rule_port.clear();
                        self.rule_label.clear();
                        self.save();
                        return Task::none();
                    }
                }
                self.notice = "Enter a port from 1–65535 and a label of up to 128 bytes.".into();
            }
            Msg::DropRule(port) => {
                self.c.custom_ports.remove(&port);
                self.save();
            }
            Msg::WindowFocus(v) => {
                self.focused = v;
                if v && self.c.theme == ThemeMode::System {
                    self.system_theme = system_theme();
                }
            }
            Msg::NotificationFailed(true) => {
                self.notice =
                    "Desktop notification delivery failed. Check the connection feed.".into()
            }
            Msg::NotificationFailed(false) => (),
            Msg::ShowWindow => {
                self.focused = true;
                return Task::batch([
                    on_window(move |id| iced::window::minimize(id, false)),
                    on_window(iced::window::gain_focus),
                ]);
            }
            Msg::Background => {
                self.focused = false;
                return on_window(move |id| iced::window::minimize(id, true));
            }
            Msg::Quit => {
                if !self.update_busy && !self.busy {
                    // Plain-text copies of the detailed log don't outlive BeauCold.
                    beaucold::vault::log::remove_exports();
                    self.log(
                        "monitor_stopped",
                        "BeauCold stopped; monitoring ends until it starts again.",
                    );
                    return on_window(iced::window::close);
                }
            }
            Msg::SettingsSection(i) => {
                if self.settings_section != i {
                    self.section_changed = Instant::now();
                }
                self.settings_section = i;
            }
            Msg::Tab(t) => {
                if self.tab != t {
                    self.tab_changed = Instant::now();
                }
                self.tab = t;
                self.notice.clear();
                if t == Tab::Vault {
                    return self.refresh_browsers();
                }
            }
            Msg::SelectVault(pick) => {
                self.vault_selected = Some(pick);
            }
            Msg::QuickPhone => {
                if !self.busy {
                    if self.phone_enrolled {
                        self.open(Modal::Pass(Mode::Decrypt));
                        return self.update(Msg::PhoneUse(PhoneFill::Pass));
                    }
                    return self.update(Msg::PhoneSetup);
                }
            }
            Msg::LockAll => {
                if self.busy || self.update_busy {
                    return Task::none();
                }
                self.refresh_vault();
                if self.c.encrypt_dirs.is_empty() {
                    self.tab = Tab::Vault;
                    return self.update(Msg::BrowserGuide(None));
                }
                if self.needs_passphrase(Mode::Encrypt) {
                    self.open(Modal::Pass(Mode::Encrypt));
                    return Task::none();
                }
                if self.open_dirs.is_empty() {
                    self.notice = "All protected items are already locked.".into();
                    return Task::none();
                }
                let busy = vault::in_use(&self.p).unwrap_or_default();
                if !busy.is_empty() {
                    self.open(Modal::Pass(Mode::Encrypt));
                    let names: Vec<String> = busy
                        .iter()
                        .map(|(folder, users)| {
                            match beaucold::browsers::for_profile(&self.p.home_dir, folder) {
                                Some(b) => b.name.to_string(),
                                None => {
                                    let mut programs: Vec<&str> =
                                        users.iter().map(|(_, n)| n.as_str()).collect();
                                    programs.dedup();
                                    format!("{} (in {})", programs.join(", "), folder.display())
                                }
                            }
                        })
                        .collect();
                    self.close_pids = busy
                        .iter()
                        .flat_map(|(_, users)| users.iter().map(|(pid, _)| *pid))
                        .collect();
                    self.error = format!(
                        "Close {} first: it still has files open.",
                        names.join(" and ")
                    );
                    return Task::none();
                }
                self.busy = true;
                let p = self.p.clone();
                let dirs = self.c.encrypt_dirs.clone();
                let audit = self.audit.clone();
                return Task::perform(
                    off_runtime_result("lock all", move || {
                        vault::execute(&p, Mode::Encrypt, &dirs, Zeroizing::default(), Some(&audit))
                    }),
                    Msg::Done,
                );
            }
            Msg::LockItem(name, folders) => {
                if self.busy || self.update_busy || folders.is_empty() {
                    return Task::none();
                }
                self.busy = true;
                let paths = self.p.clone();
                return Task::perform(
                    off_runtime_result("lock item", move || {
                        for folder in &folders {
                            vault::lock_folder(&paths, folder)?;
                        }
                        Ok(())
                    }),
                    move |res| Msg::ItemLocked(name.clone(), res),
                );
            }
            Msg::ItemLocked(name, result) => {
                self.busy = false;
                self.refresh_vault();
                let measure = self.refresh_browsers();
                match result {
                    Ok(()) => {
                        let note = format!("{name} locked.");
                        self.notice = note.clone();
                        self.log("folder_locked", &note);
                    }
                    Err(e) if e == vault::STILL_OPEN => {
                        self.notice = format!("Close {name} first: it still has files open.");
                    }
                    Err(e) => {
                        self.notice = format!("Couldn't lock {name}: {e}");
                    }
                }
                return measure;
            }
            Msg::OpenFolder(path) => {
                return Task::perform(
                    off_runtime_result("open folder", move || {
                        let status = beaucold::tools::command("xdg-open")
                            .arg(&path)
                            .status()
                            .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!("Open {} in your file manager.", path.display()))
                        }
                    }),
                    Msg::BackupOpened,
                );
            }
            Msg::OpenUrl(url) => {
                return Task::perform(
                    off_runtime_result("open url", move || {
                        let status = beaucold::tools::command("xdg-open")
                            .arg(url)
                            .status()
                            .map_err(|e| format!("Could not open {url}: {e}"))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!("Open {url} in your browser."))
                        }
                    }),
                    Msg::BackupOpened,
                );
            }
            Msg::GuideAddTyped => {
                if self.busy || self.dir.trim().is_empty() {
                    return Task::none();
                }
                let mut taken = self.c.encrypt_dirs.clone();
                taken.extend(self.guide_profiles());
                taken.extend(self.guide_folders.iter().cloned());
                match vault::add_path(&self.p, &self.dir, &taken) {
                    Ok(folder) => {
                        self.guide_folders.push(folder);
                        self.dir.clear();
                        self.dir_error.clear();
                        self.error.clear();
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::Toggle(key, v) => {
                self.flipped = Some((format!("{key:?}"), Instant::now()));
                if matches!(key, Switch::Monitoring | Switch::Sessions) {
                    self.session_generation += 1;
                    self.sessions.clear();
                    self.sessions_unavailable = false;
                }
                if matches!(key, Switch::Monitoring | Switch::Processes) {
                    self.process_generation += 1;
                    self.sharers.clear();
                    self.processes_unavailable = false;
                    self.processes_hidden = false;
                }
                match key {
                    Switch::Sessions => self.c.watch_sessions = v,
                    Switch::Monitoring => {
                        self.c.monitoring = v;
                        self.reset_watch();
                        self.pending.clear();
                        self.save();
                        return Task::none();
                    }
                    Switch::Vnc => self.c.watch_vnc = v,
                    Switch::Ssh => self.c.watch_ssh = v,
                    Switch::GitHubSsh => self.c.allow_github_ssh = v,
                    Switch::Rdp => self.c.watch_rdp = v,
                    Switch::Tools => self.c.watch_tools = v,
                    Switch::Processes => self.c.watch_processes = v,
                    Switch::Alerts => self.c.auto_alert_modal = v,
                    Switch::Screenshots => {
                        self.c.screenshot_alerts = v;
                        self.screenshots_unavailable = false;
                    }
                    Switch::Devices => {
                        self.c.device_alerts = v;
                        self.camera_in_use = false;
                        self.microphone_in_use = false;
                        self.own_camera_use = false;
                    }
                };
                self.c.sync_preset_from_toggles();
                self.save();
                if !self.c.auto_alert_modal {
                    self.pending.clear()
                }
            }
            Msg::Preset(p) => {
                const ORDER: [SecurityPreset; 4] = [
                    SecurityPreset::Relaxed,
                    SecurityPreset::Normal,
                    SecurityPreset::Strict,
                    SecurityPreset::Custom,
                ];
                let before = ORDER.iter().position(|x| *x == self.c.preset).unwrap_or(0);
                self.segment_moved = Some(("preset", before, Instant::now()));
                self.preset_changed = Some((self.c.clone(), Instant::now()));
                self.c.apply_preset(p);
                self.save();
                if !self.c.auto_alert_modal {
                    self.pending.clear()
                }
            }
            Msg::Path(s) => {
                self.dir_error.clear();
                self.dir = s;
            }
            Msg::ChooseFolder => {
                if self.choosing_folder || self.busy {
                    return Task::none();
                }
                self.choosing_folder = true;
                self.dir_error.clear();
                let home = self.p.home_dir.clone();
                let job = move || crate::picker::choose_folder(&home);
                return Task::perform(off_runtime_result("folder picker", job), Msg::FolderChosen);
            }
            Msg::FolderChosen(result) => {
                self.choosing_folder = false;
                match result {
                    // Adding checks the folder exactly as a typed path is checked.
                    Ok(Some(path)) => {
                        self.dir = path;
                        return self.update(Msg::Add);
                    }
                    Ok(None) => (),
                    Err(e) => self.dir_error = e,
                }
            }
            Msg::Add => match vault::add_path(&self.p, &self.dir, &self.c.encrypt_dirs) {
                Ok(p) => {
                    self.c.encrypt_dirs.push(p);
                    self.dir.clear();
                    self.dir_error.clear();
                    self.save()
                }
                Err(e) => self.dir_error = e,
            },
            Msg::Remove(i) => {
                if let Some(path) = self.c.encrypt_dirs.get(i) {
                    if vault::managed(&self.p, path) {
                        self.open(Modal::RemoveEncryption(path.clone()));
                    } else if self.count == Ok(0) {
                        self.c.encrypt_dirs.remove(i);
                        self.save();
                    }
                }
            }
            Msg::ReviewBackup(dir) => {
                if let Some(path) = vault::retained_backup(&self.p, &dir) {
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let status = beaucold::tools::command("xdg-open")
                                    .arg(&path)
                                    .status()
                                    .map_err(|e| {
                                        format!("Could not open {}: {e}", path.display())
                                    })?;
                                if status.success() {
                                    Ok(())
                                } else {
                                    Err(format!("Open {} in your file manager.", path.display()))
                                }
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::BackupOpened,
                    );
                }
                self.notice = "The original backup is no longer at the recorded path.".into();
            }
            Msg::DeleteBackup(dir) => {
                if vault::retained_backup(&self.p, &dir).is_some() {
                    self.open(Modal::DeleteBackup(dir));
                } else {
                    self.notice = "The original backup is no longer at the recorded path.".into();
                }
            }
            Msg::BackupDeleted(result) => {
                self.busy = false;
                match result {
                    Ok(message) => {
                        self.notice = message;
                        self.next();
                    }
                    Err(error) => self.error = error,
                }
            }
            Msg::BackupOpened(result) => {
                if let Err(error) = result {
                    self.notice = error;
                }
            }
            Msg::EncryptionRemoved(path, result) => {
                self.busy = false;
                self.refresh_vault();
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(message) => {
                        self.c.encrypt_dirs.retain(|dir| dir != &path);
                        self.notice = message;
                        self.next();
                    }
                    Err(error) => {
                        self.error = error;
                    }
                }
                return measure;
            }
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
                    self.entry(status.into());
                    self.log("monitor_status", status);
                }
                if let Ok(current) = result {
                    let previous = std::mem::replace(&mut self.sessions, current);
                    let fresh: Vec<_> = self.sessions.difference(&previous).cloned().collect();
                    let mut notifications = Vec::new();
                    let mut windows = Vec::new();
                    for id in fresh {
                        if self.already_reported(&id) {
                            continue;
                        }
                        let detail =
                            format!("Someone is signed in to this computer remotely: {id}.");
                        self.alert(detail.clone(), Detector::Sessions);
                        self.log("remote_session", &detail);
                        if self.c.auto_alert_modal {
                            if !self.focused {
                                notifications.push(detail.clone());
                            }
                            windows.push(self.raise(Modal::Session(detail)));
                        }
                    }
                    windows.push(notify(notifications));
                    return Task::batch(windows);
                }
            }
            Msg::Foreign(activity) => {
                if !self.c.monitoring || !self.c.watch_sessions {
                    return Task::none();
                }
                // The log keeps the whole command; the alert a readable one.
                self.log_split("foreign_activity", &activity.audit(), &activity.record());
                // Console (tty) activity goes to the detailed log only: the
                // status dot turns red, with no alert or activity line.
                let console = activity.reason == beaucold::foreign::Reason::Terminal
                    && activity.tty.starts_with("tty");
                if console {
                    return Task::none();
                }
                let detail = activity.summary();
                self.alert(detail.clone(), Detector::Sessions);
                if self.c.auto_alert_modal {
                    let mut commands = Vec::new();
                    if !self.focused {
                        commands.push(notify(vec![detail.clone()]));
                    }
                    commands.push(self.raise(Modal::Foreign(detail)));
                    return Task::batch(commands);
                }
            }
            Msg::Login(login) => {
                if !self.c.monitoring || !self.c.watch_sessions {
                    return Task::none();
                }
                let words = login.describe(&self.user_name);
                self.log("remote_login", &words);
                if self.already_reported(&words) {
                    return Task::none();
                }
                let detail = format!(
                    "{words}. It's in the computer's login records, even if it already ended."
                );
                self.alert(detail.clone(), Detector::Sessions);
                if self.c.auto_alert_modal {
                    let mut commands = Vec::new();
                    if !self.focused {
                        commands.push(notify(vec![detail.clone()]));
                    }
                    commands.push(self.raise(Modal::Session(detail)));
                    return Task::batch(commands);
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
                    self.entry(status.into());
                    self.log("monitor_status", status);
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
                    self.entry(status.into());
                    self.log("monitor_status", status);
                }
                self.last_check = Some(Instant::now());
                let current: BTreeSet<Sharer> = scan.found.into_iter().collect();
                let previous = std::mem::replace(&mut self.sharers, current.clone());
                for gone in previous.difference(&current) {
                    let detail =
                        format!("{} stopped ({}, pid {})", gone.tool, gone.program, gone.pid);
                    self.entry(detail.clone());
                    let _ = self.audit.log_event("sharing_program_stopped", &detail);
                }
                let fresh: Vec<_> = self.sharers.difference(&previous).cloned().collect();
                let mut notifications = Vec::new();
                let mut windows = Vec::new();
                for sharer in fresh {
                    let detail = sharer.detail();
                    self.alert(detail.clone(), Detector::Programs);
                    self.log("sharing_program", &detail);
                    // Its screenshot alert already put up a window.
                    let shown = self
                        .recent_shots
                        .get(&sharer.pid)
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(60));
                    if self.c.auto_alert_modal && !shown {
                        if !self.focused {
                            notifications.push(detail.clone());
                        }
                        windows.push(self.raise(Modal::Program(detail)));
                    }
                }
                windows.push(notify(notifications));
                return Task::batch(windows);
            }
            Msg::Tick => {
                self.ticks = self.ticks.wrapping_add(1);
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
                if self.ticks.is_multiple_of(4) {
                    self.refresh_vault();
                    // Notice the camera being switched on or off while a face
                    // sheet is open (never while the camera is in use).
                    if !self.busy && Self::uses_camera(self.modal.as_ref()) {
                        self.camera_on = vault::face::camera_on();
                    }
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
            }
            Msg::Network {
                previous,
                peers,
                closed,
                vnc_events,
            } => {
                if !self.c.monitoring || !self.tcp_enabled() {
                    return Task::none();
                }
                self.last_check = Some(Instant::now());
                let now = self
                    .watch
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .unavailable;
                for (i, family) in ["IPv4", "IPv6"].iter().enumerate() {
                    if previous[i] != now[i] {
                        let state = if now[i] { "unavailable" } else { "restored" };
                        let detail = format!("{family} TCP monitoring {state}");
                        self.entry(detail.clone());
                        self.log("monitor_status", &detail);
                    }
                }
                let mut notifications = Vec::new();
                let mut windows = Vec::new();
                for peer in closed {
                    self.log("connection_closed", &format!("Closed: {}", peer.detail()));
                }
                for line in vnc_events {
                    // A viewer connecting is already reported with its
                    // connection; failed passwords and departures are new.
                    if line.contains("Got connection from client") {
                        self.log("x11vnc", &line);
                        continue;
                    }
                    let detail = format!("x11vnc screen sharing activity: {line}");
                    self.alert(detail.clone(), Detector::Vnc);
                    self.log("x11vnc", &line);
                    if !self.focused && self.c.auto_alert_modal {
                        notifications.push(detail.clone());
                    }
                    if self.c.auto_alert_modal {
                        windows.push(self.raise(Modal::Program(detail)));
                    }
                }
                for peer in peers {
                    let time = chrono::Local::now().format("%F  %T").to_string();
                    let mut detail = peer.detail();
                    if peer.remote != 0 && !peer.outbound {
                        if let Some(label) = self.c.custom_ports.get(&peer.local) {
                            detail = format!("{detail} · {label}");
                        }
                    }
                    self.alert(detail.clone(), Detector::for_protocol(peer.protocol));
                    self.log("remote_connection", &detail);
                    if !self.focused && self.c.auto_alert_modal {
                        notifications.push(detail);
                    }
                    if self.c.auto_alert_modal {
                        windows.push(self.raise(Modal::Threat(peer, time)));
                    }
                }
                windows.push(notify(notifications));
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
                };
                self.alert(format!("Test alert · {}", peer.detail()), Detector::Vnc);
                return self.raise(Modal::Threat(
                    peer,
                    chrono::Local::now().format("%F  %T").to_string(),
                ));
            }
            // Waiting for the phone: Close stops that first.
            Msg::Close if self.phone.is_some() => self.phone = None,
            Msg::Close => {
                // Not while an update installs: BeauCold restarts at its end.
                if !self.busy && !self.update_busy {
                    // Plain-text copies of the detailed log made for the
                    // text editor go with the log's sheet.
                    if matches!(self.modal, Some(Modal::DetailedLog)) {
                        beaucold::vault::log::remove_exports();
                    }
                    self.pending_browser = None;
                    let was_alert = Self::is_alert(self.modal.as_ref());
                    self.next();
                    if was_alert && !Self::is_alert(self.modal.as_ref()) {
                        self.unseen = 0;
                    }
                }
            }
            Msg::Ack => {
                self.unseen = 0;
                self.review = [0; 3];
            }
            Msg::ShowActivity => {
                self.tab = Tab::Monitor;
                self.tab_changed = Instant::now();
                return self.update(Msg::Close);
            }
            Msg::Screenshot(event) => {
                use beaucold::screenshots::Event;
                if !self.c.monitoring || !self.c.screenshot_alerts {
                    return Task::none();
                }
                match event {
                    Event::Watching => self.screenshots_unavailable = false,
                    Event::Notice(note) => {
                        self.entry(note.clone());
                        self.log("monitor_status", &note);
                    }
                    Event::Saved(saved) => {
                        let detail = saved.detail();
                        self.alert(detail.clone(), Detector::Screenshots);
                        self.log(
                            if saved.recording {
                                "screen_recording"
                            } else {
                                "screenshot"
                            },
                            &detail,
                        );
                        if self.c.auto_alert_modal {
                            let note = if self.focused {
                                Task::none()
                            } else {
                                notify(vec![detail.clone()])
                            };
                            let alert = if saved.recording {
                                Modal::Recording(detail)
                            } else {
                                Modal::Screenshot(detail)
                            };
                            return Task::batch([note, self.raise(alert)]);
                        }
                    }
                    Event::RecordingAsked(shot) => {
                        let detail = shot.recording_detail();
                        self.alert(detail.clone(), Detector::Screenshots);
                        self.log("screen_recording", &detail);
                        if self.c.auto_alert_modal {
                            let note = if self.focused {
                                Task::none()
                            } else {
                                notify(vec![detail.clone()])
                            };
                            return Task::batch([note, self.raise(Modal::Recording(detail))]);
                        }
                    }
                    Event::Unavailable(why) => {
                        if !self.screenshots_unavailable {
                            self.screenshots_unavailable = true;
                            self.entry(why.clone());
                            self.log("monitor_status", &why);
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
                            .retain(|_, t| now.duration_since(*t) < Duration::from_secs(60));
                        if let Some(pid) = shot.pid {
                            self.recent_shots.insert(pid, now);
                        }
                        let detail = shot.detail();
                        self.alert(detail.clone(), Detector::Screenshots);
                        self.log("screenshot", &detail);
                        if self.c.auto_alert_modal {
                            let note = if self.focused {
                                Task::none()
                            } else {
                                notify(vec![detail.clone()])
                            };
                            return Task::batch([note, self.raise(Modal::Screenshot(detail))]);
                        }
                    }
                }
            }
            Msg::Devices(event) => {
                use beaucold::devices::{Device, Event, User};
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
                        // BeauCold's own face check is not news.
                        if device == Device::Camera && others.is_empty() && !users.is_empty() {
                            self.own_camera_use = true;
                            return Task::none();
                        }
                        let what = device.name();
                        let who = match (others.is_empty(), stopped) {
                            (true, true) => format!(
                                "A program used your {what} for a moment and stopped before BeauCold could name it."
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
                        self.alert(who.clone(), Detector::Devices);
                        self.log("device_on", &who);
                        if self.c.auto_alert_modal {
                            let note = if self.focused {
                                Task::none()
                            } else {
                                notify(vec![who.clone()])
                            };
                            return Task::batch([note, self.raise(Modal::Device(device, who))]);
                        }
                    }
                    Event::Off(device) => {
                        match device {
                            Device::Camera => self.camera_in_use = false,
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
                let shown = self.alert.take();
                let mut commands = Vec::new();
                match result {
                    Ok(show) => {
                        if self.pending.is_empty() {
                            self.unseen = 0;
                        }
                        if show {
                            self.tab = Tab::Monitor;
                            self.tab_changed = Instant::now();
                            self.focused = true;
                            commands.push(on_window(move |id| iced::window::minimize(id, false)));
                            commands.push(on_window(iced::window::gain_focus));
                        }
                    }
                    Err(error) => {
                        // No separate window here (for example no display
                        // access): show this and later alerts inside BeauCold.
                        self.alert_window_failed = true;
                        self.log("alert_window_failed", &error);
                        if let Some(m) = shown {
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
            Msg::QuickFace => {
                if !self.busy {
                    self.open(Modal::Pass(Mode::Decrypt));
                    // With the camera off, the sheet explains why instead.
                    if self.camera_on {
                        return self.update(Msg::FaceUnlock);
                    }
                }
            }
            Msg::TitlePress => {
                let double = self
                    .last_title_press
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                self.last_title_press = Some(Instant::now());
                return if double {
                    self.last_title_press = None;
                    on_window(iced::window::toggle_maximize)
                } else {
                    on_window(iced::window::drag)
                };
            }
            Msg::Minimize => {
                self.focused = false;
                return on_window(move |id| iced::window::minimize(id, true));
            }
            Msg::ToggleMaximize => return on_window(iced::window::toggle_maximize),
            Msg::TrafficHover(v) => self.traffic_hover = v,
            Msg::StartResize => self.resizing = true,
            Msg::EndResize => self.resizing = false,
            Msg::ResizeTo(point) => {
                if self.resizing {
                    // The grip sits in the bottom-right corner, so the cursor marks the new size.
                    let size = Size::new((point.x + 4.).max(780.), (point.y + 4.).max(520.));
                    return on_window(move |id| iced::window::resize(id, size));
                }
            }
            Msg::Resized(size) => self.window_size = size,
            Msg::Status(area) => self.open(Modal::Status(area)),
            Msg::StatusSettings => {
                self.modal = None;
                let task = self.update(Msg::Tab(Tab::Settings));
                // Every area's switches are in Protection.
                self.settings_section = 0;
                return task;
            }
            Msg::SetAccent(accent) => {
                self.c.accent = accent;
                crate::theme::set_accent(accent);
                self.save();
            }
            Msg::SetTheme(mode) => {
                let before = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
                    .iter()
                    .position(|x| *x == self.c.theme)
                    .unwrap_or(0);
                self.segment_moved = Some(("theme", before, Instant::now()));
                self.c.theme = mode;
                if mode == ThemeMode::System {
                    self.system_theme = system_theme();
                }
                self.save();
            }
            Msg::Open(m) => self.open(Modal::Pass(m)),
            // Wipe each previous value: assigning drops the old text unwiped.
            Msg::Pass(s) => {
                self.pass.zeroize();
                *self.pass = s;
            }
            Msg::Again(s) => {
                self.again.zeroize();
                *self.again = s;
            }
            Msg::FaceSettings => {
                if !self.busy {
                    self.open(Modal::FaceSettings);
                }
            }
            Msg::PhoneSetup => {
                if !self.busy {
                    self.open(Modal::PhoneSetup(PhoneStep::Security));
                }
            }
            Msg::PhoneStepNext => {
                if !self.busy {
                    if let Some(Modal::PhoneSetup(step)) = self.modal {
                        let next = match step {
                            PhoneStep::Security => PhoneStep::HowItWorks,
                            PhoneStep::HowItWorks => PhoneStep::Password,
                            PhoneStep::Password | PhoneStep::Done => step,
                        };
                        if next != step {
                            self.error.clear();
                            self.modal = Some(Modal::PhoneSetup(next));
                        }
                    }
                }
            }
            Msg::PhoneStepBack => {
                if !self.busy {
                    if let Some(Modal::PhoneSetup(step)) = self.modal {
                        let prev = match step {
                            PhoneStep::HowItWorks => PhoneStep::Security,
                            PhoneStep::Password => PhoneStep::HowItWorks,
                            PhoneStep::Security | PhoneStep::Done => step,
                        };
                        if prev != step {
                            self.error.clear();
                            self.modal = Some(Modal::PhoneSetup(prev));
                        }
                    }
                }
            }
            Msg::PhoneRemove => {
                if !self.busy {
                    self.open(Modal::PhoneForget);
                }
            }
            Msg::PhoneCancel => self.phone = None,
            Msg::PhoneUse(fill) => {
                if self.busy || self.phone.is_some() {
                    return Task::none();
                }
                match vault::phone::request(&self.p) {
                    Ok((credential, salt)) => {
                        self.error.clear();
                        self.start_phone(
                            beaucold::phone::Job::Secret { credential, salt },
                            Some(fill),
                            salt,
                        );
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::PhoneEvent(id, event) => {
                let Some(run) = self.phone.as_mut().filter(|r| r.id == id) else {
                    return Task::none();
                };
                use beaucold::phone::{Event, Stage};
                match event {
                    Event::Qr(text) => {
                        run.qr = beaucold::phone::qr_modules(&text);
                        if run.stage == Stage::Preparing {
                            run.stage = Stage::Qr;
                        }
                    }
                    Event::Stage(stage) => run.stage = stage,
                    Event::Status(words) => run.status = words,
                    Event::Paired(result) => {
                        let salt = run.salt;
                        self.phone = None;
                        let paired = match result {
                            Ok(paired) => paired,
                            Err(e) => {
                                self.error = e;
                                return Task::none();
                            }
                        };
                        // Saved with the password typed before pairing,
                        // checked against every folder.
                        self.busy = true;
                        let pass = std::mem::take(&mut self.pass);
                        let paths = self.p.clone();
                        return Task::perform(
                            off_runtime_result("phone setup", move || {
                                vault::phone::set_up(
                                    &paths,
                                    &pass,
                                    &paired.credential,
                                    salt,
                                    &paired.secret,
                                )
                            }),
                            Msg::PhoneSaved,
                        );
                    }
                    Event::Secret(result) => {
                        let fill = run.fill;
                        self.phone = None;
                        let password =
                            result.and_then(|secret| vault::phone::password(&self.p, &secret));
                        match (password, fill) {
                            (Ok(password), Some(PhoneFill::Current)) => {
                                self.current_password = password;
                                self.log("phone_used", "Your phone gave the folder password.");
                            }
                            (Ok(password), _) => {
                                if matches!(self.modal, Some(Modal::Pass(Mode::Encrypt))) {
                                    self.again.zeroize();
                                    *self.again = (*password).clone();
                                }
                                if matches!(self.modal, Some(Modal::Pass(m)) if m.decrypting()) {
                                    self.unlock_pending_how = Some(UnlockHow::Phone);
                                }
                                self.pass = password;
                                self.log("phone_used", "Your phone gave the folder password.");
                                // As if typed and submitted.
                                let submit = if matches!(
                                    self.modal,
                                    Some(Modal::BrowserSetup(Guide::Password))
                                ) {
                                    Msg::GuideNext
                                } else {
                                    Msg::Confirm
                                };
                                return self.update(submit);
                            }
                            (Err(e), _) => self.error = e,
                        }
                    }
                }
            }
            Msg::PhoneSaved(result) => {
                self.busy = false;
                self.phone_enrolled = vault::phone::enrolled(&self.p);
                match result {
                    Ok(()) => {
                        let note = "Phone unlock is on: approve on your phone instead of typing your folder password.".to_string();
                        self.log("phone_unlock", &note);
                        self.notice = note;
                        self.pass.zeroize();
                        self.error.clear();
                        self.opened = Instant::now();
                        self.modal = Some(Modal::PhoneSetup(PhoneStep::Done));
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::PhoneForgotten(result) => {
                self.busy = false;
                self.phone_enrolled = vault::phone::enrolled(&self.p);
                match result {
                    Ok(()) => {
                        let note = "Phone unlock is off. Also delete the BeauCold passkey from your phone's passwords.".to_string();
                        self.log("phone_unlock", &note);
                        self.notice = note;
                        self.next();
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::FaceSetup => {
                if !self.busy {
                    return self.setup_step(Setup::Intro);
                }
            }
            Msg::FinishFaceSetup => {
                if !self.busy {
                    self.halo = None;
                    return self.setup_step(self.setup_after(Setup::Intro));
                }
            }
            Msg::SetupNext => {
                if let (false, Some(Modal::FaceSetup(step))) = (self.busy, &self.modal) {
                    let step = *step;
                    // A failed download is retried by going through it again.
                    let next = if step == Setup::Download {
                        Setup::Download
                    } else {
                        self.setup_after(step)
                    };
                    return self.setup_step(next);
                }
            }
            Msg::ProfileSecured(result) => {
                match result {
                    Ok(false) => (),
                    Ok(true) => {
                        let note = "Your face profile was moved into the encrypted keyring and the old unencrypted file was wiped.";
                        self.entry(note.into());
                        self.log("face_profile_secured", note);
                    }
                    Err(e) => {
                        let note = format!("Your face profile is still in its old unencrypted file: {e} BeauCold tries again next time it starts.");
                        self.entry(note.clone());
                        self.log("face_profile_secured", &note);
                    }
                }
                // One keyring job at a time: the detailed log's key next.
                return self.open_log();
            }
            Msg::LogOpened(result) => {
                self.log_opening = false;
                match result {
                    Ok((writer, note)) => {
                        self.detailed_log = Some(writer);
                        self.log_status = "Recording.".into();
                        self.record(
                            "detailed_log",
                            "BeauCold started; this run's entries follow.",
                        );
                        for (kind, detail, when) in std::mem::take(&mut self.log_queue) {
                            self.record_at(&kind, &detail, when);
                        }
                        if let Some((count, first, last)) = self.log_dropped.take() {
                            let format = "%Y-%m-%d %H:%M:%S";
                            self.record(
                                "detailed_log",
                                &format!(
                                    "{count} entries were lost while the keyring was locked, between {} and {}.",
                                    first.format(format),
                                    last.format(format)
                                ),
                            );
                        }
                        if let Some(note) = note {
                            self.entry(note.clone());
                            self.log("detailed_log", &note);
                        }
                    }
                    Err(e) => {
                        self.log_status = format!(
                            "Waiting for the keyring ({e}). Up to 1,000 events are kept until it opens."
                        );
                    }
                }
            }
            Msg::LogRetry => return self.open_log(),
            Msg::ShowLog => {
                // Opened from Settings → General → Help, at any time.
                if self.busy {
                    return Task::none();
                }
                self.log_report = None;
                self.open(Modal::DetailedLog);
            }
            Msg::ClearLogAsk => {
                if self.log_report.is_some() && matches!(self.modal, Some(Modal::DetailedLog)) {
                    self.log_confirm_clear = true;
                }
            }
            Msg::ClearLogCancel => self.log_confirm_clear = false,
            Msg::ClearLog => {
                // Only from the open viewer, after the password or face check.
                if !self.log_confirm_clear || self.log_report.is_none() || self.busy {
                    return Task::none();
                }
                let Some(writer) = self.detailed_log.clone() else {
                    self.error = "The detailed log isn't open yet. Try again in a moment.".into();
                    return Task::none();
                };
                self.busy = true;
                return Task::perform(
                    off_runtime_result("detailed log", move || {
                        beaucold::vault::log::remove_exports();
                        writer
                            .lock()
                            .map_err(|_| "The detailed log is busy.".to_string())?
                            .clear()
                            .map_err(|e| format!("Couldn't clear the detailed log: {e}"))
                    }),
                    Msg::LogCleared,
                );
            }
            Msg::LogCleared(result) => {
                self.busy = false;
                self.log_confirm_clear = false;
                match result {
                    Ok(()) => {
                        // The fresh log starts by saying so; that note alone
                        // doesn't turn the dot red.
                        self.record("log_cleared", "You cleared the detailed log.");
                        self.log_unread = 0;
                        self.log_report = None;
                        self.next();
                        self.notice = "Detailed log cleared.".into();
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::OpenBrowser(id, args) => {
                let Some(browser) = beaucold::browsers::BROWSERS.iter().find(|b| b.id == id) else {
                    return Task::none();
                };
                self.refresh_vault();
                // Its data: the whole profile, or parts of it encrypted by hand.
                let folders = match vault::browser_folders(&self.p, browser) {
                    Ok(folders) => folders,
                    Err(e) => {
                        self.notice = format!(
                            "{} wasn't opened: your encrypted folders can't be read ({e}).",
                            browser.name
                        );
                        return Task::none();
                    }
                };
                if folders.iter().all(|f| self.open_dirs.contains(f)) {
                    if let Err(e) = browser.launch(&self.p.home_dir, &args) {
                        self.notice = e;
                    }
                    return Task::none();
                }
                // Locked: unlock first, then it opens by itself.
                self.pending_browser = Some((id, args));
                self.focused = true;
                if !self.busy {
                    self.open(Modal::Pass(Mode::Decrypt));
                    self.notice = format!("Unlock to open {}.", browser.name);
                }
                return Task::batch([
                    on_window(move |id| iced::window::minimize(id, false)),
                    on_window(iced::window::gain_focus),
                ]);
            }
            Msg::CloseUsers => {
                beaucold::browsers::close(&std::mem::take(&mut self.close_pids));
                self.error = "Closing them… Press Lock again in a moment.".into();
            }
            Msg::BrowserClosed(path) => {
                if !self.open_dirs.contains(&path) {
                    return Task::none();
                }
                // Busy with something else: try again shortly, never drop it.
                if self.busy {
                    return Task::perform(tokio::time::sleep(Duration::from_secs(2)), move |_| {
                        Msg::BrowserClosed(path.clone())
                    });
                }
                let paths = self.p.clone();
                let folder = path.clone();
                return Task::perform(
                    off_runtime_result("lock browser", move || vault::lock_folder(&paths, &folder)),
                    move |result| Msg::BrowserLocked(path.clone(), result),
                );
            }
            // Opened again before it was locked: it stays open, and is
            // locked when it closes next.
            Msg::BrowserLocked(_, Err(e)) if e == vault::STILL_OPEN => self.refresh_vault(),
            Msg::BrowserLocked(path, result) => {
                self.refresh_vault();
                let name = beaucold::browsers::for_profile(&self.p.home_dir, &path)
                    .map_or("The browser", |b| b.name);
                let note = match result {
                    Ok(()) => {
                        format!("{name} closed, so its data is locked again and its cache cleared.")
                    }
                    Err(e) => format!("{name} closed, but its data couldn't be locked: {e}"),
                };
                self.entry(note.clone());
                self.log("browser_locked", &note);
            }
            Msg::ProtectBrowser(id) => return self.update(Msg::BrowserGuide(Some(id))),
            Msg::BrowsersMeasured(found) => self.browsers = found,
            Msg::BrowserGuide(picked) => {
                let measure = self.refresh_browsers();
                self.refresh_vault();
                self.guide_picked = picked.into_iter().collect();
                self.guide_folders.clear();
                self.guide_plan = None;
                self.guide_notes.clear();
                // The explanation the first time; once the setup was finished,
                // straight to choosing.
                self.open(Modal::BrowserSetup(if self.c.browser_intro_seen {
                    Guide::Choose
                } else {
                    Guide::Vault
                }));
                return measure;
            }
            Msg::GuideChooseFolder => {
                if self.choosing_folder || self.busy {
                    return Task::none();
                }
                self.choosing_folder = true;
                self.error.clear();
                let home = self.p.home_dir.clone();
                return Task::perform(
                    off_runtime_result("folder picker", move || {
                        crate::picker::choose_folder(&home)
                    }),
                    Msg::GuideFolderChosen,
                );
            }
            Msg::GuideFolderChosen(result) => {
                self.choosing_folder = false;
                match result {
                    // Checked as any added folder is, against everything chosen so far.
                    Ok(Some(path)) => {
                        let mut taken = self.c.encrypt_dirs.clone();
                        taken.extend(self.guide_profiles());
                        taken.extend(self.guide_folders.iter().cloned());
                        match vault::add_path(&self.p, &path, &taken) {
                            Ok(folder) => self.guide_folders.push(folder),
                            Err(e) => self.error = e,
                        }
                    }
                    Ok(None) => (),
                    Err(e) => self.error = e,
                }
            }
            Msg::GuideDropFolder(i) => {
                if i < self.guide_folders.len() {
                    self.guide_folders.remove(i);
                }
            }
            Msg::GuidePick(id, on) => {
                self.flipped = Some((id.to_string(), Instant::now()));
                if on {
                    self.guide_picked.insert(id);
                } else {
                    self.guide_picked.remove(id);
                }
            }
            Msg::GuideChecked(plan, open) => {
                if matches!(self.modal, Some(Modal::BrowserSetup(Guide::Check))) {
                    self.guide_plan = Some(plan);
                    self.guide_open = open;
                }
            }
            Msg::GuideRecheck => return self.guide_recheck(),
            Msg::GuideRunning(open) => {
                self.guide_open = open;
                if self.guide_open.is_empty() && self.error.starts_with("Clos") {
                    self.error.clear();
                }
            }
            Msg::GuideCloseBrowsers => {
                // Looked up again now, so only the browsers running at this
                // moment are asked to close.
                let picked: Vec<_> = self.guide_browsers().collect();
                for (_, pids) in running_browsers(&self.p.home_dir, &picked) {
                    beaucold::browsers::close(&pids);
                }
                self.error = "Closing them…".into();
                return self.guide_recheck();
            }
            Msg::GuideBack => {
                if let Some(Modal::BrowserSetup(step)) = self.modal {
                    let back = match step {
                        Guide::Browsers => Guide::Vault,
                        Guide::Choose => Guide::Browsers,
                        Guide::Check => Guide::Choose,
                        Guide::Password => Guide::Check,
                        other => other,
                    };
                    self.error.clear();
                    self.modal = Some(Modal::BrowserSetup(back));
                }
            }
            Msg::GuideNext => {
                let Some(Modal::BrowserSetup(step)) = self.modal else {
                    return Task::none();
                };
                if self.busy {
                    return Task::none();
                }
                self.error.clear();
                let next = match step {
                    Guide::Vault => Guide::Browsers,
                    Guide::Browsers => Guide::Choose,
                    Guide::Choose => {
                        if self.guide_picked.is_empty() && self.guide_folders.is_empty() {
                            return Task::none();
                        }
                        // Sizing folders and looking through running
                        // programs takes a while: in the background.
                        self.guide_plan = None;
                        self.guide_open.clear();
                        self.modal = Some(Modal::BrowserSetup(Guide::Check));
                        let (p, targets) = (self.p.clone(), self.guide_targets());
                        let picked: Vec<_> = self.guide_browsers().collect();
                        return Task::perform(
                            off_runtime("setup check", move || {
                                let open = running_browsers(&p.home_dir, &picked);
                                (vault::space_plan(&p, &targets, false), open)
                            }),
                            |checked| match checked {
                                Ok((plan, open)) => Msg::GuideChecked(plan, open),
                                Err(e) => Msg::GuideChecked(Err(e), Vec::new()),
                            },
                        );
                    }
                    Guide::Check => {
                        // No backup possible: only a typed DELETE goes on.
                        let no_backup =
                            matches!(&self.guide_plan, Some(Err(e)) if e == vault::NO_BACKUP);
                        if no_backup && self.erase_confirm.trim() != "DELETE" {
                            self.error = "Type DELETE to go on without a backup.".into();
                            return Task::none();
                        }
                        if self.guide_plan.is_none()
                            || matches!(&self.guide_plan, Some(Err(e)) if !no_backup || e.is_empty())
                        {
                            return Task::none();
                        }
                        if !self.guide_open.is_empty() {
                            self.error = "Close the browsers listed above first.".into();
                            return Task::none();
                        }
                        Guide::Password
                    }
                    Guide::Password => return self.guide_run(),
                    Guide::Working | Guide::Done => return Task::none(),
                };
                self.modal = Some(Modal::BrowserSetup(next));
            }
            Msg::GuideDone(result) => {
                self.busy = false;
                // Whatever got encrypted, even part way, is in the list now.
                let mut added = false;
                for folder in vault::registered_folders(&self.p).unwrap_or_default() {
                    if !self.c.encrypt_dirs.contains(&folder) {
                        self.c.encrypt_dirs.push(folder);
                        added = true;
                    }
                }
                if added {
                    self.save();
                }
                self.refresh_vault();
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(outcome) => {
                        self.guide_notes = outcome.warnings;
                        let names = self.guide_names().join(" and ");
                        self.log("browsers_protected", &format!("Protected {names}."));
                        if !self.c.browser_intro_seen {
                            self.c.browser_intro_seen = true;
                            self.save();
                        }
                        self.modal = Some(Modal::BrowserSetup(Guide::Done));
                    }
                    Err(e) => {
                        self.log("vault_error", &e);
                        self.error = e;
                        self.modal = Some(Modal::BrowserSetup(Guide::Password));
                    }
                }
                return measure;
            }
            Msg::BackupReminder => {
                let due = self
                    .backup_reminded
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(24 * 3600));
                let notes: Vec<String> = self
                    .c
                    .encrypt_dirs
                    .iter()
                    .filter_map(|dir| {
                        vault::retained_backup(&self.p, dir)
                            .map(|b| vault::backup_reminder(dir, &b))
                    })
                    .collect();
                if due && !notes.is_empty() {
                    self.backup_reminded = Some(Instant::now());
                    for note in &notes {
                        self.entry(note.clone());
                    }
                    return notify(notes);
                }
            }
            Msg::LogSetUpVault => {
                self.next();
                self.tab = Tab::Vault;
                self.tab_changed = Instant::now();
            }
            Msg::BugReport => {
                let on = |ok: bool| if ok { "working" } else { "unavailable" };
                let status = vec![
                    format!(
                        "Monitoring: {}",
                        if self.c.monitoring { "on" } else { "off" }
                    ),
                    format!("Remote logins: {}", on(!self.sessions_unavailable)),
                    format!("Programs: {}", on(!self.processes_unavailable)),
                    format!("Connections: {}", on(!self.tcp_unavailable())),
                    format!("Screenshots: {}", on(!self.screenshots_unavailable)),
                    format!("gocryptfs: {}", self.helper_status),
                    format!(
                        "Face unlock: {}",
                        if self.face_enrolled {
                            "set up"
                        } else {
                            "not set up"
                        }
                    ),
                    format!("Detailed log: {}", self.log_status),
                    format!("Encrypted folders: {}", self.c.encrypt_dirs.len()),
                ];
                let paths = self.p.clone();
                return Task::perform(
                    off_runtime_result("bug report", move || {
                        beaucold::report::save(&paths, &status)
                    }),
                    Msg::BugReportSaved,
                );
            }
            Msg::BugReportSaved(result) => match result {
                Ok(path) => {
                    self.notice = format!(
                        "Bug report saved to {} and opened in your text editor. Check it before sharing: it lists events from your post.",
                        path.display()
                    );
                    // Open it in the text editor, to read and check it.
                    return Task::perform(
                        off_runtime("show bug report", move || {
                            let _ = beaucold::tools::command("xdg-open").arg(path).status();
                        }),
                        |_| Msg::Frame,
                    );
                }
                Err(e) => self.notice = e,
            },
            Msg::LogInEditor => {
                let Some(report) = self.log_report.clone() else {
                    return Task::none();
                };
                return Task::perform(
                    off_runtime_result("detailed log", move || {
                        let path = beaucold::vault::log::export_for_reading(&report)?;
                        let status = beaucold::tools::command("xdg-open")
                            .arg(&path)
                            .status()
                            .map_err(|e| format!("Couldn't open a text editor: {e}"))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!(
                                "Couldn't open a text editor. The log is at {}.",
                                path.display()
                            ))
                        }
                    }),
                    Msg::LogOpenedInEditor,
                );
            }
            Msg::LogOpenedInEditor(result) => {
                if let Err(e) = result {
                    self.error = e;
                }
            }
            Msg::LogFace => {
                if self.busy || !matches!(self.modal, Some(Modal::DetailedLog)) {
                    return Task::none();
                }
                self.camera_on = vault::face::camera_on();
                if !self.camera_on {
                    self.error = vault::face::CAMERA_OFF.into();
                    return Task::none();
                }
                self.busy = true;
                self.pass.zeroize();
                self.error = self.camera_prompt("Look at your infrared camera.");
                self.set_halo(halo::Kind::Looking, FaceCheck::Confirm);
                let paths = self.p.clone();
                let audit = self.audit.clone();
                return Task::perform(
                    off_runtime_result("detailed log", move || {
                        beaucold::vault::log::show_with_face(&paths, Some(&audit))
                    }),
                    Msg::LogShown,
                );
            }
            Msg::LogShown(result) => {
                self.busy = false;
                match result {
                    Ok(report) => {
                        self.pass.zeroize();
                        self.halo = None;
                        self.error.clear();
                        self.log_report = Some(report);
                        // Seen: the status dot goes back to green.
                        self.log_unread = 0;
                    }
                    Err(e) => {
                        self.error = e;
                        self.halo_failed();
                    }
                }
            }
            Msg::ModelsReady(result) => {
                self.busy = false;
                if !matches!(self.modal, Some(Modal::FaceSetup(Setup::Download))) {
                    return Task::none();
                }
                match result {
                    Ok(()) => return self.setup_step(self.setup_after(Setup::Download)),
                    Err(e) => self.error = e,
                }
            }
            Msg::FaceUnlock => {
                if self.busy
                    || self.update_busy
                    || !matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting())
                {
                    return Task::none();
                }
                self.camera_on = vault::face::camera_on();
                if !self.camera_on {
                    self.error = vault::face::CAMERA_OFF.into();
                    return Task::none();
                }
                self.busy = true;
                self.unlock_pending_how = Some(UnlockHow::Face);
                self.pass.zeroize();
                self.error = self.camera_prompt("Look at your infrared camera.");
                self.set_halo(halo::Kind::Looking, FaceCheck::Unlock);
                let paths = self.p.clone();
                let audit = self.audit.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            vault::face::unlock(&paths, Some(&audit))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    Msg::Done,
                );
            }
            Msg::FaceEnroll => {
                if self.busy
                    || !matches!(
                        self.modal,
                        Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Enroll))
                    )
                {
                    return Task::none();
                }
                self.camera_on = vault::face::camera_on();
                if !self.camera_on {
                    self.error = vault::face::CAMERA_OFF.into();
                    return Task::none();
                }
                self.busy = true;
                self.pass.zeroize();
                self.error = self.camera_prompt("Look straight at your infrared camera.");
                self.set_halo(halo::Kind::Looking, FaceCheck::Enroll);
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::face::enroll(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::FaceProfileChanged,
                );
            }
            Msg::ForgetFacePrompt => {
                if !self.busy && matches!(self.modal, Some(Modal::FaceSettings)) {
                    self.refresh_vault();
                    self.open(Modal::ForgetFace);
                }
            }
            Msg::FaceProfileChanged(result) => {
                self.busy = false;
                let enrolling = matches!(self.halo, Some((_, _, FaceCheck::Enroll)));
                if matches!(self.modal, Some(Modal::FaceSetup(_))) {
                    // Stay in the setup; the Halo ring shows how it went.
                    self.face_enrolled = vault::face::enrolled(&self.p);
                    match result {
                        Ok(()) => self.set_halo(halo::Kind::Matched, FaceCheck::Enroll),
                        Err(error) => {
                            self.error = error;
                            self.set_halo(halo::Kind::Failed, FaceCheck::Enroll);
                        }
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::ForgetFace)) {
                    if let Err(error) = result {
                        self.error = error;
                        return Task::none();
                    }
                }
                self.open(Modal::FaceSettings);
                match result {
                    Ok(()) if enrolling => self.set_halo(halo::Kind::Matched, FaceCheck::Enroll),
                    Ok(()) => (),
                    Err(error) => {
                        self.error = error;
                        if enrolling {
                            self.set_halo(halo::Kind::Failed, FaceCheck::Enroll);
                        }
                    }
                }
            }
            Msg::FaceForget => {
                if self.busy || !matches!(self.modal, Some(Modal::FaceSettings)) {
                    return Task::none();
                }
                // Only you may turn face unlock off: the folder password, from
                // the field on this sheet.
                if self.has_encrypted_folders() && self.pass.is_empty() {
                    self.error =
                        "Enter your folder password below to forget the saved password.".into();
                    return Task::none();
                }
                self.busy = true;
                let pass = std::mem::take(&mut self.pass);
                self.error.clear();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::face::forget(&paths, &pass))
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|_| "Saved face-unlock password cleared.".into())
                    },
                    Msg::FaceConfigured,
                );
            }
            Msg::FaceConfigured(result) => {
                self.busy = false;
                match result {
                    Ok(message) if matches!(self.modal, Some(Modal::FaceSetup(_))) => {
                        self.notice = message;
                        return self.setup_step(Setup::Done);
                    }
                    Ok(message) => {
                        self.notice = message;
                        self.next();
                    }
                    Err(error) => {
                        self.error = error;
                        self.halo_failed();
                    }
                }
            }
            Msg::ChangePassword => self.open(Modal::ChangePassword),
            Msg::CurrentPassword(value) => {
                self.current_password.zeroize();
                *self.current_password = value;
            }
            Msg::PasswordChanged(result) => {
                self.busy = false;
                match result {
                    Ok(()) => {
                        self.notice = "Directory password changed.".into();
                        // The phone's record holds the old password: it
                        // can't be updated without the phone, so it goes.
                        if self.phone_enrolled
                            && vault::phone::forget_after_password_change(&self.p).is_ok()
                        {
                            self.phone_enrolled = false;
                            self.notice.push_str(
                                " Phone unlock was turned off: set it up again in Settings.",
                            );
                        }
                        self.next();
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::RemoveAllPrompt => {
                if !self.busy {
                    self.open(Modal::RemoveAll);
                }
            }
            Msg::ErasePrompt => {
                if !self.busy {
                    self.erase_confirm.clear();
                    self.open(Modal::EraseVault);
                }
            }
            Msg::EraseText(v) => self.erase_confirm = v,
            Msg::Reset(result) => {
                self.busy = false;
                self.refresh_vault();
                // Both operations rewrite the folder list on disk, even when they stop part-way.
                if let Ok(saved) = Config::load(&self.p) {
                    self.c.encrypt_dirs = saved.encrypt_dirs;
                }
                // Browsers that were protected open as installed again.
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(message) => {
                        self.log("vault_reset", &message);
                        self.notice = message;
                        self.erase_confirm.clear();
                        self.next();
                    }
                    Err(error) => {
                        self.log("vault_error", &error);
                        self.error = error;
                    }
                }
                return measure;
            }
            Msg::Confirm => {
                if self.update_busy {
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::RemoveAll)) && !self.busy {
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || vault::remove_all(&paths, &pass))
                                .await
                                .map_err(|e| e.to_string())?
                        },
                        Msg::Reset,
                    );
                }
                if matches!(self.modal, Some(Modal::EraseVault)) && !self.busy {
                    if self.erase_confirm.trim() != "ERASE" {
                        self.error = "Type ERASE in capitals to confirm.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let paths = self.p.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || vault::erase(&paths))
                                .await
                                .map_err(|e| e.to_string())?
                        },
                        Msg::Reset,
                    );
                }
                if matches!(self.modal, Some(Modal::PhoneSetup(PhoneStep::Password))) && !self.busy
                {
                    if !self.has_encrypted_folders() {
                        self.error =
                            "Set up encrypted folders first: phone unlock opens them.".into();
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    match vault::phone::new_salt() {
                        Ok(salt) => {
                            self.error.clear();
                            let user = self.user_name.clone();
                            self.start_phone(beaucold::phone::Job::Pair { salt, user }, None, salt);
                        }
                        Err(e) => self.error = e,
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::PhoneForget)) && !self.busy {
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = "Enter your folder password to turn phone unlock off.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let pass = std::mem::take(&mut self.pass);
                    let paths = self.p.clone();
                    return Task::perform(
                        off_runtime_result("phone forget", move || {
                            vault::phone::forget(&paths, &pass)
                        }),
                        Msg::PhoneForgotten,
                    );
                }
                if matches!(self.modal, Some(Modal::ForgetFace)) && !self.busy {
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = "Enter your folder password to forget your face.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let pass = std::mem::take(&mut self.pass);
                    let paths = self.p.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                vault::face::forget_face(&paths, &pass)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::FaceProfileChanged,
                    );
                }
                if matches!(
                    self.modal,
                    Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Password))
                ) {
                    if !self.face_enrolled {
                        self.error = "Choose Enroll face first.".into();
                        return Task::none();
                    }
                    if self.busy {
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your current directory password.".into();
                        return Task::none();
                    }
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.busy = true;
                    self.error = self.camera_prompt("Look at your infrared camera.");
                    self.set_halo(halo::Kind::Looking, FaceCheck::Enable);
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || vault::face::enable(&paths, &pass))
                                .await
                                .map_err(|e| e.to_string())?
                                .map(|_| "Face unlock enabled.".into())
                        },
                        Msg::FaceConfigured,
                    );
                }
                if matches!(self.modal, Some(Modal::DetailedLog)) {
                    if self.busy || self.log_report.is_some() {
                        return Task::none();
                    }
                    if !self.has_encrypted_folders() {
                        return self.update(Msg::LogSetUpVault);
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.busy = true;
                    self.error.clear();
                    return Task::perform(
                        off_runtime_result("detailed log", move || {
                            beaucold::vault::log::show(&paths, &pass)
                        }),
                        Msg::LogShown,
                    );
                }
                if let Some(Modal::DeleteBackup(path)) = &self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your current folder password.".into();
                        return Task::none();
                    }
                    let path = path.clone();
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.busy = true;
                    self.error.clear();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                vault::delete_backup(&paths, &path, &pass)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::BackupDeleted,
                    );
                }
                if let Some(Modal::RemoveEncryption(path)) = &self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your current directory password.".into();
                        return Task::none();
                    }
                    let path = path.clone();
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.busy = true;
                    self.error.clear();
                    return Task::perform(
                        async move {
                            let selected = path.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                vault::remove_encryption(&paths, &selected, &pass)
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            (path, result)
                        },
                        |(path, result)| Msg::EncryptionRemoved(path, result),
                    );
                }
                if matches!(self.modal, Some(Modal::ChangePassword)) && !self.busy {
                    if self.current_password.is_empty()
                        || self.pass.is_empty()
                        || self.pass != self.again
                    {
                        self.error =
                            "Enter the current password and confirm the new password.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    let paths = self.p.clone();
                    let old = std::mem::take(&mut self.current_password);
                    let new = std::mem::take(&mut self.pass);
                    self.again.zeroize();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                vault::change_password(&paths, &old, &new)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::PasswordChanged,
                    );
                }
                if let Some(Modal::Pass(mode)) = self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    // Programs with files open in a folder keep it from locking:
                    // say which, and offer to close them.
                    if mode == Mode::Encrypt && !self.open_dirs.is_empty() {
                        let busy = vault::in_use(&self.p).unwrap_or_default();
                        if !busy.is_empty() {
                            let names: Vec<String> = busy
                                .iter()
                                .map(|(folder, users)| {
                                    match beaucold::browsers::for_profile(&self.p.home_dir, folder)
                                    {
                                        Some(b) => b.name.to_string(),
                                        None => {
                                            let mut programs: Vec<&str> =
                                                users.iter().map(|(_, n)| n.as_str()).collect();
                                            programs.dedup();
                                            format!(
                                                "{} (in {})",
                                                programs.join(", "),
                                                folder.display()
                                            )
                                        }
                                    }
                                })
                                .collect();
                            self.close_pids = busy
                                .iter()
                                .flat_map(|(_, users)| users.iter().map(|(pid, _)| *pid))
                                .collect();
                            self.error = format!(
                                "Close {} first: it still has files open.",
                                names.join(" and ")
                            );
                            return Task::none();
                        }
                    }
                    if mode == Mode::Encrypt && self.c.encrypt_dirs.is_empty() {
                        self.error = "Add a directory before confirming.".into();
                        return Task::none();
                    }
                    let needs_pass = self.needs_passphrase(mode);
                    let allow_no_backup = self.no_backup_asked && mode == Mode::Encrypt;
                    if needs_pass && self.pass.is_empty() {
                        self.error = "Enter a passphrase.".into()
                    } else if needs_pass && !mode.decrypting() && self.pass != self.again {
                        self.error = "The passphrases do not match.".into()
                    } else if allow_no_backup && self.erase_confirm.trim() != "DELETE" {
                        self.error = "Type DELETE to encrypt without a backup.".into()
                    } else {
                        self.erase_confirm.clear();
                        self.busy = true;
                        if mode.decrypting() && self.unlock_pending_how.is_none() {
                            self.unlock_pending_how = Some(UnlockHow::Password);
                        }
                        self.error.clear();
                        let p = self.p.clone();
                        let dirs = self.c.encrypt_dirs.clone();
                        let pass = std::mem::take(&mut self.pass);
                        let audit = self.audit.clone();
                        self.again.zeroize();
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    vault::execute_with(
                                        &p,
                                        mode,
                                        &dirs,
                                        pass,
                                        Some(&audit),
                                        allow_no_backup,
                                    )
                                })
                                .await
                                .map_err(|e| e.to_string())?
                            },
                            Msg::Done,
                        );
                    }
                }
            }
            Msg::Done(result) => {
                self.busy = false;
                let attempted_how = self.unlock_pending_how.take();
                self.refresh_vault();
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(outcome) => {
                        let mut launch_error = None;
                        if outcome.decrypted {
                            self.last_opened_how = attempted_how.or(Some(UnlockHow::Password));
                            if let Some((id, args)) = self.pending_browser.take() {
                                if let Some(b) =
                                    beaucold::browsers::BROWSERS.iter().find(|b| b.id == id)
                                {
                                    launch_error = b.launch(&self.p.home_dir, &args).err();
                                }
                            }
                        }
                        if outcome.encrypted && !outcome.warnings.is_empty() {
                            self.tab = Tab::Vault;
                        }
                        self.notice = if outcome.warnings.is_empty() {
                            "Directory operation completed.".into()
                        } else {
                            outcome.warnings.join(" | ")
                        };
                        // Shown rather than covered by the line above.
                        if let Some(e) = launch_error {
                            self.notice = e;
                        }
                        self.next();
                        // A browser asked for while something else was
                        // running: ask for the password for it now.
                        if !outcome.decrypted && self.modal.is_none() {
                            if let Some((id, _)) = &self.pending_browser {
                                let name = beaucold::browsers::BROWSERS
                                    .iter()
                                    .find(|b| b.id == *id)
                                    .map_or("the browser", |b| b.name);
                                self.notice = format!("Unlock to open {name}.");
                                self.open(Modal::Pass(Mode::Decrypt));
                            }
                        }
                    }
                    Err(e) => {
                        self.log("vault_error", &e);
                        // Ask for a typed DELETE before going on without a backup.
                        self.no_backup_asked = e == vault::NO_BACKUP;
                        self.error = e;
                        self.halo_failed();
                    }
                }
                return measure;
            }
        }
        Task::none()
    }
    pub fn view(&self) -> El<'_> {
        self.render()
    }
}

/// Run blocking work on its own thread instead of Tokio's blocking pool, so
/// dropping the Tokio runtime on quit never waits for it.
async fn off_runtime<T: Send + 'static>(
    _purpose: &'static str,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name(beaucold::THREAD_NAME.into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())
}

async fn off_runtime_result<T: Send + 'static>(
    name: &'static str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    off_runtime(name, f).await?
}
