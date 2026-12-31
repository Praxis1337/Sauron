//! The task list: `Tasks.md` read into tasks, lists and its archive, and
//! written back the same way.
use std::collections::HashMap;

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
    /// Lines under it that Sauron doesn't use, as written: they stay with it,
    /// each under the step it was (how many steps are above it).
    pub extra: Vec<(usize, String)>,
    /// How deep each step is under the ones above it, by its place in
    /// `steps`; none written: all right under the task.
    pub deeper: Vec<usize>,
}

impl Task {
    /// The first step not done yet.
    pub fn next_step(&self) -> Option<usize> {
        self.steps.iter().position(|(_, d)| !d)
    }

    /// Changes its steps. What's written under a step follows it; under one
    /// that's gone, it goes to the step above.
    pub fn set_steps(&mut self, steps: Vec<(String, bool)>) {
        let old = std::mem::replace(&mut self.steps, steps);
        let deeper = std::mem::take(&mut self.deeper);
        if self.extra.is_empty() && deeper.is_empty() {
            return;
        }
        let mut taken = vec![false; self.steps.len()];
        let mut now: Vec<Option<usize>> = vec![None; old.len()];
        let same = |i: usize, at: usize| old[i].0 == self.steps[at].0;
        // Where it was, else wherever its words are, else (typed over) the
        // same place.
        for pass in 0..3 {
            for i in 0..old.len() {
                if now[i].is_some() {
                    continue;
                }
                now[i] = match pass {
                    0 => (i < taken.len() && same(i, i)).then_some(i),
                    1 => (0..taken.len()).find(|&at| !taken[at] && same(i, at)),
                    _ => (old.len() == taken.len() && !taken[i]).then_some(i),
                };
                if let Some(at) = now[i] {
                    taken[at] = true;
                }
            }
        }
        if deeper.iter().any(|d| *d > 0) {
            // What was under one that's gone takes its place.
            let mut kept = deeper.clone();
            for gone in (0..deeper.len()).filter(|&i| now.get(i) == Some(&None)) {
                for (i, deep) in deeper.iter().enumerate().skip(gone + 1) {
                    if *deep <= deeper[gone] {
                        break;
                    }
                    kept[i] -= 1;
                }
            }
            self.deeper = vec![0; self.steps.len()];
            for (at, deep) in now.iter().zip(kept) {
                if let Some(at) = at {
                    self.deeper[*at] = deep;
                }
            }
        }
        for (under, _) in &mut self.extra {
            let above = now[..(*under).min(old.len())].iter().rev();
            *under = above.flatten().next().map_or(0, |at| at + 1);
        }
        self.extra.sort_by_key(|(under, _)| *under);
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

/// What's in `Tasks.md` that Sauron doesn't use (notes, headings of your own,
/// other tools' lines), so saving writes it back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnText {
    /// Above `# Tasks` (a note's properties, say).
    pub before: Vec<String>,
    /// Between `# Tasks` and the first section or task.
    pub intro: Vec<String>,
    /// Among the tasks.
    pub lines: Vec<OwnLine>,
}

impl OwnText {
    /// Call before the task `id` leaves its place among `tasks`: what's under
    /// it stays there, under the task above. Moved within its section, it
    /// keeps the text right under it, but never a heading: that's for the
    /// tasks that follow.
    pub fn leave(&mut self, tasks: &[Task], id: u64, same_section: bool) {
        let Some(at) = tasks.iter().position(|t| t.id == id) else {
            return;
        };
        let above = tasks[..at].iter().rev();
        let above = above
            .into_iter()
            .find(|t| t.section == tasks[at].section)
            .map(|t| t.id);
        let (mut left, mut kept) = (Vec::new(), Vec::new());
        for line in self.lines.drain(..) {
            // "## Homework", not "#homework".
            let hashes = line.text.trim_start().trim_start_matches('#');
            let heading = hashes.len() < line.text.trim_start().len() && hashes.starts_with(' ');
            if line.after != Some(id) || (same_section && left.is_empty() && !heading) {
                kept.push(line);
                continue;
            }
            // With the blank line above it.
            if left.is_empty() && same_section {
                if let Some(gap) =
                    kept.pop_if(|l: &mut OwnLine| l.after == Some(id) && l.text.is_empty())
                {
                    left.push(gap);
                }
            }
            left.push(line);
        }
        // After what's under that task already.
        kept.extend(left.into_iter().map(|line| OwnLine {
            after: above,
            ..line
        }));
        self.lines = kept;
    }

