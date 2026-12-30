//! Tests for the Focus folder's tasks, notes, links and trash.
use super::*;
use super::{files::MAX_FILE, tasks::parse_time, trash::TRASH_INDEX};
use std::time::SystemTime;

const SAMPLE: &str = "# Tasks\n\n## To Do\n- [ ] Revise exam rank 03 #exam 📅 next week\n\n## In Progress\n- [ ] minishell: pipes #project 📅 Fri ⏱ 47m\n\t- [x] Split on |\n\t- [ ] fork + dup2\n\n## Done\n- [x] ft_printf %p #project ⏱ 38m\n";

#[test]
fn tasks_round_trip_through_markdown() {
    let t = parse_tasks(SAMPLE);
    assert_eq!(t.len(), 3);
    assert_eq!(t[0].section, Section::Next);
    assert_eq!(t[1].title, "minishell: pipes");
    assert_eq!(t[1].section, Section::Now);
    assert_eq!(t[1].list.as_deref(), Some("project"));
    assert_eq!(t[1].date, "Fri");
    assert_eq!(t[1].spent, 47 * 60);
    assert_eq!(t[1].steps.len(), 2);
    assert_eq!(t[1].next_step(), Some(1));
    assert_eq!(t[2].section, Section::Done);
    assert_eq!(format_tasks(&t), SAMPLE);
}

#[test]
fn hand_written_lines_are_read_kindly() {
    // Obsidian edits: a ticked line outside Done, a line without a
    // section, junk lines.
    let t = parse_tasks("- [ ] loose task\nsome text\n## Now\n- [x] finished here\n- [ ]   \n");
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].section, Section::Next);
    assert_eq!(t[1].section, Section::Done);
}

#[test]
fn notes_links_and_backlinks() {
    assert_eq!(
        links("see [[A]] and [[B|the b]] but not [[]]"),
        vec!["A", "B"]
    );
    let n = |name: &str, text: &str| Note {
        name: name.into(),
        text: text.into(),
        modified: None,
        read_only: false,
        ..Note::default()
    };
    let notes = vec![n("A", "x"), n("B", "[[A]]"), n("C", "[[a]] [[B]]")];
    assert_eq!(backlinks(&notes, "A"), 2);
    assert_eq!(backlinks(&notes, "C"), 0);
    assert_eq!(new_note_name(&notes), "Untitled");
    let mut more = notes.clone();
    more.push(n("Untitled", ""));
    assert_eq!(new_note_name(&more), "Untitled 2");
}

