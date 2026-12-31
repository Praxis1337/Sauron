//! The room on the Share page: pressing people, what's asked under your
//! light, the menus, and that it all fits.

use super::pages::Win;
use super::*;
use crate::app::room::{Below, Card, Menu};
use crate::app::update::share::room::Says;
use iced::widget::text_editor::{Action, Edit};
use iced::{Point, Size};
use sauron::share::{PeerInfo, ShareCmd, ShareEvent, TransferState};
use std::net::IpAddr;

type Cmds = tokio::sync::mpsc::UnboundedReceiver<ShareCmd>;

const PAGE: Size = Size::new(1060., 700.);
const SMALLEST: Size = Size::new(780., 520.);

fn someone(n: u8, host: &str, user: &str, receiving: bool) -> PeerInfo {
    PeerInfo {
        host: host.into(),
        user: user.into(),
        ip: IpAddr::from([10, 12, 9, n]),
        tcp_port: 41337,
        relation: sauron::share::cluster_relation("c2r3p13", host),
        receiving,
    }
}

/// The Share page with a few people round it.
fn in_the_room(name: &str, size: Size) -> (App, Cmds, PathBuf) {
    let (mut app, home) = calm_app(name);
    app.window_size = size;
    app.tab = Tab::Share;
    let (tx, cmds) = tokio::sync::mpsc::unbounded_channel();
    let _ = app.update(Msg::ShareService(std::sync::Arc::new(tx)));
    app.share.local_host = "c2r3p13".into();
    let near = vec![
        someone(1, "c2r3p11", "Ines", true),
        someone(2, "c2r3p15", "Sami", true),
        someone(3, "c2r5p4", "Noor", true),
        someone(4, "c2r9p1", "Omar", false),
    ];
    let _ = app.update(Msg::ShareEvent(ShareEvent::PeersUpdated(near)));
    (app, cmds, home)
}

fn drop_file(app: &mut App, home: &std::path::Path, name: &str) {
    let file = home.join(name);
    std::fs::write(&file, name).unwrap();
    let _ = app.update(Msg::ShareFileDropped(file));
}

/// Clicks `name` in the window, and lets the app hear what it says.
fn press(app: &mut App, name: &str) {
    let size = app.window_size;
    for msg in click(app, name, size) {
        let _ = app.update(msg);
    }
}

/// The popup has had its time to come up.
fn shown(app: &mut App) {
    let ago = Instant::now() - Duration::from_secs(1);
    (app.opened, app.backdrop.since) = (ago, Some(ago));
}

/// Who was sent what since the last call.
fn gone(cmds: &mut Cmds) -> Vec<(String, String)> {
    let mut gone = Vec::new();
    while let Ok(cmd) = cmds.try_recv() {
        match cmd {
            ShareCmd::Send { peer, paths, .. } => {
                let name = paths[0].file_name().unwrap().to_string_lossy();
                gone.push((peer.user, name.into_owned()));
            }
            ShareCmd::SendText { peer, text, .. } => gone.push((peer.user, text)),
            _ => (),
        }
    }
    gone
}

fn pair(who: &str, what: &str) -> (String, String) {
    (who.into(), what.into())
}

fn offer(id: u64, n: u8, name: &str) -> Msg {
    Msg::ShareEvent(ShareEvent::IncomingOffer {
        id,
        peer_host: "c2r3p15".into(),
        peer_ip: IpAddr::from([10, 12, 9, n]),
        name: name.into(),
        is_dir: false,
        is_text: false,
        file_count: 1,
        total_bytes: 10,
        resume_id: None,
        paired: false,
    })
}

fn says(app: &App, n: usize) -> Option<Says> {
    app.share.says(&app.share.peers[n])
}