    /// The tasks got other ids: `new` gives them.
    pub fn renumber(&mut self, new: impl Fn(u64) -> u64) {
        for line in &mut self.lines {
            line.after = line.after.map(&new);
        }
    }
}

/// A line (or a whole block) Sauron doesn't use, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnLine {
    pub section: Section,
    /// The task above it, in the same section. None: on top.
    pub after: Option<u64>,
    /// Empty for a blank line.
    pub text: String,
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
    /// Everything else in the file.
    pub own: OwnText,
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

/// Whether `word` is part of a time ("5m"), and not something else written
/// after it.
fn is_time(word: &str) -> bool {
    let number = word.strip_suffix(['h', 'm', 's']);
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// How far a line is indented: a tab counts as four spaces.
fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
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

/// The text of a `- [ ]` line, and whether it's ticked.
fn checkbox(line: &str) -> Option<(&str, bool)> {
    if let Some(rest) = line.strip_prefix("- [ ] ") {
        return Some((rest, false));
    }
    let rest = line
        .strip_prefix("- [x] ")
        .or_else(|| line.strip_prefix("- [X] "))?;
    Some((rest, true))
}

/// A heading Sauron knows: a section, or its archive.
enum Heading {
    Section(Section),
    Archive,
}

fn known_heading(name: &str) -> Option<Heading> {
    Some(match name.trim().to_lowercase().as_str() {
        "now" | "in progress" => Heading::Section(Section::Now),
        "done" => Heading::Section(Section::Done),
        "next" | "to do" | "todo" => Heading::Section(Section::Next),
        "archive" => Heading::Archive,
        _ => return None,
    })
}

/// How many lines the block starting `lines` takes: a code block, a comment
/// over several lines, or a note's properties at the `top` of the file. What
/// looks like a task in one isn't a task. None when nothing starts here, or
/// it doesn't end before the next section: its lines are read as any other
/// then, so a block left open never hides the tasks further down.
fn block_len(lines: &[&str], top: bool) -> Option<usize> {
    let first = lines[0].trim();
    let ends = |end: &dyn Fn(&str) -> bool| {
        let section = |l: &str| l.strip_prefix("## ").and_then(known_heading).is_some();
        let mut inside = lines[1..].iter().take_while(|l| !section(l));
        Some(inside.position(|l| end(l.trim()))? + 2)
    };
    if top && lines[0].trim_end() == "---" {
        return ends(&|l| l == "---");
    }
    if first.starts_with("<!--") && !first.contains("-->") {
        return ends(&|l| l.contains("-->"));
    }
    let mark = first.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let fence = first.chars().take_while(|c| *c == mark).count();
    if fence < 3 || (mark == '`' && first[fence..].contains('`')) {
        return None;
    }
    ends(&|l| l.len() >= fence && l.chars().all(|c| c == mark))
}

/// Reads the lines Sauron doesn't use into their place.
#[derive(Default)]
struct OwnReader {
    /// `# Tasks` was read.
    title: bool,
    /// The first section or task was.
    started: bool,
    /// A blank line came just before this one.
    blank: bool,
    /// The line above is an own one: what's indented under it is too.
    under_own: bool,
    /// How far the last task's own line is indented, while it's the last.
    extra_indent: Option<usize>,
    /// How far the last step, and each one it's under, is indented.
    steps: Vec<usize>,
}

impl OwnReader {
    fn keep(&mut self, doc: &mut TasksDoc, section: Section, text: &str) {
        let after = doc.tasks.iter().rev().find(|t| t.section == section);
        let after = after.map(|t| t.id);
        let gap = std::mem::take(&mut self.blank).then_some("");
        for text in gap.into_iter().chain([text]) {
            let text = text.to_string();
            if self.started {
                doc.own.lines.push(OwnLine {
                    section,
                    after,
                    text,
                });
            } else if self.title {
                doc.own.intro.push(text);
            } else {
                doc.own.before.push(text);
            }
        }
        self.under_own = true;
    }

    /// A task, title or section line comes next: the blank line between it
    /// and the own text above is kept.
    fn close(&mut self, doc: &mut TasksDoc, section: Section) {
        if self.blank && self.under_own {
            self.blank = false;
            self.keep(doc, section, "");
        }
        self.blank = false;
        self.under_own = false;
        self.extra_indent = None;
    }
}

/// Reads `Tasks.md`, including any saved empty lists comment and `## Archive`
/// lines. What it doesn't understand goes in `own`, or in its task's `extra`.
pub fn parse_tasks_doc(text: &str) -> TasksDoc {
    // Some editors start a file with this mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut doc = TasksDoc::default();
    let mut own = OwnReader::default();
    let mut section = Section::Next;
    let mut in_archive = false;
    // A heading of the person's own groups the tasks under it, in To Do.
    let mut own_heading = false;
    // The task above can still take indented lines.
    let mut open_task = false;
    let lines: Vec<&str> = text.lines().collect();
    let mut next = 0;
    while let Some(&raw) = lines.get(next) {
        let at = next;
        next += 1;
        let indented = raw.starts_with('\t') || raw.starts_with("  ");
        let line = raw.trim();
        let heading = line.strip_prefix("## ").filter(|_| !indented);
        if in_archive && heading.is_none() {
            next = at + block_len(&lines[at..], false).unwrap_or(1);
            doc.archive
                .extend(lines[at..next].iter().map(|raw| raw.to_string()));
            continue;
        }
        if line.is_empty() {
            own.blank = true;
            continue;
        }
        if let Some(len) = block_len(&lines[at..], at == 0) {
            next = at + len;
            let block = lines[at..next].join("\n");
            if indented && open_task && !own.under_own {
                let task = doc.tasks.last_mut().expect("an open task");
                if std::mem::take(&mut own.blank) {
                    task.extra.push((task.steps.len(), String::new()));
                }
                task.extra.push((task.steps.len(), block));
                own.extra_indent = None;
            } else {
                open_task = false;
                own.keep(&mut doc, section, &block);
            }
            continue;
        }
        if !own.title && !own.started && line.eq_ignore_ascii_case("# tasks") {
            own.close(&mut doc, section);
            own.title = true;
            continue;
        }
        if let Some(h) = heading {
            let known = known_heading(h);
            let to_do = matches!(known, Some(Heading::Section(Section::Next)));
            in_archive = matches!(known, Some(Heading::Archive));
            open_task = false;
            // An own heading; or back to To Do after one, which ends its group.
            if known.is_none() || (to_do && own_heading) {
                own.started = true;
                own.blank = true;
                own_heading = true;
                section = Section::Next;
                own.keep(&mut doc, section, raw);
                continue;
            }
            own.blank = false;
            own.under_own = false;
            own.extra_indent = None;
            own.started = true;
            if let Some(Heading::Section(known)) = known {
                section = known;
            }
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
            if own.under_own || !open_task {
                own.keep(&mut doc, section, raw);
                continue;
            }
            let task = doc.tasks.last_mut().expect("an open task");
            let indent = indent_of(raw);
            let nested = own.extra_indent.is_some_and(|over| indent > over);
            // One tab is how Sauron writes a step: never under a note.
            let one_tab = raw.starts_with('\t') && !raw[1..].starts_with(char::is_whitespace);
            let step =
                checkbox(line).filter(|(rest, _)| (one_tab || !nested) && !rest.trim().is_empty());
            if let (Some(said), false) = (line.strip_prefix('>'), nested) {
                if !task.description.is_empty() {
                    task.description.push('\n');
                }
                task.description
                    .push_str(said.strip_prefix(' ').unwrap_or(said));
                own.extra_indent = None;
            } else if let Some((rest, done)) = step {
                while own.steps.last().is_some_and(|over| *over >= indent) {
                    own.steps.pop();
                }
                task.deeper.push(own.steps.len());
                own.steps.push(indent);
                task.steps.push((rest.trim().to_string(), done));
                own.extra_indent = None;
            } else {
                if own.blank {
                    task.extra.push((task.steps.len(), String::new()));
                }
                task.extra.push((task.steps.len(), raw.to_string()));
                if !nested {
                    own.extra_indent = Some(indent);
                }
            }
            own.blank = false;
            continue;
        }
        let Some((rest, done)) = checkbox(line) else {
            open_task = false;
            own.keep(&mut doc, section, raw);
            continue;
        };
        // "title #tag 📅 date ⏱ 47m", the two markers in either order.
        let (rest, date, time) = split_markers(rest);
        // An emoji mark can have a sign after it that shows nothing.
        let time = time.trim_start_matches('\u{fe0f}').split_whitespace();
        let (time, more): (Vec<_>, Vec<_>) = time.partition(|word| is_time(word));
        let spent = parse_time(&time.join(" ")).unwrap_or(0);
        // Words after a date go with the title, like those after the time.
        // One in the person's words ("next week") only ends at a `#tag`.
        let mut date: Vec<_> = date.split_whitespace().collect();
        let day = |word: &&str| chrono::NaiveDate::parse_from_str(word, "%Y-%m-%d").is_ok();
        let after = match date.as_slice() {
            [first, _, ..] if day(first) => 1,
            [_, .., last] if last.strip_prefix('#').and_then(normalize_tag).is_some() => {
                date.len() - 1
            }
            _ => date.len(),
        };
        let after = date.split_off(after);
        let date = date.join(" ");
        // The list is the trailing `#tag` Sauron writes after the title. Tags
        // anywhere else are part of the title, and a lone hashtag is a title.
        let mut words: Vec<_> = rest.split_whitespace().collect();
        let tag = |words: &[&str]| match words {
            [_, .., last] => last.strip_prefix('#').and_then(normalize_tag),
            _ => None,
        };
        let mut list = tag(&words);
        if list.is_some() {
            words.pop();
        }
        // Anything else written after the time goes with the title.
        words.extend(after);
        words.extend(more);
        if list.is_none() {
            list = tag(&words);
            if list.is_some() {
                words.pop();
            }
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
            open_task = false;
            own.keep(&mut doc, section, raw);
            continue;
        }
        own.close(&mut doc, section);
        own.started = true;
        own.steps.clear();
        open_task = true;
        doc.tasks.push(Task {
            id: doc.tasks.len() as u64,
            title,
            description: String::new(),
            // A ticked task belongs in Done wherever it was written, and one
            // no longer ticked is to do again.
            section: match section {
                _ if done => Section::Done,
                Section::Done => Section::Next,
                section => section,
            },
            list,
            date,
            spent,
            steps: Vec::new(),
            extra: Vec::new(),
            deeper: Vec::new(),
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

/// Only the tasks in `Tasks.md`.
pub fn parse_tasks(text: &str) -> Vec<Task> {
    parse_tasks_doc(text).tasks
}

/// Formats one task (and what's indented under it) as Markdown lines.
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
    let under = |steps: usize| {
        let last = steps == t.steps.len();
        let here = move |at: usize| at == steps || (last && at > steps);
        let lines = t.extra.iter().filter(move |(at, _)| here(*at));
        lines.map(|(_, text)| text.clone())
    };
    lines.extend(under(0));
    // How deep the next step can be: one under the last, but not under a line
    // that isn't a step, or it would be read as one of the person's own.
    let mut most = 0;
    for (i, (step, step_done)) in t.steps.iter().enumerate() {
        let step = step.replace(['\r', '\n'], " ");
        let step = step.trim();
        if !step.is_empty() {
            let deep = t.deeper.get(i).copied().unwrap_or(0).min(most);
            lines.push(format!(
                "{}- [{}] {step}",
                "\t".repeat(deep + 1),
                if *step_done { "x" } else { " " }
            ));
            most = deep + 1;
        }
        for line in under(i + 1) {
            if !line.trim().is_empty() {
                most = most.min((indent_of(&line) / 4).saturating_sub(1));
            }
            lines.push(line);
        }
    }
    lines
}

/// Writes `Tasks.md`, with any saved custom lists comment, `## Archive` and
/// the person's own text.
pub fn format_tasks_doc(doc: &TasksDoc) -> String {
    fn push(out: &mut String, line: &str) {
        out.push_str(line);
        out.push('\n');
    }
    let mut out = String::new();
    for line in &doc.own.before {
        push(&mut out, line);
    }
    out.push_str("# Tasks\n");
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
    for line in &doc.own.intro {
        push(&mut out, line);
    }
    for s in Section::ALL {
        out.push_str(&format!("\n## {}\n", s.name()));
        let tasks: Vec<&Task> = doc.tasks.iter().filter(|t| t.section == s).collect();
        // Each own line goes under its task, else on top.
        let place: HashMap<u64, usize> = tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i + 1))
            .collect();
        let mut own = vec![Vec::new(); tasks.len() + 1];
        for line in doc.own.lines.iter().filter(|l| l.section == s) {
            let under = line.after.and_then(|id| place.get(&id));
            own[under.copied().unwrap_or(0)].push(&line.text);
        }
        // A blank line is only written before something, and once.
        let mut gap = false;
        for (i, under) in own.into_iter().enumerate() {
            let task = i.checked_sub(1).map(|i| tasks[i]);
            let task = task.map_or(Vec::new(), |t| format_task_lines(t, s == Section::Done));
            for line in task.iter().chain(under) {
                if line.is_empty() {
                    gap = true;
                    continue;
                }
                if std::mem::take(&mut gap) {
                    out.push('\n');
                }
                push(&mut out, line);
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
        ..TasksDoc::default()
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
