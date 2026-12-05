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
use std::{collections::HashMap, path::PathBuf, time::Instant, time::SystemTime};

/// The two pages, switched in the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Part {
    #[default]
    Tasks,
    Notes,
}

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

/// The selected task, as the inspector's Task tab edits it.
#[derive(Debug, Clone)]
pub struct TaskDraft {
    pub id: u64,
    pub title: String,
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
}

impl TaskDraft {
    pub fn from_task(t: &Task) -> Self {
        use chrono::Datelike;
        let base = chrono::NaiveDate::parse_from_str(t.date.trim(), "%Y-%m-%d")
            .unwrap_or_else(|_| chrono::Local::now().date_naive());
        Self {
            id: t.id,
            title: t.title.clone(),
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
        }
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
    pub inspector_at: Instant,
    /// Filters the note list.
    pub note_query: String,
    /// Tasks shows only this list (its `#tag`).
    pub list: Option<String>,
    /// Custom empty lists saved in `Tasks.md`'s `<!-- lists: ... -->` comment.
    pub custom_lists: Vec<String>,
    /// Raw lines from `## Archive` in `Tasks.md`, preserved verbatim.
    pub archive: Vec<String>,
    /// The folder the files are in, and whether they've been read.
    pub dir: PathBuf,
    pub loaded: bool,
    pub tasks: Vec<Task>,
    pub tasks_seen: Option<SystemTime>,
    pub tasks_dirty: Option<Instant>,
    pub next_id: u64,
    /// When each task last moved between sections, so it slides in.
    pub moved: HashMap<u64, Instant>,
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
    /// Delete was pressed once on this note: press again (soon) to delete.
    pub delete_armed: Option<(usize, Instant)>,
    pub timer: Timer,
    pub last_tick: Option<Instant>,
    pub attached: Option<u64>,
    pub error: String,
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
            inspector_at: then,
            note_query: String::new(),
            list: None,
            custom_lists: Vec::new(),
            archive: Vec::new(),
            dir: PathBuf::new(),
            loaded: false,
            tasks: Vec::new(),
            tasks_seen: None,
            tasks_dirty: None,
            next_id: 0,
            moved: HashMap::new(),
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

    /// Shows note `i` in the editor (an empty editor when there are no
    /// notes).
    pub fn open_note(&mut self, i: usize) {
        let (text, name) = self
            .notes
            .get(i)
            .map(|n| (n.text.as_str(), n.name.clone()))
            .unwrap_or(("", String::new()));
        self.editor = text_editor::Content::with_text(text);
        self.name_draft = name;
    }

    pub fn task(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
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
