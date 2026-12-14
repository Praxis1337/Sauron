//! Focus & Flow: the timer, tasks, notes, and the Obsidian vault.
//!
//! Tasks and notes are Markdown files in the Focus folder (see
//! [`sauron::focus`]). Edits are saved a moment after typing stops, and
//! files changed elsewhere (in Obsidian) are read again when nothing here is
//! waiting to be saved.

use crate::app::{
    focus::{
        Mode, NoteDrag, NoteMoved, NoteTarget, Pane, Part, TaskDraft, TaskDrag, TimerEvent, ROUNDS,
        SPRINT_PRESETS,
    },
    notify, App, Msg,
};
use iced::{widget::text_editor, Task as Cmd};
use sauron::focus::{self as files, Note, Section, Task, TasksDoc};
use std::time::{Duration, Instant};

/// What the Focus page asks for.
#[derive(Debug, Clone)]
pub enum FocusMsg {
    /// The page: Tasks or Notes (maps to `Tab::Focus` / `Tab::Notes`).
    #[cfg_attr(not(test), allow(dead_code))]
    Part(Part),
    /// The inspector's tab.
    Pane(Pane),
    /// Open or hide the inspector.
    Inspector(bool),
    /// Filter the note list.
    NoteQuery(String),
    /// Tasks shows one list (`None`: every task).
    List(Option<String>),
    /// Add or remove a custom empty list in the sidebar.
    StartAddList(bool),
    ListDraft(String),
    AddList,
    RemoveList(String),
    Toggle,
    Reset,
    Mode(Mode),
    Sprint(u32),
    SprintCustomToggle,
    SprintDraft(String),
    SprintApply,
    PomoWorkDraft(String),
    PomoBreakDraft(String),
    PomoStep {
        work: bool,
        delta: i32,
    },
    PomoApply,
    Attach(u64),
    Detach,
    TaskPicker(bool),
    /// Tick a task: Done (or back to Next when it was done).
    Tick(u64),
    Move(u64, Section),
    StepDone(u64),
    /// Tick or untick one step of a task (from the Home widget).
    StepToggle(u64, usize),
    /// Archive finished tasks into `## Archive` in `Tasks.md` (press twice).
    ClearDone,
    #[cfg_attr(not(test), allow(dead_code))]
    NewTask(String),
    #[cfg_attr(not(test), allow(dead_code))]
    AddTask,
    /// Create a fresh task card right in a column with an inline title input.
    CreateTask(Option<Section>),
    /// Finish typing the inline title on the new task card.
    FinishInlineTitle,
    /// Cancel creating an inline task card (removes it if still empty).
    CancelInlineTitle,
    /// Select a task: it opens in the inspector's Task tab.
    EditTask(u64),
    CloseTaskEditor,
    TaskTitle(String),
    TaskDescription(String),
    TaskDescAction(text_editor::Action),
    SaveTaskPopup,
    TaskList(Option<String>),
    TaskNewListToggle(bool),
    TaskNewList(String),
    TaskApplyNewList,
    TaskDate(String),
    /// Shift the Task editor's mini calendar by `-1` or `+1` month.
    TaskCalendarNav(i32),
    TaskStepToggle(usize),
    TaskStepText(usize, String),
    #[cfg_attr(not(test), allow(dead_code))]
    TaskStepMove(usize, i8),
    TaskStepRemove(usize),
    TaskNewStep(String),
    TaskAddStep,
    TaskDelete,
    /// Toggle a Markdown checkbox (`- [ ] ` / `- [x] `) on this line of the
    /// open note, from its Read view.
    ToggleCheckbox(usize),
    /// A task card pressed (a click selects it; moving carries it).
    CardPress(u64),
    /// The mouse moving over the page while a card is pressed.
    CardMove(iced::Point),
    /// The carried card over a column, or over a card in it.
    CardOverColumn(Section),
    CardOver(u64),
    CardLeave(u64),
    /// The button let go: drop the card (or select it, if it never moved).
    CardRelease,
    Note(usize),
    NewNote,
    Edit(text_editor::Action),
    Read(bool),
    /// The open note's name being typed, and keeping it (renames the file).
    Name(String),
    Rename,
    /// Delete the open note (press twice): it goes to the folder's trash.
    Delete,
    /// Open a note by name (a `[[link]]` in the read view).
    OpenLink(String),
    /// Fold or unfold a folder in the notes list.
    FoldFolder(String),
    /// Show the graph in place of the note, or the note again.
    Graph(bool),
    /// Switch the graph between all notes (`false`) and local neighborhood (`true`).
    GraphLocal(bool),
    /// Hover a node in the graph canvas.
    GraphHover(Option<usize>),
    /// Show or hide the clickable backlinks panel.
    ToggleBacklinks,
    /// Open a note in Read view and jump to a heading inside it.
    JumpHeading(usize, String),
    /// Inline "+ Folder" prompt in Notes: creates a folder (or moves the open note into it).
    StartAddFolder(bool),
    FolderDraft(String),
    CreateFolder,
    /// A note pressed in the list: a click opens it, moving carries it.
    NotePress(usize),
    /// A folder pressed in the list: a click folds/unfolds it, moving carries it.
    FolderPress(String),
    NoteMove(iced::Point),
    /// The carried note or folder over a folder, or the top level (`""`);
    /// `None`: over nothing it can land on.
    NoteOver(Option<String>),
    /// The carried note or folder left a drop target (clears `over` only if it
    /// was still pointing at that target).
    NoteLeave(String),
    /// The button let go: drop the carried item (or click it, if it never moved).
    NoteRelease,
    /// Put the last moved note or folder back.
    UndoMove,
    /// Open or close the New menu.
    NewMenu(bool),
    /// A new note in this folder (`""`: the top level), named in the list.
    NewNoteIn(String),
    /// A new folder inside this one (`""`: at the top level), named in the list.
    NewFolderIn(String),
    /// The pointer over a folder row, which then shows its +.
    HoverFolder(Option<String>),
    /// The name typed for a note just made, kept with Enter.
    NamingDraft(String),
    NamingDone,
    /// Esc while naming: an empty new note goes away again.
    NamingCancel,
    /// Open (or close, with `None`) a right-click menu.
    Context(Option<NoteTarget>),
    /// Show the folders a note or folder can move to, in its menu.
    ContextMoveList,
    /// Move a note (by path) into a folder (`""`: the top level).
    MoveNote(String, String),
    /// Move a folder (by path) into another folder (`""`: the top level).
    MoveFolder(String, String),
    /// Rename a note (by path) right in the list.
    RenameNote(String),
    /// Rename a folder (by path) right in the list.
    RenameFolder(String),
    /// The leaf name typed while renaming a folder in the list.
    FolderRenameDraft(String),
    FolderRenameDone,
    FolderRenameCancel,
    /// Send a note (by path) to the trash.
    TrashNote(String),
    /// Remove an empty folder.
    DeleteFolder(String),
    /// Ctrl+E: switch the open note between Edit and Read.
    ToggleRead,
    /// F2: rename the open note right in the list.
    RenameOpen,
    /// Show the trash in place of the note, or the note again.
    ShowTrash(bool),
    /// Put a trashed note (by its file in the trash) back where it was.
    RestoreNote(String),
    /// Delete a trashed note for good (press twice).
    DeleteTrashed(String),
    /// Delete everything in the trash for good (press twice).
    EmptyTrash,
}

/// Plain-word desktop notification for a timer phase transition.
pub(in crate::app) fn timer_alert_text(event: TimerEvent, attached: Option<&str>) -> String {
    match event {
        TimerEvent::SprintFinished => match attached {
            Some(title) => format!("Sprint done — {title}."),
            None => "Sprint done — time for a quick break.".into(),
        },
        TimerEvent::BreakStarted { break_min, round } => {
            format!("Round {round} done — take a {break_min} min break.")
        }
        TimerEvent::BreakEnded { round } => {
            format!("Break's over — round {round} of {ROUNDS}.")
        }
        TimerEvent::PomodoroFinished => format!("All {ROUNDS} rounds done — nice work."),
    }
}

/// Plays a gentle system sound off the UI runtime if one is available.
fn play_soft_chime() -> Cmd<Msg> {
    #[cfg(test)]
    {
        Cmd::none()
    }
    #[cfg(not(test))]
    {
        Cmd::perform(
            crate::app::off_runtime("timer chime", || {
                let sound = [
                    "/usr/share/sounds/freedesktop/stereo/complete.oga",
                    "/usr/share/sounds/freedesktop/stereo/message.oga",
                    "/usr/share/sounds/gnome/default/alerts/glass.ogg",
                    "/usr/share/sounds/freedesktop/stereo/bell.oga",
                ]
                .into_iter()
                .find(|p| std::path::Path::new(p).is_file());
                let Some(path) = sound else {
                    return;
                };
                for player in ["paplay", "pw-play"] {
                    if sauron::tools::command(player)
                        .arg(path)
                        .status()
                        .is_ok_and(|s| s.success())
                    {
                        break;
                    }
                }
            }),
            |_| Msg::Frame,
        )
    }
}

impl App {
    /// The Focus folder: always Sauron's own (no Obsidian vault).
    fn focus_dir(&self) -> std::path::PathBuf {
        files::folder(&self.p.data_dir, None)
    }

    /// Reads the tasks and notes (the first time Focus or Home needs them,
    /// and after the folder changes).
    pub(in crate::app) fn focus_load(&mut self) {
        let dir = self.focus_dir();
        let f = &mut self.focus;
        f.dir = dir.clone();
        f.loaded = true;
        // The folder is a vault of its own: it opens in Obsidian as it is.
        if let Err(e) = files::ensure_vault(&dir) {
            f.error = format!("Couldn't set up {}: {e}", dir.display());
        }
        self.load_tasks();
        self.load_notes();
    }

    fn load_tasks(&mut self) {
        let f = &mut self.focus;
        let dir = &f.dir;
        f.tasks_seen = files::modified(dir, files::TASKS_FILE);
        let text = match files::read_text(&dir.join(files::TASKS_FILE)) {
            Ok(text) => {
                f.tasks_revision = files::Revision::of(&text);
                text
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                f.tasks_revision = files::Revision::Missing;
                String::new()
            }
            Err(e) => {
                f.tasks_revision = files::Revision::Unreadable;
                f.error = format!("Couldn't read Tasks.md: {e}. Task editing is paused.");
                return;
            }
        };
        if f.error.starts_with("Couldn't read Tasks.md:") {
            f.error.clear();
        }
        let doc = files::parse_tasks_doc(&text);
        f.tasks = doc.tasks;
        f.custom_lists = doc.lists;
        f.archive = doc.archive;
        // A first visit gets one task to try things on (saved only once it
        // changes).
        if f.tasks.is_empty() && f.archive.is_empty() && !dir.join(files::TASKS_FILE).exists() {
            f.tasks.push(welcome_task());
        }
        f.next_id = f.tasks.len() as u64;
        if f.attached.is_some_and(|id| f.task(id).is_none()) {
            f.attached = None;
        }
    }

    fn load_notes(&mut self) {
        let f = &mut self.focus;
        let dir = &f.dir;
        f.disk_folders = files::load_folders(dir);
        f.trash = files::list_trash(dir);
        match files::load_notes(dir) {
            Ok(notes) => f.notes = notes,
            Err(e) => {
                f.error = format!("Couldn't read {}: {e}", dir.display());
                f.notes = Vec::new();
            }
        }
        f.note = f.note.min(f.notes.len().saturating_sub(1));
        f.graph_hover = None;
        f.graph_hover_prev = None;
        f.open_note(f.note);
    }

