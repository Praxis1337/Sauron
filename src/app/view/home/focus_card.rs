//! The Focus & Flow widget on Home: the task you're on comes first, in big
//! type, and the timer is a quiet line under it.
//!
//! - Square: the task, then the clock with a thin bar and a play button.
//! - Wide: the task and its next step (tick it here), the clock and play on
//!   the right, and the bar along the bottom.
//! - Tall: the task and every step, then the bar, clock and play.
//! - Large: the task and its steps, the rest of Now (tick it, or switch the
//!   timer to it), and the clock with the bar and play.

use super::super::{widgets::*, El};
use super::{
    cards::{card, card_head, serif_line, single_line, VALUE_PX},
    grid::TileLook,
};
use crate::{
    app::{focus::Mode, update::focus::FocusMsg, App, Msg},
    icons::{icon, Icon},
    theme::{alpha, boxed, fill, rgb, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, text, Column, Space},
    Alignment, Color, Length, Theme,
};
use sauron::{
    focus::Task,
    home_layout::{Shape, Widget},
};

/// Said on the card while `Tasks.md` can't be read.
const PAUSED_LINE: &str = "Can't read Tasks.md. Open Focus for details.";

/// A small round tick button.
fn tick<'a>(k: Colors, done: bool, msg: Option<Msg>) -> El<'a> {
    let inner: El<'a> = if done {
        icon(Icon::Check, 8).color(Color::WHITE).into()
    } else {
        Space::new().into()
    };
    button(
        container(inner)
            .width(15)
            .height(15)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(boxed(
                if done { k.accent } else { Color::TRANSPARENT },
                if done { k.accent } else { k.control_edge },
                1.5,
                8.,
            )),
    )
    .padding(0)
    .on_press_maybe(msg)
    .style(|_: &Theme, _| button::Style::default())
    .into()
}

