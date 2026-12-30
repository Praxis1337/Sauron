//! The dimming, through the screen's colour tables (RandR gamma).
//!
//! They dim everything, GNOME's own menus, overview and app list too, to the
//! very same colours as a see-through window would. What was in them (Night
//! Light's colours, say) is kept under the dimming and put back exactly.
//!
//! The X server keeps these tables when a program ends. So what each table
//! of ours stands for is written down on the X server first (a property of
//! the root window, which lasts as long as the tables do), and a small helper
//! (`sauron --eye-guard`) puts it back should Sauron crash or be killed.
//! Were the helper killed too, Sauron does it as it next starts. The same
//! goes for a game that kept a dimmed table as it started, and sets it again
//! as it ends: wherever a table of ours shows up when it shouldn't, what it
//! stands for is put back. Without the helper nothing is dimmed this way:
//! [`super::overlay`] uses its window.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::cookie::{Cookie, VoidCookie};
use x11rb::protocol::randr::{ConnectionExt as _, GetCrtcGammaReply};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// The argument that starts the helper.
pub const GUARD_FLAG: &str = "--eye-guard";
/// How long the helper may take to say it's ready.
const READY: Duration = Duration::from_secs(1);
/// It couldn't be started, or was late: how long until the next try, and how
/// many are made.
const RETRY: Duration = Duration::from_secs(60);
const TRIES: u32 = 5;
/// The most values a table has: 65536 for each colour.
const LONGEST: usize = 3 * 65536;
/// The root window's property saying what to put back.
const NOTE: &[u8] = b"_SAURON_EYE_COMFORT";
/// A table that's set but stays as it was this many times: it doesn't work.
const IGNORED: u32 = 2;
/// The most tables remembered for one screen: those it had before, and ours
/// for each. Fewer if the tables are very long.
const ORIGINS: usize = 32;
const OURS: usize = 256;
/// The most of the note that's read, in units of 4 bytes.
const NOTE_MAX: u32 = 4 << 20;

/// A screen's table: all its reds, then its greens, then its blues.
type Table = Vec<u16>;

/// `before` seen through the dimming window's colour (premultiplied ARGB):
/// what the screen would show were the window still there.
fn coat(before: &[u16], argb: u32) -> Table {
    let part = |shift: u32| f64::from((argb >> shift) & 0xff) / 255.;
    let through = 1. - part(24);
    let size = before.len() / 3;
    let mut after = Vec::with_capacity(before.len());
    for (color, shift) in before.chunks_exact(size.max(1)).zip([16, 8, 0]) {
        let last = (size - 1) as f64;
        for i in 0..size {
            let share = if size > 1 { i as f64 / last } else { 1. };
            let at = (share * through + part(shift)).clamp(0., 1.) * last;
            let (low, high) = (at.floor() as usize, at.ceil() as usize);
            let (a, b) = (f64::from(color[low]), f64::from(color[high]));
            after.push((a + (b - a) * at.fract()).round() as u16);
        }
    }
    after
}

/// `argb`, no darker than a screen that shows `before` may get.
fn bright_enough(before: &[u16], argb: u32) -> u32 {
    let size = before.len() / 3;
    let white = [1, 2, 3].map(|n| f64::from(before[n * size - 1]) / 65535.);
    super::bright_enough(white, argb)
}

/// The table of a screen, or none if it has none to change.
fn read(conn: &RustConnection, crtc: u32) -> Option<Table> {
    let gamma = conn.randr_get_crtc_gamma(crtc).ok()?.reply().ok()?;
    let table = [gamma.red, gamma.green, gamma.blue].concat();
    (!table.is_empty() && table.len() % 3 == 0).then_some(table)
}

/// Whether the X server took it.
fn write(conn: &RustConnection, crtc: u32, table: &[u16]) -> bool {
    let size = table.len() / 3;
    conn.randr_set_crtc_gamma(
        crtc,
        &table[..size],
        &table[size..2 * size],
        &table[2 * size..],
    )
    .ok()
    .is_some_and(|c| c.check().is_ok())
}

