//! Focus & Flow's on-screen state: the timer, the tasks and notes loaded
//! from the Focus folder, and what's open.
//!
//! The files themselves (Markdown, Obsidian-friendly) are handled in
//! [`sauron::focus`]; the messages in `app::update::focus`.

use iced::widget::text_editor;
use sauron::{
    config::Config,
    focus::{
        clamp_pomo_break_min, clamp_pomo_work_min, clamp_sprint_min, Note, Section, Task,
        DEFAULT_LISTS, DEFAULT_POMO_BREAK_MIN, DEFAULT_POMO_WORK_MIN, DEFAULT_SPRINT_MIN,
    },
};
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

/// The two pages, switched in the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Part {
    #[default]
    Tasks,
    Notes,
}

#[allow(dead_code)]
impl Part {
    pub const ALL: [Part; 2] = [Part::Tasks, Part::Notes];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        match self {
            Part::Tasks => "Tasks",
            Part::Notes => "Notes",
        }
    }
}

/// The inspector's tabs, under its small timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pane {
    #[default]
    Timer,
    /// The selected task, to read and change.
    Task,
}

impl Pane {
    pub const ALL: [Pane; 2] = [Pane::Timer, Pane::Task];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        match self {
            Pane::Timer => "Timer",
            Pane::Task => "Task",
        }
    }
}

/// How the timer counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Counts up, no end: open-ended deep work.
    Flow,
    /// One countdown.
    #[default]
    Sprint,
    /// Work and break rounds.
    Pomodoro,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Flow, Mode::Sprint, Mode::Pomodoro];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Flow => "Flow",
            Mode::Sprint => "Sprint",
            Mode::Pomodoro => "Pomodoro",
        }
    }
}

/// Default Pomodoro rounds in one set.
pub const ROUNDS: u8 = 4;

/// Preset Sprint buttons shown on the Timer tab.
pub const SPRINT_PRESETS: [u32; 4] = [25, 45, 60, 90];

/// Something the timer just finished, so the app can notify and play a chime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerEvent {
    SprintFinished,
    BreakStarted { break_min: u32, round: u8 },
    BreakEnded { round: u8 },
    PomodoroFinished,
}

/// The focus timer. Pure: it moves only when told how much time passed.
#[derive(Debug, Clone, PartialEq)]
pub struct Timer {
    pub mode: Mode,
    pub running: bool,
    /// Seconds into the current countdown (or counted up, in Flow).
    pub elapsed: f64,
    /// Seconds put on this countdown since it began.
    pub extra: f64,
    /// A sprint's length, in minutes.
    pub sprint_min: u32,
    /// Pomodoro work and break lengths, in minutes.
    pub work_min: u32,
    pub break_min: u32,
    /// Pomodoro: in a work round (else a break), and which round.
    pub work: bool,
    pub round: u8,
    /// A countdown just ended (the ring says "Done").
    pub finished: bool,
}

impl Default for Timer {
    fn default() -> Self {
        Self {
            mode: Mode::Sprint,
            running: false,
            elapsed: 0.,
            extra: 0.,
            sprint_min: DEFAULT_SPRINT_MIN,
            work_min: DEFAULT_POMO_WORK_MIN,
            break_min: DEFAULT_POMO_BREAK_MIN,
            work: true,
            round: 1,
            finished: false,
        }
    }
}

impl Timer {
    /// The current countdown's length in seconds (`None` in Flow).
    pub fn length(&self) -> Option<f64> {
        match self.mode {
            Mode::Flow => None,
            Mode::Sprint => Some(clamp_sprint_min(self.sprint_min) as f64 * 60.),
            Mode::Pomodoro => Some(
                if self.work {
                    clamp_pomo_work_min(self.work_min)
                } else {
                    clamp_pomo_break_min(self.break_min)
                } as f64
                    * 60.,
            ),
        }
    }

    /// Whether a session counts, or is paused part of the way: it's kept
    /// nowhere but here.
    pub fn under_way(&self) -> bool {
        self.running || !self.finished && (self.elapsed != 0. || !self.work || self.round > 1)
    }

    /// What the clock shows: time left, or time counted up in Flow.
    pub fn shown(&self) -> u64 {
        match self.length() {
            Some(l) => (l - self.elapsed).max(0.).ceil() as u64,
            None => self.elapsed as u64,
        }
    }

