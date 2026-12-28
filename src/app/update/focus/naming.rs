//! Naming a note right in the list: a new one, or one being renamed (F2).
//! Ending it calls one of these:
//! - Enter: [`App::focus_take_name`].
//! - Esc: [`App::focus_cancel_naming`].
//! - Writing in the note: [`App::focus_keep_name`].
//! - Going on to something else: [`App::focus_end_naming`]; to another note
//!   of the list, [`App::focus_leave_naming`]; to do something to a note, by
//!   its path, [`App::focus_end_naming_of`].
//!
//! It also ends, dropping what's typed, when the open note is renamed from its
//! title, is trashed, or is gone from the list read again (`refresh_notes`).

use super::{conflict_notice, saving::save_note};
use crate::app::App;
use sauron::focus::{self as files, Note};
use std::time::Instant;

impl App {
    /// Opening another note (index `i`) ends naming the new one, which may
    /// remove it; returns where note `i` is afterwards.
    pub(super) fn focus_leave_naming(&mut self, i: usize) -> usize {
        if !self.focus.naming || i == self.focus.note {
            return i;
        }
        let Some(path) = self.focus.notes.get(i).map(Note::path) else {
            return i;
        };
        self.focus_end_naming();
        self.focus
            .notes
            .iter()
            .position(|n| n.path() == path)
            .unwrap_or(i)
    }

    /// Names the open note as typed in the list. `Err` is for the page to
    /// say: why the note can't have that name, which stays in its field, or
    /// what went wrong saving once it has it.
    pub(super) fn focus_take_name(&mut self) -> Result<(), String> {
        let f = &mut self.focus;
        if !f.naming {
            return Ok(());
        }
        let Some(folder) = f.notes.get(f.note).map(|n| n.folder.clone()) else {
            f.naming = false;
            return Ok(());
        };
        let name = f.naming_draft.trim().to_string();
        if name.is_empty() {
            return Err("A note needs a name.".into());
        }
        f.name_draft = if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        };
        // An older message isn't about this name.
        f.error.clear();
        self.focus_rename()?;
        let f = &mut self.focus;
        f.naming = false;
        let Some(n) = f.notes.get_mut(f.note) else {
            return Ok(());
        };
        // A brand-new note that the user explicitly named stays on disk even
        // before body text is typed.
        if n.read_only || f.dir.join(n.file()).exists() {
            return Ok(());
        }
        match save_note(n, &f.dir, &mut f.disk_folders)? {
            files::Saved::Written(_) => {
                f.saved_at = Some(Instant::now());
                Ok(())
            }
            files::Saved::Conflict { copy } => {
                let notice = conflict_notice(&n.file(), &copy);
                self.refresh_notes();
                Err(notice)
            }
        }
    }

    /// Ends naming by going on to something else. A name typed is taken like
    /// with Enter; when the note can't have it, it keeps the one it had and
    /// the page says why. Nothing typed is a cancel.
    pub(in crate::app) fn focus_end_naming(&mut self) {
        let f = &self.focus;
        let typed = f.naming_draft.trim();
        if typed.is_empty() || f.notes.get(f.note).is_none_or(|n| n.name == typed) {
            self.focus_cancel_naming();
        } else {
            self.focus_keep_name();
        }
    }

    /// Ends naming before something is done to the note at `path`. Gives its
    /// path after: it may be the note just named.
    pub(super) fn focus_end_naming_of(&mut self, path: String) -> String {
        let f = &self.focus;
        let open = f.notes.get(f.note).is_some_and(|n| n.path() == path);
        let count = f.notes.len();
        self.focus_end_naming();
        let f = &self.focus;
        match f.notes.get(f.note) {
            // Fewer: it went away, new and left empty or deleted in another
            // app, and the open note is another one.
            Some(n) if open && f.notes.len() >= count => n.path(),
            _ => path,
        }
    }

    /// Takes the name typed for the open note, or keeps the one it had.
    pub(super) fn focus_keep_name(&mut self) {
        let f = &mut self.focus;
        let Some(had) = f.notes.get(f.note).map(|n| n.name.clone()) else {
            f.naming = false;
            return;
        };
        if !f.naming {
            return;
        }
        let typed = f.naming_draft.trim().to_string();
        let mut told = None;
        if !typed.is_empty() {
            told = self.focus_take_name().err();
        }
        if self.focus.naming {
            // Refused, or nothing typed: it's taken as it was.
            told =
                told.map(|why| format!("Still called {had}, not \u{201c}{typed}\u{201d}. {why}"));
            self.focus.naming_draft = had;
            if let Err(why) = self.focus_take_name() {
                self.focus.error = why;
            }
            self.focus.naming = false;
        }
        if let Some(why) = told {
            self.focus.error.clone_from(&why);
            self.focus.name_refused = Some(why);
        }
    }

    /// Stops naming a note in the list; a new note left empty goes away.
    pub(super) fn focus_cancel_naming(&mut self) {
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
}
