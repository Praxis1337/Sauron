//! The sidebar's pages: which section each belongs to, what search finds it
//! by, and how pins and collapsed sections are saved.
//!
//! Pinned comes first, above everything. Home and Settings sit outside the
//! sections (Home right after the pins, Settings in the footer). Every other page lives in one section, or in Pinned when the
//! person pinned it. A new feature is one more row in [`PAGES`].

use crate::cli::Tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Today,
    Protect,
    Tools,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Today, Section::Protect, Section::Tools];

    pub fn name(self) -> &'static str {
        match self {
            Section::Today => "Today",
            Section::Protect => "Protect",
            Section::Tools => "Tools",
        }
    }

    /// Whether the section shows a heading (and can fold). Today's pages
    /// sit right under Home without one.
    pub fn headed(self) -> bool {
        self != Section::Today
    }

    fn id(self) -> &'static str {
        match self {
            Section::Today => "today",
            Section::Protect => "protect",
            Section::Tools => "tools",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }
}

/// One page of the sidebar.
pub struct Page {
    pub tab: Tab,
    pub name: &'static str,
    /// `None` for Home and Settings, which have places of their own.
    pub section: Option<Section>,
    /// Other words search finds the page by.
    pub keywords: &'static [&'static str],
}

/// Every page, in sidebar order.
pub const PAGES: &[Page] = &[
    Page {
        tab: Tab::Home,
        name: "Home",
        section: None,
        keywords: &["start", "widgets", "dashboard"],
    },
    Page {
        tab: Tab::LogTime,
        name: "Log time",
        section: Some(Section::Today),
        keywords: &["hours", "logtime", "week", "month", "session time"],
    },
    Page {
        tab: Tab::Focus,
        name: "Focus",
        section: Some(Section::Today),
        keywords: &["timer", "pomodoro", "sprint", "flow", "tasks"],
    },
    Page {
        tab: Tab::Notes,
        name: "Notes",
        section: Some(Section::Today),
        keywords: &["markdown", "obsidian", "write", "graph", "folders"],
    },
    Page {
        tab: Tab::Monitor,
        name: "Monitor",
        section: Some(Section::Protect),
        keywords: &[
            "alerts",
            "activity",
            "screenshot",
            "camera",
            "microphone",
            "ssh",
            "vnc",
            "remote",
        ],
    },
    Page {
        tab: Tab::Vault,
        name: "Vault",
        section: Some(Section::Protect),
        keywords: &["lock", "unlock", "encrypt", "browser", "folder", "password"],
    },
    Page {
        tab: Tab::Share,
        name: "Share",
        section: Some(Section::Tools),
        keywords: &["cluster share", "send", "receive", "files", "transfer"],
    },
    Page {
        tab: Tab::Eyes,
        name: "Eyes",
        section: Some(Section::Tools),
        keywords: &["dim", "tint", "break", "20-20-20", "comfort", "screen"],
    },
    Page {
        tab: Tab::Settings,
        name: "Settings",
        section: None,
        keywords: &["preferences", "accent", "theme", "updates", "logs"],
    },
];

pub fn page(tab: Tab) -> &'static Page {
    PAGES.iter().find(|p| p.tab == tab).unwrap_or(&PAGES[0])
}

/// Only pages in a section can be pinned.
pub fn pinnable(tab: Tab) -> bool {
    page(tab).section.is_some()
}

/// Pinned until the person changes it (none by default).
pub const DEFAULT_PINS: [Tab; 0] = [];

/// The pages of `section` that aren't pinned, in order.
pub fn section_pages(section: Section, pins: &[Tab]) -> Vec<Tab> {
    PAGES
        .iter()
        .filter(|p| p.section == Some(section) && !pins.contains(&p.tab))
        .map(|p| p.tab)
        .collect()
}

