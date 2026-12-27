//! The notification list: what it shows, its layout, and what a click
//! lands on.
use super::super::{
    island::{ease, spring, Shape, CARD_MOST, LIST_W},
    model::Privacy,
    notify::{Group, Notice},
};
use super::{
    calendar::day_left,
    canvas::{wrap, Canvas, Fonts},
};
use std::time::SystemTime;

/// How far the notifications sit up on the Today card from where their
/// layout puts them, its toolbar at the top: their hits are by their own
/// layout, this much lower.
pub const LIST_SHIFT: f32 = TOOLS.0 - 14.;

/// What the list card shows, and how its parts move.
pub struct List<'a> {
    /// Newest first.
    pub items: &'a [std::sync::Arc<Notice>],
    /// The list by app.
    pub groups: &'a [Group],
    /// The apps whose groups are unfolded, showing all of theirs.
    pub open: &'a [String],
    /// Groups folding or unfolding: the app, and how far open (0 to 1).
    pub unfold: &'a [(String, f32)],
    /// Groups sliding away, by app, and how far they are (0 to 1).
    pub leaving: &'a [(String, f32)],
    /// Notifications sliding away, by key, and how far they are (0 to 1).
    pub going: &'a [(u64, f32)],
    /// Notifications just come, by key, and how long ago (0 to 1).
    pub coming: &'a [(u64, f32)],
    /// The notifications opened to their whole text, by key.
    pub full: &'a [u64],
    /// The one being swiped away, by key, and how far right it is.
    pub swipe: Option<(u64, f32)>,
    /// How far down the list is scrolled, in pixels.
    pub scroll: f32,
    /// How far the Do not disturb line is out, and its switch on (0 to 1).
    pub dnd_line: f32,
    /// What the pointer is over on the list.
    pub hover: Option<NoteHit>,
    pub wall: SystemTime,
    /// Who's using the camera or the screen: its line on top.
    pub privacy: &'a Privacy,
}

// The list card's layout, from the card's top left.
/// The toolbar's line: top, height.
pub(super) const TOOLS: (f32, f32) = (50., 26.);
/// The room the camera's line takes.
pub(super) const PRIV_ROOM: f32 = 38.;
/// The room the Do not disturb line takes.
pub(super) const DND_ROOM: f32 = 38.;
/// Where the list itself starts, under the toolbar.
pub(super) const VIEW_TOP: f32 = TOOLS.0 + TOOLS.1 + 6.;
/// The groups' left edge.
pub(super) const SIDE: f32 = 10.;
/// The groups' width.
pub(super) const ROW_W: f32 = LIST_W - 2. * SIDE;
/// A group's header's height.
pub(super) const G_HEAD: f32 = 30.;
/// The room between groups.
const G_GAP: f32 = 6.;
/// A notification's padding.
pub(super) const N_PAD: f32 = 10.;
/// A notification's icon's size.
pub(super) const ICON: f32 = 34.;
/// Where a notification's words start.
pub(super) const TEXT_X: f32 = N_PAD + ICON + 11.;
/// A notification's title's height.
pub(super) const TITLE_H: f32 = 18.;
/// The height of each of a notification's lines.
pub(super) const LINE_H: f32 = 17.;
/// The room between notifications.
const N_GAP: f32 = 4.;
/// A button's height.
pub(super) const BUTTON_H: f32 = 24.;
/// The "Show more" line's height.
pub(super) const MORE_H: f32 = 30.;
/// The room at the bottom.
const FOOT_H: f32 = 8.;
/// How many show before "Show more".
pub const SHOW: usize = 4;
/// How tall the list is when there's nothing in it.
const EMPTY_H: f32 = 118.;
/// How wide a notification's words may be (clear of its × and chevron).
const TEXT_W: f32 = ROW_W - TEXT_X - 34.;
/// How many lines a notification's whole text may take.
const FULL_LINES: usize = 40;

