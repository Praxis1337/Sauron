//! The unified command palette (Ctrl+P): run any command, go to any page,
//! jump to any note or heading, or create a new note — from anywhere in the
//! app.

use crate::{
    app::{
        types::{section, Switch},
        update::focus::FocusMsg,
        App, Msg,
    },
    icons::Icon,
};
use iced::Task;
use sauron::{cli::Tab, config::ThemeMode, focus as files, sidebar, vault::Mode};
use std::time::{Duration, Instant};

/// The palette's field, so Ctrl+P and the sidebar Search button can focus it.
pub(in crate::app) const PALETTE_FIELD: &str = "palette-field";
/// Maximum results shown at once.
const LIMIT: usize = 10;

/// A command the palette runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    // Notes & Focus
    NewNote,
    NewFolder,
    NewTask,
    Rename,
    Read,
    Edit,
    Graph,
    Notes,
    Tasks,
    ShowFolder,
    FoldAll,
    UnfoldAll,
    FocusTimer,
    FocusReset,
    // Vault & Monitoring
    LockVault,
    UnlockVault,
    Monitoring,
    ClearPassGrace,
    // Eyes Comfort
    EyeDim,
    EyeBreak,
    // Home, Sidebar & Appearance
    CustomizeHome,
    SidebarCompact,
    ThemeLight,
    ThemeDark,
    ThemeSystem,
    // Settings sections, updates, logs & window
    SettingsSection(usize),
    CheckUpdates,
    OpenAuditLog,
    BugReport,
    Background,
}

const ALL_COMMANDS: &[Command] = &[
    Command::NewNote,
    Command::NewFolder,
    Command::NewTask,
    Command::FocusTimer,
    Command::LockVault,
    Command::UnlockVault,
    Command::Monitoring,
    Command::Rename,
    Command::Read,
    Command::Edit,
    Command::Graph,
    Command::Notes,
    Command::Tasks,
    Command::ShowFolder,
    Command::FoldAll,
    Command::UnfoldAll,
    Command::FocusReset,
    Command::ClearPassGrace,
    Command::EyeDim,
    Command::EyeBreak,
    Command::CustomizeHome,
    Command::SidebarCompact,
    Command::ThemeLight,
    Command::ThemeDark,
    Command::ThemeSystem,
    Command::SettingsSection(section::GENERAL),
    Command::SettingsSection(section::PROTECTION),
    Command::SettingsSection(section::ENCRYPTION),
    Command::SettingsSection(section::SHARE),
    Command::SettingsSection(section::LOG_TIME),
    Command::SettingsSection(section::ISLAND),
    Command::SettingsSection(section::FOCUS_NOTES),
    Command::SettingsSection(section::KEYBOARD),
    Command::CheckUpdates,
    Command::OpenAuditLog,
    Command::BugReport,
    Command::Background,
];

