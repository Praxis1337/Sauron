//! The alert window: a small, always-on-top window centred on screen, so an
//! alert reaches the person even when BeauCold is minimised or behind other
//! windows.
//!
//! The main app runs it as a separate process (`beaucold --alert dark|light`)
//! and writes the title on the first line of stdin and the details after it.
//! The process exits with [`SHOW_ACTIVITY`] when the person asks to see the
//! activity feed, and with 0 when they dismiss the alert.
use crate::{
    icons::{icon, Icon},
    theme::{self, boxed, button_paint, ui_font, Btn, Colors},
};
use beaucold::config::ThemeMode;
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{button, canvas, column, container, mouse_area, text, Column, Row, Space},
    window, Alignment, Element, Length, Pixels, Rectangle, Renderer, Size, Subscription, Task,
    Theme,
};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command as Process, ExitCode, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// Exit status meaning "show the activity feed".
pub const SHOW_ACTIVITY: i32 = 10;
/// Upper bound on what the main app sends, so a stray pipe can't stall the window.
const MAX_INPUT: u64 = 16 * 1024;

static ACTIVITY: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
pub enum Msg {
    Dismiss,
    Activity,
    Drag,
    Frame,
}

struct Popup {
    k: Colors,
    title: String,
    detail: String,
    /// The main button's text ("OK", or "Leave it running").
    button: String,
    opened: Instant,
}

/// Size of the warning badge, including room for its pulse.
const BADGE: f32 = 84.;

/// The warning badge: a tinted circle with the warning sign, and a red ring
/// that keeps pulsing outward from it.
struct Badge {
    k: Colors,
    t: f32,
}

impl canvas::Program<Msg> for Badge {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (k, c) = (self.k, frame.center());
        let core = 28.;
        let p = (self.t / 1.8).fract();
        frame.stroke(
            &canvas::Path::circle(c, core + (BADGE / 2. - core - 2.) * p),
            canvas::Stroke::default()
                .with_color(theme::alpha(k.danger, 0.8 * (1. - p)))
                .with_width(2.),
        );
        frame.fill(&canvas::Path::circle(c, core), theme::alpha(k.danger, 0.16));
        frame.fill_text(canvas::Text {
            content: Icon::AlertTriangle.glyph().to_string(),
            position: c,
            color: k.danger,
            size: Pixels(30.),
            line_height: text::LineHeight::Relative(1.0),
            font: crate::icons::FONT,
            align_x: iced::widget::text::Alignment::Center,
            max_width: f32::INFINITY,
            align_y: alignment::Vertical::Center,
            shaping: text::Shaping::Basic,
        });
        vec![frame.into_geometry()]
    }
}

/// Act on the alert window (its only one).
fn on_window(f: impl Fn(window::Id) -> Task<Msg> + Send + 'static) -> Task<Msg> {
    window::oldest().and_then(f)
}

impl Popup {
    fn new(
        (mode, title, detail, button): (ThemeMode, String, String, String),
    ) -> (Self, Task<Msg>) {
        let popup = Self {
            k: Colors::new(mode),
            title,
            detail,
            button,
            opened: Instant::now(),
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
        "BeauCold alert".into()
    }

    fn theme(&self) -> Theme {
        let k = self.k;
        Theme::custom(
            "BeauCold alert",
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
            Msg::Activity => {
                ACTIVITY.store(true, Ordering::Relaxed);
                on_window(window::close)
            }
            Msg::Dismiss => on_window(window::close),
            // Redraw for the pulse.
            Msg::Frame => Task::none(),
        }
    }

    fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            iced::event::listen_with(|e, _, _| match e {
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key:
                        iced::keyboard::Key::Named(
                            iced::keyboard::key::Named::Escape | iced::keyboard::key::Named::Enter,
                        ),
                    ..
                }) => Some(Msg::Dismiss),
                _ => None,
            }),
            // About 30 frames a second while the alert is open.
            iced::time::every(Duration::from_millis(33)).map(|_| Msg::Frame),
        ])
    }

    fn view(&self) -> Element<'_, Msg> {
        let k = self.k;
        let action = |kind: Btn, glyph: Option<Icon>, label: &str, msg: Msg| {
            let fg = if matches!(kind, Btn::Primary) {
                iced::Color::WHITE
            } else {
                k.text
            };
            let mut content = Row::new().spacing(5).align_y(Alignment::Center);
            if let Some(g) = glyph {
                content = content.push(icon(g, 13).color(fg));
            }
            let content = content.push(text(label.to_owned()).size(13));
            button(
                container(content)
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
            )
            .on_press(msg)
            .padding([5, 12])
            .width(Length::Fill)
            .style(button_paint(k, kind))
        };
        // Centred text needs the full width, or it is laid out past the left
        // edge; iced only centres single lines, so the text is wrapped here.
        let centred = |line: String, size: u16, color: iced::Color, bold: bool| {
            let t = text(line)
                .size(f32::from(size))
                .color(color)
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center);
            if bold {
                t.font(ui_font(Weight::Semibold))
            } else {
                t
            }
        };
        let mut lines = Column::new().spacing(2).push(Space::new().height(2));
        for line in wrap(&self.title, 38) {
            lines = lines.push(centred(line, 15, k.text, true));
        }
        lines = lines.push(Space::new().height(4));
        for line in wrap(&self.detail, 50) {
            lines = lines.push(centred(line, 12, k.secondary, false));
        }
        let badge = canvas(Badge {
            k,
            t: self.opened.elapsed().as_secs_f32(),
        })
        .width(BADGE)
        .height(BADGE);
        let body = column![
            badge,
            lines,
            Space::new().height(4),
            action(Btn::Primary, None, &self.button, Msg::Dismiss),
            action(Btn::Push, Some(Icon::List), "Show activity", Msg::Activity),
        ]
        .spacing(8)
        .align_x(Alignment::Center);
        // Dragging anywhere outside the buttons moves the window.
        mouse_area(
            container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(iced::alignment::Vertical::Center)
                .padding([18, 22])
                .style(boxed(k.group, theme::alpha(k.danger, 0.7), 1.5, 0.)),
        )
        .on_press(Msg::Drag)
        .into()
    }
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

