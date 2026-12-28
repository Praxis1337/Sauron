//! Settings: every section shows its rows, each under its own heading,
//! whatever the window's width and the state they're in.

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
            ("Help", &["Audit log", "Bug report"]),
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
            ("Engine", &["gocryptfs"]),
            (
                "Unlock with",
                &["Phone unlock", "Face unlock", "Folder password"],
            ),
            (
                "Danger zone",
                &[
                    "Remove encryption from items",
                    "Remove all encryption",
                    "Erase vault",
                ],
            ),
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
            ("Timer", &["Timer shows", "Show seconds"]),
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
    assert_eq!(page[0], heading(groups[0].0), "{title} is not the title");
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
            (|app| app.helper_ready = false, &["Install"]),
            (|app| app.installing_helper = true, &["Installing…"]),
            (
                |app| {
                    app.installing_helper = true;
                    app.helper_updating = true;
                },
                &["Updating…"],
            ),
            (
                |app| {
                    app.helper_update = Some(vault::GocryptfsVersion {
                        major: 9,
                        minor: 0,
                        patch: 0,
                    });
                },
                &["Update"],
            ),
            (
                |app| app.face_enrolled = true,
                &["Face enrolled", "Manage…"],
            ),
            (|app| app.phone_enrolled = true, &["Turn off…"]),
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
                |app| app.confirm_dev_builds = true,
                &["Switch to Dev builds?", "Stay on Beta", "Switch to Dev"],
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
