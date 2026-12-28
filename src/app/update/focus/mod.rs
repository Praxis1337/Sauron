//! Focus & Flow: the timer, tasks, notes, and the Obsidian vault.
//!
//! Tasks and notes are Markdown files in the Focus folder (see
//! [`sauron::focus`]). Edits are saved a moment after typing stops, every
//! few seconds while it goes on, and by a shutdown hook (`unsaved.rs`) when
//! the session ends first. Files changed elsewhere (in Obsidian) are read
//! again when nothing here is waiting to be saved.
//!
//! This file holds the messages, loading and saving, the tick and the
//! dispatcher; the timer, the task board and the notes have their own files.

use crate::app::{
    focus::{FocusUi, Mode, NoteTarget, Pane, Part, TaskDraft},
    notify_told, App, Msg,
};
use iced::{widget::text_editor, Task as Cmd};
use sauron::focus::{self as files, Note, Section, Task, TasksDoc};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

mod notes;
mod tasks;
mod timer;
mod unsaved;

use tasks::synced_steps;
pub(in crate::app) use tasks::welcome_task;
use timer::play_soft_chime;
pub(in crate::app) use timer::timer_alert_text;
pub(in crate::app) use unsaved::{save_on_stop, Unsaved};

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
    /// Cancel creating an inline task card (removes it).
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
    /// The name typed for a note just made, kept with Enter or by going on
    /// to something else.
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
        if f.dir != dir {
            // A copy in the old folder isn't news about this one.
            f.tasks_conflict_copy = None;
        }
        f.dir = dir.clone();
        f.loaded = true;
        // The folder is a vault of its own: it opens in Obsidian as it is.
        if let Err(e) = files::ensure_vault(&dir) {
            f.error = format!("Couldn't set up {}: {e}", dir.display());
        }
        self.load_tasks();
        self.load_notes();
    }

    /// Reads the tasks and notes unless they were read already.
    pub(in crate::app) fn ensure_focus_loaded(&mut self) {
        if !self.focus.loaded {
            self.focus_load();
        }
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
                f.error = format!("{TASKS_READ_ERROR} {e}. Task editing is paused.");
                // Edits already sent to a copy aren't waiting: say where.
                if let Some(copy) = &f.tasks_conflict_copy {
                    f.error = format!("{} {}", f.error, edits_saved_in(copy));
                }
                return;
            }
        };
        if let Some(copy) = f.tasks_conflict_copy.take() {
            // The edits on the board give way to this version now.
            f.error = conflict_notice(files::TASKS_FILE, &copy);
        } else if f.error.starts_with(TASKS_READ_ERROR) {
            f.error.clear();
        }
        let doc = files::parse_tasks_doc(&text);
        f.tasks = doc.tasks;
        f.custom_lists = doc.lists;
        f.archive = doc.archive;
        f.own_text = doc.own;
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

    /// Whether task editing is paused because `Tasks.md` couldn't be read.
    pub(in crate::app) fn tasks_paused(&self) -> bool {
        self.focus.tasks_revision == files::Revision::Unreadable
    }

    /// Writes `Tasks.md`. Changed elsewhere meanwhile: these tasks go to a
    /// conflict copy and the other version is loaded. `Err` (also shown in
    /// Focus) when nothing could be saved, and while task editing is paused:
    /// edits then stay waiting until `Tasks.md` can be read again.
    fn focus_save_tasks(&mut self) -> Result<(), String> {
        if self.tasks_paused() {
            return Err(TASKS_PAUSED.into());
        }
        self.write_tasks()
    }

    /// Saves the tasks as `focus_save_tasks` does, even while paused: from
    /// a paused `Tasks.md` they always go to a conflict copy, never over it.
    fn write_tasks(&mut self) -> Result<(), String> {
        let f = &mut self.focus;
        let text = tasks_text(f);
        let saved = {
            let mut waiting = f.unsaved.lock();
            if waiting.stopped {
                return Err("Sauron is closing.".into());
            }
            let saved = f.tasks_revision.save(&f.dir, files::TASKS_FILE, &text);
            if saved.is_ok() {
                waiting.files.remove(files::TASKS_FILE);
            }
            saved
        };
        match saved {
            Ok(files::Saved::Written(m)) => {
                f.tasks_dirty = None;
                f.unsaved_time.clear();
                f.tasks_seen = m;
                f.saved_at = Some(Instant::now());
                Ok(())
            }
            Ok(files::Saved::Conflict { copy }) => {
                f.tasks_dirty = None;
                // The reload says where the edits went, now or, if that
                // version can't be read, again once it can.
                f.tasks_conflict_copy = Some(copy);
                // Timer seconds not yet saved are added to the other version.
                self.reload_tasks_preserving_selection();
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
        let mut waiting = f.unsaved.lock();
        if waiting.stopped {
            return false;
        }
        waiting.files.retain(|file, _| file == files::TASKS_FILE);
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
                Err(e) => {
                    err = Some(format!("Couldn't save {}: {e}", n.file()));
                    waiting.files.insert(n.file(), (n.text.clone(), n.revision));
                }
            }
        }
        drop(waiting);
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
        let mut open = f.notes.get(f.note).map(|n| (n.path(), n.text.clone()));
        // The list stays in order under a name being typed.
        let mut places: Option<HashMap<String, usize>> = f
            .naming
            .then(|| f.notes.iter().map(Note::path).zip(0..).collect());
        let local: Vec<Note> = f
            .notes
            .iter()
            .filter(|n| note_unsaved(n) || (!n.read_only && n.revision == files::Revision::Missing))
            .cloned()
            .collect();
        let editor = std::mem::replace(&mut f.editor, text_editor::Content::new());
        let mut name_draft = f.name_draft.clone();
        self.load_notes();
        let f = &mut self.focus;
        for mut n in local {
            match f.notes.iter().position(|x| x.path() == n.path()) {
                Some(i) if note_unsaved(&n) => f.notes[i] = n,
                // The one being named isn't that file, and mustn't rename
                // it: it takes another free name meanwhile.
                Some(_) if f.naming && open.as_ref().is_some_and(|(p, _)| *p == n.path()) => {
                    let name = files::new_note_name(&f.notes);
                    if f.naming_draft == n.name {
                        f.naming_draft = name.clone();
                    }
                    n.name = name;
                    name_draft = n.path();
                    if let Some(places) = places.as_mut() {
                        places.insert(n.path(), f.note);
                    }
                    open = Some((n.path(), String::new()));
                    f.notes.push(n);
                }
                // An empty new note gives way to a file made there meanwhile.
                Some(_) => {}
                None => f.notes.push(n),
            }
        }
        if let Some(places) = places {
            f.notes
                .sort_by_key(|n| places.get(&n.path()).copied().unwrap_or(usize::MAX));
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
        } else if f.naming {
            f.naming = false;
            f.open_note(f.note);
            f.error = format!("{path} was moved or deleted in another app.");
        }
    }

    /// Leaves the edits not saved yet where a stop from outside writes them
    /// from (see `unsaved.rs`). The other notes with edits are there already.
    fn share_unsaved(&self) {
        let f = &self.focus;
        let mut waiting = f.unsaved.lock();
        waiting.dir.clone_from(&f.dir);
        // A note renamed or trashed must not come back.
        waiting.files.retain(|file, _| {
            file == files::TASKS_FILE || f.notes.iter().any(|n| n.file() == *file)
        });
        if f.tasks_dirty.is_some() || !f.unsaved_time.is_empty() {
            waiting
                .files
                .insert(files::TASKS_FILE.into(), (tasks_text(f), f.tasks_revision));
        } else {
            waiting.files.remove(files::TASKS_FILE);
        }
        if let Some(n) = f.notes_dirty.and(f.notes.get(f.note)) {
            if note_unsaved(n) {
                waiting.files.insert(n.file(), (n.text.clone(), n.revision));
            } else {
                waiting.files.remove(&n.file());
            }
        }
    }

    /// Writes Focus edits still waiting out their 700 ms pause, so quitting
    /// or restarting right after typing loses nothing.
    pub(in crate::app) fn focus_flush_now(&mut self) {
        if !self.focus.loaded {
            return;
        }
        self.focus_end_naming();
        self.flush_pending_subtask();
        let waiting = self.focus.tasks_dirty.is_some() || !self.focus.unsaved_time.is_empty();
        if self.tasks_paused() {
            // Edits still waiting go to a conflict copy rather than be lost,
            // and so do the timer's seconds: while paused, the tick never
            // marks them as edits, yet they exist nowhere else on disk.
            if waiting {
                let _ = self.write_tasks();
            }
        } else if waiting {
            let _ = self.focus_save_tasks();
        }
        if self.focus.notes_dirty.is_some() {
            self.focus_save_notes();
        }
    }

    /// Commit any typed-but-not-yet-entered subtask in `draft.new_step`.
    fn flush_pending_subtask(&mut self) {
        // Paused: the step already shows on the card; nothing new to save.
        if self.tasks_paused() {
            return;
        }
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
                    t.set_steps(synced_steps(draft, &t.steps));
                    f.tasks_dirty = Some(Instant::now());
                }
            }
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
            let planned = f.timer.planned_min();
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
                // The island lights up and says the last of them.
                let last = events.last().copied();
                let messages: Vec<String> = events
                    .into_iter()
                    .map(|ev| timer_alert_text(ev, attached.as_deref()))
                    .collect();
                let told = last.and_then(|ev| self.focus_moment(ev, planned));
                alert_cmd = Cmd::batch([notify_told(messages, told), play_soft_chime()]);
            }
        }
        let f = &mut self.focus;
        if !f.loaded {
            return alert_cmd;
        }
        f.tasks_waiting = f.tasks_dirty.and(f.tasks_waiting.or(Some(now)));
        f.notes_waiting = f.notes_dirty.and(f.notes_waiting.or(Some(now)));
        let due = |last: Option<Instant>, first: Option<Instant>| {
            last.is_some_and(|t| t.elapsed() >= Duration::from_millis(700))
                || first.is_some_and(|t| t.elapsed() >= SAVE_AT_LEAST_EVERY)
        };
        if due(f.tasks_dirty, f.tasks_waiting) {
            self.focus.tasks_waiting = None;
            let _ = self.focus_save_tasks();
        }
        if due(self.focus.notes_dirty, self.focus.notes_waiting) {
            self.focus.notes_waiting = None;
            self.focus_save_notes();
        }
        // Changed in Obsidian (or elsewhere)? Read again. Tasks waiting to be
        // saved aren't read over; notes with edits are kept while the others
        // refresh.
        if self.ticks.is_multiple_of(3) {
            let f = &self.focus;
            // Paused: tried each time, edits waiting or not, as fixing file
            // permissions need not change the modification time.
            let paused = f.tasks_revision == files::Revision::Unreadable;
            let tasks_changed = f.tasks_dirty.is_none()
                && files::modified(&f.dir, files::TASKS_FILE) != f.tasks_seen;
            if paused {
                self.resume_tasks();
            } else if tasks_changed {
                self.reload_tasks_preserving_selection();
            }
        }
        // The notes too, unless a folder is being renamed or a row carried.
        let f = &self.focus;
        if self.ticks.is_multiple_of(3) && f.renaming_folder.is_none() && f.note_drag.is_none() {
            // `count_md` counts `Tasks.md` only when it's a plain file.
            let tasks_file =
                std::fs::symlink_metadata(f.dir.join(files::TASKS_FILE)).is_ok_and(|m| m.is_file());
            let notes_changed =
                f.notes.iter().any(|n| {
                    n.modified.is_some() && files::modified(&f.dir, &n.file()) != n.modified
                }) || files::count_md(&f.dir)
                    != f.notes.iter().filter(|n| n.modified.is_some()).count()
                        + usize::from(tasks_file);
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
        self.share_unsaved();
        alert_cmd
    }

    /// Task editing paused: once `Tasks.md` reads again, it loads and editing
    /// resumes (the pause notice goes). Edits still waiting go to a conflict
    /// copy first, as the file may have changed meanwhile.
    fn resume_tasks(&mut self) {
        if self.focus.tasks_dirty.is_some() {
            if !tasks_readable(&self.focus.dir) {
                return;
            }
            if self.write_tasks().is_err() {
                return;
            }
        }
        // Still unreadable, `load_tasks` keeps the pause.
        self.reload_tasks_preserving_selection();
    }

    /// Markdown rows have no permanent ids. Match each old row once, including
    /// the list, and restore the timer and editor by id instead of by title.
    pub(in crate::app) fn reload_tasks_preserving_selection(&mut self) {
        let f = &self.focus;
        let mut old = f.tasks.clone();
        let mut next = f.next_id;
        let attached = f.attached;
        let editing = f.task_editor.as_ref().map(|d| (d.id, d.title_was.clone()));
        let conflict = f.tasks_conflict_copy.is_some();
        self.load_tasks();
        let f = &mut self.focus;
        if f.tasks_revision == files::Revision::Unreadable {
            return;
        }
        let mut ids = HashMap::new();
        for t in &mut f.tasks {
            let read = t.id;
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
            ids.insert(read, t.id);
        }
        f.own_text
            .renumber(|id| ids.get(&id).copied().unwrap_or(id));
        f.unsaved_time
            .retain(|id, _| f.tasks.iter().any(|t| t.id == *id));
        f.next_id = next;
        f.attached = attached.filter(|&id| f.task(id).is_some_and(|t| t.section != Section::Done));
        f.task_editor = editing.and_then(|(id, title_was)| {
            let draft = TaskDraft::from_task(f.task(id)?);
            Some(TaskDraft { title_was, ..draft })
        });
        // An open popup loses its edits here: it says where they went.
        if let Some(draft) = f.task_editor.as_mut().filter(|_| conflict) {
            draft.error = f.error.clone();
        }
    }

    /// Whether Focus moves on screen (a slide, or the timer running while
    /// Focus or Home is open).
    pub(in crate::app) fn focus_animating(&self) -> bool {
        let f = &self.focus;
        if self.calm() {
            // Reduce motion: only what keeps time. A lifted note needs
            // frames to open the folder it's held over.
            return f
                .saved_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(1200))
                || (self.tab == sauron::cli::Tab::Notes
                    && f.note_drag.as_ref().is_some_and(|d| d.lifted.is_some()))
                || (self.tab == sauron::cli::Tab::Notes && f.graph && self.graph_animating());
        }
        f.part_at.elapsed() < Duration::from_millis(340)
            || f.pane_at.elapsed() < Duration::from_millis(300)
            || f.inspector_at.elapsed() < Duration::from_millis(300)
            || f.moved
                .values()
                .any(|t| t.elapsed() < Duration::from_millis(400))
            || (self.tab == sauron::cli::Tab::Focus
                && f.board_light.is_some_and(|s| !s.over(Instant::now())))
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
        let mut cache = f.graph_cache.borrow_mut();
        let mut gliding = cache.refresh(&f.notes, active, f.graph_local);
        // Reduce motion: nodes land in place.
        if self.calm() {
            cache.settle();
            gliding = false;
        }
        gliding || f.graph_hover_at.elapsed().as_secs_f32() < crate::app::focus_graph::HOVER_SECS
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
        let cmd = self.focus_msg(msg);
        if let Some(why) = self.focus.name_refused.take() {
            self.focus.error = why;
        }
        self.share_unsaved();
        cmd
    }

    fn focus_msg(&mut self, msg: FocusMsg) -> Cmd<Msg> {
        self.ensure_focus_loaded();
        // Paused, nothing changes the tasks: it couldn't be saved. The
        // palette, Home and an open task popup can still send these.
        if self.tasks_paused() && changes_tasks(&msg) {
            return Cmd::none();
        }
        match msg {
            FocusMsg::Part(p) => {
                let f = &mut self.focus;
                slide_part(f, p);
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
            // The timer, the task board and the notes each have their own file.
            FocusMsg::Toggle
            | FocusMsg::Reset
            | FocusMsg::Mode(_)
            | FocusMsg::Sprint(_)
            | FocusMsg::SprintCustomToggle
            | FocusMsg::SprintDraft(_)
            | FocusMsg::SprintApply
            | FocusMsg::PomoWorkDraft(_)
            | FocusMsg::PomoBreakDraft(_)
            | FocusMsg::PomoStep { .. }
            | FocusMsg::PomoApply
            | FocusMsg::Attach(_)
            | FocusMsg::Detach
            | FocusMsg::TaskPicker(_) => return self.focus_timer_msg(msg),
            FocusMsg::CardPress(_)
            | FocusMsg::CardMove(_)
            | FocusMsg::CardOverColumn(_)
            | FocusMsg::CardOver(_)
            | FocusMsg::CardLeave(_)
            | FocusMsg::CardRelease
            | FocusMsg::List(_)
            | FocusMsg::StartAddList(_)
            | FocusMsg::ListDraft(_)
            | FocusMsg::AddList
            | FocusMsg::RemoveList(_)
            | FocusMsg::Tick(_)
            | FocusMsg::Move(..)
            | FocusMsg::StepDone(_)
            | FocusMsg::StepToggle(..)
            | FocusMsg::ClearDone
            | FocusMsg::NewTask(_)
            | FocusMsg::AddTask
            | FocusMsg::CreateTask(_)
            | FocusMsg::FinishInlineTitle
            | FocusMsg::CancelInlineTitle
            | FocusMsg::EditTask(_)
            | FocusMsg::CloseTaskEditor
            | FocusMsg::TaskTitle(_)
            | FocusMsg::TaskDescription(_)
            | FocusMsg::TaskDescAction(_)
            | FocusMsg::SaveTaskPopup
            | FocusMsg::TaskList(_)
            | FocusMsg::TaskNewListToggle(_)
            | FocusMsg::TaskNewList(_)
            | FocusMsg::TaskApplyNewList
            | FocusMsg::TaskDate(_)
            | FocusMsg::TaskCalendarNav(_)
            | FocusMsg::TaskStepToggle(_)
            | FocusMsg::TaskStepText(..)
            | FocusMsg::TaskStepMove(..)
            | FocusMsg::TaskStepRemove(_)
            | FocusMsg::TaskNewStep(_)
            | FocusMsg::TaskAddStep
            | FocusMsg::TaskDelete => return self.focus_task_msg(msg),
            _ => return self.focus_note_msg(msg),
        }
        Cmd::none()
    }
}

