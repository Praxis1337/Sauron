//! Background session & lock watcher thread with `inotify` on `/run/42-lock`,
//! 20s `fsync` heartbeats while unlocked, and `SIGTERM`/`SIGHUP`/graceful-quit hooks
//! (the signals themselves are caught in [`crate::shutdown`]).

use super::{
    calc::compute_snapshot,
    logind::{Asks, Prober},
    seat::{
        current_unix_secs, poll_local_session, LocalSession, SEAT42_DIR, SEAT42_FILE, WTMP_PATH,
    },
    store::{month_key, Store},
    LogoutKind, Saving, SessionRecord, Snapshot, Source, HEARTBEAT_SECS,
};
use crate::face::session::since_boot;
use std::{
    ffi::CString,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// How long the logout flush waits for a watcher still starting (asking
/// logind and GNOME which session this is) to record and close the
/// session: a first probe of about two seconds at most, and on a slow bus
/// a second of about four.
const STARTUP_WAIT: Duration = Duration::from_secs(10);

/// Asleep at least this long between two polls: the person wasn't there.
const ASLEEP: Duration = Duration::from_secs(5);

/// Shared handle allowing the GUI (`Msg::Quit`) to flush an immediate graceful
/// logout checkpoint before closing the window.
#[derive(Clone)]
pub struct ShutdownHandle {
    inner: Arc<Mutex<Option<(StoreHandle, SessionRecord)>>>,
    stopped: Arc<AtomicBool>,
    /// The session ended (as opposed to a quit): a watcher still starting
    /// then records the session and closes it itself.
    logged_out: Arc<AtomicBool>,
    started: Arc<Started>,
}

/// Whether the watcher thread is past its start: its session is in the
/// slot, closed, or (after a quit) never written.
#[derive(Default)]
pub(super) struct Started {
    done: Mutex<bool>,
    changed: Condvar,
}

impl Started {
    fn finish(&self) {
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_all();
    }

    /// Wait until the start is over, `limit` at most: true when it is.
    pub(super) fn wait(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        while !*done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            done = match self.changed.wait_timeout(done, left) {
                Ok((d, _)) => d,
                Err(e) => e.into_inner().0,
            };
        }
        true
    }
}

/// Marks the start over when dropped, on every way out of it: a store that
/// can't open, a thread that can't start, a return, a panic.
pub(super) struct StartOver(pub(super) Arc<Started>);

impl Drop for StartOver {
    fn drop(&mut self) {
        self.0.finish();
    }
}

#[derive(Clone)]
struct StoreHandle {
    data_dir: PathBuf,
}

impl ShutdownHandle {
    #[doc(hidden)]
    pub fn noop_for_tests() -> Self {
        let started = Started::default();
        started.finish();
        Self {
            inner: Arc::new(Mutex::new(None)),
            stopped: Arc::new(AtomicBool::new(true)),
            logged_out: Arc::new(AtomicBool::new(false)),
            started: Arc::new(started),
        }
    }

    /// Flush an up-to-date open checkpoint to `$HOME` when the user quits the
    /// Sauron app (`Msg::Quit`) without logging out of their desktop session.
    /// Restarting Sauron in the same session resumes cleanly without a fake `LOGOUT`.
    /// Turn off and an update's restart run it just before the window
    /// closes; they tell the shutdown code they're quitting themselves
    /// (`shutdown::quitting`), as this handle may not exist yet.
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
        // Before the stop flag: a watcher that sees the stop knows why.
        self.logged_out.store(true, Ordering::SeqCst);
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
    let data_dir = paths.data_dir.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let shared_slot: Arc<Mutex<Option<(StoreHandle, SessionRecord)>>> = Arc::new(Mutex::new(None));
    let logged_out = Arc::new(AtomicBool::new(false));
    let started = Arc::new(Started::default());
    let shutdown_handle = ShutdownHandle {
        inner: Arc::clone(&shared_slot),
        stopped: Arc::clone(&stop),
        logged_out: Arc::clone(&logged_out),
        started: Arc::clone(&started),
    };
    // Dropped (the start marked over) if the store or the thread fails.
    let start_over = StartOver(started);
    // Held by the thread only while it writes the session (never while it
    // asks logind or GNOME, which can stall at logout), so the logout flush
    // never lands in the middle of a write and never waits on a slow probe.
    let busy = Arc::new(Mutex::new(()));
    // Registered before the store opens: the encrypted folders are flushed
    // at logout even when Log time can't keep its records. (`main` catches
    // the stop signals that run it.)
    flush_on_stop_signal(shutdown_handle.clone(), Arc::clone(&busy), paths);

    let store = Store::open(&data_dir).map_err(|e| format!("logtime storage: {e}"))?;
    let own_uid = unsafe { libc::getuid() };
    let start_epoch = current_unix_secs();
    let mut polled = (start_epoch, Instant::now(), since_boot());

