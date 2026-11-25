use std::ffi::OsString;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub home_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub vault_dir: PathBuf,
    pub settings_file: PathBuf,
    pub audit_log: PathBuf,
    pub manifest_file: PathBuf,
    /// Face-unlock environment, models and profile.
    pub face_dir: PathBuf,
    /// This computer's own disk (`/goinfre/<user>` on 42 posts), for
    /// unencrypted backups and copies that don't fit in the home folder.
    pub local_disk: PathBuf,
}

/// Folder names used before the BeauCold rename, moved on first start.
const LEGACY_CONFIG: &str = ".config/screenguard";
const LEGACY_DATA: &str = ".local/share/screenguard";
const LEGACY_FACE: &str = ".local/share/screenguard-face";

impl AppPaths {
    pub fn from_home(home: PathBuf) -> Self {
        Self::with_dirs(
            home.clone(),
            home.join(".config").join("beaucold"),
            home.join(".local").join("share").join("beaucold"),
            home.join(".local").join("share").join("beaucold-face"),
        )
    }

    fn with_dirs(home: PathBuf, config_dir: PathBuf, data_dir: PathBuf, face_dir: PathBuf) -> Self {
        let vault_dir = data_dir.join("vault");
        let user = home.file_name().map(PathBuf::from).unwrap_or_default();
        Self {
            local_disk: Path::new("/goinfre").join(user),
            home_dir: home,
            settings_file: config_dir.join("settings.ini"),
            audit_log: data_dir.join("audit.log"),
            manifest_file: vault_dir.join("manifest.ini"),
            config_dir,
            data_dir,
            vault_dir,
            face_dir,
        }
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        let Some(home_os) = std::env::var_os("HOME") else {
            return Err(ConfigError::MissingHome);
        };
        if home_os.is_empty() {
            return Err(ConfigError::MissingHome);
        }
        let home = PathBuf::from(home_os);
        if !home.is_absolute() {
            return Err(ConfigError::InvalidHome(home));
        }
        Ok(Self::from_home(home))
    }

    /// Move ScreenGuard-era folders to their BeauCold names.
    ///
    /// Each folder is renamed within its own parent, so inodes, permissions and
    /// the vault's recorded identities are unchanged. While an encrypted folder
    /// is unlocked the move is postponed and this run keeps the old folders.
    /// Returns the paths to use and messages for the user.
    pub fn migrate_legacy(self) -> (Self, Vec<String>) {
        let mounts = fs::read_to_string("/proc/self/mountinfo").ok();
        self.migrate_with(mounts.as_deref())
    }

    fn migrate_with(self, mountinfo: Option<&str>) -> (Self, Vec<String>) {
        let mut notes = Vec::new();
        // Unknown mount state counts as busy: never move storage that may be in use.
        let busy = mountinfo.is_none_or(vault_mounted);
        let home = self.home_dir.clone();
        let mut pick = |legacy: &str, new: PathBuf| -> PathBuf {
            let old = home.join(legacy);
            let old_is_dir = fs::symlink_metadata(&old)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            if !old_is_dir {
                return new;
            }
            if fs::symlink_metadata(&new).is_ok() {
                notes.push(format!(
                    "Old ScreenGuard folder left in place: {}. BeauCold uses {}.",
                    old.display(),
                    new.display()
                ));
                return new;
            }
            if busy {
                notes.push(format!(
                    "Encrypted folders are unlocked, so {} keeps its old name until a later start.",
                    old.display()
                ));
                return old;
            }
            match fs::rename(&old, &new) {
                Ok(()) => {
                    notes.push(format!("Moved {} to {}.", old.display(), new.display()));
                    new
                }
                Err(e) => {
                    notes.push(format!(
                        "Could not move {} ({e}); using it for now.",
                        old.display()
                    ));
                    old
                }
            }
        };
        let config_dir = pick(LEGACY_CONFIG, self.config_dir);
        let data_dir = pick(LEGACY_DATA, self.data_dir);
        let face_dir = pick(LEGACY_FACE, self.face_dir);
        (Self::with_dirs(home, config_dir, data_dir, face_dir), notes)
    }
}