/// How well `query` (trimmed, lower case) matches a name and its keywords:
/// 0 when the name starts with it, 1 when the name contains it, 2 when a
/// keyword does; `None` when nothing does.
pub fn rank(query: &str, name: &str, keywords: &[&str]) -> Option<u8> {
    let name = name.to_lowercase();
    if query.is_empty() {
        None
    } else if name.starts_with(query) {
        Some(0)
    } else if name.contains(query) {
        Some(1)
    } else if keywords.iter().any(|k| k.contains(query)) {
        Some(2)
    } else {
        None
    }
}

/// Where `query` sits in `name`, ignoring case: the byte range to show in
/// bold, or `None` when the name doesn't hold it (a keyword matched).
pub fn matched(query: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    // Lower-casing can change byte lengths; compare char by char.
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let qn = q.chars().count();
    (0..chars.len()).find_map(|i| {
        let window: String = chars
            .get(i..i + qn)?
            .iter()
            .flat_map(|(_, c)| c.to_lowercase())
            .collect();
        (window == q).then(|| {
            let end = chars.get(i + qn).map_or(name.len(), |(b, _)| *b);
            chars[i].0..end
        })
    })
}

/// The pages `query` finds, best first: names that start with it, then
/// names that contain it, then pages one of whose keywords contains it.
pub fn search(query: &str) -> Vec<Tab> {
    let q = query.trim().to_lowercase();
    let mut ranked: Vec<(u8, usize, Tab)> = PAGES
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((rank(&q, p.name, p.keywords)?, i, p.tab)))
        .collect();
    ranked.sort_by_key(|(rank, i, _)| (*rank, *i));
    ranked.into_iter().map(|(_, _, t)| t).collect()
}

/// The pages the sidebar lists, top to bottom, as Ctrl+1 to Ctrl+9 count
/// them: the pins, Home and Today's pages, then each section's pages, leaving
/// out folded sections' pages (but never the page you're on).
pub fn listed(pins: &[Tab], folded: &[Section], current: Tab) -> Vec<Tab> {
    let mut out = pins.to_vec();
    out.push(Tab::Home);
    // Sections without a heading come right under Home; they never fold.
    for section in Section::ALL.into_iter().filter(|s| !s.headed()) {
        out.extend(section_pages(section, pins));
    }
    for section in Section::ALL.into_iter().filter(|s| s.headed()) {
        let tabs = section_pages(section, pins);
        if !folded.contains(&section) {
            out.extend(tabs);
        } else if tabs.contains(&current) {
            out.push(current);
        }
    }
    out
}

/// Something new on a page since an update: a dot shows beside the page
/// until it's opened. The id is saved once seen, so give every piece of
/// news its own (`"eyes-breaks"`, not just the page).
pub struct News {
    pub id: &'static str,
    pub tab: Tab,
}

/// Add a row when a release brings something worth a look.
pub const NEWS: &[News] = &[];

/// The pages with news not yet seen.
pub fn unseen_news(seen: &[String]) -> Vec<Tab> {
    NEWS.iter()
        .filter(|n| !seen.iter().any(|s| s == n.id))
        .map(|n| n.tab)
        .collect()
}

fn tab_id(tab: Tab) -> &'static str {
    match tab {
        Tab::Home => "home",
        Tab::Monitor => "monitor",
        Tab::Vault => "vault",
        Tab::LogTime => "log_time",
        Tab::Share => "share",
        Tab::Eyes => "eyes",
        Tab::Focus => "focus",
        Tab::Notes => "notes",
        Tab::Settings => "settings",
    }
}

fn tab_from_id(id: &str) -> Option<Tab> {
    PAGES.iter().map(|p| p.tab).find(|t| tab_id(*t) == id)
}

/// Pins as saved: `log_time,focus` (empty when nothing is pinned).
pub fn pins_to_ini(pins: &[Tab]) -> String {
    pins.iter()
        .map(|t| tab_id(*t))
        .collect::<Vec<_>>()
        .join(",")
}

