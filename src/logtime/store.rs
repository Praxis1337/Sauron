//! `fsync`-hardened session journal & calibration log in `~/.local/share/sauron/logtime/`.
//!
//! Layout:
//! - `open/<host>-<session>.tsv`: live checkpoint of a currently open session (`0600`),
//!   written atomically with `sync_all()` so sudden iSCSI `$HOME` transfers keep the
//!   latest heartbeat and lock state.
//! - `sessions/YYYY-MM.tsv`: monthly archive of completed `SessionRecord`s (`0600`).
//! - `events.log`: human-readable chronological `LOGIN` / `LOCK` / `UNLOCK` / `LOGOUT`
//!   log (`0600`) for side-by-side comparison with school Intra numbers.
//! - `calibration.tsv`: optional user-saved administration reference minutes per month.

use super::{
    calc::session_totals, format_hms, seat::wtmp_logout_time, LogoutKind, SessionRecord, Source,
    CAMPUS_DELOG_CAP_SECS, DIR_NAME,
};
use chrono::{Local, TimeZone};
use std::{
    collections::BTreeMap,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct Store {
    root: PathBuf,
    open_dir: PathBuf,
    sessions_dir: PathBuf,
    pub events_log: PathBuf,
    calibration_file: PathBuf,
}

impl Store {
    pub fn open(data_dir: &Path) -> io::Result<Self> {
        let root = data_dir.join(DIR_NAME);
        let open_dir = root.join("open");
        let sessions_dir = root.join("sessions");
        ensure_private_dir(data_dir)?;
        ensure_private_dir(&root)?;
        ensure_private_dir(&open_dir)?;
        ensure_private_dir(&sessions_dir)?;
        Ok(Self {
            events_log: root.join("events.log"),
            calibration_file: root.join("calibration.tsv"),
            root,
            open_dir,
            sessions_dir,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn open_path(&self, rec: &SessionRecord) -> PathBuf {
        self.open_dir
            .join(format!("{}-{}.tsv", rec.host, rec.session))
    }

    /// Save the live session checkpoint atomically with `fsync`.
    pub fn save_open(&self, rec: &SessionRecord) -> io::Result<()> {
        let path = self.open_path(rec);
        atomic_write_fsync(&path, encode_session(rec).as_bytes())
    }

    /// Reconcile any stale open session files left by an earlier run (either on
    /// this post after a crash/reboot, or on a previous post before switching
    /// workstations), archive them, and log their `LOGOUT` lines.
    pub fn reconcile_stale(
        &self,
        current_host: &str,
        current_session: &str,
        own_user: &str,
        now: i64,
        wtmp_path: &Path,
    ) -> Vec<SessionRecord> {
        self.reconcile_for_login(
            current_host,
            current_session,
            None,
            own_user,
            now,
            wtmp_path,
        )
    }

    pub(super) fn reconcile_for_login(
        &self,
        current_host: &str,
        current_session: &str,
        login_at: Option<i64>,
        own_user: &str,
        now: i64,
        wtmp_path: &Path,
    ) -> Vec<SessionRecord> {
        let Ok(entries) = fs::read_dir(&self.open_dir) else {
            return Vec::new();
        };
        let mut closed_now = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "tsv") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(mut rec) = decode_session(&text) else {
                let _ = fs::remove_file(&path);
                continue;
            };
            if rec.logout_at.is_none() {
                let (end_at, kind) =
                    infer_stale_logout(&rec, current_host, own_user, now, wtmp_path);
                // Session numbers can repeat after a reboot. A boot/logout
                // record or a new login after our last heartbeat takes precedence.
                if rec.host == current_host
                    && rec.session == current_session
                    && kind != LogoutKind::Wtmp
                    && login_at.is_none_or(|login| login <= rec.last_seen_at.saturating_add(10))
                {
                    continue;
                }
                close_record(&mut rec, end_at, kind);
            }
            if self.archive_closed(&rec).is_ok() {
                let _ = self.log_logout(&rec);
                let _ = fs::remove_file(&path);
                sync_dir(&self.open_dir);
            }
            closed_now.push(rec);
        }
        closed_now
    }

    /// Load an already-open checkpoint if Sauron restarted mid-session on the same post.
    pub fn load_resumable(&self, host: &str, session: &str) -> Option<SessionRecord> {
        let path = self.open_dir.join(format!("{host}-{session}.tsv"));
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.file_type().is_file() {
            return None;
        }
        let text = fs::read_to_string(&path).ok()?;
        decode_session(&text).filter(|r| r.logout_at.is_none())
    }

    /// If the exact same `(host, session)` with matching `login_at` (within 10s)
    /// was prematurely archived (e.g., manual `SIGTERM` without logging out),
    /// remove that premature closed record and reopen it cleanly so we never
    /// duplicate `LOGIN` / `LOCK` / `UNLOCK` entries or leave stale duplicates.
    pub fn reopen_if_same_session(
        &self,
        host: &str,
        session: &str,
        login_at: i64,
    ) -> Option<SessionRecord> {
        let month = month_key(login_at);
        let path = self.sessions_dir.join(format!("{month}.tsv"));
        let existing = read_regular_string(&path).ok()?;
        let mut kept = Vec::new();
        let mut matched: Option<SessionRecord> = None;
        for line in existing.lines() {
            let Some(parsed) = decode_session(line) else {
                continue;
            };
            if parsed.logout_kind != Some(LogoutKind::Wtmp)
                && same_session_identity(&parsed, host, session, login_at)
            {
                let replace = matched
                    .as_ref()
                    .is_none_or(|prev| parsed.last_seen_at >= prev.last_seen_at);
                if replace {
                    matched = Some(parsed);
                }
            } else {
                kept.push(parsed);
            }
        }
        let mut rec = matched?;
        let mut out = String::new();
        for r in kept {
            out.push_str(&encode_session(&r));
            out.push('\n');
        }
        let _ = atomic_write_fsync(&path, out.as_bytes());
        rec.logout_at = None;
        rec.logout_kind = None;
        Some(rec)
    }

    /// Close the active session, move it from `open/` into `sessions/YYYY-MM.tsv`,
    /// and append a `LOGOUT` entry to `events.log`.
    pub fn close_and_archive(
        &self,
        rec: &mut SessionRecord,
        end_at: i64,
        kind: LogoutKind,
    ) -> io::Result<()> {
        close_record(rec, end_at, kind);
        self.archive_closed(rec)?;
        let _ = self.log_logout(rec);
        let open_path = self.open_path(rec);
        let _ = fs::remove_file(open_path);
        sync_dir(&self.open_dir);
        Ok(())
    }

    pub fn archive_closed(&self, rec: &SessionRecord) -> io::Result<()> {
        let month = month_key(rec.login_at);
        let path = self.sessions_dir.join(format!("{month}.tsv"));
        let mut by_id = BTreeMap::new();
        if let Ok(existing) = read_regular_string(&path) {
            for line in existing.lines() {
                if let Some(parsed) = decode_session(line) {
                    if !same_session_identity(&parsed, &rec.host, &rec.session, rec.login_at) {
                        by_id.insert((parsed.login_at, parsed.id.clone()), parsed);
                    }
                }
            }
        }
        by_id.insert((rec.login_at, rec.id.clone()), rec.clone());
        let mut out = String::new();
        for (_, r) in by_id {
            out.push_str(&encode_session(&r));
            out.push('\n');
        }
        atomic_write_fsync(&path, out.as_bytes())
    }

    /// Load all archived sessions from recent months (current + previous month cover
    /// month boundaries and full ISO weeks crossing Jan/Feb, etc.).
    pub fn load_recent_archived(&self, now: i64) -> Vec<SessionRecord> {
        let Ok(entries) = fs::read_dir(&self.sessions_dir) else {
            return Vec::new();
        };
        let min_month = month_key(now.saturating_sub(45 * 86_400));
        let mut records = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if path.extension().and_then(|e| e.to_str()) != Some("tsv") || stem < min_month.as_str()
            {
                continue;
            }
            if let Ok(text) = read_regular_string(&path) {
                for line in text.lines() {
                    if let Some(rec) = decode_session(line) {
                        records.push(rec);
                    }
                }
            }
        }
        records.sort_by(|a, b| a.login_at.cmp(&b.login_at).then_with(|| a.id.cmp(&b.id)));
        records
    }

    // --------------------------------------------------------- events.log

    pub fn log_login(&self, rec: &SessionRecord) -> io::Result<()> {
        self.append_event_line(
            rec.login_at,
            &rec.host,
            "LOGIN ",
            &format!("session={} source={}", rec.session, rec.source.as_str()),
        )
    }

    pub fn log_lock(&self, at: i64, host: &str, session: &str) -> io::Result<()> {
        self.append_event_line(at, host, "LOCK  ", &format!("session={session}"))
    }

    pub fn log_unlock(
        &self,
        at: i64,
        host: &str,
        session: &str,
        locked_secs: u64,
    ) -> io::Result<()> {
        self.append_event_line(
            at,
            host,
            "UNLOCK",
            &format!("session={session} locked={}", format_hms(locked_secs)),
        )
    }

    pub fn log_logout(&self, rec: &SessionRecord) -> io::Result<()> {
        let end_at = rec.logout_at.unwrap_or(rec.last_seen_at);
        let kind = rec.logout_kind.unwrap_or(LogoutKind::Graceful);
        let (active, locked, gross) = session_totals(rec, end_at);
        self.append_event_line(
            end_at,
            &rec.host,
            "LOGOUT",
            &format!(
                "session={} kind={} active={} locked={} gross={}",
                rec.session,
                kind.as_str(),
                format_hms(active),
                format_hms(locked),
                format_hms(gross),
            ),
        )
    }

    fn append_event_line(&self, at: i64, host: &str, verb: &str, detail: &str) -> io::Result<()> {
        if let Ok(meta) = fs::symlink_metadata(&self.events_log) {
            if !meta.file_type().is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "events.log is not a regular file",
                ));
            }
            // Rotate at 4 MiB so events.log stays fast over years of use.
            if meta.len() >= 4 * 1024 * 1024 {
                let old = self.root.join("events.old.log");
                if fs::symlink_metadata(&old).is_ok_and(|m| m.file_type().is_symlink()) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "events.old.log is a symlink",
                    ));
                }
                let _ = fs::rename(&self.events_log, &old);
            }
        }
        let ts = Local
            .timestamp_opt(at, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S %:z").to_string())
            .unwrap_or_else(|| at.to_string());
        let clean_detail: String = detail
            .chars()
            .map(|c| {
                if matches!(c, '\r' | '\n' | '\0') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let line = format!("{ts}  {host:<10}  {verb}  {clean_detail}\n");
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&self.events_log)?;
        let _ = f.set_permissions(Permissions::from_mode(0o600));
        f.write_all(line.as_bytes())?;
        f.sync_all()
    }

    // --------------------------------------------------------- Calibration reference

    pub fn save_admin_month_mins(&self, month: &str, mins: Option<u64>) -> io::Result<()> {
        let mut map = self.load_admin_map();
        match mins {
            Some(m) => {
                map.insert(month.to_string(), m);
            }
            None => {
                map.remove(month);
            }
        }
        let mut out = String::new();
        for (k, v) in map {
            out.push_str(&format!("{k}\t{v}\n"));
        }
        atomic_write_fsync(&self.calibration_file, out.as_bytes())
    }

    pub fn load_admin_month_mins(&self, month: &str) -> Option<u64> {
        self.load_admin_map().get(month).copied()
    }

    fn load_admin_map(&self) -> BTreeMap<String, u64> {
        let mut map = BTreeMap::new();
        if let Ok(txt) = read_regular_string(&self.calibration_file) {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once('\t') {
                    if let Ok(mins) = v.trim().parse::<u64>() {
                        map.insert(k.trim().to_string(), mins);
                    }
                }
            }
        }
        map
    }
}

