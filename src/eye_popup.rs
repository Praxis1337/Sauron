//! Always-on-top 20-second eye-break reminder window (`sauron --eye-break dark|light`).
//!
//! Runs as a lightweight separate process (same pattern as `popup.rs`) so the
//! reminder reaches the user even when Sauron is minimized or in the background.
//! Exit codes report what the user chose:
//! - `0`: break finished or skipped (reset to configured interval)
//! - `20`: postpone 10 minutes
//! - `21`: postpone 30 minutes
//! - `22`: postpone 40 minutes
//!
//! `sauron --eye-break dark|light warn` is the small note shown 30 seconds
//! before: it never takes the keyboard, and exits with `0` when the 30 s are
//! up, `23` for "Start now", or `20` for "Snooze 10 min".

use crate::{
    icons::{icon, Icon},
    theme::{alpha, button_paint, fill, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, mouse_area, row, text, Space},
    window, Alignment, Color, Element, Length, Size, Subscription, Task, Theme,
};
use sauron::config::ThemeMode;
use sauron::eye_comfort::{BREAK_DURATION_SECS, WARNING_SECS};
use std::{
    path::Path,
    process::{Command as Process, ExitCode, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

pub const CODE_DONE: i32 = 0;
pub const CODE_POSTPONE_10: i32 = 20;
pub const CODE_POSTPONE_30: i32 = 21;
pub const CODE_POSTPONE_40: i32 = 22;
pub const CODE_START_NOW: i32 = 23;

static EXIT_CODE: AtomicI32 = AtomicI32::new(CODE_DONE);

/// Outcome chosen by the user in the eye-break popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EyeBreakChoice {
    /// Break completed (20s elapsed) or dismissed cleanly.
    Done,
    /// Postpone the next reminder by `mins` minutes.
    Postpone(u16),
}

/// What the user did with the note before a break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningChoice {
    /// The 30 seconds ran out, or "Start now": the break begins.
    Start,
    /// "Snooze": the next break in `mins` minutes.
    Snooze(u16),
}