impl Command {
    /// Its area, shown on the right.
    pub fn area(self) -> &'static str {
        match self {
            Command::NewNote
            | Command::NewFolder
            | Command::Rename
            | Command::Read
            | Command::Edit
            | Command::Graph
            | Command::Notes
            | Command::ShowFolder
            | Command::FoldAll
            | Command::UnfoldAll => "Notes",
            Command::NewTask | Command::Tasks | Command::FocusTimer | Command::FocusReset => {
                "Focus"
            }
            Command::LockVault | Command::UnlockVault | Command::ClearPassGrace => "Vault",
            Command::Monitoring => "Monitor",
            Command::EyeDim | Command::EyeBreak => "Eyes",
            Command::CustomizeHome => "Home",
            Command::SidebarCompact => "Sidebar",
            Command::ThemeLight | Command::ThemeDark | Command::ThemeSystem => "Theme",
            Command::SettingsSection(_) => "Settings",
            Command::CheckUpdates => "App",
            Command::OpenAuditLog | Command::BugReport => "Logs",
            Command::Background => "Window",
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Command::NewNote => &["create", "markdown", "write", "note"],
            Command::NewFolder => &["folder", "directory", "group", "organize", "notes"],
            Command::NewTask => &["todo", "add", "create", "task", "focus"],
            Command::Rename => &["move", "folder", "title", "note"],
            Command::Read => &["preview", "markdown", "note"],
            Command::Edit => &["write", "markdown", "note"],
            Command::Graph => &["links", "connections", "map", "notes"],
            Command::Notes => &["markdown", "vault", "obsidian", "write"],
            Command::Tasks => &["todo", "board", "kanban", "focus"],
            Command::ShowFolder => &["obsidian", "vault", "directory", "files", "notes"],
            Command::FoldAll => &["collapse", "hide", "folders", "notes"],
            Command::UnfoldAll => &["expand", "show", "folders", "notes"],
            Command::FocusTimer => &[
                "timer", "pomodoro", "sprint", "flow", "work", "start", "pause",
            ],
            Command::FocusReset => &["timer", "clear", "stop", "focus"],
            Command::LockVault => &["vault", "lock", "encrypt", "folders", "browsers", "close"],
            Command::UnlockVault => &["vault", "unlock", "decrypt", "open", "password", "folders"],
            Command::Monitoring => &["monitor", "checks", "watch", "alerts", "pause", "resume"],
            Command::ClearPassGrace => &["vault", "grace", "forget", "password", "session"],
            Command::EyeDim => &[
                "eyes", "dim", "tint", "night", "comfort", "screen", "overlay",
            ],
            Command::EyeBreak => &["eyes", "20-20-20", "rest", "break"],
            Command::CustomizeHome => &["home", "widgets", "layout", "edit", "dashboard"],
            Command::SidebarCompact => &["sidebar", "collapse", "expand", "compact", "icons"],
            Command::ThemeLight => &["theme", "appearance", "light mode", "bright"],
            Command::ThemeDark => &["theme", "appearance", "dark mode", "night"],
            Command::ThemeSystem => &["theme", "appearance", "auto", "system"],
            Command::SettingsSection(section::GENERAL) => &[
                "settings",
                "general",
                "startup",
                "updates",
                "theme",
                "motion",
                "animations",
                "reduce motion",
            ],
            Command::SettingsSection(section::PROTECTION) => {
                &["settings", "protection", "security", "alerts", "bocal"]
            }
            Command::SettingsSection(section::ENCRYPTION) => {
                &["settings", "encryption", "vault", "face", "phone"]
            }
            Command::SettingsSection(section::SHARE) => {
                &["settings", "share", "lan", "transfer", "pin"]
            }
            Command::SettingsSection(section::LOG_TIME) => &[
                "settings", "log time", "attendo", "goal", "target", "idle", "reminder",
            ],
            Command::SettingsSection(section::ISLAND) => &[
                "settings",
                "island",
                "top bar",
                "clock",
                "timer",
                "notifications",
                "do not disturb",
                "dnd",
                "banners",
                "eye breaks",
                "camera",
                "alerts",
                "share requests",
            ],
            Command::SettingsSection(section::FOCUS_NOTES) => {
                &["settings", "focus", "notes", "timer", "sprint", "trash"]
            }
            Command::SettingsSection(section::KEYBOARD) => {
                &["settings", "keyboard", "shortcuts", "keys", "hotkeys"]
            }
            Command::SettingsSection(_) => &["settings"],
            Command::CheckUpdates => &["update", "version", "upgrade", "release"],
            Command::OpenAuditLog => &["audit", "logs", "history", "security", "events"],
            Command::BugReport => &["bug", "report", "diagnostics", "logs", "support"],
            Command::Background => &["hide", "minimize", "tray", "window", "close"],
        }
    }
}

/// One row in the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteHit {
    Page(Tab),
    Jump(files::Jump),
    /// Nothing is called this yet: create a note with this path.
    Create(String),
    Command(Command),
}

/// One frozen palette row kept while the closed palette fades out, so running
/// a state-changing command never flashes `"Nothing matches that."` mid-fade.
#[derive(Clone)]
pub(in crate::app) struct PaletteRowSnap {
    #[cfg_attr(not(test), allow(dead_code))]
    pub hit: PaletteHit,
    pub glyph: Icon,
    pub title: String,
    pub aside: String,
    pub accent: bool,
}

