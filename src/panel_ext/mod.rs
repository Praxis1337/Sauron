//! Linux top-bar extension (GNOME Shell 42+) bridge, preferences, and installer.
//!
//! Sauron stays the single source of truth:
//! - Writes an atomic JSON snapshot (`$XDG_RUNTIME_DIR/sauron/panel.json`, `0600`)
//!   whenever Log time, Focus timer, or top-bar preferences change.
//! - Receives interactive commands (`timer toggle/reset/mode`, `panel <key> <val>`,
//!   `tab <name>`, `show`) over the existing `$XDG_RUNTIME_DIR/sauron/instance.sock`.
//! - Embeds and installs the GNOME Shell extension into
//!   `~/.local/share/gnome-shell/extensions/sauron-bar@praxis13.github.io/`.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const EXTENSION_UUID: &str = "sauron-bar@praxis13.github.io";
pub const DEFAULT_DAILY_GOAL_MINS: u32 = 7 * 60;
pub const DEFAULT_WEEKLY_GOAL_MINS: u32 = 35 * 60;
pub const MIN_DAILY_GOAL_MINS: u32 = 60;
pub const MAX_DAILY_GOAL_MINS: u32 = 24 * 60;
pub const MIN_WEEKLY_GOAL_MINS: u32 = 60;
pub const MAX_WEEKLY_GOAL_MINS: u32 = 7 * 24 * 60;

const EXT_METADATA: &str = include_str!("../../assets/gnome-extension/metadata.json");
const EXT_JS: &str = include_str!("../../assets/gnome-extension/extension.js");
const EXT_CSS: &str = include_str!("../../assets/gnome-extension/stylesheet.css");
const FLOATING_BAR_PY: &str = include_str!("../../assets/panel-widget/sauron_bar.py");

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelPos {
    Left,
    Center,
    #[default]
    Right,
}

impl PanelPos {
    pub const ALL: [PanelPos; 3] = [PanelPos::Left, PanelPos::Center, PanelPos::Right];

    pub fn as_str(self) -> &'static str {
        match self {
            PanelPos::Left => "left",
            PanelPos::Center => "center",
            PanelPos::Right => "right",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PanelPos::Left => "Left",
            PanelPos::Center => "Center",
            PanelPos::Right => "Right",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelWidget {
    LogTime,
    Timer,
    Prayer,
}

impl PanelWidget {
    pub const DEFAULT_ORDER: [PanelWidget; 3] = [
        PanelWidget::LogTime,
        PanelWidget::Timer,
        PanelWidget::Prayer,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            PanelWidget::LogTime => "logtime",
            PanelWidget::Timer => "timer",
            PanelWidget::Prayer => "prayer",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "logtime" => Some(Self::LogTime),
            "timer" => Some(Self::Timer),
            "prayer" => Some(Self::Prayer),
            _ => None,
        }
    }
}

/// Detail level for Log time in the Linux top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogTimeBarMode {
    /// Today only (`1h 09m`).
    Minimal,
    /// Today + remaining daily goal (`1h 09m · 5h 51m left`).
    #[default]
    Daily,
    /// Today + daily left + weekly total (`1h 09m · 5h 51m left · 25h 13m/wk`).
    Full,
}

impl LogTimeBarMode {
    pub const ALL: [LogTimeBarMode; 3] = [
        LogTimeBarMode::Minimal,
        LogTimeBarMode::Daily,
        LogTimeBarMode::Full,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Daily => "daily",
            Self::Full => "full",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Minimal => "Minimal",
            Self::Daily => "Daily",
            Self::Full => "Full",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "minimal" => Some(Self::Minimal),
            "daily" => Some(Self::Daily),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

/// Detail level for the Focus timer in the Linux top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimerBarMode {
    /// Play/pause icon + clock only (`▶ 24:45`).
    #[default]
    Clock,
    /// Clock + attached task title (`▶ 24:45 · Fix parser…`).
    WithTask,
}

impl TimerBarMode {
    pub const ALL: [TimerBarMode; 2] = [TimerBarMode::Clock, TimerBarMode::WithTask];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::WithTask => "with_task",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Clock => "Clock",
            Self::WithTask => "With task",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "clock" => Some(Self::Clock),
            "with_task" => Some(Self::WithTask),
            _ => None,
        }
    }
}

