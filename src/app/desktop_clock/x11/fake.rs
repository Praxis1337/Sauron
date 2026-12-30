//! A pretend X server on a socket of its own, for tests of the real island: it
//! answers what the island asks, keeps the properties and places of its
//! windows, and can send it presses. `DISPLAY` names it while it lives, as
//! a TCP display on 127.0.0.1: given a socket's path, x11rb goes to
//! /tmp/.X11-unix/X0 instead, the real display.
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard},
};
use x11rb::{protocol::xproto::*, x11_utils::Serialize};

type Rect = (i32, i32, i32, i32);
pub(in crate::app::desktop_clock) const ROOT: u32 = 1;
const VISUAL: u32 = 33;

#[derive(Default)]
pub(in crate::app::desktop_clock) struct World {
    pub monitors: Vec<Rect>,
    atoms: Vec<String>,
    props: HashMap<(u32, u32), (u32, u8, Vec<u8>)>,
    pub places: HashMap<u32, Rect>,
    pub pointer: (i32, i32),
    /// Client messages sent to the root: window, first two numbers.
    pub asked: Vec<(u32, u32, u32)>,
    /// How far down each window takes clicks.
    pub tall: HashMap<u32, i32>,
    clients: Vec<Arc<Mutex<(TcpStream, u16)>>>,
    owner: HashMap<u32, usize>,
}

impl World {
    pub fn atom(&mut self, name: &str) -> u32 {
        if let Some(i) = self.atoms.iter().position(|a| a == name) {
            return 100 + i as u32;
        }
        self.atoms.push(name.into());
        99 + self.atoms.len() as u32
    }
    pub fn numbers(&mut self, w: u32, name: &str, kind: u32, v: &[u32]) {
        let prop = self.atom(name);
        let bytes = v.iter().flat_map(|n| n.to_le_bytes()).collect();
        self.props.insert((w, prop), (kind, 32, bytes));
    }
    pub fn window(&mut self, id: u32, class: &str, title: &str, at: Rect) {
        let utf8 = self.atom("UTF8_STRING");
        let name = self.atom("_NET_WM_NAME");
        let text = title.as_bytes().to_vec();
        self.props.insert((id, name), (utf8, 8, text));
        let (class_of, string) = (AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into());
        let class = class.as_bytes().to_vec();
        self.props.insert((id, class_of), (string, 8, class));
        self.places.insert(id, at);
    }
    pub fn states(&mut self, id: u32, states: &[&str]) {
        let v: Vec<u32> = states.iter().map(|s| self.atom(s)).collect();
        self.numbers(id, "_NET_WM_STATE", AtomEnum::ATOM.into(), &v);
    }
    pub fn stack(&mut self, ids: &[u32], active: u32) {
        for list in ["_NET_CLIENT_LIST", "_NET_CLIENT_LIST_STACKING"] {
            self.numbers(ROOT, list, AtomEnum::WINDOW.into(), ids);
        }
        self.numbers(
            ROOT,
            "_NET_ACTIVE_WINDOW",
            AtomEnum::WINDOW.into(),
            &[active],
        );
    }
    /// The window of that name the island made last, and where it is.
    pub fn named(&self, name: &str) -> Option<(u32, Rect)> {
        let prop = (u32::from(AtomEnum::WM_NAME), name.as_bytes());
        let mut found: Vec<u32> = self
            .props
            .iter()
            .filter(|((_, p), (_, _, v))| *p == prop.0 && v == prop.1)
            .map(|((w, _), _)| *w)
            .collect();
        found.sort_unstable();
        let id = *found.last()?;
        Some((id, *self.places.get(&id)?))
    }
}

pub(in crate::app::desktop_clock) struct FakeX {
    pub world: Arc<Mutex<World>>,
    _turn: MutexGuard<'static, ()>,
}

static TURN: Mutex<()> = Mutex::new(());

impl Drop for FakeX {
    fn drop(&mut self) {
        std::env::remove_var("DISPLAY");
    }
}

