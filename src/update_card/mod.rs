//! The update card: a new release, offered in a window of its own in the
//! middle of the screen, on live frosted glass, so it reaches the person
//! even when Sauron's window is hidden.
//!
//! The main app runs it as a separate process
//! (`sauron --update-card dark|light`) and talks to it as [`link`] says.
//! Being a process of its own, it stays up while the update restarts
//! Sauron, and says when the new version runs. It never takes the keyboard
//! (override-redirect, like the note before an eye break), and waits for a
//! fullscreen window to be left before it shows.
mod glass;
pub mod link;
mod motion;

use crate::{
    icons::{icon, Icon},
    popup::wrap,
    theme::{alpha, fill, mix, pad, rail, serif_font, ui_font, Colors},
};
use glass::{window_size, Baked, Band, Glass, Layer, Look};
use iced::{
    advanced::{
        layout::{Limits, Node},
        renderer,
        widget::{tree, Operation, Tree, Widget},
        Clipboard, Layout, Shell,
    },
    alignment,
    font::Weight,
    futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender},
    mouse,
    widget::{
        button, column, container, image, operation::AbsoluteOffset, row, scrollable, text, Column,
        Space, Stack,
    },
    window, Alignment, Color, Element, Length, Rectangle, Size, Subscription, Task, Theme,
};
use link::{Offer, Say};
use sauron::{
    config::ThemeMode,
    updates::{DOWNLOADING, INSTALLING, RESTARTING},
};
use std::{
    cell::RefCell,
    io::Write,
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// The card, the room around it for its shadow, and its corners, in points.
const CARD_W: f32 = 460.;
const MARGIN: f32 = 28.;
const RADIUS: f32 = 24.;
/// The banner across its top.
const BANNER_H: f32 = 132.;
/// The parts under it.
const SIDE: f32 = 22.;
const TOP: f32 = 16.;
const BOTTOM: f32 = 20.;
const TITLE_H: f32 = 34.;
const LINE_H: f32 = 18.;
const BUTTON_H: f32 = 36.;
const GAP: f32 = 16.;
const BAR_H: f32 = 5.;
const NOTE_GAP: f32 = 9.;
/// How many characters fit on a line of notes, and of an error.
const NOTE_CHARS: usize = 56;
const ERROR_CHARS: usize = 60;
/// Before "What's new" is pressed: this many notes, of this many lines.
const FEW: usize = 3;
const FEW_LINES: usize = 2;
/// The most room the whole list takes before it scrolls.
const NOTES_MOST: f32 = 280.;
/// The tallest card: a banner, every note and the buttons. The window is
/// made to hold it.
const TALLEST: f32 = BANNER_H + TOP + TITLE_H + LINE_H + GAP + NOTES_MOST + GAP + BUTTON_H + BOTTOM;
const ERROR_LINES: usize = 4;
/// How long "You're on …" stays.
const DONE_FOR: Duration = Duration::from_secs(5);
/// How long the new copy gets to start once the old one is gone: it may
/// wait `RESTART_WAIT` for the old one's last exit steps.
const BACK_WITHIN: Duration = Duration::from_secs(sauron::shutdown::RESTART_WAIT.as_secs() + 15);
const TEXT: f32 = 13.;
const BAR_FRAME: Duration = Duration::from_millis(33);

/// Where a card this tall starts, in the room for the tallest: in the
/// middle, on a whole point.
fn top_of(height: f32) -> f32 {
    ((TALLEST - height) / 2.).floor()
}

/// The light on the bar now: how much of it is before the light, how long
/// the light is, and the whole bar. It stands still with Reduce motion.
fn light(started: Instant, calm: bool) -> (u16, u16, u16) {
    let t = if calm {
        0.5
    } else {
        let p = (started.elapsed().as_secs_f32() / 1.3).fract();
        1. - (1. - p).powi(3)
    };
    ((t * 66.) as u16 + 1, 33, 101)
}

/// Whether the glass is read now: at once when something changed, but never
/// more often than `follow`, and every `look` anyway.
struct Pace {
    follow: Duration,
    look: Duration,
    changed: bool,
    read_at: Option<Instant>,
}

impl Pace {
    fn new(follow: Duration, look: Duration) -> Self {
        Self {
            follow,
            look,
            changed: false,
            read_at: None,
        }
    }

    fn changed(&mut self) {
        self.changed = true;
    }

    fn next(&self) -> Instant {
        let wait = if self.changed { self.follow } else { self.look };
        self.read_at.map_or_else(Instant::now, |at| at + wait)
    }

    fn due(&self, now: Instant) -> bool {
        self.read_at.is_none() || now >= self.next()
    }

    fn read(&mut self, now: Instant) {
        self.changed = false;
        self.read_at = Some(now);
    }
}

#[derive(Clone, Debug)]
enum Msg {
    Opened(window::Id),
    /// The window's X11 id, and how many pixels a point is.
    Raw(u64, f32),
    From(Say),
    /// Sauron is gone.
    Alone,
    /// The new copy runs (or never came).
    Back(bool),
    Glass(Baked),
    /// Faded out.
    Gone,
    Leave,
    Update,
    Later,
    More,
    /// The notes were scrolled this far.
    Scrolled(f32),
    Frame,
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq)]
enum Now {
    Offer,
    /// Pressed Update, or the install is at this stage.
    Working(u8),
    Done,
    Failed(String),
    /// The new copy didn't start.
    Lost,
}