    /// Writes `Tasks.md`. Changed elsewhere meanwhile: these tasks go to a
    /// conflict copy and the other version is loaded. `Err` (also shown in
    /// Focus) only when nothing could be saved.
    fn focus_save_tasks(&mut self) -> Result<(), String> {
        let f = &mut self.focus;
        if f.tasks_revision == files::Revision::Unreadable {
            return Ok(());
        }
        let doc = TasksDoc {
            tasks: f.tasks.clone(),
            lists: f.custom_lists.clone(),
            archive: f.archive.clone(),
        };
        match f
            .tasks_revision
            .save(&f.dir, files::TASKS_FILE, &files::format_tasks_doc(&doc))
        {
            Ok(files::Saved::Written(m)) => {
                f.tasks_dirty = None;
                f.unsaved_time.clear();
                f.tasks_seen = m;
                f.saved_at = Some(Instant::now());
                Ok(())
            }
            Ok(files::Saved::Conflict { copy }) => {
                f.tasks_dirty = None;
                // Timer seconds not yet saved are added to the other version.
                self.reload_tasks_preserving_selection();
                self.focus.error = conflict_notice(files::TASKS_FILE, &copy);
                Ok(())
            }
            Err(e) => {
                f.error = format!("Couldn't save your tasks: {e}");
                Err(f.error.clone())
            }
        }
    }

    /// Writes every note with edits. One changed elsewhere meanwhile keeps
    /// the other version, and the edits go to a conflict copy beside it.
    /// `false` when anything didn't save as it was, so a rename, move or
    /// delete waiting on this stops (the user sees why).
    fn focus_save_notes(&mut self) -> bool {
        let f = &mut self.focus;
        let mut err: Option<String> = None;
        let mut copies: Vec<(String, String)> = Vec::new();
        for n in f.notes.iter_mut() {
            if n.read_only {
                if !n.text.is_empty() {
                    err = Some(read_only_note_error(n));
                }
                continue;
            }
            // An untouched note may have been edited or deleted externally.
            if !note_unsaved(n) {
                continue;
            }
            match n.revision.save(&f.dir, &n.file(), &n.text) {
                Ok(files::Saved::Written(m)) => {
                    n.modified = m;
                    record_disk_folder(&mut f.disk_folders, &n.folder);
                }
                Ok(files::Saved::Conflict { copy }) => {
                    // Its edits are in the copy: let the reload replace it.
                    n.revision = files::Revision::of(&n.text);
                    copies.push((n.file(), copy));
                }
                Err(e) => err = Some(format!("Couldn't save {}: {e}", n.file())),
            }
        }
        if !copies.is_empty() {
            self.refresh_notes();
        }
        let f = &mut self.focus;
        let mut notice: Vec<String> = copies
            .iter()
            .map(|(file, copy)| conflict_notice(file, copy))
            .collect();
        match err {
            Some(msg) => {
                notice.push(msg);
                f.error = notice.join(" ");
                f.notes_dirty = Some(Instant::now());
                false
            }
            None => {
                f.notes_dirty = None;
                f.saved_at = Some(Instant::now());
                if notice.is_empty() {
                    return true;
                }
                f.error = notice.join(" ");
                false
            }
        }
    }

    /// Reads the notes again, keeping edits not saved yet (and notes not on
    /// disk yet) as they are, and the open note open. The editor is only
    /// reset when the open note's text changed.
    fn refresh_notes(&mut self) {
        let f = &mut self.focus;
        let open = f.notes.get(f.note).map(|n| (n.path(), n.text.clone()));
        let local: Vec<Note> = f
            .notes
            .iter()
            .filter(|n| note_unsaved(n) || (!n.read_only && n.revision == files::Revision::Missing))
            .cloned()
            .collect();
        let editor = std::mem::replace(&mut f.editor, text_editor::Content::new());
        let name_draft = f.name_draft.clone();
        self.load_notes();
        let f = &mut self.focus;
        for n in local {
            match f.notes.iter().position(|x| x.path() == n.path()) {
                Some(i) if note_unsaved(&n) => f.notes[i] = n,
                // An empty new note gives way to a file made there meanwhile.
                Some(_) => {}
                None => f.notes.push(n),
            }
        }
        let Some((path, text)) = open else {
            return;
        };
        if let Some(i) = f.notes.iter().position(|n| n.path() == path) {
            f.note = i;
            if f.notes[i].text == text {
                f.editor = editor;
                f.name_draft = name_draft;
            } else {
                f.open_note(i);
            }
        }
    }

    /// Writes Focus edits still waiting out their 700 ms pause, so quitting
    /// or restarting right after typing loses nothing.
    pub(in crate::app) fn focus_flush_now(&mut self) {
        if !self.focus.loaded {
            return;
        }
        self.flush_pending_subtask();
        if self.focus.tasks_dirty.is_some() || !self.focus.unsaved_time.is_empty() {
            let _ = self.focus_save_tasks();
        }
        if self.focus.notes_dirty.is_some() {
            self.focus_save_notes();
        }
    }