impl FakeX {
    pub fn start() -> Self {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (number, listener) = (3000u16..3400)
            .find_map(|n| Some((n, TcpListener::bind(("127.0.0.1", 6000 + n)).ok()?)))
            .unwrap();
        std::env::set_var("DISPLAY", format!("127.0.0.1:{number}"));
        std::env::remove_var("XAUTHORITY");
        // Never the owner's session bus.
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus");
        let world = Arc::new(Mutex::new(World {
            monitors: vec![(0, 0, 1920, 1080)],
            ..Default::default()
        }));
        let shared = world.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else { return };
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = talk(client, &shared);
                });
            }
        });
        Self { world, _turn: turn }
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    /// Send an event to every client (X's own, not a client's message).
    pub fn event(&self, to: Option<u32>, sent: impl AsRef<[u8]>) {
        let mut bytes = [0u8; 32];
        bytes[..sent.as_ref().len()].copy_from_slice(sent.as_ref());
        let w = self.world();
        let only = to.and_then(|id| w.owner.get(&id).copied());
        for (i, c) in w.clients.iter().enumerate() {
            if only.is_some_and(|o| o != i) {
                continue;
            }
            let mut c = c.lock().unwrap();
            let seq = c.1.to_le_bytes();
            bytes[2..4].copy_from_slice(&seq);
            let _ = c.0.write_all(&bytes);
        }
    }

    /// The left button goes down on `window`, at a place on the screen,
    /// and up again.
    pub fn click(&self, window: u32, (x, y): (i32, i32)) {
        self.world().pointer = (x, y);
        let at = self.world().places[&window];
        let press = ButtonPressEvent {
            response_type: BUTTON_PRESS_EVENT,
            detail: 1,
            sequence: 0,
            time: 1,
            root: ROOT,
            event: window,
            child: 0,
            root_x: x as i16,
            root_y: y as i16,
            event_x: (x - at.0) as i16,
            event_y: (y - at.1) as i16,
            state: KeyButMask::default(),
            same_screen: true,
        };
        self.event(Some(window), press.serialize());
        let up = ButtonPressEvent {
            response_type: BUTTON_RELEASE_EVENT,
            ..press
        };
        self.event(Some(window), up.serialize());
    }

    /// A property of the root changed.
    pub fn root_changed(&self, name: &str) {
        let atom = self.world().atom(name);
        let e = PropertyNotifyEvent {
            response_type: PROPERTY_NOTIFY_EVENT,
            sequence: 0,
            window: ROOT,
            atom,
            time: 2,
            state: Property::NEW_VALUE,
        };
        self.event(None, e.serialize());
    }

    /// The monitors change, and RandR says so.
    pub fn monitors(&self, to: Vec<Rect>) {
        self.world().monitors = to;
        // RRNotify (its first event + 1), a CRTC change.
        let mut e = [0u8; 32];
        e[0] = RANDR_EVENT + 1;
        self.event(None, e);
    }
}

const RANDR_EVENT: u8 = 89;

fn read<const N: usize>(from: &mut TcpStream) -> std::io::Result<[u8; N]> {
    let mut b = [0; N];
    from.read_exact(&mut b)?;
    Ok(b)
}

