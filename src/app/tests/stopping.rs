//! Turning off, restarting and being stopped: quick, nothing typed is lost,
//! and what Sauron changed on the desktop is put back.

use super::*;
use crate::app::update::focus::FocusMsg as F;
use std::fs;

/// Quitting drops the async runtime, which waits for every task on its
/// blocking pool. Waits that never end (like listening for another copy
/// of Sauron) must run on their own threads, or quitting hangs.
#[test]
fn quitting_never_waits_for_endless_background_waits() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.spawn(async {
        let _ = off_runtime("endless wait", || {
            std::thread::sleep(Duration::from_secs(3600))
        })
        .await;
    });
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    drop(runtime);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn shutdown_does_not_wait_for_session_watch_or_off_runtime_tasks() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let _ = off_runtime("slow test", move || {
            let _ = started_tx.send(());
            std::thread::sleep(Duration::from_secs(30));
        })
        .await;
    });
    let (sess_tx, sess_rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _watcher = crate::sessions::watch(move |result| {
            let _ = tx.send(result);
        })
        .unwrap();
        let _ = rx.recv().await;
        let _ = sess_tx.send(());
        std::future::pending::<()>().await;
    });
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    sess_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let start = Instant::now();
    drop(rt);
    assert!(start.elapsed() < Duration::from_secs(1));
}

/// The library's harness for stopping a copy of the test program.
#[path = "../../shutdown/child.rs"]
mod child;

/// Not a test of its own: the body of a copy of this test program, armed
/// as `main` arms Sauron, that the test below stops for real. (In a test
/// build the banners' hook changes nothing: `restore_gnome_banners_before_exit` returns
/// at once, so the copy never touches the desktop's settings.)
#[test]
fn child_armed_as_main_arms_sauron() {
    let Some((mode, out)) = child::child_mode() else {
        return;
    };
    let _undo = arm_shutdown();
    // Added after the banners' hook, in the same group: it runs right after
    // it, which by then is taken out to run.
    let armed = sauron::shutdown::registered(GNOME_BANNERS_HOOK);
    let ran = child::note(&out, "banners");
    sauron::shutdown::on_exit("after-banners", move || {
        if armed && !sauron::shutdown::registered(GNOME_BANNERS_HOOK) {
            ran();
        }
    });
    match mode.as_str() {
        "armed-signal" => child::ready_then_wait(&out),
        "armed-panic" => panic!("the window's loop broke"),
        // Turn off Sauron, or an update's restart, before Log time handed
        // back its handle (its first look at the session still running, or
        // its records unreadable): its logout flush is armed all the same.
        "armed-quit" | "armed-update" => {
            let (mut app, home) = home_app(&mode);
            app.logtime.shutdown = None;
            sauron::shutdown::on_stop_signal("logtime", child::note(&out, "logout"));
            let _ = app.update(if mode == "armed-quit" {
                Msg::Quit
            } else {
                Msg::UpdateDownloaded(Ok(()))
            });
            drop(app);
            fs::remove_dir_all(home).unwrap();
        }
        _ => (),
    }
}

#[test]
fn turning_off_or_restarting_is_never_taken_for_a_logout() {
    // The window's loop then ends as the display goes (it reads as gone
    // here): still a quit, so no logout is recorded and the encrypted
    // folders stay as they are.
    let test = "app::tests::stopping::child_armed_as_main_arms_sauron";
    for mode in ["armed-quit", "armed-update"] {
        assert_eq!(
            child::stop_child(test, mode, |_| ()),
            (Some(0), vec!["banners".to_owned()]),
            "{mode}"
        );
    }
}

#[test]
fn gnome_s_banners_are_put_back_however_sauron_stops() {
    // `main` arms this before the window opens (were it to stop, its
    // `arm_shutdown` would go unused, which the lint check refuses): a stop
    // signal (a logout, `pkill`) and the end of the window's loop, even by a
    // panic, both run it.
    let test = "app::tests::stopping::child_armed_as_main_arms_sauron";
    let stop = child::send_when_ready("armed-signal", libc::SIGTERM);
    assert_eq!(
        child::stop_child(test, "armed-signal", stop),
        (Some(0), vec!["banners".to_owned()])
    );
    let (code, ran) = child::stop_child(test, "armed-panic", |_| ());
    assert_ne!(code, Some(0));
    assert_eq!(ran, ["banners"]);
}

/// The home folder of the copy below.
const EDITS_HOME: &str = "SAURON_TEST_EDITS_HOME";

/// Not a test of its own: a copy of this program, armed as `main` arms
/// Sauron, that has edits waiting when the test below stops it.
#[test]
fn child_with_focus_edits_waiting() {
    let Some((_, out)) = child::child_mode() else {
        return;
    };
    let _undo = arm_shutdown();
    let home = std::path::PathBuf::from(std::env::var_os(EDITS_HOME).unwrap());
    let (mut app, _) = App::new((AppPaths::from_home(home), Config::default(), Tab::Notes));
    flow(&mut app, F::NewTask("Study".into()));
    flow(&mut app, F::AddTask);
    let id = app
        .focus
        .tasks
        .iter()
        .find(|t| t.title == "Study")
        .unwrap()
        .id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    for _ in 0..119 {
        // One second goes by between two ticks.
        let ago = Instant::now() - Duration::from_secs(1);
        app.focus.last_tick = Some(ago);
        app.focus.tasks_dirty = app.focus.tasks_dirty.map(|_| ago);
        let _ = app.focus_tick();
    }
    assert_eq!(app.focus.task(id).unwrap().spent, 119);
    // Two notes: the one typed in before the open one waits too.
    for name in ["Lecture", "Lab"] {
        name_a_note(&mut app, name);
        flow(&mut app, F::NamingDone);
    }
    for name in ["Lecture", "Lab"] {
        click_note(&mut app, name);
        paste(&mut app, "just typed");
    }
    child::ready_then_wait(&out);
}

#[test]
fn a_logout_saves_what_was_just_typed_and_the_task_s_last_seconds() {
    let home = std::env::temp_dir().join(format!("sg-edits-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    let test = "app::tests::stopping::child_with_focus_edits_waiting";
    let env = [(EDITS_HOME, home.as_path())];
    let stop = child::send_when_ready("edits-signal", libc::SIGTERM);
    let (code, _) = child::stop_child_with(test, "edits-signal", child::NO_DISPLAY, &env, stop);
    assert_eq!(code, Some(0));
    let dir = sauron::focus::folder(&AppPaths::from_home(home.clone()).data_dir, None);
    let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap();
    assert_eq!(read("Lecture.md").trim(), "just typed");
    assert_eq!(read("Lab.md").trim(), "just typed");
    let tasks = sauron::focus::parse_tasks(&read("Tasks.md"));
    let study = tasks.iter().find(|t| t.title == "Study").unwrap();
    assert_eq!(study.spent, 119);
    fs::remove_dir_all(home).unwrap();
}
