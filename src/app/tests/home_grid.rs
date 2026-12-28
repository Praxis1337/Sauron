//! Home's widget grid: Customize, moving, resizing and tidying widgets.

use super::*;

#[test]
fn home_click_opens_the_widgets_page() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("click");
    let _ = app.update(Msg::HomePress(Widget::LogTime));
    let _ = app.update(Msg::HomeMove(iced::Point::new(50., 50.)));
    let _ = app.update(Msg::HomeRelease);
    assert_eq!(app.tab, Tab::LogTime);
    assert!(!app.home.editing);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_long_press_picks_a_widget_up() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("long");
    let _ = app.update(Msg::HomePress(Widget::Vault));
    app.home.press.as_mut().unwrap().at -= Duration::from_millis(600);
    let _ = app.update(Msg::Frame);
    assert!(app.home.editing);
    assert!(matches!(
        app.home.drag,
        Some(home::Drag::Move {
            widget: Widget::Vault,
            ..
        })
    ));
    // Letting go without moving doesn't open the Vault tab.
    let _ = app.update(Msg::HomeRelease);
    assert_eq!(app.tab, Tab::Home);
    // Esc leaves Customize.
    let _ = app.update(Msg::Close);
    assert!(!app.home.editing);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_moving_a_widget_pushes_others_and_stays_on_screen() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("move");
    let _ = app.update(Msg::HomeCustomize(true));
    let _ = app.update(Msg::HomePress(Widget::Focus));
    let _ = app.update(Msg::HomeMove(iced::Point::new(500., 300.)));
    // Far past the top-left corner: it stops at the edge.
    let _ = app.update(Msg::HomeMove(iced::Point::new(-2000., -2000.)));
    match &app.home.drag {
        Some(home::Drag::Move { edge, at, .. }) => {
            assert!(*edge);
            assert_eq!((at.x, at.y), (0., 0.));
        }
        other => panic!("not moving: {other:?}"),
    }
    let _ = app.update(Msg::HomeRelease);
    let l = app.c.ui.home.as_ref().unwrap();
    let s = l.get(Widget::Focus).unwrap();
    assert_eq!((s.col, s.row), (0, 0));
    let lt = l.get(Widget::LogTime).unwrap();
    assert_ne!((lt.col, lt.row), (0, 0));
    assert!(app.ui_dirty_at.is_some());
    // Done says it was saved.
    let _ = app.update(Msg::HomeCustomize(false));
    assert!(app.home.saved_at.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_pulling_an_edge_snaps_to_shapes_and_stops_at_the_limit() {
    use sauron::home_layout::{Shape, Widget};
    let (mut app, home) = home_app("resize");
    let _ = app.update(Msg::HomeCustomize(true));
    // Log time is wide and can't get wider: the outline stops.
    let _ = app.update(Msg::HomeEdge(Widget::LogTime, home::Edge::Right));
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 100.)));
    let _ = app.update(Msg::HomeMove(iced::Point::new(1100., 100.)));
    match &app.home.drag {
        Some(home::Drag::Resize { stopped, live, .. }) => {
            assert!(*stopped);
            assert_eq!(live.get(Widget::LogTime).unwrap().shape, Shape::Wide);
        }
        other => panic!("not resizing: {other:?}"),
    }
    let _ = app.update(Msg::HomeRelease);
    // Pulling the corner down makes it Large; the others make room. In
    // Customize the cursor is followed, so the pull starts where it's
    // pressed.
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 100.)));
    assert!(app.home.press.is_none() && app.home.cursor.is_some());
    let _ = app.update(Msg::HomeEdge(Widget::LogTime, home::Edge::Corner));
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 100.)));
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 260.)));
    let _ = app.update(Msg::HomeRelease);
    assert_eq!(
        app.c
            .ui
            .home
            .as_ref()
            .unwrap()
            .get(Widget::LogTime)
            .unwrap()
            .shape,
        Shape::Large
    );
    assert_eq!(app.c.ui.home.as_ref().unwrap().items.len(), 5);
    // No room left for a large Vault: refused, it stays square.
    let _ = app.update(Msg::HomeShape(Widget::Vault, Shape::Large));
    assert_eq!(
        app.c
            .ui
            .home
            .as_ref()
            .unwrap()
            .get(Widget::Vault)
            .unwrap()
            .shape,
        Shape::Square
    );
    // Hide and bring back.
    let _ = app.update(Msg::HomeHide(Widget::Eyes));
    assert!(!app.c.ui.home.as_ref().unwrap().shows(Widget::Eyes));
    let _ = app.update(Msg::HomeAdd(Widget::Eyes));
    assert!(app.c.ui.home.as_ref().unwrap().shows(Widget::Eyes));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_large_share_takes_dropped_files() {
    use sauron::home_layout::{Layout, Shape, Widget};
    let (mut app, home) = home_app("drop");
    // Small Share: a file dropped on Home does nothing.
    let _ = app.update(Msg::ShareFileDropped(home.join("a.txt")));
    assert_eq!(app.tab, Tab::Home);
    // Large Share: it goes to the Share tab, ready to send.
    let g = app.home_geo();
    let l = Layout::default_for(g.cols)
        .reshaped(Widget::Share, Shape::Large, g.cols, g.rows)
        .unwrap_or_else(|| Layout::from_ini("share:large:0:0").unwrap());
    app.c.ui.home = Some(l);
    let _ = app.update(Msg::ShareFileHovered(true));
    assert!(app.share.drag_hover);
    let _ = app.update(Msg::ShareFileDropped(home.join("a.txt")));
    assert_eq!(app.tab, Tab::Share);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn home_widgets_stay_where_dropped_and_tidy_closes_gaps() {
    use sauron::home_layout::Widget;
    let (mut app, home) = home_app("free");
    let _ = app.update(Msg::HomeCustomize(true));
    // Vault (top-left of the second row) dragged two cells right and one
    // down: it lands there and leaves a gap behind.
    let _ = app.update(Msg::HomeMove(iced::Point::new(100., 300.)));
    let _ = app.update(Msg::HomePress(Widget::Vault));
    let g = app.home_geo();
    let _ = app.update(Msg::HomeMove(iced::Point::new(
        100. + 2. * g.step_x(),
        300. + g.step_y(),
    )));
    let _ = app.update(Msg::HomeRelease);
    let l = app.c.ui.home.clone().unwrap();
    let v = l.get(Widget::Vault).unwrap();
    assert_eq!((v.col, v.row), (2, 2));
    // Tidy up packs it back with no gap.
    let _ = app.update(Msg::HomeTidy);
    let t = app.c.ui.home.clone().unwrap();
    let v = t.get(Widget::Vault).unwrap();
    assert_eq!((v.col, v.row), (2, 1));
    std::fs::remove_dir_all(home).unwrap();
}

const BIG: iced::Size = iced::Size::new(1920., 1080.);
const SMALL: iced::Size = iced::Size::new(980., 640.);
const LEAST: iced::Size = iced::Size::new(780., 520.);

/// Home as it shows, but for Eyes: each widget with its shape and cell.
fn all_but_eyes(app: &App) -> Vec<sauron::home_layout::Placed> {
    let shown = app.home_shown(&app.home_geo());
    let mut l = shown.without(sauron::home_layout::Widget::Eyes).items;
    l.sort_by_key(|p| p.widget);
    l
}

#[test]
fn a_change_in_a_small_window_leaves_the_other_widgets_as_arranged() {
    use sauron::home_layout::{Shape, Widget};
    type Change = fn(&mut App);
    // Each changes Eyes only.
    let edits: [(&str, Change); 4] = [
        ("hide", |app| {
            let _ = app.update(Msg::HomeHide(Widget::Eyes));
        }),
        ("reshape", |app| {
            // The first other shape there's room for.
            let before = app.home_shown(&app.home_geo());
            for shape in Widget::Eyes.shapes() {
                if app.home_shown(&app.home_geo()) == before {
                    let _ = app.update(Msg::HomeShape(Widget::Eyes, *shape));
                }
            }
        }),
        ("move", |app| {
            let g = app.home_geo();
            let p = *app.home_shown(&g).get(Widget::Eyes).unwrap();
            let _ = app.update(Msg::HomeMove(iced::Point::new(500., 200.)));
            let _ = app.update(Msg::HomePress(Widget::Eyes));
            let to = if p.col == 0 { 1. } else { -1. };
            let _ = app.update(Msg::HomeMove(iced::Point::new(
                500. + to * g.step_x(),
                200.,
            )));
            let _ = app.update(Msg::HomeRelease);
        }),
        ("add", |app| {
            let _ = app.update(Msg::HomeHide(Widget::Eyes));
            let _ = app.update(Msg::HomeAdd(Widget::Eyes));
        }),
    ];
    for (what, edit) in edits {
        for (size, arranged) in [(SMALL, true), (LEAST, true), (SMALL, false)] {
            let case = format!("{what} at {size:?}, arranged before: {arranged}");
            let (mut app, home) = home_app(&format!("small-{what}-{}-{arranged}", size.width));
            let _ = app.update(Msg::Resized(BIG));
            let _ = app.update(Msg::HomeCustomize(true));
            if arranged {
                for w in [Widget::LogTime, Widget::Vault, Widget::Focus] {
                    let _ = app.update(Msg::HomeShape(w, Shape::Large));
                    let l = app.c.ui.home.as_ref().unwrap();
                    assert_eq!(l.get(w).unwrap().shape, Shape::Large);
                }
            }
            let before = all_but_eyes(&app);
            let _ = app.update(Msg::Resized(size));
            let was = app.home_shown(&app.home_geo());
            edit(&mut app);
            // There, it stays as it was left.
            let small = app.home_shown(&app.home_geo());
            if small == was && what == "reshape" && size == LEAST {
                // No room there for another shape: nothing is saved.
                assert!(app.c.ui.home_large.is_none());
                std::fs::remove_dir_all(home).unwrap();
                continue;
            }
            assert!(what == "add" || small != was, "{case}");
            assert_eq!(app.c.ui.home.as_ref(), Some(&small), "{case}");
            // As after a restart.
            app.c.save_atomic(&app.p).unwrap();
            let saved = Config::load(&app.p).unwrap();
            assert_eq!(saved.ui.home_large, app.c.ui.home_large, "{case}");
            app.c.ui = saved.ui;
            let _ = app.update(Msg::Resized(BIG));
            let g = app.home_geo();
            assert_eq!(all_but_eyes(&app), before, "{case}");
            let (_, large) = app.c.ui.home_large.clone().unwrap();
            assert!(large.fits(g.cols, g.rows), "{case}: {large:?}");
            assert_eq!(large.shows(Widget::Eyes), what != "hide", "{case}");
            let _ = app.update(Msg::Resized(size));
            assert_eq!(app.home_shown(&app.home_geo()), small, "{case}");
            std::fs::remove_dir_all(home).unwrap();
        }
    }
}

#[test]
fn tidy_up_in_a_small_window_and_reset_leave_nothing_odd_behind() {
    use sauron::home_layout::{Shape, Widget};
    let (mut app, home) = home_app("small-tidy");
    let _ = app.update(Msg::Resized(BIG));
    let _ = app.update(Msg::HomeCustomize(true));
    let _ = app.update(Msg::HomeShape(Widget::Vault, Shape::Large));
    let _ = app.update(Msg::HomeShape(Widget::Focus, Shape::Large));
    let big = app.home_shown(&app.home_geo());
    let _ = app.update(Msg::Resized(SMALL));
    let _ = app.update(Msg::HomeHide(Widget::LogTime));
    let _ = app.update(Msg::HomeTidy);
    let _ = app.update(Msg::Resized(BIG));
    assert_eq!(
        app.home_shown(&app.home_geo()),
        big.without(Widget::LogTime)
    );
    // Changed where it all fits, that's Home everywhere again.
    let _ = app.update(Msg::HomeHide(Widget::Share));
    assert!(app.c.ui.home_large.is_none());
    let _ = app.update(Msg::Resized(SMALL));
    let _ = app.update(Msg::HomeHide(Widget::Eyes));
    let _ = app.update(Msg::HomeReset);
    assert!(app.c.ui.home.is_none() && app.c.ui.home_large.is_none());
    std::fs::remove_dir_all(home).unwrap();
}
