//! Focus & Flow's data: tasks and notes, kept as plain Markdown files so an
//! Obsidian vault can hold them.
//!
//! - Tasks live in one `Tasks.md`, under `## Now`, `## Next` and `## Done`,
//!   as `- [ ]` lines that Obsidian (and its Tasks plugin) reads: a `#tag`
//!   puts a task in a list, `📅 Fri` is a soft date, `⏱ 47m` the time spent,
//!   and indented checkboxes are its steps.
//! - Every other `.md` file in the folder is a note, newest first.
//!
//! The folder is `<vault>/Sauron/` when an Obsidian vault is connected, else
//! Sauron's own `focus/` data folder. Sauron never writes outside it.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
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

/// Where a task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Now,
    Next,
    Done,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Next, Section::Now, Section::Done];

    pub fn name(self) -> &'static str {
        match self {
            Section::Next => "To Do",
            Section::Now => "In Progress",
            Section::Done => "Done",
        }
    }
}

/// One task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Stable while Sauron runs (not saved).
    pub id: u64,
    pub title: String,
    pub section: Section,
    /// The list it's in: its `#tag`, without the `#`.
    pub list: Option<String>,
    /// A soft date, in the person's words ("Fri", "next week").
    pub date: String,
    /// Seconds the timer ran while attached to it.
    pub spent: u64,
    /// Smaller steps, in order: text and done.
    pub steps: Vec<(String, bool)>,
}

impl Task {
    /// The first step not done yet.
    pub fn next_step(&self) -> Option<usize> {
        self.steps.iter().position(|(_, d)| !d)
    }
}

/// The three built-in lists always shown in the sidebar.
pub const DEFAULT_LISTS: [&str; 3] = ["project", "exam", "eval"];

/// Cleans a user-typed list tag (strips leading `#`, lowercases) and returns
/// `None` if it isn't a valid Obsidian `#tag`.
pub fn normalize_tag(raw: &str) -> Option<String> {
    let tag = raw.trim().trim_start_matches('#').trim().to_lowercase();
    if tag.is_empty() || tag.chars().count() > 40 {
        return None;
    }
    if !tag
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
    {
        return None;
    }
    // Obsidian ignores pure-numeric tags like #123.
    if !tag
        .chars()
        .any(|c| c.is_alphabetic() || matches!(c, '_' | '-'))
    {
        return None;
    }
    if tag.starts_with('/') || tag.ends_with('/') || tag.contains("//") {
        return None;
    }
    Some(tag)
}

