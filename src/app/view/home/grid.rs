//! Home: the greeting, Customize, and the grid of widgets.
//!
//! Every widget sits at an exact spot (`pin`) inside a fixed-size grid, so
//! it can slide, follow the cursor while held, and never leave the window.
//! The layout logic is in `sauron::home_layout`; presses and drags are
//! handled in `app::update::home`.

use super::super::{widgets::*, El};
use crate::{
    app::{
        home::{Drag, Edge, Geo},
        App, Msg,
    },
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, mix, pad, rgb, Btn, Colors},
};
use iced::{
    alignment, mouse,
    widget::{button, column, container, mouse_area, pin, row, text, Row, Space, Stack},
    Alignment, Color, Length, Rectangle, Shadow, Theme, Vector,
};
use sauron::home_layout::{Placed, Shape, Widget};

/// How a widget looks right now: hovered, in Customize, or held.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::app::view) struct TileLook {
    pub hovered: bool,
    pub editing: bool,
    pub lifted: bool,
    /// Pressed against a limit: no bigger shape fits, or no room there.
    pub warn: bool,
}

impl TileLook {
    /// The border and shadow on top of a widget's own.
    pub fn edge_and_shadow(&self, k: Colors, edge: Color, shadow: Shadow) -> (Color, Shadow) {
        if self.warn {
            (
                k.warning,
                Shadow {
                    color: alpha(k.warning, 0.22),
                    offset: Vector::ZERO,
                    blur_radius: 10.,
                },
            )
        } else if self.lifted {
            (
                k.accent,
                Shadow {
                    color: alpha(Color::BLACK, if k.dark { 0.5 } else { 0.22 }),
                    offset: Vector::new(0., 14.),
                    blur_radius: 32.,
                },
            )
        } else if self.editing {
            (
                k.control_edge,
                Shadow {
                    color: alpha(Color::BLACK, if k.dark { 0.3 } else { 0.1 }),
                    offset: Vector::new(0., 6.),
                    blur_radius: 18.,
                },
            )
        } else {
            (edge, shadow)
        }
    }
}

/// A widget's card: the app's tile colours, plus hover and Customize looks.
pub(in crate::app::view) fn tile_style(
    k: Colors,
    alert: bool,
    look: TileLook,
    radius: f32,
) -> impl Fn(&Theme) -> container::Style + Copy {
    move |_| {
        let bg = match (alert, k.dark) {
            (true, false) => mix(Color::WHITE, k.accent, 0.07),
            (true, true) => mix(rgb(0x30302e), k.accent, 0.12),
            (false, false) => Color::WHITE,
            (false, true) => rgb(0x30302e),
        };
        let shade = if k.dark { Color::WHITE } else { Color::BLACK };
        let bg = if look.hovered {
            mix(bg, shade, if k.dark { 0.06 } else { 0.03 })
        } else {
            bg
        };
        let edge = match (alert, k.dark) {
            (true, false) => mix(Color::WHITE, k.accent, 0.32),
            (true, true) => mix(rgb(0x3a3936), k.accent, 0.4),
            (false, false) => rgb(0xe8e3d7),
            (false, true) => rgb(0x3a3936),
        };
        let (edge, shadow) = look.edge_and_shadow(k, edge, Shadow::default());
        container::Style {
            background: Some(bg.into()),
            text_color: Some(k.text),
            border: iced::Border {
                color: edge,
                width: 1.,
                radius: radius.into(),
            },
            shadow,
            ..Default::default()
        }
    }
}

/// A small spaced-out heading in a colour ("SESSION").
pub(in crate::app::view) fn caps<'a>(s: &str, color: Color) -> iced::widget::Text<'a> {
    strong(s.to_uppercase(), 11, color)
}