/// One notification laid out: where it is in the list (`idx`) and in its
/// group (`j`); its top and height in the list, as moving now, and the
/// height it has at rest; its lines; whether it has more than they show;
/// its buttons (label, left edge, width) and their top; how it moves.
pub struct LaidNote {
    pub idx: usize,
    pub j: usize,
    pub key: u64,
    pub y: f32,
    pub h: f32,
    pub(super) rest_h: f32,
    pub(super) lines: Vec<String>,
    pub more_text: bool,
    pub(super) buttons: Vec<(String, f32, f32)>,
    pub(super) buttons_y: f32,
    /// Shown at this much, slid right by `dx`, risen by `rise` as it comes
    /// in, and lit by `glow` while new.
    pub(super) alpha: f32,
    pub(super) dx: f32,
    pub(super) rise: f32,
    pub(super) glow: f32,
}

/// One app's group laid out: which, its top and height in the list, how
/// it slides away, its notifications, and its "Show more" line (top, how
/// many more, unfolded).
pub struct LaidGroup {
    pub i: usize,
    pub y: f32,
    pub h: f32,
    /// Its header's height: none for the list's one group.
    pub(super) head: f32,
    pub(super) alpha: f32,
    pub(super) dx: f32,
    pub notes: Vec<LaidNote>,
    pub more: Option<(f32, usize, bool)>,
}

/// The list card laid out: the list's top on the card, how tall the part
/// shown is and how tall all of it is, the card's height, the groups, how
/// many notifications wait below the part shown and the width of the chip
/// that says so; the toolbar's parts (the title shown, Do not disturb's
/// and Clear all's left edge and width) and each group's Clear (width).
pub struct Laid {
    pub top: f32,
    pub view: f32,
    pub content: f32,
    pub h: f32,
    pub groups: Vec<LaidGroup>,
    pub below: usize,
    pub(super) below_w: f32,
    pub(super) title: bool,
    pub(super) dnd: (f32, f32),
    pub(super) clear: (f32, f32),
    pub(super) clear_app: f32,
    /// The camera's line is there, and its Review button (left, width).
    pub(super) privacy: Option<(f32, f32)>,
}

impl Laid {
    /// How far the list can scroll.
    pub fn most_scroll(&self) -> f32 {
        (self.content - self.view).max(0.)
    }
}

/// What a click on the list card lands on: by group (its place in the
/// groups) and notification (its place in the group).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteHit {
    Dnd,
    Clear,
    /// Review on the camera's line: Monitor.
    Review,
    /// A group's Clear: all of the app's go.
    ClearApp(usize),
    /// A group's "Show more" line.
    More(usize),
    /// A notification: it opens what it's about.
    Open(usize, usize),
    /// Its ×.
    Dismiss(usize, usize),
    /// Its chevron: its whole text, or back to its first lines.
    Expand(usize, usize),
    /// One of its buttons.
    Button(usize, usize, usize),
    /// The chip saying how many more wait below: it scrolls to them.
    Below,
}

impl NoteHit {
    /// The group it's in, if any.
    pub(super) fn group(self) -> Option<usize> {
        match self {
            NoteHit::ClearApp(i)
            | NoteHit::More(i)
            | NoteHit::Open(i, _)
            | NoteHit::Dismiss(i, _)
            | NoteHit::Expand(i, _)
            | NoteHit::Button(i, ..) => Some(i),
            _ => None,
        }
    }

    /// The notification it's on, if any.
    pub(super) fn note(self) -> Option<(usize, usize)> {
        match self {
            NoteHit::Open(i, j)
            | NoteHit::Dismiss(i, j)
            | NoteHit::Expand(i, j)
            | NoteHit::Button(i, j, _) => Some((i, j)),
            _ => None,
        }
    }
}

/// A notification's words in lines `TEXT_W` wide: its first two, and all
/// of them. Wrapping measures every word, so each one's are kept.
fn body_lines(c: &mut Canvas, n: &Notice) -> (Vec<String>, Vec<String>) {
    if let Some(l) = c.fonts.wraps.get(&n.key()) {
        return l.clone();
    }
    let all = wrap(c, &n.body, 12, TEXT_W, FULL_LINES);
    let short = if all.len() > 2 {
        wrap(c, &n.body, 12, TEXT_W, 2)
    } else {
        all.clone()
    };
    if c.fonts.wraps.len() >= 256 {
        c.fonts.wraps.clear();
    }
    c.fonts.wraps.insert(n.key(), (short.clone(), all.clone()));
    (short, all)
}

