//! The pages with a real pointer, wheel and keys: what a popup, another
//! section or a change made in another app leaves as it was.

use super::*;
use crate::app::update::focus::FocusMsg as F;
use iced::advanced::{
    clipboard,
    widget::{
        operation::{Operation, Scrollable},
        Id, Tree,
    },
    Layout, Shell,
};
use iced::mouse::{Button, Cursor, Event as Mouse, ScrollDelta};
use iced::{Point, Rectangle, Size, Vector};
use sauron::focus::Section;
use std::fs;

const SMALLEST: Size = Size::new(780., 520.);

/// The window kept from one frame to the next, as iced keeps it: only its
/// widgets' state is, the view is built anew each time.
pub(super) struct Win {
    tree: Tree,
    renderer: iced::Renderer,
    size: Size,
    at: Cursor,
}

impl Win {
    pub(super) fn new(app: &mut App, size: Size) -> Self {
        app.window_size = size;
        let tree = Tree::new(app.render());
        Self {
            tree,
            renderer: headless_renderer(),
            size,
            at: Cursor::Unavailable,
        }
    }

    pub(super) fn operate(&mut self, app: &App, op: &mut dyn Operation) {
        let mut view = app.render();
        self.tree.diff(&view);
        let node = lay_out(&mut view, &mut self.tree, &self.renderer, self.size);
        view.as_widget_mut()
            .operate(&mut self.tree, Layout::new(&node), &self.renderer, op);
    }

    /// One event, and what it says told to the app in that order, as iced does.
    pub(super) fn event(&mut self, app: &mut App, event: iced::Event) -> Vec<String> {
        let mut said = Vec::new();
        {
            let mut view = app.render();
            self.tree.diff(&view);
            let node = lay_out(&mut view, &mut self.tree, &self.renderer, self.size);
            view.as_widget_mut().update(
                &mut self.tree,
                &event,
                Layout::new(&node),
                self.at,
                &self.renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut said),
                &Rectangle::new(Point::ORIGIN, self.size),
            );
        }
        let names = said.iter().map(|m| format!("{m:?}")).collect();
        for m in said {
            let task = app.update(m);
            self.run(app, task);
        }
        names
    }

    pub(super) fn point(&mut self, app: &mut App, x: f32, y: f32) -> Vec<String> {
        let position = Point::new(x, y);
        self.at = Cursor::Available(position);
        self.event(app, iced::Event::Mouse(Mouse::CursorMoved { position }))
    }

    pub(super) fn click(&mut self, app: &mut App, x: f32, y: f32) {
        self.point(app, x, y);
        self.event(app, iced::Event::Mouse(Mouse::ButtonPressed(Button::Left)));
        self.event(app, iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)));
    }

    pub(super) fn wheel(&mut self, app: &mut App, x: f32, y: f32, clicks: f32) {
        self.point(app, x, y);
        let delta = ScrollDelta::Lines { x: 0., y: -clicks };
        self.event(app, iced::Event::Mouse(Mouse::WheelScrolled { delta }));
    }

    pub(super) fn type_key(&mut self, app: &mut App, c: &str) -> Vec<String> {
        use iced::keyboard::{key, Event, Key, Location, Modifiers};
        let key = Key::Character(c.into());
        self.event(
            app,
            iced::Event::Keyboard(Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
                location: Location::Standard,
                modifiers: Modifiers::empty(),
                text: Some(c.into()),
                repeat: false,
            }),
        )
    }

    /// Runs what a message asked of the widgets (focus this, scroll there).
    pub(super) fn run(&mut self, app: &App, task: iced::Task<Msg>) {
        use futures_util::{FutureExt, StreamExt};
        let Some(mut actions) = iced_runtime::task::into_stream(task) else {
            return;
        };
        while let Some(Some(action)) = actions.next().now_or_never() {
            if let iced_runtime::Action::Widget(mut op) = action {
                self.operate(app, &mut *op);
            }
        }
    }

    pub(super) fn tell(&mut self, app: &mut App, msg: Msg) {
        let task = app.update(msg);
        self.run(app, task);
    }

    /// How far down everything that scrolls is.
    pub(super) fn scrolled(&mut self, app: &App) -> Vec<f32> {
        struct Down(Vec<f32>);
        impl Operation for Down {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn scrollable(
                &mut self,
                _: Option<&Id>,
                _: Rectangle,
                _: Rectangle,
                translation: Vector,
                _: &mut dyn Scrollable,
            ) {
                self.0.push(translation.y);
            }
        }
        let mut down = Down(Vec::new());
        self.operate(app, &mut down);
        down.0
    }

    pub(super) fn focused(&mut self) -> usize {
        let fields = text_fields(&mut self.tree);
        fields.iter().filter(|f| f.is_focused()).count()
    }
}

