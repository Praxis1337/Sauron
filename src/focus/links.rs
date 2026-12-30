//! `[[Links]]` between notes: finding them, following them, rewriting them
//! on a rename, backlinks, the graph and the quick switcher.
use super::{find_note, notes::same_name, Note, VAULT_FOLDER};
use std::path::Path;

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
        let name = target[..anchor_at].trim();
        let (name, md) = match name.strip_suffix(".md") {
            Some(name) => (name, ".md"),
            None => (name, ""),
        };
        if same_name(name, old) {
            out.push_str(new);
            out.push_str(md);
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
            && same_name(&base[..prefix_len], old_folder)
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

/// Indices of other notes that link to `target` (a note's path or name).
pub fn backlink_notes(notes: &[Note], target: &str) -> Vec<usize> {
    if let Some(me) = find_note(notes, target) {
        let (path, name) = (notes[me].path(), &notes[me].name);
        // Only a link with its name can lead to it: the others needn't be
        // looked up among every note.
        let named = |l: &str| {
            let l = l.trim().trim_end_matches(".md");
            same_name(l, &path) || same_name(l, name)
        };
        return notes
            .iter()
            .enumerate()
            .filter(|(idx, n)| {
                *idx != me
                    && links(&n.text)
                        .iter()
                        .any(|l| named(l) && find_note(notes, l) == Some(me))
            })
            .map(|(idx, _)| idx)
            .collect();
    }
    notes
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            !same_name(&n.path(), target)
                && !same_name(&n.name, target)
                && links(&n.text).iter().any(|l| {
                    same_name(l, target)
                        || l.rsplit('/').next().is_some_and(|b| same_name(b, target))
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
