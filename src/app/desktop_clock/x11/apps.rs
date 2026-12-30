//! Bringing up the app a notification came from, or the player of what's
//! playing: finding its window, asking GNOME to raise it, or starting the
//! app.
use super::{desktop::Desktop, Result};
use crate::app::desktop_clock::{
    media::Playing,
    notify::{self, Notice},
};
use std::{
    os::fd::AsRawFd,
    sync::mpsc,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// Letters and digits only, lowercase: "Google-Chrome" and "google chrome"
/// read the same.
fn plain_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a window's class (its two names) is a desktop entry's: usually
/// the class itself ("org.gnome.Nautilus").
fn is_entry(class: &str, entry: &str) -> bool {
    let entry = plain_name(entry);
    entry.len() >= 3 && class.split('\0').any(|c| plain_name(c) == entry)
}

/// Whether a window's class names the app ("Mozilla zen": "zen").
fn is_named(class: &str, app: &str) -> bool {
    let want = plain_name(app);
    want.len() >= 2
        && class.split('\0').any(|part| {
            let part = plain_name(part);
            part == want || part.len() >= 3 && (part.contains(&want) || want.contains(&part))
        })
}

/// A window's text property, or nothing.
fn window_text(d: &Desktop, w: Window, prop: Atom, kind: Atom) -> String {
    d.c.get_property(false, w, prop, kind, 0, 256)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
        .unwrap_or_default()
}

/// The window of the app a notification came from: one of the sending
/// process's (or its parents', nearest first), else one whose class names
/// its desktop entry or the app, else one whose title names the app. The
/// most recent first.
pub(super) fn app_window(d: &Desktop, n: &Notice) -> Option<Window> {
    let atom = |name: &[u8]| -> Option<Atom> {
        Some(d.c.intern_atom(false, name).ok()?.reply().ok()?.atom)
    };
    let (list, pid) = (atom(b"_NET_CLIENT_LIST")?, atom(b"_NET_WM_PID")?);
    let windows: Vec<Window> =
        d.c.get_property(false, d.root, list, AtomEnum::WINDOW, 0, 4096)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .collect();
    let newest = || windows.iter().rev().copied();
    if !n.pids.is_empty() {
        let owners: Vec<(Window, u32)> = newest()
            .filter_map(|w| {
                let r =
                    d.c.get_property(false, w, pid, AtomEnum::CARDINAL, 0, 1)
                        .ok()?
                        .reply()
                        .ok()?;
                let owner = r.value32()?.next()?;
                Some((w, owner))
            })
            .collect();
        for p in &n.pids {
            if let Some((w, _)) = owners.iter().find(|(_, o)| o == p) {
                return Some(*w);
            }
        }
    }
    let class = |w: Window| {
        let (prop, kind) = (AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into());
        window_text(d, w, prop, kind)
    };
    if let Some(entry) = n.entry.as_deref() {
        if let Some(w) = newest().find(|&w| is_entry(&class(w), entry)) {
            return Some(w);
        }
    }
    newest().find(|&w| is_named(&class(w), &n.app))
}

/// The player's windows with their titles, the most recent first: those
/// whose class is its desktop entry, else those whose class names it. A
/// title alone isn't enough: a page about Spotify isn't Spotify.
fn player_windows(d: &Desktop, md: &Playing) -> Option<Vec<(Window, String)>> {
    let atom = |name: &[u8]| -> Option<Atom> {
        Some(d.c.intern_atom(false, name).ok()?.reply().ok()?.atom)
    };
    let (list, title, utf8) = (
        atom(b"_NET_CLIENT_LIST")?,
        atom(b"_NET_WM_NAME")?,
        atom(b"UTF8_STRING")?,
    );
    let mut windows: Vec<(Window, String)> =
        d.c.get_property(false, d.root, list, AtomEnum::WINDOW, 0, 4096)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .map(|w| {
                let (prop, kind) = (AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into());
                (w, window_text(d, w, prop, kind))
            })
            .collect();
    windows.reverse();
    let entry = md.entry.as_deref().unwrap_or_default();
    let by_entry = windows.iter().any(|(_, class)| is_entry(class, entry));
    windows.retain(|(_, class)| {
        if by_entry {
            is_entry(class, entry)
        } else {
            is_named(class, &md.app)
        }
    });
    for (w, text) in &mut windows {
        *text = window_text(d, *w, title, utf8);
    }
    Some(windows)
}

/// Which of a player's windows (by their titles) to bring up: the one
/// showing the track (a browser's title is the tab it shows), or its only
/// one. Several and none showing it: the player's own choice if it raises
/// itself, else the most recent.
fn choose_window(titles: &[&str], track: &str, can_raise: bool) -> Option<usize> {
    let track = plain_name(track);
    let shows = |t: &&str| track.chars().count() >= 3 && plain_name(t).contains(&track);
    titles
        .iter()
        .position(shows)
        .or_else(|| (titles.len() == 1 || !can_raise && !titles.is_empty()).then_some(0))
}

/// Bring up the app of what's playing, after a click at `click`: its
/// window, here; and whether anything comes up. A player that raises
/// itself is also to be asked to (`Command::Raise`), by the media thread:
/// it knows which of its windows plays, and shows one it had hidden.
pub(super) fn open_player(d: &Desktop, md: &Playing, click: u32) -> bool {
    let windows = player_windows(d, md).unwrap_or_default();
    let titles: Vec<&str> = windows.iter().map(|(_, t)| t.as_str()).collect();
    let Some(i) = choose_window(&titles, &md.title, md.can_raise) else {
        return md.can_raise;
    };
    let (w, active) = (windows[i].0, d.active);
    // Reading the server's time waits: on a thread of its own.
    let spawned = std::thread::Builder::new()
        .name("player-open".into())
        .spawn(move || {
            if let (Some((c, root)), time) = click_time(click) {
                activate_window(&c, root, active, w, time);
            }
        });
    spawned.is_ok() || md.can_raise
}

/// How long the X server may take to say its time. It answers at once
/// unless it's stuck; a click then goes on with its own time.
const TIME_WAIT: Duration = Duration::from_millis(500);

/// The X server's time now, for asking GNOME to bring an app up after a
/// click. It's later than any input the server has seen, so GNOME takes
/// the ask as the person's own. The click's time doesn't do: GNOME has seen
/// later input (the button coming up) and only marks the window as wanting
/// attention ("Discord is ready"). Without a time, GNOME refuses too. Read
/// on a connection of its own (`c`, with `root` its screen's), waiting at
/// most `limit` for the answer: waiting there leaves the island's events
/// where they are.
fn server_time(c: &RustConnection, root: Window, limit: Duration) -> Result<u32> {
    let w = c.generate_id()?;
    c.create_window(
        0,
        w,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    c.change_property8(
        PropMode::REPLACE,
        w,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"",
    )?;
    c.flush()?;
    let until = Instant::now() + limit;
    loop {
        while let Some(event) = c.poll_for_event()? {
            if let Event::PropertyNotify(e) = event {
                if e.window == w {
                    return Ok(e.time);
                }
            }
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("the X server didn't say its time".into());
        }
        let mut fd = libc::pollfd {
            fd: c.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: the connection's descriptor stays open for this bounded
        // poll.
        unsafe {
            libc::poll(
                &mut fd,
                1,
                left.as_millis().clamp(1, i32::MAX as u128) as i32,
            );
        }
    }
}

/// The time to bring an app up with: the server's, read on a connection
/// of its own, else the click's. With that connection, if it could be
/// had, to ask on.
fn click_time(click: u32) -> (Option<(RustConnection, Window)>, u32) {
    let Ok((c, screen)) = RustConnection::connect(None) else {
        return (None, click);
    };
    let root = c.setup().roots[screen].root;
    let time = server_time(&c, root, TIME_WAIT).unwrap_or(click);
    (Some((c, root)), time)
}

/// Ask the window manager to bring `w` up, as a pager would, at `time`
/// (the server's, just read: see [`server_time`]). `active` is the
/// `_NET_ACTIVE_WINDOW` atom.
fn activate_window(c: &RustConnection, root: Window, active: Atom, w: Window, time: u32) {
    let ask = ClientMessageEvent::new(32, w, active, [2u32, time, 0, 0, 0]);
    let sent = c.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        ask,
    );
    if sent.is_ok() {
        let _ = c.flush();
    }
}

/// What a click on a notification opened.
pub(super) enum Opening {
    /// Its app's action ran, or its window comes up.
    Opened,
    /// Nothing to open (a notification sent from a terminal).
    Nothing,
    /// Its closed app is looked for, to be started: true once it is,
    /// false if there's none.
    Starting(mpsc::Receiver<bool>),
}

/// Open what a notification is about, as a click on it in GNOME's list
/// would: a GTK app's action, run by the app, and the app's window brought
/// up; an app that's closed is started. Only the window is looked for
/// here, on the island's own connection: reading the server's time, the
/// app's answer and the search through the app folders wait, so they run on
/// a thread of their own and the island never stops drawing.
pub(super) fn open_notice(d: &Desktop, n: &Notice, click: u32) -> Opening {
    let gtk = notify::gtk_action(n, None);
    let window = app_window(d, n);
    let sure = gtk.is_some() || window.is_some();
    let (tx, rx) = mpsc::channel();
    let (n, active) = (n.clone(), d.active);
    let spawned = std::thread::Builder::new()
        .name("notification-open".into())
        .spawn(move || {
            // A closed app's entry is looked for first: the list waits to
            // hear whether there's one.
            let entry = (!sure).then(|| notify::entry_for(&n)).flatten();
            let _ = tx.send(entry.is_some());
            if !sure && entry.is_none() {
                return;
            }
            let (conn, time) = click_time(click);
            if let (Some((c, root)), Some(w)) = (&conn, window) {
                activate_window(c, *root, active, w, time);
            }
            drop(conn);
            if let Some((app, act)) = gtk {
                notify::run_gtk(&app, &act, time);
            }
            if let Some(file) = entry {
                notify::start_entry(&file, time);
            }
        });
    match (spawned, sure) {
        (Err(_), _) => Opening::Nothing,
        (Ok(_), true) => Opening::Opened,
        (Ok(_), false) => Opening::Starting(rx),
    }
}

/// How long a click on the list waits to hear whether a closed app has an
/// entry to start it from. The look takes moments; past this it's taken
/// as none.
const STARTING_WAIT: Duration = Duration::from_secs(5);

/// Whether the closed app a click looks for (since `since`) has an entry
/// and is being started: None while it's still looked for.
pub(super) fn started(found: &mpsc::Receiver<bool>, since: Instant, now: Instant) -> Option<bool> {
    match found.try_recv() {
        Ok(started) => Some(started),
        Err(mpsc::TryRecvError::Disconnected) => Some(false),
        Err(mpsc::TryRecvError::Empty) => {
            (now.saturating_duration_since(since) >= STARTING_WAIT).then_some(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_s_window_is_the_one_showing_the_track() {
        let track = "Night static";
        let titles = ["Mail — Zen", "Lumen Drive - Night Static — Zen"];
        assert_eq!(choose_window(&titles, track, true), Some(1));
        assert_eq!(choose_window(&titles, track, false), Some(1));
        // None shows it (its tab is behind another): the player knows
        // which, if it can say; else the most recent.
        let titles = ["Mail — Zen", "News — Zen"];
        assert_eq!(choose_window(&titles, track, true), None);
        assert_eq!(choose_window(&titles, track, false), Some(0));
        // A title too short to tell by, or none.
        assert_eq!(choose_window(&["Up — Zen", "b"], "Up", true), None);
        assert_eq!(choose_window(&["a", "b"], "", true), None);
        // Its only window, and none (hidden in the tray, or a terminal's).
        assert_eq!(choose_window(&["Mail — Zen"], track, true), Some(0));
        assert_eq!(choose_window(&[], track, true), None);
        assert_eq!(choose_window(&[], track, false), None);
    }

    #[test]
    fn a_window_s_class_tells_its_app() {
        assert!(is_entry("Navigator\0zen\0", "zen"));
        assert!(!is_entry("Navigator\0zen\0", ""));
        assert!(is_named("Navigator\0zen\0", "Mozilla zen"));
        assert!(is_named("google-chrome\0Google-chrome\0", "Chrome"));
        assert!(is_named("spotify\0Spotify\0", "Spotify"));
        assert!(!is_named("Navigator\0zen\0", "Spotify"));
        assert!(!is_named("", "Spotify") && !is_named("a\0b\0", ""));
    }
    use std::{io::Read, io::Write, os::unix::net::UnixStream};
    use x11rb::{
        protocol::xproto::{Screen, Setup},
        rust_connection::DefaultStream,
        x11_utils::Serialize,
    };

    /// An X server that lets a client connect, then never answers again.
    fn stuck_server() -> (RustConnection, Window) {
        let (client, mut server) = UnixStream::pair().unwrap();
        let root = 1;
        let mut setup = Setup {
            status: 1,
            protocol_major_version: 11,
            resource_id_base: 0x0020_0000,
            resource_id_mask: 0x001f_ffff,
            maximum_request_length: u16::MAX,
            roots: vec![Screen {
                root,
                ..Default::default()
            }],
            ..Default::default()
        };
        setup.length = ((setup.serialize().len() - 8) / 4) as u16;
        server.write_all(&setup.serialize()).unwrap();
        // It reads what it's sent, so the client never blocks on writing,
        // until the client goes.
        std::thread::spawn(move || {
            let mut sink = [0; 4096];
            while server.read(&mut sink).is_ok_and(|n| n > 0) {}
        });
        let (stream, _) = DefaultStream::from_unix_stream(client).unwrap();
        (RustConnection::connect_to_stream(stream, 0).unwrap(), root)
    }

    #[test]
    fn a_click_hears_whether_a_closed_app_is_started() {
        let now = Instant::now();
        let (tx, rx) = mpsc::channel();
        assert_eq!(started(&rx, now, now), None, "still looked for");
        tx.send(true).unwrap();
        assert_eq!(started(&rx, now, now), Some(true));
        assert_eq!(
            started(&rx, now, now + STARTING_WAIT),
            Some(false),
            "not heard of in time"
        );
        drop(tx);
        assert_eq!(started(&rx, now, now), Some(false), "the look ended");
    }

    #[test]
    fn a_stuck_x_server_never_holds_a_click_up() {
        let (c, root) = stuck_server();
        // On a thread of its own: were it to wait for good, the test fails
        // instead of hanging.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let start = Instant::now();
            let time = server_time(&c, root, Duration::from_millis(100));
            let _ = tx.send((time.is_err(), start.elapsed()));
        });
        let (failed, took) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("it gives up");
        assert!(failed);
        assert!(took >= Duration::from_millis(100) && took < Duration::from_secs(2));
    }

    /// A click on a notification of an app with no window open: which
    /// window was asked for, and whether the app is started.
    fn clicked(n: &Notice, class: &str, title: &str) -> (Vec<u32>, Option<bool>) {
        use super::super::fake::FakeX;
        let x = FakeX::start();
        x.world().window(0x500001, class, title, (0, 0, 800, 600));
        x.world().stack(&[0x500001], 0x500001);
        let d = Desktop::open().unwrap();
        let opening = open_notice(&d, n, 1);
        let starts = match opening {
            Opening::Starting(rx) => rx.recv_timeout(Duration::from_secs(5)).ok(),
            _ => None,
        };
        std::thread::sleep(Duration::from_millis(1200));
        let asked = x.world().asked.iter().map(|a| a.0).collect();
        (asked, starts)
    }

    #[test]
    #[ignore = "runs the real island on a pretend display, alone"]
    fn on_a_pretend_display_a_click_brings_up_the_app_not_a_page_about_it() {
        // Discord is installed (in the test's own home), its window closed
        // to the tray; a browser shows a page called Discord.
        let apps = std::path::PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap());
        assert!(apps.starts_with("/tmp"), "the test's own home");
        let apps = apps.join("applications");
        std::fs::create_dir_all(&apps).unwrap();
        let entry = apps.join("discord.desktop");
        std::fs::write(
            &entry,
            "[Desktop Entry]\nType=Application\nName=Discord\nExec=discord\n",
        )
        .unwrap();
        let mut n = Notice::example("discord", "Ana", "hi");
        n.entry = Some("discord".into());
        let zen = (
            "Navigator\0zen\0",
            "(3) Discord | #general \u{2014} Zen Browser",
        );
        let with_page = clicked(&n, zen.0, zen.1);
        let without = clicked(&n, zen.0, "Wikipedia \u{2014} Zen Browser");
        let mut jazz = Notice::example("Zen", "Download finished", "");
        jazz.entry = Some("zen".into());
        let across = clicked(&jazz, "gedit\0Gedit\0", "Jazz enthusiasts.txt");
        std::fs::remove_file(entry).unwrap();
        assert_eq!(without, (vec![], Some(true)), "started, as it should be");
        assert_eq!(
            with_page,
            (vec![], Some(true)),
            "the browser came up instead"
        );
        assert_eq!(across.0, Vec::<u32>::new());
    }
}
