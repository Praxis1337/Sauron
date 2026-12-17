//! What must be undone however Sauron stops: quitting, an update's restart,
//! the end of the desktop session (`SIGTERM`, `SIGHUP`, the display going
//! away), `pkill`, Ctrl+C on a run in the terminal (`SIGINT`), or a panic on
//! the main thread.
//!
//! Parts of the app register small hooks here. The ones for any exit (GNOME's
//! banners) run whenever Sauron stops; the ones for the session ending only
//! (Log time's logout, the encrypted folders) run only when it was stopped
//! from outside: a stop signal, or the display gone. Losing the display ends
//! the window's loop, or makes Xlib call `exit`, often before any signal
//! arrives (or instead of one): that's a logout too, unless Sauron was asked
//! to quit. The two groups run side by side, each on its own thread with
//! its own time limit, so slow data flushes never keep the quick undoing
//! from happening, and a stalled settings service never cuts the flushes
//! short. Each hook runs once.
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

mod display;
use display::Display;

/// How long the hooks for any exit may take. Restoring GNOME's banners can
/// take a few `gsettings` calls of up to two seconds each.
pub const HOOKS_LIMIT: Duration = Duration::from_secs(10);

/// How long the copy an update starts waits for the old one to end and
/// give up the one-copy lock. Giving up too soon leaves no Sauron running:
/// the new copy takes the old one for a second copy and exits, then the
/// old one exits too. The old one first saves what waits and syncs the
/// encrypted folders, then its window closes, then its hooks run (up to
/// [`HOOKS_LIMIT`], plus [`display::WAIT`] should it ask the display): a
/// minute covers all of it on a loaded computer. It only waits that long
/// when something stalls; the lock is taken the moment it's free.
pub const RESTART_WAIT: Duration = Duration::from_secs(60);
const _: () =
    assert!(RESTART_WAIT.as_secs() >= HOOKS_LIMIT.as_secs() + display::WAIT.as_secs() + 30);

/// How long the flushes for a stop from outside may take: closing Log
/// time's session, then syncing and unmounting the encrypted folders. They
/// used to run without any limit; this one only keeps a stuck disk from
/// holding the process forever, and stays under the 90 seconds systemd
/// gives a session before it kills what's left.
pub const FLUSH_LIMIT: Duration = Duration::from_secs(60);

type Run = Box<dyn FnOnce() + Send>;

/// One thing to undo.
struct Hook {
    key: &'static str,
    /// Only when stopped from outside; never on a plain quit.
    signal_only: bool,
    run: Run,
}

/// The hooks waiting to run, in the order they were registered.
#[derive(Default)]
struct Hooks(Vec<Hook>);

/// The hooks that are due, in their two groups.
#[derive(Default)]
struct Due {
    /// For any exit: quick, bounded by [`HOOKS_LIMIT`].
    undo: Vec<Run>,
    /// For a stop from outside only: bounded by [`FLUSH_LIMIT`].
    flush: Vec<Run>,
}

impl Hooks {
    /// Add `hook`, in place of an older one with the same key: a part of
    /// the app that starts again registers again.
    fn add(&mut self, key: &'static str, signal_only: bool, run: Run) {
        self.0.retain(|h| h.key != key);
        self.0.push(Hook {
            key,
            signal_only,
            run,
        });
    }

    /// The hooks that are due, taken out so they never run twice: on a
    /// signal all of them; otherwise only the ones for any exit.
    fn take(&mut self, signal: bool) -> Due {
        let (due, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.0)
            .into_iter()
            .partition(|h| signal || !h.signal_only);
        self.0 = kept;
        let (flush, undo): (Vec<_>, Vec<_>) = due.into_iter().partition(|h| h.signal_only);
        Due {
            undo: undo.into_iter().map(|h| h.run).collect(),
            flush: flush.into_iter().map(|h| h.run).collect(),
        }
    }
}