fn talk(mut from: TcpStream, shared: &Mutex<World>) -> std::io::Result<()> {
    from.set_nodelay(true)?;
    // The connection's setup.
    let hello = read::<12>(&mut from)?;
    let pad = |n: usize| n.div_ceil(4) * 4;
    let len = |i: usize| usize::from(u16::from_le_bytes([hello[i], hello[i + 1]]));
    let mut auth = vec![0; pad(len(6)) + pad(len(8))];
    from.read_exact(&mut auth)?;
    let mut setup = Setup {
        status: 1,
        protocol_major_version: 11,
        resource_id_base: 0x0020_0000 * (shared.lock().unwrap().clients.len() as u32 + 1),
        resource_id_mask: 0x001f_ffff,
        maximum_request_length: u16::MAX,
        roots: vec![Screen {
            root: ROOT,
            width_in_pixels: 1920,
            height_in_pixels: 1080,
            root_depth: 24,
            allowed_depths: vec![Depth {
                depth: 32,
                visuals: vec![Visualtype {
                    visual_id: VISUAL,
                    class: VisualClass::TRUE_COLOR,
                    bits_per_rgb_value: 8,
                    colormap_entries: 256,
                    red_mask: 0xff0000,
                    green_mask: 0xff00,
                    blue_mask: 0xff,
                }],
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    setup.length = ((setup.serialize().len() - 8) / 4) as u16;
    from.write_all(&setup.serialize())?;
    let me = Arc::new(Mutex::new((from.try_clone()?, 0u16)));
    let number = {
        let mut w = shared.lock().unwrap();
        w.clients.push(me.clone());
        w.clients.len() - 1
    };
    loop {
        let head = read::<4>(&mut from)?;
        let len = usize::from(u16::from_le_bytes([head[2], head[3]])) * 4;
        let mut q = vec![0; len.max(4)];
        q[..4].copy_from_slice(&head);
        from.read_exact(&mut q[4..])?;
        let answer = {
            let mut w = shared.lock().unwrap();
            serve(&mut w, number, &q)
        };
        let mut me = me.lock().unwrap();
        me.1 = me.1.wrapping_add(1);
        if let Some(mut a) = answer {
            let seq = me.1.to_le_bytes();
            a[2..4].copy_from_slice(&seq);
            me.0.write_all(&a)?;
        }
    }
}

/// A reply: its second byte, its 24 fixed bytes, what follows.
fn reply(second: u8, fixed: &[&[u8]], more: &[u8]) -> Option<Vec<u8>> {
    let mut a = vec![1, second, 0, 0];
    let mut more = more.to_vec();
    more.resize(more.len().div_ceil(4) * 4, 0);
    a.extend(((more.len() / 4) as u32).to_le_bytes());
    for f in fixed {
        a.extend_from_slice(f);
    }
    assert!(a.len() <= 32);
    a.resize(32, 0);
    a.extend(more);
    Some(a)
}

fn error(code: u8, op: u8) -> Option<Vec<u8>> {
    let mut a = vec![0; 32];
    a[1] = code;
    a[10] = op;
    Some(a)
}

fn serve(w: &mut World, client: usize, q: &[u8]) -> Option<Vec<u8>> {
    let u32at = |i: usize| u32::from_le_bytes(q[i..i + 4].try_into().unwrap());
    let u16at = |i: usize| u16::from_le_bytes(q[i..i + 2].try_into().unwrap());
    let i32at = |i: usize| i32::from(u16at(i) as i16);
    let word = |n: u32| n.to_le_bytes();
    let half = |n: i32| (n as i16).to_le_bytes();
    match q[0] {
        1 => {
            let (id, at) = (u32at(4), (i32at(12), i32at(14), i32at(16), i32at(18)));
            w.places.insert(id, at);
            w.owner.insert(id, client);
            None
        }
        3 => {
            let mut a = reply(0, &[&word(VISUAL), &[1, 0]], &[0; 12]);
            a.as_mut().unwrap()[26] = 2;
            a
        }
        12 => {
            let (id, mask) = (u32at(4), u16at(8));
            let mut i = 12;
            for bit in 0..7 {
                if mask & 1 << bit != 0 {
                    let v = u32at(i) as i32;
                    i += 4;
                    let at = w.places.entry(id).or_default();
                    match bit {
                        0 => at.0 = v,
                        1 => at.1 = v,
                        2 => at.2 = v,
                        3 => at.3 = v,
                        _ => {}
                    }
                }
            }
            None
        }
        14 => {
            let Some(&(x, y, wide, tall)) = w.places.get(&u32at(4)) else {
                return error(9, q[0]);
            };
            let (x, y, wide, tall) = (half(x), half(y), half(wide), half(tall));
            reply(32, &[&word(ROOT), &x, &y, &wide, &tall], &[])
        }
        15 => reply(0, &[&word(ROOT)], &[]),
        16 => {
            let n = usize::from(u16at(4));
            let name = String::from_utf8_lossy(&q[8..8 + n]).into_owned();
            let atom = w.atom(&name);
            reply(0, &[&word(atom)], &[])
        }
        18 => {
            let (id, prop, kind, format) = (u32at(4), u32at(8), u32at(12), q[16]);
            let n = u32at(20) as usize * usize::from(format / 8);
            let value = q[24..24 + n].to_vec();
            w.props.insert((id, prop), (kind, format, value));
            None
        }
        20 => {
            let (id, prop, kind) = (u32at(4), u32at(8), u32at(12));
            let Some((is, format, value)) = w.props.get(&(id, prop)) else {
                return reply(0, &[], &[]);
            };
            if kind != 0 && kind != *is {
                return reply(*format, &[&word(*is), &word(value.len() as u32)], &[]);
            }
            let most = (u32at(20) as usize).saturating_mul(4).min(value.len());
            let left = (value.len() - most) as u32;
            let n = (most / usize::from(format / 8)) as u32;
            reply(
                *format,
                &[&word(*is), &word(left), &word(n)],
                &value[..most],
            )
        }
        // The compositor is there.
        23 => reply(0, &[&word(99)], &[]),
        25 => {
            let e = &q[12..44];
            let n = |i: usize| u32::from_le_bytes(e[i..i + 4].try_into().unwrap());
            if e[0] & 0x7f == 33 {
                w.asked.push((n(4), n(12), n(16)));
            }
            None
        }
        38 => {
            let (x, y) = w.pointer;
            let (x, y) = (half(x), half(y));
            reply(1, &[&word(ROOT), &word(0), &x, &y, &x, &y], &[])
        }
        40 => {
            let at = w.places.get(&u32at(4)).copied().unwrap_or_default();
            let (x, y) = (half(at.0 + i32at(12)), half(at.1 + i32at(14)));
            reply(1, &[&word(0), &x, &y], &[])
        }
        43 => reply(0, &[&word(1)], &[]),
        73 => error(8, q[0]),
        98 => {
            let n = usize::from(u16at(4));
            let found: [u8; 4] = match &q[8..8 + n] {
                b"SHAPE" => [1, 130, 64, 0],
                b"RANDR" => [1, 131, RANDR_EVENT, 147],
                b"MIT-SCREEN-SAVER" => [1, 132, 92, 0],
                b"DAMAGE" => [1, 133, 91, 152],
                b"Composite" => [1, 134, 0, 142],
                b"XFIXES" => [1, 135, 87, 140],
                _ => [0; 4],
            };
            reply(0, &[&found], &[])
        }
        130 if q[1] == 1 && q[5] == 2 => {
            let rects = q[16..].as_chunks::<8>().0.iter();
            let down = |r: &[u8; 8]| {
                i32::from(i16::from_le_bytes([r[2], r[3]]))
                    + i32::from(u16::from_le_bytes([r[6], r[7]]))
            };
            let most = rects.map(down).max().unwrap_or(0);
            w.tall.insert(u32at(8), most);
            None
        }
        130 if q[1] == 0 => reply(0, &[&half(1), &half(1)], &[]),
        131 if q[1] == 42 => {
            let mut more = Vec::new();
            for (i, &(x, y, wide, tall)) in w.monitors.iter().enumerate() {
                more.extend(word(70 + i as u32));
                more.extend([u8::from(i == 0), 1, 0, 0]);
                for v in [x, y, wide, tall] {
                    more.extend(half(v));
                }
                more.extend([0; 8]);
            }
            let n = w.monitors.len() as u32;
            reply(0, &[&word(0), &word(n), &word(0)], &more)
        }
        132 if q[1] == 1 => reply(0, &[&word(0), &word(0), &word(0), &word(0)], &[]),
        133..=135 if q[1] == 0 => reply(0, &[&word(1), &word(4)], &[]),
        _ => None,
    }
}
