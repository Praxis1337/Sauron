//! The quick switcher and command palette.

use super::*;

#[test]
fn the_quick_switcher_and_command_palette_open_notes_and_run_commands() {
    use crate::app::{
        focus::Part,
        update::palette::{Command, PaletteHit},
    };
    let home = std::env::temp_dir().join(format!(
        "sg-palette-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let paths = AppPaths::from_home(home.clone());
    let dir = sauron::focus::folder(&paths.data_dir, None);
    std::fs::create_dir_all(dir.join("School")).unwrap();
    std::fs::write(
        dir.join("School/Exam plan.md"),
        "# Exam plan\n\n## Signals\n",
    )
    .unwrap();
    std::fs::write(dir.join("Ideas.md"), "x").unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));

    // Ctrl+P, a few letters, Enter: Notes page with that note open.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("exa".into()));
    assert!(matches!(app.palette_hits()[0], PaletteHit::Jump(_)));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.palette.is_none());
    assert_eq!(app.tab, Tab::Notes);
    assert_eq!(app.focus.part, Part::Notes);
    assert_eq!(app.focus.notes[app.focus.note].path(), "School/Exam plan");

    // Headings are found too, and picking one jumps to Read view with it highlighted.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("signals".into()));
    let heading_idx = app
        .palette_hits()
        .iter()
        .position(|h| matches!(h, PaletteHit::Jump(j) if j.heading.as_deref() == Some("Signals")))
        .unwrap();
    let _ = app.update(Msg::PalettePick(heading_idx));
    assert!(app.focus.read);
    assert_eq!(app.focus.highlight_heading.as_deref(), Some("Signals"));

    // Esc closes the palette.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());

    // A name nothing has offers to make it.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("Lab notes".into()));
    let hits = app.palette_hits();
    let last = hits.len() - 1;
    assert_eq!(hits[last], PaletteHit::Create("Lab notes".into()));
    let _ = app.update(Msg::PalettePick(last));
    assert_eq!(app.focus.notes[app.focus.note].name, "Lab notes");

    // Ctrl+P runs commands by name; the arrows move the highlight.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("graph".into()));
    assert_eq!(app.palette_hits()[0], PaletteHit::Command(Command::Graph));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(app.focus.graph);
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::SideArrow(1));
    assert_eq!(app.palette.as_ref().unwrap().cursor, 1);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn palette_does_everything_respects_modals_and_fixes_folder_edge_cases() {
    use crate::app::{
        focus::Part,
        update::{
            focus::FocusMsg,
            palette::{Command, PaletteHit},
        },
    };
    let home = std::env::temp_dir().join(format!(
        "sg-palette-full-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let paths = AppPaths::from_home(home.clone());
    let dir = sauron::focus::folder(&paths.data_dir, None);
    std::fs::create_dir_all(dir.join("School/C")).unwrap();
    std::fs::write(dir.join("School/C/Pipes.md"), "# Pipes\n").unwrap();
    std::fs::write(dir.join("Index.md"), "see [[School/C/Pipes]] and [[Pipes]]").unwrap();
    let (mut app, _) = App::new((paths, Config::default(), Tab::Home));
    app.focus_load();

    // Moving a note between folders rewrites explicit `[[Folder/Note]]` links.
    let pipes_idx = app
        .focus
        .notes
        .iter()
        .position(|n| n.path() == "School/C/Pipes")
        .unwrap();
    let _ = app.update(Msg::Flow(FocusMsg::Note(pipes_idx)));
    let _ = app.update(Msg::Flow(FocusMsg::Name("Archive/Pipes".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Archive/Pipes]] and [[Pipes]]");

    // Renaming a note inside a folder rewrites both explicit path and bare links.
    let _ = app.update(Msg::Flow(FocusMsg::Name("Archive/Dup2".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    let index = app.focus.notes.iter().find(|n| n.name == "Index").unwrap();
    assert_eq!(index.text, "see [[Archive/Dup2]] and [[Dup2]]");

    // Backlinks & graph edges reflect the updated links.
    assert_eq!(
        sauron::focus::backlink_notes(&app.focus.notes, "Archive/Dup2").len(),
        1
    );
    assert_eq!(sauron::focus::graph_edges(&app.focus.notes).len(), 1);
    let _ = app.update(Msg::Flow(FocusMsg::ToggleBacklinks));
    assert!(app.focus.backlinks_open);

    // Trailing slash is refused rather than stripping `/` into a top-level note.
    let _ = app.update(Msg::Flow(FocusMsg::Name("Archive/".into())));
    let _ = app.update(Msg::Flow(FocusMsg::Rename));
    assert!(!app.focus.error.is_empty());
    assert_eq!(app.focus.notes[app.focus.note].path(), "Archive/Dup2");

    // Folding a folder and jumping to a note inside it unfolds the folder chain.
    app.focus.folded_folders.insert("Archive".into());
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("dup2".into()));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(!app.focus.folded_folders.contains("Archive"));
    assert_eq!(app.tab, Tab::Notes);

    // Invalid names and top-level `Tasks` do not offer `Create`, while `School/Tasks` does.
    let _ = app.update(Msg::PaletteOpen);
    for bad in ["Tasks", ".hidden/a", "a:b", "School/"] {
        let _ = app.update(Msg::PaletteQuery(bad.into()));
        assert!(
            !app.palette_hits()
                .iter()
                .any(|h| matches!(h, PaletteHit::Create(_))),
            "unexpected Create hit for {bad:?}"
        );
    }
    let _ = app.update(Msg::PaletteQuery("School/Tasks".into()));
    assert!(app
        .palette_hits()
        .contains(&PaletteHit::Create("School/Tasks".into())));

    // On Graph view: Edit and Read are both offered in Ctrl+P, Graph is hidden,
    // and Create from Ctrl+P exits Graph view.
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("view".into()));
    let hits = app.palette_hits();
    assert!(hits.contains(&PaletteHit::Command(Command::Edit)));
    assert!(hits.contains(&PaletteHit::Command(Command::Read)));
    let _ = app.update(Msg::PaletteQuery("graph".into()));
    assert!(!app
        .palette_hits()
        .contains(&PaletteHit::Command(Command::Graph)));
    let _ = app.update(Msg::PaletteQuery("Fresh note".into()));
    let create_idx = app
        .palette_hits()
        .iter()
        .position(|h| matches!(h, PaletteHit::Create(_)))
        .unwrap();
    let _ = app.update(Msg::PalettePick(create_idx));
    assert!(!app.focus.graph);
    assert_eq!(app.focus.notes[app.focus.note].name, "Fresh note");

    // New folder makes just the folder: no note is forced into it.
    let notes_before = app.focus.notes.len();
    let _ = app.update(Msg::Flow(FocusMsg::StartAddFolder(true)));
    let _ = app.update(Msg::Flow(FocusMsg::FolderDraft(
        "Projects/Minishell".into(),
    )));
    let _ = app.update(Msg::Flow(FocusMsg::CreateFolder));
    assert_eq!(app.focus.notes.len(), notes_before);
    assert!(app.focus.dir.join("Projects/Minishell").is_dir());
    assert!(app
        .focus
        .folder_list()
        .contains(&"Projects/Minishell".to_string()));

    // Tab moves inside the palette instead of leaving it.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::Focus(false));
    assert_eq!(app.palette.as_ref().unwrap().cursor, 1);

    // Palette never opens behind a modal, and opening a modal closes the palette.
    app.open(Modal::Status(None));
    assert!(app.palette.is_none());
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette.is_none());
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());

    // Unified command palette navigates pages, runs app commands, and finds notes.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("vault".into()));
    assert!(app.palette_hits().contains(&PaletteHit::Page(Tab::Vault)));
    let page_idx = app
        .palette_hits()
        .iter()
        .position(|h| *h == PaletteHit::Page(Tab::Vault))
        .unwrap();
    let _ = app.update(Msg::PalettePick(page_idx));
    assert_eq!(app.tab, Tab::Vault);

    let was_monitoring = app.c.monitoring;
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("monitoring".into()));
    assert!(app
        .palette_hits()
        .contains(&PaletteHit::Command(Command::Monitoring)));
    let _ = app.update(Msg::PaletteSubmit);
    assert_eq!(app.c.monitoring, !was_monitoring);

    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("protection".into()));
    let _ = app.update(Msg::PaletteSubmit);
    assert_eq!(app.tab, Tab::Settings);
    assert_eq!(app.settings_section, 1);

    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("dup2".into()));
    assert!(app
        .palette_hits()
        .iter()
        .any(|h| matches!(h, PaletteHit::Jump(_))));
    let _ = app.update(Msg::PaletteSubmit);
    assert_eq!(app.tab, Tab::Notes);
    assert_eq!(app.focus.part, Part::Notes);
    assert_eq!(app.focus.notes[app.focus.note].path(), "Archive/Dup2");

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn palette_and_notes_motion_stops_once_its_time_is_up() {
    use crate::app::update::focus::FocusMsg;
    let (mut app, home) = home_app("motion");
    let _ = app.update(Msg::Tab(Tab::Notes));
    let long_ago = Instant::now() - Duration::from_secs(2);

    // The palette: the highlight fades across, then Esc leaves a copy that
    // fades out but takes no keys.
    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::SideArrow(1));
    let p = app.palette.as_ref().unwrap();
    assert_eq!((p.moved_from, p.cursor), (0, 1));
    let _ = app.update(Msg::Close);
    assert!(app.palette.is_none());
    assert!(app.palette_showing(), "fading out");
    app.palette_closing.as_mut().unwrap().1 = long_ago;
    assert!(!app.palette_showing(), "gone once faded");
    // Reopening drops the fading copy at once.
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette_closing.is_none());
    let _ = app.update(Msg::Close);

    // Notes: each transition runs for a while, then stops asking for frames.
    let _ = app.update(Msg::Flow(FocusMsg::Read(true)));
    assert_eq!(app.focus.mode_from, 0);
    assert!(app.focus.notes_animating());
    app.focus.mode_at = long_ago;
    let _ = app.update(Msg::Flow(FocusMsg::ToggleBacklinks));
    assert!(app.focus.notes_animating());
    app.focus.backlinks_at = long_ago;
    let _ = app.update(Msg::Flow(FocusMsg::FoldFolder("School".into())));
    assert!(app.focus.notes_animating());
    app.focus.fold_at.insert("School".into(), long_ago);
    let _ = app.update(Msg::Flow(FocusMsg::StartAddFolder(true)));
    assert!(app.focus.notes_animating());
    app.focus.folder_input_at = long_ago;
    assert!(!app.focus.notes_animating());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn ctrl_slash_dismisses_palette_and_settings_refreshes_trash_count() {
    let (mut app, home) = home_app("shortcuts-palette");
    let _ = app.update(Msg::Tab(Tab::Notes));

    // Bug 7: Ctrl+/ while Command Palette is open must not leave palette floating over Settings.
    let _ = app.update(Msg::PaletteOpen);
    assert!(app.palette.is_some());
    let _ = app.update(Msg::ShowShortcuts);
    assert!(
        app.palette.is_none(),
        "Ctrl+/ left Command Palette open over Settings"
    );
    assert_eq!((app.tab, app.settings_section), (Tab::Settings, 7));

    // Bug 12: External change in .trash/ is picked up when viewing Settings › Focus and Notes.
    std::fs::create_dir_all(app.focus.dir.join(".trash")).unwrap();
    std::fs::write(app.focus.dir.join(".trash/External.md"), "obsidian").unwrap();
    let _ = app.update(Msg::SettingsSection(6));
    assert_eq!(
        app.focus.trash.len(),
        1,
        "Settings › Focus and Notes did not refresh external .trash count"
    );

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn palette_rename_closes_trash_view() {
    let (mut app, home) = home_app("palette-rename-trash");
    let _ = app.update(Msg::Tab(Tab::Notes));
    app.focus.trash_open = true;
    app.focus.trash_armed = Some(("Exam.md".into(), Instant::now()));

    let _ = app.update(Msg::PaletteOpen);
    let _ = app.update(Msg::PaletteQuery("rename note".into()));
    let _ = app.update(Msg::PaletteSubmit);
    assert!(!app.focus.trash_open);
    assert!(app.focus.trash_armed.is_none());
    assert!(!app.focus.graph);

    std::fs::remove_dir_all(home).unwrap();
}

/// A text field's state in the widget tree.
pub(super) type FieldState =
    iced::widget::text_input::State<<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>;

/// The text fields' states in `tree`, in order.
pub(super) fn text_fields(tree: &mut iced::advanced::widget::Tree) -> Vec<&mut FieldState> {
    if tree.tag == iced::advanced::widget::tree::Tag::of::<FieldState>() {
        return vec![tree.state.downcast_mut::<FieldState>()];
    }
    tree.children.iter_mut().flat_map(text_fields).collect()
}

/// The window size the tests below lay out and draw.
const WINDOW: iced::Size = iced::Size::new(1000., 700.);

/// iced's headless software (tiny-skia) renderer, as its own tests use.
pub(super) fn headless_renderer() -> iced::Renderer {
    use iced::advanced::renderer::Headless;
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(<iced::Renderer as Headless>::new(
            iced::Font::default(),
            iced::Pixels(16.),
            Some("tiny-skia"),
        ))
        .unwrap()
}

/// Lays `view` out in the test window.
pub(super) fn lay_out(
    view: &mut iced::Element<'_, Msg>,
    tree: &mut iced::advanced::widget::Tree,
    renderer: &iced::Renderer,
) -> iced::advanced::layout::Node {
    view.as_widget_mut().layout(
        tree,
        renderer,
        &iced::advanced::layout::Limits::new(iced::Size::ZERO, WINDOW),
    )
}

/// Runs Ctrl+P's focus request on the laid-out window, the way iced runs
/// `operation::focus(PALETTE_FIELD)`: it finds the field by its id.
fn run_focus_request(
    view: &mut iced::Element<'_, Msg>,
    tree: &mut iced::advanced::widget::Tree,
    node: &iced::advanced::layout::Node,
    renderer: &iced::Renderer,
) {
    use crate::app::update::palette::PALETTE_FIELD;
    let mut focus = iced::advanced::widget::operation::focusable::focus::<()>(PALETTE_FIELD.into());
    view.as_widget_mut().operate(
        tree,
        iced::advanced::Layout::new(node),
        renderer,
        &mut focus,
    );
}

/// Ctrl+P focuses the search field at once, while the panel still waits for
/// the page's picture. The field has to be in the window then (or the focus
/// finds nothing and takes it from whatever had it), and has to keep that
/// focus when the panel shows. With and without Reduce motion.
#[test]
fn ctrl_p_focus_finds_the_field_during_the_wait_and_keeps_it() {
    use std::time::Instant;
    let renderer = headless_renderer();
    for calm in [false, true] {
        let (mut app, home) = calm_app(&format!("palette-focus-{calm}"));
        app.c.reduce_motion = Some(calm);
        let _ = app.update(Msg::PaletteOpen);
        assert!(app.palette.is_some());
        // The picture has just been asked for: the panel waits. (Set ahead
        // of now, so a slow test machine can't end the wait early.)
        app.backdrop.since = Instant::now().checked_add(Duration::from_secs(60));

        // The frame the focus request runs on: the palette is the window's
        // top layer, with its one field there, found by its id.
        let mut view = app.render();
        let mut tree = iced::advanced::widget::Tree::new(&view);
        let node = lay_out(&mut view, &mut tree, &renderer);
        run_focus_request(&mut view, &mut tree, &node, &renderer);
        drop(view);
        let fields = text_fields(tree.children.last_mut().unwrap());
        assert_eq!(fields.len(), 1, "the field is built during the wait");
        assert!(fields[0].is_focused(), "the request finds it (calm {calm})");

        // The wait is over and the panel shows: the same field, still focused.
        app.backdrop.since = Instant::now().checked_sub(Duration::from_secs(1));
        let view = app.render();
        tree.diff(&view);
        drop(view);
        let fields = text_fields(tree.children.last_mut().unwrap());
        assert_eq!(fields.len(), 1);
        assert!(
            fields[0].is_focused(),
            "typing goes to the field (calm {calm})"
        );
        std::fs::remove_dir_all(home).unwrap();
    }
}

/// The window as the software renderer draws it, after Ctrl+P's focus
/// request (so a focused field's caret would show too).
fn window_pixels(app: &App, renderer: &mut iced::Renderer) -> Vec<u8> {
    use iced::advanced::{renderer::Headless as _, Renderer as _};
    let mut view = app.render();
    let mut tree = iced::advanced::widget::Tree::new(&view);
    let node = lay_out(&mut view, &mut tree, renderer);
    run_focus_request(&mut view, &mut tree, &node, renderer);
    // A fresh frame: nothing left from the last one drawn.
    renderer.reset(iced::Rectangle::new(iced::Point::ORIGIN, WINDOW));
    view.as_widget().draw(
        &tree,
        renderer,
        &iced::Theme::Dark,
        &iced::advanced::renderer::Style::default(),
        iced::advanced::Layout::new(&node),
        iced::mouse::Cursor::Unavailable,
        &iced::Rectangle::new(iced::Point::ORIGIN, WINDOW),
    );
    renderer.screenshot(
        iced::Size::new(WINDOW.width as u32, WINDOW.height as u32),
        1.,
        iced::Color::BLACK,
    )
}

/// The page's picture (the blurred backdrop) is taken during the wait: the
/// panel built for the focus request must draw nothing then, or it lands in
/// that picture. After the wait it must show. With and without Reduce motion.
#[test]
fn the_waiting_palette_draws_nothing_over_the_page() {
    use std::time::Instant;
    let mut renderer = headless_renderer();
    for calm in [false, true] {
        let (mut app, home) = calm_app(&format!("palette-pixels-{calm}"));
        app.c.reduce_motion = Some(calm);
        let _ = app.update(Msg::PaletteOpen);
        // The page's own slide-in is over, so only the palette can differ.
        app.tab_changed = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        app.backdrop.since = Instant::now().checked_add(Duration::from_secs(60));
        let waiting = window_pixels(&app, &mut renderer);
        let open = app.palette.take();
        let page = window_pixels(&app, &mut renderer);
        app.palette = open;
        assert!(
            waiting == page,
            "nothing drawn while it waits (calm {calm})"
        );
        app.backdrop.since = Instant::now().checked_sub(Duration::from_secs(1));
        assert!(
            window_pixels(&app, &mut renderer) != page,
            "the panel shows after (calm {calm})"
        );
        std::fs::remove_dir_all(home).unwrap();
    }
}
