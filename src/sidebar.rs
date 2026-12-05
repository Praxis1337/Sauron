//! The sidebar's pages: which section each belongs to, what search finds it
//! by, and how pins and collapsed sections are saved.
//!
//! Home and Settings sit outside the sections (Home first, Settings in the
//! footer). Every other page lives in one section, or in Pinned when the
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
        keywords: &["timer", "pomodoro", "sprint", "flow", "tasks", "notes"],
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

/// Pinned until the person changes it.
pub const DEFAULT_PINS: [Tab; 2] = [Tab::LogTime, Tab::Focus];

/// The pages of `section` that aren't pinned, in order.
pub fn section_pages(section: Section, pins: &[Tab]) -> Vec<Tab> {
    PAGES
        .iter()
        .filter(|p| p.section == Some(section) && !pins.contains(&p.tab))
        .map(|p| p.tab)
        .collect()
}

/// The pages `query` finds, best first: names that start with it, then
/// names that contain it, then pages one of whose keywords contains it.
pub fn search(query: &str) -> Vec<Tab> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(u8, usize, Tab)> = PAGES
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let name = p.name.to_lowercase();
            let rank = if name.starts_with(&q) {
                0
            } else if name.contains(&q) {
                1
            } else if p.keywords.iter().any(|k| k.contains(q.as_str())) {
                2
            } else {
                return None;
            };
            Some((rank, i, p.tab))
        })
        .collect();
    ranked.sort_by_key(|(rank, i, _)| (*rank, *i));
    ranked.into_iter().map(|(_, _, t)| t).collect()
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
        assert!(section_pages(Section::Today, &DEFAULT_PINS).is_empty());
    }

    #[test]
    fn sections_round_trip() {
        let s = [Section::Tools, Section::Protect];
        assert_eq!(sections_from_ini(&sections_to_ini(&s)), s);
        assert_eq!(sections_from_ini("tools,nope,tools"), vec![Section::Tools]);
    }
}
