//! The buttons keep one look, and stay where they can be seen and pressed.

use super::*;
use crate::app::update::focus::FocusMsg;
use iced::{Rectangle, Size};

/// The smallest window.
const SMALLEST: Size = Size::new(780., 520.);

/// Where `name` is written in the window, the last one if there are several.
fn place(app: &App, name: &str, size: Size) -> Rectangle {
    let places = window_places(app, size);
    let found = places.iter().rev().find(|(text, _)| text == name);
    found.unwrap_or_else(|| panic!("no {name:?}: {places:?}")).1
}

#[test]
fn a_setups_buttons_are_in_view_in_the_smallest_window() {
    let (mut app, home) = calm_app("setup-foot");
    app.window_size = SMALLEST;
    let steps = [
        (Modal::PhoneSetup(PhoneStep::Security), "Continue"),
        (Modal::PhoneSetup(PhoneStep::HowItWorks), "Continue"),
        (Modal::PhoneSetup(PhoneStep::Password), "Done"),
        (Modal::PhoneSetup(PhoneStep::Done), "Done"),
        (Modal::LogTimeSetup(LogTimeStep::HowItWorks), "Next"),
        (Modal::LogTimeSetup(LogTimeStep::Limitations), "Next"),
        (
            Modal::LogTimeSetup(LogTimeStep::WeekStart),
            "Start tracking",
        ),
        (Modal::BrowserSetup(Guide::Vault), "Next"),
        (Modal::BrowserSetup(Guide::Browsers), "Next"),
        (Modal::BrowserSetup(Guide::Choose), "Next"),
        (Modal::BrowserSetup(Guide::Check), "Next"),
        (Modal::BrowserSetup(Guide::Password), "Protect"),
        (Modal::BrowserSetup(Guide::Done), "Done"),
    ];
    for (step, name) in steps {
        app.modal = Some(step);
        app.opened = Instant::now() - Duration::from_secs(1);
        app.backdrop.since = Some(app.opened);
        let at = place(&app, name, SMALLEST);
        let end = at.y + at.height;
        assert!(end < SMALLEST.height - 20., "{name}: {at:?}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_way_back_from_the_graph_has_its_room() {
    let (mut app, home) = calm_app("graph-back");
    app.tab = Tab::Notes;
    let _ = app.update(Msg::Flow(FocusMsg::NewNote));
    let _ = app.update(Msg::Flow(FocusMsg::Graph(true)));
    for size in [SMALLEST, Size::new(1060., 700.)] {
        app.window_size = size;
        let at = place(&app, "Back to note", size);
        // Its words, on one line, and the button's own edge after them.
        assert!(at.width > 60. && at.height < 24., "{at:?}");
        assert!(at.x + at.width + 16. < size.width - 20., "{at:?}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn moving_up_the_folders_keeps_the_one_pointed_at() {
    let (mut app, home) = calm_app("folder-hover");
    let _ = app.update(Msg::Flow(FocusMsg::HoverFolder("School".into())));
    // The upper row hears of the pointer before the lower one loses it.
    let _ = app.update(Msg::Flow(FocusMsg::HoverFolder("Home".into())));
    let _ = app.update(Msg::Flow(FocusMsg::LeaveFolder("School".into())));
    assert_eq!(app.focus.hover_folder.as_deref(), Some("Home"));
    let _ = app.update(Msg::Flow(FocusMsg::LeaveFolder("Home".into())));
    assert_eq!(app.focus.hover_folder, None);
    std::fs::remove_dir_all(home).unwrap();
}

/// A folder that is protected and locked, and Sauron ready to unlock it.
fn with_a_locked_folder(name: &str) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    let docs = home.join("Docs");
    std::fs::create_dir_all(&docs).unwrap();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(docs.as_os_str().as_encoded_bytes());
    let place = app.p.vault_dir.join(format!("sg-{digest:x}"));
    std::fs::create_dir_all(place.join("cipher")).unwrap();
    std::fs::write(place.join("path"), docs.as_os_str().as_encoded_bytes()).unwrap();
    app.c.encrypt_dirs.push(docs.clone());
    app.count = Ok(1);
    app.helper_ready = true;
    app.vault_selected = Some(VaultPick::Folder(docs));
    app.tab = Tab::Vault;
    (app, home)
}

#[test]
fn unlock_can_be_pressed_beside_install() {
    let (mut app, home) = with_a_locked_folder("unlock-refused");
    let size = Size::new(1060., 700.);
    app.window_size = size;
    let unlocks = |app: &App| {
        let said = click(app, "Unlock", size);
        said.iter().any(|m| matches!(m, Msg::UnlockItem(..)))
    };
    assert!(unlocks(&app));
    // The program was refused, and may have been put right since: unlocking
    // looks for itself.
    app.helper_ready = false;
    app.helper_can_install = true;
    app.helper_refused = Some("Others can write to it".into());
    assert!(unlocks(&app));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn install_looks_again_at_a_program_that_was_put_right() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let (mut app, home) = calm_app("install-again");
    let bin = app.p.data_dir.join("bin");
    let mut dirs = std::fs::DirBuilder::new();
    dirs.recursive(true).mode(0o700).create(&bin).unwrap();
    let own = std::fs::Permissions::from_mode(0o700);
    std::fs::write(bin.join("gocryptfs"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(bin.join("gocryptfs"), own.clone()).unwrap();
    std::fs::set_permissions(&home, own).unwrap();
    app.helper_ready = false;
    app.helper_can_install = true;
    app.helper_refused = Some("Others can write to it".into());
    let check = app.helper_check;
    let _ = app.update(Msg::InstallGocryptfs);
    assert!(app.helper_ready && !app.installing_helper);
    assert_eq!(app.helper_check, check + 1, "it looks again");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_faded_button_on_home_does_not_open_its_card() {
    use sauron::home_layout::{Layout, Placed, Shape, Widget};
    let (mut app, home) = with_a_locked_folder("home-faded");
    let size = Size::new(1300., 860.);
    app.window_size = size;
    app.tab = Tab::Home;
    let items = vec![Placed {
        widget: Widget::Vault,
        shape: Shape::Large,
        col: 0,
        row: 0,
    }];
    app.c.ui.home = Layout { items }.tidy(4, 31);
    let opens = |app: &App, name: &str| {
        let said = click(app, name, size);
        said.iter().any(|m| matches!(m, Msg::HomePress(_)))
    };
    assert!(opens(&app, "Vault"), "the card itself does");
    app.busy = true;
    assert!(!opens(&app, "Unlock all"));
    // While the cards are being arranged, it's held by its buttons too.
    app.home.editing = true;
    assert!(opens(&app, "Unlock all"));
    std::fs::remove_dir_all(home).unwrap();
}