/// Detail level for the future Prayer Times widget in the Linux top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrayerBarMode {
    /// Next prayer name + countdown (`Asr 32m`).
    #[default]
    Countdown,
    /// Next prayer name + clock time + countdown (`Asr 15:42 (32m)`).
    Full,
}

impl PrayerBarMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Full => "full",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "countdown" => Some(Self::Countdown),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

/// Persisted top-bar preferences (`settings.ini`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelPrefs {
    /// Whether the standalone floating desktop bar pill is active.
    pub enabled: bool,
    pub position: PanelPos,
    pub order: [PanelWidget; 3],
    pub show_logtime: bool,
    pub logtime_mode: LogTimeBarMode,
    pub show_timer: bool,
    pub timer_mode: TimerBarMode,
    pub show_prayer: bool,
    pub prayer_mode: PrayerBarMode,
    pub daily_goal_mins: u32,
    pub weekly_goal_mins: u32,
}

impl Default for PanelPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            position: PanelPos::Right,
            order: PanelWidget::DEFAULT_ORDER,
            show_logtime: true,
            logtime_mode: LogTimeBarMode::Daily,
            show_timer: true,
            timer_mode: TimerBarMode::Clock,
            show_prayer: false,
            prayer_mode: PrayerBarMode::Countdown,
            daily_goal_mins: DEFAULT_DAILY_GOAL_MINS,
            weekly_goal_mins: DEFAULT_WEEKLY_GOAL_MINS,
        }
    }
}

impl PanelPrefs {
    pub fn normalize(&mut self) {
        self.daily_goal_mins = self
            .daily_goal_mins
            .clamp(MIN_DAILY_GOAL_MINS, MAX_DAILY_GOAL_MINS);
        self.weekly_goal_mins = self
            .weekly_goal_mins
            .clamp(MIN_WEEKLY_GOAL_MINS, MAX_WEEKLY_GOAL_MINS);
    }