/// A notification's height at rest: its padding, title, lines and buttons,
/// and never less than its icon needs.
fn note_h(lines: usize, buttons: bool) -> f32 {
    let h =
        N_PAD + TITLE_H + LINE_H * lines as f32 + if buttons { 8. + BUTTON_H } else { 0. } + N_PAD
            - 1.;
    h.max(2. * N_PAD + ICON)
}

/// How far open an app's group is: moving, or at rest.
fn openness(l: &List, app: &str) -> f32 {
    l.unfold
        .iter()
        .find(|(a, _)| a == app)
        .map(|(_, f)| ease(*f))
        .unwrap_or(if l.open.iter().any(|a| a == app) {
            1.
        } else {
            0.
        })
}

/// Lay the list card out: the toolbar, then each app's group, its newest
/// few (all of them unfolded), each moving as it comes, goes or is swiped.
pub fn list_layout(fonts: &mut Fonts, l: &List) -> Laid {
    let mut c = Canvas::new(fonts, 1, 1);
    let any = !l.items.is_empty();
    let clear_w = c.width("Clear all", 12) + 22.;
    let clear_x = LIST_W - 14. - clear_w;
    let dnd_w = 10. + 12. + 7. + c.width("Do not disturb", 12) + 8. + 24. + 8.;
    // The title when it fits; else Do not disturb takes the left.
    let title = 18. + c.width("Notifications", 15) + 8. <= clear_x - 6. - dnd_w;
    let dnd_x = if title { clear_x - 6. - dnd_w } else { 14. };
    let clear_app = c.width("Clear", 12) + 18.;
    let privacy = l.privacy.any().then(|| {
        let w = c.width("Review", 12) + 22.;
        (LIST_W - 14. - 6. - w, w)
    });
    let top =
        VIEW_TOP + if privacy.is_some() { PRIV_ROOM } else { 0. } + DND_ROOM * ease(l.dnd_line);
    let mut groups = Vec::new();
    let mut y = 0.;
    for (i, g) in l.groups.iter().enumerate() {
        let leave = l
            .leaving
            .iter()
            .find(|(a, _)| *a == g.app)
            .map_or(0., |(_, p)| ease(*p));
        let open = openness(l, &g.app);
        let gy = y;
        let head = if g.app.is_empty() { 0. } else { G_HEAD };
        let mut ny = gy + head;
        let mut notes = Vec::new();
        for (j, &idx) in g.items.iter().enumerate() {
            let Some(n) = l.items.get(idx) else {
                continue;
            };
            let shown = if j < SHOW { 1. } else { open };
            if shown <= 0. {
                continue;
            }
            let (short, all) = body_lines(&mut c, n);
            let full = l.full.contains(&n.key());
            let more_text = all.len() > short.len();
            let lines = if full { all } else { short };
            // On the list a click opens it, its × dismisses it: the app's
            // own buttons are for its banner.
            let buttons = Vec::new();
            let rest_h = note_h(lines.len(), !buttons.is_empty());
            let buttons_y = N_PAD + TITLE_H + LINE_H * lines.len() as f32 + 8.;
            // Going: it slides out to the right, then its room closes.
            let (mut alpha, mut dx, mut room) = (shown, 0., shown);
            if let Some((_, p)) = l.going.iter().find(|(k, _)| *k == n.key()) {
                let out = ease((p / 0.45).min(1.));
                alpha *= 1. - out;
                dx = ROW_W * 1.05 * out;
                room *= 1. - ease(((p - 0.45) / 0.55).clamp(0., 1.));
            }
            if let Some((_, s)) = l.swipe.filter(|(k, _)| *k == n.key()) {
                dx = s.max(0.);
                alpha *= 1. - (s / 260.).clamp(0., 0.7);
            }
            // Coming: it drops in from just above, lit a while.
            let (mut rise, mut glow) = (0., 0.);
            if let Some((_, q)) = l.coming.iter().find(|(k, _)| *k == n.key()) {
                let t = (q / 0.22).clamp(0., 1.);
                rise = -10. * (1. - spring(t));
                alpha *= ease(t);
                room *= ease(t);
                glow = 1. - q;
            }
            let h = rest_h * room;
            notes.push(LaidNote {
                idx,
                j,
                key: n.key(),
                y: ny,
                h,
                rest_h,
                lines,
                more_text,
                buttons,
                buttons_y,
                alpha,
                dx,
                rise,
                glow,
            });
            ny += h + N_GAP * room;
        }
        let more = (g.items.len() > SHOW).then(|| {
            let m = (ny, g.items.len() - SHOW, open > 0.5);
            ny += MORE_H;
            m
        });
        let h = ny - gy + 2.;
        groups.push(LaidGroup {
            i,
            y: gy,
            h,
            head,
            alpha: 1. - leave,
            dx: ROW_W * 1.1 * leave,
            notes,
            more,
        });
        // One leaving gives up its room as it goes.
        y = gy + (h + G_GAP) * (1. - leave);
    }
    let content = y + 4.;
    // On the card it's moved up by `LIST_SHIFT`.
    let most = CARD_MOST + LIST_SHIFT - top - FOOT_H;
    let view = if any { content.min(most) } else { EMPTY_H };
    let h = top + view + if any { FOOT_H } else { 0. };
    let bottom = l.scroll + view - 6.;
    let below = groups
        .iter()
        .flat_map(|g| &g.notes)
        .filter(|n| n.y + n.h * 0.5 > bottom && n.alpha > 0.)
        .count();
    let below_w = c.width(&format!("↓ {below} more"), 12) + 22.;
    Laid {
        top,
        view,
        content,
        h,
        groups,
        below,
        below_w,
        title,
        dnd: (dnd_x, dnd_w),
        clear: (clear_x, clear_w),
        clear_app,
        privacy,
    }
}