/// The screens that are on.
fn screens(conn: &RustConnection, root: u32) -> Option<Vec<u32>> {
    conn.randr_query_version(1, 3).ok()?.reply().ok()?;
    let all = conn
        .randr_get_screen_resources_current(root)
        .ok()?
        .reply()
        .ok()?;
    let on = |crtc: &u32| {
        conn.randr_get_crtc_info(*crtc, all.config_timestamp)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|info| info.mode != 0)
    };
    Some(all.crtcs.iter().copied().filter(on).collect())
}

/// A screen, and what dimming it takes. That's worked out before it's needed,
/// so nothing has to be asked first when it has to be quick.
struct Screen {
    crtc: u32,
    /// The colour it's to be dimmed with, no darker than it may get.
    argb: u32,
    before: Table,
    /// What dims it.
    asked: Table,
    /// The colour it's dimmed with now, if it is, and what the X server says
    /// it has for it: some screens keep fewer steps than they're given.
    shown: Option<(u32, Table)>,
}

impl Screen {
    fn new(crtc: u32, argb: u32, before: Table) -> Self {
        let argb = bright_enough(&before, argb);
        Self {
            crtc,
            argb,
            asked: coat(&before, argb),
            before,
            shown: None,
        }
    }

    fn level(&mut self, argb: u32) {
        self.argb = bright_enough(&self.before, argb);
        self.asked = coat(&self.before, self.argb);
    }

    /// What its table is, unless something else changed it.
    fn expected(&self) -> &Table {
        self.shown.as_ref().map_or(&self.before, |(_, ours)| ours)
    }

    /// `asked` was just set, over `was`. The X server does nothing else while
    /// it sets a table, so others may be waiting to set theirs: right before
    /// ours, or right after.
    fn took(&mut self, conn: &RustConnection, was: &Table) -> Took {
        if was != self.expected() {
            // Theirs is put back, to start from.
            write(conn, self.crtc, was);
            self.shown = None;
            return Took::Moved;
        }
        let now = read(conn, self.crtc).unwrap_or_else(|| self.asked.clone());
        if now != self.asked && now == *was {
            return Took::Nothing;
        }
        if !alike(&now, &self.asked) {
            self.shown = None;
            return Took::Moved;
        }
        self.shown = Some((self.argb, now));
        Took::Ours
    }
}

/// How a screen took its table.
enum Took {
    /// Rounded, if it keeps fewer steps.
    Ours,
    /// Something else changed it meanwhile, and that stays.
    Moved,
    /// It's as it was.
    Nothing,
}

/// How dimming the screens went.
enum Set {
    Done,
    /// Something else changed one meanwhile.
    Moved,
    /// It doesn't work here.
    Failed,
}

/// Whether `a` is `b` but for the rounding of a screen that keeps fewer steps
/// (256 at the least).
fn alike(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 257)
}

/// What a screen had, and every table of ours that stands for it.
struct Origin {
    crtc: u32,
    before: Table,
    /// Their marks, the last used last.
    ours: Vec<u64>,
    /// Whether one was ever set, not only worked out.
    used: bool,
}