    pub fn order_ini_str(&self) -> String {
        self.order
            .iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn parse_order(s: &str) -> Option<[PanelWidget; 3]> {
        let mut out = Vec::with_capacity(3);
        for part in s.split(',') {
            if let Some(w) = PanelWidget::from_name(part) {
                if !out.contains(&w) {
                    out.push(w);
                }
            }
        }
        for w in PanelWidget::DEFAULT_ORDER {
            if !out.contains(&w) {
                out.push(w);
            }
        }
        out.try_into().ok()
    }

    /// Move `widget` one slot earlier (`up = true`) or later (`up = false`).
    pub fn move_widget(&mut self, widget: PanelWidget, up: bool) -> bool {
        let Some(idx) = self.order.iter().position(|&w| w == widget) else {
            return false;
        };
        let target = if up {
            idx.checked_sub(1)
        } else if idx + 1 < self.order.len() {
            Some(idx + 1)
        } else {
            None
        };
        if let Some(t) = target {
            self.order.swap(idx, t);
            true
        } else {
            false
        }
    }

    /// Apply a key/value update coming from the GNOME extension dropdown.
    pub fn apply_kv(&mut self, key: &str, value: &str) -> bool {
        let parse_bool = |v: &str| match v.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        };
        match key {
            "enabled" => {
                if let Some(v) = parse_bool(value) {
                    self.enabled = v;
                    return true;
                }
            }
            "position" => {
                if let Some(p) = PanelPos::from_name(value) {
                    self.position = p;
                    return true;
                }
            }
            "order" => {
                if let Some(o) = Self::parse_order(value) {
                    self.order = o;
                    return true;
                }
            }
            "show_logtime" => {
                if let Some(v) = parse_bool(value) {
                    self.show_logtime = v;
                    return true;
                }
            }
            "logtime_mode" => {
                if let Some(m) = LogTimeBarMode::from_name(value) {
                    self.logtime_mode = m;
                    return true;
                }
            }
            "show_timer" => {
                if let Some(v) = parse_bool(value) {
                    self.show_timer = v;
                    return true;
                }
            }
            "timer_mode" => {
                if let Some(m) = TimerBarMode::from_name(value) {
                    self.timer_mode = m;
                    return true;
                }
            }
            "show_prayer" => {
                if let Some(v) = parse_bool(value) {
                    self.show_prayer = v;
                    return true;
                }
            }
            "prayer_mode" => {
                if let Some(m) = PrayerBarMode::from_name(value) {
                    self.prayer_mode = m;
                    return true;
                }
            }
            "daily_goal_mins" => {
                if let Ok(mins) = value.trim().parse::<u32>() {
                    self.daily_goal_mins = mins.clamp(MIN_DAILY_GOAL_MINS, MAX_DAILY_GOAL_MINS);
                    return true;
                }
            }
            "weekly_goal_mins" => {
                if let Ok(mins) = value.trim().parse::<u32>() {
                    self.weekly_goal_mins = mins.clamp(MIN_WEEKLY_GOAL_MINS, MAX_WEEKLY_GOAL_MINS);
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// Live Log time snapshot exported to `panel.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTimePanel {
    pub today_secs: u64,
    pub daily_goal_secs: u64,
    pub daily_left_secs: u64,
    pub week_secs: u64,
    pub weekly_goal_secs: u64,
    pub locked: bool,
}

/// Live Focus timer snapshot exported to `panel.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimerPanel {
    pub mode: &'static str,
    pub running: bool,
    pub shown_secs: u64,
    pub finished: bool,
    pub task_title: String,
}

/// Reserved slot for future Prayer Times & Adhan countdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrayerPanel {
    pub next_name: String,
    pub at: String,
    pub left_secs: u64,
}

/// Full versioned JSON payload written to `$XDG_RUNTIME_DIR/sauron/panel.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelState {
    pub updated_at: i64,
    pub prefs: PanelPrefs,
    pub logtime: LogTimePanel,
    pub timer: TimerPanel,
    pub prayer: Option<PrayerPanel>,
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl PanelState {
    pub fn to_json(&self) -> String {
        let p = &self.prefs;
        let lt = &self.logtime;
        let tm = &self.timer;
        let order_json = format!(
            "[{},{},{}]",
            json_escape(p.order[0].as_str()),
            json_escape(p.order[1].as_str()),
            json_escape(p.order[2].as_str()),
        );
        let prayer_json = match &self.prayer {
            Some(pr) => format!(
                "{{\"next_name\":{},\"at\":{},\"left_secs\":{}}}",
                json_escape(&pr.next_name),
                json_escape(&pr.at),
                pr.left_secs
            ),
            None => "null".to_string(),
        };
        format!(
            concat!(
                "{{\"version\":1,\"updated_at\":{},",
                "\"prefs\":{{\"enabled\":{},\"position\":{},\"order\":{},\"show_logtime\":{},\"logtime_mode\":{},",
                "\"show_timer\":{},\"timer_mode\":{},\"show_prayer\":{},\"prayer_mode\":{}}},",
                "\"logtime\":{{\"today_secs\":{},\"daily_goal_secs\":{},\"daily_left_secs\":{},",
                "\"week_secs\":{},\"weekly_goal_secs\":{},\"locked\":{}}},",
                "\"timer\":{{\"mode\":{},\"running\":{},\"shown_secs\":{},\"finished\":{},\"task_title\":{}}},",
                "\"prayer\":{}}}\n"
            ),
            self.updated_at,
            p.enabled,
            json_escape(p.position.as_str()),
            order_json,
            p.show_logtime,
            json_escape(p.logtime_mode.as_str()),
            p.show_timer,
            json_escape(p.timer_mode.as_str()),
            p.show_prayer,
            json_escape(p.prayer_mode.as_str()),
            lt.today_secs,
            lt.daily_goal_secs,
            lt.daily_left_secs,
            lt.week_secs,
            lt.weekly_goal_secs,
            lt.locked,
            json_escape(tm.mode),
            tm.running,
            tm.shown_secs,
            tm.finished,
            json_escape(&tm.task_title),
            prayer_json,
        )
    }
}

/// Path to `$XDG_RUNTIME_DIR/sauron/panel.json`.
pub fn panel_json_path() -> Result<PathBuf, String> {
    Ok(crate::instance::folder()?.join("panel.json"))
}

/// Atomically write `panel.json` (`0600`) inside `$XDG_RUNTIME_DIR/sauron/`.
pub fn write_state_to(path: &Path, json: &str) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "panel.json has no parent directory".to_string())?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".panel-{}-{seq}.tmp", std::process::id()));
    let res = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(json.as_bytes()))
        .and_then(|()| fs::rename(&tmp, path));
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Could not write {}: {e}", path.display()));
    }
    Ok(())
}

/// Write live panel state to `$XDG_RUNTIME_DIR/sauron/panel.json`.
pub fn write_state(state: &PanelState) -> Result<(), String> {
    let path = panel_json_path()?;
    write_state_to(&path, &state.to_json())
}