    /// How far round the ring is (Flow: through the hour).
    pub fn progress(&self) -> f32 {
        match self.length() {
            Some(l) => (self.elapsed / l).clamp(0., 1.) as f32,
            None => ((self.elapsed % 3600.) / 3600.) as f32,
        }
    }

    /// Puts `secs` more on the countdown (nothing in Flow, which counts up).
    pub fn more(&mut self, secs: f64) {
        if self.length().is_some() {
            self.elapsed -= secs;
            self.extra += secs;
        }
    }

    /// How long this countdown (or Flow) has run, in seconds, whatever was
    /// put on it meanwhile.
    pub fn worked(&self) -> f64 {
        self.elapsed + self.extra
    }

    /// How long this countdown is in all, in minutes, with what was put on
    /// it (0 in Flow).
    pub fn planned_min(&self) -> u32 {
        self.length()
            .map_or(0, |l| ((l + self.extra) / 60.).round() as u32)
    }

    /// Lets `secs` pass. Returns the seconds of work done (for the attached
    /// task) and any phase transitions (nothing in Flow mode).
    pub fn advance_events(&mut self, secs: f64) -> (f64, Vec<TimerEvent>) {
        if !self.running || secs <= 0. {
            return (0., Vec::new());
        }
        let mut worked = 0.;
        let mut events = Vec::new();
        let mut left = secs;
        while left > 0. {
            let Some(len) = self.length() else {
                self.elapsed += left;
                worked += left;
                break;
            };
            let step = left.min(len - self.elapsed);
            self.elapsed += step;
            if self.mode != Mode::Pomodoro || self.work {
                worked += step;
            }
            left -= step;
            if self.elapsed >= len {
                self.extra = 0.;
                match self.mode {
                    Mode::Sprint => {
                        self.running = false;
                        self.finished = true;
                        events.push(TimerEvent::SprintFinished);
                        break;
                    }
                    Mode::Pomodoro => {
                        self.elapsed = 0.;
                        if self.work {
                            self.work = false;
                            events.push(TimerEvent::BreakStarted {
                                break_min: clamp_pomo_break_min(self.break_min),
                                round: self.round,
                            });
                        } else if self.round >= ROUNDS {
                            // A full set: stop, ready for the next.
                            self.work = true;
                            self.round = 1;
                            self.running = false;
                            self.finished = true;
                            events.push(TimerEvent::PomodoroFinished);
                            break;
                        } else {
                            self.work = true;
                            self.round += 1;
                            events.push(TimerEvent::BreakEnded { round: self.round });
                        }
                    }
                    Mode::Flow => unreachable!(),
                }
            }
        }
        (worked, events)
    }

    /// Lets `secs` pass. Returns the seconds of work done (for the attached
    /// task): none while paused or on a break.
    #[cfg(test)]
    pub fn advance(&mut self, secs: f64) -> f64 {
        self.advance_events(secs).0
    }

    pub fn reset(&mut self) {
        *self = Self {
            mode: self.mode,
            sprint_min: self.sprint_min,
            work_min: self.work_min,
            break_min: self.break_min,
            ..Self::default()
        };
    }
}

/// A task card pressed on the Tasks page, and carried once the mouse moves.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskDrag {
    pub id: u64,
    /// Where the mouse first moved after the press, and where it is now
    /// (in the page's own coordinates).
    pub start: Option<iced::Point>,
    pub at: iced::Point,
    /// Moved far enough to be a drag rather than a click.
    pub lifted: bool,
    /// The column under the mouse, and the card it's over (the drop goes
    /// just before that card).
    pub section: Option<Section>,
    pub over: Option<u64>,
}

impl TaskDrag {
    /// How far the mouse moves before a press becomes a drag.
    pub const LIFT: f32 = 5.;
}

/// A note or folder pressed in the Notes list, and carried once the mouse moves.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteDrag {
    /// The note or folder, by path (indexes shift when notes are saved).
    pub path: String,
    /// Carrying a folder (`true`) rather than a note (`false`).
    pub is_folder: bool,
    /// Where the mouse first moved after the press, and where it is now
    /// (in the list's own coordinates).
    pub start: Option<iced::Point>,
    pub at: iced::Point,
    /// Moved far enough to be a drag rather than a click, and when.
    pub lifted: Option<Instant>,
    /// Where it would land: a folder, or `""` for the top level.
    pub over: Option<String>,
    /// When the pointer reached `over`, so a folded folder opens if held.
    pub over_at: Instant,
}

