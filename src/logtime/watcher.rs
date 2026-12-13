//! Background session & lock watcher thread with `inotify` on `/run/42-lock`,
//! 20s `fsync` heartbeats while unlocked, and `SIGTERM`/`SIGHUP`/graceful-quit hooks.

use super::{
    calc::compute_snapshot,
    seat::{current_unix_secs, poll_local_session, SEAT42_DIR, SEAT42_FILE, WTMP_PATH},
    store::{month_key, Store},
    LogoutKind, SessionRecord, Snapshot, Source, HEARTBEAT_SECS,
};
use std::{
    ffi::CString,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

static TERM_RECEIVED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term_signal(_sig: libc::c_int) {
    TERM_RECEIVED.store(true, Ordering::SeqCst);
}

fn install_signal_hooks() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // SA_RESETHAND is omitted so the flag stays set while our watcher thread
        // flushes `logout_at` to `$HOME` before systemd finishes stopping the unit.
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_term_signal as *const () as usize;
        libc::sigemptyset(&mut sa.sa_mask);
        sa.sa_flags = libc::SA_RESTART;
        libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
        libc::sigaction(libc::SIGHUP, &sa, std::ptr::null_mut());
    });
}

/// Shared handle allowing the GUI (`Msg::Quit`) to flush an immediate graceful
/// logout checkpoint before closing the window.
#[derive(Clone)]
pub struct ShutdownHandle {
    inner: Arc<Mutex<Option<(StoreHandle, SessionRecord)>>>,
    stopped: Arc<AtomicBool>,
}

#[derive(Clone)]
struct StoreHandle {
    data_dir: PathBuf,
}

impl ShutdownHandle {
    #[doc(hidden)]
    pub fn noop_for_tests() -> Self {
        Self {
            inner: Arc::new(Mutex::new(None)),
            stopped: Arc::new(AtomicBool::new(true)),
        }
    }

    /// Flush an up-to-date open checkpoint to `$HOME` when the user quits the
    /// Sauron app (`Msg::Quit`) without logging out of their desktop session.
    /// Restarting Sauron in the same session resumes cleanly without a fake `LOGOUT`.
    pub fn flush_checkpoint(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((sh, mut rec)) = guard.take() {
            if rec.logout_at.is_none() {
                if let Ok(store) = Store::open(&sh.data_dir) {
                    rec.last_seen_at = current_unix_secs().max(rec.last_seen_at);
                    let _ = store.save_open(&rec);
                }
            }
        }
    }

    /// Flush a graceful `LOGOUT` checkpoint to `$HOME` immediately (idempotent),
    /// called when systemd/OS tears down the desktop session (`SIGTERM`/`SIGHUP`).
    pub fn flush_graceful_logout(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((sh, mut rec)) = guard.take() {
            if rec.logout_at.is_none() {
                if let Ok(store) = Store::open(&sh.data_dir) {
                    let now = current_unix_secs().max(rec.last_seen_at);
                    let _ = store.close_and_archive(&mut rec, now, LogoutKind::Graceful);
                }
            }
        }
    }
}

pub struct Watcher {
    stop: Arc<AtomicBool>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Only ask the thread to stop: it owns the inotify fd and closes it
        // itself once it is done polling. Closing it here could close a
        // reused fd number that belongs to something else.
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Start the background Log Time watcher thread.
pub fn watch(
    paths: crate::config::AppPaths,
    own_user: String,
    send: impl Fn(Snapshot, ShutdownHandle) + Send + 'static,
) -> Result<Watcher, String> {
    install_signal_hooks();
    let data_dir = paths.data_dir.clone();
    let store = Store::open(&data_dir).map_err(|e| format!("logtime storage: {e}"))?;
    let own_uid = unsafe { libc::getuid() };
    let start_epoch = current_unix_secs();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);

    let inotify_fd = open_seat42_inotify();
    // SAFETY: the fd was just opened by us and nothing else holds it; the
    // thread keeps this owner alive while it polls and closes it on exit.
    let inotify_owner = (inotify_fd >= 0).then(|| unsafe {
        <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(inotify_fd)
    });

    let shared_slot: Arc<Mutex<Option<(StoreHandle, SessionRecord)>>> = Arc::new(Mutex::new(None));
    let shutdown_handle = ShutdownHandle {
        inner: Arc::clone(&shared_slot),
        stopped: Arc::clone(&stop),
    };

