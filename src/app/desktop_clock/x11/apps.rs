//! Bringing up the app a notification came from: finding its window,
//! asking GNOME to raise it, or starting the app.
use super::{desktop::Desktop, Result};
use crate::app::desktop_clock::notify::{self, Notice};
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

/// The window of the app a notification came from: one of the sending
/// process's (or its parents', nearest first), else one whose class names
/// its desktop entry or the app, else one whose title names the app. The
/// most recent first.
pub(super) fn app_window(d: &Desktop, n: &Notice) -> Option<Window> {
    let atom = |name: &[u8]| -> Option<Atom> {
        Some(d.c.intern_atom(false, name).ok()?.reply().ok()?.atom)
    };
    let (list, title, utf8, pid) = (
        atom(b"_NET_CLIENT_LIST")?,
        atom(b"_NET_WM_NAME")?,
        atom(b"UTF8_STRING")?,
        atom(b"_NET_WM_PID")?,
    );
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
    let text = |w: Window, prop: Atom, kind: Atom| -> String {
        d.c.get_property(false, w, prop, kind, 0, 256)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .unwrap_or_default()
    };
    let class = |w: Window| text(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into());
    // A desktop entry is usually the class itself ("org.gnome.Nautilus").
    if let Some(entry) = n.entry.as_deref().map(plain_name).filter(|e| e.len() >= 3) {
        if let Some(w) = newest().find(|&w| class(w).split('\0').any(|c| plain_name(c) == entry)) {
            return Some(w);
        }
    }
    let want = plain_name(&n.app);
    if want.len() < 2 {
        return None;
    }
    let names = |part: &str| {
        let part = plain_name(part);
        part == want || part.len() >= 3 && (part.contains(&want) || want.contains(&part))
    };
    newest()
        .find(|&w| class(w).split('\0').any(names))
        .or_else(|| {
            newest().find(|&w| want.len() >= 3 && plain_name(&text(w, title, utf8)).contains(&want))
        })
}

/// The X server's time now, for asking GNOME to bring an app up after a
/// click. It's later than any input the server has seen, so GNOME takes
/// the ask as the person's own. The click's time doesn't do: GNOME has seen
/// later input (the button coming up) and only marks the window as wanting
/// attention ("Discord is ready"). Without a time, GNOME refuses too. Read
/// on a connection of its own: waiting for the reply there leaves the
/// island's events where they are.
pub(super) fn server_time() -> Result<u32> {
    let (c, screen) = RustConnection::connect(None)?;
    let root = c.setup().roots[screen].root;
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
    loop {
        if let Event::PropertyNotify(e) = c.wait_for_event()? {
            if e.window == w {
                return Ok(e.time);
            }
        }
    }
}

/// Ask the window manager to bring `w` up, as a pager would, at `time`
/// (the server's, just read: see [`server_time`]).
fn activate_window(d: &Desktop, w: Window, time: u32) -> Result<()> {
    let ask = ClientMessageEvent::new(32, w, d.active, [2u32, time, 0, 0, 0]);
    d.c.send_event(
        false,
        d.root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        ask,
    )?;
    Ok(())
}

/// Open what a notification is about, as a click on it in GNOME's list
/// would: a GTK app's action, run by the app, and the app's window brought
/// up; an app that's closed is started. False when there's nothing to open
/// (a notification sent from a terminal).
pub(super) fn open_notice(d: &Desktop, n: &Notice, click: u32) -> Result<bool> {
    // The server's time now, not the click's: see `server_time`.
    let time = server_time().unwrap_or(click);
    let ran = notify::activate(n, None, time);
    let window = app_window(d, n);
    if let Some(w) = window {
        activate_window(d, w, time)?;
    }
    Ok(ran || window.is_some() || notify::launch(n, time))
}
