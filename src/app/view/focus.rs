//! Focus & Flow, laid out like Pages or Finder: a toolbar (Tasks or Notes,
//! your lists, Obsidian), the page, and an inspector on the right that
//! follows what you pick: a small timer on top, then Timer and Task tabs. Hidden, the inspector folds to a rail with the clock.
//!
//! Motion: the toolbar's pill and the tabs' underline slide, pages rise in,
//! the inspector slides in, tasks slide into their new column, and the
//! timer's ring moves each second.

use super::{
    widgets::{
        btn, caps, count_pill, dot, ease_out, fill_w, label, mono, page_intro, section_title,
        segmented, serif, since, strong, thin_bar,
    },
    El, MAX_CONTENT_WIDE,
};
use crate::{
    app::{
        focus::{Mode, NoteTarget, Pane, ROUNDS, SPRINT_PRESETS},
        glow::{Light, Side},
        update::focus::{
            FocusMsg, FOLDER_FIELD, INLINE_TASK_TITLE_FIELD, LIST_FIELD, NOTE_READ_SCROLL,
            SPRINT_FIELD, TASK_NEW_LIST_FIELD, TASK_SUBTASK_FIELD, TASK_TITLE_FIELD,
        },
        App, Msg,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, button_paint, fill, mix, pad, rgb, Btn, Colors},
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
use std::{f32::consts::PI, time::Instant};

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

pub(super) fn ring<'a>(frac: f32, color: Color, k: Colors, size: f32, width: f32) -> El<'a> {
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

/// One node in the interactive Notes graph canvas.
struct GraphNode {
    note_idx: usize,
    name: String,
    degree: usize,
    /// Where it's shown now, in `[-1.0, 1.0]` (gliding to its place).
    x: f32,
    y: f32,
}

/// Interactive force-directed Notes graph rendered on an `iced::Canvas`.
/// The layout comes from the kept [`GraphCache`]: building this costs no
/// layout work, so hovering stays cheap.
///
/// [`GraphCache`]: crate::app::focus_graph::GraphCache
struct NotesGraph {
    nodes: Vec<GraphNode>,
    /// Pairs of indices into `nodes`.
    edges: Vec<(usize, usize)>,
    active_node: Option<usize>,
    hovered_node: Option<usize>,
    /// The node the hover highlight is on (the hovered one, or the one it
    /// is fading out from), and how lit it is, 0 to 1.
    lit_node: Option<usize>,
    lit: f32,
    k: Colors,
}

impl NotesGraph {
    fn build(fo: &crate::app::focus::FocusUi, active: Option<usize>, k: Colors) -> Self {
        let notes = &fo.notes;
        let mut cache = fo.graph_cache.borrow_mut();
        cache.refresh(notes, active, fo.graph_local);
        if crate::app::view::calm() {
            cache.settle();
        }
        let shown = cache.positions();
        let layout = &cache.layout;
        let index_of: std::collections::HashMap<String, usize> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path(), i))
            .collect();
        // Layout order to note index; a note gone since is left out.
        let mut slot = vec![None; layout.paths.len()];
        let mut nodes = Vec::with_capacity(layout.paths.len());
        for (i, path) in layout.paths.iter().enumerate() {
            if let Some(&note_idx) = index_of.get(path) {
                slot[i] = Some(nodes.len());
                nodes.push(GraphNode {
                    note_idx,
                    name: notes[note_idx].name.clone(),
                    degree: layout.degree[i],
                    x: shown[i].0,
                    y: shown[i].1,
                });
            }
        }
        let edges = layout
            .edges
            .iter()
            .filter_map(|&(a, b)| Some((slot[a]?, slot[b]?)))
            .collect();
        let node_of = |note: Option<usize>| {
            note.and_then(|n| nodes.iter().position(|node| node.note_idx == n))
        };
        let hovered_node = node_of(fo.graph_hover);
        let t = ease_out(since(
            fo.graph_hover_at,
            crate::app::focus_graph::HOVER_SECS,
        ));
        let (lit_node, lit) = match (hovered_node, node_of(fo.graph_hover_prev)) {
            (Some(h), _) => (Some(h), t),
            (None, Some(p)) => (Some(p), 1. - t),
            (None, None) => (None, 0.),
        };
        let active_node = layout.active.and_then(|a| slot[a]);
        Self {
            nodes,
            edges,
            active_node,
            hovered_node,
            lit_node,
            lit,
            k,
        }
    }

    fn screen_pos(&self, node: &GraphNode, bounds: Rectangle) -> Point {
        let pad_x = (bounds.width * 0.14).clamp(44., 90.);
        let pad_y = (bounds.height * 0.16).clamp(36., 70.);
        let hw = ((bounds.width - pad_x * 2.) / 2.).max(20.);
        let hh = ((bounds.height - pad_y * 2.) / 2.).max(20.);
        Point::new(
            bounds.width / 2. + node.x * hw,
            bounds.height / 2. + node.y * hh,
        )
    }

    fn hit_test(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let p = cursor.position_in(bounds)?;
        let mut best: Option<(usize, f32)> = None;
        for (i, node) in self.nodes.iter().enumerate() {
            let c = self.screen_pos(node, bounds);
            let d = ((p.x - c.x).powi(2) + (p.y - c.y).powi(2)).sqrt();
            if d <= 16. && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    }
}

impl canvas::Program<Msg> for NotesGraph {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Msg>> {
        match event {
            iced::Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let hit = self
                    .hit_test(bounds, cursor)
                    .map(|i| self.nodes[i].note_idx);
                let prev = self.hovered_node.map(|i| self.nodes[i].note_idx);
                if hit != prev {
                    return Some(canvas::Action::publish(f(FocusMsg::GraphHover(hit))));
                }
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(i) = self.hit_test(bounds, cursor) {
                    return Some(canvas::Action::publish(f(FocusMsg::Note(
                        self.nodes[i].note_idx,
                    ))));
                }
            }
            _ => {}
        }
        None
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{Frame, Path, Stroke, Text};
        let mut frame = Frame::new(renderer, bounds.size());
        // The hover lights its node and neighbours and dims the rest, by
        // `lit` (fading in and out); with no hover, the open note's links
        // show, as before.
        let lit = self.lit;
        let focus_i = self.lit_node.or(self.active_node);
        let neighbours = |fi: usize, i: usize| {
            i == fi
                || self
                    .edges
                    .iter()
                    .any(|&(a, b)| (a == fi && b == i) || (b == fi && a == i))
        };
        let near = |i: usize| focus_i.is_some_and(|fi| neighbours(fi, i));
        let dim_by = |i: usize| match self.lit_node {
            Some(fi) if !neighbours(fi, i) => lit,
            _ => 0.,
        };

        for &(a, b) in &self.edges {
            let pa = self.screen_pos(&self.nodes[a], bounds);
            let pb = self.screen_pos(&self.nodes[b], bounds);
            let on_focus = focus_i.is_some_and(|fi| a == fi || b == fi);
            // How strongly this edge is lit: fully for the open note with no
            // hover, by `lit` for the hovered one.
            let hi = match (on_focus, self.lit_node) {
                (false, _) => 0.,
                (true, Some(_)) => lit.max(if self.active_node.is_some_and(|x| a == x || b == x) {
                    1. - lit
                } else {
                    0.
                }),
                (true, None) => 1.,
            };
            let rest = mix(
                alpha(self.k.tertiary, 0.38),
                alpha(self.k.separator, 0.35),
                if self.lit_node.is_some() { lit } else { 0. },
            );
            let color = mix(rest, alpha(self.k.accent, 0.72), hi);
            frame.stroke(
                &Path::line(pa, pb),
                Stroke::default()
                    .with_color(color)
                    .with_width(1.1 + 0.65 * hi),
            );
        }

        let show_all_labels = self.nodes.len() <= 28;
        for (i, node) in self.nodes.iter().enumerate() {
            let p = self.screen_pos(node, bounds);
            let is_active = Some(i) == self.active_node;
            let is_hovered = Some(i) == self.hovered_node;
            // The node the hover light is on (also while it fades out).
            let glow = if Some(i) == self.lit_node { lit } else { 0. };
            let dim = dim_by(i);
            let r = (5.0 + (node.degree.min(6) as f32) * 0.9)
                + 2.2 * glow
                + if is_active { 1.2 * (1. - glow) } else { 0. };

            if is_active || glow > 0. {
                let a = if is_active {
                    0.16 + 0.08 * glow
                } else {
                    0.24 * glow
                };
                frame.fill(&Path::circle(p, r + 5.0), alpha(self.k.accent, a));
            }
            let base = if is_active {
                self.k.accent
            } else if near(i) && self.lit_node.is_some() {
                mix(self.k.secondary, self.k.text, lit)
            } else {
                self.k.secondary
            };
            let fill_color = mix(
                mix(base, self.k.accent, glow),
                alpha(self.k.tertiary, 0.35),
                dim,
            );
            frame.fill(&Path::circle(p, r), fill_color);

            if show_all_labels || is_active || is_hovered || glow > 0. || near(i) {
                let strong = is_active || glow > 0.5;
                let label_color = mix(
                    if is_active {
                        self.k.text
                    } else {
                        mix(self.k.secondary, self.k.text, glow)
                    },
                    alpha(self.k.tertiary, 0.35),
                    dim,
                );
                frame.fill_text(Text {
                    content: node.name.clone(),
                    position: Point::new(p.x, p.y + r + 5.0),
                    color: label_color,
                    size: iced::Pixels(11.0),
                    font: crate::theme::ui_font(if strong {
                        iced::font::Weight::Semibold
                    } else {
                        iced::font::Weight::Normal
                    }),
                    align_x: iced::widget::text::Alignment::Center,
                    align_y: alignment::Vertical::Top,
                    ..Text::default()
                });
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.hit_test(bounds, cursor).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

fn card_style(k: Colors) -> impl Fn(&Theme) -> container::Style + Copy {
    boxed(k.card, k.card_edge, 1., 12.)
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

/// The same with a soft glow around it, as strong as `light`.
fn glowing_check<'a>(k: Colors, done: bool, light: Light, msg: Msg) -> El<'a> {
    container(check(k, done, msg))
        .style(move |_: &Theme| container::Style {
            border: iced::Border {
                radius: 9.into(),
                ..Default::default()
            },
            shadow: iced::Shadow {
                color: alpha(k.accent, (light.level * 2.5).min(0.6)),
                offset: iced::Vector::ZERO,
                blur_radius: 14.,
            },
            ..Default::default()
        })
        .into()
}

/// A board column's place, from the left.
fn column_at(s: Section) -> usize {
    Section::ALL.iter().position(|x| *x == s).unwrap_or(0)
}

/// A board column's ground, with the light over the board on it.
fn boxed_light(k: Colors, light: Light) -> container::Style {
    let ground = mix(k.window, k.track, if k.dark { 0.35 } else { 0.5 });
    container::Style {
        background: Some(if light.level > 0. {
            light.on(ground, k.accent, Side::Right)
        } else {
            alpha(k.track, if k.dark { 0.35 } else { 0.5 }).into()
        }),
        border: iced::Border {
            radius: 12.into(),
            ..Default::default()
        },
        ..Default::default()
    }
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
                    alpha(
                        k.accent,
                        if k.dark {
                            if hover {
                                0.20
                            } else {
                                0.16
                            }
                        } else if hover {
                            0.14
                        } else {
                            0.10
                        },
                    )
                } else if hover {
                    alpha(k.track, 0.65)
                } else {
                    k.card
                }
                .into(),
            ),
            border: iced::Border {
                color: if on {
                    alpha(k.accent, 0.38)
                } else {
                    k.card_edge
                },
                width: 1.,
                radius: 999.into(),
            },
            text_color: k.text,
            ..Default::default()
        }
    }
}

/// Human-friendly remaining time for a `YYYY-MM-DD` task deadline.
pub(super) fn relative_due(date: &str) -> String {
    let trimmed = date.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(d) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") else {
        return trimmed.to_string();
    };
    let today = chrono::Local::now().date_naive();
    let diff = d.signed_duration_since(today).num_days();
    match diff {
        0 => "Due today".to_string(),
        1 => "1 day left".to_string(),
        2..=13 => format!("{diff} days left"),
        14..=59 => {
            let weeks = diff / 7;
            let rem = diff % 7;
            if rem == 0 {
                format!("{weeks}w left")
            } else {
                format!("{weeks}w {rem}d left")
            }
        }
        60.. => {
            let months = (diff + 15) / 30;
            format!("{months} mo left")
        }
        -1 => "1 day overdue".to_string(),
        _ => format!("{} days overdue", -diff),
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
    /// Focus & Flow: tasks board and the timer/task inspector on the right.
    pub(super) fn focus_page(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let mut main = Column::new().spacing(10).height(Length::Fill);
        if !fo.error.is_empty() {
            main = main.push(super::widgets::message_bar(
                k,
                super::widgets::Tone::Warning,
                None,
                &fo.error,
                None,
                None,
            ));
        }
        // Unreadable, only the board gives way to the notice: the timer
        // beside it keeps running and stays in reach.
        let paused = self.tasks_paused();
        main = if paused {
            main.push(label(
                "Restore a readable UTF-8 Tasks.md to resume editing tasks.",
                14,
                k.text,
            ))
        } else {
            main.push(self.focus_tasks(k))
        };
        // The page heading, as on every page; the one primary button beside it.
        let open = fo
            .tasks
            .iter()
            .filter(|t| (fo.list.is_none() || t.list == fo.list) && t.section != Section::Done)
            .count();
        let sub = match (&fo.list, open) {
            (Some(l), n) => format!("{n} open in {}. A timer keeps you on them.", list_name(l)),
            (None, 0) => "Nothing open. Add a task, then a timer keeps you on it.".to_string(),
            (None, 1) => "1 open task. A timer keeps you on it.".to_string(),
            (None, n) => format!("{n} open tasks. A timer keeps you on them."),
        };
        let heading = row![
            page_intro(k, "Focus", sub),
            fill_w(),
            btn(
                k,
                Btn::Primary,
                Some(Icon::Plus),
                "New task",
                (!paused).then(|| f(FocusMsg::CreateTask(None)))
            )
            .padding([6, 14]),
        ]
        .spacing(16)
        .align_y(Alignment::End);
        let side = if self.focus_side_open() {
            self.focus_inspector(k)
        } else {
            self.focus_rail(k)
        };
        let page = container(
            column![
                heading,
                self.focus_toolbar(k),
                row![
                    container(main).width(Length::Fill).height(Length::Fill),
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
        let side = if self.focus_side_open() {
            self.focus_inspector_w()
        } else {
            RAIL_W
        };
        ((self.focus_width() - side - 16. - 24.) / 3.).max(COLUMN_MIN)
    }

    /// Whether the side panel shows, not its slim rail with the clock. It
    /// folds by itself when the board's three columns wouldn't fit beside it,
    /// unless it was asked for.
    pub(in crate::app) fn focus_side_open(&self) -> bool {
        let beside = self.focus_width() - self.focus_inspector_w() - 16. - 24.;
        self.focus.inspector && (self.focus.inspector_asked || beside / 3. >= COLUMN_MIN)
    }

    fn focus_inspector_w(&self) -> f32 {
        if self.focus_width() < 760. {
            INSPECTOR_W_NARROW
        } else {
            INSPECTOR_W
        }
    }

    /// Full-width Notes vault page (shares the same Obsidian-compatible folder
    /// as Focus tasks).
    pub(super) fn notes_page(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let mut col = Column::new().spacing(10).height(Length::Fill);
        if !fo.error.is_empty() {
            col = col.push(super::widgets::message_bar(
                k,
                super::widgets::Tone::Warning,
                None,
                &fo.error,
                None,
                None,
            ));
        }
        // A move just made: the shared message bar, with Undo for a while.
        if let Some(m) = fo
            .note_moved
            .as_ref()
            .filter(|m| m.at.elapsed() < crate::app::focus::NoteMoved::SHOWN)
        {
            let place = if m.to.is_empty() {
                "the top level".to_string()
            } else {
                m.to.clone()
            };
            col = col.push(super::widgets::message_bar(
                k,
                super::widgets::Tone::Info,
                None,
                format!("Moved {} to {place}.", m.name),
                Some(("Undo", f(FocusMsg::UndoMove))),
                None,
            ));
        }
        col = col.push(self.focus_notes(k));
        container(col)
            .padding(pad(0., 0., 8., 0.))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// The lists filter bar and the inspector's button.
    fn focus_toolbar(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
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
        let middle: El<'_> = scrollable(chips)
            .style(crate::theme::rail(k))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(2).scroller_width(2),
            ))
            .width(Length::Fill)
            .into();
        // The inspector's button: a window with its right pane filled in
        // while the inspector shows, as on macOS.
        let open = self.focus_side_open();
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
                    radius: 8.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        row![middle, toggle]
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
        let pulse = if t.running && !locked && !self.calm() {
            0.55 + 0.45 * (self.t() * 3.).sin().abs()
        } else {
            1.
        };
        (mc, state, locked, pulse)
    }

    /// Tasks: Now, Next and Done side by side, as cards.
    fn focus_tasks(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let clear_armed = fo
            .clear_done_armed
            .is_some_and(|at| at.elapsed().as_secs_f32() < 4.);
        // In a narrow window the columns keep a readable width and scroll
        // sideways instead of squeezing.
        let side = if self.focus_side_open() {
            self.focus_inspector_w()
        } else {
            RAIL_W
        };
        let tight = (self.focus_width() - side - 16. - 24.) / 3. < COLUMN_MIN;
        let mut cols = Row::new().spacing(12).height(Length::Fill);
        for s in Section::ALL {
            let mut items = fo.column(s);
            items.retain(|t| fo.list.is_none() || t.list == fo.list);
            // The board's light, from Done to To Do.
            let light = fo.board_light.map_or(Light::default(), |l| {
                l.light_after(Instant::now(), Section::ALL.len() - 1 - column_at(s))
            });
            let k = light.lifted(k);
            let mut header = row![
                caps(s.name(), k.secondary),
                count_pill(k, items.len()),
                fill_w(),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .height(24);
            if s != Section::Done {
                header = header.push(
                    button(icon(Icon::Plus, 12).color(k.secondary))
                        .padding([4, 6])
                        .on_press(f(FocusMsg::CreateTask(Some(s))))
                        .style(button_paint(k, Btn::Plain)),
                );
            }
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
                            Section::Next => "Click + New task to add one.",
                            Section::Now => "Pull a task over from To Do or click +.",
                            Section::Done => "Ticked tasks land here.",
                        },
                        12,
                        k.tertiary,
                    ))
                    .padding([4, 2]),
                );
            }
            let portion = if s == Section::Done && self.focus_side_open() {
                4
            } else {
                5
            };
            let column = container(
                column![
                    header,
                    scrollable(cards)
                        .direction(crate::theme::slim())
                        .style(crate::theme::rail(k))
                        .height(Length::Fill)
                ]
                .spacing(8),
            )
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
                        return boxed_light(k, light);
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
                .style(crate::theme::rail(k))
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .height(Length::Fill)
                .into()
        } else {
            cols.into()
        };
        cols
    }

    /// One task as a card: click it to see it in the inspector.
    fn focus_task_card<'a>(&'a self, k: Colors, t: &'a Task) -> El<'a> {
        let fo = &self.focus;
        if fo.inline_editing == Some(t.id) {
            if let Some(draft) = fo.task_editor.as_ref().filter(|d| d.id == t.id) {
                let can_save = !draft.title.trim().is_empty();
                let card = container(
                    column![
                        text_input("Task title…", &draft.title)
                            .id(INLINE_TASK_TITLE_FIELD)
                            .on_input(|s| f(FocusMsg::TaskTitle(s)))
                            .on_submit(f(FocusMsg::FinishInlineTitle))
                            .size(13)
                            .padding([6, 8])
                            .style(crate::theme::entry_paint(k)),
                        row![
                            btn(
                                k,
                                Btn::Push,
                                Some(Icon::Check),
                                "Add",
                                can_save.then(|| f(FocusMsg::FinishInlineTitle))
                            )
                            .padding([4, 10]),
                            small(k, "Cancel", Some(f(FocusMsg::CancelInlineTitle))),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(8),
                )
                .padding([10, 12])
                .width(Length::Fill)
                .style(boxed(k.group, alpha(k.accent, 0.7), 1.5, 12.));
                return card.into();
            }
        }
        // Just ticked, it's still in its old column for a moment: its words
        // go to a finished task's grey while light comes from its checkbox.
        let leaving = fo.leaving(t.id).filter(|_| t.section == Section::Done);
        let section = leaving.map_or(t.section, |l| l.from);
        let part = leaving.map_or(0., |l| l.part());
        let light = leaving.map_or(Light::default(), |_| Light {
            reach: 0.15 + 0.6 * ease_out(part),
            level: 0.24 * (part * PI).sin(),
        });
        let k = light.lifted(k);
        let done = section == Section::Done;
        let selected = fo.task_editor.as_ref().is_some_and(|d| d.id == t.id);
        let mut top = row![
            glowing_check(k, done || leaving.is_some(), light, f(FocusMsg::Tick(t.id))),
            text(if t.title.is_empty() {
                "Untitled task"
            } else {
                &t.title
            })
            .size(13)
            .font(crate::theme::ui_font(iced::font::Weight::Semibold))
            .color(if done || t.title.is_empty() {
                k.secondary
            } else {
                mix(k.text, k.secondary, part)
            })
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
            if done {
                String::new()
            } else {
                relative_due(&t.date)
            },
            if t.steps.is_empty() {
                String::new()
            } else {
                format!("{steps_done}/{} subtasks", t.steps.len())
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
            container(
                label(meta, 11, if done { k.secondary } else { k.tertiary })
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true),
        );
        let back = match section {
            Section::Next => None,
            Section::Now => Some(Section::Next),
            Section::Done => Some(Section::Now),
        };
        let on = match section {
            Section::Next => Some(Section::Now),
            Section::Now => Some(Section::Done),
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
        let mut c = column![top].spacing(6);
        if !done {
            if let Some(first_line) = t.description.lines().map(str::trim).find(|l| !l.is_empty()) {
                c = c.push(
                    container(super::widgets::one_line(first_line, 11., k.secondary, None))
                        .padding(pad(0., 0., 0., 28.))
                        .width(Length::Fill),
                );
            }
        }
        c = c.push(meta_row);
        // Any `[[Note]]` links inside the task title become clickable chips
        // that jump straight to that note.
        let note_links = files::links(&t.title);
        if !note_links.is_empty() {
            let mut chips = Row::new().spacing(6).align_y(Alignment::Center);
            chips = chips.push(Space::new().width(21));
            for target in note_links {
                let label_text = target.rsplit('/').next().unwrap_or(&target).to_string();
                chips = chips.push(
                    button(
                        row![
                            icon(Icon::FileText, 11).color(k.accent),
                            text(label_text).size(11).color(k.accent),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .padding([2, 7])
                    .on_press(f(FocusMsg::OpenLink(target)))
                    .style(move |_: &Theme, st| button::Style {
                        background: Some(
                            alpha(
                                k.accent,
                                if matches!(st, button::Status::Hovered | button::Status::Pressed) {
                                    0.18
                                } else {
                                    0.10
                                },
                            )
                            .into(),
                        ),
                        border: iced::Border {
                            radius: 8.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                );
            }
            c = c.push(chips);
        }
        if !done && !t.steps.is_empty() {
            c = c.push(
                container(thin_bar(
                    k,
                    steps_done as f32 / t.steps.len() as f32,
                    k.accent,
                    4.,
                ))
                .padding(pad(0., 0., 0., 28.)),
            );
        }
        if section == Section::Now {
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
        let card_bg = k.card;
        let edge = k.card_edge;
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
                )
                .map(|bg| match bg {
                    iced::Background::Color(c) => light.on(c, k.accent, Side::Left),
                    bg => bg,
                }),
                border: iced::Border {
                    color: if carried {
                        alpha(k.accent, 0.35)
                    } else if selected {
                        alpha(k.accent, 0.55)
                    } else {
                        edge
                    },
                    width: 1.,
                    // A row card, like every card in a list.
                    radius: 14.into(),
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
            .padding(pad(
                0.,
                0.,
                0.,
                if leaving.is_some() {
                    0.
                } else {
                    self.slide_in(t.id)
                },
            ))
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
                background: Some(k.card.into()),
                border: iced::Border {
                    color: k.accent,
                    width: 1.5,
                    radius: 12.into(),
                },
                shadow: iced::Shadow::default(),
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
        let mut inner = column![
            container(column![tabs, underline]).padding(pad(4., IN_PAD, 0., IN_PAD)),
            rule(k),
        ]
        .width(Length::Fill)
        .height(Length::Fill);
        if fo.pane == Pane::Task {
            inner = inner
                .push(container(self.focus_mini_timer(k)).padding(pad(10., IN_PAD, 10., IN_PAD)))
                .push(rule(k));
        }
        inner = inner.push(
            container(body)
                .padding(pad(16. + rise, IN_PAD, 16., IN_PAD))
                .width(Length::Fill)
                .height(Length::Fill),
        );
        let slide = (1. - ease_out(since(fo.inspector_at, 0.28))) * 18.;
        container(crate::app::glass::panel(k, 16., None, inner))
            .width(w)
            .height(Length::Fill)
            .padding(pad(0., 0., 0., slide))
            .into()
    }

    /// Compact single-row timer strip shown only while viewing/editing a task.
    fn focus_mini_timer(&self, k: Colors) -> El<'_> {
        let t = &self.focus.timer;
        let (mc, state, locked, pulse) = self.focus_timer_look(k);
        row![
            dot(alpha(mc, pulse), 7.),
            serif(clock_text(t.shown()), 22., k.text),
            label(state, 11, if locked { k.warning } else { k.tertiary }),
            fill_w(),
            btn(
                k,
                Btn::Push,
                Some(if t.running { Icon::Pause } else { Icon::Play }),
                if t.running { "Pause" } else { "Start" },
                Some(f(FocusMsg::Toggle)),
            )
            .padding([4, 10]),
        ]
        .spacing(8)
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

    /// The Timer tab: large hero clock, primary controls, task link, and mode/length.
    fn focus_timer_pane(&self, k: Colors, w: f32) -> El<'_> {
        let fo = &self.focus;
        let t = &fo.timer;
        let (mc, state, locked, pulse) = self.focus_timer_look(k);
        let shown = t.shown();
        let clock_size = if shown >= 3600 { 30. } else { 42. };
        let ring_size = w.clamp(152., 176.);
        let hero_clock = container(
            Stack::new()
                .push(ring(t.progress(), mc, k, ring_size, 8.))
                .push(
                    container(
                        column![
                            serif(clock_text(shown), clock_size, k.text),
                            row![
                                dot(alpha(mc, pulse), 6.),
                                strong(state, 11, if locked { k.warning } else { mc })
                                    .wrapping(text::Wrapping::None),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        ]
                        .spacing(6)
                        .align_x(Alignment::Center),
                    )
                    .width(ring_size)
                    .height(ring_size)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center),
                ),
        )
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Center);

        let controls = container(
            row![
                btn(
                    k,
                    Btn::Push,
                    Some(if t.running { Icon::Pause } else { Icon::Play }),
                    if t.running { "Pause" } else { "Start" },
                    Some(f(FocusMsg::Toggle)),
                )
                .padding([8, 22]),
                btn(k, Btn::Push, None, "Reset", Some(f(FocusMsg::Reset))).padding([8, 14]),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Center);

        let modes = segmented(
            k,
            Mode::ALL
                .iter()
                .map(|m| (m.name(), f(FocusMsg::Mode(*m)), t.mode == *m))
                .collect(),
            None,
            Some(w),
        );
        let mode_hint = match t.mode {
            Mode::Sprint => "Timed focus block — pick a length below.",
            Mode::Pomodoro => "Work & break cycles with a soft chime.",
            Mode::Flow => "Counts up with no bell, for open-ended deep work.",
        };
        let lengths: El<'_> = match t.mode {
            Mode::Sprint => {
                let is_custom = !SPRINT_PRESETS.contains(&t.sprint_min);
                let mut presets = Row::new().spacing(6).align_y(Alignment::Center);
                for m in SPRINT_PRESETS {
                    let on = !fo.sprint_custom && t.sprint_min == m;
                    presets = presets.push(
                        button(
                            container(text(format!("{m}m")).size(12).color(if on {
                                k.accent
                            } else {
                                k.text
                            }))
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                        )
                        .width(Length::Fill)
                        .padding([5, 0])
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
                        .color(if custom_on {
                            k.accent
                        } else {
                            k.secondary
                        }),
                    )
                    .padding([4, 10])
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
                column![presets, custom].spacing(8).into()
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
                    dots,
                    stepper("Work", true, &fo.pomo_work_draft, 5),
                    stepper("Break", false, &fo.pomo_break_draft, 1),
                ]
                .spacing(8);
                if dirty {
                    c = c.push(small(k, "Set", Some(f(FocusMsg::PomoApply))));
                }
                c.into()
            }
            Mode::Flow => Space::new().height(0).into(),
        };
        let attached: El<'_> = match fo.attached_task() {
            Some(task) => container(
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
                    small(
                        k,
                        if fo.task_picker { "Close" } else { "Swap" },
                        Some(f(FocusMsg::TaskPicker(!fo.task_picker)))
                    ),
                    small(k, "×", Some(f(FocusMsg::Detach))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([8, 10])
            .width(Length::Fill)
            .style(card_style(k))
            .into(),
            None => super::widgets::btn_wide(
                k,
                Btn::Push,
                None,
                if fo.task_picker {
                    "Close task list"
                } else {
                    "+ Link a task (optional)"
                },
                Some(f(FocusMsg::TaskPicker(!fo.task_picker))),
            )
            .padding([6, 12])
            .into(),
        };
        let mut c = column![hero_clock, controls, rule(k), attached,].spacing(12);
        if fo.task_picker {
            let open = fo.open_tasks();
            let mut rows = Column::new().spacing(2);
            if open.is_empty() {
                rows = rows.push(
                    container(label(
                        "No open tasks yet. Add one on the left.",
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
                                radius: 8.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                );
            }
            c = c.push(
                container(
                    scrollable(rows)
                        .direction(crate::theme::slim())
                        .style(crate::theme::rail(k))
                        .height(Length::Shrink),
                )
                .width(Length::Fill)
                .max_height(180)
                .padding(4)
                .style(card_style(k)),
            );
        }
        c = c
            .push(rule(k))
            .push(modes)
            .push(label(mode_hint, 11, k.tertiary))
            .push(lengths);
        scrollable(c)
            .direction(crate::theme::slim())
            .style(crate::theme::rail(k))
            .height(Length::Fill)
            .into()
    }

    fn focus_notes<'a>(&'a self, k: Colors) -> El<'a> {
        let fo = &self.focus;
        // One New button for notes and folders; its menu drops in under it.
        let new_btn = button(
            row![
                icon(Icon::Plus, 12).color(Color::WHITE),
                strong("New", 13, Color::WHITE),
                super::widgets::mini_glyph(
                    super::widgets::MiniKind::Chevron(if fo.new_menu { 1. } else { 0. }),
                    9.,
                    Color::WHITE,
                ),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([5, 10])
        .on_press(f(FocusMsg::NewMenu(!fo.new_menu)))
        .style(button_paint(k, Btn::Primary));
        // The page heading, as on every page; New is its one primary button.
        let heading = row![
            page_intro(
                k,
                "Notes",
                "Markdown files in folders, the same ones Obsidian opens."
            ),
            fill_w(),
            new_btn,
        ]
        .spacing(16)
        .align_y(Alignment::End);
        let mut head = row![
            container(
                text_input("Search notes", &fo.note_query)
                    .on_input(|s| f(FocusMsg::NoteQuery(s)))
                    .size(12)
                    .padding([5, 10])
                    .style(crate::theme::entry_paint(k)),
            )
            .max_width(220),
            fill_w(),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        // If a Focus timer is running, show a subtle live pill that jumps back
        // to Focus on click.
        if fo.timer.running {
            let s = fo.timer.shown();
            let color = mode_color(k, fo.timer.mode);
            head = head.push(
                button(
                    row![
                        ring(fo.timer.progress(), color, k, 14., 2.),
                        mono(format!("{}:{:02}", s / 60, s % 60), color),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([5, 9])
                .on_press(Msg::Tab(sauron::cli::Tab::Focus))
                .style(button_paint(k, Btn::Push)),
            );
        }
        head = head.push(segmented(
            k,
            vec![
                (
                    "Edit",
                    f(FocusMsg::Read(false)),
                    !fo.read && !fo.graph && !fo.trash_open,
                ),
                (
                    "Read",
                    f(FocusMsg::Read(true)),
                    fo.read && !fo.graph && !fo.trash_open,
                ),
                (
                    "Graph",
                    f(FocusMsg::Graph(true)),
                    fo.graph && !fo.trash_open,
                ),
            ],
            {
                let t = since(fo.mode_at, crate::app::focus::NOTE_MODE_SECS);
                (t < 1.).then_some((fo.mode_from, t))
            },
            Some(195.),
        ));
        let query = fo.note_query.trim().to_lowercase();
        let carrying = fo.note_drag.as_ref().filter(|d| d.lifted.is_some());
        let dropping_on =
            |target: &str| carrying.is_some_and(|d| d.over.as_deref() == Some(target));
        // `k` is passed in: rows of a folder that is folding or unfolding
        // fade with it.
        let note_row = |i: usize, n: &'a files::Note, indent: f32, k: Colors| -> El<'a> {
            let on = !fo.trash_open && fo.note == i;
            // A note just made (or being renamed) is named right here.
            if on && fo.naming {
                return container(
                    text_input("Note name", &fo.naming_draft)
                        .id(crate::app::update::focus::LIST_NAME_FIELD)
                        .on_input(|s| f(FocusMsg::NamingDraft(s)))
                        .on_submit(f(FocusMsg::NamingDone))
                        .size(13)
                        .padding([6, 9])
                        .style(crate::theme::entry_paint(k)),
                )
                .padding(pad(1., 0., 1., indent))
                .into();
            }
            let first = n
                .text
                .lines()
                .map(|l| l.trim_start_matches('#').trim())
                .find(|l| !l.is_empty() && *l != n.name)
                .unwrap_or("Empty")
                .to_string();
            // The note (or a note inside a carried folder) stays in place, dimmed.
            let carried = carrying.is_some_and(|d| {
                if d.is_folder {
                    files::note_in_folder(n, &d.path)
                } else {
                    d.path == n.path()
                }
            });
            let k = if carried { k.faded(0.4) } else { k };
            let card = container(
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
            .style(move |_: &Theme| container::Style {
                background: on.then(|| alpha(k.track, 0.8).into()),
                border: iced::Border {
                    radius: 8.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
            // Press: a click opens it, moving carries it to a folder.
            let mut area = mouse_area(card)
                .on_press(f(FocusMsg::NotePress(i)))
                .on_right_press(f(FocusMsg::Context(Some(NoteTarget::Note(n.path())))))
                .interaction(if carrying.is_some() {
                    mouse::Interaction::Grabbing
                } else {
                    mouse::Interaction::Pointer
                });
            if carrying.is_some() {
                // Over a note: its folder is where it would land.
                let folder = n.folder.clone();
                area = area
                    .on_enter(f(FocusMsg::NoteOver(Some(folder.clone()))))
                    .on_move(move |_| f(FocusMsg::NoteOver(Some(folder.clone()))))
                    .on_exit(f(FocusMsg::NoteLeave(n.folder.clone())));
            }
            let mut col = Column::new().push(container(area).padding(pad(0., 0., 0., indent)));
            if let Some((NoteTarget::Note(p), moving)) = &fo.context {
                if *p == n.path() {
                    col = col.push(container(self.note_menu(k, n, *moving)).padding(pad(
                        2.,
                        0.,
                        4.,
                        indent + 8.,
                    )));
                }
            }
            col.into()
        };
        let shown = |n: &files::Note| {
            query.is_empty()
                || n.name.to_lowercase().contains(&query)
                || n.folder.to_lowercase().contains(&query)
                || n.text.to_lowercase().contains(&query)
        };
        // The inline name field for a new folder.
        let folder_input = |indent: f32| -> El<'a> {
            let grow = ease_out(since(
                fo.folder_input_at,
                crate::app::focus::FOLDER_INPUT_SECS,
            ));
            let k = k.faded(grow.max(0.2));
            container(
                row![
                    icon(Icon::Folder, 12).color(k.accent),
                    text_input("Folder name", &fo.folder_draft)
                        .id(FOLDER_FIELD)
                        .on_input(|s| f(FocusMsg::FolderDraft(s)))
                        .on_submit(f(FocusMsg::CreateFolder))
                        .size(12)
                        .padding([5, 8])
                        .style(crate::theme::entry_paint(k)),
                    button(icon(Icon::X, 11).color(k.tertiary))
                        .padding([4, 5])
                        .on_press(f(FocusMsg::StartAddFolder(false)))
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding(pad(2., 0., 2., indent + 6. * (1. - grow)))
            .into()
        };
        let mut list = Column::new().spacing(2);
        // While a note is named, the rows above its field are a column of
        // their own: rows that come and go then never move the field, which
        // would lose the cursor.
        let mut above_field: Option<(Column<'_, Msg>, El<'_>)> = None;
        let naming = |i: usize| fo.naming && !fo.trash_open && fo.note == i;
        // Carrying a note or nested folder out of a folder: a place to drop it at the top.
        let from_folder = carrying.is_some_and(|d| {
            if d.is_folder {
                d.path.contains('/')
            } else {
                fo.notes
                    .iter()
                    .find(|n| n.path() == d.path)
                    .is_some_and(|n| !n.folder.is_empty())
            }
        });
        if from_folder {
            let hot = dropping_on("");
            list = list.push(
                mouse_area(
                    container(label("Move to the top level", 11, k.accent))
                        .width(Length::Fill)
                        .padding([9, 10])
                        .align_x(alignment::Horizontal::Center)
                        .style(move |_: &Theme| container::Style {
                            background: Some(alpha(k.accent, if hot { 0.14 } else { 0.06 }).into()),
                            border: iced::Border {
                                color: alpha(k.accent, if hot { 0.9 } else { 0.35 }),
                                width: 1.,
                                radius: 8.into(),
                            },
                            ..Default::default()
                        }),
                )
                .on_enter(f(FocusMsg::NoteOver(Some(String::new()))))
                .on_move(|_| f(FocusMsg::NoteOver(Some(String::new()))))
                .on_exit(f(FocusMsg::NoteLeave(String::new()))),
            );
        }
        if fo.adding_folder && fo.folder_parent.is_empty() {
            list = list.push(folder_input(0.));
        }
        // Notes at the top of the vault first, then each folder's.
        for (i, n) in fo.notes.iter().enumerate() {
            if n.folder.is_empty() && shown(n) {
                let row = note_row(i, n, 0., k);
                if naming(i) {
                    above_field =
                        Some((std::mem::replace(&mut list, Column::new()).spacing(2), row));
                } else {
                    list = list.push(row);
                }
            }
        }
        let folder_list = fo.folder_list();
        for folder in folder_list.iter().cloned() {
            if query.is_empty()
                && files::ancestor_folders(&folder)
                    .iter()
                    .any(|a| fo.folded_folders.contains(*a))
            {
                continue;
            }
            let total_in_tree = fo
                .notes
                .iter()
                .filter(|n| files::note_in_folder(n, &folder) && shown(n))
                .count();
            // An empty folder still shows (it's a real folder on disk); a
            // search hides folders with no match.
            if total_in_tree == 0 && !query.is_empty() {
                continue;
            }
            let empty = !fo.notes.iter().any(|n| files::note_in_folder(n, &folder))
                && !folder_list
                    .iter()
                    .any(|other| other.starts_with(&format!("{folder}/")));
            let inside: Vec<usize> = (0..fo.notes.len())
                .filter(|&i| fo.notes[i].folder == folder && shown(&fo.notes[i]))
                .collect();
            // A search shows every match, folded or not.
            let folded = query.is_empty() && fo.folded_folders.contains(&folder);
            // How open the folder is, 0 to 1, easing after a fold or unfold.
            let open = {
                let t = fo
                    .fold_at
                    .get(&folder)
                    .map_or(1., |at| since(*at, crate::app::focus::FOLD_SECS));
                let e = ease_out(t);
                if !query.is_empty() {
                    1.
                } else if folded {
                    1. - e
                } else {
                    e
                }
            };
            let depth = folder.matches('/').count() as f32;
            let title = folder.rsplit('/').next().unwrap_or(&folder).to_string();
            let hot = dropping_on(&folder);
            let hovered = carrying.is_none() && fo.hover_folder.as_deref() == Some(folder.as_str());
            let carried_folder =
                carrying.is_some_and(|d| d.is_folder && files::folder_in_folder(&folder, &d.path));
            let kf = if carried_folder { k.faded(0.4) } else { k };
            // A folder that refused a drop shakes from side to side.
            let shake = fo
                .refused
                .as_ref()
                .filter(|(r, _)| *r == folder)
                .map_or(0., |(_, at)| {
                    let t = since(*at, crate::app::focus::SHAKE_SECS);
                    (t * std::f32::consts::PI * 6.).sin() * 5. * (1. - t)
                });
            if fo.renaming_folder.as_deref() == Some(folder.as_str()) {
                list = list.push(
                    container(
                        row![
                            icon(Icon::Folder, 12).color(k.accent),
                            text_input("Folder name", &fo.folder_rename_draft)
                                .id(crate::app::update::focus::LIST_FOLDER_NAME_FIELD)
                                .on_input(|s| f(FocusMsg::FolderRenameDraft(s)))
                                .on_submit(f(FocusMsg::FolderRenameDone))
                                .size(12)
                                .padding([5, 8])
                                .style(crate::theme::entry_paint(k)),
                            button(icon(Icon::X, 11).color(k.tertiary))
                                .padding([4, 5])
                                .on_press(f(FocusMsg::FolderRenameCancel))
                                .style(button_paint(k, Btn::Plain)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding(pad(2., 0., 2., 10. + 12. * depth)),
                );
            } else {
                let mut folder_line = row![
                    super::widgets::mini_glyph(
                        super::widgets::MiniKind::Chevron(open),
                        10.,
                        kf.tertiary
                    ),
                    icon(Icon::Folder, 12).color(if hot { kf.accent } else { kf.secondary }),
                    container(
                        strong(title, 12, if hot { kf.text } else { kf.secondary })
                            .wrapping(text::Wrapping::None)
                    )
                    .width(Length::Fill)
                    .clip(true),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if hovered {
                    folder_line = folder_line.push(
                        button(icon(Icon::Plus, 11).color(kf.tertiary))
                            .padding([1, 4])
                            .on_press(f(FocusMsg::NewNoteIn(folder.clone())))
                            .style(button_paint(kf, Btn::Plain)),
                    );
                }
                folder_line = folder_line.push(label(total_in_tree.to_string(), 11, kf.tertiary));
                let folder_row = container(folder_line)
                    .width(Length::Fill)
                    .padding(pad(8., 10., 4., 10. + 12. * depth + shake.max(-10.)))
                    .style(move |_: &Theme| container::Style {
                        background: if hot {
                            Some(alpha(kf.accent, 0.12).into())
                        } else if hovered {
                            Some(alpha(kf.track, 0.5).into())
                        } else {
                            None
                        },
                        border: if hot {
                            iced::Border {
                                color: alpha(kf.accent, 0.9),
                                width: 1.,
                                radius: 8.into(),
                            }
                        } else {
                            iced::Border {
                                radius: 8.into(),
                                ..Default::default()
                            }
                        },
                        ..Default::default()
                    });
                let mut area = mouse_area(folder_row)
                    .on_press(f(FocusMsg::FolderPress(folder.clone())))
                    .on_right_press(f(FocusMsg::Context(Some(NoteTarget::Folder(
                        folder.clone(),
                    )))))
                    .interaction(if carrying.is_some() {
                        mouse::Interaction::Grabbing
                    } else {
                        mouse::Interaction::Pointer
                    });
                if carrying.is_some() {
                    let target = folder.clone();
                    area = area
                        .on_enter(f(FocusMsg::NoteOver(Some(target.clone()))))
                        .on_move(move |_| f(FocusMsg::NoteOver(Some(target.clone()))))
                        .on_exit(f(FocusMsg::NoteLeave(folder.clone())));
                } else {
                    area = area
                        .on_enter(f(FocusMsg::HoverFolder(Some(folder.clone()))))
                        .on_exit(f(FocusMsg::HoverFolder(None)));
                }
                list = list.push(area);
            }
            if let Some((NoteTarget::Folder(c), moving)) = &fo.context {
                if *c == folder {
                    list = list.push(
                        container(self.folder_menu(k, &folder, folded, empty, *moving))
                            .padding(pad(2., 0., 4., 18. + 12. * depth)),
                    );
                }
            }
            if fo.adding_folder && fo.folder_parent == folder {
                list = list.push(folder_input(12. + 12. * depth));
            }
            // Still shown while folding, fading out; fading in on unfold.
            if !folded || open > 0. {
                for i in inside {
                    let row = note_row(
                        i,
                        &fo.notes[i],
                        12. + 12. * depth + 6. * (1. - open),
                        k.faded(open),
                    );
                    if naming(i) {
                        above_field =
                            Some((std::mem::replace(&mut list, Column::new()).spacing(2), row));
                    } else {
                        list = list.push(row);
                    }
                }
            }
        }
        if fo.notes.is_empty() && !fo.adding_folder {
            list = list.push(container(label("No notes yet.", 12, k.tertiary)).padding([8, 10]));
        }
        if let Some((above, field)) = above_field {
            list = column![above, field, list.spacing(2)].spacing(2);
        }
        let note = fo.notes.get(fo.note);
        // After switching Edit, Read or Graph, the new view fades in.
        let kb = k.faded(ease_out(since(
            fo.mode_at,
            crate::app::focus::NOTE_MODE_SECS,
        )));
        let body: El<'_> = if fo.trash_open {
            self.notes_trash_view(kb)
        } else if fo.graph {
            self.notes_graph_view(kb)
        } else if note.is_none() {
            container(
                column![
                    label("Nothing to show yet.", 13, k.secondary),
                    btn(
                        k,
                        Btn::Push,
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
            self.note_read_view(kb, note.map(|n| n.text.as_str()).unwrap_or(""))
        } else {
            crate::wheel::by_lines(
                text_editor(&fo.editor)
                    .on_action(|a| f(FocusMsg::Edit(a)))
                    .placeholder("Write in Markdown: # headings, - lists, [[links]], #tags")
                    .font(iced::Font::MONOSPACE)
                    .size(12)
                    .height(Length::Fill)
                    .padding([16, 18])
                    .style(editor_style(kb)),
            )
        };
        // The note's name (its file name): type and press Enter to rename.
        let no_note_chrome = fo.graph || fo.trash_open;
        let armed = !no_note_chrome
            && fo
                .delete_armed
                .is_some_and(|(i, at)| i == fo.note && at.elapsed().as_secs_f32() < 4.);
        let name_row: El<'_> = if no_note_chrome || note.is_none() {
            Space::new().into()
        } else {
            let changed = note.is_some_and(|n| n.path() != fo.name_draft.trim());
            row![
                text_input("Note name", &fo.name_draft)
                    .id(crate::app::update::focus::NAME_FIELD)
                    .on_input(|s| f(FocusMsg::Name(s)))
                    .on_submit(f(FocusMsg::Rename))
                    .size(22)
                    .padding([4, 8])
                    .font(crate::theme::serif_font())
                    .style(crate::theme::entry_paint(k)),
                if changed {
                    Element::from(btn(k, Btn::Push, None, "Rename", Some(f(FocusMsg::Rename))))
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
        let body: El<'_> = if no_note_chrome {
            body
        } else {
            column![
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
            .into()
        };
        let backlink_ids: Vec<usize> = if no_note_chrome {
            Vec::new()
        } else {
            fo.backlinks.borrow_mut().refresh(&fo.notes, fo.note)
        };
        // How open the backlinks panel is, 0 to 1: it slides open and shut.
        let bl_open = {
            let e = ease_out(since(fo.backlinks_at, crate::app::focus::BACKLINKS_SECS));
            if fo.backlinks_open {
                e
            } else {
                1. - e
            }
        };
        let backlinks_panel: El<'_> = if !no_note_chrome && bl_open > 0. && !backlink_ids.is_empty()
        {
            let k = k.faded(bl_open);
            let mut chips = Row::new().spacing(6).align_y(Alignment::Center);
            for &bi in &backlink_ids {
                let bn = &fo.notes[bi];
                let caption = if bn.folder.is_empty() {
                    bn.name.clone()
                } else {
                    format!("{}/{}", bn.folder, bn.name)
                };
                chips = chips.push(
                    button(
                        row![
                            icon(Icon::FileText, 11).color(k.accent),
                            text(caption).size(11).color(k.text),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 8])
                    .on_press(f(FocusMsg::Note(bi)))
                    .style(button_paint(k, Btn::Push)),
                );
            }
            container(
                column![
                    caps("Linked from", k.secondary),
                    scrollable(chips)
                        .style(crate::theme::rail(k))
                        .direction(scrollable::Direction::Horizontal(
                            scrollable::Scrollbar::new().width(2).scroller_width(2),
                        ))
                        .width(Length::Fill),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding(pad(8. - 6. * (1. - bl_open), 18., 8., 18.))
            .max_height(70. * bl_open)
            .clip(true)
            .style(fill(alpha(k.track, 0.45), 0.))
            .into()
        } else {
            Space::new().into()
        };
        let backlink_btn: El<'_> = match backlink_ids.len() {
            0 => Space::new().into(),
            n => {
                let word = if n == 1 {
                    "1 backlink".to_string()
                } else {
                    format!("{n} backlinks")
                };
                button(
                    row![
                        label(
                            word,
                            11,
                            if fo.backlinks_open {
                                k.accent
                            } else {
                                k.tertiary
                            }
                        ),
                        super::widgets::mini_glyph(
                            super::widgets::MiniKind::Chevron(bl_open),
                            9.,
                            if fo.backlinks_open {
                                k.accent
                            } else {
                                k.tertiary
                            },
                        ),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([2, 6])
                .on_press(f(FocusMsg::ToggleBacklinks))
                .style(button_paint(k, Btn::Plain))
                .into()
            }
        };
        let where_file = if fo.trash_open {
            ".trash".to_string()
        } else if fo.graph {
            String::new()
        } else {
            note.map(|n| n.file()).unwrap_or_default()
        };
        let foot = row![
            label(self.focus_where(&where_file), 11, k.accent).width(Length::Fill),
            backlink_btn,
            label(self.focus_saved_word(), 11, k.tertiary),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        // The list follows the mouse while a note is pressed, draws the
        // carried note under the pointer, and shows Undo after a move.
        let list_area: El<'_> = {
            let mut layers = Stack::new()
                .push(
                    scrollable(list)
                        .direction(crate::theme::slim())
                        .style(crate::theme::rail(k))
                        .height(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fill);
            if let Some(d) = carrying {
                let drag_title: Option<(bool, String)> = if d.is_folder {
                    let leaf = d.path.rsplit('/').next().unwrap_or(&d.path).to_string();
                    Some((true, leaf))
                } else {
                    fo.notes
                        .iter()
                        .find(|n| n.path() == d.path)
                        .map(|n| (false, n.name.clone()))
                };
                if let Some((is_folder, title)) = drag_title {
                    let lift = ease_out(d.lifted.map_or(1., |at| since(at, 0.12)));
                    let target = match d.over.as_deref() {
                        Some("") => "Move to the top level".to_string(),
                        Some(folder) => format!("Move to {folder}"),
                        None if is_folder => "Drop on another folder".to_string(),
                        None => "Drop on a folder".to_string(),
                    };
                    let card_bg = k.card;
                    let heading: El<'_> = if is_folder {
                        row![
                            icon(Icon::Folder, 12).color(k.accent),
                            strong(title, 13, k.text).wrapping(text::Wrapping::None),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .into()
                    } else {
                        strong(title, 13, k.text)
                            .wrapping(text::Wrapping::None)
                            .into()
                    };
                    layers = layers.push(
                        pin(container(
                            column![
                                heading,
                                label(target, 11, k.accent).wrapping(text::Wrapping::None),
                            ]
                            .spacing(2),
                        )
                        .width(190)
                        .padding([7, 10])
                        .style(move |_: &Theme| container::Style {
                            background: Some(card_bg.into()),
                            border: iced::Border {
                                color: alpha(k.accent, 0.35),
                                width: 1.,
                                radius: 8.into(),
                            },
                            shadow: iced::Shadow::default(),
                            ..Default::default()
                        }))
                        .x((d.at.x + 8.).clamp(4., 24.))
                        .y(d.at.y + 4. - 4. * lift),
                    );
                }
            }
            let layers: El<'_> = layers.into();
            if fo.note_drag.is_some() {
                mouse_area(layers)
                    .on_move(|p| f(FocusMsg::NoteMove(p)))
                    .on_exit(f(FocusMsg::NoteOver(None)))
                    .into()
            } else {
                layers
            }
        };
        let page = column![
            heading,
            head,
            container(
                row![
                    container(column![list_area, self.trash_row(k)].spacing(4))
                        .width(232)
                        .height(Length::Fill)
                        .padding(8),
                    container(Space::new().width(1).height(Length::Fill))
                        .style(fill(k.separator, 0.)),
                    // The note itself sits on its own paper tone, apart
                    // from the list.
                    container(
                        column![
                            container(body).height(Length::Fill),
                            backlinks_panel,
                            container(foot).padding([8, 18]),
                        ]
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_: &Theme| container::Style {
                        background: Some(k.card_inset.into(),),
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
        .height(Length::Fill);
        let page: El<'_> = if fo.context.is_some() {
            // A click outside the open right-click menu dismisses it.
            mouse_area(page)
                .on_press(f(FocusMsg::Context(None)))
                .on_right_press(f(FocusMsg::Context(None)))
                .into()
        } else {
            page.into()
        };
        // The New menu drops in under its button; a click anywhere else
        // closes it.
        let menu_t = ease_out(since(fo.new_menu_at, crate::app::focus::MENU_SECS));
        let shown_menu = if fo.new_menu { menu_t } else { 1. - menu_t };
        if shown_menu <= 0. {
            return page;
        }
        let km = k.faded(shown_menu);
        let mut layers = Stack::new()
            .push(page)
            .width(Length::Fill)
            .height(Length::Fill);
        if fo.new_menu {
            layers = layers.push(
                mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                    .on_press(f(FocusMsg::NewMenu(false))),
            );
        }
        let here = fo
            .notes
            .get(fo.note)
            .map(|n| n.folder.clone())
            .unwrap_or_default();
        let mut items = Column::new()
            .spacing(1)
            .push(menu_row(
                km,
                Icon::FileText,
                "Note",
                Some("Ctrl N"),
                f(FocusMsg::NewNoteIn(String::new())),
                false,
            ))
            .push(menu_row(
                km,
                Icon::Folder,
                "Folder",
                Some("Ctrl Shift N"),
                f(FocusMsg::NewFolderIn(String::new())),
                false,
            ));
        if !here.is_empty() {
            items = items.push(menu_rule(km)).push(menu_row(
                km,
                Icon::Plus,
                &format!("Note in {}", here.rsplit('/').next().unwrap_or(&here)),
                None,
                f(FocusMsg::NewNoteIn(here.clone())),
                false,
            ));
        }
        layers = layers.push(
            // Under the New button, at the heading's right end.
            container(iced::widget::opaque(menu_card(km, items, 210.)))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Right)
                .padding(pad(70. - 4. * (1. - shown_menu), 0., 0., 0.)),
        );
        layers.into()
    }

    /// The Trash row at the foot of the notes list, with its count.
    fn trash_row(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let on = fo.trash_open;
        let mut line = row![
            icon(Icon::Trash, 12).color(if on { k.text } else { k.secondary }),
            text("Trash")
                .size(13)
                .color(if on { k.text } else { k.secondary }),
            fill_w(),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !fo.trash.is_empty() {
            line = line.push(count_pill(k, fo.trash.len()));
        }
        container(
            button(line)
                .width(Length::Fill)
                .padding([7, 10])
                .on_press(f(FocusMsg::ShowTrash(!on)))
                .style(move |_: &Theme, st| button::Style {
                    background: (on || matches!(st, button::Status::Hovered))
                        .then(|| k.nav_selected.into()),
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
        )
        .padding(pad(4., 0., 0., 0.))
        .into()
    }

    /// The trash, in place of the note: each note with Restore and Delete
    /// for good, and Empty for all of them.
    fn notes_trash_view(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let armed = |what: &str| {
            fo.trash_armed
                .as_ref()
                .is_some_and(|(a, at)| a == what && at.elapsed().as_secs_f32() < 4.)
        };
        let mut head = row![column![
            section_title(k, "Trash"),
            label(
                "Kept in the focus/.trash folder, where Obsidian keeps its own.",
                11,
                k.tertiary
            ),
        ]
        .spacing(2)
        .width(Length::Fill),]
        .spacing(10)
        .align_y(Alignment::Center);
        if !fo.trash.is_empty() {
            let sure = armed("");
            head = head.push(
                button(
                    text(if sure {
                        "Press again to empty"
                    } else {
                        "Empty"
                    })
                    .size(13)
                    .color(k.danger),
                )
                .padding([6, 12])
                .on_press(f(FocusMsg::EmptyTrash))
                .style(button_paint(k, Btn::Push)),
            );
        }
        let mut rows = Column::new().spacing(0);
        if fo.trash.is_empty() {
            rows = rows
                .push(container(label("Nothing in the trash.", 12, k.tertiary)).padding([14, 4]));
        }
        for t in &fo.trash {
            let subtitle = trash_subtitle(&t.folder, t.when);
            let sure = armed(&t.file);
            rows = rows.push(
                container(
                    row![
                        column![
                            strong(&t.name, 13, k.text).wrapping(text::Wrapping::None),
                            label(subtitle, 11, k.tertiary),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Restore),
                            "Restore",
                            Some(f(FocusMsg::RestoreNote(t.file.clone()))),
                        )
                        .padding([5, 10]),
                        button(
                            text(if sure { "Delete for good?" } else { "Delete" })
                                .size(12)
                                .color(if sure { k.danger } else { k.tertiary }),
                        )
                        .padding([5, 8])
                        .on_press(f(FocusMsg::DeleteTrashed(t.file.clone())))
                        .style(button_paint(k, Btn::Plain)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([10, 4]),
            );
            rows = rows.push(
                container(Space::new().width(Length::Fill).height(1)).style(fill(k.separator, 0.)),
            );
        }
        container(
            column![
                head,
                scrollable(rows)
                    .direction(crate::theme::slim())
                    .style(crate::theme::rail(k))
                    .height(Length::Fill)
            ]
            .spacing(12),
        )
        .padding([16, 20])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    /// The right-click menu of a note in the list.
    fn note_menu<'a>(&'a self, k: Colors, n: &'a files::Note, moving: bool) -> El<'a> {
        let path = n.path();
        let mut items = Column::new()
            .spacing(1)
            .push(menu_row(
                k,
                Icon::Plus,
                "New note here",
                None,
                f(FocusMsg::NewNoteIn(n.folder.clone())),
                false,
            ))
            .push(menu_row(
                k,
                Icon::Folder,
                "New folder here",
                None,
                f(FocusMsg::NewFolderIn(n.folder.clone())),
                false,
            ))
            .push(menu_rule(k))
            .push(menu_row(
                k,
                Icon::ChevronRight,
                "Move to…",
                None,
                f(FocusMsg::ContextMoveList),
                false,
            ));
        if moving {
            // Every other place it could go: the top level, then the folders.
            let mut places = vec![String::new()];
            places.extend(self.focus.folder_list());
            for place in places.into_iter().filter(|p| *p != n.folder) {
                let shown = if place.is_empty() {
                    "Top level".to_string()
                } else {
                    place.clone()
                };
                items = items.push(
                    container(menu_row(
                        k,
                        Icon::Folder,
                        &shown,
                        None,
                        f(FocusMsg::MoveNote(path.clone(), place)),
                        false,
                    ))
                    .padding(pad(0., 0., 0., 14.)),
                );
            }
        }
        items = items
            .push(menu_row(
                k,
                Icon::FileText,
                "Rename",
                None,
                f(FocusMsg::RenameNote(path.clone())),
                false,
            ))
            .push(menu_rule(k))
            .push(menu_row(
                k,
                Icon::Trash,
                "Move to trash",
                None,
                f(FocusMsg::TrashNote(path)),
                true,
            ));
        iced::widget::opaque(menu_card(k, items, 200.))
    }

    /// The right-click menu of a folder in the list.
    fn folder_menu<'a>(
        &'a self,
        k: Colors,
        folder: &str,
        folded: bool,
        empty: bool,
        moving: bool,
    ) -> El<'a> {
        let old_parent = folder.rsplit_once('/').map_or("", |(p, _)| p);
        let mut places: Vec<String> = Vec::new();
        if !old_parent.is_empty() {
            places.push(String::new());
        }
        for other in self.focus.folder_list() {
            if other != old_parent && !files::folder_in_folder(&other, folder) {
                places.push(other);
            }
        }
        let mut items = Column::new()
            .spacing(1)
            .push(menu_row(
                k,
                Icon::Plus,
                "New note here",
                None,
                f(FocusMsg::NewNoteIn(folder.to_string())),
                false,
            ))
            .push(menu_row(
                k,
                Icon::Folder,
                "New folder here",
                None,
                f(FocusMsg::NewFolderIn(folder.to_string())),
                false,
            ))
            .push(menu_rule(k));
        if !places.is_empty() {
            items = items.push(menu_row(
                k,
                Icon::ChevronRight,
                "Move to…",
                None,
                f(FocusMsg::ContextMoveList),
                false,
            ));
            if moving {
                for place in places {
                    let shown = if place.is_empty() {
                        "Top level".to_string()
                    } else {
                        place.clone()
                    };
                    items = items.push(
                        container(menu_row(
                            k,
                            Icon::Folder,
                            &shown,
                            None,
                            f(FocusMsg::MoveFolder(folder.to_string(), place)),
                            false,
                        ))
                        .padding(pad(0., 0., 0., 14.)),
                    );
                }
            }
        }
        items = items
            .push(menu_row(
                k,
                Icon::FileText,
                "Rename",
                None,
                f(FocusMsg::RenameFolder(folder.to_string())),
                false,
            ))
            .push(menu_row(
                k,
                Icon::List,
                if folded { "Unfold" } else { "Fold" },
                None,
                f(FocusMsg::FoldFolder(folder.to_string())),
                false,
            ));
        if empty {
            items = items.push(menu_rule(k)).push(menu_row(
                k,
                Icon::Trash,
                "Delete folder",
                None,
                f(FocusMsg::DeleteFolder(folder.to_string())),
                true,
            ));
        }
        iced::widget::opaque(menu_card(k, items, 200.))
    }

    /// Interactive force-directed Notes graph (`All notes` or `Local`).
    fn notes_graph_view(&self, k: Colors) -> El<'_> {
        let fo = &self.focus;
        let notes = &fo.notes;
        let folders = files::folders(notes).len();
        let active = notes.get(fo.note).map(|_| fo.note);
        let top = row![
            segmented(
                k,
                vec![
                    ("All notes", f(FocusMsg::GraphLocal(false)), !fo.graph_local),
                    ("Local", f(FocusMsg::GraphLocal(true)), fo.graph_local),
                ],
                None,
                Some(160.),
            ),
            fill_w(),
            label(
                if let Some(hi) = fo.graph_hover.and_then(|i| notes.get(i)) {
                    let count = files::links(&hi.text).len() + files::backlinks(notes, &hi.path());
                    format!("{} · {count} connections (click to open)", hi.path())
                } else {
                    format!(
                        "{} notes · {} links · {} folders · click any node to open",
                        notes.len(),
                        files::link_count(notes),
                        folders
                    )
                },
                11,
                k.tertiary,
            ),
            btn(
                k,
                Btn::Push,
                None,
                if notes.is_empty() {
                    "Back to Notes"
                } else {
                    "Back to note"
                },
                Some(f(FocusMsg::Graph(false))),
            )
            .padding([5, 10]),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        if notes.is_empty() {
            return column![
                container(top).padding(pad(12., 16., 8., 16.)),
                container(
                    column![
                        icon(Icon::Graph, 28).color(k.tertiary),
                        section_title(k, "Graph"),
                        label(
                            "Create notes and connect them with [[links]] to see your graph here.",
                            12,
                            k.secondary
                        ),
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Plus),
                            "New note",
                            Some(f(FocusMsg::NewNote))
                        ),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center),
            ]
            .height(Length::Fill)
            .into();
        }

        let program = NotesGraph::build(fo, active, k);
        column![
            container(top).padding(pad(12., 16., 6., 16.)),
            container(clean_canvas(
                canvas(program).width(Length::Fill).height(Length::Fill),
            ))
            .width(Length::Fill)
            .height(Length::Fill),
        ]
        .height(Length::Fill)
        .into()
    }

    /// A note as Obsidian shows it: headings, lists, clickable checkboxes, and
    /// [[links]] (which open that note) and #tags in colour.
    fn note_read_view(&self, k: Colors, textv: &str) -> El<'_> {
        let mut col = Column::new().spacing(4);
        // Lines of a ``` code block, gathered until it closes.
        let mut code: Option<Vec<&str>> = None;
        let code_block = |lines: &[&str]| -> El<'_> {
            container(
                text(lines.join("\n"))
                    .size(12)
                    .color(k.text)
                    .font(iced::Font::MONOSPACE),
            )
            .width(Length::Fill)
            .padding([8, 10])
            .style(boxed(k.card_inset, k.card_edge, 1., 8.))
            .into()
        };
        for (line_idx, line) in textv.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") {
                match code.take() {
                    Some(lines) => col = col.push(code_block(&lines)),
                    None => code = Some(Vec::new()),
                }
                continue;
            }
            if let Some(lines) = code.as_mut() {
                lines.push(line);
                continue;
            }
            let indent = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            // A rule: ---, *** or ___ alone.
            let bare: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
            if bare.len() >= 3
                && (bare.chars().all(|c| c == '-')
                    || bare.chars().all(|c| c == '*')
                    || bare.chars().all(|c| c == '_'))
            {
                col = col.push(
                    container(
                        container(Space::new().width(Length::Fill).height(1))
                            .style(fill(k.separator, 0.)),
                    )
                    .padding([6, 0]),
                );
                continue;
            }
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
            // A numbered list item: "1. " … keeps its number.
            let numbered = trimmed.split_once(". ").filter(|(n, _)| {
                !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit())
            });
            let quote = trimmed
                .strip_prefix("> ")
                .or_else(|| (trimmed == ">").then_some(""));
            let bullet = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .or_else(|| trimmed.strip_prefix("+ "));
            // Headings: the note's title level in serif, the rest in the UI
            // font, all on the type scale.
            let (size, heading, serif_head, body, text_color) =
                if let Some((checked, ref b)) = checkbox {
                    (
                        13.,
                        false,
                        false,
                        b.clone(),
                        if checked { k.tertiary } else { k.text },
                    )
                } else if let Some(b) = line.strip_prefix("# ") {
                    (22., true, true, b.to_string(), k.text)
                } else if let Some(b) = line.strip_prefix("## ") {
                    (15., true, false, b.to_string(), k.text)
                } else if let Some(b) = line.strip_prefix("### ") {
                    (13., true, false, b.to_string(), k.text)
                } else if let Some(b) = line
                    .strip_prefix("#### ")
                    .or_else(|| line.strip_prefix("##### "))
                    .or_else(|| line.strip_prefix("###### "))
                {
                    (13., true, false, b.to_string(), k.secondary)
                } else if let Some(b) = bullet {
                    (13., false, false, format!("•  {b}"), k.text)
                } else if let Some((n, b)) = numbered {
                    (13., false, false, format!("{n}.  {b}"), k.text)
                } else if let Some(b) = quote {
                    (13., false, false, b.to_string(), k.secondary)
                } else {
                    (13., false, false, line.to_string(), k.text)
                };
            if checkbox.is_none() && quote.is_none() && body.trim().is_empty() {
                col = col.push(Space::new().height(6));
                continue;
            }
            let font = if serif_head {
                crate::theme::serif_font()
            } else if heading {
                crate::theme::ui_font(iced::font::Weight::Semibold)
            } else {
                crate::theme::ui_font(iced::font::Weight::Normal)
            };
            let spans = inline_spans(&body, font, size, text_color, k);
            let rendered =
                rich_text(spans).on_link_click(|target: String| f(FocusMsg::OpenLink(target)));
            let list_pad = (indent.min(8) as f32) * 8.;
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
                col = col.push(
                    container(
                        row![box_btn, rendered]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .padding(pad(1., 0., 1., list_pad)),
                );
            } else if quote.is_some() {
                col = col.push(
                    row![
                        // One line's height: each quoted line gets its bar.
                        container(Space::new().width(3).height(size * 1.4))
                            .style(fill(k.separator, 2.)),
                        rendered,
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            } else if heading
                && self
                    .focus
                    .highlight_heading
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(body.trim()))
            {
                col = col.push(
                    container(
                        row![
                            container(Space::new().width(3).height(size + 4.))
                                .style(fill(k.accent, 2.)),
                            rendered,
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 8])
                    .style(fill(alpha(k.accent, 0.12), 8.)),
                );
            } else if heading {
                col = col.push(container(rendered).padding(pad(6., 0., 0., 0.)));
            } else if numbered.is_some() || bullet.is_some() {
                col = col.push(container(rendered).padding(pad(0., 0., 0., list_pad)));
            } else {
                col = col.push(rendered);
            }
        }
        // A code block left open runs to the end of the note.
        if let Some(lines) = code {
            col = col.push(code_block(&lines));
        }
        scrollable(container(col).padding([16, 20]).width(Length::Fill))
            .direction(crate::theme::slim())
            .style(crate::theme::rail(k))
            .id(NOTE_READ_SCROLL)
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

        // Lists: "No list", every known list, and a "+ New" badge.
        enum ListChip {
            None,
            Tag(String),
            New,
        }
        let mut opts: Vec<ListChip> = vec![ListChip::None];
        opts.extend(fo.lists().into_iter().map(ListChip::Tag));
        opts.push(ListChip::New);
        let mut lists = Column::new().spacing(6);
        for chunk in opts.chunks(3) {
            let mut r = Row::new().spacing(6).align_y(Alignment::Center);
            for opt in chunk {
                match opt {
                    ListChip::None => {
                        let on = draft.list.is_none() && !draft.adding_list;
                        r = r.push(
                            button(text("No list").size(11).color(if on {
                                k.accent
                            } else {
                                k.secondary
                            }))
                            .padding([4, 9])
                            .on_press(f(FocusMsg::TaskList(None)))
                            .style(chip_style(k, on)),
                        );
                    }
                    ListChip::Tag(tag) => {
                        let on = draft.list.as_deref() == Some(tag.as_str());
                        r = r.push(
                            button(
                                row![
                                    dot(list_color(tag), 7.),
                                    text(list_name(tag))
                                        .size(11)
                                        .color(if on { k.accent } else { k.text })
                                        .wrapping(text::Wrapping::None),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .padding([4, 9])
                            .on_press(f(FocusMsg::TaskList(Some(tag.clone()))))
                            .style(chip_style(k, on)),
                        );
                    }
                    ListChip::New => {
                        let on = draft.adding_list;
                        r = r.push(
                            button(
                                row![
                                    icon(Icon::Plus, 10).color(if on {
                                        k.accent
                                    } else {
                                        k.secondary
                                    }),
                                    text("New").size(11).color(if on {
                                        k.accent
                                    } else {
                                        k.secondary
                                    }),
                                ]
                                .spacing(4)
                                .align_y(Alignment::Center),
                            )
                            .padding([4, 9])
                            .on_press(f(FocusMsg::TaskNewListToggle(!draft.adding_list)))
                            .style(chip_style(k, on)),
                        );
                    }
                }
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

        // Mini calendar for "When"
        let calendar = {
            use chrono::{Datelike, Days, NaiveDate};
            let today = chrono::Local::now().date_naive();
            let tomorrow = today.checked_add_days(Days::new(1)).unwrap_or(today);
            let selected_date = NaiveDate::parse_from_str(draft.date.trim(), "%Y-%m-%d").ok();
            let month_start =
                NaiveDate::from_ymd_opt(draft.cal_year, draft.cal_month, 1).unwrap_or(today);
            let next_month = if draft.cal_month == 12 {
                NaiveDate::from_ymd_opt(draft.cal_year + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(draft.cal_year, draft.cal_month + 1, 1)
            }
            .unwrap_or(month_start);
            let days_in_month = next_month
                .signed_duration_since(month_start)
                .num_days()
                .clamp(28, 31) as u32;
            let leading_blanks = month_start.weekday().num_days_from_monday() as usize;
            let month_name = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ][(draft.cal_month.saturating_sub(1) as usize).min(11)];

            let date_label = if draft.date.trim().is_empty() {
                "No date".to_string()
            } else {
                relative_due(&draft.date)
            };
            let mut quick = row![
                button(
                    text("Today")
                        .size(11)
                        .color(if selected_date == Some(today) {
                            k.accent
                        } else {
                            k.secondary
                        })
                )
                .padding([3, 8])
                .on_press(f(FocusMsg::TaskDate(today.format("%Y-%m-%d").to_string())))
                .style(chip_style(k, selected_date == Some(today))),
                button(
                    text("Tomorrow")
                        .size(11)
                        .color(if selected_date == Some(tomorrow) {
                            k.accent
                        } else {
                            k.secondary
                        })
                )
                .padding([3, 8])
                .on_press(f(FocusMsg::TaskDate(
                    tomorrow.format("%Y-%m-%d").to_string()
                )))
                .style(chip_style(k, selected_date == Some(tomorrow))),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            if !draft.date.trim().is_empty() {
                quick = quick.push(fill_w()).push(small(
                    k,
                    "Clear",
                    Some(f(FocusMsg::TaskDate(String::new()))),
                ));
            }

            let nav = row![
                small(k, "‹", Some(f(FocusMsg::TaskCalendarNav(-1)))),
                container(strong(
                    format!("{month_name} {}", draft.cal_year),
                    12,
                    k.text
                ))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
                small(k, "›", Some(f(FocusMsg::TaskCalendarNav(1)))),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            let mut weekdays = Row::new().spacing(2);
            for wd in ["M", "T", "W", "T", "F", "S", "S"] {
                weekdays = weekdays.push(
                    container(label(wd, 10, k.tertiary))
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                );
            }

            let mut cells: Vec<Option<NaiveDate>> = vec![None; leading_blanks];
            for day in 1..=days_in_month {
                cells.push(NaiveDate::from_ymd_opt(
                    draft.cal_year,
                    draft.cal_month,
                    day,
                ));
            }
            while !cells.len().is_multiple_of(7) {
                cells.push(None);
            }
            let mut grid = Column::new().spacing(2);
            for week in cells.chunks(7) {
                let mut r = Row::new().spacing(2);
                for cell in week {
                    if let Some(d) = cell {
                        let is_sel = selected_date == Some(*d);
                        let is_today = *d == today;
                        let iso = d.format("%Y-%m-%d").to_string();
                        r = r.push(
                            button(
                                container(text(d.day().to_string()).size(11).color(if is_sel {
                                    Color::WHITE
                                } else if is_today {
                                    k.accent
                                } else {
                                    k.text
                                }))
                                .width(Length::Fill)
                                .align_x(alignment::Horizontal::Center),
                            )
                            .width(Length::Fill)
                            .padding([4, 0])
                            .on_press(f(FocusMsg::TaskDate(iso)))
                            .style(move |_: &Theme, st| {
                                button::Style {
                                    background: if is_sel {
                                        Some(
                                            if matches!(st, button::Status::Hovered) {
                                                alpha(k.accent, 0.88)
                                            } else {
                                                k.accent
                                            }
                                            .into(),
                                        )
                                    } else if matches!(st, button::Status::Hovered) {
                                        Some(alpha(k.track, 0.65).into())
                                    } else {
                                        None
                                    },
                                    border: iced::Border {
                                        color: if is_today && !is_sel {
                                            alpha(k.accent, 0.55)
                                        } else {
                                            Color::TRANSPARENT
                                        },
                                        width: if is_today && !is_sel { 1. } else { 0. },
                                        radius: 8.into(),
                                    },
                                    ..Default::default()
                                }
                            }),
                        );
                    } else {
                        r = r.push(Space::new().width(Length::Fill));
                    }
                }
                grid = grid.push(r);
            }

            let cal_box = container(column![nav, weekdays, grid].spacing(6))
                .padding([8, 8])
                .width(Length::Fill)
                .style(card_style(k));

            column![
                row![
                    field("When"),
                    fill_w(),
                    label(
                        date_label,
                        11,
                        if selected_date.is_some() {
                            k.accent
                        } else {
                            k.tertiary
                        }
                    ),
                ]
                .align_y(Alignment::Center),
                quick,
                cal_box,
            ]
            .spacing(6)
        };

        // Subtasks: existing items + input + "+ Add" underneath (shows next slot as you type).
        let mut subtasks = Column::new().spacing(6);
        for (i, (step, done)) in draft.steps.iter().enumerate() {
            subtasks = subtasks.push(
                row![
                    check(k, *done, f(FocusMsg::TaskStepToggle(i))),
                    text_input("Subtask", step)
                        .on_input(move |s| f(FocusMsg::TaskStepText(i, s)))
                        .size(12)
                        .padding([4, 7])
                        .style(crate::theme::entry_paint(k)),
                    button(icon(Icon::X, 10).color(k.tertiary))
                        .padding([4, 4])
                        .on_press(f(FocusMsg::TaskStepRemove(i)))
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        let has_new_subtask = !draft.new_step.trim().is_empty();
        subtasks = subtasks.push(
            text_input("Write a subtask…", &draft.new_step)
                .id(TASK_SUBTASK_FIELD)
                .on_input(|s| f(FocusMsg::TaskNewStep(s)))
                .on_submit(f(FocusMsg::TaskAddStep))
                .size(12)
                .padding([5, 8])
                .style(crate::theme::entry_paint(k)),
        );
        if has_new_subtask {
            subtasks = subtasks.push(
                button(
                    row![
                        icon(Icon::Plus, 10).color(k.tertiary),
                        label("Next subtask…", 11, k.tertiary),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .on_press(f(FocusMsg::TaskAddStep))
                .style(move |_: &Theme, st| button::Style {
                    background: Some(
                        alpha(
                            k.track,
                            if matches!(st, button::Status::Hovered) {
                                0.55
                            } else {
                                0.25
                            },
                        )
                        .into(),
                    ),
                    border: iced::Border {
                        color: alpha(k.separator, 0.7),
                        width: 1.,
                        radius: 8.into(),
                    },
                    ..Default::default()
                }),
            );
        }

        let subtasks_done = draft.steps.iter().filter(|s| s.1).count();
        let subtasks_hdr = if draft.steps.is_empty() {
            "Subtasks".to_string()
        } else {
            format!("Subtasks · {subtasks_done}/{}", draft.steps.len())
        };

        let mut list_col = column![field("List"), lists].spacing(6);
        if draft.adding_list {
            list_col = list_col.push(
                row![
                    text_input("List name…", &draft.new_list)
                        .id(TASK_NEW_LIST_FIELD)
                        .on_input(|s| f(FocusMsg::TaskNewList(s)))
                        .on_submit(f(FocusMsg::TaskApplyNewList))
                        .size(12)
                        .padding([4, 7])
                        .style(crate::theme::entry_paint(k)),
                    small(k, "Add", Some(f(FocusMsg::TaskApplyNewList))),
                    small(k, "×", Some(f(FocusMsg::TaskNewListToggle(false)))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        let spent = task.map(|t| t.spent).filter(|s| *s >= 60).map(short_time);
        let mut c = column![
            row![
                caps("Task", k.tertiary),
                fill_w(),
                if let Some(sp) = spent {
                    El::from(label(format!("Logged {sp}"), 11, k.tertiary))
                } else {
                    Space::new().width(0).into()
                },
                button(icon(Icon::X, 11).color(k.tertiary))
                    .padding(3)
                    .on_press(f(FocusMsg::CloseTaskEditor))
                    .style(button_paint(k, Btn::Plain)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text_input("Task title", &draft.title)
                .id(TASK_TITLE_FIELD)
                .on_input(|s| f(FocusMsg::TaskTitle(s)))
                .on_submit(f(FocusMsg::FinishInlineTitle))
                .size(15)
                .padding([6, 9])
                .font(crate::theme::serif_font())
                .style(crate::theme::entry_paint(k)),
            column![
                field("Description"),
                text_input("Add details or notes…", &draft.description)
                    .on_input(|s| f(FocusMsg::TaskDescription(s)))
                    .size(12)
                    .padding([5, 8])
                    .style(crate::theme::entry_paint(k)),
            ]
            .spacing(5),
            column![field("Section"), sections].spacing(5),
            list_col,
            calendar,
            column![field(&subtasks_hdr), subtasks].spacing(6),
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
                    Btn::Push,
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
        scrollable(c)
            .direction(crate::theme::slim())
            .style(crate::theme::rail(k))
            .height(Length::Fill)
            .into()
    }
}

/// A text editor that blends into its card.
pub(super) fn editor_style(
    k: Colors,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, _| text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: iced::Border::default(),
        placeholder: k.tertiary,
        value: k.text,
        selection: alpha(k.accent, 0.3),
    }
}

/// A floating menu: rows on the raised card, with a border and no shadow
/// (the design system lifts only the switch knob and the segment pill).
/// The same look as the Ctrl+P palette.
fn menu_card<'a>(k: Colors, items: Column<'a, Msg>, width: f32) -> El<'a> {
    container(items)
        .width(width)
        .padding(5)
        .style(boxed(k.card, k.control_edge, 1., 12.))
        .into()
}

/// One row of a menu: icon, words, an optional shortcut.
fn menu_row<'a>(
    k: Colors,
    glyph: Icon,
    words: &str,
    keys: Option<&'static str>,
    msg: Msg,
    danger: bool,
) -> El<'a> {
    let color = if danger { k.danger } else { k.text };
    let mut line = row![
        icon(glyph, 12).color(if danger { k.danger } else { k.secondary }),
        text(words.to_string()).size(13).color(color),
        fill_w(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(keys) = keys {
        line = line.push(super::widgets::keycap(k, keys));
    }
    button(line)
        .width(Length::Fill)
        .padding([6, 8])
        .on_press(msg)
        .style(button_paint(k, Btn::Plain))
        .into()
}

/// A thin line between groups of menu rows.
fn menu_rule<'a>(k: Colors) -> El<'a> {
    container(Space::new().width(Length::Fill).height(1))
        .padding([3, 6])
        .style(fill(k.separator, 0.))
        .into()
}

fn trash_subtitle(folder: &str, when: Option<std::time::SystemTime>) -> String {
    let from = if folder.is_empty() {
        "Top level"
    } else {
        folder
    };
    let when = ago(when);
    if when.is_empty() {
        from.to_string()
    } else {
        format!("{from} · {when}")
    }
}

fn find_star_close(inner: &str) -> Option<usize> {
    inner.match_indices('*').find_map(|(j, _)| {
        let valid = j > 0
            && !inner[..j].ends_with('*')
            && !inner[..j].ends_with(char::is_whitespace)
            && !inner[j + 1..].starts_with('*');
        valid.then_some(j)
    })
}

fn find_under_close(inner: &str) -> Option<usize> {
    inner.match_indices('_').find_map(|(j, _)| {
        let after_ok = inner[j + 1..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        let valid = j > 0
            && !inner[..j].ends_with('_')
            && !inner[..j].ends_with(char::is_whitespace)
            && after_ok;
        valid.then_some(j)
    })
}

/// One line of Markdown as styled spans: [[links]] (clickable), #tags,
/// **bold**, *italic* or _italic_, and `code`.
fn inline_spans<'a>(
    body: &str,
    font: iced::Font,
    size: f32,
    color: Color,
    k: Colors,
) -> Vec<iced::widget::text::Span<'a, String>> {
    let mut spans = Vec::new();
    let mut rest = body;
    let plain = |t: &str, font: iced::Font, color: Color| {
        span(t.to_string()).font(font).color(color).size(size)
    };
    let bold = iced::Font {
        weight: iced::font::Weight::Semibold,
        ..font
    };
    let italic = iced::Font {
        style: iced::font::Style::Italic,
        ..font
    };
    while !rest.is_empty() {
        let tag = rest
            .char_indices()
            .find(|(i, c)| {
                *c == '#'
                    && (*i == 0 || rest[..*i].ends_with(' '))
                    && rest[i + 1..].starts_with(|ch: char| ch.is_alphanumeric())
            })
            .map(|(i, _)| i);
        // The first marker that opens something closed later on the line.
        let closes = |open: &str, close: &str| {
            rest.find(open)
                .filter(|&i| rest[i + open.len()..].find(close).is_some_and(|j| j > 0))
        };
        let star_italic = rest.match_indices('*').find_map(|(i, _)| {
            let open_ok = !rest[..i].ends_with('*')
                && !rest[i + 1..].starts_with('*')
                && !rest[i + 1..].starts_with(char::is_whitespace);
            (open_ok && find_star_close(&rest[i + 1..]).is_some()).then_some(i)
        });
        let under_italic = rest.match_indices('_').find_map(|(i, _)| {
            let before_ok = rest[..i]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            let open_ok = before_ok
                && !rest[i + 1..].starts_with('_')
                && !rest[i + 1..].starts_with(char::is_whitespace);
            (open_ok && find_under_close(&rest[i + 1..]).is_some()).then_some(i)
        });
        let marks = [
            rest.find("[["),
            tag,
            closes("**", "**"),
            closes("`", "`"),
            star_italic,
            under_italic,
        ];
        let next = marks.iter().flatten().copied().min().unwrap_or(rest.len());
        if next > 0 {
            spans.push(plain(&rest[..next], font, color));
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
                    spans.push(plain(rest, font, color));
                    rest = "";
                }
            }
        } else if let Some(inner) = rest.strip_prefix("**") {
            let end = inner.find("**").unwrap_or(inner.len());
            spans.push(plain(&inner[..end], bold, color));
            rest = inner.get(end + 2..).unwrap_or("");
        } else if let Some(inner) = rest.strip_prefix('`') {
            let end = inner.find('`').unwrap_or(inner.len());
            spans.push(plain(&inner[..end], iced::Font::MONOSPACE, k.secondary));
            rest = inner.get(end + 1..).unwrap_or("");
        } else if let Some(inner) = rest.strip_prefix('*') {
            let end = find_star_close(inner).unwrap_or(inner.len());
            spans.push(plain(&inner[..end], italic, color));
            rest = inner.get(end + 1..).unwrap_or("");
        } else if let Some(inner) = rest.strip_prefix('_') {
            let end = find_under_close(inner).unwrap_or(inner.len());
            spans.push(plain(&inner[..end], italic, color));
            rest = inner.get(end + 1..).unwrap_or("");
        } else {
            // A #tag.
            let end = rest[1..]
                .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '/'))
                .map(|e| e + 1)
                .unwrap_or(rest.len());
            spans.push(plain(&rest[..end], font, rgb(0x4a6fd0)));
            rest = &rest[end..];
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_colors() -> Colors {
        Colors::new(sauron::config::ThemeMode::Dark)
    }

    #[test]
    fn inline_spans_handles_underscores_and_unclosed_bold() {
        let k = test_colors();
        let base = crate::theme::ui_font(iced::font::Weight::Normal);

        // 5a: `_italic_` after a snake_case word is still italicized.
        let spans = inline_spans("foo_bar _italic_ end", base, 13., k.text, k);
        assert!(
            spans.iter().any(|s| {
                s.text == "italic" && s.font.is_some_and(|f| f.style == iced::font::Style::Italic)
            }),
            "expected _italic_ after foo_bar to be italic, got: {:?}",
            spans.iter().map(|s| (&s.text, s.font)).collect::<Vec<_>>()
        );

        // 5b: Leading-underscore identifier `_my_var` is NOT mangled into italic `my` + `var`.
        let spans = inline_spans("_my_var stays plain", base, 13., k.text, k);
        assert!(
            spans
                .iter()
                .all(|s| s.font.is_none_or(|f| f.style != iced::font::Style::Italic)),
            "expected _my_var to stay plain, got: {:?}",
            spans.iter().map(|s| (&s.text, s.font)).collect::<Vec<_>>()
        );
        let joined: String = spans.iter().map(|s| s.text.as_ref()).collect();
        assert_eq!(joined, "_my_var stays plain");

        // 5c: `*italic*` after an unclosed `**` is still italicized.
        let spans = inline_spans("**unclosed and *italic* text", base, 13., k.text, k);
        assert!(
            spans.iter().any(|s| {
                s.text == "italic" && s.font.is_some_and(|f| f.style == iced::font::Style::Italic)
            }),
            "expected *italic* after unclosed ** to be italic, got: {:?}",
            spans.iter().map(|s| (&s.text, s.font)).collect::<Vec<_>>()
        );

        // Extra edge cases: dunder identifiers and arithmetic stay plain, while
        // punctuated `_hello_` and `_my_var_` italicize cleanly.
        let dunder = inline_spans("call __init__ and 2 * 3 * 4", base, 13., k.text, k);
        assert!(dunder
            .iter()
            .all(|s| s.font.is_none_or(|f| f.style != iced::font::Style::Italic)));
        let punct = inline_spans("(_hello_) and _my_var_", base, 13., k.text, k);
        let italics: Vec<&str> = punct
            .iter()
            .filter(|s| s.font.is_some_and(|f| f.style == iced::font::Style::Italic))
            .map(|s| s.text.as_ref())
            .collect();
        assert_eq!(italics, vec!["hello", "my_var"]);
    }

    #[test]
    fn trash_subtitle_omits_separator_when_time_is_missing() {
        assert_eq!(trash_subtitle("", None), "Top level");
        assert_eq!(trash_subtitle("School", None), "School");
        let future = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        assert_eq!(trash_subtitle("", Some(future)), "Top level");
        assert_eq!(
            trash_subtitle("School", Some(std::time::SystemTime::now())),
            "School · now"
        );
    }
}