struct Card {
    dark: bool,
    calm: bool,
    offer: Offer,
    banner: Option<image::Handle>,
    now: Now,
    /// "What's new" was pressed: every note.
    more: bool,
    glass: Option<Glass>,
    baked: Option<Baked>,
    /// Counts what it has shown: a picture of an older turn isn't of this.
    turn: u32,
    /// What it showed before, until the first picture of the change is there.
    held: Option<image::Handle>,
    scrolled: f32,
    scale: f32,
    /// Draws the card's words into pictures, to move them.
    pen: RefCell<Option<iced::Renderer>>,
    out: UnboundedSender<Msg>,
    started: Instant,
    /// The process holding Sauron's one-copy lock when the card opened.
    old: Option<i32>,
    leaving: bool,
}

/// Print one line for the main app; it may be gone.
fn tell(word: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{word}").and_then(|_| out.flush());
}

/// Entry point for `sauron --update-card dark|light`.
pub fn run(mode: &str) -> ExitCode {
    let dark = mode != "light";
    if let Some(accent) = std::env::var("SAURON_ACCENT")
        .ok()
        .and_then(|v| sauron::config::Accent::from_name(&v))
    {
        crate::theme::set_accent(accent);
    }
    let calm = std::env::var_os("SAURON_REDUCE_MOTION").is_some_and(|v| v == "1");
    let mut input = std::io::BufReader::new(std::io::stdin());
    let Some(Say::Offer(offer)) = link::read_say(&mut input) else {
        return ExitCode::FAILURE;
    };
    // The rest is read as it comes, also while the card waits to show.
    let (out, heard) = unbounded();
    let gone = Arc::new(AtomicBool::new(false));
    {
        let (out, gone) = (out.clone(), Arc::clone(&gone));
        let reading = std::thread::Builder::new()
            .name("card link".into())
            .spawn(move || {
                while let Some(say) = link::read_say(&mut input) {
                    if say == Say::Close {
                        gone.store(true, Ordering::Relaxed);
                    }
                    let _ = out.unbounded_send(Msg::From(say));
                }
                gone.store(true, Ordering::Relaxed);
                let _ = out.unbounded_send(Msg::Alone);
            });
        if reading.is_err() {
            return ExitCode::FAILURE;
        }
    }
    if !glass::wait_for_fullscreen(|| gone.load(Ordering::Relaxed)) {
        return ExitCode::SUCCESS;
    }
    let card = Card::new(offer, dark, calm, out);
    let win = window::Settings {
        size: window_size(),
        resizable: false,
        decorations: false,
        transparent: true,
        level: window::Level::AlwaysOnTop,
        position: window::Position::SpecificWith(|window, screen| {
            iced::Point::new(
                (screen.width - window.width) / 2.,
                (screen.height - window.height) / 2.,
            )
        }),
        platform_specific: window::settings::PlatformSpecific {
            application_id: "sauron-update".into(),
            override_redirect: true,
        },
        ..Default::default()
    };
    let settings = iced::Settings {
        fonts: vec![std::borrow::Cow::Borrowed(crate::icons::FONT_BYTES)],
        default_font: card_font(),
        default_text_size: iced::Pixels(TEXT),
        ..Default::default()
    };
    let start: Mutex<Option<(Card, UnboundedReceiver<Msg>)>> = Mutex::new(Some((card, heard)));
    let run = iced::application(
        move || {
            let (card, heard) = start
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("the card starts once");
            (card, Task::run(heard, |m| m))
        },
        Card::update,
        Card::view,
    )
    .title(|_: &Card| "Sauron · Update".into())
    .theme(Card::theme)
    .style(|_, theme: &Theme| iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    })
    .subscription(Card::subscription)
    .settings(settings)
    .window(win)
    .run();
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn card_font() -> iced::Font {
    iced::Font::with_name(crate::theme::choose_fonts())
}

