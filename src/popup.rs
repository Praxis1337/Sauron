//! The alert window: a card on live glass ([`glass_card`]) in the middle of
//! the screen, above everything, so an alert reaches the person even when
//! Sauron is minimised or behind other windows. It never takes the keyboard:
//! what's being typed can't dismiss an alert.
//!
//! The main app runs it as a separate process
//! (`sauron --alert dark|light <button> [kind]`) and writes the title on the
//! first line of stdin and the details after it, then a line holding only
//! [`END`]. It keeps stdin open and sends each later alert as one line (see
//! [`send`]) while the window is up. With more than one alert, each has a
//! round button on the card's coloured top: the person picks any to read it,
//! and OK takes it away.
//!
//! On closing, the window prints `done` and the alerts the person dealt
//! with, by their place in the order they were sent (0 is the first), and
//! exits with [`SHOW_ACTIVITY`] when they asked to see the activity feed,
//! [`DISMISS_ALL`] when they dismissed every alert, and 0 otherwise.
use crate::{
    glass_card::{self, pill, soft, At, Band, Card as _, Event, Room, Stage, BUTTON_H},
    icons::{icon, Icon},
    theme::{alpha, fill, mix, pad, rail, serif_font, ui_font},
};
use iced::{
    alignment,
    font::Weight,
    futures::channel::mpsc::{unbounded, UnboundedSender},
    widget::{
        button, canvas, column, container, mouse_area, row, scrollable, stack, text, Column, Space,
    },
    Alignment, Color, Element, Length, Point, Rectangle, Size, Subscription, Task, Theme,
};
use std::{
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
#[derive(Clone, Debug)]
pub struct Item {
    /// Its place in the order the main app sent alerts (0 is the first).
    idx: usize,
    kind: Kind,
    title: String,
    detail: String,
    /// The main button's text ("OK", or "Leave it running").
    button: String,
    arrived: Instant,
    /// Shown at least once (it has no dot).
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
pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

pub fn unescape(s: &str) -> String {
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
    Camera,
    Mic,
    Program,
}

/// The camera and the microphone, which the icon font doesn't have: drawn
/// with its lines, on its 24-point grid.
struct Drawn {
    mic: bool,
    color: Color,
}

impl<M> canvas::Program<M> for Drawn {
    type State = ();

    fn draw(
        &self,
        _: &(),
        pen: &iced::Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{LineCap, LineJoin, Path, Stroke};
        let mut frame = canvas::Frame::new(pen, bounds.size());
        frame.scale(bounds.width / 24.);
        let at = Point::new;
        let path = Path::new(|p| {
            if self.mic {
                p.rounded_rectangle(at(9., 2.), Size::new(6., 13.), 3.0.into());
                p.move_to(at(5., 10.));
                p.bezier_curve_to(at(5., 19.3), at(19., 19.3), at(19., 10.));
                p.move_to(at(12., 17.));
                p.line_to(at(12., 21.));
                p.move_to(at(8., 21.));
                p.line_to(at(16., 21.));
            } else {
                p.rounded_rectangle(at(3., 6.), Size::new(12., 12.), 2.0.into());
                p.move_to(at(15., 10.));
                p.line_to(at(21., 7.));
                p.line_to(at(21., 17.));
                p.line_to(at(15., 14.));
            }
        });
        let stroke = Stroke::default()
            .with_color(self.color)
            .with_width(2. * bounds.width / 24.)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        frame.stroke(&path, stroke);
        vec![frame.into_geometry()]
    }
}

impl Kind {
    fn parse(s: &str) -> Self {
        match s {
            "screen" => Kind::Screen,
            "camera" => Kind::Camera,
            "microphone" => Kind::Mic,
            "program" => Kind::Program,
            _ => Kind::Remote,
        }
    }
    /// Its sign, `size` points across.
    fn sign<'a>(self, size: f32, color: Color) -> Element<'a, Msg> {
        let glyph = match self {
            Kind::Remote => Icon::Desktop,
            Kind::Screen => Icon::ScreenShare,
            Kind::Program => Icon::AlertTriangle,
            Kind::Camera | Kind::Mic => {
                let drawn = Drawn {
                    mic: self == Kind::Mic,
                    color,
                };
                return canvas(drawn).width(size).height(size).into();
            }
        };
        icon(glyph, size as u16).color(color).into()
    }
    fn label(self) -> &'static str {
        match self {
            Kind::Remote => "Remote access",
            Kind::Screen => "Your screen",
            Kind::Camera => "Camera",
            Kind::Mic => "Microphone",
            Kind::Program => "Screen sharing",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Window(Event),
    /// A later alert came in.
    Came(Item),
    /// OK on the alert on show.
    Ok,
    Activity,
    DismissAll,
    /// Show this alert (its place in the row).
    Pick(usize),
    /// The details were scrolled this far.
    Scrolled(f32),
    /// Pressed outside the buttons: move the window.
    Drag,
    /// Time passed: "4 min ago".
    Tick,
}

impl From<Event> for Msg {
    fn from(event: Event) -> Self {
        Msg::Window(event)
    }
}

/// The card, its coloured top, and the parts under it, in points.
const CARD_W: f32 = 420.;
const HERO_H: f32 = 128.;
const SIDE: f32 = 22.;
const RADIUS: f32 = 24.;
const TOP: f32 = 16.;
const GAP: f32 = 16.;
const BOTTOM: f32 = 20.;
const TITLE_H: f32 = 29.;
const LINE_H: f32 = 18.;
/// Lines of title at most, and of details before they scroll.
const TITLE_LINES: usize = 4;
const DETAIL_LINES: usize = 10;
const TALLEST: f32 = HERO_H
    + TOP
    + TITLE_LINES as f32 * TITLE_H
    + 6.
    + DETAIL_LINES as f32 * LINE_H
    + GAP
    + BUTTON_H
    + BOTTOM;
/// An alert's round button, and how many fit in the row.
const TAB: f32 = 34.;
const TABS: usize = 6;
/// A second press this soon after OK was meant for the alert before.
const TWICE: Duration = Duration::from_millis(450);

const ROOM: Room = Room {
    width: CARD_W,
    tallest: TALLEST,
    radius: RADIUS,
    side: SIDE,
    at: At::Middle,
    // More solid than the other windows: an alert is read over anything.
    tint: (219, 230),
};

struct Popup {
    stage: Stage<Msg>,
    /// The alerts still open, in the order they came.
    items: Vec<Item>,
    /// The alert on show.
    sel: usize,
    scrolled: f32,
    /// When OK last took an alert away.
    ok_at: Option<Instant>,
}

/// "just now", "4 min ago", "2 h ago".
fn when(t: Instant) -> String {
    match t.elapsed().as_secs() / 60 {
        0 => "just now".into(),
        m if m < 60 => format!("{m} min ago"),
        m => format!("{} h ago", m / 60),
    }
}

/// The details' scroller, to find it again.
fn detail_id() -> iced::widget::Id {
    iced::widget::Id::new("alert-detail")
}

/// Which `TABS` of `all` alerts have a button, with `sel` among them.
fn tabs(all: usize, sel: usize) -> std::ops::Range<usize> {
    let from = (sel + 1).saturating_sub(TABS).min(all.saturating_sub(TABS));
    from..(from + TABS).min(all)
}

impl Popup {
    fn new(first: Item, dark: bool, calm: bool, out: UnboundedSender<Msg>) -> Self {
        Self {
            stage: Stage::new(ROOM, dark, calm, out),
            items: vec![Item {
                seen: true,
                ..first
            }],
            sel: 0,
            scrolled: 0.,
            ok_at: None,
        }
    }

    fn shown(&self) -> &Item {
        &self.items[self.sel.min(self.items.len() - 1)]
    }

    fn title(&self) -> Vec<String> {
        at_most(wrap(&self.shown().title, TITLE_WIDTH), Some(TITLE_LINES))
    }

    /// The details' lines, and the room they get.
    fn detail(&self) -> (Vec<String>, f32) {
        let lines = wrap(&self.shown().detail, DETAIL_WIDTH);
        let room = lines.len().min(DETAIL_LINES) as f32 * LINE_H;
        (lines, room)
    }

    fn select(&mut self, i: usize) {
        self.go(|popup| {
            popup.sel = i;
            popup.items[i].seen = true;
            popup.scrolled = 0.;
        });
    }

    /// Every alert left is done: fold away, noting what was chosen in
    /// `flag` (Show activity, Dismiss all), if anything.
    fn finish(&mut self, flag: Option<&AtomicBool>) -> Task<Msg> {
        if let Some(flag) = flag {
            flag.store(true, Ordering::Relaxed);
        }
        DONE.lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(self.items.iter().map(|it| it.idx));
        self.leave()
    }

    /// The coloured top: the kind of alert drawn large, and with several, a
    /// round button for each.
    fn hero(&self) -> Element<'_, Msg> {
        let accent = self.stage.colors().accent;
        let cur = self.shown();
        let back = container(Space::new().width(CARD_W).height(HERO_H)).style(move |_: &Theme| {
            let side = iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2))
                .add_stop(0., mix(accent, Color::BLACK, 0.4))
                .add_stop(1., mix(accent, Color::BLACK, 0.1));
            container::Style {
                background: Some(iced::Gradient::Linear(side).into()),
                border: iced::Border {
                    radius: iced::border::top(RADIUS),
                    ..Default::default()
                },
                ..Default::default()
            }
        });
        let sign = container(cur.kind.sign(112., alpha(Color::WHITE, 0.24)))
            .width(CARD_W)
            .height(HERO_H)
            .padding(pad(0., 16., 0., 0.))
            .align_x(alignment::Horizontal::Right)
            .align_y(alignment::Vertical::Center);
        let said = |s: String, weight, a| {
            text(s)
                .size(13)
                .font(ui_font(weight))
                .color(alpha(Color::WHITE, a))
                .wrapping(text::Wrapping::None)
        };
        let mut words = column![
            said(cur.kind.label().into(), Weight::Semibold, 1.),
            said(when(cur.arrived), Weight::Medium, 0.85),
        ]
        .spacing(2);
        if self.items.len() > 1 {
            words = words
                .push(Space::new().height(Length::Fill))
                .push(self.tabs());
        }
        let words = container(words)
            .width(CARD_W)
            .height(HERO_H)
            .padding(pad(16., SIDE, 14., SIDE));
        stack![back, sign, words].into()
    }

    fn tabs(&self) -> Element<'_, Msg> {
        let shown = tabs(self.items.len(), self.sel);
        let accent = self.stage.colors().accent;
        let mut all = row![].spacing(8).align_y(Alignment::Center);
        for i in shown.clone() {
            let (it, picked) = (&self.items[i], i == self.sel);
            let ink = if picked {
                mix(accent, Color::BLACK, 0.4)
            } else {
                Color::WHITE
            };
            let face = button(
                container(it.kind.sign(18., ink))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(TAB)
            .height(TAB)
            .padding(0)
            .on_press(Msg::Pick(i))
            .style(move |_: &Theme, status| {
                let a = match status {
                    _ if picked => 1.,
                    button::Status::Hovered => 0.34,
                    button::Status::Pressed => 0.42,
                    _ => 0.2,
                };
                button::Style {
                    background: Some(alpha(Color::WHITE, a).into()),
                    border: iced::Border {
                        radius: (TAB / 2.).into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            });
            // Not read yet: a dot at its corner.
            let dot = if it.seen { 0. } else { 1. };
            let dot = container(
                container(Space::new().width(8).height(8))
                    .style(fill(alpha(Color::WHITE, dot), 4.)),
            )
            .width(TAB)
            .align_x(alignment::Horizontal::Right);
            all = all.push(stack![face, dot]);
        }
        let more = self.items.len() - shown.len();
        if more > 0 {
            all = all.push(
                text(format!("+{more}"))
                    .size(13)
                    .font(ui_font(Weight::Semibold))
                    .color(Color::WHITE),
            );
        }
        all.into()
    }
}

impl glass_card::Card for Popup {
    type Msg = Msg;
    const TITLE: &'static str = "Sauron alert";
    const ID: &'static str = "sauron";

    fn stage(&self) -> &Stage<Msg> {
        &self.stage
    }

    fn stage_mut(&mut self) -> &mut Stage<Msg> {
        &mut self.stage
    }

    fn height(&self) -> f32 {
        let title = self.title().len() as f32 * TITLE_H;
        HERO_H + TOP + title + 6. + self.detail().1 + GAP + BUTTON_H + BOTTOM
    }

    fn bands(&self) -> Vec<Band> {
        let band = |y, h| Band { y, h };
        let title = self.title().len() as f32 * TITLE_H;
        let (y, detail) = (HERO_H + TOP, self.detail().1);
        let mut all = vec![band(0., HERO_H), band(y, title)];
        if detail > 0. {
            all.push(band(y + title + 6., detail));
        }
        all.push(band(y + title + 6. + detail + GAP, BUTTON_H));
        all
    }

    fn scrolled(&self) -> Option<(iced::widget::Id, f32)> {
        Some((detail_id(), self.scrolled))
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        // On its way out, only its pictures and its end matter.
        if self.stage.leaving() && !matches!(msg, Msg::Window(_)) {
            return Task::none();
        }
        match msg {
            Msg::Window(event) => return self.heard(event),
            Msg::Came(item) => {
                // It waits its turn: what's being read stays.
                if self.items.len() <= MAX_WAITING {
                    self.go(|popup| popup.items.push(item));
                }
            }
            Msg::Pick(i) => {
                if i < self.items.len() && i != self.sel {
                    self.select(i);
                }
            }
            Msg::Ok => {
                if self.ok_at.is_some_and(|at| at.elapsed() < TWICE) {
                    return Task::none();
                }
                if self.items.len() == 1 {
                    return self.finish(None);
                }
                self.ok_at = Some(Instant::now());
                self.go(|popup| {
                    let done = popup.items.remove(popup.sel);
                    DONE.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(done.idx);
                    popup.sel = popup.sel.min(popup.items.len() - 1);
                    popup.items[popup.sel].seen = true;
                    popup.scrolled = 0.;
                });
            }
            Msg::DismissAll => return self.finish(Some(&ALL)),
            Msg::Activity => return self.finish(Some(&ACTIVITY)),
            Msg::Scrolled(y) => self.scrolled = y,
            Msg::Drag => self.stage.drag(),
            Msg::Tick => {}
        }
        Task::none()
    }

    fn watch(&self) -> Subscription<Msg> {
        iced::time::every(Duration::from_secs(20)).map(|_| Msg::Tick)
    }

    fn words(&self) -> Element<'_, Msg> {
        let k = self.stage.colors();
        let soft = soft(k);
        let mut title = Column::new();
        for line in self.title() {
            title = title.push(
                container(
                    text(line)
                        .size(23)
                        .font(serif_font())
                        .color(k.text)
                        .wrapping(text::Wrapping::None),
                )
                .height(TITLE_H),
            );
        }
        let (lines, room) = self.detail();
        let scrolls = lines.len() > DETAIL_LINES;
        let mut detail = Column::new().width(Length::Fill);
        for line in lines {
            detail = detail.push(
                container(
                    text(line)
                        .size(13)
                        .color(soft)
                        .wrapping(text::Wrapping::None),
                )
                .height(LINE_H),
            );
        }
        let detail: Element<'_, Msg> = if scrolls {
            crate::wheel::glide(
                scrollable(detail)
                    .id(detail_id())
                    .on_scroll(|at| Msg::Scrolled(at.absolute_offset().y))
                    .style(rail(k))
                    .height(room)
                    .width(Length::Fill),
                self.stage.calm,
            )
        } else {
            detail.into()
        };
        let mut buttons = row![
            pill(k, &self.shown().button, Msg::Ok, true, 14.),
            pill(k, "Show activity", Msg::Activity, false, 14.),
        ]
        .spacing(8);
        if self.items.len() > 1 {
            buttons = buttons.push(Space::new().width(Length::Fill)).push(pill(
                k,
                "Dismiss all",
                Msg::DismissAll,
                false,
                14.,
            ));
        }
        let body = column![
            title,
            Space::new().height(6),
            detail,
            Space::new().height(GAP),
            buttons
        ];
        let card = column![
            self.hero(),
            container(body).padding(pad(TOP, SIDE, BOTTOM, SIDE))
        ];
        mouse_area(card).on_press(Msg::Drag).into()
    }
}