static HOOKS: Mutex<Hooks> = Mutex::new(Hooks(Vec::new()));
/// Held while hooks run, so a signal during a quit waits for the quit's
/// hooks instead of ending the process under them.
static RUNNING: Mutex<()> = Mutex::new(());
/// Sauron ended on its own (Quit, an update's restart, a panic): the
/// session goes on, so Log time must not record a logout when the process
/// then exits.
static ENDED_ON_ITS_OWN: AtomicBool = AtomicBool::new(false);
/// Sauron was asked to end (Turn off, an update's restart): its window's
/// loop ending next is a quit, whatever else happens.
static QUIT_ASKED: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run `hook` whenever Sauron stops, however it stops.
pub fn on_exit(key: &'static str, hook: impl FnOnce() + Send + 'static) {
    lock(&HOOKS).add(key, false, Box::new(hook));
}

/// Run `hook` only when Sauron is stopped from outside (the session
/// ending, `pkill`, the display going away), alongside the [`on_exit`] ones.
pub fn on_stop_signal(key: &'static str, hook: impl FnOnce() + Send + 'static) {
    lock(&HOOKS).add(key, true, Box::new(hook));
}

/// Whether a hook with this key waits to run.
#[doc(hidden)]
pub fn registered(key: &str) -> bool {
    lock(&HOOKS).0.iter().any(|h| h.key == key)
}

/// Drop the hook with this key unrun, for tests that register real ones.
#[cfg(test)]
pub(crate) fn forget(key: &str) {
    lock(&HOOKS).0.retain(|h| h.key != key);
}

/// Say Sauron is about to end on its own (Turn off, an update's restart),
/// before it starts closing: the session goes on, so the window's loop
/// ending is then a quit, even should the display go at that moment. The
/// app calls it itself, never through a part that may not have started
/// (Log time hands its own handle over only after its first look).
pub fn quitting() {
    QUIT_ASKED.store(true, Ordering::SeqCst);
}

/// Run the hooks that are due. `signal`: Sauron was stopped from outside,
/// rather than ending on its own.
pub fn run_hooks(signal: bool) {
    run_hooks_when(|| signal);
}

/// Run the hooks that are due; `stopped_from_outside` says whether the
/// session is ending, asked only when it matters: while the flushes for
/// that still wait to run.
fn run_hooks_when(stopped_from_outside: impl FnOnce() -> bool) {
    let flush_waits = lock(&HOOKS).0.iter().any(|h| h.signal_only);
    let signal = flush_waits && stopped_from_outside();
    if !signal {
        ENDED_ON_ITS_OWN.store(true, Ordering::SeqCst);
    }
    let _running = lock(&RUNNING);
    let due = lock(&HOOKS).take(signal);
    run_groups(due, HOOKS_LIMIT, FLUSH_LIMIT);
}

/// Whether Sauron stops because the desktop session ends (its logout
/// flushes then run) rather than on its own. `quit`: it was asked to end
/// (Turn off, an update's restart), or already did. `signal`: a stop signal
/// came (not Ctrl+C). `display`: whether the X display still answers,
/// asked only when nothing else settles it. A display that went away is a
/// logout; one that still answers, or none to ask, is not.
fn session_ends(quit: bool, signal: bool, display: impl FnOnce() -> Display) -> bool {
    signal || (!quit && display() == Display::Gone)
}

/// A stop signal from outside (not Ctrl+C in the terminal) arrived.
fn signalled() -> bool {
    stop_requested() && !INTERRUPT.load(Ordering::SeqCst)
}

/// Runs the hooks when dropped: keep it alive across the window's loop.
/// The loop ends on a quit or an update's restart, by a panic, but also when
/// the display goes away under it at a logout: then, unless Sauron was
/// asked to quit, the logout's flushes run too.
#[must_use = "the hooks run when this is dropped"]
pub struct RunOnDrop;

impl Drop for RunOnDrop {
    fn drop(&mut self) {
        run_hooks_when(|| {
            session_ends(
                QUIT_ASKED.load(Ordering::SeqCst),
                signalled(),
                display::state,
            )
        });
    }
}

/// Run both groups at once, each on its own thread, and wait for each up
/// to its own limit, counted from the same moment. True for a group that
/// finished in time.
fn run_groups(due: Due, undo_limit: Duration, flush_limit: Duration) -> (bool, bool) {
    let start = Instant::now();
    let undoing = Started::new(due.undo);
    let flushing = Started::new(due.flush);
    let undone = undoing.finished_by(start + undo_limit);
    let flushed = flushing.finished_by(start + flush_limit);
    (undone, flushed)
}

