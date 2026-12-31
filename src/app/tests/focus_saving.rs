//! Saving notes: by itself, while other apps change the same files, and what
//! waits when a note goes to the trash.

use super::*;
use crate::app::update::focus::FocusMsg as F;
use std::fs;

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
fn steady_typing_is_saved_every_few_seconds() {
    let (mut app, home) = home_app("steady");
    let _ = app.update(Msg::Tab(Tab::Notes));
    name_a_note(&mut app, "Lecture");
    flow(&mut app, F::NamingDone);
    let file = app.focus.dir.join("Lecture.md");
    let saved = || fs::read_to_string(&file).unwrap();
    // Ticks a tenth of a second after the last key, however slow this PC is.
    let tick = |app: &mut App| {
        let typed = app.focus.notes_dirty.unwrap();
        let _ = app.focus_tick_at(typed + Duration::from_millis(100));
    };
    paste(&mut app, "one ");
    tick(&mut app);
    assert_eq!(saved(), "", "typing hasn't paused yet");
    app.focus.notes_waiting = Some(Instant::now() - Duration::from_secs(5));
    paste(&mut app, "two ");
    tick(&mut app);
    assert!(saved().contains("one two"));
    // The wait starts over.
    paste(&mut app, "three ");
    tick(&mut app);
    assert!(!saved().contains("three"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn edits_are_saved_once_typing_pauses() {
    let (mut app, home) = home_app("pause");
    let _ = app.update(Msg::Tab(Tab::Notes));
    name_a_note(&mut app, "Lecture");
    flow(&mut app, F::NamingDone);
    let (note, tasks) = (
        app.focus.dir.join("Lecture.md"),
        app.focus.dir.join("Tasks.md"),
    );
    flow(&mut app, F::NewTask("Study".into()));
    flow(&mut app, F::AddTask);
    paste(&mut app, "typed ");
    let typed = Instant::now();
    (app.focus.tasks_dirty, app.focus.notes_dirty) = (Some(typed), Some(typed));
    let _ = app.focus_tick_at(typed + Duration::from_millis(699));
    assert_eq!(fs::read_to_string(&note).unwrap(), "");
    assert!(!tasks.exists());
    let _ = app.focus_tick_at(typed + Duration::from_millis(700));
    assert!(fs::read_to_string(&note).unwrap().contains("typed"));
    assert!(fs::read_to_string(&tasks).unwrap().contains("Study"));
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

/// The window can live a moment longer than the session: what's done in it
/// then is no longer written, as the stop saved everything.
#[test]
fn nothing_is_written_after_a_stop_saved_what_waited() {
    let (mut app, home) = home_app("stopped");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    let files = || {
        let mut files: Vec<(String, String)> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, fs::read_to_string(&p).unwrap())
            })
            .collect();
        files.sort();
        files
    };
    name_a_note(&mut app, "Lecture");
    flow(&mut app, F::NamingDone);
    let add_task = |app: &mut App, title: &str| {
        flow(app, F::NewTask(title.into()));
        flow(app, F::AddTask);
    };
    add_task(&mut app, "Study");
    paste(&mut app, "typed ");
    app.focus.unsaved.stop_now();
    let saved = files();
    let holds = |file: &str, text: &str| saved.iter().any(|(f, t)| f == file && t.contains(text));
    assert!(holds("Lecture.md", "typed") && holds("Tasks.md", "Study"));

    add_task(&mut app, "Too late");
    paste(&mut app, "too late ");
    second_later(&mut app);
    assert_eq!(files(), saved);
    app.focus_flush_now();
    assert_eq!(files(), saved);
    // Still shown as not saved.
    assert!(app.focus.tasks_dirty.is_some() && app.focus.notes_dirty.is_some());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_note_that_couldnt_be_saved_still_waits_for_a_stop() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = home_app("save-fails");
    let dir = app.focus.dir.clone();
    for name in ["One.md", "Two.md"] {
        write_note(&dir, name, "original");
    }
    app.focus_load();
    // Not the open note: that one is shared anew after every message.
    click_note(&mut app, "One");
    paste(&mut app, "typed ");
    click_note(&mut app, "Two");
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    second_later(&mut app);
    mode(0o755);
    assert!(app.focus.error.contains("Couldn't save One.md"));
    assert!(app.focus.notes_dirty.is_some());
    app.focus.unsaved.stop_now();
    let text = fs::read_to_string(dir.join("One.md")).unwrap();
    assert!(text.contains("typed"), "{text:?}");
    fs::remove_dir_all(home).unwrap();
}

/// A new task with words in it, but no title.
fn untitled_card(app: &mut App) {
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(app, F::CreateTask(None));
    flow(app, F::TaskDescription("Milk and bread".into()));
    flow(app, F::TaskNewStep("Go to the shop".into()));
    flow(app, F::TaskAddStep);
}

#[test]
fn words_typed_under_a_new_task_without_a_title_are_never_dropped() {
    type Door = (&'static str, fn(&mut App));
    let doors: [Door; 6] = [
        ("new", |app| flow(app, F::CreateTask(None))),
        ("card", |app| {
            let id = app
                .focus
                .tasks
                .iter()
                .find(|t| t.title == "Read")
                .unwrap()
                .id;
            flow(app, F::CardPress(id));
            flow(app, F::CardRelease);
        }),
        ("esc", |app| {
            let _ = app.update(Msg::Close);
        }),
        ("panel", |app| flow(app, F::CloseTaskEditor)),
        // Saved meanwhile, as an update's restart or a logout does.
        ("saved", |_| ()),
        ("quit", |app| {
            let _ = app.update(Msg::Quit);
        }),
    ];
    for (door, go) in doors {
        let (mut app, home) = calm_app(&format!("untitled-{door}"));
        let dir = app.focus.dir.clone();
        write_note(&dir, "Tasks.md", "- [ ] Read\n");
        app.focus_load();
        untitled_card(&mut app);
        go(&mut app);
        second_later(&mut app);
        let file = std::fs::read_to_string(dir.join("Tasks.md")).unwrap();
        assert!(file.contains("- [ ] Milk and bread\n"), "{door}: {file}");
        assert!(file.contains("Go to the shop"), "{door}: {file}");
        assert_eq!(file.matches("- [ ] Milk").count(), 1, "{door}: {file}");
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn a_new_task_outlives_a_change_made_in_another_app() {
    for typed in [true, false] {
        let (mut app, home) = calm_app(&format!("untitled-outside-{typed}"));
        let dir = app.focus.dir.clone();
        write_note(&dir, "Tasks.md", "- [ ] Read\n");
        app.focus_load();
        if typed {
            untitled_card(&mut app);
            second_later(&mut app);
        } else {
            let _ = app.update(Msg::Tab(Tab::Focus));
            flow(&mut app, F::CreateTask(None));
            second_later(&mut app);
        }
        let now = std::fs::read_to_string(dir.join("Tasks.md")).unwrap();
        write_outside(&dir, "Tasks.md", &format!("{now}- [ ] From Obsidian\n"));
        second_later(&mut app);
        let titles: Vec<&str> = app.focus.tasks.iter().map(|t| t.title.as_str()).collect();
        assert!(titles.contains(&"From Obsidian"), "{titles:?}");
        let new = if typed { "Milk and bread" } else { "" };
        assert_eq!(
            titles.iter().filter(|t| **t == new).count(),
            1,
            "{titles:?}"
        );
        assert!(app.focus.task_editor.is_some());
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn closing_waits_once_for_words_that_cannot_be_saved() {
    use crate::app::update::updates::Restart;
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = calm_app("quit-unsaved");
    let dir = app.focus.dir.clone();
    write_note(&dir, "One.md", "original");
    app.focus_load();
    let _ = app.update(Msg::Tab(Tab::Notes));
    let one = app
        .focus
        .notes
        .iter()
        .position(|n| n.name == "One")
        .unwrap();
    flow(&mut app, F::Note(one));

    paste(&mut app, "typed ");
    let allow = |mode| {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o555);
    second_later(&mut app);
    // An update nobody asked for waits as long as that takes.
    assert!(app.focus_unsaved());
    let _ = app.update(Msg::Tab(Tab::Settings));
    let _ = app.update(Msg::Quit);
    assert_ne!(app.update_door.now(), Restart::Off);
    assert_eq!(app.tab, Tab::Notes);
    assert!(app.notice.contains("One.md") && app.notice.contains("Turn off again"));
    let _ = app.update(Msg::Quit);
    assert_eq!(app.update_door.now(), Restart::Off);
    allow(0o755);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn conflict_copies_of_notes_saved_together_never_share_a_name() {
    // So long that both names are cut to the same one for their copies.
    let long = "n".repeat(230);
    let names: Vec<String> = (0..9).map(|i| format!("{long}{i}")).collect();
    let files: Vec<String> = names.iter().map(|n| format!("{n}.md")).collect();
    let all: Vec<(&str, &str)> = files.iter().map(|f| (f.as_str(), "as it was")).collect();
    let (mut app, home) = super::pages::notes_app("copies-together", &all);
    let dir = app.focus.dir.clone();
    for file in &files {
        std::fs::write(dir.join(file), "from elsewhere").unwrap();
    }
    for (i, n) in app.focus.notes.iter_mut().enumerate() {
        n.text = format!("mine {i}");
    }
    app.focus.notes_dirty = Some(Instant::now());
    assert!(!app.focus_save_notes());
    let kept = sauron::focus::load_notes(&dir).unwrap();
    let _ = std::fs::remove_dir_all(home);
    let mut mine: Vec<String> = kept.into_iter().map(|n| n.text).collect();
    mine.retain(|t| t.starts_with("mine"));
    mine.sort();
    assert_eq!(
        mine,
        (0..9).map(|i| format!("mine {i}")).collect::<Vec<_>>()
    );
}
