//! Focus & Flow, laid out like Pages or Finder: a toolbar (Tasks or Notes,
//! your lists, Obsidian), the page, and an inspector on the right that
//! follows what you pick: a small timer on top, then Timer and Task tabs. Hidden, the inspector folds to a rail with the clock.
//!
//! Motion: the toolbar's pill and the tabs' underline slide, pages rise in,
//! the inspector slides in, tasks slide into their new column, and the
//! timer's ring moves each second.

use super::{
    widgets::{btn, dot, ease_out, fill_w, label, mono, segmented, since, strong},
    El, MAX_CONTENT_WIDE,
};
use crate::{
    app::{
        focus::{Mode, Pane, Part, ROUNDS, SPRINT_PRESETS},
        update::focus::{FocusMsg, LIST_FIELD, SPRINT_FIELD, TASK_TITLE_FIELD},
        App, Msg,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, button_paint, fill, pad, rgb, Btn, Colors},
};
use iced::{
    alignment, mouse,
    widget::{
        button, canvas, column, container, mouse_area, pin, rich_text, row, scrollable, span, text,
        text_editor, text_input, Column, Row, Space, Stack,
    },
    Alignment, Color, Element, Length, Point, Radians, Rectangle, Renderer, Theme,
};
use sauron::focus::{self as files, list_name, short_time, Section, Task};
use std::f32::consts::PI;

fn f(m: FocusMsg) -> Msg {
    Msg::Flow(m)
}

/// A list's colour, from its tag.
fn list_color(tag: &str) -> Color {
    match tag {
        "project" => rgb(0x4a6fd0),
        "exam" => rgb(0xc99a2e),
        "eval" => rgb(0x4f9a62),
        t => {
            // Any other tag: a steady colour of its own.
            let h = t
                .bytes()
                .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            [rgb(0x9a7ff0), rgb(0xe0679a), rgb(0x3fa7a0), rgb(0xd97757)][(h % 4) as usize]
        }
    }
}

fn mode_color(k: Colors, m: Mode) -> Color {
    match m {
        Mode::Flow => k.success,
        Mode::Sprint => rgb(0xd97757),
        Mode::Pomodoro => k.accent,
    }
}

/// A progress ring.
struct Ring {
    frac: f32,
    color: Color,
    track: Color,
    width: f32,
}

impl canvas::Program<Msg> for Ring {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{path::Arc, stroke, Frame, Path, Stroke};
        let mut frame = Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width / 2., bounds.height / 2.);
        let radius = (bounds.width.min(bounds.height) - self.width) / 2.;
        let stroke = |c: Color| {
            Stroke::default()
                .with_color(c)
                .with_width(self.width)
                .with_line_cap(stroke::LineCap::Round)
        };
        frame.stroke(&Path::circle(center, radius), stroke(self.track));
        if self.frac > 0.002 {
            let arc = Path::new(|b| {
                b.arc(Arc {
                    center,
                    radius,
                    start_angle: Radians(-PI / 2.),
                    end_angle: Radians(-PI / 2. + 2. * PI * self.frac.min(1.)),
                })
            });
            frame.stroke(&arc, stroke(self.color));
        }
        vec![frame.into_geometry()]
    }
}

fn ring<'a>(frac: f32, color: Color, k: Colors, size: f32, width: f32) -> El<'a> {
    clean_canvas(
        canvas(Ring {
            frac,
            color,
            track: k.track,
            width,
        })
        .width(size)
        .height(size),
    )
}

/// A thin bar.
fn meter<'a>(k: Colors, frac: f32, color: Color) -> El<'a> {
    let p = (frac.clamp(0., 1.) * 1000.).round() as u16;
    let inner: El<'a> = match p {
        0 => Space::new().width(Length::Fill).height(4).into(),
        1000.. => container(Space::new().width(Length::Fill).height(4))
            .style(fill(color, 2.))
            .into(),
        _ => row![
            container(Space::new().height(4))
                .width(Length::FillPortion(p))
                .style(fill(color, 2.)),
            Space::new().width(Length::FillPortion(1000 - p)).height(4),
        ]
        .into(),
    };
    container(inner)
        .width(Length::Fill)
        .style(fill(k.track, 2.))
        .into()
}

fn card_style(k: Colors) -> impl Fn(&Theme) -> container::Style + Copy {
    boxed(
        if k.dark { rgb(0x30302e) } else { Color::WHITE },
        if k.dark { rgb(0x3a3936) } else { rgb(0xe8e3d7) },
        1.,
        12.,
    )
}

fn serif<'a>(s: impl ToString, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string())
        .size(size)
        .color(color)
        .font(crate::theme::serif_font())
}

/// A round check button.
fn check<'a>(k: Colors, done: bool, msg: Msg) -> El<'a> {
    let inner: El<'a> = if done {
        icon(Icon::Check, 10).color(Color::WHITE).into()
    } else {
        Space::new().into()
    };
    button(
        container(inner)
            .width(18)
            .height(18)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(boxed(
                if done { k.accent } else { Color::TRANSPARENT },
                if done { k.accent } else { k.control_edge },
                1.5,
                9.,
            )),
    )
    .padding(0)
    .on_press(msg)
    .style(button_paint(k, Btn::Plain))
    .into()
}

fn small<'a>(k: Colors, s: &str, msg: Option<Msg>) -> El<'a> {
    button(text(s.to_string()).size(11))
        .padding([3, 10])
        .on_press_maybe(msg)
        .style(button_paint(k, Btn::Push))
        .into()
}

/// The inspector's width (a little less in a narrow window), and the slim
/// rail it folds to.
const INSPECTOR_W: f32 = 300.;
const INSPECTOR_W_NARROW: f32 = 270.;
const RAIL_W: f32 = 58.;
/// The narrowest a task column gets before the columns scroll sideways.
const COLUMN_MIN: f32 = 200.;
/// Padding inside the inspector.
const IN_PAD: f32 = 16.;

/// A small capitals heading.
fn caps<'a>(s: &str, color: Color) -> iced::widget::Text<'a> {
    strong(s.to_uppercase(), 11, color)
}

fn clock_text(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A thin line between the inspector's parts.
fn rule<'a>(k: Colors) -> El<'a> {
    container(Space::new().width(Length::Fill).height(1))
        .style(fill(k.separator, 0.))
        .into()
}

/// A pill in the toolbar (a list filter, + List).
fn chip_style(k: Colors, on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, st| {
        let hover = matches!(st, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(
                if on {
                    alpha(k.accent, if k.dark { 0.24 } else { 0.12 })
                } else if hover {
                    alpha(k.track, 0.9)
                } else if k.dark {
                    rgb(0x30302e)
                } else {
                    Color::WHITE
                }
                .into(),
            ),
            border: iced::Border {
                color: if on {
                    alpha(k.accent, 0.5)
                } else if k.dark {
                    rgb(0x3a3936)
                } else {
                    rgb(0xe3ddd0)
                },
                width: 1.,
                radius: 999.into(),
            },
            text_color: k.text,
            ..Default::default()
        }
    }
}

/// When a note last changed, in a few characters ("now", "5m", "3h",
/// "2d"); nothing for a note not saved yet.
fn ago(t: Option<std::time::SystemTime>) -> String {
    let Some(secs) = t.and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()) else {
        return String::new();
    };
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{}m", secs / 60),
        3600..86_400 => format!("{}h", secs / 3600),
        86_400..2_592_000 => format!("{}d", secs / 86_400),
        _ => format!("{}mo", secs / 2_592_000),
    }
}

