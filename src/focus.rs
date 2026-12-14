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
    /// Optional multi-line description saved as indented `\t> ...` lines.
    pub description: String,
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
        if indented {
            if let Some(desc_line) = line.strip_prefix("> ").or_else(|| line.strip_prefix('>')) {
                if let Some(t) = doc.tasks.last_mut() {
                    if !t.description.is_empty() {
                        t.description.push('\n');
                    }
                    t.description.push_str(desc_line);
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
        // A lone hashtag is a valid title. When the title itself is a
        // hashtag, the following hashtag is the list written by the editor.
        let mut words: Vec<_> = rest.split_whitespace().collect();
        let list = if words.len() > 1 {
            let tag = |word: &str| word.strip_prefix('#').and_then(normalize_tag);
            let idx = if words.len() == 2 && tag(words[1]).is_some() {
                Some(1)
            } else {
                words.iter().position(|w| tag(w).is_some())
            };
            idx.and_then(|i| tag(words.remove(i)))
        } else {
            None
        };
        let title = words.join(" ");
        if title.is_empty() {
            continue;
        }
        doc.tasks.push(Task {
            id: doc.tasks.len() as u64,
            title,
            description: String::new(),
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
    if !t.description.trim().is_empty() {
        for dline in t.description.lines() {
            lines.push(format!("\t> {}", dline.trim_end()));
        }
    }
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

/// Contents seen at load or after our last successful write. An unreadable
/// file must never be treated as a new one, even after a failed reload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Revision {
    #[default]
    Missing,
    Unreadable,
    Saved([u8; 32]),
}

impl Revision {
    pub fn of(text: &str) -> Self {
        use sha2::{Digest, Sha256};
        Self::Saved(Sha256::digest(text.as_bytes()).into())
    }

    /// Check the original contents before replacing a Markdown file. Comparing
    /// bytes also catches two edits within one filesystem timestamp.
    pub fn save(&mut self, dir: &Path, file: &str, text: &str) -> io::Result<Option<SystemTime>> {
        let on_disk = match fs::read_to_string(dir.join(file)) {
            Ok(s) => Self::of(&s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::Missing,
            Err(e) => return Err(e),
        };
        let next = Self::of(text);
        if on_disk != *self && on_disk != next {
            return Err(io::Error::other(
                "file changed elsewhere. Keep a copy of your edits before reloading.",
            ));
        }
        let stamp = if on_disk == next {
            modified(dir, file)
        } else {
            write(dir, file, text)?
        };
        *self = next;
        Ok(stamp)
    }
}

/// One note: a `.md` file in the Focus folder, or in a folder inside it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note {
    /// The file's name without `.md`.
    pub name: String,
    /// The folder it's in, from the Focus folder (`School/C`); empty at the
    /// top.
    pub folder: String,
    pub text: String,
    pub modified: Option<SystemTime>,
    pub revision: Revision,
    /// Set when the file couldn't be read as UTF-8; kept listed so links
    /// won't create a new note over it, and refused by the editor and saver.
    pub read_only: bool,
}

impl Note {
    /// Where it is, from the Focus folder, without `.md`: `School/Exam plan`.
    pub fn path(&self) -> String {
        if self.folder.is_empty() {
            self.name.clone()
        } else {
            format!("{}/{}", self.folder, self.name)
        }
    }

    pub fn file(&self) -> String {
        format!("{}.md", self.path())
    }
}

/// Makes the Focus folder an Obsidian-style vault (a `.obsidian` folder),
/// so it opens in Obsidian as it is, should you ever want to.
pub fn ensure_vault(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir.join(".obsidian"))
}

/// Splits what's typed in the name field, `School/Exam plan`, into the
/// folder and the name. A trailing `/` leaves the name empty so validation
/// refuses it instead of silently dropping the slash.
pub fn split_path(typed: &str) -> (String, String) {
    let trimmed = typed.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(dir) = trimmed.strip_suffix('/') {
        let folders: Vec<&str> = dir
            .split('/')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        return (folders.join("/"), String::new());
    }
    let parts: Vec<&str> = trimmed
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    match parts.split_last() {
        Some((name, folders)) => (folders.join("/"), (*name).to_string()),
        None => (String::new(), String::new()),
    }
}

/// Why `folder` can't hold notes (`None`: it can).
pub fn folder_problem(folder: &str) -> Option<&'static str> {
    if folder.is_empty() {
        return None;
    }
    let bad = folder.split('/').any(|part| {
        part.is_empty()
            || part.starts_with('.')
            || part.chars().count() > 120
            || part.chars().any(|c| {
                c.is_control()
                    || matches!(
                        c,
                        '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']'
                    )
            })
    });
    if bad {
        return Some(
            "Folder names can't be empty, start with a dot, or have \\ : * ? \" < > | # ^ [ ]",
        );
    }
    if folder.split('/').count() > 8 {
        return Some("That's too many folders deep.");
    }
    None
}

/// The note a `[[link]]` points at: by name, or by its path for
/// `[[School/Exam plan]]`.
pub fn find_note(notes: &[Note], target: &str) -> Option<usize> {
    let target = target.trim().trim_end_matches(".md");
    notes
        .iter()
        .position(|n| n.path().eq_ignore_ascii_case(target))
        .or_else(|| {
            notes
                .iter()
                .position(|n| n.name.eq_ignore_ascii_case(target))
        })
}

/// Every folder notes are in (including parent folders that only hold
/// subfolders), sorted in tree order, each once.
pub fn folders(notes: &[Note]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in notes {
        if n.folder.is_empty() {
            continue;
        }
        let mut cur = n.folder.as_str();
        loop {
            out.push(cur.to_string());
            match cur.rsplit_once('/') {
                Some((parent, _)) => cur = parent,
                None => break,
            }
        }
    }
    out.sort_by_key(|f| f.split('/').map(str::to_lowercase).collect::<Vec<String>>());
    out.dedup();
    out
}

/// Whether `note` sits directly inside `folder` or inside one of its
/// subfolders.
pub fn note_in_folder(note: &Note, folder: &str) -> bool {
    folder_in_folder(&note.folder, folder)
}

/// Whether `path` is `folder` itself or a subfolder inside it.
pub fn folder_in_folder(path: &str, folder: &str) -> bool {
    !folder.is_empty()
        && (path == folder
            || path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/')))
}

/// Rewrites `path` when `old` is renamed or moved to `new` (`Some` only when
/// `path` is `old` or sits inside `old`).
pub fn rebase_folder_path(path: &str, old: &str, new: &str) -> Option<String> {
    if path == old {
        Some(new.to_string())
    } else {
        path.strip_prefix(old)
            .and_then(|rest| rest.strip_prefix('/'))
            .map(|rest| format!("{new}/{rest}"))
    }
}

/// Why moving or renaming folder `old` to `new` isn't allowed (`None`: it is).
pub fn folder_move_problem(
    old: &str,
    new: &str,
    existing_folders: &[String],
    dir: &Path,
) -> Option<&'static str> {
    if old.is_empty() || new.is_empty() {
        return Some("A folder needs a name.");
    }
    if let Some(why) = folder_problem(new) {
        return Some(why);
    }
    if new != old && folder_in_folder(new, old) {
        return Some("Can't move a folder into itself.");
    }
    for f in existing_folders {
        if let Some(rebased) = rebase_folder_path(f, old, new) {
            if let Some(why) = folder_problem(&rebased) {
                return Some(why);
            }
        }
    }
    let taken = existing_folders
        .iter()
        .any(|f| f.eq_ignore_ascii_case(new) && !f.eq_ignore_ascii_case(old));
    if taken {
        return Some("Another folder has that name.");
    }
    let from = dir.join(old);
    let to = dir.join(new);
    if to.exists() && !same_inode(&from, &to) {
        return Some("Another folder has that name.");
    }
    None
}

/// Every strict parent folder of `folder`, outermost first (`School/C/Labs`
/// gives `["School", "School/C"]`).
pub fn ancestor_folders(folder: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut cur = folder;
    while let Some((parent, _)) = cur.rsplit_once('/') {
        out.push(parent);
        cur = parent;
    }
    out.reverse();
    out
}

/// One quick-switcher result: a note, or a heading inside one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jump {
    pub note: usize,
    pub heading: Option<String>,
}