/// How a list's tag reads in the sidebar ("project" → "Projects").
pub fn list_name(tag: &str) -> String {
    match tag {
        "project" => "Projects".into(),
        "exam" => "Exams".into(),
        "eval" => "Evals".into(),
        t => {
            let mut c = t.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Everything kept in `Tasks.md`: active tasks, empty custom lists (saved in
/// an HTML comment so Obsidian hides it while syncing across posts), and
/// archived lines under `## Archive` (preserved verbatim).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TasksDoc {
    pub tasks: Vec<Task>,
    /// Extra `#tag` lists remembered even when they have no tasks yet.
    pub lists: Vec<String>,
    /// Raw lines under `## Archive` so clearing Done never loses history.
    pub archive: Vec<String>,
}

/// "47m", "1h 05m".
pub fn short_time(secs: u64) -> String {
    let m = secs / 60;
    if m < 60 {
        format!("{m}m")
    } else {
        format!("{}h {:02}m", m / 60, m % 60)
    }
}

fn parse_time(s: &str) -> u64 {
    let mut total = 0;
    for part in s.split_whitespace() {
        if let Some(h) = part.strip_suffix('h') {
            total += h.parse::<u64>().unwrap_or(0) * 3600;
        } else if let Some(m) = part.strip_suffix('m') {
            total += m.parse::<u64>().unwrap_or(0) * 60;
        } else if let Some(s) = part.strip_suffix('s') {
            total += s.parse::<u64>().unwrap_or(0);
        }
    }
    total
}

/// Time spent as written in `Tasks.md`: minutes as `short_time` shows them,
/// plus any leftover seconds, so a reload doesn't lose them.
fn spent_text(secs: u64) -> String {
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s}s"),
        (_, 0) => short_time(secs),
        (_, s) => format!("{} {s}s", short_time(secs)),
    }
}

/// Splits `title 📅 date ⏱ time` in either order into (title, date, time).
fn split_markers(rest: &str) -> (&str, &str, &str) {
    let date_at = rest.find('📅');
    let time_at = rest.find('⏱');
    let first = [date_at, time_at].into_iter().flatten().min();
    let title = first.map_or(rest, |i| &rest[..i]);
    // A marker's value runs to the other marker, or to the end.
    let value = |at: Option<usize>, mark: char, other: Option<usize>| -> &str {
        let Some(i) = at else { return "" };
        let start = i + mark.len_utf8();
        let end = other.filter(|&o| o > i).unwrap_or(rest.len());
        &rest[start..end]
    };
    (
        title,
        value(date_at, '📅', time_at),
        value(time_at, '⏱', date_at),
    )
}

/// Reads `Tasks.md`, including any saved empty lists comment and `## Archive`
/// lines. Lines it doesn't understand outside `## Archive` are skipped.
pub fn parse_tasks_doc(text: &str) -> TasksDoc {
    let mut doc = TasksDoc::default();
    let mut section = Section::Next;
    let mut in_archive = false;
    for raw in text.lines() {
        let indented = raw.starts_with('\t') || raw.starts_with("  ");
        let line = raw.trim();
        if let Some(h) = line.strip_prefix("## ") {
            let name = h.trim().to_lowercase();
            if name == "archive" {
                in_archive = true;
            } else {
                in_archive = false;
                section = match name.as_str() {
                    "now" | "in progress" => Section::Now,
                    "done" => Section::Done,
                    _ => Section::Next,
                };
            }
            continue;
        }
        if in_archive {
            doc.archive.push(raw.to_string());
            continue;
        }
        // Empty custom lists live in an HTML comment (`<!-- lists: a, b -->`),
        // which Obsidian hides in Reading view and its Tasks plugin ignores.
        if let Some(inner) = line
            .strip_prefix("<!--")
            .and_then(|s| s.strip_suffix("-->"))
        {
            let trimmed = inner.trim();
            if let Some(rest) = trimmed
                .strip_prefix("lists:")
                .or_else(|| trimmed.strip_prefix("Lists:"))
            {
                for part in rest.split([',', ' ']) {
                    if let Some(tag) = normalize_tag(part) {
                        if !DEFAULT_LISTS.contains(&tag.as_str()) && !doc.lists.contains(&tag) {
                            doc.lists.push(tag);
                        }
                    }
                }
                continue;
            }
        }
        let (done, rest) = if let Some(r) = line.strip_prefix("- [ ] ") {
            (false, r)
        } else if let Some(r) = line
            .strip_prefix("- [x] ")
            .or_else(|| line.strip_prefix("- [X] "))
        {
            (true, r)
        } else {
            continue;
        };
        if indented {
            if let Some(t) = doc.tasks.last_mut() {
                t.steps.push((rest.trim().to_string(), done));
            }
            continue;
        }
        // "title #tag 📅 date ⏱ 47m", the two markers in either order.
        let (rest, date, time) = split_markers(rest);
        let spent = parse_time(time);
        let date = date.trim().to_string();
        let mut list = None;
        let mut words = Vec::new();
        for w in rest.split_whitespace() {
            match w.strip_prefix('#').and_then(normalize_tag) {
                Some(tag) if list.is_none() => list = Some(tag),
                _ => words.push(w),
            }
        }
        let title = words.join(" ");
        if title.is_empty() {
            continue;
        }
        doc.tasks.push(Task {
            id: doc.tasks.len() as u64,
            title,
            // A ticked task belongs in Done wherever it was written.
            section: if done { Section::Done } else { section },
            list,
            date,
            spent,
            steps: Vec::new(),
        });
    }
    // Trim blank lines at the edges of ## Archive so round-tripping stays tidy.
    while doc.archive.first().is_some_and(|l| l.trim().is_empty()) {
        doc.archive.remove(0);
    }
    while doc.archive.last().is_some_and(|l| l.trim().is_empty()) {
        doc.archive.pop();
    }
    doc
}

/// Reads `Tasks.md`. Lines it doesn't understand are skipped.
pub fn parse_tasks(text: &str) -> Vec<Task> {
    parse_tasks_doc(text).tasks
}

/// Formats one task (and its indented steps) as Markdown lines.
pub fn format_task_lines(t: &Task, done: bool) -> Vec<String> {
    let mut lines = Vec::with_capacity(1 + t.steps.len());
    // The markers would split the title on the next read.
    let title = t.title.replace(['\r', '\n', '📅', '⏱'], " ");
    let mut line = format!("- [{}] {}", if done { "x" } else { " " }, title.trim());
    if let Some(l) = &t.list {
        if let Some(tag) = normalize_tag(l) {
            line.push_str(&format!(" #{tag}"));
        }
    }
    let date = t.date.replace(['\r', '\n', '⏱', '📅'], " ");
    let date = date.trim();
    if !date.is_empty() {
        line.push_str(&format!(" 📅 {date}"));
    }
    if t.spent > 0 {
        line.push_str(&format!(" ⏱ {}", spent_text(t.spent)));
    }
    lines.push(line);
    for (step, step_done) in &t.steps {
        let step = step.replace(['\r', '\n'], " ");
        let step = step.trim();
        if !step.is_empty() {
            lines.push(format!(
                "\t- [{}] {step}",
                if *step_done { "x" } else { " " }
            ));
        }
    }
    lines
}

/// Writes `Tasks.md` including any saved custom lists comment and `## Archive`.
pub fn format_tasks_doc(doc: &TasksDoc) -> String {
    let mut out = String::from("# Tasks\n");
    let mut custom_lists: Vec<String> = doc
        .lists
        .iter()
        .filter_map(|l| normalize_tag(l))
        .filter(|l| !DEFAULT_LISTS.contains(&l.as_str()))
        .collect();
    custom_lists.sort();
    custom_lists.dedup();
    if !custom_lists.is_empty() {
        out.push_str(&format!("<!-- lists: {} -->\n", custom_lists.join(", ")));
    }
    for s in Section::ALL {
        out.push_str(&format!("\n## {}\n", s.name()));
        for t in doc.tasks.iter().filter(|t| t.section == s) {
            for line in format_task_lines(t, s == Section::Done) {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }
    if !doc.archive.is_empty() {
        out.push_str("\n## Archive\n");
        for line in &doc.archive {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Writes `Tasks.md`.
pub fn format_tasks(tasks: &[Task]) -> String {
    format_tasks_doc(&TasksDoc {
        tasks: tasks.to_vec(),
        lists: Vec::new(),
        archive: Vec::new(),
    })
}

/// Toggles a Markdown checkbox (`- [ ] ` ↔ `- [x] `) on line `line_idx`
/// (0-based), preserving indentation, the rest of the line, and line endings.
/// Returns `None` if that line isn't a checkbox.
pub fn toggle_checkbox_line(text: &str, line_idx: usize) -> Option<String> {
    let mut offset = 0;
    for (i, seg) in text.split_inclusive('\n').enumerate() {
        if i == line_idx {
            let indent = seg.len() - seg.trim_start_matches([' ', '\t']).len();
            let rest = &seg[indent..];
            let replacement = if rest.starts_with("- [ ] ") {
                "- [x] "
            } else if rest.starts_with("- [x] ") || rest.starts_with("- [X] ") {
                "- [ ] "
            } else {
                return None;
            };
            let start = offset + indent;
            let end = start + 6;
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..start]);
            out.push_str(replacement);
            out.push_str(&text[end..]);
            return Some(out);
        }
        offset += seg.len();
    }
    None
}

/// One note: a `.md` file in the Focus folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The file's name without `.md`.
    pub name: String,
    pub text: String,
    pub modified: Option<SystemTime>,
    /// Set when the file couldn't be read as UTF-8; kept listed so links
    /// won't create a new note over it, and refused by the editor and saver.
    pub read_only: bool,
}

impl Note {
    pub fn file(&self) -> String {
        format!("{}.md", self.name)
    }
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

/// Every note in `dir`, the most recently changed first.
pub fn load_notes(dir: &Path) -> io::Result<Vec<Note>> {
    fs::create_dir_all(dir)?;
    let mut notes = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".md"))
        else {
            continue;
        };
        if name == TASKS_FILE.trim_end_matches(".md") || !path.is_file() {
            continue;
        }
        let (text, read_only) = match fs::read_to_string(&path) {
            Ok(text) => (text, false),
            Err(_) => (String::new(), true),
        };
        notes.push(Note {
            name: name.to_string(),
            text,
            modified: e.metadata().and_then(|m| m.modified()).ok(),
            read_only,
        });
    }
    notes.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.name.cmp(&b.name)));
    Ok(notes)
}

