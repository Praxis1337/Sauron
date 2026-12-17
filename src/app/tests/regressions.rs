use super::*;
use crate::app::update::focus::FocusMsg as F;
use iced::widget::text_editor::{Action, Edit};
use sauron::share::{PeerInfo, ShareCmd, ShareEvent};
use std::fs;

fn flow(app: &mut App, msg: F) {
    let _ = app.update(Msg::Flow(msg));
}

fn paste(app: &mut App, text: &str) {
    flow(
        app,
        F::Edit(Action::Edit(Edit::Paste(text.to_string().into()))),
    );
}

#[test]
fn autosave_leaves_other_notes_and_external_deletions_alone() {
    let (mut app, home) = home_app("external-notes");
    let dir = app.focus.dir.clone();
    for name in ["One.md", "Two.md", "Three.md"] {
        fs::write(dir.join(name), "original").unwrap();
    }
    app.focus_load();
    flow(&mut app, F::OpenLink("One".into()));
    flow(&mut app, F::Read(false));
    paste(&mut app, "local");
    fs::write(dir.join("Two.md"), "external").unwrap();
    fs::remove_file(dir.join("Three.md")).unwrap();
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(fs::read_to_string(dir.join("One.md"))
        .unwrap()
        .contains("local"));
    assert_eq!(fs::read_to_string(dir.join("Two.md")).unwrap(), "external");
    assert!(!dir.join("Three.md").exists());
    assert_eq!(app.focus.notes.len(), 2);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn editing_the_same_note_elsewhere_keeps_both_versions_and_unsticks_saving() {
    let (mut app, home) = home_app("note-conflict");
    let dir = app.focus.dir.clone();
    let path = dir.join("Plans.md");
    fs::write(&path, "original").unwrap();
    app.focus_load();
    paste(&mut app, "new text");
    fs::write(&path, "external").unwrap();
    // The delete stops once, to show where the edits went.
    flow(&mut app, F::TrashNote("Plans".into()));
    assert_eq!(fs::read_to_string(&path).unwrap(), "external");
    let copy = dir.join("Plans (Sauron conflict).md");
    assert!(fs::read_to_string(&copy).unwrap().contains("new text"));
    let note = |app: &App, path: &str| app.focus.notes.iter().find(|n| n.path() == path).cloned();
    assert_eq!(note(&app, "Plans").unwrap().text, "external");
    assert!(note(&app, "Plans (Sauron conflict)")
        .unwrap()
        .text
        .contains("new text"));
    assert_eq!(app.focus.editor.text().trim(), "external");
    assert!(app.focus.error.contains("Plans (Sauron conflict).md"));
    assert!(app.focus.notes_dirty.is_none());
    // Nothing is stuck: edits save, and delete works.
    paste(&mut app, "more ");
    app.focus_flush_now();
    assert!(fs::read_to_string(&path).unwrap().contains("more"));
    flow(&mut app, F::TrashNote("Plans".into()));
    assert!(!path.exists());
    assert!(copy.exists());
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
fn clean_files_refresh_while_another_note_has_edits() {
    let (mut app, home) = home_app("refresh-dirty");
    let dir = app.focus.dir.clone();
    for name in ["One.md", "Two.md"] {
        fs::write(dir.join(name), "original").unwrap();
    }
    app.focus_load();
    flow(&mut app, F::OpenLink("One".into()));
    flow(&mut app, F::Read(false));
    paste(&mut app, "local ");
    fs::write(dir.join("Two.md"), "external").unwrap();
    // A new file too, as one write can land within the same file time.
    fs::write(dir.join("Three.md"), "new").unwrap();
    fs::write(dir.join("Tasks.md"), "- [ ] From Obsidian\n").unwrap();
    app.focus.tasks_seen = None;
    app.focus.notes_dirty = Some(Instant::now());
    app.ticks = 3;
    let _ = app.focus_tick();
    let text = |app: &App, path: &str| {
        app.focus
            .notes
            .iter()
            .find(|n| n.path() == path)
            .unwrap()
            .text
            .clone()
    };
    assert_eq!(text(&app, "Two"), "external");
    assert_eq!(text(&app, "Three"), "new");
    assert!(text(&app, "One").contains("local"));
    assert!(app.focus.editor.text().contains("local"));
    assert!(app.focus.notes_dirty.is_some());
    assert_eq!(app.focus.tasks[0].title, "From Obsidian");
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
fn trash_and_restore_include_pending_edits() {
    let (mut app, home) = home_app("pending-trash");
    flow(&mut app, F::NewNote);
    flow(&mut app, F::NamingDraft("Plans".into()));
    flow(&mut app, F::NamingDone);
    paste(&mut app, "Latest draft");
    flow(&mut app, F::TrashNote("Plans".into()));
    let item = app.focus.trash[0].file.clone();
    flow(&mut app, F::RestoreNote(item));
    assert_eq!(app.focus.notes[0].text.trim(), "Latest draft");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn missing_markdown_link_creates_the_same_file_it_resolves() {
    let (mut app, home) = home_app("md-link");
    flow(&mut app, F::OpenLink("School/Ideas.md#Heading".into()));
    app.focus_flush_now();
    flow(&mut app, F::OpenLink("School/Ideas.md".into()));
    assert_eq!(app.focus.notes.len(), 1);
    assert!(app.focus.dir.join("School/Ideas.md").is_file());
    assert!(!app.focus.dir.join("School/Ideas.md.md").exists());
    flow(&mut app, F::OpenLink("Tasks.md".into()));
    assert_eq!(app.tab, Tab::Focus);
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

#[test]
fn share_code_confirmation_uses_the_visible_selection() {
    let (mut app, home) = home_app("share-confirm");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.share.cmd = Some(tx.into());
    let peer = PeerInfo {
        host: "test".into(),
        user: "peer".into(),
        ip: "127.0.0.1".parse().unwrap(),
        tcp_port: 4242,
        relation: "local".into(),
        receiving: true,
    };
    let path = home.join("removed.txt");
    fs::write(&path, "demo").unwrap();
    let _ = app.update(Msg::ShareFilesChosen(Ok(Some(vec![path]))));
    let _ = app.update(Msg::ShareAskSend(peer.clone()));
    assert!(app.share.pin_target.is_some());
    let _ = app.update(Msg::ShareRemoveStaged(0));
    let _ = app.update(Msg::SharePinChanged("123456".into()));
    let _ = app.update(Msg::ShareConfirmSend);
    assert!(rx.try_recv().is_err());
    assert!(app.share.pin_target.is_none());

    let _ = app.update(Msg::ShareToggleTextMode(true));
    let _ = app.update(Msg::ShareTextChanged("old".into()));
    let _ = app.update(Msg::ShareAskSend(peer));
    let _ = app.update(Msg::ShareTextChanged("corrected".into()));
    let _ = app.update(Msg::SharePinChanged("123456".into()));
    let _ = app.update(Msg::ShareConfirmSend);
    assert!(matches!(
        rx.try_recv(),
        Ok(ShareCmd::SendText { text, .. }) if text == "corrected"
    ));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn unavailable_vault_blocks_both_manual_and_automatic_file_receipt() {
    let (mut app, home) = home_app("vault-unavailable");
    app.c.share_encrypt_vault = true;
    app.c.share_auto_accept = true;
    app.c.save_atomic(&app.p).unwrap();
    app.c = Config::load(&app.p).unwrap();
    app.count = Ok(1);
    app.helper_ready = false;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.share.cmd = Some(tx.into());
    let _ = app.update(Msg::ShareEvent(ShareEvent::IncomingOffer {
        id: 2,
        peer_host: "test".into(),
        peer_ip: "127.0.0.1".parse().unwrap(),
        name: "demo.txt".into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 10,
        paired: true,
    }));
    assert!(app.share.banner.as_ref().unwrap().0.contains("unavailable"));
    assert!(rx.try_recv().is_err());
    let _ = app.update(Msg::ShareAccept(2));
    assert!(app.share_uses_vault() && app.share_vault_locked());
    assert_eq!(app.share.save_dir, home.join("Sauron-Share"));
    assert!(app.share.banner.as_ref().unwrap().1);
    assert!(app.share.pending_vault_accept.is_none());
    assert!(rx.try_recv().is_err());
    let _ = app.update(Msg::ShareToggleVaultEncrypt(false));
    assert!(!app.share_uses_vault());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn monitor_counts_screenshot_and_device_checks_independently() {
    let (mut app, home) = home_app("monitor-state");
    for key in [
        Switch::Vnc,
        Switch::Ssh,
        Switch::Tools,
        Switch::Sessions,
        Switch::Processes,
    ] {
        let _ = app.update(Msg::Toggle(key, false));
    }
    let _ = app.update(Msg::Toggle(Switch::Screenshots, false));
    assert!(app.active());
    let _ = app.update(Msg::Toggle(Switch::Devices, false));
    assert!(!app.active());
    let _ = app.update(Msg::Toggle(Switch::Screenshots, true));
    assert!(app.active());
    let _ = app.update(Msg::Toggle(Switch::Monitoring, false));
    assert!(!app.active());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_request_raises_the_window_and_navigates() {
    let (mut app, home) = home_app("open-settings");
    app.focused = false;
    let _ = app.update(Msg::ShowSettings);
    assert_eq!(app.tab, Tab::Settings);
    assert!(app.focused);
    fs::remove_dir_all(home).unwrap();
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
    let test = "app::tests::regressions::child_armed_as_main_arms_sauron";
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
    let test = "app::tests::regressions::child_armed_as_main_arms_sauron";
    let stop = child::send_when_ready("armed-signal", libc::SIGTERM);
    assert_eq!(
        child::stop_child(test, "armed-signal", stop),
        (Some(0), vec!["banners".to_owned()])
    );
    let (code, ran) = child::stop_child(test, "armed-panic", |_| ());
    assert_ne!(code, Some(0));
    assert_eq!(ran, ["banners"]);
}