#[test]
fn rename_and_trash_keep_links_and_files() {
    let n = |name: &str| Note {
        name: name.into(),
        text: String::new(),
        modified: None,
        read_only: false,
        ..Note::default()
    };
    let notes = vec![n("Plans"), n("Ideas")];
    assert!(name_problem("", &notes, None).is_some());
    assert!(name_problem("a/b", &notes, None).is_some());
    assert!(name_problem("tasks", &notes, None).is_some());
    assert!(name_problem("ideas", &notes, None).is_some());
    assert!(name_problem("IDEAS", &notes, Some("Ideas")).is_none());
    assert!(name_problem("Goals", &notes, None).is_none());
    assert_eq!(
        rename_links(
            "see [[Ideas]], [[ideas|these]] and [[Other]]",
            "Ideas",
            "Plans"
        ),
        "see [[Plans]], [[Plans|these]] and [[Other]]"
    );
    let dir = std::env::temp_dir().join(format!("sauron-focus-rn-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write(&dir, "Ideas.md", "x").unwrap();
    rename(&dir, "Ideas", "Plans").unwrap();
    assert!(dir.join("Plans.md").is_file() && !dir.join("Ideas.md").exists());
    let gone = trash(&dir, "Plans").unwrap().unwrap();
    assert!(gone.ends_with(".trash/Plans.md") && !dir.join("Plans.md").exists());
    write(&dir, "Plans.md", "y").unwrap();
    assert!(trash(&dir, "Plans")
        .unwrap()
        .unwrap()
        .ends_with(".trash/Plans 2.md"));
    assert_eq!(trash(&dir, "Never saved").unwrap(), None);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn files_live_in_the_folder_and_connecting_copies() {
    let base = std::env::temp_dir().join(format!("sauron-focus-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let local = folder(&base, None);
    assert!(load_notes(&local).unwrap().is_empty(), "no note is made up");
    write(&local, "Scratchpad.md", "hello").unwrap();
    write(&local, "Ideas.md", "[[Scratchpad]]").unwrap();
    write(&local, TASKS_FILE, SAMPLE).unwrap();
    // Newest first: Ideas was changed last.
    let later = SystemTime::now() + std::time::Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(local.join("Ideas.md"))
        .unwrap()
        .set_modified(later)
        .unwrap();
    let notes = load_notes(&local).unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].name, "Ideas");
    assert_eq!(notes[1].text, "hello");
    // A vault.
    let vault = base.join("Brain");
    fs::create_dir_all(vault.join(".obsidian")).unwrap();
    assert!(is_vault(&vault));
    let there = folder(&base, Some(&vault));
    write(&there, "Ideas.md", "already here").unwrap();
    assert_eq!(copy_missing(&local, &there).unwrap(), 2);
    assert_eq!(
        fs::read_to_string(there.join("Ideas.md")).unwrap(),
        "already here"
    );
    assert!(local.join("Scratchpad.md").exists());
    assert_eq!(
        obsidian_uri(&vault, "My note.md"),
        "obsidian://open?vault=Brain&file=Sauron%2FMy%20note.md"
    );
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn tasks_doc_round_trips_custom_lists_and_archive() {
    let md = "\
# Tasks
<!-- lists: reading, side-project -->

## To Do

## In Progress
- [ ] Write lexer #project 📅 Fri ⏱ 30m
\t- [x] Token enum
\t- [ ] Quotes

## Done

## Archive
- [x] Old task #reading ⏱ 25m
\t- [x] Chapter 1
";
    let doc = parse_tasks_doc(md);
    assert_eq!(doc.lists, vec!["reading", "side-project"]);
    assert_eq!(doc.tasks.len(), 1);
    assert_eq!(doc.tasks[0].title, "Write lexer");
    assert_eq!(
        doc.archive,
        vec!["- [x] Old task #reading ⏱ 25m", "\t- [x] Chapter 1"]
    );
    assert_eq!(format_tasks_doc(&doc), md);
}

#[test]
fn normalize_tag_checks_obsidian_rules() {
    assert_eq!(normalize_tag("#Reading"), Some("reading".into()));
    assert_eq!(
        normalize_tag("side-project/v2"),
        Some("side-project/v2".into())
    );
    assert_eq!(normalize_tag(""), None);
    assert_eq!(normalize_tag("#123"), None);
    assert_eq!(normalize_tag("two words"), None);
    assert_eq!(normalize_tag("/leading"), None);
}

#[test]
fn toggle_checkbox_line_preserves_indentation_and_other_lines() {
    let md = "# Notes\n- [ ] first\n\t- [x] nested\n  - [X] upper\nplain";
    let a = toggle_checkbox_line(md, 1).unwrap();
    assert_eq!(
        a,
        "# Notes\n- [x] first\n\t- [x] nested\n  - [X] upper\nplain"
    );
    let b = toggle_checkbox_line(&a, 2).unwrap();
    assert_eq!(
        b,
        "# Notes\n- [x] first\n\t- [ ] nested\n  - [X] upper\nplain"
    );
    let c = toggle_checkbox_line(&b, 3).unwrap();
    assert_eq!(
        c,
        "# Notes\n- [x] first\n\t- [ ] nested\n  - [ ] upper\nplain"
    );
    assert_eq!(toggle_checkbox_line(md, 0), None);
    assert_eq!(toggle_checkbox_line(md, 4), None);
    assert_eq!(toggle_checkbox_line(md, 99), None);
}

#[test]
fn markers_in_either_order_and_seconds_survive_a_round_trip() {
    let t = &parse_tasks("## Now\n- [ ] Exam ⏱ 30m 📅 Fri\n")[0];
    assert_eq!(
        (t.title.as_str(), t.date.as_str(), t.spent),
        ("Exam", "Fri", 1800)
    );
    let task = Task {
        id: 0,
        title: "Meet 📅 later ⏱ soon".into(),
        description: "First line\nSecond line".into(),
        section: Section::Now,
        list: None,
        date: "Mon".into(),
        spent: 95,
        steps: Vec::new(),
        extra: Vec::new(),
        deeper: Vec::new(),
    };
    let back = &parse_tasks(&format_tasks(&[task]))[0];
    assert_eq!(back.date, "Mon");
    assert_eq!(back.spent, 95);
    assert_eq!(back.description, "First line\nSecond line");
    assert!(!back.title.contains('📅') && !back.title.contains('⏱'));
    let short = Task {
        spent: 42,
        ..back.clone()
    };
    assert_eq!(parse_tasks(&format_tasks(&[short]))[0].spent, 42);
}

#[test]
fn heading_and_block_links_point_at_their_note() {
    assert_eq!(
        links("see [[Ideas#Step 1]] and [[Ideas^abc|here]]"),
        vec!["Ideas", "Ideas"]
    );
    assert_eq!(
        rename_links(
            "[[Ideas#Step 1|go]] [[Ideas]] [[Other#x]]",
            "Ideas",
            "Plans"
        ),
        "[[Plans#Step 1|go]] [[Plans]] [[Other#x]]"
    );
}

#[test]
fn renaming_onto_a_case_twin_refuses_to_overwrite_it() {
    let dir = std::env::temp_dir().join(format!("sg-focus-case-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Ideas.md"), "upper").unwrap();
    fs::write(dir.join("ideas.md"), "lower").unwrap();
    assert!(rename(&dir, "Ideas", "ideas").is_err());
    assert_eq!(fs::read_to_string(dir.join("ideas.md")).unwrap(), "lower");
    // A plain change of case with no twin still works.
    fs::remove_file(dir.join("ideas.md")).unwrap();
    rename(&dir, "Ideas", "ideas").unwrap();
    assert_eq!(fs::read_to_string(dir.join("ideas.md")).unwrap(), "upper");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn folders_paths_and_the_quick_switcher() {
    assert_eq!(
        split_path(" School / Exam plan "),
        ("School".into(), "Exam plan".into())
    );
    assert_eq!(split_path("Ideas"), (String::new(), "Ideas".into()));
    assert!(folder_problem("School/C").is_none());
    assert!(folder_problem(".obsidian").is_some());
    assert!(folder_problem("a:b").is_some());

    let dir = std::env::temp_dir().join(format!("sg-focus-tree-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("School/C")).unwrap();
    fs::create_dir_all(dir.join(".trash")).unwrap();
    fs::write(dir.join("Tasks.md"), "").unwrap();
    fs::write(dir.join("School/Tasks.md"), "a note called Tasks").unwrap();
    fs::write(dir.join("School/C/Pipes.md"), "# Pipes\n## Heredoc\n#tag").unwrap();
    fs::write(dir.join(".trash/Old.md"), "").unwrap();
    write(&dir, "School/Exam plan.md", "see [[Pipes]]").unwrap();
    assert!(!dir.join("School/.Exam plan.md.sauron-tmp").exists());

    let notes = load_notes(&dir).unwrap();
    let mut paths: Vec<String> = notes.iter().map(Note::path).collect();
    paths.sort();
    assert_eq!(
        paths,
        ["School/C/Pipes", "School/Exam plan", "School/Tasks"]
    );
    assert_eq!(count_md(&dir), 4);
    assert_eq!(folders(&notes), ["School", "School/C"]);
    assert_eq!(link_count(&notes), 1);
    assert_eq!(backlinks(&notes, "Pipes"), 1);
    let pipes = find_note(&notes, "School/C/Pipes").unwrap();
    assert_eq!(find_note(&notes, "pipes"), Some(pipes));

    let hit = jumps(&notes, "heredoc", 8);
    assert_eq!(hit[0].note, pipes);
    assert_eq!(hit[0].heading.as_deref(), Some("Heredoc"));
    // `#tag` is no heading; a name beats a heading.
    assert!(jumps(&notes, "tag", 8).is_empty());
    assert_eq!(jumps(&notes, "pi", 8)[0].heading, None);
    assert_eq!(jumps(&notes, "", 2).len(), 2);

    rename(&dir, "School/C/Pipes", "Archive/Pipes").unwrap();
    assert!(dir.join("Archive/Pipes.md").is_file());
    let gone = trash(&dir, "Archive/Pipes").unwrap().unwrap();
    assert_eq!(gone, dir.join(".trash/Pipes.md"));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn load_notes_marks_non_utf8_note_read_only_without_dropping_it() {
    let dir = std::env::temp_dir().join(format!("sg-focus-ro-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Good.md"), "hello").unwrap();
    let raw = [0xff, 0xfe, 0x00, 0x61];
    fs::write(dir.join("Binary.md"), raw).unwrap();

    let notes = load_notes(&dir).unwrap();
    let good = notes.iter().find(|n| n.name == "Good").unwrap();
    assert_eq!(good.text, "hello");
    assert!(!good.read_only);

    let bin = notes.iter().find(|n| n.name == "Binary").unwrap();
    assert_eq!(bin.text, "");
    assert!(bin.read_only);

    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn nested_folders_path_validation_and_scoped_backlinks() {
    // Trailing slash leaves the note name empty instead of dropping `/`.
    assert_eq!(split_path("School/"), ("School".into(), String::new()));
    assert_eq!(split_path("/"), (String::new(), String::new()));

    let mk = |folder: &str, name: &str, text: &str| Note {
        folder: folder.into(),
        name: name.into(),
        text: text.into(),
        ..Note::default()
    };
    let notes = vec![
        mk("School/C", "Pipes", "see [[Work/Notes]]"),
        mk("School-2", "Other", "see [[School/Notes]]"),
        mk("School", "Notes", "school notes"),
        mk("Work", "Notes", "see [[School/Notes]]"),
    ];
    // Parent folders with no direct notes appear in tree order before siblings.
    let deep_only = vec![mk("School/C/Labs", "Lab 1", ""), mk("School-2", "A", "")];
    assert_eq!(
        folders(&deep_only),
        ["School", "School/C", "School/C/Labs", "School-2"]
    );
    assert_eq!(ancestor_folders("School/C/Labs"), ["School", "School/C"]);
    assert!(note_in_folder(&deep_only[0], "School"));
    assert!(note_in_folder(&deep_only[0], "School/C"));
    assert!(!note_in_folder(&deep_only[1], "School"));

    // Same note name in different folders is valid; duplicate in same folder is not.
    assert!(path_problem("Archive", "Notes", &notes, None).is_none());
    assert!(path_problem("Work", "Notes", &notes, None).is_some());
    assert!(path_problem("Work", "Notes", &notes, Some("Work/Notes")).is_none());
    // `Tasks` is allowed inside a folder, rejected at the top level.
    assert!(path_problem("School", "Tasks", &notes, None).is_none());
    assert!(path_problem("", "Tasks", &notes, None).is_some());
    assert!(path_problem("School", "", &notes, None).is_some());

    // Backlinks distinguish same-named notes in different folders.
    assert_eq!(backlinks(&notes, "School/Notes"), 2);
    assert_eq!(backlinks(&notes, "Work/Notes"), 1);
}

#[test]
fn folder_rename_helpers_and_link_rewriting() {
    assert!(folder_in_folder("School", "School"));
    assert!(folder_in_folder("School/C/Labs", "School"));
    assert!(!folder_in_folder("School-2", "School"));
    assert!(!folder_in_folder("School", ""));

    assert_eq!(
        rebase_folder_path("School", "School", "Uni").as_deref(),
        Some("Uni")
    );
    assert_eq!(
        rebase_folder_path("School/C/Labs", "School", "Archive/School").as_deref(),
        Some("Archive/School/C/Labs")
    );
    assert_eq!(rebase_folder_path("School-2/A", "School", "Uni"), None);

    let text =
        "[[School/Pipes]] [[School/C/Lab#Part 1|lab]] [[School-2/Other]] [[School]] [[Pipes]]";
    assert_eq!(
        rename_folder_links(text, "School", "Archive/School"),
        "[[Archive/School/Pipes]] [[Archive/School/C/Lab#Part 1|lab]] [[School-2/Other]] [[School]] [[Pipes]]"
    );

    let dir = std::env::temp_dir().join(format!("sg-focus-fmove-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("School/C")).unwrap();
    fs::create_dir_all(dir.join("Archive")).unwrap();
    fs::write(dir.join("School/C/Pipes.md"), "# Pipes").unwrap();
    let existing = vec![
        "Archive".to_string(),
        "School".to_string(),
        "School/C".to_string(),
    ];
    // Self-nesting, collisions, and overflowing depth (>8) are refused.
    assert!(folder_move_problem("School", "School/Sub", &existing, &dir).is_some());
    assert!(folder_move_problem("School", "Archive", &existing, &dir).is_some());
    assert!(folder_move_problem("School", "a/b/c/d/e/f/g/h", &existing, &dir).is_some());
    // Valid move and case-only rename pass.
    assert!(folder_move_problem("School", "Archive/School", &existing, &dir).is_none());
    assert!(folder_move_problem("School", "school", &existing, &dir).is_none());

    rename_folder(&dir, "School", "Archive/School").unwrap();
    assert!(dir.join("Archive/School/C/Pipes.md").is_file());
    assert!(!dir.join("School").exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn trashed_notes_restore_to_their_folder_under_a_free_name() {
    let dir = std::env::temp_dir().join(format!("sg-focus-trash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("School")).unwrap();
    fs::write(dir.join("School/Exam plan.md"), "plan").unwrap();
    trash(&dir, "School/Exam plan").unwrap();
    let listed = list_trash(&dir);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].name.as_str(), listed[0].folder.as_str()),
        ("Exam plan", "School")
    );
    // A new note took the name meanwhile: it comes back beside it.
    fs::write(dir.join("School/Exam plan.md"), "new").unwrap();
    let notes = vec![Note {
        name: "Exam plan".into(),
        folder: "School".into(),
        ..Note::default()
    }];
    let path = restore(&dir, &listed[0], &notes).unwrap();
    assert_eq!(path, "School/Exam plan (restored)");
    assert_eq!(
        fs::read_to_string(dir.join("School/Exam plan (restored).md")).unwrap(),
        "plan"
    );
    assert!(list_trash(&dir).is_empty());
    // Delete for good removes it and its line in the index.
    trash(&dir, "School/Exam plan").unwrap();
    let t = list_trash(&dir).remove(0);
    delete_trashed(&dir, &t.file).unwrap();
    assert!(list_trash(&dir).is_empty());
    assert!(delete_trashed(&dir, "../escape.md").is_err());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn restore_handles_long_names_external_chars_and_cross_folder_duplicates() {
    let dir = std::env::temp_dir().join(format!("sg-focus-trash-edge-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("School")).unwrap();
    fs::create_dir_all(dir.join("Work")).unwrap();

    // 8c: Two folders trash notes with the same base name; restoring the
    // second to Work must recover "Work/Exam plan", not "Work/Exam plan 2".
    fs::write(dir.join("School/Exam plan.md"), "school").unwrap();
    fs::write(dir.join("Work/Exam plan.md"), "work").unwrap();
    trash(&dir, "School/Exam plan").unwrap();
    trash(&dir, "Work/Exam plan").unwrap();
    let listed = list_trash(&dir);
    let work_item = listed.iter().find(|t| t.folder == "Work").unwrap();
    assert_eq!(work_item.name, "Exam plan");
    let restored = restore(&dir, work_item, &[]).unwrap();
    assert_eq!(restored, "Work/Exam plan");
    assert_eq!(
        fs::read_to_string(dir.join("Work/Exam plan.md")).unwrap(),
        "work"
    );

    // 8a: A 115-char note colliding on restore still succeeds within 120 chars.
    let long = "a".repeat(115);
    fs::write(dir.join(format!("{long}.md")), "old").unwrap();
    trash(&dir, &long).unwrap();
    fs::write(dir.join(format!("{long}.md")), "current").unwrap();
    let notes = vec![Note {
        name: long.clone(),
        folder: String::new(),
        ..Note::default()
    }];
    let long_item = list_trash(&dir)
        .into_iter()
        .find(|t| t.file == format!("{long}.md"))
        .unwrap();
    let restored_long = restore(&dir, &long_item, &notes).unwrap();
    assert!(restored_long.chars().count() <= 120);
    assert_eq!(
        fs::read_to_string(dir.join(format!("{restored_long}.md"))).unwrap(),
        "old"
    );

    // 8b: Externally trashed file with characters Sauron disallows (e.g. `:` / `[`).
    fs::write(dir.join(".trash/Draft: v1 [obs].md"), "from obsidian").unwrap();
    let ext_item = list_trash(&dir)
        .into_iter()
        .find(|t| t.file == "Draft: v1 [obs].md")
        .unwrap();
    let restored_ext = restore(&dir, &ext_item, &notes).unwrap();
    assert!(path_problem("", &restored_ext, &notes, None).is_none());
    assert_eq!(
        fs::read_to_string(dir.join(format!("{restored_ext}.md"))).unwrap(),
        "from obsidian"
    );

    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn trash_unwritable_index_leaves_note_in_original_folder() {
    let dir = std::env::temp_dir().join(format!("sg-focus-trash-ro-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("School")).unwrap();
    fs::create_dir_all(dir.join(".trash")).unwrap();
    fs::write(dir.join("School/Exam.md"), "exam notes").unwrap();

    // A folder where the atomic temp file for `.sauron-trash` goes can't
    // be cleared away, so `write_trash_index` fails.
    let tmp_index = dir.join(".trash/..sauron-trash.sauron-tmp");
    fs::create_dir_all(tmp_index.join("x")).unwrap();

    assert!(trash(&dir, "School/Exam").is_err());
    // The note must remain untouched in `School/` and never stranded in `.trash/`.
    assert_eq!(
        fs::read_to_string(dir.join("School/Exam.md")).unwrap(),
        "exam notes"
    );
    assert!(!dir.join(".trash/Exam.md").exists());

    // Also verify failure when `.sauron-trash` itself is a directory (EISDIR on rename).
    fs::remove_dir_all(&tmp_index).unwrap();
    fs::create_dir(dir.join(".trash/.sauron-trash")).unwrap();
    assert!(trash(&dir, "School/Exam").is_err());
    assert_eq!(
        fs::read_to_string(dir.join("School/Exam.md")).unwrap(),
        "exam notes"
    );
    assert!(!dir.join(".trash/Exam.md").exists());
    assert!(
        !tmp_index.exists(),
        "temp file should be cleaned on rename failure"
    );
    fs::remove_dir(dir.join(".trash/.sauron-trash")).unwrap();

    // After clearing the write failure, trash + restore preserves `School/Exam`.
    trash(&dir, "School/Exam").unwrap();
    let item = list_trash(&dir).remove(0);
    assert_eq!(
        (item.folder.as_str(), item.name.as_str()),
        ("School", "Exam")
    );

    // Even if the index becomes unwritable later, restore still succeeds
    // rather than reporting an error after already moving the note back.
    fs::create_dir_all(tmp_index.join("x")).unwrap();
    let restored = restore(&dir, &item, &[]).unwrap();
    assert_eq!(restored, "School/Exam");
    assert_eq!(
        fs::read_to_string(dir.join("School/Exam.md")).unwrap(),
        "exam notes"
    );

    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn notes_never_reach_outside_their_folder() {
    use std::os::unix::fs::symlink;
    let root = std::env::temp_dir().join(format!("sg-notes-escape-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("focus");
    let outside = root.join("outside");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "keep").unwrap();
    symlink(&outside, dir.join("escape")).unwrap();
    // A linked folder isn't loaded, counted, written or trashed through.
    assert!(load_notes(&dir).unwrap().is_empty());
    assert_eq!(count_md(&dir), 0);
    assert!(write(&dir, "escape/secret.md", "pwned").is_err());
    assert!(write(&dir, "../pwned.md", "x").is_err());
    assert!(write(&dir, "/tmp/pwned.md", "x").is_err());
    assert!(trash(&dir, "escape/secret").is_err());
    assert!(rename(&dir, "escape/secret", "mine").is_err());
    assert_eq!(
        fs::read_to_string(outside.join("secret.md")).unwrap(),
        "keep"
    );
    // A linked trash is refused, and Restore needs a real trashed file.
    fs::remove_file(dir.join("escape")).unwrap();
    symlink(&outside, dir.join(".trash")).unwrap();
    assert!(list_trash(&dir).is_empty());
    assert!(delete_trashed(&dir, "secret.md").is_err());
    assert!(outside.join("secret.md").exists());
    fs::remove_file(dir.join(".trash")).unwrap();
    let empty = Trashed {
        file: String::new(),
        name: "oops".into(),
        folder: String::new(),
        when: None,
    };
    assert!(restore(&dir, &empty, &[]).is_err());
    // Tabs and line breaks can't be in names.
    assert!(folder_problem("a\tb").is_some());
    assert!(folder_problem("a\nb").is_some());
    assert!(path_problem("", "x\ny", &[], None).is_some());
    fs::remove_dir_all(&root).unwrap();
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sg-focus-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn what_was_under_a_removed_subtask_moves_up() {
    let mut t = parse_tasks(
        "- [ ] Report\n    - [ ] Part 1\n    - [ ] Part 2\n        - [ ] detail\n            - [ ] more\n    - [ ] Part 3\n",
    );
    let mut steps = t[0].steps.clone();
    let gone = steps.iter().position(|s| s.0 == "Part 2").unwrap();
    steps.remove(gone);
    t[0].set_steps(steps);
    let deep: Vec<(&str, usize)> = (t[0].steps.iter())
        .map(|s| s.0.as_str())
        .zip(t[0].deeper.iter().copied())
        .collect();
    assert_eq!(
        deep,
        [("Part 1", 0), ("detail", 0), ("more", 1), ("Part 3", 0)]
    );
}

#[test]
fn hashtags_in_titles_stay_in_the_title_after_a_round_trip() {
    let task = |title: &str, list: &str| Task {
        id: 0,
        title: title.into(),
        description: String::new(),
        section: Section::Next,
        list: Some(list.into()),
        date: String::new(),
        spent: 0,
        steps: Vec::new(),
        extra: Vec::new(),
        deeper: Vec::new(),
    };
    let tasks = [
        task("fix #bug", "exam"),
        task("#urgent Finish homework", "school"),
    ];
    let back = parse_tasks(&format_tasks(&tasks));
    assert_eq!(back.len(), 2);
    for (a, b) in tasks.iter().zip(&back) {
        assert_eq!((&a.title, &a.list), (&b.title, &b.list));
    }
    // Written by hand: the trailing tag is the list, a lone tag a title.
    let t = parse_tasks("- [ ] Revise #exam 📅 Fri\n- [ ] #exam\n");
    assert_eq!(
        (t[0].title.as_str(), t[0].list.as_deref()),
        ("Revise", Some("exam"))
    );
    assert_eq!((t[1].title.as_str(), t[1].list.as_deref()), ("#exam", None));
}

fn listless(title: &str) -> Task {
    Task {
        id: 0,
        title: title.into(),
        description: String::new(),
        section: Section::Next,
        list: None,
        date: String::new(),
        spent: 0,
        steps: Vec::new(),
        extra: Vec::new(),
        deeper: Vec::new(),
    }
}

#[test]
fn a_title_ending_in_a_hashtag_with_no_list_keeps_it_after_a_round_trip() {
    let titles = [
        "Fix issue #bug",
        "Fix issue \\#bug",
        "Fix issue \\\\#bug",
        "Fix issue \\word",
        "Fix issue #123",
        "#bug",
        "\\#bug",
    ];
    let tasks: Vec<Task> = titles.iter().map(|t| listless(t)).collect();
    let md = format_tasks(&tasks);
    // Obsidian reads `\#bug` as text, not a tag.
    assert!(md.contains("- [ ] Fix issue \\#bug\n"), "{md}");
    let back = parse_tasks(&md);
    assert_eq!(back.len(), titles.len(), "{md}");
    for (title, t) in titles.iter().zip(&back) {
        assert_eq!(
            (t.title.as_str(), t.list.as_deref()),
            (*title, None),
            "{md}"
        );
    }
    // In a list, the title is written as it is.
    let mut listed = listless("Fix issue #bug");
    listed.list = Some("exam".into());
    let md = format_tasks(&[listed]);
    assert!(md.contains("- [ ] Fix issue #bug #exam\n"), "{md}");
    let back = parse_tasks(&md);
    assert_eq!(
        (back[0].title.as_str(), back[0].list.as_deref()),
        ("Fix issue #bug", Some("exam"))
    );
}

#[test]
fn an_untitled_task_is_not_written_so_its_details_stay_its_own() {
    let mut above = listless("Study");
    above.section = Section::Now;
    let mut untitled = listless("  ");
    untitled.section = Section::Now;
    untitled.list = Some("exam".into());
    untitled.description = "Only mine".into();
    untitled.steps = vec![("A step".into(), false)];
    let md = format_tasks(&[above.clone(), untitled]);
    assert!(!md.contains("Only mine") && !md.contains("A step"), "{md}");
    let back = parse_tasks(&md);
    assert_eq!(back.len(), 1, "{md}");
    assert_eq!(back[0].title, "Study");
    assert!(back[0].description.is_empty() && back[0].steps.is_empty());
}

#[test]
fn a_time_too_big_to_count_is_dropped_not_wrapped() {
    assert_eq!(parse_time("1h 05m 10s"), Some(3910));
    assert_eq!(parse_time("18446744073709551615h"), None);
    assert_eq!(parse_time("5124095576030431h 5124095576030431h"), None);
    assert_eq!(parse_time("99999999999999999999999s"), None);
    let t = parse_tasks("- [ ] Big #exam ⏱ 18446744073709551615h 📅 Fri\n");
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].title.as_str(), t[0].spent), ("Big", 0));
    assert_eq!(
        (t[0].list.as_deref(), t[0].date.as_str()),
        (Some("exam"), "Fri")
    );
}

#[test]
fn a_planted_temp_link_is_never_written_through() {
    use std::os::unix::fs::symlink;
    let root = scratch("temp-link");
    let dir = root.join("focus");
    fs::create_dir_all(dir.join(".trash")).unwrap();
    let victim = root.join("victim");
    fs::write(&victim, "keep").unwrap();
    for (file, tmp) in [
        ("Plans.md", ".Plans.md.sauron-tmp"),
        (TASKS_FILE, ".Tasks.md.sauron-tmp"),
    ] {
        symlink(&victim, dir.join(tmp)).unwrap();
        write(&dir, file, "mine").unwrap();
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), "mine");
        assert!(fs::symlink_metadata(dir.join(tmp)).is_err());
    }
    symlink(&victim, dir.join(".trash/..sauron-trash.sauron-tmp")).unwrap();
    trash(&dir, "Plans").unwrap();
    assert_eq!(list_trash(&dir)[0].name, "Plans");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    // A save checks the path before it reads anything.
    symlink(&root, dir.join("escape")).unwrap();
    let mut rev = Revision::Missing;
    assert!(rev.save(&dir, "escape/victim.md", "x").is_err());
    assert!(rev.save(&dir, "../victim.md", "x").is_err());
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn saving_keeps_a_files_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("perms");
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    for (file, perms) in [("Private.md", 0o600), ("Shared.md", 0o644)] {
        fs::write(dir.join(file), "old").unwrap();
        fs::set_permissions(dir.join(file), fs::Permissions::from_mode(perms)).unwrap();
        write(&dir, file, "new").unwrap();
        assert_eq!(mode(&dir.join(file)), perms);
    }
    write(&dir, "Fresh.md", "new").unwrap();
    assert_eq!(mode(&dir.join("Fresh.md")), 0o600);
    // The trash index too.
    trash(&dir, "Fresh").unwrap();
    let index = dir.join(".trash").join(TRASH_INDEX);
    assert_eq!(mode(&index), 0o600);
    fs::set_permissions(&index, fs::Permissions::from_mode(0o640)).unwrap();
    trash(&dir, "Shared").unwrap();
    assert_eq!(mode(&index), 0o640);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_conflict_keeps_both_versions() {
    let dir = scratch("conflict");
    fs::create_dir_all(dir.join("School")).unwrap();
    fs::write(dir.join("School/Plans.md"), "original").unwrap();
    let mut rev = Revision::of("original");
    fs::write(dir.join("School/Plans.md"), "theirs").unwrap();
    assert_eq!(
        rev.save(&dir, "School/Plans.md", "mine").unwrap(),
        Saved::Conflict {
            copy: "School/Plans (Sauron conflict).md".into()
        }
    );
    assert_eq!(
        rev.save(&dir, "School/Plans.md", "mine again").unwrap(),
        Saved::Conflict {
            copy: "School/Plans (Sauron conflict 2).md".into()
        }
    );
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap();
    assert_eq!(read("School/Plans.md"), "theirs");
    assert_eq!(read("School/Plans (Sauron conflict).md"), "mine");
    assert_eq!(read("School/Plans (Sauron conflict 2).md"), "mine again");
    // Tasks.md, and a file deleted elsewhere, too.
    let mut tasks = Revision::of("- [ ] Old\n");
    let copy = tasks.save(&dir, TASKS_FILE, "- [ ] Mine\n").unwrap();
    assert_eq!(
        copy,
        Saved::Conflict {
            copy: "Tasks (Sauron conflict).md".into()
        }
    );
    assert!(!dir.join(TASKS_FILE).exists());
    // Loading the other version makes saving work again.
    let mut rev = Revision::of(&read("School/Plans.md"));
    assert!(matches!(
        rev.save(&dir, "School/Plans.md", "merged").unwrap(),
        Saved::Written(Some(_))
    ));
    assert_eq!(read("School/Plans.md"), "merged");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_couldnt_be_read_is_never_written_over() {
    let dir = scratch("unreadable-save");
    let bad = b"- [ ] caf\xe9\n";
    fs::write(dir.join(TASKS_FILE), bad).unwrap();
    let mut rev = Revision::Unreadable;
    // Still not text: the edits go beside it.
    assert_eq!(
        rev.save(&dir, TASKS_FILE, "- [ ] Mine\n").unwrap(),
        Saved::Conflict {
            copy: "Tasks (Sauron conflict).md".into()
        }
    );
    assert_eq!(fs::read(dir.join(TASKS_FILE)).unwrap(), bad);
    // Readable again but unknown to us: beside it too.
    fs::write(dir.join(TASKS_FILE), "- [ ] Theirs\n").unwrap();
    assert!(matches!(
        rev.save(&dir, TASKS_FILE, "- [ ] Mine\n").unwrap(),
        Saved::Conflict { .. }
    ));
    assert_eq!(
        fs::read_to_string(dir.join(TASKS_FILE)).unwrap(),
        "- [ ] Theirs\n"
    );
    // Already what we'd write: nothing to keep apart.
    assert!(matches!(
        rev.save(&dir, TASKS_FILE, "- [ ] Theirs\n").unwrap(),
        Saved::Written(_)
    ));
    assert_eq!(rev, Revision::of("- [ ] Theirs\n"));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_can_no_longer_be_read_is_never_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("eacces-save");
    let path = dir.join(TASKS_FILE);
    fs::write(&path, "- [ ] Study\n").unwrap();
    let mut rev = Revision::of("- [ ] Study\n");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read(&path).is_ok();
    let saved = rev.save(&dir, TASKS_FILE, "- [ ] Study hard\n");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    if !readable {
        assert_eq!(
            saved.unwrap(),
            Saved::Conflict {
                copy: "Tasks (Sauron conflict).md".into()
            }
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "- [ ] Study\n");
        assert_eq!(
            fs::read_to_string(dir.join("Tasks (Sauron conflict).md")).unwrap(),
            "- [ ] Study hard\n"
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn names_that_arent_utf8_are_neither_loaded_nor_counted() {
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("non-utf8");
    fs::write(dir.join("Good.md"), "fine").unwrap();
    let bad = std::ffi::OsStr::from_bytes(b"Bad\xff");
    fs::write(dir.join(bad).with_extension("md"), "x").unwrap();
    fs::create_dir_all(dir.join(bad)).unwrap();
    fs::write(dir.join(bad).join("Inside.md"), "x").unwrap();
    let notes = load_notes(&dir).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(count_md(&dir), notes.len());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pipes_and_links_are_not_read() {
    let dir = scratch("fifo");
    fs::write(dir.join("Good.md"), "fine").unwrap();
    for name in ["Pipe.md", TASKS_FILE] {
        let c =
            std::ffi::CString::new(dir.join(name).into_os_string().into_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }
    // Each would block forever if it were opened for reading normally.
    let notes = load_notes(&dir).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(count_md(&dir), 1);
    assert!(read_text(&dir.join("Pipe.md")).is_err());
    assert!(read_text(&dir.join(TASKS_FILE)).is_err());
    std::os::unix::fs::symlink(dir.join("Good.md"), dir.join("Link.md")).unwrap();
    assert!(read_text(&dir.join("Link.md")).is_err());
    // Over 4 MiB is refused, so the note stays read-only.
    fs::write(dir.join("Huge.md"), vec![b'a'; MAX_FILE as usize + 1]).unwrap();
    assert!(read_text(&dir.join("Huge.md")).is_err());
    let notes = load_notes(&dir).unwrap();
    assert!(notes.iter().find(|n| n.name == "Huge").unwrap().read_only);
    fs::remove_dir_all(&dir).unwrap();
}

/// Everything in `md` is still there after a save, and saving again changes
/// nothing.
fn saved(md: &str) -> String {
    let out = format_tasks_doc(&parse_tasks_doc(md));
    assert_eq!(format_tasks_doc(&parse_tasks_doc(&out)), out, "from:\n{md}");
    out
}

#[test]
fn text_sauron_does_not_use_stays_in_tasks_md() {
    let md = "---\ntags: [school]\n---\n\n# Tasks\n\nWhat I'm on this month.\n\n## To Do\n\
        - [ ] One\n\t> about it\n\t- [ ] step\n\t- a bullet\n\t\t- [ ] under the bullet\n\t- [ ] next\n\n\
        A paragraph.\n- bullet\n\t- [ ] under it\n* [ ] star\n- [/] half\n### Sub\n\n\
        ```sh\n- [ ] not a task\n\n## not a heading\n```\n\n- [ ] Two\n\n\
        ## Homework\n- [ ] Three\n\n## In Progress\n\n## Done\n- [x] Four\n> said\n\n\
        ## Archive\n- [x] old\n";
    let doc = parse_tasks_doc(md);
    let titles: Vec<_> = doc.tasks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two", "Three", "Four"]);
    let steps: Vec<_> = doc.tasks[0].steps.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(steps, ["step", "next"]);
    // An own heading is moved up into To Do with its tasks, where they are
    // on the board. Here it's there already, so nothing changes at all.
    assert_eq!(saved(md), md);
}

#[test]
fn own_text_follows_its_task_and_outlives_it() {
    let md = "# Tasks\n\n## To Do\n- [ ] One\n\n## Homework\n- [ ] Two\n\tmine\n\nafter two\n\n\
        ## In Progress\n\n## Done\n";
    let mut doc = parse_tasks_doc(md);
    // Two is started: what's indented goes with it, the rest stays.
    doc.own.leave(&doc.tasks, 1, false);
    doc.tasks[1].section = Section::Now;
    let out = format_tasks_doc(&doc);
    assert!(out.contains("## In Progress\n- [ ] Two\n\tmine\n"), "{out}");
    assert!(
        out.contains("- [ ] One\n\n## Homework\n\nafter two\n"),
        "{out}"
    );
    // Every task deleted: still there.
    doc.tasks.clear();
    let out = format_tasks_doc(&doc);
    assert!(
        out.contains("## To Do\n\n## Homework\n\nafter two\n"),
        "{out}"
    );
    // Archived, a task takes its own lines along.
    let two = &parse_tasks_doc(md).tasks[1];
    assert_eq!(format_task_lines(two, true), ["- [x] Two", "\tmine"]);
}

#[test]
fn a_block_left_open_hides_no_task() {
    let doc = parse_tasks_doc("```\n- [ ] One\n<!-- note\n- [ ] Two\n---\n");
    assert_eq!(doc.tasks.len(), 2);
}

#[test]
fn no_text_is_ever_lost_from_tasks_md() {
    const LINES: [&str; 33] = [
        "  - [ ] w",
        "  - w",
        "- [ ] w",
        "- [x] w",
        "- [ ] a ⏱ 5m w",
        "- [ ] w #school 📅 Fri ⏱ 5m",
        "\t- [ ] w",
        "    - [x] w",
        "\t> w",
        "\tw",
        "\t- w",
        "\t\t- [ ] w",
        "\t```",
        "w",
        "- w",
        "* [ ] w",
        "- [/] w",
        "> w",
        "### w",
        "# w",
        "## w",
        "# Tasks",
        "## To Do",
        "## Now",
        "## Done",
        "## Archive",
        "",
        "",
        "```",
        "<!-- w -->",
        "<!-- w",
        "w -->",
        "---",
    ];
    let mut seed = 7u64;
    let mut random = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for _ in 0..4000 {
        let mut md = String::new();
        let mut words = Vec::new();
        for n in 0..1 + random(14) {
            let line = LINES[random(LINES.len())];
            if line.contains('w') && line != "## Now" {
                words.push(format!("w{n}w"));
                md.push_str(&line.replacen('w', &format!("w{n}w"), 1));
            } else {
                md.push_str(line);
            }
            md.push('\n');
        }
        // Lines out of place may be tidied once more by the next save.
        let mut text = md.clone();
        let steps = |text: &str| -> usize {
            let tasks = parse_tasks_doc(text).tasks;
            tasks.iter().map(|t| 1 + t.steps.len()).sum()
        };
        let shown = steps(&md);
        for _ in 0..3 {
            text = format_tasks_doc(&parse_tasks_doc(&text));
            // Between two marks left open, it can read as a code block.
            let blocks = md.contains("```") || md.contains("<!-- ");
            assert!(
                blocks || steps(&text) >= shown,
                "off the board, from:\n{md}\nto:\n{text}"
            );
            for word in &words {
                assert_eq!(
                    text.matches(word).count(),
                    1,
                    "{word} from:\n{md}\nto:\n{text}"
                );
            }
            let marks = |s: &str| s.matches("```").count();
            assert_eq!(marks(&text), marks(&md), "from:\n{md}\nto:\n{text}");
        }
        assert_eq!(saved(&text), text, "from:\n{md}");
    }
}

#[test]
fn a_heading_stays_with_its_tasks_when_the_one_above_moves() {
    let md = "# Tasks\n\n## To Do\n- [ ] A\nabout a\n\n## Homework\n- [ ] B\n- [ ] C\n\n\
        ## In Progress\n\n## Done\n";
    // A dragged under B: its own text goes along, the heading doesn't.
    let mut doc = parse_tasks_doc(md);
    doc.own.leave(&doc.tasks, 0, true);
    doc.tasks.swap(0, 1);
    let out = format_tasks_doc(&doc);
    assert!(
        out.contains("## To Do\n\n## Homework\n- [ ] B\n- [ ] A\nabout a\n- [ ] C\n"),
        "{out}"
    );
    // A ticked, then not after all: it's back on top, above the heading.
    let mut doc = parse_tasks_doc(md);
    doc.own.leave(&doc.tasks, 0, false);
    doc.tasks[0].section = Section::Done;
    doc.own.leave(&doc.tasks, 0, false);
    doc.tasks[0].section = Section::Next;
    let out = format_tasks_doc(&doc);
    assert!(out.contains("\n## Homework\n- [ ] A\n- [ ] B\n"), "{out}");
    assert!(out.contains("about a"), "{out}");
}

#[test]
fn notes_under_a_step_stay_under_it() {
    let md =
        "# Tasks\n\n## To Do\n- [ ] T\n\tfirst\n\t- [ ] Read\n\t\t- chapter 3\n\t- [ ] Write\n\
        \t\t- 500 words\n\n## In Progress\n\n## Done\n";
    assert_eq!(saved(md), md);
    let step = |s: &str| (s.to_string(), false);
    let lines = |steps: &[&str]| {
        let mut task = parse_tasks_doc(md).tasks.remove(0);
        task.set_steps(steps.iter().map(|s| step(s)).collect());
        format_task_lines(&task, false)[1..]
            .join("|")
            .replace('\t', "")
    };
    assert_eq!(
        lines(&["Write", "Read"]),
        "first|- [ ] Write|- 500 words|- [ ] Read|- chapter 3"
    );
    assert_eq!(
        lines(&["Reread", "Write"]),
        "first|- [ ] Reread|- chapter 3|- [ ] Write|- 500 words"
    );
    assert_eq!(
        lines(&["Write"]),
        "first|- chapter 3|- [ ] Write|- 500 words"
    );
    assert_eq!(lines(&[]), "first|- chapter 3|- 500 words");
    // Moved, then the one that was above removed: still in order.
    let mut task = parse_tasks_doc(md).tasks.remove(0);
    task.set_steps(vec![step("Write"), step("Read")]);
    task.set_steps(vec![step("Write")]);
    let left: Vec<_> = task.extra.iter().map(|(_, l)| l.trim()).collect();
    assert_eq!(left, ["first", "- 500 words", "- chapter 3"]);
    // Two spaces are enough for a step, before and after a save.
    let md = "- [ ] T\n  - [ ] Read\n  - chapter 3\n  - [ ] Write\n  - [ ] Print\n";
    let doc = parse_tasks_doc(&saved(md));
    assert_eq!(doc.tasks[0].steps.len(), 3);
    // What's under a note stays under it, however it's indented.
    let doc = parse_tasks_doc("- [ ] T\n  - note\n\t> quoted\n\t- more\n    - [ ] x\n");
    assert_eq!(doc.tasks[0].extra.len(), 4);
    assert!(doc.tasks[0].description.is_empty());
}

#[test]
fn a_tag_is_not_a_heading() {
    let mut doc = parse_tasks_doc("- [ ] A\n#remember the book\n- [ ] B\n");
    doc.own.leave(&doc.tasks, 0, true);
    doc.tasks.swap(0, 1);
    let out = format_tasks_doc(&doc);
    assert!(
        out.contains("- [ ] B\n- [ ] A\n#remember the book\n"),
        "{out}"
    );
}

#[test]
fn words_after_the_time_go_with_the_title() {
    let read = |line: &str| {
        let t = parse_tasks(line).remove(0);
        (t.title, t.list, t.spent)
    };
    let exam = Some("exam".to_string());
    assert_eq!(
        read("- [ ] Read #exam ⏱ 30m ask Bob for his notes"),
        ("Read ask Bob for his notes".into(), exam.clone(), 1800)
    );
    assert_eq!(read("- [ ] Read ⏱ 30m #exam"), ("Read".into(), exam, 1800));
    assert_eq!(read("- [ ] Read ⏱ 1.5h"), ("Read 1.5h".into(), None, 0));
    assert_eq!(
        read("- [ ] Read ⏱\u{fe0f} 30m"),
        ("Read".into(), None, 1800)
    );
}

#[test]
fn a_mark_at_the_start_and_mixed_indents_are_read() {
    assert_eq!(saved("\u{feff}# Tasks\n").matches("# Tasks").count(), 1);
    let doc = parse_tasks_doc("- [ ] One\n\tnote\n    - [ ] step\n");
    assert_eq!(doc.tasks[0].steps.len(), 1);
}

#[test]
fn many_files_at_once_come_back_in_order() {
    for n in [0, 1, 2, 3, 200] {
        let each = |i: usize| {
            // The first ones finish last.
            std::thread::sleep(std::time::Duration::from_micros(((200 - i) * 5) as u64));
            i * 2
        };
        let got = files::several_at_once((0..n).collect(), each);
        assert_eq!(got, (0..n).map(|i| i * 2).collect::<Vec<_>>());
    }
}

#[test]
fn many_notes_are_all_read_newest_first() {
    let dir = scratch("many");
    fs::create_dir_all(dir.join("In")).unwrap();
    let base = SystemTime::now() - std::time::Duration::from_secs(1000);
    for i in 0..60u64 {
        let folder = if i % 3 == 0 { "In/" } else { "" };
        let path = dir.join(format!("{folder}N{i:02}.md"));
        fs::write(&path, format!("text {i}")).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(base + std::time::Duration::from_secs(i))
            .unwrap();
    }
    fs::write(dir.join("Broken.md"), [0xff, 0xfe]).unwrap();
    let notes = load_notes(&dir).unwrap();
    assert_eq!(notes.len(), 61);
    assert!(notes[0].read_only && notes[0].name == "Broken");
    for (n, i) in notes[1..].iter().zip((0..60).rev()) {
        assert_eq!(
            (n.name.as_str(), n.text.as_str()),
            (&*format!("N{i:02}"), &*format!("text {i}"))
        );
        assert_eq!(n.folder, if i % 3 == 0 { "In" } else { "" });
    }
    fs::remove_dir_all(dir).unwrap();
}
