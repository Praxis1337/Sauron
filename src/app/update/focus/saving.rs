//! Saving Focus edits, in one place: `Tasks.md` and the notes, each never
//! over a version another app wrote meanwhile, and what still waits, shared
//! with the shutdown hook (`unsaved.rs`).

use super::{edits_saved_in, first_words, read_only_note_error, record_disk_folder, TASKS_PAUSED};
use crate::app::{focus::FocusUi, App};
use sauron::focus::{self as files, Note, TasksDoc};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// How long after the last edit it's saved.
const TYPING_PAUSE: Duration = Duration::from_millis(700);

/// Why nothing more is saved once the shutdown hook ran.
pub(super) const CLOSING: &str = "Sauron is closing.";

/// The longest edits wait to be saved while typing goes on.
const SAVE_AT_LEAST_EVERY: Duration = Duration::from_secs(5);

impl App {
    /// Writes `Tasks.md`. Changed elsewhere meanwhile: these tasks go to a
    /// conflict copy and the other version is loaded. `Err` (also shown in
    /// Focus) when nothing could be saved, and while task editing is paused:
    /// edits then stay waiting until `Tasks.md` can be read again.
    pub(super) fn focus_save_tasks(&mut self) -> Result<(), String> {
        if self.tasks_paused() {
            return Err(TASKS_PAUSED.into());
        }
        self.write_tasks()
    }

