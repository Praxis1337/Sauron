//! settings.ini: the Config struct, loading with lenient fallback and
//! migrations, atomic 0600 saving.

mod clock;
pub use clock::{ClockPrefs, IslandTools, TimerShows};
mod net_rules;
mod parse;
mod paths;
mod serialize;
mod storage;
#[cfg(test)]
mod tests;
mod types;

pub use paths::AppPaths;
pub use types::{
    Accent, SecurityPreset, ThemeMode, UiPrefs, DEFAULT_VNC_LOG, DEFAULT_WINDOW_HEIGHT,
    DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
};

use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use storage::{
    ensure_secure_config_dir, map_open_err, parse_bool, read_ini_bytes, trim_ascii_bytes,
};

pub const BETA_INTRO_REVISION: u32 = 2;
/// Raised whenever Settings gets new "New" marks: everyone sees them once
/// more, section by section.
pub const NEW_MARKS_REVISION: u32 = 1;

/// Raised with a release that has something to show: people who already had
/// Sauron see its What's new tour once.
pub const NEWS_REVISION: u32 = 1;

/// The bit that stands for Settings section `section` in
/// [`Config::new_marks_seen`]; None past the 32 a `u32` holds.
pub fn new_marks_bit(section: usize) -> Option<u32> {
    u32::try_from(section)
        .ok()
        .and_then(|s| 1u32.checked_shl(s))
}

impl Config {
    /// Whether the "New" marks of Settings section `section` still show:
    /// they do until that section has been seen once, at this revision.
    pub fn new_marks_unseen(&self, section: usize) -> bool {
        self.new_marks_revision < NEW_MARKS_REVISION
            || new_marks_bit(section).is_some_and(|bit| self.new_marks_seen & bit == 0)
    }

    /// Settings section `section` was seen: its marks are gone from now on.
    /// True when that changed something (and so needs saving).
    pub fn see_new_marks(&mut self, section: usize) -> bool {
        let Some(bit) = new_marks_bit(section) else {
            return false;
        };
        if self.new_marks_revision < NEW_MARKS_REVISION {
            self.new_marks_revision = NEW_MARKS_REVISION;
            self.new_marks_seen = 0;
        }
        let changed = self.new_marks_seen & bit == 0;
        self.new_marks_seen |= bit;
        changed
    }

    /// A new account has nothing to compare with: no marks at all.
    pub fn see_all_new_marks(&mut self) {
        self.new_marks_revision = NEW_MARKS_REVISION;
        self.new_marks_seen = u32::MAX;
    }