/// What the quick switcher shows for `query`: notes whose name starts with
/// it, then whose name or folder holds it, then headings that hold it.
/// With nothing typed, the notes most recently changed. At most `limit`.
pub fn jumps(notes: &[Note], query: &str, limit: usize) -> Vec<Jump> {
    let q = query.trim().to_lowercase();
    let note = |i: usize| Jump {
        note: i,
        heading: None,
    };
    if q.is_empty() {
        let mut order: Vec<usize> = (0..notes.len()).collect();
        order.sort_by(|&a, &b| notes[b].modified.cmp(&notes[a].modified));
        return order.into_iter().take(limit).map(note).collect();
    }
    let mut ranked: Vec<(u8, Jump)> = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        let name = n.name.to_lowercase();
        if name.starts_with(&q) {
            ranked.push((0, note(i)));
        } else if name.contains(&q) || n.path().to_lowercase().contains(&q) {
            ranked.push((1, note(i)));
        }
    }
    for (i, n) in notes.iter().enumerate() {
        for line in n.text.lines() {
            let Some(h) = line.strip_prefix('#') else {
                continue;
            };
            let h = h.trim_start_matches('#');
            // `#tag` isn't a heading: a heading has a space after its #s.
            if !h.starts_with(' ') {
                continue;
            }
            let h = h.trim();
            if !h.is_empty() && h.to_lowercase().contains(&q) && !h.eq_ignore_ascii_case(&n.name) {
                ranked.push((
                    2,
                    Jump {
                        note: i,
                        heading: Some(h.to_string()),
                    },
                ));
            }
        }
    }
    ranked.sort_by_key(|(rank, j)| (*rank, notes[j.note].name.to_lowercase()));
    ranked.into_iter().take(limit).map(|(_, j)| j).collect()
}

/// How many `[[links]]` all the notes hold together.
pub fn link_count(notes: &[Note]) -> usize {
    notes.iter().map(|n| links(&n.text).len()).sum()
}

/// How many `.md` files are under `dir` (its dot-folders left out).
pub fn count_md(dir: &Path) -> usize {
    fn walk(dir: &Path, depth: usize) -> usize {
        let Ok(rd) = fs::read_dir(dir) else { return 0 };
        rd.filter_map(Result::ok)
            .map(|e| {
                let path = e.path();
                let hidden = e.file_name().to_string_lossy().starts_with('.');
                // Never through a link: it could lead out of the notes folder.
                let kind = e.file_type().ok();
                if hidden {
                    0
                } else if kind.is_some_and(|t| t.is_dir()) && depth < 8 {
                    walk(&path, depth + 1)
                } else {
                    usize::from(
                        kind.is_some_and(|t| t.is_file())
                            && path.extension().is_some_and(|x| x == "md"),
                    )
                }
            })
            .sum()
    }
    walk(dir, 0)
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

/// Every note in `dir` and the folders inside it (not dot-folders such as
/// `.obsidian` and `.trash`), the most recently changed first.
pub fn load_notes(dir: &Path) -> io::Result<Vec<Note>> {
    fs::create_dir_all(dir)?;
    let mut notes = Vec::new();
    load_into(dir, "", 0, &mut notes)?;
    notes.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.name.cmp(&b.name)));
    Ok(notes)
}