fn tasks_md(app: &App) -> String {
    fs::read_to_string(app.focus.dir.join("Tasks.md")).unwrap_or_default()
}

pub(super) fn notes_app(name: &str, notes: &[(&str, &str)]) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    let _ = app.update(Msg::Tab(Tab::Notes));
    let dir = app.focus.dir.clone();
    for (file, text) in notes {
        write_note(&dir, file, text);
    }
    app.focus_load();
    (app, home)
}

#[test]
fn a_tag_after_the_date_outlives_another_day() {
    let (mut app, home) = calm_app("pages-date-tag");
    let dir = app.focus.dir.clone();
    let due = chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    write_note(&dir, "Tasks.md", &format!("- [ ] Revise 📅 {due} #exam\n"));
    app.focus_load();
    let _ = app.update(Msg::Tab(Tab::Focus));
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::CardPress(id));
    flow(&mut app, F::CardRelease);
    flow(&mut app, F::TaskDate("2027-01-05".into()));
    second_later(&mut app);
    let md = tasks_md(&app);
    assert!(md.contains("2027-01-05") && md.contains("#exam"), "{md}");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn unticked_in_obsidian_stays_unticked() {
    let (mut app, home) = calm_app("pages-untick");
    let dir = app.focus.dir.clone();
    write_note(
        &dir,
        "Tasks.md",
        "# Tasks\n\n## To Do\n\n## In Progress\n\n## Done\n- [x] ft_printf\n",
    );
    app.focus_load();
    write_outside(
        &dir,
        "Tasks.md",
        "# Tasks\n\n## To Do\n\n## In Progress\n\n## Done\n- [ ] ft_printf\n",
    );
    second_later(&mut app);
    let section = app.focus.tasks[0].section;
    flow(&mut app, F::NewTask("One more".into()));
    flow(&mut app, F::AddTask);
    second_later(&mut app);
    let md = tasks_md(&app);
    assert!(md.contains("One more"));
    assert!(
        section != Section::Done && md.contains("- [ ] ft_printf"),
        "{md}"
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn nested_subtasks_stay_nested() {
    let (mut app, home) = calm_app("pages-nested");
    let dir = app.focus.dir.clone();
    let project = "- [ ] Project\n\t- [ ] Part 1\n\t\t- [ ] detail\n\t- [ ] Part 2\n";
    write_note(
        &dir,
        "Tasks.md",
        &format!("# Tasks\n\n## To Do\n{project}- [ ] Other\n"),
    );
    app.focus_load();
    let other = app.focus.tasks[1].id;
    flow(&mut app, F::Tick(other));
    second_later(&mut app);
    let md = tasks_md(&app);
    assert!(md.contains("- [x] Other"));
    assert!(md.contains(project), "{md}");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_rename_reaches_the_tasks_links() {
    let notes = [
        ("Exam.md", "x"),
        ("Plan.md", "see [[Exam]]"),
        ("Tasks.md", "- [ ] Revise [[Exam]]\n"),
    ];
    let (mut app, home) = notes_app("pages-rename-task", &notes);
    click_note(&mut app, "Exam");
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Final exam".into()));
    flow(&mut app, F::NamingDone);
    assert_eq!(
        app.focus.notes[note_at(&app, "Plan")].text,
        "see [[Final exam]]"
    );
    let title = app.focus.tasks[0].title.clone();
    let count = app.focus.notes.len();
    // The chip on its card.
    let chip = sauron::focus::links(&title).remove(0);
    flow(&mut app, F::OpenLink(chip.clone()));
    second_later(&mut app);
    assert_eq!(title, "Revise [[Final exam]]");
    assert_eq!(
        (open_path(&app).as_str(), app.focus.notes.len()),
        ("Final exam", count)
    );
    assert!(tasks_md(&app).contains("[[Final exam]]"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_moved_folder_reaches_the_tasks_links() {
    let notes = [
        ("School/Exam.md", "x"),
        ("Old/a.md", "a"),
        ("Tasks.md", "- [ ] Revise [[School/Exam]]\n"),
    ];
    let (mut app, home) = notes_app("pages-move-task", &notes);
    flow(&mut app, F::MoveFolder("School".into(), "Old".into()));
    assert!(
        app.focus.dir.join("Old/School/Exam.md").is_file(),
        "{}",
        app.focus.error
    );
    let title = app.focus.tasks[0].title.clone();
    flow(
        &mut app,
        F::OpenLink(sauron::focus::links(&title).remove(0)),
    );
    assert_eq!(open_path(&app), "Old/School/Exam");
    fs::remove_dir_all(home).unwrap();
}

/// Writing in One, which another app renames or deletes.
fn open_note_gone(name: &str, gone: fn(&std::path::Path)) -> (App, PathBuf, Vec<String>) {
    let (mut app, home) = notes_app(name, &[("One.md", "first\n"), ("Two.md", "second\n")]);
    // One was last changed an hour ago, so it's the second of the list.
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    let one = fs::File::options()
        .write(true)
        .open(app.focus.dir.join("One.md"));
    one.unwrap().set_modified(hour_ago).unwrap();
    app.focus_load();
    click_note(&mut app, "One");
    flow(&mut app, F::Read(false));
    let size = Size::new(1240., 760.);
    let mut win = Win::new(&mut app, size);
    let places = window_places(&app, size);
    // In the text: under the row of Edit, Read and Graph.
    let edit = places.iter().rev().find(|(t, _)| t == "Edit").unwrap().1;
    win.click(&mut app, edit.x, edit.y + 160.);
    let typed = win.type_key(&mut app, "q");
    assert!(
        app.focus.notes[app.focus.note].text.contains('q'),
        "typing works: {typed:?}"
    );
    second_later(&mut app);
    gone(&app.focus.dir.clone());
    app.focus.error.clear();
    second_later(&mut app);
    let error = app.focus.error.clone();
    win.type_key(&mut app, "z");
    second_later(&mut app);
    (app, home, vec![error])
}

#[test]
fn the_open_note_deleted_elsewhere() {
    let (app, home, said) = open_note_gone("pages-gone", |dir| {
        fs::remove_file(dir.join("One.md")).unwrap();
    });
    let two = fs::read_to_string(app.focus.dir.join("Two.md")).unwrap();
    assert!(said[0].contains("One"), "nothing said");
    assert_eq!(two, "second\n", "typed into another note");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_open_note_renamed_elsewhere() {
    let (app, home, _) = open_note_gone("pages-gone-renamed", |dir| {
        fs::rename(dir.join("One.md"), dir.join("Renamed.md")).unwrap();
    });
    let two = fs::read_to_string(app.focus.dir.join("Two.md")).unwrap();
    assert_eq!(two, "second\n", "typed into another note");
    assert_eq!(open_path(&app), "Renamed");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_folder_name_is_taken_by_going_on() {
    let notes = [("School/A.md", "a"), ("Other.md", "other")];
    let (mut app, home) = notes_app("pages-folder-name", &notes);
    let dir = app.focus.dir.clone();
    click_note(&mut app, "School/A");
    flow(&mut app, F::RenameFolder("School".into()));
    flow(&mut app, F::FolderRenameDraft("Uni".into()));
    click_text(&mut app);
    paste(&mut app, "more ");
    write_outside(&dir, "Other.md", "changed outside");
    second_later(&mut app);
    second_later(&mut app);
    let other = app.focus.notes[note_at(&app, "Other")].text.clone();
    let renamed = dir.join("Uni/A.md").is_file();
    click_note(&mut app, "Other");
    assert_eq!(other, "changed outside");
    assert!(renamed);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn links_with_accents_or_md_open_their_note() {
    let notes = [
        ("École.md", "x"),
        ("Ideas.md", "y"),
        ("Plan.md", "[[école]] [[Ideas.md]]"),
    ];
    let (mut app, home) = notes_app("pages-accents", &notes);
    click_note(&mut app, "Plan");
    flow(&mut app, F::OpenLink("école".into()));
    let mut wrong = Vec::new();
    if app.focus.notes.len() != 3 {
        wrong.push(format!(
            "[[école]] opened {:?}, {} notes",
            open_path(&app),
            app.focus.notes.len()
        ));
    }
    second_later(&mut app);
    click_note(&mut app, "Ideas");
    flow(&mut app, F::RenameOpen);
    flow(&mut app, F::NamingDraft("Plans".into()));
    flow(&mut app, F::NamingDone);
    let text = app.focus.notes[note_at(&app, "Plan")].text.clone();
    let count = app.focus.notes.len();
    let link = sauron::focus::links(&text).remove(1);
    flow(&mut app, F::OpenLink(link.clone()));
    if app.focus.notes.len() != count || open_path(&app) != "Plans" {
        wrong.push(format!(
            "after the rename [[{link}]] opened {:?}, {count} -> {} notes",
            open_path(&app),
            app.focus.notes.len()
        ));
    }
    fs::remove_dir_all(home).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_note_past_4_mib() {
    let line = format!("{}\n", "x".repeat(1023));
    let (mut app, home) = notes_app("pages-big", &[("Big.md", &line.repeat(4095))]);
    let dir = app.focus.dir.clone();
    click_note(&mut app, "Big");
    flow(&mut app, F::Read(false));
    assert!(!app.focus.notes[note_at(&app, "Big")].read_only);
    paste(&mut app, &"y".repeat(5000));
    second_later(&mut app);
    paste(&mut app, "more ");
    second_later(&mut app);
    let i = note_at(&app, "Big");
    let copy = dir.join("Big (Sauron conflict).md");
    assert!(!copy.exists() && !app.focus.notes[i].read_only);
    assert!(app.focus.error.contains("4 MiB"));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_new_note_can_be_named_while_searching() {
    let (mut app, home) = notes_app("pages-search", &[("Exam.md", "exam text")]);
    let size = Size::new(1240., 760.);
    let mut win = Win::new(&mut app, size);
    let places = window_places(&app, size);
    let row = places.iter().rev().find(|(t, _)| t == "Exam").unwrap().1;
    // The search box, over the list.
    let _ = (1..20).map(|n| row.y - 6. * n as f32).find(|y| {
        win.click(&mut app, row.x + 20., *y);
        win.focused() == 1
    });
    for c in ["e", "x", "a", "m"] {
        win.type_key(&mut app, c);
    }
    assert_eq!(app.focus.note_query, "exam");
    win.tell(&mut app, Msg::Flow(F::NewNote));
    for c in ["M", "a", "t", "h", "s"] {
        win.type_key(&mut app, c);
    }
    assert!(
        app.focus.naming_draft.contains("Maths"),
        "the name went nowhere"
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn picture_and_heading_links() {
    let (mut app, home) = notes_app(
        "pages-picture",
        &[(
            "Plan.md",
            "# Plan\n\n![[photo.png]] [[subject.pdf]] [[#Exercises]]\n\n## Exercises\n",
        )],
    );
    let dir = app.focus.dir.clone();
    fs::write(dir.join("photo.png"), b"\x89PNG").unwrap();
    click_note(&mut app, "Plan");
    flow(&mut app, F::Read(true));
    let mut wrong = Vec::new();
    flow(&mut app, F::OpenLink("#Exercises".into()));
    if !app.focus.error.is_empty() || open_path(&app) != "Plan" {
        wrong.push(format!(
            "[[#Exercises]] says {:?}, open {:?}",
            app.focus.error,
            open_path(&app)
        ));
    }
    for file in ["photo.png", "subject.pdf"] {
        flow(&mut app, F::OpenLink(file.into()));
        second_later(&mut app);
        let made = dir.join(format!("{file}.md"));
        if made.exists() {
            wrong.push(format!(
                "[[{file}]] made {file}.md: {:?}",
                fs::read_to_string(made).unwrap()
            ));
        }
    }
    // A link to a note that isn't there yet still makes it, dots and all.
    flow(&mut app, F::OpenLink("Week 1.2".into()));
    assert_eq!(open_path(&app), "Week 1.2");
    fs::remove_dir_all(home).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn most(v: &[f32]) -> f32 {
    v.iter().copied().fold(0., f32::max)
}

#[test]
fn a_popup_leaves_the_page_where_it_was() {
    let mut wrong = Vec::new();
    let pages: [(&str, Tab, usize); 3] = [
        (
            "Protection",
            Tab::Settings,
            crate::app::types::section::PROTECTION,
        ),
        (
            "Encryption",
            Tab::Settings,
            crate::app::types::section::ENCRYPTION,
        ),
        (
            "General",
            Tab::Settings,
            crate::app::types::section::GENERAL,
        ),
    ];
    for (n, (name, tab, section)) in pages.into_iter().enumerate() {
        let (mut app, home) = calm_app(&format!("pages-popup-{n}"));
        let _ = app.update(Msg::Tab(tab));
        app.settings_section = section;
        let mut win = Win::new(&mut app, SMALLEST);
        win.wheel(&mut app, 500., 300., 3.);
        let before = most(&win.scrolled(&app));
        // Any popup: this one opens and closes with nothing else changed.
        win.tell(&mut app, Msg::ShowHowKept);
        assert!(app.modal.is_some());
        win.scrolled(&app);
        win.tell(&mut app, Msg::Close);
        app.ask.dismiss();
        assert!(app.modal.is_none());
        let after = most(&win.scrolled(&app));
        assert!(before > 0., "{name} scrolls");
        if after != before {
            wrong.push(format!("{name}: {before} -> {after}"));
        }
        fs::remove_dir_all(home).unwrap();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_alert_leaves_the_cursor_in_its_field() {
    let (mut app, home) = notes_app("pages-popup-field", &[("Exam.md", "text")]);
    let size = Size::new(1240., 760.);
    let mut win = Win::new(&mut app, size);
    let row = window_places(&app, size)
        .iter()
        .rev()
        .find(|(t, _)| t == "Exam")
        .unwrap()
        .1;
    (1..20).map(|n| row.y - 6. * n as f32).find(|y| {
        win.click(&mut app, row.x + 20., *y);
        win.focused() == 1
    });
    win.type_key(&mut app, "e");
    assert_eq!(app.focus.note_query, "e");
    win.tell(&mut app, Msg::ShowHowKept);
    win.scrolled(&app);
    win.tell(&mut app, Msg::Close);
    app.ask.dismiss();
    win.type_key(&mut app, "x");
    assert_eq!(app.focus.note_query, "ex");
    fs::remove_dir_all(home).unwrap();
}

/// Where the pointer enters and leaves each thing `lit` names, going right
/// a pixel at a time along `y`.
fn sweep<T: PartialEq + Copy + std::fmt::Debug>(
    app: &mut App,
    win: &mut Win,
    y: f32,
    from: f32,
    lit: impl Fn(&App) -> Option<T>,
) -> Vec<(T, f32, f32)> {
    let mut runs: Vec<(T, f32, f32)> = Vec::new();
    let mut x = from;
    while x < win.size.width - 1. {
        win.point(app, x, y);
        if let Some(now) = lit(app) {
            match runs.last_mut().filter(|r| r.0 == now) {
                Some(r) => r.2 = x,
                None => runs.push((now, x, x)),
            }
        }
        x += 2.;
    }
    runs
}

#[test]
fn the_home_widget_pointed_at_is_lit() {
    let mut wrong = Vec::new();
    for editing in [false, true] {
        let (mut app, home) = calm_app(&format!("pages-home-hover-{editing}"));
        let _ = app.update(Msg::Tab(Tab::Home));
        if editing {
            let _ = app.update(Msg::HomeCustomize(true));
        }
        let mut win = Win::new(&mut app, Size::new(1240., 760.));
        let runs = [200., 320., 440., 560., 680.]
            .into_iter()
            .map(|y| (y, sweep(&mut app, &mut win, y, 210., |a| a.home.hover)));
        let (y, runs) = runs.into_iter().find(|(_, r)| r.len() > 1).unwrap();
        let ((a, _, a_end), (b, b_start, _)) = (runs[0], runs[1]);
        for (from, from_x, to, to_x) in [
            (a, a_end - 3., b, b_start + 3.),
            (b, b_start + 3., a, a_end - 3.),
        ] {
            win.point(&mut app, from_x, y);
            assert_eq!(app.home.hover, Some(from));
            win.point(&mut app, to_x, y);
            // Still nothing as it goes on inside.
            win.point(&mut app, to_x + (to_x - from_x).signum() * 20., y);
            if app.home.hover != Some(to) {
                wrong.push(format!(
                    "editing {editing}: {from:?} -> {to:?} gives {:?}",
                    app.home.hover
                ));
            }
            win.point(&mut app, 100., y);
        }
        // Down a column: the widget below, then back up.
        let x = 300.;
        let mut down: Vec<(sauron::home_layout::Widget, f32, f32)> = Vec::new();
        for y in (150..740).step_by(2).map(|y| y as f32) {
            win.point(&mut app, x, y);
            if let Some(w) = app.home.hover {
                match down.last_mut().filter(|r| r.0 == w) {
                    Some(r) => r.2 = y,
                    None => down.push((w, y, y)),
                }
            }
        }
        if let [(a, _, a_end), (b, b_start, _), ..] = down[..] {
            for (from, from_y, to, to_y) in [
                (a, a_end - 3., b, b_start + 3.),
                (b, b_start + 3., a, a_end - 3.),
            ] {
                win.point(&mut app, 100., 300.);
                win.point(&mut app, x, from_y);
                win.point(&mut app, x, to_y);
                if app.home.hover != Some(to) {
                    wrong.push(format!(
                        "editing {editing}: down, {from:?} -> {to:?} gives {:?}",
                        app.home.hover
                    ));
                }
            }
        }
        fs::remove_dir_all(home).unwrap();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A bar, and from where to where the pointer is on it.
type Bar = (usize, f32, f32);

fn log_time(name: &str) -> (App, PathBuf, Win, f32, Vec<Bar>) {
    let (mut app, home) = calm_app(name);
    app.c.logtime_setup_seen = true;
    let _ = app.update(Msg::Tab(Tab::LogTime));
    app.modal = None;
    let size = Size::new(1240., 900.);
    let mut win = Win::new(&mut app, size);
    let places = window_places(&app, size);
    let mon = places
        .iter()
        .rev()
        .find(|(t, _)| t == "Mon")
        .unwrap_or_else(|| panic!("{places:?}"))
        .1;
    let y = mon.y + 5.;
    let runs = sweep(&mut app, &mut win, y, 210., |a| a.logtime.hover_bar);
    (app, home, win, y, runs)
}

#[test]
fn the_bar_pointed_at_is_lit() {
    let (mut app, home, mut win, y, runs) = log_time("pages-bars");
    assert_eq!(runs.len(), 7);
    let mut wrong = Vec::new();
    for pair in runs.windows(2) {
        let ((a, _, a_end), (b, b_start, _)) = (pair[0], pair[1]);
        for (from, from_x, to, to_x) in [
            (a, a_end - 3., b, b_start + 3.),
            (b, b_start + 3., a, a_end - 3.),
        ] {
            win.point(&mut app, from_x, y);
            win.point(&mut app, to_x, y);
            if app.logtime.hover_bar != Some(to) {
                wrong.push(format!(
                    "{from} -> {to} ({} px): {:?}",
                    to_x - from_x,
                    app.logtime.hover_bar
                ));
            }
            win.point(&mut app, 100., y);
        }
    }
    fs::remove_dir_all(home).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn nothing_stays_lit_once_left() {
    let mut wrong = Vec::new();
    let (mut app, home, mut win, y, runs) = log_time("pages-bar-stuck");
    // A day that has gone by can be clicked: the last one that opens.
    let bar = runs.iter().rev().find(|(_, from, to)| {
        win.point(&mut app, 100., y);
        win.click(&mut app, (from + to) / 2., y);
        app.modal.is_some()
    });
    assert!(bar.is_some(), "no bar opens its day");
    // The pointer goes to the popup's button, and Esc closes it.
    win.point(&mut app, 100., 700.);
    win.tell(&mut app, Msg::Close);
    app.ask.dismiss();
    win.point(&mut app, 100., 710.);
    win.point(&mut app, 90., 720.);
    if app.logtime.hover_bar.is_some() {
        wrong.push(format!("bar {:?}", app.logtime.hover_bar));
    }
    fs::remove_dir_all(home).unwrap();

    let (mut app, home) = calm_app("pages-home-stuck");
    app.c.logtime_setup_seen = true;
    let _ = app.update(Msg::Tab(Tab::Home));
    let mut win = Win::new(&mut app, Size::new(1240., 760.));
    let runs = sweep(&mut app, &mut win, 320., 210., |a| a.home.hover);
    let (_, from, to) = runs[0];
    win.point(&mut app, (from + to) / 2., 320.);
    win.event(
        &mut app,
        iced::Event::Mouse(Mouse::ButtonPressed(Button::Left)),
    );
    // Let go: the window's own listener says so.
    win.tell(&mut app, Msg::HomeRelease);
    assert!(app.tab != Tab::Home);
    app.modal = None;
    win.point(&mut app, 100., 300.);
    win.tell(&mut app, Msg::Tab(Tab::Home));
    win.point(&mut app, 100., 310.);
    win.point(&mut app, 90., 320.);
    if app.home.hover.is_some() {
        wrong.push(format!("widget {:?}", app.home.hover));
    }
    fs::remove_dir_all(home).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_settings_section_opens_at_its_top() {
    use crate::app::types::section;
    let mut wrong = Vec::new();
    for size in [SMALLEST, Size::new(980., 640.)] {
        for to in (0..8).filter(|s| *s != section::PROTECTION) {
            let (mut app, home) = calm_app(&format!("pages-section-{to}-{}", size.width));
            let _ = app.update(Msg::Tab(Tab::Settings));
            let _ = app.update(Msg::SettingsSection(section::PROTECTION));
            let mut win = Win::new(&mut app, size);
            win.wheel(&mut app, 600., 400., 40.);
            win.tell(&mut app, Msg::SettingsSection(to));
            let after = most(&win.scrolled(&app));
            if after != 0. {
                wrong.push(format!(
                    "{} x {}: section {to} opens {after} px down",
                    size.width, size.height
                ));
            }
            fs::remove_dir_all(home).unwrap();
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn esc_answers_the_question_in_front() {
    let mut wrong = Vec::new();
    for (n, what) in ["New menu", "a note's menu", "a folder being carried"]
        .into_iter()
        .enumerate()
    {
        let (mut app, home) = notes_app(
            &format!("pages-esc-{n}"),
            &[("Exam.md", "x"), ("School/A.md", "a")],
        );
        let zen = home.join(".zen");
        fs::create_dir_all(&zen).unwrap();
        let digest = <sha2::Sha256 as sha2::Digest>::digest(zen.as_os_str().as_encoded_bytes());
        let place = app.p.vault_dir.join(format!("sg-{digest:x}"));
        fs::create_dir_all(place.join("cipher")).unwrap();
        fs::write(place.join("path"), zen.as_os_str().as_encoded_bytes()).unwrap();
        app.c.encrypt_dirs.push(zen);
        app.count = Ok(1);
        app.helper_ready = true;
        match n {
            0 => flow(&mut app, F::NewMenu(true)),
            1 => {
                let note = crate::app::focus::NoteTarget::Note("Exam".into());
                flow(&mut app, F::Context(Some(note)));
            }
            _ => flow(&mut app, F::FolderPress("School".into())),
        }
        // Zen, opened from the dock.
        let _ = app.update(Msg::OpenBrowser("zen".into(), Vec::new()));
        assert!(matches!(app.modal, Some(Modal::Pass(_))));
        let _ = app.update(Msg::Close);
        if app.modal.is_some() {
            wrong.push(format!(
                "{what} left open: the first Esc leaves the question there"
            ));
        }
        fs::remove_dir_all(home).unwrap();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_sleep_starts_the_break_timer_over() {
    let (mut app, home) = calm_app("pages-sleep");
    app.c.eye_comfort.reminder_enabled = true;
    let interval = u64::from(app.c.eye_comfort.interval_mins) * 60;
    let _ = app.tick_eye_break();
    app.eyes.timer.postpone_mins(2, Instant::now());
    let _ = app.tick_eye_break();
    assert!(app.eyes.timer.remaining_secs() <= 120);
    // While the computer sleeps, only one of the two clocks goes on.
    let (at, booted) = app.eyes.ticked.unwrap();
    app.eyes.ticked = Some((at, booted.checked_sub(Duration::from_secs(30)).unwrap()));
    let _ = app.tick_eye_break();
    assert!(u64::from(app.eyes.timer.remaining_secs()) + 2 >= interval);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_popup_over_a_page_held_by_a_slider_lets_go_of_it() {
    use iced::keyboard::{Event as Keyboard, Modifiers};
    // What the page behind a popup hears.
    let (mut app, home) = calm_app("pages-popup-hears");
    let _ = app.update(Msg::Tab(Tab::Eyes));
    let mut win = Win::new(&mut app, Size::new(1240., 760.));
    let light = |app: &App| app.c.eye_comfort.dim_level;
    win.click(&mut app, 500., 260.);
    let before = light(&app);
    win.point(&mut app, 500., 260.);
    win.event(
        &mut app,
        iced::Event::Mouse(Mouse::ButtonPressed(Button::Left)),
    );
    win.point(&mut app, 620., 260.);
    assert_ne!(light(&app), before, "it slides while held");
    win.tell(&mut app, Msg::ShowHowKept);
    win.event(
        &mut app,
        iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)),
    );
    let none = iced::Event::Keyboard(Keyboard::ModifiersChanged(Modifiers::empty()));
    win.event(&mut app, none);
    win.tell(&mut app, Msg::Close);
    let held = light(&app);
    win.point(&mut app, 700., 260.);
    let after = light(&app);
    fs::remove_dir_all(home).unwrap();
    assert_eq!(held, after, "it still slides (from {before})");
}

#[test]
fn a_page_opened_from_an_alert_starts_at_its_top() {
    let (mut app, home) = calm_app("pages-from-alert");
    let _ = app.update(Msg::Tab(Tab::Settings));
    app.settings_section = crate::app::types::section::PROTECTION;
    let mut win = Win::new(&mut app, SMALLEST);
    win.wheel(&mut app, 500., 300., 3.);
    assert!(most(&win.scrolled(&app)) > 0.);
    win.tell(&mut app, Msg::ShowHowKept);
    win.scrolled(&app);
    win.tell(&mut app, Msg::ShowActivity);
    win.tell(&mut app, Msg::Close);
    let down = most(&win.scrolled(&app));
    fs::remove_dir_all(home).unwrap();
    assert_eq!((app.tab, down), (Tab::Monitor, 0.));
}

#[test]
fn a_folder_name_typed_is_taken_whatever_comes_next() {
    type Then = fn() -> F;
    let next: [(&str, Then); 6] = [
        ("inside", || F::OpenLink("school/A#Step|see".into())),
        ("trash", || F::ShowTrash(true)),
        ("press", || F::FolderPress("Other".into())),
        ("link", || F::OpenLink("B".into())),
        ("note", || F::NewNoteIn("School".into())),
        ("rename", || F::RenameNote("School/A".into())),
    ];
    for (name, then) in next {
        let notes = [("School/A.md", "a"), ("Other/B.md", "b")];
        let (mut app, home) = notes_app(&format!("pages-folder-{name}"), &notes);
        let dir = app.focus.dir.clone();
        flow(&mut app, F::RenameFolder("School".into()));
        flow(&mut app, F::FolderRenameDraft("Uni".into()));
        flow(&mut app, then());
        let there = dir.join("Uni/A.md").is_file() && !dir.join("School").exists();
        let open = open_path(&app);
        fs::remove_dir_all(home).unwrap();
        assert!(there, "{name}");
        match name {
            // And what was asked for is done where the folder is now.
            "note" => assert!(open.starts_with("Uni/"), "{open}"),
            "inside" => assert_eq!((open.as_str(), app.focus.notes.len()), ("Uni/A", 2)),
            "rename" => assert!(app.focus.naming && open == "Uni/A", "{open}"),
            _ => {}
        }
    }
}

#[test]
fn a_notes_folder_that_cannot_be_read_isnt_a_deleted_note() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = notes_app("pages-unreadable", &[("One.md", "first")]);
    let dir = app.focus.dir.clone();
    click_note(&mut app, "One");
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    app.focus.read = false;
    mode(0o000);
    second_later(&mut app);
    second_later(&mut app);
    let said = app.focus.error.clone();
    assert!(app.focus.read, "what's typed next isn't for another note");
    mode(0o755);
    fs::remove_dir_all(home).unwrap();
    assert!(said.starts_with("Couldn't read"), "{said}");
}

#[test]
fn a_renamed_folder_is_where_undo_and_a_new_folder_look() {
    let notes = [("School/Ideas.md", "a"), ("School/B.md", "b")];
    let (mut app, home) = notes_app("pages-folder-undo", &notes);
    let dir = app.focus.dir.clone();
    flow(&mut app, F::MoveNote("School/Ideas".into(), String::new()));
    flow(&mut app, F::RenameFolder("School".into()));
    flow(&mut app, F::FolderRenameDraft("Uni".into()));
    flow(&mut app, F::FolderRenameDone);
    flow(&mut app, F::UndoMove);
    let back = dir.join("Uni/Ideas.md").is_file() && !dir.join("School").exists();
    flow(&mut app, F::NewFolderIn("Uni".into()));
    flow(&mut app, F::FolderDraft("Week 1".into()));
    flow(&mut app, F::CreateFolder);
    flow(&mut app, F::NewFolderIn(String::new()));
    flow(&mut app, F::FolderDraft("Old".into()));
    flow(&mut app, F::CreateFolder);
    flow(&mut app, F::NewFolderIn("Uni".into()));
    flow(&mut app, F::MoveFolder("Uni".into(), "Old".into()));
    let parent = app.focus.folder_parent.clone();
    fs::remove_dir_all(home).unwrap();
    assert!(back);
    assert_eq!(parent, "Old/Uni");
}