    /// Whether the What's new tour is still to be shown: only to someone
    /// who is through with the intro and its notice.
    pub fn news_unseen(&self) -> bool {
        self.welcome_seen
            && self.notice_accepted
            && self.beta_intro_revision >= BETA_INTRO_REVISION
            && self.news_revision < NEWS_REVISION
    }
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub preset: SecurityPreset,
    pub theme: ThemeMode,
    pub accent: Accent,
    pub monitoring: bool,
    pub watch_sessions: bool,
    pub custom_ports: std::collections::BTreeMap<u16, String>,
    pub watch_vnc: bool,
    /// Connect once to a listening port nothing explains and read its
    /// greeting, to tell a VNC server by what it says (needs `watch_vnc`).
    /// On unless switched off; a preset leaves it as it is.
    pub vnc_ask_ports: bool,
    pub watch_ssh: bool,
    /// Ignore outbound SSH connections to GitHub (port 22) when pushing or pulling repos.
    pub allow_github_ssh: bool,
    /// Ignore routine 42-CRC telemetry connections (10.23.1.31:1337) while keeping them in logs.
    pub allow_crc_telemetry: bool,
    /// Ignore routine Bocal (10.23.0.0/16) SSH connections, remote sessions, and checks while keeping them in logs.
    pub allow_bocal: bool,
    /// Ignored remote IP addresses or CIDR subnets (`"10.23.1.3"` or `"10.23.1.0/24"` -> label).
    /// Matching connections are logged silently without popups or notifications.
    pub ignored_hosts: std::collections::BTreeMap<String, String>,
    /// Remote-support tools (AnyDesk, RustDesk, TeamViewer, NoMachine) and
    /// 42's own services.
    pub watch_tools: bool,
    /// Look for running screen-sharing programs in /proc.
    pub watch_processes: bool,
    /// Warn when a program takes a picture of the screen (X11).
    pub screenshot_alerts: bool,
    /// Warn when the camera or microphone turns on.
    pub device_alerts: bool,
    /// Server log read for VNC viewer connections.
    pub vnc_log: PathBuf,
    pub auto_alert_modal: bool,
    /// The browser encryption setup was finished once, so its explanation
    /// is skipped from then on.
    pub browser_intro_seen: bool,
    /// The island said once that its pill dims the screen, or it was used
    /// for that already.
    pub eye_slider_seen: bool,
    /// The startup welcome animation was shown once, so it is skipped on
    /// future launches.
    pub welcome_seen: bool,
    /// Latest beta welcome completed on this account (zero for a new install).
    pub beta_intro_revision: u32,
    /// The "New" marks in Settings this account has been shown: the
    /// revision of marks ([`NEW_MARKS_REVISION`]) they belong to, and a bit
    /// for each Settings section whose marks were seen (see
    /// [`Config::new_marks_unseen`]).
    pub new_marks_revision: u32,
    pub new_marks_seen: u32,
    /// The latest What's new tour this account was shown
    /// ([`NEWS_REVISION`]).
    pub news_revision: u32,
    /// The person ticked the intro's notice: they use Sauron as it is, at
    /// their own responsibility (Vault passwords can't be recovered).
    pub notice_accepted: bool,
    /// Start Sauron in the background when this account logs in to a post
    /// (released builds only).
    pub start_at_login: bool,
    /// Sauron was pinned to GNOME's favourites once; never again, so
    /// unpinning it sticks (released builds only).
    pub favorite_added: bool,
    /// Which releases this copy updates to: stable (from `main`) or dev
    /// builds (from `dev`). Defaults to Stable on every build.
    pub update_channel: crate::updates::Channel,
    /// Custom folder where received Cluster Share files are saved (`None` uses default).
    pub share_save_dir: Option<PathBuf>,
    /// Focus & Flow keeps its notes and tasks in this Obsidian vault (in
    /// its `Sauron` folder); `None`: in Sauron's own data folder.
    pub focus_vault: Option<PathBuf>,
    /// Focus & Flow Sprint timer length in minutes (`1..=240`).
    pub focus_sprint_min: u32,
    /// Focus & Flow Pomodoro work round length in minutes (`1..=180`).
    pub focus_pomo_work_min: u32,
    /// Focus & Flow Pomodoro break length in minutes (`1..=60`).
    pub focus_pomo_break_min: u32,
    /// Omit the student's login username from Cluster Share discovery beacons.
    pub share_hide_user: bool,
    /// Automatically accept incoming Cluster Share offers from peers already
    /// paired in the current Receive session.
    pub share_auto_accept: bool,
    /// Save received Cluster Share files inside a Vault-encrypted (`gocryptfs`)
    /// folder (only available when Vault encryption is set up).
    pub share_encrypt_vault: bool,
    /// First day of the student's logtime week (`0` = Mon .. `6` = Sun).
    pub week_start: u8,
    pub desktop_clock: ClockPrefs,
    /// The Log time first-time setup & limitations popup was shown once.
    pub logtime_setup_seen: bool,
    /// "Not now" on the Vault page's "Enroll your face again": it never
    /// comes back.
    pub face_again_dismissed: bool,
    /// Saved UX / window layout preferences (window size, etc.).
    pub ui: UiPrefs,
    /// Eyes Comfort dimming coat, color tint, and 20-20-20 reminder settings.
    pub eye_comfort: crate::eye_comfort::EyeComfortConfig,
    pub encrypt_dirs: Vec<PathBuf>,
    /// Never saved: the file that couldn't be read at start. These are then
    /// not the person's settings, and must not be written over theirs.
    pub unread: Option<PathBuf>,
}

/// The settings file format; see `parse_ini_bytes_inner` (in parse.rs) for
/// what changed.
const SETTINGS_VERSION: u32 = 4;