/// True when any BeauCold gocryptfs view (tagged `sg-…`) is mounted.
fn vault_mounted(mountinfo: &str) -> bool {
    mountinfo.lines().any(|line| {
        let Some((_, tail)) = line.split_once(" - ") else {
            return false;
        };
        let mut fields = tail.split_whitespace();
        fields.next() == Some("fuse.gocryptfs")
            && fields
                .next()
                .is_some_and(|source| source.starts_with("sg-"))
    })
}

pub const DEFAULT_VNC_LOG: &str = "/var/log/x11vnc.log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    fn as_ini_str(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
    }
}

/// The colour of buttons, selections and highlights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Clay,
    Blue,
    Green,
    Purple,
    Pink,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 6] = [
        Accent::Clay,
        Accent::Blue,
        Accent::Green,
        Accent::Purple,
        Accent::Pink,
        Accent::Graphite,
    ];

    pub fn as_ini_str(self) -> &'static str {
        match self {
            Accent::Clay => "clay",
            Accent::Blue => "blue",
            Accent::Green => "green",
            Accent::Purple => "purple",
            Accent::Pink => "pink",
            Accent::Graphite => "graphite",
        }
    }

    /// The accent with this name; unknown names are `None`.
    pub fn from_name(name: &str) -> Option<Accent> {
        Accent::ALL
            .into_iter()
            .find(|a| a.as_ini_str() == name.trim().to_lowercase())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SecurityPreset {
    Relaxed,
    #[default]
    Normal,
    Strict,
    Custom,
}

impl SecurityPreset {
    fn as_ini_str(self) -> &'static str {
        match self {
            SecurityPreset::Relaxed => "relaxed",
            SecurityPreset::Normal => "normal",
            SecurityPreset::Strict => "strict",
            SecurityPreset::Custom => "custom",
        }
    }
}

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
    pub watch_rdp: bool,
    /// Classroom and remote-support tools (Veyon, Epoptes, NoMachine, TeamViewer, AnyDesk, RustDesk).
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
    pub encrypt_dirs: Vec<PathBuf>,
}

/// The settings file format; see `parse_ini_bytes_inner` for what changed.
const SETTINGS_VERSION: u32 = 2;

