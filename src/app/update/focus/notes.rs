//! Focus notes: the notes list, folders, renaming and moving, the editor,
//! the graph, links and the trash.

use super::{
    read_only_note_error, record_disk_folder, saving::CLOSING, slide_part, FocusMsg, FOLDER_FIELD,
    LIST_FOLDER_NAME_FIELD, LIST_NAME_FIELD, NOTE_READ_SCROLL,
};
use crate::app::{
    focus::{again, Again, NoteDrag, NoteMoved, Part},
    App, Msg,
};
use iced::{widget::text_editor, Task as Cmd};
use sauron::focus::{self as files, Note};
use std::time::Instant;

impl App {
    /// Note, folder, graph and trash messages: everything `handle_focus`
    /// doesn't send to the timer or the task board.
    pub(super) fn focus_note_msg(&mut self, msg: FocusMsg) -> Cmd<Msg> {
        match msg {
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
                self.focus_end_folder_rename();
                let Some(path) = self.focus.notes.get(i).map(Note::path) else {
                    return Cmd::none();
                };
                let f = &mut self.focus;
                f.context = None;
                f.end_folder_rename();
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
                self.focus_end_naming();
                let folder = self.focus_end_folder_rename_of(folder);
                let f = &mut self.focus;
                f.context = None;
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
                    if d.is_folder {
                        self.focus_move_folder(&d.path, &target);
                    } else {
                        self.focus_move_note(&d.path, &target);
                    }
                }
            }
            FocusMsg::UndoMove => {
                if let Some(m) = self.focus.note_moved.take() {
                    if m.is_folder {
                        self.focus_move_folder(&m.path, &m.from);
                    } else {
                        self.focus_move_note(&m.path, &m.from);
                    }
                    // Undoing isn't a move to undo again.
                    self.focus.note_moved = None;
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
                self.focus_end_naming();
                let folder = self.focus_end_folder_rename_of(folder);
                let f = &mut self.focus;
                f.new_menu = false;
                f.context = None;
                f.trash_open = false;
                f.trash_armed = None;
                f.adding_folder = false;
                f.folder_parent.clear();
                // A search would hide its row, and the field it's named in.
                f.note_query.clear();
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
                self.focus_end_naming();
                let parent = self.focus_end_folder_rename_of(parent);
                let f = &mut self.focus;
                f.new_menu = false;
                f.context = None;
                if !parent.is_empty() {
                    unfold_folder_chain(&mut f.folded_folders, &parent);
                    f.folded_folders.remove(&parent);
                }
                f.note_query.clear();
                f.folder_parent = parent;
                f.folder_draft.clear();
                f.error.clear();
                f.adding_folder = true;
                f.folder_input_at = Instant::now();
                return iced::widget::operation::focus(FOLDER_FIELD);
            }
            FocusMsg::HoverFolder(folder) => self.focus.hover_folder = Some(folder),
            FocusMsg::LeaveFolder(folder) => {
                if self.focus.hover_folder.as_ref() == Some(&folder) {
                    self.focus.hover_folder = None;
                }
            }
            FocusMsg::NamingDraft(s) => {
                self.focus.naming_draft = s;
                self.focus.error.clear();
            }
            FocusMsg::NamingDone => {
                if let Err(why) = self.focus_take_name() {
                    self.focus.error = why;
                }
            }
            FocusMsg::NamingCancel => {
                self.focus_cancel_naming();
            }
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
                let old = self.focus_end_folder_rename();
                let path = moved_with(path, &old);
                let folder = moved_with(folder, &old);
                self.focus_move_note(&path, &folder);
            }
            FocusMsg::MoveFolder(path, target) => {
                self.focus.context = None;
                let old = self.focus_end_folder_rename();
                let path = moved_with(path, &old);
                let target = moved_with(target, &old);
                self.focus_move_folder(&path, &target);
            }
            FocusMsg::RenameNote(path) => {
                let path = self.focus_end_naming_of(path);
                let path = self.focus_end_folder_rename_of(path);
                let f = &mut self.focus;
                f.context = None;
                f.trash_open = false;
                f.trash_armed = None;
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
                self.focus_end_naming();
                let folder = self.focus_end_folder_rename_of(folder);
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
                if let Err(why) = self.focus_rename_folder(&old, &new, None) {
                    self.focus.error = why;
                }
            }
            FocusMsg::FolderRenameCancel => {
                self.focus.renaming_folder = None;
                self.focus.folder_rename_draft.clear();
                self.focus.error.clear();
            }
            FocusMsg::TrashNote(path) => {
                let path = self.focus_end_naming_of(path);
                let path = self.focus_end_folder_rename_of(path);
                let f = &mut self.focus;
                f.context = None;
                if let Some(i) = f.notes.iter().position(|n| n.path() == path) {
                    // Its menu already confirmed. Keep the current editor
                    // selected in case saving or moving the other note fails.
                    self.focus_delete(i, true);
                }
            }
            FocusMsg::Note(i) => {
                self.focus_end_folder_rename();
                self.focus.context = None;
                self.focus.trash_open = false;
                self.focus.trash_armed = None;
                self.focus_end_folder_rename();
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
            FocusMsg::Rename => {
                if let Err(why) = self.focus_rename() {
                    self.focus.error = why;
                }
            }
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
                // Writing starts: the name typed in the list is taken.
                // Scrolling the text isn't writing.
                if self.focus.naming && !matches!(a, text_editor::Action::Scroll { .. }) {
                    self.focus_keep_name();
                }
                if !matches!(a, text_editor::Action::Scroll { .. }) {
                    self.focus_end_folder_rename();
                }
                let f = &mut self.focus;
                f.context = None;
                let edit = a.is_edit();
                if edit {
                    if let Some(n) = f.notes.get(f.note).filter(|n| n.read_only) {
                        f.error = read_only_note_error(n);
                        return Cmd::none();
                    }
                    // More than Sauron reads back: it could never be opened.
                    let more = match &a {
                        text_editor::Action::Edit(text_editor::Edit::Paste(text)) => text.len(),
                        text_editor::Action::Edit(text_editor::Edit::Insert(c)) => c.len_utf8(),
                        text_editor::Action::Edit(text_editor::Edit::Enter) => 1,
                        _ => 0,
                    };
                    let now = f.notes.get(f.note).map_or(0, |n| n.text.len());
                    if more > 0 && (now + more + 1) as u64 > files::MAX_FILE {
                        f.error = "A note holds up to 4 MiB: that doesn't fit in this one.".into();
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
                self.focus_end_folder_rename();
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
                    self.focus_end_naming();
                    self.focus_end_folder_rename();
                }
                let f = &mut self.focus;
                f.trash_open = on;
                f.trash_armed = None;
                f.context = None;
                if on {
                    f.new_menu = false;
                    f.adding_folder = false;
                    f.folder_parent.clear();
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
                let asked = f.trash_armed.as_ref().filter(|(a, _)| *a == file);
                match again(asked.map(|(_, at)| *at)) {
                    Again::Yes => {}
                    Again::TooSoon => return Cmd::none(),
                    Again::First => {
                        f.trash_armed = Some((file, Instant::now()));
                        return Cmd::none();
                    }
                }
                f.trash_armed = None;
                if let Err(e) = files::delete_trashed(&f.dir, &file) {
                    f.error = format!("Couldn't delete it: {e}");
                }
                f.trash = files::list_trash(&f.dir);
            }
            FocusMsg::EmptyTrash => {
                let f = &mut self.focus;
                let asked = f.trash_armed.as_ref().filter(|(a, _)| a.is_empty());
                match again(asked.map(|(_, at)| *at)) {
                    Again::Yes => {}
                    Again::TooSoon => return Cmd::none(),
                    Again::First => {
                        f.trash_armed = Some((String::new(), Instant::now()));
                        return Cmd::none();
                    }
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
                    f.end_folder_rename();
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
                self.focus_end_naming();
                self.focus.context = None;
                let moved = self.focus_end_folder_rename();
                // `[[#Step 1]]` is a place in this very note.
                let inner = name.split('|').next().unwrap_or(&name);
                if files::link_target(&name).is_empty() {
                    let place = inner.rsplit_once('#').map(|(_, place)| place.trim());
                    return match place.filter(|p| !p.is_empty() && !p.starts_with('^')) {
                        Some(h) => {
                            self.handle_focus(FocusMsg::JumpHeading(self.focus.note, h.into()))
                        }
                        None => Cmd::none(),
                    };
                }
                // `[[Ideas#Step 1|see]]` opens Ideas.
                let name = files::link_target(&name)
                    .trim_end_matches(".md")
                    .to_string();
                let name = link_moved_with(name, &moved);
                // `[[Tasks]]` means the task list, never a note over Tasks.md.
                if name.eq_ignore_ascii_case(files::TASKS_FILE.trim_end_matches(".md")) {
                    slide_part(&mut self.focus, Part::Tasks);
                    return self.update(Msg::Tab(sauron::cli::Tab::Focus));
                }
                // Switch to the Notes page.
                let mut go = Cmd::none();
                if self.focus.part != Part::Notes || self.tab != sauron::cli::Tab::Notes {
                    let f = &mut self.focus;
                    f.part_from = f.part;
                    f.part = Part::Notes;
                    f.part_at = Instant::now();
                    f.read = true;
                    go = self.update(Msg::Tab(sauron::cli::Tab::Notes));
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
                    // A picture, a PDF: not a note to make.
                    None if other_file(&f.dir, &name) => {
                        f.error = format!("{base} isn't a note: Sauron can't show it.");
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
                return go;
            }
            _ => unreachable!(),
        }
        Cmd::none()
    }
}

/// Whether a link's `name` is a file that isn't a note: it's there, or its
/// ending says so.
fn other_file(dir: &std::path::Path, name: &str) -> bool {
    const ENDS: [&str; 20] = [
        "png", "jpg", "jpeg", "gif", "bmp", "svg", "webp", "avif", "pdf", "mp3", "wav", "m4a",
        "ogg", "flac", "mp4", "webm", "mov", "mkv", "canvas", "base",
    ];
    let end = name.rsplit_once('.').map(|(_, end)| end.to_lowercase());
    end.is_some_and(|end| ENDS.contains(&end.as_str()))
        || !name.contains("..") && dir.join(name).is_file()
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

impl App {
    /// Renames the open note to what's typed: its file, and every
    /// `[[link]]` to it in the other notes, as Obsidian does. `Err` says why
    /// it wasn't, or that it was but a link in another note wasn't saved.
    /// With its name unchanged there's nothing to do.
    pub(super) fn focus_rename(&mut self) -> Result<(), String> {
        let i = self.focus.note;
        if let Some(n) = self.focus.notes.get(i).filter(|n| n.read_only) {
            return Err(read_only_note_error(n));
        }
        let Some((old_folder, old_name, old_path)) = self
            .focus
            .notes
            .get(i)
            .map(|n| (n.folder.clone(), n.name.clone(), n.path()))
        else {
            return Ok(());
        };
        // `School/Exam plan` moves it into the School folder.
        let (folder, new_name) = files::split_path(&self.focus.name_draft);
        let new_path = if folder.is_empty() {
            new_name.clone()
        } else {
            format!("{folder}/{new_name}")
        };
        if new_path == old_path {
            return Ok(());
        }
        if let Some(why) =
            files::path_problem(&folder, &new_name, &self.focus.notes, Some(&old_path))
        {
            return Err(why.into());
        }
        // Save everything first, so the file on disk is the latest. Only a
        // conflict reads the list again, and that's an `Err`: `i` still holds.
        self.save_notes_or_why()?;
        let f = &mut self.focus;
        files::rename(&f.dir, &old_path, &new_path)
            .map_err(|e| format!("Couldn't rename the note: {e}"))?;
        let other_has_old_name = f
            .notes
            .iter()
            .enumerate()
            .any(|(idx, n)| idx != i && files::same_name(&n.name, &old_name));
        let other_has_new_name = f
            .notes
            .iter()
            .enumerate()
            .any(|(idx, n)| idx != i && files::same_name(&n.name, &new_name));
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
        let text = f.notes[i].text.clone();
        let rewrite = |text: &str| {
            let mut updated = text.to_owned();
            // Rewrite explicit `[[Folder/Note]]` path links whenever the path changes.
            if !old_folder.is_empty() {
                updated = files::rename_links(&updated, &old_path, &new_path);
            }
            // Rewrite bare `[[Note]]` links when the note's name changed. To a
            // top-level note they're its path: they follow it even when a
            // folder holds another note with that name.
            if (old_folder.is_empty() || !other_has_old_name) && *bare_target != old_name {
                updated = files::rename_links(&updated, &old_name, bare_target);
            }
            updated
        };
        for n in f.notes.iter_mut().filter(|n| !n.read_only) {
            n.text = rewrite(&n.text);
        }
        self.focus_relink_tasks(rewrite);
        let f = &mut self.focus;
        // Untouched, the text keeps its cursor and its place.
        if f.notes[i].text != text {
            f.editor = text_editor::Content::with_text(&f.notes[i].text);
        }
        f.name_draft = new_path;
        if f.note_moved
            .as_ref()
            .is_some_and(|m| !m.is_folder && m.path == old_path)
        {
            f.note_moved = None;
        }
        f.error.clear();
        f.naming = false;
        self.save_notes_or_why()
    }

    /// Saves the notes. `Err`: what the page says went wrong.
    fn save_notes_or_why(&mut self) -> Result<(), String> {
        if self.focus_save_notes() {
            Ok(())
        } else if self.focus.unsaved.lock().is_stopped() {
            // The one time the page isn't told by the save itself.
            Err(CLOSING.into())
        } else {
            Err(self.focus.error.clone())
        }
    }

    /// Moves a note (by path) into `folder` (`""`: the top level), keeping
    /// links to it working, and offers Undo. A note with that name already
    /// there: nothing moves, and the folder shakes.
    pub(in crate::app) fn focus_move_note(&mut self, path: &str, folder: &str) {
        let path = &self.focus_end_naming_of(path.into());
        let f = &mut self.focus;
        let Some(i) = f.notes.iter().position(|n| n.path() == *path) else {
            return;
        };
        let (name, from) = (f.notes[i].name.clone(), f.notes[i].folder.clone());
        if from == folder {
            return;
        }
        if f.notes[i].read_only {
            f.error = read_only_note_error(&f.notes[i]);
            return;
        }
        if let Some(why) = files::path_problem(folder, &name, &f.notes, Some(path)) {
            f.error = format!("Can't move {name} there: {}", why.to_lowercase());
            f.refused = Some((folder.to_string(), Instant::now()));
            return;
        }
        // Keep what's typed in the open note before switching to this one.
        f.note = i;
        f.open_note(i);
        f.name_draft = if folder.is_empty() {
            name.clone()
        } else {
            format!("{folder}/{name}")
        };
        if let Err(why) = self.focus_rename() {
            self.focus.error = why;
            return;
        }
        let f = &mut self.focus;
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

    /// Moves folder `old` into `target` (`""`: the top level), keeping links
    /// and subfolder structure intact, and offers Undo. A folder with that name
    /// already there: nothing moves, and the target folder shakes.
    pub(in crate::app) fn focus_move_folder(&mut self, old: &str, target: &str) {
        self.focus_end_naming();
        if !self.focus.folder_list().iter().any(|f| f == old) {
            return;
        }
        let old_parent = old.rsplit_once('/').map_or("", |(p, _)| p).to_string();
        if old_parent == target {
            return;
        }
        if !target.is_empty() && files::folder_in_folder(target, old) {
            self.focus.error = "Can't move a folder into itself.".into();
            self.focus.refused = Some((target.to_string(), Instant::now()));
            return;
        }
        let leaf = old.rsplit('/').next().unwrap_or(old).to_string();
        let new = if target.is_empty() {
            leaf.clone()
        } else {
            format!("{target}/{leaf}")
        };
        if let Err(why) = self.focus_rename_folder(old, &new, Some(target)) {
            self.focus.error = why;
            return;
        }
        let f = &mut self.focus;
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

    /// Renames or moves folder `old` to `new` on disk, updating every note and
    /// subfolder beneath it, explicit `[[old/...]]` links, and fold state.
    /// `Err` says why it wasn't, or that it was but a changed link in a note
    /// wasn't saved. Refused, `shake_target` shakes.
    fn focus_rename_folder(
        &mut self,
        old: &str,
        new: &str,
        shake_target: Option<&str>,
    ) -> Result<(), String> {
        let existing = self.focus.folder_list();
        if let Some(why) = files::folder_move_problem(old, new, &existing, &self.focus.dir) {
            return Err(match shake_target {
                Some(target) => {
                    self.focus.refused = Some((target.to_string(), Instant::now()));
                    let leaf = old.rsplit('/').next().unwrap_or(old);
                    format!("Can't move {leaf} there: {}", why.to_lowercase())
                }
                None => why.into(),
            });
        }
        self.save_notes_or_why()?;
        let f = &mut self.focus;
        if let Err(e) = files::rename_folder(&f.dir, old, new) {
            if let Some(target) = shake_target {
                f.refused = Some((target.to_string(), Instant::now()));
            }
            return Err(format!("Couldn't rename the folder: {e}"));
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
        self.focus_relink_tasks(|text| files::rename_folder_links(text, old, new));
        let f = &mut self.focus;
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
        f.end_folder_rename();
        if f.note_moved
            .as_ref()
            .is_some_and(|m| files::folder_in_folder(&m.path, old))
        {
            f.note_moved = None;
        }
        // Undo, and a folder being made in it, find it under its new name.
        let from = f.note_moved.as_mut().map(|m| &mut m.from);
        for inside in from.into_iter().chain([&mut f.folder_parent]) {
            if let Some(rebased) = files::rebase_folder_path(inside, old, new) {
                *inside = rebased;
            }
        }
        f.error.clear();
        if links_changed {
            return self.save_notes_or_why();
        }
        self.focus.saved_at = Some(Instant::now());
        Ok(())
    }

    /// Ends renaming a folder by going on to something else: the name typed is
    /// taken like with Enter, or the page says why not.
    /// Its path before and now, if it has another.
    pub(in crate::app) fn focus_end_folder_rename(&mut self) -> Option<(String, String)> {
        let old = self.focus.renaming_folder.clone()?;
        let mut moved = None;
        let typed = self.focus.folder_rename_draft.trim().to_string();
        let had = old.rsplit('/').next().unwrap_or(&old);
        if !typed.is_empty() && typed != had {
            self.focus.error.clear();
            let _ = self.focus_note_msg(FocusMsg::FolderRenameDone);
            if self.focus.renaming_folder.is_some() {
                let why = &self.focus.error;
                let why = format!("Still called {had}, not \u{201c}{typed}\u{201d}. {why}");
                self.focus.name_refused = Some(why);
            } else {
                let new = match old.rsplit_once('/') {
                    Some((parent, _)) => format!("{parent}/{typed}"),
                    None => typed,
                };
                moved = Some((old, new));
            }
        }
        self.focus.end_folder_rename();
        moved
    }

    /// The same, before something is done to what's at `path`: where that is
    /// now.
    fn focus_end_folder_rename_of(&mut self, path: String) -> String {
        let moved = self.focus_end_folder_rename();
        moved_with(path, &moved)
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

    /// Move a confirmed note to the folder's `.trash` after saving pending edits.
    fn focus_delete(&mut self, i: usize, confirmed: bool) {
        let f = &mut self.focus;
        if f.notes.get(i).is_none() {
            return;
        }
        let asked = f.delete_armed.filter(|(j, _)| *j == i);
        match again(asked.map(|(_, at)| at)) {
            _ if confirmed => {}
            Again::Yes => {}
            Again::TooSoon => return,
            Again::First => {
                f.delete_armed = Some((i, Instant::now()));
                return;
            }
        }
        f.delete_armed = None;
        let path = f.notes[i].path();
        if f.notes_dirty.is_some() && !self.focus_save_notes() {
            return;
        }
        // Saved without a conflict, the list wasn't read again: `i` still holds.
        let f = &mut self.focus;
        f.naming = false;
        if let Err(e) = files::trash(&f.dir, &path) {
            f.error = format!("Couldn't delete the note: {e}");
            return;
        }
        f.trash = files::list_trash(&f.dir);
        f.notes.remove(i);
        let was_open = i == f.note;
        if was_open {
            f.note = i.min(f.notes.len().saturating_sub(1));
        } else if i < f.note {
            f.note -= 1;
        }
        f.graph_hover = None;
        f.graph_hover_prev = None;
        if f.note_moved
            .as_ref()
            .is_some_and(|m| !m.is_folder && m.path == path)
        {
            f.note_moved = None;
        }
        // Another note trashed leaves the open one as it is.
        if was_open {
            f.open_note(f.note);
        }
        f.saved_at = Some(Instant::now());
    }
}

/// Where `path` is once a folder (see `focus_end_folder_rename`) has another
/// name.
fn moved_with(path: String, moved: &Option<(String, String)>) -> String {
    let rebased = moved
        .as_ref()
        .and_then(|(old, new)| files::rebase_folder_path(&path, old, new));
    rebased.unwrap_or(path)
}

/// The same for a link, which finds its note whatever the letters' case.
fn link_moved_with(name: String, moved: &Option<(String, String)>) -> String {
    let Some((old, new)) = moved else {
        return name;
    };
    let same = |head: &str| head.to_lowercase() == old.to_lowercase();
    match name.match_indices('/').find(|(at, _)| same(&name[..*at])) {
        Some((at, _)) => format!("{new}{}", &name[at..]),
        None => name,
    }
}