/// Run `hooks` in order on their own thread, waiting at most `limit`. A
/// hook that panics doesn't keep the next ones from running. True when
/// they all finished in time.
#[cfg(test)]
fn run_within(hooks: Vec<Run>, limit: Duration) -> bool {
    Started::new(hooks).finished_by(Instant::now() + limit)
}

/// Hooks started on their own thread; `None` once they're all done.
struct Started(Option<mpsc::Receiver<()>>);

impl Started {
    fn new(hooks: Vec<Run>) -> Self {
        if hooks.is_empty() {
            return Self(None);
        }
        // Shared, so they can still run here if no thread can be started.
        let hooks = Arc::new(Mutex::new(hooks));
        let (done, finished) = mpsc::channel();
        let theirs = Arc::clone(&hooks);
        let spawned = std::thread::Builder::new()
            .name("sauron-stopping".into())
            .spawn(move || {
                run_all(&theirs);
                let _ = done.send(());
            });
        if spawned.is_err() {
            // No thread to spare: unbounded rather than not at all.
            run_all(&hooks);
            return Self(None);
        }
        Self(Some(finished))
    }

    /// Wait for the hooks until `deadline`: true when they all finished.
    fn finished_by(self, deadline: Instant) -> bool {
        match self.0 {
            None => true,
            Some(finished) => finished
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .is_ok(),
        }
    }
}

fn run_all(hooks: &Mutex<Vec<Run>>) {
    let hooks = std::mem::take(&mut *lock(hooks));
    for hook in hooks {
        let _ = catch_unwind(AssertUnwindSafe(hook));
    }
}

/// When the process exits through `exit`: Xlib does this when the display
/// goes away, as at a logout, often before any `SIGTERM` arrives, and the
/// window's loop never ends. With the display gone, or a stop signal
/// waiting, every hook runs (a signal that came while a quit's hooks ran
/// gets its flushes here too, should the exit win the race with the
/// signal's own thread). After a quit, or when the X server still answers
/// (only Sauron's connection was cut), only the ones for any exit.
extern "C" fn on_process_exit() {
    run_hooks_when(|| {
        let quit = QUIT_ASKED.load(Ordering::SeqCst) || ENDED_ON_ITS_OWN.load(Ordering::SeqCst);
        session_ends(quit, signalled(), display::state)
    });
}

/// Set from the signal handler; read by the thread that stops Sauron.
static STOP: AtomicBool = AtomicBool::new(false);
/// Set from the signal handler for Ctrl+C (`SIGINT`): someone stopped a
/// run in the terminal, so the session goes on, as after a quit.
static INTERRUPT: AtomicBool = AtomicBool::new(false);
/// The write end of the pipe that wakes that thread; -1 without one.
static WAKE: AtomicI32 = AtomicI32::new(-1);

/// Whether a stop signal arrived.
pub fn stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Only async-signal-safe calls: flags, and a byte down the pipe.
extern "C" fn on_stop_signal_received(sig: libc::c_int) {
    // SAFETY: errno is saved and put back, so the interrupted code never
    // sees `write`'s; `write` is async-signal-safe.
    unsafe {
        let errno = *libc::__errno_location();
        if sig == libc::SIGINT {
            INTERRUPT.store(true, Ordering::SeqCst);
        }
        STOP.store(true, Ordering::SeqCst);
        let fd = WAKE.load(Ordering::SeqCst);
        if fd >= 0 {
            let byte = 1u8;
            libc::write(fd, (&byte as *const u8).cast(), 1);
        }
        *libc::__errno_location() = errno;
    }
}