impl Default for Config {
    fn default() -> Self {
        Self {
            preset: SecurityPreset::Normal,
            theme: ThemeMode::System,
            accent: Accent::Clay,
            monitoring: true,
            watch_sessions: true,
            custom_ports: Default::default(),
            watch_vnc: true,
            watch_ssh: true,
            allow_github_ssh: true,
            watch_rdp: true,
            watch_tools: true,
            watch_processes: true,
            screenshot_alerts: true,
            device_alerts: true,
            vnc_log: PathBuf::from(DEFAULT_VNC_LOG),
            auto_alert_modal: true,
            browser_intro_seen: false,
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
            // Every preset watches every connection (SSH, VNC, RDP, remote
            // tools); they differ in how loudly BeauCold tells you.
            SecurityPreset::Relaxed => {
                self.watch_vnc = true;
                self.watch_ssh = true;
                self.watch_rdp = true;
                self.auto_alert_modal = false;
                self.watch_tools = true;
                self.watch_processes = true;
            }
            SecurityPreset::Normal => {
                self.watch_vnc = true;
                self.watch_ssh = true;
                self.watch_rdp = true;
                self.auto_alert_modal = true;
                self.watch_tools = true;
                self.watch_processes = true;
            }
            SecurityPreset::Strict => {
                self.watch_vnc = true;
                self.watch_ssh = true;
                self.watch_rdp = true;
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
            self.watch_rdp,
            self.auto_alert_modal,
            self.watch_tools && self.watch_processes,
        ) {
            (true, true, true, false, true) => SecurityPreset::Relaxed,
            // Normal and Strict watch the same things: keep whichever it was.
            (true, true, true, true, true) if self.preset == SecurityPreset::Strict => {
                SecurityPreset::Strict
            }
            (true, true, true, true, true) => SecurityPreset::Normal,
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
        match read_ini_bytes(paths)? {
            Some(raw) => Self::parse_ini_bytes_inner(&raw, true),
            None => Ok((Self::default(), Vec::new())),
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
        Self::parse_ini_bytes_inner(raw, false).map(|(cfg, _)| cfg)
    }

    fn parse_ini_bytes_inner(
        raw: &[u8],
        lenient: bool,
    ) -> Result<(Self, Vec<String>), ConfigError> {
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
        let mut parsed_watch_rdp: Option<bool> = None;
        let mut parsed_auto_alert_modal: Option<bool> = None;
        let mut parsed_watch_tools: Option<bool> = None;
        let mut parsed_watch_processes: Option<bool> = None;
        let mut parsed_screenshot_alerts: Option<bool> = None;
        let mut parsed_device_alerts: Option<bool> = None;
        let mut parsed_browser_intro_seen: Option<bool> = None;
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
                "watch_rdp" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_rdp = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default watch_rdp")),
                    Err(err) => return Err(err),
                },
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
        // Before version 2 the Normal and Relaxed presets left SSH and RDP
        // off, and every file saved those switches. In such a file a preset
        // other than Custom decides them, so SSH and RDP turn on.
        let preset_decides = settings_version < SETTINGS_VERSION
            && parsed_preset.is_some_and(|p| p != SecurityPreset::Custom);
        if let Some(v) = parsed_watch_vnc.filter(|_| !preset_decides) {
            cfg.watch_vnc = v;
        }
        if let Some(v) = parsed_watch_ssh.filter(|_| !preset_decides) {
            cfg.watch_ssh = v;
        }
        if let Some(v) = parsed_allow_github_ssh {
            cfg.allow_github_ssh = v;
        }
        if let Some(v) = parsed_watch_rdp.filter(|_| !preset_decides) {
            cfg.watch_rdp = v;
        }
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
        if let Some(v) = parsed_vnc_log {
            cfg.vnc_log = v;
        }
        if let Some(dirs) = parsed_encrypt_dirs {
            cfg.encrypt_dirs = dirs;
        }
        cfg.sync_preset_from_toggles();
        Ok((cfg, warnings))
    }

    /// The x11vnc log must be an absolute, single-line path.
    pub fn valid_vnc_log(path: &str) -> Result<(), &'static str> {
        if !path.starts_with('/')
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || path.trim() != path
        {
            return Err("vnc_log must be an absolute path on one line");
        }
        Ok(())
    }

    pub fn valid_port_label(label: &str) -> bool {
        !label.trim().is_empty() && label.len() <= 128 && !label.chars().any(char::is_control)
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
        out.extend_from_slice(format!("watch_rdp={}\n", self.watch_rdp).as_bytes());
        out.extend_from_slice(format!("watch_tools={}\n", self.watch_tools).as_bytes());
        out.extend_from_slice(format!("watch_processes={}\n", self.watch_processes).as_bytes());
        out.extend_from_slice(format!("screenshot_alerts={}\n", self.screenshot_alerts).as_bytes());
        out.extend_from_slice(format!("device_alerts={}\n", self.device_alerts).as_bytes());
        out.extend_from_slice(
            format!("browser_intro_seen={}\n", self.browser_intro_seen).as_bytes(),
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

fn read_ini_bytes(paths: &AppPaths) -> Result<Option<Vec<u8>>, ConfigError> {
    if let Ok(rel) = paths.config_dir.strip_prefix(&paths.home_dir) {
        let mut cur = paths.home_dir.clone();
        for comp in rel.components() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(ConfigError::SymlinkDetected(cur));
                    }
                    if !meta.is_dir() {
                        return Err(ConfigError::NotADirectory(cur));
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
                Err(err) => {
                    return Err(ConfigError::Io {
                        path: cur,
                        source: err,
                    });
                }
            }
        }
    } else {
        match fs::symlink_metadata(&paths.config_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ConfigError::SymlinkDetected(paths.config_dir.clone()));
                }
                if !meta.is_dir() {
                    return Err(ConfigError::NotADirectory(paths.config_dir.clone()));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(ConfigError::Io {
                    path: paths.config_dir.clone(),
                    source: err,
                });
            }
        }
    }

