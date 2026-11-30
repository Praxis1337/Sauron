//! The alert window: a small, always-on-top window centred on screen, so an
//! alert reaches the person even when Sauron is minimised or behind other
//! windows.
//!
//! The main app runs it as a separate process
//! (`sauron --alert dark|light <button> [kind]`) and writes the title on the
//! first line of stdin and the details after it, then a line holding only
//! [`END`]. It keeps stdin open and sends each later alert as one line (see
//! [`send`]) while the window is up: they wait behind the first card ("1 of
//! N", with the waiting cards peeking out), and Next slides the next one in
//! without closing the window.
//!
//! On closing, the window prints `seen N` (how many of the alerts it was
//! sent the person got through) and exits with [`SHOW_ACTIVITY`] when they
//! asked to see the activity feed, [`DISMISS_ALL`] when they dismissed every
//! alert, and 0 otherwise.
use crate::{
    icons::{icon, Icon},
    theme::{self, alpha, button_paint, mix, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, float, mouse_area, row, stack, text, Column, Space},
    window, Alignment, Color, Element, Length, Size, Subscription, Task, Theme, Vector,
};
use sauron::config::ThemeMode;
use std::{
    collections::VecDeque,
    io::{BufRead, Read, Write},
    path::Path,
    process::{ChildStdin, Command as Process, ExitCode, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

/// Exit status meaning "show the activity feed".
pub const SHOW_ACTIVITY: i32 = 10;
/// Exit status meaning "dismiss this and every waiting alert".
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
/// How many alerts the person got through, printed on exit.
static SEEN: AtomicUsize = AtomicUsize::new(0);
/// Alerts the main app sent while the window is up, not yet in the window.
static INBOX: Mutex<VecDeque<Item>> = Mutex::new(VecDeque::new());

/// One alert in the window.
struct Item {
    kind: Kind,
    title: String,
    detail: String,
    /// The main button's text ("OK", or "Leave it running").
    button: String,
}

impl Item {
    fn new(kind: &str, button: &str, title: &str, detail: &str) -> Option<Self> {
        let button: String = button
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
        let (title, detail) = (title.trim().to_owned(), detail.trim().to_owned());
        (!title.is_empty()).then(|| Item {
            kind: Kind::parse(kind),
            title,
            detail,
            button: if button.is_empty() {
                "OK".into()
            } else {
                button
            },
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

fn parse_alert_line(line: &str) -> Option<Item> {
    let mut f = line.trim_end_matches('\n').split('\t');
    if f.next()? != "alert" {
        return None;
    }
    let (kind, button, title, detail) = (f.next()?, f.next()?, f.next()?, f.next()?);
    Item::new(
        &unescape(kind),
        &unescape(button),
        &unescape(title),
        &unescape(detail),
    )
}

/// What the person chose in the alert window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// OK (or Next): this alert is done.
    Ok,
    /// Show the activity feed.
    Activity,
    /// Dismiss this and every alert waiting behind it.
    DismissAll,
}

/// The kind of alert, which gives the card its colour.
#[derive(Clone, Copy, PartialEq, Eq)]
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
    fn color(self) -> Color {
        theme::rgb(match self {
            Kind::Remote => 0xe8805a,
            Kind::Screen => 0xe06c9f,
            Kind::Device => 0xd9a25e,
            Kind::Program => 0x9b7cf0,
        })
    }
    fn glyph(self) -> Icon {
        match self {
            Kind::Remote => Icon::Desktop,
            Kind::Screen => Icon::ScreenShare,
            Kind::Device => Icon::Eye,
            Kind::Program => Icon::AlertTriangle,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Dismiss,
    Activity,
    DismissAll,
    Drag,
    Tick,
}

struct Popup {
    k: Colors,
    /// The alert on show first, then those waiting behind it.
    items: VecDeque<Item>,
    /// When the card arrived, for its entrance: reset on the first frame,
    /// since starting the window takes a moment and the entrance must not
    /// play out before it is on screen.
    opened: Instant,
    started: bool,
    /// When the waiting count last changed (it bumps and flashes).
    waiting_at: Instant,
    /// Leaving: what was chosen, and since when (the card slides away).
    leaving: Option<(Msg, Instant)>,
    /// Asked to close: nothing more to count or do.
    closing: bool,
}

/// Act on the alert window (its only one).
fn on_window(f: impl Fn(window::Id) -> Task<Msg> + Send + 'static) -> Task<Msg> {
    window::oldest().and_then(f)
}

/// 0 → 1 over `span` seconds since `t`, eased out.
fn ease(t: Instant, delay: f32, span: f32) -> f32 {
    let x = ((t.elapsed().as_secs_f32() - delay) / span).clamp(0., 1.);
    1. - (1. - x).powi(3)
}

/// How long the card takes to leave before the window closes.
const LEAVE: f32 = 0.28;
/// Room below the card for the waiting cards to peek out.
const STACK: f32 = 18.;

impl Popup {
    fn new((mode, first): (ThemeMode, Item)) -> (Self, Task<Msg>) {
        let now = Instant::now();
        let popup = Self {
            k: Colors::new(mode),
            items: VecDeque::from([first]),
            opened: now,
            started: false,
            waiting_at: now - std::time::Duration::from_secs(5),
            leaving: None,
            closing: false,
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

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Drag => on_window(window::drag),
            Msg::Tick if self.closing => Task::none(),
            Msg::Tick => {
                if !self.started {
                    self.started = true;
                    self.opened = Instant::now();
                }
                let arrived: Vec<Item> = INBOX
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .drain(..)
                    .collect();
                if !arrived.is_empty() {
                    self.items.extend(arrived);
                    self.items.truncate(MAX_WAITING + 1);
                    self.waiting_at = Instant::now();
                }
                // The card has slid away: show the next, or close with what
                // was chosen.
                let Some((choice, at)) = &self.leaving else {
                    return Task::none();
                };
                if at.elapsed().as_secs_f32() < LEAVE {
                    return Task::none();
                }
                let all = self.items.len();
                match choice {
                    Msg::Dismiss if all > 1 => {
                        self.items.pop_front();
                        SEEN.fetch_add(1, Ordering::Relaxed);
                        self.leaving = None;
                        self.opened = Instant::now();
                        self.waiting_at = self.opened;
                        let cur = &self.items[0];
                        let size = Size::new(WIDTH, height(&cur.title, &cur.detail));
                        return on_window(move |id| window::resize(id, size));
                    }
                    Msg::Activity => ACTIVITY.store(true, Ordering::Relaxed),
                    Msg::DismissAll => ALL.store(true, Ordering::Relaxed),
                    _ => {}
                }
                SEEN.fetch_add(all, Ordering::Relaxed);
                self.closing = true;
                on_window(window::close)
            }
            Msg::Dismiss | Msg::Activity | Msg::DismissAll => {
                if self.leaving.is_none() {
                    self.leaving = Some((msg, Instant::now()));
                }
                Task::none()
            }
        }
    }

    fn animating(&self) -> bool {
        self.opened.elapsed().as_secs_f32() < 3.2
            || self.waiting_at.elapsed().as_secs_f32() < 0.6
            || self.leaving.is_some()
    }

    fn subscription(&self) -> Subscription<Msg> {
        let keys = iced::event::listen_with(|e, _, _| match e {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key:
                    iced::keyboard::Key::Named(
                        iced::keyboard::key::Named::Escape | iced::keyboard::key::Named::Enter,
                    ),
                ..
            }) => Some(Msg::Dismiss),
            _ => None,
        });
        // Smooth while something moves; otherwise a slow look at the count.
        let tick = if self.animating() {
            window::frames().map(|_| Msg::Tick)
        } else {
            iced::time::every(std::time::Duration::from_millis(300)).map(|_| Msg::Tick)
        };
        Subscription::batch([keys, tick])
    }

    fn view(&self) -> Element<'_, Msg> {
        let k = self.k;
        let cur = &self.items[0];
        let color = cur.kind.color();
        let total = self.items.len();
        let waiting = total - 1;
        // The entrance: the card settles down into place, its band sweeps
        // across, then each part rises in after the last.
        let enter = ease(self.opened, 0., 0.4);
        let sweep = ease(self.opened, 0.08, 0.55);
        let part = |i: f32| ease(self.opened, 0.12 + i * 0.09, 0.4);
        let leave = self.leaving.as_ref().map_or(0., |(_, at)| {
            (at.elapsed().as_secs_f32() / LEAVE).clamp(0., 1.)
        });
        let shown = enter * (1. - leave);
        let fade = |c: Color, p: f32| alpha(c, c.a * p * (1. - leave));
        let rise = |el: Element<'static, Msg>, p: f32| -> Element<'static, Msg> {
            container(el)
                .padding(iced::Padding {
                    top: (1. - p) * 6.,
                    ..iced::Padding::ZERO
                })
                .into()
        };

        // Twice, a ring grows out of the icon and fades, then all is still.
        let t = self.opened.elapsed().as_secs_f32() - 0.25;
        let ring = (0. ..2.6).contains(&t).then(|| {
            let ph = 1. - (1. - (t % 1.3) / 1.3).powi(2);
            (1. + 0.9 * ph, 0.75 * (1. - ph))
        });
        let tile = container(icon(cur.kind.glyph(), 18).color(fade(color, part(0.))))
            .width(40)
            .height(40)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(move |_: &Theme| container::Style {
                background: Some(alpha(color, 0.16 * shown).into()),
                border: iced::Border {
                    radius: 12.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        let mut glyph = stack![tile].width(40).height(40);
        if let Some((scale, a)) = ring {
            glyph = glyph.push(
                float(
                    container(Space::new().width(40).height(40)).style(move |_: &Theme| {
                        container::Style {
                            border: iced::Border {
                                color: alpha(color, a * shown),
                                width: 2.,
                                radius: 12.into(),
                            },
                            ..Default::default()
                        }
                    }),
                )
                .scale(scale),
            );
        }
        // The count bumps up and back when it changes.
        let since = self.waiting_at.elapsed().as_secs_f32() / 0.35;
        let bump = if since < 1. {
            1. + 0.25 * (since * std::f32::consts::PI).sin()
        } else {
            1.
        };
        let flash = 1. - ease(self.waiting_at, 0., 0.6);
        let count: Element<'_, Msg> = if waiting > 0 {
            let pill = container(
                text(format!("1 of {total}"))
                    .size(12)
                    .font(ui_font(Weight::Semibold))
                    .color(fade(k.text, part(0.))),
            )
            .padding([3, 9])
            .style(move |_: &Theme| container::Style {
                background: Some(
                    mix(
                        if k.dark {
                            theme::rgb(0x3a3936)
                        } else {
                            theme::rgb(0xece7dc)
                        },
                        color,
                        0.45 * flash,
                    )
                    .into(),
                ),
                border: iced::Border {
                    radius: 999.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
            float(pill).scale(bump).into()
        } else {
            Space::new().into()
        };
        let header = row![
            glyph,
            column![
                text("Sauron")
                    .size(15)
                    .color(fade(k.text, part(0.)))
                    .font(ui_font(Weight::Semibold)),
                text("Something needs a look")
                    .size(12)
                    .color(fade(k.secondary, part(0.))),
            ]
            .spacing(2)
            .width(Length::Fill),
            count,
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let mut title = Column::new();
        for line in wrap(&cur.title, TITLE_WIDTH) {
            title = title.push(
                text(line)
                    .size(22)
                    .color(fade(k.text, part(1.)))
                    .font(theme::serif_font()),
            );
        }
        let mut detail = Column::new().spacing(1);
        for line in wrap(&cur.detail, DETAIL_WIDTH) {
            detail = detail.push(text(line).size(13).color(fade(k.secondary, part(2.))));
        }
        let buttons_p = part(3.);
        let main_label = if waiting > 0 {
            "Next".to_string()
        } else {
            cur.button.clone()
        };
        let on_color = theme::rgb(0x1f1d1c);
        let primary = button(
            text(main_label)
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(fade(on_color, buttons_p)),
        )
        .on_press(Msg::Dismiss)
        .padding([9, 16])
        .style(move |_: &Theme, status| button::Style {
            background: Some(
                alpha(
                    if status == button::Status::Hovered {
                        mix(color, Color::WHITE, 0.12)
                    } else {
                        color
                    },
                    buttons_p * (1. - leave),
                )
                .into(),
            ),
            border: iced::Border {
                radius: 10.into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let activity = button(
            row![
                icon(Icon::List, 13).color(fade(k.text, buttons_p)),
                text("Show activity")
                    .size(13)
                    .color(fade(k.text, buttons_p)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .on_press(Msg::Activity)
        .padding([9, 14])
        .style(button_paint(k, Btn::Push));
        let mut actions = row![primary, activity]
            .spacing(8)
            .align_y(Alignment::Center);
        if waiting > 0 {
            actions = actions.push(Space::new().width(Length::Fill)).push(
                button(
                    text("Dismiss all")
                        .size(12)
                        .color(fade(k.secondary, buttons_p)),
                )
                .on_press(Msg::DismissAll)
                .padding([8, 8])
                .style(button_paint(k, Btn::Plain)),
            );
        }
        let body = column![
            rise(header.into(), part(0.)),
            Space::new().height(16),
            rise(title.into(), part(1.)),
            Space::new().height(6),
            rise(detail.into(), part(2.)),
            Space::new().height(Length::Fill),
            rise(actions.into(), buttons_p),
        ];
        // The band along the top, in the alert's colour, sweeps in from the
        // left: the card sits 4 px lower inside a container painted with the
        // colour up to `sweep` and the card's edge colour after it.
        let (group, edge) = (k.group, k.separator);
        let inner = container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding {
                top: 24.,
                right: 22.,
                bottom: 20.,
                left: 22.,
            })
            .style(move |_: &Theme| container::Style {
                background: Some(alpha(group, shown).into()),
                border: iced::Border {
                    color: alpha(edge, shown),
                    width: 1.,
                    radius: RADIUS.into(),
                },
                ..Default::default()
            });
        // The coloured line along the top sweeps in from the left. It is a
        // layer of its own over the card (the card's shape, coloured only
        // in its top few pixels), so a fading card never shows it through.
        let tall = height(&cur.title, &cur.detail) - STACK;
        let line = {
            use iced::gradient::Linear;
            let edge_at = (3.5 / tall).clamp(0.001, 0.5);
            iced::Background::Gradient(
                Linear::new(iced::Radians(std::f32::consts::PI))
                    .add_stop(0., alpha(color, shown))
                    .add_stop(edge_at, alpha(color, shown))
                    .add_stop(edge_at + 0.001, Color::TRANSPARENT)
                    .add_stop(1., Color::TRANSPARENT)
                    .into(),
            )
        };
        let swept = (sweep * 1000.).round() as u16;
        let card = stack![
            inner,
            row![
                container(Space::new().width(Length::Fill).height(Length::Fill))
                    .width(Length::FillPortion(swept.max(1)))
                    .style(move |_: &Theme| container::Style {
                        background: Some(line),
                        border: iced::Border {
                            radius: RADIUS.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                Space::new()
                    .width(Length::FillPortion(1000 - swept.min(999)))
                    .height(Length::Fill),
            ]
            .height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill);
        // Waiting alerts peek out below as narrower cards behind this one.
        let peek = |inset: f32, drop: f32, shade: f32| -> Element<'_, Msg> {
            let bg = mix(k.group, Color::BLACK, shade);
            container(
                container(Space::new().width(Length::Fill).height(Length::Fill)).style(
                    move |_: &Theme| container::Style {
                        background: Some(alpha(bg, shown).into()),
                        border: iced::Border {
                            color: alpha(edge, shown),
                            width: 1.,
                            radius: RADIUS.into(),
                        },
                        ..Default::default()
                    },
                ),
            )
            .padding(iced::Padding {
                top: drop,
                right: inset,
                bottom: 0.,
                left: inset,
            })
            .into()
        };
        let mut layers = stack![].width(Length::Fill).height(Length::Fill);
        if waiting > 1 {
            layers = layers.push(peek(24., STACK, 0.12));
        }
        if waiting > 0 {
            layers = layers.push(peek(12., STACK / 2., 0.06));
        }
        // The card drops in from above while growing to full size, and
        // slides off to the left as it leaves.
        let inset = (1. - enter) * 8.;
        let card = container(card).padding(iced::Padding {
            top: inset / 2.,
            right: inset,
            bottom: STACK + inset / 2.,
            left: inset,
        });
        let (drop, slide) = ((1. - enter) * -18., leave * -60.);
        layers = layers.push(float(card).translate(move |_, _| Vector::new(slide, drop)));
        // Dragging anywhere outside the buttons moves the window.
        mouse_area(layers).on_press(Msg::Drag).into()
    }
}

/// The window's width.
const WIDTH: f32 = 380.;
/// The card's corner radius.
const RADIUS: f32 = 18.;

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

/// Window height for this much text, plus room for waiting cards to peek out.
fn height(title: &str, detail: &str) -> f32 {
    let text = wrap(title, TITLE_WIDTH).len() * 29 + wrap(detail, DETAIL_WIDTH).len() * 18;
    (170 + text).min(600) as f32 + STACK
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
                    while let Some(line) = read_line(&mut input) {
                        if let Some(item) = parse_alert_line(&line) {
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
        read_alert().and_then(|(title, detail)| Item::new(kind, button, &title, &detail))
    else {
        return ExitCode::FAILURE;
    };
    let size = Size::new(WIDTH, height(&first.title, &first.detail));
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
    let start = std::sync::Mutex::new(Some((mode, first)));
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
        println!("seen {}", SEEN.load(Ordering::Relaxed));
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
/// chose and how many of the alerts sent (this one first) they got through.
pub fn show(
    program: &Path,
    dark: bool,
    alert: &Alert,
    feed: &Feed,
) -> Result<(Choice, usize), String> {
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
    // Without a count (an older window), everything sent counts as seen.
    let seen = out
        .lines()
        .find_map(|l| l.strip_prefix("seen ")?.trim().parse().ok())
        .unwrap_or(usize::MAX);
    match status.code() {
        Some(0) => Ok((Choice::Ok, seen)),
        Some(SHOW_ACTIVITY) => Ok((Choice::Activity, seen)),
        Some(DISMISS_ALL) => Ok((Choice::DismissAll, seen)),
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
        let short = height("Someone signed in remotely", "Session c42.");
        let long = height("Someone signed in remotely", &"word ".repeat(60));
        assert!(short >= 200. && long > short && long <= 520. + STACK);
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
        let item = parse_alert_line(&line).unwrap();
        assert!(item.kind == Kind::Screen);
        assert_eq!(
            (item.title.as_str(), item.detail.as_str()),
            ("A\ttab\\", "two\nlines")
        );
        assert!(parse_alert_line("waiting 3\n").is_none());
        assert!(parse_alert_line("alert\tremote\tOK\t \tx\n").is_none());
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