/// A table's mark (FNV-1a), the same in every version of Sauron.
fn mark(table: &[u16]) -> u64 {
    table.iter().fold(0xcbf2_9ce4_8422_2325, |mark, v| {
        (mark ^ u64::from(*v)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What `now` stands for, if it's one of ours.
fn stands_for<'a>(origins: &'a [Origin], crtc: u32, now: &[u16]) -> Option<&'a Table> {
    let mark = mark(now);
    let mut newest = origins.iter().rev();
    let origin = newest.find(|o| o.crtc == crtc && o.ours.contains(&mark))?;
    Some(&origin.before)
}

/// Remember that `ours` stands for `before`. False if that was known.
fn remember(origins: &mut Vec<Origin>, crtc: u32, before: &Table, ours: &[u16]) -> bool {
    // A screen that's too dark to dim: there's nothing to put back.
    if before == ours {
        return false;
    }
    let mark = mark(ours);
    let known = origins
        .iter()
        .position(|o| o.crtc == crtc && o.before == *before);
    let mut origin = match known {
        Some(i) => origins.remove(i),
        None => Origin {
            crtc,
            before: before.clone(),
            ours: Vec::new(),
            used: false,
        },
    };
    let before_it = origin.ours.len();
    origin.ours.retain(|m| *m != mark);
    let new = origin.ours.len() == before_it;
    origin.ours.push(mark);
    let extra = origin.ours.len().saturating_sub(OURS);
    origin.ours.drain(..extra);
    // Night Light's steps, never dimmed this way, don't push out the others.
    origins.retain(|o| o.crtc != crtc || o.used);
    let most = (8 * LONGEST / before.len().max(1)).min(ORIGINS);
    let mut extra = (origins.iter().filter(|o| o.crtc == crtc).count() + 1).saturating_sub(most);
    origins.retain(|o| {
        let goes = o.crtc == crtc && extra > 0;
        extra -= usize::from(goes);
        !goes
    });
    origins.push(origin);
    new
}

/// The dimming, and the helper.
pub(super) struct Gamma {
    screens: Vec<Screen>,
    guard: Option<Guard>,
    /// Every screen that's on can be dimmed this way.
    usable: bool,
    /// How many times in a row a screen stayed as it was.
    ignored: u32,
    origins: Vec<Origin>,
    /// The note says so, in this Sauron's name.
    noted: bool,
    /// It doesn't work here: not tried again until the dimming is turned off
    /// and on.
    gave_up: bool,
    /// How many times the helper didn't start, and when it's tried again.
    late: u32,
    retry: Option<Instant>,
}

impl Gamma {
    /// As Sauron starts, with what the last one remembered.
    pub(super) fn start() -> Self {
        Self::new(put_back_left_over())
    }

    fn new(origins: Vec<Origin>) -> Self {
        Self {
            screens: Vec::new(),
            guard: None,
            usable: false,
            ignored: 0,
            origins,
            noted: false,
            // There the tables can be set, but change nothing.
            gave_up: crate::desktop::on_wayland(),
            late: 0,
            retry: None,
        }
    }

    /// For when it's turned on again.
    pub(super) fn off(self) -> Self {
        Self::new(self.origins)
    }

    /// Whether a table of ours may still show up.
    pub(super) fn may_return(&self) -> bool {
        !self.origins.is_empty()
    }

    pub(super) fn usable(&self) -> bool {
        self.usable
    }

    /// Bring every screen up to date: a new level, or a screen just plugged
    /// in. With `dim` they're dimmed; without it that's only worked out.
    /// True if something else (Night Light) changed a screen's colours since:
    /// then nothing is set, and the next call starts from the new ones.
    pub(super) fn refresh(
        &mut self,
        conn: &RustConnection,
        root: u32,
        argb: u32,
        dim: bool,
    ) -> bool {
        self.usable = false;
        if self.gave_up || self.retry.is_some_and(|at| Instant::now() < at) {
            self.mend(conn);
            return false;
        }
        if self.guard.as_mut().is_none_or(Guard::gone) {
            self.guard = Guard::start();
        }
        if !self.guard.as_mut().is_some_and(Guard::ready) {
            // The computer may only be busy, as it is right after login.
            self.stop(conn);
            self.late += 1;
            self.gave_up = self.late >= TRIES;
            self.retry = Some(Instant::now() + RETRY);
            return false;
        }
        self.late = 0;
        let Some(crtcs) = screens(conn, root) else {
            return false;
        };
        self.screens
            .retain(|s| s.shown.is_some() || crtcs.contains(&s.crtc));
        let mut usable = !crtcs.is_empty();
        let (mut moved, mut news) = (false, !self.noted);
        for crtc in crtcs {
            let Some(mut now) = read(conn, crtc) else {
                usable = false;
                continue;
            };
            let known = self.screens.iter().position(|s| s.crtc == crtc);
            match known.map(|i| &mut self.screens[i]) {
                Some(s) if *s.expected() == now => {
                    if s.argb == bright_enough(&s.before, argb) {
                        continue;
                    }
                    s.level(argb);
                }
                known => {
                    moved |= known.is_some();
                    if let Some(before) = stands_for(&self.origins, crtc, &now) {
                        write(conn, crtc, before);
                        now.clone_from(before);
                    }
                    let screen = Screen::new(crtc, argb, now);
                    match known {
                        Some(s) => *s = screen,
                        None => self.screens.push(screen),
                    }
                }
            }
            if let Some(s) = self.screens.iter().find(|s| s.crtc == crtc) {
                news |= remember(&mut self.origins, crtc, &s.before, &s.asked);
            }
        }
        if news {
            self.note(conn, root);
        }
        if dim && !moved {
            match self.set(conn, root) {
                Set::Done => (),
                Set::Moved => moved = true,
                Set::Failed => {
                    self.give_up(conn);
                    return false;
                }
            }
        }
        self.usable = usable;
        moved
    }

    /// Dim every screen that isn't yet, or not as it should be.
    fn set(&mut self, conn: &RustConnection, root: u32) -> Set {
        self.used();
        let how = self.set_each(conn);
        self.rounded(conn, root);
        how
    }

    fn set_each(&mut self, conn: &RustConnection) -> Set {
        for s in &mut self.screens {
            if s.shown.as_ref().is_some_and(|(argb, _)| *argb == s.argb) {
                continue;
            }
            let Some(was) = swap(conn, s.crtc, &s.asked).and_then(Swapped::done) else {
                return Set::Failed;
            };
            match s.took(conn, &was) {
                Took::Ours => (),
                Took::Moved => return Set::Moved,
                // Or something put the colours back just then: tried again.
                Took::Nothing if self.ignored < IGNORED => {
                    self.ignored += 1;
                    return Set::Moved;
                }
                Took::Nothing => return Set::Failed,
            }
        }
        self.ignored = 0;
        Set::Done
    }

    /// What was worked out is about to be set.
    fn used(&mut self) {
        for o in &mut self.origins {
            let now = |s: &Screen| s.crtc == o.crtc && s.before == o.before;
            o.used |= self.screens.iter().any(now);
        }
    }

    /// A screen that rounds has other tables than were set: they're ours too.
    fn rounded(&mut self, conn: &RustConnection, root: u32) {
        let mut news = false;
        for s in &self.screens {
            if let Some((_, ours)) = &s.shown {
                news |= remember(&mut self.origins, s.crtc, &s.before, ours);
            }
        }
        if news {
            self.note(conn, root);
        }
    }

    /// Dim at once with what was worked out, asking nothing first: GNOME's
    /// overview just hid the window. True if [`Gamma::refresh`] has to look
    /// again.
    pub(super) fn dim(&mut self, conn: &RustConnection, root: u32) -> bool {
        // Never without the helper.
        if self.guard.as_mut().is_none_or(Guard::gone) {
            return true;
        }
        self.used();
        let asked: Vec<_> = self
            .screens
            .iter()
            .map(|s| swap(conn, s.crtc, &s.asked))
            .collect();
        let _ = conn.flush();
        let mut again = false;
        for (s, was) in self.screens.iter_mut().zip(asked) {
            let Some(was) = was.and_then(Swapped::done) else {
                again = true;
                continue;
            };
            match s.took(conn, &was) {
                Took::Ours => (),
                Took::Moved | Took::Nothing => again = true,
            }
        }
        self.rounded(conn, root);
        again
    }

    /// Put back what was there, except where something else changed it since.
    pub(super) fn undo(&mut self, conn: &RustConnection) {
        let dimmed: Vec<_> = self
            .screens
            .iter_mut()
            .filter_map(|s| Some((s.crtc, &s.before, s.shown.take()?.1)))
            .collect();
        let asked: Vec<_> = dimmed
            .iter()
            .map(|(crtc, before, _)| swap(conn, *crtc, before))
            .collect();
        let _ = conn.flush();
        for ((crtc, before, ours), was) in dimmed.into_iter().zip(asked) {
            match was.and_then(Swapped::done) {
                Some(theirs) if theirs != ours && theirs != *before => {
                    write(conn, crtc, &theirs);
                }
                _ => (),
            }
        }
    }

    /// The colour for the window, which dims every screen: no darker than any
    /// of them may get.
    pub(super) fn for_window(&self, conn: &RustConnection, root: u32, argb: u32) -> u32 {
        let each = self.screens.iter().map(|s| bright_enough(&s.before, argb));
        let least = |a: u32, b: u32| if b >> 24 < a >> 24 { b } else { a };
        if let Some(argb) = each.reduce(least) {
            return argb;
        }
        // There the tables hold nothing real.
        if crate::desktop::on_wayland() {
            return argb;
        }
        // They aren't used: they're only looked at.
        let each = screens(conn, root).unwrap_or_default().into_iter();
        let tables = each.filter_map(|crtc| read(conn, crtc));
        let each = tables.map(|before| bright_enough(&before, argb));
        each.reduce(least).unwrap_or(argb)
    }

    pub(super) fn dimming(&self) -> bool {
        self.screens.iter().any(|s| s.shown.is_some())
    }

    /// While these tables dim nothing: undo one of ours that shows up.
    pub(super) fn mend(&self, conn: &RustConnection) {
        put_back(conn, &self.origins);
    }

    /// Put everything back and end the helper. The note stays: a game may
    /// still set a table of ours, even once Sauron is gone.
    pub(super) fn stop(&mut self, conn: &RustConnection) {
        self.undo(conn);
        self.screens.clear();
        // Whatever couldn't be, the helper tries as it ends.
        let _ = conn.sync();
        self.guard = None;
        self.usable = false;
    }

    fn give_up(&mut self, conn: &RustConnection) {
        self.stop(conn);
        self.gave_up = true;
    }

    /// Write down what every table of ours stands for. The X server does as
    /// it's asked in order, so it knows before anything changes.
    fn note(&mut self, conn: &RustConnection, root: u32) {
        if let Some(name) = note_atom(conn) {
            let (kind, note) = (AtomEnum::CARDINAL, write_note(&self.origins));
            let _ = conn.change_property8(PropMode::REPLACE, root, name, kind, &note);
            self.noted = true;
        }
    }
}

fn note_atom(conn: &RustConnection) -> Option<u32> {
    let atom = conn.intern_atom(false, NOTE).ok()?.reply().ok()?;
    Some(atom.atom)
}

/// A table being replaced, and the one that was there until then.
struct Swapped<'a> {
    was: Cookie<'a, RustConnection, GetCrtcGammaReply>,
    set: VoidCookie<'a, RustConnection>,
}

/// Replace a screen's table without waiting for anything first: asking what
/// it had travels with it, and is answered later.
fn swap<'a>(conn: &'a RustConnection, crtc: u32, table: &[u16]) -> Option<Swapped<'a>> {
    let size = table.len() / 3;
    let was = conn.randr_get_crtc_gamma(crtc).ok()?;
    let (red, green, blue) = (&table[..size], &table[size..2 * size], &table[2 * size..]);
    let set = conn.randr_set_crtc_gamma(crtc, red, green, blue).ok()?;
    Some(Swapped { was, set })
}

