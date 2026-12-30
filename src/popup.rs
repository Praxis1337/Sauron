//! The alert window: a card on live glass ([`glass_card`]) in the middle of
//! the screen, above everything, so an alert reaches the person even when
//! Sauron is minimised or behind other windows. It never takes the keyboard:
//! what's being typed can't dismiss an alert.
//!
//! The main app runs it as a separate process
//! (`sauron --alert dark|light [kind]`) and writes the title on the first
//! line of stdin, what happened on the second, and each fact after them (its
//! name, a tab, its value), then a line holding only [`END`]. It keeps stdin
//! open and sends each later alert as one line (see [`send`]) while the
//! window is up. With more than one alert, the card says which one it is
//! ("1 of 3") and Next shows another; OK takes the one on show away.
//!
//! On closing, the window prints `done` and the alerts the person dealt
//! with, by their place in the order they were sent (0 is the first), and
//! exits with [`SHOW_ACTIVITY`] when they asked to see the activity,
//! [`DISMISS_ALL`] when they dismissed every alert, and 0 otherwise.
use crate::{
    app::{
        halo::Place,
        signs::{self, Light, Sign},
    },
    glass_card::{self, pill, soft, At, Band, Card as _, Event, Room, Stage, BUTTON_H},
    theme::{alpha, boxed, link_paint, pad, serif_font, ui_font},
};
use iced::{
    alignment,
    font::Weight,
    futures::channel::mpsc::{unbounded, UnboundedSender},
    widget::{button, column, container, image, mouse_area, row, text, Column, Space, Stack},
    Alignment, Color, Element, Length, Subscription, Task, Theme,
};
use std::{
    cell::RefCell,
    io::{BufRead, Read, Write},
    path::Path,
    process::{ChildStdin, ExitCode, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// Exit status meaning "see the activity".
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
    /// See the activity, in Sauron.
    Activity,
    /// Dismiss every alert.
    DismissAll,
}

/// One alert in the window.
#[derive(Clone, Debug)]
pub struct Item {
    /// Its place in the order the main app sent alerts (0 is the first).
    idx: usize,
    sign: Sign,
    title: String,
    says: String,
    facts: Vec<(String, String)>,
}

impl Item {
    /// `detail` is what happened, then a line for each fact ([`detail`]).
    fn new(idx: usize, kind: &str, title: &str, detail: &str) -> Option<Self> {
        let title = title.trim().to_owned();
        let (mut says, mut facts) = (String::new(), Vec::new());
        for line in detail.lines() {
            match line.split_once('\t') {
                Some((name, value)) => facts.push((name.to_owned(), value.to_owned())),
                None if says.is_empty() => says = line.trim().to_owned(),
                None => says = format!("{says} {}", line.trim()),
            }
        }
        (!title.is_empty()).then_some(Item {
            idx,
            sign: sign(kind),
            title,
            says,
            facts,
        })
    }
}

/// The sign for a kind of alert.
fn sign(kind: &str) -> Sign {
    match kind {
        "person" => Sign::Person,
        "camera" => Sign::Camera,
        "microphone" => Sign::Mic,
        "program" => Sign::App,
        _ => Sign::Screen,
    }
}

/// What happened and its facts, as [`Item::new`] reads them.
fn detail(alert: &Alert) -> String {
    // A name from another computer can't add a line of its own.
    let plain = |s: &str| s.replace(char::is_control, " ");
    let mut out = plain(alert.says);
    for (name, value) in alert.facts {
        out.push_str(&format!("\n{}\t{}", plain(name), plain(value)));
    }
    out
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

/// A later alert as one line: `alert`, kind, nothing (it was the button's
/// name), title, detail.
fn alert_line(kind: &str, title: &str, detail: &str) -> String {
    format!(
        "alert\t{}\t\t{}\t{}\n",
        escape(kind),
        escape(title),
        escape(detail)
    )
}

fn parse_alert_line(line: &str, idx: usize) -> Option<Item> {
    let mut f = line.trim_end_matches('\n').split('\t');
    if f.next()? != "alert" {
        return None;
    }
    let (kind, _, title, detail) = (f.next()?, f.next()?, f.next()?, f.next()?);
    Item::new(idx, &unescape(kind), &unescape(title), &unescape(detail))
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
    /// Show the next one.
    Next,
    /// Show or hide the details.
    More,
    /// The details were scrolled this far.
    Scrolled(f32),
    /// Pressed outside the buttons: move the window.
    Drag,
}

impl From<Event> for Msg {
    fn from(event: Event) -> Self {
        Msg::Window(event)
    }
}

/// The card and its parts, in points.
const CARD_W: f32 = 420.;
const SIDE: f32 = 24.;
const RADIUS: f32 = 24.;
const EDGE: f32 = 16.;
/// The room its sign has, and how far down the light reaches.
const TOP: f32 = 104.;
const LIT: f32 = 190.;
const SIGN: u16 = 48;
const GAP: f32 = 18.;
const BOTTOM: f32 = 20.;
const TITLE_H: f32 = 29.;
const LINE_H: f32 = 19.;
/// "1 of 3".
const COUNT_H: f32 = 20.;
const FACT_H: f32 = 22.;
/// The gap over the sentence, over "1 of 3" and over the details.
const UNDER: f32 = 6.;
const OVER: f32 = 12.;
/// How far the light may go on under the words: clear of what follows, as
/// each part of a moving card is laid down on its own.
const PAST: f32 = 8.;
/// Lines of title and of what happened at most, and of details before they
/// scroll.
const TITLE_LINES: usize = 4;
const SAYS_LINES: usize = 5;
const FACT_LINES: usize = 9;
const TALLEST: f32 = EDGE
    + TOP
    + TITLE_LINES as f32 * TITLE_H
    + UNDER
    + SAYS_LINES as f32 * LINE_H
    + OVER
    + COUNT_H
    + OVER
    + FACT_LINES as f32 * FACT_H
    + GAP
    + BUTTON_H
    + BOTTOM;
/// A second press this soon after OK was meant for the alert before.
const TWICE: Duration = Duration::from_millis(450);
/// A press this soon after a button became another was meant for the first.
pub const TURNS: Duration = Duration::from_millis(700);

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
    /// Its details are open.
    more: bool,
    scrolled: f32,
    /// When OK last took an alert away.
    ok_at: Option<Instant>,
    /// When "Dismiss all" took the place of "See activity".
    turned_at: Option<Instant>,
    /// Its light, and how tall that was drawn.
    lit: RefCell<Option<(f32, image::Handle)>>,
}

/// The details' scroller, to find it again.
fn detail_id() -> iced::widget::Id {
    iced::widget::Id::new("alert-detail")
}

/// One line of the details.
enum Fact {
    /// A name, and its value at the right.
    Pair(String, String),
    /// A part of a value too long for that, under its name.
    Long(String),
}

fn fact_lines(facts: &[(String, String)]) -> Vec<Fact> {
    let mut out = Vec::new();
    for (name, value) in facts {
        if name.chars().count() + value.chars().count() <= PAIR_WIDTH {
            out.push(Fact::Pair(name.clone(), value.clone()));
        } else {
            out.push(Fact::Pair(name.clone(), String::new()));
            out.extend(wrap(value, SAYS_WIDTH).into_iter().map(Fact::Long));
        }
    }
    out
}

impl Popup {
    fn new(first: Item, dark: bool, calm: bool, out: UnboundedSender<Msg>) -> Self {
        Self {
            stage: Stage::new(ROOM, dark, calm, out),
            items: vec![first],
            sel: 0,
            more: false,
            scrolled: 0.,
            ok_at: None,
            turned_at: None,
            lit: RefCell::new(None),
        }
    }

    fn shown(&self) -> &Item {
        &self.items[self.sel.min(self.items.len() - 1)]
    }

    fn title(&self) -> Vec<String> {
        at_most(
            balanced(&self.shown().title, TITLE_WIDTH),
            Some(TITLE_LINES),
        )
    }

    fn says(&self) -> Vec<String> {
        at_most(balanced(&self.shown().says, SAYS_WIDTH), Some(SAYS_LINES))
    }

    /// The open details' lines, and the room they get.
    fn facts(&self) -> (Vec<Fact>, f32) {
        if !self.more {
            return (Vec::new(), 0.);
        }
        let lines = fact_lines(&self.shown().facts);
        let room = lines.len().min(FACT_LINES) as f32 * FACT_H;
        (lines, room)
    }

    /// How far down the sign and what it says go.
    fn head(&self) -> f32 {
        let (title, says) = (self.title().len() as f32, self.says().len() as f32);
        let under = if says > 0. { UNDER } else { 0. };
        EDGE + TOP + title * TITLE_H + under + says * LINE_H
    }

    /// Its parts from the top: each with the gap over it, and its height.
    fn parts(&self) -> Vec<(f32, f32)> {
        let mut all = vec![(0., self.head())];
        if self.items.len() > 1 {
            all.push((OVER, COUNT_H));
        }
        let facts = self.facts().1;
        if facts > 0. {
            all.push((OVER, facts));
        }
        all.push((GAP, BUTTON_H));
        all
    }

    /// Every alert left is done: fold away, noting what was chosen in
    /// `flag` (See activity, Dismiss all), if anything.
    fn finish(&mut self, flag: Option<&AtomicBool>) -> Task<Msg> {
        if let Some(flag) = flag {
            flag.store(true, Ordering::Relaxed);
        }
        DONE.lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(self.items.iter().map(|it| it.idx));
        self.leave()
    }

    /// Only words, to press.
    fn link<'a>(&self, name: &'a str, msg: Msg) -> Element<'a, Msg> {
        let paint = link_paint(self.stage.colors(), false);
        button(
            container(text(name).size(13).font(ui_font(Weight::Semibold))).center_y(Length::Fill),
        )
        .height(Length::Fill)
        .padding(0)
        .on_press(msg)
        // It can always be pressed. In the picture of a moving card a button
        // doesn't know that yet, and would fade for as long as it moves.
        .style(move |theme: &Theme, status| {
            let status = match status {
                button::Status::Disabled => button::Status::Active,
                known => known,
            };
            paint(theme, status)
        })
        .into()
    }

    /// The sign over its light.
    fn sign(&self) -> Element<'_, Msg> {
        let side = signs::room(SIGN);
        let ink = Light::Amber.ink(self.stage.colors().dark);
        let sign = image(signs::picture(self.shown().sign, SIGN, 0., ink))
            .width(side)
            .height(side);
        // The thin ring round it, as in Sauron's own popups.
        let k = self.stage.colors();
        let ink = if k.dark {
            Color::from_rgb8(0xff, 0xe2, 0xd0)
        } else {
            k.accent
        };
        let wide = 2. * signs::RING;
        let ring = container(Space::new().width(wide).height(wide)).style(boxed(
            Color::TRANSPARENT,
            alpha(ink, 0.17),
            1.4,
            signs::RING,
        ));
        Stack::new()
            .width(Length::Fill)
            .height(TOP)
            .push(container(ring).center(Length::Fill))
            .push(container(sign).center(Length::Fill))
            .into()
    }

    /// The light, from the card's top.
    fn light(&self) -> Element<'_, Msg> {
        let height = LIT.min(self.head() + PAST).floor();
        let mut kept = self.lit.borrow_mut();
        if kept.as_ref().is_none_or(|(of, _)| *of != height) {
            let place = Place {
                width: CARD_W,
                height,
                cy: EDGE + TOP / 2.,
                spread: 1.,
            };
            let dark = self.stage.colors().dark;
            *kept = Some((height, signs::on_card(place, Light::Amber, dark)));
        }
        let light = kept.as_ref().map(|(_, light)| light.clone());
        light
            .map(|light| image(light).width(CARD_W).height(height).into())
            .unwrap_or_else(|| Space::new().into())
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
        self.parts().iter().map(|(gap, h)| gap + h).sum::<f32>() + BOTTOM
    }

    fn bands(&self) -> Vec<Band> {
        let mut y = 0.;
        let mut all: Vec<Band> = self
            .parts()
            .into_iter()
            .map(|(gap, h)| {
                let band = Band { y: y + gap, h };
                y += gap + h;
                band
            })
            .collect();
        all[0].h += PAST;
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
                    if self.items.len() == 1 {
                        self.turned_at = Some(Instant::now());
                    }
                    self.go(|popup| popup.items.push(item));
                }
            }
            Msg::Next => {
                let next = (self.sel + 1) % self.items.len();
                if next != self.sel {
                    self.go(|popup| popup.show(next));
                }
            }
            Msg::More => self.go(|popup| {
                popup.more = !popup.more;
                popup.scrolled = 0.;
            }),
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
                    popup.show(popup.sel.min(popup.items.len() - 1));
                });
            }
            Msg::DismissAll => {
                if self.turned_at.is_some_and(|at| at.elapsed() < TURNS) {
                    return Task::none();
                }
                return self.finish(Some(&ALL));
            }
            Msg::Activity => return self.finish(Some(&ACTIVITY)),
            Msg::Scrolled(y) => self.scrolled = y,
            Msg::Drag => self.stage.drag(),
        }
        Task::none()
    }

    fn watch(&self) -> Subscription<Msg> {
        Subscription::none()
    }

    fn words(&self) -> Element<'_, Msg> {
        let k = self.stage.colors();
        let soft = soft(k);
        let centred =
            |line: Element<'static, Msg>, h: f32| container(line).center_x(Length::Fill).height(h);
        // One part, however many alerts: what's under it keeps its place, so
        // open details stay scrolled where they were.
        let mut head = column![Space::new().height(EDGE), self.sign()].width(Length::Fill);
        for line in self.title() {
            let line = text(line)
                .size(23)
                .font(serif_font())
                .color(k.text)
                .wrapping(text::Wrapping::None);
            head = head.push(centred(line.into(), TITLE_H));
        }
        let says = self.says();
        if !says.is_empty() {
            head = head.push(Space::new().height(UNDER));
        }
        for line in says {
            let line = text(line)
                .size(13.5)
                .color(soft)
                .wrapping(text::Wrapping::None);
            head = head.push(centred(line.into(), LINE_H));
        }
        if self.items.len() > 1 {
            let count = text(format!("{} of {}", self.sel + 1, self.items.len()))
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(k.text);
            let count = row![count, self.link("Next ›", Msg::Next)]
                .spacing(10)
                .align_y(Alignment::Center);
            head = head
                .push(Space::new().height(OVER))
                .push(container(count).center_x(Length::Fill).height(COUNT_H));
        }
        let mut body = column![head];
        let (facts, room) = self.facts();
        if !facts.is_empty() {
            let scrolls = facts.len() > FACT_LINES;
            // Clear of the scroller's bar.
            let right = if scrolls { 12. } else { 0. };
            let mut list = Column::new()
                .width(Length::Fill)
                .padding(pad(0., right, 0., 0.));
            let words = |s: String, ink| text(s).size(13).color(ink).wrapping(text::Wrapping::None);
            for fact in facts {
                let line: Element<'_, Msg> = match fact {
                    Fact::Pair(name, value) => row![
                        words(name, soft),
                        Space::new().width(Length::Fill),
                        words(value, k.text),
                    ]
                    .into(),
                    Fact::Long(part) => words(part, k.text).into(),
                };
                list = list.push(container(line).width(Length::Fill).height(FACT_H));
            }
            body = body.push(Space::new().height(OVER));
            body = body.push(if scrolls {
                glass_card::scroller(k, detail_id(), list, room, Msg::Scrolled, self.stage.calm)
            } else {
                list.into()
            });
        }
        let mut buttons = row![].spacing(8).height(BUTTON_H);
        let details = !self.shown().facts.is_empty();
        if details {
            let name = if self.more { "Show less" } else { "Details" };
            buttons = buttons
                .push(self.link(name, Msg::More))
                .push(Space::new().width(Length::Fill));
        }
        // With several, what's left to do with all of them.
        buttons = buttons.push(if self.items.len() > 1 {
            pill(k, "Dismiss all", Msg::DismissAll, false, 16.)
        } else {
            pill(k, "See activity", Msg::Activity, false, 16.)
        });
        let buttons = container(buttons.push(pill(k, "OK", Msg::Ok, true, 20.)))
            .width(Length::Fill)
            .align_x(if details {
                alignment::Horizontal::Left
            } else {
                alignment::Horizontal::Center
            });
        let body = body
            .push(Space::new().height(GAP))
            .push(buttons)
            .width(Length::Fill)
            .padding(pad(0., SIDE, BOTTOM, SIDE));
        let card = Stack::new().push(body).push_under(self.light());
        mouse_area(card).on_press(Msg::Drag).into()
    }
}