pub(super) fn same_session_identity(
    rec: &SessionRecord,
    host: &str,
    session: &str,
    login_at: i64,
) -> bool {
    rec.host == host && rec.session == session && (rec.login_at - login_at).abs() <= 10
}

fn infer_stale_logout(
    rec: &SessionRecord,
    current_host: &str,
    own_user: &str,
    now: i64,
    wtmp_path: &Path,
) -> (i64, LogoutKind) {
    // 1. Same host: check local /var/log/wtmp for exact DEAD_PROCESS / BOOT_TIME!
    if rec.host == current_host {
        // Only records from the last heartbeat on: the session was still
        // running until then, so anything earlier (a greeter on the same
        // display exiting at login, say) isn't its logout.
        let since = rec.login_at.max(rec.last_seen_at);
        if let Some(wtmp_end) = wtmp_logout_time(wtmp_path, &rec.tty, own_user, since, now) {
            return (wtmp_end.max(rec.login_at), LogoutKind::Wtmp);
        }
    }
    // 2. Session was locked when last seen: active time already stopped at lock_start!
    if let Some(&(lock_start, None)) = rec.locks.last() {
        let capped = (lock_start + CAMPUS_DELOG_CAP_SECS)
            .min(now)
            .max(rec.last_seen_at)
            .max(lock_start);
        return (capped, LogoutKind::SwitchWhileLocked);
    }
    // 3. Session was active: close at last fsync'd heartbeat (bounded by `now`).
    let end = rec.last_seen_at.max(rec.login_at).min(now);
    (end, LogoutKind::SwitchWhileActive)
}