impl Swapped<'_> {
    /// What was there; none if it wasn't replaced.
    fn done(self) -> Option<Table> {
        let was = self.was.reply().ok()?;
        self.set.check().ok()?;
        Some([was.red, was.green, was.blue].concat())
    }
}

/// The note: the process it's from, then for each origin the screen, how many
/// values its table has, how many of ours stand for it, the table and our
/// marks.
fn write_note(origins: &[Origin]) -> Vec<u8> {
    let mut note = std::process::id().to_le_bytes().to_vec();
    for o in origins {
        for n in [o.crtc, o.before.len() as u32, o.ours.len() as u32] {
            note.extend(n.to_le_bytes());
        }
        note.extend(o.before.iter().flat_map(|v| v.to_le_bytes()));
        note.extend(o.ours.iter().flat_map(|v| v.to_le_bytes()));
    }
    note
}

/// What a note says, as far as it makes sense: who it's from, and what's
/// remembered.
fn read_note(note: &[u8]) -> Option<(u32, Vec<Origin>)> {
    let (from, mut note) = note.split_first_chunk()?;
    let mut origins = Vec::new();
    while let Some((head, rest)) = note.split_first_chunk::<12>() {
        let (numbers, _) = head.as_chunks();
        let [crtc, size, ours] = [0, 1, 2].map(|i| u32::from_le_bytes(numbers[i]));
        let (size, ours) = (size as usize, ours as usize);
        if size == 0 || size > LONGEST || ours > OURS || rest.len() < 2 * size + 8 * ours {
            break;
        }
        let (before, rest) = rest.split_at(2 * size);
        let (ours, rest) = rest.split_at(8 * ours);
        note = rest;
        let (before, ours) = (before.as_chunks().0, ours.as_chunks().0);
        origins.push(Origin {
            crtc,
            before: before.iter().map(|v| u16::from_le_bytes(*v)).collect(),
            ours: ours.iter().map(|v| u64::from_le_bytes(*v)).collect(),
            used: true,
        });
    }
    Some((u32::from_le_bytes(*from), origins))
}