/// Characters per line of the title (large serif) and of the detail.
const TITLE_WIDTH: usize = 30;
const DETAIL_WIDTH: usize = 58;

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

/// The first `most` lines, the last one ending in "…" when more follow.
pub fn at_most(mut lines: Vec<String>, most: Option<usize>) -> Vec<String> {
    if let Some(most) = most.filter(|&m| m > 0 && lines.len() > m) {
        lines.truncate(most);
        let last = &mut lines[most - 1];
        let kept = last.trim_end_matches([' ', ',', '.', ';', '(', '·']).len();
        last.truncate(kept);
        last.push('…');
    }
    lines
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
fn read_alert(out: UnboundedSender<Msg>) -> Option<(String, String)> {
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
                            let _ = out.unbounded_send(Msg::Came(item));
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
    let calm = glass_card::from_app();
    let (out, heard) = unbounded();
    let Some(first) = read_alert(out.clone())
        .and_then(|(title, detail)| Item::new(0, kind, button, &title, &detail))
    else {
        return ExitCode::FAILURE;
    };
    let run = glass_card::run(Popup::new(first, mode == "dark", calm, out), heard);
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
/// camera, microphone, program), which gives it its sign.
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
    calm: bool,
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
        .env("SAURON_REDUCE_MOTION", if calm { "1" } else { "0" })
        .env("ICED_BACKEND", glass_card::BACKEND)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not open the alert window: {e}"))?;
    // Its glass reads the screen: not a screenshot to alert about.
    let _own = sauron::screenshots::own_card(&child);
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
        // In one go: written in pieces, a window that closes after the first
        // would make the rest fail.
        let sent = stdin.write_all(format!("{message}\n{END}\n").as_bytes());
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

    fn item(idx: usize, title: &str, detail: &str) -> Item {
        Item::new(idx, "camera", "Leave it running", title, detail).unwrap()
    }

    fn popup(detail: &str) -> Popup {
        let first = item(0, "Your camera turned on", detail);
        Popup::new(first, true, true, unbounded().0)
    }

    #[test]
    fn the_card_is_as_tall_as_it_says_whatever_the_text() {
        use crate::glass_card::tests::{as_tall_as_said, words_end_as_they_stand};
        for detail in ["", "Zen is using it.", &"word ".repeat(200)] {
            let mut p = popup(detail);
            as_tall_as_said(&p);
            for i in 1..9 {
                let _ = p.update(Msg::Came(item(i, &"A long title ".repeat(20), detail)));
            }
            as_tall_as_said(&p);
            let _ = p.update(Msg::Pick(8));
            as_tall_as_said(&p);
            words_end_as_they_stand(p);
        }
    }

    #[test]
    fn ok_takes_one_alert_away_and_a_double_click_no_more() {
        let mut p = popup("");
        for i in 1..4 {
            let _ = p.update(Msg::Came(item(i, "Another", "")));
        }
        // A new alert waits: what's being read stays on show.
        assert_eq!((p.shown().idx, p.items[1].seen), (0, false));
        let _ = p.update(Msg::Pick(2));
        assert_eq!((p.shown().idx, p.shown().seen), (2, true));
        let _ = p.update(Msg::Ok);
        let _ = p.update(Msg::Ok);
        let left: Vec<usize> = p.items.iter().map(|it| it.idx).collect();
        assert_eq!((left, p.shown().idx), (vec![0, 1, 3], 3));
        p.ok_at = None;
        let _ = p.update(Msg::Ok);
        assert_eq!((p.items.len(), p.shown().idx), (2, 1));
        assert!(!p.stage.leaving());
        let _ = p.update(Msg::DismissAll);
        assert!(p.stage.leaving());
    }

    #[test]
    fn the_alert_on_show_always_has_its_button() {
        for all in 1..12 {
            for sel in 0..all {
                let shown = tabs(all, sel);
                assert!(shown.contains(&sel) && shown.len() == all.min(TABS));
            }
        }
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
                match show(&path, true, false, &ALERT, &Feed::default()).map(|(c, _)| c) {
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
        assert!(show(&dir.join("missing"), true, false, &ALERT, &Feed::default()).is_err());
    }
}