impl App {
    /// Home: a greeting, Customize, and the widgets.
    pub(in crate::app::view) fn home(&self, k: Colors) -> El<'_> {
        use chrono::Timelike;
        let greeting = match chrono::Local::now().hour() {
            5..=11 => "Good morning.",
            12..=17 => "Good afternoon.",
            _ => "Good evening.",
        };
        let editing = self.home.editing;
        let sub = if editing {
            "Hold a widget to move it · pull an edge to change its shape"
        } else if self.unseen > 0 {
            "Something on your session needs a look."
        } else {
            "Here's your post today."
        };
        let g = self.home_geo();
        let shown = self.home_shown(&g);

        // Customize's controls sit beside the greeting, so turning it on
        // never moves the grid.
        let mut controls = Row::new().spacing(8).align_y(Alignment::Center);
        // In Customize, the hidden widgets' "+" buttons take the line under
        // the greeting.
        let mut adds = Row::new().spacing(6).align_y(Alignment::Center);
        if editing {
            // Hidden widgets come back from small "+" buttons. When their
            // names don't fit beside the greeting, only their icons show.
            let hidden = shown.hidden();
            let named: f32 = hidden
                .iter()
                .map(|w| 52. + 7. * w.name().len() as f32)
                .sum();
            let short = named > (g.width - 200.).max(0.);
            for w in hidden {
                let fits = shown.with_added(w, g.cols, g.rows).is_some();
                let plus = container(icon(Icon::Plus, 10).color(Color::WHITE))
                    .width(18)
                    .height(18)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(fill(if fits { k.success } else { k.tertiary }, 9.));
                let content: El<'_> = if short {
                    row![
                        plus,
                        icon(widget_icon(w), 13).color(if fits { k.text } else { k.tertiary })
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                    .into()
                } else {
                    row![
                        plus,
                        label(
                            if fits {
                                w.name().to_string()
                            } else {
                                format!("{} · no room", w.name())
                            },
                            12,
                            if fits { k.text } else { k.tertiary },
                        )
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center)
                    .into()
                };
                adds = adds.push(
                    button(content)
                        .padding([4, if short { 7 } else { 10 }])
                        .on_press_maybe(fits.then_some(Msg::HomeAdd(w)))
                        .style(button_paint(k, Btn::Push)),
                );
            }
            controls = controls
                .push(btn(
                    k,
                    Btn::Push,
                    None,
                    "Tidy up",
                    // Only when there's a gap to close.
                    shown
                        .tidy(g.cols, g.rows)
                        .is_some_and(|t| t != shown)
                        .then_some(Msg::HomeTidy),
                ))
                .push(btn(k, Btn::Push, None, "Reset", Some(Msg::HomeReset)))
                .push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Check),
                    "Done",
                    Some(Msg::HomeCustomize(false)),
                ));
        } else {
            if self
                .home
                .saved_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < 2.5)
            {
                let a = 1. - since_secs(self.home.saved_at, 2., 0.5);
                controls = controls.push(label("Layout saved", 12, alpha(k.success, a)));
            }
            controls = controls.push(btn(
                k,
                Btn::Push,
                Some(Icon::Settings),
                "Customize",
                Some(Msg::HomeCustomize(true)),
            ));
        }

        let short = self.window_size.height < 640.;
        let (top, gap) = if short { (12., 16.) } else { (28., 24.) };
        // One line, whatever the width: the grid's place doesn't move.
        let second: El<'_> = if editing && !shown.hidden().is_empty() {
            container(adds).padding(pad(2., 0., 0., 0.)).into()
        } else {
            container(label(sub, 14, k.secondary).wrapping(iced::widget::text::Wrapping::None))
                .padding(pad(4., 0., 0., 1.))
                .width(Length::Fill)
                .clip(true)
                .into()
        };
        let head = row![
            column![
                container(
                    text(greeting)
                        .size(if short { 34 } else { 40 })
                        .color(k.text)
                        .font(crate::theme::serif_font())
                        .wrapping(iced::widget::text::Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true),
                second,
            ]
            .width(Length::Fill),
            controls,
        ]
        .spacing(16)
        .align_y(Alignment::End);

        let page = column![
            head,
            container(self.home_grid(k, &g, &shown)).padding(pad(gap, 0., 0., 0.)),
        ]
        .padding(pad(top, 20., 8., 20.));

        // While a widget is held, every move of the cursor counts.
        // In Customize the cursor is followed all the time, so a press
        // starts exactly where it happened.
        let held = self.home.press.is_some() || self.home.drag.is_some() || editing;
        let area = mouse_area(page);
        if held {
            area.on_move(Msg::HomeMove).into()
        } else {
            area.into()
        }
    }

    fn home_grid(&self, k: Colors, g: &Geo, shown: &sauron::home_layout::Layout) -> El<'_> {
        let editing = self.home.editing;
        // Every widget hidden: say how to get them back.
        if shown.items.is_empty() && !editing {
            return container(
                column![
                    strong("Home is empty", 15, k.text),
                    label("Press Customize to add widgets back.", 13, k.secondary),
                ]
                .spacing(6)
                .align_x(Alignment::Center),
            )
            .width(Length::Fixed(g.width))
            .height(Length::Fixed(g.height))
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .into();
        }
        let mut stack = Stack::new()
            .width(Length::Fixed(g.width))
            .height(Length::Fixed(g.height));

        // In Customize, the empty cells show faintly.
        if editing {
            let a = since_secs(self.home.edit_changed, 0., 0.25);
            let slot = alpha(k.separator, if k.dark { 0.9 } else { 1. } * a);
            for r in 0..g.rows {
                for c in 0..g.cols {
                    let rect = g.rect(c, r, 1, 1);
                    stack = stack.push(
                        pin(container(Space::new())
                            .width(rect.width)
                            .height(rect.height)
                            .style(boxed(Color::TRANSPARENT, slot, 1., 16.)))
                        .x(rect.x)
                        .y(rect.y),
                    );
                }
            }
        }

        // The outline: where a moved widget lands, or the edge being pulled.
        let ghost = match &self.home.drag {
            Some(Drag::Move { widget, live, .. }) => live.get(*widget).map(|p| {
                (
                    g.rect(p.col, p.row, p.cols(), p.rows()),
                    k.accent,
                    alpha(k.accent, 0.07),
                )
            }),
            Some(Drag::Resize {
                widget,
                live,
                ghost_w,
                ghost_h,
                stopped,
                ..
            }) => live.get(*widget).map(|p| {
                let r = g.rect(p.col, p.row, 1, 1);
                let c = if *stopped { k.warning } else { k.accent };
                (
                    Rectangle {
                        x: r.x,
                        y: r.y,
                        width: *ghost_w,
                        height: *ghost_h,
                    },
                    c,
                    alpha(c, 0.06),
                )
            }),
            None => None,
        };
        if let Some((r, edge, bg)) = ghost {
            stack = stack.push(
                pin(container(Space::new())
                    .width(r.width)
                    .height(r.height)
                    .style(boxed(bg, edge, 2., 18.)))
                .x(r.x)
                .y(r.y),
            );
        }

        // The held widget is drawn last, over the others.
        let held = self.home.drag.as_ref().map(|d| d.widget());
        let mut items: Vec<&Placed> = shown.items.iter().collect();
        items.sort_by_key(|p| Some(p.widget) == held);
        let mut corners = Vec::new();
        for p in items {
            let r = self.home_rect(g, p);
            stack = stack.push(pin(self.home_tile(k, g, p, r, p.shape)).x(r.x).y(r.y));
            corners.push((p.widget, r));
        }
        // In Customize, − sits on each widget's top-left corner, half
        // outside it, so it hides nothing inside.
        if editing {
            for (w, r) in corners {
                stack = stack.push(pin(hide_button(k, w)).x(r.x - 8.).y(r.y - 8.));
            }
        }
        stack.into()
    }

    /// One widget: its card, and in Customize the controls on it.
    fn home_tile(&self, k: Colors, g: &Geo, p: &Placed, r: Rectangle, design: Shape) -> El<'_> {
        let w = p.widget;
        let editing = self.home.editing;
        let drag = self.home.drag.as_ref().filter(|d| d.widget() == w);
        let note = self
            .home
            .note
            .as_ref()
            .filter(|(nw, _, at)| *nw == w && at.elapsed().as_secs_f32() < 2.)
            .map(|(_, s, _)| s.clone());
        // What the tag at the bottom says, and whether it's a warning.
        let tag: Option<(String, bool)> = match drag {
            Some(Drag::Resize { stopped, why, .. }) => Some(if *stopped {
                (why.clone(), true)
            } else {
                (
                    format!("{} · {} × {}", p.shape.name(), p.cols(), p.rows()),
                    false,
                )
            }),
            Some(Drag::Move { edge: true, .. }) => Some(("Edge of the screen".into(), true)),
            Some(Drag::Move { blocked: true, .. }) => Some(("No room there".into(), true)),
            _ => note.map(|s| (s, true)),
        };
        let look = TileLook {
            hovered: !editing && self.home.hover == Some(w),
            editing,
            lifted: drag.is_some(),
            warn: tag.as_ref().is_some_and(|(_, warn)| *warn),
        };
        let card = self.home_card(k, w, design, r.width, r.height, look);

        let mut layers = Stack::new()
            .width(Length::Fixed(r.width))
            .height(Length::Fixed(r.height))
            .push(card);

        if editing {
            // The shapes it comes in, at the top right.
            let mut shapes = Row::new().spacing(2).align_y(Alignment::Center);
            for &s in w.shapes() {
                let on = s == p.shape;
                let (sw, sh) = s.size();
                let glyph = container(Space::new())
                    .width(if sw == 2 { 15 } else { 9 })
                    .height(if sh == 2 { 13 } else { 8 })
                    .style(boxed(
                        if on {
                            alpha(k.accent, 0.35)
                        } else {
                            Color::TRANSPARENT
                        },
                        if on { k.accent } else { k.tertiary },
                        1.5,
                        2.,
                    ));
                shapes = shapes.push(
                    button(
                        container(glyph)
                            .width(26)
                            .height(22)
                            .align_x(alignment::Horizontal::Center)
                            .align_y(alignment::Vertical::Center)
                            .style(fill(
                                if on {
                                    alpha(k.accent, 0.2)
                                } else {
                                    Color::TRANSPARENT
                                },
                                6.,
                            )),
                    )
                    .padding(0)
                    .on_press(Msg::HomeShape(w, s))
                    .style(button_paint(k, Btn::Plain)),
                );
            }
            let picker = container(shapes).padding(3).style(boxed(
                if k.dark {
                    alpha(rgb(0x1e1e1c), 0.94)
                } else {
                    alpha(Color::WHITE, 0.96)
                },
                k.control_edge,
                1.,
                9.,
            ));
            // Only on the widget under the cursor, so it covers nothing
            // on the others.
            if self.home.hover == Some(w) && self.home.drag.is_none() {
                layers = layers.push(
                    container(picker)
                        .width(Length::Fill)
                        .padding(7)
                        .align_x(alignment::Horizontal::Right),
                );
            }

            // The edges that lead somewhere: only where the widget has a
            // wider or taller shape.
            let widths = w.shapes().iter().map(|s| s.size().0);
            let heights = w.shapes().iter().map(|s| s.size().1);
            let can_x = widths.clone().min() != widths.max();
            let can_y = heights.clone().min() != heights.max();
            let grip = |gw: f32, gh: f32| {
                container(Space::new())
                    .width(gw)
                    .height(gh)
                    .style(fill(k.accent, 3.))
            };
            if can_x {
                layers = layers.push(
                    container(
                        mouse_area(
                            container(grip(5., 34.))
                                .width(16)
                                .height(Length::Fill)
                                .align_x(alignment::Horizontal::Center)
                                .align_y(alignment::Vertical::Center),
                        )
                        .on_press(Msg::HomeEdge(w, Edge::Right))
                        .interaction(mouse::Interaction::ResizingHorizontally),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(pad(38., 0., 22., 0.))
                    .align_x(alignment::Horizontal::Right),
                );
            }
            if can_y {
                layers = layers.push(
                    container(
                        mouse_area(
                            container(grip(34., 5.))
                                .width(Length::Fill)
                                .height(16)
                                .align_x(alignment::Horizontal::Center)
                                .align_y(alignment::Vertical::Center),
                        )
                        .on_press(Msg::HomeEdge(w, Edge::Bottom))
                        .interaction(mouse::Interaction::ResizingVertically),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(pad(0., 22., 0., 22.))
                    .align_y(alignment::Vertical::Bottom),
                );
            }
            if can_x && can_y {
                layers = layers.push(
                    container(
                        mouse_area(
                            container(icon(Icon::Resize, 12).color(k.accent))
                                .width(20)
                                .height(20)
                                .align_x(alignment::Horizontal::Center)
                                .align_y(alignment::Vertical::Center),
                        )
                        .on_press(Msg::HomeEdge(w, Edge::Corner))
                        .interaction(mouse::Interaction::ResizingDiagonallyDown),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(2)
                    .align_x(alignment::Horizontal::Right)
                    .align_y(alignment::Vertical::Bottom),
                );
            }
        }

        if let Some((s, warn)) = tag {
            let (bg, fg) = if warn {
                (k.warning, Color::BLACK)
            } else if k.dark {
                (alpha(rgb(0x1e1e1c), 0.94), rgb(0xf0d9c4))
            } else {
                (alpha(Color::WHITE, 0.96), k.text)
            };
            layers = layers.push(
                container(container(strong(s, 11, fg)).padding([4, 10]).style(boxed(
                    bg,
                    Color::TRANSPARENT,
                    0.,
                    999.,
                )))
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(pad(0., 0., 12., 0.))
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Bottom),
            );
        }

        let _ = g;
        mouse_area(layers)
            .on_press(Msg::HomePress(w))
            .on_enter(Msg::HomeHover(Some(w)))
            .on_exit(Msg::HomeHover(None))
            .interaction(if drag.is_some() {
                mouse::Interaction::Grabbing
            } else if editing {
                mouse::Interaction::Grab
            } else {
                mouse::Interaction::Pointer
            })
            .into()
    }

    /// The card for a widget in a shape, `w` × `h` pixels.
    fn home_card(
        &self,
        k: Colors,
        widget: Widget,
        shape: Shape,
        w: f32,
        h: f32,
        look: TileLook,
    ) -> El<'_> {
        let t = self.t();
        match widget {
            Widget::Share => self.home_share_card(k, t, shape, h, look),
            Widget::LogTime => self.logtime_card(k, shape, w, h, look),
            Widget::Session => self.session_card(k, shape, look),
            Widget::Vault => self.vault_card(k, shape, h, look),
            Widget::Eyes => self.eyes_card(k, shape, look),
            Widget::Focus => self.focus_card(k, shape, h, look),
        }
    }
}

/// The icon a widget goes by.
fn widget_icon(w: Widget) -> Icon {
    match w {
        Widget::LogTime => Icon::Activity,
        Widget::Session => Icon::Shield,
        Widget::Vault => Icon::Lock,
        Widget::Share => Icon::Download,
        Widget::Eyes => Icon::Eye,
        Widget::Focus => Icon::Play,
    }
}

/// The − that hides a widget.
fn hide_button<'a>(k: Colors, w: Widget) -> El<'a> {
    button(
        container(icon(Icon::Minus, 11).color(Color::WHITE))
            .width(22)
            .height(22)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(boxed(
                if k.dark { rgb(0x5a5955) } else { rgb(0x8a8475) },
                if k.dark { rgb(0x6b6964) } else { k.window },
                2.,
                11.,
            )),
    )
    .padding(0)
    .on_press(Msg::HomeHide(w))
    .style(button_paint(k, Btn::Plain))
    .into()
}

/// 0 → 1 over `span` seconds, starting `delay` seconds after `at`.
fn since_secs(at: Option<std::time::Instant>, delay: f32, span: f32) -> f32 {
    match at {
        Some(at) => ((at.elapsed().as_secs_f32() - delay) / span).clamp(0., 1.),
        None => 1.,
    }
}