fn load_into(dir: &Path, folder: &str, depth: usize, notes: &mut Vec<Note>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file.starts_with('.') {
            continue;
        }
        // Real folders and files only: a link could lead out of the notes
        // folder, and saving would then write outside it.
        let Ok(kind) = e.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if depth < 8 {
                let inner = if folder.is_empty() {
                    file.to_string()
                } else {
                    format!("{folder}/{file}")
                };
                // A folder that can't be read is left out, not an error.
                let _ = load_into(&path, &inner, depth + 1, notes);
            }
            continue;
        }
        let Some(name) = file.strip_suffix(".md") else {
            continue;
        };
        if folder.is_empty() && name == TASKS_FILE.trim_end_matches(".md") {
            continue;
        }
        let (text, read_only) = match fs::read_to_string(&path) {
            Ok(text) => (text, false),
            Err(_) => (String::new(), true),
        };
        notes.push(Note {
            revision: if read_only {
                Revision::Unreadable
            } else {
                Revision::of(&text)
            },
            name: name.to_string(),
            folder: folder.to_string(),
            text,
            modified: e.metadata().and_then(|m| m.modified()).ok(),
            read_only,
        });
    }
    Ok(())
}

/// Every folder under `dir` (not hidden ones like `.obsidian` or `.trash`),
/// as paths from it, empty ones included: a folder can exist before its
/// first note.
pub fn load_folders(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, folder: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // Not through links: a folder is a real directory here.
            let real_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if name.starts_with('.') || !real_dir || depth >= 8 {
                continue;
            }
            let inner = if folder.is_empty() {
                name.to_string()
            } else {
                format!("{folder}/{name}")
            };
            walk(&path, &inner, depth + 1, out);
            out.push(inner);
        }
    }
    let mut out = Vec::new();
    walk(dir, "", 0, &mut out);
    out
}

/// Every folder to show: those holding notes and those made empty, each
/// once, parents included, in tree order.
pub fn all_folders(notes: &[Note], extra: &[String]) -> Vec<String> {
    let mut out = folders(notes);
    for f in extra {
        let mut cur = f.as_str();
        loop {
            out.push(cur.to_string());
            match cur.rsplit_once('/') {
                Some((parent, _)) => cur = parent,
                None => break,
            }
        }
    }
    out.sort_by_key(|f| f.split('/').map(str::to_lowercase).collect::<Vec<String>>());
    out.dedup();
    out
}

/// Makes a folder (and its parents) under `dir`, for notes to go in later.
fn outside() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "not a path inside the notes folder",
    )
}

/// `rel` under `dir`, only through real folders: no absolute path, no `..`
/// or empty part, and no link anywhere along it (the last part may not
/// exist yet). Everything that writes, moves or deletes a note uses this.
fn inside(dir: &Path, rel: &str) -> io::Result<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\0') {
        return Err(outside());
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let mut cur = dir.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || *part == "." || *part == ".." {
            return Err(outside());
        }
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => return Err(outside()),
            Ok(m) if i + 1 < parts.len() && !m.is_dir() => return Err(outside()),
            _ => {}
        }
    }
    Ok(cur)
}

/// The trash folder, which must be a real folder (or not there yet).
fn trash_dir(dir: &Path) -> io::Result<PathBuf> {
    let bin = dir.join(".trash");
    match fs::symlink_metadata(&bin) {
        Ok(m) if !m.is_dir() || m.file_type().is_symlink() => Err(outside()),
        _ => Ok(bin),
    }
}

pub fn make_folder(dir: &Path, folder: &str) -> io::Result<()> {
    if let Some(why) = folder_problem(folder) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    fs::create_dir_all(inside(dir, folder)?)
}

/// Removes an empty folder. One that still holds anything is refused.
pub fn remove_folder(dir: &Path, folder: &str) -> io::Result<()> {
    if folder.is_empty() || folder_problem(folder).is_some() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a folder"));
    }
    fs::remove_dir(inside(dir, folder)?)
}

/// Renames or moves a folder under `dir` (`old` and `new` are relative paths
/// such as `School/C` and `Archive/C`). Refuses collisions and moving a folder
/// into itself.
pub fn rename_folder(dir: &Path, old: &str, new: &str) -> io::Result<()> {
    if old.is_empty()
        || new.is_empty()
        || folder_problem(old).is_some()
        || folder_problem(new).is_some()
        || (new != old && folder_in_folder(new, old))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid folder rename",
        ));
    }
    let from = inside(dir, old)?;
    let to = inside(dir, new)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if to.exists() && !same_inode(&from, &to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "another folder has that name",
        ));
    }
    if !from.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "folder no longer exists",
        ));
    }
    fs::rename(from, to)?;
    Ok(())
}