/// Put back what every table of ours that shows stands for.
fn put_back(conn: &RustConnection, origins: &[Origin]) {
    let mut crtcs: Vec<_> = origins.iter().map(|o| o.crtc).collect();
    crtcs.sort_unstable();
    crtcs.dedup();
    for crtc in crtcs {
        let now = read(conn, crtc);
        if let Some(before) = now.and_then(|now| stands_for(origins, crtc, &now)) {
            write(conn, crtc, before);
        }
    }
}

/// Put back what a Sauron that's gone left dimmed, if the note is from the
/// one with process id `from`, or any. Gives what the note says.
fn put_back_after(conn: &RustConnection, root: u32, from: Option<u32>) -> Vec<Origin> {
    let Some(name) = note_atom(conn) else {
        return Vec::new();
    };
    // No one else changes anything meanwhile: the next Sauron may be
    // starting, and its own dimming must stay.
    let _ = conn.grab_server();
    let note = conn
        .get_property(false, root, name, AtomEnum::CARDINAL, 0, NOTE_MAX)
        .ok()
        .and_then(|c| c.reply().ok());
    let origins = match note.and_then(|n| read_note(&n.value)) {
        Some((its, origins)) if from.is_none_or(|from| from == its) => origins,
        _ => Vec::new(),
    };
    put_back(conn, &origins);
    let _ = conn.ungrab_server();
    let _ = conn.sync();
    origins
}

