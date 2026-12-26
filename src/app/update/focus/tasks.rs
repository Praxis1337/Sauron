//! The Focus task board: cards and dragging, lists, ticking and moving
//! tasks, and the task editor sheet.

use super::{
    slide_part, FocusMsg, INLINE_TASK_TITLE_FIELD, LIST_FIELD, TASK_NEW_LIST_FIELD,
    TASK_SUBTASK_FIELD,
};
use crate::app::{
    focus::{Leaving, Pane, Part, TaskDraft, TaskDrag},
    App, Msg,
};
use iced::{widget::text_editor, Task as Cmd};
use sauron::focus::{self as files, Section, Task};
use std::time::{Duration, Instant};

impl App {
    fn focus_moved(&mut self, id: u64, section: Section) {
        let f = &mut self.focus;
        f.leaving.retain(|l| l.id != id);
        if let Some(pos) = f.tasks.iter().position(|t| t.id == id) {
            if f.tasks[pos].section != section {
                f.own_text.leave(&f.tasks, id, false);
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

    /// The checkbox: done, or to do again. Ticked with motion on, its card
    /// stays a moment, and ticked again meanwhile it's back in its place.
    fn focus_tick_task(&mut self, id: u64) {
        let f = &mut self.focus;
        let Some(from) = f.task(id).map(|t| t.section) else {
            return;
        };
        if from == Section::Done {
            let Some(was) = f.leaving(id).cloned() else {
                return self.focus_moved(id, Section::Next);
            };
            self.focus_moved(id, was.from);
            let f = &mut self.focus;
            f.moved.remove(&id);
            // The light it was about to start goes with it.
            if f.board_light.is_some_and(|s| s.waits(Instant::now())) {
                f.board_light = None;
                crate::app::glow::forget_board_day(&self.p.data_dir);
            }
            if let Some(i) = f.tasks.iter().position(|t| t.id == id) {
                f.own_text.leave(&f.tasks, id, true);
                let task = f.tasks.remove(i);
                let here = |t: &Task| t.section == was.from;
                let place = |u: &u64| f.tasks.iter().position(|t| t.id == *u && here(t));
                let under = was.above.iter().find_map(place).map(|i| i + 1);
                let at = under.or_else(|| f.tasks.iter().position(here));
                f.tasks.insert(at.unwrap_or(0), task);
            }
            return;
        }
        let mut above: Vec<u64> = f.column(from).iter().map(|t| t.id).collect();
        above.truncate(above.iter().position(|t| *t == id).unwrap_or(0));
        above.reverse();
        self.focus_moved(id, Section::Done);
        let now = Instant::now();
        // Only where it's seen: Home has its own card.
        let shows = self.tab == sauron::cli::Tab::Focus && self.focus.part == Part::Tasks;
        let holds = shows && self.focused && !self.hidden && !self.calm();
        if !holds {
            return;
        }
        let f = &mut self.focus;
        f.leaving.retain(|l| l.at.elapsed() < Leaving::HOLD);
        f.leaving.push(Leaving {
            id,
            from,
            above,
            at: now,
        });
        // It slides into Done once it's there.
        let lands = now + Leaving::HOLD;
        f.moved.insert(id, lands);
        if f.all_done() {
            self.board_done(lands, chrono::Local::now().date_naive());
        }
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
        f.own_text.leave(&f.tasks, id, true);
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

    /// Task board and task editor messages, routed here by `handle_focus`.
    pub(super) fn focus_task_msg(&mut self, msg: FocusMsg) -> Cmd<Msg> {
        match msg {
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
                // Paused, the card goes back where it was.
                if let Some(s) = d.section.filter(|_| !self.tasks_paused()) {
                    self.focus_drop(d.id, s, d.over);
                }
            }
            FocusMsg::List(l) => {
                let f = &mut self.focus;
                f.list = if f.list == l { None } else { l };
                f.clear_done_armed = None;
                slide_part(f, Part::Tasks);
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
                slide_part(f, Part::Tasks);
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
            FocusMsg::Tick(id) => {
                self.focus.clear_done_armed = None;
                self.focus_tick_task(id);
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
                f.leaving.clear();
                let mut archived_ids = Vec::new();
                for t in &f.tasks {
                    if t.section == Section::Done && (filter.is_none() || t.list == filter) {
                        f.archive.extend(files::format_task_lines(t, true));
                        archived_ids.push(t.id);
                    }
                }
                for &id in &archived_ids {
                    f.remove_task(id);
                }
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
                        self.focus.remove_task(prev_id);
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
                    extra: Vec::new(),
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
                        self.focus.remove_task(id);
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
                        self.focus.remove_task(id);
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
                        self.focus.remove_task(prev_id);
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
                        self.focus.remove_task(id);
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
                // Paused, this stays open and says so rather than close as
                // if saved.
                let saved = if self.focus.tasks_dirty.is_some() || self.tasks_paused() {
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
                            t.set_steps(synced_steps(draft, &t.steps));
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
                            t.set_steps(synced_steps(draft, &t.steps));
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
                            t.set_steps(synced_steps(draft, &t.steps));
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
                            t.set_steps(synced_steps(draft, &t.steps));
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
                        t.set_steps(steps);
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
                            t.set_steps(synced_steps(draft, &t.steps));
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
                f.remove_task(id);
                if f.attached == Some(id) {
                    f.attached = None;
                }
                f.task_editor = None;
                f.tasks_dirty = Some(Instant::now());
            }
            _ => unreachable!(),
        }
        Cmd::none()
    }
}

/// The task's steps as the editor has them, plus the step still being typed
/// (shown on the card already), keeping a tick it got meanwhile.
pub(super) fn synced_steps(draft: &TaskDraft, current: &[(String, bool)]) -> Vec<(String, bool)> {
    let mut steps = draft.steps.clone();
    let pending = draft.new_step.trim();
    if !pending.is_empty() {
        let done = current.last().is_some_and(|(s, d)| s == pending && *d);
        steps.push((pending.to_string(), done));
    }
    steps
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
        extra: Vec::new(),
    }
}