/// Where a carried task card will land.
fn drop_line<'a>(k: Colors) -> El<'a> {
    container(Space::new().width(Length::Fill).height(3))
        .style(fill(k.accent, 2.))
        .into()
}

/// No paint of its own: for whole-area buttons.
fn bare(_: &Theme, _: button::Status) -> button::Style {
    button::Style::default()
}

impl App {
    /// Focus & Flow: a toolbar, the page (Tasks or Notes), and the
    /// inspector on the right.
    pub(super) fn focus_page(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let rise = (1. - ease_out(since(fo.part_at, 0.3))) * 8.;
        let mut main = Column::new().spacing(10).height(Length::Fill);
        if !fo.error.is_empty() {
            main = main.push(
                container(
                    row![
                        icon(Icon::AlertCircle, 13).color(k.warning),
                        label(&fo.error, 12, k.secondary),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 12])
                .width(Length::Fill)
                .style(fill(alpha(k.warning, 0.12), 10.)),
            );
        }
        main = main.push(match fo.part {
            Part::Tasks => self.focus_tasks(k),
            Part::Notes => self.focus_notes(k),
        });
        let side = if fo.inspector {
            self.focus_inspector(k)
        } else {
            self.focus_rail(k)
        };
        let page = container(
            column![
                self.focus_toolbar(k),
                row![
                    container(main)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .padding(pad(rise, 0., 0., 0.)),
                    side,
                ]
                .spacing(16)
                .height(Length::Fill),
            ]
            .spacing(14)
            .height(Length::Fill),
        )
        .padding(pad(0., 0., 8., 0.))
        .height(Length::Fill);
        // While a card is pressed the page follows the mouse, and a carried
        // card is drawn under the pointer.
        let page: El<'_> = if fo.drag.is_some() {
            mouse_area(page)
                .on_move(|p| f(FocusMsg::CardMove(p)))
                .into()
        } else {
            page.into()
        };
        let carried = fo
            .drag
            .as_ref()
            .filter(|d| d.lifted)
            .and_then(|d| fo.task(d.id).map(|t| (d.at, t)));
        let page: El<'_> = match carried {
            Some((at, t)) => Stack::new()
                .push(page)
                .push(
                    pin(self.focus_task_float(k, t, self.focus_column_w()))
                        .x(at.x + 10.)
                        .y(at.y + 8.),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            None => page,
        };
        page
    }

    /// The page's width (Focus may be wider than other pages).
    fn focus_width(&self) -> f32 {
        (self.window_size.width - self.side_width() - 1. - 72.).clamp(200., MAX_CONTENT_WIDE)
    }

    /// About how wide one task column is.
    fn focus_column_w(&self) -> f32 {
        let side = if self.focus.inspector {
            self.focus_inspector_w()
        } else {
            RAIL_W
        };
        ((self.focus_width() - side - 16. - 24.) / 3.).max(COLUMN_MIN)
    }

    fn focus_inspector_w(&self) -> f32 {
        if self.focus_width() < 760. {
            INSPECTOR_W_NARROW
        } else {
            INSPECTOR_W
        }
    }

    /// Tasks/Notes, the lists (or note search), and the inspector's button.
    fn focus_toolbar(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let pages = segmented(
            k,
            Part::ALL
                .iter()
                .map(|p| (p.name(), f(FocusMsg::Part(*p)), fo.part == *p))
                .collect(),
            Some((fo.part_from.index(), since(fo.part_at, 0.26))),
            Some(170.),
        );
        let middle: El<'_> = match fo.part {
            Part::Tasks => {
                let mut chips = Row::new().spacing(6).align_y(Alignment::Center);
                chips = chips.push(self.focus_list_chip(k, None));
                for tag in fo.lists() {
                    chips = chips.push(self.focus_list_chip(k, Some(tag)));
                }
                if fo.adding_list {
                    chips = chips.push(
                        row![
                            text_input("New list…", &fo.list_draft)
                                .id(LIST_FIELD)
                                .on_input(|s| f(FocusMsg::ListDraft(s)))
                                .on_submit(f(FocusMsg::AddList))
                                .size(12)
                                .padding([4, 8])
                                .width(120)
                                .style(crate::theme::entry_paint(k)),
                            small(k, "Add", Some(f(FocusMsg::AddList))),
                            button(icon(Icon::X, 11).color(k.tertiary))
                                .padding([4, 5])
                                .on_press(f(FocusMsg::StartAddList(false)))
                                .style(button_paint(k, Btn::Plain)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                } else {
                    chips = chips.push(
                        button(
                            row![
                                icon(Icon::Plus, 11).color(k.tertiary),
                                text("List").size(12).color(k.secondary),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([4, 10])
                        .on_press(f(FocusMsg::StartAddList(true)))
                        .style(chip_style(k, false)),
                    );
                }
                scrollable(chips)
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(2).scroller_width(2),
                    ))
                    .width(Length::Fill)
                    .into()
            }
            Part::Notes => row![
                container(
                    text_input("Search notes", &fo.note_query)
                        .on_input(|s| f(FocusMsg::NoteQuery(s)))
                        .size(12)
                        .padding([5, 10])
                        .style(crate::theme::entry_paint(k)),
                )
                .max_width(280),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Plus),
                    "New note",
                    Some(f(FocusMsg::NewNote))
                )
                .padding([5, 10]),
                fill_w(),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into(),
        };
        // The inspector's button: a window with its right pane filled in
        // while the inspector shows, as on macOS.
        let open = fo.inspector;
        let ic = k.secondary;
        let glyph = container(
            row![
                Space::new().width(Length::Fill),
                container(Space::new().width(4).height(Length::Fill))
                    .style(fill(if open { ic } else { Color::TRANSPARENT }, 1.)),
            ]
            .height(Length::Fill),
        )
        .width(18)
        .height(14)
        .padding(2)
        .style(boxed(Color::TRANSPARENT, ic, 1.4, 3.5));
        let toggle = button(glyph)
            .padding([6, 7])
            .on_press(f(FocusMsg::Inspector(!open)))
            .style(move |_: &Theme, st| button::Style {
                background: (open
                    || matches!(st, button::Status::Hovered | button::Status::Pressed))
                .then(|| alpha(k.track, 0.9).into()),
                border: iced::Border {
                    radius: 7.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        row![pages, middle, toggle]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
    }

    /// A list's filter chip: its colour, name and open tasks.
    fn focus_list_chip(&self, k: Colors, tag: Option<String>) -> El<'_> {
        let fo = &self.focus;
        let on = fo.list == tag;
        let n = fo
            .tasks
            .iter()
            .filter(|t| t.section != Section::Done && (tag.is_none() || t.list == tag))
            .count();
        let (name, c) = match &tag {
            Some(t) => (list_name(t), list_color(t)),
            None => ("All".to_string(), k.tertiary),
        };
        let mut r = row![
            dot(c, 7.),
            text(name)
                .size(12)
                .color(if on { k.text } else { k.secondary })
                .wrapping(text::Wrapping::None),
            label(n, 11, k.tertiary),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if let Some(t) = tag
            .as_deref()
            .filter(|t| on && fo.is_removable_empty_list(t))
        {
            r = r.push(
                button(icon(Icon::X, 10).color(k.tertiary))
                    .padding([1, 2])
                    .on_press(f(FocusMsg::RemoveList(t.to_string())))
                    .style(button_paint(k, Btn::Plain)),
            );
        }
        button(r)
            .padding([4, 10])
            .on_press(f(FocusMsg::List(tag)))
            .style(chip_style(k, on))
            .into()
    }

    /// Slides a task that just moved in from the left.
    fn slide_in(&self, id: u64) -> f32 {
        self.focus
            .moved
            .get(&id)
            .map(|at| (1. - ease_out(since(*at, 0.32))) * 14.)
            .unwrap_or(0.)
    }

    /// The timer's colour, state word and a soft pulse while it runs.
    fn focus_timer_look(&self, k: Colors) -> (Color, String, bool, f32) {
        let t = &self.focus.timer;
        let mc = mode_color(k, t.mode);
        let locked = self.logtime.snap.currently_locked && t.running;
        let state = if locked {
            "PAUSED · LOCKED".to_string()
        } else if t.finished {
            "DONE".into()
        } else {
            match t.mode {
                Mode::Pomodoro if t.work => format!("WORK · {} OF {ROUNDS}", t.round),
                Mode::Pomodoro => "BREAK".into(),
                m => m.name().to_uppercase(),
            }
        };
        let pulse = if t.running && !locked {
            0.55 + 0.45 * (self.t() * 3.).sin().abs()
        } else {
            1.
        };
        (mc, state, locked, pulse)
    }

    /// Tasks: Now, Next and Done side by side, as cards.
    fn focus_tasks(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let title = fo
            .list
            .as_deref()
            .map(list_name)
            .unwrap_or_else(|| "Tasks".into());
        let shown: Vec<&Task> = fo
            .tasks
            .iter()
            .filter(|t| fo.list.is_none() || t.list == fo.list)
            .collect();
        let open = shown.iter().filter(|t| t.section != Section::Done).count();
        let head = row![
            serif(title, 26., k.text),
            fill_w(),
            label(format!("{open} open"), 12, k.tertiary),
            label(self.focus_where(files::TASKS_FILE), 11, k.accent),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let add = row![
            text_input("Add a task… #project puts it in a list", &fo.new_task)
                .on_input(|s| f(FocusMsg::NewTask(s)))
                .on_submit(f(FocusMsg::AddTask))
                .size(13)
                .padding([7, 10])
                .style(crate::theme::entry_paint(k)),
            btn(
                k,
                Btn::Push,
                Some(Icon::Plus),
                "Add",
                Some(f(FocusMsg::AddTask))
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let clear_armed = fo
            .clear_done_armed
            .is_some_and(|at| at.elapsed().as_secs_f32() < 4.);
        // In a narrow window the columns keep a readable width and scroll
        // sideways instead of squeezing.
        let side = if fo.inspector {
            self.focus_inspector_w()
        } else {
            RAIL_W
        };
        let tight = (self.focus_width() - side - 16. - 24.) / 3. < COLUMN_MIN;
        let mut cols = Row::new().spacing(12).height(Length::Fill);
        for s in Section::ALL {
            let items: Vec<&Task> = shown.iter().copied().filter(|t| t.section == s).collect();
            let mut header = row![
                strong(s.name(), 13, k.text),
                label(items.len(), 11, k.tertiary),
                fill_w(),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .height(24);
            if s == Section::Done && !items.is_empty() {
                let n = items.len();
                header = header.push(
                    button(
                        text(if clear_armed {
                            format!("Archive {n}")
                        } else {
                            "Clear".into()
                        })
                        .size(11)
                        .color(if clear_armed {
                            Color::WHITE
                        } else {
                            k.secondary
                        }),
                    )
                    .padding([3, 9])
                    .on_press(f(FocusMsg::ClearDone))
                    .style(button_paint(
                        k,
                        if clear_armed {
                            Btn::Destructive
                        } else {
                            Btn::Push
                        },
                    )),
                );
            }
            let mut cards = Column::new().spacing(8);
            if s == Section::Done && clear_armed {
                cards = cards.push(label(
                    "Press again: they move to Archive in Tasks.md.",
                    11,
                    k.secondary,
                ));
            }
            for t in &items {
                cards = cards.push(self.focus_task_card(k, t));
            }
            let lifted = fo.drag.as_ref().filter(|d| d.lifted);
            let target = lifted.is_some_and(|d| d.section == Some(s));
            if lifted.is_some_and(|d| d.section == Some(s) && d.over.is_none()) {
                cards = cards.push(drop_line(k));
            }
            if items.is_empty() {
                cards = cards.push(
                    container(label(
                        match s {
                            Section::Now => "Nothing here. Pull a task over from Next.",
                            Section::Next => "Add a task above.",
                            Section::Done => "Ticked tasks land here.",
                        },
                        12,
                        k.tertiary,
                    ))
                    .padding([4, 2]),
                );
            }
            let portion = if s == Section::Done && fo.inspector {
                4
            } else {
                5
            };
            let column =
                container(column![header, scrollable(cards).height(Length::Fill)].spacing(8))
                    .padding(10)
                    .width(if tight {
                        Length::Fixed(COLUMN_MIN)
                    } else {
                        Length::FillPortion(portion)
                    })
                    .height(Length::Fill)
                    .style(move |_: &Theme| container::Style {
                        background: Some(
                            if target {
                                alpha(k.accent, if k.dark { 0.14 } else { 0.08 })
                            } else {
                                alpha(k.track, if k.dark { 0.35 } else { 0.5 })
                            }
                            .into(),
                        ),
                        border: iced::Border {
                            color: if target {
                                alpha(k.accent, 0.45)
                            } else {
                                Color::TRANSPARENT
                            },
                            width: 1.,
                            radius: 12.into(),
                        },
                        ..Default::default()
                    });
            cols = cols.push(if lifted.is_some() {
                El::from(mouse_area(column).on_move(move |_| f(FocusMsg::CardOverColumn(s))))
            } else {
                column.into()
            });
        }
        let cols: El<'_> = if tight {
            scrollable(cols)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .height(Length::Fill)
                .into()
        } else {
            cols.into()
        };
        column![head, add, cols]
            .spacing(12)
            .height(Length::Fill)
            .into()
    }

    /// One task as a card: click it to see it in the inspector.
    fn focus_task_card<'a>(&'a self, k: Colors, t: &'a Task) -> El<'a> {
        let fo = &self.focus;
        let done = t.section == Section::Done;
        let selected = fo.task_editor.as_ref().is_some_and(|d| d.id == t.id);
        let mut top = row![
            check(k, done, f(FocusMsg::Tick(t.id))),
            text(&t.title)
                .size(13)
                .font(crate::theme::ui_font(iced::font::Weight::Semibold))
                .color(if done { k.tertiary } else { k.text })
                .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if fo.attached == Some(t.id) && !done {
            let (_, _, _, pulse) = self.focus_timer_look(k);
            top = top.push(dot(
                alpha(rgb(0xd97757), if fo.timer.running { pulse } else { 0.45 }),
                7.,
            ));
        }
        let steps_done = t.steps.iter().filter(|s| s.1).count();
        let meta = [
            if done { String::new() } else { t.date.clone() },
            if t.steps.is_empty() {
                String::new()
            } else {
                format!("{steps_done}/{} steps", t.steps.len())
            },
            if t.spent >= 60 {
                short_time(t.spent)
            } else {
                String::new()
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut meta_row = row![Space::new().width(21)]
            .spacing(7)
            .align_y(Alignment::Center);
        if let Some(l) = &t.list {
            meta_row = meta_row.push(dot(list_color(l), 7.));
        }
        meta_row = meta_row.push(
            container(label(meta, 11, k.tertiary).wrapping(text::Wrapping::None))
                .width(Length::Fill)
                .clip(true),
        );
        let back = match t.section {
            Section::Now => None,
            Section::Next => Some(Section::Now),
            Section::Done => Some(Section::Next),
        };
        let on = match t.section {
            Section::Now => Some(Section::Next),
            Section::Next => Some(Section::Done),
            Section::Done => None,
        };
        for (glyph, to) in [("‹", back), ("›", on)] {
            if let Some(to) = to {
                meta_row = meta_row.push(
                    button(text(glyph).size(14).color(k.secondary))
                        .padding([0, 6])
                        .on_press(f(FocusMsg::Move(t.id, to)))
                        .style(button_paint(k, Btn::Plain)),
                );
            }
        }
        let mut c = column![top, meta_row].spacing(6);
        if !done && !t.steps.is_empty() {
            c = c.push(
                container(meter(k, steps_done as f32 / t.steps.len() as f32, k.accent))
                    .padding(pad(0., 0., 0., 28.)),
            );
        }
        if t.section == Section::Now {
            if let Some(i) = t.next_step() {
                c = c.push(
                    row![
                        Space::new().width(18),
                        check(k, false, f(FocusMsg::StepDone(t.id))),
                        label(format!("Next: {}", t.steps[i].0), 11, k.secondary),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }
        }
        let card_bg = if k.dark { rgb(0x30302e) } else { Color::WHITE };
        let edge = if k.dark { rgb(0x3a3936) } else { rgb(0xe8e3d7) };
        let drag = fo.drag.as_ref().filter(|d| d.lifted);
        // The card being carried leaves a tinted space behind.
        let carried = drag.is_some_and(|d| d.id == t.id);
        let card = container(c)
            .width(Length::Fill)
            .padding([10, 11])
            .style(move |_: &Theme| container::Style {
                background: Some(
                    if carried {
                        alpha(k.accent, 0.07)
                    } else {
                        card_bg
                    }
                    .into(),
                ),
                border: iced::Border {
                    color: if carried {
                        alpha(k.accent, 0.4)
                    } else if selected {
                        k.accent
                    } else {
                        edge
                    },
                    width: if selected && !carried { 1.5 } else { 1. },
                    radius: 11.into(),
                },
                shadow: if selected && !carried {
                    iced::Shadow {
                        color: alpha(k.accent, 0.22),
                        offset: iced::Vector::ZERO,
                        blur_radius: 10.,
                    }
                } else {
                    iced::Shadow::default()
                },
                text_color: Some(k.text),
                ..Default::default()
            });
        // Press: a click selects it, moving carries it.
        let mut area = mouse_area(card)
            .on_press(f(FocusMsg::CardPress(t.id)))
            .interaction(if drag.is_some() {
                mouse::Interaction::Grabbing
            } else {
                mouse::Interaction::Pointer
            });
        if drag.is_some() {
            let card_id = t.id;
            // On every move, not just on entering: the card under the
            // pointer when the drag starts counts too.
            area = area
                .on_move(move |_| f(FocusMsg::CardOver(card_id)))
                .on_exit(f(FocusMsg::CardLeave(t.id)));
        }
        // Where the carried card will land: a line just above this one.
        let mark = drag.is_some_and(|d| d.over == Some(t.id) && d.id != t.id);
        let mut col = Column::new().spacing(4);
        if mark {
            col = col.push(drop_line(k));
        }
        container(col.push(area))
            .padding(pad(0., 0., 0., self.slide_in(t.id)))
            .into()
    }

    /// A carried card, following the mouse.
    fn focus_task_float<'a>(&'a self, k: Colors, t: &'a Task, w: f32) -> El<'a> {
        let mut c = column![strong(&t.title, 13, k.text)].spacing(5);
        if let Some(l) = &t.list {
            c = c.push(
                row![dot(list_color(l), 7.), label(list_name(l), 11, k.tertiary)]
                    .spacing(7)
                    .align_y(Alignment::Center),
            );
        }
        container(c)
            .width(w)
            .padding([10, 12])
            .style(move |_: &Theme| container::Style {
                background: Some(if k.dark { rgb(0x30302e) } else { Color::WHITE }.into()),
                border: iced::Border {
                    color: k.accent,
                    width: 1.5,
                    radius: 11.into(),
                },
                shadow: iced::Shadow {
                    color: alpha(Color::BLACK, 0.18),
                    offset: iced::Vector::new(0., 10.),
                    blur_radius: 24.,
                },
                ..Default::default()
            })
            .into()
    }

    /// The inspector: a small timer that's always there, then Timer and
    /// Task tabs.
    fn focus_inspector(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let w = self.focus_inspector_w();
        let inner_w = w - 2. * IN_PAD;
        let seg = inner_w / Pane::ALL.len() as f32;
        let e = ease_out(since(fo.pane_at, 0.26));
        let from = fo.pane_from.index() as f32;
        let x = (from + (fo.pane.index() as f32 - from) * e) * seg;
        let mut tabs = Row::new();
        for p in Pane::ALL {
            let on = fo.pane == p;
            let mut name = row![text(p.name())
                .size(12)
                .color(if on { k.text } else { k.tertiary })
                .font(crate::theme::ui_font(if on {
                    iced::font::Weight::Semibold
                } else {
                    iced::font::Weight::Normal
                }))]
            .spacing(5)
            .align_y(Alignment::Center);
            if p == Pane::Task && fo.task_editor.is_some() && !on {
                name = name.push(dot(k.accent, 5.));
            }
            tabs = tabs.push(
                button(
                    container(name)
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                )
                .width(seg)
                .padding([9, 0])
                .on_press(f(FocusMsg::Pane(p)))
                .style(bare),
            );
        }
        let underline = row![
            Space::new().width(x),
            container(Space::new().width(seg).height(2)).style(fill(k.accent, 1.)),
        ];
        let body = match fo.pane {
            Pane::Timer => self.focus_timer_pane(k, inner_w),
            Pane::Task => self.focus_task_pane(k, inner_w),
        };
        let rise = (1. - ease_out(since(fo.pane_at, 0.26))) * 6.;
        let inner = column![
            container(self.focus_mini_timer(k)).padding(pad(IN_PAD, IN_PAD, 12., IN_PAD)),
            rule(k),
            container(column![tabs, underline]).padding([0., IN_PAD]),
            rule(k),
            container(body)
                .padding(pad(14. + rise, IN_PAD, 14., IN_PAD))
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill);
        let slide = (1. - ease_out(since(fo.inspector_at, 0.28))) * 18.;
        container(crate::app::glass::panel(k, 16., None, inner))
            .width(w)
            .height(Length::Fill)
            .padding(pad(0., 0., 0., slide))
            .into()
    }

    /// The inspector's top: ring, clock, what it's timing, Start/Pause.
    fn focus_mini_timer(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let t = &fo.timer;
        let (mc, state, locked, pulse) = self.focus_timer_look(k);
        let doing = fo
            .attached_task()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Not on a task".into());
        row![
            Stack::new().push(ring(t.progress(), mc, k, 74., 6.)).push(
                container(serif(clock_text(t.shown()), 17., k.text))
                    .width(74)
                    .height(74)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center),
            ),
            column![
                row![
                    dot(alpha(mc, pulse), 7.),
                    strong(state, 11, if locked { k.warning } else { mc })
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                container(strong(doing, 12, k.text).wrapping(text::Wrapping::None))
                    .width(Length::Fill)
                    .clip(true),
                row![
                    btn(
                        k,
                        Btn::Primary,
                        Some(if t.running { Icon::Pause } else { Icon::Play }),
                        if t.running { "Pause" } else { "Start" },
                        Some(f(FocusMsg::Toggle)),
                    )
                    .padding([4, 11]),
                    btn(k, Btn::Push, None, "Reset", Some(f(FocusMsg::Reset))).padding([4, 10]),
                ]
                .spacing(6),
            ]
            .spacing(5)
            .width(Length::Fill),
        ]
        .spacing(14)
        .align_y(Alignment::Center)
        .into()
    }

    /// The inspector folded away: a slim rail that still shows the clock.
    fn focus_rail(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let t = &fo.timer;
        let (mc, _, _, pulse) = self.focus_timer_look(k);
        let s = t.shown();
        let (top, bottom) = if s >= 3600 {
            (format!("{}h", s / 3600), format!("{:02}", s / 60 % 60))
        } else {
            (format!("{:02}", s / 60), format!("{:02}", s % 60))
        };
        let col = column![
            dot(alpha(mc, pulse), 8.),
            Space::new().height(2),
            mono(top, k.text).size(13),
            mono(bottom, k.secondary).size(13),
            Space::new().height(4),
            button(icon(if t.running { Icon::Pause } else { Icon::Play }, 12).color(k.text))
                .padding(7)
                .on_press(f(FocusMsg::Toggle))
                .style(button_paint(k, Btn::Push)),
        ]
        .spacing(4)
        .align_x(Alignment::Center);
        let slide = (1. - ease_out(since(fo.inspector_at, 0.28))) * 10.;
        container(crate::app::glass::panel(
            k,
            16.,
            None,
            button(
                container(col)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(alignment::Horizontal::Center)
                    .padding(pad(18., 0., 14., 0.)),
            )
            .padding(0)
            .width(Length::Fill)
            .height(Length::Fill)
            .on_press(f(FocusMsg::Inspector(true)))
            .style(bare),
        ))
        .width(RAIL_W)
        .height(Length::Fill)
        .padding(pad(0., 0., 0., slide))
        .into()
    }

    /// The Timer tab: mode, lengths, and the task it's timing.
    fn focus_timer_pane(&self, k: Colors, w: f32) -> El<'_> {
        let fo = &self.focus;
        let t = &fo.timer;
        let mc = mode_color(k, t.mode);
        let modes = segmented(
            k,
            Mode::ALL
                .iter()
                .map(|m| (m.name(), f(FocusMsg::Mode(*m)), t.mode == *m))
                .collect(),
            None,
            Some(w),
        );
        let lengths: El<'_> = match t.mode {
            Mode::Sprint => {
                let is_custom = !SPRINT_PRESETS.contains(&t.sprint_min);
                let mut presets = Row::new().spacing(6).align_y(Alignment::Center);
                for m in SPRINT_PRESETS {
                    let on = !fo.sprint_custom && t.sprint_min == m;
                    presets = presets.push(
                        button(text(format!("{m}m")).size(12).color(if on {
                            k.accent
                        } else {
                            k.text
                        }))
                        .padding([4, 11])
                        .on_press(f(FocusMsg::Sprint(m)))
                        .style(button_paint(k, Btn::Push)),
                    );
                }
                let custom_on = fo.sprint_custom || is_custom;
                let mut custom = Row::new().spacing(8).align_y(Alignment::Center);
                custom = custom.push(
                    button(
                        text(if is_custom && !fo.sprint_custom {
                            format!("Custom ({}m)", t.sprint_min)
                        } else {
                            "Custom…".into()
                        })
                        .size(12)
                        .color(if custom_on { k.accent } else { k.text }),
                    )
                    .padding([4, 11])
                    .on_press(f(FocusMsg::SprintCustomToggle))
                    .style(button_paint(k, Btn::Push)),
                );
                if fo.sprint_custom {
                    custom = custom
                        .push(
                            text_input("min", &fo.sprint_draft)
                                .id(SPRINT_FIELD)
                                .on_input(|s| f(FocusMsg::SprintDraft(s)))
                                .on_submit(f(FocusMsg::SprintApply))
                                .size(12)
                                .padding([4, 8])
                                .width(56)
                                .style(crate::theme::entry_paint(k)),
                        )
                        .push(label("min", 11, k.tertiary))
                        .push(small(k, "Set", Some(f(FocusMsg::SprintApply))));
                }
                column![caps("Length", k.tertiary), presets, custom]
                    .spacing(8)
                    .into()
            }
            Mode::Pomodoro => {
                let mut dots = Row::new().spacing(6).align_y(Alignment::Center);
                for i in 1..=ROUNDS {
                    dots = dots.push(dot(
                        if i < t.round {
                            mc
                        } else if i == t.round {
                            alpha(mc, 0.5)
                        } else {
                            k.track
                        },
                        8.,
                    ));
                }
                dots = dots.push(label(
                    format!("Round {} of {ROUNDS}", t.round),
                    11,
                    k.tertiary,
                ));
                let dirty = fo.pomo_work_draft != t.work_min.to_string()
                    || fo.pomo_break_draft != t.break_min.to_string();
                let stepper = |name: &'static str, work: bool, draft: &str, by: i32| -> El<'_> {
                    row![
                        label(name, 12, k.secondary).width(Length::Fill),
                        small(k, "−", Some(f(FocusMsg::PomoStep { work, delta: -by }))),
                        text_input("", draft)
                            .on_input(move |s| {
                                f(if work {
                                    FocusMsg::PomoWorkDraft(s)
                                } else {
                                    FocusMsg::PomoBreakDraft(s)
                                })
                            })
                            .on_submit(f(FocusMsg::PomoApply))
                            .size(12)
                            .padding([3, 6])
                            .width(44)
                            .style(crate::theme::entry_paint(k)),
                        small(k, "+", Some(f(FocusMsg::PomoStep { work, delta: by }))),
                        label("min", 11, k.tertiary),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .into()
                };
                let mut c = column![
                    caps("Rounds", k.tertiary),
                    dots,
                    Space::new().height(2),
                    caps("Length", k.tertiary),
                    stepper("Work", true, &fo.pomo_work_draft, 5),
                    stepper("Break", false, &fo.pomo_break_draft, 1),
                ]
                .spacing(8);
                if dirty {
                    c = c.push(small(k, "Set", Some(f(FocusMsg::PomoApply))));
                }
                c.into()
            }
            Mode::Flow => label(
                "Counts up with no bell, for open-ended deep work.",
                12,
                k.secondary,
            )
            .into(),
        };
        let attached: El<'_> = match fo.attached_task() {
            Some(task) => column![
                container(
                    row![
                        dot(task.list.as_deref().map(list_color).unwrap_or(mc), 7.),
                        container(strong(&task.title, 12, k.text).wrapping(text::Wrapping::None))
                            .width(Length::Fill)
                            .clip(true),
                        label(
                            if task.spent >= 60 {
                                short_time(task.spent)
                            } else {
                                String::new()
                            },
                            11,
                            k.tertiary
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 10])
                .width(Length::Fill)
                .style(card_style(k)),
                row![
                    small(
                        k,
                        if fo.task_picker { "Close" } else { "Change" },
                        Some(f(FocusMsg::TaskPicker(!fo.task_picker)))
                    ),
                    small(k, "Detach", Some(f(FocusMsg::Detach))),
                ]
                .spacing(6),
            ]
            .spacing(6)
            .into(),
            None => btn(
                k,
                Btn::Push,
                None,
                if fo.task_picker {
                    "Close"
                } else {
                    "Attach to a task…"
                },
                Some(f(FocusMsg::TaskPicker(!fo.task_picker))),
            )
            .padding([5, 12])
            .into(),
        };
        let mut c = column![
            modes,
            lengths,
            Space::new().height(2),
            caps("Attached to", k.tertiary),
            attached,
        ]
        .spacing(12);
        if fo.task_picker {
            let open = fo.open_tasks();
            let mut rows = Column::new().spacing(2);
            if open.is_empty() {
                rows = rows.push(
                    container(label(
                        "No open tasks yet. Add one in Tasks.",
                        12,
                        k.tertiary,
                    ))
                    .padding([6, 8]),
                );
            }
            for task in open {
                let selected = fo.attached == Some(task.id);
                let mut r = row![
                    label(task.section.name(), 10, k.tertiary).width(32),
                    container(
                        text(&task.title)
                            .size(12)
                            .color(if selected { k.accent } else { k.text })
                            .wrapping(text::Wrapping::None)
                    )
                    .width(Length::Fill)
                    .clip(true),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if let Some(l) = &task.list {
                    r = r.push(dot(list_color(l), 7.));
                }
                rows = rows.push(
                    button(r)
                        .width(Length::Fill)
                        .padding([6, 8])
                        .on_press(f(FocusMsg::Attach(task.id)))
                        .style(move |_: &Theme, st| button::Style {
                            background: (selected || matches!(st, button::Status::Hovered))
                                .then(|| alpha(k.track, 0.8).into()),
                            border: iced::Border {
                                radius: 7.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                );
            }
            c = c.push(
                container(scrollable(rows).height(Length::Shrink))
                    .width(Length::Fill)
                    .max_height(200)
                    .padding(4)
                    .style(card_style(k)),
            );
        }
        c = c.push(label(
            "Pauses by itself while the screen is locked. A soft chime when a round ends.",
            11,
            k.tertiary,
        ));
        scrollable(c).height(Length::Fill).into()
    }

    fn focus_notes(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let head = row![
            container(serif("Notes", 26., k.text)).width(Length::Fill),
            segmented(
                k,
                vec![
                    ("Edit", f(FocusMsg::Read(false)), !fo.read),
                    ("Read", f(FocusMsg::Read(true)), fo.read),
                ],
                None,
                Some(130.),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let query = fo.note_query.trim().to_lowercase();
        let mut list = Column::new().spacing(2);
        for (i, n) in fo.notes.iter().enumerate() {
            if !query.is_empty()
                && !n.name.to_lowercase().contains(&query)
                && !n.text.to_lowercase().contains(&query)
            {
                continue;
            }
            let on = fo.note == i;
            let first = n
                .text
                .lines()
                .map(|l| l.trim_start_matches('#').trim())
                .find(|l| !l.is_empty() && *l != n.name)
                .unwrap_or("Empty")
                .to_string();
            list = list.push(
                button(
                    column![
                        row![
                            container(strong(&n.name, 13, k.text).wrapping(text::Wrapping::None))
                                .width(Length::Fill)
                                .clip(true),
                            label(ago(n.modified), 11, k.tertiary),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        label(first, 11, k.tertiary).wrapping(text::Wrapping::None),
                    ]
                    .spacing(2),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .on_press(f(FocusMsg::Note(i)))
                .style(move |_: &Theme, _| button::Style {
                    background: on.then(|| alpha(k.track, 0.8).into()),
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
            );
        }
        if fo.notes.is_empty() {
            list = list.push(container(label("No notes yet.", 12, k.tertiary)).padding([8, 10]));
        }
        let note = fo.notes.get(fo.note);
        let body: El<'_> = if note.is_none() {
            container(
                column![
                    label("Nothing to show yet.", 13, k.secondary),
                    btn(
                        k,
                        Btn::Primary,
                        Some(Icon::Plus),
                        "New note",
                        Some(f(FocusMsg::NewNote))
                    ),
                ]
                .spacing(12)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .into()
        } else if fo.read {
            self.note_read_view(k, note.map(|n| n.text.as_str()).unwrap_or(""))
        } else {
            text_editor(&fo.editor)
                .on_action(|a| f(FocusMsg::Edit(a)))
                .placeholder("Write in Markdown: # headings, - lists, [[links]], #tags")
                .font(iced::Font::MONOSPACE)
                .size(12)
                .height(Length::Fill)
                .padding([16, 18])
                .style(editor_style(k))
                .into()
        };
        // The note's name (its file name): type and press Enter to rename.
        let armed = fo
            .delete_armed
            .is_some_and(|(i, at)| i == fo.note && at.elapsed().as_secs_f32() < 4.);
        let name_row: El<'_> = if note.is_none() {
            Space::new().into()
        } else {
            let changed = note.is_some_and(|n| n.name != fo.name_draft.trim());
            row![
                text_input("Note name", &fo.name_draft)
                    .id(crate::app::update::focus::NAME_FIELD)
                    .on_input(|s| f(FocusMsg::Name(s)))
                    .on_submit(f(FocusMsg::Rename))
                    .size(18)
                    .padding([4, 8])
                    .font(crate::theme::serif_font())
                    .style(crate::theme::entry_paint(k)),
                if changed {
                    Element::from(btn(
                        k,
                        Btn::Primary,
                        None,
                        "Rename",
                        Some(f(FocusMsg::Rename)),
                    ))
                } else {
                    Element::from(label(".md", 12, k.tertiary))
                },
                button(
                    row![
                        icon(Icon::Trash, 12).color(if armed { Color::WHITE } else { k.danger }),
                        text(if armed { "Delete it" } else { "Delete" })
                            .size(12)
                            .color(if armed { Color::WHITE } else { k.danger }),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .on_press(f(FocusMsg::Delete))
                .style(button_paint(
                    k,
                    if armed { Btn::Destructive } else { Btn::Push }
                )),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        };
        let body: El<'_> = column![
            container(name_row).padding(pad(12., 16., 0., 16.)),
            if armed {
                Element::from(
                    container(label(
                        "Press again to delete. It goes to the .trash folder, so you can still get it back.",
                        11,
                        k.danger,
                    ))
                    .padding(pad(4., 16., 0., 18.)),
                )
            } else {
                Element::from(Space::new())
            },
            body,
        ]
        .height(Length::Fill)
        .into();
        let backlinks = note
            .map(|n| files::backlinks(&fo.notes, &n.name))
            .unwrap_or(0);
        let foot = row![
            label(
                self.focus_where(&note.map(|n| n.file()).unwrap_or_default()),
                11,
                k.accent
            )
            .width(Length::Fill),
            label(
                match backlinks {
                    0 => String::new(),
                    1 => "1 backlink".into(),
                    n => format!("{n} backlinks"),
                },
                11,
                k.tertiary
            ),
            label(self.focus_saved_word(), 11, k.tertiary),
        ]
        .spacing(12);
        column![
            head,
            container(
                row![
                    container(scrollable(list).height(Length::Fill))
                        .width(220)
                        .height(Length::Fill)
                        .padding(8),
                    container(Space::new().width(1).height(Length::Fill))
                        .style(fill(k.separator, 0.)),
                    // The note itself sits on its own paper tone, apart
                    // from the list.
                    container(
                        column![
                            container(body).height(Length::Fill),
                            container(foot).padding([8, 18]),
                        ]
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_: &Theme| container::Style {
                        background: Some(
                            if k.dark {
                                rgb(0x252523)
                            } else {
                                rgb(0xf8f5ee)
                            }
                            .into(),
                        ),
                        border: iced::Border {
                            radius: iced::border::Radius {
                                top_left: 0.,
                                top_right: 11.,
                                bottom_right: 11.,
                                bottom_left: 0.,
                            },
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                ]
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(1)
            .style(card_style(k)),
        ]
        .spacing(12)
        .height(Length::Fill)
        .into()
    }

    /// A note as Obsidian shows it: headings, lists, clickable checkboxes, and
    /// [[links]] (which open that note) and #tags in colour.
    fn note_read_view(&self, k: Colors, textv: &str) -> El<'_> {
        let mut col = Column::new().spacing(4);
        for (line_idx, line) in textv.lines().enumerate() {
            let indent = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            let trimmed = line.trim_start();
            let checkbox = if let Some(b) = trimmed
                .strip_prefix("- [x] ")
                .or_else(|| trimmed.strip_prefix("- [X] "))
            {
                Some((true, b.to_string()))
            } else {
                trimmed
                    .strip_prefix("- [ ] ")
                    .map(|b| (false, b.to_string()))
            };
            let (size, heading, body, text_color) = if let Some((checked, ref b)) = checkbox {
                (
                    13.,
                    false,
                    b.clone(),
                    if checked { k.tertiary } else { k.text },
                )
            } else if let Some(b) = line.strip_prefix("# ") {
                (22., true, b.to_string(), k.text)
            } else if let Some(b) = line.strip_prefix("## ") {
                (17., true, b.to_string(), k.text)
            } else if let Some(b) = trimmed.strip_prefix("- ") {
                (13., false, format!("•  {b}"), k.text)
            } else {
                (13., false, line.to_string(), k.text)
            };
            if checkbox.is_none() && body.trim().is_empty() {
                col = col.push(Space::new().height(6));
                continue;
            }
            let font = if heading {
                crate::theme::serif_font()
            } else {
                crate::theme::ui_font(iced::font::Weight::Normal)
            };
            // Split into plain text, [[links]] and #tags.
            let mut spans = Vec::new();
            let mut rest = body.as_str();
            while !rest.is_empty() {
                let link = rest.find("[[");
                let tag = rest
                    .char_indices()
                    .find(|(i, c)| {
                        *c == '#'
                            && (*i == 0 || rest[..*i].ends_with(' '))
                            && rest[i + 1..].starts_with(|ch: char| ch.is_alphanumeric())
                    })
                    .map(|(i, _)| i);
                let next = match (link, tag) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) => a,
                    (None, Some(b)) => b,
                    (None, None) => rest.len(),
                };
                if next > 0 {
                    spans.push(
                        span(rest[..next].to_string())
                            .font(font)
                            .color(text_color)
                            .size(size),
                    );
                    rest = &rest[next..];
                    continue;
                }
                if rest.starts_with("[[") {
                    match rest.find("]]") {
                        Some(end) => {
                            let inner = &rest[2..end];
                            let target = inner.split('|').next().unwrap_or(inner).to_string();
                            let shown = inner.split('|').nth(1).unwrap_or(inner).to_string();
                            spans.push(
                                span(shown)
                                    .font(font)
                                    .color(k.accent)
                                    .size(size)
                                    .underline(true)
                                    .link(target),
                            );
                            rest = &rest[end + 2..];
                        }
                        None => {
                            spans.push(
                                span(rest.to_string())
                                    .font(font)
                                    .color(text_color)
                                    .size(size),
                            );
                            rest = "";
                        }
                    }
                } else {
                    let end = rest[1..]
                        .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '/'))
                        .map(|e| e + 1)
                        .unwrap_or(rest.len());
                    spans.push(
                        span(rest[..end].to_string())
                            .font(font)
                            .color(rgb(0x4a6fd0))
                            .size(size),
                    );
                    rest = &rest[end..];
                }
            }
            let rendered =
                rich_text(spans).on_link_click(|target: String| f(FocusMsg::OpenLink(target)));
            if let Some((checked, _)) = checkbox {
                let box_btn = button(
                    container(if checked {
                        Element::from(icon(Icon::Check, 10).color(Color::WHITE))
                    } else {
                        Element::from(Space::new())
                    })
                    .width(16)
                    .height(16)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(boxed(
                        if checked {
                            k.accent
                        } else {
                            Color::TRANSPARENT
                        },
                        if checked { k.accent } else { k.control_edge },
                        1.5,
                        4.,
                    )),
                )
                .padding(0)
                .on_press(f(FocusMsg::ToggleCheckbox(line_idx)))
                .style(button_paint(k, Btn::Plain));
                let left_pad = (indent.min(8) as f32) * 8.;
                col = col.push(
                    container(
                        row![box_btn, rendered]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .padding(pad(1., 0., 1., left_pad)),
                );
            } else {
                col = col.push(rendered);
            }
        }
        scrollable(container(col).padding([16, 20]).width(Length::Fill))
            .height(Length::Fill)
            .into()
    }

    /// Where a file lives, inside Sauron's data folder.
    fn focus_where(&self, file: &str) -> String {
        format!("focus/{file}")
    }

    fn focus_saved_word(&self) -> &'static str {
        let fo = &self.focus;
        if fo.notes_dirty.is_some() || fo.tasks_dirty.is_some() {
            "Saving…"
        } else {
            "Saved"
        }
    }

    /// The Task tab: the selected task's title, list, date, section, steps,
    /// timer and delete. Changes save as you go.
    fn focus_task_pane(&self, k: Colors, w: f32) -> El<'_> {
        let fo = &self.focus;
        let Some(draft) = fo.task_editor.as_ref() else {
            return container(
                column![
                    icon(Icon::Check, 18).color(k.tertiary),
                    label("Select a task to see and change it here.", 12, k.tertiary),
                ]
                .spacing(10)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(pad(36., 0., 0., 0.))
            .align_x(alignment::Horizontal::Center)
            .into();
        };
        let task = fo.task(draft.id);
        let section = task.map(|t| t.section).unwrap_or(Section::Next);
        let timing = fo.attached == Some(draft.id);
        let armed = draft
            .delete_armed
            .is_some_and(|at| at.elapsed().as_secs_f32() < 4.);
        let field = |name: &str| label(name.to_string(), 11, k.tertiary);

        // Lists: "None" and every known list, three to a row.
        let mut opts: Vec<Option<String>> = vec![None];
        opts.extend(fo.lists().into_iter().map(Some));
        let mut lists = Column::new().spacing(6);
        for chunk in opts.chunks(3) {
            let mut r = Row::new().spacing(6).align_y(Alignment::Center);
            for opt in chunk {
                let on = draft.list == *opt;
                let body: El<'_> = match opt {
                    Some(tag) => row![
                        dot(list_color(tag), 7.),
                        text(list_name(tag))
                            .size(11)
                            .color(if on { k.accent } else { k.text })
                            .wrapping(text::Wrapping::None),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                    .into(),
                    None => text("No list")
                        .size(11)
                        .color(if on { k.accent } else { k.secondary })
                        .into(),
                };
                r = r.push(
                    button(body)
                        .padding([3, 9])
                        .on_press(f(FocusMsg::TaskList(opt.clone())))
                        .style(chip_style(k, on)),
                );
            }
            lists = lists.push(r);
        }

        let sections = segmented(
            k,
            Section::ALL
                .iter()
                .map(|s| {
                    (
                        s.name(),
                        if *s == section {
                            f(FocusMsg::EditTask(draft.id))
                        } else {
                            f(FocusMsg::Move(draft.id, *s))
                        },
                        *s == section,
                    )
                })
                .collect(),
            None,
            Some(w),
        );

        let mut steps = Column::new().spacing(6);
        let n = draft.steps.len();
        for (i, (step, done)) in draft.steps.iter().enumerate() {
            let arrow = |glyph: &'static str, ok: bool, by: i8| {
                button(text(glyph).size(11).color(if ok {
                    k.secondary
                } else {
                    alpha(k.tertiary, 0.35)
                }))
                .padding([3, 4])
                .on_press_maybe(ok.then(|| f(FocusMsg::TaskStepMove(i, by))))
                .style(button_paint(k, Btn::Plain))
            };
            steps = steps.push(
                row![
                    check(k, *done, f(FocusMsg::TaskStepToggle(i))),
                    text_input("Step", step)
                        .on_input(move |s| f(FocusMsg::TaskStepText(i, s)))
                        .size(12)
                        .padding([4, 7])
                        .style(crate::theme::entry_paint(k)),
                    arrow("↑", i > 0, -1),
                    arrow("↓", i + 1 < n, 1),
                    button(icon(Icon::X, 10).color(k.tertiary))
                        .padding([4, 4])
                        .on_press(f(FocusMsg::TaskStepRemove(i)))
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
        steps = steps.push(
            row![
                text_input("Add a step…", &draft.new_step)
                    .on_input(|s| f(FocusMsg::TaskNewStep(s)))
                    .on_submit(f(FocusMsg::TaskAddStep))
                    .size(12)
                    .padding([4, 7])
                    .style(crate::theme::entry_paint(k)),
                small(k, "Add", Some(f(FocusMsg::TaskAddStep))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );

        let spent = task
            .map(|t| t.spent)
            .filter(|s| *s >= 60)
            .map(short_time)
            .unwrap_or_else(|| "None yet".into());
        let mut c = column![
            row![
                caps("Task", k.tertiary),
                fill_w(),
                button(icon(Icon::X, 11).color(k.tertiary))
                    .padding(3)
                    .on_press(f(FocusMsg::CloseTaskEditor))
                    .style(button_paint(k, Btn::Plain)),
            ]
            .align_y(Alignment::Center),
            text_input("Task title", &draft.title)
                .id(TASK_TITLE_FIELD)
                .on_input(|s| f(FocusMsg::TaskTitle(s)))
                .size(15)
                .padding([6, 9])
                .font(crate::theme::serif_font())
                .style(crate::theme::entry_paint(k)),
            column![field("Section"), sections].spacing(5),
            column![
                field("List"),
                lists,
                row![
                    text_input("New list…", &draft.new_list)
                        .on_input(|s| f(FocusMsg::TaskNewList(s)))
                        .on_submit(f(FocusMsg::TaskApplyNewList))
                        .size(12)
                        .padding([4, 7])
                        .style(crate::theme::entry_paint(k)),
                    small(k, "Use", Some(f(FocusMsg::TaskApplyNewList))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(6),
            row![
                column![
                    field("When"),
                    text_input("Fri, next week…", &draft.date)
                        .on_input(|s| f(FocusMsg::TaskDate(s)))
                        .size(12)
                        .padding([4, 7])
                        .style(crate::theme::entry_paint(k)),
                ]
                .spacing(5)
                .width(Length::Fill),
                column![field("Time"), label(spent, 12, k.text)]
                    .spacing(9)
                    .width(80),
            ]
            .spacing(10),
            column![field("Steps"), steps].spacing(6),
        ]
        .spacing(12);
        if !draft.error.is_empty() {
            c = c.push(label(&draft.error, 12, k.warning));
        }
        let mut foot = Row::new().spacing(8).align_y(Alignment::Center);
        if section != Section::Done {
            foot = foot.push(if timing {
                btn(k, Btn::Push, None, "Timing this", None).padding([5, 11])
            } else {
                btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Play),
                    "Attach timer",
                    Some(f(FocusMsg::Attach(draft.id))),
                )
                .padding([5, 11])
            });
        }
        foot = foot.push(fill_w()).push(
            button(
                text(if armed { "Delete it" } else { "Delete" })
                    .size(12)
                    .color(if armed { Color::WHITE } else { k.danger }),
            )
            .padding([5, 11])
            .on_press(f(FocusMsg::TaskDelete))
            .style(button_paint(
                k,
                if armed { Btn::Destructive } else { Btn::Plain },
            )),
        );
        c = c.push(foot);
        if armed {
            c = c.push(label("Press again to delete this task.", 11, k.danger));
        }
        scrollable(c).height(Length::Fill).into()
    }
}

/// A text editor that blends into its card.
fn editor_style(k: Colors) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, _| text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: iced::Border::default(),
        placeholder: k.tertiary,
        value: k.text,
        selection: alpha(k.accent, 0.3),
    }
}
