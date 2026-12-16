//! The Notes graph's layout, worked out once per change and kept.
//!
//! The force layout costs O(n²) per step, so it runs only when the notes,
//! their links, the open note or the All/Local scope change, never on a
//! hover or a redraw. When it does change, nodes glide from where they were
//! to where they go next ([`SETTLE_SECS`]).

use sauron::focus::{self as files, Note};
use std::{
    collections::HashMap,
    f32::consts::PI,
    hash::{Hash, Hasher},
    time::{Duration, Instant},
};

/// How long nodes take to glide to a new layout.
pub const SETTLE_SECS: f32 = 0.3;
/// How long a hover takes to light up (or fade out).
pub const HOVER_SECS: f32 = 0.12;

/// One worked-out layout. Notes are named by path, not by index: the note
/// list reorders itself whenever a note is saved.
#[derive(Debug, Clone, Default)]
pub struct GraphLayout {
    /// Note paths, in layout order (sorted, so the layout doesn't depend on
    /// the list's order).
    pub paths: Vec<String>,
    /// Pairs of indices into `paths`.
    pub edges: Vec<(usize, usize)>,
    pub degree: Vec<usize>,
    /// The open note, as an index into `paths`.
    pub active: Option<usize>,
    /// Where each node ends up, in `[-0.9, 0.9]`.
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
}

/// The kept layout, where nodes glide from, and how many times the layout
/// was worked out (for tests).
#[derive(Debug)]
pub struct GraphCache {
    key: Option<u64>,
    pub layout: GraphLayout,
    /// Where each node started its glide, by path.
    from: HashMap<String, (f32, f32)>,
    pub changed_at: Instant,
    pub runs: u32,
}

impl Default for GraphCache {
    fn default() -> Self {
        Self {
            key: None,
            layout: GraphLayout::default(),
            from: HashMap::new(),
            changed_at: Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
            runs: 0,
        }
    }
}

/// What the layout depends on: every note's path and the notes it links
/// to, the open note, and the scope. Typing that changes no link doesn't
/// change it.
fn key(notes: &[Note], active: Option<&str>, local: bool) -> u64 {
    let mut entries: Vec<(String, Vec<String>)> = notes
        .iter()
        .map(|n| {
            let mut targets = files::links(&n.text);
            targets.sort();
            (n.path(), targets)
        })
        .collect();
    entries.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut h);
    active.hash(&mut h);
    local.hash(&mut h);
    h.finish()
}

impl GraphCache {
    /// Brings the layout up to date; true while nodes are still gliding.
    pub fn refresh(&mut self, notes: &[Note], active: Option<usize>, local: bool) -> bool {
        let active_path = active.and_then(|i| notes.get(i)).map(Note::path);
        let k = key(notes, active_path.as_deref(), local);
        if self.key != Some(k) {
            let now = Instant::now();
            // Start each node from where it is on screen right now.
            let shown = self.positions_at(now);
            let mut from: HashMap<String, (f32, f32)> =
                self.layout.paths.iter().cloned().zip(shown).collect();
            let next = layout(notes, active_path.as_deref(), local);
            // A new node grows out of a neighbour that was already there.
            if !from.is_empty() {
                for (i, path) in next.paths.iter().enumerate() {
                    if from.contains_key(path) {
                        continue;
                    }
                    let start = next
                        .edges
                        .iter()
                        .filter_map(|&(a, b)| match (a == i, b == i) {
                            (true, _) => Some(b),
                            (_, true) => Some(a),
                            _ => None,
                        })
                        .find_map(|j| from.get(&next.paths[j]).copied())
                        .unwrap_or((0., 0.));
                    from.insert(path.clone(), start);
                }
            }
            self.from = from;
            self.layout = next;
            self.key = Some(k);
            self.changed_at = now;
            self.runs += 1;
        }
        self.gliding()
    }

    /// Puts every node at its place now, for Reduce motion.
    pub fn settle(&mut self) {
        self.from.clear();
    }

    pub fn gliding(&self) -> bool {
        !self.from.is_empty() && self.changed_at.elapsed().as_secs_f32() < SETTLE_SECS
    }

