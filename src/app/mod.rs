//! The iced application: App state, construction and the off-runtime
//! helpers. Behaviour lives in update/, drawing in view/.

mod alerts;
mod appicon;
mod attendo;
mod banner;
mod browser_guide;
mod credits;
mod desktop_clock;
mod face_changed;
mod face_phone;
mod focus;
mod focus_graph;
mod glass;
mod glow;
pub(crate) mod halo;
mod helpers;
mod home;
mod motion;
mod pass_grace;
mod qr;
mod said;
mod settle;
pub(crate) mod signs;
mod story;
mod subscriptions;
mod system;
#[cfg(test)]
mod tests;
mod told;
mod types;
mod update;
mod vault_state;
mod view;
mod welcome;

/// Controls whether the redesigned sidebar (search, pins, collapsible sections)
/// is active. On by default (Cargo feature `new-sidebar`); build with
/// `--no-default-features` for the classic sidebar.
pub(crate) const NEW_SIDEBAR: bool = cfg!(feature = "new-sidebar");

use system::{
    hide_window, notify, notify_told, notify_urgent, on_window, show_window, system_calm,
    system_theme,
};

use crate::theme::Colors;
use banner::check_updates;
pub(crate) use banner::{fit_banner, round_top_corners};
pub(crate) use desktop_clock::{ease, lay_part, reach, spring, Behind, Wallpaper};
use iced::{theme, Size, Task, Theme};
use sauron::{
    audit::AuditLogger,
    cli::Tab,
    config::{AppPaths, Config, ThemeMode},
    net_watch::Watch,
    procs::Sharer,
    vault::{self, Mode},
};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::PathBuf,
    time::Instant,
};
use subscriptions::running_browsers;
pub(crate) use types::{AreaStats, FeedItem};
use types::{
    Backdrop, Banner, El, FaceCheck, FramesDue, Guide, LogTimeStep, Modal, PhoneRun, PhoneStep,
    Setup, VaultState,
};
pub use types::{BrowserInfo, Msg, PhoneFill, Switch, TimelineView, UnlockHow, VaultPick};
pub(crate) use view::Detector;
use zeroize::Zeroizing;

/// Community invite link for contributing, feature requests, and bug reports.
pub(super) const DISCORD_INVITE: &str = "https://discord.gg/jwWfYKFNkX";
/// Duration after a successful password entry during which everyday Vault
/// unlocks do not re-prompt (sensitive security actions still require it).
pub(super) const PASS_GRACE: std::time::Duration = std::time::Duration::from_secs(180);
/// The running program file, even after an update or reinstall replaced it
/// on disk (its path then no longer leads to it).
const SELF_EXE: &str = "/proc/self/exe";

/// What Sauron changed outside itself, undone however it stops: quitting,
/// an update's restart, the session ending, `pkill`, the display going
/// away, a panic in the window's loop. GNOME's banners, which the island
/// hides, come back; after `kill -9` or a hard crash they come back at the
/// next start instead (`App::new`). Focus edits still waiting are saved when
/// it's stopped from outside, before Log time's slower flush.
fn register_shutdown_hooks() {
    sauron::shutdown::on_exit(
        GNOME_BANNERS_HOOK,
        desktop_clock::restore_gnome_banners_before_exit,
    );
    update::focus::save_on_stop();
}
const GNOME_BANNERS_HOOK: &str = "gnome-banners";

/// Arm all of that, once per process and only in the copy of Sauron that
/// runs, after any `fork` (it starts the thread that waits for the stop
/// signals). Keep what it returns alive across the window's loop: leaving
/// it, by a return or a panic (Quit, an update's restart, a crash), runs
/// the undoing for any exit.
pub fn arm_shutdown() -> sauron::shutdown::RunOnDrop {
    register_shutdown_hooks();
    sauron::shutdown::watch_signals();
    sauron::shutdown::RunOnDrop
}