/// Remove `panel.json` cleanly on Sauron quit so the extension goes offline immediately.
pub fn remove_state() {
    if let Ok(path) = panel_json_path() {
        let _ = fs::remove_file(path);
    }
}

/// Path to the extracted floating bar helper script (`$XDG_RUNTIME_DIR/sauron/sauron_bar.py`).
pub fn floating_bar_script_path() -> Result<PathBuf, String> {
    Ok(crate::instance::folder()?.join("sauron_bar.py"))
}

/// Write the embedded GTK 3 floating bar script to `path` (`0700`).
pub fn write_floating_bar_script(path: &Path) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "sauron_bar.py has no parent directory".to_string())?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".sauron_bar-{}-{seq}.tmp", std::process::id()));
    let res = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&tmp)
        .and_then(|mut f| f.write_all(FLOATING_BAR_PY.as_bytes()))
        .and_then(|()| fs::rename(&tmp, path));
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Could not write {}: {e}", path.display()));
    }
    Ok(())
}

/// Spawn the standalone GTK 3 floating desktop pill as a managed child process.
pub fn spawn_floating_bar() -> Result<std::process::Child, String> {
    let script = floating_bar_script_path()?;
    write_floating_bar_script(&script)?;
    let python = if Path::new("/usr/bin/python3").is_file() {
        PathBuf::from("/usr/bin/python3")
    } else {
        crate::tools::path("python3")
    };
    let pid_arg = std::process::id().to_string();
    let log_file = script.parent().map(|d| d.join("bar.log")).and_then(|p| {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(p)
            .ok()
    });
    let stderr = log_file
        .map(std::process::Stdio::from)
        .unwrap_or_else(std::process::Stdio::null);
    std::process::Command::new(python)
        .arg(&script)
        .arg("--parent-pid")
        .arg(pid_arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("Could not launch floating bar: {e}"))
}

/// Stop and reap a running floating desktop bar child process, if any.
pub fn stop_floating_bar(child: &mut Option<std::process::Child>) {
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Returns true when GNOME Shell's `enabled-extensions` key is locked by system dconf policy.
pub fn gnome_extensions_locked() -> bool {
    let Ok(entries) = fs::read_dir("/etc/dconf/db/local.d/locks") else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(content) = fs::read_to_string(entry.path()) {
            if content
                .lines()
                .any(|l| l.trim() == "/org/gnome/shell/enabled-extensions")
            {
                return true;
            }
        }
    }
    false
}

/// Current installation/activation state of the GNOME Shell extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExtensionStatus {
    /// `gnome-extensions` CLI not found (non-GNOME desktop).
    Unavailable,
    /// Extension files are not yet installed in `~/.local/share/gnome-shell/extensions/`.
    #[default]
    NotInstalled,
    /// Files installed, but GNOME Shell hasn't discovered the new folder yet (needs `Alt+F2` → `r` or re-login).
    NeedsReload,
    /// Installed and discovered by GNOME Shell, currently disabled.
    Disabled,
    /// Installed and active in the GNOME top bar.
    Enabled,
}

impl ExtensionStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "GNOME Shell not detected",
            Self::NotInstalled => "Not installed",
            Self::NeedsReload => "Installed · reload GNOME (Alt+F2 → r) or re-login once",
            Self::Disabled => "Installed (off)",
            Self::Enabled => "Active in top bar",
        }
    }
}

/// Install folder for the GNOME Shell extension:
/// `~/.local/share/gnome-shell/extensions/sauron-bar@praxis13.github.io`.
pub fn extension_dir(home: &Path) -> PathBuf {
    home.join(".local/share/gnome-shell/extensions")
        .join(EXTENSION_UUID)
}

/// Install or update the embedded GNOME Shell extension files into `dir`.
pub fn install_to(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    for (name, content) in [
        ("metadata.json", EXT_METADATA),
        ("extension.js", EXT_JS),
        ("stylesheet.css", EXT_CSS),
    ] {
        let target = dir.join(name);
        let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        let res = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(&tmp)
            .and_then(|mut f| f.write_all(content.as_bytes()).and_then(|_| f.sync_all()))
            .and_then(|()| fs::rename(&tmp, &target));
        if let Err(e) = res {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Could not write {}: {e}", target.display()));
        }
    }
    Ok(())
}