/// The chip saying how many wait below, on the card: left, top, width,
/// height.
pub(super) fn below_chip(laid: &Laid) -> (f32, f32, f32, f32) {
    let (w, h) = (laid.below_w, 24.);
    ((LIST_W - w) / 2., laid.top + laid.view - 10. - h, w, h)
}

/// What's under `(x, y)` on the Today card's notifications: `x` in the
/// grown window, `y` by their own layout (`LIST_SHIFT` below the card's).
pub fn notes_hit(
    laid: &Laid,
    capsule: Shape,
    any: bool,
    scroll: f32,
    x: f32,
    y: f32,
) -> Option<NoteHit> {
    let lx = x - day_left(capsule, true);
    if !(0. ..LIST_W).contains(&lx) {
        return None;
    }
    let inside = |(a, w): (f32, f32), v: f32| (a..a + w).contains(&v);
    if inside(TOOLS, y) {
        if inside(laid.dnd, lx) {
            return Some(NoteHit::Dnd);
        }
        if any && inside(laid.clear, lx) {
            return Some(NoteHit::Clear);
        }
        return None;
    }
    if let Some((bx, bw)) = laid.privacy {
        let top = VIEW_TOP + (PRIV_ROOM - 8. - 22.) / 2.;
        if inside((bx, bw), lx) && inside((top, 22.), y) {
            return Some(NoteHit::Review);
        }
    }
    if !(laid.top..laid.top + laid.view).contains(&y) {
        return None;
    }
    if laid.below > 0 {
        let (bx, by, bw, bh) = below_chip(laid);
        if inside((bx, bw), lx) && inside((by, bh), y) {
            return Some(NoteHit::Below);
        }
    }
    let (rx, cy) = (lx - SIDE, y - laid.top + scroll);
    if !(0. ..ROW_W).contains(&rx) {
        return None;
    }
    let g = laid
        .groups
        .iter()
        .find(|g| g.dx == 0. && (g.y..g.y + g.h).contains(&cy))?;
    if cy < g.y + g.head {
        let clear = ROW_W - 8. - laid.clear_app;
        return (rx >= clear).then_some(NoteHit::ClearApp(g.i));
    }
    if let Some(n) = g.notes.iter().find(|n| (n.y..n.y + n.h).contains(&cy)) {
        let (nx, ny) = (rx, cy - n.y);
        let near = |px: f32, py: f32| (nx - px).abs() < 12. && (ny - py).abs() < 12.;
        if near(ROW_W - 19., 19.) {
            return Some(NoteHit::Dismiss(g.i, n.j));
        }
        if n.more_text && near(ROW_W - 19., n.h - 19.) {
            return Some(NoteHit::Expand(g.i, n.j));
        }
        if inside((n.buttons_y, BUTTON_H), ny) {
            if let Some(b) = n
                .buttons
                .iter()
                .position(|(_, bx, bw)| inside((*bx, *bw), nx))
            {
                return Some(NoteHit::Button(g.i, n.j, b));
            }
        }
        return Some(NoteHit::Open(g.i, n.j));
    }
    match g.more {
        Some((my, ..)) if (my..my + MORE_H).contains(&cy) => Some(NoteHit::More(g.i)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        ago,
        calendar::{cal_height, day_size, Calendar},
    };
    use super::*;
    use crate::app::desktop_clock::{island, notify};
    use chrono::NaiveDate;
    use std::time::Instant;

    /// A list card as the island would draw it, from a tray.
    fn list<'a>(
        t: &'a notify::Tray,
        groups: &'a [Group],
        scroll: f32,
        going: &'a [(u64, f32)],
        leaving: &'a [(String, f32)],
    ) -> List<'a> {
        List {
            items: &t.list,
            groups,
            open: &t.open,
            unfold: &[],
            leaving,
            going,
            coming: &[],
            full: &t.full,
            swipe: None,
            scroll,
            dnd_line: 0.,
            hover: None,
            wall: SystemTime::now(),
            privacy: &NO_PRIVACY,
        }
    }

    static NO_PRIVACY: Privacy = Privacy {
        camera: None,
        screen: None,
    };

    #[test]
    fn the_notification_list_lays_out_and_takes_clicks() {
        use notify::{Action, Gtk, Tray};
        let capsule = Shape {
            x: 0.,
            w: 300.,
            h: 26.,
            r: 13.,
        };
        let left = day_left(capsule, true);
        let mut fonts = Fonts::new();
        let now = Instant::now();
        let mut t = Tray::default();
        let mut mail = Notice::example("Software", "Updates ready", "3 to install");
        mail.gtk = Some(Gtk {
            app_id: "org.gnome.Software".into(),
            default: Action {
                name: None,
                target: None,
            },
            buttons: vec![(
                "Install".into(),
                Action {
                    name: Some("install".into()),
                    target: None,
                },
            )],
        });
        t.add(mail, now, true);
        t.add(
            Notice::example("Chat", "Saad", &"a long message ".repeat(20)),
            now,
            true,
        );
        for i in 0..4 {
            t.add(
                Notice::example("Chat", &format!("Ana {i}"), "hi"),
                now,
                true,
            );
        }
        let groups = t.groups();
        // One list, newest first, no header: the app is on each one.
        assert_eq!((groups.len(), groups[0].app.as_str()), (1, ""));
        let laid = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &[]));
        let all = &laid.groups[0];
        assert_eq!(all.notes.len(), SHOW, "the newest few");
        assert_eq!(all.notes[0].y, 0., "no header above them");
        assert_eq!(all.more.map(|(_, n, open)| (n, open)), Some((2, false)));
        let hit = |laid: &Laid, scroll: f32, x: f32, y: f32| {
            notes_hit(laid, capsule, true, scroll, left + x, y)
        };
        // Where a part of the list is, on the card.
        let at = |laid: &Laid, y: f32| laid.top + y;
        let first = &all.notes[0];
        assert_eq!(
            hit(&laid, 0., SIDE + 120., at(&laid, first.y + 20.)),
            Some(NoteHit::Open(0, 0))
        );
        assert_eq!(
            hit(&laid, 0., SIDE + ROW_W - 19., at(&laid, first.y + 19.)),
            Some(NoteHit::Dismiss(0, 0))
        );
        let (more_y, ..) = all.more.unwrap();
        assert_eq!(
            hit(&laid, 0., SIDE + 100., at(&laid, more_y + 10.)),
            Some(NoteHit::More(0))
        );
        // The toolbar: Do not disturb, and Clear all only with something to
        // clear.
        let y = TOOLS.0 + 10.;
        assert_eq!(hit(&laid, 0., laid.dnd.0 + 5., y), Some(NoteHit::Dnd));
        assert_eq!(hit(&laid, 0., laid.clear.0 + 5., y), Some(NoteHit::Clear));
        assert_eq!(
            notes_hit(&laid, capsule, false, 0., left + laid.clear.0 + 5., y),
            None
        );
        assert!(laid.dnd.0 + laid.dnd.1 < laid.clear.0, "side by side");
        // The long one has more to read: its chevron opens all of it.
        let long = groups[0]
            .items
            .iter()
            .position(|&k| t.list[k].title == "Saad")
            .unwrap();
        assert!(long >= SHOW, "tucked away for now");
        t.toggle_group("");
        let laid = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &[]));
        assert_eq!(laid.groups[0].notes.len(), 6, "unfolded, all of them");
        let saad = &laid.groups[0].notes[long];
        assert!(saad.more_text && saad.lines.len() == 2);
        assert_eq!(
            hit(
                &laid,
                0.,
                SIDE + ROW_W - 19.,
                at(&laid, saad.y + saad.h - 19.)
            ),
            Some(NoteHit::Expand(0, long))
        );
        let short_h = saad.h;
        t.toggle_full(saad.key);
        let laid = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &[]));
        let saad = &laid.groups[0].notes[long];
        assert!(saad.lines.len() > 2 && saad.h > short_h + LINE_H);
        // Taller than the card can be: it scrolls, and says how many wait.
        assert!(laid.content > laid.view);
        let month = Calendar::today(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap());
        let (_, card_h) = day_size(true, &laid, cal_height(month));
        assert!(laid.h - LIST_SHIFT <= card_h);
        assert!(card_h <= island::CARD_MOST);
        assert!(laid.below > 0);
        let (bx, by, bw, _) = below_chip(&laid);
        assert_eq!(hit(&laid, 0., bx + bw / 2., by + 5.), Some(NoteHit::Below));
        // Scrolled to the end: the app's own buttons stay off the list, a
        // click there opens it.
        let end = laid.most_scroll();
        let laid = list_layout(&mut fonts, &list(&t, &groups, end, &[], &[]));
        assert_eq!(laid.below, 0);
        let last = laid.groups[0].notes.last().unwrap();
        assert!(last.buttons.is_empty());
        let y = at(&laid, last.y + last.h - 12.) - end;
        assert_eq!(hit(&laid, end, SIDE + 120., y), Some(NoteHit::Open(0, 5)));
        // One gone gives up its room; so does the list cleared.
        let key = laid.groups[0].notes[0].key;
        let gone = [(key, 1.)];
        let less = list_layout(&mut fonts, &list(&t, &groups, 0., &gone, &[]));
        assert_eq!(less.groups[0].notes[0].h, 0.);
        assert!(less.content < laid.content);
        let leaving = [(String::new(), 1.)];
        let less = list_layout(&mut fonts, &list(&t, &groups, 0., &[], &leaving));
        assert!(less.content < laid.content / 2.);
        // The camera in use: its line on top, the list under it, and its
        // Review takes a click.
        let zoom = Privacy {
            camera: Some(("Zoom".into(), "18:41".into())),
            screen: None,
        };
        let with = list_layout(
            &mut fonts,
            &List {
                privacy: &zoom,
                ..list(&t, &groups, 0., &[], &[])
            },
        );
        assert_eq!(with.top, laid.top + PRIV_ROOM);
        let (rx, rw) = with.privacy.unwrap();
        let ry = VIEW_TOP + (PRIV_ROOM - 8.) / 2.;
        assert_eq!(hit(&with, 0., rx + rw / 2., ry), Some(NoteHit::Review));
        assert_eq!(hit(&with, 0., 60., ry), None);
        // Nothing to show: the card says so.
        let empty = Tray::default();
        let laid = list_layout(&mut fonts, &list(&empty, &[], 0., &[], &[]));
        assert_eq!(laid.h, VIEW_TOP + EMPTY_H);
        assert_eq!(
            ago(
                SystemTime::UNIX_EPOCH,
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(7300)
            ),
            "2h"
        );
    }
}
