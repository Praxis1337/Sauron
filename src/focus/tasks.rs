//! The task list: `Tasks.md` read into tasks, lists and its archive, and
//! written back the same way.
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

/// Seconds in `1h 05m 10s`. `None` when a number doesn't parse or the total
/// doesn't fit, so a broken time counts as absent instead of wrapping.
pub(super) fn parse_time(s: &str) -> Option<u64> {
    let mut total: u64 = 0;
    for part in s.split_whitespace() {
        let (num, unit) = if let Some(h) = part.strip_suffix('h') {
            (h, 3600)
        } else if let Some(m) = part.strip_suffix('m') {
            (m, 60)
        } else if let Some(s) = part.strip_suffix('s') {
            (s, 1)
        } else {
            continue;
        };
        let secs = num.parse::<u64>().ok()?.checked_mul(unit)?;
        total = total.checked_add(secs)?;
    }
    Some(total)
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

/// Whether `word` would read back as a list: a `#tag` behind any number of
/// `\` escapes.
fn tag_like(word: &str) -> bool {
    word.trim_start_matches('\\')
        .strip_prefix('#')
        .and_then(normalize_tag)
        .is_some()
}

/// A task with no list whose title ends in `#tag` ("Fix issue #bug"): the
/// tag is written as `\#bug`, as Obsidian escapes a tag, so it isn't read
/// back as the list. One more `\` on a word already escaped keeps that
/// title as typed too.
fn escape_tag(word: &str) -> String {
    if tag_like(word) {
        format!("\\{word}")
    } else {
        word.to_string()
    }
}

/// The title's last word as typed, from what `escape_tag` wrote.
fn unescape_tag(word: &str) -> Option<&str> {
    word.strip_prefix('\\').filter(|w| tag_like(w))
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
        let spent = parse_time(time).unwrap_or(0);
        let date = date.trim().to_string();
        // The list is the trailing `#tag` Sauron writes after the title. Tags
        // anywhere else are part of the title, and a lone hashtag is a title.
        let mut words: Vec<_> = rest.split_whitespace().collect();
        let list = match words.as_slice() {
            [_, .., last] => last.strip_prefix('#').and_then(normalize_tag),
            _ => None,
        };
        if list.is_some() {
            words.pop();
        }
        let title = match words.as_slice() {
            [_, .., last] if list.is_none() => {
                let n = words.len() - 1;
                let last = unescape_tag(last).unwrap_or(last);
                format!("{} {last}", words[..n].join(" "))
            }
            _ => words.join(" "),
        };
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
    let mut words: Vec<String> = title.split_whitespace().map(str::to_string).collect();
    // Nothing to read it back as: written, it would attach to the task above.
    if words.is_empty() {
        return Vec::new();
    }
    let tag = t.list.as_deref().and_then(normalize_tag);
    if tag.is_none() && words.len() > 1 {
        if let Some(last) = words.last_mut() {
            *last = escape_tag(last);
        }
    }
    let mut line = format!("- [{}] {}", if done { "x" } else { " " }, words.join(" "));
    if let Some(tag) = tag {
        line.push_str(&format!(" #{tag}"));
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
