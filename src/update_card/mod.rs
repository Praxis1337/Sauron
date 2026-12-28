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
pub mod link;

use crate::{
    glass_card::{
        self, glass::wait_for_fullscreen, line, pill, soft, At, Band, Card as _, Event, Room,
        Stage, BAR_H, BUTTON_H,
    },
    icons::{icon, Icon},
    popup::{at_most, wrap},
    theme::{fill, pad, rail, serif_font, ui_font, Colors},
};
use iced::{
    alignment,
    font::Weight,
    futures::channel::mpsc::{unbounded, UnboundedSender},
    widget::{column, container, image, row, scrollable, text, Column, Space},
    Alignment, Color, Element, Length, Subscription, Task,
};
use link::{Offer, Say};
use sauron::updates::{DOWNLOADING, INSTALLING, RESTARTING};
use std::{
    io::Write,
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// The card and its corners, in points.
const CARD_W: f32 = 460.;
const RADIUS: f32 = 24.;
/// The banner across its top.
const BANNER_H: f32 = 132.;
/// The parts under it.
const SIDE: f32 = 22.;
const TOP: f32 = 16.;
const BOTTOM: f32 = 20.;
const TITLE_H: f32 = 34.;
const LINE_H: f32 = 18.;
const GAP: f32 = 16.;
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
const BAR_FRAME: Duration = Duration::from_millis(33);
/// How long the light takes to pass along the line.
const SHINE: f32 = 1.8;

const ROOM: Room = Room {
    width: CARD_W,
    tallest: TALLEST,
    radius: RADIUS,
    side: SIDE,
    at: At::Middle,
    tint: (184, 204),
};

#[derive(Clone, Debug)]
enum Msg {
    Window(Event),
    From(Say),
    /// Sauron is gone.
    Alone,
    /// The new copy runs (or never came).
    Back(bool),
    Leave,
    Update,
    Later,
    /// Hide the card; the install goes on.
    Hide,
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

impl From<Event> for Msg {
    fn from(event: Event) -> Self {
        Msg::Window(event)
    }
}

/// How far the download is.
#[derive(Default)]
struct Loaded {
    here: u64,
    /// 0 while it isn't known.
    all: u64,
    /// When the first bytes were heard of, and how many.
    since: Option<(Instant, u64)>,
    /// How much of the line is filled: it follows, without jumps.
    filled: f32,
    /// When the line's light began, once the card stood still.
    lit: Option<Instant>,
}

impl Loaded {
    fn part(&self) -> f32 {
        if self.all == 0 {
            return 0.;
        }
        (self.here as f64 / self.all as f64).min(1.) as f32
    }

    /// The line under the title.
    fn said(&self, now: Instant) -> String {
        let mb = |bytes: u64| bytes as f64 / 1e6;
        if self.here == 0 {
            return "Starting…".into();
        }
        if self.all == 0 {
            return format!("{:.1} MB so far", mb(self.here));
        }
        let done = format!("{:.1} of {:.1} MB", mb(self.here), mb(self.all));
        // How long is left, once its speed is known.
        let left = self.since.and_then(|(at, first)| {
            let passed = now.saturating_duration_since(at).as_secs_f64();
            let speed = self.here.saturating_sub(first) as f64 / passed;
            (passed >= 1. && speed > 0.).then(|| (self.all - self.here) as f64 / speed)
        });
        match left.map(|s| s.ceil() as u64) {
            None => done,
            Some(..=1) => format!("{done} · almost there"),
            Some(s @ ..=59) => format!("{done} · about {s} s left"),
            Some(s) => format!("{done} · about {} min left", s.div_ceil(60)),
        }
    }
}

struct Card {
    stage: Stage<Msg>,
    offer: Offer,
    banner: Option<image::Handle>,
    now: Now,
    loaded: Loaded,
    /// "What's new" was pressed: every note.
    more: bool,
    scrolled: f32,
    /// The process holding Sauron's one-copy lock when the card opened.
    old: Option<i32>,
}

/// Print one line for the main app; it may be gone.
fn tell(word: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{word}").and_then(|_| out.flush());
}

/// Entry point for `sauron --update-card dark|light`.
pub fn run(mode: &str) -> ExitCode {
    let dark = mode != "light";
    let calm = glass_card::from_app();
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
    if !wait_for_fullscreen(|| gone.load(Ordering::Relaxed)) {
        return ExitCode::SUCCESS;
    }
    match glass_card::run(Card::new(offer, dark, calm, out), heard) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// What a card opens with: the offer, or why it didn't install.
fn first(offer: &Offer) -> Now {
    offer.failed.clone().map_or(Now::Offer, Now::Failed)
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

impl Card {
    fn new(offer: Offer, dark: bool, calm: bool, out: UnboundedSender<Msg>) -> Self {
        Self {
            stage: Stage::new(ROOM, dark, calm, out),
            banner: banner(&offer),
            now: first(&offer),
            offer,
            loaded: Loaded::default(),
            more: false,
            scrolled: 0.,
            old: sauron::instance::holder(),
        }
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

    /// Show something else, moving there as the island does.
    fn show(&mut self, now: Now) {
        self.loaded.lit = None;
        self.shift(|card| card.now = now);
    }

    fn shift(&mut self, change: impl FnOnce(&mut Self)) {
        self.go(|card| {
            change(card);
            card.scrolled = 0.;
        });
    }

    /// Everything under the banner.
    fn body(&self) -> Element<'_, Msg> {
        let k = self.stage.colors();
        let soft = soft(k);
        let words = |s: String, color: Color| -> Element<'_, Msg> {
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
        let mut head = head.width(Length::Fill);
        if self.now == Now::Working(DOWNLOADING) && self.loaded.all > 0 {
            let part = format!("{}%", (self.loaded.part() * 100.) as u32);
            head = head.push(Space::new().width(Length::Fill)).push(
                text(part)
                    .size(26)
                    .font(serif_font())
                    .color(k.text)
                    .wrapping(text::Wrapping::None),
            );
        }
        let mut body = column![container(head)
            .height(TITLE_H)
            .align_y(alignment::Vertical::Top)];
        let gap = || Space::new().height(GAP);
        match &self.now {
            Now::Offer => {
                body = body.push(words(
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
                    pill(k, "Update", Msg::Update, true, 18.),
                    pill(k, "Later", Msg::Later, false, 18.),
                ]
                .spacing(8);
                if self.has_more() {
                    let word = if self.more { "Less" } else { "What's new" };
                    buttons = buttons.push(Space::new().width(Length::Fill)).push(pill(
                        k,
                        word,
                        Msg::More,
                        false,
                        18.,
                    ));
                }
                body = body.push(gap()).push(buttons);
            }
            Now::Working(stage) => {
                let (said, filled) = match *stage {
                    DOWNLOADING => (self.loaded.said(Instant::now()), self.loaded.filled),
                    _ => ("You can keep working.".into(), 1.),
                };
                let shine = self
                    .loaded
                    .lit
                    .map(|at| (at.elapsed().as_secs_f32() / SHINE).fract());
                body = body
                    .push(words(said, soft))
                    .push(gap())
                    .push(line(k, CARD_W - 2. * SIDE, filled, shine))
                    .push(gap())
                    .push(pill(k, "Hide", Msg::Hide, false, 18.));
            }
            Now::Done => {
                body = body.push(words("Sauron restarted and is running.".into(), soft));
            }
            Now::Failed(_) => {
                for l in self.error_lines() {
                    body = body.push(words(l, k.text));
                }
                body = body
                    .push(words("You still have your current version.".into(), soft))
                    .push(gap())
                    .push(
                        row![
                            pill(k, "Try again", Msg::Update, true, 18.),
                            pill(k, "Later", Msg::Later, false, 18.),
                        ]
                        .spacing(8),
                    );
            }
            Now::Lost => {
                body = body
                    .push(words(
                        "The update is installed. Open Sauron from your apps.".into(),
                        soft,
                    ))
                    .push(gap())
                    .push(pill(k, "Close", Msg::Leave, true, 18.));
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
            crate::wheel::glide(
                scrollable(list)
                    .id(notes_id())
                    .on_scroll(|at| Msg::Scrolled(at.absolute_offset().y))
                    .style(rail(k))
                    .height(room)
                    .width(Length::Fill),
                self.stage.calm,
            )
        } else {
            list.into()
        }
    }
}

impl glass_card::Card for Card {
    type Msg = Msg;
    const TITLE: &'static str = "Sauron · Update";
    const ID: &'static str = "sauron-update";

    fn stage(&self) -> &Stage<Msg> {
        &self.stage
    }

    fn stage_mut(&mut self) -> &mut Stage<Msg> {
        &mut self.stage
    }

    fn height(&self) -> f32 {
        let top = if self.banner.is_some() { BANNER_H } else { 0. } + TOP;
        let rest = match &self.now {
            Now::Offer => {
                let notes = self.notes_height().1;
                let notes = if notes > 0. { GAP + notes } else { 0. };
                LINE_H + notes + GAP + BUTTON_H
            }
            Now::Working(_) => LINE_H + GAP + BAR_H + GAP + BUTTON_H,
            Now::Done => LINE_H,
            Now::Lost => LINE_H + GAP + BUTTON_H,
            Now::Failed(_) => (self.error_lines().len() + 1) as f32 * LINE_H + GAP + BUTTON_H,
        };
        top + TITLE_H + rest + BOTTOM
    }

    fn bands(&self) -> Vec<Band> {
        let band = |y, h| Band { y, h };
        let mut all = Vec::new();
        let mut top = TOP;
        if self.banner.is_some() {
            all.push(band(0., BANNER_H));
            top += BANNER_H;
        }
        let end = self.height() - BOTTOM;
        // What's last on the card, and what's between it and the words.
        let last = match &self.now {
            Now::Done => None,
            _ => Some(BUTTON_H),
        };
        let rest = last.map_or(end, |h| end - h - GAP);
        let words = match &self.now {
            Now::Offer | Now::Working(_) => TITLE_H + LINE_H,
            _ => rest - top,
        };
        all.push(band(top, words));
        // The notes, or the line.
        let between = top + words + GAP;
        if rest > between {
            all.push(band(between, rest - between));
        }
        all.extend(last.map(|h| band(end - h, h)));
        all
    }

    fn scrolled(&self) -> Option<(iced::widget::Id, f32)> {
        Some((notes_id(), self.scrolled))
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        // On its way out, only its pictures and its end matter.
        if self.stage.leaving() && !matches!(msg, Msg::Window(_)) {
            return Task::none();
        }
        match msg {
            Msg::Window(event) => return self.heard(event),
            Msg::From(Say::Offer(offer)) => {
                // A newer release, but never under an install.
                if !matches!(self.now, Now::Working(_)) {
                    self.shift(|card| {
                        card.banner = banner(&offer);
                        card.offer = offer;
                        card.now = first(&card.offer);
                    });
                }
            }
            Msg::From(Say::Stage(stage)) => {
                // Pressed Update: it already says so.
                if self.now != Now::Working(stage) {
                    self.loaded.filled = 1.;
                    self.show(Now::Working(stage));
                }
            }
            Msg::From(Say::Got(here, all)) => {
                self.loaded.here = here;
                self.loaded.all = all;
                self.loaded.since.get_or_insert((Instant::now(), here));
                if self.stage.calm {
                    self.loaded.filled = self.loaded.part();
                }
            }
            Msg::From(Say::Failed(why)) => self.show(Now::Failed(why)),
            Msg::From(Say::Close) => return self.leave(),
            Msg::Alone => {
                if self.now != Now::Working(RESTARTING) {
                    return self.leave();
                }
                let (old, out) = (self.old, self.stage.out());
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
            Msg::Leave => return self.leave(),
            Msg::Update => {
                self.loaded = Loaded::default();
                self.show(Now::Working(DOWNLOADING));
                tell("update");
            }
            Msg::Later => {
                tell("later");
                return self.leave();
            }
            Msg::Hide => {
                tell("hide");
                return self.leave();
            }
            Msg::More => {
                self.shift(|card| card.more = !card.more);
            }
            Msg::Scrolled(y) => self.scrolled = y,
            Msg::Frame => {
                self.loaded.lit.get_or_insert_with(Instant::now);
                let behind = self.loaded.part() - self.loaded.filled;
                self.loaded.filled += behind * 0.15;
            }
        }
        Task::none()
    }

    fn watch(&self) -> Subscription<Msg> {
        if self.stage.calm || !self.stage.still() || !matches!(self.now, Now::Working(_)) {
            return Subscription::none();
        }
        iced::time::every(BAR_FRAME).map(|_| Msg::Frame)
    }

    fn words(&self) -> Element<'_, Msg> {
        let mut card = Column::new();
        if let Some(banner) = &self.banner {
            card = card.push(
                image(banner.clone())
                    .width(CARD_W)
                    .height(BANNER_H)
                    .content_fit(iced::ContentFit::Fill),
            );
        }
        card.push(container(self.body()).padding(pad(TOP, SIDE, BOTTOM, SIDE)))
            .into()
    }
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