    match fs::symlink_metadata(&paths.settings_file) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ConfigError::SymlinkDetected(paths.settings_file.clone()));
            }
            if !meta.is_file() {
                return Err(ConfigError::NotARegularFile(paths.settings_file.clone()));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(ConfigError::Io {
                path: paths.settings_file.clone(),
                source: err,
            });
        }
    }

    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&paths.settings_file)
        .map_err(|err| map_open_err(&paths.settings_file, err))?;

    let meta = file.metadata().map_err(|err| ConfigError::Io {
        path: paths.settings_file.clone(),
        source: err,
    })?;
    if !meta.file_type().is_file() {
        return Err(ConfigError::NotARegularFile(paths.settings_file.clone()));
    }

    let mut raw = Vec::new();
    file.read_to_end(&mut raw).map_err(|err| ConfigError::Io {
        path: paths.settings_file.clone(),
        source: err,
    })?;

    Ok(Some(raw))
}

fn ensure_secure_config_dir(paths: &AppPaths) -> Result<fs::File, ConfigError> {
    let config_dir = &paths.config_dir;
    if let Ok(rel) = config_dir.strip_prefix(&paths.home_dir) {
        let mut cur = paths.home_dir.clone();
        for comp in rel.components() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(ConfigError::SymlinkDetected(cur));
                    }
                    if !meta.is_dir() {
                        return Err(ConfigError::NotADirectory(cur));
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    match DirBuilder::new().mode(0o700).create(&cur) {
                        Ok(()) => {}
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                            let meta =
                                fs::symlink_metadata(&cur).map_err(|meta_err| ConfigError::Io {
                                    path: cur.clone(),
                                    source: meta_err,
                                })?;
                            if meta.file_type().is_symlink() {
                                return Err(ConfigError::SymlinkDetected(cur));
                            }
                            if !meta.is_dir() {
                                return Err(ConfigError::NotADirectory(cur));
                            }
                        }
                        Err(e) => {
                            return Err(ConfigError::Io {
                                path: cur,
                                source: e,
                            });
                        }
                    }
                }
                Err(err) => {
                    return Err(ConfigError::Io {
                        path: cur,
                        source: err,
                    });
                }
            }
        }
    } else {
        match fs::symlink_metadata(config_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ConfigError::SymlinkDetected(config_dir.clone()));
                }
                if !meta.is_dir() {
                    return Err(ConfigError::NotADirectory(config_dir.clone()));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if let Some(parent) = config_dir.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent).map_err(|e| ConfigError::Io {
                            path: parent.to_path_buf(),
                            source: e,
                        })?;
                    }
                }
                match DirBuilder::new().mode(0o700).create(config_dir) {
                    Ok(()) => {}
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(config_dir).map_err(|meta_err| {
                            ConfigError::Io {
                                path: config_dir.clone(),
                                source: meta_err,
                            }
                        })?;
                        if meta.file_type().is_symlink() {
                            return Err(ConfigError::SymlinkDetected(config_dir.clone()));
                        }
                        if !meta.is_dir() {
                            return Err(ConfigError::NotADirectory(config_dir.clone()));
                        }
                    }
                    Err(e) => {
                        return Err(ConfigError::Io {
                            path: config_dir.clone(),
                            source: e,
                        });
                    }
                }
            }
            Err(err) => {
                return Err(ConfigError::Io {
                    path: config_dir.clone(),
                    source: err,
                });
            }
        }
    }

    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(config_dir)
        .map_err(|err| map_open_err(config_dir, err))?;

    let meta = dir_file.metadata().map_err(|err| ConfigError::Io {
        path: config_dir.clone(),
        source: err,
    })?;
    if !meta.is_dir() {
        return Err(ConfigError::NotADirectory(config_dir.clone()));
    }
    if (meta.mode() & 0o777) != 0o700 {
        dir_file
            .set_permissions(Permissions::from_mode(0o700))
            .map_err(|err| ConfigError::Io {
                path: config_dir.clone(),
                source: err,
            })?;
    }

    Ok(dir_file)
}