/// Window height for this much text.
fn height(title: &str, detail: &str) -> f32 {
    let text = wrap(title, 38).len() * 22 + wrap(detail, 50).len() * 17;
    (240 + text).min(600) as f32
}

/// Entry point for `beaucold --alert <dark|light>`.
pub fn run(mode: &str, button: &str) -> ExitCode {
    let mode = if mode == "dark" {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let mut bytes = Vec::new();
    if std::io::stdin()
        .take(MAX_INPUT)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    // A cut-off character at the end must not lose the whole alert.
    let input = String::from_utf8_lossy(&bytes).into_owned();
    let (title, detail) = input.split_once('\n').unwrap_or((&input, ""));
    let (title, detail) = (title.trim().to_owned(), detail.trim().to_owned());
    if title.is_empty() {
        return ExitCode::FAILURE;
    }
    let button: String = button
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    let size = Size::new(380., height(&title, &detail));
    let window = window::Settings {
        size,
        resizable: false,
        decorations: false,
        level: window::Level::AlwaysOnTop,
        position: window::Position::Centered,
        icon: window::icon::from_rgba(
            include_bytes!("../assets/beaucold-128.rgba").to_vec(),
            128,
            128,
        )
        .ok(),
        platform_specific: window::settings::PlatformSpecific {
            application_id: "beaucold".into(),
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
    let start = std::sync::Mutex::new(Some((mode, title, detail, button)));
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
    .subscription(Popup::subscription)
    .settings(settings)
    .window(window)
    .run();
    match run {
        Ok(()) if ACTIVITY.load(Ordering::Relaxed) => ExitCode::from(SHOW_ACTIVITY as u8),
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Show an alert window from the main app and wait for it to close.
/// Returns whether the person asked to see the activity feed.
pub fn show(
    program: &Path,
    dark: bool,
    title: &str,
    detail: &str,
    button: &str,
) -> Result<bool, String> {
    let mut child = Process::new(program)
        .args(["--alert", if dark { "dark" } else { "light" }, button])
        .env_remove("SCREENGUARD_LOGIN")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not open the alert window: {e}"))?;
    // Passed on stdin, not the command line, so other accounts can't read it in ps.
    // Never more than the window reads: a longer message would fill the pipe
    // and leave this waiting forever. Cut on a character boundary.
    let mut message = format!("{title}\n{detail}");
    if message.len() as u64 > MAX_INPUT {
        let mut end = MAX_INPUT as usize - 3;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
        message.push('…');
    }
    let written = child
        .stdin
        .take()
        .map(|mut stdin| stdin.write_all(message.as_bytes()));
    let status = child.wait().map_err(|e| e.to_string())?;
    if !matches!(written, Some(Ok(()))) {
        return Err("Could not send the alert to its window.".into());
    }
    match status.code() {
        Some(0) => Ok(false),
        Some(SHOW_ACTIVITY) => Ok(true),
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
        assert!(short >= 200. && long > short && long <= 520.);
    }

    #[test]
    fn alert_window_reports_the_choice() {
        let dir = std::env::temp_dir().join(format!("bc-popup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A fresh file per run: rewriting a program that another test thread
        // may still hold open while it forks fails with "Text file busy".
        let fake = |code: i32| {
            let path = dir.join(format!("beaucold-{code}"));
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
                match show(&path, true, "Title", "Details", "OK") {
                    Err(e) if e.contains("Text file busy") => {
                        std::thread::sleep(std::time::Duration::from_millis(10))
                    }
                    other => return other,
                }
            }
            Err("still busy".into())
        };
        for (code, expected) in [(0, Ok(false)), (SHOW_ACTIVITY, Ok(true))] {
            assert_eq!(run(code), expected);
        }
        assert!(run(1).is_err_and(|e| e.contains("failed")));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(show(&dir.join("missing"), true, "Title", "Details", "OK").is_err());
    }
}