/// The notes' scroller, to find it again.
fn notes_id() -> iced::widget::Id {
    iced::widget::Id::new("card-notes")
}

/// Wait for a new copy of Sauron: one that isn't `old`.
fn back(old: Option<i32>, within: Duration) -> bool {
    let until = Instant::now() + within;
    while Instant::now() < until {
        if sauron::instance::holder().is_some_and(|pid| Some(pid) != old) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// A note as it's shown: its "Title: detail" title, and its lines.
struct Note {
    title: Option<String>,
    lines: Vec<String>,
}

impl Note {
    fn new(note: &str, most: Option<usize>) -> Self {
        let (title, detail) = match note.split_once(": ") {
            Some((t, d)) if t.chars().count() <= 40 => (Some(t.to_owned()), d),
            _ => (None, note),
        };
        let mut letters = detail.chars();
        let detail: String = letters
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(letters)
            .collect();
        Self {
            title,
            lines: at_most(wrap(&detail, NOTE_CHARS), most),
        }
    }

    fn height(&self) -> f32 {
        (usize::from(self.title.is_some()) + self.lines.len()) as f32 * LINE_H
    }
}

/// The first `most` lines, the last one ending in "…" when more follow.
fn at_most(mut lines: Vec<String>, most: Option<usize>) -> Vec<String> {
    if let Some(most) = most.filter(|&m| m > 0 && lines.len() > m) {
        lines.truncate(most);
        let last = &mut lines[most - 1];
        let kept = last.trim_end_matches([' ', ',', '.', ';', '(', '·']).len();
        last.truncate(kept);
        last.push('…');
    }
    lines
}

impl Card {
    fn new(offer: Offer, dark: bool, calm: bool, out: UnboundedSender<Msg>) -> Self {
        Self {
            dark,
            calm,
            banner: banner(&offer),
            offer,
            now: Now::Offer,
            more: false,
            glass: None,
            baked: None,
            turn: 0,
            held: None,
            scrolled: 0.,
            scale: 1.,
            pen: RefCell::new(None),
            out,
            started: Instant::now(),
            old: sauron::instance::holder(),
            leaving: false,
        }
    }

    fn colors(&self) -> Colors {
        Colors::new(if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        })
    }

    fn theme(&self) -> Theme {
        let k = self.colors();
        Theme::custom(
            "Sauron update",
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

    fn notes(&self) -> Vec<Note> {
        if self.more {
            let all = self.offer.notes.iter();
            return all.map(|n| Note::new(n, None)).collect();
        }
        let few = self.offer.notes.iter().take(FEW);
        few.map(|n| Note::new(n, Some(FEW_LINES))).collect()
    }

    /// Whether "What's new" has anything more to show.
    fn has_more(&self) -> bool {
        self.offer.notes.len() > FEW
            || self
                .offer
                .notes
                .iter()
                .any(|n| Note::new(n, None).lines.len() > FEW_LINES)
    }

    /// The notes' height as laid out, and the room they get.
    fn notes_height(&self) -> (f32, f32) {
        let notes = self.notes();
        let gaps = notes.len().saturating_sub(1) as f32 * NOTE_GAP;
        let all = notes.iter().map(Note::height).sum::<f32>() + gaps;
        (all, all.min(NOTES_MOST))
    }

    fn error_lines(&self) -> Vec<String> {
        match &self.now {
            Now::Failed(why) => at_most(wrap(why, ERROR_CHARS), Some(ERROR_LINES)),
            _ => Vec::new(),
        }
    }

    /// The card's height for what it shows. Every part has a set height, so
    /// the window can be made to fit before it's drawn.
    fn height(&self) -> f32 {
        let top = if self.banner.is_some() { BANNER_H } else { 0. } + TOP;
        let rest = match &self.now {
            Now::Offer => {
                let notes = self.notes_height().1;
                let notes = if notes > 0. { GAP + notes } else { 0. };
                LINE_H + notes + GAP + BUTTON_H
            }
            Now::Working(_) => LINE_H + GAP + BAR_H,
            Now::Done => LINE_H,
            Now::Lost => LINE_H + GAP + BUTTON_H,
            Now::Failed(_) => (self.error_lines().len() + 1) as f32 * LINE_H + GAP + BUTTON_H,
        };
        top + TITLE_H + rest + BOTTOM
    }

    /// The parts of what it shows, as they come in one after another.
    fn bands(&self) -> Vec<Band> {
        let band = |y, h, bar| Band { y, h, bar };
        let mut all = Vec::new();
        let mut top = TOP;
        if self.banner.is_some() {
            all.push(band(0., BANNER_H, false));
            top += BANNER_H;
        }
        let end = self.height() - BOTTOM;
        // What's last on the card, and what's between it and the words.
        let last = match &self.now {
            Now::Offer | Now::Failed(_) | Now::Lost => Some((BUTTON_H, false)),
            Now::Working(_) => Some((BAR_H, true)),
            Now::Done => None,
        };
        let rest = last.map_or(end, |(h, _)| end - h - GAP);
        let words = match &self.now {
            Now::Offer => TITLE_H + LINE_H,
            _ => rest - top,
        };
        all.push(band(top, words, false));
        let notes = top + words + GAP;
        if rest > notes {
            all.push(band(notes, rest - notes, false));
        }
        all.extend(last.map(|(h, bar)| band(end - h, h, bar)));
        all
    }

    /// What it shows as a picture, with its light on the bar or without.
    fn layer(&self, bar: bool) -> Layer {
        Layer {
            height: self.height(),
            bands: self.bands(),
            img: self.drawn(bar),
        }
    }

    fn drawn(&self, bar: bool) -> Option<tiny_skia::Pixmap> {
        use iced::advanced::{
            renderer::Headless, widget::operation::scrollable::scroll_to, Renderer as _,
        };
        let mut pen = self.pen.borrow_mut();
        if pen.is_none() {
            // Ready at once: it only waits for a graphics card.
            let new = std::pin::pin!(<iced::Renderer as Headless>::new(
                card_font(),
                iced::Pixels(TEXT),
                Some("tiny-skia"),
            ));
            let mut now = std::task::Context::from_waker(std::task::Waker::noop());
            if let std::task::Poll::Ready(made) = std::future::Future::poll(new, &mut now) {
                *pen = made;
            }
        }
        let pen = pen.as_mut()?;
        let size = window_size();
        let all = Rectangle::with_size(size);
        let mut words = self.words(bar);
        let mut tree = Tree::new(&words);
        let limits = Limits::new(Size::ZERO, size);
        let node = words.as_widget_mut().layout(&mut tree, pen, &limits);
        let mut scroll = scroll_to::<()>(
            notes_id(),
            AbsoluteOffset {
                x: None,
                y: Some(self.scrolled),
            },
        );
        words
            .as_widget_mut()
            .operate(&mut tree, Layout::new(&node), pen, &mut scroll);
        pen.reset(all);
        let style = renderer::Style {
            text_color: self.colors().text,
        };
        words.as_widget().draw(
            &tree,
            pen,
            &self.theme(),
            &style,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &all,
        );
        let px = |v: f32| (v * self.scale).round() as u32;
        let (w, h) = (px(size.width), px(size.height));
        let pixels = pen.screenshot(Size::new(w, h), self.scale, Color::TRANSPARENT);
        tiny_skia::Pixmap::from_vec(pixels, tiny_skia::IntSize::from_wh(w, h)?)
    }

    /// Show something else, moving there as the island does.
    fn show(&mut self, now: Now) {
        self.go(|card| card.now = now);
    }

    fn go(&mut self, change: impl FnOnce(&mut Self)) {
        if self.glass.is_none() {
            return change(self);
        }
        let from = self.moves(true);
        self.held = from.picture();
        change(self);
        self.scrolled = 0.;
        self.turn += 1;
        let to = self.moves(false);
        if let Some(glass) = &self.glass {
            glass.go(self.turn, from, Some(to));
        }
    }

    /// The layer to move; with Reduce motion only its size matters.
    fn moves(&self, bar: bool) -> Layer {
        if self.calm {
            return Layer {
                height: self.height(),
                bands: Vec::new(),
                img: None,
            };
        }
        self.layer(bar)
    }

    fn leave(&mut self) -> Task<Msg> {
        if std::mem::replace(&mut self.leaving, true) {
            return Task::none();
        }
        let from = self.moves(true);
        self.held = from.picture();
        self.turn += 1;
        match &self.glass {
            Some(glass) => {
                glass.go(self.turn, from, None);
                Task::none()
            }
            None => iced::exit(),
        }
    }

    /// Whether the card is still: its own words are on the glass, not a
    /// picture of them.
    fn still(&self) -> bool {
        let baked = self.baked.as_ref();
        baked.is_some_and(|b| b.turn == self.turn && !b.whole)
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        // On its way out, only its pictures and its end matter.
        if self.leaving && !matches!(msg, Msg::Glass(_) | Msg::Gone) {
            return Task::none();
        }
        match msg {
            Msg::Opened(id) => {
                return window::raw_id::<Msg>(id).then(move |raw| {
                    window::scale_factor(id).map(move |scale| Msg::Raw(raw, scale))
                });
            }
            Msg::Raw(id, scale) => {
                if self.glass.is_none() {
                    self.scale = scale;
                    let k = self.colors();
                    let look = Look {
                        dark: self.dark,
                        calm: self.calm,
                        scale,
                        light: k.accent,
                        track: track(k),
                        started: self.started,
                    };
                    self.glass = Glass::start(id as u32, self.moves(false), look, self.out.clone());
                    if self.glass.is_none() {
                        // Nothing to draw it on: Sauron hears the card
                        // failed, and offers the update in its own window.
                        std::process::exit(1);
                    }
                }
            }
            Msg::From(Say::Offer(offer)) => {
                // A newer release, but never under an install.
                if !matches!(self.now, Now::Working(_)) {
                    self.go(|card| {
                        card.banner = banner(&offer);
                        card.offer = offer;
                        card.now = Now::Offer;
                    });
                }
            }
            Msg::From(Say::Stage(stage)) => self.show(Now::Working(stage)),
            Msg::From(Say::Failed(why)) => self.show(Now::Failed(why)),
            Msg::From(Say::Close) => return self.leave(),
            Msg::Alone => {
                if self.now != Now::Working(RESTARTING) {
                    return self.leave();
                }
                let (old, out) = (self.old, self.out.clone());
                let waiting =
                    std::thread::Builder::new()
                        .name("card wait".into())
                        .spawn(move || {
                            let _ = out.unbounded_send(Msg::Back(back(old, BACK_WITHIN)));
                        });
                if waiting.is_err() {
                    return self.leave();
                }
            }
            Msg::Back(true) => {
                self.show(Now::Done);
                return Task::perform(async { tokio::time::sleep(DONE_FOR).await }, |()| {
                    Msg::Leave
                });
            }
            Msg::Back(false) => self.show(Now::Lost),
            Msg::Glass(baked) => {
                self.baked = Some(baked);
                if let Some(glass) = &self.glass {
                    glass.taken();
                }
            }
            Msg::Leave => return self.leave(),
            Msg::Gone => return iced::exit(),
            Msg::Update => {
                self.show(Now::Working(DOWNLOADING));
                tell("update");
            }
            Msg::Later => {
                tell("later");
                return self.leave();
            }
            Msg::More => {
                self.go(|card| card.more = !card.more);
            }
            Msg::Scrolled(y) => self.scrolled = y,
            Msg::Frame => {}
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Msg> {
        let opened = window::open_events().map(Msg::Opened);
        if self.calm || !self.still() || !matches!(self.now, Now::Working(_)) {
            return opened;
        }
        Subscription::batch([opened, iced::time::every(BAR_FRAME).map(|_| Msg::Frame)])
    }

    fn view(&self) -> Element<'_, Msg> {
        // Nothing until its glass is there: it never shows half made.
        let Some(baked) = &self.baked else {
            return Space::new().into();
        };
        let whole = |picture: &image::Handle| {
            image(picture.clone())
                .width(window_size().width)
                .height(window_size().height)
                .content_fit(iced::ContentFit::Fill)
        };
        let mut all = Stack::new().push(whole(&baked.handle)).push(Veil {
            words: self.words(true),
            hidden: !self.still(),
        });
        // Last, so the words under it keep their place in the stack.
        if let Some(held) = self.held.as_ref().filter(|_| !self.still() && !baked.whole) {
            all = all.push(whole(held));
        }
        all.into()
    }

    /// Everything on the glass, where it is in the window.
    fn words(&self, bar: bool) -> Element<'_, Msg> {
        let mut card = Column::new().width(CARD_W);
        if let Some(banner) = &self.banner {
            card = card.push(
                image(banner.clone())
                    .width(CARD_W)
                    .height(BANNER_H)
                    .content_fit(iced::ContentFit::Fill),
            );
        }
        card = card.push(container(self.body(bar)).padding(pad(TOP, SIDE, BOTTOM, SIDE)));
        let top = MARGIN + top_of(self.height());
        container(card).padding(pad(top, MARGIN, 0., MARGIN)).into()
    }

    /// Everything under the banner; without `bar`, room for the bar only.
    fn body(&self, bar: bool) -> Element<'_, Msg> {
        let k = self.colors();
        // Stronger than the app's grey: the glass may be over anything.
        let soft = mix(k.secondary, k.text, 0.35);
        let line = |s: String, color: Color| -> Element<'_, Msg> {
            container(text(s).size(13).color(color).wrapping(text::Wrapping::None))
                .height(LINE_H)
                .into()
        };
        let version = &self.offer.version;
        let (mark, title): (Option<(Icon, Color)>, String) = match &self.now {
            Now::Offer => (None, format!("Sauron {version} is ready")),
            Now::Working(INSTALLING) => (None, "Installing…".into()),
            Now::Working(RESTARTING) => (None, "Restarting Sauron…".into()),
            Now::Working(_) => (None, "Downloading…".into()),
            Now::Done => (
                Some((Icon::Check, k.success)),
                format!("You're on {version}"),
            ),
            Now::Failed(_) => (
                Some((Icon::AlertTriangle, k.danger)),
                "The update didn't install".into(),
            ),
            Now::Lost => (
                Some((Icon::AlertTriangle, k.warning)),
                "Sauron didn't come back".into(),
            ),
        };
        let mut head = row![].spacing(10).align_y(Alignment::Center);
        if let Some((glyph, color)) = mark {
            head = head.push(icon(glyph, 20).color(color));
        }
        let head = head.push(
            text(title)
                .size(26)
                .font(serif_font())
                .color(k.text)
                .wrapping(text::Wrapping::None),
        );
        let mut body = column![container(head)
            .height(TITLE_H)
            .align_y(alignment::Vertical::Top)];
        let gap = || Space::new().height(GAP);
        match &self.now {
            Now::Offer => {
                body = body.push(line(
                    "Takes a moment. Your files stay as they are.".into(),
                    soft,
                ));
                let (all, room) = self.notes_height();
                if room > 0. {
                    body = body
                        .push(gap())
                        .push(self.notes_list(k, soft, all > room, room));
                }
                let mut buttons = row![
                    pill(k, "Update", Msg::Update, true),
                    pill(k, "Later", Msg::Later, false),
                ]
                .spacing(8);
                if self.has_more() {
                    let word = if self.more { "Less" } else { "What's new" };
                    buttons = buttons.push(Space::new().width(Length::Fill)).push(pill(
                        k,
                        word,
                        Msg::More,
                        false,
                    ));
                }
                body = body.push(gap()).push(buttons);
            }
            Now::Working(_) => {
                body = body
                    .push(line("You can keep working.".into(), soft))
                    .push(gap())
                    .push(if bar {
                        self.bar(k)
                    } else {
                        Space::new().height(BAR_H).into()
                    });
            }
            Now::Done => {
                body = body.push(line("Sauron restarted and is running.".into(), soft));
            }
            Now::Failed(_) => {
                for l in self.error_lines() {
                    body = body.push(line(l, k.text));
                }
                body = body
                    .push(line("You still have your current version.".into(), soft))
                    .push(gap())
                    .push(
                        row![
                            pill(k, "Try again", Msg::Update, true),
                            pill(k, "Later", Msg::Later, false),
                        ]
                        .spacing(8),
                    );
            }
            Now::Lost => {
                body = body
                    .push(line(
                        "The update is installed. Open Sauron from your apps.".into(),
                        soft,
                    ))
                    .push(gap())
                    .push(pill(k, "Close", Msg::Leave, true));
            }
        }
        body.into()
    }

    fn notes_list(&self, k: Colors, soft: Color, scrolls: bool, room: f32) -> Element<'_, Msg> {
        let mut list = Column::new().spacing(NOTE_GAP).width(Length::Fill);
        for note in self.notes() {
            let mut words = Column::new();
            let titled = note.title.is_some();
            if let Some(title) = note.title {
                words = words.push(
                    container(
                        text(title)
                            .size(13)
                            .font(ui_font(Weight::Semibold))
                            .color(k.text)
                            .wrapping(text::Wrapping::None),
                    )
                    .height(LINE_H),
                );
            }
            for l in note.lines {
                let color = if titled { soft } else { k.text };
                words = words.push(
                    container(text(l).size(13).color(color).wrapping(text::Wrapping::None))
                        .height(LINE_H),
                );
            }
            let dot = container(Space::new().width(6).height(6)).style(fill(k.accent, 3.));
            list = list.push(row![container(dot).padding(pad(6., 0., 0., 0.)), words].spacing(10));
        }
        if scrolls {
            scrollable(list)
                .id(notes_id())
                .on_scroll(|at| Msg::Scrolled(at.absolute_offset().y))
                .style(rail(k))
                .height(room)
                .width(Length::Fill)
                .into()
        } else {
            list.into()
        }
    }

    /// Going on: a light running along a bar, still with Reduce motion.
    fn bar(&self, k: Colors) -> Element<'_, Msg> {
        let (lead, light, all) = light(self.started, self.calm);
        container(row![
            Space::new().width(Length::FillPortion(lead)),
            container(Space::new().width(Length::Fill).height(BAR_H))
                .width(Length::FillPortion(light))
                .style(fill(k.accent, BAR_H / 2.)),
            Space::new().width(Length::FillPortion(all - light - lead)),
        ])
        .width(Length::Fill)
        .height(BAR_H)
        .style(fill(track(k), BAR_H / 2.))
        .into()
    }
}