/// Writes a file whole, through a temporary file, so a crash never leaves
/// half a note. Returns the new modification time.
pub fn write(dir: &Path, file: &str, text: &str) -> io::Result<Option<SystemTime>> {
    let path = inside(dir, file)?;
    let parent = path.parent().unwrap_or(dir);
    fs::create_dir_all(parent)?;
    let base = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = parent.join(format!(".{base}.sauron-tmp"));
    fs::write(&tmp, text)?;
    if let Err(e) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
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

/// Why `(folder, name)` can't be a note's path (`None`: it can).
/// `current_path` is the note being renamed or moved, if any.
pub fn path_problem(
    folder: &str,
    name: &str,
    notes: &[Note],
    current_path: Option<&str>,
) -> Option<&'static str> {
    if let Some(p) = folder_problem(folder) {
        return Some(p);
    }
    let n = name.trim();
    if n.is_empty() {
        return Some("A note needs a name.");
    }
    if n.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']'
            )
    }) || n.starts_with('.')
    {
        return Some("Names can't have / \\ : * ? \" < > | # ^ [ ] or start with a dot.");
    }
    if folder.is_empty() && n.eq_ignore_ascii_case(TASKS_FILE.trim_end_matches(".md")) {
        return Some("Tasks is taken by your task list.");
    }
    if n.chars().count() > 120 {
        return Some("That name is too long.");
    }
    let candidate = if folder.is_empty() {
        n.to_string()
    } else {
        format!("{folder}/{n}")
    };
    let taken = notes.iter().any(|x| {
        x.path().eq_ignore_ascii_case(&candidate)
            && current_path.is_none_or(|c| !c.eq_ignore_ascii_case(&x.path()))
    });
    if taken {
        return Some("Another note has that name.");
    }
    None
}

/// Why `name` can't be a top-level note's name (`None`: it can). `current` is
/// the note being renamed, if any.
pub fn name_problem(name: &str, notes: &[Note], current: Option<&str>) -> Option<&'static str> {
    path_problem("", name, notes, current)
}

fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!((fs::metadata(a), fs::metadata(b)), (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino())
}

/// Renames a note's file, or moves it to another folder: `old` and `new`
/// are paths from the Focus folder without `.md` (`School/Exam plan`). The
/// new place must be free.
pub fn rename(dir: &Path, old: &str, new: &str) -> io::Result<()> {
    let from = inside(dir, &format!("{old}.md"))?;
    let to = inside(dir, &format!("{new}.md"))?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    // Only a change of case on a case-insensitive disk may land on the same
    // file; anywhere else an existing file is another note.
    if to.exists() && !same_inode(&from, &to) {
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

/// `text` with every explicit path link under `old_folder` (`[[School/Pipes]]`,
/// `[[School/C/Pipes#Heredoc|see]]`) rewritten to `new_folder`, keeping bare
/// `[[Pipes]]` links and sibling prefixes like `[[School-2/Note]]` intact.
pub fn rename_folder_links(text: &str, old_folder: &str, new_folder: &str) -> String {
    if old_folder.is_empty() || new_folder.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let prefix_len = old_folder.len();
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
        let anchor_at = target.find(['#', '^']).unwrap_or(target.len());
        let base = target[..anchor_at].trim();
        if base.len() > prefix_len
            && base.is_char_boundary(prefix_len)
            && base[..prefix_len].eq_ignore_ascii_case(old_folder)
            && base[prefix_len..].starts_with('/')
        {
            out.push_str(new_folder);
            out.push_str(&base[prefix_len..]);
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
pub fn trash(dir: &Path, path: &str) -> io::Result<Option<PathBuf>> {
    let from = inside(dir, &format!("{path}.md"))?;
    if !fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let bin = trash_dir(dir)?;
    fs::create_dir_all(&bin)?;
    let mut to = bin.join(format!("{name}.md"));
    let mut i = 2;
    while to.exists() {
        to = bin.join(format!("{name} {i}.md"));
        i += 1;
    }
    // Remember where it came from and its original name, so Restore can put it
    // back under the right name even if another folder trashed a same-named note.
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    let file = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let when = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let index_path = bin.join(TRASH_INDEX);
    let had_index = index_path.exists();
    // An index that exists but can't be read is never overwritten.
    let prev_index = read_trash_index(dir)?;
    let mut index = prev_index.clone();
    index.retain(|e| e.file != file);
    index.push(TrashEntry {
        file,
        folder: folder.to_string(),
        when,
        name: Some(name.to_string()),
    });
    // Record the trash metadata before moving the note so an unwritable index
    // fails cleanly without stranding the note in `.trash` without its folder.
    write_trash_index(dir, &index)?;
    if let Err(e) = fs::rename(&from, &to) {
        if had_index {
            let _ = write_trash_index(dir, &prev_index);
        } else {
            let _ = fs::remove_file(&index_path);
        }
        return Err(e);
    }
    Ok(Some(to))
}

/// Where Sauron notes each trashed note's folder and original name (a hidden
/// file in the trash, which Obsidian ignores):
/// `file\tfolder\tunix time[\toriginal name]` lines.
const TRASH_INDEX: &str = ".sauron-trash";

#[derive(Clone)]
struct TrashEntry {
    file: String,
    folder: String,
    when: u64,
    name: Option<String>,
}

fn read_trash_index(dir: &Path) -> io::Result<Vec<TrashEntry>> {
    let text = match fs::read_to_string(trash_dir(dir)?.join(TRASH_INDEX)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let file = p.next()?.to_string();
            let folder = p.next()?.to_string();
            let when = p.next()?.parse().ok()?;
            let name = p
                .next()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string);
            (!file.is_empty() && !file.contains('/') && folder_problem_or_top(&folder)).then_some(
                TrashEntry {
                    file,
                    folder,
                    when,
                    name,
                },
            )
        })
        .collect())
}

fn folder_problem_or_top(folder: &str) -> bool {
    folder.is_empty() || folder_problem(folder).is_none()
}

fn write_trash_index(dir: &Path, index: &[TrashEntry]) -> io::Result<()> {
    // A tab or a line break inside a field would break the rows, or forge one.
    let clean = |s: &str| !s.contains(['\t', '\r', '\n']);
    let text: String = index
        .iter()
        .filter(|e| clean(&e.file) && clean(&e.folder))
        .map(|e| match e.name.as_deref() {
            Some(name) if !name.contains(['\t', '\r', '\n']) => {
                format!("{}\t{}\t{}\t{name}\n", e.file, e.folder, e.when)
            }
            _ => format!("{}\t{}\t{}\n", e.file, e.folder, e.when),
        })
        .collect();
    write(&trash_dir(dir)?, TRASH_INDEX, &text).map(|_| ())
}

/// A note in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// Its file's name in the trash (`Exam plan 2.md`).
    pub file: String,
    /// The name it had, and the folder it was in (`""`: the top level;
    /// also for notes trashed before Sauron kept track, or by Obsidian).
    pub name: String,
    pub folder: String,
    /// When it was trashed, as far as known.
    pub when: Option<SystemTime>,
}