fn map_open_err(path: &Path, err: io::Error) -> ConfigError {
    match err.raw_os_error() {
        Some(libc::ELOOP) => ConfigError::SymlinkDetected(path.to_path_buf()),
        Some(libc::ENOTDIR) => ConfigError::NotADirectory(path.to_path_buf()),
        _ => ConfigError::Io {
            path: path.to_path_buf(),
            source: err,
        },
    }
}

fn trim_ascii_bytes(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn parse_utf8_trimmed(val: &[u8], line: usize, key: &str) -> Result<String, ConfigError> {
    let trimmed = trim_ascii_bytes(val);
    let s = std::str::from_utf8(trimmed).map_err(|_| ConfigError::Parse {
        line,
        message: format!("non-UTF-8 value for '{key}'"),
    })?;
    Ok(s.to_ascii_lowercase())
}

fn parse_bool(val: &[u8], line: usize) -> Result<bool, ConfigError> {
    match parse_utf8_trimmed(val, line, "boolean")?.as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(ConfigError::Parse {
            line,
            message: format!("invalid boolean '{other}'"),
        }),
    }
}

fn parse_theme(val: &[u8], line: usize) -> Result<ThemeMode, ConfigError> {
    match parse_utf8_trimmed(val, line, "theme")?.as_str() {
        "system" => Ok(ThemeMode::System),
        "dark" | "yaru dark" | "yaru_dark" | "yaru-dark" | "default" => Ok(ThemeMode::Dark),
        "light" | "yaru light" | "yaru_light" | "yaru-light" => Ok(ThemeMode::Light),
        other => Err(ConfigError::Parse {
            line,
            message: format!("invalid theme '{other}'"),
        }),
    }
}

fn parse_preset(val: &[u8], line: usize) -> Result<SecurityPreset, ConfigError> {
    match parse_utf8_trimmed(val, line, "preset")?.as_str() {
        "relaxed" => Ok(SecurityPreset::Relaxed),
        "normal" => Ok(SecurityPreset::Normal),
        "strict" => Ok(SecurityPreset::Strict),
        "custom" => Ok(SecurityPreset::Custom),
        other => Err(ConfigError::Parse {
            line,
            message: format!("invalid preset '{other}'"),
        }),
    }
}

