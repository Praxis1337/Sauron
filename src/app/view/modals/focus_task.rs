//! The Focus task popup: its title, description and subtasks, all
//! editable in place. Its footer button is drawn by `sheet_footer`.

use super::super::super::{App, Msg};
use super::super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, container, row, Column, Row, Space},
    Alignment, Color, Length, Theme,
};

impl App {
    /// The task `id`, open for editing.
    pub(super) fn focus_task_form(&self, k: Colors, id: u64) -> El<'_> {
        use crate::app::update::focus::{
            edits_saved_in, FocusMsg, TASKS_PAUSED, TASK_SUBTASK_FIELD,
        };
        use iced::widget::{text, text_editor, text_input};
        use sauron::focus::{list_name, short_time};
        let mut body = Column::new().spacing(12);
        let Some(task) = self.focus.task(id) else {
            body = body.push(sheet_title(k, "Task not found"));
            // Gone in a reload: the notice says why (and where edits went).
            if !self.focus.error.is_empty() {
                body = body.push(text(&self.focus.error).size(12).color(k.warning));
            }
            body = body.push(row![
                fill_w(),
                btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
            ]);
            return container(body).into();
        };
        let Some(draft) = self.focus.task_editor.as_ref().filter(|d| d.id == id) else {
            body = body.push(sheet_title(k, &task.title)).push(row![
                fill_w(),
                btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
            ]);
            return container(body).into();
        };

        // Seamless click-to-edit input styling (transparent until hovered/focused).
        let inline_input_style = move |_: &Theme, st: text_input::Status| {
            let active = matches!(
                st,
                text_input::Status::Hovered | text_input::Status::Focused { .. }
            );
            let focused = matches!(st, text_input::Status::Focused { .. });
            text_input::Style {
                background: if active {
                    alpha(k.field, if k.dark { 0.45 } else { 0.7 }).into()
                } else {
                    Color::TRANSPARENT.into()
                },
                border: iced::Border {
                    color: if focused {
                        alpha(k.accent, 0.65)
                    } else if active {
                        k.field_edge
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.,
                    radius: 6.into(),
                },
                icon: k.secondary,
                placeholder: k.tertiary,
                value: k.text,
                selection: alpha(k.accent, 0.35),
            }
        };

        // Header: big editable title; the footer button closes.
        body = body.push(
            text_input("Task title", &draft.title)
                .on_input(|s| Msg::Flow(FocusMsg::TaskTitle(s)))
                .size(22)
                .padding([6, 8])
                .font(crate::theme::serif_font())
                .style(inline_input_style),
        );
        // Paused, typing here changes nothing: say why at once.
        let paused = self.tasks_paused();
        if paused {
            body = body.push(text(TASKS_PAUSED).size(12).color(k.warning));
            // Edits sent to a copy aren't waiting here: say where they are.
            if let Some(copy) = &self.focus.tasks_conflict_copy {
                body = body.push(text(edits_saved_in(copy)).size(12).color(k.warning));
            }
        }

        // Subtle read-only metadata strip (no status buttons — users drag cards).
        let mut meta = Row::new().spacing(8).align_y(Alignment::Center);
        meta = meta.push(
            container(strong(task.section.name(), 11, k.secondary))
                .padding([3, 10])
                .style(boxed(k.track, k.separator, 1., 999.)),
        );
        if let Some(l) = &task.list {
            meta = meta.push(
                container(label(list_name(l), 11, k.text))
                    .padding([3, 10])
                    .style(boxed(k.track, k.separator, 1., 999.)),
            );
        }
        if !task.date.trim().is_empty() {
            meta = meta.push(label(
                super::super::focus::relative_due(&task.date),
                12,
                k.accent,
            ));
        }
        if task.spent >= 60 {
            meta = meta.push(label(
                format!("Logged {}", short_time(task.spent)),
                12,
                k.tertiary,
            ));
        }
        body = body.push(meta);

        // Multi-line click-to-edit Description.
        body = body.push(strong("Description", 12, k.secondary)).push(
            container(crate::wheel::by_lines(
                text_editor(&draft.desc_editor)
                    .placeholder("Add a description…")
                    .on_action(|a| Msg::Flow(FocusMsg::TaskDescAction(a)))
                    .padding([10, 12])
                    .size(13)
                    .height(Length::Fixed(170.))
                    .style(super::super::focus::editor_style(k)),
            ))
            .width(Length::Fill)
            .style(boxed(
                alpha(k.field, if k.dark { 0.35 } else { 0.6 }),
                k.separator,
                1.,
                8.,
            )),
        );

        // Interactive click-to-edit Subtasks.
        let done_n = draft.steps.iter().filter(|s| s.1).count();
        let sub_hdr = if draft.steps.is_empty() {
            "Subtasks".to_string()
        } else {
            format!("Subtasks · {done_n}/{}", draft.steps.len())
        };
        let mut sub_list = Column::new().spacing(6);
        for (i, (step, done)) in draft.steps.iter().enumerate() {
            sub_list = sub_list.push(
                row![
                    button(
                        container(if *done {
                            El::from(icon(Icon::Check, 11).color(Color::WHITE))
                        } else {
                            Space::new().width(11).height(11).into()
                        })
                        .width(18)
                        .height(18)
                        .align_x(alignment::Horizontal::Center)
                        .align_y(alignment::Vertical::Center)
                        .style(boxed(
                            if *done { k.accent } else { Color::TRANSPARENT },
                            if *done { k.accent } else { k.control_edge },
                            1.,
                            5.,
                        )),
                    )
                    .padding(0)
                    .on_press(Msg::Flow(FocusMsg::TaskStepToggle(i)))
                    .style(button_paint(k, Btn::Plain)),
                    text_input("Subtask", step)
                        .on_input(move |s| Msg::Flow(FocusMsg::TaskStepText(i, s)))
                        .size(13)
                        .padding([5, 8])
                        .style(inline_input_style),
                    button(icon(Icon::X, 11).color(k.tertiary))
                        .padding([4, 6])
                        .on_press(Msg::Flow(FocusMsg::TaskStepRemove(i)))
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        sub_list = sub_list.push(
            text_input("Add a subtask… (press Enter for next)", &draft.new_step)
                .id(TASK_SUBTASK_FIELD)
                .on_input(|s| Msg::Flow(FocusMsg::TaskNewStep(s)))
                .on_submit(Msg::Flow(FocusMsg::TaskAddStep))
                .size(13)
                .padding([6, 8])
                .style(inline_input_style),
        );
        body = body.push(strong(sub_hdr, 12, k.secondary)).push(sub_list);

        // The pause notice shows once, under the title.
        if !draft.error.is_empty() && !(paused && draft.error == TASKS_PAUSED) {
            body = body.push(text(&draft.error).size(12).color(k.warning));
        }
        // The footer is pinned under the scrolling body by sheet().
        self.with_form_error(k, body)
    }
}