/// The longest edits wait to be saved while typing goes on.
const SAVE_AT_LEAST_EVERY: Duration = Duration::from_secs(5);

/// What `Tasks.md` is to hold now.
fn tasks_text(f: &FocusUi) -> String {
    files::format_tasks_doc(&TasksDoc {
        tasks: f.tasks.clone(),
        lists: f.custom_lists.clone(),
        archive: f.archive.clone(),
        own: f.own_text.clone(),
    })
}

/// The start of the notice shown while `Tasks.md` can't be read.
const TASKS_READ_ERROR: &str = "Couldn't read Tasks.md:";

/// What the task popup says while task editing is paused.
pub(in crate::app) const TASKS_PAUSED: &str =
    "Task editing is paused: Tasks.md can't be read. Make it a readable UTF-8 file again to resume.";

/// Whether `Tasks.md` can be read now (a missing one can be made).
fn tasks_readable(dir: &std::path::Path) -> bool {
    match files::read_text(&dir.join(files::TASKS_FILE)) {
        Ok(_) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Whether `msg` changes the tasks, so it waits while editing is paused.
/// Picking, dragging (until the drop), drafts and the timer don't.
fn changes_tasks(msg: &FocusMsg) -> bool {
    match msg {
        FocusMsg::TaskDescAction(action) => action.is_edit(),
        FocusMsg::AddList
        | FocusMsg::RemoveList(_)
        | FocusMsg::Tick(_)
        | FocusMsg::Move(..)
        | FocusMsg::StepDone(_)
        | FocusMsg::StepToggle(..)
        | FocusMsg::ClearDone
        | FocusMsg::AddTask
        | FocusMsg::CreateTask(_)
        | FocusMsg::FinishInlineTitle
        | FocusMsg::TaskTitle(_)
        | FocusMsg::TaskDescription(_)
        | FocusMsg::TaskList(_)
        | FocusMsg::TaskApplyNewList
        | FocusMsg::TaskDate(_)
        | FocusMsg::TaskStepToggle(_)
        | FocusMsg::TaskStepText(..)
        | FocusMsg::TaskStepMove(..)
        | FocusMsg::TaskStepRemove(_)
        | FocusMsg::TaskNewStep(_)
        | FocusMsg::TaskAddStep
        | FocusMsg::TaskDelete => true,
        _ => false,
    }
}

fn read_only_note_error(n: &Note) -> String {
    format!(
        "{} is read-only because it could not be read as UTF-8 text (or is over 4 MiB).",
        n.file()
    )
}

/// Shows `p` (Tasks or Notes), sliding from the part shown before. Showing
/// the part already shown changes nothing.
fn slide_part(f: &mut FocusUi, p: Part) {
    if f.part != p {
        f.part_from = f.part;
        f.part = p;
        f.part_at = Instant::now();
    }
}

/// Edits in a note that aren't on disk yet.
fn note_unsaved(n: &Note) -> bool {
    !n.read_only
        && n.revision != files::Revision::of(&n.text)
        && !(n.revision == files::Revision::Missing && n.text.is_empty())
}

/// Where edits went when `file` changed in another app meanwhile.
fn conflict_notice(file: &str, copy: &str) -> String {
    format!(
        "{file} was changed in another app, so Sauron loaded that version. {}",
        edits_saved_in(copy)
    )
}

/// Names the conflict copy that holds the edits.
pub(in crate::app) fn edits_saved_in(copy: &str) -> String {
    format!("Your edits are saved in {copy}.")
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
