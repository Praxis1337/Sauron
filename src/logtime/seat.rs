//! OS and campus session probes:
//! - `/run/42-lock/seat0.json` (campus lock supervisor exact lock intervals)
//! - `loginctl` local graphical session discovery & monotonic boot-relative start time
//! - `org.gnome.ScreenSaver` D-Bus fallback lock check
//! - `/var/log/wtmp` same-host logout (`DEAD_PROCESS` / `BOOT_TIME`) lookup

use super::Source;
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const SEAT42_DIR: &str = "/run/42-lock";
pub const SEAT42_FILE: &str = "/run/42-lock/seat0.json";
pub const WTMP_PATH: &str = "/var/log/wtmp";

/// Parsed state from `/run/42-lock/seat0.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat42State {
    pub session: String,
    pub username: String,
    pub uid: u32,
    pub display: String,
    pub locked: bool,
    pub intervals: Vec<(i64, Option<i64>)>,
}

/// Discovered properties of the current local desktop session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalSession {
    pub host: String,
    pub session: String,
    pub tty: String,
    pub login_at: i64,
    /// False when only the app start time is available.
    pub login_known: bool,
    pub source: Source,
    pub locked: bool,
    pub intervals: Vec<(i64, Option<i64>)>,
}

pub fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn read_hostname() -> String {
    fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| sanitize_token(s.trim()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "local".into())
}

fn sanitize_token(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        .take(64)
        .collect()
}

/// Parse `/run/42-lock/seat0.json` without external JSON crates.
///
/// Expected shape:
/// `{"session": "c36", "username": "mmenniou", "uid": 101750, "display": ":0", "locked": true, "intervals": [[1795862513.829659, null]]}`
pub fn parse_seat42_json(text: &str) -> Option<Seat42State> {
    let text = text.trim();
    if !text.starts_with('{') || !text.ends_with('}') || text.len() > 256 * 1024 {
        return None;
    }
    let session = extract_json_str(text, "session").map(|s| sanitize_token(&s))?;
    let username = extract_json_str(text, "username").unwrap_or_default();
    let uid = extract_json_u64(text, "uid")? as u32;
    let display = extract_json_str(text, "display").unwrap_or_default();
    let locked = extract_json_bool(text, "locked")?;
    let intervals = extract_json_intervals(text, "intervals")?;

    Some(Seat42State {
        session,
        username,
        uid,
        display,
        locked,
        intervals,
    })
}

fn find_key_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut rest = text;
    while let Some(pos) = rest.find(&needle) {
        let after_key = &rest[pos + needle.len()..];
        let trimmed = after_key.trim_start();
        if let Some(after_colon) = trimmed.strip_prefix(':') {
            return Some(after_colon.trim_start());
        }
        rest = after_key;
    }
    None
}

fn extract_json_str(text: &str, key: &str) -> Option<String> {
    let val = find_key_value(text, key)?.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = val.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => {
                let esc = chars.next()?;
                out.push(esc);
            }
            _ => out.push(c),
        }
    }
    None
}