    std::thread::Builder::new()
        .name("sauron-logtime".into())
        .spawn(move || {
            let _inotify_owner = inotify_owner;
            let probe = poll_local_session(own_uid, &own_user, start_epoch);

            // 1. Reconcile any unclosed sessions from previous runs or other posts.
            let closed = store.reconcile_for_login(
                &probe.host,
                &probe.session,
                probe.login_known.then_some(probe.login_at),
                &own_user,
                start_epoch,
                Path::new(WTMP_PATH),
            );

            // 2. Resume if Sauron restarted inside the same session (whether still
            //    open or prematurely closed by a manual SIGTERM), otherwise create new.
            let mut current = if let Some(mut resumed) = store
                .load_resumable(&probe.host, &probe.session)
                .filter(|rec| !closed.iter().any(|old| old.id == rec.id))
                .or_else(|| {
                    store.reopen_if_same_session(&probe.host, &probe.session, probe.login_at)
                }) {
                resumed.last_seen_at = start_epoch.max(resumed.last_seen_at);
                sync_locks(
                    &store,
                    &mut resumed,
                    probe.source,
                    probe.locked,
                    &probe.intervals,
                    start_epoch,
                );
                let _ = store.save_open(&resumed);
                resumed
            } else {
                let mut rec = SessionRecord {
                    id: format!("{}-{}-{}", probe.host, probe.session, probe.login_at),
                    host: probe.host.clone(),
                    session: probe.session.clone(),
                    tty: probe.tty.clone(),
                    source: probe.source,
                    login_at: probe.login_at,
                    last_seen_at: start_epoch.max(probe.login_at),
                    logout_at: None,
                    logout_kind: None,
                    locks: Vec::new(),
                };
                let _ = store.log_login(&rec);
                sync_locks(
                    &store,
                    &mut rec,
                    probe.source,
                    probe.locked,
                    &probe.intervals,
                    start_epoch,
                );
                let _ = store.save_open(&rec);
                rec
            };

            let mut archived = store.load_recent_archived(start_epoch);
            let mut last_heartbeat = start_epoch;
            let mut last_emitted_minute = start_epoch / 60;
            let mut last_archive_hour = start_epoch / 3600;
            let mut last_locked_state = current.is_locked();

            let update_slot = |rec: &SessionRecord| {
                let mut g = shared_slot.lock().unwrap_or_else(|e| e.into_inner());
                *g = Some((
                    StoreHandle {
                        data_dir: data_dir.clone(),
                    },
                    rec.clone(),
                ));
            };
            update_slot(&current);

            // Initial snapshot right away so the UI renders real numbers on frame 1.
            let month = month_key(start_epoch);
            let snap = compute_snapshot(
                &archived,
                Some(&current),
                start_epoch,
                store.events_log.clone(),
                store.load_admin_month_mins(&month),
            );
            send(snap, shutdown_handle.clone());

            while !stop_thread.load(Ordering::SeqCst) {
                if TERM_RECEIVED.load(Ordering::SeqCst) {
                    shutdown_handle.flush_graceful_logout();
                    crate::vault::flush_on_logout(&paths);
                    std::process::exit(0);
                }

                wait_inotify_or_timeout(inotify_fd, Duration::from_secs(2));

                if stop_thread.load(Ordering::SeqCst) {
                    break;
                }
                if TERM_RECEIVED.load(Ordering::SeqCst) {
                    shutdown_handle.flush_graceful_logout();
                    crate::vault::flush_on_logout(&paths);
                    std::process::exit(0);
                }

                let now = current_unix_secs();
                let next_probe = poll_local_session(own_uid, &own_user, current.login_at);
                let locks_changed = sync_locks(
                    &store,
                    &mut current,
                    next_probe.source,
                    next_probe.locked,
                    &next_probe.intervals,
                    now,
                );

                let is_locked = current.is_locked();
                let need_heartbeat = !is_locked && (now - last_heartbeat) >= HEARTBEAT_SECS;

                if locks_changed || need_heartbeat {
                    current.last_seen_at = now.max(current.last_seen_at);
                    let _ = store.save_open(&current);
                    update_slot(&current);
                    if need_heartbeat {
                        last_heartbeat = now;
                    }
                }

                let now_minute = now / 60;
                if locks_changed
                    || is_locked != last_locked_state
                    || now_minute != last_emitted_minute
                {
                    let now_hour = now / 3600;
                    if now_hour != last_archive_hour {
                        archived = store.load_recent_archived(now);
                        last_archive_hour = now_hour;
                    }
                    let month = month_key(now);
                    let snap = compute_snapshot(
                        &archived,
                        Some(&current),
                        now,
                        store.events_log.clone(),
                        store.load_admin_month_mins(&month),
                    );
                    last_locked_state = is_locked;
                    last_emitted_minute = now_minute;
                    send(snap, shutdown_handle.clone());
                }
            }
        })
        .map_err(|e| e.to_string())?;