impl Popup {
    /// Another alert is on show, its details closed.
    fn show(&mut self, i: usize) {
        self.sel = i;
        self.more = false;
        self.scrolled = 0.;
    }
}

/// Characters per line of the title (large serif), of what happened, and of
/// a fact with its name.
const TITLE_WIDTH: usize = 30;
const SAYS_WIDTH: usize = 50;
const PAIR_WIDTH: usize = 46;

/// `text` on as few lines as it takes, all about as long.
pub fn balanced(text: &str, width: usize) -> Vec<String> {
    let lines = wrap(text, width);
    let least = (width / 3..width)
        .map(|w| wrap(text, w))
        .find(|l| l.len() == lines.len());
    least.unwrap_or(lines)
}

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

/// Read the first alert from stdin: the title, then the rest, up to a line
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

/// Entry point for `sauron --alert <dark|light> [kind]`.
pub fn run(mode: &str, kind: &str) -> ExitCode {
    let calm = glass_card::from_app();
    let (out, heard) = unbounded();
    let Some(first) =
        read_alert(out.clone()).and_then(|(title, detail)| Item::new(0, kind, &title, &detail))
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

/// One alert: its title, what happened, the facts behind Details, and its
/// kind (remote, person, screen, camera, microphone, program), which gives
/// it its sign.
pub struct Alert<'a> {
    pub title: &'a str,
    pub says: &'a str,
    pub facts: &'a [(String, String)],
    pub kind: &'a str,
}

