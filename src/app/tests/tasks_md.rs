//! Tasks.md as the board reads and writes it: untitled cards, an unreadable
//! file, and the timer's seconds across conflicts.

use super::*;
use crate::app::update::focus::FocusMsg as F;
use sauron::focus::Section;
use std::{fs, time::Instant};

/// The clock as Focus and Home show it.
fn clock(app: &App) -> String {
    let s = app.focus.timer.shown();
    format!("{}:{:02}", s / 60, s % 60)
}

/// A running timer, then a `Tasks.md` that can't be read (not UTF-8).
fn running_then_unreadable(name: &str) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    let path = app.focus.dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    assert!(app.focus.timer.running);
    fs::write(&path, b"- [ ] caf\xe9\n").unwrap();
    app.focus.tasks_seen = None;
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app.tasks_paused());
    (app, home)
}

#[test]
fn an_unreadable_tasks_md_keeps_the_running_timer_on_the_focus_page() {
    let (mut app, home) = running_then_unreadable("paused-timer-focus");
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(&mut app, F::Inspector(true));
    flow(&mut app, F::Pane(crate::app::focus::Pane::Timer));
    let shown = window_texts(&app, WINDOW);
    assert!(
        shown.iter().any(|t| t.contains("Restore a readable")),
        "{shown:?}"
    );
    assert!(shown.contains(&clock(&app)), "the clock shows: {shown:?}");
    assert!(shown.iter().any(|t| t == "Pause"), "and Pause: {shown:?}");
    assert!(shown.iter().any(|t| t == "Reset"), "and Reset: {shown:?}");
    // Pause still works from here.
    flow(&mut app, F::Toggle);
    assert!(!app.focus.timer.running);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_unreadable_tasks_md_keeps_the_running_timer_on_home() {
    let (mut app, home) = running_then_unreadable("paused-timer-home");
    let _ = app.update(Msg::Tab(Tab::Home));
    let shown = window_texts(&app, WINDOW);
    assert!(
        shown.iter().any(|t| t.contains("Can't read Tasks.md")),
        "{shown:?}"
    );
    assert!(shown.contains(&clock(&app)), "the clock shows: {shown:?}");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_new_card_without_a_title_is_saved_under_its_first_words() {
    let (mut app, home) = home_app("untitled-card");
    let path = app.focus.dir.join("Tasks.md");
    fs::write(
        &path,
        "## To Do\n- [ ] Read\n\n## In Progress\n- [ ] Study\n",
    )
    .unwrap();
    app.focus_load();
    // In a list too: its tag alone would read back as a task named after it.
    flow(&mut app, F::List(Some("exam".into())));
    flow(&mut app, F::CreateTask(Some(Section::Now)));
    flow(&mut app, F::TaskDescription("Only mine".into()));
    flow(&mut app, F::TaskNewStep("A step".into()));
    flow(&mut app, F::TaskAddStep);
    app.focus_flush_now();
    let md = fs::read_to_string(&path).unwrap();
    assert!(md.contains("- [ ] Only mine #exam\n"), "{md}");
    app.focus_load();
    let titles: Vec<_> = app.focus.tasks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Read", "Only mine", "Study"]);
    // Nothing of it under the others.
    let others = app.focus.tasks.iter().filter(|t| t.title != "Only mine");
    assert!(others
        .into_iter()
        .all(|t| t.description.is_empty() && t.steps.is_empty()));
    // With nothing typed at all, it isn't.
    flow(&mut app, F::CreateTask(Some(Section::Now)));
    app.focus_flush_now();
    assert_eq!(fs::read_to_string(&path).unwrap(), md);
    app.focus_load();
    // Titled, it's saved with what was typed before.
    flow(&mut app, F::CreateTask(Some(Section::Now)));
    flow(&mut app, F::TaskDescription("Only mine".into()));
    flow(&mut app, F::TaskTitle("Write".into()));
    app.focus_flush_now();
    app.focus_load();
    let write = app.focus.tasks.iter().find(|t| t.title == "Write").unwrap();
    assert_eq!(write.description, "Only mine");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_title_ending_in_a_hashtag_with_no_list_is_kept_after_a_reload() {
    let (mut app, home) = home_app("hashtag-end");
    flow(&mut app, F::CreateTask(None));
    flow(&mut app, F::TaskTitle("Fix issue #bug".into()));
    flow(&mut app, F::FinishInlineTitle);
    app.focus_flush_now();
    app.focus_load();
    let t = app
        .focus
        .tasks
        .iter()
        .find(|t| t.title.starts_with("Fix issue"))
        .unwrap();
    assert_eq!(
        (t.title.as_str(), t.list.as_deref()),
        ("Fix issue #bug", None)
    );
    fs::remove_dir_all(home).unwrap();
}

/// The entry suspected the timer's seconds were added twice when a second
/// change came from elsewhere before Sauron saved. Each reload starts again
/// from the file, which doesn't have them yet, so they're added once.
#[test]
fn timer_seconds_are_counted_once_across_two_changes_made_elsewhere() {
    let (mut app, home) = home_app("seconds-once");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    for _ in 0..10 {
        app.focus.last_tick = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    }
    flow(&mut app, F::Toggle);
    assert_eq!(app.focus.task(id).unwrap().spent, 10);
    // A save that meets a change made elsewhere: a conflict.
    fs::write(&path, "- [ ] Study\n- [ ] Read\n").unwrap();
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    app.ticks = 1;
    let _ = app.focus_tick();
    assert!(dir.join("Tasks (Sauron conflict).md").exists());
    assert_eq!(app.focus.task(id).unwrap().spent, 10);
    // Changed elsewhere again before anything was saved here: read again.
    for (n, text) in [
        "- [ ] Study\n- [ ] Read\n- [ ] Write\n",
        "- [ ] Study\n- [ ] Read\n- [ ] Write\n- [ ] Rest\n",
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(&path, text).unwrap();
        app.focus.tasks_seen = None;
        app.ticks = 3;
        let _ = app.focus_tick();
        assert_eq!(app.focus.tasks.len(), 3 + n, "reloaded");
        assert_eq!(app.focus.task(id).unwrap().spent, 10, "reload {n}");
    }
    let _ = app.update(Msg::Quit);
    let saved = sauron::focus::parse_tasks(&fs::read_to_string(&path).unwrap());
    assert_eq!(saved[0].title, "Study");
    assert_eq!(saved[0].spent, 10);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn tasks_changed_elsewhere_go_to_a_copy_and_keep_timer_seconds() {
    let (mut app, home) = home_app("tasks-conflict");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study #math\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    for _ in 0..10 {
        app.focus.last_tick = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    }
    flow(&mut app, F::Toggle);
    flow(&mut app, F::NewTask("Write essay".into()));
    flow(&mut app, F::AddTask);
    fs::write(&path, "- [ ] Study #math\n- [ ] Read #physics\n").unwrap();
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let copy = fs::read_to_string(dir.join("Tasks (Sauron conflict).md")).unwrap();
    assert!(copy.contains("Write essay") && copy.contains("10s"));
    assert!(app.focus.error.contains("Tasks (Sauron conflict).md"));
    assert!(app.focus.tasks_dirty.is_none());
    assert!(app.focus.tasks.iter().any(|t| t.title == "Read"));
    assert!(!app.focus.tasks.iter().any(|t| t.title == "Write essay"));
    assert_eq!(app.focus.attached, Some(id));
    // Quitting keeps the timer's seconds in the other version.
    let _ = app.update(Msg::Quit);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("Read #physics") && saved.contains("Study #math ⏱ 10s"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_task_that_cant_be_saved_keeps_its_editor_open() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = home_app("task-save-fails");
    let dir = app.focus.dir.clone();
    fs::write(dir.join("Tasks.md"), "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::EditTask(id));
    app.modal = Some(Modal::FocusTask(id));
    flow(&mut app, F::TaskTitle("Study hard".into()));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    flow(&mut app, F::SaveTaskPopup);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(app.modal, Some(Modal::FocusTask(_))));
    let draft = app.focus.task_editor.as_ref().unwrap();
    assert!(draft.error.contains("Couldn't save"));
    assert!(draft.popup_dirty);
    // Once it can be written, Save works and closes it.
    flow(&mut app, F::SaveTaskPopup);
    assert!(app.modal.is_none());
    assert!(fs::read_to_string(dir.join("Tasks.md"))
        .unwrap()
        .contains("Study hard"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn unreadable_tasks_are_preserved_and_recover_after_repair() {
    let (mut app, home) = home_app("invalid-tasks");
    let path = app.focus.dir.join("Tasks.md");
    let original = b"- [ ] Existing\n- [ ] caf\xe9\n";
    fs::write(&path, original).unwrap();
    app.focus_load();
    assert!(app.focus.error.contains("Tasks.md"));
    let previous = app.focus.tasks.clone();
    flow(&mut app, F::Tick(previous[0].id));
    flow(&mut app, F::CreateTask(None));
    assert!(app.focus.inline_editing.is_none());
    flow(&mut app, F::NewTask("New".into()));
    flow(&mut app, F::AddTask);
    assert_eq!(app.focus.tasks, previous);
    assert!(app.focus.tasks_dirty.is_none());
    app.focus_flush_now();
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, "- [ ] Restored\n").unwrap();
    app.focus.tasks_seen = fs::metadata(&path).unwrap().modified().ok();
    app.ticks = 3;
    let _ = app.focus_tick();
    assert_eq!(app.focus.tasks[0].title, "Restored");
    assert!(app.focus.error.is_empty());
    fs::remove_dir_all(home).unwrap();
}

/// Makes `Tasks.md` unreadable (not UTF-8) and lets the next check see it.
fn break_tasks_file(app: &mut App) -> Vec<u8> {
    let bad = b"- [ ] caf\xe9\n".to_vec();
    fs::write(app.focus.dir.join("Tasks.md"), &bad).unwrap();
    app.focus.tasks_seen = None;
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app.tasks_paused());
    bad
}

/// Writes a readable `Tasks.md` without changing what the tick compares,
/// as a permissions fix wouldn't either.
fn repair_tasks_file(app: &mut App, text: &str) {
    let path = app.focus.dir.join("Tasks.md");
    fs::write(&path, text).unwrap();
    app.focus.tasks_seen = fs::metadata(&path).unwrap().modified().ok();
}

#[test]
fn a_task_popup_says_editing_is_paused_and_resumes_once_tasks_md_reads_again() {
    use crate::app::update::focus::TASKS_PAUSED;
    let (mut app, home) = home_app("paused-popup");
    let path = app.focus.dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::EditTask(id));
    app.modal = Some(Modal::FocusTask(id));
    let bad = break_tasks_file(&mut app);
    assert!(app.focus.error.contains("paused"));
    // Typing in the open popup changes nothing that couldn't be saved.
    flow(&mut app, F::TaskTitle("Study hard".into()));
    flow(&mut app, F::TaskDelete);
    app.focus.task_editor.as_mut().unwrap().delete_armed = Some(a_moment_ago());
    flow(&mut app, F::TaskDelete);
    assert_eq!(app.focus.tasks[0].title, "Study");
    assert_eq!(app.focus.task_editor.as_ref().unwrap().title, "Study");
    assert!(app.focus.tasks_dirty.is_none());
    // Changes typed before the pause: Save stays open and says why.
    app.focus.task_editor.as_mut().unwrap().popup_dirty = true;
    flow(&mut app, F::SaveTaskPopup);
    assert!(matches!(app.modal, Some(Modal::FocusTask(_))));
    assert_eq!(app.focus.task_editor.as_ref().unwrap().error, TASKS_PAUSED);
    app.focus_flush_now();
    assert_eq!(fs::read(&path).unwrap(), bad);
    // Fixed: the tasks load and the pause ends, without a restart.
    repair_tasks_file(&mut app, "- [ ] Study\n- [ ] Read\n");
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(!app.tasks_paused());
    assert!(app.focus.error.is_empty());
    assert_eq!(app.focus.tasks.len(), 2);
    let draft = app.focus.task_editor.as_ref().unwrap();
    assert_eq!(draft.id, id);
    assert!(draft.error.is_empty());
    // Editing works again.
    flow(&mut app, F::TaskTitle("Study hard".into()));
    flow(&mut app, F::SaveTaskPopup);
    assert!(app.modal.is_none());
    assert!(fs::read_to_string(&path).unwrap().contains("Study hard"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn edits_waiting_while_tasks_md_is_unreadable_go_to_a_copy_not_over_it() {
    let (mut app, home) = home_app("paused-pending");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::EditTask(id));
    flow(&mut app, F::TaskTitle("Study hard".into()));
    // Unreadable before the edit was saved: it waits, and the pause is shown.
    let bad = b"- [ ] caf\xe9\n";
    fs::write(&path, bad).unwrap();
    app.focus_load();
    assert!(app.tasks_paused());
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app.tasks_paused());
    assert!(app.focus.tasks_dirty.is_some());
    assert_eq!(fs::read(&path).unwrap(), bad);
    assert!(!dir.join("Tasks (Sauron conflict).md").exists());
    // Readable again, changed meanwhile: that version stays, the edit is copied.
    repair_tasks_file(&mut app, "- [ ] Theirs\n");
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(!app.tasks_paused());
    assert!(app.focus.tasks_dirty.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "- [ ] Theirs\n");
    let copy = fs::read_to_string(dir.join("Tasks (Sauron conflict).md")).unwrap();
    assert!(copy.contains("Study hard"));
    assert!(app.focus.error.contains("Tasks (Sauron conflict).md"));
    assert_eq!(app.focus.tasks[0].title, "Theirs");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn quitting_while_tasks_are_paused_keeps_waiting_edits_in_a_copy() {
    let (mut app, home) = home_app("paused-quit");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::EditTask(id));
    flow(&mut app, F::TaskTitle("Study hard".into()));
    let bad = b"- [ ] caf\xe9\n";
    fs::write(&path, bad).unwrap();
    app.focus_load();
    let _ = app.update(Msg::Quit);
    assert_eq!(fs::read(&path).unwrap(), bad);
    let copy = fs::read_to_string(dir.join("Tasks (Sauron conflict).md")).unwrap();
    assert!(copy.contains("Study hard"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn quitting_while_tasks_are_paused_keeps_the_timer_s_seconds_in_a_copy() {
    let (mut app, home) = home_app("paused-timer-quit");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    assert!(app.focus.timer.running);
    let bad = break_tasks_file(&mut app);
    // 90 s of timer while paused, 5 s a tick (what one tick takes at most),
    // without the pause checks: the tick never marks them to be saved.
    let _ = app.focus.timer.advance(0.);
    for _ in 0..18 {
        app.ticks = 1;
        app.focus.last_tick = Some(Instant::now() - Duration::from_secs(5));
        let _ = app.focus_tick();
    }
    assert!(app.tasks_paused());
    assert!(app.focus.tasks_dirty.is_none());
    let spent = app.focus.task(id).unwrap().spent;
    assert!(spent >= 85, "{spent}");
    let _ = app.update(Msg::Quit);
    assert_eq!(fs::read(&path).unwrap(), bad, "never written over");
    let copy = fs::read_to_string(dir.join("Tasks (Sauron conflict).md")).unwrap();
    let saved = sauron::focus::parse_tasks_doc(&copy).tasks;
    assert_eq!(saved.len(), 1, "{copy}");
    assert_eq!(saved[0].spent, spent, "{copy}");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_edit_made_after_tasks_md_lost_its_read_permission_goes_to_a_copy() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = home_app("paused-eacces");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    // No permission to read it any more (a change that needn't touch its
    // modification time).
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read(&path).is_ok();
    flow(&mut app, F::EditTask(id));
    flow(&mut app, F::TaskTitle("Study hard".into()));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    for t in 1..=3 {
        app.ticks = t;
        let _ = app.focus_tick();
    }
    let paused = app.tasks_paused();
    let error = app.focus.error.clone();
    let _ = app.update(Msg::Quit);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let on_disk = fs::read_to_string(&path).unwrap();
    let copy = fs::read_to_string(dir.join("Tasks (Sauron conflict).md"));
    fs::remove_dir_all(home).unwrap();
    if readable {
        // Run as root: permissions don't keep it from being read.
        return;
    }
    assert_eq!(on_disk, "- [ ] Study\n");
    assert!(copy.unwrap().contains("Study hard"), "the edit is kept");
    assert!(paused, "editing pauses");
    assert!(error.contains("Tasks (Sauron conflict).md"), "{error}");
}

#[test]
fn an_edit_sent_to_a_copy_as_tasks_md_breaks_is_still_named_once_it_reads_again() {
    let (mut app, home) = home_app("paused-autosave");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::EditTask(id));
    app.modal = Some(Modal::FocusTask(id));
    flow(&mut app, F::TaskTitle("Study hard".into()));
    // Unreadable before the autosave: the edit goes to a copy, not over it.
    let bad = b"- [ ] caf\xe9\n";
    fs::write(&path, bad).unwrap();
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    app.ticks = 1;
    let _ = app.focus_tick();
    assert!(app.tasks_paused());
    assert_eq!(fs::read(&path).unwrap(), bad);
    let copy = fs::read_to_string(dir.join("Tasks (Sauron conflict).md")).unwrap();
    assert!(copy.contains("Study hard"));
    // The pause checks keep saying where the edit went.
    for _ in 0..3 {
        app.ticks = 3;
        let _ = app.focus_tick();
        assert!(app.tasks_paused());
        assert!(app.focus.error.contains("paused"));
        assert!(app.focus.error.contains("Tasks (Sauron conflict).md"));
    }
    // Fixed: that version loads, and Focus still names the copy (the
    // popup, its task gone, shows the same notice).
    repair_tasks_file(&mut app, "- [ ] Study\n");
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(!app.tasks_paused());
    assert_eq!(app.focus.tasks[0].title, "Study");
    assert!(app.focus.error.contains("Tasks (Sauron conflict).md"));
    assert!(!app.focus.error.contains("paused"));
    // Told once: later checks don't bring it back after it's gone.
    app.focus.error.clear();
    app.focus.tasks_seen = None;
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app.focus.error.is_empty());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_open_popup_names_the_copy_its_edit_went_to_once_tasks_md_reads_again() {
    let (mut app, home) = home_app("paused-autosave-popup");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::EditTask(id));
    app.modal = Some(Modal::FocusTask(id));
    flow(&mut app, F::TaskDate("2026-12-31".into()));
    fs::write(&path, b"- [ ] caf\xe9\n").unwrap();
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    app.ticks = 1;
    let _ = app.focus_tick();
    assert!(app.tasks_paused());
    assert!(fs::read_to_string(dir.join("Tasks (Sauron conflict).md"))
        .unwrap()
        .contains("2026-12-31"));
    repair_tasks_file(&mut app, "- [ ] Study\n");
    app.ticks = 3;
    let _ = app.focus_tick();
    // The same task stays open, without the date, and says where it went.
    let draft = app.focus.task_editor.as_ref().unwrap();
    assert_eq!(draft.id, id);
    assert!(draft.date.is_empty());
    assert!(draft.error.contains("Tasks (Sauron conflict).md"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn hashtag_title_survives_save_and_reload_in_a_list() {
    let (mut app, home) = home_app("tag-title");
    for list in [None, Some("exam".to_string())] {
        flow(&mut app, F::List(list.clone()));
        flow(&mut app, F::CreateTask(None));
        flow(&mut app, F::TaskTitle("#Homework".into()));
        flow(&mut app, F::FinishInlineTitle);
        app.focus_flush_now();
        app.focus_load();
        assert!(app
            .focus
            .tasks
            .iter()
            .any(|t| t.title == "#Homework" && t.list == list));
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn duplicate_titles_keep_the_timer_and_unsaved_seconds_after_refresh_and_quit() {
    let (mut app, home) = home_app("timer-refresh");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study #math\n- [ ] Study #physics\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[1].id;
    flow(&mut app, F::EditTask(id));
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    for _ in 0..10 {
        app.focus.last_tick = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    }
    flow(&mut app, F::Toggle);
    assert_eq!(app.focus.task(id).unwrap().spent, 10);
    assert!(!fs::read_to_string(&path).unwrap().contains("10s"));
    fs::write(dir.join("New.md"), "a new note").unwrap();
    app.ticks = 3;
    let _ = app.focus_tick();
    assert_eq!(app.focus.attached, Some(id));
    fs::write(&path, "- [ ] Study #physics\n- [ ] Study #math\n").unwrap();
    app.focus.tasks_seen = None;
    let _ = app.focus_tick();
    assert_eq!(
        app.focus.attached_task().unwrap().list.as_deref(),
        Some("physics")
    );
    assert_eq!(app.focus.task_editor.as_ref().unwrap().id, id);
    let _ = app.update(Msg::Quit);
    app.focus_load();
    assert_eq!(app.focus.tasks[0].list.as_deref(), Some("physics"));
    assert_eq!(app.focus.tasks[0].spent, 10);
    assert_eq!(app.focus.tasks[1].spent, 0);
    fs::remove_dir_all(home).unwrap();
}

/// New task, `typed` into its title key by key, then `end`: the titles on
/// the board and in Tasks.md. `saved`: it was saved before the end.
fn new_task(name: &str, typed: &[&str], saved: bool, end: Msg) -> (Vec<String>, Vec<String>) {
    let (mut app, home) = home_app(name);
    let dir = app.focus.dir.clone();
    write_note(&dir, "Tasks.md", "- [ ] Old\n");
    app.focus_load();
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(&mut app, F::CreateTask(None));
    for t in typed {
        flow(&mut app, F::TaskTitle((*t).into()));
    }
    if saved {
        second_later(&mut app);
    }
    let _ = app.update(end);
    assert!(app.focus.inline_editing.is_none());
    let titles = |t: &[sauron::focus::Task]| {
        t.iter()
            .map(|t| t.title.clone())
            .filter(|t| t != "Old")
            .collect::<Vec<_>>()
    };
    let board = titles(&app.focus.tasks);
    second_later(&mut app);
    let md = fs::read_to_string(dir.join("Tasks.md")).unwrap();
    fs::remove_dir_all(home).unwrap();
    (board, titles(&sauron::focus::parse_tasks(&md)))
}

#[test]
fn a_new_card_cancelled_or_left_without_a_title_goes_away() {
    let cancel = || Msg::Flow(F::CancelInlineTitle);
    let enter = || Msg::Flow(F::FinishInlineTitle);
    let cleared = &["B", "Bu", "Buy", "Bu", "B", ""][..];
    let none = (vec![], vec![]);
    for (i, (typed, end)) in [
        (&[][..], cancel()),
        (cleared, cancel()),
        (cleared, enter()),
        (cleared, Msg::Close),
        (cleared, Msg::Flow(F::CloseTaskEditor)),
        (&["Buy"], cancel()),
        (&["Buy"], Msg::Close),
    ]
    .into_iter()
    .enumerate()
    {
        for saved in [false, true] {
            let got = new_task(&format!("card-{i}-{saved}"), typed, saved, end.clone());
            assert_eq!(got, none, "case {i}, saved before: {saved}");
        }
    }
    let kept = (vec!["Buy".to_owned()], vec!["Buy".to_owned()]);
    assert_eq!(new_task("card-enter", &["Buy"], false, enter()), kept);
}

/// Esc drops a card just begun, not what was written in it.
#[test]
fn esc_keeps_a_new_card_with_a_description() {
    let (mut app, home) = home_app("card-described");
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(&mut app, F::CreateTask(None));
    flow(&mut app, F::TaskTitle("Buy".into()));
    flow(&mut app, F::TaskDescription("Milk and bread".into()));
    let _ = app.update(Msg::Close);
    assert!(app.focus.inline_editing.is_none() && app.focus.task_editor.is_none());
    let kept = app.focus.tasks.iter().find(|t| t.title == "Buy").unwrap();
    assert_eq!(kept.description, "Milk and bread");
    fs::remove_dir_all(home).unwrap();
}

/// Closing the editor while Tasks.md can't be read isn't an edit: nothing
/// goes to a conflict copy once it can.
#[test]
fn closing_a_new_card_while_tasks_are_paused_leaves_no_conflict_copy() {
    let (mut app, home) = home_app("card-paused");
    let dir = app.focus.dir.clone();
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(&mut app, F::CreateTask(None));
    flow(&mut app, F::TaskTitle("Buy".into()));
    second_later(&mut app);
    let saved = fs::read_to_string(dir.join("Tasks.md")).unwrap();
    fs::write(dir.join("Tasks.md"), [0xff, 0xfe]).unwrap();
    second_later(&mut app);
    assert!(app.tasks_paused());
    flow(&mut app, F::CloseTaskEditor);
    let repaired = saved.replace("Buy", "Buy milk");
    fs::write(dir.join("Tasks.md"), repaired).unwrap();
    second_later(&mut app);
    assert!(app.focus.tasks.iter().any(|t| t.title == "Buy milk"));
    assert!(!dir.join("Tasks (Sauron conflict).md").exists());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn esc_on_another_page_leaves_a_new_card_and_its_title() {
    let (mut app, home) = home_app("card-elsewhere");
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(&mut app, F::CreateTask(None));
    flow(&mut app, F::TaskTitle("Buy".into()));
    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.update(Msg::Close);
    assert!(app.focus.tasks.iter().any(|t| t.title == "Buy"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_task_whose_title_is_cleared_gets_back_the_one_it_had() {
    let (mut app, home) = home_app("title-cleared");
    let dir = app.focus.dir.clone();
    write_note(&dir, "Tasks.md", "- [ ] Exam\n");
    app.focus_load();
    let _ = app.update(Msg::Tab(Tab::Focus));
    let id = app.focus.tasks[0].id;
    let clear = |app: &mut App| {
        for t in ["Exa", "E", ""] {
            flow(app, F::TaskTitle(t.into()));
            second_later(app);
        }
        flow(app, F::CloseTaskEditor);
        second_later(app);
    };
    let saved = || fs::read_to_string(dir.join("Tasks.md")).unwrap();
    flow(&mut app, F::EditTask(id));
    clear(&mut app);
    assert!(saved().contains("- [ ] Exam\n"), "{}", saved());
    // Renamed and picked again, that's the title it goes back to.
    flow(&mut app, F::EditTask(id));
    flow(&mut app, F::TaskTitle("Exam 2".into()));
    flow(&mut app, F::EditTask(id));
    clear(&mut app);
    assert!(saved().contains("- [ ] Exam 2\n"), "{}", saved());
    // A card just added is a task like the others.
    flow(&mut app, F::CreateTask(None));
    flow(&mut app, F::TaskTitle("Buy".into()));
    flow(&mut app, F::FinishInlineTitle);
    clear(&mut app);
    assert!(saved().contains("- [ ] Buy\n"), "{}", saved());
    fs::remove_dir_all(home).unwrap();
}