    /// Where each node is shown now, gliding toward its place.
    pub fn positions(&self) -> Vec<(f32, f32)> {
        self.positions_at(Instant::now())
    }

    fn positions_at(&self, now: Instant) -> Vec<(f32, f32)> {
        let t =
            (now.saturating_duration_since(self.changed_at).as_secs_f32() / SETTLE_SECS).min(1.);
        // Smootherstep: starts and ends gently.
        let e = t * t * t * (t * (t * 6. - 15.) + 10.);
        let l = &self.layout;
        l.paths
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let (tx, ty) = (l.xs[i], l.ys[i]);
                match self.from.get(path) {
                    Some(&(fx, fy)) if t < 1. => (fx + (tx - fx) * e, fy + (ty - fy) * e),
                    _ => (tx, ty),
                }
            })
            .collect()
    }
}

/// Deterministic spring-repulsion layout of the notes (or only the open
/// note and its neighbours, when `local`).
pub fn layout(notes: &[Note], active: Option<&str>, local: bool) -> GraphLayout {
    let all_edges = files::graph_edges(notes);
    let center = active.and_then(|a| notes.iter().position(|n| n.path() == a));
    let mut included: Vec<usize> = match (local, center) {
        (true, Some(c)) => {
            let mut set = vec![c];
            for &(a, b) in &all_edges {
                if a == c && !set.contains(&b) {
                    set.push(b);
                } else if b == c && !set.contains(&a) {
                    set.push(a);
                }
            }
            set
        }
        _ => (0..notes.len()).collect(),
    };
    included.sort_by_key(|&i| notes[i].path());

    let pos_of: HashMap<usize, usize> = included
        .iter()
        .enumerate()
        .map(|(local_i, &note_i)| (note_i, local_i))
        .collect();
    let n = included.len();
    let mut edges = Vec::new();
    let mut degree = vec![0usize; n];
    for &(a, b) in &all_edges {
        if let (Some(&la), Some(&lb)) = (pos_of.get(&a), pos_of.get(&b)) {
            edges.push((la, lb));
            degree[la] += 1;
            degree[lb] += 1;
        }
    }
    let active_node = center.and_then(|c| pos_of.get(&c).copied());

    let mut xs = vec![0.0f32; n];
    let mut ys = vec![0.0f32; n];
    for i in 0..n {
        if Some(i) != active_node {
            let angle = 2.0 * PI * (i as f32) / (n.max(1) as f32) - PI / 2.0;
            let r = if n <= 6 { 0.55 } else { 0.72 };
            xs[i] = r * angle.cos();
            ys[i] = r * angle.sin();
        }
    }
    if n > 1 {
        let area = 4.0f32;
        let k_len = (area / n as f32).sqrt().clamp(0.28, 0.9);
        let mut dx = vec![0.0f32; n];
        let mut dy = vec![0.0f32; n];
        for step in 0..55 {
            dx.fill(0.0);
            dy.fill(0.0);
            // Repulsion between every pair.
            for i in 0..n {
                for j in (i + 1)..n {
                    let vx = xs[i] - xs[j];
                    let vy = ys[i] - ys[j];
                    let dist = (vx * vx + vy * vy).sqrt().max(0.04);
                    let force = (k_len * k_len) / dist;
                    let fx = (vx / dist) * force;
                    let fy = (vy / dist) * force;
                    dx[i] += fx;
                    dy[i] += fy;
                    dx[j] -= fx;
                    dy[j] -= fy;
                }
            }
            // Attraction along edges.
            for &(a, b) in &edges {
                let vx = xs[a] - xs[b];
                let vy = ys[a] - ys[b];
                let dist = (vx * vx + vy * vy).sqrt().max(0.04);
                let force = (dist * dist) / k_len;
                let fx = (vx / dist) * force;
                let fy = (vy / dist) * force;
                dx[a] -= fx;
                dy[a] -= fy;
                dx[b] += fx;
                dy[b] += fy;
            }
            // Gentle gravity toward the centre.
            for i in 0..n {
                let pull = if Some(i) == active_node { 0.35 } else { 0.08 };
                dx[i] -= xs[i] * pull;
                dy[i] -= ys[i] * pull;
            }
            let temp = 0.22 * (1.0 - step as f32 / 60.0);
            for i in 0..n {
                let mag = (dx[i] * dx[i] + dy[i] * dy[i]).sqrt().max(0.001);
                let cap = mag.min(temp);
                xs[i] = (xs[i] + dx[i] / mag * cap).clamp(-1.0, 1.0);
                ys[i] = (ys[i] + dy[i] / mag * cap).clamp(-1.0, 1.0);
            }
        }
        // Spread into [-0.88, 0.88] so the graph uses the canvas well.
        let max_r = xs
            .iter()
            .zip(ys.iter())
            .map(|(x, y)| x.abs().max(y.abs()))
            .fold(0.0f32, f32::max);
        if max_r > 0.05 {
            let scale = 0.88 / max_r;
            for i in 0..n {
                xs[i] *= scale;
                ys[i] *= scale;
            }
        }
    }

    GraphLayout {
        paths: included.iter().map(|&i| notes[i].path()).collect(),
        edges,
        degree,
        active: active_node,
        xs,
        ys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(name: &str, text: &str) -> Note {
        Note {
            name: name.into(),
            text: text.into(),
            ..Note::default()
        }
    }

    #[test]
    fn the_layout_reruns_only_when_notes_links_or_scope_change() {
        let mut notes = vec![note("A", "[[B]]"), note("B", ""), note("C", "")];
        let mut cache = GraphCache::default();
        cache.refresh(&notes, Some(0), false);
        assert_eq!(cache.runs, 1);
        // Hovering, redrawing, typing without a new link: kept.
        cache.refresh(&notes, Some(0), false);
        notes[2].text = "just words".into();
        cache.refresh(&notes, Some(0), false);
        // Same notes in another order (one was just saved): kept.
        notes.swap(0, 2);
        cache.refresh(&notes, Some(2), false);
        assert_eq!(cache.runs, 1);
        // A new link, another scope: worked out again.
        notes[0].text = "[[A]]".into();
        cache.refresh(&notes, Some(2), false);
        assert_eq!(cache.runs, 2);
        cache.refresh(&notes, Some(2), true);
        assert_eq!(cache.runs, 3);
    }

    #[test]
    fn settled_nodes_sit_at_their_places_at_once() {
        let mut notes = vec![note("A", "[[B]]"), note("B", "")];
        let mut cache = GraphCache::default();
        cache.refresh(&notes, Some(0), false);
        notes.push(note("C", "[[A]]"));
        assert!(cache.refresh(&notes, Some(0), false));
        cache.settle();
        assert!(!cache.gliding());
        let l = &cache.layout;
        let targets: Vec<(f32, f32)> = l.xs.iter().copied().zip(l.ys.iter().copied()).collect();
        assert_eq!(cache.positions(), targets);
    }

    #[test]
    fn nodes_glide_from_their_old_places_and_new_ones_from_a_neighbour() {
        let mut notes = vec![note("A", "[[B]]"), note("B", "")];
        let mut cache = GraphCache::default();
        // The first layout appears in place, without a glide.
        assert!(!cache.refresh(&notes, Some(0), false));
        let before = cache.positions();
        notes.push(note("C", "[[A]]"));
        assert!(cache.refresh(&notes, Some(0), false));
        let shown = cache.positions();
        let a_before = before[0];
        let c = cache.layout.paths.iter().position(|p| p == "C").unwrap();
        // Right after the change, A is still where it was and C starts at A.
        assert!((shown[0].0 - a_before.0).abs() < 0.05);
        assert!((shown[c].0 - a_before.0).abs() < 0.05 && (shown[c].1 - a_before.1).abs() < 0.05);
        // Once the glide is over, everything sits at its place.
        cache.changed_at = Instant::now() - Duration::from_secs(1);
        assert!(!cache.gliding());
        let done = cache.positions();
        assert_eq!(done[c], (cache.layout.xs[c], cache.layout.ys[c]));
    }
}