pub struct App {
    p: AppPaths,
    c: Config,
    tab: Tab,
    /// The connection watcher's state, shared with its background task.
    watch: std::sync::Arc<std::sync::Mutex<Watch>>,
    /// Whether its last look found someone connected to this post.
    someone_connected: bool,
    sessions: BTreeSet<String>,
    session_generation: u64,
    sessions_unavailable: bool,
    /// Remote logins just alerted, by where they came from, so the session
    /// list and the login record don't both alert for one login.
    recent_logins: Vec<(String, Instant)>,
    /// This account's user name, as login records show it.
    user_name: String,
    /// The old face profile waits for the login keyring to open: tried
    /// again every minute.
    profile_deferred: bool,
    /// Readings of the vault's state made so far, and whether one is under
    /// way in the background.
    vault_reads: u64,
    vault_reading: bool,
    sharers: BTreeSet<Sharer>,
    process_generation: u64,
    processes_unavailable: bool,
    processes_hidden: bool,
    system_theme: ThemeMode,
    /// GNOME's animations are off; followed in the background (see
    /// `Msg::DesktopLook`).
    system_calm: bool,
    focused: bool,
    /// The window is hidden (in the background): nothing is drawn, and the
    /// vault is read less often. Set only once the window is really gone
    /// (see `Msg::WindowHidden`), so it closes on its page, not a blank one.
    hidden: bool,
    /// The last ask was to hide the window, and how many hides have not
    /// come back as `Msg::WindowHidden` yet.
    hiding: bool,
    hides_pending: u32,
    rule_port: String,
    rule_label: String,
    ignore_host: String,
    ignore_label: String,
    feed: VecDeque<FeedItem>,
    /// Alerts waiting for the alert window (or the in-app sheet).
    pending: VecDeque<Modal>,
    /// The alert shown in its own window right now.
    alert: Option<Modal>,
    /// The alert window can't open here, so alerts use the in-app sheet.
    alert_window_failed: bool,
    /// When to try the alert window again.
    alert_window_retry: Option<Instant>,
    /// Writes later alerts to the open alert window.
    alert_feed: crate::popup::Feed,
    /// Alerts sent to the open window, waiting behind `alert`.
    alert_sent: VecDeque<Modal>,
    modal: Option<Modal>,
    opened: Instant,
    backdrop: Backdrop,
    /// The window was just shown again: pictures of the page (behind a
    /// popup or the palette) wait for frames of it.
    page_due: Option<FramesDue>,
    /// How many `update` calls are under way: above one, a handler sent a
    /// message of its own.
    update_depth: u8,
    /// Sections whose "New" marks were saved as seen during this visit to
    /// Settings (a bit each): they stay on screen until Settings is left
    /// or its window hidden.
    marks_seen_now: u32,
    /// Settings › Island's preview: the row it shows and since when, and
    /// the wallpaper under its island.
    island_preview: (types::IslandRow, Instant),
    island_desk: types::IslandDesk,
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
    /// gocryptfs was already brought up to date on its own this run (once,
    /// so an offline machine isn't retried over and over).
    helper_auto_tried: bool,
    update_status: String,
    /// Installing an update: everything else waits, unless it started by
    /// itself (see `App::update_blocks`).
    update_busy: bool,
    /// Checking for an update: only further checks and installs wait, so a
    /// slow network never holds up locking, unlocking or quitting.
    update_checking: bool,
    /// When the last update check finished, for "checked 4 min ago".
    update_checked_at: Option<Instant>,
    /// When the Updates row's status last changed, so the new line rises in.
    update_anim_at: Instant,
    /// Why the last manual check or install failed, shown in the Updates row.
    update_failed: Option<String>,
    update_release: Option<sauron::updates::Release>,
    /// Offer the update as soon as nothing more urgent is on screen.
    update_prompt: bool,
    /// The update card: a window of its own that offers `update_release`.
    update_card: types::UpdateCard,
    update_link: crate::update_card::link::Link,
    /// Whether an update may restart Sauron now, for the thread that
    /// installs it.
    update_door: update::updates::Door,
    /// The install under way wasn't asked for (a Dev build).
    update_on_its_own: bool,
    /// When one that failed is tried again by itself.
    update_retry_at: Option<Instant>,
    /// The build whose failure to install by itself was told.
    update_told: Option<u64>,
    /// Until when an update that installs by itself waits for things merely
    /// left open or half done.
    update_by: Option<Instant>,
    /// Until when an alert nobody answered holds that restart.
    update_alert_until: Option<Instant>,
    /// How many there were when that was noted.
    update_alerts: usize,
    /// The install was asked for, so a failure is always told.
    update_asked: bool,
    /// Since when nothing is in the way of an update that waits.
    update_free_since: Option<Instant>,
    /// Build the person chose "Later" for; background checks don't ask again.
    update_skipped: Option<u64>,
    helper_ready: bool,
    setup_pending: bool,
    face_enrolled: bool,
    /// That face was enrolled with older models than new ones use.
    face_old: bool,
    /// The saved face was changed by something other than Sauron: face
    /// unlock is off until it's enrolled again (see `face_changed`).
    face_changed: Option<vault::face::Change>,
    /// That was said in the unlock popup, or in a notification.
    face_told: bool,
    face_notified: bool,
    /// The folder password was changed since.
    face_pass_changed: bool,
    /// The saved face is being checked, and when to do it next.
    face_checking: bool,
    face_check_due: Option<Instant>,
    /// Stands in for `vault::face::trusted`.
    #[cfg(test)]
    face_unsure_override: bool,
    /// Enrolling again, from the Vault page's card.
    face_again: bool,
    #[cfg(test)]
    face_forget_override: Option<Result<(), String>>,
    /// Phone unlock is set up.
    phone_enrolled: bool,
    /// Talking to the phone right now.
    phone: Option<PhoneRun>,
    phone_runs: u64,
    /// Which part of Settings is shown.
    settings_section: usize,
    /// The infrared camera is connected and switched on. Checked while a
    /// face sheet is open.
    camera_on: bool,
    /// A running face check is waiting for the camera to be shown.
    camera_hidden: bool,
    /// The screenshot watcher can't run here (no X11 or no RECORD).
    screenshots_unavailable: bool,
    /// The camera or microphone is in use right now (by anyone).
    camera_in_use: bool,
    microphone_in_use: bool,
    /// The camera turned on only for Sauron's own face check: no alert,
    /// and no "turned off" either.
    own_camera_use: bool,
    /// Programs that just set off a screenshot alert, so the running-program
    /// scan doesn't alert about the same capture again.
    recent_shots: HashMap<u32, Instant>,
    /// The face check shown in a face sheet: what it shows, since when, and
    /// what the face check is for.
    halo: Option<(halo::Kind, Instant, FaceCheck)>,
    /// The guided enrollment's round mirror of the camera and the band of
    /// light around it, while it runs.
    scan: Option<halo::Scan>,
    /// What the face check showed before its state now, and for how many
    /// seconds: the one melts into the other.
    halo_from: Option<(halo::Kind, f32)>,
    /// A face unlock that worked: its sheet, on its way out.
    face_done: Option<halo::Leaving>,
    /// The question the open popup asks, and what belongs to it.
    ask: view::ask::Ask,
    /// A camera job was told to end and hasn't yet: nobody waits for what
    /// it finds.
    face_stopping: bool,
    /// The password was sent while that job was ending.
    confirm_waiting: bool,
    /// The rest of what the face setup says first is shown.
    face_facts: bool,
    /// The camera's picture "Was this you?" asks about, while it is open.
    /// Only ever in memory.
    look_picture: Option<iced::widget::image::Handle>,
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
    /// Lines one message leaves to be logged together at its end.
    log_waiting: Option<Vec<(String, String)>>,
    /// Connections of ignored hosts, counted for the audit log's hourly line.
    ignored: update::IgnoredTally,
    /// Epoch for all looping animations.
    clock: Instant,
    /// Alerts not yet seen; the status orb stays red while this is above zero.
    unseen: usize,
    last_alert: Option<String>,
    /// Detector tile to flash, and when its alert arrived.
    flash: Option<(Detector, Instant)>,
    /// The welcome screen while it's showing.
    welcome: Option<welcome::Welcome>,
    /// Unseen alerts per area: remote access, suspicious actions, camera
    /// and screen.
    review: [u32; 3],
    /// What there is to review, newest last.
    happened: Vec<types::Happened>,
    /// Where a running update is (`sauron::updates::DOWNLOADING`…).
    update_stage: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// The download: bytes here, and of how many (0 while unknown).
    update_got: std::sync::Arc<std::sync::Mutex<(u64, u64)>>,
    /// Alerts per area today, and when the last one was.
    areas: [AreaStats; 3],
    last_check: Option<Instant>,
    /// Enrolled folders that are unlocked, refreshed every couple of seconds.
    open_dirs: BTreeSet<PathBuf>,
    moved_open: BTreeSet<PathBuf>,
    /// The folders "Remove all" is at work on.
    removing_all: Vec<PathBuf>,
    /// Encrypted folders whose files are in plain sight, and why.
    in_plain: std::collections::BTreeMap<PathBuf, vault::Plain>,
    /// Protected browsers that closed and wait their turn to be locked.
    browsers_to_lock: std::collections::BTreeSet<PathBuf>,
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
    /// The sidebar's search, its folded-sidebar popover, and the page
    /// under the pointer.
    side_query: String,
    side_search_open: bool,
    side_hover: Option<Tab>,
    side: update::sidebar::SideState,
    /// The quick switcher or command palette, while open.
    palette: Option<update::palette::Palette>,
    /// The palette just closed, fading out; it takes no input.
    palette_closing: Option<(update::palette::Palette, Instant)>,
    window_size: Size,
    /// When UX state (`Config::ui`, e.g. window size) was last modified and awaits debounced save.
    ui_dirty_at: Option<Instant>,
    /// Home's widget grid: Customize, and the widget being held.
    home: home::HomeUi,
    /// Focus & Flow: the timer, tasks and notes.
    focus: focus::FocusUi,
    /// What the person typed to confirm erasing the vault.
    erase_confirm: String,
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
    /// How each folder was last opened since Sauron started.
    opened_how: HashMap<PathBuf, UnlockHow>,
    /// The one Vault item being unlocked (its name and folders), when
    /// unlocking from its inspector; `None` unlocks everything.
    unlock_only: Option<(String, Vec<PathBuf>)>,
    /// An item's unlock is starting: opening its sheet keeps `unlock_only`
    /// (any other sheet opened forgets it).
    unlock_item_starting: bool,
    /// An old-style vault is present (checked with the vault state).
    legacy_vault: bool,
    /// In-memory 3-minute password grace cache (never persisted; zeroized on
    /// expiry, LockAll, screen lock, password change, reset, or quit).
    pass_grace: Option<(Zeroizing<String>, Instant)>,
    /// Password currently being verified by an in-flight unlock/enroll;
    /// committed into `pass_grace` only on success.
    pending_grace_pass: Option<Zeroizing<String>>,
    /// Unencrypted backups still around, by folder; worked out with the
    /// vault state rather than on every redraw.
    backups: Vec<(PathBuf, PathBuf)>,
    /// Folders moved to the local disk whose encryption didn't finish; read
    /// with the backups.
    unfinished: Vec<vault::Unfinished>,
    /// Programs found keeping folders from locking, to close on request.
    close_pids: Vec<u32>,
    /// The Vault page's banner (results of locking and other vault actions).
    banner: Option<Banner>,
    /// Folders being locked right now (their "Locking…" badges).
    locking: Vec<PathBuf>,
    /// The light on folders that just opened or locked.
    vault_lights: glow::VaultLights,
    /// The "in use" sheet: who uses the item, and since when Sauron has
    /// been closing them (`None` until "Close … and lock").
    lock_busy_users: Vec<(u32, String)>,
    lock_busy_closing: Option<Instant>,
    /// Counts "in use" sheets: only the latest one's checks keep going.
    lock_busy_gen: u64,
    /// The message at the bottom of the page, and the last one looked at.
    said: Option<said::Said>,
    said_last: String,
    /// "More" is open on the Vault page's side.
    vault_more: bool,
    /// Which of the Vault page's notices shows.
    vault_notice: usize,
    /// What the Vault's side shows, and since when.
    vault_look: Option<((String, view::Holds), Instant)>,
    /// Whether face unlock is on is being looked at.
    face_reading: bool,
    /// Which try the desktop's keyring window was opened for.
    keyring_asked: u64,
    /// A browser to open once its profile is unlocked.
    pending_browser: Option<(String, Vec<String>)>,
    /// A browser asked for while Sauron was busy (locking its data, say):
    /// asked for again once that ends and no popup is in the way.
    waiting_browser: std::collections::VecDeque<(String, Vec<String>)>,
    /// "Open it here anyway?" for a browser whose lock names another
    /// computer, asked once the popup that was open then closes.
    pending_lock_ask: Option<Modal>,
    /// Browser setup: the chosen browsers, what encrypting them would do
    /// with the originals, and what to tell the person at the end.
    guide_picked: BTreeSet<&'static str>,
    guide_plan: Option<Result<vault::SpacePlan, String>>,
    /// The chosen browsers running now (id, processes), checked in the
    /// background while the setup shows its check step.
    guide_open: Vec<(&'static str, Vec<u32>)>,
    /// When the running browsers were last asked to close, so they can be
    /// asked again if one doesn't.
    guide_closing: Option<Instant>,
    guide_notes: Vec<String>,
    /// Folders chosen by hand in the setup, protected with the browsers.
    guide_folders: Vec<PathBuf>,
    /// Protected items selected in the selective encryption-removal picker.
    remove_picked: BTreeSet<VaultPick>,
    /// Unreadable encrypted files that blocked Remove encryption, shown in the
    /// modal so the user can inspect their real paths or confirm skipping them.
    remove_damaged: Option<vault::DamagedFiles>,
    /// Cluster LAN Share state (discovery, PIN, staged files, transfers).
    share: update::share::ShareState,
    /// Session active-time ("Log time") state and calibration notes.
    logtime: update::logtime::LogTimeState,
    desktop_clock: desktop_clock::State,
    attendo: attendo::State,
    /// Eyes Comfort overlay handle and 20-20-20 break timer.
    eyes: update::eyes::EyesState,
    /// When the Discord invite link was last copied (for the brief "Copied" label).
    discord_copied_at: Option<Instant>,
}

impl App {
    pub fn new((p, mut c, tab): (AppPaths, Config, Tab)) -> (Self, Task<Msg>) {
        crate::theme::set_accent(c.accent);
        // GNOME's banners, if a session ended (a logout, a crash) while the
        // island stood in for them: back before anything else, the clock on
        // or not.
        desktop_clock::restore_gnome_banners();
        // Every encrypted folder is listed, even one a crash or a reset
        // settings file left out, so it can be seen, opened and locked.
        // One the last session left open to programs is closed again first.
        vault::seal_left_open(&p);
        let registered = vault::registered_folders(&p).unwrap_or_default();
        for path in vault::removal_paths(&p)
            .unwrap_or_default()
            .into_iter()
            .chain(registered)
        {
            if !c.encrypt_dirs.contains(&path) {
                c.encrypt_dirs.push(path);
            }
        }
        let count = vault::count(&p);
        let modal = if count != Ok(0) {
            Some(Modal::Pass(Mode::Startup))
        } else if !cfg!(test) && tab == Tab::LogTime && !c.logtime_setup_seen {
            Some(Modal::LogTimeSetup(LogTimeStep::HowItWorks))
        } else {
            None
        };
        let audit = AuditLogger::new(p.audit_log.clone());
        let open_dirs = vault::unlocked_dirs(&p).unwrap_or_default();
        let moved_open = vault_state::moved_open(&p);
        let in_plain = vault::in_plain_sight(&p);
        sauron::updates::unlocked_now(&open_dirs);
        let face_changed = vault::face::change(&p);
        let face_enrolled = face_changed.is_none() && vault::face::enrolled(&p);
        let face_old = face_enrolled && vault::face::enrolled_with_old_models(&p);
        let helper = vault::gocryptfs_path(&p);
        let helper_ready = helper.is_ok();
        let helper_status = helper
            .map(|path| format!("Using {}", path.display()))
            .unwrap_or_else(|e| e);
        let share = update::share::ShareState::new(&p.home_dir, &c);
        let logtime = update::logtime::LogTimeState::new(&p.data_dir, c.week_start);
        let eyes = update::eyes::EyesState::new(&c.eye_comfort);
        let focus = focus::FocusUi::from_config(&c);
        // The intro once; and its last step alone for anyone who saw the intro
        // before it asked them to accept the notice.
        let notice_only = c.beta_intro_revision >= sauron::config::BETA_INTRO_REVISION;
        let show_welcome = !cfg!(test) && (!notice_only || !c.notice_accepted);
        let island = c.desktop_clock.enabled && !desktop_clock::on_wayland();
        let (win_w, win_h) = c.ui.clamped_window_size();
        let attendo = attendo::State::new(&p.data_dir, c.desktop_clock.attendo_linked);
        let mut app = Self {
            attendo,
            update_status: String::new(),
            browsers_to_lock: Default::default(),
            update_busy: false,
            update_checking: false,
            update_checked_at: None,
            update_anim_at: Instant::now(),
            update_failed: None,
            update_release: None,
            update_prompt: false,
            update_card: Default::default(),
            update_link: Default::default(),
            update_door: Default::default(),
            update_on_its_own: false,
            update_retry_at: None,
            update_told: None,
            update_by: None,
            update_alert_until: None,
            update_alerts: 0,
            update_asked: false,
            update_free_since: None,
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
            helper_auto_tried: false,
            setup_pending: false,
            face_enrolled,
            face_old,
            face_changed,
            face_told: false,
            face_notified: false,
            face_pass_changed: false,
            face_checking: false,
            face_check_due: None,
            #[cfg(test)]
            face_unsure_override: false,
            face_again: false,
            #[cfg(test)]
            face_forget_override: None,
            phone_enrolled: vault::phone::enrolled(&p),
            phone: None,
            phone_runs: 0,
            settings_section: types::section::GENERAL,
            camera_on: true,
            choosing_folder: false,
            camera_hidden: false,
            screenshots_unavailable: false,
            camera_in_use: false,
            microphone_in_use: false,
            own_camera_use: false,
            recent_shots: HashMap::new(),
            halo: None,
            scan: None,
            halo_from: None,
            face_done: None,
            ask: Default::default(),
            face_stopping: false,
            confirm_waiting: false,
            face_facts: false,
            look_picture: None,
            current_password: Zeroizing::default(),
            installing_helper: false,
            p,
            c,
            tab,
            modal,
            count,
            audit,
            log_waiting: None,
            ignored: Default::default(),
            watch: Default::default(),
            someone_connected: false,
            sessions: BTreeSet::new(),
            session_generation: 0,
            sessions_unavailable: false,
            recent_logins: Vec::new(),
            user_name: sauron::logins::own_user(),
            profile_deferred: false,
            vault_reads: 0,
            vault_reading: false,
            sharers: BTreeSet::new(),
            process_generation: 0,
            processes_unavailable: false,
            processes_hidden: false,
            system_theme: system_theme(),
            // Tests must not depend on the machine's GNOME settings.
            system_calm: if cfg!(test) { false } else { system_calm() },
            focused: true,
            hidden: false,
            hiding: false,
            hides_pending: 0,
            rule_port: String::new(),
            rule_label: String::new(),
            ignore_host: String::new(),
            ignore_label: String::new(),
            feed: VecDeque::new(),
            pending: VecDeque::new(),
            alert: None,
            alert_window_failed: false,
            alert_window_retry: None,
            alert_feed: Default::default(),
            alert_sent: VecDeque::new(),
            opened: Instant::now(),
            backdrop: Backdrop::default(),
            page_due: None,
            update_depth: 0,
            marks_seen_now: 0,
            island_preview: (types::IslandRow::Show, Instant::now()),
            island_desk: types::IslandDesk::default(),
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
            happened: Vec::new(),
            // Shown once on first launch (not in tests), then remembered in
            // settings.ini.
            welcome: show_welcome.then(|| {
                if notice_only {
                    welcome::Welcome::notice_only()
                } else {
                    welcome::Welcome::intro(island)
                }
            }),
            areas: Default::default(),
            update_stage: Default::default(),
            update_got: Default::default(),
            last_check: None,
            moved_open,
            open_dirs,
            in_plain,
            removing_all: Vec::new(),
            ticks: 0,
            tab_changed: Instant::now(),
            section_changed: Instant::now(),
            flipped: None,
            preset_changed: None,
            segment_moved: None,
            last_title_press: None,
            traffic_hover: false,
            side_query: String::new(),
            side_search_open: false,
            side_hover: None,
            side: update::sidebar::SideState::new(),
            palette: None,
            palette_closing: None,
            window_size: Size::new(win_w, win_h),
            ui_dirty_at: None,
            home: Default::default(),
            focus,
            erase_confirm: String::new(),
            backup_reminded: None,
            browsers: Vec::new(),
            vault_selected: None,
            unlock_pending_how: None,
            last_opened_how: None,
            opened_how: HashMap::new(),
            unlock_only: None,
            unlock_item_starting: false,
            legacy_vault: false,
            pass_grace: None,
            pending_grace_pass: None,
            backups: Vec::new(),
            unfinished: Vec::new(),
            close_pids: Vec::new(),
            banner: None,
            locking: Vec::new(),
            vault_lights: glow::VaultLights::default(),
            lock_busy_users: Vec::new(),
            lock_busy_closing: None,
            lock_busy_gen: 0,
            said: None,
            said_last: String::new(),
            vault_more: false,
            vault_notice: 0,
            vault_look: None,
            face_reading: false,
            keyring_asked: 0,
            pending_browser: None,
            waiting_browser: Default::default(),
            pending_lock_ask: None,
            guide_picked: BTreeSet::new(),
            guide_plan: None,
            guide_open: Vec::new(),
            guide_closing: None,
            guide_notes: Vec::new(),
            guide_folders: Vec::new(),
            remove_picked: BTreeSet::new(),
            remove_damaged: None,
            share,
            logtime,
            desktop_clock: desktop_clock::State::default(),
            eyes,
            discord_copied_at: None,
        };
        // Repair deleted folders before anything shows the vault state.
        app.refresh_vault();
        // Such a folder can look empty: said on every page.
        if let Some(left) = app.unfinished.first() {
            app.notice = left.says();
        }
        // Saved by a version that took one.
        let dir = app.c.share_save_dir.take();
        app.c.share_save_dir = dir.map(update::share::vault_link::not_a_link);
        app.sync_share_save_dir();
        if let Err(e) = &app.count {
            app.error = e.clone();
            app.notice = e.clone();
        }
        // Focus's tasks and notes (Home's Focus widget shows them too).
        app.focus_load();
        // Started at login: stay in the background, even with the unlock
        // prompt or welcome waiting; they show when the window is opened.
        let startup = if sauron::cli::started_at_login() {
            app.focused = false;
            hide_window()
        } else {
            Task::none()
        };
        // Not shown yet, so there is no page to close on: empty at once.
        app.hidden = system::take_window_ask().unwrap_or(false);
        app.hiding = app.hidden;
        app.hides_pending = u32::from(app.hidden);
        let check = Task::perform(async {}, |_| Msg::AutoCheckUpdates);
        let remind = Task::perform(async {}, |_| Msg::BackupReminder);
        let updated = if sauron::updates::just_updated() {
            let version = sauron::updates::installed();
            let mut say = vec![format!("Updated to {version}")];
            // It may have waited for an answer long enough to restart.
            if let Some(alerts) = sauron::updates::alerts_before() {
                say.push(format!("Not answered before the update: {alerts}"));
            }
            system::notify(say)
        } else {
            Task::none()
        };
        let unread = match &app.c.unread {
            Some(file) => {
                let file = file.display();
                app.notice = format!("Your settings can't be read ({file}). Sauron uses the standard ones for now, and won't save changes.");
                system::notify(vec![app.notice.clone()])
            }
            None => Task::none(),
        };
        app.sync_launchers();
        // Released builds join the desktop: GNOME's app list, start at
        // login and, once, the dock favourites. Local builds never do.
        // Not with settings that couldn't be read: what they say is unknown.
        if !cfg!(test) && sauron::updates::is_released() && app.c.unread.is_none() {
            let pin = !app.c.favorite_added;
            // Turned off in GNOME's Startup Applications: Settings follows.
            let no_login = app.c.start_at_login && sauron::desktop::turned_off(&app.p.home_dir);
            if pin || no_login {
                app.c.favorite_added = true;
                app.c.start_at_login &= !no_login;
                app.save();
            }
            let (home, at_login) = (app.p.home_dir.clone(), app.c.start_at_login);
            let _ = std::thread::Builder::new()
                .name(sauron::THREAD_NAME.into())
                .spawn(move || sauron::desktop::integrate(&home, at_login, pin));
        }
        // Started by a browser's app menu entry with nothing running yet.
        let pending = match std::env::var("SAURON_OPEN_BROWSER") {
            Ok(request) => {
                std::env::remove_var("SAURON_OPEN_BROWSER");
                match sauron::instance::decode_browser(&request) {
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
        let secure = app.secure_profile();
        // Debug builds only: open the browser setup at a step, for recording
        // its animations (SAURON_PREVIEW=vault|browsers|choose|working|done).
        #[allow(unused_mut)]
        let mut preview = Task::none();
        #[cfg(debug_assertions)]
        if let Ok(step) = std::env::var("SAURON_PREVIEW") {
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
        let browsers = app.refresh_browsers();
        (
            app,
            Task::batch([
                startup, check, remind, updated, unread, pending, gocryptfs, secure, preview,
                browsers,
            ]),
        )
    }
    pub fn title(&self) -> String {
        "Sauron".into()
    }
    pub fn theme(&self) -> Theme {
        let k = Colors::new(self.appearance());
        Theme::custom(
            if k.dark {
                "Sauron dark"
            } else {
                "Sauron light"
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
        .name(sauron::THREAD_NAME.into())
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