/// What the bar's light runs along.
fn track(k: Colors) -> Color {
    alpha(k.text, 0.14)
}

/// The card's words, not drawn while a picture of them moves in their
/// place. They're there all the same: a click already counts, and what was
/// scrolled stays so.
struct Veil<'a> {
    words: Element<'a, Msg>,
    hidden: bool,
}

impl Widget<Msg, Theme, iced::Renderer> for Veil<'_> {
    fn size(&self) -> Size<Length> {
        self.words.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, pen: &iced::Renderer, limits: &Limits) -> Node {
        self.words.as_widget_mut().layout(tree, pen, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        pen: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if !self.hidden {
            let words = self.words.as_widget();
            words.draw(tree, pen, theme, style, layout, cursor, viewport);
        }
    }

    fn tag(&self) -> tree::Tag {
        self.words.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.words.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.words.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.words.as_widget().diff(tree);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        pen: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let words = self.words.as_widget_mut();
        words.operate(tree, layout, pen, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        pen: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        let words = self.words.as_widget_mut();
        words.update(tree, event, layout, cursor, pen, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        pen: &iced::Renderer,
    ) -> mouse::Interaction {
        let words = self.words.as_widget();
        words.mouse_interaction(tree, layout, cursor, viewport, pen)
    }
}

impl<'a> From<Veil<'a>> for Element<'a, Msg> {
    fn from(veil: Veil<'a>) -> Self {
        Element::new(veil)
    }
}

/// A round button on the glass: the accent for the one to press, else a
/// veil that lets the glass through.
fn pill(k: Colors, word: &str, msg: Msg, main: bool) -> Element<'_, Msg> {
    let color = if main { Color::WHITE } else { k.text };
    let weight = if main {
        Weight::Semibold
    } else {
        Weight::Medium
    };
    button(
        container(text(word).size(13).font(ui_font(weight)).color(color))
            .height(Length::Fill)
            .align_y(alignment::Vertical::Center),
    )
    .height(BUTTON_H)
    .padding([0, 18])
    .on_press(msg)
    .style(move |_: &Theme, status| {
        let (hover, down) = (
            status == button::Status::Hovered,
            status == button::Status::Pressed,
        );
        let back = match (main, hover, down) {
            (true, _, true) => mix(k.accent, Color::BLACK, 0.12),
            (true, true, _) => mix(k.accent, Color::WHITE, 0.1),
            (true, ..) => k.accent,
            (false, _, true) => alpha(k.text, 0.24),
            (false, true, _) => alpha(k.text, 0.18),
            (false, ..) => alpha(k.text, 0.1),
        };
        button::Style {
            background: Some(back.into()),
            text_color: color,
            border: iced::Border {
                radius: (BUTTON_H / 2.).into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
    .into()
}

/// The release's banner, rounded like the card and melting into its glass
/// at the bottom.
fn banner(offer: &Offer) -> Option<image::Handle> {
    // Two pixels a point, so it lands on whole pixels beside the glass.
    let (w, h) = ((CARD_W * 2.) as u32, (BANNER_H * 2.) as u32);
    let mut rgba = crate::app::fit_banner(offer.banner.as_deref()?, w, h)?;
    crate::app::round_top_corners(&mut rgba, RADIUS * 2.);
    let from = h as f32 * 0.88;
    for (_, y, px) in rgba.enumerate_pixels_mut() {
        let gone = ((y as f32 - from) / (h as f32 - from)).clamp(0., 1.);
        px[3] = (f32::from(px[3]) * (1. - gone)) as u8;
    }
    Some(image::Handle::from_rgba(w, h, rgba.into_raw()))
}

#[cfg(test)]
mod tests;
