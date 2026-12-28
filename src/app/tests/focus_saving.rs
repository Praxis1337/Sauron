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