pub(in crate::app) struct Palette {
    pub query: String,
    pub cursor: usize,
    /// When it opened: it drops in and its rows arrive one after another.
    pub at: Instant,
    /// The row the highlight came from, and when: it fades across.
    pub moved_from: usize,
    pub moved_at: Instant,
    /// Snapshot of rows captured on dismiss for the fade-out copy.
    pub closing_rows: Vec<PaletteRowSnap>,
}

/// How long the palette takes to fade out once closed.
pub(in crate::app) const CLOSE_SECS: f32 = 0.12;
/// How long the highlight takes to move to another row.
pub(in crate::app) const MOVE_SECS: f32 = 0.12;
/// Rows arrive this far apart when the palette opens (the first 8 only).
pub(in crate::app) const STAGGER_SECS: f32 = 0.015;
/// How long each row takes to arrive.
pub(in crate::app) const ROW_SECS: f32 = 0.14;

impl App {
    /// A command's label as it reads right now.
    pub(in crate::app) fn palette_command_name(&self, c: Command) -> &'static str {
        match c {
            Command::NewNote => "New note",
            Command::NewFolder => "New folder",
            Command::NewTask => "New task",
            Command::Rename => "Rename or move this note",
            Command::Read => "Read view",
            Command::Edit => "Edit view",
            Command::Graph => "Show the graph",
            Command::Notes => "Go to notes",
            Command::Tasks => "Go to tasks",
            Command::ShowFolder => "Show the notes folder",
            Command::FoldAll => "Fold all folders",
            Command::UnfoldAll => "Unfold all folders",
            Command::FocusTimer if self.focus.timer.running => "Pause the focus timer",
            Command::FocusTimer => "Start a focus session",
            Command::FocusReset => "Reset the focus timer",
            Command::LockVault => "Lock the vault now",
            Command::UnlockVault => "Unlock the vault",
            Command::Monitoring if self.c.monitoring => "Pause monitoring",
            Command::Monitoring => "Resume monitoring",
            Command::ClearPassGrace => "Clear cached vault password",
            Command::EyeDim if self.c.eye_comfort.dim_enabled => "Turn screen dimming off",
            Command::EyeDim => "Turn screen dimming on",
            Command::EyeBreak => "Take an eye break now",
            Command::CustomizeHome if self.home.editing => "Done customizing Home",
            Command::CustomizeHome => "Customize Home",
            Command::SidebarCompact if self.c.ui.sidebar_icons => "Show sidebar names",
            Command::SidebarCompact => "Fold sidebar to icons",
            Command::ThemeLight => "Use light theme",
            Command::ThemeDark => "Use dark theme",
            Command::ThemeSystem => "Follow system theme",
            Command::SettingsSection(section::GENERAL) => "Settings: General",
            Command::SettingsSection(section::PROTECTION) => "Settings: Protection",
            Command::SettingsSection(section::ENCRYPTION) => "Settings: Encryption",
            Command::SettingsSection(section::SHARE) => "Settings: Share",
            Command::SettingsSection(section::LOG_TIME) => "Settings: Log time",
            Command::SettingsSection(section::ISLAND) => "Settings: Island",
            Command::SettingsSection(section::FOCUS_NOTES) => "Settings: Focus and Notes",
            Command::SettingsSection(section::KEYBOARD) => "Keyboard shortcuts",
            Command::SettingsSection(_) => "Settings",
            Command::CheckUpdates => "Check for updates",
            Command::OpenAuditLog => "Open audit log",
            Command::BugReport => "Save bug report",
            Command::Background => "Hide to background",
        }
    }

    fn palette_command_available(&self, c: Command) -> bool {
        let notes = &self.focus.notes;
        let open = notes.get(self.focus.note).is_some();
        let on_notes = self.tab == Tab::Notes;
        match c {
            Command::Rename => open,
            Command::Read => open && (!on_notes || !self.focus.read || self.focus.graph),
            Command::Edit => open && (!on_notes || self.focus.read || self.focus.graph),
            Command::Graph => !on_notes || !self.focus.graph,
            Command::FoldAll => {
                let folders = self.focus.folder_list();
                !folders.is_empty()
                    && folders
                        .iter()
                        .any(|f| !self.focus.folded_folders.contains(f))
            }
            Command::UnfoldAll => !self.focus.folded_folders.is_empty(),
            Command::FocusReset => self.focus.timer.running || self.focus.timer.elapsed > 0.,
            Command::UnlockVault => self.has_encrypted_folders() && !self.busy,
            Command::ClearPassGrace => self.pass_grace_remaining().is_some(),
            Command::EyeBreak => !self.eyes.popup_open,
            Command::SidebarCompact => crate::app::NEW_SIDEBAR && self.roomy(),
            Command::ThemeLight => self.c.theme != ThemeMode::Light,
            Command::ThemeDark => self.c.theme != ThemeMode::Dark,
            Command::ThemeSystem => self.c.theme != ThemeMode::System,
            _ => true,
        }
    }

    /// The rows for what's typed: commands, pages, notes/headings, and (when
    /// valid and not already a note) an option to create that note.
    pub(in crate::app) fn palette_hits(&self) -> Vec<PaletteHit> {
        let Some(p) = &self.palette else {
            return Vec::new();
        };
        self.palette_hits_for(p)
    }

    /// Same as [`palette_hits`](Self::palette_hits), for an explicit palette
    /// state (used while the closing copy fades out after `self.palette` is
    /// cleared).
    pub(in crate::app) fn palette_hits_for(&self, p: &Palette) -> Vec<PaletteHit> {
        let notes = &self.focus.notes;
        let q = p.query.trim().to_lowercase();
        if q.is_empty() {
            let on_notes = self.tab == Tab::Notes;
            let mut hits: Vec<PaletteHit> = Vec::new();
            // Recent notes up top when on Notes, or after core commands elsewhere.
            if on_notes {
                for j in files::jumps(notes, "", 3) {
                    hits.push(PaletteHit::Jump(j));
                }
            }
            let featured: &[Command] = if on_notes {
                &[
                    Command::NewNote,
                    Command::NewFolder,
                    Command::Rename,
                    Command::Read,
                    Command::Edit,
                    Command::Graph,
                    Command::ShowFolder,
                    Command::FocusTimer,
                    Command::LockVault,
                ]
            } else {
                &[
                    Command::NewNote,
                    Command::NewTask,
                    Command::FocusTimer,
                    Command::LockVault,
                    Command::Monitoring,
                    Command::CheckUpdates,
                ]
            };
            for &c in featured {
                if self.palette_command_available(c) && hits.len() < LIMIT {
                    hits.push(PaletteHit::Command(c));
                }
            }
            if !on_notes {
                for j in files::jumps(notes, "", 2) {
                    if hits.len() < LIMIT {
                        hits.push(PaletteHit::Jump(j));
                    }
                }
                for tab in self.side_recent() {
                    if tab != self.tab && hits.len() < LIMIT {
                        hits.push(PaletteHit::Page(tab));
                    }
                }
            }
            hits.truncate(LIMIT);
            return hits;
        }

        // Rank commands, pages, and notes/headings together by match quality.
        let mut ranked: Vec<(u8, u8, usize, PaletteHit)> = Vec::new();
        for (i, &c) in ALL_COMMANDS.iter().enumerate() {
            if !self.palette_command_available(c) {
                continue;
            }
            if let Some(r) = sidebar::rank(&q, self.palette_command_name(c), c.keywords()) {
                ranked.push((r, 0, i, PaletteHit::Command(c)));
            }
        }
        for (i, page) in sidebar::PAGES.iter().enumerate() {
            if let Some(r) = sidebar::rank(&q, page.name, page.keywords) {
                ranked.push((r, 1, i, PaletteHit::Page(page.tab)));
            }
        }
        for (i, j) in files::jumps(notes, &p.query, 6).into_iter().enumerate() {
            let n = &notes[j.note];
            let r = match &j.heading {
                Some(_) => 2,
                None if n.name.to_lowercase().starts_with(&q) => 0,
                None => 1,
            };
            ranked.push((r, 2, i, PaletteHit::Jump(j)));
        }
        ranked.sort_by_key(|(rank, kind, i, _)| (*rank, *kind, *i));

        let typed = p.query.trim();
        let can_create = !typed.is_empty() && files::find_note(notes, typed).is_none() && {
            let (folder, base) = files::split_path(typed);
            files::path_problem(&folder, &base, notes, None).is_none()
        };
        let cap = if can_create { LIMIT - 1 } else { LIMIT };
        let mut out: Vec<PaletteHit> = ranked
            .into_iter()
            .take(cap)
            .map(|(_, _, _, hit)| hit)
            .collect();
        if can_create {
            out.push(PaletteHit::Create(typed.to_string()));
        }
        out
    }

    pub(in crate::app) fn handle_palette(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::PaletteOpen => {
                // Never open behind a modal dialog or the welcome screen.
                if self.modal.is_some() || self.welcome.is_some() {
                    return Task::none();
                }
                // Close any legacy sidebar search state so overlays never stack.
                self.side_query.clear();
                self.side_search_open = false;
                self.side.panel = false;
                self.side.focused = false;
                self.ensure_focus_loaded();
                let now = Instant::now();
                self.palette_closing = None;
                self.palette = Some(Palette {
                    query: String::new(),
                    cursor: 0,
                    at: now,
                    moved_from: 0,
                    moved_at: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
                    closing_rows: Vec::new(),
                });
                // The field is in the window from now on, even while the
                // panel waits for the page's picture (see palette_panel), so
                // this finds it rather than only unfocusing what had focus.
                return iced::widget::operation::focus(PALETTE_FIELD);
            }
            Msg::PaletteQuery(q) => {
                if let Some(p) = &mut self.palette {
                    p.query = q;
                    p.cursor = 0;
                }
            }
            Msg::PaletteMove(step) => {
                let count = self.palette_hits().len();
                if let Some(p) = &mut self.palette {
                    if count > 0 {
                        p.moved_from = p.cursor;
                        p.moved_at = Instant::now();
                        p.cursor = (p.cursor as i32 + step).rem_euclid(count as i32) as usize;
                    }
                }
            }
            Msg::PaletteSubmit => {
                let at = self.palette.as_ref().map_or(0, |p| p.cursor);
                return self.update(Msg::PalettePick(at));
            }
            Msg::PalettePick(i) => {
                let Some(hit) = self.palette_hits().get(i).cloned() else {
                    return Task::none();
                };
                self.palette_dismiss();
                return self.palette_run(hit);
            }
            Msg::PaletteClose => self.palette_dismiss(),
            _ => {}
        }
        Task::none()
    }

    /// Closes the palette at once (it takes no more keys), leaving a copy
    /// with frozen rows to fade out over [`CLOSE_SECS`].
    pub(in crate::app) fn palette_dismiss(&mut self) {
        if let Some(mut p) = self.palette.take() {
            // Reduce motion: no copy fading out, it's just gone.
            if self.calm() {
                self.palette_closing = None;
                return;
            }
            p.closing_rows = self
                .palette_hits_for(&p)
                .into_iter()
                .map(|hit| self.palette_row_snap(&hit))
                .collect();
            self.palette_closing = Some((p, Instant::now()));
        }
    }

    /// Notes page, from wherever the app is.
    fn palette_to_notes(&mut self) -> Task<Msg> {
        self.update(Msg::Tab(Tab::Notes))
    }

    fn palette_run(&mut self, hit: PaletteHit) -> Task<Msg> {
        match hit {
            PaletteHit::Page(tab) => self.update(Msg::Tab(tab)),
            PaletteHit::Jump(j) => {
                let go = self.palette_to_notes();
                let open = match j.heading {
                    Some(h) => self.handle_focus(FocusMsg::JumpHeading(j.note, h)),
                    None => self.handle_focus(FocusMsg::Note(j.note)),
                };
                Task::batch([go, open])
            }
            PaletteHit::Create(name) => {
                let go = self.palette_to_notes();
                let make = self.handle_focus(FocusMsg::OpenLink(name));
                self.focus.read = false;
                Task::batch([go, make])
            }
            PaletteHit::Command(c) => match c {
                Command::NewNote => {
                    let go = self.palette_to_notes();
                    Task::batch([go, self.handle_focus(FocusMsg::NewNote)])
                }
                Command::NewFolder => {
                    let go = self.palette_to_notes();
                    Task::batch([go, self.handle_focus(FocusMsg::StartAddFolder(true))])
                }
                Command::NewTask => {
                    let tab = self.update(Msg::Tab(Tab::Focus));
                    let create = self.handle_focus(FocusMsg::CreateTask(None));
                    Task::batch([tab, create])
                }
                Command::Rename => {
                    let go = self.palette_to_notes();
                    self.focus.graph = false;
                    self.focus.trash_open = false;
                    self.focus.trash_armed = None;
                    Task::batch([
                        go,
                        iced::widget::operation::focus(crate::app::update::focus::NAME_FIELD),
                    ])
                }
                Command::Read | Command::Edit => {
                    let go = self.palette_to_notes();
                    let read = self.handle_focus(FocusMsg::Read(c == Command::Read));
                    Task::batch([go, read])
                }
                Command::Graph => {
                    let go = self.palette_to_notes();
                    Task::batch([go, self.handle_focus(FocusMsg::Graph(true))])
                }
                Command::Notes => self.palette_to_notes(),
                Command::Tasks => self.update(Msg::Tab(Tab::Focus)),
                Command::ShowFolder => self.update(Msg::OpenFolder(self.focus.dir.clone())),
                Command::FoldAll => {
                    let now = Instant::now();
                    for folder in self.focus.folder_list() {
                        if self.focus.folded_folders.insert(folder.clone()) {
                            self.focus.fold_at.insert(folder, now);
                        }
                    }
                    self.palette_to_notes()
                }
                Command::UnfoldAll => {
                    let now = Instant::now();
                    for folder in self.focus.folded_folders.drain() {
                        self.focus.fold_at.insert(folder, now);
                    }
                    self.palette_to_notes()
                }
                Command::FocusTimer => self.update(Msg::Flow(FocusMsg::Toggle)),
                Command::FocusReset => self.update(Msg::Flow(FocusMsg::Reset)),
                Command::LockVault => self.update(Msg::LockAll),
                Command::UnlockVault => self.update(Msg::Open(Mode::Decrypt)),
                Command::Monitoring => {
                    self.update(Msg::Toggle(Switch::Monitoring, !self.c.monitoring))
                }
                Command::ClearPassGrace => self.update(Msg::ClearPassGrace),
                Command::EyeDim => self.update(Msg::EyeDimToggle(!self.c.eye_comfort.dim_enabled)),
                Command::EyeBreak => self.update(Msg::EyeTakeBreakNow),
                Command::CustomizeHome => {
                    let on = !self.home.editing;
                    let tab = self.update(Msg::Tab(Tab::Home));
                    let edit = self.update(Msg::HomeCustomize(on));
                    Task::batch([tab, edit])
                }
                Command::SidebarCompact => self.update(Msg::SideIcons(!self.c.ui.sidebar_icons)),
                Command::ThemeLight => self.update(Msg::SetTheme(ThemeMode::Light)),
                Command::ThemeDark => self.update(Msg::SetTheme(ThemeMode::Dark)),
                Command::ThemeSystem => self.update(Msg::SetTheme(ThemeMode::System)),
                Command::SettingsSection(section) => {
                    let tab = self.update(Msg::Tab(Tab::Settings));
                    let sec = self.update(Msg::SettingsSection(section));
                    Task::batch([tab, sec])
                }
                Command::CheckUpdates => self.update(Msg::CheckUpdates),
                Command::OpenAuditLog => self.update(Msg::OpenAuditLog),
                Command::BugReport => self.update(Msg::BugReport),
                Command::Background => self.update(Msg::Background),
            },
        }
    }
}
