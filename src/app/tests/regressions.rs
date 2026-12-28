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
    let paste = |text: &str| {
        Msg::ShareTextEdit(Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))))
    };
    let _ = app.update(paste("old"));
    let _ = app.update(Msg::ShareAskSend(peer));
    let _ = app.update(Msg::ShareTextEdit(Action::SelectAll));
    let _ = app.update(paste("corrected"));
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

fn write_note(dir: &std::path::Path, file: &str, text: &str) {
    let p = dir.join(file);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// Another app writes `file`, at a time of its own.
fn write_outside(dir: &std::path::Path, file: &str, text: &str) {
    write_note(dir, file, text);
    let later = std::time::SystemTime::now() + Duration::from_secs(2);
    let f = fs::File::options().write(true).open(dir.join(file));
    f.unwrap().set_modified(later).unwrap();
}

fn at(app: &App, path: &str) -> usize {
    app.focus
        .notes
        .iter()
        .position(|n| n.path() == path)
        .unwrap_or_else(|| panic!("no note {path}"))
}

fn open_path(app: &App) -> String {
    app.focus.notes[app.focus.note].path()
}

/// A click on a note's row: press, then let go.
fn click_note(app: &mut App, path: &str) {
    let i = at(app, path);
    flow(app, F::NotePress(i));
    flow(app, F::NoteRelease);
}

/// A click in the open note's text.
fn click_text(app: &mut App) {
    flow(app, F::Edit(Action::Click(iced::Point::new(5., 5.))));
}

/// New note in the list, `name` typed for it but not entered.
fn name_a_note(app: &mut App, name: &str) {
    flow(app, F::NewNoteIn(String::new()));
    flow(app, F::NamingDraft(name.into()));
}

/// The once-a-second tick, a second after the last edit.
fn second_later(app: &mut App) {
    let ago = Instant::now() - Duration::from_secs(1);
    if app.focus.tasks_dirty.is_some() {
        app.focus.tasks_dirty = Some(ago);
    }
    if app.focus.notes_dirty.is_some() {
        app.focus.notes_dirty = Some(ago);
    }
    app.ticks = 3;
    let _ = app.focus_tick();
}

#[test]
fn a_name_typed_in_the_list_is_taken_by_going_on_to_something_else() {
    let (mut app, home) = home_app("name-taken");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Other.md", "other");
    app.focus_load();

    // Clicking into the text, not scrolling it.
    name_a_note(&mut app, "Exam plan");
    flow(&mut app, F::Edit(Action::Scroll { lines: 2 }));
    assert!(app.focus.naming);
    click_text(&mut app);
    assert!(!app.focus.naming && dir.join("Exam plan.md").is_file());
    paste(&mut app, "chapter 1");
    second_later(&mut app);
    let text = fs::read_to_string(dir.join("Exam plan.md")).unwrap();
    assert_eq!(text.trim(), "chapter 1");

    // Opening another note, and leaving the page.
    name_a_note(&mut app, "Maths");
    click_note(&mut app, "Other");
    assert_eq!(open_path(&app), "Other");
    assert!(dir.join("Maths.md").is_file());
    name_a_note(&mut app, "Physics");
    let _ = app.update(Msg::Tab(Tab::Home));
    assert!(!app.focus.naming && dir.join("Physics.md").is_file());
    // Quitting.
    let _ = app.update(Msg::Tab(Tab::Notes));
    name_a_note(&mut app, "Chemistry");
    app.focus_flush_now();
    assert!(dir.join("Chemistry.md").is_file());
    assert!(!dir.join("Untitled.md").exists());

    // The name it was given counts once writing starts; untouched, the note
    // goes away.
    let _ = app.update(Msg::Tab(Tab::Notes));
    let count = app.focus.notes.len();
    flow(&mut app, F::NewNoteIn(String::new()));
    click_note(&mut app, "Other");
    assert_eq!(app.focus.notes.len(), count);
    flow(&mut app, F::NewNoteIn(String::new()));
    click_text(&mut app);
    assert!(!app.focus.naming && open_path(&app) == "Untitled");

    // Esc drops the name typed, never the text.
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Dropped".into()));
    let _ = app.update(Msg::Close);
    assert!(!app.focus.naming && open_path(&app) == "Untitled");
    fs::remove_dir_all(home).unwrap();
}

/// The menu of the row being named: the name typed is taken first, and it's
/// still that note that's meant.
#[test]
fn a_note_being_named_can_be_trashed_or_moved_from_its_menu() {
    let (mut app, home) = home_app("name-menu");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Other.md", "other");
    app.focus_load();
    name_a_note(&mut app, "Exam plan");
    flow(&mut app, F::MoveNote("Untitled".into(), "School".into()));
    assert!(dir.join("School/Exam plan.md").is_file());
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Maths".into()));
    flow(&mut app, F::TrashNote("School/Exam plan".into()));
    assert!(!dir.join("School/Exam plan.md").exists() && !dir.join("School/Maths.md").exists());
    // A new note without a name goes away, and nothing else with it.
    flow(&mut app, F::NewNoteIn(String::new()));
    flow(&mut app, F::TrashNote("Untitled".into()));
    assert_eq!(app.focus.notes.len(), 1);
    assert!(dir.join("Other.md").is_file());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_name_a_note_cant_have_is_refused_with_the_reason_and_the_text_stays() {
    let (mut app, home) = home_app("name-refused");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Other.md", "other");
    app.focus_load();
    let told = |why: &str, name: &str| {
        assert!(why.contains("Untitled") && why.contains(name), "{why}");
        assert!(why.contains("Names can't have"), "{why}");
    };

    name_a_note(&mut app, "Maths: 1");
    click_text(&mut app);
    paste(&mut app, "chapter 1");
    told(&app.focus.error, "Maths: 1");
    assert_eq!(open_path(&app), "Untitled");
    // Renaming it, then opening another note, says why there too.
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Maths: 2".into()));
    click_note(&mut app, "Other");
    told(&app.focus.error, "Maths: 2");
    assert_eq!(open_path(&app), "Other");
    second_later(&mut app);
    let text = fs::read_to_string(dir.join("Untitled.md")).unwrap();
    assert_eq!(text.trim(), "chapter 1");
    // And leaving the page, at the bottom of the next one.
    click_note(&mut app, "Untitled");
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Maths: 3".into()));
    let _ = app.update(Msg::Tab(Tab::Home));
    told(&app.notice, "Maths: 3");
    // Another note with that name: neither is touched.
    let _ = app.update(Msg::Tab(Tab::Notes));
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Other".into()));
    click_text(&mut app);
    assert!(app.focus.error.contains("Another note has that name."));
    assert_eq!(fs::read_to_string(dir.join("Other.md")).unwrap(), "other");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn renaming_a_note_leaves_the_cursor_where_it_was() {
    let (mut app, home) = home_app("name-cursor");
    let _ = app.update(Msg::Tab(Tab::Notes));
    write_note(&app.focus.dir.clone(), "One.md", "first\nsecond");
    app.focus_load();
    flow(
        &mut app,
        F::Edit(Action::Move(iced::widget::text_editor::Motion::DocumentEnd)),
    );
    let cursor = app.focus.editor.cursor();
    flow(&mut app, F::Name("Two".into()));
    flow(&mut app, F::Rename);
    paste(&mut app, "!");
    assert_eq!(open_path(&app), "Two");
    assert_ne!(cursor.position.line, 0);
    let text = &app.focus.notes[app.focus.note].text;
    let line = text.lines().nth(cursor.position.line).unwrap();
    assert!(line.contains("second") && line.contains('!'), "{text:?}");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn outside_changes_are_read_while_a_name_is_typed() {
    let (mut app, home) = home_app("name-refresh");
    let dir = app.focus.dir.clone();
    write_note(&dir, "Other.md", "other");
    write_note(&dir, "Tasks.md", "- [ ] One\n");
    let _ = app.update(Msg::Tab(Tab::Notes));
    app.focus_load();
    name_a_note(&mut app, "Exam plan");
    let place = app.focus.note;
    write_outside(&dir, "Tasks.md", "- [ ] One\n- [ ] Outside\n");
    write_outside(&dir, "Other.md", "changed outside");
    write_outside(&dir, "New.md", "made outside");
    second_later(&mut app);
    assert!(app.focus.tasks.iter().any(|t| t.title == "Outside"));
    assert_eq!(app.focus.notes[at(&app, "Other")].text, "changed outside");
    assert_eq!(app.focus.notes[at(&app, "New")].text, "made outside");
    // The name goes on being typed, at the same place in the list.
    assert!(app.focus.naming && app.focus.naming_draft == "Exam plan");
    assert_eq!(
        (app.focus.note, open_path(&app).as_str()),
        (place, "Untitled")
    );
    // The next task edit is saved to Tasks.md itself.
    flow(&mut app, F::NewTask("From Sauron".into()));
    flow(&mut app, F::AddTask);
    second_later(&mut app);
    let md = fs::read_to_string(dir.join("Tasks.md")).unwrap();
    assert!(md.contains("From Sauron") && md.contains("Outside"));
    assert!(!dir.join("Tasks (Sauron conflict).md").exists());

    // A file made meanwhile with the new note's first name isn't renamed.
    write_outside(&dir, "Untitled.md", "not mine");
    second_later(&mut app);
    flow(&mut app, F::NamingDone);
    assert_eq!(open_path(&app), "Exam plan");
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap();
    assert_eq!(
        (read("Untitled.md"), read("Exam plan.md")),
        ("not mine".into(), String::new())
    );

    // The note being renamed is deleted: no other note takes the name.
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Lost".into()));
    fs::remove_file(dir.join("Exam plan.md")).unwrap();
    second_later(&mut app);
    assert!(!app.focus.naming && app.focus.error.contains("Exam plan"));
    flow(&mut app, F::NamingDone);
    assert!(!dir.join("Lost.md").exists());
    fs::remove_dir_all(home).unwrap();
}

/// The list's rows shift when files come and go outside: the name field
/// keeps the cursor all the same.
#[test]
fn the_name_field_keeps_the_cursor_when_the_list_changes() {
    use super::palette::{headless_renderer, lay_out, text_fields};
    let (mut app, home) = home_app("name-field");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Other.md", "other");
    write_note(&dir, "School/Pipes.md", "pipes");
    app.focus_load();
    let i = at(&app, "School/Pipes");
    flow(&mut app, F::Note(i));
    flow(&mut app, F::RenameOpen);
    assert!(app.focus.naming);
    let renderer = headless_renderer();
    let mut view = app.view();
    let mut tree = iced::advanced::widget::Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, &renderer);
    let field = crate::app::update::focus::LIST_NAME_FIELD;
    let mut focus = iced::advanced::widget::operation::focusable::focus::<()>(field.into());
    view.as_widget_mut().operate(
        &mut tree,
        iced::advanced::Layout::new(&node),
        &renderer,
        &mut focus,
    );
    drop(view);
    let focused = |tree: &mut _| text_fields(tree).iter().filter(|f| f.is_focused()).count();
    assert_eq!(focused(&mut tree), 1);
    // A row more above it, then two fewer.
    write_note(&dir, "Above.md", "new");
    second_later(&mut app);
    assert!(app.focus.notes.iter().any(|n| n.name == "Above"));
    tree.diff(app.view());
    assert_eq!(focused(&mut tree), 1);
    fs::remove_file(dir.join("Above.md")).unwrap();
    fs::remove_file(dir.join("Other.md")).unwrap();
    second_later(&mut app);
    assert_eq!(app.focus.notes.len(), 1);
    tree.diff(app.view());
    assert_eq!(focused(&mut tree), 1);
    fs::remove_dir_all(home).unwrap();
}

/// Renames top-level "Notes" to `to`, a third note linking to it and a
/// folder holding another "Notes". Gives the link's text and what it opens.
fn rename_top_note(name: &str, to: &str) -> (String, String) {
    let (mut app, home) = home_app(name);
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Notes.md", "top level");
    write_note(&dir, "Links.md", "see [[Notes]]");
    write_note(&dir, "School/Notes.md", "in school");
    app.focus_load();
    flow(&mut app, F::OpenLink("Notes".into()));
    assert_eq!(open_path(&app), "Notes");
    flow(&mut app, F::Name(to.into()));
    flow(&mut app, F::Rename);
    assert_eq!(open_path(&app), to);
    let text = app.focus.notes[at(&app, "Links")].text.clone();
    let link = sauron::focus::links(&text).remove(0);
    flow(&mut app, F::OpenLink(link));
    let opens = open_path(&app);
    fs::remove_dir_all(home).unwrap();
    (text, opens)
}

#[test]
fn a_renamed_top_level_note_takes_its_links_even_with_a_namesake_in_a_folder() {
    for (name, to, link) in [
        ("links-rename", "Plans", "see [[Plans]]"),
        ("links-move", "Archive/Notes", "see [[Archive/Notes]]"),
        ("links-both", "Archive/Plans", "see [[Plans]]"),
    ] {
        assert_eq!(rename_top_note(name, to), (link.into(), to.into()));
    }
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

#[test]
fn enter_keeps_the_name_offered_while_an_older_message_shows() {
    let (mut app, home) = home_app("name-message");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let old = "In Progress holds three tasks: finish or move one first.";
    app.focus.error = old.into();
    flow(&mut app, F::NewNoteIn(String::new()));
    flow(&mut app, F::NamingDone);
    assert!(!app.focus.naming && app.focus.dir.join("Untitled.md").is_file());
    // F2, then Enter without a change.
    app.focus.error = old.into();
    flow(&mut app, F::RenameOpen);
    assert!(app.focus.naming);
    flow(&mut app, F::NamingDone);
    assert!(!app.focus.naming && app.focus.error.is_empty());
    fs::remove_dir_all(home).unwrap();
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
    let test = "app::tests::regressions::child_with_focus_edits_waiting";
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

#[test]
fn steady_typing_is_saved_every_few_seconds() {
    let (mut app, home) = home_app("steady");
    let _ = app.update(Msg::Tab(Tab::Notes));
    name_a_note(&mut app, "Lecture");
    flow(&mut app, F::NamingDone);
    let file = app.focus.dir.join("Lecture.md");
    let saved = || fs::read_to_string(&file).unwrap();
    paste(&mut app, "one ");
    let _ = app.focus_tick();
    assert_eq!(saved(), "", "typing hasn't paused yet");
    app.focus.notes_waiting = Some(Instant::now() - Duration::from_secs(5));
    paste(&mut app, "two ");
    let _ = app.focus_tick();
    assert!(saved().contains("one two"));
    // The wait starts over.
    paste(&mut app, "three ");
    let _ = app.focus_tick();
    assert!(!saved().contains("three"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn trashing_another_note_leaves_the_open_one_as_it_is() {
    for other in ["A", "B", "D", "E"] {
        let (mut app, home) = home_app(&format!("trash-{other}"));
        let _ = app.update(Msg::Tab(Tab::Notes));
        let dir = app.focus.dir.clone();
        let then = std::time::SystemTime::now() - Duration::from_secs(3600);
        for n in ["A", "B", "C", "D", "E"] {
            write_note(&dir, &format!("{n}.md"), n);
            // The same time, so the list is A to E.
            let file = fs::File::options()
                .write(true)
                .open(dir.join(format!("{n}.md")));
            file.unwrap().set_modified(then).unwrap();
        }
        app.focus_load();
        click_note(&mut app, "C");
        paste(&mut app, "mine ");
        let cursor = app.focus.editor.cursor();
        flow(&mut app, F::TrashNote(other.into()));
        assert!(!dir.join(format!("{other}.md")).exists());
        assert_eq!(open_path(&app), "C", "{other} trashed");
        assert_eq!(app.focus.editor.cursor(), cursor);
        // What's typed next goes where it did.
        paste(&mut app, "next ");
        second_later(&mut app);
        let text = fs::read_to_string(dir.join("C.md")).unwrap();
        assert!(text.contains("mine next "), "{other} trashed: {text:?}");
        fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn the_kept_backlinks_follow_edits_renames_and_deletions() {
    let (mut app, home) = home_app("backlinks");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Plan.md", "the plan");
    write_note(&dir, "One.md", "see [[Plan]]");
    write_note(&dir, "Two.md", "nothing");
    write_note(&dir, "School/Plan.md", "another");
    app.focus_load();
    // The notes linking to the open one, as the page shows them.
    let linking = |app: &App| -> Vec<String> {
        let f = &app.focus;
        let kept = f.backlinks.borrow_mut().refresh(&f.notes, f.note);
        assert_eq!(
            kept,
            sauron::focus::backlink_notes(&f.notes, &open_path(app))
        );
        let mut names: Vec<String> = kept.iter().map(|&i| f.notes[i].path()).collect();
        names.sort();
        names
    };
    click_note(&mut app, "Plan");
    assert_eq!(linking(&app), ["One"]);
    // Redraws, and typing that changes no link, don't work them out again.
    let runs = app.focus.backlinks.borrow().runs;
    let _ = app.view();
    paste(&mut app, "more words ");
    assert_eq!(linking(&app), ["One"]);
    assert_eq!(app.focus.backlinks.borrow().runs, runs);
    // A link typed in another note.
    click_note(&mut app, "Two");
    assert!(linking(&app).is_empty());
    paste(&mut app, "[[Plan]] ");
    click_note(&mut app, "Plan");
    assert_eq!(linking(&app), ["One", "Two"]);
    // The open note renamed, another one moved, and one trashed.
    flow(&mut app, F::Name("Goals".into()));
    flow(&mut app, F::Rename);
    assert_eq!(linking(&app), ["One", "Two"]);
    flow(&mut app, F::MoveNote("One".into(), "School".into()));
    click_note(&mut app, "Goals");
    assert_eq!(linking(&app), ["School/One", "Two"]);
    flow(&mut app, F::TrashNote("Two".into()));
    assert_eq!(linking(&app), ["School/One"]);
    fs::remove_dir_all(home).unwrap();
}