/// Writes a file whole, through a temporary file, so a crash never leaves
/// half a note. Returns the new modification time.
pub fn write(dir: &Path, file: &str, text: &str) -> io::Result<Option<SystemTime>> {
    fs::create_dir_all(dir)?;
    let path = dir.join(file);
    let tmp = dir.join(format!(".{file}.sauron-tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &path)?;
    Ok(fs::metadata(&path).and_then(|m| m.modified()).ok())
}

/// When a file last changed (`None` when it doesn't exist).
pub fn modified(dir: &Path, file: &str) -> Option<SystemTime> {
    fs::metadata(dir.join(file)).and_then(|m| m.modified()).ok()
}

/// A name for a new note that no note has yet ("Untitled", "Untitled 2"…).
pub fn new_note_name(notes: &[Note]) -> String {
    let taken = |n: &str| notes.iter().any(|x| x.name.eq_ignore_ascii_case(n));
    if !taken("Untitled") {
        return "Untitled".into();
    }
    (2..)
        .map(|i| format!("Untitled {i}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// Copies the `.md` files of `from` that `to` doesn't have yet (connecting a
/// vault): nothing is overwritten and the originals stay. Returns how many.
pub fn copy_missing(from: &Path, to: &Path) -> io::Result<usize> {
    if !from.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(to)?;
    let mut n = 0;
    for e in fs::read_dir(from)? {
        let path = e?.path();
        let Some(name) = path.file_name() else {
            continue;
        };
        if path.extension().is_some_and(|x| x == "md") && !to.join(name).exists() {
            fs::copy(&path, to.join(name))?;
            n += 1;
        }
    }
    Ok(n)
}

/// The link that opens a note in Obsidian.
pub fn obsidian_uri(vault: &Path, note_file: &str) -> String {
    fn enc(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }
    let name = vault
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!(
        "obsidian://open?vault={}&file={}",
        enc(&name),
        enc(&format!("{VAULT_FOLDER}/{note_file}"))
    )
}

/// `[[links]]` in a note's text, without the brackets (and any `|alias`).
/// The note a link's inside points at: `Ideas` for `Ideas#Step 1|see`.
/// A `#heading` or `^block` names a place in the note, not another note.
pub fn link_target(inner: &str) -> &str {
    let target = inner.split('|').next().unwrap_or(inner);
    target.split(['#', '^']).next().unwrap_or(target).trim()
}

pub fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find("[[") {
        let after = &rest[a + 2..];
        let Some(b) = after.find("]]") else { break };
        let target = link_target(&after[..b]);
        if !target.is_empty() {
            out.push(target.to_string());
        }
        rest = &after[b + 2..];
    }
    out
}

/// Why `name` can't be a note's name (`None`: it can). `current` is the
/// note being renamed, if any.
pub fn name_problem(name: &str, notes: &[Note], current: Option<&str>) -> Option<&'static str> {
    let n = name.trim();
    if n.is_empty() {
        return Some("A note needs a name.");
    }
    if n.chars().any(|c| {
        matches!(
            c,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']'
        )
    }) || n.starts_with('.')
    {
        return Some("Names can't have / \\ : * ? \" < > | # ^ [ ] or start with a dot.");
    }
    if n.eq_ignore_ascii_case(TASKS_FILE.trim_end_matches(".md")) {
        return Some("Tasks is taken by your task list.");
    }
    if n.chars().count() > 120 {
        return Some("That name is too long.");
    }
    let taken = notes.iter().any(|x| {
        x.name.eq_ignore_ascii_case(n) && current.is_none_or(|c| !c.eq_ignore_ascii_case(&x.name))
    });
    if taken {
        return Some("Another note has that name.");
    }
    None
}

/// Renames a note's file. The new name must be free.
pub fn rename(dir: &Path, old: &str, new: &str) -> io::Result<()> {
    let from = dir.join(format!("{old}.md"));
    let to = dir.join(format!("{new}.md"));
    // Only a change of case on a case-insensitive disk may land on the same
    // file; anywhere else an existing file is another note.
    let same_file = |a: &Path, b: &Path| {
        use std::os::unix::fs::MetadataExt;
        matches!((fs::metadata(a), fs::metadata(b)), (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino())
    };
    if to.exists() && !same_file(&from, &to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a note has that name",
        ));
    }
    if from.exists() {
        fs::rename(from, to)?;
    }
    Ok(())
}

/// `text` with every `[[old]]` (and `[[old|alias]]`) pointing at `new`, as
/// Obsidian does when a note is renamed.
pub fn rename_links(text: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(a) = rest.find("[[") {
        out.push_str(&rest[..a]);
        let after = &rest[a + 2..];
        let Some(b) = after.find("]]") else {
            out.push_str(&rest[a..]);
            return out;
        };
        let inner = &after[..b];
        let (target, alias) = match inner.split_once('|') {
            Some((t, al)) => (t, Some(al)),
            None => (inner, None),
        };
        out.push_str("[[");
        // Keep a `#heading` or `^block` after the name.
        let anchor_at = target.find(['#', '^']).unwrap_or(target.len());
        if target[..anchor_at].trim().eq_ignore_ascii_case(old) {
            out.push_str(new);
            out.push_str(&target[anchor_at..]);
        } else {
            out.push_str(target);
        }
        if let Some(al) = alias {
            out.push('|');
            out.push_str(al);
        }
        out.push_str("]]");
        rest = &after[b + 2..];
    }
    out.push_str(rest);
    out
}

/// Moves a note to the Focus folder's `.trash` (where Obsidian keeps its
/// own trash), so a deleted note can still be got back. Returns where it
/// went (`None`: it was never saved).
pub fn trash(dir: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let from = dir.join(format!("{name}.md"));
    if !from.exists() {
        return Ok(None);
    }
    let bin = dir.join(".trash");
    fs::create_dir_all(&bin)?;
    let mut to = bin.join(format!("{name}.md"));
    let mut i = 2;
    while to.exists() {
        to = bin.join(format!("{name} {i}.md"));
        i += 1;
    }
    fs::rename(&from, &to)?;
    Ok(Some(to))
}

/// How many other notes link to `name`.
pub fn backlinks(notes: &[Note], name: &str) -> usize {
    notes
        .iter()
        .filter(|n| n.name != name && links(&n.text).iter().any(|l| l.eq_ignore_ascii_case(name)))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Tasks\n\n## To Do\n- [ ] Revise exam rank 03 #exam 📅 next week\n\n## In Progress\n- [ ] minishell: pipes #project 📅 Fri ⏱ 47m\n\t- [x] Split on |\n\t- [ ] fork + dup2\n\n## Done\n- [x] ft_printf %p #project ⏱ 38m\n";

    #[test]
    fn tasks_round_trip_through_markdown() {
        let t = parse_tasks(SAMPLE);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].section, Section::Next);
        assert_eq!(t[1].title, "minishell: pipes");
        assert_eq!(t[1].section, Section::Now);
        assert_eq!(t[1].list.as_deref(), Some("project"));
        assert_eq!(t[1].date, "Fri");
        assert_eq!(t[1].spent, 47 * 60);
        assert_eq!(t[1].steps.len(), 2);
        assert_eq!(t[1].next_step(), Some(1));
        assert_eq!(t[2].section, Section::Done);
        assert_eq!(format_tasks(&t), SAMPLE);
    }

    #[test]
    fn hand_written_lines_are_read_kindly() {
        // Obsidian edits: a ticked line outside Done, a line without a
        // section, junk lines.
        let t = parse_tasks("- [ ] loose task\nsome text\n## Now\n- [x] finished here\n- [ ]   \n");
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].section, Section::Next);
        assert_eq!(t[1].section, Section::Done);
    }

    #[test]
    fn notes_links_and_backlinks() {
        assert_eq!(
            links("see [[A]] and [[B|the b]] but not [[]]"),
            vec!["A", "B"]
        );
        let n = |name: &str, text: &str| Note {
            name: name.into(),
            text: text.into(),
            modified: None,
            read_only: false,
        };
        let notes = vec![n("A", "x"), n("B", "[[A]]"), n("C", "[[a]] [[B]]")];
        assert_eq!(backlinks(&notes, "A"), 2);
        assert_eq!(backlinks(&notes, "C"), 0);
        assert_eq!(new_note_name(&notes), "Untitled");
        let mut more = notes.clone();
        more.push(n("Untitled", ""));
        assert_eq!(new_note_name(&more), "Untitled 2");
    }

    #[test]
    fn rename_and_trash_keep_links_and_files() {
        let n = |name: &str| Note {
            name: name.into(),
            text: String::new(),
            modified: None,
            read_only: false,
        };
        let notes = vec![n("Plans"), n("Ideas")];
        assert!(name_problem("", &notes, None).is_some());
        assert!(name_problem("a/b", &notes, None).is_some());
        assert!(name_problem("tasks", &notes, None).is_some());
        assert!(name_problem("ideas", &notes, None).is_some());
        assert!(name_problem("IDEAS", &notes, Some("Ideas")).is_none());
        assert!(name_problem("Goals", &notes, None).is_none());
        assert_eq!(
            rename_links(
                "see [[Ideas]], [[ideas|these]] and [[Other]]",
                "Ideas",
                "Plans"
            ),
            "see [[Plans]], [[Plans|these]] and [[Other]]"
        );
        let dir = std::env::temp_dir().join(format!("sauron-focus-rn-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write(&dir, "Ideas.md", "x").unwrap();
        rename(&dir, "Ideas", "Plans").unwrap();
        assert!(dir.join("Plans.md").is_file() && !dir.join("Ideas.md").exists());
        let gone = trash(&dir, "Plans").unwrap().unwrap();
        assert!(gone.ends_with(".trash/Plans.md") && !dir.join("Plans.md").exists());
        write(&dir, "Plans.md", "y").unwrap();
        assert!(trash(&dir, "Plans")
            .unwrap()
            .unwrap()
            .ends_with(".trash/Plans 2.md"));
        assert_eq!(trash(&dir, "Never saved").unwrap(), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_live_in_the_folder_and_connecting_copies() {
        let base = std::env::temp_dir().join(format!("sauron-focus-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let local = folder(&base, None);
        assert!(load_notes(&local).unwrap().is_empty(), "no note is made up");
        write(&local, "Scratchpad.md", "hello").unwrap();
        write(&local, "Ideas.md", "[[Scratchpad]]").unwrap();
        write(&local, TASKS_FILE, SAMPLE).unwrap();
        // Newest first: Ideas was changed last.
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(local.join("Ideas.md"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        let notes = load_notes(&local).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].name, "Ideas");
        assert_eq!(notes[1].text, "hello");
        // A vault.
        let vault = base.join("Brain");
        fs::create_dir_all(vault.join(".obsidian")).unwrap();
        assert!(is_vault(&vault));
        let there = folder(&base, Some(&vault));
        write(&there, "Ideas.md", "already here").unwrap();
        assert_eq!(copy_missing(&local, &there).unwrap(), 2);
        assert_eq!(
            fs::read_to_string(there.join("Ideas.md")).unwrap(),
            "already here"
        );
        assert!(local.join("Scratchpad.md").exists());
        assert_eq!(
            obsidian_uri(&vault, "My note.md"),
            "obsidian://open?vault=Brain&file=Sauron%2FMy%20note.md"
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn tasks_doc_round_trips_custom_lists_and_archive() {
        let md = "\
# Tasks
<!-- lists: reading, side-project -->

## To Do

## In Progress
- [ ] Write lexer #project 📅 Fri ⏱ 30m
\t- [x] Token enum
\t- [ ] Quotes

## Done

## Archive
- [x] Old task #reading ⏱ 25m
\t- [x] Chapter 1
";
        let doc = parse_tasks_doc(md);
        assert_eq!(doc.lists, vec!["reading", "side-project"]);
        assert_eq!(doc.tasks.len(), 1);
        assert_eq!(doc.tasks[0].title, "Write lexer");
        assert_eq!(
            doc.archive,
            vec!["- [x] Old task #reading ⏱ 25m", "\t- [x] Chapter 1"]
        );
        assert_eq!(format_tasks_doc(&doc), md);
    }

    #[test]
    fn normalize_tag_checks_obsidian_rules() {
        assert_eq!(normalize_tag("#Reading"), Some("reading".into()));
        assert_eq!(
            normalize_tag("side-project/v2"),
            Some("side-project/v2".into())
        );
        assert_eq!(normalize_tag(""), None);
        assert_eq!(normalize_tag("#123"), None);
        assert_eq!(normalize_tag("two words"), None);
        assert_eq!(normalize_tag("/leading"), None);
    }

    #[test]
    fn toggle_checkbox_line_preserves_indentation_and_other_lines() {
        let md = "# Notes\n- [ ] first\n\t- [x] nested\n  - [X] upper\nplain";
        let a = toggle_checkbox_line(md, 1).unwrap();
        assert_eq!(
            a,
            "# Notes\n- [x] first\n\t- [x] nested\n  - [X] upper\nplain"
        );
        let b = toggle_checkbox_line(&a, 2).unwrap();
        assert_eq!(
            b,
            "# Notes\n- [x] first\n\t- [ ] nested\n  - [X] upper\nplain"
        );
        let c = toggle_checkbox_line(&b, 3).unwrap();
        assert_eq!(
            c,
            "# Notes\n- [x] first\n\t- [ ] nested\n  - [ ] upper\nplain"
        );
        assert_eq!(toggle_checkbox_line(md, 0), None);
        assert_eq!(toggle_checkbox_line(md, 4), None);
        assert_eq!(toggle_checkbox_line(md, 99), None);
    }

    #[test]
    fn markers_in_either_order_and_seconds_survive_a_round_trip() {
        let t = &parse_tasks("## Now\n- [ ] Exam ⏱ 30m 📅 Fri\n")[0];
        assert_eq!(
            (t.title.as_str(), t.date.as_str(), t.spent),
            ("Exam", "Fri", 1800)
        );
        let task = Task {
            id: 0,
            title: "Meet 📅 later ⏱ soon".into(),
            section: Section::Now,
            list: None,
            date: "Mon".into(),
            spent: 95,
            steps: Vec::new(),
        };
        let back = &parse_tasks(&format_tasks(&[task]))[0];
        assert_eq!(back.date, "Mon");
        assert_eq!(back.spent, 95);
        assert!(!back.title.contains('📅') && !back.title.contains('⏱'));
        let short = Task {
            spent: 42,
            ..back.clone()
        };
        assert_eq!(parse_tasks(&format_tasks(&[short]))[0].spent, 42);
    }

    #[test]
    fn heading_and_block_links_point_at_their_note() {
        assert_eq!(
            links("see [[Ideas#Step 1]] and [[Ideas^abc|here]]"),
            vec!["Ideas", "Ideas"]
        );
        assert_eq!(
            rename_links(
                "[[Ideas#Step 1|go]] [[Ideas]] [[Other#x]]",
                "Ideas",
                "Plans"
            ),
            "[[Plans#Step 1|go]] [[Plans]] [[Other#x]]"
        );
    }

    #[test]
    fn renaming_onto_a_case_twin_refuses_to_overwrite_it() {
        let dir = std::env::temp_dir().join(format!("sg-focus-case-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Ideas.md"), "upper").unwrap();
        fs::write(dir.join("ideas.md"), "lower").unwrap();
        assert!(rename(&dir, "Ideas", "ideas").is_err());
        assert_eq!(fs::read_to_string(dir.join("ideas.md")).unwrap(), "lower");
        // A plain change of case with no twin still works.
        fs::remove_file(dir.join("ideas.md")).unwrap();
        rename(&dir, "Ideas", "ideas").unwrap();
        assert_eq!(fs::read_to_string(dir.join("ideas.md")).unwrap(), "upper");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_notes_marks_non_utf8_note_read_only_without_dropping_it() {
        let dir = std::env::temp_dir().join(format!("sg-focus-ro-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Good.md"), "hello").unwrap();
        let raw = [0xff, 0xfe, 0x00, 0x61];
        fs::write(dir.join("Binary.md"), raw).unwrap();

        let notes = load_notes(&dir).unwrap();
        let good = notes.iter().find(|n| n.name == "Good").unwrap();
        assert_eq!(good.text, "hello");
        assert!(!good.read_only);

        let bin = notes.iter().find(|n| n.name == "Binary").unwrap();
        assert_eq!(bin.text, "");
        assert!(bin.read_only);

        fs::remove_dir_all(&dir).unwrap();
    }
}
