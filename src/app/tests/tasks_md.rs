//! Tasks.md as the board reads and writes it: untitled cards, an unreadable
//! file, and the timer's seconds across conflicts.

use super::palette::{headless_renderer, lay_out};
use super::*;
use crate::app::update::focus::FocusMsg as F;
use sauron::focus::Section;
use std::{fs, time::Instant};

fn flow(app: &mut App, msg: F) {
    let _ = app.update(Msg::Flow(msg));
}

/// Every piece of text the window shows now, in order.
fn texts(app: &App) -> Vec<String> {
    use iced::advanced::widget::{operation::Operation, Id};
    struct Collect(Vec<String>);
    impl Operation for Collect {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, _: iced::Rectangle, text: &str) {
            self.0.push(text.to_string());
        }
    }
    let renderer = headless_renderer();
    let mut view = app.render();
    let mut tree = iced::advanced::widget::Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, &renderer);
    let mut found = Collect(Vec::new());
    view.as_widget_mut().operate(
        &mut tree,
        iced::advanced::Layout::new(&node),
        &renderer,
        &mut found,
    );
    found.0
}

/// The clock as Focus and Home show it.
fn clock(app: &App) -> String {
    let s = app.focus.timer.shown();
    format!("{}:{:02}", s / 60, s % 60)
}

/// A running timer, then a `Tasks.md` that can't be read (not UTF-8).
fn running_then_unreadable(name: &str) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    let path = app.focus.dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    assert!(app.focus.timer.running);
    fs::write(&path, b"- [ ] caf\xe9\n").unwrap();
    app.focus.tasks_seen = None;
    app.ticks = 3;
    let _ = app.focus_tick();
    assert!(app.tasks_paused());
    (app, home)
}

#[test]
fn an_unreadable_tasks_md_keeps_the_running_timer_on_the_focus_page() {
    let (mut app, home) = running_then_unreadable("paused-timer-focus");
    let _ = app.update(Msg::Tab(Tab::Focus));
    flow(&mut app, F::Inspector(true));
    flow(&mut app, F::Pane(crate::app::focus::Pane::Timer));
    let shown = texts(&app);
    assert!(
        shown.iter().any(|t| t.contains("Restore a readable")),
        "{shown:?}"
    );
    assert!(shown.contains(&clock(&app)), "the clock shows: {shown:?}");
    assert!(shown.iter().any(|t| t == "Pause"), "and Pause: {shown:?}");
    assert!(shown.iter().any(|t| t == "Reset"), "and Reset: {shown:?}");
    // Pause still works from here.
    flow(&mut app, F::Toggle);
    assert!(!app.focus.timer.running);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_unreadable_tasks_md_keeps_the_running_timer_on_home() {
    let (mut app, home) = running_then_unreadable("paused-timer-home");
    let _ = app.update(Msg::Tab(Tab::Home));
    let shown = texts(&app);
    assert!(
        shown.iter().any(|t| t.contains("Can't read Tasks.md")),
        "{shown:?}"
    );
    assert!(shown.contains(&clock(&app)), "the clock shows: {shown:?}");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_new_card_without_a_title_is_not_saved_and_nothing_lands_elsewhere() {
    let (mut app, home) = home_app("untitled-card");
    let path = app.focus.dir.join("Tasks.md");
    fs::write(
        &path,
        "## To Do\n- [ ] Read\n\n## In Progress\n- [ ] Study\n",
    )
    .unwrap();
    app.focus_load();
    // In a list too: its tag alone would read back as a task named after it.
    flow(&mut app, F::List(Some("exam".into())));
    flow(&mut app, F::CreateTask(Some(Section::Now)));
    flow(&mut app, F::TaskDescription("Only mine".into()));
    flow(&mut app, F::TaskNewStep("A step".into()));
    flow(&mut app, F::TaskAddStep);
    app.focus_flush_now();
    let md = fs::read_to_string(&path).unwrap();
    assert!(!md.contains("Only mine") && !md.contains("A step"), "{md}");
    assert!(!md.contains("#exam"), "{md}");
    app.focus_load();
    let titles: Vec<_> = app.focus.tasks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Read", "Study"]);
    assert!(app
        .focus
        .tasks
        .iter()
        .all(|t| t.description.is_empty() && t.steps.is_empty()));
    // Titled, it's saved with what was typed before.
    flow(&mut app, F::CreateTask(Some(Section::Now)));
    flow(&mut app, F::TaskDescription("Only mine".into()));
    flow(&mut app, F::TaskTitle("Write".into()));
    app.focus_flush_now();
    app.focus_load();
    let write = app.focus.tasks.iter().find(|t| t.title == "Write").unwrap();
    assert_eq!(write.description, "Only mine");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_title_ending_in_a_hashtag_with_no_list_is_kept_after_a_reload() {
    let (mut app, home) = home_app("hashtag-end");
    flow(&mut app, F::CreateTask(None));
    flow(&mut app, F::TaskTitle("Fix issue #bug".into()));
    flow(&mut app, F::FinishInlineTitle);
    app.focus_flush_now();
    app.focus_load();
    let t = app
        .focus
        .tasks
        .iter()
        .find(|t| t.title.starts_with("Fix issue"))
        .unwrap();
    assert_eq!(
        (t.title.as_str(), t.list.as_deref()),
        ("Fix issue #bug", None)
    );
    fs::remove_dir_all(home).unwrap();
}

/// The entry suspected the timer's seconds were added twice when a second
/// change came from elsewhere before Sauron saved. Each reload starts again
/// from the file, which doesn't have them yet, so they're added once.
#[test]
fn timer_seconds_are_counted_once_across_two_changes_made_elsewhere() {
    let (mut app, home) = home_app("seconds-once");
    let dir = app.focus.dir.clone();
    let path = dir.join("Tasks.md");
    fs::write(&path, "- [ ] Study\n").unwrap();
    app.focus_load();
    let id = app.focus.tasks[0].id;
    flow(&mut app, F::Attach(id));
    flow(&mut app, F::Toggle);
    for _ in 0..10 {
        app.focus.last_tick = Some(Instant::now() - Duration::from_secs(1));
        let _ = app.focus_tick();
    }
    flow(&mut app, F::Toggle);
    assert_eq!(app.focus.task(id).unwrap().spent, 10);
    // A save that meets a change made elsewhere: a conflict.
    fs::write(&path, "- [ ] Study\n- [ ] Read\n").unwrap();
    app.focus.tasks_dirty = Some(Instant::now() - Duration::from_secs(1));
    app.ticks = 1;
    let _ = app.focus_tick();
    assert!(dir.join("Tasks (Sauron conflict).md").exists());
    assert_eq!(app.focus.task(id).unwrap().spent, 10);
    // Changed elsewhere again before anything was saved here: read again.
    for (n, text) in [
        "- [ ] Study\n- [ ] Read\n- [ ] Write\n",
        "- [ ] Study\n- [ ] Read\n- [ ] Write\n- [ ] Rest\n",
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(&path, text).unwrap();
        app.focus.tasks_seen = None;
        app.ticks = 3;
        let _ = app.focus_tick();
        assert_eq!(app.focus.tasks.len(), 3 + n, "reloaded");
        assert_eq!(app.focus.task(id).unwrap().spent, 10, "reload {n}");
    }
    let _ = app.update(Msg::Quit);
    let saved = sauron::focus::parse_tasks(&fs::read_to_string(&path).unwrap());
    assert_eq!(saved[0].title, "Study");
    assert_eq!(saved[0].spent, 10);
    fs::remove_dir_all(home).unwrap();
}