/// Install/update the extension and attempt to enable it if GNOME Shell already sees it.
pub fn install(home: &Path) -> Result<ExtensionStatus, String> {
    install_to(&extension_dir(home))?;
    let st = status(home);
    if st == ExtensionStatus::Disabled {
        let _ = set_enabled(true);
        return Ok(status(home));
    }
    Ok(st)
}

/// Probe the current status of the GNOME Shell extension.
pub fn status(home: &Path) -> ExtensionStatus {
    let dir = extension_dir(home);
    let installed_on_disk =
        dir.join("metadata.json").is_file() && dir.join("extension.js").is_file();
    let cli = crate::tools::path("gnome-extensions");
    if !cli.is_file() {
        return ExtensionStatus::Unavailable;
    }
    if !installed_on_disk {
        return ExtensionStatus::NotInstalled;
    }
    let Ok(out) = crate::tools::command("gnome-extensions")
        .args(["info", EXTENSION_UUID])
        .output()
    else {
        return ExtensionStatus::NeedsReload;
    };
    if !out.status.success() {
        return ExtensionStatus::NeedsReload;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let enabled = text.lines().any(|l| {
        let trimmed = l.trim();
        trimmed.eq_ignore_ascii_case("State: ENABLED")
            || trimmed.eq_ignore_ascii_case("Enabled: Yes")
    });
    if enabled {
        ExtensionStatus::Enabled
    } else {
        ExtensionStatus::Disabled
    }
}

/// Enable or disable the installed GNOME Shell extension via `gnome-extensions`.
pub fn set_enabled(on: bool) -> Result<(), String> {
    let action = if on { "enable" } else { "disable" };
    let out = crate::tools::command("gnome-extensions")
        .args([action, EXTENSION_UUID])
        .output()
        .map_err(|e| format!("Could not run gnome-extensions: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("gnome-extensions {action} failed")
        } else {
            err
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_state_json_escapes_and_includes_future_prayer_slot() {
        let state = PanelState {
            updated_at: 1_796_421_000,
            prefs: PanelPrefs::default(),
            logtime: LogTimePanel {
                today_secs: 4140,
                daily_goal_secs: 25200,
                daily_left_secs: 21060,
                week_secs: 90780,
                weekly_goal_secs: 126000,
                locked: false,
            },
            timer: TimerPanel {
                mode: "sprint",
                running: true,
                shown_secs: 1485,
                finished: false,
                task_title: "Fix \"quote\" & \\slash".into(),
            },
            prayer: None,
        };
        let json = state.to_json();
        assert!(json.contains("\"version\":1"));
        assert!(json.contains("\"logtime_mode\":\"daily\""));
        assert!(json.contains("\"timer_mode\":\"clock\""));
        assert!(json.contains("\"task_title\":\"Fix \\\"quote\\\" & \\\\slash\""));
        assert!(json.contains("\"prayer\":null"));
    }

    #[test]
    fn panel_prefs_apply_kv_and_reorder() {
        let mut p = PanelPrefs::default();
        assert!(p.apply_kv("position", "center"));
        assert_eq!(p.position, PanelPos::Center);
        assert!(p.apply_kv("logtime_mode", "full"));
        assert_eq!(p.logtime_mode, LogTimeBarMode::Full);
        assert!(p.apply_kv("timer_mode", "with_task"));
        assert_eq!(p.timer_mode, TimerBarMode::WithTask);
        assert!(p.apply_kv("daily_goal_mins", "360"));
        assert_eq!(p.daily_goal_mins, 360);
        assert!(p.move_widget(PanelWidget::Timer, true));
        assert_eq!(
            p.order,
            [
                PanelWidget::Timer,
                PanelWidget::LogTime,
                PanelWidget::Prayer
            ]
        );
    }

    #[test]
    fn install_to_writes_complete_gnome_42_bundle() {
        let dir = std::env::temp_dir().join(format!(
            "sauron-ext-test-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        install_to(&dir).unwrap();
        assert!(dir.join("metadata.json").is_file());
        assert!(dir.join("extension.js").is_file());
        assert!(dir.join("stylesheet.css").is_file());
        let meta = fs::read_to_string(dir.join("metadata.json")).unwrap();
        assert!(meta.contains(EXTENSION_UUID));
        assert!(meta.contains("\"42\""));
        fs::remove_dir_all(&dir).unwrap();
    }
}