    /// Saves the tasks as `focus_save_tasks` does, even while paused: from
    /// a paused `Tasks.md` they always go to a conflict copy, never over it.
    pub(super) fn write_tasks(&mut self) -> Result<(), String> {
        let f = &mut self.focus;
        let text = tasks_text(f);
        let saved = {
            let mut waiting = f.unsaved.lock();
            if waiting.is_stopped() {
                return Err(CLOSING.into());
            }
            let saved = f.tasks_revision.save(&f.dir, files::TASKS_FILE, &text);
            if saved.is_ok() {
                waiting.saved(files::TASKS_FILE);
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
    pub(in crate::app) fn focus_save_notes(&mut self) -> bool {
        let f = &mut self.focus;
        let mut err: Option<String> = None;
        let mut copies: Vec<(String, String)> = Vec::new();
        let mut waiting = f.unsaved.lock();
        if waiting.is_stopped() {
            return false;
        }
        // What still isn't saved is put back below.
        waiting.keep_only(|file| file == files::TASKS_FILE);
        let mut due: Vec<&mut Note> = Vec::new();
        for n in f.notes.iter_mut() {
            if n.read_only {
                if !n.text.is_empty() {
                    err = Some(read_only_note_error(n));
                }
                continue;
            }
            // An untouched note may have been edited or deleted externally.
            if note_unsaved(n) {
                due.push(n);
            }
        }
        // A rename can change the links in dozens of notes. Those that need
        // a conflict copy get it below, one by one.
        let dir = &f.dir;
        let wrote = files::several_at_once(due, |n| {
            let wrote = n.revision.save_in_place(dir, &n.file(), &n.text);
            (n, wrote)
        });
        for (n, wrote) in wrote {
            let saved = match wrote {
                Ok(Some(stamp)) => Ok(files::Saved::Written(stamp)),
                Ok(None) => n.revision.save(dir, &n.file(), &n.text),
                Err(e) => Err(e),
            };
            match saved_note(n, saved, &mut f.disk_folders) {
                Ok(files::Saved::Written(_)) => {}
                Ok(files::Saved::Conflict { copy }) => copies.push((n.file(), copy)),
                Err(why) => {
                    err = Some(why);
                    waiting.put(n.file(), n.text.clone(), n.revision);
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

    /// Saves the tasks, and the notes, whose edits are due at `now`:
    /// `TYPING_PAUSE` after the last one, or once they've waited
    /// `SAVE_AT_LEAST_EVERY`.
    pub(super) fn save_what_is_due(&mut self, now: Instant) {
        let f = &mut self.focus;
        // Both waits start before the tasks are saved, and each ends just
        // before its own save.
        f.tasks_waiting = f.tasks_dirty.and(f.tasks_waiting.or(Some(now)));
        f.notes_waiting = f.notes_dirty.and(f.notes_waiting.or(Some(now)));
        let due = |last: Option<Instant>, first: Option<Instant>| {
            last.is_some_and(|t| now.duration_since(t) >= TYPING_PAUSE)
                || first.is_some_and(|t| now.duration_since(t) >= SAVE_AT_LEAST_EVERY)
        };
        if due(f.tasks_dirty, f.tasks_waiting) {
            self.focus.tasks_waiting = None;
            let _ = self.focus_save_tasks();
        }
        if due(self.focus.notes_dirty, self.focus.notes_waiting) {
            self.focus.notes_waiting = None;
            self.focus_save_notes();
        }
    }

    /// Leaves the edits not saved yet where a stop from outside writes them
    /// from (see `unsaved.rs`). The other notes with edits are there already.
    pub(super) fn share_unsaved(&self) {
        let f = &self.focus;
        let mut waiting = f.unsaved.lock();
        waiting.set_dir(&f.dir);
        // A note renamed or trashed must not come back.
        waiting.keep_only(|file| {
            file == files::TASKS_FILE || f.notes.iter().any(|n| n.file() == file)
        });
        if f.tasks_dirty.is_some() || !f.unsaved_time.is_empty() {
            waiting.put(files::TASKS_FILE.into(), tasks_text(f), f.tasks_revision);
        } else {
            waiting.saved(files::TASKS_FILE);
        }
        if let Some(n) = f.notes_dirty.and(f.notes.get(f.note)) {
            if note_unsaved(n) {
                waiting.put(n.file(), n.text.clone(), n.revision);
            } else {
                waiting.saved(&n.file());
            }
        }
    }

    /// Whether edits wait to be saved: for a moment after typing, or for as
    /// long as saving them fails.
    pub(in crate::app) fn focus_unsaved(&self) -> bool {
        let f = &self.focus;
        f.notes_dirty.is_some() || f.tasks_dirty.is_some() && !self.tasks_paused()
    }

    /// Saves what waits; `Some` says why when it couldn't be.
    pub(in crate::app) fn focus_cannot_save(&mut self) -> Option<String> {
        self.focus_flush_now();
        self.focus_unsaved().then(|| self.focus.error.clone())
    }

    /// Writes Focus edits still waiting out their 700 ms pause, so quitting
    /// or restarting right after typing loses nothing.
    pub(in crate::app) fn focus_flush_now(&mut self) {
        if !self.focus.loaded {
            return;
        }
        self.focus_end_naming();
        self.focus_end_folder_rename();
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
}

/// Writes one note. One changed elsewhere meanwhile is left as it is and the
/// edits go to a conflict copy; the caller then reads the notes again, which
/// loads that version. `Err` says what the page is to show.
pub(super) fn save_note(
    n: &mut Note,
    dir: &Path,
    disk_folders: &mut Vec<String>,
) -> Result<files::Saved, String> {
    let saved = n.revision.save(dir, &n.file(), &n.text);
    saved_note(n, saved, disk_folders)
}

/// Takes in how writing `n` went.
fn saved_note(
    n: &mut Note,
    saved: std::io::Result<files::Saved>,
    disk_folders: &mut Vec<String>,
) -> Result<files::Saved, String> {
    let saved = saved.map_err(|e| format!("Couldn't save {}: {e}", n.file()))?;
    match &saved {
        files::Saved::Written(m) => {
            n.modified = *m;
            record_disk_folder(disk_folders, &n.folder);
        }
        // Its edits are in the copy: let the reload replace it.
        files::Saved::Conflict { .. } => n.revision = files::Revision::of(&n.text),
    }
    Ok(saved)
}

/// What `Tasks.md` is to hold now.
fn tasks_text(f: &FocusUi) -> String {
    let mut tasks = f.tasks.clone();
    // A new card can have words before it has a title: they're saved under
    // the first of them, as a task needs a name in the file.
    for t in tasks.iter_mut().filter(|t| t.title.is_empty()) {
        t.title = first_words(t).unwrap_or_default();
    }
    files::format_tasks_doc(&TasksDoc {
        tasks,
        lists: f.custom_lists.clone(),
        archive: f.archive.clone(),
        own: f.own_text.clone(),
    })
}

/// Edits in a note that aren't on disk yet.
pub(super) fn note_unsaved(n: &Note) -> bool {
    !n.read_only
        && n.revision != files::Revision::of(&n.text)
        && !(n.revision == files::Revision::Missing && n.text.is_empty())
}

/// Where edits went when `file` changed in another app meanwhile.
pub(super) fn conflict_notice(file: &str, copy: &str) -> String {
    format!(
        "{file} was changed in another app, so Sauron loaded that version. {}",
        edits_saved_in(copy)
    )
}