/// As Sauron starts: put back what the last one left dimmed, were it and its
/// helper both killed. Gives what it remembered.
fn put_back_left_over() -> Vec<Origin> {
    let Ok((conn, screen)) = RustConnection::connect(None) else {
        return Vec::new();
    };
    put_back_after(&conn, conn.setup().roots[screen].root, None)
}

/// The helper, from Sauron's side. Its input closing, however that happens,
/// is what makes it put the colours back and end.
struct Guard {
    child: Child,
    input: Option<ChildStdin>,
    /// Until it said it's ready.
    waiting: Option<ChildStdout>,
}

impl Guard {
    fn start() -> Option<Self> {
        // This very program, even once an update has replaced its file. In
        // its own group, so Ctrl+C in a terminal doesn't end it too, and
        // away from any folder that may have to close.
        let mut child = Command::new("/proc/self/exe")
            .arg0("sauron")
            .arg(GUARD_FLAG)
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (input, waiting) = (child.stdin.take(), child.stdout.take());
        Some(Self {
            child,
            input,
            waiting,
        })
    }

    /// Whether it ended, which it only does if it's killed.
    fn gone(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Whether it said it's ready, waited for once.
    fn ready(&mut self) -> bool {
        let Some(mut said) = self.waiting.take() else {
            return true;
        };
        let mut fd = libc::pollfd {
            fd: said.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: the descriptor stays open for this poll.
        let any = unsafe { libc::poll(&mut fd, 1, READY.as_millis() as i32) } > 0;
        let ready = any && said.read_exact(&mut [0]).is_ok();
        if !ready {
            let _ = self.child.kill();
        }
        ready
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.input = None;
        let _ = self.child.wait();
    }
}

/// `sauron --eye-guard`: waits for Sauron to end, and puts the colours back
/// if it couldn't.
pub fn guard() -> ExitCode {
    // Its own name, and deaf to being asked to end: whatever ends every
    // "sauron" must not end it before it's done.
    // SAFETY: a NUL-terminated name; ignoring a signal runs no code.
    let sauron = unsafe {
        libc::prctl(libc::PR_SET_NAME, c"eye-guard".as_ptr(), 0, 0, 0);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, libc::SIG_IGN);
        }
        libc::getppid() as u32
    };
    let Ok((conn, screen)) = RustConnection::connect(None) else {
        return ExitCode::FAILURE;
    };
    let mut out = std::io::stdout();
    let said = std::io::Write::write_all(&mut out, &[1]);
    if said.and_then(|()| std::io::Write::flush(&mut out)).is_err() {
        return ExitCode::FAILURE;
    }
    // Nothing is ever said: it only ends.
    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    put_back_after(&conn, conn.setup().roots[screen].root, Some(sauron));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF_BLACK: u32 = 0x8000_0000;

