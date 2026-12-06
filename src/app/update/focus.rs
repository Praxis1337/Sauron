//! Focus & Flow: the timer, tasks, notes, and the Obsidian vault.
//!
//! Tasks and notes are Markdown files in the Focus folder (see
//! [`sauron::focus`]). Edits are saved a moment after typing stops, and
//! files changed elsewhere (in Obsidian) are read again when nothing here is
//! waiting to be saved.

use crate::app::{
    focus::{Mode, Pane, Part, TaskDraft, TaskDrag, TimerEvent, ROUNDS, SPRINT_PRESETS},
    notify, App, Msg,
};
use iced::{widget::text_editor, Task as Cmd};
use sauron::focus::{self as files, Note, Section, Task, TasksDoc};
use std::time::{Duration, Instant};

/// What the Focus page asks for.
#[derive(Debug, Clone)]
pub enum FocusMsg {
    /// The page: Tasks or Notes.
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
        let text = std::fs::read_to_string(dir.join(files::TASKS_FILE)).unwrap_or_default();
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
        f.tasks_seen = files::modified(&dir, files::TASKS_FILE);
        match files::load_notes(&dir) {
            Ok(notes) => f.notes = notes,
            Err(e) => {
                f.error = format!("Couldn't read {}: {e}", dir.display());
                f.notes = Vec::new();
            }
        }
        f.note = f.note.min(f.notes.len().saturating_sub(1));
        f.open_note(f.note);
        if f.attached.is_some_and(|id| f.task(id).is_none()) {
            f.attached = None;
        }
    }

    fn focus_save_tasks(&mut self) {
        let f = &mut self.focus;
        f.tasks_dirty = None;
        let doc = TasksDoc {
            tasks: f.tasks.clone(),
            lists: f.custom_lists.clone(),
            archive: f.archive.clone(),
        };
        match files::write(&f.dir, files::TASKS_FILE, &files::format_tasks_doc(&doc)) {
            Ok(m) => {
                f.tasks_seen = m;
                f.saved_at = Some(Instant::now());
            }
            Err(e) => f.error = format!("Couldn't save your tasks: {e}"),
        }
    }

    fn focus_save_notes(&mut self) {
        let f = &mut self.focus;
        f.notes_dirty = None;
        let mut err: Option<String> = None;
        for n in f.notes.iter_mut() {
            if n.read_only {
                if !n.text.is_empty() {
                    err = Some(read_only_note_error(n));
                }
                continue;
            }
            let on_disk = std::fs::read_to_string(f.dir.join(n.file())).ok();
            if on_disk.as_deref() == Some(n.text.as_str()) {
                continue;
            }
            // A new note with nothing in it yet needn't be a file.
            if on_disk.is_none() && n.text.is_empty() {
                continue;
            }
            match files::write(&f.dir, &n.file(), &n.text) {
                Ok(m) => n.modified = m,
                Err(e) => err = Some(format!("Couldn't save {}: {e}", n.file())),
            }
        }
        match err {
            Some(msg) => f.error = msg,
            None => f.saved_at = Some(Instant::now()),
        }
    }

    /// Writes Focus edits still waiting out their 700 ms pause, so quitting
    /// or restarting right after typing loses nothing.
    pub(in crate::app) fn focus_flush_now(&mut self) {
        if !self.focus.loaded {
            return;
        }
        self.flush_pending_subtask();
        if self.focus.tasks_dirty.is_some() {
            self.focus_save_tasks();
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
                        t.spent += worked.round() as u64;
                        // Save the time spent once a minute, not every second.
                        if t.spent / 60 != before {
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
            self.focus_save_tasks();
        }
        if settled(self.focus.notes_dirty) {
            self.focus_save_notes();
        }
        // Changed in Obsidian (or elsewhere)? Read again, unless something
        // here waits to be saved.
        let f = &self.focus;
        if self.ticks.is_multiple_of(3) && f.tasks_dirty.is_none() && f.notes_dirty.is_none() {
            let tasks_changed = files::modified(&f.dir, files::TASKS_FILE) != f.tasks_seen;
            let notes_changed =
                f.notes.iter().any(|n| {
                    n.modified.is_some() && files::modified(&f.dir, &n.file()) != n.modified
                }) || std::fs::read_dir(&f.dir)
                    .map(|d| {
                        d.filter_map(Result::ok)
                            .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
                            .count()
                    })
                    .unwrap_or(0)
                    != f.notes.iter().filter(|n| n.modified.is_some()).count()
                        + usize::from(f.tasks_seen.is_some());
            if tasks_changed || notes_changed {
                // Keep what's open, by name.
                let open = f.notes.get(f.note).map(|n| n.name.clone());
                let mut ids: Vec<(String, u64)> =
                    f.tasks.iter().map(|t| (t.title.clone(), t.id)).collect();
                let attached = f.attached_task().map(|t| t.title.clone());
                let editing = f
                    .task_editor
                    .as_ref()
                    .and_then(|d| f.task(d.id))
                    .map(|t| t.title.clone());
                self.focus_load();
                let f = &mut self.focus;
                // Same titles keep their ids (and the timer stays attached).
                let mut next = f
                    .next_id
                    .max(ids.iter().map(|(_, i)| i + 1).max().unwrap_or(0));
                // Each old id goes to one task only: two tasks with the same
                // title must not end up sharing one.
                for t in f.tasks.iter_mut() {
                    match ids.iter().position(|(title, _)| *title == t.title) {
                        Some(i) => t.id = ids.remove(i).1,
                        None => {
                            t.id = next;
                            next += 1;
                        }
                    }
                }
                f.next_id = next;
                f.attached =
                    attached.and_then(|a| f.tasks.iter().find(|t| t.title == a).map(|t| t.id));
                if let Some(title) = editing {
                    f.task_editor = f
                        .tasks
                        .iter()
                        .find(|t| t.title == title)
                        .map(TaskDraft::from_task);
                }
                if let Some(i) = open.and_then(|n| f.notes.iter().position(|x| x.name == n)) {
                    f.note = i;
                    f.editor = text_editor::Content::with_text(&f.notes[i].text);
                }
            }
        }
        alert_cmd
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
            FocusMsg::NoteQuery(q) => self.focus.note_query = q,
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
                    return self.handle_focus(FocusMsg::EditTask(d.id));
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
                // "#tag" words put it in a list, as in Tasks.md.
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
            FocusMsg::Note(i) => {
                let f = &mut self.focus;
                if i < f.notes.len() {
                    f.note = i;
                    f.editor = text_editor::Content::with_text(&f.notes[i].text);
                    f.name_draft = f.notes[i].name.clone();
                    f.delete_armed = None;
                    if f.notes[i].read_only {
                        f.error = read_only_note_error(&f.notes[i]);
                    } else {
                        f.error.clear();
                    }
                }
            }
            FocusMsg::NewNote => {
                let f = &mut self.focus;
                let name = files::new_note_name(&f.notes);
                // Newest first: it goes on top.
                f.notes.insert(
                    0,
                    Note {
                        name: name.clone(),
                        text: String::new(),
                        modified: None,
                        read_only: false,
                    },
                );
                f.note = 0;
                f.read = false;
                f.editor = text_editor::Content::new();
                f.name_draft = name;
                f.delete_armed = None;
                f.notes_dirty = Some(Instant::now());
                // Straight into naming it.
                return iced::widget::operation::focus(NAME_FIELD);
            }
            FocusMsg::Name(s) => {
                self.focus.name_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::Rename => return self.focus_rename(),
            FocusMsg::Delete => self.focus_delete(),
            FocusMsg::Edit(a) => {
                let f = &mut self.focus;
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
            FocusMsg::Read(r) => self.focus.read = r,
            FocusMsg::OpenLink(name) => {
                // `[[Ideas#Step 1|see]]` opens Ideas.
                let name = files::link_target(&name).to_string();
                // `[[Tasks]]` means the task list, never a note over Tasks.md.
                if name.eq_ignore_ascii_case(files::TASKS_FILE.trim_end_matches(".md")) {
                    let f = &mut self.focus;
                    if f.part != Part::Tasks {
                        f.part_from = f.part;
                        f.part = Part::Tasks;
                        f.part_at = Instant::now();
                    }
                    return Cmd::none();
                }
                // Links only show on Notes, but be sure that's open.
                if self.focus.part != Part::Notes {
                    let f = &mut self.focus;
                    f.part_from = f.part;
                    f.part = Part::Notes;
                    f.part_at = Instant::now();
                    f.read = true;
                }
                let f = &mut self.focus;
                f.delete_armed = None;
                match f
                    .notes
                    .iter()
                    .position(|n| n.name.eq_ignore_ascii_case(&name))
                {
                    Some(i) => {
                        f.note = i;
                        f.editor = text_editor::Content::with_text(&f.notes[i].text);
                        f.name_draft = f.notes[i].name.clone();
                        if f.notes[i].read_only {
                            f.error = read_only_note_error(&f.notes[i]);
                        } else {
                            f.error.clear();
                        }
                    }
                    // A link to a note that doesn't exist yet makes it, as
                    // Obsidian does, when the name can be a note's.
                    None if files::name_problem(&name, &f.notes, None).is_some() => {
                        f.error = format!(
                            "[[{name}]] can't be a note: {}",
                            files::name_problem(&name, &f.notes, None).unwrap_or_default()
                        );
                    }
                    None => {
                        f.name_draft = name.clone();
                        f.notes.insert(
                            0,
                            Note {
                                name: name.clone(),
                                text: format!("# {name}\n\n"),
                                modified: None,
                                read_only: false,
                            },
                        );
                        f.note = 0;
                        f.editor = text_editor::Content::with_text(&f.notes[0].text);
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
        "{} is read-only because it could not be read as UTF-8 text.",
        n.file()
    )
}

/// The note name field, so New note can put the cursor in it.
pub(in crate::app) const NAME_FIELD: &str = "focus-note-name";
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
        let Some(old) = self.focus.notes.get(i).map(|n| n.name.clone()) else {
            return Cmd::none();
        };
        let new = self.focus.name_draft.trim().to_string();
        if new == old {
            return Cmd::none();
        }
        if let Some(why) = files::name_problem(&new, &self.focus.notes, Some(&old)) {
            self.focus.error = why.into();
            return Cmd::none();
        }
        // Save everything first, so the file on disk is the latest.
        self.focus_save_notes();
        let f = &mut self.focus;
        if let Err(e) = files::rename(&f.dir, &old, &new) {
            f.error = format!("Couldn't rename the note: {e}");
            return Cmd::none();
        }
        f.notes[i].name = new.clone();
        f.notes[i].modified = files::modified(&f.dir, &f.notes[i].file());
        for n in f.notes.iter_mut() {
            if n.read_only {
                continue;
            }
            let updated = files::rename_links(&n.text, &old, &new);
            if updated != n.text {
                n.text = updated;
            }
        }
        f.editor = text_editor::Content::with_text(&f.notes[i].text);
        f.name_draft = new;
        f.error.clear();
        self.focus_save_notes();
        Cmd::none()
    }

    /// Deletes the open note on the second press: the file goes to the
    /// folder's `.trash`, where it can still be found.
    fn focus_delete(&mut self) {
        let f = &mut self.focus;
        let i = f.note;
        if f.notes.get(i).is_none() {
            return;
        }
        let armed = f
            .delete_armed
            .is_some_and(|(j, at)| j == i && at.elapsed() < Duration::from_secs(4));
        if !armed {
            f.delete_armed = Some((i, Instant::now()));
            return;
        }
        f.delete_armed = None;
        let name = f.notes[i].name.clone();
        if let Err(e) = files::trash(&f.dir, &name) {
            f.error = format!("Couldn't delete the note: {e}");
            return;
        }
        f.notes.remove(i);
        f.note = i.min(f.notes.len().saturating_sub(1));
        f.open_note(f.note);
        f.saved_at = Some(Instant::now());
    }
}

/// The task a fresh Focus page starts with, so it isn't empty.
pub(in crate::app) fn welcome_task() -> Task {
    Task {
        id: 0,
        title: "Try Focus: attach the timer to a task".into(),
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