impl NoteDrag {
    /// How far the mouse moves before a press becomes a drag.
    pub const LIFT: f32 = 4.;
    /// How long to hold over a folded folder before it opens.
    pub const OPEN_AFTER: Duration = Duration::from_millis(600);
}

/// A note or folder just moved, kept so the move can be undone for a few seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteMoved {
    pub name: String,
    pub is_folder: bool,
    /// Where it is now, and the folder it came from (`""`: the top level).
    pub path: String,
    pub from: String,
    pub to: String,
    pub at: Instant,
}

impl NoteMoved {
    /// How long Undo stays.
    pub const SHOWN: Duration = Duration::from_secs(6);
}

/// What a right-click opened its menu on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteTarget {
    Note(String),
    Folder(String),
}

/// A press on a button that deletes only when it's pressed again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    /// The first one: now it asks.
    First,
    /// The second half of a double-click, before anyone could read what it
    /// asks: nothing happens.
    TooSoon,
    Yes,
}

/// What a press means now, for a button that has asked since `asked`.
pub fn again(asked: Option<Instant>) -> Again {
    match asked.map(|at| at.elapsed()) {
        Some(past) if past < Duration::from_millis(500) => Again::TooSoon,
        Some(past) if past < Duration::from_secs(4) => Again::Yes,
        _ => Again::First,
    }
}

/// The selected task, as the inspector's Task tab and detail popup edit it.
#[derive(Debug)]
pub struct TaskDraft {
    pub id: u64,
    pub title: String,
    /// The title when the editor opened (none for a new card): the task has
    /// it again while the field is empty.
    pub title_was: String,
    pub description: String,
    /// Multi-line editor buffer for the task description popup.
    pub desc_editor: iced::widget::text_editor::Content,
    pub list: Option<String>,
    /// Whether the inline "+ New" list input is open.
    pub adding_list: bool,
    /// Typing a new `#tag` list inside the editor.
    pub new_list: String,
    pub date: String,
    /// Displayed month in the task due-date calendar.
    pub cal_year: i32,
    pub cal_month: u32,
    pub steps: Vec<(String, bool)>,
    pub new_step: String,
    /// Delete was pressed once: press again within 4 s to delete.
    pub delete_armed: Option<Instant>,
    pub error: String,
    /// Whether any edit was made since opening the task detail popup.
    pub popup_dirty: bool,
}

impl TaskDraft {
    pub fn from_task(t: &Task) -> Self {
        use chrono::Datelike;
        let base = chrono::NaiveDate::parse_from_str(t.date.trim(), "%Y-%m-%d")
            .unwrap_or_else(|_| chrono::Local::now().date_naive());
        Self {
            id: t.id,
            title: t.title.clone(),
            title_was: t.title.clone(),
            description: t.description.clone(),
            desc_editor: iced::widget::text_editor::Content::with_text(&t.description),
            list: t.list.clone(),
            adding_list: false,
            new_list: String::new(),
            date: t.date.clone(),
            cal_year: base.year(),
            cal_month: base.month(),
            steps: t.steps.clone(),
            new_step: String::new(),
            delete_armed: None,
            error: String::new(),
            popup_dirty: false,
        }
    }
}

/// How long the Notes view switch (pill slide, view fade) takes.
pub const NOTE_MODE_SECS: f32 = 0.24;
/// How long a folder takes to fold or unfold.
pub const FOLD_SECS: f32 = 0.2;
/// How long the backlinks panel takes to slide open or shut.
pub const BACKLINKS_SECS: f32 = 0.22;
/// How long the new-folder input takes to grow in.
pub const FOLDER_INPUT_SECS: f32 = 0.18;
/// How long the New menu takes to drop in.
pub const MENU_SECS: f32 = 0.14;
/// How long a folder shakes when it refuses a drop.
pub const SHAKE_SECS: f32 = 0.36;

/// The notes that link to the open one, kept between redraws: worked out
/// again only when the open note, a note's path or a link changes.
#[derive(Debug, Default)]
pub struct Backlinks {
    key: Option<u64>,
    ids: Vec<usize>,
    /// How many times they were worked out (for tests).
    pub runs: u32,
}

impl Backlinks {
    /// The indices in `notes` of those that link to note `open`.
    pub fn refresh(&mut self, notes: &[Note], open: usize) -> Vec<usize> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        open.hash(&mut h);
        for n in notes {
            (&n.folder, &n.name, sauron::focus::links(&n.text)).hash(&mut h);
        }
        let key = Some(h.finish());
        if self.key != key {
            self.ids = notes.get(open).map_or_else(Vec::new, |n| {
                sauron::focus::backlink_notes(notes, &n.path())
            });
            self.key = key;
            self.runs += 1;
        }
        self.ids.clone()
    }
}

