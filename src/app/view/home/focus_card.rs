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
    cards::{card, serif},
    grid::{caps, TileLook},
    share_card::single_line,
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
use sauron::{focus::Task, home_layout::Shape};

/// A thin progress bar.
fn bar<'a>(k: Colors, frac: f32, color: Color, height: f32) -> El<'a> {
    let p = (frac.clamp(0., 1.) * 1000.).round() as u16;
    let inner: El<'a> = match p {
        0 => Space::new().width(Length::Fill).height(height).into(),
        1000.. => container(Space::new().width(Length::Fill).height(height))
            .style(fill(color, 2.))
            .into(),
        _ => row![
            container(Space::new().height(height))
                .width(Length::FillPortion(p))
                .style(fill(color, 2.)),
            Space::new()
                .width(Length::FillPortion(1000 - p))
                .height(height),
        ]
        .into(),
    };
    container(inner)
        .width(Length::Fill)
        .style(fill(k.track, 2.))
        .into()
}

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
        if fo.tasks_revision == sauron::focus::Revision::Unreadable {
            return card(
                k,
                false,
                look,
                [16, 18],
                column![
                    label("Focus", 14, k.text),
                    label(
                        "Can't read Tasks.md. Open Focus for details.",
                        13,
                        k.secondary
                    ),
                ]
                .spacing(8),
            );
        }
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
        let desc_preview: Option<&str> =
            task.and_then(|t| t.description.lines().map(str::trim).find(|l| !l.is_empty()));
        let progress = t.progress();

        // NOW, lit while the timer runs.
        let head = |extra: String| -> El<'_> {
            row![
                dot(
                    if t.running && !locked {
                        color
                    } else {
                        k.tertiary
                    },
                    7.
                ),
                caps("In Progress", if t.running { color } else { k.secondary }),
                label(extra, 11, k.tertiary).wrapping(text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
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
                                live.then_some(Msg::Flow(FocusMsg::StepToggle(task.id, i)))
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
        let steps_word = task
            .filter(|t| !t.steps.is_empty())
            .map(|t| {
                format!(
                    "· {}/{} steps",
                    t.steps.iter().filter(|s| s.1).count(),
                    t.steps.len()
                )
            })
            .unwrap_or_default();

        match shape {
            Shape::Square => card(
                k,
                false,
                look,
                [14, 16],
                column![
                    head(String::new()),
                    container(
                        serif(&title, 22., k.text)
                            .wrapping(text::Wrapping::WordOrGlyph)
                            .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .clip(true),
                    row![
                        column![mono(&clock, k.secondary), bar(k, progress, color, 3.)]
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
                            live.then_some(Msg::Flow(FocusMsg::StepToggle(id, i)))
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
                            column![
                                head(steps_word),
                                container(
                                    serif(&title, 22., k.text).wrapping(text::Wrapping::None)
                                )
                                .width(Length::Fill)
                                .clip(true),
                                if let Some(d) = desc_preview {
                                    single_line(d, 11, k.tertiary)
                                } else {
                                    next_row
                                },
                            ]
                            .spacing(6)
                            .width(Length::Fill),
                            column![serif(&clock, 32., k.text), play(34.)]
                                .spacing(8)
                                .align_x(Alignment::End),
                        ]
                        .spacing(16)
                        .height(Length::Fill),
                        bar(k, progress, color, 3.),
                    ]
                    .spacing(8)
                    .height(Length::Fill),
                )
            }
            Shape::Tall => {
                let mut col = column![
                    head(String::new()),
                    container(
                        serif(&title, 22., k.text)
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
                    .push(bar(k, progress, color, 3.))
                    .push(
                        row![serif(&clock, 28., k.text), fill_w(), play(34.)]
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
                let mut others = Column::new().spacing(4);
                let mut any = false;
                for o in fo.now().filter(|o| Some(o.id) != current) {
                    any = true;
                    others = others.push(
                        row![
                            tick(k, false, live.then_some(Msg::Flow(FocusMsg::Tick(o.id)))),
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
                let mut c = column![
                    row![
                        head(format!("· {open} of 3")),
                        fill_w(),
                        label(mode, 11, k.tertiary),
                    ]
                    .align_y(Alignment::Center),
                    container(serif(&title, 22., k.text).wrapping(text::Wrapping::None))
                        .width(Length::Fill)
                        .clip(true),
                ]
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
                        serif(&clock, 32., k.text),
                        container(bar(k, progress, color, 3.)).width(Length::Fill),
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
