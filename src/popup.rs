//! The alert window: a small, always-on-top window centred on screen, so an
//! alert reaches the person even when Sauron is minimised or behind other
//! windows.
//!
//! The main app runs it as a separate process
//! (`sauron --alert dark|light <button> [kind]`) and writes the title on the
//! first line of stdin and the details after it, then a line holding only
//! [`END`]. It keeps stdin open and sends each later alert as one line (see
//! [`send`]) while the window is up. One alert is a plain card; with more, a
//! list slides open on its left: the person picks any alert to read it, and
//! OK takes it off the list.
//!
//! On closing, the window prints `done` and the alerts the person dealt
//! with, by their place in the order they were sent (0 is the first), and
//! exits with [`SHOW_ACTIVITY`] when they asked to see the activity feed,
//! [`DISMISS_ALL`] when they dismissed every alert, and 0 otherwise.
use crate::{
    icons::{icon, Icon},
    theme::{self, alpha, button_paint, mix, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, mouse_area, row, stack, text, Column, Space},
    window, Alignment, Color, Element, Length, Padding, Size, Subscription, Task, Theme,
};
use sauron::config::ThemeMode;
use std::{
    collections::VecDeque,
    io::{BufRead, Read, Write},
    path::Path,
    process::{ChildStdin, Command as Process, ExitCode, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// Exit status meaning "show the activity feed".
pub const SHOW_ACTIVITY: i32 = 10;
/// Exit status meaning "dismiss every alert".
pub const DISMISS_ALL: i32 = 11;
/// The line that ends the first alert's text on stdin; later alerts follow.
pub const END: &str = "\u{1e}";
/// Upper bound on one alert from the main app, so a stray pipe can't stall
/// the window.
const MAX_INPUT: u64 = 16 * 1024;
/// At most this many alerts wait in the window.
const MAX_WAITING: usize = 128;

static ACTIVITY: AtomicBool = AtomicBool::new(false);
static ALL: AtomicBool = AtomicBool::new(false);
/// The alerts the person dealt with, by their place in the order sent.
static DONE: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// Alerts the main app sent while the window is up, not yet in the window.
static INBOX: Mutex<VecDeque<Item>> = Mutex::new(VecDeque::new());

/// What the person chose in the alert window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// OK: the alerts were dealt with one by one.
    Ok,
    /// Show the activity feed.
    Activity,
    /// Dismiss every alert.
    DismissAll,
}

/// One alert in the window.
struct Item {
    /// Its place in the order the main app sent alerts (0 is the first).
    idx: usize,
    kind: Kind,
    title: String,
    detail: String,
    /// The main button's text ("OK", or "Leave it running").
    button: String,
    arrived: Instant,
    /// Opened at least once (its dot stops pulsing and greys out).
    seen: bool,
}

impl Item {
    fn new(idx: usize, kind: &str, button: &str, title: &str, detail: &str) -> Option<Self> {
        let button: String = button
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
        let (title, detail) = (title.trim().to_owned(), detail.trim().to_owned());
        (!title.is_empty()).then(|| Item {
            idx,
            kind: Kind::parse(kind),
            title,
            detail,
            button: if button.is_empty() {
                "OK".into()
            } else {
                button
            },
            arrived: Instant::now(),
            seen: false,
        })
    }
}

/// Keep a field on one line: backslash, newline and tab are escaped.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// A later alert as one line: `alert`, kind, button, title, detail.
fn alert_line(kind: &str, button: &str, title: &str, detail: &str) -> String {
    format!(
        "alert\t{}\t{}\t{}\t{}\n",
        escape(kind),
        escape(button),
        escape(title),
        escape(detail)
    )
}

fn parse_alert_line(line: &str, idx: usize) -> Option<Item> {
    let mut f = line.trim_end_matches('\n').split('\t');
    if f.next()? != "alert" {
        return None;
    }
    let (kind, button, title, detail) = (f.next()?, f.next()?, f.next()?, f.next()?);
    Item::new(
        idx,
        &unescape(kind),
        &unescape(button),
        &unescape(title),
        &unescape(detail),
    )
}

/// The kind of alert, which gives it its icon and label.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Remote,
    Screen,
    Device,
    Program,
}