/// Spawn `sauron --eye-break dark|light warn` and wait for it.
pub fn show_warning(program: &Path, dark: bool) -> Result<WarningChoice, String> {
    let mode = if dark { "dark" } else { "light" };
    let status = Process::new(program)
        .args(["--eye-break", mode, "warn"])
        .env("SAURON_ACCENT", crate::theme::accent().as_ini_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Could not open the eye-break note: {e}"))?;
    match status.code() {
        Some(CODE_POSTPONE_10) => Ok(WarningChoice::Snooze(10)),
        Some(CODE_DONE | CODE_START_NOW) | None => Ok(WarningChoice::Start),
        Some(code) => Err(format!("Eye-break note exited with code {code}")),
    }
}

/// Spawn `sauron --eye-break dark|light` and wait for the user's choice.
pub fn show(program: &Path, dark: bool) -> Result<EyeBreakChoice, String> {
    let mode = if dark { "dark" } else { "light" };
    let status = Process::new(program)
        .args(["--eye-break", mode])
        .env("SAURON_ACCENT", crate::theme::accent().as_ini_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Could not open eye-break window: {e}"))?;
    match status.code() {
        Some(CODE_DONE) => Ok(EyeBreakChoice::Done),
        Some(CODE_POSTPONE_10) => Ok(EyeBreakChoice::Postpone(10)),
        Some(CODE_POSTPONE_30) => Ok(EyeBreakChoice::Postpone(30)),
        Some(CODE_POSTPONE_40) => Ok(EyeBreakChoice::Postpone(40)),
        Some(code) => Err(format!("Eye-break window exited with code {code}")),
        None => Ok(EyeBreakChoice::Done),
    }
}

/// Entry point when launched as `sauron --eye-break dark|light warn`: the
/// small note in the top-right corner, 30 seconds before a break. It's
/// drawn over everything without the window manager (override-redirect), so
/// it never takes the keyboard from what you're typing in.
pub fn run_warning(mode: &str) -> ExitCode {
    EXIT_CODE.store(CODE_DONE, Ordering::SeqCst);
    let dark = mode != "light";
    if let Some(accent) = std::env::var("SAURON_ACCENT")
        .ok()
        .and_then(|v| sauron::config::Accent::from_name(&v))
    {
        crate::theme::set_accent(accent);
    }
    let win = window::Settings {
        size: Size::new(WARN_W, WARN_H),
        resizable: false,
        decorations: false,
        transparent: true,
        level: window::Level::AlwaysOnTop,
        position: window::Position::SpecificWith(|window, screen| {
            iced::Point::new(screen.width - window.width - 24., 24.)
        }),
        exit_on_close_request: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: "sauron-eye-break".into(),
            override_redirect: true,
        },
        ..Default::default()
    };
    let settings = iced::Settings {
        fonts: vec![std::borrow::Cow::Borrowed(crate::icons::FONT_BYTES)],
        default_font: iced::Font::with_name(crate::theme::choose_fonts()),
        default_text_size: iced::Pixels(13.),
        ..Default::default()
    };
    let res = iced::application(
        move || {
            (
                EyeWarnApp {
                    dark,
                    started: Instant::now(),
                    remaining: WARNING_SECS,
                },
                Task::none(),
            )
        },
        EyeWarnApp::update,
        EyeWarnApp::view,
    )
    .title(|_: &EyeWarnApp| "Sauron · Eye break soon".into())
    .theme(|app: &EyeWarnApp| palette(app.dark))
    .style(|_, theme: &Theme| iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    })
    .subscription(|_: &EyeWarnApp| {
        iced::time::every(Duration::from_millis(250)).map(|_| BreakMsg::Tick)
    })
    .settings(settings)
    .window(win)
    .run();
    if res.is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(EXIT_CODE.load(Ordering::SeqCst) as u8)
}

const WARN_W: f32 = 340.;
const WARN_H: f32 = 96.;

/// Sauron's own colours, not iced's stock dark and light themes.
fn palette(dark: bool) -> Theme {
    let k = Colors::new(if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    });
    Theme::custom(
        "Sauron eye break",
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

struct EyeWarnApp {
    dark: bool,
    started: Instant,
    remaining: u32,
}

impl EyeWarnApp {
    fn update(&mut self, msg: BreakMsg) -> Task<BreakMsg> {
        match msg {
            BreakMsg::Tick => {
                let elapsed = self.started.elapsed().as_secs() as u32;
                self.remaining = WARNING_SECS.saturating_sub(elapsed);
                if self.remaining == 0 {
                    EXIT_CODE.store(CODE_DONE, Ordering::SeqCst);
                    return window::latest().and_then(window::close);
                }
                Task::none()
            }
            BreakMsg::Finish(code) => {
                EXIT_CODE.store(code, Ordering::SeqCst);
                window::latest().and_then(window::close)
            }
            BreakMsg::Drag => Task::none(),
        }
    }

    fn view(&self) -> Element<'_, BreakMsg> {
        let k = Colors::new(if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        });
        let badge = container(icon(Icon::Eye, 16).color(k.accent))
            .width(34)
            .height(34)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(alpha(k.accent, 0.16), 10.));
        let small_btn = |label: &'static str, code: i32, kind: Btn| -> Element<'_, BreakMsg> {
            let color = if matches!(kind, Btn::Primary) {
                Color::WHITE
            } else {
                k.text
            };
            button(
                text(label)
                    .size(12)
                    .color(color)
                    .font(ui_font(Weight::Medium)),
            )
            .padding([5, 10])
            .on_press(BreakMsg::Finish(code))
            .style(button_paint(k, kind))
            .into()
        };
        let card = container(
            row![
                badge,
                column![
                    text(format!("Eye break in {} s", self.remaining))
                        .size(14)
                        .color(k.text)
                        .font(ui_font(Weight::Semibold)),
                    text("Finish your sentence, then look away.")
                        .size(11)
                        .color(k.secondary),
                    row![
                        small_btn("Snooze 10 min", CODE_POSTPONE_10, Btn::Push),
                        small_btn("Start now", CODE_START_NOW, Btn::Primary),
                    ]
                    .spacing(6),
                ]
                .spacing(5)
                .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(12)
        .style(move |_: &Theme| container::Style {
            background: Some(k.group.into()),
            border: iced::Border {
                color: k.separator,
                width: 1.,
                radius: 14.into(),
            },
            ..Default::default()
        });
        card.into()
    }
}

