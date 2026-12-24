use super::{is_own_card, program, Event, Shot, Throttle};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        record::{self, ConnectionExt as _},
        res::{self, ConnectionExt as _},
    },
    rust_connection::RustConnection,
};

pub(super) const GET_IMAGE: u8 = 73;
/// `CopyArea` and `CopyPlane` in the core protocol.
pub(super) const COPY_AREA: u8 = 62;
pub(super) const COPY_PLANE: u8 = 63;
/// `ShmGetImage` in MIT-SHM.
pub(super) const SHM_GET_IMAGE: u8 = 4;
/// `NameWindowPixmap` in Composite.
pub(super) const NAME_WINDOW_PIXMAP: u8 = 6;
/// `CreatePicture` in RENDER.
pub(super) const CREATE_PICTURE: u8 = 4;
/// RECORD categories.
const FROM_CLIENT: u8 = 1;
const CLIENT_DIED: u8 = 3;
const END_OF_DATA: u8 = 5;

/// A request for a drawable's contents: which drawable, and how much of it
/// (0 by 0 when the request doesn't say).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    pub drawable: u32,
    pub width: u16,
    pub height: u16,
}

/// The extensions' request numbers on this X server, where it has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Majors {
    pub shm: Option<u8>,
    pub composite: Option<u8>,
    pub render: Option<u8>,
}

/// Whether reading `drawable` reads pixels its reader didn't make: the root
/// window (made by the server) or a window or pixmap of another client. The
/// part of an ID outside `mask` is the base of the client that created it.
pub fn foreign(drawable: u32, reader_base: u32, mask: u32) -> bool {
    drawable & !mask != reader_base
}

/// Find requests that read a drawable's contents in RECORD data, which holds
/// one or more whole client requests in the client's byte order.
pub fn image_reads(mut data: &[u8], swapped: bool, majors: Majors) -> Vec<Read> {
    let u16_at = |b: &[u8], i: usize| {
        let v = [b[i], b[i + 1]];
        if swapped == cfg!(target_endian = "little") {
            u16::from_be_bytes(v)
        } else {
            u16::from_le_bytes(v)
        }
    };
    let u32_at = |b: &[u8], i: usize| {
        let v = [b[i], b[i + 1], b[i + 2], b[i + 3]];
        if swapped == cfg!(target_endian = "little") {
            u32::from_be_bytes(v)
        } else {
            u32::from_le_bytes(v)
        }
    };
    let mut found = Vec::new();
    while data.len() >= 4 {
        // Length in 4-byte units; 0 means BIG-REQUESTS, with the real length next.
        let (len, body) = match u16_at(data, 2) as usize {
            0 if data.len() >= 8 => (u32_at(data, 4) as usize * 4, 4),
            0 => break,
            n => (n * 4, 0),
        };
        if len < 4 || len > data.len() {
            break;
        }
        let request = &data[..len];
        let (opcode, minor) = (Some(request[0]), request[1]);
        // (where the drawable is, where its width and height are, the
        // smallest valid request)
        let layout = if opcode == Some(GET_IMAGE) || opcode == majors.shm && minor == SHM_GET_IMAGE
        {
            Some((4, Some(12), 16))
        } else if opcode == Some(COPY_AREA) || opcode == Some(COPY_PLANE) {
            Some((4, Some(24), 28))
        } else if opcode == majors.composite && minor == NAME_WINDOW_PIXMAP {
            Some((4, None, 12))
        } else if opcode == majors.render && minor == CREATE_PICTURE {
            Some((8, None, 20))
        } else {
            None
        };
        if let Some((at, size, min)) = layout {
            if request.len() >= body + min {
                let (width, height) = size.map_or((0, 0), |w| {
                    (u16_at(request, body + w), u16_at(request, body + w + 2))
                });
                found.push(Read {
                    drawable: u32_at(request, body + at),
                    width,
                    height,
                });
            }
        }
        data = &data[len..];
    }
    found
}