/// Send an alert to the open alert window, to wait behind the one on show.
/// False when no window is open (or it is closing): show it some other way.
pub fn send(feed: &Feed, alert: &Alert) -> bool {
    let mut feed = feed.lock().unwrap_or_else(|e| e.into_inner());
    let Some(stdin) = feed.as_mut() else {
        return false;
    };
    let line = alert_line(alert.kind, alert.title, &detail(alert));
    if line.len() as u64 > MAX_INPUT {
        let short = alert_line(alert.kind, alert.title, alert.says);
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
    let mut child = glass_card::command(program, calm)
        .args(["--alert", if dark { "dark" } else { "light" }, alert.kind])
        .env_remove("SAURON_LOGIN")
        .env_remove("SCREENGUARD_LOGIN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not open the alert window: {e}"))?;
    // Its glass reads the screen: not a screenshot to alert about.
    let _own = sauron::screenshots::own_card(&child);
    // Passed on stdin, not the command line, so other accounts can't read it in ps.
    // Never more than the window reads: a longer message would fill the pipe
    // and leave this waiting forever. Cut on a character boundary.
    let mut message = format!("{}\n{}", alert.title, detail(alert));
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
        Item::new(idx, "camera", title, detail).unwrap()
    }

    fn popup(detail: &str) -> Popup {
        let first = item(0, "Your camera turned on", detail);
        Popup::new(first, true, true, unbounded().0)
    }

    #[test]
    fn the_card_is_as_tall_as_it_says_whatever_the_text() {
        use crate::glass_card::tests::{as_tall_as_said, words_end_as_they_stand};
        let long = format!(
            "{}\nHow\tVNC\nCommand\t{}",
            "word ".repeat(200),
            "part ".repeat(150)
        );
        for detail in ["", "Zen is using it.\nRun by\tyou", &long] {
            let mut p = popup(detail);
            as_tall_as_said(&p);
            let _ = p.update(Msg::More);
            as_tall_as_said(&p);
            for i in 1..9 {
                let _ = p.update(Msg::Came(item(i, &"A long title ".repeat(20), detail)));
            }
            as_tall_as_said(&p);
            let _ = p.update(Msg::Next);
            as_tall_as_said(&p);
            let _ = p.update(Msg::More);
            as_tall_as_said(&p);
            assert!(p.height() <= TALLEST);
            words_end_as_they_stand(p);
        }
    }

    #[test]
    fn ok_is_the_last_button() {
        use crate::glass_card::tests::main_button_is_last;
        for detail in ["", "Zen is using it.\nRun by\tyou"] {
            let mut p = popup(detail);
            main_button_is_last(&p);
            let _ = p.update(Msg::Came(item(1, "Another", detail)));
            main_button_is_last(&p);
        }
    }

    #[test]
    fn ok_takes_one_alert_away_and_a_double_click_no_more() {
        let mut p = popup("");
        for i in 1..4 {
            let _ = p.update(Msg::Came(item(i, "Another", "")));
        }
        // A new alert waits: what's being read stays on show.
        assert_eq!(p.shown().idx, 0);
        let _ = p.update(Msg::Next);
        let _ = p.update(Msg::Next);
        assert_eq!(p.shown().idx, 2);
        let _ = p.update(Msg::Ok);
        let _ = p.update(Msg::Ok);
        let left: Vec<usize> = p.items.iter().map(|it| it.idx).collect();
        assert_eq!((left, p.shown().idx), (vec![0, 1, 3], 3));
        // After the last one, Next goes back to the first.
        let _ = p.update(Msg::Next);
        assert_eq!(p.shown().idx, 0);
        p.ok_at = None;
        let _ = p.update(Msg::Ok);
        assert_eq!((p.items.len(), p.shown().idx), (2, 1));
        assert!(!p.stage.leaving());
        // Pressed as the second one came in: meant for "See activity".
        let _ = p.update(Msg::DismissAll);
        assert!(!p.stage.leaving());
        p.turned_at = None;
        let _ = p.update(Msg::DismissAll);
        assert!(p.stage.leaving());
    }

    #[test]
    fn details_open_for_the_alert_on_show_only() {
        let mut p = popup("Zen is using it.\nRun by\tyou");
        let _ = p.update(Msg::Came(item(1, "Another", "Said\nHow\tSSH")));
        let closed = p.height();
        let _ = p.update(Msg::More);
        assert_eq!(p.height(), closed + OVER + FACT_H);
        let _ = p.update(Msg::Next);
        assert!(!p.more);
        // A long value goes under its name, whole.
        let long = "part ".repeat(40);
        let lines = fact_lines(&[("Command".into(), long.clone())]);
        assert!(
            matches!(&lines[0], Fact::Pair(name, value) if name == "Command" && value.is_empty())
        );
        let whole: Vec<&str> = lines[1..]
            .iter()
            .map(|l| match l {
                Fact::Long(part) => part.as_str(),
                Fact::Pair(..) => panic!("its own line"),
            })
            .collect();
        assert_eq!(whole.join(" "), long.trim());
    }

    const ALERT: Alert = Alert {
        title: "Title",
        says: "Said",
        facts: &[],
        kind: "remote",
    };

    #[test]
    fn later_alerts_survive_the_trip_on_one_line() {
        let facts = [("Command".to_owned(), "a\nb\tc".to_owned())];
        let sent = Alert {
            facts: &facts,
            ..ALERT
        };
        let line = alert_line("camera", "A\ttab\\", &detail(&sent));
        assert_eq!(line.matches('\n').count(), 1);
        let item = parse_alert_line(&line, 3).unwrap();
        assert_eq!((item.idx, item.sign), (3, Sign::Camera));
        assert_eq!((&*item.title, &*item.says), ("A\ttab\\", "Said"));
        // What another computer sent can't pass for a fact of its own.
        assert_eq!(item.facts, [("Command".to_owned(), "a b c".to_owned())]);
        assert!(parse_alert_line("waiting 3\n", 1).is_none());
        assert!(parse_alert_line("alert\tremote\tOK\t \tx\n", 1).is_none());
    }

    #[test]
    fn an_older_sauron_s_alert_still_reads() {
        let line = "alert\tscreen\tOK\tTitle\tVNC · 1.2.3.4\\nDetected now\n";
        let item = parse_alert_line(line, 1).unwrap();
        assert_eq!(item.says, "VNC · 1.2.3.4 Detected now");
        assert!(item.facts.is_empty());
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