/// Focus & Flow's state.
pub struct FocusUi {
    pub part: Part,
    /// The page before, and when it changed: the toolbar's pill slides and
    /// the page rises in.
    pub part_from: Part,
    pub part_at: Instant,
    /// The inspector's tab, the one before, and when it changed (its
    /// underline slides).
    pub pane: Pane,
    pub pane_from: Pane,
    pub pane_at: Instant,
    /// The inspector is open (else a slim rail with the clock), and when
    /// that last changed, so it slides in.
    pub inspector: bool,
    /// It was opened by hand: it stays, even when the board needs its room.
    pub inspector_asked: bool,
    pub inspector_at: Instant,
    /// Filters the note list.
    pub note_query: String,
    /// Tasks shows only this list (its `#tag`).
    pub list: Option<String>,
    /// Custom empty lists saved in `Tasks.md`'s `<!-- lists: ... -->` comment.
    pub custom_lists: Vec<String>,
    /// Raw lines from `## Archive` in `Tasks.md`, preserved verbatim.
    pub archive: Vec<String>,
    /// The person's own text in `Tasks.md`, written back with the tasks.
    pub own_text: sauron::focus::OwnText,
    /// The folder the files are in, and whether they've been read.
    pub dir: PathBuf,
    pub loaded: bool,
    pub tasks: Vec<Task>,
    pub tasks_seen: Option<SystemTime>,
    pub tasks_revision: sauron::focus::Revision,
    /// Seconds since the last task checkpoint, indexed by task id.
    pub unsaved_time: HashMap<u64, u64>,
    pub tasks_dirty: Option<Instant>,
    /// Since when edits to the tasks, and to the notes, have waited: steady
    /// typing never pauses long enough to be saved otherwise.
    pub tasks_waiting: Option<Instant>,
    pub notes_waiting: Option<Instant>,
    /// What isn't saved yet, for a stop from outside.
    pub unsaved: super::update::focus::Unsaved,
    /// The conflict copy task edits went to while `Tasks.md` couldn't be
    /// read: the pause notice names it, and it's told again once the file
    /// loads (which replaces those edits on the board).
    pub tasks_conflict_copy: Option<String>,
    pub next_id: u64,
    /// When each task last moved between sections, so it slides in.
    pub moved: HashMap<u64, Instant>,
    /// Cards just ticked, still in their old column for a moment.
    pub leaving: Vec<Leaving>,
    /// The light over the board once nothing is left to do.
    pub board_light: Option<super::glow::Sweep>,
    pub new_task: String,
    /// Task card currently showing an inline title input right on the board.
    pub inline_editing: Option<u64>,
    /// A task card being pressed or carried.
    pub drag: Option<TaskDrag>,
    /// The selected task, shown in the inspector's Task tab.
    pub task_editor: Option<TaskDraft>,
    /// Clear done was pressed once: press again within 4 s to archive Done tasks.
    pub clear_done_armed: Option<Instant>,
    /// Inline "+ List" input in the toolbar.
    pub adding_list: bool,
    pub list_draft: String,
    /// Open task picker on the inspector's Timer tab.
    pub task_picker: bool,
    /// Custom Sprint length editor on the Timer tab.
    pub sprint_custom: bool,
    pub sprint_draft: String,
    /// Pomodoro work/break draft inputs on the Timer tab.
    pub pomo_work_draft: String,
    pub pomo_break_draft: String,
    pub notes: Vec<Note>,
    /// The open note (index into `notes`) and its editor.
    pub note: usize,
    pub editor: text_editor::Content,
    /// Notes changed but not saved yet: when, and which.
    pub notes_dirty: Option<Instant>,
    pub saved_at: Option<Instant>,
    /// Read view (links and tags shown) instead of editing.
    pub read: bool,
    /// The open note's name as typed, before it's renamed.
    pub name_draft: String,
    /// The graph shows in place of the note.
    pub graph: bool,
    /// Graph scope: true = local (open note + neighbors), false = full vault.
    pub graph_local: bool,
    /// Note hovered in the graph canvas.
    pub graph_hover: Option<usize>,
    /// The note hovered before, and when the hover changed: one fades out
    /// as the other lights up.
    pub graph_hover_prev: Option<usize>,
    pub graph_hover_at: Instant,
    /// The graph's layout, kept between redraws (worked out from `view`,
    /// which only reads the app, hence the cell).
    pub graph_cache: std::cell::RefCell<super::focus_graph::GraphCache>,
    /// Show the clickable backlinks panel under the note, and when that
    /// last changed (it slides open and shut).
    pub backlinks_open: bool,
    pub backlinks_at: Instant,
    pub backlinks: std::cell::RefCell<Backlinks>,
    /// The Notes view before (0 Edit, 1 Read, 2 Graph) and when it changed:
    /// the switch's pill slides and the new view fades in.
    pub mode_from: usize,
    pub mode_at: Instant,
    /// When each folder was last folded or unfolded, so it animates.
    pub fold_at: HashMap<String, Instant>,
    /// When the "+ Folder" input last opened, so it grows in.
    pub folder_input_at: Instant,
    /// Heading jumped to from the palette (highlighted in Read view).
    pub highlight_heading: Option<String>,
    /// Inline new-folder input in the notes list, and the folder it goes in.
    pub adding_folder: bool,
    pub folder_draft: String,
    pub folder_parent: String,
    /// Folders on disk, empty ones included (others come from their notes).
    pub disk_folders: Vec<String>,
    /// The trash shows in place of the note, and what's in it.
    pub trash_open: bool,
    pub trash: Vec<sauron::focus::Trashed>,
    /// "Delete for good" (a trashed file) or Empty (`""`) pressed once:
    /// press again soon to do it.
    pub trash_armed: Option<(String, Instant)>,
    /// A note being carried in the notes list, to drop on a folder.
    pub note_drag: Option<NoteDrag>,
    /// The last move, for its Undo.
    pub note_moved: Option<NoteMoved>,
    /// The New menu is open, and when it last opened or closed.
    pub new_menu: bool,
    pub new_menu_at: Instant,
    /// The folder under the pointer, which shows its own +.
    pub hover_folder: Option<String>,
    /// The open note is being named right in the list (just made), and the
    /// name as typed.
    pub naming: bool,
    pub naming_draft: String,
    /// Why a typed name wasn't taken, told once what ended the naming is
    /// done.
    pub name_refused: Option<String>,
    /// When closing Sauron was held back for words that couldn't be saved.
    pub quit_asked: Option<Instant>,
    /// A folder currently being renamed right in the list (its full path), and
    /// the new leaf name as typed.
    pub renaming_folder: Option<String>,
    pub folder_rename_draft: String,
    /// A right-click menu: on what, and whether its Move to list is open.
    pub context: Option<(NoteTarget, bool)>,
    /// A folder that refused a drop (a note there has that name): it shakes.
    pub refused: Option<(String, Instant)>,
    /// Folders folded in the notes list.
    pub folded_folders: std::collections::HashSet<String>,
    /// Delete was pressed once on this note: press again (soon) to delete.
    pub delete_armed: Option<(usize, Instant)>,
    pub timer: Timer,
    pub last_tick: Option<Instant>,
    pub attached: Option<u64>,
    pub error: String,
}