fn parse_encrypt_dirs(val: &[u8], line: usize) -> Result<Vec<PathBuf>, ConfigError> {
    let trimmed = trim_ascii_bytes(val);
    if trimmed
        .iter()
        .any(|&b| b == b'\0' || b == b'\r' || b == b'\n')
    {
        return Err(ConfigError::Parse {
            line,
            message: "control byte in encrypt_dirs".to_string(),
        });
    }

    let mut dirs = Vec::new();
    let mut seg = Vec::new();
    let mut escaped = false;

    for &b in trimmed {
        if escaped {
            match b {
                b'\\' => seg.push(b'\\'),
                b';' => seg.push(b';'),
                other => {
                    seg.push(b'\\');
                    seg.push(other);
                }
            }
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b';' {
            if !seg.is_empty() {
                dirs.push(PathBuf::from(OsString::from_vec(std::mem::take(&mut seg))));
            }
        } else {
            seg.push(b);
        }
    }

    if escaped {
        seg.push(b'\\');
    }
    if !seg.is_empty() {
        dirs.push(PathBuf::from(OsString::from_vec(seg)));
    }

    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_migrates_legacy_folders_unless_a_vault_is_mounted() {
        let tmp = UnitTempDir::new("migrate");
        let home = tmp.path.clone();
        for legacy in [LEGACY_CONFIG, LEGACY_DATA, LEGACY_FACE] {
            fs::create_dir_all(home.join(legacy)).unwrap();
            fs::write(home.join(legacy).join("marker"), legacy).unwrap();
        }
        let mounted = "40 30 0:50 / /home/u/Private rw - fuse.gocryptfs sg-abc rw\n";
        let (paths, notes) = AppPaths::from_home(home.clone()).migrate_with(Some(mounted));
        assert_eq!(paths.config_dir, home.join(LEGACY_CONFIG));
        assert_eq!(paths.vault_dir, home.join(LEGACY_DATA).join("vault"));
        assert_eq!(notes.len(), 3);
        let (unknown, _) = AppPaths::from_home(home.clone()).migrate_with(None);
        assert_eq!(unknown.data_dir, home.join(LEGACY_DATA));

        let (paths, notes) = AppPaths::from_home(home.clone()).migrate_with(Some(""));
        assert_eq!(paths, AppPaths::from_home(home.clone()));
        assert_eq!(notes.len(), 3);
        assert_eq!(
            fs::read_to_string(paths.data_dir.join("marker")).unwrap(),
            LEGACY_DATA
        );
        assert_eq!(
            fs::read_to_string(paths.face_dir.join("marker")).unwrap(),
            LEGACY_FACE
        );
        assert!(!home.join(LEGACY_CONFIG).exists());

        // Both present: keep the new folder and leave the old one alone.
        fs::create_dir_all(home.join(LEGACY_CONFIG)).unwrap();
        let (paths, notes) = AppPaths::from_home(home.clone()).migrate_with(Some(""));
        assert_eq!(paths.config_dir, home.join(".config/beaucold"));
        assert_eq!(notes.len(), 1);
    }
    use std::os::unix::fs::symlink;
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct UnitTempDir {
        path: PathBuf,
    }

    impl UnitTempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sg_cfg_unit_{}_{}_{}_{}",
                label,
                std::process::id(),
                nanos,
                seq
            ));
            fs::create_dir_all(&path).expect("create unit temp dir");
            Self { path }
        }
    }

    impl Drop for UnitTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn unit_accent_saves_and_loads() {
        let tmp = UnitTempDir::new("accent");
        let paths = AppPaths::from_home(tmp.path.clone());
        fs::create_dir_all(&paths.config_dir).unwrap();
        // Older files have no accent: the default.
        fs::write(&paths.settings_file, "[Settings]\ntheme=light\n").unwrap();
        assert_eq!(Config::load(&paths).unwrap().accent, Accent::Clay);
        // An unknown colour falls back to the default.
        fs::write(&paths.settings_file, "[Settings]\naccent=neon\n").unwrap();
        assert_eq!(Config::load(&paths).unwrap().accent, Accent::Clay);
        // Every colour survives a save and a load.
        for accent in Accent::ALL {
            let cfg = Config {
                accent,
                ..Config::default()
            };
            fs::write(&paths.settings_file, cfg.serialize_ini_bytes().unwrap()).unwrap();
            assert_eq!(Config::load(&paths).unwrap().accent, accent);
        }
    }

    #[test]
    fn unit_parse_legacy_settings_ini_compat() {
        let tmp = UnitTempDir::new("legacy");
        let paths = AppPaths::from_home(tmp.path.clone());
        fs::create_dir_all(&paths.config_dir).unwrap();
        let legacy = "\
[Settings]
theme=default
show_notifications=true
window_width=0
window_height=0
enable_net_watch=true
enable_clipboard_watch=true
preset=strict
zenity_alerts=true
encrypt_on_logout=true
encrypt_dirs=/home/example/Documents/very_secret_files_pls;
";
        fs::write(&paths.settings_file, legacy).unwrap();

        let cfg = Config::load(&paths).unwrap();
        assert_eq!(cfg.theme, ThemeMode::Dark);
        assert_eq!(cfg.preset, SecurityPreset::Strict);
        assert!(cfg.watch_vnc);
        assert!(cfg.watch_ssh);
        assert!(cfg.watch_rdp);
        assert!(cfg.auto_alert_modal);
        assert_eq!(
            cfg.encrypt_dirs,
            vec![PathBuf::from(
                "/home/example/Documents/very_secret_files_pls"
            )]
        );
    }

    #[test]
    fn unit_preset_plus_explicit_toggle_diverges_to_custom() {
        let raw = b"[Settings]\nsettings_version=2\npreset=strict\nwatch_rdp=false\n";
        let cfg = Config::parse_ini_bytes(raw).unwrap();
        assert!(cfg.watch_vnc);
        assert!(cfg.watch_ssh);
        assert!(!cfg.watch_rdp);
        assert!(cfg.auto_alert_modal);
        assert_eq!(cfg.preset, SecurityPreset::Custom);
    }

    #[test]
    fn unit_older_files_get_ssh_and_rdp_from_their_preset() {
        // Saved by an earlier version, when Normal left SSH and RDP off.
        let old = b"[Settings]\npreset=normal\nwatch_vnc=true\nwatch_ssh=false\nwatch_rdp=false\n";
        let cfg = Config::parse_ini_bytes(old).unwrap();
        assert!(cfg.watch_ssh && cfg.watch_rdp);
        assert_eq!(cfg.preset, SecurityPreset::Normal);
        // A Custom choice is kept as it was.
        let custom = b"[Settings]\npreset=custom\nwatch_ssh=false\n";
        assert!(!Config::parse_ini_bytes(custom).unwrap().watch_ssh);
        // Saved now, the switches are kept exactly.
        let mut cfg = Config {
            watch_ssh: false,
            ..Config::default()
        };
        cfg.sync_preset_from_toggles();
        let saved = cfg.serialize_ini_bytes().unwrap();
        assert!(!Config::parse_ini_bytes(&saved).unwrap().watch_ssh);
    }

    #[test]
    fn unit_non_utf8_comment_and_path_roundtrip() {
        let tmp = UnitTempDir::new("nonutf8");
        let paths = AppPaths::from_home(tmp.path.clone());
        let weird_dir = PathBuf::from(OsString::from_vec(
            b"/tmp/dir_\xFF_with;semi\\slash#hash=eq".to_vec(),
        ));
        let cfg = Config {
            encrypt_dirs: vec![weird_dir.clone()],
            ..Config::default()
        };
        cfg.save_atomic(&paths).unwrap();

        // Inject non-UTF-8 comment and non-UTF-8 unknown key.
        let mut bytes = fs::read(&paths.settings_file).unwrap();
        bytes.extend_from_slice(b"# non-utf8 comment \xFF\xFE\n");
        bytes.extend_from_slice(b"unknown_\xFF=123\n");
        fs::write(&paths.settings_file, bytes).unwrap();

        let loaded = Config::load(&paths).unwrap();
        assert_eq!(loaded.encrypt_dirs, vec![weird_dir]);
    }

    #[test]
    fn unit_load_refuses_dangling_symlink() {
        let tmp = UnitTempDir::new("dangling");
        let paths = AppPaths::from_home(tmp.path.clone());
        fs::create_dir_all(&paths.config_dir).unwrap();
        symlink(tmp.path.join("missing_target"), &paths.settings_file).unwrap();

        let err = Config::load(&paths).unwrap_err();
        assert!(matches!(err, ConfigError::SymlinkDetected(_)));
    }

    #[test]
    fn unit_allow_github_ssh_defaults_true_and_roundtrips() {
        let def = Config::default();
        assert!(def.allow_github_ssh);
        let cfg = Config {
            allow_github_ssh: false,
            ..def
        };
        let saved = cfg.serialize_ini_bytes().unwrap();
        let loaded = Config::parse_ini_bytes(&saved).unwrap();
        assert!(!loaded.allow_github_ssh);
        assert_eq!(loaded.preset, SecurityPreset::Normal);
    }
}
