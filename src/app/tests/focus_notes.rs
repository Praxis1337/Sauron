//! Focus and Notes: tasks, the timer, notes, folders and the trash.

use super::*;
use crate::app::{focus::Part, types::section, update::focus::FocusMsg};
use sauron::focus::Section;

#[test]
fn focus_tasks_notes_and_timer_work_and_save_as_markdown() {
    let (mut app, home) = home_app("focus");
    let _ = app.update(Msg::Tab(Tab::Focus));
    // A first visit has one task to try things on.
    assert_eq!(app.focus.tasks.len(), 1);
    // Add a task in a list.
    let _ = app.update(Msg::Flow(FocusMsg::NewTask(
        "Read the cub3d subject #project".into(),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let id = app.focus.tasks.last().unwrap().id;
    assert_eq!(
        app.focus.tasks.last().unwrap().list.as_deref(),
        Some("project")
    );
    // Attach the timer, run it a minute.
    let _ = app.update(Msg::Flow(FocusMsg::Attach(id)));
    let _ = app.update(Msg::Flow(FocusMsg::Toggle));
    assert!(app.focus.timer.running);
    let _ = app.focus.timer.advance(0.);
    app.focus.last_tick = Some(Instant::now() - Duration::from_secs(4));
    let _ = app.focus_tick();
    assert!(app.focus.task(id).unwrap().spent >= 3);
    // Tick it: Done, and the timer lets go of it.
    let _ = app.update(Msg::Flow(FocusMsg::Tick(id)));
    assert_eq!(app.focus.task(id).unwrap().section, Section::Done);
    assert!(app.focus.attached_task().is_none());
    // Saved as Markdown once typing stops.
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(md.contains("## Done\n- [x] Read the cub3d subject #project"));
    // A new note: name it, write in it, saved as a file.
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    assert_eq!(
        app.focus.notes[0].name, "Untitled",
        "a new note goes on top"
    );
    let _ = app.update(Msg::Flow(FocusMsg::Name("Plans".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert_eq!(app.focus.notes[0].name, "Plans");
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new("see [[Plans]]".into()),
        )),
    )));
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert!(app.focus.dir.join("Plans.md").is_file());
    // Renaming again moves the file and fixes links to it.
    let _ = app.update(Msg::Flow(FocusMsg::Name("Roadmap".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert!(app.focus.dir.join("Roadmap.md").is_file() && !app.focus.dir.join("Plans.md").exists());
    assert_eq!(app.focus.notes[0].text, "see [[Roadmap]]");
    // A folder in front of the name moves it there; links keep working.
    let _ = app.update(Msg::Flow(FocusMsg::Name("School/Roadmap".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert!(app.focus.dir.join("School/Roadmap.md").is_file());
    assert!(!app.focus.dir.join("Roadmap.md").exists());
    assert_eq!(app.focus.notes[0].folder, "School");
    assert_eq!(app.focus.notes[0].text, "see [[Roadmap]]");
    assert_eq!(app.focus.name_draft, "School/Roadmap");
    // It's read back from its folder, and the vault has its .obsidian.
    app.focus_load();
    assert!(app.focus.notes.iter().any(|n| n.path() == "School/Roadmap"));
    assert!(app.focus.dir.join(".obsidian").is_dir());
    // A bad name is refused.
    let _ = app.update(Msg::Flow(FocusMsg::Name("a:b".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert_eq!(app.focus.notes[app.focus.note].name, "Roadmap");
    assert!(!app.focus.error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::Name(".hidden/Roadmap".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert_eq!(app.focus.notes[app.focus.note].folder, "School");
    // Delete takes two presses, and keeps the file in .trash.
    let _ = app.update(Msg::Flow(FocusMsg::Delete));
    assert!(app.focus.dir.join("School/Roadmap.md").is_file());
    app.focus.delete_armed.as_mut().unwrap().1 = a_moment_ago();
    let _ = app.update(Msg::Flow(FocusMsg::Delete));
    assert!(!app.focus.dir.join("School/Roadmap.md").exists());
    assert!(app.focus.dir.join(".trash/Roadmap.md").is_file());
    assert!(app.focus.notes.iter().all(|n| n.name != "Roadmap"));
    // A [[link]] to a note that doesn't exist makes it.
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Ideas".into())));
    assert_eq!(app.focus.notes[app.focus.note].name, "Ideas");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_editor_archive_lists_attach_custom_lengths_and_read_checkboxes() {
    use crate::app::{
        focus::{Mode, Pane, Part, TimerEvent},
        update::focus::{timer_alert_text, FocusMsg},
    };

    let (mut app, home) = home_app("focus-full");
    let _ = app.update(Msg::Tab(Tab::Focus));

    // 1. Custom empty lists in sidebar persist in Tasks.md HTML comment.
    let _ = app.update(Msg::Flow(FocusMsg::StartAddList(true)));
    let _ = app.update(Msg::Flow(FocusMsg::ListDraft("bad list".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddList));
    assert!(!app.focus.error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::ListDraft("#Reading".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddList));
    assert!(app.focus.lists().contains(&"reading".to_string()));
    assert_eq!(app.focus.list.as_deref(), Some("reading"));
    assert!(app.focus.is_removable_empty_list("reading"));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(md.contains("<!-- lists: reading -->"), "{md}");

    // Reloading preserves the empty custom list.
    app.focus_load();
    assert!(app.focus.lists().contains(&"reading".to_string()));

    // 2. Task editor: title, list, soft date, steps (add/rename/tick/reorder/remove), Esc, two-press Delete.
    let _ = app.update(Msg::Flow(FocusMsg::List(None)));
    let id = app.focus.tasks[0].id;
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    assert!(app.focus.task_editor.is_some());
    let _ = app.view();

    // Blank title is refused; valid title updates.
    let _ = app.update(Msg::Flow(FocusMsg::TaskTitle("   ".into())));
    assert!(!app.focus.task_editor.as_ref().unwrap().error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::TaskTitle("Finish minishell".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskDate("Fri".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewList("side-proj".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskApplyNewList));
    assert_eq!(
        app.focus.task(id).unwrap().list.as_deref(),
        Some("side-proj")
    );
    assert!(!app.focus.is_removable_empty_list("side-proj"));

    // Steps: add, rename, tick, reorder, remove.
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewStep("Signals".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskAddStep));
    let count = app.focus.task(id).unwrap().steps.len();
    assert_eq!(count, 3);
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepText(2, "Handle SIGINT".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepToggle(2)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepMove(2, -1)));
    assert_eq!(
        app.focus.task(id).unwrap().steps[1],
        ("Handle SIGINT".into(), true)
    );
    let _ = app.update(Msg::Flow(FocusMsg::TaskStepRemove(0)));
    assert_eq!(app.focus.task(id).unwrap().steps.len(), 2);

    // Escape lets go of the selected task.
    let _ = app.update(Msg::Close);
    assert!(app.focus.task_editor.is_none());

    // Round-trip through Tasks.md.
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap();
    assert!(
        md.contains("- [ ] Finish minishell #side-proj 📅 Fri"),
        "{md}"
    );
    assert!(md.contains("\t- [x] Handle SIGINT"), "{md}");

    // 3. Attach from anywhere (including a Next task and from Timer picker).
    for n in 1..=3 {
        let _ = app.update(Msg::Flow(FocusMsg::NewTask(format!("Task {n} #project"))));
        let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    }
    let next_id = app
        .focus
        .tasks
        .iter()
        .find(|t| t.section == Section::Next)
        .unwrap()
        .id;
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Tasks)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::Attach(next_id)));
    assert_eq!(app.focus.attached, Some(next_id));
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskPicker(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::Attach(id)));
    assert_eq!(app.focus.attached, Some(id));
    assert!(!app.focus.task_picker);
    let _ = app.update(Msg::Flow(FocusMsg::Detach));
    assert_eq!(app.focus.attached, None);

    // 4. Two-press TaskDelete removes the task cleanly.
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(next_id)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    assert!(app.focus.task(next_id).is_some(), "first press only arms");
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    assert!(app.focus.task(next_id).is_some(), "nor does a double-click");
    app.focus.task_editor.as_mut().unwrap().delete_armed = Some(a_moment_ago());
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    assert!(app.focus.task(next_id).is_none());
    assert!(app.focus.task_editor.is_none());

    // 5. Clear Done archives finished tasks into ## Archive (scoped to active list filter).
    let (proj_id, proj_title) = app
        .focus
        .tasks
        .iter()
        .find(|t| t.list.as_deref() == Some("project"))
        .map(|t| (t.id, t.title.clone()))
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Tick(id)));
    let _ = app.update(Msg::Flow(FocusMsg::Tick(proj_id)));
    let _ = app.update(Msg::Flow(FocusMsg::List(Some("project".into()))));
    let _ = app.update(Msg::Flow(FocusMsg::ClearDone));
    assert!(app.focus.clear_done_armed.is_some());
    let _ = app.view();
    app.focus.clear_done_armed = Some(a_moment_ago());
    let _ = app.update(Msg::Flow(FocusMsg::ClearDone));
    assert!(app.focus.task(proj_id).is_none());
    assert!(
        app.focus.task(id).is_some(),
        "Done task in another list stays untouched"
    );
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let file = app.focus.dir.join("Tasks.md");
    let md = std::fs::read_to_string(&file).unwrap();
    assert!(
        md.contains(&format!("## Archive\n- [x] {proj_title} #project")),
        "{md}"
    );
    // Text of the person's own in the file outlives what's done on the board.
    std::fs::write(&file, md.replace("## Done\n", "## Done\nWell done!\n")).unwrap();
    app.focus_load();
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("One more".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let md = std::fs::read_to_string(&file).unwrap();
    assert!(md.contains("## Done\nWell done!\n"), "{md}");
    assert!(md.contains("- [ ] One more"), "{md}");
    // So does its place, when the file is edited elsewhere meanwhile.
    let grouped = "# Tasks\n\n## To Do\n- [ ] A\n- [ ] B\n\n## Homework\n- [ ] C\n\n\
        ## In Progress\n\n## Done\n";
    std::fs::write(&file, grouped).unwrap();
    app.reload_tasks_preserving_selection();
    let edited = grouped.replace("- [ ] A\n", "- [ ] New\n- [ ] A\n");
    std::fs::write(&file, &edited).unwrap();
    app.reload_tasks_preserving_selection();
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    // Ticking and deleting leave the heading over its own tasks.
    let find = |app: &App, title: &str| {
        app.focus
            .tasks
            .iter()
            .find(|t| t.title == title)
            .unwrap()
            .id
    };
    let b = find(&app, "B");
    let _ = app.update(Msg::Flow(FocusMsg::Tick(b)));
    let a = find(&app, "A");
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(a)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    app.focus.task_editor.as_mut().unwrap().delete_armed = Some(a_moment_ago());
    let _ = app.update(Msg::Flow(FocusMsg::TaskDelete));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(
        after.contains("- [ ] New\n\n## Homework\n- [ ] C\n"),
        "{after}"
    );
    std::fs::write(&file, md).unwrap();
    app.reload_tasks_preserving_selection();
    // Reload preserves archive verbatim without bringing the archived task back into Done.
    app.focus_load();
    assert!(!app.focus.tasks.iter().any(|t| t.title == proj_title));
    assert!(!app.focus.archive.is_empty());

    // Remove empty custom list from sidebar.
    let _ = app.update(Msg::Flow(FocusMsg::RemoveList("reading".into())));
    assert!(!app.focus.lists().contains(&"reading".to_string()));

    // 6. Custom Sprint & Pomodoro lengths persist in settings.ini and restore on restart.
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.update(Msg::Flow(FocusMsg::SprintCustomToggle));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::SprintDraft("40".into())));
    let _ = app.update(Msg::Flow(FocusMsg::SprintApply));
    assert_eq!(app.focus.timer.sprint_min, 40);
    assert_eq!(app.c.focus_sprint_min, 40);

    let _ = app.update(Msg::Flow(FocusMsg::Mode(Mode::Pomodoro)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::PomoStep {
        work: true,
        delta: 5,
    }));
    let _ = app.update(Msg::Flow(FocusMsg::PomoBreakDraft("8".into())));
    let _ = app.update(Msg::Flow(FocusMsg::PomoApply));
    assert_eq!(app.focus.timer.work_min, 30);
    assert_eq!(app.focus.timer.break_min, 8);
    let reloaded_cfg = Config::load(&app.p).unwrap();
    assert_eq!(reloaded_cfg.focus_sprint_min, 40);
    assert_eq!(reloaded_cfg.focus_pomo_work_min, 30);
    assert_eq!(reloaded_cfg.focus_pomo_break_min, 8);
    let (restarted, _) = App::new((app.p.clone(), reloaded_cfg, Tab::Focus));
    assert_eq!(restarted.focus.timer.sprint_min, 40);
    assert_eq!(restarted.focus.timer.work_min, 30);
    assert_eq!(restarted.focus.timer.break_min, 8);

    // 7. Timer alert wording for Sprint & Pomodoro.
    assert_eq!(
        timer_alert_text(TimerEvent::SprintFinished, Some("minishell")),
        "Sprint done — minishell."
    );
    assert!(timer_alert_text(
        TimerEvent::BreakStarted {
            break_min: 8,
            round: 1
        },
        None
    )
    .contains("8 min break"));
    assert!(timer_alert_text(TimerEvent::BreakEnded { round: 2 }, None).contains("round 2"));
    assert!(timer_alert_text(TimerEvent::PomodoroFinished, None).contains("4 rounds"));

    // 8. Clickable checkboxes in a note's Read view. There's no pinned
    // scratchpad: Notes starts empty.
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    assert!(app.focus.notes.is_empty());
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    let _ = app.update(Msg::Flow(FocusMsg::Name("Errands".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new("- [ ] buy coffee\n\t- [x] grind beans\n".into()),
        )),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ToggleCheckbox(0)));
    let _ = app.update(Msg::Flow(FocusMsg::ToggleCheckbox(1)));
    assert_eq!(
        app.focus.notes[0].text,
        "- [x] buy coffee\n\t- [ ] grind beans\n"
    );
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert_eq!(
        std::fs::read_to_string(app.focus.dir.join("Errands.md")).unwrap(),
        "- [x] buy coffee\n\t- [ ] grind beans\n"
    );

    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new("# Plan\n- [ ] step one\n".into()),
        )),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ToggleCheckbox(1)));
    assert_eq!(app.focus.notes[0].text, "# Plan\n- [x] step one\n");

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_inspector_follows_the_selected_task_and_folds_to_a_rail() {
    use crate::app::{
        focus::{Pane, Part},
        update::focus::FocusMsg,
    };

    let (mut app, home) = home_app("focus-inspector");
    let _ = app.update(Msg::Tab(Tab::Focus));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask(
        "Read the cub3d subject".into(),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let id = app.focus.tasks.last().unwrap().id;
    assert_eq!(app.focus.pane, Pane::Timer);

    // Hidden: a rail with the clock. Picking a task opens the inspector on it.
    let _ = app.update(Msg::Flow(FocusMsg::Inspector(false)));
    assert!(!app.focus.inspector);
    let _ = app.view();
    // Even where the board would rather have the room.
    app.window_size = iced::Size::new(980., 700.);
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    assert!(app.focus.inspector && app.focus_side_open());
    assert_eq!(app.focus.pane, Pane::Task);
    assert_eq!(app.focus.task_editor.as_ref().map(|d| d.id), Some(id));
    let _ = app.view();

    // Picking it again keeps what's typed; other tabs keep the selection.
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewStep("Make a map".into())));
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    assert_eq!(
        app.focus.task_editor.as_ref().unwrap().new_step,
        "Make a map"
    );
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.view();
    assert!(app.focus.task_editor.is_some());

    // The picker closes when leaving the Timer tab.
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Timer)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskPicker(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::Pane(Pane::Task)));
    assert!(!app.focus.task_picker);

    // Dragging a card: a press without moving selects it; carried past a
    // few pixels it lands where it's dropped, before the card it's over.
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Revise exam rank 03".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Peer eval".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("ft_printf".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    let next: Vec<u64> = app
        .focus
        .tasks
        .iter()
        .filter(|t| t.section == Section::Next)
        .map(|t| t.id)
        .collect();
    assert!(!next.is_empty());
    let carried = app.focus.now().last().unwrap().id;
    let _ = app.update(Msg::Flow(FocusMsg::CardPress(carried)));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(12., 11.))));
    assert!(
        !app.focus.drag.as_ref().unwrap().lifted,
        "a small wobble is a click"
    );
    let _ = app.update(Msg::Flow(FocusMsg::CardRelease));
    assert_eq!(app.focus.task_editor.as_ref().map(|d| d.id), Some(carried));
    let _ = app.update(Msg::Flow(FocusMsg::CardPress(carried)));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(260., 40.))));
    assert!(app.focus.drag.as_ref().unwrap().lifted);
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::CardOverColumn(Section::Next)));
    let _ = app.update(Msg::Flow(FocusMsg::CardOver(next[0])));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::CardRelease));
    assert!(app.focus.drag.is_none());
    let order: Vec<u64> = app
        .focus
        .tasks
        .iter()
        .filter(|t| t.section == Section::Next)
        .map(|t| t.id)
        .collect();
    assert_eq!(
        order[0], carried,
        "dropped just before the card it was over"
    );
    // Esc while carrying puts it back.
    let _ = app.update(Msg::Flow(FocusMsg::CardPress(next[0])));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(0., 0.))));
    let _ = app.update(Msg::Flow(FocusMsg::CardMove(iced::Point::new(90., 0.))));
    let _ = app.update(Msg::Close);
    assert!(app.focus.drag.is_none());

    // Home's widget ticks any step of a task, and unticks it again.
    let _ = app.update(Msg::Flow(FocusMsg::EditTask(id)));
    let _ = app.update(Msg::Flow(FocusMsg::TaskNewStep("Make a map".into())));
    let _ = app.update(Msg::Flow(FocusMsg::TaskAddStep));
    let _ = app.update(Msg::Flow(FocusMsg::StepToggle(id, 0)));
    assert!(app.focus.task(id).unwrap().steps[0].1);
    assert!(
        app.focus.task_editor.as_ref().unwrap().steps[0].1,
        "the inspector follows"
    );
    let _ = app.update(Msg::Flow(FocusMsg::StepToggle(id, 0)));
    assert!(!app.focus.task(id).unwrap().steps[0].1);

    // Notes: search filters the list (and the page still draws).
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteQuery("nothing like this".into())));
    let _ = app.view();
    assert_eq!(app.focus.part, Part::Notes);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_links_never_write_over_tasks_and_quit_saves_pending_edits() {
    use crate::app::{focus::Part, update::focus::FocusMsg};
    let (mut app, home) = home_app("focus-links");
    let _ = app.update(Msg::Tab(Tab::Focus));
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Keep me".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    let tasks_md = app.focus.dir.join("Tasks.md");
    assert!(std::fs::read_to_string(&tasks_md)
        .unwrap()
        .contains("Keep me"));

    // [[Tasks]] opens the task list; it never becomes a note over Tasks.md.
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Tasks".into())));
    assert_eq!(app.focus.part, Part::Tasks);
    assert!(!app
        .focus
        .notes
        .iter()
        .any(|n| n.name.eq_ignore_ascii_case("tasks")));
    // A name that can't be a file is refused, not made into a note.
    let before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("../escape".into())));
    assert_eq!(app.focus.notes.len(), before);
    assert!(!app.focus.error.is_empty());
    // A heading link opens (or makes) the note itself.
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Ideas#Step 1".into())));
    assert_eq!(app.focus.notes[app.focus.note].name, "Ideas");
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert!(std::fs::read_to_string(&tasks_md)
        .unwrap()
        .contains("Keep me"));

    // An edit still inside its 700 ms pause is written when Sauron quits.
    let _ = app.update(Msg::Flow(FocusMsg::NewTask("Last second".into())));
    let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    app.focus.tasks_dirty = Some(Instant::now());
    let _ = app.update(Msg::Quit);
    assert!(std::fs::read_to_string(&tasks_md)
        .unwrap()
        .contains("Last second"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn focus_read_only_note_refuses_edits_saves_and_open_link_overwrite() {
    use crate::app::{focus::Part, update::focus::FocusMsg};
    use iced::widget::text_editor;

    let (mut app, home) = home_app("focus-readonly");
    let focus_dir = sauron::focus::folder(&app.p.data_dir, None);
    std::fs::create_dir_all(&focus_dir).unwrap();
    let original_bytes = vec![0xff, 0xfe, 0x00, 0x42, 0x43];
    let bad_path = focus_dir.join("Legacy.md");
    std::fs::write(&bad_path, &original_bytes).unwrap();
    std::fs::write(focus_dir.join("Normal.md"), "ok").unwrap();
    app.focus_load();

    let _ = app.update(Msg::Tab(Tab::Focus));
    let _ = app.update(Msg::Flow(FocusMsg::Part(Part::Notes)));

    // OpenLink must open the existing read-only entry rather than creating a new note over it.
    let count_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Legacy".into())));
    assert_eq!(app.focus.notes.len(), count_before);
    assert_eq!(app.focus.notes[app.focus.note].name, "Legacy");
    assert!(app.focus.notes[app.focus.note].read_only);
    assert!(
        app.focus.error.contains("Legacy.md"),
        "expected filename in error: {}",
        app.focus.error
    );

    // Editor refuses edits on a read-only note and names the file.
    app.focus.error.clear();
    let _ = app.update(Msg::Flow(FocusMsg::Edit(text_editor::Action::Edit(
        text_editor::Edit::Insert('x'),
    ))));
    assert!(app.focus.notes[app.focus.note].text.is_empty());
    assert!(app.focus.notes_dirty.is_none());
    assert!(
        app.focus.error.contains("Legacy.md"),
        "expected filename in error: {}",
        app.focus.error
    );

    // Even if in-memory text were dirtied, focus_save_notes refuses to write over it.
    app.focus.error.clear();
    let idx = app.focus.note;
    app.focus.notes[idx].text = "clobber".into();
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    assert!(
        app.focus.error.contains("Legacy.md"),
        "expected filename in error: {}",
        app.focus.error
    );
    assert_eq!(
        std::fs::read(&bad_path).unwrap(),
        original_bytes,
        "original non-UTF-8 file must never be overwritten"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn notes_move_into_folders_by_drag_menu_and_undo() {
    use crate::app::{focus::NoteTarget, update::focus::FocusMsg};
    let (mut app, home) = home_app("note-moves");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let long_ago = Instant::now() - Duration::from_secs(2);
    let new_note = |app: &mut App, folder: &str, name: &str, text: &str| {
        let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(folder.into())));
        assert!(app.focus.naming, "named right in the list");
        let _ = app.update(Msg::Flow(FocusMsg::NamingDraft(name.into())));
        let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
        assert!(!app.focus.naming);
        let _ = app.update(Msg::Flow(FocusMsg::Edit(
            iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
                std::sync::Arc::new(text.into()),
            )),
        )));
        app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    };
    new_note(&mut app, "School", "Exam plan", "plan");
    new_note(&mut app, "", "Ideas", "see [[Exam plan]]");
    new_note(&mut app, "", "Reading", "books");
    let dir = app.focus.dir.clone();
    assert!(dir.join("School/Exam plan.md").exists());
    let idx = |app: &App, path: &str| {
        app.focus
            .notes
            .iter()
            .position(|n| n.path() == path)
            .unwrap()
    };

    // A press and release without moving just opens the note.
    let reading = idx(&app, "Reading");
    let _ = app.update(Msg::Flow(FocusMsg::NotePress(reading)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 20.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert_eq!(app.focus.notes[app.focus.note].path(), "Reading");

    // Drag Ideas onto the folded School folder: held a moment, it opens;
    // dropped, the note moves there and Undo is offered.
    app.focus.folded_folders.insert("School".into());
    let ideas = idx(&app, "Ideas");
    let _ = app.update(Msg::Flow(FocusMsg::NotePress(ideas)));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 20.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(40., 60.))));
    assert!(app.focus.note_drag.as_ref().unwrap().lifted.is_some());
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("School".into()))));
    app.focus.note_drag.as_mut().unwrap().over_at = long_ago;
    let _ = app.update(Msg::Frame);
    assert!(
        !app.focus.folded_folders.contains("School"),
        "held over it, it opens"
    );
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(dir.join("School/Ideas.md").exists() && !dir.join("Ideas.md").exists());
    assert_eq!(app.focus.note_moved.as_ref().unwrap().path, "School/Ideas");
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::UndoMove));
    assert!(dir.join("Ideas.md").exists() && !dir.join("School/Ideas.md").exists());
    assert!(app.focus.note_moved.is_none());

    // A note with that name already there: nothing moves, the folder shakes.
    new_note(&mut app, "School", "Reading", "other");
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "Reading".into(),
        "School".into(),
    )));
    assert!(dir.join("Reading.md").exists());
    assert_eq!(app.focus.refused.as_ref().unwrap().0, "School");
    assert!(!app.focus.error.is_empty());

    // The right-click menu moves, renames and trashes.
    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Note(
        "Ideas".into(),
    )))));
    let _ = app.update(Msg::Flow(FocusMsg::ContextMoveList));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "Ideas".into(),
        "School".into(),
    )));
    assert!(app.focus.context.is_none());
    assert!(dir.join("School/Ideas.md").exists());
    let _ = app.update(Msg::Flow(FocusMsg::RenameNote("School/Ideas".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("Ideas 2".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    assert!(dir.join("School/Ideas 2.md").exists());
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("School/Ideas 2".into())));
    assert!(!dir.join("School/Ideas 2.md").exists());

    // A new note left unnamed and empty goes away on Esc; the menus close.
    let before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::NewMenu(true)));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn("School".into())));
    assert!(!app.focus.new_menu);
    assert_eq!(app.focus.notes.len(), before + 1);
    let _ = app.update(Msg::Close);
    assert_eq!(app.focus.notes.len(), before);
    // A folder made inside another, named in the list.
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn("School".into())));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("C".into())));
    let notes_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert_eq!(
        app.focus.notes.len(),
        notes_before,
        "an empty folder, no note in it"
    );
    assert!(dir.join("School/C").is_dir());
    let _ = app.view();
    // It is kept across a reload, and it can take a note by drag or menu.
    app.focus_load();
    assert!(app.focus.folder_list().contains(&"School/C".to_string()));
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "Reading".into(),
        "School/C".into(),
    )));
    assert!(dir.join("School/C/Reading.md").exists());
    // Only an empty folder can be deleted.
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("School/C".into())));
    assert!(dir.join("School/C").is_dir() && !app.focus.error.is_empty());
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("Empty".into())));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("Empty".into())));
    assert!(!dir.join("Empty").exists());
    assert!(!app.focus.folder_list().contains(&"Empty".to_string()));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn notes_palette_menus_empty_folders_and_naming_edge_cases() {
    use crate::app::{
        focus::NoteTarget,
        update::{
            focus::FocusMsg,
            palette::{Command, PaletteHit},
        },
    };
    let (mut app, home) = home_app("notes-polish");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    let long_ago = Instant::now() - Duration::from_secs(2);

    // Closing Ctrl+P keeps its hits for the fade-out copy instead of flashing empty.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("graph".into()));
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());
    let closing = &app.palette_closing.as_ref().unwrap().0;
    assert!(app
        .palette_hits_for(closing)
        .contains(&PaletteHit::Command(Command::Graph)));
    let _ = app.view();

    // Esc on a right-click menu closes it without flashing the New menu open.
    app.focus.new_menu = false;
    app.focus.new_menu_at = long_ago;
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft("A/B".into())));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert!(dir.join("A/B").is_dir());

    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Folder(
        "A".into(),
    )))));
    let _ = app.update(Msg::Close);
    assert!(app.focus.context.is_none());
    assert!(!app.focus.new_menu);
    assert_eq!(app.focus.new_menu_at, long_ago);

    // Folding from a folder's right-click menu closes the menu.
    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Folder(
        "A".into(),
    )))));
    let _ = app.update(Msg::Flow(FocusMsg::FoldFolder("A".into())));
    assert!(app.focus.context.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::FoldFolder("A".into())));

    // Esc closes the inline New folder input and clears its parent.
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn("A".into())));
    assert!(app.focus.adding_folder && app.focus.folder_parent == "A");
    let _ = app.update(Msg::Close);
    assert!(!app.focus.adding_folder && app.focus.folder_parent.is_empty());

    // Deleting a nested empty folder (A/B) keeps its empty parent (A) visible.
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("A/B".into())));
    assert!(!dir.join("A/B").exists() && dir.join("A").is_dir());
    assert!(app.focus.folder_list().contains(&"A".to_string()));

    // Fold all folders is offered in Ctrl+P even when only empty folders exist.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("fold all".into()));
    assert!(app
        .palette_hits()
        .contains(&PaletteHit::Command(Command::FoldAll)));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.focus.folded_folders.contains("A"));
    assert!(app.focus.fold_at.contains_key("A"));

    // External empty folder creation refreshes via focus_tick without a note edit.
    std::fs::create_dir_all(dir.join("ExternalEmpty")).unwrap();
    app.focus.tasks_dirty = None;
    app.focus.notes_dirty = None;
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app
        .focus
        .folder_list()
        .contains(&"ExternalEmpty".to_string()));

    // Confirming an inline note name persists it to disk even when empty.
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn("A".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("EmptyNamed".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    assert!(dir.join("A/EmptyNamed.md").is_file());
    app.focus_load();
    assert!(app.focus.notes.iter().any(|n| n.path() == "A/EmptyNamed"));

    // Starting another action mid-naming cleans up the abandoned unsaved note.
    let count_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert_eq!(app.focus.notes.len(), count_before + 1);
    let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
    assert_eq!(app.focus.notes.len(), count_before);
    assert!(!app.focus.naming);
    let _ = app.update(Msg::Close);

    // Moving a note into a brand-new folder via top rename tracks that folder on disk.
    let i = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "A/EmptyNamed")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Note(i)));
    let _ = app.update(Msg::Flow(FocusMsg::Name("MovedDir/EmptyNamed".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let _ = app.update(Msg::Flow(FocusMsg::MoveNote(
        "MovedDir/EmptyNamed".into(),
        String::new(),
    )));
    assert!(app.focus.folder_list().contains(&"MovedDir".to_string()));
    let _ = app.view();

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn folders_can_be_dragged_renamed_moved_and_undone() {
    use crate::app::{focus::NoteTarget, update::focus::FocusMsg};
    let (mut app, home) = home_app("folder-drag-rename");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    let long_ago = Instant::now() - Duration::from_secs(2);

    let make_folder = |app: &mut App, path: &str| {
        let _ = app.update(Msg::Flow(FocusMsg::NewFolderIn(String::new())));
        let _ = app.update(Msg::Flow(FocusMsg::FolderDraft(path.into())));
        let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    };
    let make_note = |app: &mut App, folder: &str, name: &str, text: &str| {
        let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(folder.into())));
        let _ = app.update(Msg::Flow(FocusMsg::NamingDraft(name.into())));
        let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
        let _ = app.update(Msg::Flow(FocusMsg::Edit(
            iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
                std::sync::Arc::new(text.into()),
            )),
        )));
        app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    };

    make_folder(&mut app, "School/C");
    make_folder(&mut app, "Archive");
    make_note(&mut app, "School/C", "Pipes", "# Pipes");
    make_note(
        &mut app,
        "",
        "Index",
        "see [[School/C/Pipes]] and [[Pipes]]",
    );
    assert!(dir.join("School/C/Pipes.md").is_file());

    // Pressing and releasing a folder without dragging folds and unfolds it.
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(app.focus.folded_folders.contains("School"));
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(!app.focus.folded_folders.contains("School"));

    // Dragging School onto folded Archive: held over Archive opens it; dropping
    // moves School (with School/C/Pipes), rewrites links, and offers Undo.
    app.focus.folded_folders.insert("Archive".into());
    let pipes_idx = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "School/C/Pipes")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Note(pipes_idx)));
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 50.))));
    assert!(app.focus.note_drag.as_ref().unwrap().lifted.is_some());
    // Hovering over itself or its own subfolder is ignored.
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("School/C".into()))));
    assert!(app.focus.note_drag.as_ref().unwrap().over.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some("Archive".into()))));
    app.focus.note_drag.as_mut().unwrap().over_at = long_ago;
    let _ = app.update(Msg::Frame);
    assert!(!app.focus.folded_folders.contains("Archive"));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));

    assert!(dir.join("Archive/School/C/Pipes.md").is_file());
    assert!(!dir.join("School").exists());
    assert_eq!(app.focus.name_draft, "Archive/School/C/Pipes");
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Archive/School/C/Pipes]] and [[Pipes]]");
    assert_eq!(
        app.focus
            .note_moved
            .as_ref()
            .map(|m| (m.is_folder, m.path.as_str())),
        Some((true, "Archive/School"))
    );
    let _ = app.view();

    // Undo puts School and all links right back.
    let _ = app.update(Msg::Flow(FocusMsg::UndoMove));
    assert!(dir.join("School/C/Pipes.md").is_file());
    assert!(!dir.join("Archive/School").exists());
    assert!(app.focus.note_moved.is_none());
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[School/C/Pipes]] and [[Pipes]]");

    // Dragging nested School/C to the top level promotes it to C.
    let _ = app.update(Msg::Flow(FocusMsg::FolderPress("School/C".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(10., 10.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteMove(iced::Point::new(20., 50.))));
    let _ = app.update(Msg::Flow(FocusMsg::NoteOver(Some(String::new()))));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::NoteRelease));
    assert!(dir.join("C/Pipes.md").is_file() && dir.join("School").is_dir());
    assert!(app.focus.folder_list().contains(&"School".to_string()));
    assert!(app.focus.folder_list().contains(&"C".to_string()));

    // Moving onto a folder that already has a same-named child shakes and refuses.
    make_folder(&mut app, "Archive/C");
    let _ = app.update(Msg::Flow(FocusMsg::MoveFolder(
        "C".into(),
        "Archive".into(),
    )));
    assert!(dir.join("C/Pipes.md").is_file());
    assert_eq!(app.focus.refused.as_ref().unwrap().0, "Archive");
    assert!(!app.focus.error.is_empty());

    // Right-click folder menu expands Move to… and supports inline Rename + Esc cancel.
    let _ = app.update(Msg::Flow(FocusMsg::Context(Some(NoteTarget::Folder(
        "C".into(),
    )))));
    let _ = app.update(Msg::Flow(FocusMsg::ContextMoveList));
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::RenameFolder("C".into())));
    assert_eq!(app.focus.renaming_folder.as_deref(), Some("C"));
    let _ = app.view();
    // Slashes are refused in inline rename.
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDraft("Bad/Name".into())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDone));
    assert!(!app.focus.error.is_empty());
    assert_eq!(app.focus.renaming_folder.as_deref(), Some("C"));
    // Valid rename updates disk, notes, fold state, and explicit links.
    app.focus.folded_folders.insert("C".into());
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDraft("Systems".into())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDone));
    assert!(app.focus.renaming_folder.is_none());
    assert!(dir.join("Systems/Pipes.md").is_file() && !dir.join("C").exists());
    assert!(app.focus.folded_folders.contains("Systems"));
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Systems/Pipes]] and [[Pipes]]");

    // Esc cancels inline folder rename without touching disk.
    let _ = app.update(Msg::Flow(FocusMsg::RenameFolder("Systems".into())));
    let _ = app.update(Msg::Flow(FocusMsg::FolderRenameDraft("Other".into())));
    let _ = app.update(Msg::Close);
    assert!(app.focus.renaming_folder.is_none());
    assert!(dir.join("Systems/Pipes.md").is_file());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn notes_trash_markdown_and_shortcuts_in_the_app() {
    let (mut app, home) = home_app("trash-view");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDraft("Plan".into())));
    let _ = app.update(Msg::Flow(FocusMsg::NamingDone));
    let _ = app.update(Msg::Flow(FocusMsg::Edit(
        iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
            std::sync::Arc::new(
                "# Plan\n## Step\n### Sub\n**bold** *it* `code` [[Plan]] #tag\n> quote\n1. one\n---\n```\nlet x = 1;\n```\n".into(),
            ),
        )),
    )));
    app.focus.notes_dirty = Some(Instant::now() - Duration::from_secs(1));
    let _ = app.focus_tick();
    // Ctrl+E reads it; the richer Markdown draws without trouble.
    let _ = app.update(Msg::Flow(FocusMsg::ToggleRead));
    assert!(app.focus.read);
    let _ = app.view();
    let _ = app.update(Msg::Flow(FocusMsg::ToggleRead));
    assert!(!app.focus.read);
    // F2 names it in the list.
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(app.focus.naming);
    let _ = app.update(Msg::Close);
    // Trash it (menu), see it in the trash, restore it.
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("Plan".into())));
    assert!(app.focus.notes.iter().all(|n| n.name != "Plan"));
    assert_eq!(app.focus.trash.len(), 1);
    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.view();
    let file = app.focus.trash[0].file.clone();
    let _ = app.update(Msg::Flow(FocusMsg::RestoreNote(file)));
    assert!(app.focus.trash.is_empty() && !app.focus.trash_open);
    assert_eq!(app.focus.notes[app.focus.note].name, "Plan");
    // Empty asks twice.
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("Plan".into())));
    let _ = app.update(Msg::Flow(FocusMsg::EmptyTrash));
    assert_eq!(app.focus.trash.len(), 1, "first press only arms it");
    let _ = app.update(Msg::Flow(FocusMsg::EmptyTrash));
    assert!(
        !app.focus.trash.is_empty(),
        "a double-click empties nothing"
    );
    app.focus.trash_armed.as_mut().unwrap().1 = a_moment_ago();
    let _ = app.update(Msg::Flow(FocusMsg::EmptyTrash));
    assert!(app.focus.trash.is_empty());
    // Ctrl+/ opens Settings on the shortcuts; the new sections draw.
    let _ = app.update(Msg::ShowShortcuts);
    assert_eq!(
        (app.tab, app.settings_section),
        (Tab::Settings, section::KEYBOARD)
    );
    let _ = app.view();
    let _ = app.update(Msg::SettingsSection(section::FOCUS_NOTES));
    let _ = app.view();
    // Settings › Island draws, and so does it with the island off.
    let _ = app.update(Msg::SettingsSection(section::ISLAND));
    let _ = app.view();
    app.c.desktop_clock.enabled = false;
    let _ = app.view();
    app.c.desktop_clock.enabled = true;
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn trash_exits_on_mode_or_note_actions_and_esc() {
    let (mut app, home) = home_app("trash-stuck");
    let _ = app.update(Msg::Tab(Tab::Notes));
    std::fs::write(app.focus.dir.join("Alpha.md"), "# Heading\nBody").unwrap();
    app.focus_load();

    // Clicking Edit, Read, Ctrl+E, Graph, NewNote, OpenLink, JumpHeading,
    // RenameNote, or Esc all exit Trash.
    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    assert!(app.focus.trash_open);
    let _ = app.update(Msg::Flow(FocusMsg::Read(false)));
    assert!(!app.focus.trash_open, "Read(false) left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    assert!(!app.focus.trash_open, "Read(true) left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::ToggleRead));
    assert!(!app.focus.trash_open, "ToggleRead left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    assert!(
        !app.focus.trash_open && app.focus.graph,
        "Graph(true) left Trash stuck open"
    );

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert!(!app.focus.trash_open, "NewNoteIn left Trash stuck open");
    let _ = app.update(Msg::Close); // cancel Untitled

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::OpenLink("Alpha".into())));
    assert!(!app.focus.trash_open, "OpenLink left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::JumpHeading(0, "Heading".into())));
    assert!(!app.focus.trash_open, "JumpHeading left Trash stuck open");

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::RenameNote("Alpha".into())));
    assert!(!app.focus.trash_open, "RenameNote left Trash stuck open");
    let _ = app.update(Msg::Close); // cancel rename

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Close);
    assert!(!app.focus.trash_open, "Esc left Trash stuck open");

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn f2_does_not_delete_new_note_or_fire_in_trash_and_graph() {
    let (mut app, home) = home_app("f2-naming");
    let _ = app.update(Msg::Tab(Tab::Notes));
    std::fs::write(app.focus.dir.join("Existing.md"), "keep").unwrap();
    app.focus_load();
    let before = app.focus.notes.len();

    // Start creating a new note, then press F2 while already naming it.
    let _ = app.update(Msg::Flow(FocusMsg::NewNoteIn(String::new())));
    assert!(app.focus.naming);
    assert_eq!(app.focus.notes.len(), before + 1);
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(
        app.focus.naming && app.focus.notes.len() == before + 1,
        "F2 while naming a new note deleted the note!"
    );
    let _ = app.update(Msg::Close);

    // F2 should not start renaming while Trash or Graph is open.
    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(true)));
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(
        !app.focus.naming,
        "F2 should be ignored while Trash is open"
    );

    let _ = app.update(Msg::Flow(FocusMsg::ShowTrash(false)));
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    let _ = app.update(Msg::Flow(FocusMsg::RenameOpen));
    assert!(
        !app.focus.naming,
        "F2 should be ignored while Graph is open"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn restore_preserves_read_only_records_folder_and_clears_graph_hover() {
    let (mut app, home) = home_app("restore-ro");
    let _ = app.update(Msg::Tab(Tab::Notes));
    std::fs::create_dir_all(app.focus.dir.join("Binary")).unwrap();
    std::fs::write(app.focus.dir.join("Binary/Raw.md"), [0xff, 0xfe, 0x00]).unwrap();
    app.focus_load();
    assert!(app.focus.notes[0].read_only);

    // Trash it, then remove the now-empty folder.
    let _ = app.update(Msg::Flow(FocusMsg::TrashNote("Binary/Raw".into())));
    let _ = app.update(Msg::Flow(FocusMsg::DeleteFolder("Binary".into())));
    assert!(!app.focus.disk_folders.contains(&"Binary".to_string()));
    app.focus.graph_hover = Some(0);
    app.focus.graph_hover_prev = Some(0);

    let file = app.focus.trash[0].file.clone();
    let _ = app.update(Msg::Flow(FocusMsg::RestoreNote(file)));
    assert!(
        app.focus.notes[0].read_only,
        "Restored non-UTF-8 note lost read_only protection!"
    );
    assert!(
        !app.focus.error.is_empty(),
        "Restored read-only note should display its read-only warning"
    );
    assert!(
        app.focus.disk_folders.contains(&"Binary".to_string()),
        "Restored note's recreated folder missing from disk_folders"
    );
    assert!(
        app.focus.graph_hover.is_none() && app.focus.graph_hover_prev.is_none(),
        "RestoreNote left stale graph_hover indices"
    );

    std::fs::remove_dir_all(home).unwrap();
}

/// A board with these tasks to do, on screen, motion on.
fn board(name: &str, titles: &[&str]) -> (App, std::path::PathBuf) {
    let (mut app, home) = calm_app(name);
    app.system_calm = false;
    app.tab = Tab::Focus;
    app.focused = true;
    app.focus.part = Part::Tasks;
    app.focus.tasks.clear();
    for t in titles {
        app.focus.new_task = (*t).into();
        let _ = app.update(Msg::Flow(FocusMsg::AddTask));
    }
    (app, home)
}

#[test]
fn a_ticked_card_stays_a_moment_and_ticked_again_is_back_in_its_place() {
    let (mut app, home) = board("tick-hold", &["a", "b", "c"]);
    let ids = |app: &App, s| -> Vec<u64> { app.focus.column(s).iter().map(|t| t.id).collect() };
    let before = ids(&app, Section::Now);
    assert_eq!(before.len(), 3);
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[1])));
    // Done at once in Tasks.md; its card is still where it was.
    assert_eq!(app.focus.task(before[1]).unwrap().section, Section::Done);
    assert_eq!(ids(&app, Section::Now), before);
    assert!(ids(&app, Section::Done).is_empty());
    assert!(app.focus_animating());
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[1])));
    assert_eq!(ids(&app, Section::Now), before);
    assert!(app.focus.leaving.is_empty());
    let order: Vec<u64> = app.focus.now().map(|t| t.id).collect();
    assert_eq!(order, before, "and in the file");
    // The first one too.
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[0])));
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[0])));
    assert_eq!(ids(&app, Section::Now), before);
    // Neighbours ticked together, in either order: each stays where it was,
    // the second also once the first has gone; unticked, it's back there.
    for (first, second) in [(1, 2), (2, 1), (0, 1)] {
        let (mut app, home) = board(&format!("tick-two-{first}{second}"), &["a", "b", "c"]);
        let mut all = ids(&app, Section::Now);
        let two = [all[first], all[second]];
        for id in two {
            let _ = app.update(Msg::Flow(FocusMsg::Tick(id)));
        }
        assert_eq!(ids(&app, Section::Now), all);
        app.focus.leaving.retain(|l| l.id != two[0]);
        all.remove(first);
        assert_eq!(ids(&app, Section::Now), all);
        let _ = app.update(Msg::Flow(FocusMsg::Tick(two[1])));
        let order: Vec<u64> = app.focus.now().map(|t| t.id).collect();
        assert_eq!(order, all, "and in the file");
        std::fs::remove_dir_all(home).unwrap();
    }
    // With the window behind another, nothing waits.
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[2])));
    let _ = app.update(Msg::WindowFocus(false));
    assert_eq!(ids(&app, Section::Now), before[..2]);
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[1])));
    assert_eq!(ids(&app, Section::Now), before[..1]);
    // Nor with Reduce motion.
    app.focused = true;
    app.system_calm = true;
    let _ = app.update(Msg::Flow(FocusMsg::Tick(before[0])));
    assert!(ids(&app, Section::Now).is_empty());
    assert_eq!(ids(&app, Section::Done).len(), 3);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_board_lights_up_once_a_day_when_nothing_is_left_to_do() {
    let (mut app, home) = board("board-light", &["a", "b"]);
    let ids: Vec<u64> = app.focus.tasks.iter().map(|t| t.id).collect();
    let _ = app.update(Msg::Flow(FocusMsg::Tick(ids[0])));
    assert!(app.focus.board_light.is_none(), "one left");
    // A card with no title yet is nothing to do.
    let _ = app.update(Msg::Flow(FocusMsg::CreateTask(None)));
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let now = std::time::Instant::now();
    let _ = app.update(Msg::Flow(FocusMsg::Tick(ids[1])));
    assert!(app.focus.all_done() && app.focus.board_light.is_some());
    // Unticked before it began: not done, and it may still light up today.
    let _ = app.update(Msg::Flow(FocusMsg::Tick(ids[1])));
    assert!(app.focus.board_light.is_none());
    let _ = app.update(Msg::Flow(FocusMsg::Tick(ids[1])));
    assert!(app.focus.board_light.is_some());
    // That day it did already; the next one it may again.
    app.board_done(now, day);
    app.focus.board_light = None;
    app.board_done(now, day);
    assert!(app.focus.board_light.is_none());
    app.board_done(now, day.succ_opt().unwrap());
    assert!(app.focus.board_light.is_some());
    // Not on another page, nor with Reduce motion.
    app.focus.board_light = None;
    app.tab = Tab::Home;
    app.board_done(now, day);
    app.tab = Tab::Focus;
    app.system_calm = true;
    app.board_done(now, day);
    assert!(app.focus.board_light.is_none());
    std::fs::remove_dir_all(home).unwrap();
}