/// A card that was just ticked. Its task is under Done already; the card
/// stays where it was while its checkbox glows and its words fade.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaving {
    pub id: u64,
    pub from: Section,
    /// The tasks above it in its column, the nearest first.
    pub above: Vec<u64>,
    pub at: Instant,
}

impl Leaving {
    pub const HOLD: std::time::Duration = std::time::Duration::from_millis(600);

    /// How far it is through its hold, 0 to 1.
    pub fn part(&self) -> f32 {
        (self.at.elapsed().as_secs_f32() / Self::HOLD.as_secs_f32()).min(1.)
    }
}

impl FocusUi {
    /// The ticked card still in its old column, while it's there.
    pub fn leaving(&self, id: u64) -> Option<&Leaving> {
        self.leaving
            .iter()
            .find(|l| l.id == id && l.at.elapsed() < Leaving::HOLD)
    }

    /// The board's column as shown: with the cards that are leaving it, and
    /// without those not here yet.
    pub fn column(&self, section: Section) -> Vec<&Task> {
        let leaves = |t: &Task| {
            (t.section == Section::Done)
                .then(|| self.leaving(t.id))
                .flatten()
        };
        let mut shown: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| t.section == section && leaves(t).is_none())
            .collect();
        let mut left: Vec<(&Leaving, &Task)> = self
            .tasks
            .iter()
            .filter_map(|t| Some((leaves(t)?, t)))
            .filter(|(l, _)| l.from == section)
            .collect();
        // From the top, so one goes under another that leaves too.
        left.sort_by_key(|(l, _)| (l.above.len(), l.at));
        for (l, t) in left {
            let place = |id: &u64| shown.iter().position(|s| s.id == *id);
            let at = l.above.iter().find_map(place).map_or(0, |i| i + 1);
            shown.insert(at, t);
        }
        shown
    }

    /// Whether anything is left to do: tasks with a title, but for the one a
    /// fresh board starts with.
    pub fn all_done(&self) -> bool {
        let example = super::update::focus::welcome_task().title;
        !self
            .tasks
            .iter()
            .any(|t| t.section != Section::Done && !t.title.trim().is_empty() && t.title != example)
    }

    /// No light moves any more, and each card is in its own column.
    pub fn settle_lights(&mut self) {
        self.leaving.clear();
        self.board_light = None;
    }
}