fn close_record(rec: &mut SessionRecord, end_at: i64, kind: LogoutKind) {
    let end_at = end_at.max(rec.login_at);
    rec.last_seen_at = rec.last_seen_at.max(end_at);
    rec.logout_at = Some(end_at);
    rec.logout_kind = Some(kind);
    for (s, end) in &mut rec.locks {
        if end.is_none() {
            *end = Some(end_at.max(*s));
        }
    }
}

pub fn month_key(at: i64) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|dt| dt.format("%Y-%m").to_string())
        .unwrap_or_else(|| "1970-01".into())
}

// ---------------------------------------------------------------------------
// Line-oriented TSV encoding for `SessionRecord`
// Format: v1 \t id \t host \t session \t tty \t source \t login_at \t last_seen_at \t logout_at \t logout_kind \t locks_csv
// ---------------------------------------------------------------------------

pub fn encode_session(rec: &SessionRecord) -> String {
    let logout = rec
        .logout_at
        .map(|v| v.to_string())
        .unwrap_or_else(|| "-".into());
    let kind = rec.logout_kind.map(LogoutKind::as_str).unwrap_or("-");
    let locks = if rec.locks.is_empty() {
        "-".to_string()
    } else {
        rec.locks
            .iter()
            .map(|(s, e)| match e {
                Some(e) => format!("{s}:{e}"),
                None => format!("{s}:"),
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "v1\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        clean_tab(&rec.id),
        clean_tab(&rec.host),
        clean_tab(&rec.session),
        clean_tab(&rec.tty),
        rec.source.as_str(),
        rec.login_at,
        rec.last_seen_at,
        logout,
        kind,
        locks,
    )
}

pub fn decode_session(line: &str) -> Option<SessionRecord> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() != 11 || parts[0] != "v1" {
        return None;
    }
    let login_at: i64 = parts[6].parse().ok()?;
    let last_seen_at: i64 = parts[7].parse().ok()?;
    let logout_at = if parts[8] == "-" {
        None
    } else {
        Some(parts[8].parse::<i64>().ok()?)
    };
    let logout_kind = if parts[9] == "-" {
        None
    } else {
        LogoutKind::parse(parts[9])
    };
    let mut locks = Vec::new();
    if parts[10] != "-" && !parts[10].is_empty() {
        for item in parts[10].split(',') {
            let (s_str, e_str) = item.split_once(':')?;
            let s: i64 = s_str.parse().ok()?;
            let e = if e_str.is_empty() {
                None
            } else {
                Some(e_str.parse::<i64>().ok()?)
            };
            locks.push((s, e));
        }
    }
    Some(SessionRecord {
        id: parts[1].to_string(),
        host: parts[2].to_string(),
        session: parts[3].to_string(),
        tty: parts[4].to_string(),
        source: Source::parse(parts[5]),
        login_at,
        last_seen_at,
        logout_at,
        logout_kind,
        locks,
    })
}

fn clean_tab(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(96).collect()
}

fn ensure_private_dir(path: &Path) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing non-directory or symlink path {}", path.display()),
            ));
        }
        let _ = fs::set_permissions(path, Permissions::from_mode(0o700));
        return Ok(());
    }
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

fn read_regular_string(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing non-regular file",
        ));
    }
    fs::read_to_string(path)
}

fn atomic_write_fsync(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing symlink or non-regular target",
            ));
        }
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "target path has no parent"))?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".tmp.{}.{seq}", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)?;
    if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    drop(f);
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    sync_dir(parent);
    Ok(())
}

fn sync_dir(dir: &Path) {
    if let Ok(f) = File::open(dir) {
        let _ = f.sync_all();
    }
}