/// Entry point when launched as `sauron --eye-break dark|light`.
pub fn run(mode: &str) -> ExitCode {
    EXIT_CODE.store(CODE_DONE, Ordering::SeqCst);
    let dark = mode != "light";
    // The accent chosen in Settings, as the main app passes it.
    if let Some(accent) = std::env::var("SAURON_ACCENT")
        .ok()
        .and_then(|v| sauron::config::Accent::from_name(&v))
    {
        crate::theme::set_accent(accent);
    }
    let win = window::Settings {
        size: Size::new(380., 265.),
        resizable: false,
        decorations: false,
        transparent: true,
        level: window::Level::AlwaysOnTop,
        position: window::Position::Centered,
        exit_on_close_request: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: "sauron-eye-break".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let settings = iced::Settings {
        fonts: vec![std::borrow::Cow::Borrowed(crate::icons::FONT_BYTES)],
        default_font: iced::Font::with_name(crate::theme::choose_fonts()),
        default_text_size: iced::Pixels(13.),
        ..Default::default()
    };
    let res = iced::application(
        move || EyeBreakApp::new(dark),
        EyeBreakApp::update,
        EyeBreakApp::view,
    )
    .title(|_: &EyeBreakApp| "Sauron · Eye Break".into())
    .theme(EyeBreakApp::theme)
    .style(|_, theme: &Theme| iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    })
    .subscription(EyeBreakApp::subscription)
    .settings(settings)
    .window(win)
    .run();
    if res.is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(EXIT_CODE.load(Ordering::SeqCst) as u8)
}

struct EyeBreakApp {
    dark: bool,
    started: Instant,
    remaining: u32,
}

#[derive(Clone, Copy, Debug)]
enum BreakMsg {
    Tick,
    Finish(i32),
    /// Pressed on the window outside its buttons: move it.
    Drag,
}

/// Act on the break window (its only one).
fn on_window(f: impl Fn(window::Id) -> Task<BreakMsg> + Send + 'static) -> Task<BreakMsg> {
    window::oldest().and_then(f)
}

impl EyeBreakApp {
    fn new(dark: bool) -> (Self, Task<BreakMsg>) {
        (
            Self {
                dark,
                started: Instant::now(),
                remaining: BREAK_DURATION_SECS,
            },
            // The level given at creation is lost on some window managers
            // (GNOME on X11), so set it again on the open window, and ask for
            // focus (it may be refused; the window stays on top either way).
            Task::batch([
                on_window(|id| window::set_level(id, window::Level::AlwaysOnTop)),
                on_window(window::gain_focus),
            ]),
        )
    }

    fn update(&mut self, msg: BreakMsg) -> Task<BreakMsg> {
        match msg {
            BreakMsg::Tick => {
                let elapsed = self.started.elapsed().as_secs() as u32;
                self.remaining = BREAK_DURATION_SECS.saturating_sub(elapsed);
                if self.remaining == 0 {
                    EXIT_CODE.store(CODE_DONE, Ordering::SeqCst);
                    return window::latest().and_then(window::close);
                }
                Task::none()
            }
            BreakMsg::Finish(code) => {
                EXIT_CODE.store(code, Ordering::SeqCst);
                window::latest().and_then(window::close)
            }
            BreakMsg::Drag => on_window(window::drag),
        }
    }