    /// Commit any typed-but-not-yet-entered subtask in `draft.new_step`.
    fn flush_pending_subtask(&mut self) {
        let f = &mut self.focus;
        if let Some(draft) = f.task_editor.as_mut() {
            let text = draft.new_step.trim().to_string();
            if !text.is_empty() {
                // Keep a tick it got from Home while still being typed.
                let done = f
                    .tasks
                    .iter()
                    .find(|t| t.id == draft.id)
                    .and_then(|t| t.steps.last())
                    .is_some_and(|(s, d)| *s == text && *d);
                draft.steps.push((text, done));
                draft.new_step.clear();
                let id = draft.id;
                if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                    t.steps = synced_steps(draft, &t.steps);
                    f.tasks_dirty = Some(Instant::now());
                }
            }
        }
    }

    fn focus_moved(&mut self, id: u64, section: Section) {
        let f = &mut self.focus;
        if let Some(pos) = f.tasks.iter().position(|t| t.id == id) {
            if f.tasks[pos].section != section {
                let mut task = f.tasks.remove(pos);
                task.section = section;
                // Stack order: the most recently moved task lands on top of its stage.
                f.tasks.insert(0, task);
                f.moved.insert(id, Instant::now());
                f.tasks_dirty = Some(Instant::now());
            }
        }
        if section == Section::Done && f.attached == Some(id) {
            f.attached = None;
        }
    }

    /// Each second: the timer moves (not while the screen is locked), alerts
    /// fire when a Sprint or Pomodoro round finishes, edits are saved once
    /// typing stops, and files changed in Obsidian are read.
    pub(in crate::app) fn focus_tick(&mut self) -> Cmd<Msg> {
        let now = Instant::now();
        let locked = self.logtime.snap.currently_locked;
        let f = &mut self.focus;
        let passed = f
            .last_tick
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.);
        f.last_tick = Some(now);
        let mut alert_cmd = Cmd::none();
        if !locked {
            let (worked, events) = f.timer.advance_events(passed.min(5.));
            if worked > 0. {
                if let Some(id) = f.attached {
                    if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                        let before = t.spent / 60;
                        let seconds = worked.round() as u64;
                        t.spent = t.spent.saturating_add(seconds);
                        let unsaved = f.unsaved_time.entry(id).or_default();
                        *unsaved = unsaved.saturating_add(seconds);
                        // Save the time spent once a minute, not every second.
                        if t.spent / 60 != before && f.tasks_revision != files::Revision::Unreadable
                        {
                            f.tasks_dirty.get_or_insert(now);
                        }
                    }
                }
            }
            if !events.is_empty() {
                let attached = f.attached_task().map(|t| t.title.clone());
                let messages: Vec<String> = events
                    .into_iter()
                    .map(|ev| timer_alert_text(ev, attached.as_deref()))
                    .collect();
                alert_cmd = Cmd::batch([notify(messages), play_soft_chime()]);
            }
        }
        if !f.loaded {
            return alert_cmd;
        }
        let settled =
            |at: Option<Instant>| at.is_some_and(|t| t.elapsed() >= Duration::from_millis(700));
        if settled(f.tasks_dirty) {
            let _ = self.focus_save_tasks();
        }
        if settled(self.focus.notes_dirty) {
            self.focus_save_notes();
        }
        // Changed in Obsidian (or elsewhere)? Read again, unless the user is
        // actively naming/dragging. Tasks waiting to be saved aren't read
        // over; notes with edits are kept while the others refresh.
        let f = &self.focus;
        if self.ticks.is_multiple_of(3)
            && !f.naming
            && f.renaming_folder.is_none()
            && f.note_drag.is_none()
        {
            // Fixing file permissions need not change the modification time.
            let tasks_changed = f.tasks_dirty.is_none()
                && (f.tasks_revision == files::Revision::Unreadable
                    || files::modified(&f.dir, files::TASKS_FILE) != f.tasks_seen);
            // `count_md` counts `Tasks.md` only when it's a plain file.
            let tasks_file =
                std::fs::symlink_metadata(f.dir.join(files::TASKS_FILE)).is_ok_and(|m| m.is_file());
            let notes_changed =
                f.notes.iter().any(|n| {
                    n.modified.is_some() && files::modified(&f.dir, &n.file()) != n.modified
                }) || files::count_md(&f.dir)
                    != f.notes.iter().filter(|n| n.modified.is_some()).count()
                        + usize::from(tasks_file);
            if tasks_changed {
                self.reload_tasks_preserving_selection();
            }
            if notes_changed {
                self.refresh_notes();
            } else {
                // Empty folders added or removed outside Sauron still refresh
                // without disturbing open edits.
                let f = &self.focus;
                let mut disk_now = files::load_folders(&f.dir);
                disk_now.sort();
                let mut disk_prev = f.disk_folders.clone();
                disk_prev.sort();
                if disk_now != disk_prev {
                    self.focus.disk_folders = disk_now;
                }
            }
        }
        alert_cmd
    }

    /// Markdown rows have no permanent ids. Match each old row once, including
    /// the list, and restore the timer and editor by id instead of by title.
    fn reload_tasks_preserving_selection(&mut self) {
        let f = &self.focus;
        let mut old = f.tasks.clone();
        let mut next = f.next_id;
        let attached = f.attached;
        let editing = f.task_editor.as_ref().map(|d| d.id);
        self.load_tasks();
        let f = &mut self.focus;
        if f.tasks_revision == files::Revision::Unreadable {
            return;
        }
        for t in &mut f.tasks {
            let same = |prev: &Task| prev.title == t.title && prev.list == t.list;
            let matched = old
                .iter()
                .position(|p| same(p) && p.section == t.section)
                .or_else(|| old.iter().position(same));
            if let Some(i) = matched {
                t.id = old.remove(i).id;
                let unsaved = f.unsaved_time.get(&t.id).copied().unwrap_or(0);
                t.spent = t.spent.saturating_add(unsaved);
            } else {
                t.id = next;
                next += 1;
            }
        }
        f.unsaved_time
            .retain(|id, _| f.tasks.iter().any(|t| t.id == *id));
        f.next_id = next;
        f.attached = attached.filter(|&id| f.task(id).is_some_and(|t| t.section != Section::Done));
        f.task_editor = editing.and_then(|id| f.task(id).map(TaskDraft::from_task));
    }

    /// Whether Focus moves on screen (a slide, or the timer running while
    /// Focus or Home is open).
    pub(in crate::app) fn focus_animating(&self) -> bool {
        let f = &self.focus;
        f.part_at.elapsed() < Duration::from_millis(340)
            || f.pane_at.elapsed() < Duration::from_millis(300)
            || f.inspector_at.elapsed() < Duration::from_millis(300)
            || f.moved
                .values()
                .any(|t| t.elapsed() < Duration::from_millis(400))
            || f.saved_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(1200))
            || (self.tab == sauron::cli::Tab::Notes && f.notes_animating())
            || (self.tab == sauron::cli::Tab::Notes && f.graph && self.graph_animating())
    }

    /// The graph's nodes gliding to a new layout, or a hover fading. Also
    /// brings the layout up to date, so a change starts gliding at once.
    fn graph_animating(&self) -> bool {
        let f = &self.focus;
        let active = f.notes.get(f.note).map(|_| f.note);
        let gliding = f
            .graph_cache
            .borrow_mut()
            .refresh(&f.notes, active, f.graph_local);
        gliding || f.graph_hover_at.elapsed().as_secs_f32() < crate::app::focus_graph::HOVER_SECS
    }

    /// Puts a carried task in `section`, just before the card `before` (at
    /// the end when that's none). Dropped on itself, nothing changes.
    fn focus_drop(&mut self, id: u64, section: Section, before: Option<u64>) {
        let f = &self.focus;
        let Some(from) = f.task(id).map(|t| t.section) else {
            return;
        };
        if before == Some(id) {
            return;
        }
        if section == Section::Now && from != Section::Now && f.now().count() >= 3 {
            self.focus.error = "In Progress holds three tasks: finish or move one first.".into();
            return;
        }
        self.focus.error.clear();
        self.focus.clear_done_armed = None;
        self.focus_moved(id, section);
        let f = &mut self.focus;
        let Some(i) = f.tasks.iter().position(|t| t.id == id) else {
            return;
        };
        let task = f.tasks.remove(i);
        let at = before
            .and_then(|b| {
                f.tasks
                    .iter()
                    .position(|t| t.id == b && t.section == section)
            })
            .unwrap_or(f.tasks.len());
        f.tasks.insert(at, task);
        f.moved.insert(id, Instant::now());
        f.tasks_dirty = Some(Instant::now());
    }

    /// Switches the inspector's tab, sliding its underline.
    fn focus_pane(&mut self, p: Pane) {
        let f = &mut self.focus;
        if f.pane != p {
            f.pane_from = f.pane;
            f.pane = p;
            f.pane_at = Instant::now();
        }
        if p != Pane::Timer {
            f.task_picker = false;
        }
    }

    pub(in crate::app) fn handle_focus(&mut self, msg: FocusMsg) -> Cmd<Msg> {
        if !self.focus.loaded {
            self.focus_load();
        }
        match msg {
            // The palette and Home can send these even when the board is hidden.
            FocusMsg::AddTask
            | FocusMsg::CreateTask(_)
            | FocusMsg::Tick(_)
            | FocusMsg::StepToggle(..)
            | FocusMsg::AddList
            | FocusMsg::RemoveList(_)
                if self.focus.tasks_revision == files::Revision::Unreadable =>
            {
                return Cmd::none();
            }
            FocusMsg::Part(p) => {
                let f = &mut self.focus;
                if f.part != p {
                    f.part_from = f.part;
                    f.part = p;
                    f.part_at = Instant::now();
                }
                if p != Part::Tasks {
                    f.list = None;
                    f.clear_done_armed = None;
                }
                self.tab = match p {
                    Part::Tasks => sauron::cli::Tab::Focus,
                    Part::Notes => sauron::cli::Tab::Notes,
                };
            }
            FocusMsg::Pane(p) => self.focus_pane(p),
            FocusMsg::Inspector(open) => {
                let f = &mut self.focus;
                if f.inspector != open {
                    f.inspector = open;
                    f.inspector_at = Instant::now();
                }
                f.task_picker = false;
            }
            FocusMsg::NoteQuery(q) => {
                self.focus.context = None;
                self.focus.note_query = q;
            }
            FocusMsg::CardPress(id) => {
                self.focus.drag = Some(TaskDrag {
                    id,
                    start: None,
                    at: iced::Point::ORIGIN,
                    lifted: false,
                    section: None,
                    over: None,
                });
            }
            FocusMsg::CardMove(p) => {
                let section = self
                    .focus
                    .drag
                    .as_ref()
                    .and_then(|d| self.focus.task(d.id))
                    .map(|t| t.section);
                if let Some(d) = self.focus.drag.as_mut() {
                    let start = *d.start.get_or_insert(p);
                    d.at = p;
                    if !d.lifted && start.distance(p) > TaskDrag::LIFT {
                        // Lifted where it was: dropping now changes nothing.
                        d.lifted = true;
                        d.section = section;
                        d.over = Some(d.id);
                    }
                }
            }
            FocusMsg::CardOverColumn(s) => {
                if let Some(d) = self.focus.drag.as_mut().filter(|d| d.lifted) {
                    if d.section != Some(s) {
                        d.section = Some(s);
                        d.over = None;
                    }
                }
            }
            FocusMsg::CardOver(id) => {
                if let Some(d) = self.focus.drag.as_mut().filter(|d| d.lifted) {
                    d.over = Some(id);
                }
            }
            FocusMsg::CardLeave(id) => {
                if let Some(d) = self.focus.drag.as_mut().filter(|d| d.over == Some(id)) {
                    d.over = None;
                }
            }
            FocusMsg::CardRelease => {
                let Some(d) = self.focus.drag.take() else {
                    return Cmd::none();
                };
                if !d.lifted {
                    let cmd = self.handle_focus(FocusMsg::EditTask(d.id));
                    if let Some(draft) = self.focus.task_editor.as_mut() {
                        draft.popup_dirty = false;
                    }
                    self.open(crate::app::Modal::FocusTask(d.id));
                    return cmd;
                }
                if let Some(s) = d.section {
                    self.focus_drop(d.id, s, d.over);
                }
            }
            FocusMsg::List(l) => {
                let f = &mut self.focus;
                f.list = if f.list == l { None } else { l };
                f.clear_done_armed = None;
                if f.part != Part::Tasks {
                    f.part_from = f.part;
                    f.part = Part::Tasks;
                    f.part_at = Instant::now();
                }
            }
            FocusMsg::StartAddList(open) => {
                let f = &mut self.focus;
                f.adding_list = open;
                f.list_draft.clear();
                f.error.clear();
                if open {
                    return iced::widget::operation::focus(LIST_FIELD);
                }
            }
            FocusMsg::ListDraft(s) => {
                self.focus.list_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::AddList => {
                let Some(tag) = files::normalize_tag(&self.focus.list_draft) else {
                    self.focus.error =
                        "List names use letters, numbers, - or _ (no spaces).".into();
                    return Cmd::none();
                };
                let f = &mut self.focus;
                if !files::DEFAULT_LISTS.contains(&tag.as_str()) && !f.custom_lists.contains(&tag) {
                    f.custom_lists.push(tag.clone());
                    f.tasks_dirty = Some(Instant::now());
                }
                f.adding_list = false;
                f.list_draft.clear();
                f.error.clear();
                f.list = Some(tag);
                if f.part != Part::Tasks {
                    f.part_from = f.part;
                    f.part = Part::Tasks;
                    f.part_at = Instant::now();
                }
            }
            FocusMsg::RemoveList(tag) => {
                let f = &mut self.focus;
                if f.is_removable_empty_list(&tag) {
                    f.custom_lists.retain(|l| l != &tag);
                    if f.list.as_deref() == Some(tag.as_str()) {
                        f.list = None;
                    }
                    f.tasks_dirty = Some(Instant::now());
                }
            }
            FocusMsg::Toggle => {
                let f = &mut self.focus;
                if f.timer.finished {
                    f.timer.reset();
                }
                f.timer.running = !f.timer.running;
                f.last_tick = Some(Instant::now());
            }
            FocusMsg::Reset => self.focus.timer.reset(),
            FocusMsg::Mode(m) => {
                let t = &mut self.focus.timer;
                if t.mode != m {
                    t.mode = m;
                    t.reset();
                }
            }
            FocusMsg::Sprint(min) => {
                let clamped = files::clamp_sprint_min(min);
                let f = &mut self.focus;
                f.timer.mode = Mode::Sprint;
                f.timer.sprint_min = clamped;
                f.timer.reset();
                f.sprint_draft = clamped.to_string();
                f.sprint_custom = !SPRINT_PRESETS.contains(&clamped);
                self.c.focus_sprint_min = clamped;
                self.save();
            }
            FocusMsg::SprintCustomToggle => {
                let f = &mut self.focus;
                f.sprint_custom = !f.sprint_custom;
                if f.sprint_custom {
                    f.sprint_draft = f.timer.sprint_min.to_string();
                    return iced::widget::operation::focus(SPRINT_FIELD);
                }
            }
            FocusMsg::SprintDraft(s) => {
                self.focus.sprint_draft = s.chars().filter(char::is_ascii_digit).take(3).collect();
            }
            FocusMsg::SprintApply => {
                let Ok(val) = self.focus.sprint_draft.trim().parse::<u32>() else {
                    self.focus.sprint_draft = self.focus.timer.sprint_min.to_string();
                    return Cmd::none();
                };
                let clamped = files::clamp_sprint_min(val);
                let f = &mut self.focus;
                f.timer.mode = Mode::Sprint;
                f.timer.sprint_min = clamped;
                f.timer.reset();
                f.sprint_draft = clamped.to_string();
                f.sprint_custom = !SPRINT_PRESETS.contains(&clamped);
                self.c.focus_sprint_min = clamped;
                self.save();
            }
            FocusMsg::PomoWorkDraft(s) => {
                self.focus.pomo_work_draft =
                    s.chars().filter(char::is_ascii_digit).take(3).collect();
            }
            FocusMsg::PomoBreakDraft(s) => {
                self.focus.pomo_break_draft =
                    s.chars().filter(char::is_ascii_digit).take(2).collect();
            }
            FocusMsg::PomoStep { work, delta } => {
                let f = &mut self.focus;
                if work {
                    let next = (f.timer.work_min as i32 + delta).max(1) as u32;
                    let clamped = files::clamp_pomo_work_min(next);
                    f.timer.work_min = clamped;
                    f.pomo_work_draft = clamped.to_string();
                    self.c.focus_pomo_work_min = clamped;
                } else {
                    let next = (f.timer.break_min as i32 + delta).max(1) as u32;
                    let clamped = files::clamp_pomo_break_min(next);
                    f.timer.break_min = clamped;
                    f.pomo_break_draft = clamped.to_string();
                    self.c.focus_pomo_break_min = clamped;
                }
                self.focus.timer.mode = Mode::Pomodoro;
                self.focus.timer.reset();
                self.save();
            }
            FocusMsg::PomoApply => {
                let work = self
                    .focus
                    .pomo_work_draft
                    .trim()
                    .parse::<u32>()
                    .map(files::clamp_pomo_work_min)
                    .unwrap_or(self.focus.timer.work_min);
                let brk = self
                    .focus
                    .pomo_break_draft
                    .trim()
                    .parse::<u32>()
                    .map(files::clamp_pomo_break_min)
                    .unwrap_or(self.focus.timer.break_min);
                let f = &mut self.focus;
                f.timer.mode = Mode::Pomodoro;
                f.timer.work_min = work;
                f.timer.break_min = brk;
                f.timer.reset();
                f.pomo_work_draft = work.to_string();
                f.pomo_break_draft = brk.to_string();
                self.c.focus_pomo_work_min = work;
                self.c.focus_pomo_break_min = brk;
                self.save();
            }
            FocusMsg::Attach(id) => {
                let f = &mut self.focus;
                if f.task(id).is_some_and(|t| t.section != Section::Done) {
                    f.attached = if f.attached == Some(id) {
                        None
                    } else {
                        Some(id)
                    };
                }
                f.task_picker = false;
            }
            FocusMsg::Detach => {
                self.focus.attached = None;
                self.focus.task_picker = false;
            }
            FocusMsg::TaskPicker(open) => {
                self.focus.task_picker = open;
            }
            FocusMsg::Tick(id) => {
                let done = self
                    .focus
                    .task(id)
                    .is_some_and(|t| t.section == Section::Done);
                self.focus.clear_done_armed = None;
                self.focus_moved(id, if done { Section::Next } else { Section::Done });
            }
            FocusMsg::Move(id, s) => {
                // In Progress holds three at most: the rest waits in To Do.
                let full = self.focus.now().count() >= 3;
                if s == Section::Now && full {
                    self.focus.error =
                        "In Progress holds three tasks: finish or move one first.".into();
                } else {
                    self.focus.error.clear();
                    self.focus.clear_done_armed = None;
                    self.focus_moved(id, s);
                }
            }
            FocusMsg::StepDone(id) => {
                let f = &mut self.focus;
                if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                    if let Some(i) = t.next_step() {
                        t.steps[i].1 = true;
                        if let Some(draft) = f.task_editor.as_mut().filter(|d| d.id == id) {
                            if let Some(step) = draft.steps.get_mut(i) {
                                step.1 = true;
                            }
                        }
                        f.tasks_dirty = Some(Instant::now());
                    }
                }
            }
            FocusMsg::StepToggle(id, i) => {
                let f = &mut self.focus;
                if let Some(step) = f
                    .tasks
                    .iter_mut()
                    .find(|t| t.id == id)
                    .and_then(|t| t.steps.get_mut(i))
                {
                    step.1 = !step.1;
                    let done = step.1;
                    if let Some(s) = f
                        .task_editor
                        .as_mut()
                        .filter(|d| d.id == id)
                        .and_then(|d| d.steps.get_mut(i))
                    {
                        s.1 = done;
                    }
                    f.tasks_dirty = Some(Instant::now());
                }
            }
            FocusMsg::ClearDone => {
                let f = &mut self.focus;
                let filter = f.list.clone();
                let count = f
                    .tasks
                    .iter()
                    .filter(|t| {
                        t.section == Section::Done && (filter.is_none() || t.list == filter)
                    })
                    .count();
                if count == 0 {
                    f.clear_done_armed = None;
                    return Cmd::none();
                }
                let armed = f
                    .clear_done_armed
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(4));
                if !armed {
                    f.clear_done_armed = Some(Instant::now());
                    return Cmd::none();
                }
                f.clear_done_armed = None;
                let mut archived_ids = Vec::new();
                for t in &f.tasks {
                    if t.section == Section::Done && (filter.is_none() || t.list == filter) {
                        f.archive.extend(files::format_task_lines(t, true));
                        archived_ids.push(t.id);
                    }
                }
                f.tasks.retain(|t| !archived_ids.contains(&t.id));
                if f.task_editor
                    .as_ref()
                    .is_some_and(|d| archived_ids.contains(&d.id))
                {
                    f.task_editor = None;
                }
                f.tasks_dirty = Some(Instant::now());
            }
            FocusMsg::NewTask(s) => self.focus.new_task = s,
            FocusMsg::AddTask => {
                let f = &mut self.focus;
                // A trailing "#tag" puts it in a list, as in Tasks.md.
                let parsed = files::parse_tasks(&format!("- [ ] {}", f.new_task.trim()));
                if let Some(mut t) = parsed.into_iter().next() {
                    t.id = f.next_id;
                    f.next_id += 1;
                    t.section = if f.now().count() < 3 {
                        Section::Now
                    } else {
                        Section::Next
                    };
                    if t.list.is_none() {
                        t.list = f.list.clone();
                    }
                    f.moved.insert(t.id, Instant::now());
                    f.tasks.push(t);
                    f.new_task.clear();
                    f.tasks_dirty = Some(Instant::now());
                }
            }
            FocusMsg::CreateTask(sec) => {
                // Clean up any previous untitled inline draft before creating a new one.
                if let Some(prev_id) = self.focus.inline_editing.take() {
                    if self
                        .focus
                        .task(prev_id)
                        .is_some_and(|t| t.title.trim().is_empty())
                    {
                        self.focus.tasks.retain(|t| t.id != prev_id);
                    }
                }
                let f = &mut self.focus;
                let id = f.next_id;
                f.next_id += 1;
                let section = match sec {
                    Some(Section::Now) if f.now().count() < 3 => Section::Now,
                    Some(Section::Done) => Section::Done,
                    _ => Section::Next,
                };
                let task = Task {
                    id,
                    title: String::new(),
                    description: String::new(),
                    section,
                    list: f.list.clone(),
                    date: String::new(),
                    spent: 0,
                    steps: Vec::new(),
                };
                f.moved.insert(id, Instant::now());
                f.tasks.insert(0, task.clone());
                f.inline_editing = Some(id);
                f.task_editor = Some(TaskDraft::from_task(&task));
                f.clear_done_armed = None;
                if !f.inspector {
                    f.inspector = true;
                    f.inspector_at = Instant::now();
                }
                self.focus_pane(Pane::Task);
                return iced::widget::operation::focus(INLINE_TASK_TITLE_FIELD);
            }
            FocusMsg::FinishInlineTitle => {
                if let Some(id) = self.focus.inline_editing.take() {
                    let empty = self
                        .focus
                        .task(id)
                        .is_some_and(|t| t.title.trim().is_empty());
                    if empty {
                        self.focus.tasks.retain(|t| t.id != id);
                        if self.focus.task_editor.as_ref().is_some_and(|d| d.id == id) {
                            self.focus.task_editor = None;
                        }
                    } else {
                        self.focus.tasks_dirty = Some(Instant::now());
                    }
                }
            }
            FocusMsg::CancelInlineTitle => {
                if let Some(id) = self.focus.inline_editing.take() {
                    let empty = self
                        .focus
                        .task(id)
                        .is_some_and(|t| t.title.trim().is_empty());
                    if empty {
                        self.focus.tasks.retain(|t| t.id != id);
                        if self.focus.task_editor.as_ref().is_some_and(|d| d.id == id) {
                            self.focus.task_editor = None;
                        }
                    }
                }
            }
            FocusMsg::EditTask(id) => {
                if self.focus.task_editor.as_ref().is_some_and(|d| d.id != id) {
                    self.flush_pending_subtask();
                }
                if let Some(prev_id) = self.focus.inline_editing.take() {
                    if prev_id != id
                        && self
                            .focus
                            .task(prev_id)
                            .is_some_and(|t| t.title.trim().is_empty())
                    {
                        self.focus.tasks.retain(|t| t.id != prev_id);
                    }
                }
                let f = &mut self.focus;
                if let Some(t) = f.task(id).cloned() {
                    f.clear_done_armed = None;
                    // Picking the same task again keeps what's being typed.
                    if f.task_editor.as_ref().is_none_or(|d| d.id != id) {
                        f.task_editor = Some(TaskDraft::from_task(&t));
                    }
                    if !f.inspector {
                        f.inspector = true;
                        f.inspector_at = Instant::now();
                    }
                    self.focus_pane(Pane::Task);
                }
            }
            FocusMsg::CloseTaskEditor => {
                self.flush_pending_subtask();
                if let Some(id) = self.focus.inline_editing.take() {
                    if self
                        .focus
                        .task(id)
                        .is_some_and(|t| t.title.trim().is_empty())
                    {
                        self.focus.tasks.retain(|t| t.id != id);
                    }
                }
                self.focus.task_editor = None;
            }
            FocusMsg::TaskTitle(s) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    draft.title = s;
                    draft.popup_dirty = true;
                    draft.delete_armed = None;
                    let cleaned = draft.title.trim();
                    if cleaned.is_empty() {
                        draft.error = "A task needs a title.".into();
                    } else {
                        draft.error.clear();
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == draft.id) {
                            t.title = cleaned.to_string();
                            f.tasks_dirty = Some(Instant::now());
                        }
                    }
                }
            }
            FocusMsg::TaskDescription(s) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    draft.description = s;
                    draft.popup_dirty = true;
                    draft.desc_editor = text_editor::Content::with_text(&draft.description);
                    draft.delete_armed = None;
                    let cleaned = draft.description.trim().to_string();
                    if let Some(t) = f.tasks.iter_mut().find(|t| t.id == draft.id) {
                        t.description = cleaned;
                        f.tasks_dirty = Some(Instant::now());
                    }
                }
            }
            FocusMsg::TaskDescAction(action) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    let edited = action.is_edit();
                    draft.desc_editor.perform(action);
                    if edited {
                        draft.description = draft.desc_editor.text();
                        draft.popup_dirty = true;
                        draft.delete_armed = None;
                        let cleaned = draft.description.trim().to_string();
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == draft.id) {
                            t.description = cleaned;
                            f.tasks_dirty = Some(Instant::now());
                        }
                    }
                }
            }
            FocusMsg::SaveTaskPopup => {
                self.flush_pending_subtask();
                let saved = if self.focus.tasks_dirty.is_some() {
                    self.focus_save_tasks()
                } else {
                    Ok(())
                };
                match saved {
                    Ok(()) => {
                        if let Some(draft) = self.focus.task_editor.as_mut() {
                            draft.popup_dirty = false;
                        }
                        self.next();
                    }
                    // Stay open with the edits, and say why.
                    Err(e) => {
                        if let Some(draft) = self.focus.task_editor.as_mut() {
                            draft.error = e;
                        }
                    }
                }
            }
            FocusMsg::TaskList(list) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    draft.list = list.clone();
                    draft.delete_armed = None;
                    draft.error.clear();
                    if let Some(t) = f.tasks.iter_mut().find(|t| t.id == draft.id) {
                        t.list = list;
                        f.tasks_dirty = Some(Instant::now());
                    }
                }
            }
            FocusMsg::TaskNewListToggle(open) => {
                if let Some(draft) = self.focus.task_editor.as_mut() {
                    draft.adding_list = open;
                    if !open {
                        draft.new_list.clear();
                    }
                    draft.error.clear();
                }
                if open {
                    return iced::widget::operation::focus(TASK_NEW_LIST_FIELD);
                }
            }
            FocusMsg::TaskNewList(s) => {
                if let Some(draft) = self.focus.task_editor.as_mut() {
                    draft.new_list = s;
                    draft.error.clear();
                }
            }
            FocusMsg::TaskApplyNewList => {
                let f = &mut self.focus;
                let Some(draft) = f.task_editor.as_mut() else {
                    return Cmd::none();
                };
                let Some(tag) = files::normalize_tag(&draft.new_list) else {
                    draft.error = "List names use letters, numbers, - or _ (no spaces).".into();
                    return Cmd::none();
                };
                draft.new_list.clear();
                draft.adding_list = false;
                draft.error.clear();
                draft.list = Some(tag.clone());
                let id = draft.id;
                if !files::DEFAULT_LISTS.contains(&tag.as_str()) && !f.custom_lists.contains(&tag) {
                    f.custom_lists.push(tag.clone());
                }
                if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                    t.list = Some(tag);
                }
                f.tasks_dirty = Some(Instant::now());
            }
            FocusMsg::TaskDate(s) => {
                use chrono::Datelike;
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    draft.date = s;
                    draft.delete_armed = None;
                    let cleaned = draft.date.trim().to_string();
                    if let Ok(d) = chrono::NaiveDate::parse_from_str(&cleaned, "%Y-%m-%d") {
                        draft.cal_year = d.year();
                        draft.cal_month = d.month();
                    }
                    if let Some(t) = f.tasks.iter_mut().find(|t| t.id == draft.id) {
                        t.date = cleaned;
                        f.tasks_dirty = Some(Instant::now());
                    }
                }
            }
            FocusMsg::TaskCalendarNav(delta) => {
                if let Some(draft) = self.focus.task_editor.as_mut() {
                    let mut m = draft.cal_month as i32 + delta;
                    let mut y = draft.cal_year;
                    while m < 1 {
                        m += 12;
                        y -= 1;
                    }
                    while m > 12 {
                        m -= 12;
                        y += 1;
                    }
                    draft.cal_year = y;
                    draft.cal_month = m as u32;
                }
            }
            FocusMsg::TaskStepToggle(idx) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    if let Some(step) = draft.steps.get_mut(idx) {
                        step.1 = !step.1;
                        draft.popup_dirty = true;
                        let id = draft.id;
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                            t.steps = synced_steps(draft, &t.steps);
                            f.tasks_dirty = Some(Instant::now());
                        }
                    }
                }
            }
            FocusMsg::TaskStepText(idx, s) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    if let Some(step) = draft.steps.get_mut(idx) {
                        step.0 = s;
                        draft.popup_dirty = true;
                        let id = draft.id;
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                            t.steps = synced_steps(draft, &t.steps);
                            f.tasks_dirty = Some(Instant::now());
                        }
                    }
                }
            }
            FocusMsg::TaskStepMove(idx, delta) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    let target = if delta < 0 {
                        idx.checked_sub(1)
                    } else {
                        (idx + 1 < draft.steps.len()).then_some(idx + 1)
                    };
                    if let Some(other) = target {
                        draft.steps.swap(idx, other);
                        let id = draft.id;
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                            t.steps = synced_steps(draft, &t.steps);
                            f.tasks_dirty = Some(Instant::now());
                        }
                    }
                }
            }
            FocusMsg::TaskStepRemove(idx) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    if idx < draft.steps.len() {
                        draft.steps.remove(idx);
                        draft.popup_dirty = true;
                        let id = draft.id;
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                            t.steps = synced_steps(draft, &t.steps);
                            f.tasks_dirty = Some(Instant::now());
                        }
                    }
                }
            }
            FocusMsg::TaskNewStep(s) => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    draft.new_step = s;
                    draft.popup_dirty = true;
                    let id = draft.id;
                    let mut steps = draft.steps.clone();
                    let pending = draft.new_step.trim();
                    if !pending.is_empty() {
                        steps.push((pending.to_string(), false));
                    }
                    if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                        t.steps = steps;
                        f.tasks_dirty = Some(Instant::now());
                    }
                }
            }
            FocusMsg::TaskAddStep => {
                let f = &mut self.focus;
                if let Some(draft) = f.task_editor.as_mut() {
                    let text = draft.new_step.trim().to_string();
                    if !text.is_empty() {
                        draft.steps.push((text, false));
                        draft.new_step.clear();
                        draft.popup_dirty = true;
                        let id = draft.id;
                        if let Some(t) = f.tasks.iter_mut().find(|t| t.id == id) {
                            t.steps = synced_steps(draft, &t.steps);
                            f.tasks_dirty = Some(Instant::now());
                        }
                        return iced::widget::operation::focus(TASK_SUBTASK_FIELD);
                    }
                }
            }
            FocusMsg::TaskDelete => {
                let f = &mut self.focus;
                let Some(draft) = f.task_editor.as_mut() else {
                    return Cmd::none();
                };
                let armed = draft
                    .delete_armed
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(4));
                if !armed {
                    draft.delete_armed = Some(Instant::now());
                    return Cmd::none();
                }
                let id = draft.id;
                f.tasks.retain(|t| t.id != id);
                if f.attached == Some(id) {
                    f.attached = None;
                }
                f.task_editor = None;
                f.tasks_dirty = Some(Instant::now());
            }
            FocusMsg::ToggleCheckbox(line) => {
                let f = &mut self.focus;
                let idx = f.note;
                if let Some(n) = f.notes.get(idx).filter(|n| n.read_only) {
                    f.error = read_only_note_error(n);
                    return Cmd::none();
                }
                let Some(updated) = f
                    .notes
                    .get(idx)
                    .and_then(|n| files::toggle_checkbox_line(&n.text, line))
                else {
                    return Cmd::none();
                };
                if let Some(n) = f.notes.get_mut(idx) {
                    n.text = updated.clone();
                }
                if idx == f.note {
                    f.editor = text_editor::Content::with_text(&updated);
                }
                f.notes_dirty = Some(Instant::now());
            }
            FocusMsg::NotePress(i) => {
                let Some(path) = self.focus.notes.get(i).map(Note::path) else {
                    return Cmd::none();
                };
                let f = &mut self.focus;
                f.context = None;
                f.renaming_folder = None;
                f.folder_rename_draft.clear();
                f.note_drag = Some(NoteDrag {
                    path,
                    is_folder: false,
                    start: None,
                    at: iced::Point::ORIGIN,
                    lifted: None,
                    over: None,
                    over_at: Instant::now(),
                });
            }
            FocusMsg::FolderPress(folder) => {
                if folder.is_empty() {
                    return Cmd::none();
                }
                self.focus_cancel_naming();
                let f = &mut self.focus;
                f.context = None;
                f.renaming_folder = None;
                f.folder_rename_draft.clear();
                f.note_drag = Some(NoteDrag {
                    path: folder,
                    is_folder: true,
                    start: None,
                    at: iced::Point::ORIGIN,
                    lifted: None,
                    over: None,
                    over_at: Instant::now(),
                });
            }
            FocusMsg::NoteMove(p) => {
                if let Some(d) = self.focus.note_drag.as_mut() {
                    let start = *d.start.get_or_insert(p);
                    d.at = p;
                    if d.lifted.is_none() && start.distance(p) > NoteDrag::LIFT {
                        d.lifted = Some(Instant::now());
                    }
                }
                self.focus_open_held_folder();
            }
            FocusMsg::NoteOver(target) => {
                if let Some(d) = self.focus.note_drag.as_mut().filter(|d| d.lifted.is_some()) {
                    // A folder can't land inside itself, its own subfolders, or
                    // the parent it is already in.
                    let target = if d.is_folder {
                        let old_parent = d.path.rsplit_once('/').map_or("", |(p, _)| p);
                        target.filter(|t| {
                            t.as_str() != old_parent
                                && (t.is_empty() || !files::folder_in_folder(t, &d.path))
                        })
                    } else {
                        target
                    };
                    if d.over != target {
                        d.over = target;
                        d.over_at = Instant::now();
                    }
                }
            }
            FocusMsg::NoteLeave(target) => {
                if let Some(d) = self
                    .focus
                    .note_drag
                    .as_mut()
                    .filter(|d| d.over.as_deref() == Some(target.as_str()))
                {
                    d.over = None;
                }
            }
            FocusMsg::NoteRelease => {
                let Some(d) = self.focus.note_drag.take() else {
                    return Cmd::none();
                };
                // Never moved: a click (folds a folder, or opens a note).
                if d.lifted.is_none() {
                    if d.is_folder {
                        return self.handle_focus(FocusMsg::FoldFolder(d.path));
                    }
                    if let Some(i) = self.focus.notes.iter().position(|n| n.path() == d.path) {
                        return self.handle_focus(FocusMsg::Note(i));
                    }
                    return Cmd::none();
                }
                if let Some(target) = d.over {
                    return if d.is_folder {
                        self.focus_move_folder(&d.path, &target)
                    } else {
                        self.focus_move_note(&d.path, &target)
                    };
                }
            }
            FocusMsg::UndoMove => {
                if let Some(m) = self.focus.note_moved.take() {
                    let cmd = if m.is_folder {
                        self.focus_move_folder(&m.path, &m.from)
                    } else {
                        self.focus_move_note(&m.path, &m.from)
                    };
                    // Undoing isn't a move to undo again.
                    self.focus.note_moved = None;
                    return cmd;
                }
            }
            FocusMsg::NewMenu(open) => {
                let f = &mut self.focus;
                if f.new_menu != open {
                    f.new_menu = open;
                    f.new_menu_at = Instant::now();
                }
                f.context = None;
            }
            FocusMsg::NewNoteIn(folder) => {
                self.focus_cancel_naming();
                let f = &mut self.focus;
                f.new_menu = false;
                f.context = None;
                f.trash_open = false;
                f.trash_armed = None;
                f.adding_folder = false;
                f.folder_parent.clear();
                f.renaming_folder = None;
                f.folder_rename_draft.clear();
                let name = files::new_note_name(&f.notes);
                unfold_folder_chain(&mut f.folded_folders, &folder);
                if !folder.is_empty() {
                    f.folded_folders.remove(&folder);
                }
                // Newest first: it goes on top of its folder.
                f.notes.insert(
                    0,
                    Note {
                        name: name.clone(),
                        folder,
                        text: String::new(),
                        ..Note::default()
                    },
                );
                f.note = 0;
                f.read = false;
                f.editor = text_editor::Content::new();
                f.graph = false;
                f.graph_hover = None;
                f.graph_hover_prev = None;
                f.name_draft = f.notes[0].path();
                f.delete_armed = None;
                f.notes_dirty = Some(Instant::now());
                // Named right where it will live, in the list.
                f.naming = true;
                f.naming_draft = name;
                return iced::widget::operation::focus(LIST_NAME_FIELD);
            }
            FocusMsg::NewFolderIn(parent) => {
                self.focus_cancel_naming();
                let f = &mut self.focus;
                f.new_menu = false;
                f.context = None;
                f.renaming_folder = None;
                f.folder_rename_draft.clear();
                if !parent.is_empty() {
                    unfold_folder_chain(&mut f.folded_folders, &parent);
                    f.folded_folders.remove(&parent);
                }
                f.folder_parent = parent;
                f.folder_draft.clear();
                f.error.clear();
                f.adding_folder = true;
                f.folder_input_at = Instant::now();
                return iced::widget::operation::focus(FOLDER_FIELD);
            }
            FocusMsg::HoverFolder(folder) => self.focus.hover_folder = folder,
            FocusMsg::NamingDraft(s) => {
                self.focus.naming_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::NamingDone => {
                let f = &mut self.focus;
                let Some(folder) = f.notes.get(f.note).map(|n| n.folder.clone()) else {
                    f.naming = false;
                    return Cmd::none();
                };
                let name = f.naming_draft.trim().to_string();
                if name.is_empty() {
                    f.error = "A note needs a name.".into();
                    return Cmd::none();
                }
                f.name_draft = if folder.is_empty() {
                    name
                } else {
                    format!("{folder}/{name}")
                };
                let cmd = self.focus_rename();
                let mut conflict = None;
                if self.focus.error.is_empty() {
                    self.focus.naming = false;
                    let f = &mut self.focus;
                    if let Some(n) = f.notes.get_mut(f.note) {
                        // A brand-new note that the user explicitly named
                        // stays on disk even before body text is typed.
                        if !n.read_only && !f.dir.join(n.file()).exists() {
                            match n.revision.save(&f.dir, &n.file(), &n.text) {
                                Ok(files::Saved::Written(m)) => {
                                    n.modified = m;
                                    record_disk_folder(&mut f.disk_folders, &n.folder);
                                    f.saved_at = Some(Instant::now());
                                }
                                Ok(files::Saved::Conflict { copy }) => {
                                    n.revision = files::Revision::of(&n.text);
                                    conflict = Some(conflict_notice(&n.file(), &copy));
                                }
                                Err(e) => f.error = format!("Couldn't save {}: {e}", n.file()),
                            }
                        }
                    }
                }
                if let Some(notice) = conflict {
                    self.refresh_notes();
                    self.focus.error = notice;
                }
                return cmd;
            }
            FocusMsg::NamingCancel => self.focus_cancel_naming(),
            FocusMsg::Context(target) => {
                let f = &mut self.focus;
                f.new_menu = false;
                f.context = match target {
                    Some(t) if f.context.as_ref().is_some_and(|(c, _)| *c == t) => None,
                    Some(t) => Some((t, false)),
                    None => None,
                };
            }
            FocusMsg::ContextMoveList => {
                if let Some((_, list)) = self.focus.context.as_mut() {
                    *list = !*list;
                }
            }
            FocusMsg::MoveNote(path, folder) => {
                self.focus.context = None;
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                return self.focus_move_note(&path, &folder);
            }
            FocusMsg::MoveFolder(path, target) => {
                self.focus.context = None;
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                return self.focus_move_folder(&path, &target);
            }
            FocusMsg::RenameNote(path) => {
                self.focus_cancel_naming();
                let f = &mut self.focus;
                f.context = None;
                f.trash_open = false;
                f.trash_armed = None;
                f.renaming_folder = None;
                f.folder_rename_draft.clear();
                if let Some(i) = f.notes.iter().position(|n| n.path() == path) {
                    if f.notes[i].read_only {
                        f.error = read_only_note_error(&f.notes[i]);
                        return Cmd::none();
                    }
                    f.note = i;
                    f.open_note(i);
                    f.naming = true;
                    f.naming_draft = f.notes[i].name.clone();
                    return iced::widget::operation::focus(LIST_NAME_FIELD);
                }
            }
            FocusMsg::RenameFolder(folder) => {
                self.focus_cancel_naming();
                let f = &mut self.focus;
                f.new_menu = false;
                f.context = None;
                f.adding_folder = false;
                f.folder_parent.clear();
                f.error.clear();
                if f.folder_list().iter().any(|existing| existing == &folder) {
                    let leaf = folder.rsplit('/').next().unwrap_or(&folder).to_string();
                    f.renaming_folder = Some(folder);
                    f.folder_rename_draft = leaf;
                    return iced::widget::operation::focus(LIST_FOLDER_NAME_FIELD);
                }
            }
            FocusMsg::FolderRenameDraft(s) => {
                self.focus.folder_rename_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::FolderRenameDone => {
                let Some(old) = self.focus.renaming_folder.clone() else {
                    return Cmd::none();
                };
                let leaf = self.focus.folder_rename_draft.trim().to_string();
                if leaf.is_empty() {
                    self.focus.error = "A folder needs a name.".into();
                    return Cmd::none();
                }
                if leaf.contains('/') {
                    self.focus.error =
                        "Folder names can't have /. Drag or use Move to… to nest folders.".into();
                    return Cmd::none();
                }
                let new = match old.rsplit_once('/') {
                    Some((parent, _)) => format!("{parent}/{leaf}"),
                    None => leaf,
                };
                if new == old {
                    self.focus.renaming_folder = None;
                    self.focus.folder_rename_draft.clear();
                    self.focus.error.clear();
                    return Cmd::none();
                }
                return self.focus_rename_folder(&old, &new, None);
            }
            FocusMsg::FolderRenameCancel => {
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                self.focus.error.clear();
            }
            FocusMsg::TrashNote(path) => {
                self.focus_cancel_naming();
                let f = &mut self.focus;
                f.context = None;
                f.renaming_folder = None;
                f.folder_rename_draft.clear();
                if let Some(i) = f.notes.iter().position(|n| n.path() == path) {
                    // Its menu already confirmed. Keep the current editor
                    // selected in case saving or moving the other note fails.
                    self.focus_delete(i, true);
                }
            }
            FocusMsg::Note(i) => {
                self.focus.context = None;
                self.focus.trash_open = false;
                self.focus.trash_armed = None;
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                let i = self.focus_leave_naming(i);
                let f = &mut self.focus;
                if i < f.notes.len() {
                    f.note = i;
                    f.editor = text_editor::Content::with_text(&f.notes[i].text);
                    f.name_draft = f.notes[i].path();
                    let folder = f.notes[i].folder.clone();
                    unfold_folder_chain(&mut f.folded_folders, &folder);
                    f.delete_armed = None;
                    f.graph = false;
                    f.graph_hover = None;
                    f.graph_hover_prev = None;
                    f.highlight_heading = None;
                    if f.notes[i].read_only {
                        f.error = read_only_note_error(&f.notes[i]);
                    } else {
                        f.error.clear();
                    }
                }
            }
            FocusMsg::NewNote => return self.handle_focus(FocusMsg::NewNoteIn(String::new())),
            FocusMsg::Name(s) => {
                self.focus.context = None;
                self.focus.name_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::Rename => return self.focus_rename(),
            FocusMsg::FoldFolder(folder) => {
                let f = &mut self.focus;
                f.context = None;
                if !f.folded_folders.remove(&folder) {
                    f.folded_folders.insert(folder.clone());
                }
                f.fold_at.insert(folder, Instant::now());
            }
            FocusMsg::Delete => self.focus_delete(self.focus.note, false),
            FocusMsg::Edit(a) => {
                let f = &mut self.focus;
                f.context = None;
                let edit = a.is_edit();
                if edit {
                    if let Some(n) = f.notes.get(f.note).filter(|n| n.read_only) {
                        f.error = read_only_note_error(n);
                        return Cmd::none();
                    }
                }
                f.editor.perform(a);
                if edit {
                    let text = f.editor.text();
                    if let Some(n) = f.notes.get_mut(f.note) {
                        n.text = text.clone();
                    }
                    f.notes_dirty = Some(Instant::now());
                }
            }
            FocusMsg::Read(r) => {
                self.focus.context = None;
                self.focus.trash_open = false;
                self.focus.trash_armed = None;
                let before = self.focus.mode();
                self.focus.read = r;
                self.focus.graph = false;
                self.focus.note_mode_moved(before);
                if !r {
                    self.focus.highlight_heading = None;
                }
            }
            FocusMsg::Graph(on) => {
                self.focus.context = None;
                self.focus.trash_open = false;
                self.focus.trash_armed = None;
                let before = self.focus.mode();
                self.focus.graph = on;
                self.focus.graph_hover = None;
                self.focus.graph_hover_prev = None;
                self.focus.note_mode_moved(before);
            }
            FocusMsg::GraphLocal(local) => {
                self.focus.graph_local = local;
                self.focus.graph_hover = None;
                self.focus.graph_hover_prev = None;
            }
            FocusMsg::GraphHover(node) => {
                let f = &mut self.focus;
                if f.graph_hover != node {
                    f.graph_hover_prev = f.graph_hover;
                    f.graph_hover = node;
                    f.graph_hover_at = Instant::now();
                }
            }
            FocusMsg::ToggleBacklinks => {
                self.focus.context = None;
                self.focus.backlinks_open = !self.focus.backlinks_open;
                self.focus.backlinks_at = Instant::now();
            }
            FocusMsg::JumpHeading(i, heading) => {
                self.focus.trash_open = false;
                self.focus.trash_armed = None;
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                let i = self.focus_leave_naming(i);
                let f = &mut self.focus;
                if i < f.notes.len() {
                    f.note = i;
                    f.editor = text_editor::Content::with_text(&f.notes[i].text);
                    f.name_draft = f.notes[i].path();
                    let folder = f.notes[i].folder.clone();
                    unfold_folder_chain(&mut f.folded_folders, &folder);
                    f.delete_armed = None;
                    f.graph = false;
                    f.read = true;
                    f.highlight_heading = Some(heading.clone());
                    let total_lines = f.notes[i].text.lines().count().max(1);
                    let target_line = f.notes[i].text.lines().position(|line| {
                        line.strip_prefix('#')
                            .map(|h| h.trim_start_matches('#'))
                            .filter(|h| h.starts_with(' '))
                            .is_some_and(|h| h.trim().eq_ignore_ascii_case(&heading))
                    });
                    if f.notes[i].read_only {
                        f.error = read_only_note_error(&f.notes[i]);
                    } else {
                        f.error.clear();
                    }
                    if let Some(line) = target_line {
                        let y = (line as f32 / total_lines as f32).clamp(0., 1.);
                        return iced::widget::operation::snap_to(
                            NOTE_READ_SCROLL,
                            iced::widget::scrollable::RelativeOffset { x: 0., y },
                        );
                    }
                }
            }
            FocusMsg::StartAddFolder(true) => {
                return self.handle_focus(FocusMsg::NewFolderIn(String::new()));
            }
            FocusMsg::StartAddFolder(on) => {
                self.focus.adding_folder = on;
                self.focus.folder_draft.clear();
                if !on {
                    self.focus.folder_parent.clear();
                }
                self.focus.error.clear();
                if on {
                    return iced::widget::operation::focus(FOLDER_FIELD);
                }
            }
            FocusMsg::FolderDraft(s) => {
                self.focus.folder_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::CreateFolder => {
                let draft: Vec<&str> = self
                    .focus
                    .folder_draft
                    .split('/')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .collect();
                if draft.is_empty() {
                    self.focus.adding_folder = false;
                    self.focus.folder_draft.clear();
                    self.focus.folder_parent.clear();
                    return Cmd::none();
                }
                let typed = if self.focus.folder_parent.is_empty() {
                    draft.join("/")
                } else {
                    format!("{}/{}", self.focus.folder_parent, draft.join("/"))
                };
                let folder = typed
                    .split('/')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join("/");
                if let Some(why) = files::folder_problem(&folder) {
                    self.focus.error = why.into();
                    return Cmd::none();
                }
                // Just the folder, made on disk: notes go in it later (its +,
                // a drag, or Move to).
                let f = &mut self.focus;
                if let Err(e) = files::make_folder(&f.dir, &folder) {
                    f.error = format!("Couldn't make the folder: {e}");
                    return Cmd::none();
                }
                record_disk_folder(&mut f.disk_folders, &folder);
                f.adding_folder = false;
                f.folder_draft.clear();
                f.folder_parent.clear();
                unfold_folder_chain(&mut f.folded_folders, &folder);
                f.folded_folders.remove(&folder);
                f.fold_at.insert(folder, Instant::now());
            }
            FocusMsg::ToggleRead => {
                let read = !self.focus.read || self.focus.graph;
                return self.handle_focus(FocusMsg::Read(read));
            }
            FocusMsg::RenameOpen => {
                let f = &self.focus;
                if f.trash_open || f.graph {
                    return Cmd::none();
                }
                if f.naming {
                    return iced::widget::operation::focus(LIST_NAME_FIELD);
                }
                if let Some(path) = f.notes.get(f.note).map(Note::path) {
                    return self.handle_focus(FocusMsg::RenameNote(path));
                }
            }
            FocusMsg::ShowTrash(on) => {
                if on {
                    self.focus_cancel_naming();
                }
                let f = &mut self.focus;
                f.trash_open = on;
                f.trash_armed = None;
                f.context = None;
                if on {
                    f.new_menu = false;
                    f.adding_folder = false;
                    f.folder_parent.clear();
                    f.renaming_folder = None;
                    f.folder_rename_draft.clear();
                    f.delete_armed = None;
                    f.trash = files::list_trash(&f.dir);
                    f.graph = false;
                }
            }
            FocusMsg::RestoreNote(file) => {
                let f = &mut self.focus;
                let Some(t) = f.trash.iter().find(|t| t.file == file).cloned() else {
                    return Cmd::none();
                };
                match files::restore(&f.dir, &t, &f.notes) {
                    Ok(path) => {
                        let (folder, name) = files::split_path(&path);
                        let file_path = f.dir.join(format!("{path}.md"));
                        let (text, read_only) = match std::fs::read_to_string(&file_path) {
                            Ok(text) => (text, false),
                            Err(_) => (String::new(), true),
                        };
                        let modified = files::modified(&f.dir, &format!("{path}.md"));
                        f.notes.insert(
                            0,
                            Note {
                                name,
                                folder: folder.clone(),
                                revision: if read_only {
                                    files::Revision::Unreadable
                                } else {
                                    files::Revision::of(&text)
                                },
                                text,
                                modified,
                                read_only,
                            },
                        );
                        record_disk_folder(&mut f.disk_folders, &folder);
                        if !folder.is_empty() {
                            unfold_folder_chain(&mut f.folded_folders, &folder);
                            f.folded_folders.remove(&folder);
                        }
                        f.graph_hover = None;
                        f.graph_hover_prev = None;
                        f.trash = files::list_trash(&f.dir);
                        f.note_moved = None;
                        // Open it, so you see it's back.
                        f.trash_open = false;
                        f.trash_armed = None;
                        f.note = 0;
                        f.open_note(0);
                        if f.notes[0].read_only {
                            f.error = read_only_note_error(&f.notes[0]);
                        } else {
                            f.error.clear();
                        }
                    }
                    Err(e) => f.error = format!("Couldn't restore {}: {e}", t.name),
                }
            }
            FocusMsg::DeleteTrashed(file) => {
                let f = &mut self.focus;
                let armed = f
                    .trash_armed
                    .as_ref()
                    .is_some_and(|(a, at)| *a == file && at.elapsed() < Duration::from_secs(4));
                if !armed {
                    f.trash_armed = Some((file, Instant::now()));
                    return Cmd::none();
                }
                f.trash_armed = None;
                if let Err(e) = files::delete_trashed(&f.dir, &file) {
                    f.error = format!("Couldn't delete it: {e}");
                }
                f.trash = files::list_trash(&f.dir);
            }
            FocusMsg::EmptyTrash => {
                let f = &mut self.focus;
                let armed = f
                    .trash_armed
                    .as_ref()
                    .is_some_and(|(a, at)| a.is_empty() && at.elapsed() < Duration::from_secs(4));
                if !armed {
                    f.trash_armed = Some((String::new(), Instant::now()));
                    return Cmd::none();
                }
                f.trash_armed = None;
                for t in std::mem::take(&mut f.trash) {
                    if let Err(e) = files::delete_trashed(&f.dir, &t.file) {
                        f.error = format!("Couldn't delete {}: {e}", t.name);
                    }
                }
                f.trash = files::list_trash(&f.dir);
            }
            FocusMsg::DeleteFolder(folder) => {
                let f = &mut self.focus;
                f.context = None;
                if f.renaming_folder.as_deref() == Some(folder.as_str()) {
                    f.renaming_folder = None;
                    f.folder_rename_draft.clear();
                }
                match files::remove_folder(&f.dir, &folder) {
                    Ok(()) => {
                        f.disk_folders.retain(|d| *d != folder);
                        f.folded_folders.remove(&folder);
                        f.fold_at.remove(&folder);
                        if f.note_moved
                            .as_ref()
                            .is_some_and(|m| files::folder_in_folder(&m.path, &folder))
                        {
                            f.note_moved = None;
                        }
                        f.error.clear();
                    }
                    Err(_) => {
                        f.error =
                            format!("{folder} isn't empty: move or delete what's in it first.");
                    }
                }
            }
            FocusMsg::OpenLink(name) => {
                self.focus_cancel_naming();
                self.focus.context = None;
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                // `[[Ideas#Step 1|see]]` opens Ideas.
                let name = files::link_target(&name)
                    .trim_end_matches(".md")
                    .to_string();
                // `[[Tasks]]` means the task list, never a note over Tasks.md.
                if name.eq_ignore_ascii_case(files::TASKS_FILE.trim_end_matches(".md")) {
                    let f = &mut self.focus;
                    if f.part != Part::Tasks {
                        f.part_from = f.part;
                        f.part = Part::Tasks;
                        f.part_at = Instant::now();
                    }
                    self.tab = sauron::cli::Tab::Focus;
                    return Cmd::none();
                }
                // Switch to the Notes page.
                if self.focus.part != Part::Notes || self.tab != sauron::cli::Tab::Notes {
                    let f = &mut self.focus;
                    f.part_from = f.part;
                    f.part = Part::Notes;
                    f.part_at = Instant::now();
                    f.read = true;
                    self.tab = sauron::cli::Tab::Notes;
                }
                let f = &mut self.focus;
                f.trash_open = false;
                f.trash_armed = None;
                f.delete_armed = None;
                let (folder, base) = files::split_path(&name);
                match files::find_note(&f.notes, &name) {
                    Some(i) => {
                        f.note = i;
                        f.graph = false;
                        f.editor = text_editor::Content::with_text(&f.notes[i].text);
                        f.name_draft = f.notes[i].path();
                        let note_folder = f.notes[i].folder.clone();
                        unfold_folder_chain(&mut f.folded_folders, &note_folder);
                        if f.notes[i].read_only {
                            f.error = read_only_note_error(&f.notes[i]);
                        } else {
                            f.error.clear();
                        }
                    }
                    // A link to a note that doesn't exist yet makes it, as
                    // Obsidian does, when the path can be a note's.
                    None if files::path_problem(&folder, &base, &f.notes, None).is_some() => {
                        f.error = format!(
                            "[[{name}]] can't be a note: {}",
                            files::path_problem(&folder, &base, &f.notes, None).unwrap_or_default()
                        );
                    }
                    None => {
                        unfold_folder_chain(&mut f.folded_folders, &folder);
                        f.notes.insert(
                            0,
                            Note {
                                name: base.clone(),
                                folder,
                                text: format!("# {base}\n\n"),
                                ..Note::default()
                            },
                        );
                        f.name_draft = f.notes[0].path();
                        f.note = 0;
                        f.graph = false;
                        f.graph_hover = None;
                        f.graph_hover_prev = None;
                        f.editor = text_editor::Content::with_text(&f.notes[0].text);
                        f.error.clear();
                        f.notes_dirty = Some(Instant::now());
                    }
                }
            }
        }
        Cmd::none()
    }
}

/// The task's steps as the editor has them, plus the step still being typed
/// (shown on the card already), keeping a tick it got meanwhile.
fn synced_steps(draft: &TaskDraft, current: &[(String, bool)]) -> Vec<(String, bool)> {
    let mut steps = draft.steps.clone();
    let pending = draft.new_step.trim();
    if !pending.is_empty() {
        let done = current.last().is_some_and(|(s, d)| s == pending && *d);
        steps.push((pending.to_string(), done));
    }
    steps
}

fn read_only_note_error(n: &Note) -> String {
    format!(
        "{} is read-only because it could not be read as UTF-8 text (or is over 4 MiB).",
        n.file()
    )
}

/// Edits in a note that aren't on disk yet.
fn note_unsaved(n: &Note) -> bool {
    !n.read_only
        && n.revision != files::Revision::of(&n.text)
        && !(n.revision == files::Revision::Missing && n.text.is_empty())
}

/// Where edits went when `file` changed in another app meanwhile.
fn conflict_notice(file: &str, copy: &str) -> String {
    format!("{file} was changed in another app, so Sauron loaded that version. Your edits are saved in {copy}.")
}

/// Unfolds `folder` and every parent folder above it so a note inside it is
/// visible in the notes list.
fn unfold_folder_chain(folded: &mut std::collections::HashSet<String>, folder: &str) {
    if folder.is_empty() {
        return;
    }
    folded.remove(folder);
    for ancestor in files::ancestor_folders(folder) {
        folded.remove(ancestor);
    }
}

/// Records `folder` and every parent folder above it as present on disk so
/// deleting a nested empty folder (or moving the last note out) doesn't hide
/// a parent directory that still exists on disk.
fn record_disk_folder(disk_folders: &mut Vec<String>, folder: &str) {
    if folder.is_empty() {
        return;
    }
    for ancestor in files::ancestor_folders(folder) {
        if !disk_folders.iter().any(|d| d == ancestor) {
            disk_folders.push(ancestor.to_string());
        }
    }
    if !disk_folders.iter().any(|d| d == folder) {
        disk_folders.push(folder.to_string());
    }
}

/// The note name field, so New note can put the cursor in it.
pub(in crate::app) const NAME_FIELD: &str = "focus-note-name";
/// The name field of a note just made, in the notes list.
pub(in crate::app) const LIST_NAME_FIELD: &str = "focus-list-note-name";
/// The inline rename field of a folder in the notes list.
pub(in crate::app) const LIST_FOLDER_NAME_FIELD: &str = "focus-list-folder-name";
/// The inline "+ Folder" input in the Notes toolbar.
pub(in crate::app) const FOLDER_FIELD: &str = "focus-folder-name";
/// The note read-view scrollable, so heading jumps can scroll to a heading.
pub(in crate::app) const NOTE_READ_SCROLL: &str = "focus-note-read-scroll";
/// The new-list field in the Focus sidebar.
pub(in crate::app) const LIST_FIELD: &str = "focus-list-name";
/// The custom sprint minutes field on the Timer page.
pub(in crate::app) const SPRINT_FIELD: &str = "focus-sprint-custom";
/// The task title field in the task editor sheet.
pub(in crate::app) const TASK_TITLE_FIELD: &str = "focus-task-title";
/// The inline task title field inside a newly created task card.
pub(in crate::app) const INLINE_TASK_TITLE_FIELD: &str = "focus-inline-task-title";
/// The inline "+ New" list field inside the task editor.
pub(in crate::app) const TASK_NEW_LIST_FIELD: &str = "focus-task-new-list";
/// The subtask entry field inside the task editor.
pub(in crate::app) const TASK_SUBTASK_FIELD: &str = "focus-task-subtask";

impl App {
    /// Renames the open note to what's typed: its file, and every
    /// `[[link]]` to it in the other notes, as Obsidian does.
    fn focus_rename(&mut self) -> Cmd<Msg> {
        let i = self.focus.note;
        if let Some(n) = self.focus.notes.get(i).filter(|n| n.read_only) {
            self.focus.error = read_only_note_error(n);
            return Cmd::none();
        }
        let Some((old_folder, old_name, old_path)) = self
            .focus
            .notes
            .get(i)
            .map(|n| (n.folder.clone(), n.name.clone(), n.path()))
        else {
            return Cmd::none();
        };
        // `School/Exam plan` moves it into the School folder.
        let (folder, new_name) = files::split_path(&self.focus.name_draft);
        let new_path = if folder.is_empty() {
            new_name.clone()
        } else {
            format!("{folder}/{new_name}")
        };
        if new_path == old_path {
            return Cmd::none();
        }
        if let Some(why) =
            files::path_problem(&folder, &new_name, &self.focus.notes, Some(&old_path))
        {
            self.focus.error = why.into();
            return Cmd::none();
        }
        // Save everything first, so the file on disk is the latest.
        if !self.focus_save_notes() {
            return Cmd::none();
        }
        let f = &mut self.focus;
        if let Err(e) = files::rename(&f.dir, &old_path, &new_path) {
            f.error = format!("Couldn't rename the note: {e}");
            return Cmd::none();
        }
        let other_has_old_name = f
            .notes
            .iter()
            .enumerate()
            .any(|(idx, n)| idx != i && n.name.eq_ignore_ascii_case(&old_name));
        let other_has_new_name = f
            .notes
            .iter()
            .enumerate()
            .any(|(idx, n)| idx != i && n.name.eq_ignore_ascii_case(&new_name));
        f.notes[i].name = new_name.clone();
        f.notes[i].folder = folder.clone();
        f.notes[i].modified = files::modified(&f.dir, &f.notes[i].file());
        record_disk_folder(&mut f.disk_folders, &folder);
        unfold_folder_chain(&mut f.folded_folders, &folder);
        let bare_target = if other_has_new_name {
            &new_path
        } else {
            &new_name
        };
        for n in f.notes.iter_mut() {
            if n.read_only {
                continue;
            }
            let mut updated = n.text.clone();
            // Rewrite explicit `[[Folder/Note]]` path links whenever the path changes.
            if !old_folder.is_empty() {
                updated = files::rename_links(&updated, &old_path, &new_path);
            }
            // Rewrite bare `[[Note]]` links when the note's name changed (or when
            // moving a root note into a folder where another note shares its name).
            if (!other_has_old_name && new_name != old_name)
                || (old_folder.is_empty() && !folder.is_empty() && other_has_new_name)
            {
                updated = files::rename_links(&updated, &old_name, bare_target);
            }
            if updated != n.text {
                n.text = updated;
            }
        }
        f.editor = text_editor::Content::with_text(&f.notes[i].text);
        f.name_draft = new_path;
        if f.note_moved
            .as_ref()
            .is_some_and(|m| !m.is_folder && m.path == old_path)
        {
            f.note_moved = None;
        }
        f.error.clear();
        f.naming = false;
        self.focus_save_notes();
        Cmd::none()
    }

    /// Moves a note (by path) into `folder` (`""`: the top level), keeping
    /// links to it working, and offers Undo. A note with that name already
    /// there: nothing moves, and the folder shakes.
    pub(in crate::app) fn focus_move_note(&mut self, path: &str, folder: &str) -> Cmd<Msg> {
        self.focus_cancel_naming();
        let f = &mut self.focus;
        let Some(i) = f.notes.iter().position(|n| n.path() == path) else {
            return Cmd::none();
        };
        let (name, from) = (f.notes[i].name.clone(), f.notes[i].folder.clone());
        if from == folder {
            return Cmd::none();
        }
        if f.notes[i].read_only {
            f.error = read_only_note_error(&f.notes[i]);
            return Cmd::none();
        }
        if let Some(why) = files::path_problem(folder, &name, &f.notes, Some(path)) {
            f.error = format!("Can't move {name} there: {}", why.to_lowercase());
            f.refused = Some((folder.to_string(), Instant::now()));
            return Cmd::none();
        }
        // Keep what's typed in the open note before switching to this one.
        f.note = i;
        f.open_note(i);
        f.name_draft = if folder.is_empty() {
            name.clone()
        } else {
            format!("{folder}/{name}")
        };
        let cmd = self.focus_rename();
        let f = &mut self.focus;
        if f.error.is_empty() {
            let now_path = f.notes.get(f.note).map(Note::path).unwrap_or_default();
            f.note_moved = Some(NoteMoved {
                name,
                is_folder: false,
                path: now_path,
                from,
                to: folder.to_string(),
                at: Instant::now(),
            });
            if !folder.is_empty() {
                f.fold_at.insert(folder.to_string(), Instant::now());
            }
        }
        cmd
    }

    /// Moves folder `old` into `target` (`""`: the top level), keeping links
    /// and subfolder structure intact, and offers Undo. A folder with that name
    /// already there: nothing moves, and the target folder shakes.
    pub(in crate::app) fn focus_move_folder(&mut self, old: &str, target: &str) -> Cmd<Msg> {
        self.focus_cancel_naming();
        if !self.focus.folder_list().iter().any(|f| f == old) {
            return Cmd::none();
        }
        let old_parent = old.rsplit_once('/').map_or("", |(p, _)| p).to_string();
        if old_parent == target {
            return Cmd::none();
        }
        if !target.is_empty() && files::folder_in_folder(target, old) {
            self.focus.error = "Can't move a folder into itself.".into();
            self.focus.refused = Some((target.to_string(), Instant::now()));
            return Cmd::none();
        }
        let leaf = old.rsplit('/').next().unwrap_or(old).to_string();
        let new = if target.is_empty() {
            leaf.clone()
        } else {
            format!("{target}/{leaf}")
        };
        let cmd = self.focus_rename_folder(old, &new, Some(target));
        let f = &mut self.focus;
        if f.error.is_empty() {
            f.note_moved = Some(NoteMoved {
                name: leaf,
                is_folder: true,
                path: new,
                from: old_parent,
                to: target.to_string(),
                at: Instant::now(),
            });
            if !target.is_empty() {
                f.fold_at.insert(target.to_string(), Instant::now());
            }
        }
        cmd
    }

    /// Renames or moves folder `old` to `new` on disk, updating every note and
    /// subfolder beneath it, explicit `[[old/...]]` links, and fold state.
    fn focus_rename_folder(
        &mut self,
        old: &str,
        new: &str,
        shake_target: Option<&str>,
    ) -> Cmd<Msg> {
        let existing = self.focus.folder_list();
        if let Some(why) = files::folder_move_problem(old, new, &existing, &self.focus.dir) {
            self.focus.error = match shake_target {
                Some(_) => {
                    let leaf = old.rsplit('/').next().unwrap_or(old);
                    format!("Can't move {leaf} there: {}", why.to_lowercase())
                }
                None => why.into(),
            };
            if let Some(target) = shake_target {
                self.focus.refused = Some((target.to_string(), Instant::now()));
            }
            return Cmd::none();
        }
        if !self.focus_save_notes() {
            return Cmd::none();
        }
        let f = &mut self.focus;
        if let Err(e) = files::rename_folder(&f.dir, old, new) {
            f.error = format!("Couldn't rename the folder: {e}");
            if let Some(target) = shake_target {
                f.refused = Some((target.to_string(), Instant::now()));
            }
            return Cmd::none();
        }
        // Rebase every note inside `old` (and its subfolders).
        for n in f.notes.iter_mut() {
            if let Some(rebased) = files::rebase_folder_path(&n.folder, old, new) {
                n.folder = rebased;
                n.modified = files::modified(&f.dir, &n.file());
            }
        }
        // Rewrite explicit `[[old/...]]` links across every writable note.
        let mut links_changed = false;
        for (idx, n) in f.notes.iter_mut().enumerate() {
            if n.read_only {
                continue;
            }
            let updated = files::rename_folder_links(&n.text, old, new);
            if updated != n.text {
                n.text = updated;
                links_changed = true;
                if idx == f.note {
                    f.editor = text_editor::Content::with_text(&n.text);
                }
            }
        }
        if let Some(open) = f.notes.get(f.note) {
            f.name_draft = open.path();
        }
        // Update tracked on-disk folders, keeping any untouched parents.
        for d in f.disk_folders.iter_mut() {
            if let Some(rebased) = files::rebase_folder_path(d, old, new) {
                *d = rebased;
            }
        }
        record_disk_folder(&mut f.disk_folders, new);
        f.disk_folders.sort();
        f.disk_folders.dedup();
        // Preserve fold state across the rename/move and reveal the destination.
        f.folded_folders = f
            .folded_folders
            .drain()
            .map(|k| files::rebase_folder_path(&k, old, new).unwrap_or(k))
            .collect();
        f.fold_at = f
            .fold_at
            .drain()
            .map(|(k, v)| (files::rebase_folder_path(&k, old, new).unwrap_or(k), v))
            .collect();
        if let Some((parent, _)) = new.rsplit_once('/') {
            unfold_folder_chain(&mut f.folded_folders, parent);
        }
        if let Some(h) = f.hover_folder.as_deref() {
            if let Some(rebased) = files::rebase_folder_path(h, old, new) {
                f.hover_folder = Some(rebased);
            }
        }
        f.renaming_folder = None;
        f.folder_rename_draft.clear();
        if f.note_moved
            .as_ref()
            .is_some_and(|m| files::folder_in_folder(&m.path, old))
        {
            f.note_moved = None;
        }
        f.error.clear();
        if links_changed {
            self.focus_save_notes();
        } else {
            self.focus.saved_at = Some(Instant::now());
        }
        Cmd::none()
    }

    /// While a note or folder is carried over a folded folder for a moment, open it.
    pub(in crate::app) fn focus_open_held_folder(&mut self) {
        let f = &mut self.focus;
        let Some(folder) = f
            .note_drag
            .as_ref()
            .filter(|d| d.lifted.is_some() && d.over_at.elapsed() >= NoteDrag::OPEN_AFTER)
            .and_then(|d| {
                let over = d.over.as_deref()?;
                if over.is_empty() || (d.is_folder && files::folder_in_folder(over, &d.path)) {
                    None
                } else {
                    Some(over.to_string())
                }
            })
        else {
            return;
        };
        if f.folded_folders.remove(&folder) {
            f.fold_at.insert(folder, Instant::now());
        }
    }

    /// Opening another note (index `i`) ends naming the new one, which may
    /// remove it; returns where note `i` is afterwards.
    fn focus_leave_naming(&mut self, i: usize) -> usize {
        if !self.focus.naming || i == self.focus.note {
            return i;
        }
        let Some(path) = self.focus.notes.get(i).map(Note::path) else {
            return i;
        };
        self.focus_cancel_naming();
        self.focus
            .notes
            .iter()
            .position(|n| n.path() == path)
            .unwrap_or(i)
    }

    /// Stops naming a note in the list; a new note left empty goes away.
    fn focus_cancel_naming(&mut self) {
        let f = &mut self.focus;
        if !f.naming {
            return;
        }
        f.naming = false;
        f.error.clear();
        let i = f.note;
        let unsaved = f.notes.get(i).is_some_and(|n| {
            n.text.is_empty() && !f.dir.join(n.file()).exists() && n.modified.is_none()
        });
        if unsaved {
            f.notes.remove(i);
            f.note = 0;
            f.graph_hover = None;
            f.graph_hover_prev = None;
            f.open_note(0);
        }
    }

    /// Move a confirmed note to the folder's `.trash` after saving pending edits.
    fn focus_delete(&mut self, i: usize, confirmed: bool) {
        let f = &mut self.focus;
        if f.notes.get(i).is_none() {
            return;
        }
        let armed = f
            .delete_armed
            .is_some_and(|(j, at)| j == i && at.elapsed() < Duration::from_secs(4));
        if !confirmed && !armed {
            f.delete_armed = Some((i, Instant::now()));
            return;
        }
        f.delete_armed = None;
        if f.notes_dirty.is_some() && !self.focus_save_notes() {
            return;
        }
        let f = &mut self.focus;
        f.naming = false;
        let path = f.notes[i].path();
        if let Err(e) = files::trash(&f.dir, &path) {
            f.error = format!("Couldn't delete the note: {e}");
            return;
        }
        f.trash = files::list_trash(&f.dir);
        f.notes.remove(i);
        f.note = i.min(f.notes.len().saturating_sub(1));
        f.graph_hover = None;
        f.graph_hover_prev = None;
        if f.note_moved
            .as_ref()
            .is_some_and(|m| !m.is_folder && m.path == path)
        {
            f.note_moved = None;
        }
        f.open_note(f.note);
        f.saved_at = Some(Instant::now());
    }
}

/// The task a fresh Focus page starts with, so it isn't empty.
pub(in crate::app) fn welcome_task() -> Task {
    Task {
        id: 0,
        title: "Try Focus: attach the timer to a task".into(),
        description: "Click any task card to view its full description and subtasks.".into(),
        section: Section::Now,
        list: None,
        date: String::new(),
        spent: 0,
        steps: vec![
            ("Press Start on the timer".into(), false),
            ("Tick this task when you're done".into(), false),
        ],
    }
}
