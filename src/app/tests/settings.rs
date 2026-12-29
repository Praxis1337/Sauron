//! Settings: every section shows its rows, each under its own heading,
//! whatever the window's width and the state they're in. Then its New
//! marks, the island's preview, and settings that can't be read.

use super::*;
use crate::app::types::section::*;
use iced::Size;

/// A heading of a section and the titles of the rows under it.
type Group = (&'static str, &'static [&'static str]);

/// The sections as they are in a new home: number, title and groups. In a
/// change to Settings, only a row meant to move, come or go changes here.
const SECTIONS: [(usize, &str, &[Group]); 8] = [
    (
        GENERAL,
        "General",
        &[
            ("Look", &["Appearance", "Accent colour"]),
            ("Updates", &["Update channel"]),
            (
                "Running",
                &["Start at login", "GNOME dock & startup", "Turn off Sauron"],
            ),
            ("Help", &["Activity log", "Bug report"]),
            ("By Praxis Club", &["Mouad", "Solarian", "Mohamed Boutrig"]),
        ],
    ),
    (
        PROTECTION,
        "Protection",
        &[
            ("Security level", &["Security level"]),
            (
                "Detectors",
                &[
                    "Remote desktop (VNC)",
                    "Ask unknown ports",
                    "SSH",
                    "Remote tools",
                    "Sessions",
                    "Programs",
                ],
            ),
            (
                "Ignored connections",
                &[
                    "GitHub SSH",
                    "42-CRC telemetry (10.23.1.31)",
                    "Bocal (10.23.0.0/16)",
                    "Ignore",
                ],
            ),
            ("Custom TCP ports", &["Add port"]),
            (
                "Alerts",
                &[
                    "Monitoring",
                    "Show alert dialogs",
                    "Camera and microphone alerts",
                    "Screenshot alerts",
                ],
            ),
        ],
    ),
    (
        ENCRYPTION,
        "Encryption",
        &[
            ("Unlock with", &["Folder password", "Phone", "Face"]),
            ("Your folders", &["Nothing is encrypted yet"]),
        ],
    ),
    (
        SHARE,
        "Share",
        &[
            (
                "Transfers",
                &["Save received files to", "Auto-accept from paired posts"],
            ),
            ("Privacy", &["Hide my username on cluster"]),
        ],
    ),
    (
        LOG_TIME,
        "Log time",
        &[
            ("Attendo", &["1337 Attendo"]),
            ("Week", &["Follow Attendo's week", "Weekly goal"]),
            ("Today's target", &["Show what's left today", "Spread over"]),
            ("Idle reminder", &["Idle reminder", "Preview idle reminder"]),
        ],
    ),
    (
        ISLAND,
        "Island",
        &[
            (
                "In the top bar",
                &["Show the island", "Sit in the top bar", "Placement"],
            ),
            (
                "Timer",
                &[
                    "Timer shows",
                    "Swap the total and today's hours",
                    "Show seconds",
                ],
            ),
            (
                "Notifications",
                &["Show notifications in the island", "Do not disturb"],
            ),
            ("Music", &["Pause during calls", "One at a time"]),
            (
                "Also in the island",
                &[
                    "Focus timer",
                    "Eye breaks",
                    "Camera and screen in use",
                    "Monitor alerts",
                    "Share requests",
                ],
            ),
        ],
    ),
    (
        FOCUS_NOTES,
        "Focus and Notes",
        &[
            ("Timer", &["Sprint length", "Pomodoro"]),
            ("Notes", &["Notes folder", "Trash"]),
        ],
    ),
    (
        KEYBOARD,
        "Keyboard",
        &[
            (
                "Everywhere",
                &[
                    "Search pages, commands and notes",
                    "Go to page 1 to 9",
                    "Back and forward",
                    "These shortcuts",
                    "Close a sheet or menu",
                ],
            ),
            (
                "Notes",
                &[
                    "New note",
                    "New folder",
                    "Edit and Read",
                    "Rename the open note",
                ],
            ),
        ],
    ),
];

/// Headings are drawn in capitals, so they differ from a row's title.
fn heading(name: &str) -> String {
    name.to_uppercase()
}

/// `groups` as the page shows them, top to bottom.
fn in_order(groups: &[Group]) -> Vec<String> {
    let group = |(name, rows): &Group| {
        let rows = rows.iter().map(|r| (*r).to_owned());
        std::iter::once(heading(name))
            .chain(rows)
            .collect::<Vec<_>>()
    };
    groups.iter().flat_map(group).collect()
}

/// The open section's texts, from under its title.
fn page_texts(app: &App, size: Size) -> Vec<String> {
    let (_, title, groups) = SECTIONS[app.settings_section];
    let mut texts = window_texts(app, size);
    let at = texts.iter().rposition(|t| t == title);
    let page = texts.split_off(at.unwrap_or_else(|| panic!("no title {title}")) + 1);
    // The section list has the same names: this one is the page's own.
    let first = page.iter().find(|t| *t != "How it works").unwrap();
    // (Something the program that encrypts needs comes before the rows.)
    if app.settings_section != ENCRYPTION {
        assert_eq!(*first, heading(groups[0].0), "{title} is not the title");
    }
    page
}

/// The headings and row titles the open section shows, top to bottom, with
/// the ones of `more` (rows only some states have) known too.
fn shown(app: &App, size: Size, more: &[&str]) -> Vec<String> {
    let mut known: Vec<String> = SECTIONS.iter().flat_map(|s| in_order(s.2)).collect();
    known.extend(more.iter().map(|m| (*m).to_owned()));
    let mut texts = page_texts(app, size);
    texts.retain(|t| known.contains(t));
    texts
}

/// Settings open on `section` in a calm app.
fn settings_app(name: &str, section: usize) -> (App, PathBuf) {
    let (mut app, home) = calm_app(name);
    app.window_size = WINDOW;
    let _ = app.update(Msg::Tab(Tab::Settings));
    let _ = app.update(Msg::SettingsSection(section));
    (app, home)
}

/// Three layouts: tabs across the top (with the narrow sidebar, then the
/// full one), and the section list on the left.
const WIDTHS: [f32; 3] = [780., 900., 1240.];

#[test]
fn every_settings_section_shows_its_rows_under_their_headings() {
    for (i, (section, title, groups)) in SECTIONS.into_iter().enumerate() {
        assert_eq!(i, section, "{title}: listed in sidebar order");
        let (mut app, home) = settings_app(&format!("settings-rows-{section}"), section);
        for width in WIDTHS {
            app.window_size = Size::new(width, 640.);
            assert_eq!(
                shown(&app, app.window_size, &[]),
                in_order(groups),
                "{title} at {width}"
            );
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}

/// Drawn for real, canvases included, in a window tall enough to have the
/// whole section in sight. What it looks like isn't checked, only that
/// something is there and nothing panics.
#[test]
fn every_settings_section_draws_in_every_layout() {
    let mut renderer = headless_renderer();
    for (theme, moving) in [(ThemeMode::Dark, false), (ThemeMode::Light, true)] {
        for (section, title, _) in SECTIONS {
            let (mut app, home) = settings_app(&format!("settings-draw-{section}"), section);
            app.c.theme = theme;
            app.system_calm = !moving;
            app.focused = true;
            for width in WIDTHS {
                app.window_size = Size::new(width, 1400.);
                let picture = window_pixels(&app, &mut renderer, app.window_size);
                let blank = picture.chunks(4).all(|pixel| pixel == &picture[..4]);
                assert!(!blank, "{title} at {width} is blank");
            }
            std::fs::remove_dir_all(home).unwrap();
        }
    }
}

/// A change to the app, and texts the page shows only then.
type State<'a> = (fn(&mut App), &'a [&'a str]);

/// The rows of `section` don't move, come or go in any of `states`.
fn same_rows_in(name: &str, section: usize, states: &[State]) {
    let groups = in_order(SECTIONS[section].2);
    for (i, (state, says)) in states.iter().enumerate() {
        let (mut app, home) = settings_app(&format!("{name}-{i}"), section);
        app.helper_ready = true;
        let before = page_texts(&app, WINDOW);
        state(&mut app);
        assert_eq!(shown(&app, WINDOW, &[]), groups, "{says:?}");
        let after = page_texts(&app, WINDOW);
        for text in *says {
            assert!(after.iter().any(|t| t == text), "no {text:?} in {after:?}");
            assert!(!before.iter().any(|t| t == text), "{text:?} was there");
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn encryption_keeps_its_rows_in_every_state() {
    same_rows_in(
        "settings-encryption",
        ENCRYPTION,
        &[
            (
                |app| (app.helper_ready, app.helper_can_install) = (false, true),
                &["Encryption isn't installed yet", "Install"],
            ),
            (
                |app| app.installing_helper = true,
                &["Getting encryption ready…"],
            ),
            (
                |app| {
                    app.helper_ready = true;
                    app.helper_update = Some(vault::GocryptfsVersion {
                        major: 9,
                        minor: 0,
                        patch: 0,
                    });
                },
                &["An update for encryption is ready", "Update"],
            ),
            (|app| app.phone_enrolled = true, &["On", "Turn off…"]),
            (
                |app| {
                    app.face_enrolled = true;
                    app.ask.face = Some(Ok(false));
                },
                &["Off", "Manage…"],
            ),
            (|app| app.busy = true, &[]),
        ],
    );
}

#[test]
fn general_keeps_its_rows_while_it_updates() {
    same_rows_in(
        "settings-updates",
        GENERAL,
        &[
            (|app| app.update_checking = true, &["Checking…"]),
            (|app| app.update_busy = true, &["Installing…"]),
        ],
    );
}

/// What only a published build shows: whether it updates itself is fixed when
/// it's compiled, and neither CI nor a plain `cargo test` sets that. Run it
/// by hand around a change to General:
/// `SAURON_BUILD=1 cargo test --bin sauron -- --ignored a_released_build`
#[test]
#[ignore = "needs a build with SAURON_BUILD set"]
fn a_released_build_keeps_its_rows_in_every_update_state() {
    use sauron::updates::{Channel, DOWNLOADING};
    assert!(sauron::updates::is_released(), "build with SAURON_BUILD=1");
    let (app, home) = settings_app("settings-released", GENERAL);
    let page = page_texts(&app, WINDOW);
    for text in ["Signed releases only", "Updates…", "Beta", "Pin & enable"] {
        assert!(page.iter().any(|t| t == text), "no {text:?} in {page:?}");
    }
    std::fs::remove_dir_all(home).unwrap();
    same_rows_in(
        "settings-released-states",
        GENERAL,
        &[
            (
                |app| app.update_failed = Some("No network.".into()),
                &["No network."],
            ),
            (
                |app| app.update_checked_at = Some(Instant::now()),
                &["Up to date · checked just now"],
            ),
            (
                |app| {
                    app.update_release = Some(sauron::updates::Release {
                        version: "9.9.9".into(),
                        ..release(9999)
                    });
                },
                &["9.9.9 is ready · signed", "Update"],
            ),
            (
                |app| {
                    app.update_busy = true;
                    app.update_stage
                        .store(DOWNLOADING, std::sync::atomic::Ordering::Relaxed);
                },
                &["Downloading and checking the signature…", "Installing…"],
            ),
            (
                |app| app.c.update_channel = Channel::Dev,
                &["Dev: the newest features from the dev branch, for testers. Less tested."],
            ),
        ],
    );
}

/// The rows that come and go with a setting do so in their own group.
#[test]
fn rows_that_come_and_go_stay_under_their_heading() {
    let vault_row = "Encrypt saved Share files (Vault)";
    let changed = |name: &str, section: usize, change: fn(&mut App), more: &[&str]| {
        let (mut app, home) = settings_app(name, section);
        change(&mut app);
        let texts = shown(&app, WINDOW, more);
        std::fs::remove_dir_all(home).unwrap();
        texts
    };
    let groups = |section: usize| in_order(SECTIONS[section].2);
    let after = |mut rows: Vec<String>, row: &str, new: &[&str]| {
        let at = rows.iter().rposition(|r| r == row).unwrap() + 1;
        rows.splice(at..at, new.iter().map(|r| (*r).to_owned()));
        rows
    };
    let without = |mut rows: Vec<String>, gone: &[&str]| {
        rows.retain(|r| !gone.contains(&r.as_str()));
        rows
    };

    // An address and a port of one's own, each before its group's fields.
    let shown = changed(
        "settings-rules",
        PROTECTION,
        |app| {
            let c = &mut app.c;
            c.ignored_hosts.insert("192.0.2.7".into(), "Printer".into());
            c.custom_ports.insert(5999, "Lab display".into());
        },
        &["192.0.2.7", "Port 5999"],
    );
    let expected = after(groups(PROTECTION), "Bocal (10.23.0.0/16)", &["192.0.2.7"]);
    let expected = after(expected, &heading("Custom TCP ports"), &["Port 5999"]);
    assert_eq!(shown, expected);

    // Encrypted Share files: a group of their own, last.
    let caption = heading("Vault encryption");
    let shown = changed(
        "settings-share-vault",
        SHARE,
        |app| app.c.share_encrypt_vault = true,
        &[&caption, vault_row],
    );
    let last = "Hide my username on cluster";
    let with_vault = after(groups(SHARE), last, &[&caption, vault_row]);
    assert_eq!(shown, with_vault);
    // Off, it's offered all the same to someone who has a vault.
    let shown = changed(
        "settings-share-offered",
        SHARE,
        |app| {
            app.count = Ok(1);
            app.helper_ready = true;
        },
        &[&caption, vault_row],
    );
    assert_eq!(shown, with_vault);

    // The island off: its switch alone. Log time has no idle reminder then.
    let off = |app: &mut App| app.c.desktop_clock.enabled = false;
    assert_eq!(
        changed("settings-island-off", ISLAND, off, &[]),
        [heading("In the top bar"), "Show the island".into()]
    );
    let reminder = [
        &*heading("Idle reminder"),
        "Idle reminder",
        "Preview idle reminder",
    ];
    assert_eq!(
        changed("settings-idle-off", LOG_TIME, off, &[]),
        without(groups(LOG_TIME), &reminder)
    );
    // The reminder on: when, and for how long.
    assert_eq!(
        changed(
            "settings-idle-on",
            LOG_TIME,
            |app| app.c.desktop_clock.reminder = true,
            &["Idle after", "Warn for"]
        ),
        after(
            groups(LOG_TIME),
            "Idle reminder",
            &["Idle after", "Warn for"]
        )
    );
    assert_eq!(
        changed(
            "settings-no-need",
            LOG_TIME,
            |app| app.c.desktop_clock.show_need = false,
            &[]
        ),
        without(groups(LOG_TIME), &["Spread over"])
    );
    assert_eq!(
        changed(
            "settings-no-notifications",
            ISLAND,
            |app| app.c.desktop_clock.notifications = false,
            &[]
        ),
        without(groups(ISLAND), &["Do not disturb"])
    );
}

/// Open Settings from Home.
fn show_settings(app: &mut App) {
    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.update(Msg::Tab(Tab::Settings));
}

#[test]
fn new_marks_go_once_their_section_has_been_seen() {
    use crate::app::types::section::{ENCRYPTION, ISLAND, LOG_TIME, SHARE};
    let (mut app, home) = home_app("new-marks");
    app.focused = true;
    // Settings opens on the section it was last on: one with nothing new.
    app.settings_section = SHARE;
    // An account from an older version: the marks are there to see.
    assert!(app.new_marks_anywhere() && app.new_marks_in(ISLAND));
    assert!(!app.new_marks_in(SHARE), "nothing new in that section");
    // A section on screen is seen and saved at once (a quit or a logout
    // keeps it), and its marks stay for that visit.
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ISLAND));
    let _ = app.view();
    assert!(!Config::load(&app.p).unwrap().new_marks_unseen(ISLAND));
    assert!(app.new_marks_in(ISLAND), "still there on the first visit");
    assert!(app.new_marks_glinting());
    let _ = app.update(Msg::Tab(Tab::Home));
    assert!(!app.new_marks_in(ISLAND));
    assert!(app.new_marks_in(LOG_TIME) && app.new_marks_anywhere());
    // Each section changed to is seen, too.
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(LOG_TIME));
    let _ = app.update(Msg::SettingsSection(SHARE));
    assert!(app.new_marks_in(LOG_TIME));
    let _ = app.view();
    // A hidden window shows nothing: a section changed to then isn't seen.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    let _ = app.update(Msg::SettingsSection(ENCRYPTION));
    assert!(Config::load(&app.p).unwrap().new_marks_unseen(ENCRYPTION));
    let _ = app.update(Msg::ShowWindow);
    // Left without the sidebar (gocryptfs installed from Settings ›
    // Encryption opens the Vault): the marks seen are gone all the same.
    app.tab = Tab::Vault;
    let _ = app.update(Msg::Frame);
    assert!(!app.new_marks_in(ENCRYPTION) && !app.new_marks_in(LOG_TIME));
    // It's saved: the next start doesn't show them again.
    let next = Config::load(&app.p).unwrap();
    for seen in [ISLAND, LOG_TIME, ENCRYPTION] {
        assert!(!next.new_marks_unseen(seen));
    }
    assert!(!app.new_marks_anywhere());
    // Reduce motion keeps the marks still.
    app.system_calm = true;
    assert!(!app.new_marks_glinting());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn opening_settings_straight_to_a_section_leaves_the_one_before_unseen() {
    use crate::app::types::section::{ISLAND, KEYBOARD, LOG_TIME, PROTECTION};
    // Home's status card, Log time's "Island settings" and the shortcuts
    // list each open Settings on a section of their own: Log time, where
    // Settings was last, never came on screen.
    for (name, msg, lands_on) in [
        ("status", Msg::StatusSettings, PROTECTION),
        ("island", Msg::IslandSettings, ISLAND),
        ("shortcuts", Msg::ShowShortcuts, KEYBOARD),
    ] {
        let (mut app, home) = home_app(&format!("new-marks-straight-{name}"));
        app.focused = true;
        app.settings_section = LOG_TIME;
        let _ = app.update(msg);
        assert_eq!((app.tab, app.settings_section), (Tab::Settings, lands_on));
        let saved = Config::load(&app.p).unwrap();
        assert!(
            saved.new_marks_unseen(LOG_TIME),
            "{name}: Log time's marks used up though it was never shown"
        );
        // The section it did open on is seen.
        assert_eq!(
            !saved.new_marks_unseen(ISLAND),
            lands_on == ISLAND,
            "{name}"
        );
        let _ = app.update(Msg::Tab(Tab::Home));
        assert!(app.new_marks_in(LOG_TIME), "{name}");
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn new_marks_wait_while_the_intro_or_a_popup_covers_settings() {
    use super::welcome::Welcome;
    use crate::app::types::section::LOG_TIME;
    let unseen = |app: &App| Config::load(&app.p).is_ok_and(|c| c.new_marks_unseen(LOG_TIME));
    // The notice to accept again covers the whole window.
    let (mut app, home) = home_app("new-marks-covered");
    app.focused = true;
    app.settings_section = LOG_TIME;
    app.c.welcome_seen = true;
    app.welcome = Some(Welcome::notice_only());
    let _ = app.update(Msg::ShowSettings);
    assert_eq!(app.tab, Tab::Settings);
    assert!(unseen(&app), "seen while the intro covered it");
    // A popup over Settings: its blurred page isn't read either.
    app.welcome = None;
    app.open(Modal::Discord);
    let _ = app.update(Msg::Frame);
    assert!(unseen(&app), "seen under a popup");
    // Uncovered, the section is on screen: seen.
    let _ = app.update(Msg::Close);
    assert!(app.modal.is_none());
    assert!(!unseen(&app));
    assert!(app.new_marks_in(LOG_TIME), "still there on this visit");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn new_marks_seen_do_not_come_back_when_the_window_is_shown_again() {
    use crate::app::types::section::ENCRYPTION;
    let (mut app, home) = home_app("new-marks-hide-show");
    app.focused = true;
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ENCRYPTION));
    assert!(!Config::load(&app.p).unwrap().new_marks_unseen(ENCRYPTION));
    assert!(app.new_marks_in(ENCRYPTION), "there for this visit");
    // The window closes (Sauron stays in the background) and is opened
    // again later, still on that section: that was another visit.
    let _ = app.update(Msg::Background);
    let _ = app.update(Msg::WindowHidden);
    assert!(app.hidden);
    let _ = app.update(Msg::ShowWindow);
    assert!(!app.hidden);
    assert!(
        !app.new_marks_in(ENCRYPTION),
        "marks seen before still say New after a hide and show"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn island_marks_wait_for_the_island_to_be_on() {
    use crate::app::types::section::ISLAND;
    let (mut app, home) = home_app("new-marks-island-off");
    app.focused = true;
    // Off, Settings › Island shows only its switch: nothing new to point at,
    // and a visit doesn't use its marks up.
    app.c.desktop_clock.enabled = false;
    assert!(!app.new_marks_in(ISLAND));
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ISLAND));
    let _ = app.view();
    let _ = app.update(Msg::Tab(Tab::Home));
    // On again, its new rows carry them.
    app.c.desktop_clock.enabled = true;
    assert!(app.new_marks_in(ISLAND));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_new_account_sees_no_new_marks() {
    use super::welcome::Welcome;
    let (mut app, home) = home_app("new-marks-fresh");
    app.c.welcome_seen = false;
    let mut intro = Welcome::notice_only();
    intro.agreed = true;
    app.welcome = Some(intro);
    let _ = app.update(Msg::WelcomeDone);
    assert!(app.c.welcome_seen);
    assert!(!app.new_marks_anywhere(), "nothing to compare with");
    // Someone who had Sauron already keeps theirs through the same intro.
    let (mut old, old_home) = home_app("new-marks-updated");
    old.c.welcome_seen = true;
    let mut intro = Welcome::notice_only();
    intro.agreed = true;
    old.welcome = Some(intro);
    let _ = old.update(Msg::WelcomeDone);
    assert!(old.new_marks_anywhere());
    std::fs::remove_dir_all(home).unwrap();
    std::fs::remove_dir_all(old_home).unwrap();
}

#[test]
fn the_island_preview_shows_the_row_pointed_at_or_just_changed() {
    use crate::app::desktop_clock::{Change, Tool};
    use crate::app::types::{section::ISLAND, IslandRow};
    let (mut app, home) = home_app("island-preview");
    app.focused = true;
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(ISLAND));
    assert_eq!(
        app.island_preview.0,
        IslandRow::Show,
        "it starts from the island"
    );
    // The pointer over a row shows it; staying on it doesn't start it again.
    let _ = app.update(Msg::IslandPreview(IslandRow::Alerts));
    let since = app.island_preview.1;
    assert_eq!(app.island_preview.0, IslandRow::Alerts);
    let _ = app.update(Msg::IslandPreview(IslandRow::Alerts));
    assert_eq!(app.island_preview.1, since);
    // Every state draws, with the island docked, floating or off.
    let rows = [
        IslandRow::Show,
        IslandRow::Dock,
        IslandRow::Timer,
        IslandRow::Swap,
        IslandRow::Seconds,
        IslandRow::Notifications,
        IslandRow::Dnd,
        IslandRow::Focus,
        IslandRow::Breaks,
        IslandRow::Privacy,
        IslandRow::Alerts,
        IslandRow::Share,
        IslandRow::Calls,
        IslandRow::OneAtATime,
    ];
    for (enabled, docked) in [(true, true), (true, false), (false, true)] {
        app.c.desktop_clock.enabled = enabled;
        app.c.desktop_clock.docked = docked;
        for row in rows {
            let _ = app.update(Msg::IslandPreview(row));
            let _ = app.view();
        }
    }
    // A change made in Settings shows its own row; others leave it be.
    assert_eq!(IslandRow::of(Change::Dnd(true)), Some(IslandRow::Dnd));
    assert_eq!(
        IslandRow::of(Change::Tool(Tool::Share, false)),
        Some(IslandRow::Share)
    );
    assert_eq!(
        IslandRow::of(Change::PauseInCalls(false)),
        Some(IslandRow::Calls)
    );
    assert_eq!(
        IslandRow::of(Change::TimerFirst(true)),
        Some(IslandRow::Swap)
    );
    assert_eq!(IslandRow::of(Change::Goal(30)), None);
    // Opening Settings again starts from the island itself.
    show_settings(&mut app);
    assert_eq!(app.island_preview.0, IslandRow::Show);
    std::fs::remove_dir_all(home).unwrap();
}

/// The people at the foot of Settings › General draw in every layout, in
/// both themes: the button under the words (920), beside them (980, 1240),
/// and the sections as tabs (780).
#[test]
fn the_people_in_general_draw_in_every_layout() {
    let (mut app, home) = calm_app("credits");
    app.system_calm = false;
    app.focused = true;
    show_settings(&mut app);
    let _ = app.update(Msg::SettingsSection(crate::app::types::section::GENERAL));
    for theme in [
        sauron::config::ThemeMode::Dark,
        sauron::config::ThemeMode::Light,
    ] {
        app.c.theme = theme;
        for width in [780., 920., 980., 1240.] {
            app.window_size = iced::Size::new(width, 640.);
            let _ = app.view();
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_that_cant_be_read_are_never_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let home = std::env::temp_dir().join(format!("sg-unread-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let mine = Config {
        theme: ThemeMode::Light,
        focus_vault: Some(home.join("Notes")),
        ..Config::default()
    };
    mine.save_atomic(&paths).unwrap();
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&paths.settings_file, mode).unwrap()
    };
    allow(0o000);
    let (c, warnings, _) = Config::load_at_start(&paths).unwrap();
    assert_eq!(warnings.len(), 1);
    // Someone who had settings isn't new here.
    assert!(c.welcome_seen && c.notice_accepted && !c.news_unseen());
    let (mut app, _) = App::new((paths.clone(), c, Tab::Home));
    let file = paths.settings_file.display().to_string();
    assert!(app.notice.contains(&file), "{}", app.notice);
    // Not saved, even once the file could be: these aren't its settings.
    allow(0o600);
    app.notice.clear();
    let _ = app.update(Msg::SetTheme(ThemeMode::Dark));
    assert_eq!(app.c.theme, ThemeMode::Dark, "for now");
    assert!(app.notice.starts_with("Not saved") && app.notice.contains(&file));
    // The next start has them all.
    let (again, ..) = Config::load_at_start(&paths).unwrap();
    assert_eq!(again, mine);
    std::fs::remove_dir_all(home).unwrap();
}

/// The numbers are saved in people's settings: a section that took another
/// one's would show or lose its New marks for no reason.
#[test]
fn the_numbers_of_the_sections_never_change() {
    let sections = [
        GENERAL,
        PROTECTION,
        ENCRYPTION,
        SHARE,
        LOG_TIME,
        ISLAND,
        FOCUS_NOTES,
        KEYBOARD,
    ];
    assert_eq!(sections, [0, 1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn a_security_level_slides_only_the_switches_it_changes() {
    use sauron::config::SecurityPreset;
    use Switch::*;
    let (mut app, home) = calm_app("settings-level-slides");
    app.system_calm = false;
    let all = [
        Monitoring,
        Sessions,
        Vnc,
        AskPorts,
        Ssh,
        GitHubSsh,
        CrcTelemetry,
        Bocal,
        Tools,
        Processes,
        Alerts,
        Screenshots,
        Devices,
        ShareHideUser,
        ShareAutoAccept,
        StartAtLogin,
        DevBuilds,
    ];
    let mut slid_by = |level: SecurityPreset, before: fn(&mut Config)| {
        app.c.apply_preset(SecurityPreset::Relaxed);
        before(&mut app.c);
        let _ = app.update(Msg::Preset(level));
        // Just clicked, however slow this machine is.
        let (_, at) = app.preset_changed.as_mut().unwrap();
        *at += Duration::from_secs(60);
        let _ = app.view();
        let sliding = all.into_iter().filter(|s| app.flip_setting(*s) < 1.);
        format!("{:?}", sliding.collect::<Vec<_>>())
    };
    use SecurityPreset::{Normal, Relaxed};
    assert_eq!(slid_by(Relaxed, |_| ()), "[]");
    assert_eq!(slid_by(Normal, |_| ()), "[Alerts]");
    assert_eq!(slid_by(Relaxed, |c| c.watch_vnc = false), "[Vnc]");
    assert_eq!(slid_by(Relaxed, |c| c.watch_ssh = false), "[Ssh]");
    assert_eq!(slid_by(Relaxed, |c| c.watch_tools = false), "[Tools]");
    assert_eq!(
        slid_by(Relaxed, |c| c.watch_processes = false),
        "[Processes]"
    );
    let two = |c: &mut Config| (c.watch_ssh, c.watch_tools) = (false, false);
    assert_eq!(slid_by(Normal, two), "[Ssh, Tools, Alerts]");
    std::fs::remove_dir_all(home).unwrap();
}

/// The highlight of the security levels and themes slides from the button
/// it was on, counted in the order the buttons are drawn.
#[test]
fn a_level_or_theme_slides_from_its_own_button() {
    use sauron::config::SecurityPreset;
    let (mut app, home) = settings_app("settings-slide-from", PROTECTION);
    let from = |app: &App, control: &str| {
        let (moved, before, _) = app.segment_moved.unwrap();
        assert_eq!(moved, control);
        before
    };
    let buttons = |app: &App, names: &[&str]| {
        let mut texts = page_texts(app, WINDOW);
        texts.retain(|t| names.contains(&t.as_str()));
        assert_eq!(texts, names);
    };

    buttons(&app, &["Relaxed", "Normal", "Strict", "Custom"]);
    let levels = [
        SecurityPreset::Relaxed,
        SecurityPreset::Normal,
        SecurityPreset::Strict,
        SecurityPreset::Custom,
    ];
    for (place, level) in levels.into_iter().enumerate() {
        for other in levels.into_iter().filter(|l| *l != level) {
            app.c.preset = level;
            let _ = app.update(Msg::Preset(other));
            assert_eq!(from(&app, "preset"), place, "{level:?} to {other:?}");
        }
    }

    let _ = app.update(Msg::SettingsSection(GENERAL));
    buttons(&app, &["Auto", "Light", "Dark"]);
    let themes = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];
    for (place, theme) in themes.into_iter().enumerate() {
        for other in themes.into_iter().filter(|t| *t != theme) {
            app.c.theme = theme;
            let _ = app.update(Msg::SetTheme(other));
            assert_eq!(from(&app, "theme"), place, "{theme:?} to {other:?}");
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}
