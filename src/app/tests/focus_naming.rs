//! Naming and renaming notes, and the links that follow.

use super::*;
use crate::app::update::focus::FocusMsg as F;
use iced::widget::text_editor::Action;
use std::fs;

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

/// The note being named, and another whose edits wait, are deleted in another
/// app: the menu's note is gone, and no other takes its place.
#[test]
fn trashing_a_named_note_deleted_elsewhere_leaves_the_others_alone() {
    let (mut app, home) = home_app("name-deleted");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    for name in ["Biology", "Exam", "Lecture", "Other"] {
        write_note(&dir, &format!("{name}.md"), "text");
    }
    app.focus_load();
    click_note(&mut app, "Lecture");
    paste(&mut app, "typed ");
    click_note(&mut app, "Exam");
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Maths".into()));
    fs::remove_file(dir.join("Exam.md")).unwrap();
    fs::remove_file(dir.join("Lecture.md")).unwrap();
    flow(&mut app, F::TrashNote("Exam".into()));
    assert!(!app.focus.naming);
    for name in ["Biology", "Other"] {
        assert!(dir.join(format!("{name}.md")).is_file(), "{name}");
        assert!(app.focus.notes.iter().any(|n| n.name == name), "{name}");
    }
    let kept = app.focus.notes.iter().any(|n| n.text.contains("typed"));
    assert!(kept, "the edits are in a copy");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_name_typed_while_sauron_closes_says_why_it_isnt_taken() {
    let (mut app, home) = home_app("name-closing");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Lecture.md", "text");
    write_note(&dir, "Other.md", "text");
    app.focus_load();
    click_note(&mut app, "Lecture");
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Exam".into()));
    app.focus.unsaved.stop_now();
    click_note(&mut app, "Other");
    let told = &app.focus.error;
    assert!(
        told.contains("Lecture") && told.ends_with("Sauron is closing."),
        "{told}"
    );
    assert!(dir.join("Lecture.md").is_file() && !dir.join("Exam.md").exists());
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
    assert_eq!(
        app.focus.notes[note_at(&app, "Other")].text,
        "changed outside"
    );
    assert_eq!(app.focus.notes[note_at(&app, "New")].text, "made outside");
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
    let (mut app, home) = home_app("name-field");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    write_note(&dir, "Other.md", "other");
    write_note(&dir, "School/Pipes.md", "pipes");
    app.focus_load();
    let i = note_at(&app, "School/Pipes");
    flow(&mut app, F::Note(i));
    flow(&mut app, F::RenameOpen);
    assert!(app.focus.naming);
    let renderer = headless_renderer();
    let mut view = app.view();
    let mut tree = iced::advanced::widget::Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, &renderer, WINDOW);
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
    let text = app.focus.notes[note_at(&app, "Links")].text.clone();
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

/// An app whose notes folder holds `files`, each with its text.
fn app_with_notes(name: &str, files: &[(&str, &str)]) -> (App, PathBuf, PathBuf) {
    let (mut app, home) = home_app(name);
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    for (file, text) in files {
        write_note(&dir, file, text);
    }
    app.focus_load();
    (app, home, dir)
}

/// Where the last move put its note or folder, while Undo is offered.
fn undo_offered(app: &App) -> Option<&str> {
    app.focus.note_moved.as_ref().map(|m| m.path.as_str())
}

#[test]
fn a_move_offers_undo_whatever_message_was_on_screen() {
    let files = [("Ideas.md", "ideas"), ("School/Plan.md", "plan")];
    let (mut app, home, dir) = app_with_notes("move-message", &files);
    app.focus.error = "Something older.".into();
    flow(&mut app, F::MoveNote("Ideas".into(), "School".into()));
    assert!(dir.join("School/Ideas.md").is_file());
    assert_eq!(undo_offered(&app), Some("School/Ideas"));
    assert_eq!(app.focus.error, "");

    fs::create_dir(dir.join("Archive")).unwrap();
    app.focus_load();
    app.focus.error = "Something older.".into();
    flow(&mut app, F::MoveFolder("School".into(), "Archive".into()));
    assert!(dir.join("Archive/School/Ideas.md").is_file());
    assert_eq!(undo_offered(&app), Some("Archive/School"));
    assert_eq!(app.focus.error, "");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_refused_move_offers_no_undo_and_keeps_its_reason() {
    let files = [
        ("Ideas.md", "mine"),
        ("School/Ideas.md", "another"),
        ("C/One.md", "one"),
        ("School/C/Two.md", "two"),
    ];
    let (mut app, home, dir) = app_with_notes("move-refused", &files);
    flow(&mut app, F::MoveNote("Ideas".into(), "School".into()));
    assert!(app.focus.error.starts_with("Can't move Ideas there: "));
    assert_eq!(undo_offered(&app), None);
    flow(&mut app, F::MoveFolder("C".into(), "School".into()));
    assert!(app.focus.error.starts_with("Can't move C there: "));
    assert_eq!(undo_offered(&app), None);
    for (file, text) in files {
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), text);
    }
    fs::remove_dir_all(home).unwrap();
}

/// The note or folder did move, but a note linking to it was changed in
/// another app meanwhile: its links went to a copy, and the page says so.
#[test]
fn a_move_whose_links_cant_be_saved_offers_no_undo_and_says_why() {
    let moves = [
        F::MoveNote("School/Ideas".into(), String::new()),
        F::MoveFolder("School".into(), "Archive".into()),
    ];
    for (i, (go, moved)) in moves
        .into_iter()
        .zip(["Ideas.md", "Archive/School/Ideas.md"])
        .enumerate()
    {
        let files = [
            ("Links.md", "see [[School/Ideas]]"),
            ("School/Ideas.md", "ideas"),
            ("Archive/Old.md", "old"),
        ];
        let (mut app, home, dir) = app_with_notes(&format!("move-links-{i}"), &files);
        write_outside(&dir, "Links.md", "changed outside");
        flow(&mut app, go);
        assert!(dir.join(moved).is_file() && !dir.join("School/Ideas.md").exists());
        assert_eq!(undo_offered(&app), None);
        let why = &app.focus.error;
        assert!(why.contains("Links (Sauron conflict).md"), "{why}");
        let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap();
        assert_eq!(read("Links.md"), "changed outside");
        let link = moved.trim_end_matches(".md");
        assert_eq!(
            read("Links (Sauron conflict).md"),
            format!("see [[{link}]]")
        );
        fs::remove_dir_all(home).unwrap();
    }
}