/// Catch `SIGTERM` and `SIGHUP` (the session ending, `pkill`): a thread
/// then runs every hook and exits. Catch `SIGINT` too (Ctrl+C on a run in
/// the terminal): that's Sauron ending on its own, so only the hooks for any
/// exit run (no logout is recorded). Also run them when something calls
/// `exit` without the window's loop ending first. Once per process; call it
/// after any `fork`, since it starts a thread, and only in the copy of
/// Sauron that runs (a second copy must not undo the first one's changes).
pub fn watch_signals() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: registers a plain function; it runs on the exiting thread.
        unsafe { libc::atexit(on_process_exit) };
        let read_end = wake_pipe();
        let spawned = std::thread::Builder::new()
            .name("sauron-signals".into())
            .spawn(move || {
                wait_for_stop(read_end);
                if INTERRUPT.load(Ordering::SeqCst) {
                    run_hooks(false);
                    // As a shell reports a run stopped by Ctrl+C.
                    std::process::exit(128 + libc::SIGINT);
                }
                run_hooks(true);
                std::process::exit(0);
            });
        if spawned.is_err() {
            // No one would act on the signal: leave its default (the
            // process ends), and the next start puts things back.
            return;
        }
        // SAFETY: the handler only touches atomics and calls `write`.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_stop_signal_received as *const () as usize;
            libc::sigemptyset(&mut sa.sa_mask);
            sa.sa_flags = libc::SA_RESTART;
            libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGHUP, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
        }
    });
}