/// The notes in the trash, the most recently trashed first.
pub fn list_trash(dir: &Path) -> Vec<Trashed> {
    let index = read_trash_index(dir).unwrap_or_default();
    let Ok(entries) = trash_dir(dir).and_then(fs::read_dir) else {
        return Vec::new();
    };
    let mut out: Vec<Trashed> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let file = e.file_name().to_str()?.to_string();
            let stem = file.strip_suffix(".md")?.to_string();
            if stem.starts_with('.') {
                return None;
            }
            let known = index.iter().find(|k| k.file == file);
            let when = known
                .map(|k| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(k.when))
                .or_else(|| e.metadata().and_then(|m| m.modified()).ok());
            let name = known.and_then(|k| k.name.clone()).unwrap_or(stem);
            Some(Trashed {
                file,
                name,
                folder: known.map(|k| k.folder.clone()).unwrap_or_default(),
                when,
            })
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when).then(a.name.cmp(&b.name)));
    out
}

fn sanitize_restore_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() {
        "Restored note".to_string()
    } else {
        trimmed.to_string()
    }
}

fn fit_restore_name(base: &str, suffix: &str) -> String {
    let max_base = 120usize.saturating_sub(suffix.chars().count());
    let prefix: String = base.chars().take(max_base).collect();
    let prefix = prefix.trim_end();
    let prefix = if prefix.is_empty() { "Note" } else { prefix };
    format!("{prefix}{suffix}")
}

/// Puts a trashed note back in its folder. A name already taken there gets
/// " (restored)". Returns the note's new path (`School/Exam plan`).
pub fn restore(dir: &Path, t: &Trashed, notes: &[Note]) -> io::Result<String> {
    let not_trashed = || io::Error::new(io::ErrorKind::InvalidInput, "not a trashed note");
    if t.file.is_empty()
        || t.file.contains(['/', '\0'])
        || t.file.starts_with('.')
        || !t.file.ends_with(".md")
    {
        return Err(not_trashed());
    }
    if let Some(problem) = folder_problem(&t.folder) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, problem));
    }
    let from = trash_dir(dir)?.join(&t.file);
    // A real file in the trash: never a folder or a link.
    if !fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
        return Err(not_trashed());
    }
    let base = sanitize_restore_name(&t.name);
    let mut name = fit_restore_name(&base, "");
    let mut n = 1;
    let taken = |name: &str| {
        let p = if t.folder.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", t.folder)
        };
        path_problem(&t.folder, name, notes, None).is_some() || dir.join(format!("{p}.md")).exists()
    };
    while taken(&name) {
        let suffix = if n == 1 {
            " (restored)".to_string()
        } else {
            format!(" (restored {n})")
        };
        name = fit_restore_name(&base, &suffix);
        n += 1;
        if n > 50 {
            return Err(io::Error::other("no free name to restore it under"));
        }
    }
    let path = if t.folder.is_empty() {
        name
    } else {
        format!("{}/{name}", t.folder)
    };
    let to = inside(dir, &format!("{path}.md"))?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&from, &to)?;
    if let Ok(mut index) = read_trash_index(dir) {
        index.retain(|e| e.file != t.file);
        let _ = write_trash_index(dir, &index);
    }
    Ok(path)
}

/// Deletes a trashed note for good.
pub fn delete_trashed(dir: &Path, file: &str) -> io::Result<()> {
    if file.contains('/') || file.starts_with('.') || !file.ends_with(".md") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a trashed note",
        ));
    }
    let target = trash_dir(dir)?.join(file);
    if !fs::symlink_metadata(&target).is_ok_and(|m| m.is_file()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a trashed note",
        ));
    }
    fs::remove_file(target)?;
    if let Ok(mut index) = read_trash_index(dir) {
        index.retain(|e| e.file != file);
        let _ = write_trash_index(dir, &index);
    }
    Ok(())
}