    let inotify_fd = open_seat42_inotify();
    // SAFETY: the fd was just opened by us and nothing else holds it; the
    // thread keeps this owner alive while it polls and closes it on exit.
    let inotify_owner = (inotify_fd >= 0).then(|| unsafe {
        <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(inotify_fd)
    });

    std::thread::Builder::new()
        .name("sauron-logtime".into())
        .spawn(move || {
            let _inotify_owner = inotify_owner;
            // Kept for the thread's life: its D-Bus connections and the
            // session it follows carry over from one poll to the next.
            let mut prober = Prober::default();
            let mut probe = poll_local_session(&mut prober, own_uid, &own_user, start_epoch);
            // logind too slow to say which session this is (a busy login):
            // ask once more rather than record a made-up session. Not once
            // the session is ending, as the logout flush waits on this start.
            if prober.logind_late() && !stop_thread.load(Ordering::SeqCst) {
                probe = poll_local_session(&mut prober, own_uid, &own_user, start_epoch);
            }
            let starting = lock_busy(&busy);
            // Told to stop while asking? (`open_session` says what then.)
            let told = Stop {
                stopped: stop_thread.load(Ordering::SeqCst),
                logged_out: logged_out.load(Ordering::SeqCst),
            };
            let opened = open_session(
                &store,
                &probe,
                &own_user,
                start_epoch,
                told,
                Path::new(WTMP_PATH),
            );
            let Some(mut current) = opened else {
                return;
            };
            let mut archived = store.load_recent_archived(start_epoch);
            let mut last_heartbeat = start_epoch;
            let mut last_emitted_minute = start_epoch / 60;
            let mut last_archive_hour = start_epoch / 3600;
            let mut last_locked_state = current.is_locked();
            let room = || crate::share::transfer::free_space_bytes(&data_dir);
            let mut failed = store.save_open(&current).is_err();
            let mut saving = Saving::of(failed, room(), Saving::Fine);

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
            drop(starting);
            drop(start_over);

            // Initial snapshot right away so the UI renders real numbers on frame 1.
            let month = month_key(start_epoch);
            let mut snap = compute_snapshot(
                &archived,
                Some(&current),
                start_epoch,
                store.events_log.clone(),
                store.load_admin_month_mins(&month),
            );
            snap.saving = saving;
            send(snap, shutdown_handle.clone());

            // A stop signal's flush (see `flush_on_stop_signal`) sets the
            // stop flag, which ends this loop.
            while !stop_thread.load(Ordering::SeqCst) {
                wait_inotify_or_timeout(inotify_fd, Duration::from_secs(2));
                if stop_thread.load(Ordering::SeqCst) {
                    break;
                }

                let next_probe =
                    poll_local_session(&mut prober, own_uid, &own_user, current.login_at);
                // The probe may have taken long: a logout's flush that came
                // meanwhile closed the session, which must stay closed.
                let busy_now = lock_busy(&busy);
                if stop_thread.load(Ordering::SeqCst) {
                    break;
                }
                let now = current_unix_secs();
                let last = std::mem::replace(&mut polled, (now, Instant::now(), since_boot()));
                // The clock was corrected: what came before it moves along,
                // as how long ago it was hasn't changed.
                let by = stepped(&last, &polled);
                if by != 0 {
                    current.shift(by);
                    last_heartbeat += by;
                }
                let slept = slept(&last, &polled)
                    && lock_for_sleep(&store, &mut current, next_probe.source, last.0 + by);
                let locks_changed = sync_locks(
                    &store,
                    &mut current,
                    next_probe.source,
                    next_probe.locked,
                    &next_probe.intervals,
                    now,
                ) || slept
                    || by != 0;

                let is_locked = current.is_locked();
                // A save that failed is tried again, locked or not.
                let need_heartbeat =
                    (!is_locked || failed) && (now - last_heartbeat) >= HEARTBEAT_SECS;

                if locks_changed || need_heartbeat {
                    current.last_seen_at = now.max(current.last_seen_at);
                    failed = store.save_open(&current).is_err();
                    update_slot(&current);
                    if need_heartbeat {
                        last_heartbeat = now;
                    }
                }
                drop(busy_now);

                let now_minute = now / 60;
                let saving_before = saving;
                if locks_changed || need_heartbeat || now_minute != last_emitted_minute {
                    saving = Saving::of(failed, room(), saving);
                }
                if locks_changed
                    || saving != saving_before
                    || is_locked != last_locked_state
                    || now_minute != last_emitted_minute
                {
                    let now_hour = now / 3600;
                    if now_hour != last_archive_hour {
                        archived = store.load_recent_archived(now);
                        last_archive_hour = now_hour;
                    }
                    let month = month_key(now);
                    let mut snap = compute_snapshot(
                        &archived,
                        Some(&current),
                        now,
                        store.events_log.clone(),
                        store.load_admin_month_mins(&month),
                    );
                    snap.saving = saving;
                    last_locked_state = is_locked;
                    last_emitted_minute = now_minute;
                    send(snap, shutdown_handle.clone());
                }
            }
        })
        .map_err(|e| e.to_string())?;