#[test]
fn press_a_person_type_their_code_and_it_goes() {
    let (mut app, mut cmds, home) = in_the_room("room-send", PAGE);
    drop_file(&mut app, &home, "notes.pdf");
    assert_eq!(app.share.below(), Below::Held);
    press(&mut app, "Ines");
    let ines = app.share.peers[0].ip;
    assert_eq!(app.share.card(), Some(Card::Code(ines)));
    assert!(window_texts(&app, PAGE).contains(&"Ines’s code".into()));
    // Somebody else too, while it asks.
    press(&mut app, "Noor");
    assert_eq!(app.share.card(), Some(Card::Code(ines)));

    // Five numbers, then the sixth: nothing else to press.
    let _ = app.update(Msg::ShareCodeTyped("12345".into()));
    assert!(gone(&mut cmds).is_empty());
    let _ = app.update(Msg::ShareCodeTyped("123 456".into()));
    assert_eq!(gone(&mut cmds), [pair("Ines", "notes.pdf")]);
    let noor = app.share.peers[2].ip;
    assert_eq!(app.share.card(), Some(Card::Code(noor)));
    assert!(app.share.pin_input.is_empty());
    let _ = app.update(Msg::ShareCodeTyped("654321".into()));
    assert_eq!(gone(&mut cmds), [pair("Noor", "notes.pdf")]);
    assert_eq!(app.share.card(), None);
    assert!(app.share.picks().is_empty() && app.share.staged.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn who_is_picked_first_is_asked_for_once_there_is_something_to_send() {
    let (mut app, mut cmds, home) = in_the_room("room-first", PAGE);
    press(&mut app, "Sami");
    assert_eq!((app.share.card(), app.share.below()), (None, Below::Choose));
    let texts = window_texts(&app, PAGE);
    assert!(
        texts.contains(&"Choose what to send to Sami.".into()),
        "{texts:?}"
    );
    drop_file(&mut app, &home, "late.txt");
    let sami = app.share.peers[1].ip;
    assert_eq!(app.share.card(), Some(Card::Code(sami)));
    // Pressed again, it's nobody.
    press(&mut app, "Sami");
    assert_eq!((app.share.card(), app.share.below()), (None, Below::Held));

    // Their codes are known: one button for all of them.
    for n in [0, 1] {
        let ip = app.share.peers[n].ip;
        app.share.verified_pins.insert(ip, "123456".into());
    }
    press(&mut app, "Sami");
    press(&mut app, "Ines");
    assert_eq!(app.share.card(), Some(Card::Send));
    assert!(gone(&mut cmds).is_empty(), "not before Send");
    press(&mut app, "Send");
    let mut sent = gone(&mut cmds);
    sent.sort();
    assert_eq!(sent, [pair("Ines", "late.txt"), pair("Sami", "late.txt")]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn cancel_puts_the_files_back_in_your_hand() {
    let (mut app, mut cmds, home) = in_the_room("room-cancel", PAGE);
    drop_file(&mut app, &home, "kept.pdf");
    for name in ["Ines", "Sami", "Noor"] {
        press(&mut app, name);
    }
    let _ = app.update(Msg::ShareCodeTyped("123456".into()));
    assert_eq!(gone(&mut cmds), [pair("Ines", "kept.pdf")]);
    // The two others are still to come, but no: Esc.
    let _ = app.update(Msg::Close);
    assert_eq!((app.share.card(), app.share.below()), (None, Below::Held));
    assert_eq!(app.share.staged.len(), 1);
    assert!(app.share.picks().is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn esc_closes_one_thing_at_a_time_and_never_sends() {
    let (mut app, mut cmds, home) = in_the_room("room-esc", PAGE);
    let paste = |text: &str| {
        Msg::ShareTextEdit(Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))))
    };
    press(&mut app, "Text");
    assert_eq!(app.share.room.menu, Some(Menu::Text));
    let _ = app.update(paste("make all"));
    // Beside it: what's written is held.
    let _ = app.update(Msg::ShareMenu(None));
    assert_eq!(
        (app.share.room.menu, app.share.below()),
        (None, Below::Held)
    );
    // Changed, then not after all.
    let _ = app.update(Msg::ShareToggleTextMode(true));
    let _ = app.update(paste(" and more"));
    let _ = app.update(Msg::Close);
    assert_eq!(app.share.room.menu, None);
    assert_eq!(app.share.text_input, "make all");
    press(&mut app, "Ines");
    assert!(app.share.card().is_some());
    let _ = app.update(Msg::Close);
    assert_eq!((app.share.card(), app.share.below()), (None, Below::Held));
    assert_eq!(app.share.text_input, "make all");
    assert!(gone(&mut cmds).is_empty());

    // Nothing written: nothing held.
    let _ = app.update(Msg::ShareClearStaged);
    press(&mut app, "Text");
    let _ = app.update(Msg::ShareMenu(None));
    assert_eq!(app.share.below(), Below::Choose);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn your_light_pulled_to_a_person_picks_them() {
    let (mut app, _cmds, home) = in_the_room("room-pull", PAGE);
    drop_file(&mut app, &home, "pulled.pdf");
    let seat = |app: &App, n: usize| {
        let ip = app.share.peers[n].ip;
        let placed = app.share.room.placed.iter().find(|p| p.peer.ip == ip);
        placed.unwrap().seat
    };
    let to = seat(&app, 2);
    let _ = app.update(Msg::SharePull(Some(Point::new(to.x + 9., to.y - 20.))));
    assert_eq!(app.share.below(), Below::Pull);
    let texts = window_texts(&app, PAGE);
    assert!(texts.contains(&"Let go to pick Noor.".into()), "{texts:?}");
    let _ = app.update(Msg::SharePull(None));
    let noor = app.share.peers[2].ip;
    assert_eq!(app.share.card(), Some(Card::Code(noor)));
    let _ = app.update(Msg::ShareClearPeerSelection);

    // Nowhere, or to who can't receive: nobody.
    for at in [Point::new(5., 5.), seat(&app, 3)] {
        let _ = app.update(Msg::SharePull(Some(at)));
        let _ = app.update(Msg::SharePull(None));
        assert_eq!((app.share.card(), app.share.below()), (None, Below::Held));
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_offer_isnt_answered_by_a_click_meant_for_something_else() {
    let (mut app, mut cmds, home) = in_the_room("room-offer", PAGE);
    let _ = app.update(offer(7, 2, "a.zip"));
    assert_eq!(app.share.below(), Below::Offer(7));
    let _ = app.update(Msg::ShareAnswer(7, true));
    let took = |cmds: &mut Cmds| {
        let mut took = Vec::new();
        while let Ok(cmd) = cmds.try_recv() {
            if let ShareCmd::Accept { id, .. } = cmd {
                took.push(id);
            }
        }
        took
    };
    assert!(took(&mut cmds).is_empty(), "it has only just come");
    // A second one waits behind it.
    let _ = app.update(offer(8, 1, "b.zip"));
    assert_eq!(app.share.below(), Below::Offer(7));
    std::thread::sleep(crate::app::room::SETTLES);
    // The click by itself: the test's own window is slow to draw.
    let said = click(&app, "Accept", PAGE);
    assert!(matches!(said[..], [Msg::ShareAnswer(7, true)]));
    let _ = app.update(Msg::ShareAnswer(7, true));
    assert_eq!(took(&mut cmds), [7]);
    assert_eq!(app.share.below(), Below::Offer(8));
    let _ = app.update(Msg::ShareAnswer(8, true));
    assert!(took(&mut cmds).is_empty(), "nor by a double click");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_went_wrong_is_read_once() {
    let (mut app, _cmds, home) = in_the_room("room-wrong", PAGE);
    drop_file(&mut app, &home, "lost.pdf");
    press(&mut app, "Sami");
    let _ = app.update(Msg::ShareCodeTyped("123456".into()));
    let id = app.share.transfers[0].id;
    assert!(matches!(
        says(&app, 1),
        Some(Says::Going { part: None, .. })
    ));
    let error = "The other post went away.".to_string();
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferFailed { id, error }));
    assert_eq!(says(&app, 1), Some(Says::Failed(id)));
    let said = |app: &App| {
        let texts = window_texts(app, PAGE);
        let why = |t: &&String| t.contains("The other post went away.");
        texts.iter().filter(why).count()
    };
    assert_eq!(said(&app), 1, "over the room");
    let _ = app.update(Msg::ShareClearStaged);
    press(&mut app, "Sami");
    assert_eq!(app.share.card(), Some(Card::Failed(id)));
    assert_eq!(said(&app), 1, "under your light, and only there");
    press(&mut app, "Close");
    assert_eq!((says(&app, 1), app.share.card()), (None, None));
    assert_eq!(said(&app), 0);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn everything_fits_in_the_smallest_window() {
    let (mut app, _cmds, home) = in_the_room("room-fits", SMALLEST);
    let fits = |app: &App, names: &[&str]| {
        let places = window_places(app, SMALLEST);
        for name in names {
            let found = places.iter().rev().find(|(text, _)| text == name);
            let at = found.unwrap_or_else(|| panic!("no {name:?}: {places:?}")).1;
            let (right, bottom) = (at.x + at.width, at.y + at.height);
            assert!(at.x >= 0. && at.y >= 0., "{name}: {at:?}");
            assert!(
                right <= SMALLEST.width && bottom <= SMALLEST.height - 20.,
                "{name}: {at:?}"
            );
        }
    };
    fits(
        &app,
        &[
            "Choose files",
            "Or drop something anywhere in the room.",
            "Receive",
        ],
    );
    app.share.receiving = true;
    app.share.pin = "482913".into();
    fits(&app, &["Receive", "482 913", "Your code"]);
    press(&mut app, "Text");
    fits(&app, &["Send some text", "Cancel", "Next"]);
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::ShareMenu(Some(Menu::Save)));
    fits(&app, &["Files go into", "Hide my name"]);
    let _ = app.update(Msg::ShareMenu(None));
    for n in 0..12 {
        drop_file(&mut app, &home, &format!("file-{n}.txt"));
    }
    let _ = app.update(Msg::ShareMenu(Some(Menu::Held)));
    fits(&app, &["file-0.txt", "Add files", "Add a folder"]);
    let _ = app.update(Msg::ShareMenu(None));
    press(&mut app, "Ines");
    app.share.pin_error = Some("Wrong code or interrupted handshake. Ask for it again.".into());
    fits(
        &app,
        &["Ines’s code", "Cancel", "Press someone else to add them."],
    );
    let _ = app.update(Msg::ShareEveryone);
    shown(&mut app);
    fits(&app, &["Everyone", "Clear", "Next"]);
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::ShareTransfers);
    shown(&mut app);
    fits(&app, &["Transfers", "Nothing yet."]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_room_rests_when_nothing_happens() {
    let (mut app, _cmds, home) = in_the_room("room-rests", PAGE);
    app.focused = true;
    app.tab_changed = Instant::now() - Duration::from_secs(5);
    // Reduce motion: whatever happens, it's there at once.
    let _ = app.update(offer(3, 1, "x.zip"));
    let _ = app.update(Msg::ShareMenu(Some(Menu::Save)));
    assert!(!app.share.room.moving(Instant::now()));
    let _ = app.update(Msg::ShareMenu(None));
    // With motion, for a moment.
    app.system_calm = false;
    let _ = app.update(Msg::ShareEvent(ShareEvent::PeersUpdated(Vec::new())));
    assert!(app.share.room.moving(Instant::now()));
    let later = Instant::now() + Duration::from_secs(5);
    assert!(!app.share.room.moving(later), "and no frames after it");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn somebody_in_everyone_is_picked_and_the_search_is_left_empty() {
    let (mut app, _cmds, home) = in_the_room("room-everyone", PAGE);
    let _ = app.update(Msg::ShareEveryone);
    shown(&mut app);
    let _ = app.update(Msg::ShareAddHostChanged("noo".into()));
    let texts = window_texts(&app, PAGE);
    assert!(texts.contains(&"Noor".into()), "{texts:?}");
    assert!(!texts.contains(&"Ines".into()), "{texts:?}");
    press(&mut app, "Noor");
    let noor = app.share.peers[2].ip;
    assert!(app.share.picks().contains(&noor));
    press(&mut app, "Done");
    assert!(app.modal.is_none() && app.share.add_host.is_empty());
    // It arrived: said under your light until it's put away.
    let _ = app.update(offer(5, 1, "here.txt"));
    let _ = app.update(Msg::ShareClearPeerSelection);
    app.share.transfers[0].state = TransferState::Done {
        saved_to: Some(home.join("here.txt")),
        received_text: None,
    };
    assert_eq!(app.share.below(), Below::Note(5));
    let _ = app.update(Msg::ShareSeen(5));
    assert_eq!(app.share.below(), Below::Choose);
    std::fs::remove_dir_all(home).unwrap();
}

/// `n`'s code is wrong, after all.
fn wrong_code(app: &mut App, id: u64) {
    let error = "Wrong 6-digit code (or connection was tampered with).".to_string();
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferFailed { id, error }));
}

fn saved_code(app: &mut App, n: usize) {
    let ip = app.share.peers[n].ip;
    app.share.verified_pins.insert(ip, "123456".into());
}

#[test]
fn a_wrong_code_sends_to_nobody_else() {
    let (mut app, mut cmds, home) = in_the_room("room-wrong-code", PAGE);
    drop_file(&mut app, &home, "a.pdf");
    press(&mut app, "Ines");
    let _ = app.update(Msg::ShareCodeTyped("123456".into()));
    assert_eq!(gone(&mut cmds), [pair("Ines", "a.pdf")]);
    // Sami is picked for the next file, and his code is known.
    saved_code(&mut app, 1);
    press(&mut app, "Sami");
    let id = app.share.transfers[0].id;
    wrong_code(&mut app, id);
    let ines = app.share.peers[0].ip;
    assert_eq!(app.share.card(), Some(Card::Code(ines)));
    let texts = window_texts(&app, PAGE);
    let has = |s: &str| texts.iter().any(|t| t == s);
    assert!(has("That is not the code. Try again."), "{texts:?}");
    assert!(has("a.pdf goes to Ines."), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("tampered")), "said once");
    let _ = app.update(Msg::ShareCodeTyped("654321".into()));
    assert_eq!(gone(&mut cmds), [pair("Ines", "a.pdf")]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn who_waits_for_another_send_is_asked_after_it() {
    let (mut app, mut cmds, home) = in_the_room("room-queue", PAGE);
    let start = |app: &mut App| {
        drop_file(app, &home, "a.pdf");
        press(app, "Ines");
        press(app, "Noor");
        let _ = app.update(Msg::ShareCodeTyped("123456".into()));
        // Ines has it, and their code is known now.
        let id = app.share.transfers[0].id;
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
            id,
            saved_to: None,
            received_text: None,
        }));
        drop_file(app, &home, "b.pdf");
        press(app, "Ines");
        assert_eq!(app.share.card(), Some(Card::Send));
    };
    start(&mut app);
    let noor = app.share.peers[2].ip;
    press(&mut app, "Send");
    assert_eq!(app.share.card(), Some(Card::Code(noor)));
    let _ = app.update(Msg::ShareCodeTyped("654321".into()));
    let sent = [
        pair("Ines", "a.pdf"),
        pair("Ines", "b.pdf"),
        pair("Noor", "a.pdf"),
    ];
    assert_eq!(gone(&mut cmds), sent);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn what_nobody_gets_after_all_is_in_your_hand_again() {
    // Their code is asked for after Ines's, then they're out of it.
    type Out = fn(&mut App);
    let ways: [(&str, Out); 3] = [
        ("unpicked", |app| press(app, "Noor")),
        ("cancel", |app| {
            let _ = app.update(Msg::ShareClearPeerSelection);
        }),
        ("stopped", |app| {
            let mut near = app.share.peers.clone();
            near[2].receiving = false;
            let _ = app.update(Msg::ShareEvent(ShareEvent::PeersUpdated(near)));
        }),
    ];
    for (name, out) in ways {
        let (mut app, mut cmds, home) = in_the_room(&format!("room-back-{name}"), PAGE);
        // A text given up before: nothing of it stays behind.
        type_in(&mut app, "never mind");
        let _ = app.update(Msg::ShareToggleTextMode(false));
        assert!(app.share.text_input.is_empty(), "{name}");
        drop_file(&mut app, &home, "kept.pdf");
        press(&mut app, "Ines");
        press(&mut app, "Noor");
        let _ = app.update(Msg::ShareCodeTyped("123456".into()));
        assert!(app.share.staged.is_empty(), "{name}");
        out(&mut app);
        assert_eq!(app.share.staged.len(), 1, "{name}");
        assert_eq!(app.share.below(), Below::Held, "{name}");
        assert_eq!(gone(&mut cmds).len(), 1, "{name}");
        std::fs::remove_dir_all(home).unwrap();
    }
}

fn type_in(app: &mut App, text: &str) {
    let _ = app.update(Msg::ShareToggleTextMode(true));
    let paste = Edit::Paste(std::sync::Arc::new(text.into()));
    let _ = app.update(Msg::ShareTextEdit(Action::Edit(paste)));
}

#[test]
fn a_text_and_files_wait_for_each_other() {
    let (mut app, mut cmds, home) = in_the_room("room-both", PAGE);
    saved_code(&mut app, 0);
    drop_file(&mut app, &home, "a.pdf");
    type_in(&mut app, "make all");
    let _ = app.update(Msg::ShareTextDone);
    press(&mut app, "Ines");
    press(&mut app, "Send");
    assert_eq!(gone(&mut cmds), [pair("Ines", "make all")]);
    assert_eq!(
        (app.share.text_mode, app.share.below()),
        (false, Below::Held)
    );
    // And the other way round.
    let _ = app.update(Msg::ShareClearStaged);
    type_in(&mut app, "make re");
    let _ = app.update(Msg::ShareTextDone);
    drop_file(&mut app, &home, "b.pdf");
    assert!(!app.share.text_mode);
    // Only what's in the hand is put away.
    let _ = app.update(Msg::ShareClearStaged);
    assert_eq!(
        (app.share.text_mode, app.share.below()),
        (true, Below::Held)
    );
    assert_eq!(app.share.text_input, "make re");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_code_has_the_cursor_again_after_a_press() {
    let (mut app, _cmds, home) = in_the_room("room-cursor", PAGE);
    let mut win = Win::new(&mut app, PAGE);
    drop_file(&mut app, &home, "a.pdf");
    let seat = |app: &App, name: &str| {
        let places = window_places(app, PAGE);
        places.iter().rev().find(|(t, _)| t == name).unwrap().1
    };
    let _ = app.update(Msg::SharePress(app.share.peers[0].ip));
    assert!(app.share.room.asked.is_some());
    let noor = seat(&app, "Noor");
    win.click(&mut app, noor.center_x(), noor.center_y());
    assert!(app.share.selected_peers.contains(&app.share.peers[2].ip));
    assert!(app.share.room.asked.is_some());
    // A file held over the room, and let go elsewhere.
    let _ = app.update(Msg::ShareFileHovered(true));
    assert_eq!(app.share.room.asked, None, "its field isn't there");
    let _ = app.update(Msg::ShareFileHovered(false));
    assert!(app.share.room.asked.is_some());
    // A popup over it.
    let _ = app.update(Msg::ShareEveryone);
    assert_eq!(app.share.room.asked, None);
    let _ = app.update(Msg::Close);
    assert!(app.share.room.asked.is_some());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_pull_never_stays_behind() {
    let (mut app, _cmds, home) = in_the_room("room-pull-stuck", PAGE);
    drop_file(&mut app, &home, "a.pdf");
    let mut win = Win::new(&mut app, PAGE);
    let places = window_places(&app, PAGE);
    let line = places.iter().find(|(t, _)| t == "You").unwrap().1;
    let at = Point::new(line.x + 30., line.y - 40.);
    use iced::mouse::{Button, Event as Mouse};
    win.point(&mut app, at.x, at.y);
    win.event(
        &mut app,
        iced::Event::Mouse(Mouse::ButtonPressed(Button::Left)),
    );
    win.point(&mut app, at.x - 60., at.y - 90.);
    assert!(app.share.room.pull.is_some());
    // Somebody comes meanwhile: it's still in the hand.
    let mut near = app.share.peers.clone();
    near.push(someone(5, "c2r1p1", "Lina", true));
    let _ = app.update(Msg::ShareEvent(ShareEvent::PeersUpdated(near)));
    win.point(&mut app, at.x - 50., at.y - 20.);
    win.event(
        &mut app,
        iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)),
    );
    assert!(app.share.room.pull.is_none(), "let go");
    // The window isn't in front any more.
    let _ = app.update(Msg::SharePull(Some(Point::new(5., 5.))));
    let _ = app.update(Msg::WindowFocus(false));
    assert!(app.share.room.pull.is_none());
    let _ = app.update(Msg::WindowFocus(true));
    let _ = app.update(Msg::SharePull(Some(Point::new(5., 5.))));
    let _ = app.update(Msg::ShareEveryone);
    assert!(app.share.room.pull.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_card_never_comes_up_later_by_itself() {
    let (mut app, mut cmds, home) = in_the_room("room-later", PAGE);
    drop_file(&mut app, &home, "a.pdf");
    press(&mut app, "Ines");
    press(&mut app, "Omar");
    let _ = app.update(Msg::ShareCodeTyped("123456".into()));
    assert_eq!(gone(&mut cmds).len(), 1);
    assert_eq!((app.share.card(), app.share.below()), (None, Below::Choose));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_newest_arrival_is_the_one_shown() {
    let (mut app, _cmds, home) = in_the_room("room-newest", PAGE);
    for (id, name) in [(2, "old.zip"), (4, "new.zip")] {
        let _ = app.update(offer(id, 2, name));
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferDone {
            id,
            saved_to: Some(home.join(name)),
            received_text: None,
        }));
    }
    assert_eq!(app.share.below(), Below::Note(4));
    let _ = app.update(Msg::ShareSeen(4));
    assert_eq!(app.share.below(), Below::Choose, "the older with it");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_transfer_cancelled_over_there_is_said() {
    let (mut app, _cmds, home) = in_the_room("room-cancelled", PAGE);
    let cancelled = |app: &mut App, id| {
        let _ = app.update(Msg::ShareEvent(ShareEvent::TransferCancelled { id }));
        app.share.banner.take().map(|(said, _)| said)
    };
    let _ = app.update(offer(2, 1, "a.zip"));
    let said = cancelled(&mut app, 2);
    assert_eq!(said.as_deref(), Some("a.zip from Ines was cancelled."));
    // Not what you did yourself.
    let _ = app.update(offer(4, 1, "b.zip"));
    let _ = app.update(Msg::ShareDecline(4));
    assert_eq!(cancelled(&mut app, 4), None);
    app.share.receiving = true;
    let _ = app.update(offer(6, 1, "c.zip"));
    let _ = app.update(Msg::ShareToggleReceive(false));
    assert_eq!(cancelled(&mut app, 6), None);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn trying_again_from_the_list_asks_on_the_page() {
    let (mut app, _cmds, home) = in_the_room("room-again", PAGE);
    drop_file(&mut app, &home, "a.pdf");
    press(&mut app, "Ines");
    let _ = app.update(Msg::ShareCodeTyped("123456".into()));
    let id = app.share.transfers[0].id;
    let error = "The other post went away.".to_string();
    let _ = app.update(Msg::ShareEvent(ShareEvent::TransferFailed { id, error }));
    let _ = app.update(Msg::ShareTransfers);
    assert!(app.modal.is_some());
    let _ = app.update(Msg::ShareRetry(id));
    assert!(app.modal.is_none());
    let ines = app.share.peers[0].ip;
    assert_eq!(app.share.card(), Some(Card::Code(ines)));
    assert_eq!(app.share.room.asked, Some(ines));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn everyone_only_looks_for_what_can_be_a_post() {
    let (mut app, _cmds, home) = in_the_room("room-find", PAGE);
    // Something else went wrong before.
    app.share.banner = Some(("Skipped symlink: x".into(), true));
    let _ = app.update(Msg::ShareEveryone);
    shown(&mut app);
    let says = |app: &App, s: &str| window_texts(app, PAGE).iter().any(|t| t.contains(s));
    let _ = app.update(Msg::ShareAddHostChanged("marie".into()));
    assert!(says(&app, "Nobody by that name here.") && !says(&app, "Look for"));
    let _ = app.update(Msg::ShareAddHostChanged("c2r3p13".into()));
    assert!(says(&app, "That is this post."));
    let _ = app.update(Msg::ShareAddHostChanged("c1r6p2".into()));
    assert!(says(&app, "Look for c1r6p2"));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn another_place_can_be_chosen_while_the_vault_is_locked() {
    let (mut app, _cmds, home) = in_the_room("room-vault", PAGE);
    app.c.share_encrypt_vault = true;
    app.helper_ready = false;
    assert!(app.share_vault_locked());
    press(&mut app, "Vault locked");
    assert_eq!(app.share.room.menu, Some(Menu::Save));
    let texts = window_texts(&app, PAGE);
    assert!(texts.iter().any(|t| t == "Change"), "{texts:?}");
    std::fs::remove_dir_all(home).unwrap();
}
