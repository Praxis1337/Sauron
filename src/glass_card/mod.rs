//! A card in a window of its own, on live frosted glass, moving as the
//! island does: the update card, the alert window and the eye break and its
//! note are all made of this. A [`Card`] says what it shows and how tall it
//! is; the rest (the window, the glass behind it, the motion from one thing
//! shown to the next) is here.
//!
//! The window is override-redirect: it stays above everything and never
//! takes the keyboard, so what's being typed can't press its buttons.
pub mod glass;
pub mod motion;

use crate::theme::{alpha, fill, mix, pad, ui_font, Colors};
use glass::{Baked, Glass, Look};
pub use glass::{Band, Layer};
use iced::{
    advanced::{
        layout::{Limits, Node},
        renderer,
        widget::{tree, Operation, Tree, Widget},
        Clipboard, Layout, Shell,
    },
    alignment,
    font::Weight,
    futures::channel::mpsc::{UnboundedReceiver, UnboundedSender},
    mouse,
    widget::{button, container, image, operation::AbsoluteOffset, text, Space, Stack},
    window, Color, Element, Length, Rectangle, Size, Subscription, Task, Theme,
};
use sauron::config::ThemeMode;
use std::{
    cell::RefCell,
    sync::Mutex,
    time::{Duration, Instant},
};

/// The room around a card for its shadow, in points.
pub const MARGIN: f32 = 28.;
/// What a card is drawn with (`ICED_BACKEND`). Its glass is a new picture
/// several times a second: drawn in memory it shows at once, where the GPU
/// would load each one first.
pub const BACKEND: &str = "tiny-skia";
/// A filling line, and a round button.
pub const BAR_H: f32 = 10.;
pub const BUTTON_H: f32 = 36.;
const TEXT: f32 = 13.;

/// Where a card goes on its monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Middle,
    /// In the middle across, this far from the top.
    Top(f32),
}

/// The room a window has for its card, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub width: f32,
    /// The tallest its card gets: the window is made to hold it.
    pub tallest: f32,
    pub radius: f32,
    /// Between the card's side and its words.
    pub side: f32,
    pub at: At,
    /// How solid the tint over the glass is, dark and light (255 is solid).
    pub tint: (u8, u8),
}

impl Room {
    /// The window: room for the tallest card and its shadow, so it never
    /// changes size while the card in it does.
    pub fn size(self) -> Size {
        Size::new(self.width + 2. * MARGIN, self.tallest + 2. * MARGIN)
    }

    /// Where a card this tall starts, in the room for the tallest: in the
    /// middle, on a whole point.
    pub fn top_of(self, height: f32) -> f32 {
        ((self.tallest - height) / 2.).floor()
    }
}

/// What a card hears about its window.
#[derive(Clone, Debug)]
pub enum Event {
    Opened(window::Id),
    /// The window's X11 id, and how many pixels a point is.
    Raw(u64, f32),
    Glass(Baked),
    /// Faded out.
    Gone,
}

/// The window a card is on: its glass, and what's moving on it.
pub struct Stage<M> {
    pub room: Room,
    pub dark: bool,
    pub calm: bool,
    pub started: Instant,
    glass: Option<Glass>,
    baked: Option<Baked>,
    /// Counts what it has shown: a picture of an older turn isn't of this.
    turn: u32,
    /// What it showed before, until the first picture of the change is there.
    held: Option<image::Handle>,
    scale: f32,
    /// Draws the card's words into pictures, to move them.
    pen: RefCell<Option<iced::Renderer>>,
    out: UnboundedSender<M>,
    leaving: bool,
}

impl<M> Stage<M> {
    pub fn new(room: Room, dark: bool, calm: bool, out: UnboundedSender<M>) -> Self {
        Self {
            room,
            dark,
            calm,
            started: Instant::now(),
            glass: None,
            baked: None,
            turn: 0,
            held: None,
            scale: 1.,
            pen: RefCell::new(None),
            out,
            leaving: false,
        }
    }

