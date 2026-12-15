mod clock;
pub use clock::{ClockPrefs, TimerShows};
mod paths;
mod storage;
#[cfg(test)]
mod tests;
mod types;

pub use paths::AppPaths;
pub use types::{
    Accent, SecurityPreset, ThemeMode, UiPrefs, DEFAULT_GLASS_STRENGTH, DEFAULT_VNC_LOG,
    DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
};

use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use storage::{
    ensure_secure_config_dir, map_open_err, parse_bool, parse_encrypt_dirs, parse_preset,
    parse_theme, read_ini_bytes, trim_ascii_bytes,
};

pub const BETA_INTRO_REVISION: u32 = 2;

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
    /// The startup welcome animation was shown once, so it is skipped on
    /// future launches.
    pub welcome_seen: bool,
    /// Latest beta welcome completed on this account (zero for a new install).
    pub beta_intro_revision: u32,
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
    /// Saved UX / window layout preferences (window size, etc.).
    pub ui: UiPrefs,
    /// Eyes Comfort dimming coat, color tint, and 20-20-20 reminder settings.
    pub eye_comfort: crate::eye_comfort::EyeComfortConfig,
    pub encrypt_dirs: Vec<PathBuf>,
}

/// The settings file format; see `parse_ini_bytes_inner` for what changed.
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
            welcome_seen: false,
            beta_intro_revision: 0,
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
            ui: UiPrefs::default(),
            eye_comfort: crate::eye_comfort::EyeComfortConfig::default(),
            encrypt_dirs: Vec::new(),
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
    Parse { line: usize, message: String },
    Io { path: PathBuf, source: io::Error },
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

    pub fn save_atomic(&self, paths: &AppPaths) -> Result<(), ConfigError> {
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

    fn parse_ini_bytes(raw: &[u8]) -> Result<Self, ConfigError> {
        Self::parse_ini_bytes_inner(raw, false).map(|(cfg, _, _)| cfg)
    }

    fn parse_ini_bytes_inner(
        raw: &[u8],
        lenient: bool,
    ) -> Result<(Self, Vec<String>, bool), ConfigError> {
        let content = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);

        let mut warnings = Vec::new();
        let mut parsed_preset: Option<SecurityPreset> = None;
        let mut monitoring = true;
        let mut watch_sessions = true;
        let mut custom_ports = std::collections::BTreeMap::new();
        let mut parsed_theme: Option<ThemeMode> = None;
        let mut parsed_accent: Option<Accent> = None;
        let mut parsed_watch_vnc: Option<bool> = None;
        let mut settings_version: u32 = 1;
        let mut parsed_watch_ssh: Option<bool> = None;
        let mut parsed_allow_github_ssh: Option<bool> = None;
        let mut parsed_allow_crc_telemetry: Option<bool> = None;
        let mut parsed_allow_bocal: Option<bool> = None;
        let mut ignored_hosts = std::collections::BTreeMap::new();
        let mut parsed_auto_alert_modal: Option<bool> = None;
        let mut parsed_watch_tools: Option<bool> = None;
        let mut parsed_watch_processes: Option<bool> = None;
        let mut parsed_screenshot_alerts: Option<bool> = None;
        let mut parsed_device_alerts: Option<bool> = None;
        let mut parsed_browser_intro_seen: Option<bool> = None;
        let mut parsed_welcome_seen: Option<bool> = None;
        let mut legacy_beta_intro_seen = false;
        let mut beta_intro_revision = None;
        let mut parsed_notice_accepted: Option<bool> = None;
        let mut parsed_start_at_login: Option<bool> = None;
        let mut parsed_favorite_added: Option<bool> = None;
        let mut parsed_update_channel: Option<crate::updates::Channel> = None;
        let mut parsed_share_save_dir: Option<PathBuf> = None;
        let mut parsed_focus_vault: Option<PathBuf> = None;
        let mut parsed_focus_sprint_min: Option<u32> = None;
        let mut parsed_focus_pomo_work_min: Option<u32> = None;
        let mut parsed_focus_pomo_break_min: Option<u32> = None;
        let mut parsed_share_hide_user: Option<bool> = None;
        let mut parsed_share_auto_accept: Option<bool> = None;
        let mut parsed_share_encrypt_vault: Option<bool> = None;
        let mut clock = ClockPrefs::default();
        let mut parsed_week_start: Option<u8> = None;
        let mut parsed_logtime_setup_seen: Option<bool> = None;
        let mut parsed_window_width: Option<u32> = None;
        let mut parsed_window_height: Option<u32> = None;
        let mut parsed_home_layout: Option<crate::home_layout::Layout> = None;
        let mut parsed_sidebar_pins: Option<Vec<crate::cli::Tab>> = None;
        let mut parsed_sidebar_collapsed: Option<Vec<crate::sidebar::Section>> = None;
        let mut parsed_sidebar_icons: Option<bool> = None;
        let mut parsed_glass: Option<bool> = None;
        let mut parsed_glass_strength: Option<u8> = None;
        let mut parsed_sidebar_seen: Option<Vec<String>> = None;
        let mut parsed_eye_dim_enabled: Option<bool> = None;
        let mut parsed_eye_dim_level: Option<u8> = None;
        let mut parsed_eye_tint: Option<crate::eye_comfort::EyeTint> = None;
        let mut parsed_eye_tint_strength: Option<u8> = None;
        let mut parsed_eye_reminder_enabled: Option<bool> = None;
        let mut parsed_eye_interval_mins: Option<u16> = None;
        let mut parsed_vnc_log: Option<PathBuf> = None;
        let mut parsed_encrypt_dirs: Option<Vec<PathBuf>> = None;

        for (idx, mut line_bytes) in content.split(|&b| b == b'\n').enumerate() {
            let line_num = idx + 1;
            if let Some(stripped) = line_bytes.strip_suffix(b"\r") {
                line_bytes = stripped;
            }
            let trimmed = trim_ascii_bytes(line_bytes);
            if trimmed.is_empty() || trimmed.starts_with(b"#") || trimmed.starts_with(b";") {
                continue;
            }
            if trimmed.starts_with(b"[") && trimmed.ends_with(b"]") {
                continue;
            }

            let Some(eq_pos) = trimmed.iter().position(|&b| b == b'=') else {
                let err = ConfigError::Parse {
                    line: line_num,
                    message: "expected key=value pair".to_string(),
                };
                if lenient {
                    warnings.push(format!("{err}; skipping line"));
                    continue;
                }
                return Err(err);
            };

            let key_bytes = trim_ascii_bytes(&trimmed[..eq_pos]);
            let val_bytes = &trimmed[eq_pos + 1..];

            let Ok(key_str) = std::str::from_utf8(key_bytes) else {
                // Unknown non-UTF-8 key: ignore gracefully.
                continue;
            };
            let key = key_str.to_ascii_lowercase();

            match key.as_str() {
                "settings_version" => {
                    settings_version = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1);
                }
                "preset" => match parse_preset(val_bytes, line_num) {
                    Ok(v) => parsed_preset = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default preset")),
                    Err(err) => return Err(err),
                },
                "monitoring" => match parse_bool(val_bytes, line_num) {
                    Ok(value) => monitoring = value,
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                "watch_sessions" => match parse_bool(val_bytes, line_num) {
                    Ok(value) => watch_sessions = value,
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                "port_rule" => {
                    let rule = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.split_once(' '))
                        .and_then(|(port, label)| Some((port.parse::<u16>().ok()?, label.trim())))
                        .filter(|(port, label)| *port > 0 && Self::valid_port_label(label));
                    if let Some((port, label)) = rule {
                        custom_ports.insert(port, label.to_string());
                    } else {
                        let err = ConfigError::Parse {
                            line: line_num,
                            message: "invalid port rule".into(),
                        };
                        if lenient {
                            warnings.push(err.to_string());
                        } else {
                            return Err(err);
                        }
                    }
                }
                // An unknown colour falls back to the default quietly.
                "accent" => {
                    parsed_accent = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(Accent::from_name)
                }
                "theme" => match parse_theme(val_bytes, line_num) {
                    Ok(v) => parsed_theme = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default theme")),
                    Err(err) => return Err(err),
                },
                "watch_vnc" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_vnc = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default watch_vnc")),
                    Err(err) => return Err(err),
                },
                "watch_ssh" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_ssh = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default watch_ssh")),
                    Err(err) => return Err(err),
                },
                "allow_github_ssh" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_allow_github_ssh = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default allow_github_ssh"))
                    }
                    Err(err) => return Err(err),
                },
                "allow_crc_telemetry" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_allow_crc_telemetry = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default allow_crc_telemetry"))
                    }
                    Err(err) => return Err(err),
                },
                "allow_bocal" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_allow_bocal = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default allow_bocal"))
                    }
                    Err(err) => return Err(err),
                },
                "ignore_rule" => {
                    let rule = std::str::from_utf8(val_bytes)
                        .ok()
                        .map(str::trim)
                        .and_then(|s| match s.split_once(' ') {
                            Some((target, label)) => {
                                let norm = Self::normalize_ignore_target(target)?;
                                let lbl = label.trim();
                                if Self::valid_port_label(lbl) {
                                    Some((norm, lbl.to_string()))
                                } else {
                                    None
                                }
                            }
                            None => {
                                let norm = Self::normalize_ignore_target(s)?;
                                Some((norm.clone(), norm))
                            }
                        });
                    if let Some((target, label)) = rule {
                        ignored_hosts.insert(target, label);
                    } else {
                        let err = ConfigError::Parse {
                            line: line_num,
                            message: "invalid ignore rule".into(),
                        };
                        if lenient {
                            warnings.push(err.to_string());
                        } else {
                            return Err(err);
                        }
                    }
                }
                "watch_tools" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_tools = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default watch_tools"))
                    }
                    Err(err) => return Err(err),
                },
                "browser_intro_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_browser_intro_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default browser_intro_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "welcome_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_welcome_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default welcome_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "beta_intro_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => legacy_beta_intro_seen = v,
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default beta_intro_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "beta_intro_revision" => {
                    beta_intro_revision = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                }
                "notice_accepted" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_notice_accepted = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default notice_accepted"))
                    }
                    Err(err) => return Err(err),
                },
                "start_at_login" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_start_at_login = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default start_at_login"))
                    }
                    Err(err) => return Err(err),
                },
                "favorite_added" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_favorite_added = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default favorite_added"))
                    }
                    Err(err) => return Err(err),
                },
                "update_channel" => match std::str::from_utf8(val_bytes)
                    .ok()
                    .and_then(|v| crate::updates::Channel::parse(v.trim()))
                {
                    Some(v) => parsed_update_channel = Some(v),
                    None => warnings.push(format!(
                        "line {line_num}: unknown update_channel; using stable"
                    )),
                },
                "share_save_dir" => {
                    let trimmed_val = trim_ascii_bytes(val_bytes);
                    if !trimmed_val.is_empty() {
                        match std::str::from_utf8(trimmed_val)
                            .map_err(|_| "share_save_dir must be UTF-8")
                            .and_then(|v| Self::valid_abs_path(v).map(|_| PathBuf::from(v)))
                            .map_err(|message| ConfigError::Parse {
                                line: line_num,
                                message: message.into(),
                            }) {
                            Ok(v) => parsed_share_save_dir = Some(v),
                            Err(err) if lenient => {
                                warnings.push(format!("{err}; using default share_save_dir"))
                            }
                            Err(err) => return Err(err),
                        }
                    }
                }
                "focus_vault" => {
                    let v = trim_ascii_bytes(val_bytes);
                    if !v.is_empty() {
                        match std::str::from_utf8(v)
                            .ok()
                            .filter(|v| Self::valid_abs_path(v).is_ok())
                        {
                            Some(v) => parsed_focus_vault = Some(PathBuf::from(v)),
                            None => warnings.push(format!(
                                "line {line_num}: invalid focus_vault; keeping Focus notes in Sauron"
                            )),
                        }
                    }
                }
                "focus_sprint_min" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        parsed_focus_sprint_min = Some(crate::focus::clamp_sprint_min(v));
                    }
                }
                "focus_pomo_work_min" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        parsed_focus_pomo_work_min = Some(crate::focus::clamp_pomo_work_min(v));
                    }
                }
                "focus_pomo_break_min" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        parsed_focus_pomo_break_min = Some(crate::focus::clamp_pomo_break_min(v));
                    }
                }
                "share_hide_user" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_share_hide_user = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default share_hide_user"))
                    }
                    Err(err) => return Err(err),
                },
                "share_auto_accept" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_share_auto_accept = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default share_auto_accept"))
                    }
                    Err(err) => return Err(err),
                },
                "share_encrypt_vault" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_share_encrypt_vault = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default share_encrypt_vault"))
                    }
                    Err(err) => return Err(err),
                },
                k if k.starts_with("clock_") => {
                    if let Err(err) = clock.read(k, val_bytes, line_num) {
                        if !lenient {
                            return Err(err);
                        }
                        warnings.push(format!("{err}; ignoring {k}"));
                    }
                }
                "week_start" => {
                    if let Some(d) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(Self::parse_weekday)
                    {
                        parsed_week_start = Some(d);
                    } else if lenient {
                        warnings.push(format!(
                            "line {line_num}: invalid week_start; using default Monday"
                        ));
                    } else {
                        return Err(ConfigError::Parse {
                            line: line_num,
                            message: "invalid week_start".into(),
                        });
                    }
                }
                "logtime_setup_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_logtime_setup_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default logtime_setup_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "window_width" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        if v > 0 {
                            parsed_window_width = Some(v);
                        }
                    } else if lenient {
                        warnings.push(format!(
                            "line {line_num}: invalid window_width; using default"
                        ));
                    } else {
                        return Err(ConfigError::Parse {
                            line: line_num,
                            message: "invalid window_width".into(),
                        });
                    }
                }
                "window_height" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        if v > 0 {
                            parsed_window_height = Some(v);
                        }
                    } else if lenient {
                        warnings.push(format!(
                            "line {line_num}: invalid window_height; using default"
                        ));
                    } else {
                        return Err(ConfigError::Parse {
                            line: line_num,
                            message: "invalid window_height".into(),
                        });
                    }
                }
                "home_layout" => {
                    match std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(crate::home_layout::Layout::from_ini)
                    {
                        Some(l) => parsed_home_layout = Some(l),
                        // A layout from a newer Sauron, or a typo: the default
                        // Home is better than refusing the whole file.
                        None => warnings.push(format!(
                            "line {line_num}: invalid home_layout; using the default Home"
                        )),
                    }
                }
                // Names this Sauron doesn't know (a later version's pages)
                // are skipped, never an error.
                "sidebar_pins" => {
                    parsed_sidebar_pins = Some(crate::sidebar::pins_from_ini(
                        &String::from_utf8_lossy(val_bytes),
                    ))
                }
                "sidebar_collapsed" => {
                    parsed_sidebar_collapsed = Some(crate::sidebar::sections_from_ini(
                        &String::from_utf8_lossy(val_bytes),
                    ))
                }
                "sidebar_icons" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_sidebar_icons = Some(v),
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                "glass" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_glass = Some(v),
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                // Out of range or unreadable: the default, quietly.
                "glass_strength" => {
                    parsed_glass_strength = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u8>().ok())
                        .map(|v| v.min(100));
                }
                "sidebar_seen" => {
                    parsed_sidebar_seen = Some(
                        String::from_utf8_lossy(val_bytes)
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    )
                }
                "eye_dim_enabled" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_eye_dim_enabled = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default eye_dim_enabled"))
                    }
                    Err(err) => return Err(err),
                },
                "eye_dim_level" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u8>().ok())
                    {
                        parsed_eye_dim_level = Some(v.min(100));
                    }
                }
                "eye_tint" => {
                    parsed_eye_tint = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(crate::eye_comfort::EyeTint::from_name);
                }
                "eye_tint_strength" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u8>().ok())
                    {
                        parsed_eye_tint_strength = Some(v.min(100));
                    }
                }
                "eye_reminder_enabled" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_eye_reminder_enabled = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default eye_reminder_enabled"))
                    }
                    Err(err) => return Err(err),
                },
                "eye_interval_mins" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u16>().ok())
                    {
                        parsed_eye_interval_mins = Some(crate::eye_comfort::normalize_interval(v));
                    }
                }
                "watch_processes" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_processes = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default watch_processes"))
                    }
                    Err(err) => return Err(err),
                },
                "device_alerts" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_device_alerts = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default device_alerts"))
                    }
                    Err(err) => return Err(err),
                },
                "screenshot_alerts" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_screenshot_alerts = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default screenshot_alerts"))
                    }
                    Err(err) => return Err(err),
                },
                "vnc_log" => match std::str::from_utf8(trim_ascii_bytes(val_bytes))
                    .map_err(|_| "vnc_log must be UTF-8")
                    .and_then(|v| Self::valid_vnc_log(v).map(|_| PathBuf::from(v)))
                    .map_err(|message| ConfigError::Parse {
                        line: line_num,
                        message: message.into(),
                    }) {
                    Ok(v) => parsed_vnc_log = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default vnc_log")),
                    Err(err) => return Err(err),
                },
                "auto_alert_modal" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_auto_alert_modal = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default auto_alert_modal"))
                    }
                    Err(err) => return Err(err),
                },
                "encrypt_dirs" => match parse_encrypt_dirs(val_bytes, line_num) {
                    Ok(v) => parsed_encrypt_dirs = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default encrypt_dirs"))
                    }
                    Err(err) => return Err(err),
                },
                _ => {
                    // Legacy or unknown keys are tolerated and ignored.
                }
            }
        }

        let mut cfg = Self::default();
        if let Some(preset) = parsed_preset {
            if preset != SecurityPreset::Custom {
                cfg.apply_preset(preset);
            }
        }
        cfg.monitoring = monitoring;
        cfg.watch_sessions = watch_sessions;
        cfg.custom_ports = custom_ports;
        if let Some(theme) = parsed_theme {
            cfg.theme = theme;
        }
        if let Some(accent) = parsed_accent {
            cfg.accent = accent;
        }
        // Before version 2 the Normal and Relaxed presets left SSH off, and
        // every file saved that switch. In such a file a preset other than
        // Custom decides it, so SSH turns on.
        let preset_decides =
            settings_version < 2 && parsed_preset.is_some_and(|p| p != SecurityPreset::Custom);
        if let Some(v) = parsed_watch_vnc.filter(|_| !preset_decides) {
            cfg.watch_vnc = v;
        }
        if let Some(v) = parsed_watch_ssh.filter(|_| !preset_decides) {
            cfg.watch_ssh = v;
        }
        if let Some(v) = parsed_allow_github_ssh {
            cfg.allow_github_ssh = v;
        }
        if let Some(v) = parsed_allow_crc_telemetry {
            cfg.allow_crc_telemetry = v;
        }
        if let Some(v) = parsed_allow_bocal {
            cfg.allow_bocal = v;
        }
        cfg.ignored_hosts = ignored_hosts;
        if let Some(v) = parsed_auto_alert_modal {
            cfg.auto_alert_modal = v;
        }
        if let Some(v) = parsed_watch_tools.filter(|_| !preset_decides) {
            cfg.watch_tools = v;
        }
        if let Some(v) = parsed_watch_processes {
            cfg.watch_processes = v;
        }
        if let Some(v) = parsed_screenshot_alerts {
            cfg.screenshot_alerts = v;
        }
        if let Some(v) = parsed_device_alerts {
            cfg.device_alerts = v;
        }
        if let Some(v) = parsed_browser_intro_seen {
            cfg.browser_intro_seen = v;
        }
        if let Some(v) = parsed_welcome_seen {
            cfg.welcome_seen = v;
        }
        cfg.beta_intro_revision = beta_intro_revision.unwrap_or(u32::from(legacy_beta_intro_seen));
        if let Some(v) = parsed_notice_accepted {
            cfg.notice_accepted = v;
        }
        if let Some(v) = parsed_start_at_login {
            cfg.start_at_login = v;
        }
        if let Some(v) = parsed_favorite_added {
            cfg.favorite_added = v;
        }
        // Version 4 resets every previous channel preference to Stable (Beta).
        // Later explicit choices are saved with the new settings version.
        let channel_migrated =
            settings_version < 4 && parsed_update_channel == Some(crate::updates::Channel::Dev);
        if let Some(v) = parsed_update_channel.filter(|_| settings_version >= 4) {
            cfg.update_channel = v;
        }
        if let Some(v) = parsed_focus_vault {
            cfg.focus_vault = Some(v);
        }
        if let Some(v) = parsed_focus_sprint_min {
            cfg.focus_sprint_min = v;
        }
        if let Some(v) = parsed_focus_pomo_work_min {
            cfg.focus_pomo_work_min = v;
        }
        if let Some(v) = parsed_focus_pomo_break_min {
            cfg.focus_pomo_break_min = v;
        }
        if let Some(v) = parsed_share_save_dir {
            cfg.share_save_dir = Some(v);
        }
        if let Some(v) = parsed_share_hide_user {
            cfg.share_hide_user = v;
        }
        if let Some(v) = parsed_share_auto_accept {
            cfg.share_auto_accept = v;
        }
        if let Some(v) = parsed_share_encrypt_vault {
            cfg.share_encrypt_vault = v;
        }
        cfg.desktop_clock = clock;
        if let Some(v) = parsed_week_start {
            cfg.week_start = v;
        }
        if let Some(v) = parsed_logtime_setup_seen {
            cfg.logtime_setup_seen = v;
        }
        if let Some(w) = parsed_window_width {
            cfg.ui.window_width = w;
        }
        if let Some(h) = parsed_window_height {
            cfg.ui.window_height = h;
        }
        if let Some(l) = parsed_home_layout {
            cfg.ui.home = Some(l);
        }
        if let Some(pins) = parsed_sidebar_pins {
            cfg.ui.sidebar_pins = Some(pins);
        }
        if let Some(sections) = parsed_sidebar_collapsed {
            cfg.ui.sidebar_collapsed = sections;
        }
        if let Some(v) = parsed_sidebar_icons {
            cfg.ui.sidebar_icons = v;
        }
        if let Some(v) = parsed_glass {
            cfg.ui.glass = v;
        }
        if let Some(v) = parsed_glass_strength {
            cfg.ui.glass_strength = v;
        }
        if let Some(seen) = parsed_sidebar_seen {
            cfg.ui.sidebar_seen = seen;
        }
        let (cw, ch) = cfg.ui.clamped_window_size();
        cfg.ui.window_width = cw as u32;
        cfg.ui.window_height = ch as u32;
        if let Some(v) = parsed_eye_dim_enabled {
            cfg.eye_comfort.dim_enabled = v;
        }
        if let Some(v) = parsed_eye_dim_level {
            cfg.eye_comfort.dim_level = v;
        }
        if let Some(v) = parsed_eye_tint {
            cfg.eye_comfort.tint = v;
        }
        if let Some(v) = parsed_eye_tint_strength {
            cfg.eye_comfort.tint_strength = v;
        }
        if let Some(v) = parsed_eye_reminder_enabled {
            cfg.eye_comfort.reminder_enabled = v;
        }
        if let Some(v) = parsed_eye_interval_mins {
            cfg.eye_comfort.interval_mins = v;
        }
        cfg.eye_comfort.normalize();
        if let Some(v) = parsed_vnc_log {
            cfg.vnc_log = v;
        }
        if let Some(dirs) = parsed_encrypt_dirs {
            cfg.encrypt_dirs = dirs;
        }
        cfg.sync_preset_from_toggles();
        Ok((cfg, warnings, channel_migrated))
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

    pub fn valid_port_label(label: &str) -> bool {
        !label.trim().is_empty() && label.len() <= 128 && !label.chars().any(char::is_control)
    }

    /// Parse an IP address (`10.23.1.3`) or CIDR subnet (`10.23.1.0/24`).
    pub fn parse_ip_or_cidr(s: &str) -> Option<(std::net::IpAddr, u8)> {
        let s = s.trim();
        if s.is_empty() || s.len() > 64 || s.chars().any(char::is_control) {
            return None;
        }
        if let Some((addr_str, prefix_str)) = s.split_once('/') {
            let ip: std::net::IpAddr = addr_str.trim().parse().ok()?;
            let prefix: u8 = prefix_str.trim().parse().ok()?;
            let max = match ip {
                std::net::IpAddr::V4(_) => 32,
                std::net::IpAddr::V6(_) => 128,
            };
            (prefix <= max).then_some((ip, prefix))
        } else {
            let ip: std::net::IpAddr = s.parse().ok()?;
            let prefix = match ip {
                std::net::IpAddr::V4(_) => 32,
                std::net::IpAddr::V6(_) => 128,
            };
            Some((ip, prefix))
        }
    }

    /// Normalize a valid IP or CIDR target into its canonical string form.
    pub fn normalize_ignore_target(s: &str) -> Option<String> {
        let (ip, prefix) = Self::parse_ip_or_cidr(s)?;
        match ip {
            std::net::IpAddr::V4(v4) if prefix == 32 => Some(v4.to_string()),
            std::net::IpAddr::V4(v4) => Some(format!("{v4}/{prefix}")),
            std::net::IpAddr::V6(v6) if prefix == 128 => Some(v6.to_string()),
            std::net::IpAddr::V6(v6) => Some(format!("{v6}/{prefix}")),
        }
    }

    /// True if `ip` matches an IP or CIDR target string (handles IPv4-mapped IPv6).
    pub fn ip_matches_target(ip: std::net::IpAddr, target: &str) -> bool {
        let Some((net, prefix)) = Self::parse_ip_or_cidr(target) else {
            return false;
        };
        let norm = |addr: std::net::IpAddr| match addr {
            std::net::IpAddr::V4(v4) => std::net::IpAddr::V4(v4),
            std::net::IpAddr::V6(v6) => v6
                .to_ipv4_mapped()
                .map(std::net::IpAddr::V4)
                .unwrap_or(std::net::IpAddr::V6(v6)),
        };
        // An IPv4-mapped rule (`::ffff:10.0.0.0/104`) counts its prefix over
        // 128 bits; once compared as IPv4 only the last 32 of them apply.
        let (net_v4, prefix) = match net {
            std::net::IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some() => {
                if prefix < 96 {
                    // Wider than the whole mapped range: compare as IPv6.
                    let to_v6 = |a: std::net::IpAddr| match a {
                        std::net::IpAddr::V4(v4) => v4.to_ipv6_mapped(),
                        std::net::IpAddr::V6(v6) => v6,
                    };
                    let mask = if prefix == 0 {
                        0
                    } else {
                        u128::MAX << (128 - u32::from(prefix))
                    };
                    return (u128::from(to_v6(ip)) & mask) == (u128::from(v6) & mask);
                }
                (norm(net), prefix - 96)
            }
            _ => (norm(net), prefix),
        };
        match (norm(ip), net_v4) {
            (std::net::IpAddr::V4(_), std::net::IpAddr::V4(_)) if prefix > 32 => false,
            (std::net::IpAddr::V4(a), std::net::IpAddr::V4(b)) => {
                if prefix == 0 {
                    true
                } else {
                    let mask = u32::MAX << (32 - prefix);
                    (u32::from(a) & mask) == (u32::from(b) & mask)
                }
            }
            (std::net::IpAddr::V6(a), std::net::IpAddr::V6(b)) => {
                if prefix == 0 {
                    true
                } else {
                    let mask = u128::MAX << (128 - prefix);
                    (u128::from(a) & mask) == (u128::from(b) & mask)
                }
            }
            _ => false,
        }
    }

    /// Campus Bocal management subnet (`10.23.0.0/16`).
    pub const BOCAL_SUBNET: &'static str = "10.23.0.0/16";

    /// True if `ip` belongs to the campus Bocal subnet (`10.23.0.0/16`).
    pub fn is_bocal_ip(ip: std::net::IpAddr) -> bool {
        Self::ip_matches_target(ip, Self::BOCAL_SUBNET)
    }

    /// Return the ignore rule label if `ip` matches any entry in `ignored_hosts`.
    pub fn matching_ignore_label(&self, ip: std::net::IpAddr) -> Option<String> {
        self.ignored_hosts.iter().find_map(|(target, label)| {
            Self::ip_matches_target(ip, target).then(|| {
                if label.trim().is_empty() {
                    target.clone()
                } else {
                    label.clone()
                }
            })
        })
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

    fn serialize_ini_bytes(&self) -> Result<Vec<u8>, ConfigError> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(b"[Settings]\n");
        out.extend_from_slice(format!("settings_version={SETTINGS_VERSION}\n").as_bytes());
        out.extend_from_slice(format!("preset={}\n", self.preset.as_ini_str()).as_bytes());
        out.extend_from_slice(format!("theme={}\n", self.theme.as_ini_str()).as_bytes());
        out.extend_from_slice(format!("accent={}\n", self.accent.as_ini_str()).as_bytes());
        out.extend_from_slice(format!("monitoring={}\n", self.monitoring).as_bytes());
        out.extend_from_slice(format!("watch_sessions={}\n", self.watch_sessions).as_bytes());
        for (port, label) in &self.custom_ports {
            if *port == 0 || !Self::valid_port_label(label) {
                return Err(ConfigError::Parse {
                    line: 0,
                    message: "invalid custom port rule".into(),
                });
            }
            out.extend_from_slice(format!("port_rule={port} {label}\n").as_bytes());
        }
        out.extend_from_slice(format!("watch_vnc={}\n", self.watch_vnc).as_bytes());
        out.extend_from_slice(format!("watch_ssh={}\n", self.watch_ssh).as_bytes());
        out.extend_from_slice(format!("allow_github_ssh={}\n", self.allow_github_ssh).as_bytes());
        out.extend_from_slice(
            format!("allow_crc_telemetry={}\n", self.allow_crc_telemetry).as_bytes(),
        );
        out.extend_from_slice(format!("allow_bocal={}\n", self.allow_bocal).as_bytes());
        for (target, label) in &self.ignored_hosts {
            let Some(norm) = Self::normalize_ignore_target(target) else {
                return Err(ConfigError::Parse {
                    line: 0,
                    message: "invalid ignore rule".into(),
                });
            };
            if !Self::valid_port_label(label) {
                return Err(ConfigError::Parse {
                    line: 0,
                    message: "invalid ignore rule".into(),
                });
            }
            out.extend_from_slice(format!("ignore_rule={norm} {label}\n").as_bytes());
        }
        out.extend_from_slice(format!("watch_tools={}\n", self.watch_tools).as_bytes());
        out.extend_from_slice(format!("watch_processes={}\n", self.watch_processes).as_bytes());
        out.extend_from_slice(format!("screenshot_alerts={}\n", self.screenshot_alerts).as_bytes());
        out.extend_from_slice(format!("device_alerts={}\n", self.device_alerts).as_bytes());
        out.extend_from_slice(
            format!("browser_intro_seen={}\n", self.browser_intro_seen).as_bytes(),
        );
        out.extend_from_slice(format!("welcome_seen={}\n", self.welcome_seen).as_bytes());
        out.extend_from_slice(
            format!("beta_intro_seen={}\n", self.beta_intro_revision > 0).as_bytes(),
        );
        out.extend_from_slice(
            format!("beta_intro_revision={}\n", self.beta_intro_revision).as_bytes(),
        );
        out.extend_from_slice(format!("notice_accepted={}\n", self.notice_accepted).as_bytes());
        out.extend_from_slice(format!("start_at_login={}\n", self.start_at_login).as_bytes());
        out.extend_from_slice(format!("favorite_added={}\n", self.favorite_added).as_bytes());
        out.extend_from_slice(
            format!("update_channel={}\n", self.update_channel.name()).as_bytes(),
        );
        if let Some(dir) = &self.share_save_dir {
            let s = dir
                .to_str()
                .filter(|v| Self::valid_abs_path(v).is_ok())
                .ok_or_else(|| {
                    ConfigError::InvalidPath(
                        "share_save_dir must be an absolute path on one line".into(),
                    )
                })?;
            out.extend_from_slice(format!("share_save_dir={s}\n").as_bytes());
        }
        if let Some(s) = self
            .focus_vault
            .as_ref()
            .and_then(|v| v.to_str())
            .filter(|v| Self::valid_abs_path(v).is_ok())
        {
            out.extend_from_slice(format!("focus_vault={s}\n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "focus_sprint_min={}\n",
                crate::focus::clamp_sprint_min(self.focus_sprint_min)
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "focus_pomo_work_min={}\n",
                crate::focus::clamp_pomo_work_min(self.focus_pomo_work_min)
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "focus_pomo_break_min={}\n",
                crate::focus::clamp_pomo_break_min(self.focus_pomo_break_min)
            )
            .as_bytes(),
        );
        out.extend_from_slice(format!("share_hide_user={}\n", self.share_hide_user).as_bytes());
        out.extend_from_slice(format!("share_auto_accept={}\n", self.share_auto_accept).as_bytes());
        out.extend_from_slice(
            format!("share_encrypt_vault={}\n", self.share_encrypt_vault).as_bytes(),
        );
        out.extend_from_slice(
            format!("week_start={}\n", Self::weekday_ini_str(self.week_start)).as_bytes(),
        );
        out.extend_from_slice(
            format!("logtime_setup_seen={}\n", self.logtime_setup_seen).as_bytes(),
        );
        self.desktop_clock.write(&mut out);
        let (win_w, win_h) = self.ui.clamped_window_size();
        out.extend_from_slice(format!("window_width={}\n", win_w as u32).as_bytes());
        out.extend_from_slice(format!("window_height={}\n", win_h as u32).as_bytes());
        if let Some(home) = &self.ui.home {
            out.extend_from_slice(format!("home_layout={}\n", home.to_ini()).as_bytes());
        }
        if let Some(pins) = &self.ui.sidebar_pins {
            out.extend_from_slice(
                format!("sidebar_pins={}\n", crate::sidebar::pins_to_ini(pins)).as_bytes(),
            );
        }
        if !self.ui.sidebar_collapsed.is_empty() {
            out.extend_from_slice(
                format!(
                    "sidebar_collapsed={}\n",
                    crate::sidebar::sections_to_ini(&self.ui.sidebar_collapsed)
                )
                .as_bytes(),
            );
        }
        if self.ui.sidebar_icons {
            out.extend_from_slice(b"sidebar_icons=true\n");
        }
        if !self.ui.glass {
            out.extend_from_slice(b"glass=false\n");
        }
        if self.ui.glass_strength != crate::config::DEFAULT_GLASS_STRENGTH {
            out.extend_from_slice(
                format!("glass_strength={}\n", self.ui.glass_strength.min(100)).as_bytes(),
            );
        }
        if !self.ui.sidebar_seen.is_empty() {
            out.extend_from_slice(
                format!("sidebar_seen={}\n", self.ui.sidebar_seen.join(",")).as_bytes(),
            );
        }
        out.extend_from_slice(
            format!("eye_dim_enabled={}\n", self.eye_comfort.dim_enabled).as_bytes(),
        );
        out.extend_from_slice(
            format!("eye_dim_level={}\n", self.eye_comfort.dim_level.min(100)).as_bytes(),
        );
        out.extend_from_slice(
            format!("eye_tint={}\n", self.eye_comfort.tint.as_ini_str()).as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "eye_tint_strength={}\n",
                self.eye_comfort.tint_strength.min(100)
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "eye_reminder_enabled={}\n",
                self.eye_comfort.reminder_enabled
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "eye_interval_mins={}\n",
                crate::eye_comfort::normalize_interval(self.eye_comfort.interval_mins)
            )
            .as_bytes(),
        );
        let log = self
            .vnc_log
            .to_str()
            .filter(|v| Self::valid_vnc_log(v).is_ok())
            .ok_or_else(|| {
                ConfigError::InvalidPath("vnc_log must be an absolute path on one line".into())
            })?;
        out.extend_from_slice(format!("vnc_log={log}\n").as_bytes());
        out.extend_from_slice(format!("auto_alert_modal={}\n", self.auto_alert_modal).as_bytes());
        out.extend_from_slice(b"encrypt_dirs=");

        let mut first = true;
        for dir in &self.encrypt_dirs {
            let bytes = dir.as_os_str().as_bytes();
            if bytes.is_empty() {
                continue;
            }
            if bytes
                .iter()
                .any(|&b| b == b'\0' || b == b'\n' || b == b'\r')
            {
                return Err(ConfigError::InvalidPath(
                    "encrypt_dirs entry contains forbidden control character (\\0, \\n, or \\r)"
                        .to_string(),
                ));
            }
            if !first {
                out.push(b';');
            }
            first = false;
            for &b in bytes {
                match b {
                    b'\\' => out.extend_from_slice(b"\\\\"),
                    b';' => out.extend_from_slice(b"\\;"),
                    _ => out.push(b),
                }
            }
        }
        out.push(b'\n');
        Ok(out)
    }
}