    Ok(Watcher { stop })
}

fn lock_busy(busy: &Mutex<()>) -> MutexGuard<'_, ()> {
    busy.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the watcher had been told when its first probe was done.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Stop {
    /// Told to stop: a quit, the watcher dropped, or the session ending.
    pub stopped: bool,
    /// The session ended (a stop signal, the display going away).
    pub logged_out: bool,
}

/// The watcher's start, once it knows which session this is: close what
/// earlier runs left open, then resume this session or record a new one.
/// None when there's nothing more to watch: stopped by a quit (nothing is
/// written, so a restart in this session resumes cleanly), or by the
/// session ending (still recorded, then closed as a graceful logout, as
/// the logout flush would have done had the session been known by then).
pub(super) fn open_session(
    store: &Store,
    probe: &LocalSession,
    own_user: &str,
    start_epoch: i64,
    stop: Stop,
    wtmp: &Path,
) -> Option<SessionRecord> {
    if stop.stopped && !stop.logged_out {
        return None;
    }
    // 1. Reconcile any unclosed sessions from previous runs or other posts.
    let closed = store.reconcile_for_login(
        &probe.host,
        &probe.session,
        probe.login_known.then_some(probe.login_at),
        own_user,
        start_epoch,
        wtmp,
    );

    // 2. Resume if Sauron restarted inside the same session (whether still
    //    open or prematurely closed by a manual SIGTERM), otherwise create new.
    let mut current = if let Some(mut resumed) = store
        .load_resumable(&probe.host, &probe.session)
        .filter(|rec| !closed.iter().any(|old| old.id == rec.id))
        .or_else(|| store.reopen_if_same_session(&probe.host, &probe.session, probe.login_at))
    {
        // Started in the future: the clock was ahead then, and was put right
        // while Sauron was closed.
        if resumed.login_at > start_epoch + CLOCK_SLACK {
            resumed.shift(probe.login_at - resumed.login_at);
        }
        resumed.last_seen_at = start_epoch.max(resumed.last_seen_at);
        sync_locks(
            store,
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
            store,
            &mut rec,
            probe.source,
            probe.locked,
            &probe.intervals,
            start_epoch,
        );
        let _ = store.save_open(&rec);
        rec
    };
    if stop.logged_out {
        let now = current_unix_secs().max(current.last_seen_at);
        let _ = store.close_and_archive(&mut current, now, LogoutKind::Graceful);
        return None;
    }
    Some(current)
}

/// When the session ends (`SIGTERM`/`SIGHUP`, `pkill`, the display going
/// away): close the session as a graceful logout and flush the encrypted
/// folders, before `$HOME` goes. The shutdown code runs this alongside the
/// hooks for any exit (GNOME's banners), so neither waits on the other.
fn flush_on_stop_signal(
    handle: ShutdownHandle,
    busy: Arc<Mutex<()>>,
    paths: crate::config::AppPaths,
) {
    crate::shutdown::on_stop_signal("logtime", move || {
        {
            let _busy = lock_busy(&busy);
            handle.flush_graceful_logout();
        }
        crate::vault::flush_on_logout(&paths);
        // A watcher still asking which session this is records and closes
        // it itself once it knows: give it the time, the folders already
        // safe.
        handle.started.wait(STARTUP_WAIT);
    });
}

/// When a poll was, by the wall clock, by the clock that stops while the
/// computer sleeps, and by the one that doesn't.
type Polled = (i64, Instant, Duration);

/// Seconds the wall clock may differ by between two polls without having
/// been moved.
const CLOCK_SLACK: i64 = 5;

/// How far the wall clock was moved between two polls: what it gained that
/// the clock counting from boot didn't. Zero for the drift of a normal one.
pub(super) fn stepped(last: &Polled, now: &Polled) -> i64 {
    if last.2 == Duration::MAX || now.2 == Duration::MAX {
        return 0;
    }
    let real = now.2.saturating_sub(last.2).as_secs() as i64;
    let by = now.0 - last.0 - real;
    if by.abs() > CLOCK_SLACK {
        by
    } else {
        0
    }
}

/// Whether the computer slept between two polls.
pub(super) fn slept(last: &Polled, now: &Polled) -> bool {
    let awake = now.1.saturating_duration_since(last.1);
    now.2.saturating_sub(last.2).saturating_sub(awake) >= ASLEEP
}

/// The computer slept after the poll at `from`: a lock starts there, which
/// [`sync_locks`] then ends or leaves open, as the screen is now. Not with the
/// campus lock file, which has the true times. Returns `true` if one was added.
pub(super) fn lock_for_sleep(
    store: &Store,
    rec: &mut SessionRecord,
    source: Source,
    from: i64,
) -> bool {
    if source == Source::Campus42Lock || rec.is_locked() {
        return false;
    }
    let from = from.max(rec.login_at);
    rec.locks.push((from, None));
    let _ = store.log_lock(from, &rec.host, &rec.session);
    true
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