/// Decides which reads deserve an alert: one per capture, not one per frame.
/// The process behind an X client, from X-Resource.
fn client_pid(conn: &RustConnection, xid_base: u32) -> Option<u32> {
    let reply = conn
        .res_query_client_ids(&[res::ClientIdSpec {
            client: xid_base,
            mask: res::ClientIdMask::LOCAL_CLIENT_PID,
        }])
        .ok()?
        .reply()
        .ok()?;
    reply.ids.first()?.value.first().copied()
}

/// Window managers and compositors whose reads are skipped, by program name.
const KNOWN_COMPOSITORS: &[&str] = &[
    "gnome-shell",
    "mutter",
    "kwin_x11",
    "kwin",
    "xfwm4",
    "picom",
    "compton",
    "marco",
    "muffin",
    "cinnamon",
    "budgie-wm",
    "compiz",
    "metacity",
    "xcompmgr",
    "enlightenment",
];

/// Whether a program path is a real, installed compositor: a known name, in
/// a system folder a normal user can't write to. Any X client can take the
/// compositor selection, so owning it alone proves nothing.
pub(super) fn is_trusted_compositor_exe(exe: &std::path::Path) -> bool {
    let in_system_dir = [
        "/usr/bin/",
        "/usr/sbin/",
        "/bin/",
        "/sbin/",
        "/usr/libexec/",
        "/usr/lib/",
    ]
    .iter()
    .any(|dir| exe.starts_with(dir));
    let known = exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| KNOWN_COMPOSITORS.contains(&n));
    in_system_dir && known
}

fn trusted_compositor_pid(pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    // After a system update the running copy shows as "(deleted)"; the
    // installed file at the same path is what we check then.
    let exe = match exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => std::path::PathBuf::from(s),
        None => exe,
    };
    // Owned by root, so a user can't have swapped it for their own binary.
    let root_owned = std::fs::metadata(&exe).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0);
    root_owned && is_trusted_compositor_exe(&exe)
}

/// The desktop compositor's client base, looked up again every few seconds
/// in case it restarts. It owns the `_NET_WM_CM_S<screen>` selection, and
/// only counts when that owner is a known compositor program.
#[derive(Default)]
struct Compositor {
    base: Option<u32>,
    checked: Option<Instant>,
}

impl Compositor {
    fn base(&mut self, conn: &RustConnection, selection: &str, mask: u32) -> Option<u32> {
        use x11rb::protocol::xproto::ConnectionExt as _;
        if self
            .checked
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            self.checked = Some(Instant::now());
            self.base = (|| {
                let atom = conn
                    .intern_atom(true, selection.as_bytes())
                    .ok()?
                    .reply()
                    .ok()?
                    .atom;
                let owner = conn.get_selection_owner(atom).ok()?.reply().ok()?.owner;
                let base = (atom != 0 && owner != 0).then_some(owner & !mask)?;
                let pid = client_pid(conn, base)?;
                trusted_compositor_pid(pid).then_some(base)
            })();
        }
        self.base
    }
}

/// Stops the watcher when dropped.
pub struct Watcher {
    control: Arc<RustConnection>,
    context: u32,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Ends the recording, which ends the watching thread.
        let _ = self.control.record_disable_context(self.context);
        let _ = self.control.record_free_context(self.context);
        let _ = self.control.flush();
    }
}