impl Default for FocusUi {
    fn default() -> Self {
        let then = Instant::now()
            .checked_sub(std::time::Duration::from_secs(5))
            .unwrap_or_else(Instant::now);
        Self {
            part: Part::Tasks,
            part_from: Part::Tasks,
            part_at: then,
            pane: Pane::Timer,
            pane_from: Pane::Timer,
            pane_at: then,
            inspector: true,
            inspector_asked: false,
            inspector_at: then,
            note_query: String::new(),
            list: None,
            custom_lists: Vec::new(),
            archive: Vec::new(),
            own_text: Default::default(),
            dir: PathBuf::new(),
            loaded: false,
            tasks: Vec::new(),
            tasks_seen: None,
            tasks_revision: Default::default(),
            unsaved_time: HashMap::new(),
            tasks_dirty: None,
            tasks_waiting: None,
            notes_waiting: None,
            unsaved: super::update::focus::Unsaved::for_app(),
            tasks_conflict_copy: None,
            next_id: 0,
            moved: HashMap::new(),
            leaving: Vec::new(),
            board_light: None,
            new_task: String::new(),
            inline_editing: None,
            drag: None,
            task_editor: None,
            clear_done_armed: None,
            adding_list: false,
            list_draft: String::new(),
            task_picker: false,
            sprint_custom: false,
            sprint_draft: DEFAULT_SPRINT_MIN.to_string(),
            pomo_work_draft: DEFAULT_POMO_WORK_MIN.to_string(),
            pomo_break_draft: DEFAULT_POMO_BREAK_MIN.to_string(),
            notes: Vec::new(),
            note: 0,
            editor: text_editor::Content::new(),
            notes_dirty: None,
            saved_at: None,
            read: false,
            name_draft: String::new(),
            delete_armed: None,
            folded_folders: std::collections::HashSet::new(),
            graph: false,
            graph_local: false,
            graph_hover: None,
            graph_hover_prev: None,
            graph_hover_at: then,
            graph_cache: Default::default(),
            backlinks_open: false,
            backlinks_at: then,
            backlinks: Default::default(),
            mode_from: 0,
            mode_at: then,
            fold_at: HashMap::new(),
            folder_input_at: then,
            highlight_heading: None,
            adding_folder: false,
            folder_draft: String::new(),
            folder_parent: String::new(),
            disk_folders: Vec::new(),
            trash_open: false,
            trash: Vec::new(),
            trash_armed: None,
            note_drag: None,
            note_moved: None,
            new_menu: false,
            new_menu_at: then,
            hover_folder: None,
            naming: false,
            naming_draft: String::new(),
            name_refused: None,
            quit_asked: None,
            renaming_folder: None,
            folder_rename_draft: String::new(),
            context: None,
            refused: None,
            timer: Timer::default(),
            last_tick: None,
            attached: None,
            error: String::new(),
        }
    }
}

impl std::fmt::Debug for FocusUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FocusUi")
            .field("part", &self.part)
            .field("tasks", &self.tasks.len())
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