    Ok(Watcher { stop })
}

/// Synchronize `rec.locks` with the latest probe (`42-lock` exact intervals or
/// `logind`/D-Bus transition), logging any newly observed `LOCK` or `UNLOCK` to `events.log`.
/// Returns `true` if `rec.locks` or `rec.source` changed.
pub(super) fn sync_locks(
    store: &Store,
    rec: &mut SessionRecord,
    source: Source,
    locked: bool,
    campus_intervals: &[(i64, Option<i64>)],
    now: i64,
) -> bool {
    let before_source = rec.source;
    let before_locks = rec.locks.clone();

    // Guard against a transient unread/half-written `/run/42-lock/seat0.json`:
    // never let a fallback probe forge an `UNLOCK` while `42-lock` is locked.
    if before_source == Source::Campus42Lock
        && rec.is_locked()
        && source != Source::Campus42Lock
        && !locked
        && Path::new(SEAT42_FILE).exists()
    {
        return false;
    }

    rec.source = source;

    if source == Source::Campus42Lock {
        let prev_len = rec.locks.len();
        let was_open = rec.locks.last().is_some_and(|(_, e)| e.is_none());

        let mut normalized: Vec<(i64, Option<i64>)> = campus_intervals
            .iter()
            .filter_map(|&(s, e)| {
                let s = s.max(rec.login_at);
                match e {
                    Some(end) if end > s => Some((s, Some(end))),
                    Some(_) => None,
                    None => Some((s, None)),
                }
            })
            .collect();
        // Ensure open lock matches `locked` boolean if `intervals` hasn't appended yet.
        if locked && !normalized.last().is_some_and(|(_, e)| e.is_none()) {
            normalized.push((now.max(rec.login_at), None));
        }

        // Emit events.log entries for newly closed/opened lock intervals.
        if was_open && prev_len > 0 {
            if let Some(&(s, Some(e))) = normalized.get(prev_len - 1) {
                let _ = store.log_unlock(e, &rec.host, &rec.session, (e - s).max(0) as u64);
            }
        }
        for &(s, e_opt) in normalized.iter().skip(prev_len) {
            let _ = store.log_lock(s, &rec.host, &rec.session);
            if let Some(e) = e_opt {
                let _ = store.log_unlock(e, &rec.host, &rec.session, (e - s).max(0) as u64);
            }
        }

        rec.locks = normalized;
    } else {
        let currently_open = rec.locks.last().is_some_and(|(_, e)| e.is_none());
        if locked && !currently_open {
            let at = now.max(rec.login_at);
            rec.locks.push((at, None));
            let _ = store.log_lock(at, &rec.host, &rec.session);
        } else if !locked && currently_open {
            if let Some((s, end_slot)) = rec.locks.last_mut() {
                let at = now.max(*s);
                *end_slot = Some(at);
                let _ = store.log_unlock(at, &rec.host, &rec.session, (at - *s) as u64);
            }
        }
    }

    rec.source != before_source || rec.locks != before_locks
}

fn open_seat42_inotify() -> i32 {
    unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        if fd < 0 {
            return -1;
        }
        if let Ok(c_dir) = CString::new(SEAT42_DIR) {
            let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE;
            libc::inotify_add_watch(fd, c_dir.as_ptr(), mask);
        }
        fd
    }
}

fn wait_inotify_or_timeout(fd: i32, timeout: Duration) {
    if fd < 0 {
        std::thread::sleep(timeout);
        return;
    }
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe {
        let rc = libc::poll(&mut pfd, 1, ms);
        if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
            let mut buf = [0u8; 1024];
            while libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) > 0 {}
        }
    }
}