    fn straight(size: usize) -> Table {
        let step = |i: usize| (i * 65535 / (size - 1)) as u16;
        (0..3 * size).map(|i| step(i % size)).collect()
    }

    /// What the dimming window does to a colour, GNOME's drawing of it.
    fn blended(color: f64, argb: u32, shift: u32) -> f64 {
        let part = |s: u32| f64::from((argb >> s) & 0xff) / 255.;
        color * (1. - part(24)) + part(shift)
    }

    #[test]
    fn it_dims_to_the_same_colours_as_the_window() {
        // Black alone, and an amber tint over black.
        for argb in [HALF_BLACK, 0x2900_0000, 0xC74D_2A0B] {
            for size in [256, 1024] {
                let after = coat(&straight(size), argb);
                assert_eq!(after.len(), 3 * size);
                for (c, shift) in [16, 8, 0].into_iter().enumerate() {
                    for i in 0..size {
                        let want = blended(i as f64 / (size - 1) as f64, argb, shift) * 65535.;
                        let got = f64::from(after[c * size + i]);
                        assert!((got - want).abs() < 2., "{argb:x} {size} {c} {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn night_light_s_colours_are_kept_under_it() {
        // Less blue, as Night Light does.
        let mut warm = straight(256);
        for v in &mut warm[512..] {
            *v /= 2;
        }
        let after = coat(&warm, HALF_BLACK);
        let (red, blue) = (f64::from(after[255]), f64::from(after[767]));
        assert!((red / 2. - blue).abs() < 2.);
        // Nothing on top of it changes nothing.
        assert_eq!(coat(&warm, 0), warm);
    }

    #[test]
    fn odd_tables_do_no_harm() {
        assert_eq!(coat(&[7, 8, 9], 0), [7, 8, 9]);
        assert!(coat(&[], HALF_BLACK).is_empty());
        // The strongest there can be never wraps around.
        assert!(coat(&straight(256), 0xFFFF_FFFF)
            .iter()
            .all(|&v| v == 65535));
    }

    fn origins(all: &[(u32, &Table, &[&Table])]) -> Vec<Origin> {
        let mut origins = Vec::new();
        for (crtc, before, ours) in all {
            for ours in *ours {
                remember(&mut origins, *crtc, before, ours);
                origins.last_mut().unwrap().used = true;
            }
        }
        origins
    }

    #[test]
    fn only_what_is_ours_is_put_back() {
        let (before, first, second) = (vec![1, 2, 3], vec![4, 5, 6], vec![7, 8, 9]);
        let origins = origins(&[(62, &before, &[&first, &second]), (63, &first, &[&second])]);
        // Killed before or after the second was set: put back either way.
        assert_eq!(stands_for(&origins, 62, &first), Some(&before));
        assert_eq!(stands_for(&origins, 62, &second), Some(&before));
        // GNOME changed it since: left alone.
        assert_eq!(stands_for(&origins, 62, &[0, 0, 0]), None);
        assert_eq!(stands_for(&origins, 62, &before), None);
        // Each screen has its own.
        assert_eq!(stands_for(&origins, 63, &second), Some(&first));
        assert_eq!(stands_for(&origins, 63, &first), None);
    }

    /// A game kept our table, and sets it again after Night Light moved on.
    #[test]
    fn a_table_of_ours_is_known_long_after() {
        let ours = |n: u16| vec![n, 1, 1];
        let mut all = origins(&[(62, &vec![9, 9, 9], &[&ours(1)])]);
        // Every step of an evening, worked out but never set.
        for step in 0..200 {
            remember(&mut all, 62, &vec![9, 8, step], &ours(1000 + step));
        }
        assert_eq!(all.len(), 2);
        assert_eq!(stands_for(&all, 62, &ours(1)), Some(&vec![9, 9, 9]));
        // A slider moved up and down says nothing new.
        for level in (0..100).chain(0..100) {
            remember(&mut all, 62, &vec![9, 9, 9], &ours(level));
        }
        assert!(!remember(&mut all, 62, &vec![9, 9, 9], &ours(5)));
        assert_eq!(all.last().unwrap().ours.len(), 100);
        // The one in use outlasts all those only tried since.
        for level in 0..2 * OURS as u16 {
            remember(&mut all, 62, &vec![9, 9, 9], &ours(3000 + level));
            assert!(!remember(&mut all, 62, &vec![9, 9, 9], &ours(5)));
        }
        assert_eq!(all.last().unwrap().ours.len(), OURS);
        // Nor does it grow for ever.
        for n in 0..50 {
            remember(&mut all, 62, &vec![8, n, 0], &ours(2000 + n));
            all.last_mut().unwrap().used = true;
        }
        assert_eq!(all.len(), ORIGINS);
    }

    #[test]
    fn the_note_says_all_that_is_remembered() {
        let (day, dusk) = (straight(256), coat(&straight(256), 0x1000_0000));
        let (a, b) = (coat(&day, HALF_BLACK), coat(&dusk, HALF_BLACK));
        let all = origins(&[(62, &day, &[&a]), (63, &day, &[&b, &a]), (62, &dusk, &[&b])]);
        let note = write_note(&all);
        let (from, read) = read_note(&note).unwrap();
        assert_eq!(from, std::process::id());
        assert_eq!(read.len(), 3);
        for (o, r) in all.iter().zip(&read) {
            assert_eq!((o.crtc, &o.before, &o.ours), (r.crtc, &r.before, &r.ours));
        }
        // Cut short anywhere, it's believed as far as it goes.
        for end in 0..note.len() {
            let read = read_note(&note[..end]);
            assert!(read.is_none_or(|(_, some)| some.len() < 3));
        }
        // Sizes no table has are never believed.
        for (size, ours) in [(0, 1), (u32::MAX, 0), (3, u32::MAX)] {
            let mut absurd = Vec::new();
            for n in [1, 62, size, ours] {
                absurd.extend(n.to_le_bytes());
            }
            absurd.extend([0; 64]);
            assert!(read_note(&absurd).unwrap().1.is_empty());
        }
    }

    #[test]
    fn rounding_is_told_from_other_colours() {
        let asked = coat(&straight(1024), HALF_BLACK);
        // A screen that keeps 8 bits of each.
        let rounded: Table = asked.iter().map(|v| (v >> 8) * 257).collect();
        assert!(alike(&rounded, &asked));
        assert!(!alike(&straight(1024), &asked));
        assert!(!alike(&asked[3..], &asked));
    }

    #[test]
    fn a_screen_is_as_it_was_until_it_is_dimmed() {
        let quarter = 0x4000_0000;
        let mut screen = Screen::new(62, quarter, straight(256));
        assert_eq!(*screen.expected(), straight(256));
        screen.shown = Some((quarter, screen.asked.clone()));
        assert_eq!(*screen.expected(), coat(&straight(256), quarter));
    }

    #[test]
    fn a_screen_never_gets_darker_than_it_may() {
        // White, 0 to 1.
        let white = |table: &[u16]| {
            let of = |n: usize| f64::from(table[n * table.len() / 3 - 1]) / 65535.;
            0.2126 * of(1) + 0.7152 * of(2) + 0.0722 * of(3)
        };
        // Alone, then under Night Light at 2958 K, then too dark already.
        for (parts, may) in [
            ([1., 1., 1.], true),
            ([1., 0.714, 0.418], true),
            ([0.5, 0.5, 0.5], false),
        ] {
            let mut before = straight(1024);
            for (i, v) in before.iter_mut().enumerate() {
                *v = (f64::from(*v) * parts[i / 1024]) as u16;
            }
            let mut screen = Screen::new(62, 0xFF00_0000, before.clone());
            if may {
                assert!((0.55..0.555).contains(&white(&screen.asked)), "{parts:?}");
            } else {
                assert_eq!(screen.asked, before);
            }
            // A little stays a little, and less under Night Light.
            screen.level(0x2000_0000);
            assert!(screen.argb >> 24 <= 0x20);
            assert_eq!(screen.argb >> 24 == 0x20, parts == [1.; 3]);
        }
        // Then there's nothing of ours to know again.
        let dark = straight(256);
        assert!(!remember(&mut Vec::new(), 62, &dark, &dark));
    }
}