impl FocusUi {
    /// Whether something typed waits to be entered: a task, or the name of
    /// a list, a folder or a note. (Everything else is saved as it's typed,
    /// or on the way out.)
    pub fn half_typed(&self) -> bool {
        let typed = |s: &str| !s.trim().is_empty();
        // A name field opens with the name as it is: only another counts.
        let new = |s: &str, was: &str| typed(s) && s.trim() != was;
        let leaf = |folder: &str| folder.rsplit('/').next().unwrap_or(folder).to_owned();
        typed(&self.new_task)
            || self.adding_list && typed(&self.list_draft)
            || self.adding_folder && typed(&self.folder_draft)
            || self
                .task_editor
                .as_ref()
                .is_some_and(|d| d.adding_list && typed(&d.new_list))
            || self
                .renaming_folder
                .as_deref()
                .is_some_and(|f| new(&self.folder_rename_draft, &leaf(f)))
            || self.notes.get(self.note).is_some_and(|n| {
                self.naming && new(&self.naming_draft, &n.name) || new(&self.name_draft, &n.path())
            })
    }

    /// After switching Edit, Read or Graph: remember where from, to slide.
    pub fn note_mode_moved(&mut self, before: usize) {
        if self.mode() != before {
            self.mode_from = before;
            self.mode_at = Instant::now();
        }
    }

    /// The Notes page's own motion: the view switch, folders folding,
    /// the backlinks panel, the new-folder input.
    pub fn notes_animating(&self) -> bool {
        let within = |t: Instant, secs: f32| t.elapsed().as_secs_f32() < secs;
        within(self.mode_at, NOTE_MODE_SECS)
            || within(self.backlinks_at, BACKLINKS_SECS)
            || within(self.folder_input_at, FOLDER_INPUT_SECS)
            || self.fold_at.values().any(|&t| within(t, FOLD_SECS))
            || within(self.new_menu_at, MENU_SECS)
            || self.note_drag.as_ref().is_some_and(|d| d.lifted.is_some())
            || self
                .refused
                .as_ref()
                .is_some_and(|(_, t)| within(*t, SHAKE_SECS))
    }

    /// Every folder in the notes list, empty ones included.
    pub fn folder_list(&self) -> Vec<String> {
        sauron::focus::all_folders(&self.notes, &self.disk_folders)
    }

    /// Which Notes view shows: 0 Edit, 1 Read, 2 Graph.
    pub fn mode(&self) -> usize {
        if self.graph {
            2
        } else if self.read {
            1
        } else {
            0
        }
    }

    /// Seeds timer lengths from saved `settings.ini`.
    pub fn from_config(cfg: &Config) -> Self {
        let sprint = clamp_sprint_min(cfg.focus_sprint_min);
        let work = clamp_pomo_work_min(cfg.focus_pomo_work_min);
        let brk = clamp_pomo_break_min(cfg.focus_pomo_break_min);
        Self {
            timer: Timer {
                sprint_min: sprint,
                work_min: work,
                break_min: brk,
                ..Timer::default()
            },
            sprint_custom: !SPRINT_PRESETS.contains(&sprint),
            sprint_draft: sprint.to_string(),
            pomo_work_draft: work.to_string(),
            pomo_break_draft: brk.to_string(),
            ..Self::default()
        }
    }

    /// Closes the field a folder is renamed in, if it's open.
    pub fn end_folder_rename(&mut self) {
        self.renaming_folder = None;
        self.folder_rename_draft.clear();
    }

    /// Shows note `i` in the editor (an empty editor when there are no
    /// notes).
    pub fn open_note(&mut self, i: usize) {
        let (text, name) = self
            .notes
            .get(i)
            .map(|n| (n.text.as_str(), n.path()))
            .unwrap_or(("", String::new()));
        self.editor = text_editor::Content::with_text(text);
        self.name_draft = name;
    }

    /// Takes a task off the board. The person's own text around it stays.
    pub fn remove_task(&mut self, id: u64) {
        self.own_text.leave(&self.tasks, id, false);
        self.tasks.retain(|t| t.id != id);
    }

