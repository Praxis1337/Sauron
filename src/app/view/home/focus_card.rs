//! The Focus & Flow widget on Home, in each of its shapes.
//!
//! - Square: the clock, and what it's timing.
//! - Wide: the ring with the clock, the task and its next step, Start/Pause.
//! - Tall: the clock, then what's in Now.
//! - Large: the ring and controls, Now with each next step, and the start
//!   of the latest note.

use super::super::{widgets::*, El};
use super::{
    cards::{badge, card, ring, serif},
    grid::{caps, TileLook},
    share_card::single_line,
};
use crate::{
    app::{focus::Mode, update::focus::FocusMsg, App, Msg},
    icons::{icon, Icon},
    theme::{alpha, button_paint, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, text, Column, Space, Stack},
    Alignment, Color, Length,
};
use sauron::{focus::short_time, home_layout::Shape};

impl App {
    pub(super) fn focus_card(&self, k: Colors, shape: Shape, h: f32, look: TileLook) -> El<'_> {
        let fo = &self.focus;
        let t = &fo.timer;
        let color = match t.mode {
            Mode::Flow => k.success,
            Mode::Sprint => rgb(0xd97757),
            Mode::Pomodoro => k.accent,
        };
        let s = t.shown();
        let clock = if s >= 3600 {
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        } else {
            format!("{}:{:02}", s / 60, s % 60)
        };
        let state = if self.logtime.snap.currently_locked && t.running {
            "Paused · locked".to_string()
        } else if t.finished {
            "Done".to_string()
        } else if t.running {
            t.mode.name().to_string()
        } else {
            "Ready".to_string()
        };
        let task = fo.attached_task();
        let doing = task
            .map(|t| t.title.clone())
            .or_else(|| fo.now().next().map(|t| t.title.clone()))
            .unwrap_or_else(|| "Nothing in Now".into());
        let toggle = |size: u16| -> El<'_> {
            button(
                row![
                    icon(if t.running { Icon::Pause } else { Icon::Play }, size)
                        .color(Color::WHITE),
                    text(if t.running { "Pause" } else { "Start" })
                        .size(12)
                        .color(Color::WHITE),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([5, 12])
            .on_press_maybe((!look.editing).then_some(Msg::Flow(FocusMsg::Toggle)))
            .style(button_paint(k, Btn::Primary))
            .into()
        };
        let big_ring = |size: f32, stroke: f32, font: f32| -> El<'_> {
            Stack::new()
                .push(ring(t.progress(), color, k, size, stroke))
                .push(
                    container(serif(clock.clone(), font, k.text))
                        .width(size)
                        .height(size)
                        .align_x(alignment::Horizontal::Center)
                        .align_y(alignment::Vertical::Center),
                )
                .into()
        };
        // Now's tasks, each with its next step.
        let now_list = |max: usize, steps: bool| -> El<'_> {
            let mut c = Column::new().spacing(6);
            for t in fo.now().take(max) {
                let timing = fo.attached == Some(t.id);
                let mut r = column![row![
                    dot(if timing { color } else { k.control_edge }, 7.),
                    single_line(&t.title, 13, k.text),
                    label(
                        if t.spent >= 60 {
                            short_time(t.spent)
                        } else {
                            String::new()
                        },
                        11,
                        k.tertiary
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)]
                .spacing(2);
                if steps {
                    if let Some(i) = t.next_step() {
                        r = r.push(
                            container(single_line(
                                format!("Next: {}", t.steps[i].0),
                                11,
                                k.tertiary,
                            ))
                            .padding(iced::Padding::ZERO.left(15)),
                        );
                    }
                }
                c = c.push(r);
            }
            if fo.now().next().is_none() {
                c = c.push(label("Nothing in Now", 12, k.tertiary));
            }
            c.into()
        };
        match shape {
            Shape::Square => card(
                k,
                false,
                look,
                [14, 16],
                column![
                    row![
                        badge(k, Icon::Play, t.running, 30.),
                        fill_w(),
                        label(state, 11, if t.running { color } else { k.tertiary }),
                    ]
                    .align_y(Alignment::Center),
                    Space::new().height(Length::Fill),
                    serif(clock, 30., k.text),
                    single_line(doing, 12, k.secondary),
                ]
                .spacing(4),
            ),
            Shape::Wide => {
                let step = task
                    .or_else(|| fo.now().next())
                    .and_then(|t| t.next_step().map(|i| t.steps[i].0.clone()));
                card(
                    k,
                    false,
                    look,
                    [14, 18],
                    row![
                        big_ring(86., 7., 19.),
                        column![
                            row![caps("Focus", color), fill_w(), label(state, 11, k.tertiary)]
                                .align_y(Alignment::Center),
                            single_line(doing, 15, k.text),
                            single_line(
                                step.map(|s| format!("Next: {s}")).unwrap_or_default(),
                                12,
                                k.secondary
                            ),
                            Space::new().height(2),
                            toggle(11),
                        ]
                        .spacing(4),
                    ]
                    .spacing(16)
                    .align_y(Alignment::Center),
                )
            }
            Shape::Tall => card(
                k,
                false,
                look,
                [14, 16],
                column![
                    row![
                        badge(k, Icon::Play, t.running, 26.),
                        strong("Focus", 13, k.text),
                        fill_w()
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    serif(clock, 32., k.text),
                    label(state, 12, if t.running { color } else { k.secondary }),
                    Space::new().height(6),
                    caps("Now", k.tertiary),
                    now_list(((h - 200.) / 24.).max(1.) as usize, false),
                    Space::new().height(Length::Fill),
                    toggle(11),
                ]
                .spacing(5)
                .height(Length::Fill),
            ),
            Shape::Large => {
                let latest = fo
                    .notes
                    .first()
                    .map(|n| {
                        n.text
                            .lines()
                            .filter(|l| !l.trim().is_empty())
                            .take(3)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "No notes yet.".into());
                card(
                    k,
                    false,
                    look,
                    [16, 18],
                    column![
                        row![
                            big_ring(120., 9., 26.),
                            column![
                                row![
                                    caps("Focus & Flow", color),
                                    fill_w(),
                                    label(state, 11, k.tertiary)
                                ]
                                .align_y(Alignment::Center),
                                now_list(3, true),
                                Space::new().height(4),
                                toggle(11),
                            ]
                            .spacing(8)
                            .width(Length::Fill),
                        ]
                        .spacing(16)
                        .align_y(Alignment::Center),
                        Space::new().height(Length::Fill),
                        container(mono(latest, k.secondary).size(11))
                            .width(Length::Fill)
                            .padding([8, 10])
                            .clip(true)
                            .style(crate::theme::fill(
                                alpha(if k.dark { rgb(0x262624) } else { rgb(0xf6f3ec) }, 1.),
                                10.
                            )),
                    ]
                    .spacing(10),
                )
            }
        }
    }
}