/// Indices of other notes that link to `target` (a note's path or name).
pub fn backlink_notes(notes: &[Note], target: &str) -> Vec<usize> {
    if let Some(me) = find_note(notes, target) {
        return notes
            .iter()
            .enumerate()
            .filter(|(idx, n)| {
                *idx != me
                    && links(&n.text)
                        .iter()
                        .any(|l| find_note(notes, l) == Some(me))
            })
            .map(|(idx, _)| idx)
            .collect();
    }
    notes
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            !n.path().eq_ignore_ascii_case(target)
                && !n.name.eq_ignore_ascii_case(target)
                && links(&n.text).iter().any(|l| {
                    l.eq_ignore_ascii_case(target)
                        || l.rsplit('/')
                            .next()
                            .is_some_and(|b| b.eq_ignore_ascii_case(target))
                })
        })
        .map(|(idx, _)| idx)
        .collect()
}

/// How many other notes link to `target` (a note's path or name).
pub fn backlinks(notes: &[Note], target: &str) -> usize {
    backlink_notes(notes, target).len()
}

/// Unique undirected edges `(from, to)` between notes in `notes` based on
/// `[[links]]` (self-links and unresolved links are omitted).
pub fn graph_edges(notes: &[Note]) -> Vec<(usize, usize)> {
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        for target in links(&n.text) {
            if let Some(j) = find_note(notes, &target) {
                if i != j {
                    let pair = (i.min(j), i.max(j));
                    if !edges.contains(&pair) {
                        edges.push(pair);
                    }
                }
            }
        }
    }
    edges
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
            ..Note::default()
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
            ..Note::default()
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
            description: "First line\nSecond line".into(),
            section: Section::Now,
            list: None,
            date: "Mon".into(),
            spent: 95,
            steps: Vec::new(),
        };
        let back = &parse_tasks(&format_tasks(&[task]))[0];
        assert_eq!(back.date, "Mon");
        assert_eq!(back.spent, 95);
        assert_eq!(back.description, "First line\nSecond line");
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
    fn folders_paths_and_the_quick_switcher() {
        assert_eq!(
            split_path(" School / Exam plan "),
            ("School".into(), "Exam plan".into())
        );
        assert_eq!(split_path("Ideas"), (String::new(), "Ideas".into()));
        assert!(folder_problem("School/C").is_none());
        assert!(folder_problem(".obsidian").is_some());
        assert!(folder_problem("a:b").is_some());

        let dir = std::env::temp_dir().join(format!("sg-focus-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("School/C")).unwrap();
        fs::create_dir_all(dir.join(".trash")).unwrap();
        fs::write(dir.join("Tasks.md"), "").unwrap();
        fs::write(dir.join("School/Tasks.md"), "a note called Tasks").unwrap();
        fs::write(dir.join("School/C/Pipes.md"), "# Pipes\n## Heredoc\n#tag").unwrap();
        fs::write(dir.join(".trash/Old.md"), "").unwrap();
        write(&dir, "School/Exam plan.md", "see [[Pipes]]").unwrap();
        assert!(!dir.join("School/.Exam plan.md.sauron-tmp").exists());

        let notes = load_notes(&dir).unwrap();
        let mut paths: Vec<String> = notes.iter().map(Note::path).collect();
        paths.sort();
        assert_eq!(
            paths,
            ["School/C/Pipes", "School/Exam plan", "School/Tasks"]
        );
        assert_eq!(count_md(&dir), 4);
        assert_eq!(folders(&notes), ["School", "School/C"]);
        assert_eq!(link_count(&notes), 1);
        assert_eq!(backlinks(&notes, "Pipes"), 1);
        let pipes = find_note(&notes, "School/C/Pipes").unwrap();
        assert_eq!(find_note(&notes, "pipes"), Some(pipes));

        let hit = jumps(&notes, "heredoc", 8);
        assert_eq!(hit[0].note, pipes);
        assert_eq!(hit[0].heading.as_deref(), Some("Heredoc"));
        // `#tag` is no heading; a name beats a heading.
        assert!(jumps(&notes, "tag", 8).is_empty());
        assert_eq!(jumps(&notes, "pi", 8)[0].heading, None);
        assert_eq!(jumps(&notes, "", 2).len(), 2);

        rename(&dir, "School/C/Pipes", "Archive/Pipes").unwrap();
        assert!(dir.join("Archive/Pipes.md").is_file());
        let gone = trash(&dir, "Archive/Pipes").unwrap().unwrap();
        assert_eq!(gone, dir.join(".trash/Pipes.md"));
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

    #[test]
    fn nested_folders_path_validation_and_scoped_backlinks() {
        // Trailing slash leaves the note name empty instead of dropping `/`.
        assert_eq!(split_path("School/"), ("School".into(), String::new()));
        assert_eq!(split_path("/"), (String::new(), String::new()));

        let mk = |folder: &str, name: &str, text: &str| Note {
            folder: folder.into(),
            name: name.into(),
            text: text.into(),
            ..Note::default()
        };
        let notes = vec![
            mk("School/C", "Pipes", "see [[Work/Notes]]"),
            mk("School-2", "Other", "see [[School/Notes]]"),
            mk("School", "Notes", "school notes"),
            mk("Work", "Notes", "see [[School/Notes]]"),
        ];
        // Parent folders with no direct notes appear in tree order before siblings.
        let deep_only = vec![mk("School/C/Labs", "Lab 1", ""), mk("School-2", "A", "")];
        assert_eq!(
            folders(&deep_only),
            ["School", "School/C", "School/C/Labs", "School-2"]
        );
        assert_eq!(ancestor_folders("School/C/Labs"), ["School", "School/C"]);
        assert!(note_in_folder(&deep_only[0], "School"));
        assert!(note_in_folder(&deep_only[0], "School/C"));
        assert!(!note_in_folder(&deep_only[1], "School"));

        // Same note name in different folders is valid; duplicate in same folder is not.
        assert!(path_problem("Archive", "Notes", &notes, None).is_none());
        assert!(path_problem("Work", "Notes", &notes, None).is_some());
        assert!(path_problem("Work", "Notes", &notes, Some("Work/Notes")).is_none());
        // `Tasks` is allowed inside a folder, rejected at the top level.
        assert!(path_problem("School", "Tasks", &notes, None).is_none());
        assert!(path_problem("", "Tasks", &notes, None).is_some());
        assert!(path_problem("School", "", &notes, None).is_some());

        // Backlinks distinguish same-named notes in different folders.
        assert_eq!(backlinks(&notes, "School/Notes"), 2);
        assert_eq!(backlinks(&notes, "Work/Notes"), 1);
    }

    #[test]
    fn folder_rename_helpers_and_link_rewriting() {
        assert!(folder_in_folder("School", "School"));
        assert!(folder_in_folder("School/C/Labs", "School"));
        assert!(!folder_in_folder("School-2", "School"));
        assert!(!folder_in_folder("School", ""));

        assert_eq!(
            rebase_folder_path("School", "School", "Uni").as_deref(),
            Some("Uni")
        );
        assert_eq!(
            rebase_folder_path("School/C/Labs", "School", "Archive/School").as_deref(),
            Some("Archive/School/C/Labs")
        );
        assert_eq!(rebase_folder_path("School-2/A", "School", "Uni"), None);

        let text =
            "[[School/Pipes]] [[School/C/Lab#Part 1|lab]] [[School-2/Other]] [[School]] [[Pipes]]";
        assert_eq!(
            rename_folder_links(text, "School", "Archive/School"),
            "[[Archive/School/Pipes]] [[Archive/School/C/Lab#Part 1|lab]] [[School-2/Other]] [[School]] [[Pipes]]"
        );

        let dir = std::env::temp_dir().join(format!("sg-focus-fmove-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("School/C")).unwrap();
        fs::create_dir_all(dir.join("Archive")).unwrap();
        fs::write(dir.join("School/C/Pipes.md"), "# Pipes").unwrap();
        let existing = vec![
            "Archive".to_string(),
            "School".to_string(),
            "School/C".to_string(),
        ];
        // Self-nesting, collisions, and overflowing depth (>8) are refused.
        assert!(folder_move_problem("School", "School/Sub", &existing, &dir).is_some());
        assert!(folder_move_problem("School", "Archive", &existing, &dir).is_some());
        assert!(folder_move_problem("School", "a/b/c/d/e/f/g/h", &existing, &dir).is_some());
        // Valid move and case-only rename pass.
        assert!(folder_move_problem("School", "Archive/School", &existing, &dir).is_none());
        assert!(folder_move_problem("School", "school", &existing, &dir).is_none());

        rename_folder(&dir, "School", "Archive/School").unwrap();
        assert!(dir.join("Archive/School/C/Pipes.md").is_file());
        assert!(!dir.join("School").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trashed_notes_restore_to_their_folder_under_a_free_name() {
        let dir = std::env::temp_dir().join(format!("sg-focus-trash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("School")).unwrap();
        fs::write(dir.join("School/Exam plan.md"), "plan").unwrap();
        trash(&dir, "School/Exam plan").unwrap();
        let listed = list_trash(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].name.as_str(), listed[0].folder.as_str()),
            ("Exam plan", "School")
        );
        // A new note took the name meanwhile: it comes back beside it.
        fs::write(dir.join("School/Exam plan.md"), "new").unwrap();
        let notes = vec![Note {
            name: "Exam plan".into(),
            folder: "School".into(),
            ..Note::default()
        }];
        let path = restore(&dir, &listed[0], &notes).unwrap();
        assert_eq!(path, "School/Exam plan (restored)");
        assert_eq!(
            fs::read_to_string(dir.join("School/Exam plan (restored).md")).unwrap(),
            "plan"
        );
        assert!(list_trash(&dir).is_empty());
        // Delete for good removes it and its line in the index.
        trash(&dir, "School/Exam plan").unwrap();
        let t = list_trash(&dir).remove(0);
        delete_trashed(&dir, &t.file).unwrap();
        assert!(list_trash(&dir).is_empty());
        assert!(delete_trashed(&dir, "../escape.md").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_handles_long_names_external_chars_and_cross_folder_duplicates() {
        let dir = std::env::temp_dir().join(format!("sg-focus-trash-edge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("School")).unwrap();
        fs::create_dir_all(dir.join("Work")).unwrap();

        // 8c: Two folders trash notes with the same base name; restoring the
        // second to Work must recover "Work/Exam plan", not "Work/Exam plan 2".
        fs::write(dir.join("School/Exam plan.md"), "school").unwrap();
        fs::write(dir.join("Work/Exam plan.md"), "work").unwrap();
        trash(&dir, "School/Exam plan").unwrap();
        trash(&dir, "Work/Exam plan").unwrap();
        let listed = list_trash(&dir);
        let work_item = listed.iter().find(|t| t.folder == "Work").unwrap();
        assert_eq!(work_item.name, "Exam plan");
        let restored = restore(&dir, work_item, &[]).unwrap();
        assert_eq!(restored, "Work/Exam plan");
        assert_eq!(
            fs::read_to_string(dir.join("Work/Exam plan.md")).unwrap(),
            "work"
        );

        // 8a: A 115-char note colliding on restore still succeeds within 120 chars.
        let long = "a".repeat(115);
        fs::write(dir.join(format!("{long}.md")), "old").unwrap();
        trash(&dir, &long).unwrap();
        fs::write(dir.join(format!("{long}.md")), "current").unwrap();
        let notes = vec![Note {
            name: long.clone(),
            folder: String::new(),
            ..Note::default()
        }];
        let long_item = list_trash(&dir)
            .into_iter()
            .find(|t| t.file == format!("{long}.md"))
            .unwrap();
        let restored_long = restore(&dir, &long_item, &notes).unwrap();
        assert!(restored_long.chars().count() <= 120);
        assert_eq!(
            fs::read_to_string(dir.join(format!("{restored_long}.md"))).unwrap(),
            "old"
        );

        // 8b: Externally trashed file with characters Sauron disallows (e.g. `:` / `[`).
        fs::write(dir.join(".trash/Draft: v1 [obs].md"), "from obsidian").unwrap();
        let ext_item = list_trash(&dir)
            .into_iter()
            .find(|t| t.file == "Draft: v1 [obs].md")
            .unwrap();
        let restored_ext = restore(&dir, &ext_item, &notes).unwrap();
        assert!(path_problem("", &restored_ext, &notes, None).is_none());
        assert_eq!(
            fs::read_to_string(dir.join(format!("{restored_ext}.md"))).unwrap(),
            "from obsidian"
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trash_unwritable_index_leaves_note_in_original_folder() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("sg-focus-trash-ro-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("School")).unwrap();
        fs::create_dir_all(dir.join(".trash")).unwrap();
        fs::write(dir.join("School/Exam.md"), "exam notes").unwrap();

        // Make the atomic temp file for `.sauron-trash` unwritable so
        // `write_trash_index` returns Permission denied.
        let tmp_index = dir.join(".trash/..sauron-trash.sauron-tmp");
        fs::write(&tmp_index, "").unwrap();
        fs::set_permissions(&tmp_index, fs::Permissions::from_mode(0o444)).unwrap();

        let err = trash(&dir, "School/Exam").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        // The note must remain untouched in `School/` and never stranded in `.trash/`.
        assert_eq!(
            fs::read_to_string(dir.join("School/Exam.md")).unwrap(),
            "exam notes"
        );
        assert!(!dir.join(".trash/Exam.md").exists());

        // Also verify failure when `.sauron-trash` itself is a directory (EISDIR on rename).
        fs::set_permissions(&tmp_index, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_file(&tmp_index).unwrap();
        fs::create_dir(dir.join(".trash/.sauron-trash")).unwrap();
        assert!(trash(&dir, "School/Exam").is_err());
        assert_eq!(
            fs::read_to_string(dir.join("School/Exam.md")).unwrap(),
            "exam notes"
        );
        assert!(!dir.join(".trash/Exam.md").exists());
        assert!(
            !tmp_index.exists(),
            "temp file should be cleaned on rename failure"
        );
        fs::remove_dir(dir.join(".trash/.sauron-trash")).unwrap();

        // After clearing the write failure, trash + restore preserves `School/Exam`.
        trash(&dir, "School/Exam").unwrap();
        let item = list_trash(&dir).remove(0);
        assert_eq!(
            (item.folder.as_str(), item.name.as_str()),
            ("School", "Exam")
        );

        // Even if the index becomes unwritable later, restore still succeeds
        // rather than reporting an error after already moving the note back.
        fs::write(&tmp_index, "").unwrap();
        fs::set_permissions(&tmp_index, fs::Permissions::from_mode(0o444)).unwrap();
        let restored = restore(&dir, &item, &[]).unwrap();
        assert_eq!(restored, "School/Exam");
        assert_eq!(
            fs::read_to_string(dir.join("School/Exam.md")).unwrap(),
            "exam notes"
        );

        fs::set_permissions(&tmp_index, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn notes_never_reach_outside_their_folder() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("sg-notes-escape-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("focus");
        let outside = root.join("outside");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.md"), "keep").unwrap();
        symlink(&outside, dir.join("escape")).unwrap();
        // A linked folder isn't loaded, counted, written or trashed through.
        assert!(load_notes(&dir).unwrap().is_empty());
        assert_eq!(count_md(&dir), 0);
        assert!(write(&dir, "escape/secret.md", "pwned").is_err());
        assert!(write(&dir, "../pwned.md", "x").is_err());
        assert!(write(&dir, "/tmp/pwned.md", "x").is_err());
        assert!(trash(&dir, "escape/secret").is_err());
        assert!(rename(&dir, "escape/secret", "mine").is_err());
        assert_eq!(
            fs::read_to_string(outside.join("secret.md")).unwrap(),
            "keep"
        );
        // A linked trash is refused, and Restore needs a real trashed file.
        fs::remove_file(dir.join("escape")).unwrap();
        symlink(&outside, dir.join(".trash")).unwrap();
        assert!(list_trash(&dir).is_empty());
        assert!(delete_trashed(&dir, "secret.md").is_err());
        assert!(outside.join("secret.md").exists());
        fs::remove_file(dir.join(".trash")).unwrap();
        let empty = Trashed {
            file: String::new(),
            name: "oops".into(),
            folder: String::new(),
            when: None,
        };
        assert!(restore(&dir, &empty, &[]).is_err());
        // Tabs and line breaks can't be in names.
        assert!(folder_problem("a\tb").is_some());
        assert!(folder_problem("a\nb").is_some());
        assert!(path_problem("", "x\ny", &[], None).is_some());
        fs::remove_dir_all(&root).unwrap();
    }
}