fn extract_json_u64(text: &str, key: &str) -> Option<u64> {
    let val = find_key_value(text, key)?;
    let digits: String = val.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn extract_json_bool(text: &str, key: &str) -> Option<bool> {
    let val = find_key_value(text, key)?;
    if val.starts_with("true") {
        Some(true)
    } else if val.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_intervals(text: &str, key: &str) -> Option<Vec<(i64, Option<i64>)>> {
    let val = find_key_value(text, key)?.strip_prefix('[')?;
    // Find matching outer ']'
    let mut depth = 1usize;
    let mut end_idx = None;
    for (i, b) in val.bytes().enumerate() {
        match b {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end_idx = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = val[..end_idx?].trim();
    if inner.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    let mut cursor = inner;
    while let Some(open) = cursor.find('[') {
        let pair_rest = &cursor[open + 1..];
        let close = pair_rest.find(']')?;
        let pair_str = &pair_rest[..close];
        let (a_str, b_str) = pair_str.split_once(',')?;
        let start = parse_epoch_num(a_str.trim())?;
        let end_trim = b_str.trim();
        let end = if end_trim == "null" {
            None
        } else {
            Some(parse_epoch_num(end_trim)?)
        };
        if let Some(e) = end {
            if e >= start {
                out.push((start, Some(e)));
            }
        } else {
            out.push((start, None));
        }
        cursor = &pair_rest[close + 1..];
    }
    Some(out)
}

fn parse_epoch_num(s: &str) -> Option<i64> {
    let f: f64 = s.parse().ok()?;
    if !f.is_finite() || f <= 0.0 {
        return None;
    }
    Some(f.floor() as i64)
}

/// Convert a monotonic timestamp (microseconds since boot, from `loginctl`) to Unix epoch seconds.
fn monotonic_usec_to_epoch(mono_usec: u64) -> Option<i64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid pointer to stack `timespec`.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    let now_wall_usec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_micros();
    if rc != 0 || ts.tv_sec < 0 {
        return None;
    }
    let now_mono_usec =
        u128::from(ts.tv_sec as u64) * 1_000_000 + u128::from(ts.tv_nsec as u64 / 1_000);
    let mono_usec = u128::from(mono_usec);
    if mono_usec > now_mono_usec + 5_000_000 {
        return None;
    }
    let age_usec = now_mono_usec.saturating_sub(mono_usec);
    let login_usec = now_wall_usec.saturating_sub(age_usec);
    Some(((login_usec + 500_000) / 1_000_000) as i64)
}

struct LogindInfo {
    id: String,
    tty: String,
    login_at: Option<i64>,
    locked_hint: bool,
}

fn query_logind_session(own_uid: u32, preferred_id: Option<&str>) -> Option<LogindInfo> {
    let uid_str = own_uid.to_string();
    let mut candidates = Vec::new();
    if let Some(id) = preferred_id {
        if !id.is_empty() {
            candidates.push(id.to_string());
        }
    }
    if let Ok(out) = crate::tools::command("loginctl")
        .args(["list-sessions", "--no-legend"])
        .output()
    {
        if out.status.success() {
            if let Ok(text) = String::from_utf8(out.stdout) {
                for line in text.lines() {
                    let mut parts = line.split_whitespace();
                    let Some(id) = parts.next() else { continue };
                    let Some(uid) = parts.next() else { continue };
                    if uid == uid_str && !candidates.iter().any(|c| c == id) {
                        candidates.push(id.to_string());
                    }
                }
            }
        }
    }

    let mut fallback: Option<LogindInfo> = None;
    for id in candidates {
        let Ok(out) = crate::tools::command("loginctl")
            .args([
                "show-session",
                "-p",
                "Id",
                "-p",
                "User",
                "-p",
                "Remote",
                "-p",
                "Class",
                "-p",
                "Type",
                "-p",
                "State",
                "-p",
                "Active",
                "-p",
                "TTY",
                "-p",
                "Display",
                "-p",
                "LockedHint",
                "-p",
                "TimestampMonotonic",
                "--",
                &id,
            ])
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let Ok(props) = String::from_utf8(out.stdout) else {
            continue;
        };
        let get = |k: &str| {
            props
                .lines()
                .filter_map(|l| l.split_once('='))
                .find(|(name, _)| *name == k)
                .map(|(_, v)| v.trim())
        };
        if get("User") != Some(uid_str.as_str()) || get("Remote") == Some("yes") {
            continue;
        }
        if get("State") == Some("closing") {
            continue;
        }
        let class = get("Class").unwrap_or("");
        if !class.starts_with("user") {
            continue;
        }
        let kind = get("Type").unwrap_or("");
        // Prefer graphical (x11 / wayland) sessions when present.
        if preferred_id.is_none() && !matches!(kind, "x11" | "wayland") && !kind.is_empty() {
            continue;
        }
        let tty = get("TTY")
            .filter(|s| !s.is_empty())
            .or_else(|| get("Display").filter(|s| !s.is_empty()))
            .unwrap_or(":0")
            .to_string();
        let locked_hint = get("LockedHint") == Some("yes");
        let login_at = get("TimestampMonotonic")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .and_then(monotonic_usec_to_epoch);
        let info = LogindInfo {
            id: sanitize_token(&id),
            tty: sanitize_token(&tty),
            login_at,
            locked_hint,
        };
        let is_active = get("Active") == Some("yes") || get("State") == Some("active");
        if is_active {
            return Some(info);
        }
        if fallback.is_none() {
            fallback = Some(info);
        }
    }
    fallback
}

fn gnome_screensaver_locked() -> Option<bool> {
    let out = crate::tools::command("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.gnome.ScreenSaver",
            "--object-path",
            "/org/gnome/ScreenSaver",
            "--method",
            "org.gnome.ScreenSaver.GetActive",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    if s.contains("true") {
        Some(true)
    } else if s.contains("false") {
        Some(false)
    } else {
        None
    }
}

/// Returns `true` only when `seat` belongs to `own_uid` and, if `logind`
/// reported an active session ID, matches that session ID. This rejects stale
/// `/run/42-lock/seat0.json` files left behind by either a previous student or
/// the same student's earlier session before the first lock of the current one.
pub fn seat42_matches_session(
    seat: &Seat42State,
    own_uid: u32,
    active_logind_session: Option<&str>,
) -> bool {
    if seat.uid != own_uid {
        return false;
    }
    match active_logind_session {
        Some(active) if !active.is_empty() && !seat.session.is_empty() => seat.session == active,
        _ => true,
    }
}

/// Probe the current workstation's session state (42-lock primary, logind/GNOME fallback).
pub fn poll_local_session(own_uid: u32, own_user: &str, fallback_login: i64) -> LocalSession {
    let now = current_unix_secs();
    let host = read_hostname();

    // Query logind first without preferring seat0.json so we always get the
    // real active session ID on this post (e.g. `c26`) rather than a stale one.
    let logind = query_logind_session(own_uid, None);
    let active_session_id = logind.as_ref().map(|l| l.id.as_str());

    let seat42 =
        read_seat42_with_retry().filter(|s| seat42_matches_session(s, own_uid, active_session_id));

    let login_at = logind
        .as_ref()
        .and_then(|l| l.login_at)
        .or_else(|| wtmp_latest_login(Path::new(WTMP_PATH), own_user, now));
    let login_known = login_at.is_some();
    let login_at = login_at.unwrap_or(fallback_login);

    if let Some(s42) = seat42 {
        let tty = logind
            .as_ref()
            .map(|l| l.tty.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| sanitize_token(&s42.display));
        return LocalSession {
            host,
            session: if s42.session.is_empty() {
                "seat0".into()
            } else {
                s42.session
            },
            tty,
            login_at,
            login_known,
            source: Source::Campus42Lock,
            locked: s42.locked,
            intervals: s42.intervals,
        };
    }

    if let Some(li) = logind {
        let locked = li.locked_hint || gnome_screensaver_locked().unwrap_or(false);
        return LocalSession {
            host,
            session: li.id,
            tty: li.tty,
            login_at,
            login_known,
            source: Source::LogindDbus,
            locked,
            intervals: Vec::new(),
        };
    }

    let locked = gnome_screensaver_locked().unwrap_or(false);
    LocalSession {
        host,
        session: format!("pid{}", std::process::id()),
        tty: ":0".into(),
        login_at,
        login_known,
        source: Source::Heartbeat,
        locked,
        intervals: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// /var/log/wtmp helpers (Linux x86_64 384-byte struct utmp)
// ---------------------------------------------------------------------------

const UTMP_SIZE: usize = 384;
const BOOT_TIME: i16 = 2;
const USER_PROCESS: i16 = 7;
const DEAD_PROCESS: i16 = 8;

fn c_field(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}

/// Find the latest local graphical login timestamp for `own_user` in `wtmp`.
pub fn wtmp_latest_login(wtmp_path: &Path, own_user: &str, max_at: i64) -> Option<i64> {
    let mut f = File::open(wtmp_path).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let mut latest = None;
    for rec in bytes.as_chunks::<UTMP_SIZE>().0 {
        let kind = i16::from_le_bytes(rec[0..2].try_into().ok()?);
        let t = i64::from(i32::from_le_bytes(rec[340..344].try_into().ok()?));
        if t <= 0 || t > max_at {
            continue;
        }
        // If the current login hasn't been recorded yet, fall back to app
        // start time rather than reusing a login from the previous boot.
        if kind == BOOT_TIME {
            latest = None;
        }
        if kind != USER_PROCESS {
            continue;
        }
        let user = c_field(&rec[44..76]);
        let host = c_field(&rec[76..332]);
        if user == own_user && (host.starts_with(':') || host.is_empty()) {
            latest = Some(latest.map_or(t, |prev: i64| prev.max(t)));
        }
    }
    latest
}

/// Read and parse `/run/42-lock/seat0.json`, retrying once after 40ms if the
/// file exists but was briefly empty/truncated during a non-atomic rewrite.
fn read_seat42_with_retry() -> Option<Seat42State> {
    let txt = fs::read_to_string(SEAT42_FILE).ok()?;
    if let Some(parsed) = parse_seat42_json(&txt) {
        return Some(parsed);
    }
    std::thread::sleep(std::time::Duration::from_millis(40));
    let retry_txt = fs::read_to_string(SEAT42_FILE).ok()?;
    parse_seat42_json(&retry_txt)
}

/// Look up a session's logout (`DEAD_PROCESS` matching `tty`/`display` & `own_user`,
/// or `BOOT_TIME` reboot) in local `/var/log/wtmp` when recovering an unclosed
/// session on the **same** host.
pub fn wtmp_logout_time(
    wtmp_path: &Path,
    tty: &str,
    own_user: &str,
    login_at: i64,
    max_at: i64,
) -> Option<i64> {
    let mut f = File::open(wtmp_path).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    for rec in bytes.as_chunks::<UTMP_SIZE>().0 {
        let kind = i16::from_le_bytes(rec[0..2].try_into().ok()?);
        let line = c_field(&rec[8..40]);
        let id = c_field(&rec[40..44]);
        let user = c_field(&rec[44..76]);
        let host = c_field(&rec[76..332]);
        let t = i64::from(i32::from_le_bytes(rec[340..344].try_into().ok()?));
        if t < login_at || t > max_at {
            continue;
        }
        if kind == BOOT_TIME {
            return Some(t);
        }
        let tty_matches = !tty.is_empty() && (line == tty || id == tty || host == tty);
        let user_matches = own_user.is_empty() || user.is_empty() || user == own_user;
        if kind == DEAD_PROCESS && tty_matches && user_matches {
            return Some(t);
        }
    }
    None
}