impl App {
    pub(super) fn focus_card(&self, k: Colors, shape: Shape, h: f32, look: TileLook) -> El<'_> {
        let fo = &self.focus;
        // Unreadable `Tasks.md`: the timer stays, with its play button; the
        // tasks can't be changed, so their ticks rest and a line says why.
        let paused = self.tasks_paused();
        let t = &fo.timer;
        let live = !look.editing;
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
        let locked = self.logtime.snap.currently_locked && t.running;
        // What's on: the task the timer is attached to, else the first in Now.
        let task: Option<&Task> = fo.attached_task().or_else(|| fo.now().next());
        let title = task
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Nothing in Progress".into());
        let desc_preview: Option<&str> = if paused {
            Some(PAUSED_LINE)
        } else {
            task.and_then(|t| t.description.lines().map(str::trim).find(|l| !l.is_empty()))
        };
        // Ticking a task or a step changes `Tasks.md`.
        let edit = live && !paused;
        let progress = t.progress();
        // The header's tile is lit while the timer runs.
        let lit = t.running && !locked;
        // The mode word fits a Square's header; Large adds the minutes.
        let mode_word = match t.mode {
            Mode::Flow => "Flow",
            Mode::Sprint => "Sprint",
            Mode::Pomodoro => "Pomodoro",
        };
        let play = |size: f32| -> El<'_> {
            let accent = k.accent;
            button(
                container(
                    icon(
                        if t.running { Icon::Pause } else { Icon::Play },
                        (size * 0.36) as u16,
                    )
                    .color(Color::WHITE),
                )
                .width(size)
                .height(size)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center),
            )
            .padding(0)
            .on_press_maybe(live.then_some(Msg::Flow(FocusMsg::Toggle)))
            .style(move |_: &Theme, st| button::Style {
                background: Some(
                    match st {
                        button::Status::Hovered | button::Status::Pressed => alpha(accent, 0.85),
                        _ => accent,
                    }
                    .into(),
                ),
                border: iced::Border {
                    radius: (size / 2.).into(),
                    ..Default::default()
                },
                ..Default::default()
            })
            .into()
        };
        // A task's steps, each with its own tick.
        let steps = |max: usize| -> El<'_> {
            let mut c = Column::new().spacing(7);
            if let Some(task) = task {
                for (i, (step, done)) in task.steps.iter().enumerate().take(max) {
                    c = c.push(
                        row![
                            tick(
                                k,
                                *done,
                                edit.then_some(Msg::Flow(FocusMsg::StepToggle(task.id, i)))
                            ),
                            single_line(step, 12, if *done { k.tertiary } else { k.text }),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                if task.steps.len() > max {
                    c = c.push(label(
                        format!("+ {} more", task.steps.len() - max),
                        11,
                        k.tertiary,
                    ));
                }
                if task.steps.is_empty() {
                    c = c.push(label("No steps yet.", 12, k.tertiary));
                }
            } else {
                c = c.push(label("Add a task in Focus.", 12, k.tertiary));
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
                    card_head(k, Widget::Focus, lit, mode_word, None, None),
                    container(if paused {
                        label(PAUSED_LINE, 13, k.secondary).width(Length::Fill)
                    } else {
                        serif_line(&title, VALUE_PX, k.text)
                            .wrapping(text::Wrapping::WordOrGlyph)
                            .width(Length::Fill)
                    })
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .clip(true),
                    row![
                        column![mono(&clock, k.secondary), thin_bar(k, progress, color, 3.)]
                            .spacing(5)
                            .width(Length::Fill),
                        play(30.),
                    ]
                    .spacing(10)
                    .align_y(Alignment::End),
                ]
                .spacing(6)
                .width(Length::Fill)
                .height(Length::Fill),
            ),
            Shape::Wide => {
                let next = task.and_then(|t| t.next_step().map(|i| (t.id, i, &t.steps[i].0)));
                let next_row: El<'_> = match next {
                    Some((id, i, step)) => row![
                        tick(
                            k,
                            false,
                            edit.then_some(Msg::Flow(FocusMsg::StepToggle(id, i)))
                        ),
                        single_line(step, 12, k.secondary),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .into(),
                    None => label(
                        if task.is_some() {
                            "Every step done."
                        } else {
                            "Add a task in Focus."
                        },
                        12,
                        k.tertiary,
                    )
                    .into(),
                };
                card(
                    k,
                    false,
                    look,
                    [14, 18],
                    column![
                        row![
                            card_head(k, Widget::Focus, lit, mode_word, None, Some(title.clone()))
                                .push(if let Some(d) = desc_preview {
                                    single_line(d, 11, k.tertiary)
                                } else {
                                    next_row
                                }),
                            column![serif_line(&clock, 32., k.text), play(34.)]
                                .spacing(8)
                                .align_x(Alignment::End),
                        ]
                        .spacing(16)
                        .height(Length::Fill),
                        thin_bar(k, progress, color, 3.),
                    ]
                    .spacing(8)
                    .height(Length::Fill),
                )
            }
            Shape::Tall => {
                let mut col = column![
                    card_head(k, Widget::Focus, lit, mode_word, None, None),
                    container(
                        serif_line(&title, VALUE_PX, k.text)
                            .wrapping(text::Wrapping::WordOrGlyph)
                            .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .max_height(72.)
                    .clip(true),
                ]
                .spacing(6)
                .width(Length::Fill)
                .height(Length::Fill);
                if let Some(d) = desc_preview {
                    col = col.push(single_line(d, 11, k.secondary));
                }
                col = col
                    .push(Space::new().height(2))
                    .push(
                        container(steps(((h - 230.) / 22.).max(1.) as usize))
                            .width(Length::Fill)
                            .clip(true),
                    )
                    .push(Space::new().height(Length::Fill))
                    .push(thin_bar(k, progress, color, 3.))
                    .push(
                        row![serif_line(&clock, 28., k.text), fill_w(), play(34.)]
                            .width(Length::Fill)
                            .align_y(Alignment::Center),
                    );
                card(k, false, look, [14, 16], col)
            }
            Shape::Large => {
                let open = fo.now().count();
                let mode = match t.mode {
                    Mode::Flow => "Flow".to_string(),
                    Mode::Sprint => format!("Sprint · {}m", t.sprint_min),
                    Mode::Pomodoro => format!("Pomodoro · {}m", t.work_min),
                };
                // The rest of Now: tick it done, or move the timer to it.
                let current = task.map(|t| t.id);
                let mut others = Column::new().spacing(4).push(label(
                    format!("{open} of 3 in Now"),
                    11,
                    k.tertiary,
                ));
                let mut any = false;
                for o in fo.now().filter(|o| Some(o.id) != current) {
                    any = true;
                    others = others.push(
                        row![
                            tick(k, false, edit.then_some(Msg::Flow(FocusMsg::Tick(o.id)))),
                            single_line(&o.title, 12, k.text),
                            button(text("Switch").size(11).color(k.accent))
                                .padding([1, 4])
                                .on_press_maybe(live.then_some(Msg::Flow(FocusMsg::Attach(o.id))))
                                .style(|_: &Theme, _| button::Style::default()),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                let mut c = column![card_head(
                    k,
                    Widget::Focus,
                    lit,
                    mode,
                    None,
                    Some(title.clone())
                )]
                .spacing(8)
                .height(Length::Fill);
                if let Some(d) = desc_preview {
                    c = c.push(single_line(d, 12, k.secondary));
                }
                c = c
                    .push(steps(((h - 230.) / 22.).clamp(1., 4.) as usize))
                    .push(Space::new().height(Length::Fill));
                if any {
                    c = c.push(
                        column![
                            container(Space::new().width(Length::Fill).height(1))
                                .style(fill(k.separator, 0.)),
                            others,
                        ]
                        .spacing(7),
                    );
                }
                c = c.push(
                    row![
                        serif_line(&clock, 32., k.text),
                        container(thin_bar(k, progress, color, 3.)).width(Length::Fill),
                        play(34.),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                );
                card(k, false, look, [16, 18], c)
            }
        }
    }
}