    /// Sauron's own colours, not iced's stock dark and light themes.
    fn theme(&self) -> Theme {
        let k = Colors::new(if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        });
        Theme::custom(
            "Sauron eye break",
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

    fn subscription(&self) -> Subscription<BreakMsg> {
        use iced::keyboard::{key::Named, Event::KeyPressed, Key};
        // Esc and Enter close it, like its ✕: the break counts as done.
        let keys = iced::event::listen_with(|e, _, _| match e {
            iced::Event::Keyboard(KeyPressed {
                key: Key::Named(Named::Escape | Named::Enter),
                ..
            }) => Some(BreakMsg::Finish(CODE_DONE)),
            _ => None,
        });
        Subscription::batch([
            keys,
            iced::time::every(Duration::from_millis(250)).map(|_| BreakMsg::Tick),
        ])
    }

    fn view(&self) -> Element<'_, BreakMsg> {
        let k = Colors::new(if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        });
        let elapsed_frac =
            (self.started.elapsed().as_secs_f32() / BREAK_DURATION_SECS as f32).clamp(0.0, 1.0);
        let fill_w = (336.0 * elapsed_frac).clamp(4.0, 336.0);

        let badge = container(icon(Icon::Eye, 18).color(k.accent))
            .width(38)
            .height(38)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(alpha(k.accent, 0.16), 11.));

        let header = row![
            badge,
            column![
                text("Rest your eyes")
                    .size(16)
                    .color(k.text)
                    .font(ui_font(Weight::Semibold)),
                text("20-20-20 eye break").size(12).color(k.secondary),
            ]
            .spacing(2)
            .width(Length::Fill),
            button(icon(Icon::X, 13).color(k.tertiary))
                .padding(6)
                .on_press(BreakMsg::Finish(CODE_DONE))
                .style(button_paint(k, Btn::Plain)),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let countdown = row![
            text(format!("{:02}s", self.remaining))
                .size(34)
                .color(k.text)
                .font(crate::theme::serif_font()),
            Space::new().width(Length::Fill),
            text("Look ~20 ft (6 m) away\nand blink gently.")
                .size(12)
                .color(k.secondary),
        ]
        .align_y(Alignment::Center);

        let bar =
            container(container(Space::new().width(fill_w).height(6)).style(fill(k.accent, 999.)))
                .width(Length::Fill)
                .height(6)
                .style(fill(k.track, 999.));

        let postpone_btn = |label: &'static str, code: i32| -> Element<'_, BreakMsg> {
            button(
                text(label)
                    .size(12)
                    .color(k.text)
                    .font(ui_font(Weight::Medium)),
            )
            .padding([6, 10])
            .on_press(BreakMsg::Finish(code))
            .style(button_paint(k, Btn::Push))
            .into()
        };

        let actions = row![
            postpone_btn("+10m", CODE_POSTPONE_10),
            postpone_btn("30m", CODE_POSTPONE_30),
            postpone_btn("40m", CODE_POSTPONE_40),
            Space::new().width(Length::Fill),
            button(
                text("Done")
                    .size(12)
                    .color(Color::WHITE)
                    .font(ui_font(Weight::Semibold)),
            )
            .padding([6, 14])
            .on_press(BreakMsg::Finish(CODE_DONE))
            .style(button_paint(k, Btn::Primary)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let card = container(
            column![
                header,
                countdown,
                bar,
                Space::new().height(Length::Fill),
                actions,
            ]
            .spacing(14)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(20)
        .style(move |_: &Theme| container::Style {
            background: Some(k.group.into()),
            border: iced::Border {
                color: k.separator,
                width: 1.,
                radius: 16.into(),
            },
            ..Default::default()
        });

        // Pressing anywhere outside the buttons moves the window.
        mouse_area(card).on_press(BreakMsg::Drag).into()
    }
}