    pub fn colors(&self) -> Colors {
        Colors::new(if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        })
    }

    /// Whether the card is still: its own words are on the glass, not a
    /// picture of them.
    pub fn still(&self) -> bool {
        let baked = self.baked.as_ref();
        baked.is_some_and(|b| b.turn == self.turn && !b.whole)
    }

    pub fn leaving(&self) -> bool {
        self.leaving
    }

    /// Pixels in a point.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Where the card tells itself things from other threads.
    pub fn out(&self) -> UnboundedSender<M>
    where
        M: Clone,
    {
        self.out.clone()
    }

    /// Move the window with the pointer until its button is let go.
    pub fn drag(&self) {
        if let Some(glass) = &self.glass {
            glass.drag();
        }
    }

    /// As if its glass was there, for tests. `pen` draws with known fonts.
    #[cfg(test)]
    pub fn ready(&mut self, height: f32, pen: Option<iced::Renderer>) {
        self.baked = Some(glass::baked(self.room, height, None, self.dark));
        self.pen = RefCell::new(pen);
    }
}

/// What a glass window shows.
pub trait Card: Sized + 'static {
    type Msg: From<Event> + Clone + std::fmt::Debug + Send + 'static;
    /// The window's title and its application id.
    const TITLE: &'static str;
    const ID: &'static str;

    fn stage(&self) -> &Stage<Self::Msg>;
    fn stage_mut(&mut self) -> &mut Stage<Self::Msg>;
    /// The card's height for what it shows. Every part has a set height, so
    /// it's known before it's drawn.
    fn height(&self) -> f32;
    /// The parts of what it shows, as they come in one after another.
    fn bands(&self) -> Vec<Band>;
    /// Everything on the glass, from the card's top left corner.
    fn words(&self) -> Element<'_, Self::Msg>;
    fn update(&mut self, msg: Self::Msg) -> Task<Self::Msg>;
    /// What else it listens to.
    fn watch(&self) -> Subscription<Self::Msg> {
        Subscription::none()
    }
    /// Its scroller, and how far it's scrolled.
    fn scrolled(&self) -> Option<(iced::widget::Id, f32)> {
        None
    }

    fn theme(&self) -> Theme {
        let k = self.stage().colors();
        Theme::custom(
            Self::TITLE,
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

    /// What it shows as a picture.
    fn layer(&self) -> Layer {
        Layer {
            room: self.stage().room,
            height: self.height(),
            bands: self.bands(),
            img: self.drawn(),
        }
    }

    /// The words where they are in the window.
    fn placed(&self) -> Element<'_, Self::Msg> {
        let room = self.stage().room;
        let top = MARGIN + room.top_of(self.height());
        container(container(self.words()).width(room.width))
            .padding(pad(top, MARGIN, 0., MARGIN))
            .into()
    }

    fn drawn(&self) -> Option<tiny_skia::Pixmap> {
        use iced::advanced::{
            renderer::Headless, widget::operation::scrollable::scroll_to, Renderer as _,
        };
        let stage = self.stage();
        let mut pen = stage.pen.borrow_mut();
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
        let size = stage.room.size();
        let all = Rectangle::with_size(size);
        let mut words = self.placed();
        let mut tree = Tree::new(&words);
        let limits = Limits::new(Size::ZERO, size);
        let node = words.as_widget_mut().layout(&mut tree, pen, &limits);
        if let Some((id, y)) = self.scrolled() {
            let mut scroll = scroll_to::<()>(
                id,
                AbsoluteOffset {
                    x: None,
                    y: Some(y),
                },
            );
            words
                .as_widget_mut()
                .operate(&mut tree, Layout::new(&node), pen, &mut scroll);
        }
        pen.reset(all);
        let style = renderer::Style {
            text_color: stage.colors().text,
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
        let px = |v: f32| (v * stage.scale).round() as u32;
        let (w, h) = (px(size.width), px(size.height));
        let pixels = pen.screenshot(Size::new(w, h), stage.scale, Color::TRANSPARENT);
        tiny_skia::Pixmap::from_vec(pixels, tiny_skia::IntSize::from_wh(w, h)?)
    }

    /// The layer to move; with Reduce motion only its size matters.
    fn moves(&self) -> Layer {
        if self.stage().calm {
            return Layer {
                room: self.stage().room,
                height: self.height(),
                bands: Vec::new(),
                img: None,
            };
        }
        self.layer()
    }

    /// Change what it shows, moving there as the island does.
    fn go(&mut self, change: impl FnOnce(&mut Self)) {
        if self.stage().glass.is_none() {
            return change(self);
        }
        let from = self.moves();
        self.stage_mut().held = from.picture();
        change(self);
        self.stage_mut().turn += 1;
        let to = self.moves();
        let stage = self.stage();
        if let Some(glass) = &stage.glass {
            glass.go(stage.turn, from, Some(to));
        }
    }

    /// Fold away, then end.
    fn leave(&mut self) -> Task<Self::Msg> {
        if std::mem::replace(&mut self.stage_mut().leaving, true) {
            return Task::none();
        }
        let from = self.moves();
        let stage = self.stage_mut();
        stage.held = from.picture();
        stage.turn += 1;
        match &stage.glass {
            Some(glass) => {
                glass.go(stage.turn, from, None);
                Task::none()
            }
            None => iced::exit(),
        }
    }

    /// Something about its window.
    fn heard(&mut self, event: Event) -> Task<Self::Msg> {
        match event {
            Event::Opened(id) => {
                return window::raw_id::<Self::Msg>(id).then(move |raw| {
                    window::scale_factor(id).map(move |scale| Event::Raw(raw, scale).into())
                });
            }
            Event::Raw(id, scale) => {
                if self.stage().glass.is_none() {
                    self.stage_mut().scale = scale;
                    let stage = self.stage();
                    let look = Look {
                        room: stage.room,
                        dark: stage.dark,
                        calm: stage.calm,
                        scale,
                    };
                    let glass = Glass::start(id as u32, self.moves(), look, stage.out.clone());
                    if glass.is_none() {
                        // Nothing to draw it on: Sauron hears the window
                        // failed, and shows it another way.
                        std::process::exit(1);
                    }
                    self.stage_mut().glass = glass;
                }
            }
            Event::Glass(baked) => {
                let stage = self.stage_mut();
                stage.baked = Some(baked);
                if let Some(glass) = &stage.glass {
                    glass.taken();
                }
            }
            Event::Gone => return iced::exit(),
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Self::Msg> {
        let stage = self.stage();
        // Nothing until its glass is there: it never shows half made.
        let Some(baked) = &stage.baked else {
            return Space::new().into();
        };
        let size = stage.room.size();
        let whole = |picture: &image::Handle| {
            image(picture.clone())
                .width(size.width)
                .height(size.height)
                .content_fit(iced::ContentFit::Fill)
        };
        let mut all = Stack::new().push(whole(&baked.handle)).push(Veil {
            words: self.placed(),
            hidden: !stage.still(),
        });
        // Last, so the words under it keep their place in the stack.
        if let Some(held) = stage
            .held
            .as_ref()
            .filter(|_| !stage.still() && !baked.whole)
        {
            all = all.push(whole(held));
        }
        all.into()
    }
}

/// Open `card` in its window, and run it until it leaves. `heard` is what
/// other threads tell it.
pub fn run<C: Card>(card: C, heard: UnboundedReceiver<C::Msg>) -> iced::Result {
    let room = card.stage().room;
    // Only until the glass puts it where it goes, on the right monitor.
    let position = window::Position::SpecificWith(|window, screen| {
        iced::Point::new(
            (screen.width - window.width) / 2.,
            (screen.height - window.height) / 2.,
        )
    });
    let win = window::Settings {
        size: room.size(),
        resizable: false,
        decorations: false,
        transparent: true,
        level: window::Level::AlwaysOnTop,
        position,
        platform_specific: window::settings::PlatformSpecific {
            application_id: C::ID.into(),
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
    let start = Mutex::new(Some((card, heard)));
    iced::application(
        move || {
            let (card, heard) = start
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("the card starts once");
            (card, Task::run(heard, |m| m))
        },
        C::update,
        C::view,
    )
    .title(|_: &C| C::TITLE.into())
    .theme(C::theme)
    .style(|_, theme: &Theme| iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    })
    .subscription(|card: &C| {
        let opened = window::open_events().map(|id| Event::Opened(id).into());
        Subscription::batch([opened, card.watch()])
    })
    .settings(settings)
    .window(win)
    .run()
}

/// `program`, about to open a card: it's told the accent and Reduce motion
/// ([`from_app`] reads them), and how to draw.
pub fn command(program: &std::path::Path, calm: bool) -> std::process::Command {
    let mut card = std::process::Command::new(program);
    card.env("SAURON_ACCENT", crate::theme::accent().as_ini_str())
        .env("SAURON_REDUCE_MOTION", if calm { "1" } else { "0" })
        .env("ICED_BACKEND", BACKEND);
    card
}

/// The accent and Reduce motion, as the main app passes them; gives whether
/// to hold still.
pub fn from_app() -> bool {
    if let Some(accent) = std::env::var("SAURON_ACCENT")
        .ok()
        .and_then(|v| sauron::config::Accent::from_name(&v))
    {
        crate::theme::set_accent(accent);
    }
    std::env::var_os("SAURON_REDUCE_MOTION").is_some_and(|v| v == "1")
}

fn card_font() -> iced::Font {
    iced::Font::with_name(crate::theme::choose_fonts())
}

/// `content` in a card, `room` tall, scrolled by the wheel or its thin bar.
/// `moved` says how far down it is.
pub fn scroller<'a, M: 'a>(
    k: Colors,
    id: iced::widget::Id,
    content: impl Into<Element<'a, M>>,
    room: f32,
    moved: impl Fn(f32) -> M + 'a,
    calm: bool,
) -> Element<'a, M> {
    let list = iced::widget::scrollable(content)
        .id(id)
        .on_scroll(move |at| moved(at.absolute_offset().y))
        .style(crate::theme::rail(k))
        .height(room)
        .width(Length::Fill);
    crate::wheel::glide(list, calm)
}

/// The softer words on the glass: stronger than the app's grey, as the glass
/// may be over anything.
pub fn soft(k: Colors) -> Color {
    mix(k.secondary, k.text, 0.35)
}

/// A line filled as far as `filled`, 0 to 1. `shine`, 0 to 1, is where a
/// light passes over what's filled.
pub fn line<'a, M: 'a>(k: Colors, room: f32, filled: f32, shine: Option<f32>) -> Element<'a, M> {
    let long = (room * filled.clamp(0., 1.)).max(BAR_H);
    let done = container(Space::new().width(long).height(BAR_H)).style(move |_: &Theme| {
        let plain = iced::Background::Color(k.accent);
        // The light comes in from before the line and leaves past its end.
        let background = shine.map_or(plain, |at| {
            let at = -0.3 + 1.6 * at;
            let lit = |p: f32| {
                let near = (1. - (p - at).abs() / 0.3).max(0.);
                mix(k.accent, Color::WHITE, 0.4 * near)
            };
            // As many stops as a gradient takes.
            let line = (0..8).fold(
                iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2)),
                |line, i| line.add_stop(i as f32 / 7., lit(i as f32 / 7.)),
            );
            iced::Gradient::Linear(line).into()
        });
        container::Style {
            background: Some(background),
            border: iced::Border {
                radius: (BAR_H / 2.).into(),
                ..Default::default()
            },
            ..Default::default()
        }
    });
    container(done)
        .width(room)
        .height(BAR_H)
        .style(fill(track(k), BAR_H / 2.))
        .into()
}

/// What isn't filled yet, of a line or a ring.
pub fn track(k: Colors) -> Color {
    alpha(k.text, 0.14)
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

/// The card's words, not drawn while a picture of them moves in their
/// place. They're there all the same: a click already counts, and what was
/// scrolled stays so.
struct Veil<'a, M> {
    words: Element<'a, M>,
    hidden: bool,
}

impl<M> Widget<M, Theme, iced::Renderer> for Veil<'_, M> {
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
        shell: &mut Shell<'_, M>,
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

impl<'a, M: 'a> From<Veil<'a, M>> for Element<'a, M> {
    fn from(veil: Veil<'a, M>) -> Self {
        Element::new(veil)
    }
}

/// A round button on the glass: the accent for the one to press, else a
/// veil that lets the glass through.
pub fn pill<'a, M: Clone + 'a>(
    k: Colors,
    word: &'a str,
    msg: M,
    main: bool,
    side: f32,
) -> Element<'a, M> {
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
    .padding(pad(0., side, 0., side))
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

#[cfg(test)]
pub mod tests;