impl Kind {
    fn parse(s: &str) -> Self {
        match s {
            "screen" => Kind::Screen,
            "device" => Kind::Device,
            "program" => Kind::Program,
            _ => Kind::Remote,
        }
    }
    fn glyph(self) -> Icon {
        match self {
            Kind::Remote => Icon::Desktop,
            Kind::Screen => Icon::ScreenShare,
            Kind::Device => Icon::Eye,
            Kind::Program => Icon::AlertTriangle,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Kind::Remote => "Remote access",
            Kind::Screen => "Your screen",
            Kind::Device => "Camera or mic",
            Kind::Program => "Screen sharing",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// OK on the alert on show.
    Ok,
    Activity,
    DismissAll,
    /// Show this alert (its place in the list).
    Pick(usize),
    /// Show the alert above (-1) or below (1) in the list.
    Move(isize),
    Drag,
    Tick,
}

/// The window's width: room for the card with its list open.
const WIDTH: f32 = 600.;
/// The card's width on its own, and the list's width when open.
const CARD: f32 = 410.;
const RAIL: f32 = 190.;
/// One row of the list, and how many rows it shows.
const ROW: f32 = 44.;
const MAX_ROWS: usize = 5;
/// The box a list row's dot (and its pulsing ring) sits in.
const DOT_BOX: f32 = 21.;
/// The card's corner radius.
const RADIUS: f32 = 16.;
/// How long the card takes to leave, and a row to fold away.
const LEAVE: f32 = 0.24;
const FOLD: f32 = 0.22;

struct Popup {
    k: Colors,
    /// The alerts still open, in the order they came.
    items: Vec<Item>,
    /// The alert on show.
    sel: usize,
    /// When the card arrived, for its entrance: reset on the first frame,
    /// since starting the window takes a moment and the entrance must not
    /// play out before it is on screen.
    opened: Instant,
    started: bool,
    /// When the list last opened or closed (it slides).
    rail_at: Instant,
    /// Where the list's marker set off from, and when.
    marker_from: f32,
    marker_at: Instant,
    /// When the alert on show last changed (its side fades in).
    shown_at: Instant,
    /// The alert OK took off the list, and since when (its row folds away).
    going: Option<(usize, Instant)>,
    /// Leaving: what was chosen, and since when (the card fades away).
    leaving: Option<(Msg, Instant)>,
    /// Asked to close: nothing more to do.
    closing: bool,
    /// The window's height now: it grows to fit what it shows.
    win_h: f32,
}

/// Act on the alert window (its only one).
fn on_window(f: impl Fn(window::Id) -> Task<Msg> + Send + 'static) -> Task<Msg> {
    window::oldest().and_then(f)
}

/// 0 → 1 over `span` seconds since `t`, after `delay`, eased out.
fn ease(t: Instant, delay: f32, span: f32) -> f32 {
    let x = ((t.elapsed().as_secs_f32() - delay) / span).clamp(0., 1.);
    1. - (1. - x).powi(3)
}

/// "just now", "4 min ago", "2 h ago".
fn when(t: Instant) -> String {
    match t.elapsed().as_secs() / 60 {
        0 => "just now".into(),
        m if m < 60 => format!("{m} min ago"),
        m => format!("{} h ago", m / 60),
    }
}

impl Popup {
    fn new((mode, first, win_h): (ThemeMode, Item, f32)) -> (Self, Task<Msg>) {
        let now = Instant::now();
        let long_ago = now.checked_sub(Duration::from_secs(10)).unwrap_or(now);
        let popup = Self {
            k: Colors::new(mode),
            items: vec![Item {
                seen: true,
                ..first
            }],
            sel: 0,
            opened: now,
            started: false,
            rail_at: long_ago,
            marker_from: 0.,
            marker_at: long_ago,
            shown_at: long_ago,
            going: None,
            leaving: None,
            closing: false,
            win_h,
        };
        // The level given at creation is lost on some window managers (GNOME
        // on X11), so set it again on the open window. Focus may still be
        // refused, but the window stays above the others either way.
        let front = Task::batch([
            on_window(|id| window::set_level(id, window::Level::AlwaysOnTop)),
            on_window(window::gain_focus),
        ]);
        (popup, front)
    }

    fn title(&self) -> String {
        "Sauron alert".into()
    }

    fn theme(&self) -> Theme {
        let k = self.k;
        Theme::custom(
            "Sauron alert",
            iced::theme::Palette {
                background: k.group,
                text: k.text,
                primary: k.accent,
                success: k.success,
                warning: k.warning,
                danger: k.danger,
            },
        )
    }

    /// How far a row has folded away: 1 open, 0 gone.
    fn fold(&self, item: &Item) -> f32 {
        match self.going {
            Some((idx, at)) if idx == item.idx => 1. - ease(at, 0., FOLD),
            _ => 1.,
        }
    }

    /// The top of row `i` in the list, as the rows above it stand now.
    fn row_top(&self, i: usize) -> f32 {
        self.items[..i.min(self.items.len())]
            .iter()
            .map(|it| ROW * self.fold(it))
            .sum()
    }

    /// Where the marker beside the chosen row is drawn now.
    fn marker_y(&self) -> f32 {
        let to = self.row_top(self.sel);
        self.marker_from + (to - self.marker_from) * ease(self.marker_at, 0., 0.3)
    }

    fn select(&mut self, i: usize) {
        if i >= self.items.len().min(MAX_ROWS) || i == self.sel || self.going.is_some() {
            return;
        }
        self.marker_from = self.marker_y();
        self.marker_at = Instant::now();
        self.sel = i;
        self.items[i].seen = true;
        self.shown_at = Instant::now();
    }

    /// The height the window needs for every alert it holds.
    fn needed_height(&self) -> f32 {
        let text = self
            .items
            .iter()
            .map(|it| text_height(&it.title, &it.detail))
            .fold(0., f32::max);
        let rows = self.items.len().min(MAX_ROWS) as f32;
        let more = if self.items.len() > MAX_ROWS { 20. } else { 0. };
        let list = if self.items.len() > 1 {
            52. + rows * ROW + more
        } else {
            0.
        };
        text.max(list).min(600.)
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        if self.closing {
            return Task::none();
        }
        match msg {
            Msg::Drag => on_window(window::drag),
            Msg::Pick(i) => {
                self.select(i);
                Task::none()
            }
            Msg::Move(d) => {
                let to = self.sel as isize + d;
                if to >= 0 {
                    self.select(to as usize);
                }
                Task::none()
            }
            Msg::Ok => {
                if self.leaving.is_none() && self.going.is_none() {
                    if self.items.len() > 1 {
                        self.going = Some((self.items[self.sel].idx, Instant::now()));
                    } else {
                        self.leaving = Some((Msg::Ok, Instant::now()));
                    }
                }
                Task::none()
            }
            Msg::Activity | Msg::DismissAll => {
                if self.leaving.is_none() {
                    self.leaving = Some((msg, Instant::now()));
                }
                Task::none()
            }
            Msg::Tick => self.tick(),
        }
    }

    fn tick(&mut self) -> Task<Msg> {
        if !self.started {
            self.started = true;
            self.opened = Instant::now();
        }
        let mut tasks = Vec::new();
        // New alerts join the list; a second one opens it.
        let arrived: Vec<Item> = INBOX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        if !arrived.is_empty() {
            let was = self.items.len();
            let room = (MAX_WAITING + 1).saturating_sub(was);
            self.items.extend(arrived.into_iter().take(room));
            if was == 1 && self.items.len() > 1 {
                self.rail_at = Instant::now();
            }
        }
        // OK took a row off the list: once folded away, show the next.
        if let Some((idx, at)) = self.going {
            if at.elapsed().as_secs_f32() >= FOLD {
                self.items.retain(|it| it.idx != idx);
                DONE.lock().unwrap_or_else(|e| e.into_inner()).push(idx);
                self.going = None;
                if self.items.len() == 1 {
                    self.rail_at = Instant::now();
                }
                self.sel = self.sel.min(self.items.len() - 1);
                self.items[self.sel].seen = true;
                self.marker_from = self.row_top(self.sel);
                self.shown_at = Instant::now();
            }
        }
        // The card has faded away: close with what was chosen.
        if let Some((choice, at)) = &self.leaving {
            if at.elapsed().as_secs_f32() >= LEAVE {
                let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
                match choice {
                    Msg::Activity => ACTIVITY.store(true, Ordering::Relaxed),
                    Msg::DismissAll => ALL.store(true, Ordering::Relaxed),
                    _ => {}
                }
                done.extend(self.items.iter().map(|it| it.idx));
                self.closing = true;
                return on_window(window::close);
            }
        }
        let need = self.needed_height();
        if need > self.win_h + 0.5 {
            self.win_h = need;
            tasks.push(on_window(move |id| {
                window::resize(id, Size::new(WIDTH, need))
            }));
        }
        Task::batch(tasks)
    }

    fn animating(&self) -> bool {
        let busy = |t: Instant, s: f32| t.elapsed().as_secs_f32() < s;
        busy(self.opened, 3.2)
            || self.items.iter().any(|it| busy(it.arrived, 3.))
            || busy(self.rail_at, 0.45)
            || busy(self.marker_at, 0.35)
            || busy(self.shown_at, 0.45)
            || self.going.is_some()
            || self.leaving.is_some()
    }

    fn subscription(&self) -> Subscription<Msg> {
        use iced::keyboard::{key::Named, Event::KeyPressed, Key};
        let keys = iced::event::listen_with(|e, _, _| match e {
            iced::Event::Keyboard(KeyPressed { key, .. }) => match key {
                Key::Named(Named::Escape | Named::Enter) => Some(Msg::Ok),
                Key::Named(Named::ArrowUp) => Some(Msg::Move(-1)),
                Key::Named(Named::ArrowDown) => Some(Msg::Move(1)),
                _ => None,
            },
            _ => None,
        });
        // Smooth while something moves; otherwise a slow look for new alerts
        // (and the "4 min ago" times).
        let tick = if self.animating() {
            window::frames().map(|_| Msg::Tick)
        } else {
            iced::time::every(Duration::from_millis(300)).map(|_| Msg::Tick)
        };
        Subscription::batch([keys, tick])
    }

    fn view(&self) -> Element<'_, Msg> {
        let k = self.k;
        let accent = k.accent;
        let dark = k.dark;
        let cur = &self.items[self.sel.min(self.items.len() - 1)];
        let total = self.items.len();
        // The card fades up into place, and fades down as it leaves.
        let enter = ease(self.opened, 0., 0.36);
        let leave = self.leaving.as_ref().map_or(0., |(_, at)| {
            (at.elapsed().as_secs_f32() / LEAVE).clamp(0., 1.)
        });
        let shown = enter * (1. - leave);
        let fade = move |c: Color, p: f32| alpha(c, c.a * p * shown);
        let rise = |el: Element<'static, Msg>, p: f32| -> Element<'static, Msg> {
            container(el)
                .padding(Padding {
                    top: (1. - p) * 6.,
                    ..Padding::ZERO
                })
                .into()
        };
        let rail_p = {
            let e = ease(self.rail_at, 0., 0.38);
            if total > 1 {
                e
            } else {
                1. - e
            }
        };

        // The alert on show: on first opening its parts rise in one after
        // another; picking another alert fades the side in again.
        let show = ease(self.shown_at, 0., 0.34);
        let part = |i: f32| ease(self.opened, 0.1 + i * 0.08, 0.4) * show;
        let tile = container(icon(cur.kind.glyph(), 16).color(fade(accent, part(0.))))
            .width(32)
            .height(32)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(move |_: &Theme| container::Style {
                background: Some(alpha(accent, 0.14 * shown).into()),
                border: iced::Border {
                    radius: 9.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        let header = row![
            tile,
            text("Sauron")
                .size(12)
                .font(ui_font(Weight::Semibold))
                .color(fade(k.text, part(0.))),
            text(format!("·  {}  ·  {}", cur.kind.label(), when(cur.arrived)))
                .size(12)
                .color(fade(k.secondary, part(0.))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut title = Column::new();
        for line in wrap(&cur.title, TITLE_WIDTH) {
            title = title.push(
                text(line)
                    .size(23)
                    .color(fade(k.text, part(1.)))
                    .font(theme::serif_font()),
            );
        }
        let mut detail = Column::new().spacing(1);
        for line in wrap(&cur.detail, DETAIL_WIDTH) {
            detail = detail.push(text(line).size(13).color(fade(k.secondary, part(2.))));
        }
        let p3 = part(3.);
        let on_accent = theme::rgb(0x1f1d1c);
        let primary = button(
            text(cur.button.clone())
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(fade(on_accent, p3)),
        )
        .on_press(Msg::Ok)
        .padding([9, 18])
        .style(move |_: &Theme, status| button::Style {
            background: Some(
                fade(
                    if status == button::Status::Hovered {
                        mix(accent, Color::WHITE, 0.1)
                    } else {
                        accent
                    },
                    p3,
                )
                .into(),
            ),
            border: iced::Border {
                radius: 10.into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let activity = button(text("Show activity").size(13).color(fade(k.text, p3)))
            .on_press(Msg::Activity)
            .padding([8, 14])
            .style(button_paint(k, Btn::Push));
        let mut actions = row![primary, activity]
            .spacing(8)
            .align_y(Alignment::Center);
        if total > 1 {
            actions = actions.push(Space::new().width(Length::Fill)).push(
                button(text("Dismiss all").size(12).color(fade(k.secondary, p3)))
                    .on_press(Msg::DismissAll)
                    .padding([8, 4])
                    .style(button_paint(k, Btn::Plain)),
            );
        }
        let side = container(column![
            rise(header.into(), part(0.)),
            Space::new().height(14),
            rise(title.into(), part(1.)),
            Space::new().height(6),
            rise(detail.into(), part(2.)),
            Space::new().height(Length::Fill),
            rise(actions.into(), p3),
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 19.,
            right: 21.,
            bottom: 17.,
            left: 21.,
        });

        // The list, open while there is more than one alert.
        let rail_bg = if dark {
            theme::rgb(0x2b2a28)
        } else {
            theme::rgb(0xf3efe6)
        };
        let picked_bg = if dark {
            theme::rgb(0x3a3936)
        } else {
            theme::rgb(0xe6e1d5)
        };
        let hover_bg = if dark {
            theme::rgb(0x353432)
        } else {
            theme::rgb(0xece8de)
        };
        let mut rows = Column::new();
        for (i, it) in self.items.iter().enumerate().take(MAX_ROWS) {
            let f = self.fold(it);
            let a = ease(it.arrived, 0., 0.3) * f;
            let picked = i == self.sel;
            // Unread alerts have a dot in the accent that pulses twice.
            let dot_color = if it.seen { k.tertiary } else { accent };
            let centred = |el: Element<'static, Msg>| -> Element<'static, Msg> {
                container(el)
                    .width(DOT_BOX)
                    .height(DOT_BOX)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .into()
            };
            let dot = container(Space::new().width(7).height(7)).style(move |_: &Theme| {
                container::Style {
                    background: Some(fade(dot_color, a).into()),
                    border: iced::Border {
                        radius: 4.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            });
            // The ring is always there (clear when still), so what is drawn
            // keeps the same shape from frame to frame.
            let t = it.arrived.elapsed().as_secs_f32() - 0.1;
            let (size, ring_a) = if !it.seen && (0. ..2.4).contains(&t) {
                let ph = 1. - (1. - (t % 1.2) / 1.2).powi(2);
                (7. + 12. * ph, 0.6 * (1. - ph) * a)
            } else {
                (7., 0.)
            };
            let ring = container(Space::new().width(size).height(size)).style(move |_: &Theme| {
                container::Style {
                    border: iced::Border {
                        color: fade(accent, ring_a),
                        width: 1.5,
                        radius: (size / 2.).into(),
                    },
                    ..Default::default()
                }
            });
            let dot = stack![centred(dot.into()), centred(ring.into())]
                .width(DOT_BOX)
                .height(DOT_BOX);
            let color = if picked || !it.seen {
                k.text
            } else {
                k.secondary
            };
            // Fades out quickly as the row folds, before it overlaps the next.
            let label = text(it.title.clone())
                .size(12)
                .color(fade(color, a * (f * 2. - 1.).max(0.)));
            let cell = button(row![dot, label].spacing(3).align_y(Alignment::Center))
                .on_press(Msg::Pick(i))
                .width(Length::Fill)
                .height(ROW * f)
                .padding(Padding {
                    top: 0.,
                    right: 8.,
                    bottom: 0.,
                    left: 5. + (1. - ease(it.arrived, 0., 0.3)) * 10.,
                })
                .style(move |_: &Theme, status| button::Style {
                    background: (picked || status == button::Status::Hovered)
                        .then(|| fade(if picked { picked_bg } else { hover_bg }, f).into()),
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            rows = rows.push(container(cell).height(ROW * f));
        }
        if total > MAX_ROWS {
            rows = rows.push(
                container(
                    text(format!("+{} more", total - MAX_ROWS))
                        .size(11)
                        .color(fade(k.secondary, 1.)),
                )
                .padding([4, 12]),
            );
        }
        let marker = container(container(Space::new().width(3).height(30)).style(
            move |_: &Theme| container::Style {
                background: Some(fade(accent, 1.).into()),
                border: iced::Border {
                    radius: 2.into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        ))
        .padding(Padding {
            top: self.marker_y() + 7.,
            ..Padding::ZERO
        });
        let list = container(column![
            container(
                text(format!("{total} ALERTS"))
                    .size(11)
                    .font(ui_font(Weight::Semibold))
                    .color(fade(k.secondary, 1.)),
            )
            .padding(Padding {
                top: 0.,
                right: 0.,
                bottom: 8.,
                left: 8.,
            }),
            stack![rows, marker],
        ])
        .width(RAIL)
        .padding([14, 8]);
        let rail = container(list)
            .width((RAIL * rail_p).round())
            .height(Length::Fill)
            .clip(true)
            .style(move |_: &Theme| container::Style {
                background: Some(fade(rail_bg, 1.).into()),
                border: iced::Border {
                    radius: iced::border::Radius {
                        top_left: RADIUS - 1.,
                        top_right: 0.,
                        bottom_right: 0.,
                        bottom_left: RADIUS - 1.,
                    },
                    ..Default::default()
                },
                ..Default::default()
            });
        let edge = k.separator;
        let line = container(Space::new().width(1).height(Length::Fill)).style(move |_: &Theme| {
            container::Style {
                background: Some(fade(edge, rail_p).into()),
                ..Default::default()
            }
        });
        let group = k.group;
        let card = container(row![rail, line, side])
            .width((CARD + (RAIL + 1.) * rail_p).round())
            .height(Length::Fill)
            .padding(1)
            .style(move |_: &Theme| container::Style {
                background: Some(fade(group, 1.).into()),
                border: iced::Border {
                    color: fade(edge, 1.),
                    width: 1.,
                    radius: RADIUS.into(),
                },
                ..Default::default()
            });
        // Slightly smaller and lower while it arrives and leaves.
        let inset = (1. - enter) * 6. + leave * 6.;
        let drop = (1. - enter) * 10. + leave * 8.;
        container(mouse_area(card).on_press(Msg::Drag))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .padding(Padding {
                top: inset + drop,
                right: inset,
                bottom: (inset - drop).max(0.),
                left: inset,
            })
            .into()
    }
}

/// Characters per line of the title (large serif) and of the detail.
const TITLE_WIDTH: usize = 30;
const DETAIL_WIDTH: usize = 50;

/// Break text into lines of at most `width` characters at spaces, keeping
/// the line breaks it already has. A word longer than a line is cut.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let mut word = word;
            while word.chars().count() > width {
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                let cut = word
                    .char_indices()
                    .nth(width)
                    .map_or(word.len(), |(i, _)| i);
                out.push(word[..cut].to_owned());
                word = &word[cut..];
            }
            let needed =
                line.chars().count() + usize::from(!line.is_empty()) + word.chars().count();
            if !line.is_empty() && needed > width {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

/// The card's height for this much text, at least enough for its buttons.
fn text_height(title: &str, detail: &str) -> f32 {
    let lines = wrap(title, TITLE_WIDTH).len() * 29 + wrap(detail, DETAIL_WIDTH).len() * 18;
    (170 + lines).clamp(250, 600) as f32
}

/// Read one line of at most [`MAX_INPUT`] bytes; `None` at the end.
fn read_line(input: &mut impl BufRead) -> Option<String> {
    let mut line = Vec::new();
    match input.take(MAX_INPUT).read_until(b'\n', &mut line) {
        Ok(0) | Err(_) => None,
        // A cut-off character at the end must not lose the alert.
        Ok(_) => Some(String::from_utf8_lossy(&line).into_owned()),
    }
}

/// Read the first alert from stdin: the title, then details, up to a line
/// holding only [`END`] (or the end of input). Later alerts are read as they
/// come, until the app closes the pipe.
fn read_alert() -> Option<(String, String)> {
    let mut input = std::io::BufReader::new(std::io::stdin());
    let mut text = String::new();
    while let Some(line) = read_line(&mut input) {
        if line.trim_end_matches('\n') == END {
            let _ = std::thread::Builder::new()
                .name(sauron::THREAD_NAME.into())
                .spawn(move || {
                    // Each alert line has the next place in the order sent,
                    // even one that can't be read, so the main app's count
                    // and this one stay the same.
                    let mut idx = 0;
                    while let Some(line) = read_line(&mut input) {
                        if !line.starts_with("alert\t") {
                            continue;
                        }
                        idx += 1;
                        if let Some(item) = parse_alert_line(&line, idx) {
                            let mut inbox = INBOX.lock().unwrap_or_else(|e| e.into_inner());
                            if inbox.len() < MAX_WAITING {
                                inbox.push_back(item);
                            }
                        }
                    }
                });
            break;
        }
        if text.len() + line.len() > MAX_INPUT as usize {
            break;
        }
        text.push_str(&line);
    }
    let (title, detail) = text.split_once('\n').unwrap_or((&text, ""));
    let (title, detail) = (title.trim().to_owned(), detail.trim().to_owned());
    (!title.is_empty()).then_some((title, detail))
}

/// Entry point for `sauron --alert <dark|light> [button] [kind]`.
pub fn run(mode: &str, button: &str, kind: &str) -> ExitCode {
    let mode = if mode == "dark" {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if let Some(accent) = std::env::var("SAURON_ACCENT")
        .ok()
        .and_then(|v| sauron::config::Accent::from_name(&v))
    {
        crate::theme::set_accent(accent);
    }
    let Some(first) =
        read_alert().and_then(|(title, detail)| Item::new(0, kind, button, &title, &detail))
    else {
        return ExitCode::FAILURE;
    };
    let win_h = text_height(&first.title, &first.detail);
    let size = Size::new(WIDTH, win_h);
    let window = window::Settings {
        size,
        resizable: false,
        decorations: false,
        // See-through: only the rounded card is drawn.
        transparent: true,
        level: window::Level::AlwaysOnTop,
        position: window::Position::Centered,
        icon: window::icon::from_rgba(
            include_bytes!("../assets/sauron-128.rgba").to_vec(),
            128,
            128,
        )
        .ok(),
        platform_specific: window::settings::PlatformSpecific {
            application_id: "sauron".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let settings = iced::Settings {
        fonts: vec![std::borrow::Cow::Borrowed(crate::icons::FONT_BYTES)],
        default_font: iced::Font::with_name(theme::choose_fonts()),
        default_text_size: iced::Pixels(13.),
        ..Default::default()
    };
    let start = std::sync::Mutex::new(Some((mode, first, win_h)));
    let run = iced::application(
        move || {
            let flags = start
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("the alert starts once");
            Popup::new(flags)
        },
        Popup::update,
        Popup::view,
    )
    .title(Popup::title)
    .theme(Popup::theme)
    .style(|_, theme: &Theme| iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: theme.palette().text,
    })
    .subscription(Popup::subscription)
    .settings(settings)
    .window(window)
    .run();
    if run.is_ok() {
        let done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        let list: Vec<String> = done.iter().map(|i| i.to_string()).collect();
        println!("done {}", list.join(" "));
    }
    match run {
        Ok(()) if ALL.load(Ordering::Relaxed) => ExitCode::from(DISMISS_ALL as u8),
        Ok(()) if ACTIVITY.load(Ordering::Relaxed) => ExitCode::from(SHOW_ACTIVITY as u8),
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Where the main app writes later alerts to the open alert window.
pub type Feed = Arc<Mutex<Option<ChildStdin>>>;

/// One alert: title, details, main button text, and kind (remote, screen,
/// device, program), which colours it.
pub struct Alert<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    pub button: &'a str,
    pub kind: &'a str,
}

/// Send an alert to the open alert window, to wait behind the one on show.
/// False when no window is open (or it is closing): show it some other way.
pub fn send(feed: &Feed, alert: &Alert) -> bool {
    let mut feed = feed.lock().unwrap_or_else(|e| e.into_inner());
    let Some(stdin) = feed.as_mut() else {
        return false;
    };
    let line = alert_line(alert.kind, alert.button, alert.title, alert.detail);
    if line.len() as u64 > MAX_INPUT {
        let short = alert_line(alert.kind, alert.button, alert.title, "");
        return writeln_ok(stdin, &short);
    }
    writeln_ok(stdin, &line)
}

fn writeln_ok(stdin: &mut ChildStdin, line: &str) -> bool {
    stdin
        .write_all(line.as_bytes())
        .and_then(|_| stdin.flush())
        .is_ok()
}

/// Show an alert window from the main app and wait for it to close; later
/// alerts go to it through `feed` while it is open. Gives what the person
/// chose and which of the alerts sent (0 is this one, then the later ones in
/// order) they dealt with; `None` means all of them.
pub fn show(
    program: &Path,
    dark: bool,
    alert: &Alert,
    feed: &Feed,
) -> Result<(Choice, Option<Vec<usize>>), String> {
    let mut child = Process::new(program)
        .args([
            "--alert",
            if dark { "dark" } else { "light" },
            alert.button,
            alert.kind,
        ])
        .env_remove("SAURON_LOGIN")
        .env_remove("SCREENGUARD_LOGIN")
        .env("SAURON_ACCENT", crate::theme::accent().as_ini_str())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not open the alert window: {e}"))?;
    // Passed on stdin, not the command line, so other accounts can't read it in ps.
    // Never more than the window reads: a longer message would fill the pipe
    // and leave this waiting forever. Cut on a character boundary.
    let mut message = format!("{}\n{}", alert.title, alert.detail);
    let room = MAX_INPUT as usize - 64;
    if message.len() > room {
        let mut end = room - 3;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
        message.push('…');
    }
    let written = child.stdin.take().map(|mut stdin| {
        let sent = write!(stdin, "{message}\n{END}\n").and_then(|_| stdin.flush());
        // Kept open for later alerts while the window is up.
        *feed.lock().unwrap_or_else(|e| e.into_inner()) = Some(stdin);
        sent
    });
    let mut out = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = stdout.take(4096).read_to_string(&mut out);
    }
    let status = child.wait();
    feed.lock().unwrap_or_else(|e| e.into_inner()).take();
    let status = status.map_err(|e| e.to_string())?;
    if !matches!(written, Some(Ok(()))) {
        return Err("Could not send the alert to its window.".into());
    }
    // Without the list (an older window), every alert sent counts as done.
    let done = out.lines().find_map(|l| {
        let rest = l.strip_prefix("done")?;
        Some(
            rest.split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect::<Vec<usize>>(),
        )
    });
    match status.code() {
        Some(0) => Ok((Choice::Ok, done)),
        Some(SHOW_ACTIVITY) => Ok((Choice::Activity, done)),
        Some(DISMISS_ALL) => Ok((Choice::DismissAll, done)),
        _ => Err(format!("The alert window failed ({status}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_keeps_line_breaks() {
        assert_eq!(
            wrap(
                "Screen capture is running (chrome, pid 1309434, uid 101839)",
                50
            ),
            [
                "Screen capture is running (chrome, pid 1309434,",
                "uid 101839)"
            ]
        );
        assert_eq!(
            wrap("VNC · 1.2.3.4\nDetected now", 50),
            ["VNC · 1.2.3.4", "Detected now"]
        );
        assert_eq!(wrap("abcdefgh ij", 4), ["abcd", "efgh", "ij"]);
        assert!(wrap("", 10).is_empty());
    }

    #[test]
    fn window_grows_with_the_text() {
        let short = text_height("Someone signed in remotely", "Session c42.");
        let long = text_height("Someone signed in remotely", &"word ".repeat(60));
        assert!(short >= 250. && long > short && long <= 600.);
    }

    const ALERT: Alert = Alert {
        title: "Title",
        detail: "Details",
        button: "OK",
        kind: "remote",
    };

    #[test]
    fn later_alerts_survive_the_trip_on_one_line() {
        let line = alert_line("screen", "OK", "A\ttab\\", "two\nlines");
        assert_eq!(line.matches('\n').count(), 1);
        let item = parse_alert_line(&line, 3).unwrap();
        assert_eq!(item.idx, 3);
        assert!(item.kind == Kind::Screen);
        assert_eq!(
            (item.title.as_str(), item.detail.as_str()),
            ("A\ttab\\", "two\nlines")
        );
        assert!(parse_alert_line("waiting 3\n", 1).is_none());
        assert!(parse_alert_line("alert\tremote\tOK\t \tx\n", 1).is_none());
    }

    #[test]
    fn alert_window_reports_the_choice() {
        let dir = std::env::temp_dir().join(format!("bc-popup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A fresh file per run: rewriting a program that another test thread
        // may still hold open while it forks fails with "Text file busy".
        let fake = |code: i32| {
            let path = dir.join(format!("sauron-{code}"));
            std::fs::write(
                &path,
                format!("#!/bin/sh\n[ \"$1\" = --alert ] || exit 3\nread title\n[ \"$title\" = Title ] || exit 4\nexit {code}\n"),
            )
            .unwrap();
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .unwrap();
            path
        };
        // Other test threads that fork can still hold the new file open for
        // a moment ("Text file busy"); try again until they let go.
        let run = |code: i32| {
            let path = fake(code);
            for _ in 0..100 {
                match show(&path, true, &ALERT, &Feed::default()).map(|(c, _)| c) {
                    Err(e) if e.contains("Text file busy") => {
                        std::thread::sleep(std::time::Duration::from_millis(10))
                    }
                    other => return other,
                }
            }
            Err("still busy".into())
        };
        for (code, expected) in [
            (0, Ok(Choice::Ok)),
            (SHOW_ACTIVITY, Ok(Choice::Activity)),
            (DISMISS_ALL, Ok(Choice::DismissAll)),
        ] {
            assert_eq!(run(code), expected);
        }
        assert!(run(1).is_err_and(|e| e.contains("failed")));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(show(&dir.join("missing"), true, &ALERT, &Feed::default()).is_err());
    }
}