impl Default for Config {
    fn default() -> Self {
        Self {
            preset: SecurityPreset::Relaxed,
            theme: ThemeMode::System,
            accent: Accent::Clay,
            monitoring: true,
            watch_sessions: true,
            custom_ports: Default::default(),
            watch_vnc: true,
            vnc_ask_ports: true,
            watch_ssh: true,
            allow_github_ssh: false,
            allow_crc_telemetry: true,
            allow_bocal: true,
            ignored_hosts: Default::default(),
            watch_tools: true,
            watch_processes: true,
            screenshot_alerts: true,
            device_alerts: true,
            vnc_log: PathBuf::from(DEFAULT_VNC_LOG),
            auto_alert_modal: false,
            browser_intro_seen: false,
            eye_slider_seen: false,
            welcome_seen: false,
            beta_intro_revision: 0,
            new_marks_revision: 0,
            new_marks_seen: 0,
            news_revision: 0,
            notice_accepted: false,
            start_at_login: true,
            favorite_added: false,
            update_channel: crate::updates::Channel::Stable,
            share_save_dir: None,
            focus_vault: None,
            focus_sprint_min: crate::focus::DEFAULT_SPRINT_MIN,
            focus_pomo_work_min: crate::focus::DEFAULT_POMO_WORK_MIN,
            focus_pomo_break_min: crate::focus::DEFAULT_POMO_BREAK_MIN,
            share_hide_user: false,
            share_auto_accept: false,
            share_encrypt_vault: false,
            week_start: 0,
            desktop_clock: ClockPrefs::default(),
            logtime_setup_seen: false,
            face_again_dismissed: false,
            ui: UiPrefs::default(),
            eye_comfort: crate::eye_comfort::EyeComfortConfig::default(),
            encrypt_dirs: Vec::new(),
            unread: None,
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    MissingHome,
    InvalidHome(PathBuf),
    SymlinkDetected(PathBuf),
    NotADirectory(PathBuf),
    NotARegularFile(PathBuf),
    InvalidPath(String),
    /// Not saved: this file couldn't be read at start.
    Unread(PathBuf),
    Parse {
        line: usize,
        message: String,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::MissingHome => write!(f, "HOME environment variable is missing or empty"),
            ConfigError::InvalidHome(path) => {
                write!(f, "HOME path is not absolute: {}", path.display())
            }
            ConfigError::SymlinkDetected(path) => {
                write!(f, "Refusing symlink at {}", path.display())
            }
            ConfigError::NotADirectory(path) => {
                write!(f, "Expected directory at {}", path.display())
            }
            ConfigError::NotARegularFile(path) => {
                write!(f, "Expected regular file at {}", path.display())
            }
            ConfigError::InvalidPath(msg) => write!(f, "Invalid path in configuration: {msg}"),
            ConfigError::Unread(path) => {
                write!(
                    f,
                    "Not saved: {} couldn't be read when Sauron started",
                    path.display()
                )
            }
            ConfigError::Parse { line, message } => {
                write!(f, "Config parse error at line {line}: {message}")
            }
            ConfigError::Io { path, source } => {
                write!(f, "I/O error at {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl Config {
    pub fn apply_preset(&mut self, preset: SecurityPreset) {
        self.preset = preset;
        match preset {
            // Every preset watches every connection (SSH, VNC, remote
            // tools); they differ in how loudly Sauron tells you.
            SecurityPreset::Relaxed => {
                self.watch_vnc = true;
                self.watch_ssh = true;
                self.auto_alert_modal = false;
                self.watch_tools = true;
                self.watch_processes = true;
            }
            SecurityPreset::Normal => {
                self.watch_vnc = true;
                self.watch_ssh = true;
                self.auto_alert_modal = true;
                self.watch_tools = true;
                self.watch_processes = true;
            }
            SecurityPreset::Strict => {
                self.watch_vnc = true;
                self.watch_ssh = true;
                self.auto_alert_modal = true;
                self.watch_tools = true;
                self.watch_processes = true;
            }
            SecurityPreset::Custom => {}
        }
    }

    /// Whether listening ports nothing explains are asked what they are.
    pub fn asks_ports(&self) -> bool {
        self.watch_vnc && self.vnc_ask_ports
    }

    pub fn sync_preset_from_toggles(&mut self) {
        self.preset = match (
            self.watch_vnc,
            self.watch_ssh,
            self.auto_alert_modal,
            self.watch_tools && self.watch_processes,
        ) {
            (true, true, false, true) => SecurityPreset::Relaxed,
            // Normal and Strict watch the same things: keep whichever it was.
            (true, true, true, true) if self.preset == SecurityPreset::Strict => {
                SecurityPreset::Strict
            }
            (true, true, true, true) => SecurityPreset::Normal,
            _ => SecurityPreset::Custom,
        };
    }

    pub fn load(paths: &AppPaths) -> Result<Self, ConfigError> {
        match read_ini_bytes(paths)? {
            Some(raw) => Self::parse_ini_bytes(&raw),
            None => Ok(Self::default()),
        }
    }

    pub fn load_with_fallback(paths: &AppPaths) -> Result<(Self, Vec<String>), ConfigError> {
        let (cfg, warnings, _) = Self::load_with_migration(paths)?;
        Ok((cfg, warnings))
    }

    /// Loads settings with fallback and reports whether an older `dev`
    /// update-channel preference was migrated back to Beta (`Channel::Stable`).
    pub fn load_with_migration(paths: &AppPaths) -> Result<(Self, Vec<String>, bool), ConfigError> {
        match read_ini_bytes(paths)? {
            Some(raw) => Self::parse_ini_bytes_inner(&raw, true),
            None => Ok((Self::default(), Vec::new(), false)),
        }
    }

    /// [`Config::load_with_migration`] for a start. A read can fail for a
    /// moment (a home folder on the network), so it's tried again; when the
    /// file is there and still can't be read, the defaults stand in for it.
    pub fn load_at_start(paths: &AppPaths) -> Result<(Self, Vec<String>, bool), ConfigError> {
        for _ in 0..5 {
            match Self::load_with_migration(paths) {
                Err(ConfigError::Io { .. }) => {
                    std::thread::sleep(std::time::Duration::from_millis(200))
                }
                loaded => return loaded,
            }
        }
        match Self::load_with_migration(paths) {
            Err(ConfigError::Io { path, source }) => {
                let warning = format!("{}: {source}; using default settings", path.display());
                Ok((Self::standing_in(path), vec![warning], false))
            }
            loaded => loaded,
        }
    }

    /// The defaults, for settings in a `file` that can't be read: nothing of
    /// a first start shows, since this most likely isn't one.
    fn standing_in(file: PathBuf) -> Self {
        let mut c = Self {
            welcome_seen: true,
            notice_accepted: true,
            beta_intro_revision: BETA_INTRO_REVISION,
            news_revision: NEWS_REVISION,
            logtime_setup_seen: true,
            unread: Some(file),
            ..Self::default()
        };
        c.see_all_new_marks();
        c
    }

    pub fn save_atomic(&self, paths: &AppPaths) -> Result<(), ConfigError> {
        if let Some(file) = &self.unread {
            return Err(ConfigError::Unread(file.clone()));
        }
        let serialized = self.serialize_ini_bytes()?;
        let dir_file = ensure_secure_config_dir(paths)?;

        match fs::symlink_metadata(&paths.settings_file) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ConfigError::SymlinkDetected(paths.settings_file.clone()));
                }
                if !meta.is_file() {
                    return Err(ConfigError::NotARegularFile(paths.settings_file.clone()));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => {
                return Err(ConfigError::Io {
                    path: paths.settings_file.clone(),
                    source: err,
                });
            }
        }

        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!("settings.ini.tmp.{}.{}", std::process::id(), seq);
        let tmp_path = paths.config_dir.join(tmp_name);

        let mut tmp_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|err| map_open_err(&tmp_path, err))?;

        let write_result = (|| -> Result<(), ConfigError> {
            tmp_file
                .set_permissions(Permissions::from_mode(0o600))
                .map_err(|err| ConfigError::Io {
                    path: tmp_path.clone(),
                    source: err,
                })?;
            tmp_file
                .write_all(&serialized)
                .map_err(|err| ConfigError::Io {
                    path: tmp_path.clone(),
                    source: err,
                })?;
            tmp_file.sync_all().map_err(|err| ConfigError::Io {
                path: tmp_path.clone(),
                source: err,
            })?;
            Ok(())
        })();

        drop(tmp_file);

        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        if let Err(err) = fs::rename(&tmp_path, &paths.settings_file) {
            let _ = fs::remove_file(&tmp_path);
            return Err(ConfigError::Io {
                path: paths.settings_file.clone(),
                source: err,
            });
        }

        dir_file.sync_all().map_err(|err| ConfigError::Io {
            path: paths.config_dir.clone(),
            source: err,
        })?;

        Ok(())
    }

    /// Single-line absolute path validation shared by config path fields.
    pub fn valid_abs_path(path: &str) -> Result<(), &'static str> {
        if !path.starts_with('/')
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || path.trim() != path
        {
            return Err("path must be an absolute path on one line");
        }
        Ok(())
    }

    /// The x11vnc log must be an absolute, single-line path.
    pub fn valid_vnc_log(path: &str) -> Result<(), &'static str> {
        Self::valid_abs_path(path).map_err(|_| "vnc_log must be an absolute path on one line")
    }

    /// Parse a weekday name or index (`0` = Mon .. `6` = Sun).
    pub fn parse_weekday(s: &str) -> Option<u8> {
        match s.trim().to_ascii_lowercase().as_str() {
            "0" | "mon" | "monday" => Some(0),
            "1" | "tue" | "tues" | "tuesday" => Some(1),
            "2" | "wed" | "wednesday" => Some(2),
            "3" | "thu" | "thur" | "thurs" | "thursday" => Some(3),
            "4" | "fri" | "friday" => Some(4),
            "5" | "sat" | "saturday" => Some(5),
            "6" | "sun" | "sunday" => Some(6),
            _ => None,
        }
    }

    pub fn weekday_ini_str(day: u8) -> &'static str {
        match day % 7 {
            0 => "mon",
            1 => "tue",
            2 => "wed",
            3 => "thu",
            4 => "fri",
            5 => "sat",
            _ => "sun",
        }
    }
}
