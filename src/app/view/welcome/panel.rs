//! The panel the tools and the What's new tour share: words on the left, and
//! on the right the island itself ([`super::island`]) or a little picture
//! ([`super::demo`]).

use super::super::El;
use super::{
    demo::{Demo, ToolDemo},
    intro_ghost, line, Pen, INTRO_ACCENT, INTRO_SUB, INTRO_TEXT,
};
use crate::{
    app::{
        welcome::{self, Step},
        App, Msg,
    },
    layers::clean_canvas,
    theme::{fill, pad, serif_font, ui_font},
};
use iced::{
    alignment,
    font::Weight,
    widget::{canvas, column, container, row, text, Row, Space},
    Alignment, Color, Length,
};

/// The words beside a panel's picture: small capitals, a title, a line.
fn words(step: Step) -> [&'static str; 3] {
    match step {
        Step::NewIsland => [
            "THE ISLAND",
            "Meet the island.",
            "The time and your hours, in the top bar. Click it for your month.",
        ],
        Step::NewMessages => [
            "IN THE ISLAND",
            "Messages and music, right there.",
            "Notifications now come out of the island instead of GNOME. Your music pauses by itself during calls.",
        ],
        Step::NewAttendo => [
            "LOG TIME",
            "Your week, as Attendo counts it.",
            "Sign in to Attendo. Sauron then follows your counted days and your goal.",
        ],
        Step::Island => [
            "ISLAND",
            "It all happens up here.",
            "The time, your messages and your music, in the top bar. Click it for your month.",
        ],
        Step::LogTime => [
            "LOG TIME",
            "Know your log time.",
            "Counted on your post; locked time never counts. Sign in to Attendo to follow your counted days.",
        ],
        Step::Share => [
            "CLUSTER SHARE",
            "Send files straight to another post.",
            "Files, folders and text across the campus network. Encrypted, no cloud.",
        ],
        Step::Monitor => [
            "MONITOR",
            "Know what touches your session.",
            "A heads-up when your screen, mic or camera is used, or someone connects remotely.",
        ],
        Step::Vault => [
            "VAULT",
            "Lock your folders and browser.",
            "Encrypted with gocryptfs. Unlock with your password, your phone or your face.",
        ],
        Step::Beta | Step::Community | Step::Coming | Step::Notice => ["", "", ""],
    }
}

impl App {
    /// A step of the panel the tools share: words on the left, and what
    /// they're about on the right (the island itself, or a little picture).
    pub(super) fn intro_panel(&self, w: &welcome::Welcome, step: Step, pen: Pen) -> El<'_> {
        let [kicker, title, sub] = words(step);
        let (a, b, c) = (pen.rise(0., 0.7), pen.rise(0.15, 0.7), pen.rise(0.05, 0.6));
        let mut said = column![
            text(kicker)
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(pen.colour(INTRO_ACCENT, 1.)),
            line(
                text(title)
                    .size(if pen.narrow { 34. } else { 42. })
                    .font(serif_font())
                    .line_height(1.1)
                    .color(pen.colour(INTRO_TEXT, a))
                    .into(),
                a,
            ),
            line(
                text(sub)
                    .size(15)
                    .font(ui_font(Weight::Medium))
                    .line_height(1.5)
                    .color(pen.colour(INTRO_SUB, b))
                    .into(),
                b,
            ),
        ]
        .spacing(14)
        .max_width(if pen.narrow { 320 } else { 400 });
        if step.is_tool() {
            // Where this one is among the tools.
            let mut dots = Row::new().spacing(8).align_y(Alignment::Center);
            for tool in w.steps.iter().filter(|s| s.is_tool()) {
                let on = *tool == step;
                let tone = if on {
                    pen.colour(INTRO_ACCENT, 1.)
                } else {
                    Color::from_rgba(1., 1., 1., 0.25 * pen.alpha)
                };
                dots = dots.push(
                    container(Space::new().width(if on { 26 } else { 6 }).height(6))
                        .style(fill(tone, 3.)),
                );
            }
            said = said.push(container(dots).padding(pad(8., 0., 0., 0.)));
        } else if matches!(step, Step::NewIsland | Step::NewMessages) {
            let can = w.leaving.is_none() && b * pen.alpha > 0.5;
            let settings = intro_ghost(
                "Island settings",
                b * pen.alpha,
                can.then_some(Msg::WelcomeIsland),
            );
            said = said.push(container(settings).padding(pad(6., 0., 0., 0.)));
        }
        let tool = match step {
            Step::Share => Some(Demo::Share),
            Step::Monitor => Some(Demo::Monitor),
            Step::Vault => Some(Demo::Vault),
            // Without the island, the week filling in.
            Step::LogTime | Step::NewAttendo => (!w.island).then_some(Demo::LogTime),
            Step::Island | Step::NewIsland | Step::NewMessages => None,
            // Not on this panel.
            Step::Beta | Step::Community | Step::Coming | Step::Notice => None,
        };
        let shown: El<'_> = match tool {
            Some(tool) => {
                let (dw, dh) = if pen.narrow {
                    (300., 230.)
                } else {
                    (380., 290.)
                };
                let demo = clean_canvas(
                    canvas::Canvas::new(ToolDemo {
                        tool,
                        lt: pen.lt,
                        alpha: c * pen.alpha,
                    })
                    .width(Length::Fixed(dw))
                    .height(Length::Fixed(dh)),
                );
                container(demo)
                    .padding(pad((1. - c) * 16., 0., 0., 0.))
                    .into()
            }
            None => self.intro_island(step, pen.lt, pen.alpha),
        };
        container(
            row![said, shown]
                .spacing(if pen.narrow { 32 } else { 56 })
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .into()
    }
}