    pub fn task(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    /// A new card with nothing but its title: Esc drops it. More was put in
    /// it, or it's gone: it doesn't.
    pub fn only_a_title(&self) -> bool {
        self.inline_editing
            .and_then(|id| self.task(id))
            .is_some_and(|t| t.description.is_empty() && t.steps.is_empty() && t.spent == 0)
    }

    pub fn now(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(|t| t.section == Section::Now)
    }

    /// Open tasks (Now first, then Next), for the Timer tab's task picker.
    pub fn open_tasks(&self) -> Vec<&Task> {
        let mut out: Vec<&Task> = self.now().collect();
        out.extend(self.tasks.iter().filter(|t| t.section == Section::Next));
        out
    }

    /// The task the timer runs for, if it's still open.
    pub fn attached_task(&self) -> Option<&Task> {
        self.attached
            .and_then(|id| self.task(id))
            .filter(|t| t.section != Section::Done)
    }

    /// The lists shown in the toolbar: the usual three, plus custom empty
    /// lists and any other tag used on a task, A–Z.
    pub fn lists(&self) -> Vec<String> {
        let mut out: Vec<String> = DEFAULT_LISTS.map(String::from).to_vec();
        let mut more: Vec<String> = self
            .custom_lists
            .iter()
            .cloned()
            .chain(self.tasks.iter().filter_map(|t| t.list.clone()))
            .filter(|l| !out.contains(l))
            .collect();
        more.sort();
        more.dedup();
        out.extend(more);
        out
    }

    /// Whether a list tag can be removed from the toolbar (a custom list with
    /// no active tasks in it).
    pub fn is_removable_empty_list(&self, tag: &str) -> bool {
        !DEFAULT_LISTS.contains(&tag)
            && self.custom_lists.iter().any(|l| l == tag)
            && !self.tasks.iter().any(|t| t.list.as_deref() == Some(tag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprint_counts_down_and_stops() {
        let mut t = Timer {
            running: true,
            ..Timer::default()
        };
        assert_eq!(t.shown(), 25 * 60);
        assert_eq!(t.advance(60.), 60.);
        assert_eq!(t.shown(), 24 * 60);
        assert_eq!(t.advance(3600.), 24. * 60.);
        assert!(!t.running && t.finished && t.shown() == 0);
        // Paused: nothing moves.
        assert_eq!(t.advance(10.), 0.);
    }

    #[test]
    fn pomodoro_alternates_and_counts_only_work() {
        let mut t = Timer {
            mode: Mode::Pomodoro,
            running: true,
            ..Timer::default()
        };
        let worked = t.advance(30. * 60.);
        assert_eq!(worked, 25. * 60.);
        assert!(t.work && t.round == 2);
        // The rest of the set ends it.
        t.advance(3. * 30. * 60.);
        assert!(!t.running && t.finished && t.round == 1);
    }

    #[test]
    fn more_time_goes_on_the_countdown_only() {
        let mut t = Timer {
            running: true,
            ..Timer::default()
        };
        let full = t.shown();
        t.advance(60.);
        t.more(300.);
        assert_eq!(t.shown(), full + 240);
        assert_eq!(t.progress(), 0., "the ring starts over");
        let (_, events) = t.advance_events(full as f64 + 239.);
        assert!(events.is_empty(), "the extra time runs first");
        let flow = Timer {
            mode: Mode::Flow,
            elapsed: 10.,
            ..Timer::default()
        };
        let mut f = flow.clone();
        f.more(300.);
        assert_eq!(f.elapsed, flow.elapsed);
    }

    #[test]
    fn flow_counts_up() {
        let mut t = Timer {
            mode: Mode::Flow,
            running: true,
            ..Timer::default()
        };
        let (worked, events) = t.advance_events(90.);
        assert_eq!(worked, 90.);
        assert!(events.is_empty(), "Flow mode never fires alerts");
        assert_eq!(t.shown(), 90);
        t.reset();
        assert_eq!((t.mode, t.shown(), t.running), (Mode::Flow, 0, false));
    }

    #[test]
    fn timer_events_fire_for_sprint_and_custom_pomodoro() {
        let mut s = Timer {
            mode: Mode::Sprint,
            sprint_min: 10,
            running: true,
            ..Timer::default()
        };
        let (w, ev) = s.advance_events(10. * 60.);
        assert_eq!(w, 600.);
        assert_eq!(ev, vec![TimerEvent::SprintFinished]);
        assert!(s.finished && !s.running);

        let mut p = Timer {
            mode: Mode::Pomodoro,
            work_min: 30,
            break_min: 7,
            running: true,
            ..Timer::default()
        };
        let (w, ev) = p.advance_events(30. * 60.);
        assert_eq!(w, 30. * 60.);
        assert_eq!(
            ev,
            vec![TimerEvent::BreakStarted {
                break_min: 7,
                round: 1
            }]
        );
        let (w, ev) = p.advance_events(7. * 60.);
        assert_eq!(w, 0.);
        assert_eq!(ev, vec![TimerEvent::BreakEnded { round: 2 }]);
        // Finish the remaining 3 rounds.
        let (_, ev) = p.advance_events(3. * (30. + 7.) * 60.);
        assert_eq!(ev.last(), Some(&TimerEvent::PomodoroFinished));
        assert!(p.finished && !p.running);
    }
}