/// A pipe for the handler to wake the stopping thread: its read end, or
/// -1 when there's none (the thread then looks at the flag now and then).
fn wake_pipe() -> i32 {
    let mut fds = [-1; 2];
    // SAFETY: `fds` has room for the two descriptors pipe2 writes.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return -1;
    }
    // A full pipe must never block the handler: one byte is enough.
    // SAFETY: plain fcntl on a descriptor just made.
    unsafe {
        let flags = libc::fcntl(fds[1], libc::F_GETFL);
        libc::fcntl(fds[1], libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
    WAKE.store(fds[1], Ordering::SeqCst);
    fds[0]
}

/// Sleep until a stop signal arrives.
fn wait_for_stop(read_end: i32) {
    while !stop_requested() {
        if read_end < 0 {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        let mut byte = 0u8;
        // SAFETY: reads one byte into a local from a descriptor this
        // thread owns; it blocks until the handler writes.
        unsafe { libc::read(read_end, (&mut byte as *mut u8).cast(), 1) };
    }
}

#[cfg(test)]
mod child;

#[cfg(test)]
mod tests {
    use super::{child::send_when_ready, *};

    fn log() -> (Arc<Mutex<Vec<&'static str>>>, impl Fn(&'static str) -> Run) {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let r = Arc::clone(&ran);
        let hook = move |name: &'static str| -> Run {
            let r = Arc::clone(&r);
            Box::new(move || r.lock().unwrap().push(name))
        };
        (ran, hook)
    }

    #[test]
    fn a_quit_runs_only_the_exit_hooks_and_a_signal_runs_the_rest_too() {
        let (ran, hook) = log();
        let mut hooks = Hooks::default();
        hooks.add("banners", false, hook("banners"));
        hooks.add("logtime", true, hook("logtime"));
        let due = hooks.take(false);
        assert!(due.flush.is_empty());
        assert_eq!(run_groups(due, HOOKS_LIMIT, FLUSH_LIMIT), (true, true));
        assert_eq!(*ran.lock().unwrap(), ["banners"]);
        // Each runs once: the quit's are gone, the signal's still wait.
        hooks.add("banners", false, hook("banners again"));
        let due = hooks.take(true);
        assert_eq!((due.undo.len(), due.flush.len()), (1, 1));
        assert_eq!(run_groups(due, HOOKS_LIMIT, FLUSH_LIMIT), (true, true));
        let mut ran = ran.lock().unwrap().clone();
        ran.sort_unstable();
        assert_eq!(ran, ["banners", "banners again", "logtime"]);
        let due = hooks.take(true);
        assert!(due.undo.is_empty() && due.flush.is_empty());
    }

    #[test]
    fn registering_again_replaces_the_older_hook() {
        let (ran, hook) = log();
        let mut hooks = Hooks::default();
        hooks.add("logtime", true, hook("old"));
        hooks.add("logtime", true, hook("new"));
        assert!(run_within(hooks.take(true).flush, HOOKS_LIMIT));
        assert_eq!(*ran.lock().unwrap(), ["new"]);
    }

    #[test]
    fn a_stuck_or_panicking_hook_never_holds_up_the_exit() {
        let (ran, hook) = log();
        let panics: Run = Box::new(|| panic!("a broken hook"));
        assert!(run_within(vec![panics, hook("after")], HOOKS_LIMIT));
        assert_eq!(*ran.lock().unwrap(), ["after"]);
        let stuck: Run = Box::new(|| std::thread::sleep(Duration::from_secs(30)));
        let start = Instant::now();
        assert!(!run_within(vec![stuck], Duration::from_millis(100)));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_slow_logout_flush_never_keeps_the_banners_from_coming_back() {
        // The flush (Log time, the encrypted folders) waits until the
        // banners came back: run one after the other, it would never see
        // that happen.
        let (tell, told) = mpsc::channel();
        let saw = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&saw);
        let mut hooks = Hooks::default();
        hooks.add(
            "logtime",
            true,
            Box::new(move || {
                seen.store(
                    told.recv_timeout(Duration::from_secs(5)).is_ok(),
                    Ordering::SeqCst,
                );
                std::thread::sleep(Duration::from_millis(400));
            }),
        );
        hooks.add(
            "banners",
            false,
            Box::new(move || {
                let _ = tell.send(());
            }),
        );
        let start = Instant::now();
        let (undone, flushed) = run_groups(
            hooks.take(true),
            Duration::from_secs(5),
            Duration::from_millis(200),
        );
        assert!(undone, "the banners came back in time");
        assert!(!flushed, "the flush ran past its own limit");
        assert!(saw.load(Ordering::SeqCst), "both ran at once");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn only_a_stop_signal_or_a_lost_display_unless_quit_means_the_session_ends() {
        use Display::{Answers, Gone, Unknown};
        let asked = |d: Display| move || d;
        // (quit asked, stop signal, display) → the session ends.
        let cases = [
            (false, true, Answers, true),
            (true, true, Answers, true),
            (false, false, Gone, true),
            (true, false, Gone, false),
            (false, false, Answers, false),
            (false, false, Unknown, false),
        ];
        for (quit, signal, display, ends) in cases {
            assert_eq!(
                session_ends(quit, signal, asked(display)),
                ends,
                "quit={quit} signal={signal} display={display:?}"
            );
        }
        // A quit or a signal settles it without asking the display.
        assert!(!session_ends(true, false, || panic!("asked")));
        assert!(session_ends(false, true, || panic!("asked")));
    }

    /// Not a test of its own: the body of a copy of this test program that
    /// the tests below start, so they can stop it for real.
    #[test]
    fn child_stopped_in_some_way() {
        let Some((mode, out)) = child::child_mode() else {
            return;
        };
        lock(&HOOKS).0.clear();
        on_stop_signal("logtime", child::note(&out, "logtime"));
        on_exit("gnome-banners", child::note(&out, "banners"));
        watch_signals();
        match mode.as_str() {
            "signal" | "sigint" => child::ready_then_wait(&out),
            // Xlib, when its connection breaks.
            "exit" | "exit-cut" => std::process::exit(1),
            // Turn off, or an update's restart: the app says so, then
            // the loop ends.
            "quit" => {
                quitting();
                drop(RunOnDrop);
                std::process::exit(0);
            }
            // The window's loop ends with no one asking.
            "loop-ends" | "loop-ends-alive" => {
                drop(RunOnDrop);
                std::process::exit(0);
            }
            "panic" | "panic-gone" => {
                let _hooks = RunOnDrop;
                panic!("the window's loop broke");
            }
            "restart-old" => closing_after_an_update(&out),
            "restart-new" => {
                // Not the copy being closed: nothing of its own to undo.
                lock(&HOOKS).0.clear();
                // As `main` claims it in the copy an update started.
                let start = crate::instance::claim_settings(RESTART_WAIT);
                let first = matches!(start, Ok(crate::instance::Start::First));
                child::note(&out, if first { "first" } else { "running" })();
            }
            _ => (),
        }
    }

    /// The copy an update replaces, at its slowest: it holds the one-copy
    /// lock, takes a while to save what waits and close its window, then
    /// its banners' hook stalls (`gsettings` hanging) for the whole limit.
    fn closing_after_an_update(out: &std::path::Path) {
        assert!(matches!(
            crate::instance::claim(Duration::ZERO, false),
            Ok(crate::instance::Start::First)
        ));
        let noted = child::note(out, "banners");
        on_exit("gnome-banners", move || {
            noted();
            std::thread::sleep(HOOKS_LIMIT * 2);
        });
        child::ready(out);
        // Saving settings and Focus, syncing the encrypted folders, and
        // the window's loop winding down, on a loaded computer.
        std::thread::sleep(Duration::from_secs(8));
        quitting();
        drop(RunOnDrop);
        std::process::exit(0);
    }

    /// Start the child in `mode`, its display gone; `stop` gets its pid
    /// once it's ready.
    fn stop_child(mode: &str, stop: impl FnOnce(u32)) -> (Option<i32>, Vec<String>) {
        child::stop_child("shutdown::tests::child_stopped_in_some_way", mode, stop)
    }

    /// Start the child in `mode` on a display that answers.
    fn stop_child_on_live_display(mode: &str) -> (Option<i32>, Vec<String>) {
        let x = display::fake::FakeX::start(display::fake::Serve::Refuse);
        let test = "shutdown::tests::child_stopped_in_some_way";
        child::stop_child_on(test, mode, &x.display, |_| ())
    }

    fn every_hook() -> Vec<String> {
        vec!["banners".into(), "logtime".into()]
    }

    #[test]
    fn a_stop_signal_runs_every_hook_then_exits() {
        assert_eq!(
            stop_child("signal", send_when_ready("signal", libc::SIGTERM)),
            (Some(0), every_hook())
        );
    }

    #[test]
    fn ctrl_c_in_the_terminal_puts_the_banners_back_but_records_no_logout() {
        assert_eq!(
            stop_child("sigint", send_when_ready("sigint", libc::SIGINT)),
            (Some(130), vec!["banners".into()])
        );
    }

    #[test]
    fn exiting_as_the_display_goes_runs_every_hook() {
        // The display went away (logout) and Xlib called exit(1).
        assert_eq!(stop_child("exit", |_| ()), (Some(1), every_hook()));
    }

    #[test]
    fn exiting_while_the_display_still_answers_records_no_logout() {
        // Only Sauron's connection was cut (`xkill`): the session goes on.
        assert_eq!(
            stop_child_on_live_display("exit-cut"),
            (Some(1), vec!["banners".into()])
        );
    }

    #[test]
    fn the_window_s_loop_ending_as_the_display_goes_is_a_logout() {
        // At a logout the display can end the loop before any signal.
        assert_eq!(stop_child("loop-ends", |_| ()), (Some(0), every_hook()));
        let (code, ran) = stop_child("panic-gone", |_| ());
        assert_ne!(code, Some(0));
        assert_eq!(ran, every_hook());
    }

    #[test]
    fn an_update_s_new_copy_outwaits_the_old_one_s_slowest_exit() {
        // Each copy's private runtime folder, where the one-copy lock is.
        let runtime = std::env::temp_dir().join(format!("sauron-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&runtime);
        std::fs::create_dir(&runtime).unwrap();
        std::fs::set_permissions(
            &runtime,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let env = [("XDG_RUNTIME_DIR", runtime.as_path())];
        let test = "shutdown::tests::child_stopped_in_some_way";
        let mut new = None;
        let old = child::stop_child_with(test, "restart-old", child::NO_DISPLAY, &env, |_| {
            // The update starts the new copy once the old one runs.
            child::wait_until_ready("restart-old");
            new = Some(child::stop_child_with(
                test,
                "restart-new",
                child::NO_DISPLAY,
                &env,
                |_| (),
            ));
        });
        std::fs::remove_dir_all(&runtime).unwrap();
        // The old copy quit (no logout), and the new one took over from it
        // rather than leave no Sauron running.
        assert_eq!(old, (Some(0), vec!["banners".into()]));
        assert_eq!(new, Some((Some(0), vec!["first".into()])));
    }

    #[test]
    fn a_quit_or_a_panic_puts_the_banners_back_but_records_no_logout() {
        // Asked to quit: no logout, even with the display gone just then.
        assert_eq!(
            stop_child("quit", |_| ()),
            (Some(0), vec!["banners".into()])
        );
        assert_eq!(
            stop_child_on_live_display("loop-ends-alive"),
            (Some(0), vec!["banners".into()])
        );
        let (code, ran) = stop_child_on_live_display("panic");
        assert_ne!(code, Some(0));
        assert_eq!(ran, ["banners"]);
    }
}