/// Saved pins back; names a newer Sauron wrote, unpinnable pages and
/// repeats are skipped.
pub fn pins_from_ini(s: &str) -> Vec<Tab> {
    let mut out = Vec::new();
    for t in s
        .split(',')
        .filter_map(|id| tab_from_id(id.trim()))
        .filter(|t| pinnable(*t))
    {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

pub fn sections_to_ini(sections: &[Section]) -> String {
    sections
        .iter()
        .map(|s| s.id())
        .collect::<Vec<_>>()
        .join(",")
}

pub fn sections_from_ini(s: &str) -> Vec<Section> {
    let mut out = Vec::new();
    for sec in s.split(',').filter_map(|id| Section::from_id(id.trim())) {
        if !out.contains(&sec) {
            out.push(sec);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_one_page() {
        for tab in [
            Tab::Home,
            Tab::Monitor,
            Tab::Vault,
            Tab::LogTime,
            Tab::Share,
            Tab::Eyes,
            Tab::Focus,
            Tab::Notes,
            Tab::Settings,
        ] {
            assert_eq!(PAGES.iter().filter(|p| p.tab == tab).count(), 1);
            assert_eq!(tab_from_id(tab_id(tab)), Some(tab));
        }
    }

    #[test]
    fn search_ranks_names_before_keywords() {
        assert_eq!(search("va"), vec![Tab::Vault]);
        assert_eq!(search("  LOG "), vec![Tab::LogTime, Tab::Settings]);
        assert_eq!(search("lock"), vec![Tab::Vault]);
        assert_eq!(search("s")[0], Tab::Share);
        assert!(search("").is_empty());
        assert!(search("zzz").is_empty());
    }

    #[test]
    fn pins_round_trip_and_skip_bad_names() {
        let pins = [Tab::Vault, Tab::Eyes];
        assert_eq!(pins_from_ini(&pins_to_ini(&pins)), pins);
        assert_eq!(
            pins_from_ini("home,vault,later_feature,vault,eyes"),
            vec![Tab::Vault, Tab::Eyes]
        );
        assert!(pins_from_ini("").is_empty());
    }

    #[test]
    fn pinned_pages_leave_their_section() {
        assert_eq!(
            section_pages(Section::Protect, &[Tab::Vault]),
            vec![Tab::Monitor]
        );
        assert!(DEFAULT_PINS.is_empty());
        assert_eq!(
            section_pages(Section::Today, &[Tab::LogTime, Tab::Focus]),
            vec![Tab::Notes]
        );
    }

    #[test]
    fn matched_finds_the_typed_letters() {
        assert_eq!(matched("lo", "Log time"), Some(0..2));
        assert_eq!(matched(" TIME", "Log time"), Some(4..8));
        assert_eq!(matched("x", "Log time"), None);
        assert_eq!(matched("", "Log time"), None);
    }

    #[test]
    fn listed_skips_folded_sections() {
        let pins = [Tab::Focus];
        assert_eq!(
            listed(&pins, &[Section::Tools], Tab::Home),
            vec![
                Tab::Focus,
                Tab::Home,
                Tab::LogTime,
                Tab::Notes,
                Tab::Monitor,
                Tab::Vault
            ]
        );
        // Today has no heading, so it never folds.
        assert_eq!(
            listed(&[], &[Section::Today], Tab::Home),
            vec![
                Tab::Home,
                Tab::LogTime,
                Tab::Focus,
                Tab::Notes,
                Tab::Monitor,
                Tab::Vault,
                Tab::Share,
                Tab::Eyes
            ]
        );
        // Folded, the section keeps only the page you're on.
        assert_eq!(
            listed(&pins, &[Section::Tools], Tab::Eyes),
            vec![
                Tab::Focus,
                Tab::Home,
                Tab::LogTime,
                Tab::Notes,
                Tab::Monitor,
                Tab::Vault,
                Tab::Eyes
            ]
        );
    }

    #[test]
    fn sections_round_trip() {
        let s = [Section::Tools, Section::Protect];
        assert_eq!(sections_from_ini(&sections_to_ini(&s)), s);
        assert_eq!(sections_from_ini("tools,nope,tools"), vec![Section::Tools]);
    }
}
