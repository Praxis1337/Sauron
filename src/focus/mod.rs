//! Focus & Flow's data: tasks and notes, kept as plain Markdown files so an
//! Obsidian vault can hold them.
//!
//! - Tasks live in one `Tasks.md`, under `## To Do`, `## In Progress` and
//!   `## Done` (the older `## Now` and `## Next` are still read), as `- [ ]`
//!   lines that Obsidian (and its Tasks plugin) reads: a trailing `#tag` puts
//!   a task in a list, `📅 Fri` is a soft date, `⏱ 47m` the time spent, and
//!   indented checkboxes are its steps.
//! - Every other `.md` file in the folder is a note, newest first.
//!
//! The folder is `<vault>/Sauron/` when an Obsidian vault is connected, else
//! Sauron's own `focus/` data folder. Sauron never writes outside it.
//!
//! - `tasks`: reading and writing `Tasks.md`.
//! - `files`: safe reads and writes inside the folder.
//! - `notes`: notes and folders.
//! - `links`: `[[links]]`, backlinks and the quick switcher.
//! - `trash`: the `.trash` folder.

mod files;
mod links;
mod notes;
mod tasks;
#[cfg(test)]
mod tests;
mod trash;

pub use files::*;
pub use links::*;
pub use notes::*;
pub use tasks::*;
pub use trash::*;

use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The file tasks are kept in.
pub const TASKS_FILE: &str = "Tasks.md";
/// The folder Sauron uses inside an Obsidian vault.
pub const VAULT_FOLDER: &str = "Sauron";

/// Default and allowed bounds for Focus timer lengths, in minutes.
pub const DEFAULT_SPRINT_MIN: u32 = 25;
pub const MIN_SPRINT_MIN: u32 = 1;
pub const MAX_SPRINT_MIN: u32 = 240;
pub const DEFAULT_POMO_WORK_MIN: u32 = 25;
pub const MIN_POMO_WORK_MIN: u32 = 1;
pub const MAX_POMO_WORK_MIN: u32 = 180;
pub const DEFAULT_POMO_BREAK_MIN: u32 = 5;
pub const MIN_POMO_BREAK_MIN: u32 = 1;
pub const MAX_POMO_BREAK_MIN: u32 = 60;

pub fn clamp_sprint_min(min: u32) -> u32 {
    min.clamp(MIN_SPRINT_MIN, MAX_SPRINT_MIN)
}

pub fn clamp_pomo_work_min(min: u32) -> u32 {
    min.clamp(MIN_POMO_WORK_MIN, MAX_POMO_WORK_MIN)
}

pub fn clamp_pomo_break_min(min: u32) -> u32 {
    min.clamp(MIN_POMO_BREAK_MIN, MAX_POMO_BREAK_MIN)
}

/// How many folders deep notes are looked for and folders may go.
const MAX_DEPTH: usize = 8;
/// The longest name a note or folder may have, in characters.
const MAX_NAME_CHARS: usize = 120;
/// Characters a note or folder name can't hold (a note's name can't hold
/// `/` either).
const FORBIDDEN: [char; 12] = ['\\', ':', '*', '?', '"', '<', '>', '|', '#', '^', '[', ']'];
/// The note name `TASKS_FILE` takes at the top of the folder.
const TASKS_NOTE: &str = "Tasks";

/// `name` inside `folder`, both from the Focus folder (`School/Exam plan`).
fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// Makes the Focus folder an Obsidian-style vault (a `.obsidian` folder),
/// so it opens in Obsidian as it is, should you ever want to.
pub fn ensure_vault(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir.join(".obsidian"))
}

/// The Focus folder: inside the vault when one is connected.
pub fn folder(data_dir: &Path, vault: Option<&Path>) -> PathBuf {
    match vault {
        Some(v) => v.join(VAULT_FOLDER),
        None => data_dir.join("focus"),
    }
}

/// Whether `dir` is an Obsidian vault (it has a `.obsidian` folder).
pub fn is_vault(dir: &Path) -> bool {
    dir.join(".obsidian").is_dir()
}