/// Start watching for screenshots. `send` receives events from a background
/// thread until the returned [`Watcher`] is dropped.
pub fn watch(send: impl Fn(Event) + Send + 'static) -> Result<Watcher, String> {
    let unavailable = |why: &str| format!("Screenshot alerts can't run here: {why}.");
    let (control, screen) = RustConnection::connect(None)
        .map_err(|_| unavailable("no X display (Wayland sessions aren't supported yet)"))?;
    let (data, _) = RustConnection::connect(None).map_err(|_| unavailable("no X display"))?;
    for name in [record::X11_EXTENSION_NAME, res::X11_EXTENSION_NAME] {
        if control.extension_information(name).ok().flatten().is_none() {
            return Err(unavailable(&format!(
                "the X server has no {name} extension"
            )));
        }
    }
    let major = |name: &'static str| {
        control
            .extension_information(name)
            .ok()
            .flatten()
            .map(|e| e.major_opcode)
    };
    let majors = Majors {
        shm: major(x11rb::protocol::shm::X11_EXTENSION_NAME),
        composite: major("Composite"),
        render: major("RENDER"),
    };
    let mask = control.setup().resource_id_mask;
    let none8 = record::Range8 { first: 0, last: 0 };
    let none_ext = record::ExtRange {
        major: none8,
        minor: record::Range16 { first: 0, last: 0 },
    };
    let range = |first: u8, last: u8, ext: Option<(u8, u8)>| record::Range {
        core_requests: record::Range8 { first, last },
        core_replies: none8,
        ext_requests: ext.map_or(none_ext, |(major, minor)| record::ExtRange {
            major: record::Range8 {
                first: major,
                last: major,
            },
            minor: record::Range16 {
                first: u16::from(minor),
                last: u16::from(minor),
            },
        }),
        ext_replies: none_ext,
        delivered_events: none8,
        device_events: none8,
        errors: none8,
        client_started: false,
        client_died: false,
    };
    let mut ranges = vec![
        range(GET_IMAGE, GET_IMAGE, None),
        range(COPY_AREA, COPY_PLANE, None),
    ];
    ranges[0].client_died = true;
    for (major, minor) in [
        (majors.shm, SHM_GET_IMAGE),
        (majors.composite, NAME_WINDOW_PIXMAP),
        (majors.render, CREATE_PICTURE),
    ] {
        if let Some(major) = major {
            ranges.push(range(0, 0, Some((major, minor))));
        }
    }
    let context = control.generate_id().map_err(|e| e.to_string())?;
    control
        .record_create_context(context, 0, &[record::CS::ALL_CLIENTS.into()], &ranges)
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| unavailable(&format!("RECORD refused ({e})")))?;
    let control = Arc::new(control);
    let lookup = Arc::clone(&control);
    let own_pid = std::process::id();
    let compositor_selection = format!("_NET_WM_CM_S{screen}");
    std::thread::Builder::new()
        .name("sauron-shots".into())
        .spawn(move || {
            let replies = match data.record_enable_context(context) {
                Ok(replies) => replies,
                Err(e) => {
                    send(Event::Unavailable(format!(
                        "Screenshot alerts stopped: {e}"
                    )));
                    return;
                }
            };
            send(Event::Watching);
            let mut throttle = Throttle::default();
            let mut compositor = Compositor::default();
            for reply in replies {
                let Ok(reply) = reply else { break };
                match reply.category {
                    END_OF_DATA => break,
                    CLIENT_DIED => {
                        throttle.forget(reply.xid_base);
                        continue;
                    }
                    FROM_CLIENT => (),
                    _ => continue,
                }
                // The compositor draws every window, so it reads them all:
                // its requests (most of the traffic) are skipped unread.
                if compositor.base(&lookup, &compositor_selection, mask) == Some(reply.xid_base) {
                    continue;
                }
                let screen_reads = image_reads(&reply.data, reply.client_swapped, majors)
                    .into_iter()
                    .filter(|r| foreign(r.drawable, reply.xid_base, mask));
                for read in screen_reads {
                    if !throttle.fresh(reply.xid_base, Instant::now()) {
                        continue;
                    }
                    let pid = client_pid(&lookup, reply.xid_base);
                    if pid.is_some_and(|pid| pid == own_pid || is_own_card(pid)) {
                        continue;
                    }
                    let (program, uid) = match pid {
                        Some(pid) => program(pid),
                        None => ("A program on another computer".into(), None),
                    };
                    send(Event::Shot(Shot {
                        pid,
                        uid,
                        program,
                        width: read.width,
                        height: read.height,
                    }));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Watcher { control, context })
}
